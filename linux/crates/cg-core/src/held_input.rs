//! Remembers every key and button Cloudglide holds down, so that an interruption or an error never
//! leaves one stuck.

use std::sync::{Mutex, PoisonError};

/// A key by the code the desktop knows it by, or a pointer button by its Linux input event code.
/// Modifiers are ordinary keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldInput {
    Key(u32),
    Button(u32),
}

#[derive(Debug, Default)]
pub struct HeldInputs(Mutex<Vec<HeldInput>>);

impl HeldInputs {
    /// Records an input before it is pressed, so a failure in between still releases it.
    pub fn press(&self, input: HeldInput) {
        let mut held = self.lock();
        if !held.contains(&input) {
            held.push(input);
        }
    }

    /// Forgets an input. False if it was not held, for example after [`HeldInputs::drain`].
    pub fn release(&self, input: HeldInput) -> bool {
        let mut held = self.lock();
        let count = held.len();
        held.retain(|h| *h != input);
        held.len() < count
    }

    pub fn is_held(&self, input: HeldInput) -> bool {
        self.lock().contains(&input)
    }

    /// Forgets everything held and returns it in the order to release it, last pressed first.
    pub fn drain(&self) -> Vec<HeldInput> {
        self.lock().drain(..).rev().collect()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<HeldInput>> {
        // The list stays valid after a panic, and the inputs in it still need releasing.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
