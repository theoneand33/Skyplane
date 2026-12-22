//! The JSON a model answers with, read into Cloudglide's own types.

mod stream;

pub use stream::DecisionStream;

use cg_core::models::{
    AnnotationKind, DesktopAction, MemoryUpdate, ModelDecision, Point2D, Rect2D, ScreenAnnotation, TokenUsage,
};
use cg_core::ports::ProviderError;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

type Fields = Map<String, Value>;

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
    let fields = first_object(&answer.text).ok_or_else(|| invalid("no JSON object"))?;
    let proposed = fields.get("actions").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    // What follows an action that cannot be understood may rest on it.
    let actions: Vec<_> = proposed.iter().map_while(|fields| action(fields.as_object()?)).collect();
    let is_cut = actions.len() < proposed.len();
    if actions.is_empty() && !proposed.is_empty() {
        return Err(invalid("it holds only unknown actions"));
    }
    let needs_verification = flag(&fields, "needsVerification").unwrap_or(false);
    Ok(ModelDecision {
        task_title: string(&fields, "taskTitle"),
        spoken_reply: string(&fields, "spokenReply").unwrap_or_default(),
        status_label: string(&fields, "statusLabel").unwrap_or_else(|| "Working".into()),
        actions,
        annotations: objects(&fields, "annotations").into_iter().filter_map(annotation).collect(),
        memory_updates: objects(&fields, "memoryUpdates").into_iter().filter_map(memory_update).collect(),
        needs_verification,
        done: flag(&fields, "done").unwrap_or(!needs_verification) && !is_cut,
        is_cut,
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

/// `None` for an unknown kind, and for one with a malformed list of files or modifiers: dropping
/// only some files, or pressing a key without its modifier, would be a different action.
fn action(fields: &Fields) -> Option<DesktopAction> {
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
        annotation: fields.get("annotation").and_then(Value::as_object).and_then(annotation),
        file_paths: file_paths(fields.get("filePaths"))?,
        reason: string(fields, "reason").unwrap_or_default(),
        ..DesktopAction::new(known(fields, "kind")?)
    })
}

fn annotation(fields: &Fields) -> Option<ScreenAnnotation> {
    let default = ScreenAnnotation::new(known::<AnnotationKind>(fields, "kind")?);
    let is_line = |points: &Vec<Point2D>| points.len() >= 2;
    let strokes = stroke_list(fields.get("strokes")).map(|strokes| strokes.into_iter().filter(is_line).collect::<Vec<_>>());
    Some(ScreenAnnotation {
        rect: fields.get("rect").and_then(rect),
        point: fields.get("point").and_then(point),
        to_point: fields.get("toPoint").and_then(point),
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

fn file_paths(value: Option<&Value>) -> Option<Vec<String>> {
    let paths: Vec<_> = strings(value)?.iter().map(|path| path.trim().to_owned()).collect();
    (!paths.iter().any(String::is_empty)).then_some(paths)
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
