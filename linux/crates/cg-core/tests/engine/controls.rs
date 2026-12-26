//! What is asked of the desktop itself: what plays, the volume and the window in front.

use crate::support::*;
use cg_core::desktop_control::{DesktopControl, MediaControl, WindowChange};
use cg_core::engine::TurnEnd;
use cg_core::models::{ActionOutcome, DesktopActionKind as Kind, ScreenFrame};

fn silent() -> Model {
    Model::answering(|_| panic!("the model was asked"))
}

fn asked(world: &World) -> Vec<DesktopControl> {
    world.desktop.executed.lock().unwrap().iter().filter_map(|(action, _)| action.control).collect()
}

#[tokio::test(start_paused = true)]
async fn the_desktop_is_asked_without_the_model() {
    for (said, control) in [
        ("Pause the music, please", DesktopControl::Media(MediaControl::Pause)),
        ("sube el volumen", DesktopControl::Media(MediaControl::VolumeUp)),
        ("mute", DesktopControl::Media(MediaControl::Mute)),
        ("maximize this window", DesktopControl::Window(WindowChange::Maximize)),
    ] {
        let (world, result) = world(silent()).can(|_| true).run(said).await;
        assert_eq!((result.end, asked(&world)), (TurnEnd::Succeeded, vec![control]), "{said}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_window_with_input_that_is_not_allowed_can_still_be_changed() {
    let terminal = in_app("Konsole", "org.kde.konsole");
    let (world, result) = world(silent()).can(|_| true).showing(terminal).run("maximize this window").await;
    assert_eq!((result.end, world.desktop.kinds()), (TurnEnd::Succeeded, vec![Kind::Control]));
}

#[tokio::test(start_paused = true)]
async fn closing_a_window_waits_for_a_yes() {
    for approved in [true, false] {
        let world = world(silent()).can(|_| true).start();
        let turn = world.submit("close this window");
        let pending = world.confirmation().await;
        assert!(world.desktop.kinds().is_empty(), "it has to ask first");
        world.engine.respond_to_confirmation(&pending.id, approved);
        let end = if approved { TurnEnd::Succeeded } else { TurnEnd::Failed };
        assert_eq!((turn.await.unwrap().end, world.desktop.kinds().len()), (end, usize::from(approved)));
    }
}

#[tokio::test(start_paused = true)]
async fn what_the_desktop_is_not_certain_of_goes_to_the_model() {
    let (world, _) = world(Model::script(vec![done(vec![])])).run("pause the music").await;
    assert_eq!((world.model.calls(), world.desktop.kinds()), (1, vec![]));
}

#[tokio::test(start_paused = true)]
async fn mute_in_a_call_can_mean_the_microphone() {
    let titled = |title: &str| ScreenFrame { window_title: title.into(), ..in_app("Firefox", "org.mozilla.firefox") };
    for screen in [in_app("Discord", "com.discordapp.Discord"), titled("Meet - abc-defg-hij")] {
        for said in ["mute", "unmute"] {
            let setup = world(Model::script(vec![done(vec![])])).can(|_| true).showing(screen.clone());
            let (world, _) = setup.run(said).await;
            assert_eq!((world.model.calls(), world.desktop.kinds()), (1, vec![]), "{said}");
        }
        let (world, _) = world(silent()).can(|_| true).showing(screen).run("volume down").await;
        assert_eq!(asked(&world), [DesktopControl::Media(MediaControl::VolumeDown)]);
    }
}

#[tokio::test(start_paused = true)]
async fn the_model_takes_over_when_the_desktop_did_not_do_it() {
    let refuse = |action: &cg_core::models::DesktopAction| match action.kind {
        Kind::Control => Ok(ActionOutcome { safe_to_replan: true, ..ActionOutcome::failure(action, "it refused") }),
        _ => Ok(ActionOutcome::success(action, "ok")),
    };
    let (world, result) = world(Model::script(vec![done(vec![])])).can(|_| true).outcome(refuse).run("next song").await;
    assert_eq!((world.model.calls(), result.end), (1, TurnEnd::Succeeded));
    let contexts = world.model.contexts.lock().unwrap();
    assert_eq!(contexts[0].previous_outcomes[0].detail, "it refused");
}
