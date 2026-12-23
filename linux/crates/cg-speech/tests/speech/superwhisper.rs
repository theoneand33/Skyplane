use cg_core::ports::VoiceError;
use cg_speech::recognizer::Recognizer;
use cg_speech::superwhisper::{Mode, Superwhisper};
use cg_speech::wav;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

struct Installed {
    superwhisper: Superwhisper,
    folder: TempDir,
}

impl Installed {
    /// Its last dictation has the number the next one gets, as after a restart of its service.
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("superwhisper");
        let stand_in = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/speech/superwhisper.sh");
        std::os::unix::fs::symlink(stand_in, &program).unwrap();
        let installed = Self { superwhisper: Superwhisper::at(program), folder };
        installed.write("latest", r#"{"session_id":7,"createdAt":1700000000,"text":"An old secret"}"#);
        installed.write("latest_id", "7");
        installed.write("answer", r#""text":" Open the door. ""#);
        installed
    }

    fn write(&self, name: &str, content: &str) {
        std::fs::write(self.folder.path().join(name), content).unwrap();
    }

    fn lines(&self, name: &str) -> Vec<String> {
        let content = std::fs::read_to_string(self.folder.path().join(name)).unwrap_or_default();
        content.lines().map(Into::into).collect()
    }

    async fn transcribe(&self) -> Result<String, VoiceError> {
        self.superwhisper.transcribe(sound(), &CancellationToken::new()).await
    }

    async fn until(&self, condition: impl Fn(&Self) -> bool) {
        for _ in 0..1_000 {
            if condition(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("it never happened: {:?}", self.lines("calls"));
    }
}

fn sound() -> Arc<[f32]> {
    (0..1_600).map(|at| (at as f32 / 10.0).sin() * 0.5).collect()
}

#[tokio::test]
async fn a_sentence_becomes_its_text_and_leaves_no_file() {
    let installed = Installed::new();
    assert_eq!(installed.transcribe().await.unwrap(), "Open the door.");
    let heard = wav::read(&installed.folder.path().join("heard.wav")).unwrap();
    assert_eq!(heard.len(), sound().len());
    assert!(heard.iter().zip(sound().iter()).all(|(heard, said)| (heard - said).abs() < 0.001));
    let files = installed.lines("files");
    assert!(files.len() == 1 && !Path::new(&files[0]).exists(), "{files:?}");
    assert!(installed.lines("surplus").is_empty(), "`--insert` would type into the user's window");
}

#[tokio::test]
async fn it_waits_while_superwhisper_is_busy() {
    let installed = Installed::new();
    installed.write("busy", "1\n2\n");
    assert_eq!(installed.transcribe().await.unwrap(), "Open the door.");
    assert_eq!(installed.lines("calls").iter().filter(|call| *call == "transcribe").count(), 3);
}

#[tokio::test]
async fn its_own_reason_is_told() {
    let installed = Installed::new();
    installed.write("answer", r#""error":"No internet connection""#);
    assert_eq!(installed.transcribe().await.unwrap_err().0, "Superwhisper: No internet connection");
}

#[tokio::test]
async fn a_dictation_of_the_user_is_never_taken_for_the_answer() {
    let installed = Installed::new();
    installed.write("latest_id", "8");
    installed.write("answer", r#""text":"A private letter""#);
    let error = installed.transcribe().await.unwrap_err().0;
    assert!(error.contains("another dictation"), "{error}");
}

#[tokio::test]
async fn it_gets_one_sentence_at_a_time_even_after_a_cancelled_one() {
    let installed = Installed::new();
    installed.write("stuck", "");
    let cancel = CancellationToken::new();
    let (first, second) = tokio::join!(installed.superwhisper.transcribe(sound(), &cancel), async {
        installed.until(|installed| installed.lines("calls").contains(&"read".into())).await;
        cancel.cancel();
        // The cancelled one is still being worked on.
        let second = tokio::spawn({
            let superwhisper = installed.superwhisper.clone();
            async move { superwhisper.transcribe(sound(), &CancellationToken::new()).await }
        });
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(installed.lines("files").len(), 1);
        std::fs::remove_file(installed.folder.path().join("stuck")).unwrap();
        second.await.unwrap()
    });
    assert!(first.is_err());
    assert_eq!(second.unwrap(), "Open the door.");
    assert_eq!(installed.lines("files").len(), 2);
}

#[tokio::test]
async fn its_mode_says_where_the_sound_goes() {
    let installed = Installed::new();
    let modes =
        [("cloud", Some(Mode::Cloud)), ("offline", Some(Mode::Offline)), ("offline_lite", Some(Mode::Offline)), ("new", None)];
    for (processing, mode) in modes {
        installed.write("mode", &format!(r#"{{"processing":"{processing}"}}"#));
        assert_eq!(installed.superwhisper.mode().await, mode);
    }
}

#[tokio::test]
async fn it_has_to_be_there() {
    let gone = Superwhisper::at("/nonexistent/superwhisper".into());
    assert!(gone.transcribe(sound(), &CancellationToken::new()).await.is_err());
    assert_eq!(gone.mode().await, None);
}
