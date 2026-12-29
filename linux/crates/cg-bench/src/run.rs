//! Runs whole requests with the real assistant, engine, provider, capture and executor.

use crate::delays::{self, MODEL_START};
use crate::desk::Desk;
use crate::scene::{Want, progress};
use crate::script::{
    self, DRAW, EXPORT, FORM, LONG_TEXT, MAXIMIZE, MENU, ONE_CLICK, PAUSE_MUSIC, REPLACE, REPLACE_TWO, REWRITE, SCROLL, SEARCH,
    SLOW, TWO_CHANGES, TWO_CLICKS, TWO_NAMES, VERY_SLOW, VOLUME_UP, WARM,
};
use crate::voice::{Recorded, recognizer};
use cg_core::assistant::{Assistant, Order, Setup, SharingState};
use cg_core::engine::{EngineConfig, TurnEngine};
use cg_core::memory::MemoryStore;
use cg_core::models::{AssistantState, ScreenFrame, TurnContext};
use cg_core::ports::ModelProvider;
use cg_core::trace::{self, Mark, Stage};
use cg_desktop::paused::PausedApps;
use cg_desktop::session::SharedDesktop;
use cg_providers::cli::claude::Claude;
use cg_providers::cli::{CliProvider, Program};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{sleep, timeout};
use tokio_util::sync::CancellationToken;

/// After how many questions a conversation is started anew.
const CONVERSATION: usize = 14;
const LIMIT: Duration = Duration::from_secs(30);
/// Between two requests of a conversation.
const PAUSE: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scenario {
    pub name: &'static str,
    pub about: &'static str,
    instruction: &'static str,
    input: Input,
    before: Before,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Input {
    Typed,
    Spoken,
    /// Long speech, with the real speech recognition.
    Dictated,
}

/// What happened before the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Before {
    Nothing,
    /// The user stopped another request while the model was answering it.
    Stopped,
    /// The conversation with the model is as long as it may get.
    LongTalk,
}

pub const SCENARIOS: [Scenario; 23] = [
    Scenario {
        name: "typed",
        about: "typed, two clicks in two steps",
        instruction: TWO_CHANGES,
        input: Input::Typed,
        before: Before::Nothing,
    },
    Scenario {
        name: "spoken",
        about: "spoken just after the microphone was switched on, two clicks in two steps",
        instruction: TWO_CHANGES,
        input: Input::Spoken,
        before: Before::Nothing,
    },
    Scenario {
        name: "scroll",
        about: "typed, \"scroll down\"",
        instruction: SCROLL,
        input: Input::Typed,
        before: Before::Nothing,
    },
    Scenario {
        name: "label",
        about: "typed, \"click Save\", which is the label of one button",
        instruction: ONE_CLICK,
        input: Input::Typed,
        before: Before::Nothing,
    },
    Scenario {
        name: "after-stop",
        about: "typed, right after another request was stopped",
        instruction: TWO_CHANGES,
        input: Input::Typed,
        before: Before::Stopped,
    },
    Scenario {
        name: "long-talk",
        about: "typed, as the 15th question of a conversation",
        instruction: TWO_CHANGES,
        input: Input::Typed,
        before: Before::LongTalk,
    },
    Scenario {
        name: "one-screen",
        about: "typed: click a field, type, press Enter, then one more click",
        instruction: SEARCH,
        input: Input::Typed,
        before: Before::Nothing,
    },
    Scenario {
        name: "form",
        about: "typed: click and fill in two fields",
        instruction: FORM,
        input: Input::Typed,
        before: Before::Nothing,
    },
    Scenario {
        name: "replace",
        about: "typed: click a field, select all, type",
        instruction: REPLACE,
        input: Input::Typed,
        before: Before::Nothing,
    },
    Scenario {
        name: "replace-two",
        about: "typed: the same in two fields of a form",
        instruction: REPLACE_TWO,
        input: Input::Typed,
        before: Before::Nothing,
    },
    Scenario {
        name: "rewrite",
        about: "typed: select all where the keyboard is, write 120 words",
        instruction: REWRITE,
        input: Input::Typed,
        before: Before::Nothing,
    },
    Scenario {
        name: "long-text",
        about: "typed: write 120 words",
        instruction: LONG_TEXT,
        input: Input::Typed,
        before: Before::Nothing,
    },
    Scenario {
        name: "slow-app",
        about: "typed: two clicks, and the window answers the first after 1 s",
        instruction: SLOW,
        input: Input::Typed,
        before: Before::Nothing,
    },
    Scenario {
        name: "very-slow-app",
        about: "typed: two clicks, and the window answers the first after 4 s",
        instruction: VERY_SLOW,
        input: Input::Typed,
        before: Before::Nothing,
    },
    Scenario {
        name: "two-names",
        about: "spoken: \"click Save, then click Bold\"",
        instruction: TWO_CLICKS,
        input: Input::Spoken,
        before: Before::Nothing,
    },
    Scenario {
        name: "menu",
        about: "spoken: open a menu and choose from it, not named in the request",
        instruction: MENU,
        input: Input::Spoken,
        before: Before::Nothing,
    },
    Scenario {
        name: "menu-names",
        about: "spoken: the same, with both names in the request",
        instruction: TWO_NAMES,
        input: Input::Spoken,
        before: Before::Nothing,
    },
    Scenario {
        name: "export",
        about: "spoken: open a dialog, fill in a name and confirm",
        instruction: EXPORT,
        input: Input::Spoken,
        before: Before::Nothing,
    },
    Scenario {
        name: "draw",
        about: "typed: draw one curved stroke",
        instruction: DRAW,
        input: Input::Typed,
        before: Before::Nothing,
    },
    Scenario {
        name: "media",
        about: "typed, \"pause the music\"",
        instruction: PAUSE_MUSIC,
        input: Input::Typed,
        before: Before::Nothing,
    },
    Scenario {
        name: "volume",
        about: "typed, \"volume up\"",
        instruction: VOLUME_UP,
        input: Input::Typed,
        before: Before::Nothing,
    },
    Scenario {
        name: "window",
        about: "typed, \"maximize this window\"",
        instruction: MAXIMIZE,
        input: Input::Typed,
        before: Before::Nothing,
    },
    Scenario {
        name: "dictation",
        about: "one long utterance, real speech recognition",
        instruction: "",
        input: Input::Dictated,
        before: Before::Nothing,
    },
];

/// One request: what was marked, and when something else than Skyplane took its time.
pub struct Run {
    pub marks: Vec<Mark>,
    pub delays: Vec<(f64, f64)>,
    /// When the last input came.
    pub last_input_at: Option<f64>,
    /// Whether exactly the right input reached the desktop.
    pub is_right: bool,
    /// The times from the end of each "select all" to the first letter over it.
    pub typed_over_after: Vec<f64>,
}

impl Scenario {
    pub fn find(name: &str) -> Option<&'static Self> {
        SCENARIOS.iter().find(|scenario| scenario.name == name)
    }

    /// Whether what it needs is on this machine.
    pub fn is_possible(&self) -> bool {
        self.input != Input::Dictated || recognizer().is_some()
    }

    /// Runs it once with everything new. `model` is the program that stands in for Claude Code.
    pub async fn run(&self, model: PathBuf, config: EngineConfig) -> Run {
        trace::collect();
        let provider = Arc::new(CliProvider::new(Claude::new(Program(model), None)));
        provider.warm_up().await;
        sleep(MODEL_START + Duration::from_millis(100)).await;

        let scene = script::scene(self.instruction);
        let desk = Desk::new(scene.clone());
        let desktop = Arc::new(SharedDesktop::new(desk.clone(), PausedApps::default()));
        let memory = Arc::new(MemoryStore::in_memory().expect("a store in memory"));
        let engine = TurnEngine::new(provider.clone(), desktop.clone(), desktop.clone(), memory.clone(), config);
        let voice = Arc::new(match self.input {
            Input::Dictated => Recorded::dictation().await,
            Input::Typed | Input::Spoken => Recorded::saying(self.instruction),
        });
        let is_spoken = self.input != Input::Typed;
        let setup = Setup {
            engine: Arc::new(engine),
            memory,
            voice: voice.clone(),
            sharing: desktop,
            remembers_sharing: true,
            reviews_speech: false,
            page: None,
        };
        let (assistant, _signals) = Assistant::start(setup);
        let (orders, mut view) = (assistant.orders(), assistant.view());
        let order = |order: Order| drop(orders.send(order));
        order(if is_spoken { Order::ToggleVoice } else { Order::ShareScreen(None) });
        let ready = view.wait_for(|view| {
            view.sharing == SharingState::On && (!is_spoken || matches!(view.state, AssistantState::Listening { .. }))
        });
        timeout(LIMIT, ready).await.expect("the desktop is shared").expect("the assistant runs");
        // The last frame of the picture stream's start.
        sleep(Duration::from_millis(400)).await;

        match self.before {
            Before::Nothing => {}
            Before::Stopped => {
                order(Order::Submit("something else".into()));
                sleep(Duration::from_millis(700)).await;
                // Speaking or a new instruction does the same. This is the time one takes to say it.
                order(Order::StopSharing);
                order(Order::ShareScreen(None));
                sleep(Duration::from_millis(500)).await;
            }
            Before::LongTalk => {
                for _ in 0..CONVERSATION {
                    let asked = provider.decide(&question(WARM), &|_| {}, &CancellationToken::new()).await;
                    asked.expect("the scripted model answers");
                }
                sleep(PAUSE).await;
            }
        }
        trace::take();
        delays::drain();
        desk.did();

        if is_spoken {
            voice.speak().await;
        } else {
            order(Order::Submit(self.instruction.into()));
        }
        let mut marks = Vec::new();
        let ended = timeout(LIMIT, async {
            while !marks.iter().any(|mark: &Mark| mark.stage == Stage::TurnEnded) {
                sleep(Duration::from_millis(20)).await;
                marks.extend(trace::take());
            }
        });
        let ended = ended.await.is_ok();
        // The application may still be moving.
        sleep(Duration::from_millis(300)).await;
        let wants = script::wants(self.instruction);
        let did = desk.did();
        // The right keys are not enough: what was in the field before has to be gone.
        let is_there = |want: &Want| match want {
            Want::Text(into, text) => desk.text_in(into) == *text,
            _ => true,
        };
        let is_right = ended && progress(&scene, &wants, &did) == Some(wants.len()) && wants.iter().all(is_there);
        if !is_right {
            eprintln!("{}: instead of {wants:?} it did {did:?}", self.name);
        }
        let run = Run {
            marks,
            delays: delays::drain(),
            last_input_at: desk.last_input_at(),
            is_right,
            typed_over_after: desk.typed_over_after(),
        };
        assistant.close().await;
        provider.shutdown().await;
        run
    }
}

/// A question about no screen at all.
fn question(text: &str) -> TurnContext {
    TurnContext::new(text, ScreenFrame::default())
}
