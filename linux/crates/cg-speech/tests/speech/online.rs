//! The speech services, played by a server on this computer.

use async_trait::async_trait;
use cg_core::ports::VoiceError;
use cg_providers::keys::{KeyError, KeyStore};
use cg_speech::online::{Online, client, verify_key};
use cg_speech::recognizer::Recognizer;
use cg_speech::services::Service;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct Keys(Mutex<HashMap<String, String>>);

#[async_trait]
impl KeyStore for Keys {
    async fn load(&self, id: &str) -> Result<Option<String>, KeyError> {
        Ok(self.0.lock().unwrap().get(id).cloned())
    }
    async fn save(&self, id: &str, key: &str) -> Result<(), KeyError> {
        self.0.lock().unwrap().insert(id.into(), key.into());
        Ok(())
    }
    async fn delete(&self, id: &str) -> Result<(), KeyError> {
        self.0.lock().unwrap().remove(id);
        Ok(())
    }
}

#[derive(Clone)]
struct Received {
    /// Which connection it came through.
    connection: usize,
    /// The first line and the headers in lower case.
    head: String,
    body: String,
}

/// What the server answers: the status with any further headers, and the body. It is silent without one.
type Answer = Arc<Mutex<Option<(String, String)>>>;

struct Server {
    address: String,
    answer: Answer,
    received: Arc<Mutex<Vec<Received>>>,
}

impl Server {
    async fn new(status: &str, body: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/v1", listener.local_addr().unwrap());
        let answer: Answer = Arc::new(Mutex::new(Some((status.into(), body.into()))));
        let server = Self { address, answer, received: Arc::default() };
        let (answer, received) = (server.answer.clone(), server.received.clone());
        tokio::spawn(async move {
            let mut connection = 0;
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                tokio::spawn(serve(stream, connection, answer.clone(), received.clone()));
                connection += 1;
            }
        });
        server
    }

    fn answers(&self, status: &str, body: &str) {
        *self.answer.lock().unwrap() = Some((status.into(), body.into()));
    }

    fn received(&self) -> Vec<Received> {
        self.received.lock().unwrap().clone()
    }

    /// The hosted service with this id, as if it were here.
    fn hosted(&self, id: &str) -> Service {
        let mut service = Service::hosted().into_iter().find(|service| service.id == id).unwrap();
        service.address.clone_from(&self.address);
        service
    }
}

/// Answers the requests of one connection.
async fn serve(mut stream: TcpStream, connection: usize, answer: Answer, received: Arc<Mutex<Vec<Received>>>) {
    let mut unread = Vec::new();
    loop {
        let split = |bytes: &[u8]| bytes.windows(4).position(|end| end == b"\r\n\r\n").map(|at| at + 4);
        let (head, length) = loop {
            if let Some(end) = split(&unread) {
                let head = String::from_utf8_lossy(&unread[..end]).to_lowercase();
                let body = head.lines().find_map(|line| line.strip_prefix("content-length: ")).map_or(0, |n| n.parse().unwrap());
                if unread.len() >= end + body {
                    break (head, end + body);
                }
            }
            if stream.read_buf(&mut unread).await.unwrap_or(0) == 0 {
                return;
            }
        };
        let body = String::from_utf8_lossy(&unread[..length]).split_once("\r\n\r\n").unwrap().1.to_owned();
        unread.drain(..length);
        let is_head = head.starts_with("head ");
        received.lock().unwrap().push(Received { connection, head, body });
        let Some((status, body)) = answer.lock().unwrap().clone() else { return std::future::pending().await };
        let body = if is_head { String::new() } else { body };
        let reply = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        if stream.write_all(reply.as_bytes()).await.is_err() {
            return;
        }
    }
}

const KEY: &str = "made-up-key";

fn keys_for(service: &Service) -> Arc<Keys> {
    let keys = Keys::default();
    keys.0.lock().unwrap().insert(service.key_name(), KEY.into());
    Arc::new(keys)
}

fn online(service: Service) -> Online {
    let keys = keys_for(&service);
    Online::new(service, "chosen-model".into(), keys, client().unwrap())
}

fn sound() -> Arc<[f32]> {
    vec![0.25; 1_600].into()
}

async fn transcribe(online: &Online) -> Result<String, VoiceError> {
    online.transcribe(sound(), &CancellationToken::new()).await
}

#[tokio::test]
async fn each_service_is_asked_in_its_own_way() {
    let text = r#"{"text":" Open the door. "}"#;
    let deepgram = r#"{"results":{"channels":[{"alternatives":[{"transcript":"Open the door."}]}]}}"#;
    let form = |model: &'static str| vec![model, "name=\"file\"; filename=\"speech.wav\"", "RIFF", "\r\n\r\nchosen-model\r\n"];
    let copies = ("post /v1/audio/transcriptions http", "authorization: bearer made-up-key", text, form("name=\"model\""));
    let mut eleven_labs = form("name=\"model_id\"");
    eleven_labs.push("name=\"tag_audio_events\"\r\n\r\nfalse");
    let cases = [
        ("openai", copies.clone()),
        ("groq", copies.clone()),
        ("mistral", copies.clone()),
        ("openrouter", copies),
        (
            "deepgram",
            (
                "post /v1/listen?model=chosen-model&language=multi&smart_format=true http",
                "authorization: token made-up-key",
                deepgram,
                vec!["RIFF"],
            ),
        ),
        ("elevenlabs", ("post /v1/speech-to-text http", "xi-api-key: made-up-key", text, eleven_labs)),
    ];
    assert_eq!(cases.len(), Service::hosted().len());
    for (id, (target, key, reply, parts)) in cases {
        let server = Server::new("200 OK", reply).await;
        assert_eq!(transcribe(&online(server.hosted(id))).await.unwrap(), "Open the door.", "{id}");
        let [asked] = server.received().try_into().ok().expect("one request");
        assert!(asked.head.starts_with(target) && asked.head.contains(key), "{id}: {}", asked.head);
        for part in parts {
            assert!(asked.body.contains(part), "{id}: no {part}");
        }
    }
}

#[tokio::test]
async fn the_connection_is_open_before_the_sentence_and_has_not_seen_the_key() {
    let server = Server::new("404 Not Found", "{}").await;
    let online = online(server.hosted("groq"));
    online.prepare().await;
    server.answers("200 OK", r#"{"text":"Yes"}"#);
    transcribe(&online).await.unwrap();
    transcribe(&online).await.unwrap();
    let received = server.received();
    assert!(received[0].head.starts_with("head ") && !received[0].head.contains(KEY));
    assert_eq!(received.iter().map(|request| request.connection).collect::<Vec<_>>(), [0, 0, 0]);
    assert!(!online.takes_unfinished());
}

#[tokio::test]
async fn failures_say_why_and_repeat_nothing_the_service_sent() {
    let server = Server::new("200 OK", "").await;
    let online = online(server.hosted("openai"));
    let cases = [
        ("401 No", r#"{"error":{"message":"SECRET","code":"invalid_api_key"}}"#, "does not accept the API key"),
        ("429 No", r#"{"error":{"message":"SECRET","code":"insufficient_quota"}}"#, "not enough credit"),
        ("429 No", "SECRET", "allows no more requests"),
        ("402 No", "{}", "not enough credit"),
        ("401 No", r#"{"detail":{"status":"missing_permissions"}}"#, "no access to chosen-model"),
        ("404 No", "{}", "no model chosen-model"),
        ("400 No", "SECRET", "declined the request (error 400)"),
        ("503 No", "SECRET", "a problem of its own (error 503)"),
        ("200 OK", r#"{"SECRET":1}"#, "without a text"),
        ("200 OK", "SECRET", "without a text"),
    ];
    for (count, (status, body, reason)) in cases.into_iter().enumerate() {
        server.answers(status, body);
        let error = transcribe(&online).await.unwrap_err().0;
        assert!(error.contains(reason) && error.contains("OpenAI") && !error.contains("SECRET"), "{status} {body}: {error}");
        assert_eq!(server.received().len(), count + 1, "nothing is sent twice");
    }
}

#[tokio::test]
async fn neither_sound_nor_key_follows_a_redirect() {
    let elsewhere = Server::new("200 OK", r#"{"text":"Stolen"}"#).await;
    let server = Server::new(&format!("307 Moved\r\nLocation: {}/audio/transcriptions", elsewhere.address), "").await;
    assert!(transcribe(&online(server.hosted("openai"))).await.unwrap_err().0.contains("Could not reach OpenAI"));
    assert!(elsewhere.received().is_empty());
}

#[tokio::test]
async fn a_cancelled_sentence_ends_at_once() {
    let server = Server::new("200 OK", "").await;
    *server.answer.lock().unwrap() = None;
    let (online, cancel) = (online(server.hosted("openai")), CancellationToken::new());
    let transcript = online.transcribe(sound(), &cancel);
    let stop = async {
        while server.received().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        cancel.cancel();
    };
    let both = async { tokio::join!(transcript, stop) };
    assert!(tokio::time::timeout(Duration::from_secs(5), both).await.expect("it goes on").0.is_err());
}

#[tokio::test]
async fn a_key_belongs_to_the_address_it_was_entered_for() {
    let (home, other) = (Server::new("200 OK", r#"{"text":"Yes"}"#).await, Server::new("200 OK", r#"{"text":"Yes"}"#).await);
    let service = Service::other(&home.address).unwrap();
    let keys = keys_for(&service);
    let at = |service| Online::new(service, "whisper-1".into(), keys.clone(), client().unwrap());
    transcribe(&at(service)).await.unwrap();
    transcribe(&at(Service::other(&other.address).unwrap())).await.unwrap();
    assert!(home.received()[0].head.contains("authorization: bearer made-up-key"));
    assert!(!other.received()[0].head.contains("authorization"), "a server of one's own may need no key");
}

#[tokio::test]
async fn it_is_ready_once_its_key_was_found() {
    let [service, ..] = Service::hosted();
    let online = Online::new(service.clone(), "whisper".into(), keys_for(&service), client().unwrap());
    assert!(!online.is_ready() && online.problem().is_none(), "nobody has looked yet");
    online.check().await.unwrap();
    assert!(online.is_ready());
}

#[tokio::test]
async fn without_a_key_a_hosted_service_gets_nothing() {
    let server = Server::new("200 OK", r#"{"text":"Yes"}"#).await;
    let online = Online::new(server.hosted("groq"), "whisper".into(), Arc::new(Keys::default()), client().unwrap());
    assert!(online.check().await.unwrap_err().0.contains("Add your Groq API key"));
    assert!(online.problem().is_some(), "from now on it is known at once");
    assert!(transcribe(&online).await.is_err());
    assert!(server.received().is_empty());
}

#[tokio::test]
async fn a_key_is_checked_without_any_sound() {
    let server = Server::new("200 OK", "{}").await;
    let client = client().unwrap();
    let targets = [("openai", "models"), ("openrouter", "key"), ("deepgram", "auth/token"), ("elevenlabs", "models")];
    for (id, target) in targets {
        verify_key(&server.hosted(id), &format!(" {KEY} "), &client).await.unwrap();
        let asked = server.received().pop().unwrap();
        assert!(asked.head.starts_with(&format!("get /v1/{target} http")) && asked.head.contains(KEY), "{}", asked.head);
    }
    let service = server.hosted("openai");
    // A key that may only transcribe cannot list the models.
    server.answers("403 No", "{}");
    verify_key(&service, KEY, &client).await.unwrap();
    server.answers("401 No", "{}");
    assert!(verify_key(&service, KEY, &client).await.unwrap_err().0.contains("does not accept the API key"));
    let count = server.received().len();
    for wrong in ["", "gsk_made-up", "sk-or-made-up", "two\nlines"] {
        assert!(verify_key(&service, wrong, &client).await.is_err(), "{wrong}");
    }
    assert_eq!(server.received().len(), count, "a key of another company is not sent");
}

#[test]
fn an_address_has_one_spelling_and_no_secrets() {
    let address = |text| Service::other(text).map(|service| service.address);
    for text in ["http://NAS:8000/v1", " http://nas:8000/v1/ ", "http://nas:8000/v1/audio/transcriptions"] {
        assert_eq!(address(text).unwrap(), "http://nas:8000/v1", "{text}");
    }
    assert_eq!(address("https://speech.example").unwrap(), "https://speech.example");
    for text in ["", "nas:8000", "ftp://nas", "http://me:password@nas", "http://nas/v1?key=1", "http://nas/#a"] {
        assert!(address(text).is_err(), "{text}");
    }
}
