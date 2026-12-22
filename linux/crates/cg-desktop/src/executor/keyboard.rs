use super::{Executor, failed, pause};
use crate::input::TextUse;
use cg_core::held_input::HeldInput;
use cg_core::key_chord::{KeyChord, Modifier};
use cg_core::ports::DesktopError;
use cg_core::trace::{self, Stage};
use tokio_util::sync::CancellationToken;

impl Executor {
    pub(super) async fn press_chord(
        &self,
        key: &str,
        modifiers: &[String],
        cancel: &CancellationToken,
    ) -> Result<(), DesktopError> {
        let unknown = || DesktopError::Failed(format!("Unsupported key: {key}"));
        let chord = KeyChord::parse(key, modifiers).ok_or_else(unknown)?;
        let keys = self.input.keys(&chord).ok_or_else(unknown)?;
        self.press_keys(&keys, 25.0, cancel).await?;
        // A new window or tab must take the keys before the next action types into it.
        if chord.modifiers.contains(&Modifier::MAIN) && ["n", "t", "o"].contains(&chord.key.as_str()) {
            pause(280.0, cancel).await?;
        }
        Ok(())
    }

    /// Types into the front window, and stops when another one comes to the front.
    pub(super) async fn type_text(&self, text: &str, cancel: &CancellationToken) -> Result<(), DesktopError> {
        // Looked up first, so text the layout cannot type is refused before any of it appears.
        let mut strokes = Vec::new();
        for c in text.replace("\r\n", "\n").chars() {
            let key = match c {
                '\n' => "return".into(),
                '\t' => "tab".into(),
                c => c.to_string(),
            };
            let text_use = if matches!(c, '\n' | '\t') { TextUse::Never } else { self.input.text_use() };
            if text_use == TextUse::Always {
                strokes.push(Stroke::Text(key));
                continue;
            }
            strokes.push(match self.input.keys(&KeyChord { key: key.clone(), modifiers: [].into() }) {
                Some(keys) => Stroke::Keys(keys),
                None if text_use == TextUse::MissingKeys => Stroke::Text(key),
                None => {
                    return Err(DesktopError::Failed(format!(
                        "The current keyboard layout cannot type \"{c}\". Nothing was typed."
                    )));
                }
            });
        }
        // Asked anew each time: some systems report a change only when asked.
        let front = || self.windows.desktop().borrow().front.clone();
        let target = front();
        for stroke in strokes {
            if front() != target {
                return Err(DesktopError::Cancelled);
            }
            match stroke {
                Stroke::Keys(keys) => self.press_keys(&keys, 4.0, cancel).await?,
                Stroke::Text(text) => {
                    trace::mark(Stage::InputDispatched);
                    self.input.text(&text).map_err(failed)?;
                }
            }
            pause(6.0, cancel).await?;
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

enum Stroke {
    Keys(Vec<u32>),
    Text(String),
}
