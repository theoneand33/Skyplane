use crate::support::{Desk, Sent, frame};
use async_trait::async_trait;
use cg_core::coordinates::ImageMapping;
use cg_core::models::{DesktopAction, DesktopActionKind, Field, Ground, Point2D, Rect2D, ScreenFrame};
use cg_core::ports::{DesktopExecutor, ScreenCapture, Sharing, SharingError, SharingEvent};
use cg_desktop::accessibility::{Inspector, Outline};
use cg_desktop::capture::{Pictures, Screen};
use cg_desktop::paused::PausedApps;
use cg_desktop::session::{Access, Gate, Grant, SharedDesktop};
use cg_desktop::windows::Window;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

struct Dark;

impl Screen for Dark {
    fn pictures(&self, _: Rect2D) -> Option<Pictures> {
        None
    }
}

#[async_trait]
impl Inspector for Dark {
    async fn password_has_focus(&self) -> bool {
        false
    }

    async fn outline(&self, _: &Window, _: ImageMapping<'_>) -> Outline {
        Outline::default()
    }

    async fn replace_text(&self, field: &str, _: &str, _: Option<&str>) -> Option<String> {
        (field == "Name").then(|| "old".into())
    }
}

#[derive(Clone, Default)]
struct Consent {
    taken_back: CancellationToken,
    closed: CancellationToken,
    typed: Arc<Notify>,
}

#[async_trait]
impl Grant for Consent {
    async fn ended(&self) {
        self.taken_back.cancelled().await;
    }

    async fn close(&self) {
        self.closed.cancel();
    }
}

struct User {
    agrees: bool,
    desk: Arc<Desk>,
    consent: Consent,
}

#[async_trait]
impl Gate for User {
    async fn open(&self) -> Result<Access, SharingError> {
        if !self.agrees {
            return Err(SharingError("No".into()));
        }
        Ok(Access {
            windows: self.desk.clone(),
            pointer: self.desk.pointer.subscribe(),
            input: self.desk.clone(),
            screen: Arc::new(Dark),
            inspector: Arc::new(Dark),
            programs: self.desk.clone(),
            media: None,
            user_input: Some(self.consent.typed.clone()),
            grant: Box::new(self.consent.clone()),
        })
    }
}

fn desktop(agrees: bool) -> (Arc<Desk>, Consent, SharedDesktop) {
    let (desk, consent) = (Arc::new(Desk::new()), Consent::default());
    let desktop = SharedDesktop::new(User { agrees, desk: desk.clone(), consent: consent.clone() }, PausedApps::default());
    (desk, consent, desktop)
}

async fn click(desktop: &SharedDesktop) -> bool {
    let action = DesktopAction { x: Some(50.0), y: Some(50.0), ..DesktopAction::new(DesktopActionKind::Click) };
    desktop.execute(&action, &frame(), &CancellationToken::new()).await.is_ok()
}

#[tokio::test(start_paused = true)]
async fn the_desktop_can_be_used_only_while_it_is_shared() {
    let (desk, consent, desktop) = desktop(true);
    assert!(!click(&desktop).await);
    assert!(desktop.latest_frame().await.unwrap_err().0.contains("not shared"));

    desktop.start().await.unwrap();
    assert!(click(&desktop).await);
    assert!(matches!(desk.sent()[..], [Sent::Button(_, true), Sent::Button(_, false)]));

    desktop.stop().await;
    assert!(consent.closed.is_cancelled());
    assert!(!click(&desktop).await);
    assert_eq!(desk.sent().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_program_that_starts_late_goes_behind_also_when_sharing_has_ended() {
    let (desk, _, desktop) = desktop(true);
    desktop.start().await.unwrap();
    let open = DesktopAction { app_name: Some("Dolphin".into()), ..DesktopAction::new(DesktopActionKind::OpenApp) };
    let way = desktop.way_back(&open).await.unwrap();
    desktop.go_back(&way).await;
    desktop.stop().await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    desk.show("late", "org.kde.dolphin");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(desk.desktop.borrow().front.as_deref(), Some("1"));

    // It is over once the user asks for the program itself, though that is another session.
    desktop.go_back(&way).await;
    desktop.start().await.unwrap();
    desktop.go_back(&way).await;
    desktop.stop().await;
    desktop.start().await.unwrap();
    desktop.execute(&open, &frame(), &CancellationToken::new()).await.unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(desk.desktop.borrow().front.as_deref(), Some("late"));
}

#[tokio::test(start_paused = true)]
async fn a_field_gets_a_text_only_while_its_window_is_in_front_and_shared() {
    let (desk, _, desktop) = desktop(true);
    let on = |field: Option<&str>| {
        let field = field.map(|id| Field { id: id.into(), place: None, text: None, is_selected: false, can_be_set: true });
        ScreenFrame { ground: Some(Ground { window: "1".into(), field, ..Ground::default() }), ..frame() }
    };
    assert_eq!(desktop.replace_text("new", None, &on(Some("Name"))).await, None);
    desktop.start().await.unwrap();
    assert_eq!(desktop.replace_text("new", None, &on(Some("Name"))).await.as_deref(), Some("old"));
    assert_eq!(desktop.replace_text("new", None, &on(Some("City"))).await, None);
    assert_eq!(desktop.replace_text("new", None, &on(None)).await, None);
    desk.show("2", "org.kde.dolphin");
    assert_eq!(desktop.replace_text("new", None, &on(Some("Name"))).await, None);
}

#[tokio::test(start_paused = true)]
async fn a_refusal_shares_nothing() {
    let (_, _, desktop) = desktop(false);
    assert_eq!(desktop.start().await.unwrap_err().0, "No");
    assert!(!click(&desktop).await);
}

#[tokio::test(start_paused = true)]
async fn it_reports_when_the_user_takes_the_pointer_the_keyboard_or_the_consent() {
    let (desk, consent, desktop) = desktop(true);
    desktop.start().await.unwrap();
    assert!(click(&desktop).await);
    let (event, ()) = tokio::join!(desktop.event(), async {
        tokio::task::yield_now().await;
        desk.pointer.send_replace(Some(Point2D::new(900.0, 900.0).into()));
    });
    assert_eq!(event, SharingEvent::UserTookOver);
    let (event, ()) = tokio::join!(desktop.event(), async { consent.typed.notify_one() });
    assert_eq!(event, SharingEvent::UserTookOver);
    consent.taken_back.cancel();
    assert_eq!(desktop.event().await, SharingEvent::Ended);
}
