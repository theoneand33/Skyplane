//! A user who does anything at any moment. Whatever they did, the assistant comes to rest and still works.

use crate::support::{User, start};
use crate::world::*;
use cg_core::assistant::{Cue, Microphone, Order, Page, SharingState, Signal, View};
use cg_core::key_chord::Modifier;
use cg_core::models::AssistantState as State;
use cg_core::ports::{ProviderError, SharingEvent, VoiceEvent};
use cg_core::vad::VadEvent;
use std::time::Duration;

/// Longer than every notice, request and action.
const LONG: Duration = Duration::from_secs(60);
const STEPS: usize = 40;

/// The same numbers for the same seed, so that a failure can be repeated.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % sides
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.roll(from.len())]
    }
}

const TEXTS: [&str; 22] = [
    "click",
    "ask",
    "wait",
    "fail",
    "say",
    "yes",
    "no",
    "stop",
    "cancel",
    "share screen",
    "stop sharing",
    "open keyboard",
    "...",
    "",
    "not sure",
    "open Firefox",
    "teach a routine",
    "save the routine as Daily",
    "cancel the routine",
    "daily",
    "open Firefox and",
    "continue",
];
const PAGES: [Page; 6] = [Page::Composer, Page::Agent, Page::General, Page::Access, Page::Memory, Page::History];

fn model() -> Model {
    Model::answering(|context| match context.user_instruction.as_str() {
        "ask" if context.step_index == 0 => Ok(done(vec![press("q", &[Modifier::MAIN_NAME])])),
        "wait" if context.step_index == 0 => Ok(check(vec![wait(700)])),
        "fail" => Err(ProviderError::Other("no route".into())),
        "say" => Ok(say("Here it is.", done(vec![]))),
        _ => Ok(done(vec![click(10.0, 20.0)])),
    })
    .delay(ms(120))
}

/// Does one thing, and tells what.
fn act(user: &User, dice: &mut Dice) -> String {
    let text = dice.pick(&TEXTS);
    let heard = |event: VadEvent| {
        if user.voice.is_listening() {
            user.voice.send(VoiceEvent::Speech(event));
        }
    };
    let coin = dice.roll(2) == 0;
    let order = |name: &str, order: Order| {
        user.order(order);
        name.to_owned()
    };
    match dice.roll(27) {
        0 => order("toggle voice", Order::ToggleVoice),
        1 | 2 => order(&format!("press talk, release follows: {coin}"), Order::PressTalk { release_follows: coin }),
        3 => order("tap", Order::ReleaseTalk { held: ms(100) }),
        4 | 5 => order("let go", Order::ReleaseTalk { held: ms(2_000) }),
        6 => order("stop", Order::Stop),
        7 | 8 => order(&format!("submit {text:?}"), Order::Submit(text.into())),
        9 | 10 => match user.view().confirmation {
            Some(asked) => order(&format!("answer {coin}"), Order::Answer { id: asked.request.id, approved: coin }),
            None => order("answer nothing", Order::Answer { id: "gone".into(), approved: coin }),
        },
        11 => order(&format!("share {coin} {text:?}"), Order::ShareScreen(coin.then(|| text.into()))),
        12 => order("stop sharing", Order::StopSharing),
        13 => order(&format!("remember {coin}"), Order::RememberSharing(coin)),
        14 => order("dismiss", Order::DismissNotice),
        15 => {
            let page = dice.pick(&PAGES);
            order(&format!("open {page:?}"), Order::Open(page))
        }
        16 => order("close", Order::Close),
        17 => order("close from keyboard", Order::CloseFromKeyboard),
        18 => order(
            &format!("provider {coin}"),
            Order::UseProvider(coin.then(|| std::sync::Arc::new(model()) as std::sync::Arc<dyn cg_core::ports::ModelProvider>)),
        ),
        19 => {
            heard(VadEvent::SpeechStarted);
            "starts speaking".into()
        }
        20 => {
            heard(VadEvent::Preview(user.voice.sound(text)));
            format!("preview {text:?}")
        }
        21 => {
            heard(VadEvent::EndpointCandidate(user.voice.sound(text)));
            if coin {
                heard(VadEvent::EndpointCandidateRevoked);
            }
            format!("pause, goes on: {coin} {text:?}")
        }
        22 | 23 => {
            heard(VadEvent::SpeechStarted);
            heard(VadEvent::UtteranceCompleted { samples: user.voice.sound(text), voice_end_ms: cg_core::clock::monotonic_ms() });
            format!("says {text:?}")
        }
        25 => order("continue", Order::Continue),
        24 => {
            if coin {
                user.desktop.refuse_once("Not allowed.");
                "the desktop will refuse".into()
            } else {
                user.desktop.happens(SharingEvent::UserTookOver);
                "takes over".into()
            }
        }
        _ => {
            if coin && user.voice.is_listening() {
                user.voice.send(VoiceEvent::Lost);
                "the microphone is gone".into()
            } else if user.view().sharing == SharingState::On {
                user.desktop.happens(SharingEvent::Ended);
                "the desktop ends sharing".into()
            } else {
                "nothing".into()
            }
        }
    }
}

/// What is wrong with a view of someone who has done nothing for a while.
fn unrest(view: &View, user: &User) -> Option<String> {
    let is_on = view.microphone == Microphone::On;
    let problem = match &view.state {
        _ if view.microphone == Microphone::Starting => "the microphone never started",
        _ if view.sharing == SharingState::Asking => "sharing never began",
        _ if is_on != user.voice.is_listening() => "the microphone is not what is shown",
        _ if (view.sharing == SharingState::On) != user.desktop.is_shared() => "sharing is not what is shown",
        State::AwaitingConfirmation(asked) if view.confirmation.as_ref().is_none_or(|shown| shown.request != *asked) => {
            "it waits for an answer to a question that is not shown"
        }
        State::AwaitingConfirmation(_) => return None,
        _ if view.confirmation.is_some() => "it shows a question that nobody waits for",
        State::Idle if is_on => "it does not say that it listens",
        State::Listening { .. } if !is_on => "it says that it listens",
        State::Idle | State::Listening { .. } => match (&view.notice, &view.request) {
            (Some(_), None) => "a notice stays",
            (_, Some(_)) if view.page.is_none() => "a request that nobody can see stays",
            _ => return None,
        },
        _ => "it is still busy",
    };
    Some(problem.into())
}

async fn play(seed: u64) {
    let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut user = start(world(model()).with_apps().with_api_key(), dice.roll(2) == 0);
    let mut done = Vec::new();
    for _ in 0..STEPS {
        let what = act(&user, &mut dice);
        done.push(what);
        let pause = dice.pick(&[0, 0, 0, 1, 5, 130, 500, 6_000]);
        if pause > 0 {
            tokio::time::sleep(ms(pause)).await;
            done.push(format!("  {pause} ms"));
        } else if dice.roll(2) == 0 {
            tokio::task::yield_now().await;
        }
    }
    // Nobody holds a key for ever.
    user.order(Order::ReleaseTalk { held: LONG });
    tokio::time::sleep(LONG).await;
    let view = user.view();
    if let Some(problem) = unrest(&view, &user) {
        panic!("seed {seed}: {problem}\n{view:#?}\n{}", done.join("\n"));
    }

    user.order(Order::Stop);
    tokio::time::sleep(LONG).await;
    let view = user.view();
    let is_off = (view.state.clone(), view.microphone, view.sharing) == (State::Idle, Microphone::Off, SharingState::Off);
    let is_clear = view.confirmation.is_none() && view.notice.is_none() && view.request.is_none() && !view.offers_to_continue;
    assert!(is_off && is_clear, "seed {seed}: not stopped\n{view:#?}\n{}", done.join("\n"));
    assert!(!user.voice.is_listening(), "seed {seed}: the microphone is still on\n{}", done.join("\n"));

    user.order(Order::UseProvider(Some(user.world.model.clone())));
    user.order(Order::RememberSharing(true));
    user.signals();
    let before = user.signals().iter().filter(|signal| **signal == Signal::Cue(Cue::Done)).count();
    for _ in 0..2 {
        // The desktop may still have a refusal left from before.
        user.order(Order::Submit("click".into()));
        tokio::time::sleep(LONG).await;
    }
    for _ in 0..STEPS {
        if user.signals().iter().filter(|signal| **signal == Signal::Cue(Cue::Done)).count() > before {
            return;
        }
        user.order(Order::Submit("click".into()));
        tokio::time::sleep(LONG).await;
    }
    panic!("seed {seed}: it does not work any more\n{:#?}\n{}", user.view(), done.join("\n"));
}

#[tokio::test(start_paused = true)]
async fn whatever_the_user_does_it_comes_to_rest() {
    let first: u64 = std::env::var("STRESS_FROM").ok().and_then(|from| from.parse().ok()).unwrap_or(0);
    let count: u64 = std::env::var("STRESS").ok().and_then(|count| count.parse().ok()).unwrap_or(150);
    for seed in first..first + count {
        play(seed).await;
    }
}
