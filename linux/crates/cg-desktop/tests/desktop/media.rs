//! Players on a private message bus.

use crate::bus::Bus;
use crate::support::paused;
use cg_core::desktop_control::MediaControl::{self, Next, Pause, Previous, Resume};
use cg_desktop::media::{Media, MediaError, SystemMedia};
use cg_desktop::paused::PausedApps;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::{Connection, Variant};

#[derive(Clone)]
struct Player {
    status: &'static str,
    /// The process of the browser that it speaks for.
    speaks_for: Option<u32>,
    is_last: bool,
    /// What it never answers.
    hangs_at: Option<&'static str>,
    called: Arc<Mutex<Vec<&'static str>>>,
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    async fn pause(&self) {
        self.called.lock().unwrap().push("pause");
        self.answer("pause").await;
    }
    fn play(&self) {
        self.called.lock().unwrap().push("play");
    }
    fn next(&self) {
        self.called.lock().unwrap().push("next");
    }
    fn previous(&self) -> zbus::fdo::Result<()> {
        Err(zbus::fdo::Error::Failed("no".into()))
    }
    #[zbus(property)]
    async fn playback_status(&self) -> &str {
        self.answer("status").await;
        self.status
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<&str, Variant<'_>> {
        self.speaks_for.map(|pid| ("kde:pid", Variant::from(pid))).into_iter().collect()
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        !self.is_last
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        true
    }
}

impl Player {
    async fn answer(&self, what: &str) {
        if self.hangs_at == Some(what) {
            std::future::pending::<()>().await;
        }
    }
}

fn player(status: &'static str) -> Player {
    Player { status, speaks_for: None, is_last: false, hangs_at: None, called: Arc::default() }
}

/// Far more than an answer takes, also on a busy computer.
const PLENTY: Duration = Duration::from_secs(30);

/// Lets the players run, and what they are called.
async fn play(bus: &Bus, limit: Duration, players: &[(&str, &Player)]) -> (SystemMedia, Vec<Connection>) {
    let mut running = Vec::new();
    for (name, player) in players {
        let connection = bus.connect().await;
        connection.object_server().at("/org/mpris/MediaPlayer2", (*player).clone()).await.unwrap();
        connection.request_name(format!("org.mpris.MediaPlayer2.{name}")).await.unwrap();
        running.push(connection);
    }
    (SystemMedia::new(bus.connect().await, limit), running)
}

async fn certain(players: &[(&str, &Player)]) -> Vec<MediaControl> {
    let bus = Bus::start();
    let (media, _running) = play(&bus, PLENTY, players).await;
    let mut certain = Vec::new();
    for control in [Pause, Resume, Next, Previous] {
        if media.can(control, &PausedApps::default()).await {
            certain.push(control);
        }
    }
    certain
}

#[tokio::test]
async fn a_player_is_meant_only_if_no_other_can_be() {
    let (playing, paused, stopped) = (player("Playing"), player("Paused"), player("Stopped"));
    assert_eq!(certain(&[]).await, []);
    assert_eq!(certain(&[("a", &stopped)]).await, []);
    assert_eq!(certain(&[("a", &playing)]).await, [Pause, Next, Previous]);
    assert_eq!(certain(&[("a", &paused)]).await, [Resume, Next, Previous]);
    assert_eq!(certain(&[("a", &playing), ("b", &paused)]).await, [Pause, Next, Previous]);
    assert_eq!(certain(&[("a", &paused), ("b", &paused)]).await, []);
    assert_eq!(certain(&[("a", &playing), ("b", &playing)]).await, []);
    assert_eq!(certain(&[("a", &Player { is_last: true, ..playing })]).await, [Pause, Previous]);
}

#[tokio::test]
async fn a_player_that_another_one_speaks_for_counts_once() {
    let playing = player("Playing");
    assert_eq!(certain(&[("spotify", &playing), ("playerctld", &playing)]).await, [Pause, Next, Previous]);
    // Here both run in this process.
    let extension = Player { speaks_for: Some(std::process::id()), ..player("Playing") };
    assert_eq!(certain(&[("firefox.instance_1", &playing)]).await, [Pause, Next, Previous]);
    assert_eq!(
        certain(&[("firefox.instance_1", &playing), ("plasma-browser-integration", &extension)]).await,
        [Pause, Next, Previous]
    );
}

#[tokio::test]
async fn the_player_is_told_and_may_refuse() {
    let (playing, paused) = (player("Playing"), player("Paused"));
    let bus = Bus::start();
    let (media, _running) = play(&bus, PLENTY, &[("a", &playing), ("b", &paused)]).await;
    let none = PausedApps::default();
    assert_eq!(media.control(Pause, &none).await.unwrap(), "Paused a");
    assert_eq!(media.control(Next, &none).await.unwrap(), "Skipped to the next track in a");
    assert!(media.control(Previous, &none).await.is_err());
    assert!(media.control(Resume, &none).await.is_err(), "something plays already");
    assert_eq!((playing.called.lock().unwrap().clone(), paused.called.lock().unwrap().len()), (vec!["pause", "next"], 0));
}

#[tokio::test]
async fn the_player_of_a_paused_app_is_left_alone() {
    let (spotify, other) = (player("Playing"), player("Paused"));
    let bus = Bus::start();
    let (media, _running) = play(&bus, PLENTY, &[("spotify.instance_1", &spotify), ("b", &other)]).await;
    let without: PausedApps = paused(&[("com.spotify.Client", "Spotify")]).subscribe().into();
    assert!(!media.can(Pause, &without).await);
    assert_eq!(media.control(Resume, &without).await.unwrap(), "Resumed b");
    assert!(spotify.called.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_player_that_hangs_is_as_good_as_none() {
    let (playing, hung) = (player("Playing"), Player { hangs_at: Some("status"), ..player("Playing") });
    let bus = Bus::start();
    let (media, _running) = play(&bus, Duration::from_secs(2), &[("a", &playing), ("b", &hung)]).await;
    let answer = tokio::time::timeout(PLENTY, media.control(Pause, &PausedApps::default()))
        .await
        .expect("it waits for the player that hangs");
    assert_eq!(answer.unwrap(), "Paused a");
}

#[tokio::test]
async fn a_command_without_an_answer_may_have_been_done() {
    let hung = Player { hangs_at: Some("pause"), ..player("Playing") };
    let bus = Bus::start();
    let (media, _running) = play(&bus, Duration::from_secs(2), &[("a", &hung)]).await;
    let answer = tokio::time::timeout(PLENTY, media.control(Pause, &PausedApps::default()))
        .await
        .expect("it waits for the player that hangs");
    assert!(matches!(answer, Err(MediaError::Unclear(_))), "{answer:?}");
    assert_eq!(*hung.called.lock().unwrap(), ["pause"]);
}
