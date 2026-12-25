//! The volume of the default output, through the program that comes with WirePlumber. Plasma and Hyprland have it
//! wherever PipeWire plays the sound.

use super::MediaError;
use cg_core::desktop_control::MediaControl;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

const OUTPUT: &str = "@DEFAULT_AUDIO_SINK@";
/// As much as a press of the key for it changes in Plasma.
const STEP: f64 = 0.05;
const LIMIT: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
    /// 1 is all of it. Some desktops allow more.
    volume: f64,
    is_muted: bool,
}

pub async fn read() -> Result<Level, MediaError> {
    let answer = wpctl(&["get-volume", OUTPUT]).await.map_err(|error| MediaError::Unchanged(error.to_string()))?;
    level(&answer).ok_or_else(|| MediaError::Unchanged(format!("The volume is not known: {}", answer.trim())))
}

/// From an answer like `Volume: 0.45 [MUTED]`.
fn level(answer: &str) -> Option<Level> {
    let volume = answer.trim().strip_prefix("Volume:")?.split_whitespace().next()?.parse().ok()?;
    Some(Level { volume, is_muted: answer.contains("[MUTED]") })
}

pub async fn control(control: MediaControl) -> Result<String, MediaError> {
    match control {
        MediaControl::Mute => mute(true).await.map(|()| "Muted the sound".into()),
        MediaControl::Unmute => mute(false).await.map(|()| "Unmuted the sound".into()),
        MediaControl::VolumeUp => {
            let now = read().await?;
            // Louder than all of it can only be the user's own choice.
            let volume = (now.volume + STEP).min(now.volume.max(1.0));
            set(volume).await?;
            if now.is_muted {
                // The volume has changed already.
                mute(false).await.map_err(|error| MediaError::Unclear(error.to_string()))?;
            }
            Ok(told(volume))
        }
        _ => {
            let volume = (read().await?.volume - STEP).max(0.0);
            set(volume).await?;
            Ok(told(volume))
        }
    }
}

fn told(volume: f64) -> String {
    format!("The volume is {:.0}% now", volume * 100.0)
}

async fn set(volume: f64) -> Result<(), MediaError> {
    wpctl(&["set-volume", OUTPUT, &format!("{volume:.2}")]).await.map(drop)
}

async fn mute(is_muted: bool) -> Result<(), MediaError> {
    wpctl(&["set-mute", OUTPUT, if is_muted { "1" } else { "0" }]).await.map(drop)
}

async fn wpctl(arguments: &[&str]) -> Result<String, MediaError> {
    let failed = |why: &str| format!("The volume could not be reached: {why}");
    let mut command = Command::new("wpctl");
    // Other languages write numbers with a comma.
    command.args(arguments).env("LC_ALL", "C").stdin(Stdio::null()).kill_on_drop(true);
    let output = tokio::time::timeout(LIMIT, command.output()).await.map_err(|_| MediaError::Unclear(failed("no answer")))?;
    let output = output.map_err(|error| MediaError::Unchanged(failed(&error.to_string())))?;
    if !output.status.success() {
        return Err(MediaError::Unchanged(failed(String::from_utf8_lossy(&output.stderr).trim())));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
