//! The first-run setup: an agent, then access to the desktop, then a voice.

use super::parts::{problem, scroll};
use super::{Bar, PAGE_PADDING, agents, handle, shortcuts, voice};
use crate::look::{enabled, heading, line, link, primary, quiet, reachable, round, secondary, space, strong, white};
use crate::setup::{Download, SetupOrder, SetupView, VoiceKind};
use crate::{icons, look, mark};
use cg_core::assistant::Order;
use cg_core::hotkey::Hotkey;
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

/// How far the user has got with it.
#[derive(Default)]
pub(super) struct FirstRun {
    pub step: Step,
    /// They prefer to set up an agent rather than use one that was found.
    manual: bool,
    /// The voice was downloaded while they watched, and the picture has not told them so yet.
    voice_ready: bool,
    ready_pending: bool,
}

impl FirstRun {
    /// `is_shown` if the page is open and has the size `area`.
    pub(super) fn setup_changed(&mut self, before: &SetupView, now: &SetupView, is_shown: bool, area: (f32, f32)) {
        let was_loading = matches!(before.download, Download::Running(_)) && before.is_same_voice(now);
        let has_arrived = !before.has_voice() && now.has_voice() && matches!(now.download, Download::None);
        let is_seen = is_shown && self.step == Step::Voice && has_picture(area) && now.active().is_some();
        if !self.voice_ready && was_loading && has_arrived && is_seen {
            (self.voice_ready, self.ready_pending) = (true, true);
        }
        // A provider that has just been connected answers the first step.
        let id = |setup: &SetupView| setup.active().map(|agent| agent.id.clone());
        let is_connected = before.connecting.is_some() && now.connecting.is_none() && id(now).is_some() && id(now) != id(before);
        if is_connected && self.step == Step::Agent {
            self.step = Step::Access;
        }
    }
}

impl Bar {
    /// Whether everything is there that Skyplane needs.
    fn is_set_up(&self) -> bool {
        self.setup.active().is_some() && self.setup.has_voice()
    }

    fn finish(&mut self) {
        self.set_up(SetupOrder::Finish);
        self.order(Order::Close);
    }
}

pub(super) fn view(bar: &Bar, area: (f32, f32), menus: &mut Vec<El>, is_still: bool) -> El {
    let steps = STEPS.map(|(step, name)| {
        let is_shown = bar.first_run.step == step;
        let is_open = step == Step::Agent || bar.setup.active().is_some();
        let tab = reachable(row())
            .key(name)
            .role("tab")
            .a11y_selected(is_shown)
            .focus_selected(is_shown)
            .label(name)
            .h(26.0)
            .px(12.0)
            .radius(13.0)
            .center()
            .fill(white(if is_shown { 0.14 } else { 0.0 }))
            .child(text(name).font(look::style(12.0, 500.0)).color(white(match (is_shown, is_open) {
                (true, _) => 1.0,
                (false, true) => 0.6,
                (false, false) => 0.35,
            })));
        if is_open { tab.on_press(move |bar: &mut Bar| bar.first_run.step = step) } else { tab.disabled(true) }
    });
    let leave =
        bar.is_set_up().then(|| round("collapse", &icons::CHEVRON_DOWN, "Start using Skyplane", None).on_press(Bar::finish));
    let header = handle(bar, row().key("grip"), area)
        .w_full()
        .h(30.0)
        .gap(9.0)
        .items_center()
        .child(canvas(mark::still(20.0, white(1.0))).size(20.0, 20.0))
        .child(strong("Skyplane", 14.0))
        .child(space())
        .child(row().gap(2.0).role("tablist").label("Steps").focus_group().children(steps))
        .children(leave);
    // Each step is a page of its own, so nothing of one lives on in another.
    let page = col().key(format!("{:?}", bar.first_run.step)).w_full().h_full().padding(PAGE_PADDING).gap(14.0).child(header);
    match bar.first_run.step {
        Step::Agent => page.children(agent(bar, menus)),
        Step::Access => page.children(access(bar)),
        Step::Voice => page.child(voice_step(bar, area, menus, is_still)),
    }
}

fn agent(bar: &Bar, menus: &mut Vec<El>) -> Vec<El> {
    let found = match &bar.setup.detected {
        None if !bar.first_run.manual => {
            return vec![
                heading("Looking for your agent", "Checking the agents on this computer."),
                space(),
                row().w_full().child(configure()),
            ];
        }
        Some(found) if !found.is_empty() && !bar.first_run.manual => found,
        detected => {
            let back = detected
                .as_ref()
                .is_some_and(|found| !found.is_empty())
                .then(|| link("detected", "Back to the detected agents").on_press(|bar: &mut Bar| bar.first_run.manual = false));
            return vec![
                row().w_full().items_center().child(strong("Set up your agent", 16.0)).child(space()).children(back),
                scroll("agents", agents::list(bar, menus)),
                agents::footer(bar),
            ];
        }
    };
    let (title, detail) = if found.len() == 1 {
        ("Compatible agent detected", "It is already signed in. Skyplane uses it as it is.")
    } else {
        ("Compatible agents detected", "They are already signed in. Skyplane uses them as they are.")
    };
    let rows = found.iter().flat_map(|agent| [detected(agent), line()]);
    vec![heading(title, detail), scroll("detected-agents", col().w_full().children(rows)), row().w_full().child(configure())]
}

fn configure() -> El {
    link("manual", "Configure manually").on_press(|bar: &mut Bar| bar.first_run.manual = true)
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
                .child(quiet(agent.default_model.clone(), 12.0).wrap()),
        )
        .child(primary(&format!("use-{}", agent.id), &format!("Use {}", agent.title)).on_press(move |bar: &mut Bar| {
            bar.set_up(SetupOrder::UseAgent { id: id.clone(), model: model.clone() });
            bar.first_run.step = Step::Access;
        }))
}

fn access(bar: &Bar) -> Vec<El> {
    let item = |symbol, title: &str, detail: El| {
        row()
            .w_full()
            .gap(13.0)
            .items_center()
            .child(el().size(34.0, 34.0).radius(17.0).center().fill(white(0.08)).child(icon(symbol, 16.0).color(white(1.0))))
            .child(col().grow(1.0).min_w(0.0).gap(2.0).child(strong(title, 13.0)).child(detail))
    };
    let plain = |content: String| quiet(content, 12.0).wrap();
    let hint = shortcuts::talk_hint(bar);
    // The hint names the keys for the voice. Listed again, they would take a line that the page has no room for.
    let others = bar.setup.shortcuts.iter().filter(|shortcut| shortcut.works() && shortcut.key != Hotkey::Voice);
    let others: Vec<_> = others.map(|shortcut| format!("{}: {}", shortcut.name, shortcut.keys)).collect();
    let none = (hint.is_none() && others.is_empty()).then(|| plain(crate::words::NO_SHORTCUTS.into()));
    let others = (!others.is_empty()).then(|| plain(others.join("   ")));
    let shortcuts = col().w_full().gap(2.0).children(hint).children(others).children(none);
    let is_sharing = bar.is_sharing();
    let allow = if is_sharing {
        quiet("Allowed", 12.5)
    } else {
        secondary("allow-screen", "Try it now").on_press(|bar: &mut Bar| bar.order(Order::ShareScreen(None)))
    };
    let screen = bar.problem().map_or_else(|| plain(crate::words::who_asks(bar.setup.model())), problem);
    let content = [
        heading("You decide what it sees", "Nothing is shared until you say so."),
        item(&icons::SCREEN, "Screen and input", screen),
        item(&icons::MIC, "Microphone", plain(format!("It is on only while you talk. {}", bar.setup.destination()))),
        item(&icons::KEYBOARD, "Shortcuts", shortcuts),
    ];
    vec![
        scroll("permissions", col().w_full().gap(14.0).children(content)),
        row()
            .w_full()
            .gap(12.0)
            .items_center()
            .child(allow)
            .child(space())
            .child(primary("continue", "Continue").on_press(|bar: &mut Bar| bar.first_run.step = Step::Voice)),
    ]
}

fn has_picture(area: (f32, f32)) -> bool {
    area.1 > 330.0
}

fn picture(bar: &Bar, is_still: bool) -> El {
    let picture = canvas(mark::still(74.0, white(1.0))).size(74.0, 74.0).key(if bar.first_run.voice_ready {
        "voice-ready"
    } else {
        "voice-picture"
    });
    if !bar.first_run.ready_pending {
        return picture.transition(rune::Transition::none());
    }
    let fade = rune::Effect::opacity(0.8);
    let insertion = if is_still { fade } else { rune::Effect::scale(0.95).combined(fade) };
    picture
        .origin(0.5, 0.5)
        .transition(rune::Transition { insertion, ..rune::Transition::identity() })
        .transition_motion(look::entrance(0.2), rune::Spring::NONE)
        .on_mount(|bar: &mut Bar, tx| {
            bar.first_run.ready_pending = false;
            tx.live_only();
        })
}

fn voice_step(bar: &Bar, area: (f32, f32), menus: &mut Vec<El>, is_still: bool) -> El {
    let Some(chosen) = bar.setup.voice() else { return el() };
    let is_ready = chosen.is_ready;
    let destination = || quiet(chosen.kind.destination(), 13.0).key("destination").wrap();
    let (short_name, badge, size) = match chosen.kind {
        VoiceKind::Model { short_name, badge, size } => (short_name, badge, size),
        VoiceKind::Superwhisper { .. } | VoiceKind::Service(_) => {
            return other_voice(chosen.name.clone(), destination(), is_ready, voice::menu(bar, menus), voice::form(bar));
        }
    };
    let detail = match &bar.setup.download {
        Download::Running(share) => col()
            .items_center()
            .gap(4.0)
            .child(quiet(format!("Downloading {} · {}", short_name, voice::percent(*share)), 13.0))
            .child(voice::track(bar, 160.0, is_still)),
        _ if is_ready => col().items_center().gap(2.0).child(quiet(format!("{short_name} is ready."), 13.0)).child(destination()),
        Download::Failed(message) => problem(message),
        Download::None => col().items_center().gap(2.0).child(quiet(format!("{badge} ({size})"), 13.0)).child(destination()),
    };
    let action = match bar.setup.download {
        Download::Running(_) => voice::cancel(),
        _ if is_ready => primary("start", "Start using Skyplane").on_press(Bar::finish),
        _ => voice::download(),
    };
    // Without room for it the mark is what can go.
    let picture = has_picture(area).then(|| picture(bar, is_still));
    col()
        .w_full()
        .grow(1.0)
        .gap(8.0)
        .items_center()
        .child(el().grow(1.0).center().children(picture))
        .child(strong(chosen.name.clone(), 21.0))
        .child(detail)
        .child(el().h(6.0))
        .child(row().gap(10.0).items_center().child(voice::menu(bar, menus)).child(action))
}

/// A speech service or Superwhisper. Its form needs the room of the picture.
fn other_voice(name: String, destination: El, is_ready: bool, menu: El, form: Option<El>) -> El {
    let start = enabled(primary("start", "Start using Skyplane"), is_ready, Bar::finish);
    let content = col().w_full().gap(14.0).child(col().w_full().gap(6.0).child(strong(name, 21.0)).child(destination));
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(14.0)
        .child(scroll("voice-service", content.children(form)))
        .child(row().w_full().gap(10.0).items_center().child(menu).child(space()).child(start))
}
