use cg_core::ports::Installed;
use cg_desktop::apps::AppIndex;
use std::path::PathBuf;

/// `files` are paths below the folder with the lines after `[Desktop Entry]`.
fn index(files: &[(&str, &str)], locale: &str) -> (tempfile::TempDir, AppIndex) {
    let folder = tempfile::tempdir().unwrap();
    for (path, lines) in files {
        let file = folder.path().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, format!("[Desktop Entry]\nType=Application\n{lines}\n")).unwrap();
    }
    let folders: Vec<PathBuf> = ["own", "shared"].iter().map(|name| folder.path().join(name)).collect();
    let index = AppIndex::read(&folders, locale, &["ubuntu".into(), "GNOME".into()]);
    (folder, index)
}

fn found(index: &AppIndex, name: &str) -> Option<String> {
    index.find(name).map(|app| app.id.clone())
}

#[test]
fn applications_are_found_the_way_people_say_them() {
    let (_folder, index) = index(
        &[
            ("shared/org.kde.dolphin.desktop", "Name=Dolphin\nExec=dolphin %u"),
            ("shared/code.desktop", "Name=Visual Studio Code\nExec=code"),
            ("shared/writer.desktop", "Name=LibreOffice Writer\nExec=soffice --writer"),
            ("shared/calc.desktop", "Name=LibreOffice Calc\nExec=soffice --calc"),
        ],
        "en_US",
    );
    for (said, id) in [
        ("dolphin", "org.kde.dolphin"),
        ("la aplicaci\u{f3}n de Dolphin", "org.kde.dolphin"),
        ("VS Code", "code"),
        ("Writer", "writer"),
    ] {
        assert_eq!(found(&index, said).as_deref(), Some(id), "{said}");
    }
    for said in ["LibreOffice", "Photoshop", "../dolphin", "/usr/bin/dolphin", ""] {
        assert_eq!(found(&index, said), None, "{said}");
    }
}

#[test]
fn commands_are_split_without_a_shell() {
    let exec = r#"Name=Notes\nExec="/opt/My Notes/notes" --title=%c "a \\$b" %U"#.replace("\\n", "\n");
    let (_folder, index) = index(&[("shared/notes.desktop", &exec)], "");
    assert_eq!(index.find("notes").unwrap().command, ["/opt/My Notes/notes", "--title=Notes", "a $b"]);
}

#[test]
fn the_users_own_file_replaces_the_shared_one() {
    let files = [
        ("own/kde/okular.desktop", "Name=Okular\nExec=mine"),
        ("shared/kde-okular.desktop", "Name=Okular\nExec=theirs"),
        ("own/hidden.desktop", "Name=Gone\nExec=gone\nNoDisplay=true"),
        ("shared/hidden.desktop", "Name=Gone\nExec=gone"),
    ];
    let (_folder, index) = index(&files, "");
    assert_eq!(index.find("okular").unwrap().command, ["mine"]);
    assert_eq!(found(&index, "gone"), None);
}

#[test]
fn names_in_the_users_language_work_too() {
    let files = [("shared/files.desktop", "Name=Files\nName[es]=Archivos\nExec=files")];
    let (_folder, index) = index(&files, "es_ES");
    assert_eq!(index.find("archivos").unwrap().name(), "Archivos");
    assert_eq!(found(&index, "files").as_deref(), Some("files"));
}

#[test]
fn password_managers_and_terminal_programs_cannot_be_opened() {
    let files = [
        ("shared/org.keepassxc.KeePassXC.desktop", "Name=KeePassXC\nExec=keepassxc"),
        ("shared/htop.desktop", "Name=Htop\nExec=htop\nTerminal=true"),
    ];
    let (_folder, index) = index(&files, "");
    assert_eq!((found(&index, "KeePassXC"), found(&index, "htop")), (None, None));
}

#[test]
fn windows_belong_to_the_application_that_names_their_class() {
    let files = [("shared/code.desktop", "Name=Code\nExec=code\nStartupWMClass=code-url-handler")];
    let (_folder, index) = index(&files, "");
    assert_eq!(index.owner("Code-URL-Handler").unwrap().id, "code");
    assert!(index.owner("kate").is_none());
}

#[test]
fn the_menu_is_that_of_the_desktop_in_use() {
    let files = [
        ("shared/a.desktop", "Name=Ours\nExec=a\nOnlyShowIn=GNOME;Unity;"),
        ("shared/b.desktop", "Name=Theirs\nExec=b\nOnlyShowIn=KDE;"),
        ("shared/c.desktop", "Name=Not Here\nExec=c\nNotShowIn=GNOME;"),
        ("shared/d.desktop", "Name=Elsewhere Too\nExec=d\nNotShowIn=KDE;"),
        // `ubuntu` comes before `GNOME`.
        ("shared/e.desktop", "Name=First\nExec=e\nOnlyShowIn=ubuntu;\nNotShowIn=GNOME;"),
    ];
    let (_folder, index) = index(&files, "");
    let names = ["Ours", "Theirs", "Not Here", "Elsewhere Too", "First"];
    assert_eq!(names.map(|name| found(&index, name).is_some()), [true, false, false, true, true]);
}

#[test]
fn settings_are_found_under_the_name_of_each_desktop() {
    for name in ["System Settings", "Settings", "COSMIC Settings", "Settings Manager"] {
        let files = [
            ("shared/settings.desktop", format!("Name={name}\nExec=settings")),
            ("shared/network.desktop", "Name=Advanced Network Settings\nExec=network".into()),
        ];
        let files = files.each_ref().map(|(path, lines)| (*path, lines.as_str()));
        let (_folder, index) = index(&files, "");
        for said in ["settings", "system settings", "ajustes"] {
            assert_eq!(found(&index, said).as_deref(), Some("settings"), "{said}: {name}");
        }
    }
}

#[test]
fn only_a_name_that_is_clearly_one_application_opens_without_the_model() {
    let files = [
        ("shared/org.kde.dolphin.desktop", "Name=Dolphin\nExec=a"),
        ("shared/org.mozilla.firefox.desktop", "Name=Firefox Web Browser\nName[es]=Navegador web Firefox\nExec=a"),
        ("shared/chromium-browser.desktop", "Name=Chromium Web Browser\nExec=a"),
        ("shared/google-chrome.desktop", "Name=Google Chrome\nExec=a"),
        ("shared/t3.desktop", "Name=T3 Code (Nightly)\nExec=a"),
        ("shared/viewer.desktop", "Name=Document Viewer\nExec=a"),
        ("shared/calendar.desktop", "Name=Calendar\nExec=a"),
        ("shared/writer.desktop", "Name=LibreOffice Writer\nExec=a"),
        ("shared/notes1.desktop", "Name=Notes\nExec=a"),
        ("shared/notes2.desktop", "Name=Notes\nExec=b"),
    ];
    let (_folder, index) = index(&files, "es_ES");
    for (said, name) in [
        ("dolphin", "Dolphin"),
        ("the app Dolphin", "Dolphin"),
        ("Firefox", "Navegador web Firefox"),
        ("Chromium", "Chromium Web Browser"),
        ("chrome", "Google Chrome"),
        ("T3 Code", "T3 Code (Nightly)"),
        ("calendar", "Calendar"),
        // Misheard
        ("dolfin", "Dolphin"),
        ("fire fox", "Navegador web Firefox"),
        ("google crome", "Google Chrome"),
    ] {
        assert_eq!(index.installed(said), Installed::One(name.into()), "{said}");
    }
    for said in ["document", "Writer", "Google", "Notes", "../dolphin", ""] {
        assert_eq!(index.installed(said), Installed::Unclear, "{said}");
    }
    for said in ["the document", "the calendar", "YouTube", "nodes"] {
        assert_eq!(index.installed(said), Installed::None, "{said}");
    }
}
