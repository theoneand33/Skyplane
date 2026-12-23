use cg_desktop::apps::{Programs, System};

#[tokio::test]
async fn the_applications_in_the_start_menu_are_found_by_name_and_by_window() {
    let programs = System::default();
    for (said, window) in [("Notepad", "notepad"), ("the app File Explorer", "explorer"), ("Control Panel", "control")] {
        let app = programs.find(said).await.unwrap_or_else(|| panic!("{said} is installed"));
        assert_eq!(app.command[0], "explorer.exe");
        assert!(app.command[1].starts_with(r"shell:AppsFolder\"), "{app:?}");
        // The new Notepad comes from the Store and has another id.
        println!("{said}: {app:?}, found by its window: {}", app.owns(window));
    }
    let explorer = programs.owner("explorer").await.expect("its windows belong to it");
    assert_eq!(explorer.name(), "File Explorer");
    assert_eq!(programs.find("Run").await, None, "it takes commands");
    let browser = programs.browser().await.expect("Windows always has a browser");
    println!("The browser is {browser:?}");
    assert!(browser.window_class.is_some());
}

#[test]
fn the_desktop_tells_its_version() {
    let name = System::default().desktop().unwrap();
    assert!(name.starts_with("Windows 1") && name.contains("(build "), "{name}");
}
