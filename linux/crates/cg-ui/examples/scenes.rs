//! The bar in every state, with made-up data. For one picture:
//! `cargo run -p cg-ui --example scenes -- --scene composer --snap composer.png --scale 2`

#[path = "../tests/ui/fixtures.rs"]
mod fixtures;

use cg_core::assistant::{Page, View};
use cg_ui::bar::{self, Bar, Part};
use cg_ui::setup::{AgentStatus, SetupView, Update};
use rune::{AppSpec, Color, Cx, El, col, el};
use tokio::sync::mpsc;

/// Orders go nowhere: a scene only changes by what the bar does itself.
fn scene(view: View, setup: SetupView) -> Bar {
    Bar::new(Part::Whole, view, setup, mpsc::unbounded_channel().0, mpsc::unbounded_channel().0)
}

/// The bar above something like a desktop: half dark, half light.
fn view(bar: &Bar, cx: &mut Cx<Bar>) -> El {
    let half = |light: f32| el().w_full().grow(1.0).fill(Color { r: light, g: light, b: light * 1.1, a: 1.0 });
    let desktop = col().absolute(0.0, 0.0).w_full().h_full().child(half(0.55)).child(half(0.03));
    el().w_full().h_full().child(desktop).child(bar::view(bar, cx))
}

fn main() {
    rune::run(AppSpec::<Bar> {
        scenes: &[
            ("launcher", |bar| *bar = scene(View::default(), fixtures::setup())),
            ("minimal", |bar| *bar = scene(View::default(), SetupView { minimal: true, ..fixtures::setup() })),
            ("listening", |bar| *bar = scene(fixtures::listening(), fixtures::setup())),
            ("working", |bar| *bar = scene(fixtures::working(), fixtures::setup())),
            ("sharing", |bar| *bar = scene(View { watches: Vec::new(), ..fixtures::watching() }, fixtures::setup())),
            ("watching", |bar| *bar = scene(fixtures::watching(), fixtures::setup())),
            ("confirming", |bar| *bar = scene(fixtures::confirming(), fixtures::setup())),
            ("replying", |bar| *bar = scene(fixtures::replying(), fixtures::setup())),
            ("cut-off", |bar| *bar = scene(fixtures::cut_off(None), fixtures::setup())),
            ("composer-cut-off", |bar| *bar = scene(fixtures::cut_off(Some(Page::Composer)), fixtures::setup())),
            ("failed", |bar| *bar = scene(fixtures::failed(None, true), fixtures::setup())),
            ("composer-failed", |bar| *bar = scene(fixtures::failed(Some(Page::Composer), true), fixtures::setup())),
            ("asking", |bar| *bar = scene(fixtures::asking_for_the_screen(None), fixtures::setup())),
            ("composer", |bar| *bar = scene(fixtures::on(Page::Composer), fixtures::setup())),
            ("composer-pinned", |bar| *bar = scene(fixtures::answered("At two.".into()), fixtures::pinned())),
            ("consent", |bar| {
                *bar = scene(fixtures::asking_for_the_screen(Some(Page::Composer)), fixtures::setup());
            }),
            ("composer-listening", |bar| {
                *bar = scene(View { page: Some(Page::Composer), ..fixtures::listening() }, fixtures::setup());
            }),
            ("composer-working", |bar| {
                *bar = scene(View { page: Some(Page::Composer), ..fixtures::working() }, fixtures::setup());
            }),
            ("page-confirming", |bar| {
                *bar = scene(View { page: Some(Page::Composer), ..fixtures::confirming() }, fixtures::setup());
            }),
            ("composer-answer", |bar| {
                let reply = "The meeting with Robin is at 14:30 in room 4. You have an hour before it starts.";
                *bar = scene(fixtures::answered(reply.into()), fixtures::setup());
            }),
            ("more-steps", |bar| *bar = scene(fixtures::asking_for_steps(), fixtures::setup())),
            ("page-more-steps", |bar| {
                *bar = scene(View { page: Some(Page::Composer), ..fixtures::asking_for_steps() }, fixtures::setup());
            }),
            ("confirming-long", |bar| *bar = scene(fixtures::asking_to(fixtures::long(40)), fixtures::setup())),
            ("agent", |bar| *bar = scene(fixtures::on(Page::Agent), fixtures::setup())),
            ("general", |bar| *bar = scene(fixtures::on(Page::General), fixtures::setup())),
            ("update-ready", |bar| {
                let update = Update::Ready { version: "0.2.0".into(), note: None };
                *bar = scene(fixtures::on(Page::General), SetupView { update, ..fixtures::setup() });
            }),
            ("update-asking", |bar| {
                let note = Some("After the restart, macOS asks for the permissions again.");
                let update = Update::Ready { version: "0.2.0".into(), note };
                let setup = SetupView { update, installs_updates: false, ..fixtures::setup() };
                *bar = scene(fixtures::on(Page::General), setup);
            }),
            ("screens", |bar| {
                *bar = scene(fixtures::on(Page::General), fixtures::setup());
                bar.show_screens(vec!["eDP-1".into(), "DP-2".into()]);
            }),
            ("unclear", |bar| {
                let mut setup = fixtures::setup();
                setup.agents[2].status = AgentStatus::Unclear;
                setup.message = Some("OpenCode could not be checked: The command took too long".into());
                *bar = scene(fixtures::on(Page::Agent), setup);
            }),
            ("access", |bar| *bar = scene(fixtures::on(Page::Access), fixtures::setup())),
            ("paused-apps", |bar| *bar = scene(fixtures::on(Page::Access), fixtures::with_paused_apps())),
            ("access-taken", |bar| {
                let problem = "Super+L is taken by the desktop or another program. Choose other keys.".to_owned();
                *bar = scene(fixtures::on(Page::Access), SetupView { shortcut_problem: Some(problem), ..fixtures::setup() });
            }),
            ("access-superwhisper", |bar| {
                *bar = scene(fixtures::on(Page::Access), fixtures::with_voice("superwhisper", true));
            }),
            ("access-key", |bar| *bar = scene(fixtures::on(Page::Access), fixtures::with_voice("openai", false))),
            ("access-refused", |bar| {
                let mut setup = fixtures::with_voice("openai", false);
                setup.voice_problem = Some("OpenAI does not accept the API key. Check it in Settings → Access.".into());
                *bar = scene(fixtures::on(Page::Access), setup);
            }),
            ("access-service", |bar| *bar = scene(fixtures::on(Page::Access), fixtures::with_voice("groq", true))),
            ("access-other", |bar| *bar = scene(fixtures::on(Page::Access), fixtures::with_voice("other", false))),
            ("unheard", |bar| *bar = scene(fixtures::unheard(), fixtures::setup())),
            ("page-unheard", |bar| {
                *bar = scene(View { page: Some(Page::Composer), ..fixtures::unheard() }, fixtures::setup());
            }),
            ("memory", |bar| *bar = scene(fixtures::on(Page::Memory), fixtures::setup())),
            ("forgotten", |bar| {
                let mut setup = fixtures::setup();
                setup.forgotten = vec![setup.notes.remove(1)];
                *bar = scene(fixtures::on(Page::Memory), setup);
            }),
            ("history", |bar| *bar = scene(fixtures::on(Page::History), fixtures::setup())),
            ("history-empty", |bar| *bar = scene(fixtures::on(Page::History), fixtures::fresh())),
            ("welcome", |bar| *bar = scene(fixtures::on(Page::Welcome), fixtures::fresh())),
            ("welcome-key", |bar| *bar = scene(fixtures::on(Page::Welcome), fixtures::with_voice("openai", false))),
        ],
        ..AppSpec::new("Skyplane", (760.0, 460.0), || scene(View::default(), fixtures::setup()), view)
    });
}
