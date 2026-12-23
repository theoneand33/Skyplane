use cg_core::capabilities::{AuthMode, ProviderCapabilities, ProviderHealth};
use cg_core::desktop_request::{DesktopRequest, Shortcut, parse};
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
        ("Hey, could you please undo that?", Undo),
    ] {
        assert_eq!(parse(said), Some(DesktopRequest::Shortcut(shortcut)), "{said}");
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
fn scrolling_has_a_direction() {
    for (said, delta_y) in [("scroll down", -420.0), ("Scroll up, please", 420.0), ("desplázate hacia abajo", -420.0)] {
        assert_eq!(parse(said), Some(DesktopRequest::Scroll { delta_y }), "{said}");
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
        "keep scrolling",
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
