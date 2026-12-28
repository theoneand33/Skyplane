mod entry;

pub use cg_desktop::identity::APP_ID;

use super::{changeable, name};
use crate::folders;
use crate::program;
use crate::settings::SettingsFile;
use crate::setup::ShortcutsSender;
use cg_desktop::hotkeys::{self, Answer, Claims, Edge, Hotkey, Hotkeys, Keys, Wanted};
use cg_desktop::local::{self, LocalDesktop};
use cg_desktop::portal;
use cg_desktop::wayland::connect;
use cg_ui::setup::Shortcut;
use cg_ui::shell::GlobalKeys;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};

/// Without a name the desktop grants no shortcuts. The rest works.
pub async fn prepare() {
    if let Err(error) = program::running().and_then(|program| entry::install(&folders::data(), APP_ID, &program.path)) {
        eprintln!("The entry in the application menu cannot be written: {error}");
    }
    if let Err(error) = portal::register().await {
        eprintln!("{error}");
    }
}

/// The desktop to share, and what lets go of it in the end.
pub fn desktop(
    settings: &Arc<SettingsFile>,
    _: &watch::Receiver<Wanted>,
) -> (LocalDesktop, impl Future<Output = ()> + Send + use<>) {
    let kept = settings.clone();
    let local = LocalDesktop::new(settings.get().restore_token, move |token| {
        kept.change(|settings| settings.restore_token = Some(token.to_owned()));
    });
    let close = local.closer();
    (local, close)
}

/// The compositor gives the bar the keyboard.
pub fn before_keys() {}

pub fn return_focus() {
    // If the desktop refuses, the user clicks on their window.
    tokio::spawn(local::return_focus());
}

/// Follows the shortcuts that the desktop lets Skyplane claim, those of its portal, and those of
/// `skyplane-desktop press` and `release`. No window has to ask for them.
pub fn hotkeys(
    pressed: mpsc::UnboundedSender<(Hotkey, Edge)>,
    shortcuts: ShortcutsSender,
    wanted: watch::Receiver<Wanted>,
) -> (Option<GlobalKeys>, impl Future<Output = ()> + Send) {
    let commands = Keys::new(pressed.clone());
    let from_commands = async move {
        let bus = zbus::Connection::session().await?;
        hotkeys::receive(&bus, commands).await?;
        // It answers for as long as the connection is there.
        std::future::pending::<zbus::Result<()>>().await
    };
    let from_commands = async {
        if let Err(error) = from_commands.await {
            eprintln!("`skyplane-desktop press` will not work: {error}");
        }
    };
    let asked = async {
        let claims = connect().and_then(Claims::connect).unwrap_or_else(|error| {
            eprintln!("Skyplane cannot ask for its own shortcuts: {error}");
            None
        });
        let portal = Keys::new(pressed.clone());
        let from_desktop = async {
            match claims {
                // The keys that the user has bound to the portal's shortcuts work too.
                Some(claims) => {
                    tokio::join!(follow_claims(claims, wanted, Keys::new(pressed), shortcuts), follow_portal(portal, |_| {}));
                }
                None => follow_portal(portal, |granted| shortcuts.send(granted)).await,
            }
        };
        tokio::join!(from_desktop, from_commands);
    };
    (None, asked)
}

async fn follow_claims(claims: Claims, wanted: watch::Receiver<Wanted>, keys: Keys, shortcuts: ShortcutsSender) {
    let show = |answer: Answer| changeable(answer.key, answer.keys, answer.shown, answer.is_granted);
    let answered = |answers: Vec<Answer>| shortcuts.send(answers.into_iter().map(show).collect());
    if let Err(error) = claims.follow(wanted, keys, answered).await {
        eprintln!("The desktop ended the global shortcuts: {error}");
        shortcuts.send(Vec::new());
    }
}

async fn follow_portal(mut keys: Keys, granted: impl Fn(Vec<Shortcut>)) {
    let mut hotkeys = match Hotkeys::bind().await {
        Ok(hotkeys) => hotkeys,
        Err(error) => return eprintln!("The desktop grants no global shortcuts: {error}"),
    };
    let shown =
        hotkeys.triggers.iter().map(|(key, keys)| Shortcut { key: *key, name: name(*key), keys: keys.clone(), choice: None });
    granted(shown.collect());
    hotkeys.follow(&mut keys).await;
    granted(Vec::new());
}
