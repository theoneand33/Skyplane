use cg_desktop::apps::AppIndex;
use std::path::Path;

fn bundle(folder: &Path, path: &str, id: &str, name: &str) {
    let contents = folder.join(path).join("Contents");
    std::fs::create_dir_all(&contents).unwrap();
    let info = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
         <key>CFBundleIdentifier</key><string>{id}</string><key>CFBundleName</key><string>{name}</string>\
         <key>CFBundlePackageType</key><string>APPL</string></dict></plist>"
    );
    std::fs::write(contents.join("Info.plist"), info).unwrap();
}

#[test]
fn applications_are_found_by_any_of_their_names() {
    let folder = tempfile::tempdir().unwrap();
    bundle(folder.path(), "Visual Studio Code.app", "com.microsoft.VSCode", "Code");
    bundle(folder.path(), "Utilities/Notes Helper.app", "org.example.Helper", "Helper");
    bundle(folder.path(), "Visual Studio Code.app/Contents/Inner.app", "org.example.Inner", "Inner");
    bundle(folder.path(), "1Password.app", "com.1password.1password", "1Password");
    bundle(folder.path(), "Skyplane.app", "io.github.theoneand33.skyplane-desktop", "Skyplane");
    let index = AppIndex::read(&[folder.path().to_owned()]);
    for (said, id) in [
        ("VS Code", Some("com.microsoft.VSCode")),
        ("the app Visual Studio Code", Some("com.microsoft.VSCode")),
        ("notes helper", Some("org.example.Helper")),
        ("inner", None),
        ("1Password", None),
        ("Skyplane", None),
    ] {
        assert_eq!(index.find(said).map(|app| app.id.as_str()), id, "{said}");
    }
    assert!(index.owner("com.microsoft.vscode").is_some());
    let command = &index.find("Helper").unwrap().command;
    assert_eq!(command[..2], ["/usr/bin/open", "-a"]);
    assert!(command[2].ends_with("Utilities/Notes Helper.app"), "{command:?}");
}

#[test]
fn the_applications_of_the_system_are_found() {
    let index = AppIndex::read(&["/System/Applications".into(), "/System/Library/CoreServices/Finder.app".into()]);
    for (said, id) in
        [("TextEdit", "com.apple.TextEdit"), ("Finder", "com.apple.finder"), ("ajustes", "com.apple.systempreferences")]
    {
        assert_eq!(index.find(said).map(|app| app.id.as_str()), Some(id), "{said}");
    }
}
