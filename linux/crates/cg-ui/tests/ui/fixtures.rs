//! A made-up user, for the tests and the example.

use cg_core::assistant::{Activity, ActivityKind, Confirmation, Microphone, Page, SharingState, View};
use cg_core::hotkey::Hotkey;
use cg_core::memory::{LogEntry, LogKind, MemoryScope, Note};
use cg_core::models::{AssistantState, ConfirmationSubject, DesktopAction, DesktopActionKind, PendingConfirmation};
use cg_core::onboarding::DetectedAgent;
use cg_ui::placement::Position;
use cg_ui::setup::{
    Agent, AgentKind, AgentStatus, App, Download, KeyChoice, SetupView, Shortcut, Update, VoiceChoice, VoiceKind, VoiceService,
};

pub fn setup() -> SetupView {
    use AgentKind::{Key, Subscription, Unofficial};
    use AgentStatus::{NotInstalled, Ready, SignedOut};
    let agent = |id: &str, name: &str, kind, status, models: &[&str]| Agent {
        id: id.into(),
        name: name.into(),
        kind,
        status,
        models: models.iter().map(ToString::to_string).collect(),
        model: models[0].into(),
        active: id == "claude-subscription",
    };
    let voice = |id, name: &str, short_name, badge, size, chosen| VoiceChoice {
        id,
        name: name.into(),
        kind: VoiceKind::Model { short_name, badge, size },
        is_ready: chosen,
        chosen,
    };
    let service = |id, name: &str, address: Option<&str>, model: &str| VoiceChoice {
        id,
        name: name.into(),
        kind: VoiceKind::Service(VoiceService {
            is_own: address.is_none(),
            address: address.map(Into::into),
            model: model.into(),
        }),
        is_ready: false,
        chosen: false,
    };
    let note = |id: &str, scope, key: &str, content: &str| Note {
        id: id.into(),
        scope,
        key: key.into(),
        content: content.into(),
        updated_at: 0.0,
    };
    SetupView {
        agents: vec![
            agent("codex-subscription", "ChatGPT", Subscription, Ready, &["gpt-6.2-sol", "gpt-6-luna"]),
            agent("claude-subscription", "Claude", Subscription, Ready, &["sonnet", "haiku", "opus"]),
            agent("acp-opencode", "OpenCode", Subscription, SignedOut, &["opencode/nemotron-3.5-super-vl-free"]),
            agent("acp-cursor", "Cursor", Subscription, NotInstalled, &["auto"]),
            agent("skydive", "Skydive", Unofficial, Ready, &["sd-fast", "sd-ultrafast"]),
            agent("openrouter-api", "OpenRouter", Key, Ready, &["qwen/qwen3-vl-235b"]),
            agent("openai-api", "OpenAI API", Key, SignedOut, &["gpt-6.2-sol"]),
        ],
        detected: Some(vec![
            detected("codex-subscription", "ChatGPT", "gpt-6.2-sol"),
            detected("claude-subscription", "Claude", "sonnet"),
        ]),
        connecting: None,
        message: None,
        voices: vec![
            voice("small", "Moonshine Streaming Small", "Moonshine Small", "Default local voice", "142 MB", true),
            voice("medium", "Moonshine Streaming Medium", "Moonshine Medium", "More accurate", "290 MB", false),
            VoiceChoice {
                id: "superwhisper",
                name: "Superwhisper".into(),
                kind: VoiceKind::Superwhisper { is_cloud: Some(true) },
                is_ready: true,
                chosen: false,
            },
            service("openai", "OpenAI", Some("https://api.openai.com/v1"), "gpt-transcribe"),
            service("groq", "Groq", Some("https://api.groq.com/openai/v1"), "whisper-large-v3-turbo"),
            service("mistral", "Mistral", Some("https://api.mistral.ai/v1"), "voxtral-mini-transcribe-latest"),
            service("openrouter", "OpenRouter", Some("https://openrouter.ai/api/v1"), "openai/gpt-transcribe"),
            service("deepgram", "Deepgram", Some("https://api.deepgram.com/v1"), "nova-3"),
            service("elevenlabs", "ElevenLabs", Some("https://api.elevenlabs.io/v1"), "scribe_v3"),
            service("other", "Other", None, "whisper-1"),
        ],
        automatic_updates: true,
        installs_updates: true,
        update: Update::Unknown,
        download: Download::None,
        voice_connecting: false,
        voice_problem: None,
        notes: vec![
            note("1", MemoryScope::Preference, "Browser", "Use Firefox for links."),
            note("2", MemoryScope::Global, "Invoices", "They are in the folder Documents/Invoices, one per month."),
            note("4", MemoryScope::Vocabulary, "Siobhan", "shove on"),
            note("5", MemoryScope::Vocabulary, "skyplane.dev", ""),
            note(
                "3",
                MemoryScope::Routine,
                "Monthly report",
                r#"[{"instruction":"Open the budget","actions":[]},{"instruction":"Export it as a PDF","actions":["Click Export"]}]"#,
            ),
        ],
        note_problem: None,
        forgotten: Vec::new(),
        history: history(),
        history_problem: None,
        shortcuts: vec![
            shortcut(Hotkey::Voice, "Voice", "Ctrl+Space"),
            shortcut(Hotkey::Composer, "Type", "Ctrl+Shift+J"),
            shortcut(Hotkey::Stop, "Stop", "Ctrl+Alt+Space"),
            shortcut(Hotkey::Repeat, "Repeat", "Ctrl+Alt+R"),
        ],
        shortcut_problem: None,
        position: Position::BottomCenter,
        screen: None,
        minimal: false,
        pinned: Vec::new(),
        apps: vec![app("firefox", "Firefox"), app("org.kde.kontact", "Kontact"), app("steam", "Steam")],
        paused_apps: Vec::new(),
    }
}

fn app(id: &str, name: &str) -> App {
    App { id: id.into(), name: name.into() }
}

/// The setup of someone who keeps Skyplane out of some applications.
pub fn with_paused_apps() -> SetupView {
    SetupView { paused_apps: vec![app("com.slack.Slack", "Slack"), app("org.gnome.Fractal", "Fractal")], ..setup() }
}

fn history() -> Vec<LogEntry> {
    use LogKind::{Action, Asked, Heard};
    let entries = [
        (Action, "Click “Send”", "Kontact", Some("You did not allow it"), "Today", "14:06"),
        (Action, "Typed “See you at eight”", "Kontact", None, "Today", "14:05"),
        (Action, "Clicked “New message”", "Kontact", None, "Today", "14:05"),
        (Action, "Opened Kontact", "", None, "Today", "14:05"),
        (Heard, "Write to Sam that I will see them at eight", "", None, "Today", "14:05"),
        (Action, "Pressed Ctrl+S", "KWrite", None, "Yesterday", "09:12"),
        (Asked, "Save the draft", "", None, "Yesterday", "09:12"),
    ];
    let entry = |(id, (kind, text, app, problem, day, time)): (i64, (_, &str, &str, Option<&str>, &str, &str))| LogEntry {
        id,
        kind,
        text: text.into(),
        app: app.into(),
        problem: problem.map(Into::into),
        day: day.into(),
        time: time.into(),
    };
    (1..).zip(entries).map(entry).collect()
}

/// The setup of someone who has pinned some instructions.
pub fn pinned() -> SetupView {
    let texts =
        ["Open my calendar", "Archive last month's invoices in the folder Documents", "Play some jazz", "Show my downloads"];
    SetupView { pinned: texts.map(Into::into).into(), ..setup() }
}

fn shortcut(key: Hotkey, name: &'static str, keys: &str) -> Shortcut {
    Shortcut { key, name, keys: keys.into(), choice: Some(KeyChoice { keys: keys.to_lowercase(), is_granted: true }) }
}

/// The setup of someone who has chosen this voice.
pub fn with_voice(id: &str, is_ready: bool) -> SetupView {
    let mut setup = setup();
    for voice in &mut setup.voices {
        voice.chosen = voice.id == id;
        voice.is_ready = if voice.chosen { is_ready } else { voice.is_ready };
    }
    setup
}

/// The setup before anything has been chosen.
pub fn fresh() -> SetupView {
    let mut setup = setup();
    setup.agents.iter_mut().for_each(|agent| agent.active = false);
    setup.voices.iter_mut().for_each(|voice| voice.is_ready = false);
    setup.notes.clear();
    setup.history.clear();
    setup
}

fn detected(id: &str, title: &str, model: &str) -> DetectedAgent {
    DetectedAgent { id: id.into(), title: title.into(), default_model: model.into(), models: vec![model.into()] }
}

pub fn on(page: Page) -> View {
    View { page: Some(page), ..View::default() }
}

pub fn listening() -> View {
    View {
        state: AssistantState::Listening { partial_transcript: String::new() },
        microphone: Microphone::On,
        sharing: SharingState::On,
        ..View::default()
    }
}

pub fn working() -> View {
    let asked = Activity { kind: ActivityKind::Instruction, text: "Archive last month's invoices".into() };
    View {
        state: AssistantState::Acting { label: "Opening the file manager".into() },
        sharing: SharingState::On,
        activity: vec![asked],
        ..View::default()
    }
}

/// Nothing goes on but a watch in the background.
pub fn watching() -> View {
    View {
        sharing: SharingState::On,
        watches: vec!["the download of ubuntu.iso in Firefox has finished".into()],
        ..View::default()
    }
}

pub fn confirming() -> View {
    asking_to("Send the message “See you at eight” to Sam in the open conversation.".into())
}

/// The task has used up its steps.
pub fn asking_for_steps() -> View {
    let reason = "The task is not finished after 14 steps. Last step: Filling in the invoice for March".into();
    asking("steps", ConfirmationSubject::MoreSteps { count: 14, reason })
}

fn asking(id: &str, subject: ConfirmationSubject) -> View {
    let request = PendingConfirmation { id: id.into(), subject };
    View {
        state: AssistantState::AwaitingConfirmation(request.clone()),
        confirmation: Some(Confirmation { request, question: "Say yes or no." }),
        ..listening()
    }
}

/// The answer to a confirmation was spoken, but gave no text.
pub fn unheard() -> View {
    let text = "Groq allows no more requests for now. Wait a little, or choose another voice.";
    let problem = Activity { kind: ActivityKind::Problem, text: text.into() };
    View { notice: Some(text.into()), activity: vec![problem], ..confirming() }
}

/// Longer than any place for it.
pub fn long(words: usize) -> String {
    vec!["everything"; words].join(" ") + "."
}

/// A confirmation with this reason.
pub fn asking_to(reason: String) -> View {
    let action = DesktopAction { reason, ..DesktopAction::new(DesktopActionKind::Click) };
    let risk_reason = "This sends a message.".into();
    asking("send", ConfirmationSubject::Action { action, risk_reason, target_app: "Kontact".into() })
}

/// The text field after an answer.
pub fn answered(reply: String) -> View {
    let entry = |kind, text: &str| Activity { kind, text: text.into() };
    let asked = entry(ActivityKind::Instruction, "What is on my calendar today?");
    View { activity: vec![asked, entry(ActivityKind::Reply, &reply)], ..on(Page::Composer) }
}

pub fn replying() -> View {
    View {
        notice: Some("The meeting with Robin is at 14:30 in room 4. You have an hour before it starts.".into()),
        ..View::default()
    }
}

/// The user took the mouse in the middle of a task.
pub fn cut_off(page: Option<Page>) -> View {
    let asked = "Archive last month's invoices";
    View {
        page,
        notice: Some("Paused, because you took over. Say \"continue\" to go on.".into()),
        unfinished: Some(asked.into()),
        offers_to_continue: true,
        activity: vec![Activity { kind: ActivityKind::Instruction, text: asked.into() }],
        sharing: SharingState::On,
        ..View::default()
    }
}

/// The model gave no answer. With `has_rest` a part of the instruction was done before.
pub fn failed(page: Option<Page>, has_rest: bool) -> View {
    let problem = "Couldn't get an answer from Claude: The model took too long to answer. Check Settings → Agent.";
    View {
        notice: Some(problem.into()),
        unfinished: has_rest.then(|| "Archive last month's invoices".into()),
        offers_to_continue: has_rest,
        offers_to_retry: true,
        activity: vec![Activity { kind: ActivityKind::Problem, text: problem.into() }],
        ..cut_off(page)
    }
}

pub fn asking_for_the_screen(page: Option<Page>) -> View {
    View {
        page,
        request: Some("What does this chart show?".into()),
        notice: Some("Share your screen with sonnet?".into()),
        ..View::default()
    }
}
