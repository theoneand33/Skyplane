//! Which applications automation must stay out of, and which ones send things to other people.

use crate::text::{contains_term, fold_words};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppClass {
    /// Holds secrets or asks for a password or a permission: nothing may act on it.
    Credentials,
    /// Runs commands: it may be opened and read, but gets no input.
    Terminal,
    /// Changes the system: it may be opened and read, but gets no input.
    SystemSettings,
    Mail,
    Chat,
    /// Shows files, so Delete means the selected file and not a character.
    Files,
    Ordinary,
}

/// Classifies an application by what the system calls it, such as a desktop file id, a window class, a bundle id
/// or the name of an `.exe` file, and by its display name.
pub fn classify(app_id: &str, app_name: &str) -> AppClass {
    let words = fold_words(&format!("{app_id} {app_name}"));
    // Ids join words differently ("org.kde.kwalletd6", "KWalletManager"), so names long enough to
    // be unmistakable match anywhere and short ones only as a whole word.
    let is = |parts: &[&str], whole: &[&str]| parts.iter().any(|p| words.contains(p)) || contains_term(&words, whole);
    if is(CREDENTIAL_PARTS, CREDENTIAL_WORDS) {
        AppClass::Credentials
    } else if is(TERMINAL_PARTS, TERMINAL_WORDS) {
        AppClass::Terminal
    } else if is(SETTINGS_PARTS, SETTINGS_WORDS) {
        AppClass::SystemSettings
    } else if is(MAIL_PARTS, MAIL_WORDS) {
        AppClass::Mail
    } else if is(CHAT_PARTS, CHAT_WORDS) {
        AppClass::Chat
    } else if is(FILE_PARTS, FILE_WORDS) {
        AppClass::Files
    } else {
        AppClass::Ordinary
    }
}

/// Whether what the application shows has to stay private. That is more than what [`classify`] keeps input out of.
pub fn holds_secrets(app_id: &str, app_name: &str) -> bool {
    let (id, name) = (app_id.to_lowercase(), app_name.to_lowercase());
    classify(&id, &name) == AppClass::Credentials || PRIVATE_PARTS.iter().any(|part| id.contains(part) || name.contains(part))
}

/// Applications for codes and wallets, and the lock screen.
const PRIVATE_PARTS: &[&str] = &["roboform", "authy", "ledger", "metamask", "trezor", "exodus", "screensaver"];
const CREDENTIAL_PARTS: &[&str] = &[
    // KDE Wallet and the Secret Service prompts
    "kwallet",
    "ksecretd",
    "secretprompter",
    "gnome keyring",
    "seahorse",
    "gnome world secrets",
    "gcr prompter",
    // Authentication and permission prompts, and the lock screen
    "polkit",
    "policykit",
    "pinentry",
    "askpass",
    "kscreenlocker",
    "xdg desktop portal",
    "impl portal desktop",
    "share picker",
    // The name that Skyplane's extension gives to the prompts and the lock screen of GNOME Shell
    "systemprompt",
    // The same of macOS
    "securityagent",
    "loginwindow",
    "usernotificationcenter",
    "coreauthui",
    "localauthentication",
    "authorizationhost",
    // The same of Windows, and its warning about unknown programs
    "credentialuibroker",
    "logonui",
    "lockapp",
    "windows security",
    "sechealthui",
    "securityhealth",
    "smartscreen",
    // Password managers
    "keepass",
    "1password",
    "onepassword",
    "bitwarden",
    "lastpass",
    "dashlane",
    "enpass",
    "nordpass",
    "protonpass",
    "proton pass",
    "password",
    "contrasena",
    "keychain",
    "authenticator",
];
const CREDENTIAL_WORDS: &[&str] = &[
    // The question of Windows whether a program may change the computer
    "consent",
];
const TERMINAL_PARTS: &[&str] = &[
    "konsole",
    "yakuake",
    "terminal",
    "terminator",
    "alacritty",
    "wezterm",
    "ghostty",
    "tilix",
    "ptyxis",
    "waveterm",
    "termius",
    "xterm",
    "urxvt",
    "rxvt",
    "gnome console",
    "cosmicterm",
    "terminology",
    "blackbox",
    "iterm",
    "powershell",
    "command prompt",
    "openconsole",
    "conhost",
    "mintty",
    "git bash",
    "conemu",
    "cmder",
];
const TERMINAL_WORDS: &[&str] =
    &["foot", "footclient", "kitty", "kgx", "warp", "hyper", "tabby", "rio", "st 256color", "guake", "cmd", "pwsh", "wsl"];
const SETTINGS_PARTS: &[&str] = &[
    "systemsettings",
    "system settings",
    // System Settings of macOS has kept this id
    "systempreferences",
    "system preferences",
    "kcmshell",
    "gnome control center",
    "mate control center",
    "budgie control center",
    "org gnome settings",
    "cosmicsettings",
    "cosmic settings",
    "xfce4 settings",
    "cinnamon settings",
    "elementary settings",
    "switchboard",
    "lxqt config",
    // Windows: Settings, and the tools that change more than it does
    "immersivecontrolpanel",
    "control panel",
    "registry editor",
    "task manager",
    "taskmgr",
    "management console",
    "system configuration",
    "configuracion del sistema",
    "administrador de tareas",
    "panel de control",
    "ajustes del sistema",
    "preferencias del sistema",
];
const SETTINGS_WORDS: &[&str] = &["regedit", "mmc", "msconfig"];
const MAIL_PARTS: &[&str] =
    &["thunderbird", "betterbird", "kmail", "mailspring", "claws mail", "protonmail", "proton mail", "tutanota", "outlook"];
const MAIL_WORDS: &[&str] = &["mail", "email", "evolution", "geary", "correo", "tuta", "olk"];
const CHAT_PARTS: &[&str] = &[
    "slack",
    "discord",
    "vesktop",
    "telegram",
    "whatsapp",
    "zapzap",
    "neochat",
    "konversation",
    "mattermost",
    "signal desktop",
    "mobilesms",
];
const CHAT_WORDS: &[&str] = &["signal", "element", "teams", "messages"];
const FILE_PARTS: &[&str] =
    &["dolphin", "nautilus", "org gnome files", "thunar", "pcmanfm", "krusader", "plasmashell", "cosmicfiles", "xfdesktop"];
const FILE_WORDS: &[&str] = &["nemo", "caja", "files", "finder", "explorer"];
