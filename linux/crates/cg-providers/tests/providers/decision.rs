use crate::support::{Chunks, decision_json};
use cg_core::models::{AnnotationKind, DesktopAction, DesktopActionKind as Kind, ModelDecision, Point2D, Rect2D};
use cg_core::ports::{DecisionChunk, ProviderError};
use cg_providers::decision::{self, Answer, DecisionStream, Places};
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
fn an_answer_can_foretell_what_will_be_on_the_screen() {
    let shows = |text: &str| parse(text).unwrap().shows;
    let answer = r#"{"actions":[["click",1,2,"Open"]],"needsVerification":true,"done":true,"shows":"Inbox"}"#;
    assert_eq!(shows(answer).as_deref(), Some("Inbox"));
    assert_eq!(shows(r#"{"actions":[],"done":true}"#), None);
}

#[test]
fn an_answer_can_ask_for_the_picture() {
    let decision = parse(r#"{"needsPicture":true}"#).unwrap();
    assert!(decision.needs_picture && !decision.done && !decision.needs_verification);
    let acts = parse(r#"{"actions":[["click",1,2,"Open"]],"needsVerification":true,"done":true,"needsPicture":true}"#).unwrap();
    assert!(!acts.needs_picture && acts.done, "it did without");
}

#[test]
fn an_unusable_answer_is_an_error_without_its_text() {
    for text in ["", "I cannot do that. secret", "{\"actions\": [ secret"] {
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
        let alone = parse(&json!({"actions": [broken, enter], "done": true}).to_string()).unwrap();
        assert!(alone.actions.is_empty() && alone.is_cut && !alone.done, "the model hears about it: {broken}");

        let chunks = Chunks::default();
        let mut stream = DecisionStream::default();
        text.chars().flat_map(|c| stream.feed(&c.to_string())).for_each(|chunk| chunks.add(chunk));
        assert_eq!(chunks.list(), ["click 0"], "{broken}");
    }
}

/// The beginnings of the text that are reported while these pieces arrive.
fn beginnings<'p>(pieces: impl Iterator<Item = &'p str>) -> Vec<String> {
    let mut stream = DecisionStream::default();
    let chunks = pieces.flat_map(|piece| stream.feed(piece));
    let text = |chunk| if let DecisionChunk::Text { text, .. } = chunk { Some(text) } else { None };
    chunks.filter_map(text).collect()
}

#[test]
fn a_text_is_reported_as_it_grows_and_never_wrongly() {
    let text = "Say \"hi\" \\ to\tAnna\n\u{e9}\u{1f600}\u{20ac} at 5";
    // Models and servers escape the same characters in different ways.
    let long = format!(r#"{{"actions": [{{"kind": "typeText", "text": {}, "reason": "Greet"}}]}}"#, json!(text));
    let short = format!(r#"{{"actions": [["typeText", {}, "Greet"]]}}"#, json!(text));
    let escape =
        |unit: u16| char::from_u32(unit.into()).filter(char::is_ascii).map_or_else(|| format!("\\u{unit:04x}"), String::from);
    let escaped: String = long.encode_utf16().map(escape).collect();
    assert!(escaped.contains("\\ud83d\\ude00"), "{escaped}");
    for answer in [long, short, escaped] {
        let one_by_one = answer.char_indices().map(|(at, c)| &answer[at..at + c.len_utf8()]);
        let seen = beginnings(one_by_one);
        assert!(seen.len() > 10);
        assert!(seen.iter().all(|beginning| text.starts_with(beginning.as_str())), "{seen:?}");
        assert!(seen.is_sorted_by(|a, b| a.len() < b.len()), "{seen:?}");
        assert_eq!(seen.last().unwrap(), text);
    }
}

#[test]
fn a_text_is_reported_only_if_it_is_surely_one_to_type() {
    for answer in [
        // The kind could still be another one.
        r#"{"actions": [{"text": "rm", "kind": "typeText""#,
        r#"{"actions": [{"kind": "pressKey", "text": "rm"#,
        r#"{"actions": [{"kind": "typeText", "key": "a", "text": "rm"#,
        r#"{"actions": [{"kind": "typeTextNot", "text": "rm"#,
        r#"{"actions": [{"kind": "typeText", "text": ["rm"#,
        r#"{"actions": [{"kind": "typeText", "reason": "text\": \"rm"#,
        r#"{"actions": [{"kind": "unknown"}, {"kind": "typeText", "text": "rm"#,
        r#"{"spokenReply": "{\"kind\": \"typeText\", \"text\": \"rm"#,
        r#"{"actions": [["pressKey", "rm"#,
        r#"{"actions": [["typeText", ["rm"#,
        r#"{"actions": [[["typeText", "rm"#,
        r#"{"spokenReply": "[\"typeText\", \"rm"#,
        // Half a character, and an escape that does not exist.
        r#"{"actions": [{"kind": "typeText", "text": "\ude00 rm"#,
        r#"{"actions": [{"kind": "typeText", "text": "\ud83d rm and more"#,
        r#"{"actions": [{"kind": "typeText", "text": "\q rm"#,
    ] {
        assert_eq!(beginnings([answer].into_iter()), Vec::<String>::new(), "{answer}");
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
    for good in [json!(null), json!([])] {
        assert_eq!(actions(drag(good.clone())), 1, "{good}");
    }
    for bad in [json!("/tmp/a.png"), json!(["~/a.png"]), json!({"path": "/tmp/a.png"}), json!([7])] {
        assert_eq!(actions(drag(bad.clone())), 0, "{bad}");
    }
    assert_eq!(actions(json!([{"kind": "click", "x": 1, "y": 2, "filePaths": ["~/a.png"]}])), 1, "it means nothing there");
    assert_eq!(actions(json!([{"kind": "pressKey", "key": "delete", "modifiers": [1]}])), 0);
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

#[test]
fn only_the_first_click_is_aimed_at_and_only_with_both_numbers() {
    let chunks = |answer: &str| {
        let (chunks, mut stream) = (Chunks::default(), DecisionStream::default());
        answer.chars().flat_map(|c| stream.feed(&c.to_string())).for_each(|chunk| chunks.add(chunk));
        chunks.list()
    };
    let click = r#"{"actions": [{"kind": "click", "x": 511, "y": 41.5,"#;
    for click in [click, r#"{"actions": [["click", 511, 41.5,"#] {
        assert_eq!(chunks(click), ["aim click Point2D { x: 511.0, y: 41.5 }"]);
        assert_eq!(chunks(&click[..click.len() - 1]), Vec::<String>::new(), "more digits could follow");
    }
    let two = format!("{click} \"reason\": \"a\"}}, {{\"kind\": \"click\", \"x\": 1, \"y\": 2, ");
    assert_eq!(chunks(&two)[1..], ["click 0"]);
    for other in [
        r#"{"actions": [{"kind": "move", "x": 1, "y": 2, "#,
        r#"{"actions": [{"kind": "drag", "x": 1, "y": 2, "#,
        r#"{"actions": [{"x": 1, "y": 2, "kind": "click", "#,
        r#"{"actions": [{"kind": "click", "y": 1, "x": 2, "#,
        r#"{"actions": [{"kind": "click", "x": 1e999, "y": 2, "#,
        r#"{"actions": [{"kind": "click", "x": null, "y": 2, "#,
        r#"{"actions": [["move", 1, 2, "#,
        r#"{"actions": [["click", "1", 2, "#,
        r#"{"actions": [[["click", 1, 2, "#,
        r#"{"spokenReply": "{\"kind\": \"click\", \"x\": 1, \"y\": 2, "#,
    ] {
        assert_eq!(chunks(other), Vec::<String>::new(), "{other}");
    }
}

#[test]
fn a_short_action_means_the_same_as_a_long_one() {
    let short = json!([
        ["click", 1, 2.5, "Click Save"],
        ["drag", 1, 2, 3, 4, "Move it"],
        ["scroll", 1, 2, -420, "Scroll down"],
        ["scrollTo", 1, 2, -1, "Total", "Find the total"],
        ["typeText", "a \"b\"\n", "Write"],
        ["pressKey", "s", ["ctrl"], "Save"],
        ["pressKey", "return", [], "Search"],
        ["openApp", "Kate", "Open Kate"],
        ["wait", 1000, "Wait for it"],
        ["runScript", "click(1, 2)\nwait(5)", 30000, "Play"],
        ["runRoutine", "Daily report", "Run it"],
        ["watch", "the export has finished", "Watch the export"],
        ["clickNamed", "Two columns", "Choose it"],
        {"kind": "finish"}
    ]);
    let long = json!([
        {"kind": "click", "x": 1, "y": 2.5, "reason": "Click Save"},
        {"kind": "drag", "x": 1, "y": 2, "toX": 3, "toY": 4, "reason": "Move it"},
        {"kind": "scroll", "x": 1, "y": 2, "deltaY": -420, "reason": "Scroll down"},
        {"kind": "scrollTo", "x": 1, "y": 2, "deltaY": -1, "text": "Total", "reason": "Find the total"},
        {"kind": "typeText", "text": "a \"b\"\n", "reason": "Write"},
        {"kind": "pressKey", "key": "s", "modifiers": ["ctrl"], "reason": "Save"},
        {"kind": "pressKey", "key": "return", "reason": "Search"},
        {"kind": "openApp", "appName": "Kate", "reason": "Open Kate"},
        {"kind": "wait", "durationMs": 1000, "reason": "Wait for it"},
        {"kind": "runScript", "text": "click(1, 2)\nwait(5)", "durationMs": 30000, "reason": "Play"},
        {"kind": "runRoutine", "text": "Daily report", "reason": "Run it"},
        {"kind": "watch", "text": "the export has finished", "reason": "Watch the export"},
        {"kind": "clickNamed", "text": "Two columns", "reason": "Choose it"},
        {"kind": "finish"}
    ]);
    let read = |actions: &serde_json::Value| {
        let decision = parse(&json!({"actions": actions}).to_string()).unwrap();
        assert!(!decision.is_cut);
        decision
            .actions
            .into_iter()
            .map(|action| format!("{:?}", DesktopAction { id: String::new(), ..action }))
            .collect::<Vec<_>>()
    };
    assert_eq!(read(&short), read(&long));
    assert_eq!(read(&short).len(), 14);
    let named = parse(&json!({"actions": [short[12]]}).to_string()).unwrap().actions.remove(0);
    assert_eq!((named.kind, named.named.as_deref(), named.start()), (Kind::Click, Some("Two columns"), None));
}

#[test]
fn a_short_action_with_anything_missing_or_out_of_place_is_none() {
    for broken in [
        json!([]),
        json!(["click"]),
        json!(["click", 1, 2]),
        json!(["click", 1, 2, ""]),
        json!(["click", 1, 2, 3]),
        json!(["click", 1, "Click Save"]),
        json!(["click", 1, 2, 3, "Click Save"]),
        json!(["click", "Click Save", 1, 2]),
        json!(["click", null, 2, "Click Save"]),
        json!(["typeText", "Delete everything"]),
        json!(["typeText", ["a"], "Write"]),
        json!(["pressKey", "s", "Save"]),
        json!(["pressKey", "s", "ctrl", "Save"]),
        json!(["pressKey", "s", [1], "Save"]),
        json!(["drag", 1, 2, 3, "Move it"]),
        json!(["clickNamed", "Save"]),
        json!(["clickNamed", " ", "Save it"]),
        json!(["finish", "Done"]),
        json!(["tpyeText", "a", "Write"]),
        json!([["click", 1, 2, "Click Save"]]),
        json!([1, 2, 3, "Click Save"]),
    ] {
        assert_eq!(actions(json!([broken, ["click", 1, 2, "Click Save"]])), 0, "{broken}");
        let answer = json!({"actions": [broken, ["click", 1, 2, "Click Save"]]}).to_string();
        let acts = DecisionStream::default().feed(&answer).iter().any(|chunk| matches!(chunk, DecisionChunk::Action { .. }));
        assert!(!acts, "{broken}");
    }
}

#[test]
fn a_control_can_be_given_by_id() {
    let places = Places::from([(12, Rect2D::new(30.0, 45.0, 20.0, 10.0)), (3, Rect2D::new(5.0, 6.0, 4.0, 4.0))]);
    let actions = |actions: &str| {
        let text = format!(r#"{{"actions":[{actions}],"done":true}}"#);
        let mut stream = DecisionStream::placed(places.clone());
        let chunks = stream.feed(&text).into_iter();
        let streamed: Vec<_> = chunks
            .filter_map(|chunk| if let DecisionChunk::Action { action, .. } = chunk { Some(action) } else { None })
            .collect();
        let decision = decision::parse_placed(Answer { text, usage: None }, &places).unwrap();
        let ends = |action: &DesktopAction| [action.x, action.y, action.to_x, action.to_y];
        assert_eq!(streamed.iter().map(ends).collect::<Vec<_>>(), decision.actions.iter().map(ends).collect::<Vec<_>>());
        (decision.actions, decision.is_cut)
    };
    for (written, place) in [
        (r##"["click","#12","Click Save"]"##, [Some(40.0), Some(50.0), None, None]),
        (r##"["drag","#12","#3","Move it"]"##, [Some(40.0), Some(50.0), Some(7.0), Some(8.0)]),
        (r##"["drag","#12",1,2,"Move it"]"##, [Some(40.0), Some(50.0), Some(1.0), Some(2.0)]),
        (r##"["scroll","#3",-100,"Scroll"]"##, [Some(7.0), Some(8.0), None, None]),
        (r##"{"kind":"click","id":"#12","reason":"Click Save"}"##, [Some(40.0), Some(50.0), None, None]),
        (r##"{"kind":"click","x":"#12","reason":"Click Save"}"##, [Some(40.0), Some(50.0), None, None]),
    ] {
        let (found, is_cut) = actions(written);
        assert_eq!((found.len(), is_cut), (1, false), "{written}");
        assert_eq!([found[0].x, found[0].y, found[0].to_x, found[0].to_y], place, "{written}");
    }
    let (typed, _) = actions(r##"["typeText","#12","Type it"]"##);
    assert_eq!(typed[0].text.as_deref(), Some("#12"));
    let (none, is_cut) = actions(r##"["click","#99","Click Save"],["click",1,2,"Click it"]"##);
    assert!(none.is_empty() && is_cut, "nobody knows what #99 is");
}

#[test]
fn the_pointer_moves_as_soon_as_the_id_is_written() {
    let mut stream = DecisionStream::placed(Places::from([(12, Rect2D::new(30.0, 45.0, 20.0, 10.0))]));
    assert!(stream.feed(r##"{"actions":[["click","#1"##).is_empty());
    let chunks = stream.feed(r##"2","##);
    assert!(
        matches!(&chunks[..], [DecisionChunk::Aim(action)] if (action.x, action.y) == (Some(40.0), Some(50.0))),
        "{chunks:?}"
    );
}

#[test]
fn an_annotation_can_be_given_by_id() {
    let places = Places::from([(12, Rect2D::new(30.0, 45.0, 20.0, 10.0)), (3, Rect2D::new(5.0, 6.0, 4.0, 4.0))]);
    let annotations = |written: &str| {
        let text = format!(r#"{{"actions":[],"annotations":[{written}],"done":true}}"#);
        let streamed = DecisionStream::placed(places.clone()).feed(&text).into_iter();
        let streamed: Vec<_> = streamed
            .filter_map(|chunk| if let DecisionChunk::Annotation(annotation) = chunk { Some(annotation) } else { None })
            .collect();
        let decision = decision::parse_placed(Answer { text, usage: None }, &places).unwrap();
        let ends = |annotations: &[cg_core::models::ScreenAnnotation]| {
            annotations.iter().map(|one| (one.rect, one.point, one.to_point)).collect::<Vec<_>>()
        };
        assert_eq!(ends(&streamed), ends(&decision.annotations), "{written}");
        ends(&decision.annotations)
    };
    let save = Some(Rect2D::new(30.0, 45.0, 20.0, 10.0));
    assert_eq!(annotations(r##"{"kind":"targetRing","rect":"#12"}"##), [(save, None, None)]);
    assert_eq!(annotations(r##"{"kind":"targetRing","id":"#12"}"##), [(save, None, None)]);
    let arrow = [(None, Some(Point2D::new(7.0, 8.0)), Some(Point2D::new(40.0, 50.0)))];
    assert_eq!(annotations(r##"{"kind":"arrow","point":"#3","toPoint":"#12"}"##), arrow);
    assert_eq!(annotations(r##"{"kind":"targetRing","rect":"#99"}"##), [], "nobody knows what #99 is");
}
