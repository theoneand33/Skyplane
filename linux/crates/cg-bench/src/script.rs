//! What the scripted model answers, in the form that the real one was seen to use.

use crate::desk::tool;
use serde_json::{Value, json};

/// Answered at once, to use up a conversation.
pub const WARM: &str = "warm";
pub const TWO_CLICKS: &str = "click Save, then click Bold";
pub const ONE_CLICK: &str = "click Save";
pub const SCROLL: &str = "scroll down";

/// The width of the picture is 1024 pixels, that of the screen 1920.
const SCALE: f64 = 1024.0 / 1920.0;

/// The answer to one step. Like the real model it looks once more before it says that it is done.
pub fn answer(instruction: &str, step: usize) -> String {
    let action = match (instruction, step) {
        (TWO_CLICKS | ONE_CLICK, 1) => Some(click("Save")),
        (TWO_CLICKS, 2) => Some(click("Bold")),
        (SCROLL, 1) => Some(json!({"kind": "scroll", "x": 512, "y": 300, "deltaY": -420, "reason": "Scroll down"})),
        _ => None,
    };
    let (done, label) = if action.is_some() { (false, "Working on it") } else { (true, "Done") };
    let actions = Value::from(action.into_iter().collect::<Vec<_>>());
    // Written by hand, since the order of the keys matters.
    format!(
        "{{\"actions\":{actions},\"annotations\":[],\"statusLabel\":\"{label}\",\"spokenReply\":\"\",\
         \"taskTitle\":\"Click the buttons\",\"memoryUpdates\":[],\"needsVerification\":{},\"done\":{done}}}",
        !done
    )
}

fn click(name: &str) -> Value {
    let place = tool(name);
    let (x, y) = ((place.x + place.width / 2.0) * SCALE, (place.y + place.height / 2.0) * SCALE);
    json!({"kind": "click", "x": x.round(), "y": y.round(), "reason": format!("Click {name}")})
}
