use cg_core::assistant::Cue;
use cg_desktop::sounds::{Sounds, samples};
use std::fs::{OpenOptions, Permissions};
use std::io::{Read, stdin};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// A PipeWire whose only loudspeaker is a pipe.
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
        tunnel.mode = sink, pipe.filename = "FOLDER/loudspeaker"
        audio.format = S16LE, audio.rate = 48000, audio.channels = 1
        stream.props = { node.name = "loudspeaker", media.class = "Audio/Sink" }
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

/// How long PipeWire and WirePlumber may take for anything the test waits for.
const LIMIT: Duration = Duration::from_secs(20);

/// Ends the program with the test, however the test ends.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(program: &Path, folder: &Path, arguments: &[&str]) -> Running {
    let mut command = Command::new(program);
    command.args(arguments).envs(["XDG_RUNTIME_DIR", "XDG_STATE_HOME", "XDG_CONFIG_HOME"].map(|name| (name, folder)));
    command.env_remove("DBUS_SESSION_BUS_ADDRESS").stdout(Stdio::null()).stderr(Stdio::null());
    Running(command.spawn().unwrap_or_else(|error| panic!("{}: {error}", program.display())))
}

fn wait_until(what: &str, mut is_so: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_so() {
        assert!(start.elapsed() < LIMIT, "{what} within {LIMIT:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn energy(sound: impl Iterator<Item = f64>) -> f64 {
    sound.map(|sample| sample * sample).sum()
}

/// Runs only as a child of the test below, which sets where PipeWire is and ends the input when it has
/// heard enough.
#[test]
#[ignore = "part of a_sound_reaches_the_loudspeaker_once"]
fn plays_a_sound_twice_at_once() {
    if std::env::var_os("CLOUDGLIDE_TEST_SOUND").is_some() {
        let sounds = Sounds::default();
        sounds.play(Cue::Done);
        sounds.play(Cue::Done);
        stdin().read_to_end(&mut Vec::new()).unwrap();
    }
}

#[test]
#[ignore = "needs pipewire and wireplumber"]
fn a_sound_reaches_the_loudspeaker_once() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::set_permissions(folder.path(), Permissions::from_mode(0o700)).unwrap();
    let config = folder.path().join("test.conf");
    std::fs::write(&config, PIPEWIRE.replace("FOLDER", folder.path().to_str().unwrap())).unwrap();
    let server = start(Path::new("pipewire"), folder.path(), &["-c", config.to_str().unwrap()]);
    let pipe = folder.path().join("loudspeaker");
    wait_until("PipeWire makes the pipe", || pipe.exists());
    // Also open for writing, so that opening and reading never wait for PipeWire to do the same.
    let mut loudspeaker = OpenOptions::new().read(true).write(true).open(pipe).unwrap();
    let (pieces, arrived) = mpsc::channel();
    std::thread::spawn(move || {
        let mut piece = [0; 4096];
        while let Ok(length) = loudspeaker.read(&mut piece) {
            if pieces.send(piece[..length].to_vec()).is_err() {
                return;
            }
        }
    });
    let manager = start(Path::new("wireplumber"), folder.path(), &[]);
    wait_until("WirePlumber chooses the loudspeaker", || {
        let mut asked = Command::new("wpctl");
        asked.args(["inspect", "@DEFAULT_AUDIO_SINK@"]).env("XDG_RUNTIME_DIR", folder.path());
        asked.output().unwrap().status.success()
    });
    let mut player = Command::new(std::env::current_exe().unwrap());
    player.args(["--ignored", "--exact", "sounds::plays_a_sound_twice_at_once"]).stdin(Stdio::piped()).stdout(Stdio::null());
    player.env("CLOUDGLIDE_TEST_SOUND", "1").env("XDG_RUNTIME_DIR", folder.path());
    let mut player = Running(player.spawn().unwrap());

    let expected = energy(samples(Cue::Done).into_iter().map(f64::from));
    let mut heard: Vec<u8> = Vec::new();
    let mut share = || {
        heard.extend(arrived.try_iter().flatten());
        energy(heard.as_chunks().0.iter().map(|sample| f64::from(i16::from_le_bytes(*sample)) / 32768.0)) / expected
    };
    wait_until("the sound arrives", || share() > 0.7);
    // A second sound would have started with the first. Cloudglide gives up on one after a second.
    std::thread::sleep(Duration::from_secs(1));
    let share = share();
    drop(player.0.stdin.take());
    assert!(player.0.wait().unwrap().success());
    drop((manager, server));
    assert!((0.7..1.3).contains(&share), "{share} of the sound arrived");
}

#[test]
fn every_sound_is_short_quiet_and_free_of_clicks() {
    let all = [Cue::ListeningStarted, Cue::ListeningStopped, Cue::Cancelled, Cue::Clicked, Cue::Drawing, Cue::Done];
    for cue in all {
        let sound = samples(cue);
        let loudest = sound.iter().fold(0.0f32, |loudest, sample| loudest.max(sample.abs()));
        assert!((0.02..0.2).contains(&loudest), "{cue:?} reaches {loudest}");
        assert!((1_600..=7_680).contains(&sound.len()), "{cue:?} has {} samples", sound.len());
        let (first, last) = (sound[0].abs(), sound[sound.len() - 1].abs());
        assert!(first < 0.001 && last < 0.001, "{cue:?} starts at {first} and ends at {last}");
    }
}
