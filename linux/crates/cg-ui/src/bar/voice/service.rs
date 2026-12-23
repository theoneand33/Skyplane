//! The key, the model and the address of a speech service.

use super::{Bar, problem};
use crate::bar::Fields;
use crate::look::{enabled, kit, primary, quiet, secondary};
use crate::setup::{SetupOrder, SetupView, VoiceKind};
use rune::{El, TextEdit, Tx, col, el, row};
use rune_kit::TextInput;

const MODEL_KEY: &str = "voice-model";
/// What [`Fields::removing`] says while the user is asked about the key of the speech service.
pub(in crate::bar) const REMOVING: &str = "voice";
const BUTTON: f32 = 112.0;

/// What a typed key is kept under. Each service has its own, so none is sent to another one.
pub(in crate::bar) fn key_id(voice: &str) -> String {
    format!("voice-{voice}")
}

/// The model at the chosen speech service.
pub(in crate::bar) fn service_model(setup: &SetupView) -> Option<&str> {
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
    field(MODEL_KEY, label, "Model", &bar.fields.voice_model, |bar| &mut bar.fields.voice_model, submit, false)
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
    if bar.fields.removing.as_deref() == Some(REMOVING) {
        let (question, answer) =
            if is_own { ("Forget this address and its key?", "Forget") } else { ("Remove this key?", "Remove key") };
        // It is where "Remove" was, so that a double click does not remove the key.
        let keep = secondary("voice-keep", "Keep").w(BUTTON).px(0.0).on_press(|bar: &mut Bar| bar.fields.removing = None);
        let remove = secondary("voice-remove", answer).on_press(|bar: &mut Bar| {
            bar.fields.removing = None;
            bar.set_up(SetupOrder::DisconnectVoice);
        });
        return line().child(quiet(question, 12.0).wrap().grow(1.0).min_w(0.0)).child(remove).child(keep);
    }
    let use_model = |bar: &mut Bar| bar.set_up(SetupOrder::UseVoiceModel(bar.fields.voice_model.text.trim().to_owned()));
    let button = if bar.fields.voice_model.text.trim() == current {
        let remove = |bar: &mut Bar, tx: &mut Tx| {
            bar.fields.removing = Some(REMOVING.into());
            tx.focus_when_shown("voice-keep", tx.focus_visible());
        };
        secondary("voice-disconnect", if is_own { "Forget" } else { "Remove key" }).w(BUTTON).px(0.0).on_press(remove)
    } else {
        primary("use-voice-model", "Use").label(format!("Use this model at {name}")).w(BUTTON).px(0.0).on_press(use_model)
    };
    line().child(model(bar, name, use_model)).child(button)
}

fn unconnected(bar: &Bar, id: &'static str, name: &str, is_own: bool) -> Vec<El> {
    let empty = TextEdit::default();
    let key = bar.fields.keys.get(&key_id(id)).unwrap_or(&empty);
    let needed = if is_own { &bar.fields.voice_address } else { key };
    let can_connect = !needed.text.trim().is_empty() && !bar.setup.voice_connecting;
    let connect = move |bar: &mut Bar| {
        let key = bar.fields.key(&key_id(id)).text.trim().to_owned();
        let address = bar.fields.voice_address.text.trim().to_owned();
        let is_complete = !(if is_own { &address } else { &key }).is_empty();
        if is_complete && !bar.setup.voice_connecting {
            let model = bar.fields.voice_model.text.trim().to_owned();
            bar.set_up(SetupOrder::ConnectVoice { address, model, key });
        }
    };
    let label = if bar.setup.voice_connecting { "Checking…" } else { "Connect" };
    let button =
        enabled(primary("connect-voice", label).label(format!("Connect {name}")).w(BUTTON).px(0.0), can_connect, connect);
    let hint = if is_own { "API key, if it needs one" } else { "Paste an API key" };
    let key = field("voice-key", format!("{name} API key"), hint, key, move |bar| bar.fields.key(&key_id(id)), connect, true);
    let last = line().child(key).child(button);
    if !is_own {
        return vec![last];
    }
    let address = &bar.fields.voice_address;
    let hint = "http://localhost:8000/v1";
    let address = field(
        "voice-address",
        "Address of the server".into(),
        hint,
        address,
        |bar| &mut bar.fields.voice_address,
        connect,
        false,
    );
    vec![line().child(address).child(model(bar, name, connect).max_w(150.0)), last]
}

impl Fields {
    /// Shows the model in use after a change, and again if the user left the field empty for the default.
    pub(in crate::bar) fn show_voice_model(&mut self, before: &SetupView, now: &SetupView) {
        let is_checked = before.voice_connecting && !now.voice_connecting;
        if service_model(before) != service_model(now) || (is_checked && self.voice_model.text.trim().is_empty()) {
            self.voice_model.replace_text(service_model(now).unwrap_or_default());
        }
    }
}
