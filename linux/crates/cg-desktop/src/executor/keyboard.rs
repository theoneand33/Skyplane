use super::{Executor, failed, pause};
use crate::input::TextUse;
use cg_core::held_input::HeldInput;
use cg_core::key_chord::{KeyChord, Modifier};
use cg_core::ports::{DesktopError, Pieces};
use cg_core::trace::{self, Stage};
use tokio_util::sync::CancellationToken;

/// How long a key of a text is down, and the time until the next one, in milliseconds. On Linux neither Chromium
/// nor a terminal lost anything at half of that. The other systems were not measured.
const KEY_HOLD_MS: f64 = if cfg!(target_os = "linux") { 1.0 } else { 4.0 };
const KEY_PAUSE_MS: f64 = if cfg!(target_os = "linux") { 1.0 } else { 6.0 };

impl Executor {
    pub(super) async fn press_chord(
        &self,
        key: &str,
        modifiers: &[String],
        cancel: &CancellationToken,
    ) -> Result<(), DesktopError> {
        let unknown = || DesktopError::Failed(format!("Unsupported key: {key}"));
        let chord = KeyChord::parse(key, modifiers).ok_or_else(unknown)?;
        if !self.hold_chord(&chord, 25.0, cancel).await? {
            return Err(unknown());
        }
        // A new window or tab must take the keys before the next action types into it.
        if chord.modifiers.contains(&Modifier::MAIN) && ["n", "t", "o"].contains(&chord.key.as_str()) {
            pause(280.0, cancel).await?;
        }
        Ok(())
    }

    /// Holds a chord down for so long. `false` if the keyboard layout lacks its key.
    pub(crate) async fn hold_chord(
        &self,
        chord: &KeyChord,
        hold_ms: f64,
        cancel: &CancellationToken,
    ) -> Result<bool, DesktopError> {
        let Some(keys) = self.input.keys(chord) else { return Ok(false) };
        self.press_keys(&keys, hold_ms, cancel).await.map(|()| true)
    }

    /// Types into the front window, and stops when another one comes to the front.
    pub(super) async fn type_text(&self, text: &str, cancel: &CancellationToken) -> Result<(), DesktopError> {
        // Looked up first, so text the layout cannot type is refused before any of it appears.
        let strokes = self.strokes(text).map_err(|c| cannot_type(c, "Nothing was typed."))?;
        self.strike(strokes, &self.front(), &mut 0, cancel).await
    }

    /// Types pieces of a text until there are no more. Returns how many characters were typed.
    pub(super) async fn type_as_it_comes(
        &self,
        mut pieces: Pieces,
        cancel: &CancellationToken,
    ) -> (usize, Result<(), DesktopError>) {
        let (window, mut typed) = (self.front(), 0);
        while let Some(piece) = cancel.run_until_cancelled(pieces.recv()).await {
            let Some(piece) = piece else { return (typed, Ok(())) };
            let result = match self.strokes(&piece) {
                Ok(strokes) => self.strike(strokes, &window, &mut typed, cancel).await,
                Err(c) => Err(cannot_type(c, &format!("Only the first {typed} characters were typed."))),
            };
            if result.is_err() {
                return (typed, result);
            }
        }
        (typed, Err(DesktopError::Cancelled))
    }

    /// What types `text`, or the first character that the layout lacks.
    fn strokes(&self, text: &str) -> Result<Vec<Stroke>, char> {
        text.replace("\r\n", "\n").chars().map(|c| self.stroke(c)).collect()
    }

    pub(super) fn stroke(&self, c: char) -> Result<Stroke, char> {
        let key = match c {
            '\n' => "return".into(),
            '\t' => "tab".into(),
            c => c.to_string(),
        };
        let text_use = if matches!(c, '\n' | '\t') { TextUse::Never } else { self.input.text_use(c) };
        if text_use == TextUse::Always {
            return Ok(Stroke::Text(key));
        }
        match self.input.keys(&KeyChord { key: key.clone(), modifiers: [].into() }) {
            Some(keys) => Ok(Stroke::Keys(keys)),
            None if text_use == TextUse::MissingKeys => Ok(Stroke::Text(key)),
            // A text can do without its emoji, which are the symbols up there, but not without a letter.
            None if c.len_utf16() == 2 && !c.is_alphanumeric() => Ok(Stroke::Nothing),
            None => Err(c),
        }
    }

    /// Asked anew each time: some systems report a change only when asked.
    fn front(&self) -> Option<String> {
        self.windows.desktop().borrow().front.clone()
    }

    async fn strike(
        &self,
        strokes: Vec<Stroke>,
        window: &Option<String>,
        typed: &mut usize,
        cancel: &CancellationToken,
    ) -> Result<(), DesktopError> {
        for stroke in strokes {
            if self.front() != *window {
                return Err(DesktopError::Cancelled);
            }
            match stroke {
                Stroke::Nothing => {}
                Stroke::Keys(keys) => self.press_keys(&keys, KEY_HOLD_MS, cancel).await?,
                Stroke::Text(text) => {
                    trace::mark(Stage::InputDispatched);
                    self.input.text(&text).map_err(failed)?;
                }
            }
            *typed += 1;
            pause(KEY_PAUSE_MS, cancel).await?;
        }
        Ok(())
    }

    /// Presses keys in order, holds them, and releases them in reverse.
    async fn press_keys(&self, keys: &[u32], hold_ms: f64, cancel: &CancellationToken) -> Result<(), DesktopError> {
        for key in keys {
            self.press(HeldInput::Key(*key))?;
        }
        pause(hold_ms, cancel).await?;
        for key in keys.iter().rev() {
            self.release(HeldInput::Key(*key))?;
        }
        Ok(())
    }
}

pub(super) enum Stroke {
    Keys(Vec<u32>),
    Text(String),
    /// An emoji that no key types.
    Nothing,
}

fn cannot_type(c: char, so_far: &str) -> DesktopError {
    DesktopError::Failed(format!("The current keyboard layout cannot type \"{c}\". {so_far}"))
}
