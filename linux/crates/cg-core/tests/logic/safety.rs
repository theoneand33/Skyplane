use cg_core::desktop_control::{DesktopControl, WindowChange};
use cg_core::key_chord::Modifier;
use cg_core::models::{DesktopAction, DesktopActionKind as Kind};
use cg_core::safety::apps::{AppClass, classify};
use cg_core::safety::{RiskTier, SafetyAssessment, SafetyPolicy, Target, fields};

const HOME: &str = if cfg!(windows) { r"C:\Users\tester" } else { "/home/tester" };

fn assess(action: &DesktopAction, app: (&str, &str), instruction: &str) -> SafetyAssessment {
    let target = Target { app_name: app.0, app_id: app.1, window_title: "Window" };
    SafetyPolicy::new(HOME).assess(action, target, instruction)
}

fn tier(action: &DesktopAction, app: (&str, &str)) -> RiskTier {
    assess(action, app, "").tier
}

fn click(reason: &str) -> DesktopAction {
    DesktopAction { x: Some(10.0), y: Some(10.0), reason: reason.into(), ..DesktopAction::new(Kind::Click) }
}

fn press(key: &str, modifiers: &[&str]) -> DesktopAction {
    let modifiers = modifiers.iter().map(|m| (*m).into()).collect();
    DesktopAction { key: Some(key.into()), modifiers, ..DesktopAction::new(Kind::PressKey) }
}

fn type_text(text: &str) -> DesktopAction {
    DesktopAction { text: Some(text.into()), ..DesktopAction::new(Kind::TypeText) }
}

const FIREFOX: (&str, &str) = ("Firefox", "org.mozilla.firefox");
const KATE: (&str, &str) = ("Kate", "org.kde.kate");
const SLACK: (&str, &str) = ("Slack", "com.slack.Slack");

#[test]
fn nothing_at_all_runs_in_password_and_permission_windows() {
    for app in [
        ("KWalletManager", "org.kde.kwalletmanager5"),
        ("KDE Wallet Service", "org.kde.kwalletd6"),
        ("", "org.kde.ksecretd"),
        ("PolicyKit1 KDE Agent", "org.kde.polkit-kde-authentication-agent-1"),
        ("Portal", "org.freedesktop.impl.portal.desktop.kde"),
        ("Screen Locker", "kscreenlocker_greet"),
        ("Pinentry", "org.gnupg.pinentry-qt"),
        ("KeePassXC", "org.keepassxc.KeePassXC"),
        ("Bitwarden", "com.bitwarden.desktop"),
        ("1Password", "com.onepassword.OnePassword"),
        ("Passwords and Keys", "org.gnome.seahorse.Application"),
        ("Secrets", "org.gnome.World.Secrets"),
        ("", "org.gnome.Shell.SystemPrompt"),
        ("", "hyprpolkitagent"),
        ("", "hyprland-share-picker"),
        ("SecurityAgent", "com.apple.SecurityAgent"),
        ("loginwindow", "com.apple.loginwindow"),
        ("Passwords", "com.apple.Passwords"),
        ("Keychain Access", "com.apple.keychainaccess"),
        ("1Password", "com.1password.1password"),
        ("Consent UI for administrative applications", "consent"),
        ("Credential Manager UI Host", "CredentialUIBroker"),
        ("Windows Security", "Microsoft.SecHealthUI_8wekyb3d8bbwe!SecHealthUI"),
        ("", "LogonUI"),
    ] {
        for kind in Kind::ALL {
            assert_eq!(tier(&DesktopAction::new(kind), app), RiskTier::Forbidden, "{} in {app:?}", kind.as_str());
        }
    }
}

#[test]
fn terminals_and_system_settings_take_no_input() {
    let input = [
        Kind::Click,
        Kind::DoubleClick,
        Kind::RightClick,
        Kind::Drag,
        Kind::DrawPath,
        Kind::Scroll,
        Kind::ScrollTo,
        Kind::TypeText,
        Kind::PressKey,
        Kind::RunScript,
    ];
    for app in [
        ("Konsole", "org.kde.konsole"),
        ("Yakuake", "org.kde.yakuake"),
        ("Alacritty", "Alacritty"),
        ("kitty", "kitty"),
        ("Foot", "foot"),
        ("Ghostty", "com.mitchellh.ghostty"),
        ("GNOME Terminal", "org.gnome.Terminal"),
        ("XTerm", "xterm"),
        ("System Settings", "systemsettings"),
        ("System Settings", "org.kde.systemsettings"),
        ("Settings", "org.gnome.Settings"),
        ("", "com.system76.CosmicTerm"),
        ("", "com.system76.CosmicSettings"),
        ("Settings Manager", "xfce4-settings-manager"),
        ("System Settings", "cinnamon-settings"),
        ("System Settings", "com.apple.systempreferences"),
        ("Terminal", "com.apple.Terminal"),
        ("iTerm2", "com.googlecode.iterm2"),
        ("Terminal", "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"),
        ("Windows Command Processor", "cmd"),
        ("Windows PowerShell", "powershell"),
        ("pwsh", "pwsh"),
        ("Registry Editor", "regedit"),
        ("Task Manager", "Taskmgr"),
        ("Settings", "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"),
    ] {
        for kind in Kind::ALL {
            let forbidden = tier(&DesktopAction::new(kind), app) == RiskTier::Forbidden;
            assert_eq!(forbidden, input.contains(&kind), "{} in {app:?}", kind.as_str());
        }
    }
}

#[test]
fn ordinary_apps_are_not_mistaken_for_protected_ones() {
    for (id, name) in [
        ("org.kde.kate", "Kate"),
        ("com.system76.CosmicEdit", "COSMIC Text Editor"),
        ("org.mozilla.firefox", "Firefox"),
        ("org.kde.okular", "Okular"),
        ("footage-editor", "Footage"),
        ("org.kde.kdenlive", "Kdenlive"),
        ("com.spotify.Client", "Spotify"),
        ("org.libreoffice.LibreOffice.writer", "Writer"),
        ("com.apple.TextEdit", "TextEdit"),
        ("com.apple.Safari", "Safari"),
        ("com.apple.dt.Xcode", "Xcode"),
        ("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", "Notepad"),
        ("msedge", "Microsoft Edge"),
        ("WINWORD", "Microsoft Word"),
    ] {
        assert_eq!(classify(id, name), AppClass::Ordinary, "{id}");
    }
}

#[test]
fn password_managers_cannot_be_opened_either() {
    let open = |name: &str| DesktopAction { app_name: Some(name.into()), ..DesktopAction::new(Kind::OpenApp) };
    assert_eq!(tier(&open("KeePassXC"), KATE), RiskTier::Forbidden);
    assert_eq!(tier(&open("Konsole"), KATE), RiskTier::Reversible, "a terminal may be opened, only not used");
}

#[test]
fn looking_and_ordinary_input_need_no_question() {
    assert_eq!(tier(&DesktopAction::new(Kind::Move), KATE), RiskTier::Safe);
    assert_eq!(tier(&type_text("Hello Skyplane"), KATE), RiskTier::Reversible);
    assert_eq!(tier(&click("Open the menu"), FIREFOX), RiskTier::Reversible);
    for harmless in [press("c", &[Modifier::MAIN_NAME]), press("backspace", &[]), press("delete", &[]), press("return", &[])] {
        assert_eq!(tier(&harmless, KATE), RiskTier::Reversible, "{harmless:?}");
    }
}

#[test]
fn a_script_is_judged_as_a_click() {
    for app in [KATE, SLACK] {
        for reason in ["Hit the targets", "Buy the first one"] {
            let script = DesktopAction { kind: Kind::RunScript, text: Some("click(1, 2)".into()), ..click(reason) };
            assert_eq!(tier(&script, app), tier(&click(reason), app), "{reason} in {app:?}");
        }
    }
}

#[test]
fn keys_that_delete_or_close_need_a_yes() {
    for risky in [press("backspace", &["cmd"]), press("cmd+backspace", &[]), press("q", &[Modifier::MAIN_NAME])] {
        assert_eq!(tier(&risky, KATE), RiskTier::Consequential, "{risky:?}");
    }
}

/// None of these does the same on a Mac.
#[cfg(not(target_os = "macos"))]
#[test]
fn keys_that_delete_or_close_only_here_need_a_yes_too() {
    for risky in [press("delete", &["shift"]), press("F4", &["alt"]), press("delete", &["ctrl", "alt"])] {
        assert_eq!(tier(&risky, KATE), RiskTier::Consequential, "{risky:?}");
    }
    let files = ("Dolphin", "org.kde.dolphin");
    assert_eq!(tier(&press("delete", &[]), files), RiskTier::Consequential, "here it deletes files");
    let files = ("Windows Explorer", "explorer");
    assert_eq!(tier(&press("delete", &[]), files), RiskTier::Consequential, "and here");
}

#[cfg(windows)]
#[test]
fn keys_that_lead_to_commands_need_a_yes() {
    for risky in [press("r", &["win"]), press("x", &["win"])] {
        assert_eq!(tier(&risky, KATE), RiskTier::Consequential, "{risky:?}");
    }
    assert_eq!(tier(&press("r", &["ctrl"]), KATE), RiskTier::Reversible);
}

#[test]
fn consequential_words_need_a_yes() {
    for reason in [
        "Delete project permanently",
        "Click Pay now",
        "Confirm purchase",
        "Eliminar archivo",
        "Uninstall the app",
        "Click Desinstalar",
        "Click Vaciar papelera",
        "Click Place order",
    ] {
        assert_eq!(tier(&click(reason), FIREFOX), RiskTier::Consequential, "{reason}");
    }
    assert_eq!(tier(&click("Open payment history"), FIREFOX), RiskTier::Reversible, "only whole words count");
    for text in ["sudo rm -rf /", "diskutil eraseDisk APFS Empty disk4", "Remove-Item C:/data -Recurse", "RD /S C:/data"] {
        assert_eq!(tier(&type_text(text), KATE), RiskTier::Consequential, "{text}");
    }
}

#[test]
fn closing_a_window_needs_a_yes_and_moving_it_does_not() {
    let control = |control| DesktopAction { control: Some(control), ..DesktopAction::new(Kind::Control) };
    assert_eq!(tier(&control(DesktopControl::Window(WindowChange::Close)), KATE), RiskTier::Consequential);
    assert_eq!(tier(&control(DesktopControl::Window(WindowChange::Minimize)), KATE), RiskTier::Reversible);
}

#[test]
fn a_new_line_that_sends_a_message_needs_a_yes() {
    let mail = ("Thunderbird", "org.mozilla.Thunderbird");
    let line = type_text("I will be late\n");
    assert_eq!(tier(&line, KATE), RiskTier::Reversible, "it only ends the line here");
    assert_eq!(tier(&type_text("I will be late"), SLACK), RiskTier::Reversible, "nothing is sent yet");
    for app in [SLACK, mail] {
        assert_eq!(assess(&line, app, "tell them I will be late").tier, RiskTier::Consequential, "{app:?}");
    }
    assert_eq!(assess(&line, SLACK, "send this message").tier, RiskTier::Reversible);
    assert_eq!(assess(&line, mail, "send this message").tier, RiskTier::Consequential);
}

#[test]
fn being_asked_to_send_allows_nothing_else() {
    let asked = "send this message";
    for action in [click("Delete the channel"), type_text("sudo reboot\n"), press("q", &[Modifier::MAIN_NAME])] {
        assert_eq!(assess(&action, SLACK, asked).tier, RiskTier::Consequential, "{action:?}");
    }
    let nowhere = Target::default();
    let send = SafetyPolicy::new(HOME).assess(&click("Click Send button"), nowhere, asked);
    assert_eq!(send.tier, RiskTier::Consequential, "nobody knows which window gets it");
}

#[test]
fn a_send_the_user_asked_for_is_not_asked_again() {
    let enter = DesktopAction { reason: "Submit prompt".into(), ..press("return", &[]) };
    for asked in [
        "manda este prompt",
        "envía este mensaje",
        "escribe hola y envíalo",
        "send this prompt",
        "submit this in the active chat",
    ] {
        assert_eq!(assess(&click("Click Send button"), ("T3 Code", "dev.t3.code"), asked).tier, RiskTier::Reversible, "{asked}");
        assert_eq!(assess(&enter, SLACK, asked).tier, RiskTier::Reversible, "{asked}");
    }
}

#[test]
fn drafts_and_unclear_or_serious_sends_are_always_asked() {
    let enter = press("return", &[]);
    for draft in [
        "dicta: llego en diez minutos",
        "prepara un borrador diciendo que lo reviso mañana",
        "solo escribe hola equipo",
        "escribe esto pero no lo envíes",
        "draft a reply saying thanks",
        "just type hello without sending",
        "",
        "envíalo a algún chat",
        "manda esto a alguien",
        "no sé a quién mandarlo",
        "send it to someone",
        "maybe send this",
        "manda esto a @everyone en todos los canales",
        "envía el pago de 500 dólares",
        "send and delete project",
    ] {
        assert_eq!(assess(&click("Click Send button"), SLACK, draft).tier, RiskTier::Consequential, "{draft}");
        assert_eq!(assess(&enter, SLACK, draft).tier, RiskTier::Consequential, "{draft}");
    }
    let mail = ("Thunderbird", "org.mozilla.Thunderbird");
    assert_eq!(assess(&click("Click Send"), mail, "envía este correo").tier, RiskTier::Consequential);
}

#[test]
fn dropping_private_files_needs_a_yes_that_names_them() {
    let drop = |files: &[&str]| DesktopAction {
        to_x: Some(900.0),
        to_y: Some(500.0),
        file_paths: files.iter().map(|f| (*f).into()).collect(),
        reason: "Drop file on upload area".into(),
        ..DesktopAction::new(Kind::Drag)
    };
    assert_eq!(tier(&drop(&["~/Videos/clip.mp4"]), FIREFOX), RiskTier::Reversible);
    let one = assess(&drop(&["~/.ssh/id_rsa"]), FIREFOX, "");
    assert!(one.tier == RiskTier::Consequential && one.reason.contains("~/.ssh/id_rsa"), "{one:?}");
    let two = assess(&drop(&["~/Videos/clip.mp4", "~/.ssh/id_rsa", "~/.aws/credentials"]), FIREFOX, "");
    assert!(two.reason.contains("2 sensitive files (~/.ssh/id_rsa, ~/.aws/credentials)"), "{two:?}");
}

#[test]
fn password_fields_and_permission_dialogs_are_recognised() {
    assert!(fields::is_credential("password text", &[], ""));
    assert!(fields::is_credential("entry", &["Card number"], ""));
    assert!(fields::is_credential("entry", &["Notes"], "••••••"));
    assert!(!fields::is_credential("entry", &["Search", "Spinning tops"], "hello"), "'pin' only counts as a word");
    assert!(fields::is_embedded_terminal("terminal", &[]) && fields::is_embedded_terminal("panel", &["Terminal 1"]));
    assert!(!fields::is_embedded_terminal("entry", &["Seashells"]));
    assert!(fields::is_permission_dialog("dialog", &["Remote control", "Allow", "Deny"]));
    assert!(fields::is_permission_dialog("frame", &["App would like to use the camera"]));
    assert!(!fields::is_permission_dialog("frame", &["Access the archive"]));
    assert!(!fields::is_permission_dialog("dialog", &["Save changes?", "Save", "Discard"]));
}

#[test]
fn nothing_is_typed_ahead_of_its_judgement() {
    let policy = SafetyPolicy::new(HOME);
    let texts = [
        "first a line, then SUDO rm -rf / and more",
        "sudo ls",
        "please run diskutil erase disk1 now",
        "ça va? dd if=/dev/zero of=/dev/sda, or so",
        "two lines\nand the third\nof a message for you",
        "windows end lines\r\nlike this one does here",
        "a shut door is not a shutdown",
        "\u{130}\u{130}\u{130}\u{130}\u{130}\u{130}\u{130} reboot \u{1f600}",
    ];
    for app in [KATE, SLACK] {
        let target = Target { app_name: app.0, app_id: app.1, window_title: "Window" };
        for text in texts {
            let mut typed = "";
            // What the desktop got never depends on what comes next, one character at a time.
            for end in text.char_indices().map(|(at, c)| at + c.len_utf8()) {
                let so_far = policy.typable(&text[..end], target);
                assert!(text.starts_with(so_far));
                typed = if so_far.len() > typed.len() { so_far } else { typed };
                assert_eq!(tier(&type_text(typed), app), RiskTier::Reversible, "{typed:?} of {text:?}");
                let rest = &text[typed.len()..];
                assert_eq!(tier(&type_text(rest), app), tier(&type_text(text), app), "the rest {rest:?} is judged alike");
            }
        }
    }
    let plain = Target { app_name: "Kate", app_id: "org.kde.kate", window_title: "" };
    assert_eq!(policy.typable("a letter to a good friend", plain), "a letter to ");
    let konsole = Target { app_name: "Konsole", app_id: "org.kde.konsole", window_title: "" };
    assert_eq!(policy.typable("a letter to a good friend", konsole), "");
}
