//! The link to KWin, with a private message bus and a program that plays KWin's part.

use crate::bus::Bus;
use cg_core::desktop_control::WindowChange;
use cg_core::models::Point2D;
use cg_desktop::windows::{KWin, Window, Windows, return_focus};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::Connection;

const REPORT: &str = r#"{"screens":[{"bounds":{"x":0,"y":0,"width":1536,"height":864},"scale":1.25}],"windows":[{"id":"{a}","appId":"org.kde.kate","title":"a \"q\"","pid":7,"content":{"x":1.5,"y":2,"width":300,"height":200}}],"front":"{a}"}"#;

/// What the scripts asked for, and which scripts are loaded.
#[derive(Clone, Default)]
struct Scripts {
    loaded: Arc<Mutex<Vec<(String, String)>>>,
    sources: Arc<Mutex<Vec<String>>>,
}

#[zbus::interface(name = "org.kde.kwin.Scripting")]
impl Scripts {
    #[zbus(name = "loadScript")]
    fn load(&self, path: &str, name: &str) -> i32 {
        let mut loaded = self.loaded.lock().unwrap();
        if loaded.iter().any(|(own, _)| own == name) {
            return -1;
        }
        loaded.push((name.into(), path.into()));
        0
    }

    #[zbus(name = "unloadScript")]
    fn unload(&self, name: &str) -> bool {
        self.loaded.lock().unwrap().retain(|(own, _)| own != name);
        true
    }
}

struct Script(Scripts);

#[zbus::interface(name = "org.kde.kwin.Script")]
impl Script {
    #[zbus(name = "run")]
    fn run(&self) {
        let path = self.0.loaded.lock().unwrap().last().unwrap().1.clone();
        self.0.sources.lock().unwrap().push(std::fs::read_to_string(path).unwrap());
    }
}

async fn report(from: &Connection, to: &Connection, method: &str, value: &str) -> zbus::Result<()> {
    let name = to.unique_name().unwrap().clone();
    from.call_method(
        Some(name),
        "/io/github/theoneand33/Skyplane/Desktop",
        Some("io.github.theoneand33.Skyplane.Desktop"),
        method,
        &(value,),
    )
    .await
    .map(drop)
}

#[tokio::test]
#[ignore = "needs dbus-daemon"]
async fn kwin_and_nobody_else_reports_the_desktop() {
    let bus = Bus::start();
    let (compositor, own, stranger) = tokio::join!(bus.connect(), bus.connect(), bus.connect());
    let scripts = Scripts::default();
    scripts.loaded.lock().unwrap().push(("skyplane-desktop-reports".into(), "left by a crash".into()));
    compositor.object_server().at("/Scripting", scripts.clone()).await.unwrap();
    compositor.object_server().at("/Scripting/Script0", Script(scripts.clone())).await.unwrap();
    compositor.request_name("org.kde.KWin").await.unwrap();

    let windows = KWin::connect(own.clone()).await.unwrap();
    let source = scripts.sources.lock().unwrap()[0].clone();
    assert!(source.contains(&format!("const bus = \"{}\";", own.unique_name().unwrap())), "{source}");

    report(&compositor, &own, "Desktop", REPORT).await.unwrap();
    report(&compositor, &own, "Pointer", "[3.5,4]").await.unwrap();
    let desktop = windows.desktop().borrow().clone();
    assert_eq!(desktop.front().unwrap().title, "a \"q\"");
    assert_eq!(desktop.displays()[0].scale_factor, 1.25);
    assert_eq!(*windows.pointer().borrow(), Some(Point2D::new(3.5, 4.0).into()));

    assert!(report(&stranger, &own, "Pointer", "[9,9]").await.is_err());
    assert_eq!(*windows.pointer().borrow(), Some(Point2D::new(3.5, 4.0).into()));

    let reports = windows.desktop();
    let end = async |from: &Connection| {
        let name = own.unique_name().unwrap().clone();
        from.call_method(
            Some(name),
            "/io/github/theoneand33/Skyplane/Desktop",
            Some("io.github.theoneand33.Skyplane.Desktop"),
            "Ended",
            &(),
        )
        .await
        .map(drop)
    };
    assert!(end(&stranger).await.is_err());
    assert!(reports.has_changed().is_ok());
    end(&compositor).await.unwrap();
    assert!(reports.has_changed().is_err(), "an extension of GNOME Shell can be turned off");

    let front = desktop.front().unwrap();
    assert!(
        !windows.is_backdrop(front) && windows.is_backdrop(&Window { app_id: "org.kde.plasmashell".into(), ..front.clone() })
    );
    windows.activate(front).await;
    assert!(scripts.sources.lock().unwrap()[1].contains("=== \"{a}\""));
    windows.change(front, WindowChange::Close).await;
    let source = scripts.sources.lock().unwrap()[2].clone();
    assert!(source.contains("=== \"{a}\"") && source.contains("const change = \"close\";"), "{source}");
    return_focus(&own).await.unwrap();
    let source = scripts.sources.lock().unwrap()[3].clone();
    assert!(source.contains(&format!("const ownProcess = {};", std::process::id())), "{source}");
    windows.disconnect().await;
    assert!(scripts.loaded.lock().unwrap().is_empty(), "nothing stays behind in KWin");
}

#[tokio::test]
#[ignore = "needs dbus-daemon"]
async fn a_desktop_without_kwin_is_an_error() {
    let bus = Bus::start();
    let connecting = KWin::connect(bus.connect().await);
    assert!(tokio::time::timeout(Duration::from_secs(5), connecting).await.expect("an answer").is_err());
}
