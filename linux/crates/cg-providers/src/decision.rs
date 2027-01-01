//! The JSON a model answers with, read into Skyplane's own types.

mod stream;

pub use stream::DecisionStream;

use cg_core::models::{
    AnnotationKind, DesktopAction, DesktopActionKind, MemoryUpdate, ModelDecision, Point2D, Rect2D, ScreenAnnotation, TokenUsage,
};
use cg_core::ports::ProviderError;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::collections::HashMap;

type Fields = Map<String, Value>;

/// Where each control is that an answer can give by its id, as in `"#12"`, instead of by numbers.
pub type Places = HashMap<u32, Rect2D>;

/// A model's answer to one step.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub text: String,
    pub usage: Option<TokenUsage>,
}

pub(crate) fn invalid(what: &str) -> ProviderError {
    ProviderError::Other(format!("Invalid model response: {what}"))
}

/// Reads the first JSON object in the answer, so code fences and remarks around it do no harm.
pub fn parse(answer: Answer) -> Result<ModelDecision, ProviderError> {
    parse_placed(answer, &Places::default())
}

/// The same for an answer to a message that gave the controls ids.
pub fn parse_placed(answer: Answer, places: &Places) -> Result<ModelDecision, ProviderError> {
    let fields = first_object(&answer.text).ok_or_else(|| invalid("no JSON object"))?;
    let proposed = fields.get("actions").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    // What follows an action that cannot be understood may rest on it.
    let actions: Vec<_> = proposed.iter().map_while(|item| action(item, places)).collect();
    let is_cut = actions.len() < proposed.len();
    let needs_verification = flag(&fields, "needsVerification").unwrap_or(false);
    let needs_picture = proposed.is_empty() && flag(&fields, "needsPicture").unwrap_or(false);
    Ok(ModelDecision {
        task_title: string(&fields, "taskTitle"),
        spoken_reply: string(&fields, "spokenReply").unwrap_or_default(),
        status_label: string(&fields, "statusLabel").unwrap_or_else(|| "Working".into()),
        actions,
        annotations: objects(&fields, "annotations").into_iter().filter_map(|fields| annotation(fields, places)).collect(),
        memory_updates: objects(&fields, "memoryUpdates").into_iter().filter_map(memory_update).collect(),
        needs_verification,
        done: flag(&fields, "done").unwrap_or(!needs_verification) && !is_cut && !needs_picture,
        shows: string(&fields, "shows"),
        needs_picture,
        is_cut,
        seen: None,
        usage: answer.usage,
    })
}

/// Whether the answer itself says that the task is done, rather than leaving it out.
pub(crate) fn says_done(text: &str) -> bool {
    first_object(text).and_then(|fields| flag(&fields, "done")) == Some(true)
}

fn first_object(text: &str) -> Option<Fields> {
    let from = &text[text.find('{')?..];
    serde_json::Deserializer::from_str(from).into_iter().next()?.ok()
}

/// The values that follow the kind of a short action, before its reason.
fn short_form(kind: &str) -> Option<&'static [&'static str]> {
    Some(match kind {
        "click" | "doubleClick" | "rightClick" | "move" => &["x", "y"],
        "drag" => &["x", "y", "toX", "toY"],
        "scroll" => &["x", "y", "deltaY"],
        "scrollTo" => &["x", "y", "deltaY", "text"],
        "typeText" | "runRoutine" | "watch" | "clickNamed" => &["text"],
        "pressKey" => &["key", "modifiers"],
        "openApp" | "focusApp" => &["appName"],
        "wait" => &["durationMs"],
        "runScript" => &["text", "durationMs"],
        _ => return None,
    })
}

/// An action as `{"kind": "click", "x": 1, "y": 2, "reason": "Click Save"}` or as
/// `["click", 1, 2, "Click Save"]`. The short form counts only with exactly its values and a reason. An id that
/// `places` does not have makes no action, since there is no telling what was meant.
fn action(item: &Value, places: &Places) -> Option<DesktopAction> {
    let items = match item {
        Value::Object(fields) => return long_action(&fields_placed(fields, places)?, places),
        Value::Array(items) => items,
        _ => return None,
    };
    let names = short_form(items.first()?.as_str()?)?;
    let items = &items_placed(items, names, places)?;
    let is_right = |(name, value): (&&str, &Value)| match *name {
        "text" | "key" | "appName" => value.is_string(),
        "modifiers" => value.is_array(),
        _ => value.is_number(),
    };
    let (values, reason) = (items.get(1..items.len() - 1)?, items.last()?.as_str()?);
    if values.len() != names.len() || !names.iter().zip(values).all(is_right) || reason.trim().is_empty() {
        return None;
    }
    let named = ["kind"].iter().chain(names).chain(&["reason"]).zip(items);
    long_action(&named.map(|(name, value)| ((*name).to_owned(), value.clone())).collect(), places)
}

/// The place of the control with this id. `None` if it is not an id, and `Some(None)` if no control has it.
fn place_of(value: &Value, places: &Places) -> Option<Option<Rect2D>> {
    let id = value.as_str()?.strip_prefix('#')?;
    Some(id.parse().ok().and_then(|id: u32| places.get(&id)).copied())
}

/// A short action with x and y in place of each id.
fn items_placed(items: &[Value], names: &[&str], places: &Places) -> Option<Vec<Value>> {
    let mut placed = Vec::from_iter(items.first().cloned());
    for item in &items[1..] {
        let is_place = matches!(names.get(placed.len() - 1), Some(&("x" | "toX")));
        match place_of(item, places).filter(|_| is_place) {
            Some(place) => placed.extend(place.map(|place| [place.center().x.into(), place.center().y.into()])?),
            None => placed.push(item.clone()),
        }
    }
    Some(placed)
}

/// The same for a long one, which has an id as `x` or `toX`, or as `id`.
fn fields_placed(fields: &Fields, places: &Places) -> Option<Fields> {
    let mut placed = fields.clone();
    for (name, x, y) in [("id", "x", "y"), ("x", "x", "y"), ("toX", "toX", "toY")] {
        if let Some(place) = fields.get(name).and_then(|value| place_of(value, places)) {
            let place = place?.center();
            placed.extend([(x.to_owned(), place.x.into()), (y.to_owned(), place.y.into())]);
        }
    }
    Some(placed)
}

/// `None` for an unknown kind, and for one that would become a different action: a key without its malformed list of
/// modifiers, or a drop of files, which Skyplane cannot do, as a drag on the screen.
fn long_action(fields: &Fields, places: &Places) -> Option<DesktopAction> {
    let names_files = || {
        fields.get("filePaths").is_some_and(|files| !files.is_null() && files.as_array().is_none_or(|files| !files.is_empty()))
    };
    if fields.get("kind").and_then(Value::as_str) == Some("drag") && names_files() {
        return None;
    }
    if fields.get("kind").and_then(Value::as_str) == Some("clickNamed") {
        let named = string(fields, "text").filter(|name| !name.trim().is_empty())?;
        let reason = string(fields, "reason").unwrap_or_default();
        return Some(DesktopAction { named: Some(named), reason, ..DesktopAction::new(DesktopActionKind::Click) });
    }
    Some(DesktopAction {
        x: number(fields, "x"),
        y: number(fields, "y"),
        to_x: number(fields, "toX"),
        to_y: number(fields, "toY"),
        points: point_list(fields.get("points")),
        strokes: stroke_list(fields.get("strokes")),
        delta_x: number(fields, "deltaX"),
        delta_y: number(fields, "deltaY"),
        text: string(fields, "text"),
        key: string(fields, "key"),
        modifiers: strings(fields.get("modifiers"))?,
        app_name: string(fields, "appName"),
        duration_ms: number(fields, "durationMs").map(|ms| ms as i64),
        annotation: fields.get("annotation").and_then(Value::as_object).and_then(|fields| annotation(fields, places)),
        reason: string(fields, "reason").unwrap_or_default(),
        ..DesktopAction::new(known(fields, "kind")?)
    })
}

/// An id that `places` does not have makes no annotation.
fn annotation(fields: &Fields, places: &Places) -> Option<ScreenAnnotation> {
    let place = |name: &str| match fields.get(name).and_then(|value| place_of(value, places)) {
        Some(place) => place.map(Some),
        None => Some(None),
    };
    let (own, rect_of, point_of, to_point_of) = (place("id")?, place("rect")?, place("point")?, place("toPoint")?);
    let default = ScreenAnnotation::new(known::<AnnotationKind>(fields, "kind")?);
    let is_line = |points: &Vec<Point2D>| points.len() >= 2;
    let strokes = stroke_list(fields.get("strokes")).map(|strokes| strokes.into_iter().filter(is_line).collect::<Vec<_>>());
    Some(ScreenAnnotation {
        rect: rect_of.or_else(|| fields.get("rect").and_then(rect)).or(own),
        point: point_of.map(|place| place.center()).or_else(|| fields.get("point").and_then(point)),
        to_point: to_point_of.map(|place| place.center()).or_else(|| fields.get("toPoint").and_then(point)),
        points: point_list(fields.get("points")).filter(is_line),
        strokes: strokes.filter(|strokes| !strokes.is_empty()),
        label: string(fields, "label"),
        color_hex: string(fields, "colorHex").unwrap_or(default.color_hex),
        ttl_seconds: number(fields, "ttlSeconds").unwrap_or(default.ttl_seconds),
        ..default
    })
}

fn memory_update(fields: &Fields) -> Option<MemoryUpdate> {
    Some(MemoryUpdate {
        scope: string(fields, "scope").unwrap_or_else(|| "task".into()),
        key: string(fields, "key")?,
        value: string(fields, "value")?,
    })
}

fn objects<'a>(fields: &'a Fields, name: &str) -> Vec<&'a Fields> {
    fields.get(name).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object).collect()
}

fn string(fields: &Fields, name: &str) -> Option<String> {
    fields.get(name)?.as_str().map(str::to_owned)
}

fn flag(fields: &Fields, name: &str) -> Option<bool> {
    fields.get(name)?.as_bool()
}

fn number(fields: &Fields, name: &str) -> Option<f64> {
    fields.get(name).and_then(as_number)
}

/// Models sometimes put a number in quotes.
fn as_number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str()?.trim().parse().ok()).filter(|number| number.is_finite())
}

/// A value from a fixed list of names.
fn known<T: DeserializeOwned>(fields: &Fields, name: &str) -> Option<T> {
    T::deserialize(fields.get(name)?).ok()
}

/// Empty when there is none, `None` when it is not a list of strings.
fn strings(value: Option<&Value>) -> Option<Vec<String>> {
    match value {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(Value::String(one)) => Some(vec![one.clone()]),
        Some(Value::Array(list)) => list.iter().map(|item| item.as_str().map(str::to_owned)).collect(),
        Some(_) => None,
    }
}

/// `{"x": 1, "y": 2}` or `[1, 2]`.
fn point(value: &Value) -> Option<Point2D> {
    let (x, y) = match value {
        Value::Object(fields) => (fields.get("x")?, fields.get("y")?),
        Value::Array(pair) => (pair.first()?, pair.get(1)?),
        _ => return None,
    };
    Some(Point2D::new(as_number(x)?, as_number(y)?))
}

fn rect(value: &Value) -> Option<Rect2D> {
    let fields = value.as_object()?;
    Some(Rect2D::new(number(fields, "x")?, number(fields, "y")?, number(fields, "width")?, number(fields, "height")?))
}

fn point_list(value: Option<&Value>) -> Option<Vec<Point2D>> {
    let points: Vec<_> = value?.as_array()?.iter().filter_map(point).collect();
    (!points.is_empty()).then_some(points)
}

fn stroke_list(value: Option<&Value>) -> Option<Vec<Vec<Point2D>>> {
    let strokes: Vec<_> = value?.as_array()?.iter().filter_map(|stroke| point_list(Some(stroke))).collect();
    (!strokes.is_empty()).then_some(strokes)
}
