//! Choosing who turns speech into text, and getting it ready.

mod progress;
mod service;

use super::Bar;
use super::agents::select;
use crate::look::{self, kit, primary, quiet, secondary, strong};
use crate::setup::{Download, SetupOrder, VoiceKind};
pub(super) use progress::{Progress, percent, track};
use rune::{El, col, row};
pub(super) use service::{REMOVING, form, key_id, service_model};

/// What is beside the menu in the settings: the name on one side, the progress and a button on the other.
const OTHERS: f32 = 246.0;

pub(super) fn menu(bar: &Bar, menus: &mut Vec<El>) -> El {
    let names: Vec<_> = bar.setup.voices.iter().map(|voice| voice.name.as_str()).collect();
    let chosen = bar.setup.voice();
    let menu = select(bar, "voice".into(), "Voice", &names, chosen.map(|voice| voice.name.as_str()), |bar, name| {
        let id = bar.setup.voices.iter().find(|voice| voice.name == name).map(|voice| voice.id);
        if let Some(id) = id {
            bar.set_up(SetupOrder::UseVoice(id));
        }
    });
    let detail = |kind: &VoiceKind| match kind {
        VoiceKind::Model { badge, size, .. } => format!("{badge} · {size}"),
        VoiceKind::Superwhisper { .. } => "The one you have installed".into(),
        VoiceKind::Service(service) if service.is_own => "Your own server or another service".into(),
        VoiceKind::Service(_) => "Online, with your API key".into(),
    };
    let details: Vec<_> = bar.setup.voices.iter().map(|voice| Some(detail(&voice.kind))).collect();
    menu.details(&details).width((bar.page_content() - OTHERS).min(250.0)).build(&kit(), menus)
}

pub(super) fn download() -> El {
    primary("download", "Download").on_press(|bar: &mut Bar| bar.set_up(SetupOrder::Download))
}

pub(super) fn cancel() -> El {
    secondary("cancel-download", "Cancel").on_press(|bar: &mut Bar| bar.set_up(SetupOrder::CancelDownload))
}

pub(super) fn problem(message: &str) -> El {
    quiet(message, 12.0).key("problem").color(look::WARNING).wrap()
}

/// The voice in the settings.
pub(super) fn setting(bar: &Bar, menus: &mut Vec<El>, is_still: bool) -> El {
    let Some(chosen) = bar.setup.voice() else { return look::space() };
    let is_ready = chosen.is_ready;
    let state = match &chosen.kind {
        VoiceKind::Service(_) if is_ready => "Connected",
        VoiceKind::Service(_) if bar.setup.voice_connecting => "Checking",
        VoiceKind::Service(_) => "Not connected",
        _ if is_ready => "Installed",
        _ => "Not installed",
    };
    let is_model = matches!(chosen.kind, VoiceKind::Model { .. });
    let mut entry = row()
        .w_full()
        .h(38.0)
        .gap(10.0)
        .items_center()
        .child(col().w(96.0).gap(1.0).child(strong("Voice", 12.5)).child(quiet(state, 12.0)))
        .child(menu(bar, menus))
        .child(look::space());
    let mut error = None;
    match &bar.setup.download {
        Download::Running(share) => {
            entry = entry
                .child(col().items_center().gap(4.0).child(quiet(percent(*share), 12.0)).child(track(bar, 36.0, is_still)))
                .child(cancel())
        }
        _ if is_ready => {}
        Download::Failed(message) => {
            error = Some(problem(message));
            entry = entry.child(download());
        }
        Download::None if is_model => entry = entry.child(download()),
        Download::None => {}
    }
    let destination = quiet(bar.setup.destination(), 12.0).key("destination").wrap();
    col().w_full().gap(6.0).child(entry).children(error).child(destination).children(form(bar))
}
