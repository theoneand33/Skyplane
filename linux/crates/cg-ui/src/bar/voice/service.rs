//! The key, the model and the address of a speech service.

use crate::bar::Bar;
use crate::bar::parts::{Question, answers, asks, problem};
use crate::look::{enabled, kit, primary, quiet, secondary};
use crate::setup::{SetupOrder, SetupView, VoiceKind};
use rune::{El, TextEdit, col, el, row};
use rune_kit::TextInput;
use std::collections::HashMap;

const MODEL_KEY: &str = "voice-model";
const BUTTON: f32 = 112.0;

/// The model at the chosen speech service.
fn service_model(setup: &SetupView) -> Option<&str> {
    match &setup.voice()?.kind {
        VoiceKind::Service(service) => Some(&service.model),
        VoiceKind::Model { .. } | VoiceKind::Superwhisper { .. } => None,
    }
}

fn field(
    key: &str,
    label: String,
    hint: &str,
    typed: &TextEdit,
    edit: impl Fn(&mut Bar) -> &mut TextEdit + 'static,
    submit: impl Fn(&mut Bar) + 'static,
    is_secret: bool,
) -> El {
    let input = TextInput::new(typed).label(label).placeholder(hint.to_owned()).width(None);
    let input = if is_secret { input.secure() } else { input };
    let input = input.on_edit(edit).on_submit(move |bar: &mut Bar, _| submit(bar)).build(&kit()).key(key.to_owned());
    el().grow(1.0).min_w(0.0).child(input)
}

fn line() -> El {
    row().w_full().gap(8.0).items_center()
}

fn model(bar: &Bar, name: &str, submit: impl Fn(&mut Bar) + 'static) -> El {
    let label = format!("Model at {name}");
    field(MODEL_KEY, label, "Model", &bar.fields.voice.model, |bar| &mut bar.fields.voice.model, submit, false)
}

/// `None` for a voice of this computer.
pub(in crate::bar) fn form(bar: &Bar) -> Option<El> {
    let voice = bar.setup.voice()?;
    let VoiceKind::Service(service) = &voice.kind else { return None };
    let lines = if voice.is_ready {
        vec![connected(bar, &voice.name, &service.model, service.is_own)]
    } else {
        unconnected(bar, voice.id, &voice.name, service.is_own)
    };
    let failure = bar.setup.voice_problem.as_deref().map(problem);
    Some(col().w_full().gap(8.0).children(lines).children(failure))
}

fn connected(bar: &Bar, name: &str, current: &str, is_own: bool) -> El {
    if bar.fields.asking == Some(Question::ForgetVoice) {
        let (question, answer) =
            if is_own { ("Forget this address and its key?", "Forget") } else { ("Remove this key?", "Remove key") };
        let keep = secondary("voice-keep", "Keep").w(BUTTON).px(0.0);
        let answers = answers(keep, secondary("voice-remove", answer), |bar| bar.set_up(SetupOrder::DisconnectVoice));
        return line().child(quiet(question, 12.0).wrap().grow(1.0).min_w(0.0)).children(answers);
    }
    let use_model = |bar: &mut Bar| bar.set_up(SetupOrder::UseVoiceModel(bar.fields.voice.model.text.trim().to_owned()));
    let button = if bar.fields.voice.model.text.trim() == current {
        let remove = secondary("voice-disconnect", if is_own { "Forget" } else { "Remove key" }).w(BUTTON).px(0.0);
        asks(remove, Question::ForgetVoice, "voice-keep")
    } else {
        primary("use-voice-model", "Use").label(format!("Use this model at {name}")).w(BUTTON).px(0.0).on_press(use_model)
    };
    line().child(model(bar, name, use_model)).child(button)
}

fn unconnected(bar: &Bar, id: &'static str, name: &str, is_own: bool) -> Vec<El> {
    let empty = TextEdit::default();
    let key = bar.fields.voice.keys.get(id).unwrap_or(&empty);
    let needed = if is_own { &bar.fields.voice.address } else { key };
    let can_connect = !needed.text.trim().is_empty() && !bar.setup.voice_connecting;
    let connect = move |bar: &mut Bar| {
        let key = bar.fields.voice.key(id).text.trim().to_owned();
        let address = bar.fields.voice.address.text.trim().to_owned();
        let is_complete = !(if is_own { &address } else { &key }).is_empty();
        if is_complete && !bar.setup.voice_connecting {
            let model = bar.fields.voice.model.text.trim().to_owned();
            bar.set_up(SetupOrder::ConnectVoice { address, model, key });
        }
    };
    let label = if bar.setup.voice_connecting { "Checking…" } else { "Connect" };
    let button =
        enabled(primary("connect-voice", label).label(format!("Connect {name}")).w(BUTTON).px(0.0), can_connect, connect);
    let hint = if is_own { "API key, if it needs one" } else { "Paste an API key" };
    let key = field("voice-key", format!("{name} API key"), hint, key, move |bar| bar.fields.voice.key(id), connect, true);
    let last = line().child(key).child(button);
    if !is_own {
        return vec![last];
    }
    let address = &bar.fields.voice.address;
    let hint = "http://localhost:8000/v1";
    let address = field(
        "voice-address",
        "Address of the server".into(),
        hint,
        address,
        |bar| &mut bar.fields.voice.address,
        connect,
        false,
    );
    vec![line().child(address).child(model(bar, name, connect).max_w(150.0)), last]
}

/// What the user is typing to connect a speech service.
#[derive(Default)]
pub(in crate::bar) struct Form {
    /// Each service has its own key, so none is sent to another one.
    keys: HashMap<&'static str, TextEdit>,
    /// The address of the user's own server.
    address: TextEdit,
    model: TextEdit,
}

impl Form {
    fn key(&mut self, id: &'static str) -> &mut TextEdit {
        self.keys.entry(id).or_default()
    }

    /// A key that was not saved does not stay behind.
    pub(in crate::bar) fn page_closed(&mut self) {
        self.keys.clear();
    }

    /// Clears a key that is saved now, and shows the model in use after a change. It is shown again if the user left the
    /// field empty for the default.
    pub(in crate::bar) fn setup_changed(&mut self, before: &SetupView, now: &SetupView) {
        if let Some(voice) = now.voice().filter(|_| is_connected(now)) {
            self.keys.remove(voice.id);
        }
        let is_checked = before.voice_connecting && !now.voice_connecting;
        if service_model(before) != service_model(now) || (is_checked && self.model.text.trim().is_empty()) {
            self.model.replace_text(service_model(now).unwrap_or_default());
        }
    }
}

/// Whether speech goes to a service that works.
pub(in crate::bar) fn is_connected(setup: &SetupView) -> bool {
    setup.has_voice() && service_model(setup).is_some()
}
