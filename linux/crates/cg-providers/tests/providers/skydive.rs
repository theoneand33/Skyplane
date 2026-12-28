//! Skydive against a stand-in for its service: a real WebRTC connection that stays on this computer.

use crate::api::header;
use crate::support::{context, shown};
use async_trait::async_trait;
use cg_core::controls::{Control, Controls};
use cg_core::models::{
    ActionOutcome, DesktopAction, DesktopActionKind as Kind, ModelDecision, Purpose, Rect2D, ScreenFrame, TurnContext,
};
use cg_core::ports::{CaptureError, LiveScreen, ModelProvider, ProviderError, ScreenCapture};
use cg_providers::api::{Request, Response, Transport, Unreachable};
use cg_providers::skydive::Skydive;
use openh264::decoder::Decoder;
use openh264::formats::YUVSource;
use rtc::data_channel::RTCDataChannelInit;
use rtc::rtp::codec::h264::H264Packet;
use rtc::rtp::packetizer::Depacketizer;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use tokio::sync::{Mutex as AsyncMutex, mpsc, watch};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use webrtc::data_channel::{DataChannel, DataChannelEvent};
use webrtc::media_stream::track_remote::{TrackRemote, TrackRemoteEvent};
use webrtc::peer_connection::{
    MediaEngine, PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler, RTCIceGatheringState, RTCSessionDescription,
    Registry, register_default_interceptors,
};

const LIMIT: Duration = Duration::from_secs(20);

/// Plays the service: answers the offer, and lets the test speak on the data channel.
struct Service {
    selection: (u16, Value),
    /// Instead of an answer to the offer.
    refusal: Option<(u16, Option<Duration>)>,
    /// The first thing it says.
    greeting: Value,
    requests: Mutex<Vec<Request>>,
    line: AsyncMutex<Option<Line>>,
}

struct Line {
    _connection: Arc<dyn PeerConnection>,
    channel: Arc<dyn DataChannel>,
    heard: mpsc::UnboundedReceiver<Value>,
    /// The last picture: its size, and its color in the middle.
    video: watch::Receiver<Option<Seen>>,
}

type Seen = ((usize, usize), [u8; 3]);

struct Handler {
    gathered: watch::Sender<bool>,
    video: Arc<watch::Sender<Option<Seen>>>,
}

#[async_trait]
impl PeerConnectionEventHandler for Handler {
    async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
        self.gathered.send_replace(state == RTCIceGatheringState::Complete);
    }

    async fn on_track(&self, track: Arc<dyn TrackRemote>) {
        let video = self.video.clone();
        tokio::spawn(async move {
            let (mut parts, mut decoder, mut picture) = (H264Packet::default(), Decoder::new().unwrap(), Vec::new());
            while let Some(event) = track.poll().await {
                let TrackRemoteEvent::OnRtpPacket(packet) = event else { continue };
                picture.extend_from_slice(&parts.depacketize(&packet.payload).unwrap());
                if !packet.header.marker {
                    continue;
                }
                if let Ok(Some(seen)) = decoder.decode(&std::mem::take(&mut picture)) {
                    let (width, height) = seen.dimensions();
                    let mut rgb = vec![0; width * height * 3];
                    seen.write_rgb8(&mut rgb);
                    let middle = (height / 2 * width + width / 2) * 3;
                    video.send_replace(Some(((width, height), [rgb[middle], rgb[middle + 1], rgb[middle + 2]])));
                }
            }
        });
    }
}

impl Service {
    fn new() -> Self {
        Self {
            selection: (200, json!({})),
            refusal: None,
            greeting: json!({"type": "session.created", "session": {"id": "s1"}}),
            requests: Mutex::default(),
            line: AsyncMutex::default(),
        }
    }

    async fn answer(&self, offer: &str) -> String {
        let mut media = MediaEngine::default();
        media.register_default_codecs().unwrap();
        let registry = register_default_interceptors(Registry::new(), &mut media).unwrap();
        let (gathered, mut is_gathered) = watch::channel(false);
        let (show, video) = watch::channel(None);
        let connection: Arc<dyn PeerConnection> = Arc::new(
            PeerConnectionBuilder::new()
                .with_media_engine(media)
                .with_interceptor_registry(registry)
                .with_handler(Arc::new(Handler { gathered, video: Arc::new(show) }))
                .with_udp_addrs(vec!["0.0.0.0:0".to_owned()])
                .build()
                .await
                .unwrap(),
        );
        let init = RTCDataChannelInit { negotiated: Some(0), ordered: true, ..Default::default() };
        let channel = connection.create_data_channel("", Some(init)).await.unwrap();
        connection.set_remote_description(RTCSessionDescription::offer(offer.to_owned()).unwrap()).await.unwrap();
        let answer = connection.create_answer(None).await.unwrap();
        connection.set_local_description(answer).await.unwrap();
        let _ = timeout(Duration::from_secs(2), is_gathered.wait_for(|done| *done)).await;
        let sdp = connection.local_description().await.unwrap().sdp;

        let (hear, heard) = mpsc::unbounded_channel();
        let (ears, greeting) = (channel.clone(), self.greeting.to_string());
        tokio::spawn(async move {
            while let Some(event) = ears.poll().await {
                match event {
                    DataChannelEvent::OnOpen => ears.send_text(&greeting).await.unwrap(),
                    DataChannelEvent::OnMessage(message) => {
                        let _ = hear.send(serde_json::from_slice(&message.data).unwrap());
                    }
                    _ => {}
                }
            }
        });
        *self.line.lock().await = Some(Line { _connection: connection, channel, heard, video });
        sdp
    }

    /// The next event of this kind, past all others.
    async fn hear(&self, kind: &str) -> Value {
        let hear = async {
            loop {
                // The line is there once the offer was answered.
                if let Some(line) = &mut *self.line.lock().await {
                    let event = line.heard.recv().await.expect("the connection ended");
                    if event["type"] == kind {
                        return event;
                    }
                    continue;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        timeout(LIMIT, hear).await.unwrap_or_else(|_| panic!("no {kind} came"))
    }

    async fn say(&self, event: Value) {
        self.line.lock().await.as_ref().unwrap().channel.send_text(&event.to_string()).await.unwrap();
    }

    /// Waits for a picture of this color, and returns its size.
    async fn see(&self, color: [u8; 3]) -> (usize, usize) {
        let mut video = self.line.lock().await.as_ref().unwrap().video.clone();
        let is_close = |seen: [u8; 3]| seen.iter().zip(color).all(|(seen, wanted)| seen.abs_diff(wanted) < 12);
        let seen = video.wait_for(|seen| seen.is_some_and(|(_, seen)| is_close(seen)));
        let seen = timeout(LIMIT, seen).await.expect("the picture never came").unwrap().unwrap();
        seen.0
    }

    /// Sends commands in one message. Their ids are `prefix` and a number.
    async fn order(&self, prefix: &str, commands: &[Value]) {
        let ready =
            |(at, command): (usize, &Value)| json!({"op": "ready", "command_id": format!("{prefix}{at}"), "command": command});
        let updates: Vec<_> = commands.iter().enumerate().map(ready).collect();
        self.say(json!({"type": "computer.commands", "batch_seq": 1, "updates": updates})).await;
    }

    /// What it is told of its commands: their ids and how they went, in order.
    async fn results(&self) -> Vec<(String, String)> {
        let event = self.hear("computer.command.results").await;
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        let results = event["results"].as_array().unwrap().iter();
        results.map(|result| (text(&result["command_id"]), text(&result["status"]))).collect()
    }

    fn sent(&self, path: &str) -> Vec<Request> {
        self.requests.lock().unwrap().iter().filter(|request| request.url.ends_with(path)).cloned().collect()
    }
}

#[async_trait]
impl Transport for Service {
    async fn send(&self, request: Request) -> Result<Response, Unreachable> {
        self.requests.lock().unwrap().push(request.clone());
        let reply = |status, body: &Value, retry_after| Response { status, body: body.to_string().into(), retry_after };
        let Some(body) = request.body else { return Ok(reply(self.selection.0, &self.selection.1, None)) };
        if let Some((status, retry_after)) = self.refusal {
            return Ok(reply(status, &json!({}), retry_after));
        }
        let sdp = self.answer(body["transport"]["sdp"].as_str().unwrap()).await;
        Ok(reply(201, &json!({"session": {"id": "s1"}, "transport": {"type": "webrtc", "sdp": sdp}}), None))
    }
}

/// Each connection encodes and decodes video. With many at once they are too slow for a service whose messages
/// belong together only while they come soon after each other, so only a few tests run at the same time.
struct Turn;

static RUNNING: (std::sync::Mutex<usize>, std::sync::Condvar) = (std::sync::Mutex::new(0), std::sync::Condvar::new());

thread_local! {
    /// A test has a thread of its own, and takes one turn for all of its rigs.
    static TURN: Turn = Turn::take();
}

impl Turn {
    const MOST: usize = 2;

    fn take() -> Self {
        let (running, ended) = &RUNNING;
        let mut running = ended.wait_while(running.lock().unwrap(), |running| *running >= Self::MOST).unwrap();
        *running += 1;
        Self
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        *RUNNING.0.lock().unwrap() -= 1;
        RUNNING.1.notify_one();
    }
}

struct Rig {
    service: Arc<Service>,
    skydive: Arc<Skydive>,
    cancel: CancellationToken,
    _home: TempDir,
}

impl Rig {
    fn new(service: Service) -> Self {
        Self::signed_in(service, &json!({"tokens": {"access_token": "secret-token", "account_id": "account-1"}}))
    }

    fn signed_in(service: Service, sign_in: &Value) -> Self {
        TURN.with(|_| {});
        let home = TempDir::new().unwrap();
        let file = home.path().join("auth.json");
        std::fs::write(&file, sign_in.to_string()).unwrap();
        let service = Arc::new(service);
        let skydive = Arc::new(Skydive::new(None, file, service.clone()));
        Self { service, skydive, cancel: CancellationToken::new(), _home: home }
    }

    async fn decide(&self, context: &TurnContext) -> Result<ModelDecision, ProviderError> {
        timeout(LIMIT, self.skydive.decide(context, &|_| {}, &self.cancel)).await.expect("no decision came")
    }

    /// One step, in which the service sends these commands once it has heard the instruction or the results before.
    async fn step(&self, context: &TurnContext, after: &str, prefix: &str, commands: &[Value]) -> ModelDecision {
        let play = async {
            self.service.hear(after).await;
            self.service.order(prefix, commands).await;
        };
        let (decision, ()) = tokio::join!(self.decide(context), play);
        decision.unwrap()
    }
}

/// A question with a picture that can be decoded.
fn look(outcomes: Vec<ActionOutcome>) -> TurnContext {
    look_at([200, 200, 200], outcomes)
}

fn look_at(color: [u8; 3], outcomes: Vec<ActionOutcome>) -> TurnContext {
    let mut context = context();
    let (width, height) = (321, 181);
    let mut jpeg = Vec::new();
    let pixels = color.repeat(usize::from(width) * usize::from(height));
    jpeg_encoder::Encoder::new(&mut jpeg, 80).encode(&pixels, width, height, jpeg_encoder::ColorType::Rgb).unwrap();
    context.frame.jpeg = jpeg.into();
    (context.frame.image_width, context.frame.image_height) = (width.into(), height.into());
    context.previous_outcomes = outcomes;
    context
}

fn done(actions: &[DesktopAction]) -> Vec<ActionOutcome> {
    actions.iter().map(|action| ActionOutcome::success(action, "")).collect()
}

fn go(x: i32, y: i32) -> Value {
    json!({"type": "computer.move", "x": {"absolute": x}, "y": {"absolute": y}})
}

fn told(id: &str, status: &str) -> (String, String) {
    (id.into(), status.into())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_is_one_session_from_the_instruction_to_the_reply() {
    let rig =
        Rig::new(Service { selection: (200, json!({"selection": {"available": true, "aeon_id": "dot"}})), ..Service::new() });
    let (instruction, first) = {
        let play = async {
            let heard = rig.service.hear("input.text.append").await;
            // An odd line and column have no place in the video.
            assert_eq!(rig.service.see([200, 40, 40]).await, (320, 180));
            rig.service.order("a", &[go(120, 40), json!({"type": "computer.click", "button": "left"})]).await;
            heard
        };
        let context = look_at([200, 40, 40], Vec::new());
        let (first, heard) = tokio::join!(rig.decide(&context), play);
        (heard, first.unwrap())
    };
    assert_eq!(instruction["text"], "Click the Save button");
    assert_eq!(instruction["source"], "typed");
    assert!(first.needs_verification && !first.done);
    let [click] = &first.actions[..] else { panic!("{:?}", first.actions) };
    assert_eq!((click.kind, click.x, click.y), (Kind::Click, Some(120.0), Some(40.0)));

    let play = async {
        let results = rig.service.results().await;
        rig.service.see([40, 40, 200]).await;
        // The last of the writing comes in one message with the whole.
        let said = json!({"type": "computer.ink", "tool": "text1", "points": ["9,9"], "text": "Saved."});
        let updates = json!([
            {"op": "delta", "command_id": "b0", "field": "text", "append": "Saved."},
            {"op": "ready", "command_id": "b0", "command": said},
        ]);
        rig.service.say(json!({"type": "computer.commands", "batch_seq": 2, "updates": updates})).await;
        results
    };
    let next = look_at([40, 40, 200], done(&first.actions));
    let (last, results) = tokio::join!(rig.decide(&next), play);
    assert_eq!(results, [told("a0", "succeeded"), told("a1", "succeeded")]);
    let last = last.unwrap();
    assert!(last.done && last.actions.is_empty());
    assert_eq!(last.spoken_reply, "Saved.");

    // The allowance counts for as long as a session lasts.
    rig.service.hear("session.close").await;
    assert_eq!(rig.service.sent("/realtime/sd").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_offer_says_who_is_asking() {
    let rig =
        Rig::new(Service { selection: (200, json!({"selection": {"available": false, "aeon_id": "dot"}})), ..Service::new() });
    let stop = json!({"type": "computer.stop"});
    rig.step(&look(Vec::new()), "input.text.append", "a", &[stop]).await;
    let [request] = &rig.service.sent("/realtime/sd")[..] else { panic!("not one offer") };
    assert_eq!(header(request, "Authorization"), Some("Bearer secret-token"));
    assert_eq!(header(request, "ChatGPT-Account-ID"), Some("account-1"));
    // Nothing of what OpenAI's own application says about itself.
    assert_eq!(request.headers.len(), 2);
    let body = request.body.as_ref().unwrap();
    let session = &body["session"];
    assert_eq!((&session["type"], &session["model"]), (&json!("skydive"), &json!("sd-fast")));
    assert_eq!(session["dot_id"], Value::Null);
    let background = session["context"].as_str().unwrap();
    assert!(background.contains(&format!("You control a {} desktop through Skyplane", cg_core::system::NAME)), "{background}");
    assert!(background.contains("321x181"), "{background}");
    assert_eq!(session["computer"]["platform"], if cfg!(windows) { "windows" } else { "macos" });
    assert_eq!(body["transport"]["dcid"], 0);
    let sdp = body["transport"]["sdp"].as_str().unwrap();
    for part in ["H264/90000", "profile-level-id=42e01f", "opus/48000/2", "ccm fir", "nack pli", "a=candidate:"] {
        assert!(sdp.contains(part), "{part} is missing in {sdp}");
    }
}

/// The kinds of messages in which the real service writes its commands, as recorded in December 2026.
fn click_now() -> Value {
    json!({"type": "computer.click", "button": "left"})
}

fn text(text: &str) -> Value {
    json!({"type": "computer.text", "text": text})
}

fn press(key: &str) -> Value {
    json!({"type": "computer.press", "key": key})
}

fn hold(key: &str) -> Value {
    json!({"type": "computer.hold", "key": key})
}

fn release() -> Value {
    json!({"type": "computer.release"})
}

fn ink(text: &str) -> Value {
    json!({"type": "computer.ink", "tool": "text1", "points": ["600,150"], "text": text})
}

/// What the commands of one step become, in short.
fn plan(decision: &ModelDecision) -> Vec<String> {
    let place = |x: Option<f64>, y: Option<f64>| x.zip(y).map(|(x, y)| format!(" {x},{y}")).unwrap_or_default();
    let one = |action: &DesktopAction| {
        let from = place(action.x, action.y);
        let to = place(action.to_x, action.to_y);
        let way = action.points.as_ref().map(|points| format!(" by {}", points.len())).unwrap_or_default();
        let distance = place(action.delta_x, action.delta_y);
        let words = action.modifiers.iter().chain(&action.key).chain(&action.text).chain(&action.app_name);
        let words: String = words.map(|word| format!(" {word}")).collect();
        let time = action.duration_ms.map(|ms| format!(" {ms}ms")).unwrap_or_default();
        format!("{}{from}{to}{way}{distance}{words}{time}", action.kind.as_str())
    };
    decision.actions.iter().map(one).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn single_movements_become_whole_actions() {
    let rig = Rig::new(Service::new());
    let click = json!({"type": "computer.click", "button": "left"});
    let hold = json!({"type": "computer.hold", "key": "ctrl"});
    let release = json!({"type": "computer.release"});
    let nudge = json!({"type": "computer.move", "x": {"relative": 5}, "y": {"relative": -5}});
    let from_to = json!({"type": "computer.drag", "from": {"x": 1, "y": 2}, "to": {"x": 3, "y": 4}});
    let steps: [(&[Value], &[&str]); 12] = [
        (&[from_to, click.clone()], &["drag 1,2 3,4", "click 3,4"]),
        (&[json!({"type": "computer.scroll", "x": 50, "y": 60, "dy": 100})], &["scroll 50,60 0,100"]),
        (&[go(10, 20), click.clone(), click.clone()], &["doubleClick 10,20"]),
        (&[nudge.clone(), json!({"type": "computer.click", "button": "right"})], &["rightClick 15,15"]),
        (&[hold.clone(), json!({"type": "computer.press", "character": "s"}), release.clone()], &["pressKey ctrl s"]),
        // Nothing follows on the move, so it is there to show something.
        (&[go(30, 30)], &["move 30,30"]),
        (
            &[json!({"type": "computer.drag", "button": "left"}), go(40, 40), go(60, 50), release.clone()],
            &["drag 30,30 60,50 by 3"],
        ),
        (&[json!({"type": "computer.scroll", "dx": 0, "dy": -300})], &["scroll 60,50 0,-300"]),
        (&[json!({"type": "computer.text", "text": "@open Firefox"})], &["openApp Firefox"]),
        (&[go(5, 6), json!({"type": "computer.text", "text": "hello"})], &["move 5,6", "typeText hello"]),
        (&[json!({"type": "computer.press", "key": "enter"}), go(7, 8), click.clone()], &["pressKey enter", "click 7,8"]),
        (&[json!({"type": "computer.sleep", "ms": 60_000})], &["wait 5000ms"]),
    ];
    let mut outcomes = Vec::new();
    for (at, (commands, expected)) in steps.iter().enumerate() {
        let after = if at == 0 { "input.text.append" } else { "computer.command.results" };
        let decision = rig.step(&look(outcomes), after, &format!("{at}-"), commands).await;
        assert_eq!(plan(&decision), *expected, "{commands:?}");
        outcomes = done(&decision.actions);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_command_hears_what_became_of_it() {
    let rig = Rig::new(Service::new());
    let commands = [
        go(10, 10),
        json!({"type": "computer.click", "button": "left"}),
        json!({"type": "computer.hotkey", "name": "spotlight"}),
        json!({"type": "computer.press", "key": "tab"}),
        json!({"type": "computer.press", "key": "enter"}),
    ];
    let first = rig.step(&look(Vec::new()), "input.text.append", "a", &commands).await;
    let [click, tab, _enter] = &first.actions[..] else { panic!("{:?}", first.actions) };
    // The engine put off the last one, and says nothing about it.
    let outcomes = vec![ActionOutcome::success(click, ""), ActionOutcome::failure(tab, "")];
    let play = async {
        let results = rig.service.results().await;
        // A command that comes again is not carried out again.
        rig.service.order("a", &commands).await;
        rig.service.order("b", &[json!({"type": "computer.stop"})]).await;
        results
    };
    let next = look(outcomes);
    let (last, results) = tokio::join!(rig.decide(&next), play);
    let expected = [("a0", "succeeded"), ("a1", "succeeded"), ("a2", "failed"), ("a3", "failed"), ("a4", "skipped")];
    assert_eq!(results, expected.map(|(id, status)| told(id, status)));
    let last = last.unwrap();
    assert!(last.done && last.actions.is_empty(), "{last:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_comes_with_the_end_is_still_done() {
    let rig = Rig::new(Service::new());
    let click = json!({"type": "computer.click", "button": "left"});
    let said = json!({"type": "computer.ink", "tool": "text1", "points": ["9,9"], "text": "Sent."});
    let commands = [go(10, 10), click, said, json!({"type": "computer.stop"})];
    let last = rig.step(&look(Vec::new()), "input.text.append", "a", &commands).await;
    assert_eq!(plan(&last), ["click 10,10"]);
    assert_eq!((last.done, last.spoken_reply.as_str()), (true, "Sent."));
    rig.service.hear("session.close").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_held_key_is_answered_before_the_next_command_comes() {
    let rig = Rig::new(Service::new());
    let play = async {
        rig.service.hear("input.text.append").await;
        rig.service.order("a", &[json!({"type": "computer.hold", "key": "shift"})]).await;
        let event = rig.service.hear("computer.command.results").await;
        rig.service.order("b", &[json!({"type": "computer.press", "key": "tab"})]).await;
        event
    };
    let context = look(Vec::new());
    let (decision, event) = tokio::join!(rig.decide(&context), play);
    assert_eq!(event["held_modifiers"], json!(["shift"]));
    assert_eq!(plan(&decision.unwrap()), ["pressKey shift tab"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_ends_the_session() {
    let rig = Rig::new(Service::new());
    let play = async {
        rig.service.hear("input.text.append").await;
        rig.cancel.cancel();
        rig.service.hear("session.close").await;
    };
    let context = look(Vec::new());
    let (decision, ()) = tokio::join!(rig.decide(&context), play);
    assert!(matches!(decision, Err(ProviderError::Cancelled)), "{decision:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_says_what_it_is_for() {
    let rig = Rig::new(Service::new());
    let control = |label: &str, place| Control {
        role: "push button".into(),
        label: label.into(),
        place: Some(place),
        is_reachable: true,
        is_on: None,
    };
    let mut context = look(Vec::new());
    let screen = context.frame.display.bounds;
    // The picture's left half is this button's.
    let half = Rect2D::new(0.0, 0.0, screen.width / 2.0, screen.height);
    context.frame.controls = Some(Arc::new(Controls { named: vec![control("Delete account", half)], ..Default::default() }));
    let click = json!({"type": "computer.click", "button": "left"});
    let about = json!({"type": "computer.text", "text": "@about pay the bill"});
    let commands = [go(10, 10), click.clone(), about, go(300, 10), click.clone(), go(310, 20), click.clone()];
    let decision = rig.step(&context, "input.text.append", "a", &commands).await;
    let reasons: Vec<_> = decision.actions.iter().map(|action| action.reason.as_str()).collect();
    assert_eq!(reasons, ["“Delete account”", "pay the bill", ""]);

    // The same place, but not the same click.
    let rest = [json!({"type": "computer.text", "text": "@about pay the bill"}), click.clone()];
    let twice = Rig::new(Service::new());
    let commands: Vec<_> = [go(10, 10), click.clone()].into_iter().chain(rest).collect();
    let decision_twice = twice.step(&look(Vec::new()), "input.text.append", "a", &commands).await;
    assert_eq!(plan(&decision_twice), ["click 10,10", "click 10,10"]);
    assert_eq!(decision_twice.actions[1].reason, "pay the bill");

    // The payment was put off. Skydive tries again, and does not say again what it is.
    let next = look(done(&decision.actions[..1]));
    let again = rig.step(&next, "computer.command.results", "b", &[go(300, 10), click.clone()]).await;
    assert_eq!(again.actions[0].reason, "pay the bill");
    let next = look(done(&again.actions));
    let other = rig.step(&next, "computer.command.results", "c", &[go(200, 10), click]).await;
    assert_eq!(other.actions[0].reason, "");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_for_the_screen_before_is_not_carried_out() {
    let rig = Rig::new(Service::new());
    let click = json!({"type": "computer.click", "button": "left"});
    let first = rig.step(&look(Vec::new()), "input.text.append", "a", &[go(10, 10), click.clone()]).await;
    rig.service.order("b", &[go(20, 20), click.clone()]).await;
    // Until it is there.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let play = async {
        let results = rig.service.results().await;
        rig.service.order("c", &[go(30, 30), click]).await;
        results
    };
    let next = look(done(&first.actions));
    let (decision, results) = tokio::join!(rig.decide(&next), play);
    let expected = [("a0", "succeeded"), ("a1", "succeeded"), ("b0", "skipped"), ("b1", "skipped")];
    assert_eq!(results, expected.map(|(id, status)| told(id, status)));
    assert_eq!(plan(&decision.unwrap()), ["click 30,30"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_word_in_between_does_not_end_the_task() {
    let rig = Rig::new(Service::new());
    let play = async {
        rig.service.hear("input.text.append").await;
        let said = json!({"type": "computer.ink", "tool": "text1", "points": ["9,9"], "text": "Opening it."});
        rig.service.order("a", &[said]).await;
        assert_eq!(rig.service.results().await, [told("a0", "succeeded")]);
        tokio::time::sleep(Duration::from_millis(600)).await;
        rig.service.order("b", &[json!({"type": "computer.press", "key": "enter"})]).await;
    };
    let context = look(Vec::new());
    let (decision, ()) = tokio::join!(rig.decide(&context), play);
    let decision = decision.unwrap();
    assert_eq!((plan(&decision), decision.done), (vec!["pressKey enter".to_owned()], false));
    assert_eq!(decision.spoken_reply, "Opening it.");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_that_is_called_done_ends_at_once() {
    let rig = Rig::new(Service::new());
    let play = async {
        rig.service.hear("input.text.append").await;
        rig.service.order("a", &[ink("@done It is KWrite.")]).await;
        // After other words, this would still count.
        tokio::time::sleep(Duration::from_millis(600)).await;
        rig.service.order("b", &[press("enter")]).await;
    };
    let context = look(Vec::new());
    let (last, ()) = tokio::join!(rig.decide(&context), play);
    let last = last.unwrap();
    assert_eq!((plan(&last), last.done, last.spoken_reply.as_str()), (Vec::new(), true, "It is KWrite."));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_called_done_after_a_failure_can_still_be_put_right() {
    let rig = Rig::new(Service::new());
    let first = rig.step(&look(Vec::new()), "input.text.append", "a", &[go(10, 10), click_now()]).await;
    let play = async {
        rig.service.results().await;
        rig.service.order("b", &[ink("@done Saved.")]).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        rig.service.order("c", &[click_now()]).await;
    };
    let next = look(vec![ActionOutcome::stale(&first.actions[0], "")]);
    let (again, ()) = tokio::join!(rig.decide(&next), play);
    let again = again.unwrap();
    assert_eq!((plan(&again), again.done), (vec!["click 10,10".to_owned()], false));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_called_done_in_one_plan_with_a_wait_is_looked_at_after_it() {
    let rig = Rig::new(Service::new());
    let commands = [json!({"type": "computer.sleep", "ms": 1000}), ink("@done Saved.")];
    let first = rig.step(&look(Vec::new()), "input.text.append", "a", &commands).await;
    assert_eq!((plan(&first), first.done), (vec!["wait 1000ms".to_owned()], false));
    // It is asked, and only then has the last word.
    let last = rig.step(&look(done(&first.actions)), "input.text.append", "b", &[ink("@done It is saved.")]).await;
    assert_eq!((last.done, last.spoken_reply.as_str()), (true, "It is saved."));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_called_done_before_its_effect_was_seen_is_looked_at_again() {
    // In one plan with the click, and while the click was carried out.
    for is_late in [false, true] {
        let rig = Rig::new(Service::new());
        let mut commands = vec![go(10, 10), click_now()];
        commands.extend((!is_late).then(|| ink("@done Saved.")));
        let first = rig.step(&look(Vec::new()), "input.text.append", "a", &commands).await;
        assert_eq!((plan(&first), first.done), (vec!["click 10,10".to_owned()], false));
        if is_late {
            rig.service.order("b", &[ink("@done Saved.")]).await;
            // Until it is there.
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        let missed = ActionOutcome::stale(&first.actions[0], "");
        let again = rig.step(&look(vec![missed]), "input.text.append", "c", &[click_now()]).await;
        assert_eq!((plan(&again), again.done), (vec!["click 10,10".to_owned()], false), "late: {is_late}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reply_counts_although_the_service_hangs_up() {
    let rig = Rig::new(Service::new());
    let play = async {
        rig.service.hear("input.text.append").await;
        let said = json!({"type": "computer.ink", "tool": "text1", "points": ["9,9"], "text": "Saved."});
        rig.service.order("a", &[said]).await;
        rig.service.say(json!({"type": "session.closed", "reason": "server_closed"})).await;
    };
    let context = look(Vec::new());
    let (decision, ()) = tokio::join!(rig.decide(&context), play);
    let decision = decision.unwrap();
    assert_eq!((decision.done, decision.spoken_reply.as_str()), (true, "Saved."));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_goodbye_during_the_last_action_counts_only_if_that_worked() {
    for (is_done, expected) in [(true, Ok("Saved.")), (false, Err("Skydive ended the task before its last action was done."))] {
        let rig = Rig::new(Service::new());
        let click = json!({"type": "computer.click", "button": "left"});
        let first = rig.step(&look(Vec::new()), "input.text.append", "a", &[go(10, 10), click]).await;
        let said = json!({"type": "computer.ink", "tool": "text1", "points": ["9,9"], "text": "Saved."});
        rig.service.order("b", &[said, json!({"type": "computer.stop"})]).await;
        rig.service.say(json!({"type": "session.closed", "reason": "server_closed"})).await;
        // Until it is there.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let action = &first.actions[0];
        let outcome = if is_done { ActionOutcome::success(action, "") } else { ActionOutcome::stale(action, "") };
        let last = rig.decide(&look(vec![outcome])).await;
        match expected {
            Ok(reply) => {
                let last = last.unwrap();
                assert_eq!((last.done, last.spoken_reply.as_str()), (true, reply));
            }
            Err(message) => assert_eq!(shown(last), message),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_blocked_task_and_a_refused_session_are_explained() {
    let rig = Rig::new(Service::new());
    let play = async {
        rig.service.hear("input.text.append").await;
        rig.service.say(json!({"type": "computer.safety.started", "check_id": "c"})).await;
        let explanation = "Reason: this sends money";
        let finished =
            json!({"type": "computer.safety.finished", "check_id": "c", "outcome": "blocked", "explanation": explanation});
        rig.service.say(finished).await;
    };
    let context = look(Vec::new());
    let (decision, ()) = tokio::join!(rig.decide(&context), play);
    assert_eq!(shown(decision), "Skydive's own safety check stopped this. Reason: this sends money");

    let error = json!({"type": "error", "error": {"code": "rate_limit_exceeded", "message": "secret-token"}});
    let rig = Rig::new(Service { greeting: error, ..Service::new() });
    assert_eq!(shown(rig.decide(&look(Vec::new())).await), "The limit of Skydive is reached. Try again later.");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_is_explained_and_not_asked_for_twice() {
    for (status, wait, message) in [
        (400, None, "Skydive answered in a way that Skyplane does not know. Its interface may have changed."),
        (401, None, "Your ChatGPT sign-in has expired. Use Codex once, or connect ChatGPT again."),
        (403, None, "Skydive does not admit this ChatGPT account, or does not admit Skyplane."),
        (429, Some(Duration::from_secs(90)), "The limit of Skydive is reached. Try again in 2 min."),
        (429, Some(Duration::MAX), "The limit of Skydive is reached. Try again in 307445734561825861 min."),
        (503, None, "Skydive is not available right now."),
    ] {
        let rig = Rig::new(Service { refusal: Some((status, wait)), ..Service::new() });
        assert_eq!(shown(rig.decide(&look(Vec::new())).await), message);
        assert_eq!(rig.service.sent("/realtime/sd").len(), 1, "{status}");
        if wait == Some(Duration::from_secs(90)) {
            assert_eq!(shown(rig.decide(&look(Vec::new())).await), message);
            assert_eq!(rig.service.sent("/realtime/sd").len(), 1, "the service was asked before its time");
        }
    }
    // Without access there is no use in asking for a session.
    let rig = Rig::new(Service { selection: (403, json!({})), ..Service::new() });
    assert!(shown(rig.decide(&look(Vec::new())).await).contains("does not admit"));
    assert!(rig.service.sent("/realtime/sd").is_empty());
}

#[tokio::test]
async fn nothing_is_sent_without_a_sign_in_a_picture_or_a_task() {
    for sign_in in
        [json!({"OPENAI_API_KEY": "sk-1", "tokens": null}), json!({"tokens": {"access_token": " "}}), json!("nonsense")]
    {
        let rig = Rig::signed_in(Service::new(), &sign_in);
        let message = "Sign in to ChatGPT with Codex first. Skydive takes no API key.";
        assert_eq!(shown(rig.decide(&look(Vec::new())).await), message);
        let health = rig.skydive.health_check().await;
        assert_eq!((health.is_ready(), health.reason.as_str()), (false, message));
        assert!(rig.service.requests.lock().unwrap().is_empty());
    }
    let rig = Rig::new(Service::new());
    assert!(rig.skydive.health_check().await.is_ready());
    let mut blind = look(Vec::new());
    blind.frame.jpeg = Arc::default();
    assert_eq!(shown(rig.decide(&blind).await), "Skydive needs to see the screen. Share it first.");
    let background = TurnContext { purpose: Purpose::Look, ..look(Vec::new()) };
    assert!(shown(rig.decide(&background).await).contains("cannot watch in the background"));
    assert!(rig.service.requests.lock().unwrap().is_empty());
}

/// The first step of a turn, in which the service sends these messages 35 ms apart.
async fn first_plan(rig: &Rig, messages: &[&[Value]]) -> ModelDecision {
    let play = async {
        rig.service.hear("input.text.append").await;
        for (at, commands) in messages.iter().enumerate() {
            rig.service.order(&format!("m{at}-"), commands).await;
            tokio::time::sleep(Duration::from_millis(35)).await;
        }
    };
    let context = look(Vec::new());
    let (decision, ()) = tokio::join!(rig.decide(&context), play);
    decision.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plan_in_several_messages_is_one_step() {
    let steps: [(&[&[Value]], &[&str]); 7] = [
        // An item for a list.
        (
            &[&[go(126, 182), click_now()], &[text("milk")], &[press("enter")]],
            &["click 126,182", "typeText milk", "pressKey enter"],
        ),
        // The whole text of a field anew.
        (
            &[
                &[go(37, 152), click_now()],
                &[hold("ctrl"), json!({"type": "computer.press", "character": "a"})],
                &[release(), text("Thursday")],
            ],
            &["click 37,152", "pressKey ctrl a", "typeText Thursday"],
        ),
        // The keys of a calculator.
        (
            &[&[go(42, 133), click_now()], &[go(94, 133), click_now()], &[go(146, 133)], &[click_now()]],
            &["click 42,133", "click 94,133", "click 146,133"],
        ),
        // A card that is moved to another column.
        (
            &[
                &[go(84, 225)],
                &[json!({"type": "computer.drag", "button": "left"})],
                &[go(150, 225)],
                &[go(250, 225)],
                &[go(300, 170), release()],
            ],
            &["drag 84,225 300,170 by 4"],
        ),
        // Two files of a list, and the button for both.
        (
            &[&[go(60, 99), click_now()], &[hold("ctrl"), go(64, 120)], &[click_now(), release()], &[go(160, 170), click_now()]],
            &["click 60,99", "click 64,120 ctrl", "click 160,170"],
        ),
        // A click with its label, which may come once the pointer is there.
        (&[&[go(72, 150)], &[text("@about delete song.mp3")], &[click_now()]], &["click 72,150"]),
        // Search in a page.
        (
            &[&[hold("cmd"), json!({"type": "computer.press", "character": "f"}), release()], &[text("1883")], &[press("enter")]],
            &["pressKey cmd f", "typeText 1883", "pressKey enter"],
        ),
    ];
    for (messages, expected) in steps {
        let rig = Rig::new(Service::new());
        assert_eq!(plan(&first_plan(&rig, messages).await), expected, "{messages:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_text_that_is_still_written_belongs_to_the_plan() {
    let rig = Rig::new(Service::new());
    let play = async {
        rig.service.hear("input.text.append").await;
        rig.service.order("a", &[go(10, 10), click_now()]).await;
        let update = |update: Value| json!({"type": "computer.commands", "batch_seq": 2, "updates": [update]});
        rig.service.say(update(json!({"op": "begin", "command_id": "b0", "command_type": "computer.text"}))).await;
        for part in ["Please call ", "me back ", "on Monday."] {
            tokio::time::sleep(Duration::from_millis(150)).await;
            rig.service.say(update(json!({"op": "delta", "command_id": "b0", "field": "text", "append": part}))).await;
        }
        let whole = text("Please call me back on Monday.");
        rig.service.say(update(json!({"op": "ready", "command_id": "b0", "command": whole}))).await;
    };
    let context = look(Vec::new());
    let (decision, ()) = tokio::join!(rig.decide(&context), play);
    assert_eq!(plan(&decision.unwrap()), ["click 10,10", "typeText Please call me back on Monday."]);
}

#[tokio::test(flavor = "multi_thread")]
async fn no_old_picture_is_sent_while_something_is_done() {
    let rig = Rig::new(Service::new());
    let first = rig.step(&look_at([200, 40, 40], Vec::new()), "input.text.append", "a", &[go(10, 10), click_now()]).await;
    let mut video = rig.service.line.lock().await.as_ref().unwrap().video.clone();
    // What was under way arrives.
    tokio::time::sleep(Duration::from_millis(300)).await;
    video.mark_unchanged();
    let another = timeout(Duration::from_millis(900), video.changed()).await;
    assert!(another.is_err(), "the picture from before the click was sent again");
    let play = async {
        rig.service.see([40, 40, 200]).await;
        // While Skydive thinks, the video goes on.
        video.mark_unchanged();
        timeout(LIMIT, video.changed()).await.expect("the video stopped").unwrap();
        rig.service.order("b", &[json!({"type": "computer.stop"})]).await;
    };
    let next = look_at([40, 40, 200], done(&first.actions));
    let (last, ()) = tokio::join!(rig.decide(&next), play);
    assert!(last.unwrap().done);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_typed_is_not_typed_again_by_a_plan_that_did_not_know() {
    for (between, expected) in [(None, "typeText Sí"), (Some(press("tab")), "pressKey tab")] {
        let rig = Rig::new(Service::new());
        let first = first_plan(&rig, &[&[go(125, 165), click_now()], &[text("José Núñez")]]).await;
        // It takes too long for Skydive, which begins anew.
        rig.service.order("late", &[go(120, 165), click_now()]).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let play = async {
            let results = rig.service.results().await;
            assert_eq!(results.last().unwrap(), &told("late1", "skipped"));
            let is_meant = between.is_some();
            rig.service.order("b", &between.into_iter().chain([text("José Núñez")]).collect::<Vec<_>>()).await;
            if !is_meant {
                assert_eq!(rig.service.results().await, [told("b0", "skipped")]);
                rig.service.order("c", &[text("Sí")]).await;
            }
        };
        let next = look(done(&first.actions));
        let (decision, ()) = tokio::join!(rig.decide(&next), play);
        assert_eq!(plan(&decision.unwrap())[0], expected);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_outdated_plan_is_dropped_as_a_whole() {
    let rig = Rig::new(Service::new());
    let first = first_plan(&rig, &[&[go(10, 10), click_now()]]).await;
    // Its beginning is there when the next step begins, and the rest comes after that.
    rig.service.order("late", &[go(50, 50)]).await;
    tokio::time::sleep(Duration::from_millis(30)).await;
    let play = async {
        tokio::time::sleep(Duration::from_millis(30)).await;
        rig.service.order("rest", &[click_now(), text("milk"), press("enter")]).await;
        let results = rig.service.results().await;
        rig.service.order("b", &[go(70, 70), click_now()]).await;
        results
    };
    let next = look(done(&first.actions));
    let (decision, results) = tokio::join!(rig.decide(&next), play);
    let dropped = ["late0", "rest0", "rest1", "rest2"].map(|id| told(id, "skipped"));
    assert_eq!(results[2..], dropped);
    assert_eq!(plan(&decision.unwrap()), ["click 70,70"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_that_was_missed_keeps_its_own_label() {
    let rig = Rig::new(Service::new());
    let two = [go(10, 10), text("@about delete a.txt"), click_now(), go(20, 20), text("@about send b.txt"), click_now()];
    let first = first_plan(&rig, &[&two]).await;
    let reasons: Vec<_> = first.actions.iter().map(|action| action.reason.as_str()).collect();
    assert_eq!(reasons, ["delete a.txt", "send b.txt"]);
    let again = rig.step(&look(Vec::new()), "computer.command.results", "b", &[go(10, 12), click_now()]).await;
    assert_eq!(again.actions[0].reason, "delete a.txt");
    // Once that is done, the label is used up.
    let other = rig.step(&look(done(&again.actions)), "computer.command.results", "c", &[go(30, 30), click_now()]).await;
    let last = rig.step(&look(done(&other.actions)), "computer.command.results", "d", &[go(40, 40), click_now()]).await;
    assert_eq!((other.actions[0].reason.as_str(), last.actions[0].reason.as_str()), ("", ""));
}

#[tokio::test(flavor = "multi_thread")]
async fn it_may_hang_up_after_a_reply_that_came_early() {
    let rig = Rig::new(Service::new());
    let first = first_plan(&rig, &[&[go(10, 10), click_now()]]).await;
    rig.service.order("late", &[ink("Saved.")]).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let play = async {
        rig.service.results().await;
        rig.service.say(json!({"type": "session.closed"})).await;
    };
    let next = look(done(&first.actions));
    let (last, ()) = tokio::join!(rig.decide(&next), play);
    let last = last.unwrap();
    assert_eq!((last.done, last.spoken_reply.as_str()), (true, "Saved."));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_text_can_be_typed_twice_on_purpose() {
    let rig = Rig::new(Service::new());
    let first = first_plan(&rig, &[&[text("ha")]]).await;
    let again = rig.step(&look(done(&first.actions)), "computer.command.results", "b", &[text("ha")]).await;
    assert_eq!(plan(&again), ["typeText ha"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_silent_service_is_shown_the_screen_and_asked_to_go_on() {
    let rig = Rig::new(Service::new());
    // A report that takes a while.
    let first = first_plan(&rig, &[&[go(74, 152), click_now()]]).await;
    let waiting = rig.decide(&look(done(&first.actions))).await.unwrap();
    assert!(!waiting.done && waiting.spoken_reply.is_empty());
    let [wait] = &waiting.actions[..] else { panic!("{:?}", waiting.actions) };
    assert_eq!(wait.kind, Kind::Wait);
    let play = async {
        let reminder = rig.service.hear("input.text.append").await;
        let words = reminder["text"].as_str().unwrap();
        assert!(words.contains("go on with it") && !words.contains("  "), "{reminder}");
        rig.service.see([40, 200, 40]).await;
        rig.service.order("b", &[go(123, 170), click_now()]).await;
    };
    let ready = look_at([40, 200, 40], done(&waiting.actions));
    let (decision, ()) = tokio::join!(rig.decide(&ready), play);
    assert_eq!(plan(&decision.unwrap()), ["click 123,170"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn words_about_an_old_screen_count_only_if_nothing_more_comes() {
    for goes_on in [true, false] {
        let rig = Rig::new(Service::new());
        let first = first_plan(&rig, &[&[go(120, 170), click_now()]]).await;
        rig.service.order("late", &[ink("The controls aren’t responding.")]).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let play = async {
            rig.service.results().await;
            if goes_on {
                rig.service.order("b", &[press("enter")]).await;
            }
        };
        let next = look(done(&first.actions));
        let (decision, ()) = tokio::join!(rig.decide(&next), play);
        let decision = decision.unwrap();
        if goes_on {
            assert_eq!((plan(&decision), decision.spoken_reply.as_str()), (vec!["pressKey enter".to_owned()], ""));
        } else {
            assert_eq!((decision.done, decision.spoken_reply.as_str()), (true, "The controls aren’t responding."));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reply_that_comes_twice_is_shown_once() {
    let rig = Rig::new(Service::new());
    let play = async {
        rig.service.hear("input.text.append").await;
        for prefix in ["a", "b"] {
            rig.service.order(prefix, &[ink("Call Ana moved to Done.")]).await;
            tokio::time::sleep(Duration::from_millis(460)).await;
        }
    };
    let context = look(Vec::new());
    let (decision, ()) = tokio::join!(rig.decide(&context), play);
    let decision = decision.unwrap();
    assert_eq!((decision.done, decision.spoken_reply.as_str()), (true, "Call Ana moved to Done."));
}

#[tokio::test(flavor = "multi_thread")]
async fn many_results_go_in_messages_that_the_service_takes() {
    let rig = Rig::new(Service::new());
    // The keys for 123456 + 98765 - 4321.
    let keys: Vec<_> = (0..18).flat_map(|at| [go(20 + at * 10, 100), click_now()]).collect();
    let first = first_plan(&rig, &[&keys]).await;
    assert_eq!(first.actions.len(), 18);
    let play = async {
        let mut results = Vec::new();
        while results.len() < keys.len() {
            let part = rig.service.results().await;
            assert!(part.len() <= 16, "the service refuses {} results at once", part.len());
            results.extend(part);
        }
        rig.service.order("b", &[ink("217900"), json!({"type": "computer.hangup"})]).await;
        results
    };
    let next = look(done(&first.actions));
    let (last, results) = tokio::join!(rig.decide(&next), play);
    let expected: Vec<_> = (0..36).map(|at| told(&format!("m0-{at}"), "succeeded")).collect();
    assert_eq!(results, expected, "each is answered once, in order");
    assert_eq!(last.unwrap().spoken_reply, "217900");
}

#[tokio::test(flavor = "multi_thread")]
async fn clicks_keep_the_keys_that_are_held() {
    let right = json!({"type": "computer.click", "button": "right"});
    let steps: [(&[Value], &[&str]); 4] = [
        (&[hold("shift"), go(10, 20), click_now(), release()], &["click 10,20 shift"]),
        (&[hold("ctrl"), hold("shift"), go(10, 20), right, release()], &["rightClick 10,20 ctrl shift"]),
        // Two clicks are a double click only if both are the same.
        (&[go(10, 20), click_now(), hold("ctrl"), click_now(), release()], &["click 10,20", "click 10,20 ctrl"]),
        (&[hold("ctrl"), go(10, 20), click_now(), release(), go(30, 20), click_now()], &["click 10,20 ctrl", "click 30,20"]),
    ];
    for (commands, expected) in steps {
        let rig = Rig::new(Service::new());
        assert_eq!(plan(&first_plan(&rig, &[commands]).await), expected, "{commands:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_safety_check_holds_nothing_up_that_was_there_before() {
    let rig = Rig::new(Service::new());
    let play = async {
        rig.service.hear("input.text.append").await;
        rig.service.order("a", &[go(72, 170), click_now()]).await;
        rig.service.say(json!({"type": "computer.safety.started", "check_id": "c"})).await;
        Instant::now()
    };
    let context = look(Vec::new());
    let (first, said_at) = tokio::join!(rig.decide(&context), play);
    assert!(said_at.elapsed() < Duration::from_secs(5), "it waited for the check");
    let first = first.unwrap();
    assert_eq!(plan(&first), ["click 72,170"]);
    // What it was about is stopped, also if that comes while the click is done.
    let blocked =
        json!({"type": "computer.safety.finished", "check_id": "c", "outcome": "blocked", "explanation": "It deletes."});
    rig.service.say(blocked).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let message = "Skydive's own safety check stopped this. It deletes.";
    assert_eq!(shown(rig.decide(&look(done(&first.actions))).await), message);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_skyplane_does_not_know_is_refused_and_does_no_harm() {
    let rig = Rig::new(Service::new());
    let play = async {
        rig.service.hear("input.text.append").await;
        rig.service.say(json!({"type": "computer.something.new", "updates": 7})).await;
        rig.service.say(json!(["no", "event"])).await;
        rig.service.say(json!({"type": "tool.call", "call_id": "t1", "name": "browse"})).await;
        assert_eq!(rig.service.hear("tool.result.submit").await["status"], "failed");
        let unknown = [
            json!({"type": "computer.confirm", "text": "Buy it?"}),
            json!({"type": "computer.hotkey", "name": "spotlight"}),
            json!({"type": "computer.hold", "character": "w"}),
            json!({"type": "computer.click", "button": "middle", "x": 5, "y": 5}),
            json!({"type": "computer.press", "key": "volume_up"}),
            json!({"type": "computer.text", "text": ""}),
            json!({"type": "computer.ink", "tool": "pen", "points": ["1,1", "9,9"]}),
            json!("nonsense"),
        ];
        rig.service.order("a", &unknown).await;
        let results = rig.service.results().await;
        let expected: Vec<_> = (0..unknown.len()).map(|at| told(&format!("a{at}"), "failed")).collect();
        rig.service.order("b", &[press("escape")]).await;
        assert_eq!(results, expected);
    };
    let context = look(Vec::new());
    let (decision, ()) = tokio::join!(rig.decide(&context), play);
    assert_eq!(plan(&decision.unwrap()).last().unwrap(), "pressKey escape");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_that_the_account_may_not_use_is_named_as_the_reason() {
    let error = json!({"type": "error", "error": {"code": "model_not_found", "param": "session.model"}});
    let rig = Rig::new(Service { greeting: error, ..Service::new() });
    let message = "This ChatGPT account cannot use this Skydive model. Choose another one in Settings, Agent.";
    assert_eq!(shown(rig.decide(&look(Vec::new())).await), message);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_next_task_gets_a_session_of_its_own() {
    let rig = Rig::new(Service::new());
    first_plan(&rig, &[&[go(10, 10), click_now()]]).await;
    // The user stopped the first one and asks for something else.
    let next = TurnContext { turn_id: "another".into(), user_instruction: "Open the menu".into(), ..look(Vec::new()) };
    let play = async {
        while rig.service.sent("/realtime/sd").len() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        while rig.service.hear("input.text.append").await["text"] != "Open the menu" {}
        rig.service.order("m0-", &[go(20, 20), click_now()]).await;
    };
    let (decision, ()) = tokio::join!(rig.decide(&next), play);
    assert_eq!(plan(&decision.unwrap()), ["click 20,20"], "an id from the session before is no repetition");
}

/// A screen that the test changes. `None` while something private is on it.
struct Changing(Mutex<Option<ScreenFrame>>);

impl Changing {
    fn show(&self, color: Option<[u8; 3]>) {
        *self.0.lock().unwrap() = color.map(|color| look_at(color, Vec::new()).frame);
    }
}

#[async_trait]
impl ScreenCapture for Changing {
    async fn latest_frame(&self) -> Result<ScreenFrame, CaptureError> {
        self.0.lock().unwrap().clone().ok_or_else(|| CaptureError("blocked".into()))
    }

    async fn fresh_frame(&self) -> Result<ScreenFrame, CaptureError> {
        self.latest_frame().await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_that_comes_late_is_seen_and_the_answer_rests_on_it() {
    const BEFORE: [u8; 3] = [200, 40, 40];
    const AFTER: [u8; 3] = [40, 40, 200];
    let rig = Rig::new(Service::new());
    let screen = Arc::new(Changing(Mutex::default()));
    screen.show(Some(BEFORE));
    let context = TurnContext { live: Some(LiveScreen(screen.clone())), ..look_at(BEFORE, Vec::new()) };
    let play = async {
        rig.service.hear("input.text.append").await;
        rig.service.see(BEFORE).await;
        // Nothing was sent or answered in between.
        screen.show(Some(AFTER));
        rig.service.see(AFTER).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        rig.service.order("a", &[go(120, 40), json!({"type": "computer.click", "button": "left"})]).await;
    };
    let (decision, ()) = tokio::join!(rig.decide(&context), play);
    let seen = decision.unwrap().seen.unwrap();
    assert!(seen.jpeg == look_at(AFTER, Vec::new()).frame.jpeg, "the click is for the new screen");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_right_after_a_change_rests_on_the_screen_before() {
    const BEFORE: [u8; 3] = [200, 40, 40];
    const AFTER: [u8; 3] = [40, 40, 200];
    let rig = Rig::new(Service::new());
    let screen = Arc::new(Changing(Mutex::default()));
    screen.show(Some(BEFORE));
    let context = TurnContext { live: Some(LiveScreen(screen.clone())), ..look_at(BEFORE, Vec::new()) };
    let play = async {
        rig.service.hear("input.text.append").await;
        rig.service.see(BEFORE).await;
        screen.show(Some(AFTER));
        rig.service.see(AFTER).await;
        rig.service.order("a", &[go(120, 40), json!({"type": "computer.click", "button": "left"})]).await;
    };
    let (decision, ()) = tokio::join!(rig.decide(&context), play);
    let seen = decision.unwrap().seen.unwrap();
    assert!(seen.jpeg == look_at(BEFORE, Vec::new()).frame.jpeg, "nobody answers a picture that fast");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_private_screen_does_not_get_into_the_video() {
    const BEFORE: [u8; 3] = [200, 40, 40];
    const AFTER: [u8; 3] = [40, 40, 200];
    let rig = Rig::new(Service::new());
    let screen = Arc::new(Changing(Mutex::default()));
    let context = TurnContext { live: Some(LiveScreen(screen.clone())), ..look_at(BEFORE, Vec::new()) };
    let play = async {
        rig.service.hear("input.text.append").await;
        rig.service.see(BEFORE).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        rig.service.see(BEFORE).await;
        // It goes on once the screen may be seen again.
        screen.show(Some(AFTER));
        rig.service.see(AFTER).await;
        rig.service.order("a", &[json!({"type": "computer.stop"})]).await;
    };
    let (decision, ()) = tokio::join!(rig.decide(&context), play);
    assert!(decision.unwrap().done);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_drag_rests_on_the_screen_that_it_began_on() {
    const BEFORE: [u8; 3] = [200, 40, 40];
    const AFTER: [u8; 3] = [40, 40, 200];
    let rig = Rig::new(Service::new());
    let screen = Arc::new(Changing(Mutex::default()));
    screen.show(Some(BEFORE));
    let context = TurnContext { live: Some(LiveScreen(screen.clone())), ..look_at(BEFORE, Vec::new()) };
    let play = async {
        rig.service.hear("input.text.append").await;
        rig.service.see(BEFORE).await;
        rig.service.order("a", &[go(30, 30), json!({"type": "computer.hold", "button": "left"})]).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        screen.show(Some(AFTER));
        tokio::time::sleep(Duration::from_secs(2)).await;
        rig.service.order("b", &[go(60, 50), json!({"type": "computer.release", "button": "left"})]).await;
    };
    let (decision, ()) = tokio::join!(rig.decide(&context), play);
    let decision = decision.unwrap();
    assert_eq!(decision.actions[0].kind, Kind::Drag);
    assert!(decision.seen.unwrap().jpeg == context.frame.jpeg, "its start is a place on the old screen");
}

#[tokio::test(flavor = "multi_thread")]
async fn another_window_that_looks_the_same_does_not_count_as_seen() {
    const COLOR: [u8; 3] = [200, 40, 40];
    let rig = Rig::new(Service::new());
    let context = look_at(COLOR, Vec::new());
    let other = ScreenFrame { window_title: "Another window".into(), ..context.frame.clone() };
    let screen = Arc::new(Changing(Mutex::new(Some(other))));
    let context = TurnContext { live: Some(LiveScreen(screen)), ..context };
    let play = async {
        rig.service.hear("input.text.append").await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        rig.service.order("a", &[json!({"type": "computer.text", "text": "hello"})]).await;
    };
    let (decision, ()) = tokio::join!(rig.decide(&context), play);
    assert_eq!(decision.unwrap().seen.unwrap().window_title, context.frame.window_title);
}

/// A service whose answer about the companion takes as long as the test wants from the second time on.
struct SlowChoice {
    service: Arc<Service>,
    asked: Mutex<usize>,
    may_answer: Arc<tokio::sync::Notify>,
}

#[async_trait]
impl Transport for SlowChoice {
    async fn send(&self, request: Request) -> Result<Response, Unreachable> {
        let is_later = request.body.is_none() && {
            let mut asked = self.asked.lock().unwrap();
            *asked += 1;
            *asked > 1
        };
        if is_later {
            self.may_answer.notified().await;
            let body = json!({"selection": {"available": true, "aeon_id": "new"}}).to_string().into();
            return Ok(Response { status: 200, body, retry_after: None });
        }
        self.service.send(request).await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_first_task_waits_for_the_companion() {
    let service = Service { selection: (200, json!({"selection": {"available": true, "aeon_id": "old"}})), ..Service::new() };
    let mut rig = Rig::new(service);
    let may_answer = Arc::new(tokio::sync::Notify::new());
    let slow = SlowChoice { service: rig.service.clone(), asked: Mutex::default(), may_answer: may_answer.clone() };
    rig.skydive = Arc::new(Skydive::new(None, rig._home.path().join("auth.json"), Arc::new(slow)));
    for (at, companion) in ["old", "old", "new"].into_iter().enumerate() {
        // The line of the task before is no use any more.
        *rig.service.line.lock().await = None;
        let context = TurnContext { turn_id: at.to_string(), ..look(Vec::new()) };
        let play = async {
            rig.service.hear("input.text.append").await;
            rig.service.order(&format!("{at}-"), &[json!({"type": "computer.stop"})]).await;
        };
        let (decision, ()) = tokio::join!(rig.decide(&context), play);
        assert!(decision.unwrap().done);
        let sent = rig.service.sent("/realtime/sd");
        assert_eq!(sent[at].body.as_ref().unwrap()["session"]["dot_id"], companion);
        if at == 1 {
            // The choice that was made meanwhile counts for the next task.
            may_answer.notify_one();
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}
