//! `skyplane-desktop voice listen` with a private PipeWire whose only microphone plays a recording.
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const RECORDING: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../cg-speech/tests/speech/jfk.wav");

/// 16-bit samples at 16 kHz.
const BYTES_PER_SECOND: usize = 32_000;

const PIPEWIRE: &str = r#"
context.properties = { core.daemon = true, core.name = pipewire-0 }
context.spa-libs = { audio.convert.* = audioconvert/libspa-audioconvert, support.* = support/libspa-support }
context.modules = [
    { name = libpipewire-module-protocol-native }
    { name = libpipewire-module-metadata }
    { name = libpipewire-module-spa-node-factory }
    { name = libpipewire-module-client-node }
    { name = libpipewire-module-access }
    { name = libpipewire-module-adapter }
    { name = libpipewire-module-link-factory }
    { name = libpipewire-module-session-manager }
    { name = libpipewire-module-pipe-tunnel
      args = {
        tunnel.mode = source, pipe.filename = "FOLDER/microphone"
        audio.format = S16LE, audio.rate = 16000, audio.channels = 1
        stream.props = { node.name = "microphone", media.class = "Audio/Source" }
      }
    }
]
context.objects = [
    { factory = metadata, args = { metadata.name = default } }
    { factory = spa-node-factory
      args = { factory.name = support.node.driver, node.name = Dummy-Driver, node.group = pipewire.dummy, priority.driver = 20000 }
    }
]
"#;

/// Ends the program with the test, however the test ends.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(program: &str, folder: &Path, arguments: &[&str]) -> Running {
    let child = Command::new(program)
        .args(arguments)
        .env("XDG_RUNTIME_DIR", folder)
        .env("XDG_STATE_HOME", folder)
        .env("XDG_CONFIG_HOME", folder)
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("{program}: {error}"));
    Running(child)
}

#[test]
#[ignore = "needs pipewire, wireplumber and a voice model"]
fn what_is_said_into_the_microphone_is_printed() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::set_permissions(folder.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let config = folder.path().join("test.conf");
    std::fs::write(&config, PIPEWIRE.replace("FOLDER", folder.path().to_str().unwrap())).unwrap();

    let _server = start("pipewire", folder.path(), &["-c", config.to_str().unwrap()]);
    std::thread::sleep(Duration::from_millis(500));
    let _manager = start("wireplumber", folder.path(), &[]);
    std::thread::sleep(Duration::from_millis(1500));
    let mut listening = start(
        env!("CARGO_BIN_EXE_skyplane-desktop"),
        folder.path(),
        &["voice", "listen", "--model", "moonshine-streaming-small"],
    );
    let mut notes = BufReader::new(listening.0.stderr.take().unwrap());
    let mut note = String::new();
    while !note.contains("Listening") {
        note.clear();
        assert!(notes.read_line(&mut note).unwrap() > 0, "it ended before listening");
        eprint!("{note}");
    }

    let microphone = folder.path().join("microphone");
    std::thread::spawn(move || {
        let silence = |seconds: usize| vec![0; BYTES_PER_SECOND * seconds];
        let recording = std::fs::read(RECORDING).unwrap().split_off(44);
        let sound = [silence(1), recording, silence(2)].concat();
        let mut microphone = std::fs::OpenOptions::new().write(true).open(microphone).unwrap();
        // As fast as it was spoken: the pipe throws away what does not fit its buffer.
        let start = Instant::now();
        for (index, piece) in (0..).zip(sound.chunks(BYTES_PER_SECOND / 50)) {
            std::thread::sleep((start + Duration::from_millis(20) * index).saturating_duration_since(Instant::now()));
            microphone.write_all(piece).unwrap();
        }
    });
    let (lines, printed) = mpsc::channel();
    let output = BufReader::new(listening.0.stdout.take().unwrap());
    std::thread::spawn(move || output.lines().map_while(Result::ok).try_for_each(|line| lines.send(line)));
    let mut heard = String::new();
    while let Ok(line) = printed.recv_timeout(Duration::from_secs(20)) {
        heard += &(line.to_lowercase() + " ");
        if heard.contains("for your country") {
            break;
        }
    }
    assert!(heard.contains("my fellow americans") && heard.contains("what you can do for your country"), "{heard}");
}
