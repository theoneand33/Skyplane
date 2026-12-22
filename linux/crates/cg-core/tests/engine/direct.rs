//! Instructions that need no model.

use crate::support::*;
use cg_core::engine::TurnEnd;
use cg_core::models::DesktopActionKind as Kind;

fn silent() -> Model {
    Model::answering(|_| panic!("the model was asked"))
}

#[tokio::test]
async fn a_spoken_shortcut_is_pressed_without_the_model() {
    let (world, result) =
        world(silent()).showing(in_app("Firefox", "org.mozilla.firefox")).run("Oye, nueva pestaña por favor").await;
    assert_eq!(result.end, TurnEnd::Succeeded);
    let pressed = &world.desktop.executed.lock().unwrap()[0].0;
    assert_eq!((pressed.key.as_deref(), pressed.modifiers.as_slice()), (Some("t"), &["ctrl".to_owned()][..]));
}

#[tokio::test]
async fn a_search_on_the_page_types_once_the_field_is_open() {
    let setup = world(silent()).showing(in_app("Firefox", "org.mozilla.firefox"));
    let (world, result) =
        setup.on_action(|_, screen| screen.perceptual_hash ^= 0xFFFF_FFFF).run("Find \"Total due\" on this page").await;
    assert_eq!(result.end, TurnEnd::Succeeded);
    assert_eq!(world.desktop.kinds(), [Kind::PressKey, Kind::TypeText]);
    assert_eq!(world.desktop.executed.lock().unwrap()[1].0.text.as_deref(), Some("Total due"));
}

#[tokio::test]
async fn shortcuts_keep_to_the_safety_rules() {
    let (world, result) = world(silent()).showing(in_app("Konsole", "org.kde.konsole")).run("copy").await;
    assert_eq!(result.end, TurnEnd::Failed);
    assert!(world.desktop.kinds().is_empty(), "Ctrl+C would stop the program in the terminal");
}
