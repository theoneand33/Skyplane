use cg_core::capabilities::{AuthMode, ProviderCapabilities, ProviderHealth};
use cg_core::desktop_control::{DesktopControl, MediaControl, WindowChange};
use cg_core::desktop_request::{
    Amount, DesktopRequest, Openable, Opening, Scrolling, Shortcut, Way, Website, is_unfinished, is_whole, opens_first, parse,
    steps, website,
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
    assert!(matches!(opens_first("go to Gmail and search for"), Some(Openable::Website(_))));
    // The search opens its results.
    assert_eq!(opens_first("go to YouTube and search for"), None);
}

#[test]
fn a_search_on_a_website_is_one_address() {
    let (youtube, google) = ("https://www.youtube.com/results?search_query=", "https://www.google.com/search?q=");
    for (said, url) in [
        ("search YouTube for funny cats", format!("{youtube}funny%20cats")),
        ("Search for funny cats on YouTube.", format!("{youtube}funny%20cats")),
        ("could you look up cats in the snow on YouTube please", format!("{youtube}cats%20in%20the%20snow")),
        ("go to YouTube and search for funny cats", format!("{youtube}funny%20cats")),
        ("open YouTube, then search for funny cats", format!("{youtube}funny%20cats")),
        ("busca gatos en YouTube", format!("{youtube}gatos")),
        ("busca en YouTube gatos", format!("{youtube}gatos")),
        ("abre YouTube y busca canción triste", format!("{youtube}canci%C3%B3n%20triste")),
        ("google R&D tax credit", format!("{google}R%26D%20tax%20credit")),
        ("search for GitHub actions on Google", format!("{google}GitHub%20actions")),
        ("search Google Maps for bakeries", "https://www.google.com/maps/search/?api=1&query=bakeries".into()),
    ] {
        let Some(DesktopRequest::SearchWebsite(found)) = parse(said) else { panic!("{said}") };
        assert_eq!(found.url, url, "{said}");
        assert_eq!(steps(said).map(|steps| steps.len()), Some(1), "{said}");
        assert!(!is_whole(said), "more words can follow: {said}");
    }
}

#[test]
fn a_search_that_is_not_clear_goes_to_the_model() {
    for said in [
        "search for cats",
        "search for GitHub actions",
        "search GitHub actions",
        "search the mails on Gmail for cats",
        "search for this on YouTube",
        "search YouTube for the title",
        "search YouTube for cats and play the first one",
        "search YouTube for cats, no, dogs",
        "search YouTube for lofi music. Subscribe to Lofi Girl",
        "search for cats on YouTube! Subscribe to the first",
        "google the weather? Tell me about it",
        "google cats! Show me one",
        "search YouTube for cats in a new tab",
        "google cats in Firefox",
        "google cats in incognito",
        "search YouTube for cats sorted by date",
        "search YouTube for cats when I am back",
        "don't search YouTube for cats",
        "google it",
        "Google Chrome",
        "Google Earth",
        "google",
        "search for something on YouTube",
        // Not finished
        "search YouTube for",
        "search YouTube for the",
        "search for cats on",
    ] {
        assert!(!matches!(parse(said), Some(DesktopRequest::SearchWebsite(_))), "{said}");
        assert_eq!(steps(said), None, "{said}");
    }
}

#[test]
fn a_change_of_what_plays_or_of_the_window_is_never_one_step_of_several() {
    for said in ["open Firefox, then close this window", "pause the music, then click Save", "press Enter, then volume up"] {
        assert_eq!(steps(said), None, "{said}");
    }
    for said in ["close this window", "mute", "volume up"] {
        assert!(matches!(steps(said).as_deref(), Some([DesktopRequest::Control(_)])), "{said}");
        assert!(!is_whole(said), "more words can follow: {said}");
    }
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

#[test]
fn several_clear_steps_are_told_apart() {
    let click = |label: &str| DesktopRequest::Click { label: label.into() };
    let write = |text: &str| DesktopRequest::Type { text: text.into() };
    let press = |key: &str| DesktopRequest::Press(KeyChord::parse(key, &[]).unwrap());
    let open = |name: &str| DesktopRequest::Open(Opening { what: Openable::Named(name.into()), goes_on: false });
    for (said, wanted) in [
        ("click Save, then click Bold", vec![click("Save"), click("Bold")]),
        ("Click Format. Then click two columns.", vec![click("Format"), click("two columns")]),
        (
            "click the search field, type quarterly report and press enter",
            vec![click("the search field"), write("quarterly report"), press("return")],
        ),
        (
            "click Name, type \"salt and pepper\", then press tab",
            vec![click("Name"), write("salt and pepper"), DesktopRequest::Shortcut(Shortcut::Tab)],
        ),
        ("type \"the end\" and press enter", vec![write("the end"), press("return")]),
        ("type \"wait and press enter\"", vec![write("wait and press enter")]),
        ("click Message and type are you there?", vec![click("Message"), write("are you there?")]),
        ("open Notes and type buy milk", vec![open("Notes"), write("buy milk")]),
        ("select all and press backspace", vec![DesktopRequest::Shortcut(Shortcut::SelectAll), press("backspace")]),
        (
            "find total on this page, then press enter",
            vec![DesktopRequest::Shortcut(Shortcut::Find), write("total"), press("return")],
        ),
        ("haz clic en Archivo y luego haz clic en Guardar", vec![click("Archivo"), click("Guardar")]),
        ("click Save and Close", vec![]),
        ("type hello", vec![write("hello")]),
        ("could you type hello", vec![write("hello")]),
        ("click Save", vec![click("Save")]),
    ] {
        assert_eq!(steps(said).unwrap_or_default(), wanted, "{said}");
    }
}

#[test]
fn an_address_after_an_application_is_not_for_the_default_browser() {
    for said in
        ["open Firefox and go to github.com", "open Firefox, then search YouTube for cats", "open Firefox and open YouTube"]
    {
        let steps = steps(said);
        assert!(!steps.as_ref().is_some_and(|steps| steps.len() > 1), "{said}: {steps:?}");
    }
}

#[test]
fn a_step_that_is_not_clear_leaves_all_of_them_to_the_model() {
    for said in [
        "click Save, then write a poem",
        "click Save, then click it",
        "click Save, then don't click Bold",
        "type a short poem",
        "type today's date",
        "type two sentences on climate change",
        "type hello three times",
        "type yes please",
        "type out Hello World",
        "type hello and send",
        "could you type hello?",
        "can you click Message and type hello world?",
        "type hello! Send",
        "type John's email",
        "type hello question mark",
        "type hello in capitals",
        "type hello instead of goodbye",
        "type everything I said",
        "type hello, send",
        "click Name, type hello and save",
        "teclea hola y envía",
        "type up notes",
        "type in progress",
        "click Message and type hello please",
        "type my address and press enter",
        "type hello in the search field",
        "write hello",
        "click Save, then",
        "click Save, then click Bold if it is there",
        "don't click Save, then click Bold",
        "open Firefox and search for cats, then press enter",
        "open Notes, then click Save, then go to github.com",
        "press enter twice",
        "click Cut and paste it here",
    ] {
        assert_eq!(steps(said), None, "{said}");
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
        takes_small_steps: false,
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

#[test]
fn media_volume_and_windows_are_asked_of_the_desktop() {
    use DesktopControl::{Media, Window};
    for (said, control) in [
        ("pause the music", Media(MediaControl::Pause)),
        ("Hey Skyplane, could you resume the music, please?", Media(MediaControl::Resume)),
        ("Next song.", Media(MediaControl::Next)),
        ("canción anterior", Media(MediaControl::Previous)),
        ("volume up", Media(MediaControl::VolumeUp)),
        ("Baja el volumen, por favor", Media(MediaControl::VolumeDown)),
        ("mute", Media(MediaControl::Mute)),
        ("unmute the sound", Media(MediaControl::Unmute)),
        ("maximize this window", Window(WindowChange::Maximize)),
        ("unmaximize the window", Window(WindowChange::Restore)),
        ("minimiza esta ventana", Window(WindowChange::Minimize)),
        ("close this window", Window(WindowChange::Close)),
    ] {
        assert_eq!(parse(said), Some(DesktopRequest::Control(control)), "{said}");
    }
}

#[test]
fn media_volume_and_windows_that_are_not_clear_go_to_the_model() {
    for said in [
        // Of what?
        "pause",
        "play",
        "next",
        "previous",
        "stop",
        "skip",
        "pause the video",
        "pause the game",
        "pause the download",
        "mute this tab",
        "mute my microphone",
        "mute Anna",
        "turn it up",
        "close it",
        "maximize it",
        "close the dialog",
        "close all windows",
        "close the other window",
        "close the Firefox window",
        // How much, when or what else?
        "volume up a lot",
        "set the volume to 30%",
        "play some music",
        "pause the music in five minutes",
        "don't pause the music",
        "pause the music and dim the screen",
        "next song and volume up",
        "close this window without saving",
        // Not finished
        "close the window...",
        "next song,",
        "make this window full screen",
    ] {
        assert_eq!(parse(said), None, "{said}");
    }
}
