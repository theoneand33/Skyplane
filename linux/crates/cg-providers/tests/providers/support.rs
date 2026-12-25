use cg_core::models::{DisplayDescriptor, Rect2D, ScreenFrame, TurnContext};
use cg_core::ports::{DecisionChunk, ProviderError};
use serde_json::{Value, json};
use std::sync::Mutex;

/// A question with a tiny "screenshot".
pub fn context() -> TurnContext {
    TurnContext {
        turn_id: "turn".into(),
        task_id: 42,
        task_title: "Save the file".into(),
        user_instruction: "Click the Save button".into(),
        frame: ScreenFrame {
            sequence: 7,
            monotonic_ms: 0.0,
            display: DisplayDescriptor {
                id: 1,
                bounds: Rect2D::new(0.0, 0.0, 1920.0, 1080.0),
                scale_factor: 1.25,
                is_primary: true,
            },
            image_width: 1440,
            image_height: 810,
            jpeg: vec![0xFF, 0xD8, 0xFF, 0xD9].into(),
            perceptual_hash: 0,
            frontmost_app: "Kate".into(),
            frontmost_app_id: "org.kde.kate".into(),
            window_title: "notes.txt".into(),
            ax_summary: "[0] Button \"Save\"".into(),
            is_described: false,
            controls: None,
            ground: None,
            shades: None,
        },
        recent_history: Vec::new(),
        memory_context: String::new(),
        previous_outcomes: Vec::new(),
        step_index: 0,
        max_steps: 3,
        display_changed_since_last_step: false,
        ms_since_last_action: None,
        leaves_out_picture: false,
        live: None,
    }
}

pub const PICTURE_BASE64: &str = "/9j/2Q==";

pub fn decision_json() -> String {
    json!({
        "actions": [{"kind": "click", "x": 120, "y": 240, "reason": "Click Save"}],
        "annotations": [{"kind": "targetRing", "point": {"x": 120, "y": 240}}],
        "statusLabel": "Clicking Save",
        "spokenReply": "Saving",
        "needsVerification": true,
        "done": false,
    })
    .to_string()
}

/// Collects what a provider reports while it answers.
#[derive(Default)]
pub struct Chunks(Mutex<Vec<String>>);

impl Chunks {
    pub fn add(&self, chunk: DecisionChunk) {
        self.0.lock().unwrap().push(match chunk {
            DecisionChunk::Action { action, index } => format!("{} {index}", action.kind.as_str()),
            DecisionChunk::Aim(action) => format!("aim {} {:?}", action.kind.as_str(), action.start().unwrap()),
            DecisionChunk::Annotation(annotation) => annotation.kind.as_str().into(),
            DecisionChunk::Text { text, index } => format!("text {index} {text}"),
            DecisionChunk::StatusLabel(label) => label,
        });
    }

    pub fn list(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

/// The message of an error that is shown to the user as it is.
pub fn shown<T: std::fmt::Debug>(result: Result<T, ProviderError>) -> String {
    match result {
        Err(ProviderError::UserFacing(message)) => message,
        other => panic!("expected a message for the user, got {other:?}"),
    }
}

pub fn texts(value: &Value) -> Vec<&str> {
    value.as_array().unwrap().iter().map(|item| item.as_str().unwrap()).collect()
}
