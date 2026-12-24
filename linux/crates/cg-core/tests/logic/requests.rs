use cg_core::capabilities::{AuthMode, ProviderCapabilities, ProviderHealth};
use cg_core::desktop_request::{
    Amount, DesktopRequest, Openable, Opening, Scrolling, Shortcut, Way, Website, is_unfinished, opens_first, parse, website,
};
use cg_core::key_chord::{KeyChord, Modifier};
use cg_core::onboarding::{AgentStep, CatalogEntry, agent_step};
use cg_core::ports::ProviderError;

#[test]
fn searches_on_the_page_keep_the_query_as_it_was_said() {
    for (said, query) in [
        ("busca la palabra Swift en esta página", "Swift"),
        ("busca \"API Key\" en la página", "API Key"),
        ("por favor encuentra Parakeet en esta página", "Parakeet"),
        ("find the word Skyplane on this page", "Skyplane"),
        ("search this page for Parakeet", "Parakeet"),
        ("look for Metal on this page", "Metal"),
    ] {
        assert_eq!(parse(said), Some(DesktopRequest::FindInPage { query: query.into() }), "{said}");
    }
}

#[test]
fn single_shortcuts_run_without_a_model() {
    use Shortcut::*;
    for (said, shortcut) in [
        ("nueva pestaña", NewTab),
        ("new tab", NewTab),
        ("cierra esta pestaña", CloseTab),
        ("close tab", CloseTab),
        ("recarga la página", Reload),
        ("reload page", Reload),
        ("barra de direcciones", AddressBar),
        ("ve atrás", GoBack),
        ("go forward", GoForward),
        ("guarda", Save),
        ("zoom in a bit", ZoomIn),
        ("zoom out", ZoomOut),
        ("aleja un poco", ZoomOut),
        ("Could you please undo?", Undo),
        ("undo the last change", Undo),
    ] {
        assert_eq!(parse(said), Some(DesktopRequest::Shortcut(shortcut)), "{said}");
    }
}

#[test]
fn the_last_step_of_skyplane_is_not_the_last_change_of_the_application() {
    for said in [
        "Hey, could you please undo that?",
        "undo your last step",
        "Take that back.",
        "deshaz eso",
        "Deshaz lo último que hiciste",
    ] {
        assert_eq!(parse(said), Some(DesktopRequest::UndoStep), "{said}");
    }
    for said in ["don't undo that", "undo that and write hello", "undo that send"] {
        assert_eq!(parse(said), None, "{said}");
    }
}

#[test]
fn keys_are_pressed_by_their_names() {
    use Modifier::*;
    for (said, modifiers, key) in [
        ("press ctrl+shift+T", &[Ctrl, Shift][..], "t"),
        ("Hey, could you please press Control C?", &[Ctrl], "c"),
        ("press command K", &[Modifier::MAIN], "k"),
        ("hit Alt F4", &[Alt], "f4"),
        ("press windows left", &[Meta], "left"),
        ("press ctrl page down", &[Ctrl], "pagedown"),
        ("press Enter", &[], "return"),
        ("press the down arrow", &[], "down"),
        ("press F5", &[], "f5"),
        ("press the space bar", &[], "space"),
        ("press the delete key", &[], if cfg!(target_os = "macos") { "backspace" } else { "delete" }),
        ("press the forward delete key", &[], "delete"),
        ("press the K key", &[], "k"),
        ("pulsa Intro", &[], "return"),
        ("presiona control mayúsculas T", &[Ctrl, Shift], "t"),
        ("pulsa la tecla inicio", &[], "home"),
    ] {
        let chord = KeyChord { key: key.into(), modifiers: modifiers.iter().copied().collect() };
        assert_eq!(parse(said), Some(DesktopRequest::Press(chord)), "{said}");
    }
}

#[test]
fn suprimir_is_a_clear_key_except_on_a_mac() {
    let delete = DesktopRequest::Press(KeyChord { key: "delete".into(), modifiers: [].into() });
    assert_eq!(parse("pulsa la tecla suprimir"), (!cfg!(target_os = "macos")).then_some(delete));
}

#[test]
fn keys_that_are_not_clear_go_to_the_model() {
    for said in [
        // As likely a button
        "press delete",
        "press back",
        "press down",
        "press 5",
        "press Save",
        "press option B",
        "press the button",
        // No key, or no whole one
        "press ctrl",
        "press a key",
        "press any key",
        "press ctrl hyperspace",
        "press F13",
        "press ctrl /",
        "pulsa control ñ",
        // More than one press
        "press enter twice",
        "press ctrl c and ctrl v",
        "press ctrl a, then press delete",
        "press and hold shift",
        "press enter when it is done",
        "don't press enter",
    ] {
        assert_eq!(parse(said), None, "{said}");
    }
}

#[test]
fn a_click_keeps_the_name_as_it_was_said() {
    for (said, label) in [
        ("click Save", "Save"),
        ("Click on the \"Export as PDF\" button.", "the \"Export as PDF\" button"),
        ("could you please tap Next?", "Next"),
        ("Hey Skyplane, click Save", "Save"),
        ("Sky plane, click Save", "Save"),
        ("Hey Sky-Plane, click Save", "Save"),
        ("haz clic en Guardar", "Guardar"),
        ("Oye, haz click en el botón Añadir", "el botón Añadir"),
    ] {
        assert_eq!(parse(said), Some(DesktopRequest::Click { label: label.into() }), "{said}");
    }
}

#[test]
fn scrolling_has_a_direction_and_an_amount() {
    let by = |way, amount| Scrolling::By { way, amount };
    let again = |amount, is_back| Scrolling::Again { amount, is_back };
    for (said, scrolling) in [
        ("scroll down", by(Way::Down, Amount::Half)),
        ("scroll down some more", by(Way::Down, Amount::Half)),
        ("scroll down again", by(Way::Down, Amount::Half)),
        ("scroll further up", by(Way::Up, Amount::Half)),
        ("page down", by(Way::Down, Amount::Page)),
        ("Scroll up, please", by(Way::Up, Amount::Half)),
        ("desplázate hacia abajo", by(Way::Down, Amount::Half)),
        ("scroll down a bit", by(Way::Down, Amount::Bit)),
        ("Scroll down just a tiny bit.", by(Way::Down, Amount::Tiny)),
        ("scroll a tiny bit down", by(Way::Down, Amount::Tiny)),
        ("could you scroll up a little more", by(Way::Up, Amount::Bit)),
        ("haz scroll hacia arriba un poquito", by(Way::Up, Amount::Tiny)),
        ("scroll a page down", by(Way::Down, Amount::Page)),
        ("baja una página", by(Way::Down, Amount::Page)),
        ("scroll to the right", by(Way::Right, Amount::Half)),
        ("scroll left a bit", by(Way::Left, Amount::Bit)),
        ("scroll to the bottom", Scrolling::ToEnd(Way::Down)),
        ("scroll all the way up", Scrolling::ToEnd(Way::Up)),
        ("keep scrolling", Scrolling::On(None)),
        ("sigue bajando", Scrolling::On(Some(Way::Down))),
        ("more", again(None, false)),
        ("a bit more", again(Some(Amount::Bit), false)),
        ("too far", again(Some(Amount::Bit), true)),
    ] {
        assert_eq!(parse(said), Some(DesktopRequest::Scroll(scrolling)), "{said}");
    }
}

fn opening(said: &str) -> Option<(Openable, bool)> {
    match parse(said)? {
        DesktopRequest::Open(Opening { what, goes_on }) => Some((what, goes_on)),
        other => panic!("{said}: {other:?}"),
    }
}

#[test]
fn something_to_open_keeps_its_name() {
    let named = |name: &str| Openable::Named(name.into());
    let site = |name| Openable::Website(website(name).unwrap());
    let address = |name: &str, url: &str| Openable::Website(Website { name: name.into(), url: url.into() });
    for (said, what) in [
        ("open Firefox", named("Firefox")),
        ("Hey Skyplane, could you open up Visual Studio Code?", named("Visual Studio Code")),
        ("Ábreme Spotify, por favor", named("Spotify")),
        ("quiero que abras Spotify", named("Spotify")),
        ("open the app Dolphin", named("the app Dolphin")),
        ("open system settings", named("system settings")),
        ("open YouTube", named("YouTube")),
        ("switch to Dolphin", Openable::App("Dolphin".into())),
        ("cambia a Dolphin", Openable::App("Dolphin".into())),
        ("go to github.com", site("GitHub")),
        ("open https://www.youtube.com/", site("YouTube")),
        ("ve a Gmail", site("Gmail")),
        // An application can have such a name.
        ("open draw.io", named("draw.io")),
        ("go to example.com", address("example.com", "https://example.com")),
        ("Visit www.Example.museum, please.", address("www.example.museum", "https://www.Example.museum")),
        ("go to github.com/theoneand33/Skyplane", address("github.com", "https://github.com/theoneand33/Skyplane")),
        ("open HTTP://example.md:8080/a?b=C#d", address("example.md", "http://example.md:8080/a?b=C#d")),
    ] {
        assert_eq!(opening(said), Some((what, false)), "{said}");
    }
}

#[test]
fn something_can_be_opened_before_the_model_goes_on() {
    for said in [
        "open Firefox and search for cats",
        "Open Firefox, then go to example.com",
        "open Firefox and then search for cats and dogs",
        "open Firefox and search for the weather",
        "open Firefox and search for the best pictures of cats",
        "open Firefox and search for the last train to London",
        "abre Firefox y busca gatos",
        "abre Firefox y luego ve a github.com",
        "abre Firefox y busca el tiempo",
        "abre Firefox y busca las noticias",
    ] {
        assert_eq!(opening(said), Some((Openable::Named("Firefox".into()), true)), "{said}");
    }
}

#[test]
fn an_opening_that_is_not_clear_goes_to_the_model() {
    for said in [
        "open settings",
        "open the settings",
        "abre la configuración",
        "open Terminal",
        "open Mail, no, wait",
        "open Mail no wait",
        "open Mail, actually Calendar",
        "open Notes and paste this",
        "open Notes and write down the address",
        "open Notes and write a summary",
        "open Firefox and search for this",
        "open Firefox and search for that",
        "open Firefox and search for the title",
        "open Firefox and search for the selected text",
        "open Firefox and search for the errors",
        "open Firefox and search for the second link",
        "open Firefox and search for the last email",
        "open Firefox and search for the same thing",
        "open Firefox and search for the weather on this page",
        "open Firefox and search for cats, no, dogs",
        "open Firefox and search for cats in five minutes",
        "abre Firefox y busca eso",
        "abre Firefox y busca el título",
        "abre Firefox y busca el texto seleccionado",
        "abre Firefox y busca las direcciones",
        "abre Firefox y busca el último correo",
        "abre Firefox y busca la primera imagen",
        "abre Firefox y busca los siguientes enlaces",
        "don't open Firefox",
        "no abras Firefox",
        "quiero que no abras Firefox",
        "if it rains open Firefox",
        "open Firefox; close Spotify",
        "open Firefox and Spotify",
        "go to Downloads",
        "go to setup.sh",
        "open https://",
        "go to https://user:secret@example.com",
        "go to example.com/a b",
        "go to example.com and click the first link",
        "don't go to example.com",
        "go to notes.md",
        // Not finished
        "open",
        "open Mail,",
        "open Visual Studio...",
        "open Firefox and",
        "open Firefox and search for",
        "go to",
    ] {
        assert_eq!(parse(said), None, "{said}");
    }
}

#[test]
fn an_application_is_clear_once_the_second_step_begins() {
    let firefox = || Some(Openable::Named("Firefox".into()));
    for said in [
        "open Firefox and search",
        "Open Firefox and search for",
        "could you open Firefox and then go to",
        "open Firefox, then play",
        "open Firefox and search for cats",
        "abre Firefox y busca",
    ] {
        assert_eq!(opens_first(said), firefox(), "{said}");
    }
    assert!(matches!(opens_first("go to YouTube and search for"), Some(Openable::Website(_))));
}

#[test]
fn an_application_waits_while_the_window_in_front_can_matter() {
    for said in [
        "open Firefox",
        "open Firefox and",
        "open Firefox, then",
        "open Firefox and sea",
        "open Notes and paste",
        "open Notes and paste this",
        "open Notes and write",
        "open Firefox and search for this",
        "open Firefox and search for cats, no, don't",
        "don't open Firefox and search for",
        "when I am back open Firefox and search for",
        "search for cats and open Firefox",
        "open the settings and search for",
    ] {
        assert_eq!(opens_first(said), None, "{said}");
    }
}

#[test]
fn a_sentence_that_breaks_off_is_unfinished() {
    for said in ["open Firefox and", "search for", "write a mail to the", "open Mail,", "Open Visual Studio...", "busca el"] {
        assert!(is_unfinished(said), "{said}");
    }
    for said in ["open Firefox", "summarise this page.", "what is this for you?", "Band"] {
        assert!(!is_unfinished(said), "{said}");
    }
}

#[test]
fn anything_unclear_goes_to_the_model() {
    for said in [
        "click it",
        "click here",
        "haz clic ahí",
        "don't click Save",
        "click Save, then click Bold",
        "click Save and close the window",
        "double click Save",
        "scroll down until you see the total",
        "scroll down to the total",
        "scroll up and down",
        "scroll",
        "busca eso en esta página",
        "don't zoom in yet",
        "zoom in and click on the chart",
        "acerca de este proyecto",
        "make bigger",
        "envía el correo",
        "borra el archivo",
        "copy that; new tab",
        "",
    ] {
        assert_eq!(parse(said), None, "{said}");
    }
}

fn health(id: &str, available: bool, models: &[&str]) -> ProviderHealth {
    let capabilities = ProviderCapabilities {
        provider_id: id.into(),
        display_name: id.into(),
        auth_mode: AuthMode::SubscriptionCli,
        supports_images: true,
        supports_cancellation: true,
        default_model: models.first().copied().unwrap_or_default().into(),
        available_models: models.iter().map(|m| (*m).into()).collect(),
        notes: String::new(),
    };
    let state = if available { Ok("Signed in".into()) } else { Err(ProviderError::UserFacing("Sign in first".into())) };
    ProviderHealth::new(capabilities, state)
}

#[test]
fn onboarding_offers_the_agents_that_are_signed_in() {
    let entry = |id: &str| CatalogEntry { id: id.into(), title: id.to_uppercase(), models: vec!["fallback".into()] };
    let catalog = [entry("codex"), entry("claude"), entry("opencode")];
    let healths = [health("opencode", true, &[]), health("claude", false, &["sonnet"]), health("codex", true, &["sol", "luna"])];

    assert_eq!(agent_step(None, &catalog, false), AgentStep::Checking);
    let AgentStep::Detected(agents) = agent_step(Some(&healths), &catalog, false) else { panic!() };
    let found: Vec<_> = agents.iter().map(|a| (a.id.as_str(), a.default_model.as_str())).collect();
    assert_eq!(found, [("codex", "sol"), ("opencode", "fallback")]);
    assert_eq!(agent_step(Some(&healths), &catalog, true), AgentStep::Manual);
    assert_eq!(agent_step(Some(&healths[1..2]), &catalog, false), AgentStep::Manual);
}
