//! The settings.

use super::memory;
use super::parts::{problem, scroll, select};
use super::{Bar, PAGE_PADDING, agents, compact, handle, history, paused, shortcuts, voice};
use crate::look::{enabled, kit, link, primary, quiet, reachable, round, secondary, space, strong, style, white};
use crate::placement::Position;
use crate::setup::{SetupOrder, Update};
use crate::{icons, look};
use cg_core::assistant::{Microphone, Order, Page};
use rune::{El, col, el, row, text};
use rune_kit::{SegmentedControl, Switch};

const PAGES: [(Page, &str); 5] = [
    (Page::Agent, "Agent"),
    (Page::General, "General"),
    (Page::Access, "Access"),
    (Page::Memory, "Memory"),
    (Page::History, "History"),
];

pub(super) fn view(bar: &Bar, page: Page, area: (f32, f32), menus: &mut Vec<El>, is_still: bool) -> El {
    let content = match page {
        Page::General => general(bar, menus),
        Page::Access => access(bar, menus, is_still),
        Page::Memory => memory::view(bar, menus),
        Page::History => history::view(bar),
        _ => with_footer("agents", agents::list(bar, menus), agents::footer(bar)),
    };
    frame(bar, page, area).child(content)
}

fn frame(bar: &Bar, page: Page, area: (f32, f32)) -> El {
    let names = PAGES.map(|(_, name)| name);
    let stops = bar.is_active() || bar.is_sharing();
    // The buttons beside the tabs, and the gaps between everything.
    let others = if stops { 140.0 } else { 100.0 };
    let tab = ((bar.page_content() - others) / PAGES.len() as f32).min(80.0);
    let tabs = SegmentedControl::new(&names, PAGES.iter().position(|(shown, _)| *shown == page))
        .label("Settings")
        .as_tabs()
        .segment_size(tab, 28.0)
        .on_pick(|bar: &mut Bar, index, _| bar.order(Order::Open(PAGES[index].0)))
        .build(&kit());
    let header = handle(bar, row().key("grip"), area)
        .w_full()
        .h(30.0)
        .gap(10.0)
        .items_center()
        .child(round("back", &icons::CHEVRON_LEFT, "Back", None).on_press(|bar: &mut Bar| bar.order(Order::Open(Page::Composer))))
        .child(space())
        .child(tabs)
        .child(space())
        .children(stops.then(compact::stop))
        .child(round("collapse", &icons::CHEVRON_DOWN, "Collapse", None).on_press(|bar: &mut Bar| bar.order(Order::Close)));
    col().w_full().h_full().padding(PAGE_PADDING).gap(13.0).child(header)
}

fn with_footer(key: &str, content: El, footer: El) -> El {
    col().w_full().grow(1.0).min_h(0.0).gap(12.0).child(scroll(key, content)).child(look::line()).child(footer)
}

/// What the menu calls the screen that Skyplane picks.
const ANY_SCREEN: &str = "Automatic";

/// Lets the user choose the screen of the bar, if there is a choice.
fn screen(bar: &Bar, menus: &mut Vec<El>) -> Option<El> {
    if bar.screens.len() < 2 {
        return None;
    }
    let names: Vec<&str> = [ANY_SCREEN].into_iter().chain(bar.screens.iter().map(String::as_str)).collect();
    // One that is not connected now stays chosen for later, but the bar is elsewhere.
    let chosen = bar.setup.screen.as_deref().filter(|chosen| names.contains(chosen)).unwrap_or(ANY_SCREEN);
    let menu = select(bar, "screen".into(), "Screen of the bar", &names, Some(chosen), |bar, name| {
        bar.set_up(SetupOrder::UseScreen((name != ANY_SCREEN).then(|| name.to_owned())));
    });
    let menu = menu.width(150.0).build(&kit(), menus);
    Some(
        row()
            .key("screen-row")
            .w_full()
            .items_center()
            .child(strong("Screen", 13.0))
            .child(space())
            .child(el().key("screen-menu").child(menu)),
    )
}

/// A setting that is on or off, with one text that explains it.
fn toggle(label: &'static str, detail: impl Into<String>, is_on: bool, turn: fn(&mut Bar, bool)) -> El {
    let switch =
        Switch::new(is_on).label(label).hide_label().flat().on_toggle(move |bar: &mut Bar| turn(bar, !is_on)).build(&kit());
    row()
        .w_full()
        .gap(12.0)
        .items_center()
        .child(col().grow(1.0).min_w(0.0).gap(2.0).child(strong(label, 12.5)).child(quiet(detail, 12.0).wrap()))
        .child(switch)
}

fn general(bar: &Bar, menus: &mut Vec<El>) -> El {
    let places = [
        (Position::BottomLeft, "Bottom left", (4.0, 34.0)),
        (Position::BottomCenter, "Bottom center", (23.0, 34.0)),
        (Position::BottomRight, "Bottom right", (42.0, 34.0)),
        (Position::TopCenter, "Top center", (23.0, 5.0)),
    ];
    let tiles =
        places.map(|(position, name, spot)| {
            let is_chosen = bar.setup.position == position;
            let screen =
                el().size(66.0, 44.0).radius(8.0).fill(white(0.06)).border(1.0, white(if is_chosen { 0.7 } else { 0.16 })).child(
                    el().absolute(spot.0, spot.1).size(20.0, 5.0).radius(2.5).fill(white(if is_chosen { 1.0 } else { 0.5 })),
                );
            reachable(col())
                .key(name)
                .role("radio")
                .checked(is_chosen)
                .focus_selected(is_chosen)
                .label(name)
                .grow(1.0)
                .py(12.0)
                .gap(8.0)
                .radius(14.0)
                .items_center()
                .fill(white(if is_chosen { 0.10 } else { 0.0 }))
                .hover_fill(white(0.07))
                .child(screen)
                .child(text(name).font(style(12.0, 500.0)).color(white(if is_chosen { 1.0 } else { 0.65 })))
                .on_press(move |bar: &mut Bar| bar.move_to(position))
        });
    let places = row().w_full().gap(8.0).role("radiogroup").label("Position of the bar").focus_group().children(tiles);
    let content = col()
        .w_full()
        .gap(12.0)
        .child(strong("Position of the bar", 13.0))
        .child(places)
        .child(quiet("You can also drag the bar anywhere. It moves out of the way at the edges.", 12.0).wrap())
        .child(el().key("minimal-row").w_full().child(toggle(
            "Minimal mode",
            "Show only the mark until you point at it.",
            bar.setup.minimal,
            |bar, is_on| bar.set_up(SetupOrder::UseMinimal(is_on)),
        )))
        .children(screen(bar, menus))
        .child(el().key("updates-row").w_full().child(toggle(
            "Automatic updates",
            if bar.setup.installs_updates {
                "Download new versions, and install them the next time Skyplane starts."
            } else {
                "Look for new versions, and tell you when one is out."
            },
            bar.setup.automatic_updates,
            |bar, is_on| bar.set_up(SetupOrder::UseAutomaticUpdates(is_on)),
        )));
    with_footer("general", content, version(bar))
}

/// Which version this is, and what is known about a newer one.
fn version(bar: &Bar) -> El {
    let this = env!("CARGO_PKG_VERSION");
    let said = match &bar.setup.update {
        Update::Unknown => format!("Skyplane {this} for {}", cg_core::system::NAME),
        Update::Checking => "Checking for updates…".into(),
        Update::Latest => format!("Skyplane {this} is the latest version."),
        Update::Out(version) => format!("Skyplane {version} is out. Update it the way you installed it."),
        Update::Arriving { version, share } => format!("Downloading Skyplane {version}… {}", voice::percent(*share)),
        Update::Ready { version, note } => format!("Skyplane {version} is ready. {}", note.unwrap_or_default()),
        Update::Installing(version) => format!("Installing Skyplane {version}…"),
        Update::Failed(problem) => problem.clone(),
    };
    let button = match &bar.setup.update {
        Update::Checking | Update::Arriving { .. } | Update::Installing(_) => None,
        Update::Ready { .. } => {
            Some(primary("install-update", "Restart to update").on_press(|bar: &mut Bar| bar.set_up(SetupOrder::InstallUpdate)))
        }
        Update::Unknown | Update::Latest | Update::Out(_) | Update::Failed(_) => {
            Some(link("check-updates", "Check for updates").on_press(|bar: &mut Bar| bar.set_up(SetupOrder::CheckForUpdates)))
        }
    };
    // As high as with the button, so that nothing moves when it comes.
    let said = quiet(said.trim_end().to_owned(), 12.0).role("status").wrap().grow(1.0).min_w(0.0);
    row().key("version").w_full().min_h(30.0).gap(12.0).items_center().child(said).children(button)
}

fn access(bar: &Bar, menus: &mut Vec<El>, is_still: bool) -> El {
    let remembers = bar.assistant.remembers_sharing;
    let detail = format!(
        "Share the screen with {} whenever you talk or send an instruction, without asking in Skyplane.",
        bar.setup.model()
    );
    let context = toggle("Live screen context", detail, remembers, |bar, is_on| bar.order(Order::RememberSharing(is_on)));
    let review = toggle(
        "Edit before sending",
        "Put what you say into the text field, where you can fix a word before you send it.",
        bar.assistant.reviews_speech,
        |bar, is_on| bar.order(Order::ReviewSpeech(is_on)),
    );
    let sharing = if bar.is_sharing() {
        let end = secondary("end", "End session").on_press(|bar: &mut Bar| bar.order(Order::Stop));
        row()
            .gap(12.0)
            .child(primary("stop-sharing", "Stop sharing").on_press(|bar: &mut Bar| bar.order(Order::StopSharing)))
            .children(bar.is_active().then_some(end))
    } else {
        let is_ready = bar.setup.has_voice() && bar.assistant.microphone == Microphone::Off;
        let label = if remembers { "Share & listen" } else { "Share once & listen" };
        row().child(enabled(primary("listen", label), is_ready, |bar: &mut Bar| {
            bar.order(Order::ShareScreen(None));
            bar.order(Order::ToggleVoice);
        }))
    };
    let explanation =
        format!("While sharing, {} receives screenshots and visible context. {}", bar.setup.model(), crate::words::HOW_IT_ASKS);
    let explanation = bar.problem().map_or_else(|| quiet(explanation, 12.0).wrap(), problem);
    let content = col()
        .w_full()
        .gap(11.0)
        .child(voice::setting(bar, menus, is_still))
        .child(el().key("review-row").w_full().child(review))
        .child(look::line())
        .child(paused::list(bar))
        .child(look::line())
        .child(shortcuts::list(bar))
        .child(look::line())
        .child(context)
        .child(explanation)
        .child(sharing);
    scroll("access", content)
}
