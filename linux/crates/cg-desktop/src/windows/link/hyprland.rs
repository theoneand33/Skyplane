use super::{Desktop, Pointer, PointerPosition, Screen, Window, Windows, publish};
use async_trait::async_trait;
use cg_core::desktop_control::WindowChange;
use cg_core::models::{Point2D, Rect2D};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::env::var_os;
use std::io::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{Mutex, watch};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

/// Hyprland has no event for a window that moves, so it is asked this often while the desktop is in use.
const LOOK_INTERVAL: Duration = Duration::from_millis(400);
/// How often it is asked for the pointer while the desktop is in use. A click waits for the answer.
const POINTER_INTERVAL: Duration = Duration::from_millis(16);
/// Hyprland separates replies in a batch with three newlines.
const BATCH_SEPARATOR: &str = "\n\n\n";
/// How close to the middle of a window the pointer is just after Hyprland has put it there.
const MIDDLE_REACH: f64 = 4.0;
/// Events come in groups.
const EVENT_PAUSE: Duration = Duration::from_millis(5);

/// Follows Hyprland through the sockets that its own tools use.
pub struct Hyprland {
    cursor: Arc<Cursor>,
    polling: JoinHandle<()>,
    desktop: watch::Receiver<Desktop>,
    follower: JoinHandle<()>,
}

/// The parts of Hyprland's answers that count here.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Client {
    address: String,
    mapped: bool,
    hidden: bool,
    at: (f64, f64),
    size: (f64, f64),
    workspace: Workspace,
    monitor: i64,
    floating: bool,
    pinned: bool,
    class: String,
    title: String,
    pid: i64,
    /// The one that was used last has 0.
    #[serde(rename = "focusHistoryID")]
    focus_history: i64,
}

#[derive(Deserialize)]
struct Workspace {
    /// Special workspaces that are closed lack it on their monitor.
    id: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Monitor {
    id: i64,
    name: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    scale: f64,
    transform: u8,
    active_workspace: Workspace,
    special_workspace: Workspace,
}

/// All of it is missing if no window has the focus.
#[derive(Deserialize)]
struct Active {
    address: Option<String>,
    /// 1 is maximized, and 2 and 3 cover the whole screen. Before version 0.42 it was only yes or no.
    fullscreen: Option<serde_json::Value>,
    at: Option<(f64, f64)>,
    size: Option<(f64, f64)>,
}

impl Active {
    fn middle(&self) -> Option<Point2D> {
        let ((x, y), (width, height)) = (self.at?, self.size?);
        Some(Point2D::new(x + width / 2.0, y + height / 2.0))
    }
}

/// The folder of the Hyprland that runs this session.
pub fn folder() -> Option<PathBuf> {
    let instance = var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let folder = PathBuf::from(var_os("XDG_RUNTIME_DIR")?).join("hypr").join(instance);
    folder.join(".socket.sock").exists().then_some(folder)
}

impl Hyprland {
    pub async fn connect(folder: PathBuf) -> Result<Self, Error> {
        let mut events = BufReader::new(UnixStream::connect(folder.join(".socket2.sock")).await?).lines();
        let (sender, desktop) = watch::channel(read(&folder).await?);
        let at = Self::place(&ask(&folder, "cursorpos").await?).map(PointerPosition::from);
        let follower = tokio::spawn({
            let folder = folder.clone();
            async move {
                loop {
                    match timeout(LOOK_INTERVAL, events.next_line()).await {
                        Ok(Ok(Some(_))) => while let Ok(Ok(Some(_))) = timeout(EVENT_PAUSE, events.next_line()).await {},
                        // Only the one that is kept for later users.
                        Err(_) if sender.receiver_count() == 1 => continue,
                        Err(_) => {}
                        Ok(_) => return,
                    }
                    let Ok(now) = read(&folder).await else { return };
                    publish(&sender, now);
                }
            }
        });
        let cursor = Arc::new(Cursor { folder, reports: watch::Sender::new(at), order: Mutex::new(()) });
        let polling = tokio::spawn(cursor.clone().poll());
        Ok(Self { cursor, polling, desktop, follower })
    }

    pub fn pointer(&self) -> Pointer {
        self.cursor.reports.subscribe()
    }

    /// The pointer's place from an answer like `320, 180`. Hyprland rounds both numbers down, which can hide
    /// more than a point of distance. The middle of what they stand for is never that far off.
    pub fn place(answer: &str) -> Option<Point2D> {
        let (x, y) = answer.split_once(',')?;
        let middle = |number: &str| Some(number.trim().parse::<f64>().ok()? + 0.5);
        Some(Point2D::new(middle(x)?, middle(y)?))
    }
}

/// Serialise polls with commands so an older reply cannot undo a newer position.
struct Cursor {
    folder: PathBuf,
    reports: watch::Sender<Option<PointerPosition>>,
    order: Mutex<()>,
}

impl Cursor {
    /// The screen capture protocol reports moves only with a new picture, which a still screen often lacks.
    ///
    /// A window can also take the focus by itself, as a browser does that is given an address. Hyprland then puts
    /// the pointer in the middle of it. So a leap that ends there together with a change of focus is not the user's.
    /// What the user moved since the last reading is lost with it. Their next move counts again.
    async fn poll(self: Arc<Self>) {
        let mut front = None;
        loop {
            // The link keeps one receiver for later users.
            if self.reports.receiver_count() <= 1 {
                sleep(LOOK_INTERVAL).await;
                continue;
            }
            sleep(POINTER_INTERVAL).await;
            let _order = self.order.lock().await;
            // Together, so that no change of focus comes between the answers.
            let Ok(answer) = ask(&self.folder, "[[BATCH]]cursorpos;j/activewindow").await else { continue };
            let Some((at, active)) = answer.split_once(BATCH_SEPARATOR) else { continue };
            let (Some(at), Ok(active)) = (Hyprland::place(at), serde_json::from_str::<Active>(active)) else { continue };
            let is_in_middle = active.middle().is_some_and(|middle| middle.distance(at) <= MIDDLE_REACH);
            let took_focus = front.replace(active.address.clone()).is_some_and(|before| before != active.address);
            let last = self.reports.borrow().map_or(at, |last| last.at);
            self.report(if took_focus && is_in_middle { last } else { at }, at);
        }
    }

    /// Hyprland runs these three commands together, without processing mouse events between them.
    /// A move up to the first reading still counts, even if the command immediately moves the pointer again.
    async fn dispatch(&self, command: &str) -> Result<bool, Error> {
        let _order = self.order.lock().await;
        let answer = ask(&self.folder, &format!("[[BATCH]]cursorpos;dispatch {command};cursorpos")).await?;
        let Some((before, rest)) = answer.split_once(BATCH_SEPARATOR) else { return Ok(false) };
        let Some((result, after)) = rest.rsplit_once(BATCH_SEPARATOR) else { return Ok(false) };
        if let (Some(from), Some(to)) = (Hyprland::place(before), Hyprland::place(after)) {
            self.report(from, to);
        }
        Ok(result.trim() == "ok")
    }

    fn report(&self, from: Point2D, to: Point2D) {
        self.reports.send_if_modified(|last| {
            let mut next = last.unwrap_or_else(|| from.into());
            next.at = to;
            next.warp_offset.0 += to.x - from.x;
            next.warp_offset.1 += to.y - from.y;
            last.replace(next) != Some(next)
        });
    }
}

#[async_trait]
impl Windows for Hyprland {
    fn desktop(&self) -> watch::Receiver<Desktop> {
        self.desktop.clone()
    }

    async fn activate(&self, window: &Window) {
        let id = &window.id;
        // A failure shows in the desktop reports, where the window does not come to the front.
        self.dispatch([format!("focuswindow address:{id}"), format!("hl.dsp.focus({{ window = 'address:{id}' }})")]).await;
    }

    /// Hyprland has no place for minimized windows.
    fn can(&self, change: WindowChange) -> bool {
        change != WindowChange::Minimize
    }

    async fn change(&self, window: &Window, change: WindowChange) {
        let id = &window.id;
        let (is_wanted, action) = match change {
            WindowChange::Maximize => (0, "set"),
            WindowChange::Restore => (1, "unset"),
            WindowChange::Close => {
                let close = format!("hl.dsp.window.close({{ window = 'address:{id}' }})");
                return self.dispatch([format!("closewindow address:{id}"), close]).await;
            }
            WindowChange::Minimize => return,
        };
        // The older command only switches between the two, and always the window in front.
        let Ok(active) = answer::<Active>(&self.cursor.folder, "j/activewindow").await else { return };
        if active.address.as_ref() != Some(id) || active.fullscreen != Some(is_wanted.into()) {
            return;
        }
        let maximize =
            format!("hl.dsp.window.fullscreen({{ mode = 'maximized', action = '{action}', window = 'address:{id}' }})");
        self.dispatch(["fullscreen 1".into(), maximize]).await;
    }
}

impl Hyprland {
    /// Which of its two languages for commands it takes depends on the user's configuration.
    async fn dispatch(&self, commands: [String; 2]) {
        for command in commands {
            if self.cursor.dispatch(&command).await.is_ok_and(|ok| ok) {
                return;
            }
        }
    }
}

impl Drop for Hyprland {
    fn drop(&mut self) {
        self.follower.abort();
        self.polling.abort();
    }
}

async fn read(folder: &Path) -> Result<Desktop, Error> {
    let mut monitors: Vec<Monitor> = answer(folder, "j/monitors").await?;
    let mut clients: Vec<Client> = answer(folder, "j/clients").await?;
    let active: Active = answer(folder, "j/activewindow").await?;
    monitors.sort_by_key(|monitor| monitor.id);
    let shows = |client: &Client| {
        let monitor = monitors.iter().find(|monitor| monitor.id == client.monitor);
        let is_open = |monitor: &Monitor| {
            let open = [monitor.special_workspace.id, monitor.active_workspace.id];
            client.pinned || (client.workspace.id.is_some() && open.contains(&client.workspace.id))
        };
        client.mapped && !client.hidden && monitor.is_some_and(is_open)
    };
    clients.retain(|client| shows(client) && client.pid != i64::from(std::process::id()));
    clients.sort_by_key(|client| (client.floating, client.pinned, -client.focus_history));
    let describe = |client: Client| Window {
        id: client.address,
        app_id: client.class,
        title: client.title,
        pid: client.pid.try_into().ok(),
        content: Some(Rect2D::new(client.at.0, client.at.1, client.size.0, client.size.1)),
        is_minimized: false,
    };
    Ok(Desktop {
        screens: monitors.iter().map(Monitor::screen).collect(),
        windows: clients.into_iter().map(describe).collect(),
        front: active.address,
        hides_stacking: false,
    })
}

impl Monitor {
    fn screen(&self) -> Screen {
        // Odd ones are turned by a quarter.
        let turned = self.transform % 2 == 1;
        let (width, height) = if turned { (self.height, self.width) } else { (self.width, self.height) };
        Screen {
            bounds: Rect2D::new(self.x, self.y, width / self.scale, height / self.scale),
            scale: self.scale,
            name: Some(self.name.clone()),
        }
    }
}

async fn answer<T: DeserializeOwned>(folder: &Path, question: &str) -> Result<T, Error> {
    serde_json::from_str(&ask(folder, question).await?).map_err(Error::from)
}

/// Every question needs a connection of its own.
async fn ask(folder: &Path, question: &str) -> Result<String, Error> {
    let mut socket = UnixStream::connect(folder.join(".socket.sock")).await?;
    socket.write_all(question.as_bytes()).await?;
    let mut answer = String::new();
    socket.read_to_string(&mut answer).await?;
    Ok(answer)
}
