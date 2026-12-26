use super::{Desktop, Screen, Window, Windows, publish};
use async_trait::async_trait;
use cg_core::models::Rect2D;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::{Notify, watch};
use tokio::task::JoinHandle;

const MAGIC: &[u8] = b"i3-ipc";
const RUN_COMMAND: u32 = 0;
const SUBSCRIBE: u32 = 2;
const GET_OUTPUTS: u32 = 3;
const GET_TREE: u32 = 4;
/// Far more than any tree needs.
const LONGEST_ANSWER: u32 = 64 << 20;

/// Follows sway through the socket that its own tools use.
pub struct Sway {
    socket: PathBuf,
    desktop: watch::Receiver<Desktop>,
    follower: JoinHandle<()>,
}

/// The parts of sway's answers that count here.
#[derive(Deserialize)]
struct Node {
    id: i64,
    #[serde(rename = "type")]
    kind: String,
    name: Option<String>,
    app_id: Option<String>,
    window_properties: Option<Properties>,
    /// Only windows have one.
    pid: Option<u32>,
    #[serde(default)]
    visible: bool,
    #[serde(default)]
    focused: bool,
    rect: Rect2D,
    /// The content's place within `rect`.
    #[serde(default)]
    window_rect: Rect2D,
    #[serde(default)]
    nodes: Vec<Node>,
    #[serde(default)]
    floating_nodes: Vec<Node>,
}

/// Of a window that runs in XWayland.
#[derive(Deserialize)]
struct Properties {
    class: Option<String>,
}

/// A headset has neither a place nor `active`.
#[derive(Deserialize)]
struct Output {
    #[serde(default)]
    rect: Rect2D,
    #[serde(default)]
    active: bool,
    scale: Option<f64>,
}

impl Sway {
    pub async fn connect(socket: PathBuf) -> Result<Self, Error> {
        let mut events = UnixStream::connect(&socket).await?;
        ask(&mut events, SUBSCRIBE, r#"["window","workspace","output"]"#).await?;
        let mut answers = UnixStream::connect(&socket).await?;
        let (sender, desktop) = watch::channel(read(&mut answers).await?);
        let follower = tokio::spawn(async move {
            // Several events in a row need one look.
            let has_changed = Notify::new();
            let listen = async {
                while receive(&mut events).await.is_ok() {
                    has_changed.notify_one();
                }
            };
            let look = async {
                loop {
                    has_changed.notified().await;
                    let Ok(desktop) = read(&mut answers).await else { return };
                    publish(&sender, desktop);
                }
            };
            // The end of the reports tells whoever follows them.
            tokio::select! {
                () = listen => {}
                () = look => {}
            }
        });
        Ok(Self { socket, desktop, follower })
    }
}

#[async_trait]
impl Windows for Sway {
    fn desktop(&self) -> watch::Receiver<Desktop> {
        self.desktop.clone()
    }

    async fn activate(&self, window: &Window) {
        // A failure shows in the desktop reports, where the window does not come to the front.
        let _ = command(&self.socket, &format!("[con_id={}] focus", window.id)).await;
    }
}

impl Drop for Sway {
    fn drop(&mut self) {
        self.follower.abort();
    }
}

async fn command(socket: &Path, command: &str) -> Result<(), Error> {
    ask(&mut UnixStream::connect(socket).await?, RUN_COMMAND, command).await.map(drop)
}

async fn read(answers: &mut UnixStream) -> Result<Desktop, Error> {
    let outputs: Vec<Output> = parse(&ask(answers, GET_OUTPUTS, "").await?)?;
    let tree: Node = parse(&ask(answers, GET_TREE, "").await?)?;
    let screen = |output: Output| Screen { bounds: output.rect, scale: output.scale.unwrap_or(1.0), name: None };
    let mut desktop =
        Desktop { screens: outputs.into_iter().filter(|output| output.active).map(screen).collect(), ..Desktop::default() };
    collect(&tree, &mut desktop);
    Ok(desktop)
}

/// Adds the windows below `node`, floating ones above the others.
fn collect(node: &Node, desktop: &mut Desktop) {
    // The windows in the scratchpad are in the tree too, but not visible.
    if let Some(pid) = node.pid
        && node.visible
        && matches!(node.kind.as_str(), "con" | "floating_con")
        && pid != std::process::id()
    {
        let class = || node.window_properties.as_ref()?.class.clone();
        let inner = node.window_rect;
        let id = node.id.to_string();
        if node.focused {
            desktop.front = Some(id.clone());
        }
        desktop.windows.push(Window {
            id,
            app_id: node.app_id.clone().or_else(class).unwrap_or_default(),
            title: node.name.clone().unwrap_or_default(),
            pid: Some(pid),
            content: Some(Rect2D::new(node.rect.x + inner.x, node.rect.y + inner.y, inner.width, inner.height)),
            is_minimized: false,
        });
    }
    node.nodes.iter().chain(&node.floating_nodes).for_each(|node| collect(node, desktop));
}

fn parse<T: DeserializeOwned>(text: &[u8]) -> Result<T, Error> {
    serde_json::from_slice(text).map_err(Error::from)
}

async fn ask(socket: &mut UnixStream, kind: u32, payload: &str) -> Result<Vec<u8>, Error> {
    let length = u32::try_from(payload.len()).map_err(Error::other)?;
    socket.write_all(&[MAGIC, &length.to_le_bytes(), &kind.to_le_bytes(), payload.as_bytes()].concat()).await?;
    receive(socket).await
}

async fn receive(socket: &mut UnixStream) -> Result<Vec<u8>, Error> {
    let mut magic = [0; MAGIC.len()];
    socket.read_exact(&mut magic).await?;
    let length = socket.read_u32_le().await?;
    let _kind = socket.read_u32_le().await?;
    if magic != MAGIC || length > LONGEST_ANSWER {
        return Err(Error::new(ErrorKind::InvalidData, "this is not sway"));
    }
    let mut answer = vec![0; length as usize];
    socket.read_exact(&mut answer).await?;
    Ok(answer)
}
