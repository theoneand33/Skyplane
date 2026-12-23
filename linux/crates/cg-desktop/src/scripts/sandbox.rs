//! Runs the Luau code itself, on a thread of its own, where it can calculate and [`Ask`] and nothing else.

use super::sight::{Area, Color, Target};
use super::{Ask, MAX_LIMIT_MS, Reply, Sighting};
use cg_core::models::{Point2D, Rect2D};
use mlua::chunk::ChunkMode;
use mlua::{Error, Lua, LuaOptions, MultiValue, StdLib, Table, Value, VmState};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// Everything of Luau that a script gets. What is not here is taken away, `require` and `loadstring` above all:
/// the first one reads files. `pcall` is missing so that no script can go on after an error.
const ALLOWED: &[&str] = &[
    "assert", "bit32", "error", "ipairs", "math", "next", "os", "pairs", "select", "string", "table", "tonumber", "tostring",
    "type", "typeof", "unpack", "utf8",
];
const MEMORY_LIMIT: usize = 32 * 1024 * 1024;
/// How much of what a script prints reaches the model. The end is kept, where a result usually is.
const MAX_SAID: usize = 400;
const MAX_ERROR: usize = 300;
const MAX_HOLD_MS: f64 = 5_000.0;
const DEFAULT_HOLD_MS: f64 = 25.0;
/// How much a colour channel must differ to count as a change.
const CHANGE_TOLERANCE: u8 = 24;

/// A script that runs. It stops when this is dropped.
pub(super) struct Script {
    stop: CancellationToken,
    said: Arc<Mutex<String>>,
    end: oneshot::Receiver<Result<(), String>>,
}

impl Script {
    pub(super) fn start(source: String, asks: mpsc::UnboundedSender<Ask>) -> std::io::Result<Self> {
        let (stop, said) = (CancellationToken::new(), Arc::new(Mutex::default()));
        let (ended, end) = oneshot::channel();
        std::thread::Builder::new().name("script".into()).spawn({
            let (stop, said) = (stop.clone(), said.clone());
            move || {
                let result = execute(&source, asks, stop, said).map_err(|error| explain(&error));
                // Nobody listens any more if the script was stopped.
                let _ = ended.send(result);
            }
        })?;
        Ok(Self { stop, said, end })
    }

    /// Returns when the code has run to its end, or with what is wrong with it.
    pub(super) async fn end(&mut self) -> Result<(), String> {
        (&mut self.end).await.unwrap_or_else(|_| Err("it broke off".into()))
    }

    /// The end of what it printed and returned.
    pub(super) fn said(&self) -> String {
        lock(&self.said).trim_end().to_owned()
    }
}

impl Drop for Script {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

fn execute(
    source: &str,
    asks: mpsc::UnboundedSender<Ask>,
    stop: CancellationToken,
    said: Arc<Mutex<String>>,
) -> mlua::Result<()> {
    let libraries = StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::BIT | StdLib::UTF8 | StdLib::OS;
    let lua = Lua::new_with(libraries, LuaOptions::new())?;
    let globals = lua.globals();
    for pair in globals.clone().pairs::<String, Value>() {
        let (name, _) = pair?;
        if !ALLOWED.contains(&name.as_str()) {
            globals.set(name, Value::Nil)?;
        }
    }
    provide(&lua, &globals, asks, said.clone())?;
    lua.sandbox(true)?;
    lua.set_memory_limit(MEMORY_LIMIT)?;
    lua.set_interrupt(move |_| if stop.is_cancelled() { Err(is_over()) } else { Ok(VmState::Continue) });
    // As text only: made-up bytecode could break out of Luau.
    let result: MultiValue = lua.load(source).set_name("=script").set_mode(ChunkMode::Text).eval()?;
    if !result.is_empty() {
        say(&said, &result)?;
    }
    Ok(())
}

/// Gives a script its functions.
fn provide(lua: &Lua, globals: &Table, asks: mpsc::UnboundedSender<Ask>, said: Arc<Mutex<String>>) -> mlua::Result<()> {
    globals.set("print", lua.create_function(move |_, words: MultiValue| say(&said, &words))?)?;
    globals.set("color", {
        let asks = asks.clone();
        lua.create_function(move |_, (x, y): (f64, f64)| ask(&asks, |reply| Ask::Color(Point2D::new(x, y), reply)))?
    })?;
    globals.set("waitForColor", {
        let asks = asks.clone();
        lua.create_function(move |_, (x, y, wanted, options): (f64, f64, String, Option<Table>)| {
            let options = Options::new(options, &["timeout", "tolerance"])?;
            let (at, wanted, limit) = (Point2D::new(x, y), color(&wanted, &options)?, options.time("timeout")?);
            ask(&asks, |reply| Ask::WaitForColor { at, wanted, limit, reply })
        })?
    })?;
    globals.set("waitForChange", {
        let asks = asks.clone();
        lua.create_function(move |_, (x, y, width, height, options): (f64, f64, f64, f64, Option<Table>)| {
            let options = Options::new(options, &["timeout", "tolerance"])?;
            let (area, limit) = (Area::new(Rect2D::new(x, y, width, height)), options.time("timeout")?);
            let tolerance = options.tolerance()?.unwrap_or(CHANGE_TOLERANCE);
            ask(&asks, |reply| Ask::WaitForChange { area, tolerance, limit, reply })
        })?
    })?;
    globals.set("find", {
        let asks = asks.clone();
        lua.create_function(move |lua, (wanted, options): (String, Option<Table>)| {
            let known = ["x", "y", "width", "height", "timeout", "tolerance", "moving"];
            let options = Options::new(options, &known)?;
            let (wanted, area, is_moving) = (color(&wanted, &options)?, options.area()?, options.flag("moving")?);
            let limit = options.time("timeout")?.unwrap_or_default();
            let found = ask(&asks, |reply| Ask::Find { wanted, area, limit, is_moving, reply })?;
            found.map(|found| describe(lua, found)).transpose()
        })?
    })?;
    globals.set("click", {
        let asks = asks.clone();
        lua.create_function(move |_, (target, y): (Value, Option<f64>)| {
            let target = match (target, y) {
                (Value::Table(target), None) => sighting(&target)?,
                (Value::Integer(x), Some(y)) => place(Point2D::new(x as f64, y)),
                (Value::Number(x), Some(y)) => place(Point2D::new(x, y)),
                (Value::Nil, _) => return Err(Error::runtime("click got nil: check that find returned something")),
                _ => return Err(Error::runtime("click takes x and y, or what find returned")),
            };
            ask(&asks, |reply| Ask::Click(target, reply))
        })?
    })?;
    globals.set("press", {
        let asks = asks.clone();
        lua.create_function(move |_, (key, hold): (String, Option<f64>)| {
            let hold = time(hold.unwrap_or(DEFAULT_HOLD_MS).min(MAX_HOLD_MS))?;
            ask(&asks, |reply| Ask::Press { key, hold, reply })
        })?
    })?;
    globals.set("wait", {
        lua.create_function(move |_, milliseconds: f64| {
            let time = time(milliseconds)?;
            ask(&asks, |reply| Ask::Wait(time, reply))
        })?
    })
}

/// Blocks the script until it has the answer.
fn ask<T>(asks: &mpsc::UnboundedSender<Ask>, question: impl FnOnce(Reply<T>) -> Ask) -> mlua::Result<T> {
    let (reply, answer) = oneshot::channel();
    asks.send(question(reply)).map_err(|_| is_over())?;
    answer.blocking_recv().map_err(|_| is_over())?.map_err(Error::runtime)
}

fn is_over() -> Error {
    Error::runtime("the script was stopped")
}

fn say(said: &Mutex<String>, words: &MultiValue) -> mlua::Result<()> {
    // From the end and no more than is kept: these copies do not count towards the memory limit.
    let (mut line, mut length) = (Vec::new(), 0);
    for word in words.iter().rev() {
        if length > MAX_SAID {
            break;
        }
        let word = match word {
            Value::String(word) => {
                let bytes = word.as_bytes();
                // A character takes at most four bytes.
                String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(MAX_SAID * 4)..]).into_owned()
            }
            word => word.to_string()?,
        };
        length += word.chars().count() + 1;
        line.push(word);
    }
    line.reverse();
    let mut said = lock(said);
    said.push_str(&line.join(" "));
    said.push('\n');
    if let Some((cut, _)) = said.char_indices().rev().nth(MAX_SAID) {
        said.drain(..cut);
    }
    Ok(())
}

/// The options of a call. A name that means nothing is an error, or the script would do something else than
/// the model thinks.
struct Options(Option<Table>);

impl Options {
    fn new(table: Option<Table>, known: &[&str]) -> mlua::Result<Self> {
        for pair in table.iter().flat_map(|table| table.pairs::<String, Value>()) {
            let (name, _) = pair?;
            if !known.contains(&name.as_str()) {
                return Err(Error::runtime(format!("there is no option {name}, only {}", known.join(", "))));
            }
        }
        Ok(Self(table))
    }

    fn number(&self, name: &str) -> mlua::Result<Option<f64>> {
        self.0.as_ref().map_or(Ok(None), |table| table.get(name))
    }

    fn flag(&self, name: &str) -> mlua::Result<bool> {
        self.0.as_ref().map_or(Ok(None), |table| table.get::<Option<bool>>(name)).map(Option::unwrap_or_default)
    }

    fn time(&self, name: &str) -> mlua::Result<Option<Duration>> {
        self.number(name)?.map(time).transpose()
    }

    fn tolerance(&self) -> mlua::Result<Option<u8>> {
        Ok(self.number("tolerance")?.map(|tolerance| tolerance.clamp(0.0, 255.0) as u8))
    }

    fn area(&self) -> mlua::Result<Option<Area>> {
        match [self.number("x")?, self.number("y")?, self.number("width")?, self.number("height")?] {
            [None, None, None, None] => Ok(None),
            [Some(x), Some(y), Some(width), Some(height)] => Ok(Some(Area::new(Rect2D::new(x, y, width, height)))),
            _ => Err(Error::runtime("an area needs x, y, width and height")),
        }
    }
}

fn color(text: &str, options: &Options) -> mlua::Result<Color> {
    let unknown = || Error::runtime(format!("{text} is no colour: use #RRGGBB, or a name such as red"));
    Color::parse(text, options.tolerance()?).ok_or_else(unknown)
}

fn time(milliseconds: f64) -> mlua::Result<Duration> {
    if milliseconds.is_nan() {
        return Err(Error::runtime("a time must be a number of milliseconds"));
    }
    Ok(Duration::from_secs_f64(milliseconds.clamp(0.0, MAX_LIMIT_MS as f64) / 1_000.0))
}

fn describe(lua: &Lua, found: Sighting) -> mlua::Result<Table> {
    let Sighting { target: Target { at, place }, velocity, seen_at } = found;
    let table = lua.create_table()?;
    let parts = [("x", at.x), ("y", at.y), ("left", place.x), ("top", place.y), ("width", place.width), ("height", place.height)];
    for (name, value) in parts.into_iter().chain([("vx", velocity.x), ("vy", velocity.y), ("seenAt", seen_at)]) {
        table.set(name, value)?;
    }
    Ok(table)
}

/// The reverse of [`describe`]. A script may also make a table of its own, with `x` and `y` only.
fn sighting(table: &Table) -> mlua::Result<Sighting> {
    let number = |name: &str| table.get::<Option<f64>>(name).map(Option::unwrap_or_default);
    let at = Point2D::new(table.get("x")?, table.get("y")?);
    let place = Rect2D::new(number("left")?, number("top")?, number("width")?, number("height")?);
    let velocity = Point2D::new(number("vx")?, number("vy")?);
    Ok(Sighting { target: Target { at, place }, velocity, seen_at: number("seenAt")? })
}

/// A place without anything known about it.
fn place(at: Point2D) -> Sighting {
    let target = Target { at, place: Rect2D::new(at.x, at.y, 0.0, 0.0) };
    Sighting { target, velocity: Point2D::default(), seen_at: 0.0 }
}

/// An error in one line, with the line of the script that it comes from.
fn explain(error: &Error) -> String {
    let (cause, traceback) = match error {
        Error::CallbackError { cause, traceback } => (cause.as_ref(), traceback.as_str()),
        error => (error, ""),
    };
    let text = match cause {
        Error::RuntimeError(text) | Error::MemoryError(text) | Error::SyntaxError { message: text, .. } => text.clone(),
        cause => cause.to_string(),
    };
    // A script can make an error of any length.
    let text: String = text.lines().next().unwrap_or_default().chars().take(MAX_ERROR).collect();
    let place = traceback.lines().find_map(|line| line.trim().strip_prefix("script:")?.split([':', ' ']).next());
    match place {
        Some(line) if !text.starts_with("script:") => format!("script:{line}: {text}"),
        _ => text,
    }
}

fn lock(said: &Mutex<String>) -> std::sync::MutexGuard<'_, String> {
    said.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether the thread itself ends, which the outcome of an action does not show.
    #[tokio::test]
    async fn code_that_is_stuck_ends_when_it_is_told_to() {
        let slow_pattern = "string.find(string.rep('a', 200000), string.rep('a*', 50) .. 'b')";
        for source in ["while true do end", slow_pattern] {
            let mut script = Script::start(source.into(), mpsc::unbounded_channel().0).unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
            script.stop.cancel();
            let end = tokio::time::timeout(Duration::from_secs(5), script.end()).await;
            let error = end.expect(source).unwrap_err();
            assert!(error.contains("the script was stopped"), "{source}: {error}");
        }
    }

    #[test]
    fn only_the_end_of_a_long_output_is_kept() {
        let (said, lua) = (Mutex::default(), Lua::new());
        for number in 0..1_000 {
            say(&said, &MultiValue::from_iter([Value::String(lua.create_string(format!("é{number}")).unwrap())])).unwrap();
        }
        let said = lock(&said);
        assert!(said.ends_with("é998\né999\n") && said.chars().count() <= MAX_SAID + 1);
    }
}
