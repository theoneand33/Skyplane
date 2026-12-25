//! Skydive against a stand-in for its service: a real WebRTC connection that stays on this computer.

use crate::api::header;
use crate::support::{context, shown};
use async_trait::async_trait;
use cg_core::controls::{Control, Controls};
use cg_core::models::{ActionOutcome, DesktopAction, DesktopActionKind as Kind, ModelDecision, Rect2D, TurnContext};
use cg_core::ports::{ModelProvider, ProviderError};
use cg_providers::api::{Request, Response, Transport, Unreachable};
use cg_providers::skydive::Skydive;
use openh264::decoder::Decoder;
use openh264::formats::YUVSource;
use rtc::data_channel::RTCDataChannelInit;
use rtc::rtp::codec::h264::H264Packet;
use rtc::rtp::packetizer::Depacketizer;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;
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
        tokio::time::sleep(Duration::from_millis(1_700)).await;
        rig.service.order("b", &[json!({"type": "computer.press", "key": "enter"})]).await;
    };
    let context = look(Vec::new());
    let (decision, ()) = tokio::join!(rig.decide(&context), play);
    let decision = decision.unwrap();
    assert_eq!((plan(&decision), decision.done), (vec!["pressKey enter".to_owned()], false));
    assert_eq!(decision.spoken_reply, "Opening it.");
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
    let background = TurnContext { turn_id: format!("{}1", TurnContext::LOOK), ..look(Vec::new()) };
    assert!(shown(rig.decide(&background).await).contains("cannot watch in the background"));
    assert!(rig.service.requests.lock().unwrap().is_empty());
}
