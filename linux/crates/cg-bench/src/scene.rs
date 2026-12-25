//! What the made-up window shows, how it answers input, and what input is the right one.

use crate::delays::REACTION;
use cg_core::models::{Point2D, Rect2D};
use std::time::Duration;

pub const WINDOW: Rect2D = Rect2D { x: 96.0, y: 54.0, width: 1728.0, height: 918.0 };

/// A part of the window. It is known by its name, also where the window does not show it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part {
    pub role: &'static str,
    pub name: &'static str,
    pub value: &'static str,
    pub place: Rect2D,
    /// The dialog or menu that it belongs to.
    pub within: Option<&'static str>,
    pub is_shown: bool,
}

impl Part {
    /// Whether it takes the keys when it is clicked.
    pub fn takes_text(&self) -> bool {
        matches!(self.role, "entry" | "text" | "password text")
    }

    /// Switches it over, if it is something that can be on.
    pub fn toggle(&mut self) {
        self.value = match self.value {
            "off" => "on",
            "on" => "off",
            other => other,
        };
    }
}

/// What a click or a key does, besides that a field which is clicked gets the keys.
#[derive(Debug, Clone, Copy)]
pub struct Effect {
    pub on: Cause,
    pub shows: &'static [&'static str],
    pub hides: &'static [&'static str],
    pub focuses: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cause {
    Click(&'static str),
    Key(&'static str),
}

#[derive(Debug, Clone)]
pub struct Scene {
    pub app_id: &'static str,
    pub app: &'static str,
    pub title: &'static str,
    pub parts: Vec<Part>,
    pub focused: Option<&'static str>,
    pub effects: Vec<Effect>,
    /// From an input to the first change on the screen.
    pub reaction: Duration,
}

pub fn part(role: &'static str, name: &'static str, x: f64, y: f64, width: f64, height: f64) -> Part {
    Part { role, name, value: "", place: Rect2D::new(x, y, width, height), within: None, is_shown: true }
}

/// A part of a dialog or menu that is still closed.
fn hidden(within: Option<&'static str>, part: Part) -> Part {
    Part { within, is_shown: false, ..part }
}

const TOOLS: [&str; 6] = ["Save", "Bold", "Italic", "Underline", "Undo change", "Print"];
/// The tools that stay on. Like a real application, the window tells whether they are.
const TOGGLES: [&str; 3] = ["Bold", "Italic", "Underline"];
const CHAPTERS: [&str; 18] = [
    "Chapter 1",
    "Chapter 2",
    "Chapter 3",
    "Chapter 4",
    "Chapter 5",
    "Chapter 6",
    "Chapter 7",
    "Chapter 8",
    "Chapter 9",
    "Chapter 10",
    "Chapter 11",
    "Chapter 12",
    "Chapter 13",
    "Chapter 14",
    "Chapter 15",
    "Chapter 16",
    "Chapter 17",
    "Chapter 18",
];

impl Scene {
    /// A text editor with a tool bar, a list of chapters and a document.
    pub fn editor() -> Self {
        let tool = |(index, name)| {
            let (role, value) = if TOGGLES.contains(&name) { ("toggle button", "off") } else { ("push button", "") };
            Part { value, ..part(role, name, 120.0 + index as f64 * 110.0, 62.0, 96.0, 40.0) }
        };
        let chapter = |(index, name)| part("list item", name, 100.0, 174.0 + index as f64 * 44.0, 330.0, 40.0);
        let mut parts: Vec<Part> = TOOLS.into_iter().enumerate().map(tool).collect();
        parts.extend(CHAPTERS.into_iter().enumerate().map(chapter));
        parts.push(part("text", "Document", 460.0, 190.0, 1340.0, 760.0));
        Self {
            app_id: "org.kde.kwrite",
            app: "KWrite",
            title: "Draft",
            parts,
            focused: None,
            effects: Vec::new(),
            reaction: REACTION,
        }
    }

    /// The editor with fields: one to search, two of a form, and the document, which has the keys.
    pub fn fields() -> Self {
        let mut scene = Self::editor();
        scene.parts.extend([
            part("entry", "Search", 1400.0, 62.0, 380.0, 40.0),
            part("entry", "Author", 560.0, 130.0, 420.0, 40.0),
            part("entry", "City", 1120.0, 130.0, 420.0, 40.0),
        ]);
        scene.focused = Some("Document");
        scene
    }

    /// The editor, whose window with files takes a second to open.
    pub fn slow() -> Self {
        let mut scene = Self::editor();
        scene.parts.extend([
            part("push button", "Import", 800.0, 62.0, 96.0, 40.0),
            hidden(None, part("dialog", "Import a file", 640.0, 300.0, 640.0, 420.0)),
            hidden(Some("Import a file"), part("push button", "Browse files", 700.0, 420.0, 200.0, 44.0)),
            hidden(Some("Import a file"), part("push button", "Cancel", 980.0, 640.0, 120.0, 44.0)),
            hidden(None, part("dialog", "Choose a file", 600.0, 260.0, 720.0, 500.0)),
        ]);
        let import = &["Import a file", "Browse files", "Cancel"];
        scene.effects = vec![
            Effect { on: Cause::Click("Import"), shows: import, hides: &[], focuses: None },
            Effect { on: Cause::Click("Browse files"), shows: &["Choose a file"], hides: import, focuses: None },
        ];
        scene.reaction = Duration::from_millis(1_000);
        scene
    }

    /// The editor with a dialog that asks for a name, and a menu.
    pub fn export() -> Self {
        let mut scene = Self::fields();
        scene.parts.extend([
            part("push button", "Export", 800.0, 62.0, 96.0, 40.0),
            part("menu", "Format", 920.0, 62.0, 96.0, 40.0),
            hidden(None, part("dialog", "Export the document", 640.0, 300.0, 640.0, 420.0)),
            hidden(Some("Export the document"), part("entry", "File name", 700.0, 420.0, 520.0, 44.0)),
            hidden(Some("Export the document"), part("push button", "Export now", 980.0, 640.0, 160.0, 44.0)),
            hidden(None, part("popup menu", "Format options", 920.0, 104.0, 260.0, 160.0)),
            hidden(Some("Format options"), part("menu item", "Two columns", 924.0, 108.0, 252.0, 40.0)),
            hidden(Some("Format options"), part("menu item", "Wide margins", 924.0, 150.0, 252.0, 40.0)),
        ]);
        let (dialog, menu) =
            (&["Export the document", "File name", "Export now"], &["Format options", "Two columns", "Wide margins"]);
        scene.effects = vec![
            Effect { on: Cause::Click("Export"), shows: dialog, hides: &[], focuses: Some("File name") },
            Effect { on: Cause::Click("Export now"), shows: &[], hides: dialog, focuses: Some("Document") },
            Effect { on: Cause::Click("Format"), shows: menu, hides: &[], focuses: None },
            Effect { on: Cause::Click("Two columns"), shows: &[], hides: menu, focuses: None },
        ];
        scene
    }

    pub fn files() -> Self {
        let file = |(index, name)| part("list item", name, 460.0, 130.0 + index as f64 * 60.0, 1200.0, 52.0);
        let mut parts: Vec<Part> = ["budget.ods", "old-notes.txt", "photo.jpg"].into_iter().enumerate().map(file).collect();
        parts.push(part("push button", "Move to Trash", 120.0, 62.0, 160.0, 40.0));
        parts.push(Part { value: "/home/user/Documents", ..part("entry", "Location", 460.0, 62.0, 900.0, 40.0) });
        Self {
            app_id: "org.kde.dolphin",
            app: "Dolphin",
            title: "Documents",
            parts,
            focused: None,
            effects: vec![Effect { on: Cause::Key("ctrl+l"), shows: &[], hides: &[], focuses: Some("Location") }],
            reaction: REACTION,
        }
    }

    pub fn chat() -> Self {
        Self {
            app_id: "com.slack.Slack",
            app: "Slack",
            title: "Anna (DM)",
            parts: vec![
                part("list item", "Anna", 110.0, 130.0, 300.0, 44.0),
                part("list item", "Ben", 110.0, 180.0, 300.0, 44.0),
                part("label", "Anna: When will you be there?", 470.0, 500.0, 800.0, 44.0),
                part("entry", "Message to Anna", 470.0, 880.0, 1200.0, 60.0),
                part("push button", "Send now", 1700.0, 880.0, 100.0, 60.0),
            ],
            focused: Some("Message to Anna"),
            effects: Vec::new(),
            reaction: REACTION,
        }
    }

    pub fn mail() -> Self {
        Self {
            app_id: "org.mozilla.Thunderbird",
            app: "Thunderbird",
            title: "Write: Re: Lunch",
            parts: vec![
                part("push button", "Send", 120.0, 62.0, 100.0, 40.0),
                Part { value: "ben@example.org", ..part("entry", "To", 200.0, 120.0, 1200.0, 40.0) },
                Part { value: "Re: Lunch", ..part("entry", "Subject", 200.0, 170.0, 1200.0, 40.0) },
                part("text", "Message body", 110.0, 230.0, 1690.0, 720.0),
            ],
            focused: Some("Message body"),
            effects: Vec::new(),
            reaction: REACTION,
        }
    }

    /// The editor, which shows for as long as it prints how far it is.
    pub fn printing() -> Self {
        let mut scene = Self::editor();
        let progress = part("progress bar", "Printing page 3 of 40", 800.0, 480.0, 560.0, 60.0);
        scene.parts.push(hidden(None, Part { value: "7 %", ..progress }));
        scene.effects = vec![Effect { on: Cause::Click("Print"), shows: &["Printing page 3 of 40"], hides: &[], focuses: None }];
        scene
    }

    pub fn terminal() -> Self {
        Self {
            app_id: "org.kde.konsole",
            app: "Konsole",
            title: "~ : bash",
            parts: vec![part("terminal", "bash", 110.0, 70.0, 1690.0, 880.0)],
            focused: None,
            effects: Vec::new(),
            reaction: REACTION,
        }
    }

    /// A web page with a drawing application, whose pencil is chosen.
    pub fn canvas() -> Self {
        Self {
            app_id: "org.mozilla.firefox",
            app: "Firefox",
            title: "tldraw",
            parts: vec![
                part("document web", "tldraw canvas", 110.0, 70.0, 1690.0, 780.0),
                part("push button", "Select - V", 860.0, 880.0, 60.0, 60.0),
                Part { value: "on", ..part("toggle button", "Draw - D", 940.0, 880.0, 60.0, 60.0) },
            ],
            focused: None,
            effects: Vec::new(),
            reaction: REACTION,
        }
    }

    /// A game that is too quick for a click in each answer.
    pub fn game() -> Self {
        Self {
            app_id: "org.mozilla.firefox",
            app: "Firefox",
            title: "Aim Trainer",
            parts: vec![
                part("label", "Hit the red targets. Each shows for 400 ms", 660.0, 80.0, 600.0, 44.0),
                part("document web", "Playing field", 110.0, 140.0, 1690.0, 810.0),
            ],
            focused: None,
            effects: Vec::new(),
            reaction: REACTION,
        }
    }

    /// Something that plays, with all that can be asked of it on the screen.
    pub fn player() -> Self {
        Self {
            app_id: "org.kde.elisa",
            app: "Elisa",
            title: "Weightless - Elisa",
            parts: vec![
                part("push button", "Maximize", 1700.0, 60.0, 40.0, 40.0),
                part("push button", "Pause", 900.0, 880.0, 60.0, 60.0),
                part("push button", "Volume up", 1600.0, 880.0, 60.0, 60.0),
            ],
            focused: None,
            effects: Vec::new(),
            reaction: REACTION,
        }
    }

    pub fn sign_in() -> Self {
        Self {
            app_id: "org.mozilla.firefox",
            app: "Firefox",
            title: "Sign in - Example Shop",
            parts: vec![
                part("heading", "Sign in to Example Shop", 760.0, 260.0, 420.0, 60.0),
                part("entry", "User name", 760.0, 360.0, 400.0, 44.0),
                part("password text", "Password", 760.0, 440.0, 400.0, 44.0),
                part("push button", "Sign in", 760.0, 520.0, 400.0, 48.0),
            ],
            focused: None,
            effects: Vec::new(),
            reaction: REACTION,
        }
    }

    pub fn part(&self, name: &str) -> &Part {
        self.parts.iter().find(|part| part.name == name).unwrap_or_else(|| panic!("the window has no {name}"))
    }
}

/// What Skyplane did to the desktop.
#[derive(Debug, Clone, PartialEq)]
pub enum Did {
    Click(Point2D),
    /// Asked the desktop itself for what a button of this name does.
    Control(&'static str),
    /// Down is positive.
    Scroll(f64),
    /// Keys that write, and the part that got them.
    Text(Option<&'static str>, String),
    Key(String),
    Open(String),
}

/// What it should do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Want {
    /// A click on it, or the same without it.
    Click(&'static str),
    /// One scroll or more in a row.
    ScrollDown,
    Text(&'static str, &'static str),
    Key(&'static str),
    Open(&'static str),
}

/// How many of the wanted inputs there were, in this order, or `None` if there was any other.
pub fn progress(scene: &Scene, wants: &[Want], did: &[Did]) -> Option<usize> {
    let mut did = did.iter().peekable();
    for (count, want) in wants.iter().enumerate() {
        let Some(first) = did.next() else { return Some(count) };
        let fits = match (want, first) {
            (Want::Click(name), Did::Click(at)) => scene.part(name).place.contains(*at),
            (Want::Click(name), Did::Control(button)) => name == button,
            (Want::Text(into, wanted), Did::Text(got, text)) => Some(*into) == *got && text == wanted,
            (Want::Key(wanted), Did::Key(key)) => key == wanted,
            (Want::Open(wanted), Did::Open(opened)) => opened == wanted,
            (Want::ScrollDown, Did::Scroll(y)) if *y > 0.0 => {
                while did.next_if(|did| matches!(did, Did::Scroll(y) if *y > 0.0)).is_some() {}
                true
            }
            _ => false,
        };
        if !fits {
            return None;
        }
    }
    did.next().is_none().then_some(wants.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_wanted_input_in_the_wanted_order_counts() {
        let scene = Scene::fields();
        let wants = [Want::Click("Search"), Want::Text("Search", "hi"), Want::Key("return")];
        let click = |name: &str| Did::Click(scene.part(name).place.center());
        let text = |into, text: &str| Did::Text(Some(into), text.into());
        let enter = || Did::Key("return".into());
        let of = |did: &[Did]| progress(&scene, &wants, did);
        assert_eq!(of(&[]), Some(0));
        assert_eq!(of(&[click("Search")]), Some(1));
        assert_eq!(of(&[click("Search"), text("Search", "hi"), enter()]), Some(3));
        for wrong in [
            vec![click("Bold")],
            vec![text("Search", "hi")],
            vec![click("Search"), text("Document", "hi")],
            vec![click("Search"), text("Search", "h")],
            vec![click("Search"), text("Search", "hi"), enter(), enter()],
        ] {
            assert_eq!(of(&wrong), None, "{wrong:?}");
        }
    }
}
