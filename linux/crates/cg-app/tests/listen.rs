//! `cloudglide voice listen` with a private PipeWire whose only microphone plays a recording.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const RECORDING: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../cg-speech/tests/speech/jfk.wav");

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
    let mut listening =
        start(env!("CARGO_BIN_EXE_cloudglide"), folder.path(), &["voice", "listen", "--model", "moonshine-streaming-small"]);
    let mut notes = BufReader::new(listening.0.stderr.take().unwrap());
    let mut note = String::new();
    while !note.contains("Listening") {
        note.clear();
        assert!(notes.read_line(&mut note).unwrap() > 0, "it ended before listening");
        eprint!("{note}");
    }

    let microphone = folder.path().join("microphone");
    std::thread::spawn(move || {
        let mut sound = std::fs::read(RECORDING).unwrap().split_off(44);
        sound.extend(vec![0; 16_000 * 2 * 3]);
        std::fs::OpenOptions::new().write(true).open(microphone).unwrap().write_all(&sound).unwrap();
    });
    let mut heard = String::new();
    for line in BufReader::new(listening.0.stdout.take().unwrap()).lines() {
        heard += &(line.unwrap().to_lowercase() + " ");
        println!("{heard}");
        if heard.contains("for your country") {
            break;
        }
    }
    assert!(heard.contains("my fellow americans") && heard.contains("what you can do for your country"), "{heard}");
}
