//! Signing in to the command-line tools. Each tool runs its own sign-in and keeps the credentials.

use super::process::{Running, command};
use super::{Program, claude, codex};
use crate::cli::acp;
use cg_core::ports::ProviderError;
use std::time::Duration;

/// How long the user may take in the browser.
const BROWSER_LIMIT: Duration = Duration::from_secs(240);
/// Terminal has no command of its own that waits for another. macOS asks the user whether Skyplane may
/// control it.
#[cfg(target_os = "macos")]
const TERMINALS: &[(&str, &[&str])] = &[(
    "osascript",
    &[
        "-e",
        "on run words
            set command to \"\"
            repeat with one in words
                set command to command & quoted form of one & \" \"
            end repeat
            tell application \"Terminal\"
                activate
                set shell to do script command
                delay 1
                repeat while busy of shell
                    delay 0.5
                end repeat
            end tell
        end run",
    ],
)];
/// `start` opens the terminal the user prefers, and waits. The second `cmd` closes it at the end, also after a batch
/// file.
#[cfg(windows)]
const TERMINALS: &[(&str, &[&str])] = &[("cmd", &["/d", "/c", "start", "Skyplane: sign in", "/wait", "cmd", "/d", "/c"])];
/// Terminals, and what stands before the command they should run. The desktop's own choice is first.
#[cfg(target_os = "linux")]
const TERMINALS: &[(&str, &[&str])] = &[
    ("xdg-terminal-exec", &[]),
    ("konsole", &["-e"]),
    ("ptyxis", &["--"]),
    ("kgx", &["--"]),
    ("gnome-terminal", &["--"]),
    ("cosmic-term", &["-e"]),
    ("xfce4-terminal", &["-x"]),
    ("foot", &[]),
    ("kitty", &[]),
    ("alacritty", &["-e"]),
    ("ghostty", &["-e"]),
    ("wezterm", &["start", "--"]),
    ("xterm", &["-e"]),
];

/// An agent that belongs to an account of the user.
#[derive(Debug, Clone, Copy)]
pub struct Subscription {
    pub id: &'static str,
    /// What the user knows it by.
    pub name: &'static str,
    pub command: &'static str,
    pub sign_in: &'static [&'static str],
    /// Whether the sign-in asks questions in the terminal. The others open the browser.
    pub needs_terminal: bool,
}

/// In the order in which they are preferred.
pub static SUBSCRIPTIONS: [Subscription; 6] = {
    const fn browser(
        id: &'static str,
        name: &'static str,
        command: &'static str,
        sign_in: &'static [&'static str],
    ) -> Subscription {
        Subscription { id, name, command, sign_in, needs_terminal: false }
    }
    [
        browser(codex::ID, "ChatGPT", "codex", &["login"]),
        browser(claude::ID, "Claude", "claude", &["auth", "login"]),
        Subscription {
            id: acp::OPEN_CODE,
            name: "OpenCode",
            command: "opencode",
            sign_in: &["auth", "login"],
            needs_terminal: true,
        },
        browser(acp::ANTIGRAVITY, "Antigravity", "agy", &["login"]),
        browser(acp::CURSOR, "Cursor", "cursor-agent", &["login"]),
        browser(acp::DEVIN, "Devin", "devin", &["auth", "login"]),
    ]
};

impl Subscription {
    pub fn find(id: &str) -> Option<&'static Self> {
        SUBSCRIPTIONS.iter().find(|subscription| subscription.id == id)
    }

    pub(crate) fn program(&self) -> Program {
        Program(self.command.into())
    }

    pub fn is_installed(&self) -> bool {
        self.program().find().is_ok()
    }

    /// Runs the tool's sign-in to its end. Dropping this stops it.
    ///
    /// A terminal does not say how its command ended, so whether the user is signed in has to be
    /// checked afterwards.
    pub async fn sign_in(&self) -> Result<(), ProviderError> {
        let program = self
            .program()
            .find()
            .map_err(|_| ProviderError::UserFacing(format!("Install the {} command to connect {}.", self.command, self.name)))?;
        let args = self.sign_in.iter().map(|arg| (*arg).to_owned());
        if self.needs_terminal {
            let terminal = TERMINALS.iter().find_map(|(name, before)| Some((Program((*name).into()).find().ok()?, before)));
            let (terminal, before) = terminal.ok_or_else(|| {
                let line = [&[self.command], self.sign_in].concat().join(" ");
                ProviderError::UserFacing(format!("Run {line} in a terminal, then check the agents again."))
            })?;
            let args = before.iter().map(|arg| (*arg).to_owned()).chain([program.to_string_lossy().into_owned()]).chain(args);
            let mut running = Running::start(command(&terminal, &args.collect::<Vec<_>>()))?;
            let _ = running.child().wait().await;
            return Ok(());
        }
        // Its output goes nowhere: the browser it opens would keep a pipe open.
        let mut running = Running::start(command(&program, &args.collect::<Vec<_>>()))?;
        match tokio::time::timeout(BROWSER_LIMIT, running.child().wait()).await {
            Ok(Ok(status)) if status.success() => Ok(()),
            _ => Err(ProviderError::UserFacing("Account not verified. Try reconnecting.".into())),
        }
    }
}
