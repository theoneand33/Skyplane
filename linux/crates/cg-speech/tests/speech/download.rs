use cg_speech::download::{DownloadError, download};
use cg_speech::models::Source;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

const SIZE: usize = 1 << 20;

/// How the server behaves. By default it serves the file, or the part that was asked for.
#[derive(Clone, Default)]
struct Behaviour {
    status: Option<u16>,
    content_range: Option<String>,
    ignores_range: bool,
    /// Sent after the file.
    surplus: usize,
    pause: Option<Duration>,
    /// Written to the partial file before the answer.
    rewrites_partial: Option<Vec<u8>>,
}

struct Server {
    folder: tempfile::TempDir,
    data: Arc<Vec<u8>>,
    url: String,
    behaviour: Arc<Mutex<Behaviour>>,
    /// The `Range` header of each request.
    ranges: Arc<Mutex<Vec<Option<String>>>>,
}

impl Server {
    async fn new(size: usize) -> Self {
        let data: Arc<Vec<u8>> = Arc::new((0..size).map(|at| (at * 31 + (at >> 9)) as u8).collect());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/model.gguf", listener.local_addr().unwrap());
        let server = Self { folder: tempfile::tempdir().unwrap(), data, url, behaviour: Arc::default(), ranges: Arc::default() };
        let (data, behaviour, ranges) = (server.data.clone(), server.behaviour.clone(), server.ranges.clone());
        let partial = server.partial();
        tokio::spawn(async move {
            while let Ok((connection, _)) = listener.accept().await {
                let behaviour = behaviour.lock().unwrap().clone();
                tokio::spawn(answer(connection, data.clone(), behaviour, ranges.clone(), partial.clone()));
            }
        });
        server
    }

    fn behave(&self, behaviour: Behaviour) {
        *self.behaviour.lock().unwrap() = behaviour;
    }

    fn destination(&self) -> PathBuf {
        self.folder.path().join("models/model.gguf")
    }

    fn partial(&self) -> PathBuf {
        self.folder.path().join("models/model.gguf.part")
    }

    /// Leaves what an earlier download would have.
    fn keep(&self, partial: &[u8]) {
        std::fs::create_dir_all(self.partial().parent().unwrap()).unwrap();
        std::fs::write(self.partial(), partial).unwrap();
    }

    fn checksum(&self) -> String {
        Sha256::digest(&*self.data).iter().map(|byte| format!("{byte:02x}")).collect()
    }

    async fn download(&self) -> Result<(), DownloadError> {
        self.download_with(&self.checksum(), &CancellationToken::new(), |_| {}).await
    }

    async fn download_with(
        &self,
        sha256: &str,
        cancel: &CancellationToken,
        progress: impl Fn(f64) + Send,
    ) -> Result<(), DownloadError> {
        let source = Source { url: &self.url, bytes: self.data.len() as u64, sha256 };
        tokio::time::timeout(Duration::from_secs(20), download(&source, &self.destination(), cancel, progress)).await.unwrap()
    }

    fn asked(&self) -> Vec<Option<String>> {
        std::mem::take(&mut self.ranges.lock().unwrap())
    }

    fn assert_installed(&self) {
        assert!(std::fs::read(self.destination()).unwrap() == *self.data, "the installed file is wrong");
        assert!(!self.partial().exists());
        std::fs::remove_file(self.destination()).unwrap();
    }

    fn assert_nothing_left(&self) {
        assert!(!self.destination().exists() && !self.partial().exists());
    }
}

async fn answer(
    mut connection: TcpStream,
    data: Arc<Vec<u8>>,
    behaviour: Behaviour,
    ranges: Arc<Mutex<Vec<Option<String>>>>,
    partial: PathBuf,
) {
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        request.push(connection.read_u8().await.unwrap());
    }
    let request = String::from_utf8(request).unwrap().to_lowercase();
    let range = request.lines().find_map(|line| line.strip_prefix("range: ")).map(str::to_owned);
    ranges.lock().unwrap().push(range.clone());
    let start = range.and_then(|range| range.strip_prefix("bytes=")?.strip_suffix('-')?.parse().ok());
    if let Some(content) = behaviour.rewrites_partial {
        std::fs::write(partial, content).unwrap();
    }
    let part = start.filter(|_| !behaviour.ignores_range);
    let status = behaviour.status.unwrap_or(if part.is_some() { 206 } else { 200 });
    let mut body = data[part.unwrap_or(0)..].to_vec();
    body.resize(body.len() + behaviour.surplus, 0);
    let mut head = format!("HTTP/1.1 {status} Status\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    if let Some(start) = part {
        let correct = format!("bytes {start}-{}/{}", data.len() - 1, data.len());
        head += &format!("Content-Range: {}\r\n", behaviour.content_range.unwrap_or(correct));
    }
    // The client may hang up at any time, for example when it is cancelled.
    if connection.write_all(format!("{head}\r\n").as_bytes()).await.is_err() {
        return;
    }
    for piece in body.chunks(16 << 10) {
        if connection.write_all(piece).await.is_err() {
            return;
        }
        if let Some(pause) = behaviour.pause {
            tokio::time::sleep(pause).await;
        }
    }
}

#[tokio::test]
async fn a_model_is_downloaded_and_its_progress_reported() {
    let server = Server::new(4 * SIZE).await;
    let shown = Mutex::new(Vec::new());
    server.download_with(&server.checksum(), &CancellationToken::new(), |share| shown.lock().unwrap().push(share)).await.unwrap();
    server.assert_installed();
    let shown = shown.into_inner().unwrap();
    assert!(shown.len() > 10 && shown.is_sorted_by(|a, b| a < b), "{shown:?}");
    assert_eq!((shown[0], shown[shown.len() - 1]), (0.0, 0.99));
}

#[tokio::test]
async fn an_interrupted_download_goes_on() {
    let server = Server::new(SIZE).await;
    server.keep(&server.data[..300_000]);
    server.download().await.unwrap();
    assert_eq!(server.asked(), [Some("bytes=300000-".into())]);
    server.assert_installed();
}

#[tokio::test]
async fn a_complete_partial_file_is_checked_and_used() {
    let server = Server::new(SIZE).await;
    server.keep(&server.data);
    server.download().await.unwrap();
    assert!(server.asked().is_empty());
    server.assert_installed();

    let mut corrupt = server.data.to_vec();
    corrupt[0] ^= 0xff;
    server.keep(&corrupt);
    server.download().await.unwrap();
    assert_eq!(server.asked(), [None], "it starts from the beginning");
    server.assert_installed();
}

#[tokio::test]
async fn another_part_than_asked_for_is_refused() {
    let server = Server::new(SIZE).await;
    let last = SIZE - 1;
    for header in [
        format!("bytes 1000-5/{SIZE}"),
        format!("bytes 1000-{last}/{}", SIZE + 1),
        format!("bytes 1010-{last}/{SIZE}"),
        format!("bytes 1000-garbage/{SIZE}"),
        format!("items 1000-{last}/{SIZE}"),
    ] {
        server.keep(&server.data[..1000]);
        server.behave(Behaviour { content_range: Some(header.clone()), ..Behaviour::default() });
        assert!(matches!(server.download().await, Err(DownloadError::WrongPart)), "{header}");
        server.assert_nothing_left();
    }
    server.keep(&server.data[..1000]);
    server.behave(Behaviour { content_range: Some(format!("Bytes 1000-{last}/{SIZE}")), ..Behaviour::default() });
    server.download().await.unwrap();
    server.assert_installed();
}

#[tokio::test]
async fn a_server_without_ranges_sends_the_whole_file() {
    let server = Server::new(SIZE).await;
    server.keep(&server.data[..1000]);
    server.behave(Behaviour { ignores_range: true, ..Behaviour::default() });
    server.download().await.unwrap();
    server.assert_installed();
}

#[tokio::test]
async fn a_partial_file_that_changes_meanwhile_is_not_used() {
    let server = Server::new(SIZE).await;
    let rewritten = |content: Vec<u8>| Behaviour { rewrites_partial: Some(content), ..Behaviour::default() };

    server.keep(&server.data[..1000]);
    server.behave(rewritten(server.data[..500].to_vec()));
    assert!(matches!(server.download().await, Err(DownloadError::WrongPart)));
    server.assert_nothing_left();

    server.keep(&server.data[..1000]);
    server.behave(rewritten(vec![0xaa; 1000]));
    assert!(matches!(server.download().await, Err(DownloadError::Checksum)));
    server.assert_nothing_left();
}

#[tokio::test]
async fn a_wrong_file_is_not_installed() {
    let server = Server::new(SIZE).await;
    let wrong = server.download_with(&"0".repeat(64), &CancellationToken::new(), |_| {}).await;
    assert!(matches!(wrong, Err(DownloadError::Checksum)));
    server.assert_nothing_left();

    server.behave(Behaviour { surplus: 64 << 20, ..Behaviour::default() });
    assert!(matches!(server.download().await, Err(DownloadError::Checksum)));
    server.assert_nothing_left();
}

#[tokio::test]
async fn a_server_error_keeps_what_can_still_be_used() {
    let server = Server::new(SIZE).await;
    let status = |status| Behaviour { status: Some(status), ..Behaviour::default() };

    server.keep(&server.data[..1000]);
    server.behave(status(503));
    assert!(matches!(server.download().await, Err(DownloadError::Status(503))));
    assert_eq!(std::fs::read(server.partial()).unwrap(), &server.data[..1000]);

    server.behave(status(416));
    assert!(matches!(server.download().await, Err(DownloadError::Status(416))));
    server.assert_nothing_left();
}

#[tokio::test]
async fn a_stopped_download_can_go_on_later() {
    let server = Server::new(4 * SIZE).await;
    server.behave(Behaviour { pause: Some(Duration::from_millis(1)), ..Behaviour::default() });
    let cancel = CancellationToken::new();
    let stop_at_some_point = |share: f64| {
        if share >= 0.1 {
            cancel.cancel();
        }
    };
    let stopped = server.download_with(&server.checksum(), &cancel, stop_at_some_point).await;
    assert!(matches!(stopped, Err(DownloadError::Cancelled)), "{stopped:?}");
    assert!(!server.destination().exists());
    let kept = std::fs::metadata(server.partial()).unwrap().len();
    assert!(kept >= 400_000 && kept < 4 * SIZE as u64, "{kept}");
    server.asked();

    server.behave(Behaviour::default());
    server.download().await.unwrap();
    assert_eq!(server.asked(), [Some(format!("bytes={kept}-"))]);
    server.assert_installed();
}

#[tokio::test]
async fn a_download_stopped_before_it_starts_does_nothing() {
    let server = Server::new(SIZE).await;
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert!(matches!(server.download_with("", &cancel, |_| {}).await, Err(DownloadError::Cancelled)));
    assert!(server.asked().is_empty());
    server.assert_nothing_left();
}
