use crate::support::{Chunks, decision_json};
use cg_core::models::{AnnotationKind, DesktopActionKind as Kind, ModelDecision, Point2D};
use cg_core::ports::ProviderError;
use cg_providers::decision::{self, Answer, DecisionStream};
use serde_json::json;

fn parse(text: &str) -> Result<ModelDecision, ProviderError> {
    decision::parse(Answer { text: text.into(), usage: None })
}

/// Parses an answer with only these actions, and returns how many were understood.
fn actions(actions: serde_json::Value) -> usize {
    let mut list = vec![json!({"kind": "wait"})];
    list.extend(actions.as_array().unwrap().clone());
    parse(&json!({"actions": list}).to_string()).unwrap().actions.len() - 1
}

#[test]
fn an_answer_is_read_from_a_code_fence() {
    let text = r##"Here you go:
```json
{
  "taskTitle": "Open Notes", "spokenReply": "Opening Kate now.", "statusLabel": "Opening Kate",
  "actions": [
    {"kind": "openApp", "appName": "Kate", "reason": "Launch editor"},
    {"kind": "pressKey", "key": "s", "modifiers": ["ctrl"], "durationMs": 20}
  ],
  "annotations": [{"kind": "callout", "point": {"x": 200, "y": "150"}, "label": "{Composer}", "colorHex": "#38BDF8", "ttlSeconds": 5.0}],
  "memoryUpdates": [{"scope": "preference", "key": "editor", "value": "Kate"}, {"key": "no value"}],
  "needsVerification": true
}
``` {"spokenReply": "a second object"}"##;
    let decision = parse(text).unwrap();
    assert_eq!((decision.task_title.as_deref(), decision.status_label.as_str()), (Some("Open Notes"), "Opening Kate"));
    let [open, key] = decision.actions.as_slice() else { panic!("{decision:?}") };
    assert_eq!((open.kind, open.app_name.as_deref(), open.reason.as_str()), (Kind::OpenApp, Some("Kate"), "Launch editor"));
    assert_eq!(
        (key.key.as_deref(), key.modifiers.as_slice(), key.duration_ms),
        (Some("s"), ["ctrl".to_owned()].as_slice(), Some(20))
    );
    let callout = &decision.annotations[0];
    assert_eq!((callout.kind, callout.point), (AnnotationKind::Callout, Some(Point2D::new(200.0, 150.0))));
    assert_eq!((callout.label.as_deref(), callout.color_hex.as_str(), callout.ttl_seconds), (Some("{Composer}"), "#38BDF8", 5.0));
    assert_eq!(decision.memory_updates.len(), 1);
    assert!(decision.needs_verification && !decision.done, "not done when it has to be verified");
}

#[test]
fn missing_fields_have_sensible_values() {
    let decision = parse(r#"{"annotations": [{"kind": "targetRing"}]}"#).unwrap();
    assert!(decision.done && !decision.needs_verification && decision.spoken_reply.is_empty());
    assert_eq!((decision.annotations[0].color_hex.as_str(), decision.annotations[0].ttl_seconds), ("#F7D96E", 6.0));
}

#[test]
fn an_unusable_answer_is_an_error_without_its_text() {
    for text in ["", "I cannot do that. secret", "{\"actions\": [ secret", r#"{"actions": [{"kind": "secret"}], "done": true}"#] {
        let error = parse(text).unwrap_err().to_string();
        assert!(error.starts_with("Invalid model response") && !error.contains("secret"), "{error}");
    }
}

#[test]
fn nothing_after_an_action_that_is_not_understood_counts() {
    // Enter would be pressed without the text that it was meant for.
    let click = json!({"kind": "click", "x": 1, "y": 2});
    let enter = json!({"kind": "pressKey", "key": "return"});
    for broken in
        [json!({"kind": "typeTxt", "text": "a"}), json!("typeText"), json!(null), json!({"kind": "drag", "filePaths": [1]})]
    {
        let text = json!({"actions": [click, broken, enter], "done": true}).to_string();
        let decision = parse(&text).unwrap();
        assert_eq!(decision.actions.iter().map(|action| action.kind).collect::<Vec<_>>(), [Kind::Click], "{broken}");
        assert!(decision.is_cut && !decision.done, "{broken}");

        let chunks = Chunks::default();
        let mut stream = DecisionStream::default();
        text.chars().flat_map(|c| stream.feed(&c.to_string())).for_each(|chunk| chunks.add(chunk));
        assert_eq!(chunks.list(), ["click 0"], "{broken}");
    }
}

#[test]
fn drawings_are_read_in_every_notation() {
    let decision = parse(
        r#"{"actions": [
            {"kind": "drawPath", "points": [{"x": 100, "y": 100}, {"x": 150, "y": 140}, {"x": 200, "y": 100}]},
            {"kind": "drawPath", "strokes": [[[300, 300], [340, 260], [380, 300]], [{"x": 320, "y": 330}, {"x": 360, "y": 330}]]}
        ], "annotations": [
            {"kind": "freehand", "strokes": [[[1, 1], [2, 2]], [[3, 3]]]},
            {"kind": "freehand", "points": [[1, 1]]}
        ]}"#,
    )
    .unwrap();
    let strokes: Vec<Vec<usize>> =
        decision.actions.iter().map(|action| action.resolved_strokes().iter().map(Vec::len).collect()).collect();
    assert_eq!(strokes, [vec![3], vec![3, 2]]);
    let [multi, dot] = decision.annotations.as_slice() else { panic!() };
    assert_eq!(multi.strokes.as_ref().map(Vec::len), Some(1), "one point is not a line");
    assert_eq!(dot.points, None);
}

#[test]
fn a_malformed_list_never_becomes_a_different_action() {
    let drag = |files: serde_json::Value| json!([{"kind": "drag", "x": 1, "y": 2, "toX": 10, "toY": 10, "filePaths": files}]);
    for good in [json!(null), json!("/tmp/a.png"), json!(["~/a.png", " ~/b.png "])] {
        assert_eq!(actions(drag(good.clone())), 1, "{good}");
    }
    for bad in [json!(["/tmp/a.png", 7]), json!({"path": "/tmp/a.png"}), json!(["/tmp/a.png", " "])] {
        assert_eq!(actions(drag(bad.clone())), 0, "{bad}");
    }
    assert_eq!(actions(json!([{"kind": "pressKey", "key": "delete", "modifiers": [1]}])), 0);
    let files = parse(&json!({"actions": drag(json!(["~/a.png", " ~/b.png "]))}).to_string()).unwrap();
    assert_eq!(files.actions[0].file_paths, ["~/a.png", "~/b.png"]);
}

#[test]
fn parts_are_reported_as_soon_as_they_are_complete() {
    let mut stream = DecisionStream::default();
    let mut feed = |text: &str| {
        let chunks = Chunks::default();
        stream.feed(text).into_iter().for_each(|chunk| chunks.add(chunk));
        chunks.list()
    };
    assert!(feed(r#"{"actions":[{"kind":"click","x":320,"reason":"Say \"}]\" "#).is_empty());
    assert_eq!(feed(r#""},{"kind":"scroll"}], "annota"#), ["click 0", "scroll 1"]);
    assert_eq!(feed(r#"tions":[{"kind":"targetRing"}],"statusLabel":"Click"#), ["targetRing"]);
    assert_eq!(feed(r#"ing é","spokenReply":"The \"actions\": [{\"kind\":\"click\"}]"#), ["Clicking é"]);
    assert!(feed(r#"","done":true}"#).is_empty());
}

#[test]
fn the_stream_does_not_depend_on_how_the_text_is_cut() {
    let text = decision_json();
    for size in [1, 2, 7, 27, text.len()] {
        let mut stream = DecisionStream::default();
        let chunks = Chunks::default();
        let characters: Vec<char> = text.chars().collect();
        for piece in characters.chunks(size) {
            stream.feed(&piece.iter().collect::<String>()).into_iter().for_each(|chunk| chunks.add(chunk));
        }
        let mut list = chunks.list();
        list.sort();
        assert_eq!(list, ["Clicking Save", "click 0", "targetRing"], "pieces of {size}");
    }
}
