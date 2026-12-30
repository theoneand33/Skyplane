//! What the model is told: standing instructions, and one message per step.

mod changes;
mod known;

use crate::decision::Places;
use cg_core::key_chord::Modifier;
use cg_core::models::{ActionOutcome, MAX_SUMMARY_CHARS, TurnContext};
use cg_core::system;
use changes::{Changes, changes};
use known::Told;
use std::fmt::Write;
use std::sync::LazyLock;

pub use known::Known;

/// The answer format and the rules for using the desktop of this system.
pub static INSTRUCTIONS: LazyLock<String> = LazyLock::new(|| {
    let controls = if cfg!(target_os = "macos") {
        include_str!("prompt/controls/macos.md")
    } else if cfg!(windows) {
        include_str!("prompt/controls/windows.md")
    } else {
        include_str!("prompt/controls/linux.md")
    };
    include_str!("prompt/instructions.md")
        .replace("{controls}", controls.trim_end())
        .replace("{scripts}", include_str!("prompt/scripts.md").trim_end())
        .replace("{writing}", include_str!("prompt/writing.md").trim_end())
        .replace("{system}", system::NAME)
        .replace("{modifier}", Modifier::MAIN_NAME)
});

const MAX_HISTORY: usize = 4;
const MAX_OUTCOMES: usize = 8;
/// Until then an application may not have shown what an action did.
const EFFECT_MS: f64 = 2_000.0;

/// How a conversation that still has the message before is told the list of controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Controls {
    /// All of them again.
    #[default]
    Whole,
    /// Only what changed, if that is much shorter.
    Changes,
    /// The same, and what moved together, such as a scrolled page, as one move.
    Moves,
    /// Only what changed, and every control has an id that the model gives instead of a place. What moved is told as a number.
    Ids,
}

pub struct Message {
    pub text: String,
    /// The controls that the model knows after this message, for the next one.
    pub known: Known,
    /// Where the controls are that the model can give by id.
    pub places: Places,
}

/// The message for one step of a turn.
pub fn for_step(context: &TurnContext) -> String {
    for_next_step(context, Controls::Whole, &Known::default()).text
}

/// The same for a conversation that still has the message before, which left it with the controls `known`.
pub fn for_next_step(context: &TurnContext, tells: Controls, known: &Known) -> Message {
    let frame = &context.frame;
    let mut text = format!("User instruction: {}\n", context.user_instruction);
    let mut line = |args: std::fmt::Arguments| {
        // Writing to a string cannot fail.
        let _ = writeln!(text, "{args}");
    };
    if frame.jpeg.is_empty() {
        line(format_args!("No screenshot is attached. Answer from the instruction alone."));
    } else {
        line(format_args!(
            "Screen image size: {}x{} px (display {}, scale {}x, frame #{})",
            frame.image_width, frame.image_height, frame.display.id, frame.display.scale_factor, frame.sequence
        ));
        line(format_args!(
            "Frontmost app: {} ({}) | Window: {}",
            frame.frontmost_app, frame.frontmost_app_id, frame.window_title
        ));
    }
    if context.leaves_out_picture {
        line(format_args!("The picture is left out, since the summary below describes the window (rule 18)."));
    }
    if let Some(ms) = context.ms_since_last_action.filter(|_| !frame.jpeg.is_empty()) {
        let early = if ms < EFFECT_MS { ". If its effect does not show yet, wait 1000 ms and do not repeat it" } else { "" };
        line(format_args!("Taken {:.1} s after your last action{early}.", ms / 1_000.0));
    }
    line(format_args!("Step {} of {}. Active task: {}", context.step_index + 1, context.max_steps, context.task_title));
    if context.display_changed_since_last_step {
        line(format_args!(
            "NOTICE: The display changed since the previous step. Verify effects before repeating actions and use only current coordinates."
        ));
    }
    if !context.memory_context.is_empty() {
        line(format_args!("\nMemory & Continuity:\n{}", context.memory_context));
    }
    if !context.recent_history.is_empty() {
        line(format_args!("\nRecent conversation:\n{}", history(context)));
    }
    if !context.previous_outcomes.is_empty() {
        line(format_args!(
            "\nPrevious action outcomes in this turn (do not repeat actions marked ok, except wait while an operation is still in progress and scroll while the view still moves; replan any deferred action from the current screen):\n{}",
            outcomes(context)
        ));
    }
    let controls: String = frame.ax_summary.chars().take(MAX_SUMMARY_CHARS).collect();
    let (now, places) = if controls.is_empty() {
        (known.forgotten(), Places::default())
    } else if tells == Controls::Ids {
        let (told, now) = known.tell(controls);
        line(format_args!("{}", by_id(&told)));
        let places = now.places();
        (now, places)
    } else {
        let changes = (tells != Controls::Whole).then(|| changes(known.list(), &controls, tells == Controls::Moves)).flatten();
        line(format_args!("{}", by_place(changes.as_ref(), &controls)));
        (changes.map_or(controls, |changes| changes.known).into(), Places::default())
    };
    text.push_str("\nReply with ONLY the JSON object. Think first only if it is unclear which control is meant.");
    Message { text, known: now, places }
}

fn by_id(told: &Told) -> String {
    match told {
        Told::Whole(list) => format!(
            "\nVisible UI elements (Accessibility summary). Each begins with its id, which it keeps when it moves. For an action on one of them write the id instead of x and y, as in [\"click\",\"#12\",reason], and Skyplane finds its place:\n{list}"
        ),
        Told::Changes(changes) if changes.is_empty() => {
            "\nVisible UI elements (Accessibility summary): exactly those of the message before, with the same ids.".into()
        }
        Told::Changes(changes) => format!(
            "\nVisible UI elements (Accessibility summary): those of the message before, with the same ids, except for these changes:\n{changes}"
        ),
    }
}

fn by_place(changes: Option<&Changes>, controls: &str) -> String {
    match changes {
        Some(Changes { text, .. }) if text.is_empty() => {
            "\nVisible UI elements (Accessibility summary): exactly those of the message before, at the same places.".into()
        }
        Some(Changes { text, .. }) => format!(
            "\nVisible UI elements (Accessibility summary): those of the message before, at the same places, except for these changes:\n{text}"
        ),
        None => format!("\nVisible UI elements (Accessibility summary):\n{controls}"),
    }
}

/// The last things that were said, one in each line.
pub fn history(context: &TurnContext) -> String {
    let said = last(&context.recent_history, MAX_HISTORY).iter();
    said.map(|message| format!("[{}] {}", message.role, message.text)).collect::<Vec<_>>().join("\n")
}

/// Only what the user wants and what was done for it, for a model that gets everything else in another way.
pub fn instruction(context: &TurnContext) -> String {
    let wanted = context.user_instruction.clone();
    if context.previous_outcomes.is_empty() {
        return wanted;
    }
    format!("{wanted}\n\nThis is under way. Look at the screen and do only what is left. Done so far:\n{}", outcomes(context))
}

fn outcomes(context: &TurnContext) -> String {
    let done = last(&context.previous_outcomes, MAX_OUTCOMES).iter().map(|outcome| {
        let reason = if outcome.reason.is_empty() { String::new() } else { format!("{}: ", outcome.reason) };
        let advice = outcome.advice.map(|advice| format!(". {advice}")).unwrap_or_default();
        format!("- {}: {} ({reason}{}{advice})", outcome.kind.as_str(), status(outcome), outcome.detail)
    });
    done.collect::<Vec<_>>().join("\n")
}

fn last<T>(items: &[T], count: usize) -> &[T] {
    &items[items.len().saturating_sub(count)..]
}

fn status(outcome: &ActionOutcome) -> &'static str {
    if outcome.succeeded {
        "ok"
    } else if outcome.cancelled {
        "cancelled"
    } else if outcome.skipped_due_to_stale_frame {
        "deferred"
    } else {
        "failed"
    }
}
