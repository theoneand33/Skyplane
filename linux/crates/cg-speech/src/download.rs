//! Downloads a large file, such as a voice model. An interrupted download keeps its `.part` file and goes on from there
//! next time. Nothing is installed unless its checksum is right.

use crate::models::Source;
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// A connection that sends nothing for this long is given up.
const STALLED: Duration = Duration::from_secs(60);

#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    #[error("The download was stopped.")]
    Cancelled,
    #[error("Download failed. Try again.")]
    Status(u16),
    /// The server sent another part of the file than asked for.
    #[error("Download failed. Try again.")]
    WrongPart,
    #[error("Download failed. Check your connection and try again.")]
    Connection(#[from] reqwest::Error),
    #[error("The download could not be saved: {0}")]
    Disk(#[from] io::Error),
    #[error("The download has the wrong checksum. Try again.")]
    Checksum,
}

/// Downloads `source` to `destination`. `progress` gets a share from 0 to 0.99, at most once per percent.
pub async fn download(
    source: &Source<'_>,
    destination: &Path,
    cancel: &CancellationToken,
    progress: impl Fn(f64) + Send,
) -> Result<(), DownloadError> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(DownloadError::Cancelled),
        done = install(source, destination, progress) => done,
    }
}

async fn install(source: &Source<'_>, destination: &Path, progress: impl Fn(f64) + Send) -> Result<(), DownloadError> {
    if let Some(folder) = destination.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut partial = destination.as_os_str().to_owned();
    partial.push(".part");
    let partial = PathBuf::from(partial);

    let mut kept = fs::metadata(&partial).map_or(0, |file| file.len());
    if kept > source.bytes || (kept == source.bytes && !is_intact(&partial, source).await?) {
        fs::remove_file(&partial)?;
        kept = 0;
    }
    if kept < source.bytes {
        fetch(source, &partial, kept, progress).await?;
        if !is_intact(&partial, source).await? {
            fs::remove_file(&partial)?;
            return Err(DownloadError::Checksum);
        }
    }
    Ok(fs::rename(&partial, destination)?)
}

/// Adds the file's bytes from `kept` on to `partial`.
async fn fetch(source: &Source<'_>, partial: &Path, kept: u64, progress: impl Fn(f64)) -> Result<(), DownloadError> {
    let client = reqwest::Client::builder().connect_timeout(Duration::from_secs(15)).read_timeout(STALLED).build()?;
    let mut request = client.get(source.url);
    if kept > 0 {
        request = request.header("Range", format!("bytes={kept}-"));
    }
    let mut response = request.send().await?;
    let status = response.status().as_u16();
    let (mut file, mut size) = match status {
        206 => {
            let expected = format!("bytes {kept}-{}/{}", source.bytes - 1, source.bytes);
            let part = response.headers().get("Content-Range").and_then(|part| part.to_str().ok()).unwrap_or_default();
            let file = OpenOptions::new().append(true).open(partial)?;
            if kept == 0 || !part.trim().eq_ignore_ascii_case(&expected) || file.metadata()?.len() != kept {
                fs::remove_file(partial)?;
                return Err(DownloadError::WrongPart);
            }
            (file, kept)
        }
        200..300 => (File::create(partial)?, 0),
        _ => {
            if status == 416 && kept > 0 {
                fs::remove_file(partial)?;
            }
            return Err(DownloadError::Status(status));
        }
    };
    let mut shown = None;
    loop {
        let percent = (size * 100 / source.bytes).min(99);
        if shown < Some(percent) {
            shown = Some(percent);
            progress(percent as f64 / 100.0);
        }
        let Some(chunk) = response.chunk().await? else { break };
        file.write_all(&chunk)?;
        size += chunk.len() as u64;
        // More than the file has can never be right, and would fill the disk.
        if size > source.bytes {
            break;
        }
    }
    Ok(file.sync_all()?)
}

async fn is_intact(file: &Path, source: &Source<'_>) -> Result<bool, DownloadError> {
    let (file, expected) = (file.to_owned(), source.sha256.to_owned());
    let digest = tokio::task::spawn_blocking(move || digest(&file)).await.map_err(io::Error::other)??;
    Ok(digest == expected)
}

fn digest(file: &Path) -> io::Result<String> {
    let (mut file, mut hasher, mut buffer) = (File::open(file)?, Sha256::new(), vec![0; 1 << 20]);
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect()),
            length => hasher.update(&buffer[..length]),
        }
    }
}
