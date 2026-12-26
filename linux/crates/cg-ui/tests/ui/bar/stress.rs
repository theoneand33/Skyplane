//! A user who presses anything, in every state that the bar can be asked to show, on any screen.

use super::*;
use cg_core::memory::{LogEntry, LogKind};
use cg_core::models::AssistantState;
use cg_ui::setup::{AgentKind, App, Download, Update};

const STEPS: usize = 30;

/// The same numbers for the same seed, so that a failure can be repeated.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % sides
    }

    fn coin(&mut self) -> bool {
        self.roll(2) == 0
    }

    fn pick<T: Clone>(&mut self, from: &[T]) -> T {
        from[self.roll(from.len())].clone()
    }

    fn text(&mut self) -> String {
        let texts = [
            "Short.",
            "Two lines\nof text, and a\ttab.",
            "Señálame el botón 😀 日本語のとても長い文章がここにあります。",
            "https://example.com/an/address/without/any/space/that/is/longer/than/the/bar/could/ever/be?query=1234567890",
        ];
        match self.roll(6) {
            0 => fixtures::long(12),
            1 => fixtures::long(400),
            _ => self.pick(&texts).to_owned(),
        }
    }

    fn maybe(&mut self) -> Option<String> {
        self.coin().then(|| self.text())
    }

    fn view(&mut self) -> View {
        let pages = [Page::Welcome, Page::Composer, Page::Agent, Page::General, Page::Access, Page::Memory, Page::History];
        let text = self.text();
        let state = match self.roll(6) {
            0 => AssistantState::Idle,
            1 => AssistantState::Listening { partial_transcript: text },
            2 => AssistantState::Verifying,
            3 => AssistantState::Error(text),
            4 => AssistantState::Acting { label: text },
            _ => AssistantState::Idle,
        };
        let kinds = [ActivityKind::Instruction, ActivityKind::Reply, ActivityKind::Action, ActivityKind::Problem];
        let activity = (0..self.pick(&[0, 1, 3, 12])).map(|_| Activity { kind: self.pick(&kinds), text: self.text() }).collect();
        let view = if self.roll(4) == 0 { fixtures::asking_to(self.text()) } else { View { state, ..View::default() } };
        View {
            keyboard_composer_closes: self.roll(2) as u64,
            page: (self.roll(3) > 0).then(|| self.pick(&pages)),
            microphone: self.pick(&[Microphone::Off, Microphone::Starting, Microphone::On]),
            sharing: self.pick(&[SharingState::Off, SharingState::Asking, SharingState::On]),
            remembers_sharing: self.coin(),
            reviews_speech: self.coin(),
            request: self.maybe(),
            notice: self.maybe(),
            unfinished: self.maybe(),
            offers_to_continue: self.coin(),
            offers_to_retry: self.coin(),
            activity,
            ..view
        }
    }

    fn setup(&mut self) -> SetupView {
        let mut setup = if self.coin() { fixtures::setup() } else { fixtures::fresh() };
        let statuses = [
            AgentStatus::Checking,
            AgentStatus::Ready,
            AgentStatus::FromEnvironment,
            AgentStatus::SignedOut,
            AgentStatus::NotInstalled,
            AgentStatus::Unclear,
        ];
        let kinds = [AgentKind::Subscription, AgentKind::Unofficial, AgentKind::Custom, AgentKind::Key, AgentKind::Local];
        for agent in &mut setup.agents {
            agent.status = self.pick(&statuses);
            if self.roll(4) == 0 {
                agent.kind = self.pick(&kinds);
                agent.model = self.text();
                agent.models.insert(0, agent.model.clone());
            }
        }
        let active = self.roll(setup.agents.len() + 1);
        setup.agents.iter_mut().enumerate().for_each(|(at, agent)| agent.active = at == active);
        setup.connecting = self.coin().then(|| self.pick(&setup.agents).id);
        if self.roll(3) == 0 {
            setup.detected = self.coin().then(Vec::new);
        }
        let chosen = self.roll(setup.voices.len() + 1);
        for (at, voice) in setup.voices.iter_mut().enumerate() {
            voice.chosen = at == chosen;
            voice.is_ready = self.coin();
        }
        setup.download = match self.roll(4) {
            0 => Download::Running(self.pick(&[0.0, 0.3, 0.99, 1.0])),
            1 => Download::Failed(self.text()),
            _ => Download::None,
        };
        (setup.voice_connecting, setup.voice_problem, setup.message) = (self.coin(), self.maybe(), self.maybe());
        for at in 0..self.pick(&[0, 0, 2, 20]) {
            let scope = self.pick(&[MemoryScope::Preference, MemoryScope::Global, MemoryScope::Task(1)]);
            setup.notes.push(Note { id: format!("n{at}"), scope, key: self.text(), content: self.text(), updated_at: 0.0 });
        }
        let kinds = [LogKind::Heard, LogKind::Asked, LogKind::Action];
        for id in 100..100 + self.pick(&[0, 2, 20]) {
            let (kind, problem, day) = (self.pick(&kinds), self.maybe(), self.pick(&["Today", "2026-12-01"]).into());
            setup.history.push(LogEntry { id, kind, text: self.text(), app: self.text(), problem, day, time: "14:05".into() });
        }
        setup.history_problem = self.maybe();
        setup.forgotten = setup.notes.iter().take(self.roll(3)).cloned().collect();
        setup.notes.drain(..setup.forgotten.len());
        setup.note_problem = self.maybe();
        for at in 0..self.pick(&[0, 1, 12]) {
            setup.paused_apps.push(App { id: format!("p{at}"), name: self.text() });
            setup.apps.push(App { id: format!("a{at}"), name: self.text() });
        }
        if self.roll(3) == 0 {
            setup.shortcuts.clear();
        }
        setup.position = self.pick(&[
            Position::BottomLeft,
            Position::BottomCenter,
            Position::BottomRight,
            Position::TopCenter,
            Position::Custom { x: 0.0, y: 0.0 },
            Position::Custom { x: 1.0, y: 0.4 },
        ]);
        setup.screen = self.coin().then(|| "DP-2".into());
        setup.minimal = self.roll(3) == 0;
        let version = "0.2.0".to_owned();
        setup.update = match self.roll(8) {
            0 => Update::Unknown,
            1 => Update::Checking,
            2 => Update::Latest,
            3 => Update::Out(version),
            4 => Update::Arriving { version, share: 0.4 },
            5 => {
                Update::Ready { version, note: self.coin().then_some("After the restart, macOS asks for the permissions again.") }
            }
            6 => Update::Installing(version),
            _ => Update::Failed(self.text()),
        };
        setup
    }
}

fn act(screen: &mut Screen, dice: &mut Dice) -> String {
    match dice.roll(12) {
        0 | 1 => {
            let view = dice.view();
            screen.show(view.clone());
            format!("shows {view:?}")
        }
        2 => {
            let setup = dice.setup();
            screen.set_up(setup.clone());
            format!("sets up {setup:?}")
        }
        3 => {
            let key =
                dice.pick(&[Key::Tab, Key::Enter, Key::Text(" ".into()), Key::Escape, Key::Up, Key::Down, Key::Text("é".into())]);
            screen.press(key.clone());
            format!("presses {key:?}")
        }
        4 => {
            let focused = dice.coin();
            screen.runtime.window_focus(focused);
            screen.settle();
            screen.poll();
            format!("has the keys: {focused}")
        }
        5 if screen.has("bar") => {
            let [x, y, w, h] = screen.place();
            let (x, y) = (x + w * dice.pick(&[0.1, 0.5, 0.9]), y + h * dice.pick(&[0.2, 0.5, 0.8]));
            screen.runtime.secondary_down(x, y);
            screen.runtime.secondary_up(x, y);
            screen.settle();
            "presses the other button".into()
        }
        6 if screen.has("bar") => {
            let by = (dice.pick(&[-900.0, -30.0, 0.0, 700.0]), dice.pick(&[-700.0, 0.0, 500.0]));
            screen.drag("bar", by);
            format!("drags the bar by {by:?}")
        }
        _ => {
            let keys: Vec<_> =
                screen.runtime.elements().into_iter().filter(|e| e.focusable && !e.exiting && !e.disabled).collect();
            let keys: Vec<_> = keys.into_iter().filter_map(|element| element.key).filter(|key| screen.has(key)).collect();
            if keys.is_empty() {
                return "finds nothing to press".into();
            }
            let key = dice.pick(&keys);
            screen.click(&key);
            format!("clicks {key}")
        }
    }
}

/// What is wrong with what can be seen.
fn flaw(screen: &Screen, area: (f32, f32)) -> Option<String> {
    if screen.runtime.panic_report().is_some() {
        return Some("it broke".into());
    }
    if !screen.has("bar") {
        return None;
    }
    let [x, y, w, h] = screen.place();
    if x < -0.5 || y < -0.5 || x + w > area.0 + 0.5 || y + h > area.1 + 0.5 {
        return Some(format!("the bar {:?} is not on the screen {area:?}", [x, y, w, h]));
    }
    screen.runtime.elements().into_iter().filter(|element| !element.exiting && element.opacity > 0.0).find_map(|element| {
        let [left, _, width, _] = element.rect;
        let is_beside = left < -0.5 || left + width > area.0 + 0.5;
        let what = element.key.clone().or(element.text.clone()).unwrap_or(element.path);
        if element.focusable && is_beside {
            return Some(format!("{what} at {:?} is not on the screen {area:?}", element.rect));
        }
        (element.text_cut && !element.truncate).then(|| format!("the text of {what} is cut"))
    })
}

fn play(seed: u64) {
    let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let part = dice.pick(&[Part::Whole, Part::Whole, Part::Compact, Part::Page]);
    let area = if part == Part::Page { (620.0, 420.0) } else { dice.pick(&[AREA, (640.0, 480.0), (2560.0, 1400.0)]) };
    let text_scale = dice.pick(&[1.0, 1.0, 1.25, 2.0]);
    let (view, setup) = (dice.view(), dice.setup());
    let mut done = vec![format!("{area:?} text x{text_scale}\nshows {view:?}\nsets up {setup:?}")];
    let mut screen = Screen::of(part, dice.coin(), view, setup);
    screen.runtime.set_viewport(area, 1.0);
    screen.runtime.set_system_text_scale(text_scale);
    screen.settle();
    for step in 0..=STEPS {
        if let Some(flaw) = flaw(&screen, area) {
            panic!("seed {seed}: {flaw}\n{}", done.join("\n"));
        }
        if step < STEPS {
            done.push(act(&mut screen, &mut dice));
        }
    }
}

#[test]
fn whatever_the_user_presses_the_bar_stays_in_order() {
    let number = |name: &str, usual: u64| std::env::var(name).ok().and_then(|text| text.parse().ok()).unwrap_or(usual);
    let first = number("STRESS_FROM", 0);
    for seed in first..first + number("STRESS", 40) {
        play(seed);
    }
}
