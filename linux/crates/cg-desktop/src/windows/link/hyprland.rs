use super::{Desktop, Pointer, Screen, Window, Windows, publish};
use async_trait::async_trait;
use cg_core::models::{Point2D, Rect2D};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::env::var_os;
use std::io::Error;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

/// Hyprland has no event for a window that moves, so it is asked this often while the desktop is in use.
const LOOK_INTERVAL: Duration = Duration::from_millis(400);
/// How often it is asked for the pointer while the desktop is in use. A click waits for the answer.
const POINTER_INTERVAL: Duration = Duration::from_millis(16);
/// Events come in groups.
const EVENT_PAUSE: Duration = Duration::from_millis(5);

/// Follows Hyprland through the sockets that its own tools use.
pub struct Hyprland {
    folder: PathBuf,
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

#[derive(Deserialize)]
struct Active {
    address: Option<String>,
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
        Ok(Self { folder, desktop, follower })
    }

    /// Follows the pointer by asking for it. The common protocol for this reports a move only with the next
    /// picture that Hyprland draws, and on a still screen a move often draws none.
    pub async fn pointer(folder: PathBuf) -> Result<Pointer, Error> {
        let (sender, pointer) = watch::channel(Self::place(&ask(&folder, "cursorpos").await?));
        tokio::spawn(async move {
            while !sender.is_closed() {
                // Only the one that is kept for later users.
                if sender.receiver_count() == 1 {
                    sleep(LOOK_INTERVAL).await;
                    continue;
                }
                sleep(POINTER_INTERVAL).await;
                let Ok(Some(at)) = ask(&folder, "cursorpos").await.map(|answer| Self::place(&answer)) else { continue };
                sender.send_if_modified(|reported| reported.replace(at) != Some(at));
            }
        });
        Ok(pointer)
    }

    /// The pointer's place from an answer like `320, 180`. Hyprland rounds both numbers down, which can hide
    /// more than a point of distance. The middle of what they stand for is never that far off.
    pub fn place(answer: &str) -> Option<Point2D> {
        let (x, y) = answer.split_once(',')?;
        let middle = |number: &str| Some(number.trim().parse::<f64>().ok()? + 0.5);
        Some(Point2D::new(middle(x)?, middle(y)?))
    }
}

#[async_trait]
impl Windows for Hyprland {
    fn desktop(&self) -> watch::Receiver<Desktop> {
        self.desktop.clone()
    }

    async fn activate(&self, window: &Window) {
        let id = &window.id;
        // Which of its two languages for commands it takes depends on the user's configuration.
        for command in [format!("focuswindow address:{id}"), format!("hl.dsp.focus({{ window = 'address:{id}' }})")] {
            // A failure shows in the desktop reports, where the window does not come to the front.
            if ask(&self.folder, &format!("dispatch {command}")).await.is_ok_and(|answer| answer.trim() == "ok") {
                return;
            }
        }
    }
}

impl Drop for Hyprland {
    fn drop(&mut self) {
        self.follower.abort();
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
