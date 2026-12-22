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
    let index = AppIndex::read(&folders, locale);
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
