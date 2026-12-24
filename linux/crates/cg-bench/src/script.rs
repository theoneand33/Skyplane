//! What the scripted model answers, in the form that the real one was seen to use.

use crate::scene::{Scene, Want};
use serde_json::{Value, json};
use std::time::Duration;

/// Answered at once, to use up a conversation.
pub const WARM: &str = "warm";
pub const TWO_CLICKS: &str = "click Save, then click Bold";
pub const ONE_CLICK: &str = "click Save";
pub const SCROLL: &str = "scroll down";
pub const SEARCH: &str = "search for quarterly report, then switch on Bold";
pub const FORM: &str = "enter the author Ada Lovelace and the city London";
pub const LONG_TEXT: &str = "write the paragraph about the garden";
pub const SLOW: &str = "import a file, browse for it";
pub const VERY_SLOW: &str = "import a file, browse for it, slowly";

/// 120 words.
pub const PARAGRAPH: &str = "The garden behind the old house had not been touched for years, and it was full of life. \
Roses climbed over the broken fence, bees moved between the lavender and the thyme, and a small path of flat stones \
led down to the pond. In the morning the light came through the birches and drew long stripes on the grass. My grandmother \
used to sit there with her tea and tell us which bird was singing. Now we come back every \
summer, clear the path, cut the dry branches and plant something new. Last year it was a pear tree. It is still thin, but \
this spring it carried its first white flowers, and we all went out to look.";

/// The width of the picture is 1024 pixels, that of the screen 1920.
pub const SCALE: f64 = 1024.0 / 1920.0;

/// Words of the instructions that allow several actions in one answer. The scripted model does what the
/// real one was seen to do: one action at a time without them.
pub const JOINING: &str = "Join actions";
/// Words of the instructions that ask for actions as short lists.
pub const SHORT: &str = "as short lists";
/// Words of the instructions that let the model say that the actions of an answer are the last ones.
pub const LAST: &str = "done: true if they complete the whole request";
/// How the message for a step tells the age of its picture.
pub const AGE: &str = "Taken ";

struct Step {
    want: Want,
    /// It rests on the same screen as the one before.
    joins: bool,
    /// Has to be on the screen first.
    needs: Option<&'static str>,
}

fn step(want: Want) -> Step {
    Step { want, joins: false, needs: None }
}

fn joined(want: Want) -> Step {
    Step { joins: true, ..step(want) }
}

fn plan(instruction: &str) -> Vec<Step> {
    use Want::{Click, Key, ScrollDown, Text};
    match instruction {
        ONE_CLICK => vec![step(Click("Save"))],
        TWO_CLICKS => vec![step(Click("Save")), step(Click("Bold"))],
        SCROLL => vec![step(ScrollDown)],
        SEARCH => {
            vec![step(Click("Search")), joined(Text("Search", "quarterly report")), joined(Key("return")), step(Click("Bold"))]
        }
        FORM => vec![
            step(Click("Author")),
            joined(Text("Author", "Ada Lovelace")),
            joined(Click("City")),
            joined(Text("City", "London")),
        ],
        LONG_TEXT => vec![step(Text("Document", PARAGRAPH))],
        SLOW | VERY_SLOW => vec![step(Click("Import")), Step { needs: Some("Browse files"), ..step(Click("Browse files")) }],
        _ => Vec::new(),
    }
}

/// The input that carries out an instruction.
pub fn wants(instruction: &str) -> Vec<Want> {
    plan(instruction).into_iter().map(|step| step.want).collect()
}

/// The window in which it happens.
pub fn scene(instruction: &str) -> Scene {
    match instruction {
        SEARCH | FORM | LONG_TEXT => Scene::fields(),
        SLOW => Scene::slow(),
        VERY_SLOW => Scene { reaction: Duration::from_secs(4), ..Scene::slow() },
        _ => Scene::editor(),
    }
}

/// The answer to one step. Like the real model it looks once more before it says that it is done, unless the
/// instructions let it say so with the last action.
pub fn answer(instruction: &str, message: &str, instructions: &str) -> String {
    let done =
        message.lines().filter(|line| line.starts_with("- ") && line.contains(": ok (") && !line.starts_with("- wait")).count();
    let (plan, scene) = (plan(instruction), scene(instruction));
    let mut actions = Vec::new();
    let mut left = plan.len().saturating_sub(done);
    for step in plan.iter().skip(done) {
        if !actions.is_empty() && !(step.joins && instructions.contains(JOINING)) {
            break;
        }
        if step.needs.is_some_and(|name| !message.contains(name)) {
            // The application has not answered yet.
            let knows_age = message.contains(AGE);
            let before = done.checked_sub(1).map(|before| action(&scene, plan[before].want));
            let wait = json!({"kind": "wait", "durationMs": 1000, "reason": "Wait for the window"});
            actions.push(if knows_age { wait } else { before.unwrap_or(wait) });
            break;
        }
        actions.push(action(&scene, step.want));
        left -= 1;
    }
    let label = if actions.is_empty() { "Done" } else { "Working on it" };
    let is_done = actions.is_empty() || (left == 0 && instructions.contains(LAST));
    // Written by hand, since the order of the keys matters.
    format!(
        "{{\"actions\":[{}],\"statusLabel\":\"{label}\",\"taskTitle\":\"Click the buttons\",\
         \"needsVerification\":{},\"done\":{is_done}}}",
        actions
            .iter()
            .map(|action| if instructions.contains(SHORT) { short(action) } else { ordered(action) })
            .collect::<Vec<_>>()
            .join(","),
        !actions.is_empty()
    )
}

/// The keys in the order that the instructions ask for.
fn ordered(action: &Value) -> String {
    const ORDER: [&str; 7] = ["kind", "x", "y", "deltaY", "text", "key", "durationMs"];
    let keys = ORDER.iter().chain(&["reason"]).filter(|key| !action[**key].is_null());
    let pairs: Vec<String> = keys.map(|key| format!("\"{key}\":{}", action[*key])).collect();
    format!("{{{}}}", pairs.join(","))
}

/// The same action as a short list.
fn short(action: &Value) -> String {
    let names: &[&str] = match action["kind"].as_str() {
        Some("click") => &["kind", "x", "y", "reason"],
        Some("scroll") => &["kind", "x", "y", "deltaY", "reason"],
        Some("typeText") => &["kind", "text", "reason"],
        Some("openApp") => &["kind", "appName", "reason"],
        Some("wait") => &["kind", "durationMs", "reason"],
        // Without a modifier.
        _ => return format!(r#"["pressKey",{},[],{}]"#, action["key"], action["reason"]),
    };
    format!("[{}]", names.iter().map(|name| action[*name].to_string()).collect::<Vec<_>>().join(","))
}

fn action(scene: &Scene, want: Want) -> Value {
    match want {
        Want::Click(name) => {
            let middle = scene.part(name).place.center();
            let (x, y) = ((middle.x * SCALE).round() as i64, (middle.y * SCALE).round() as i64);
            json!({"kind": "click", "x": x, "y": y, "reason": format!("Click {name}")})
        }
        Want::ScrollDown => json!({"kind": "scroll", "x": 512, "y": 300, "deltaY": -420, "reason": "Scroll down"}),
        Want::Text(into, text) => json!({"kind": "typeText", "text": text, "reason": format!("Fill in {into}")}),
        Want::Key(key) => json!({"kind": "pressKey", "key": key, "reason": format!("Press {key}")}),
        Want::Open(name) => json!({"kind": "openApp", "appName": name, "reason": format!("Open {name}")}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_joins_only_when_the_instructions_ask_for_it() {
        let kinds = |message: &str, instructions: &str| -> Vec<String> {
            let answer: Value = serde_json::from_str(&answer(SEARCH, message, instructions)).unwrap();
            answer["actions"].as_array().unwrap().iter().map(|action| action["kind"].as_str().unwrap().into()).collect()
        };
        assert_eq!(kinds("", ""), ["click"]);
        assert_eq!(kinds("", JOINING), ["click", "typeText", "pressKey"]);
        assert_eq!(kinds("- click: ok (Clicked)\n- typeText: deferred (Later)", ""), ["typeText"]);
        assert_eq!(kinds("- click: ok (a)\n- typeText: ok (b)\n- pressKey: ok (c)", JOINING), ["click"]);
        assert!(kinds("- click: ok (a)\n- typeText: ok (b)\n- pressKey: ok (c)\n- click: ok (d)", JOINING).is_empty());
        let short = answer(SEARCH, "", &format!("{JOINING} {SHORT}"));
        assert!(short.starts_with(r#"{"actions":[["click","#), "{short}");
        assert!(
            short.contains(r#"["typeText","quarterly report","Fill in Search"],["pressKey","return",[],"Press return"]]"#),
            "{short}"
        );
        assert_eq!(PARAGRAPH.split_whitespace().count(), 120);
    }

    #[test]
    fn it_calls_the_last_action_the_last_only_if_the_instructions_let_it() {
        let flags = |message: &str, instructions: &str| {
            let answer: Value = serde_json::from_str(&answer(TWO_CLICKS, message, instructions)).unwrap();
            (answer["done"] == true, answer["needsVerification"] == true)
        };
        assert_eq!(flags("", LAST), (false, true));
        assert_eq!(flags("- click: ok (a)", LAST), (true, true));
        assert_eq!(flags("- click: ok (a)", ""), (false, true));
        assert_eq!(flags("- click: ok (a)\n- click: ok (b)", ""), (true, false));
    }

    #[test]
    fn it_waits_for_a_slow_application_only_if_it_knows_the_age_of_the_picture() {
        let kind = |message: &str| serde_json::from_str::<Value>(&answer(SLOW, message, "")).unwrap()["actions"][0].clone();
        assert_eq!(kind("- click: ok (a)")["reason"], "Click Import");
        assert_eq!(kind("Taken 0.3 s after your last action\n- click: ok (a)")["kind"], "wait");
        assert_eq!(kind("- click: ok (a)\npush button \"Browse files\"")["reason"], "Click Browse files");
    }
}
