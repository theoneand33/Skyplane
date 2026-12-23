//! Choosing and downloading a voice model.

mod progress;

use super::Bar;
use super::agents::select;
use crate::look::{self, kit, primary, quiet, secondary, strong};
use crate::setup::{Download, SetupOrder};
pub(super) use progress::{Progress, percent, track};
use rune::{El, col, row};

/// What is beside the menu in the settings: the name on one side, the progress and a button on the other.
const OTHERS: f32 = 246.0;

pub(super) fn menu(bar: &Bar, menus: &mut Vec<El>) -> El {
    let names: Vec<_> = bar.setup.voices.iter().map(|voice| voice.name).collect();
    let chosen = bar.setup.voice();
    let menu = select(bar, "voice".into(), "Voice model", &names, chosen.map(|voice| voice.name), |bar, name| {
        let id = bar.setup.voices.iter().find(|voice| voice.name == name).map(|voice| voice.id);
        if let Some(id) = id {
            bar.set_up(SetupOrder::UseVoice(id));
        }
    });
    let details: Vec<_> = bar.setup.voices.iter().map(|voice| Some(format!("{} · {}", voice.badge, voice.size))).collect();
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

/// The voice model in the settings.
pub(super) fn setting(bar: &Bar, menus: &mut Vec<El>, is_still: bool) -> El {
    let is_ready = bar.setup.has_voice();
    let mut entry = row()
        .w_full()
        .h(38.0)
        .gap(10.0)
        .items_center()
        .child(
            col()
                .w(96.0)
                .gap(1.0)
                .child(strong("Voice", 12.5))
                .child(quiet(if is_ready { "On this computer" } else { "Not installed" }, 12.0)),
        )
        .child(menu(bar, menus))
        .child(look::space());
    let mut error = None;
    match &bar.setup.download {
        Download::Running(share) => {
            entry = entry
                .child(col().items_center().gap(4.0).child(quiet(percent(*share), 12.0)).child(track(bar, 36.0, is_still)))
                .child(cancel())
        }
        _ if is_ready => entry = entry.child(quiet("Ready", 12.0)),
        Download::Failed(message) => {
            error = Some(problem(message));
            entry = entry.child(download());
        }
        Download::None => entry = entry.child(download()),
    }
    col().w_full().gap(4.0).child(entry).children(error)
}
