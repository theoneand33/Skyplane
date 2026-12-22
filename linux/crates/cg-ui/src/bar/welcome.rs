//! The first-run setup: an agent, then access to the desktop, then a voice.

use super::settings::scroll;
use super::{Bar, agents, handle, voice};
use crate::look::{heading, line, link, primary, quiet, round, secondary, space, strong, white};
use crate::setup::{Download, SetupOrder};
use crate::{icons, look, mark};
use cg_core::assistant::Order;
use cg_core::onboarding::DetectedAgent;
use rune::{El, canvas, col, el, icon, row, text};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Step {
    #[default]
    Agent,
    Access,
    Voice,
}

const STEPS: [(Step, &str); 3] = [(Step::Agent, "Agent"), (Step::Access, "Access"), (Step::Voice, "Voice")];

impl Bar {
    /// Whether everything is there that Cloudglide needs.
    fn is_set_up(&self) -> bool {
        self.setup.active().is_some() && self.setup.has_voice()
    }

    fn finish(&mut self) {
        self.set_up(SetupOrder::Finish);
        self.order(Order::Close);
    }
}

pub(super) fn view(bar: &Bar, area: (f32, f32), menus: &mut Vec<El>) -> El {
    let steps = STEPS.map(|(step, name)| {
        let is_shown = bar.welcome == step;
        // The steps after the first need an agent.
        let is_open = step == Step::Agent || bar.setup.active().is_some();
        row()
            .key(name)
            .role("tab")
            .label(name)
            .focusable(is_open)
            .h(26.0)
            .px(12.0)
            .radius(13.0)
            .center()
            .fill(white(if is_shown { 0.14 } else { 0.0 }))
            .child(text(name).font(look::style(12.0, 500.0)).color(white(match (is_shown, is_open) {
                (true, _) => 1.0,
                (false, true) => 0.6,
                (false, false) => 0.35,
            })))
            .on_press(move |bar: &mut Bar| {
                if is_open {
                    bar.welcome = step;
                }
            })
    });
    let leave =
        bar.is_set_up().then(|| round("collapse", &icons::CHEVRON_DOWN, "Start using Cloudglide", None).on_press(Bar::finish));
    let header = handle(bar, row().key("grip"), area)
        .w_full()
        .h(30.0)
        .gap(9.0)
        .items_center()
        .child(canvas(mark::still(20.0, white(1.0))).size(20.0, 20.0))
        .child(strong("Cloudglide", 14.0))
        .child(space())
        .child(row().gap(2.0).children(steps))
        .children(leave);
    // Each step is a page of its own, so nothing of one lives on in another.
    let page = col().key(format!("{:?}", bar.welcome)).w_full().h_full().padding(20.0).gap(14.0).child(header);
    match bar.welcome {
        Step::Agent => page.children(agent(bar, menus)),
        Step::Access => page.children(access(bar)),
        Step::Voice => page.child(voice_step(bar, menus)),
    }
}

fn agent(bar: &Bar, menus: &mut Vec<El>) -> Vec<El> {
    let found = match &bar.setup.detected {
        None if !bar.manual => {
            return vec![
                heading("Looking for your agent", "Checking the agents on this computer."),
                space(),
                row().w_full().child(configure()),
            ];
        }
        Some(found) if !found.is_empty() && !bar.manual => found,
        detected => {
            let back = detected
                .as_ref()
                .is_some_and(|found| !found.is_empty())
                .then(|| link("detected", "Back to the detected agents").on_press(|bar: &mut Bar| bar.manual = false));
            return vec![
                row().w_full().items_center().child(strong("Set up your agent", 16.0)).child(space()).children(back),
                scroll("agents", agents::list(bar, menus)),
                agents::footer(bar),
            ];
        }
    };
    let (title, detail) = if found.len() == 1 {
        ("Compatible agent detected", "It is already signed in. Cloudglide uses it as it is.")
    } else {
        ("Compatible agents detected", "They are already signed in. Cloudglide uses them as they are.")
    };
    let rows = found.iter().flat_map(|agent| [detected(agent), line()]);
    vec![heading(title, detail), scroll("detected-agents", col().w_full().children(rows)), row().w_full().child(configure())]
}

fn configure() -> El {
    link("manual", "Configure manually").on_press(|bar: &mut Bar| bar.manual = true)
}

fn detected(agent: &DetectedAgent) -> El {
    let (id, model) = (agent.id.clone(), agent.default_model.clone());
    row()
        .w_full()
        .h(48.0)
        .gap(12.0)
        .items_center()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(strong(agent.title.clone(), 13.5))
                .child(quiet(agent.default_model.clone(), 11.5).truncate()),
        )
        .child(primary(&format!("use-{}", agent.id), &format!("Use {}", agent.title)).on_press(move |bar: &mut Bar| {
            bar.set_up(SetupOrder::UseAgent { id: id.clone(), model: model.clone() });
            bar.welcome = Step::Access;
        }))
}

fn access(bar: &Bar) -> Vec<El> {
    let item = |symbol, title: &str, detail: String| {
        row()
            .w_full()
            .gap(13.0)
            .items_center()
            .child(el().size(34.0, 34.0).radius(17.0).center().fill(white(0.08)).child(icon(symbol, 16.0).color(white(1.0))))
            .child(col().grow(1.0).min_w(0.0).gap(2.0).child(strong(title, 13.0)).child(quiet(detail, 12.0).wrap()))
    };
    let shortcuts = if bar.setup.shortcuts.is_empty() {
        "The desktop granted none. Its own settings can bind a key to “cloudglide press voice”, “press composer” or “press stop”."
            .into()
    } else {
        let entry = |shortcut: &crate::setup::Shortcut| format!("{}: {}", shortcut.name, shortcut.keys);
        bar.setup.shortcuts.iter().map(entry).collect::<Vec<_>>().join("   ")
    };
    let is_sharing = bar.is_sharing();
    let allow = if is_sharing {
        quiet("Allowed", 12.5)
    } else {
        secondary("allow-screen", "Try it now").on_press(|bar: &mut Bar| bar.order(Order::ShareScreen(None)))
    };
    vec![
        heading("You decide what it sees", "Nothing is shared until you say so."),
        item(
            &icons::SCREEN,
            "Screen and input",
            format!("The desktop asks before {} can see the screen or use the mouse and keyboard.", bar.setup.model()),
        ),
        item(&icons::MIC, "Microphone", "It is on only while you talk. Speech is recognized on this computer.".into()),
        item(&icons::KEYBOARD, "Shortcuts", shortcuts),
        space(),
        row()
            .w_full()
            .gap(12.0)
            .items_center()
            .child(allow)
            .child(space())
            .child(primary("continue", "Continue").on_press(|bar: &mut Bar| bar.welcome = Step::Voice)),
    ]
}

fn voice_step(bar: &Bar, menus: &mut Vec<El>) -> El {
    let Some(chosen) = bar.setup.voice() else { return el() };
    let is_ready = chosen.installed;
    let detail = match &bar.setup.download {
        Download::Running(share) => quiet(format!("Downloading {} · {}", chosen.short_name, voice::percent(*share)), 13.0),
        _ if is_ready => quiet(format!("{} is ready on this computer.", chosen.short_name), 13.0),
        Download::Failed(message) => voice::problem(message),
        Download::None => col()
            .items_center()
            .gap(2.0)
            .child(quiet(format!("{} ({})", chosen.badge, chosen.size), 13.0))
            .child(quiet("Required to finish the setup. Audio stays on this computer.", 13.0)),
    };
    let action = match bar.setup.download {
        Download::Running(_) => voice::cancel(),
        _ if is_ready => primary("start", "Start using Cloudglide").on_press(Bar::finish),
        _ => voice::download(),
    };
    col()
        .w_full()
        .grow(1.0)
        .gap(8.0)
        .items_center()
        .child(el().grow(1.0).center().child(canvas(mark::still(74.0, white(1.0))).size(74.0, 74.0)))
        .child(strong(chosen.name, 21.0))
        .child(detail)
        .child(el().h(6.0))
        .child(row().gap(10.0).items_center().child(voice::menu(bar, menus)).child(action))
}
