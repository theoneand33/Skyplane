//! What Skydive sees while it decides: the screen as it goes on, and which of its pictures an answer rests on.

use super::video::{Unsent, Video};
use cg_core::models::ScreenFrame;
use cg_core::ports::LiveScreen;
use std::collections::VecDeque;
use std::time::Duration;
use tokio::time::Instant;

/// The pause between two looks. Reading the window comes on top.
const PAUSE: Duration = Duration::from_millis(200);
/// A picture has to get there and be thought about. An answer that comes sooner after it rests on one before. Skydive
/// does not say which one it used, so this is rather too long: then the action is only skipped and Skydive looks again,
/// while too short a time would let it act on a screen that it did not see.
const REACTION: Duration = Duration::from_secs(1);

/// The pictures that the next answer can rest on, the oldest first. There is always one.
pub struct View {
    shown: VecDeque<(ScreenFrame, Instant)>,
}

impl View {
    /// `frame` is on its way already.
    pub fn new(frame: ScreenFrame) -> Self {
        Self { shown: [(frame, Instant::now())].into() }
    }

    /// Shows a later look at the screen.
    pub async fn show(&mut self, frame: ScreenFrame, video: &Video) -> Result<(), Unsent> {
        if let Some((last, _)) = self.shown.back_mut().filter(|(last, _)| last.jpeg == frame.jpeg) {
            // The same picture is now known to be true for longer. If it hides that the window is another one, Skydive
            // cannot know, and the old frame lets the engine find out.
            if is_same_window(last, &frame) {
                *last = frame;
            }
            return Ok(());
        }
        video.show(frame.jpeg.clone()).await?;
        self.shown.push_back((frame, Instant::now()));
        self.forget();
        Ok(())
    }

    /// The screen that an answer which comes now rests on.
    pub fn seen(&mut self) -> ScreenFrame {
        self.forget();
        self.shown[0].0.clone()
    }

    /// Drops the pictures that a later one has replaced for long enough.
    fn forget(&mut self) {
        while self.shown.get(1).is_some_and(|(_, since)| since.elapsed() >= REACTION) {
            self.shown.pop_front();
        }
    }
}

fn is_same_window(a: &ScreenFrame, b: &ScreenFrame) -> bool {
    let details = |frame: &ScreenFrame| {
        [&frame.frontmost_app, &frame.frontmost_app_id, &frame.window_title, &frame.ax_summary].map(Clone::clone)
    };
    details(a) == details(b)
}

/// The next look at the screen. While it may not be seen there is none, and the last picture stays.
pub async fn look(live: Option<&LiveScreen>) -> ScreenFrame {
    let Some(LiveScreen(screen)) = live else { return std::future::pending().await };
    loop {
        tokio::time::sleep(PAUSE).await;
        if let Ok(frame) = screen.latest_frame().await
            && !frame.jpeg.is_empty()
        {
            return frame;
        }
    }
}
