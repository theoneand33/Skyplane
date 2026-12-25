//! The links to sway and Hyprland, with a program that plays the compositor's part.

use cg_core::desktop_control::WindowChange;
use cg_core::models::{Point2D, Rect2D};
use cg_core::pointer_glide::PointerGlide;
use cg_desktop::windows::{Desktop, Hyprland, Sway, Windows};
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::watch;

type Asked = Arc<Mutex<Vec<String>>>;

async fn next(reports: &mut watch::Receiver<Desktop>) -> Desktop {
    tokio::time::timeout(std::time::Duration::from_secs(5), reports.changed()).await.expect("a report").unwrap();
    reports.borrow_and_update().clone()
}

fn ids(desktop: &Desktop) -> Vec<&str> {
    desktop.windows.iter().map(|window| window.id.as_str()).collect()
}

async fn sway_message(socket: &mut UnixStream) -> Option<(u32, String)> {
    let mut header = [0; 14];
    socket.read_exact(&mut header).await.ok()?;
    let number = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
    let mut payload = vec![0; number(6) as usize];
    socket.read_exact(&mut payload).await.ok()?;
    Some((number(10), String::from_utf8(payload).unwrap()))
}

async fn sway_send(socket: &mut UnixStream, kind: u32, payload: &str) {
    let length = (payload.len() as u32).to_le_bytes();
    socket.write_all(&[b"i3-ipc", &length[..], &kind.to_le_bytes(), payload.as_bytes()].concat()).await.unwrap();
}

/// Plays sway: a focus command brings that window to the front.
async fn play_sway(listener: UnixListener, asked: Asked) {
    let (focused, _) = watch::channel(7);
    loop {
        let (mut socket, _) = listener.accept().await.unwrap();
        let (focused, asked) = (focused.clone(), asked.clone());
        tokio::spawn(async move {
            while let Some((kind, payload)) = sway_message(&mut socket).await {
                let answer = match kind {
                    0 => {
                        asked.lock().unwrap().push(payload);
                        focused.send_replace(8);
                        r#"[{"success":true}]"#.into()
                    }
                    2 => r#"{"success":true}"#.into(),
                    3 => r#"[{"rect":{"x":0,"y":0,"width":1280,"height":720},"active":true,"scale":1.5},
                            {"rect":{"x":0,"y":0,"width":0,"height":0},"active":false},
                            {"name":"DP-3","make":"Valve","non_desktop":true}]"#
                        .into(),
                    _ => tree(*focused.borrow()),
                };
                sway_send(&mut socket, kind, &answer).await;
                if kind == 2 {
                    let mut changes = focused.subscribe();
                    while changes.changed().await.is_ok() {
                        sway_send(&mut socket, 0x8000_0003, "{}").await;
                    }
                }
            }
        });
    }
}

fn tree(focused: i32) -> String {
    let window = |id: i32, kind: &str, names: &str, visible: bool, pid: u32| {
        format!(
            r#"{{"id":{id},"type":"{kind}","name":"Window {id}",{names},"pid":{pid},"visible":{visible},"focused":{},
                "rect":{{"x":100,"y":50,"width":600,"height":400}},"window_rect":{{"x":2,"y":20,"width":596,"height":378}}}}"#,
            id == focused
        )
    };
    let area = r#""rect":{"x":0,"y":0,"width":1280,"height":720}"#;
    let tiled = window(7, "con", r#""app_id":"foot""#, true, 41);
    let hidden = window(9, "con", r#""app_id":"hidden""#, false, 43);
    let own = window(10, "floating_con", r#""app_id":"own""#, true, std::process::id());
    let floating = window(8, "floating_con", r#""app_id":null,"window_properties":{"class":"Gimp"}"#, true, 42);
    format!(
        r#"{{"id":1,"type":"root","name":"root",{area},"nodes":[{{"id":2,"type":"workspace","name":"1",{area},
            "nodes":[{tiled},{hidden}],"floating_nodes":[{floating},{own}]}}]}}"#
    )
}

#[tokio::test]
async fn sway_reports_its_visible_windows_and_brings_one_to_the_front() {
    let folder = tempfile::tempdir().unwrap();
    let (socket, asked) = (folder.path().join("sway.sock"), Asked::default());
    tokio::spawn(play_sway(UnixListener::bind(&socket).unwrap(), asked.clone()));

    let sway = Sway::connect(socket).await.unwrap();
    let mut reports = sway.desktop();
    let desktop = reports.borrow_and_update().clone();
    assert_eq!(ids(&desktop), ["7", "8"], "the floating one is above, and neither hidden ones nor our own count");
    assert_eq!(desktop.front().unwrap().app_id, "foot");
    assert_eq!(desktop.windows[1].app_id, "Gimp");
    assert_eq!(desktop.windows[1].pid, Some(42));
    assert_eq!(desktop.windows[0].content, Some(Rect2D::new(102.0, 70.0, 596.0, 378.0)), "without the title bar");
    assert_eq!(desktop.screens.len(), 1);
    assert_eq!(desktop.screens[0].scale, 1.5);

    sway.activate(&desktop.windows[1]).await;
    assert_eq!(*asked.lock().unwrap(), ["[con_id=8] focus"]);
    assert_eq!(next(&mut reports).await.front.as_deref(), Some("8"));
}

/// What the played Hyprland says of the pointer, and of the window in front.
struct Played {
    cursor: &'static str,
    front: &'static str,
}

/// Plays a Hyprland whose configuration is in Lua, so it refuses the older commands.
async fn play_hyprland(folder: &Path, asked: Asked) -> Arc<Mutex<Played>> {
    let answers = UnixListener::bind(folder.join(".socket.sock")).unwrap();
    let events = UnixListener::bind(folder.join(".socket2.sock")).unwrap();
    let played = Arc::new(Mutex::new(Played { cursor: "10, 20", front: "0xa" }));
    let now = played.clone();
    tokio::spawn(async move {
        let (mut listener, _) = events.accept().await.unwrap();
        loop {
            let (mut socket, _) = answers.accept().await.unwrap();
            let mut question = [0; 256];
            let length = socket.read(&mut question).await.unwrap();
            let question = std::str::from_utf8(&question[..length]).unwrap();
            let answer = match question {
                "cursorpos" => now.lock().unwrap().cursor.into(),
                "[[BATCH]]cursorpos;j/activewindow" => {
                    let now = now.lock().unwrap();
                    format!("{}\n\n\n{}", now.cursor, active(now.front))
                }
                "j/monitors" => MONITORS.into(),
                "j/clients" => clients(now.lock().unwrap().front),
                "j/activewindow" => active(now.lock().unwrap().front),
                command => {
                    asked.lock().unwrap().push(command.into());
                    let mut now = now.lock().unwrap();
                    if command.contains("hl.dsp") {
                        let from = now.cursor;
                        *now = Played { cursor: "160, 120", front: "0xb" };
                        format!("{from}\n\n\nok\n\n\n{}", now.cursor)
                    } else {
                        format!("{0}\n\n\nerror: not a Lua expression\n\n\n{0}", now.cursor)
                    }
                }
            };
            socket.write_all(answer.as_bytes()).await.unwrap();
            drop(socket);
            if question.contains("hl.dsp") {
                listener.write_all(b"activewindowv2>>b\n").await.unwrap();
            }
        }
    });
    played
}

/// Both windows are in the same place, with the middle at 160, 120.
fn active(front: &str) -> String {
    format!(r#"{{"address":"{front}","at":[10,20],"size":[300,200],"fullscreen":0}}"#)
}

const MONITORS: &str = r#"[{"id":0,"name":"DP-1","x":0,"y":0,"width":2400,"height":1200,"scale":1.5,"transform":1,
    "activeWorkspace":{"id":1,"name":"1"},"specialWorkspace":{"id":0,"name":""}}]"#;

fn clients(front: &str) -> String {
    let client = |address: &str, workspace: i32, pid: u32| {
        format!(
            r#"{{"address":"{address}","mapped":true,"hidden":false,"at":[10,20],"size":[300,200],"workspace":{{"id":{workspace},"name":""}},
                "monitor":0,"floating":false,"pinned":false,"class":"app-{address}","title":"","pid":{pid},"focusHistoryID":{}}}"#,
            i32::from(address != front)
        )
    };
    format!(
        "[{},{},{},{}]",
        client("0xa", 1, 41),
        client("0xb", 1, 42),
        client("0xc", 2, 43),
        client("0xd", 1, std::process::id())
    )
}

#[tokio::test]
async fn hyprland_reports_the_open_workspace_and_brings_a_window_to_the_front() {
    let folder = tempfile::tempdir().unwrap();
    let asked = Asked::default();
    play_hyprland(folder.path(), asked.clone()).await;

    let hyprland = Hyprland::connect(folder.path().into()).await.unwrap();
    let mut reports = hyprland.desktop();
    let desktop = reports.borrow_and_update().clone();
    assert_eq!(ids(&desktop), ["0xb", "0xa"], "the one used last is on top");
    assert_eq!(desktop.front().unwrap().app_id, "app-0xa");
    assert_eq!(desktop.windows[0].content, Some(Rect2D::new(10.0, 20.0, 300.0, 200.0)));
    assert_eq!(desktop.screens[0].bounds, Rect2D::new(0.0, 0.0, 800.0, 1600.0), "in points, and turned");

    hyprland.activate(&desktop.windows[0]).await;
    assert_eq!(
        *asked.lock().unwrap(),
        [
            "[[BATCH]]cursorpos;dispatch focuswindow address:0xb;cursorpos",
            "[[BATCH]]cursorpos;dispatch hl.dsp.focus({ window = 'address:0xb' });cursorpos"
        ]
    );
    let desktop = next(&mut reports).await;
    assert_eq!(desktop.front.as_deref(), Some("0xb"));

    asked.lock().unwrap().clear();
    let front = desktop.front().unwrap();
    hyprland.change(front, WindowChange::Restore).await;
    assert!(asked.lock().unwrap().is_empty(), "the older command would maximize it");
    hyprland.change(front, WindowChange::Maximize).await;
    assert_eq!(
        *asked.lock().unwrap(),
        [
            "[[BATCH]]cursorpos;dispatch fullscreen 1;cursorpos",
            "[[BATCH]]cursorpos;dispatch hl.dsp.window.fullscreen({ mode = 'maximized', action = 'set', window = 'address:0xb' });cursorpos"
        ]
    );
    assert!(!hyprland.can(WindowChange::Minimize));
}

#[tokio::test]
async fn hyprland_tells_where_the_pointer_is_without_drawing_a_picture() {
    let folder = tempfile::tempdir().unwrap();
    let place = play_hyprland(folder.path(), Asked::default()).await;
    let hyprland = Hyprland::connect(folder.path().into()).await.unwrap();
    let kept = hyprland.pointer();
    assert_eq!(*kept.borrow(), Some(Point2D::new(10.5, 20.5).into()), "known before the first move");
    let mut pointer = kept.clone();
    place.lock().unwrap().cursor = "400, 200";
    let moved = pointer.wait_for(|at| *at == Some(Point2D::new(400.5, 200.5).into()));
    tokio::time::timeout(std::time::Duration::from_secs(5), moved).await.expect("a report").unwrap();
}

#[tokio::test]
async fn focus_preserves_mouse_movement_on_both_sides_of_the_warp() {
    let folder = tempfile::tempdir().unwrap();
    let place = play_hyprland(folder.path(), Asked::default()).await;
    let hyprland = Hyprland::connect(folder.path().into()).await.unwrap();
    let kept = hyprland.pointer();
    let window = hyprland.desktop().borrow().windows[0].clone();
    place.lock().unwrap().cursor = "50, 20";
    hyprland.activate(&window).await;
    let focused = kept.borrow().unwrap();
    assert_eq!(focused.at, Point2D::new(160.5, 120.5));
    assert_eq!(focused.without_warps(), Point2D::new(50.5, 20.5));

    let mut pointer = kept.clone();
    place.lock().unwrap().cursor = "160, 150";
    let moved = pointer.wait_for(|p| p.is_some_and(|p| p.at.y == 150.5));
    let now = tokio::time::timeout(std::time::Duration::from_secs(5), moved).await.unwrap().unwrap().unwrap();
    assert_eq!(now.without_warps(), Point2D::new(50.5, 50.5));
}

#[tokio::test]
async fn hyprland_moving_the_pointer_to_a_window_that_raised_itself_is_not_the_users_doing() {
    let by_hand = async |cursor, front| {
        let folder = tempfile::tempdir().unwrap();
        let played = play_hyprland(folder.path(), Asked::default()).await;
        let hyprland = Hyprland::connect(folder.path().into()).await.unwrap();
        let _kept = hyprland.pointer();
        let mut pointer = hyprland.pointer();
        // The pointer is followed before anything happens.
        played.lock().unwrap().cursor = "11, 20";
        let limit = std::time::Duration::from_secs(5);
        tokio::time::timeout(limit, pointer.wait_for(|p| p.unwrap().at.x == 11.5)).await.unwrap().unwrap();
        *played.lock().unwrap() = Played { cursor, front };
        let moved = tokio::time::timeout(limit, pointer.wait_for(|p| p.unwrap().at.x != 11.5)).await;
        moved.unwrap().unwrap().unwrap().without_warps()
    };
    assert!(by_hand("160, 120", "0xb").await.distance(Point2D::new(11.5, 20.5)) < 2.0, "it follows the focus");
    assert_eq!(by_hand("160, 120", "0xa").await, Point2D::new(160.5, 120.5), "nothing took the focus");
    assert_eq!(by_hand("60, 120", "0xb").await, Point2D::new(60.5, 120.5), "the focus follows the mouse");
}

#[test]
fn hyprland_rounding_the_pointer_down_does_not_hide_that_it_arrived() {
    for (x, y) in [(400.0, 200.0), (400.5, 200.5), (400.99, 200.99), (400.0, 200.99), (-399.01, -199.01)] {
        let target = Point2D::new(x, y);
        let answer = format!("{}, {}", x.floor(), y.floor());
        let place = Hyprland::place(&answer).unwrap();
        assert!(PointerGlide::has_arrived(place, target), "{answer} for {target:?}");
    }
    assert!(!PointerGlide::has_arrived(Hyprland::place("402, 200").unwrap(), Point2D::new(400.5, 200.5)));
    assert_eq!(Hyprland::place("Invalid"), None);
}
