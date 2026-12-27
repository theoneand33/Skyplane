//! The parts every page is made of. Everything is white on near-black.

use rune::tok::TextStyle;
use rune::{Color, El, Icon, ScrollSpec, Shadow, Spring, col, el, icon, row, text};
use rune_kit::{Kit, PaletteSeed};
use std::sync::LazyLock;

pub const SURFACE: Color = Color { r: 0.0056, g: 0.0056, b: 0.0056, a: 0.94 };
/// Menus and fields that open over a page.
pub const PANEL: Color = Color { r: 0.008, g: 0.008, b: 0.008, a: 1.0 };
pub const BLACK: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
/// Coral for the microphone, pale amber for the screen. Both can be on at once.
pub const MIC: Color = Color { r: 1.0, g: 0.31, b: 0.16, a: 1.0 };
pub const SCREEN: Color = Color { r: 1.0, g: 0.748, b: 0.522, a: 1.0 };
/// Redder than both, so that a problem does not look like something that is on.
pub const WARNING: Color = Color { r: 1.0, g: 0.16, b: 0.1, a: 1.0 };
/// Around what has the keyboard. The same as on the kit's own controls.
static FOCUS: LazyLock<Color> = LazyLock::new(|| kit().c.border_focus);

/// How far the focus ring reaches beyond a control.
pub const RING: f32 = 4.0;

pub const EASE_OUT: rune::Easing = rune::Easing::cubic(0.23, 1.0, 0.32, 1.0);
const PRESS_SCALE: f32 = 0.97;
pub const FRAME: std::time::Duration = std::time::Duration::from_nanos(16_666_667);
pub const RESIZE: Spring = Spring::new(0.32, 0.0);

pub fn entrance(seconds: f32) -> rune::Anim {
    rune::Anim::new(rune::Curve::tween(seconds, EASE_OUT))
}

/// White that covers what is under it to this share.
pub fn white(alpha: f32) -> Color {
    Color::WHITE.alpha(alpha)
}

pub fn kit() -> Kit {
    let mut kit = Kit::from_palette(PaletteSeed { bg: PANEL, fg: Color::WHITE, accent: Color::WHITE });
    // The kit's own white would not show on the white accent.
    kit.c.knob_on = PANEL;
    kit
}

pub fn style(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight)
}

/// Main text.
pub fn strong(content: impl Into<String>, size: f32) -> El {
    text(content.into()).font(style(size, 600.0)).color(Color::WHITE)
}

/// Explanations.
pub fn quiet(content: impl Into<String>, size: f32) -> El {
    text(content.into()).font(style(size, 400.0)).color(white(0.62))
}

pub fn card(radius: f32) -> El {
    el().radius(radius).fill(SURFACE).border(1.0, white(0.13)).box_shadow(Shadow {
        x: 0.0,
        y: 3.0,
        blur: 10.0,
        spread: 0.0,
        color: BLACK.alpha(0.3),
        inset: false,
    })
}

/// Lets the keyboard reach `element`, and shows when it is there.
pub fn reachable(element: El) -> El {
    element.focusable(true).focus_ring(RING / 2.0, RING / 2.0, *FOCUS)
}

fn pressable(element: El, label: &str) -> El {
    reachable(element).role("button").label(label.to_owned()).press_scale(PRESS_SCALE)
}

/// A round button. The caller adds what it does.
pub fn round(key: &str, symbol: &'static Icon, label: &str, tint: Option<Color>) -> El {
    let fill = tint.map_or(white(0.085), |tint| tint.alpha(0.2));
    disc(key, symbol, label, fill, fill.alpha(fill.a + 0.07), tint.unwrap_or(Color::WHITE))
}

/// The round button that goes on: black on white.
pub fn bright(key: &str, symbol: &'static Icon, label: &str) -> El {
    disc(key, symbol, label, Color::WHITE, white(0.88), BLACK)
}

fn disc(key: &str, symbol: &'static Icon, label: &str, fill: Color, hovered: Color, color: Color) -> El {
    pressable(el().key(key.to_owned()).size(30.0, 30.0).radius(15.0).fill(fill), label)
        .center()
        .hover_fill(hovered)
        .help(label.to_owned())
        .child(icon(symbol, 15.0).color(color))
}

/// The button that goes on: black on white.
pub fn primary(key: &str, label: &str) -> El {
    pressable(row().key(key.to_owned()), label)
        .h(30.0)
        .px(14.0)
        .radius(15.0)
        .center()
        .fill(Color::WHITE)
        .hover_fill(white(0.88))
        .child(text(label.to_owned()).font(style(12.0, 600.0)).color(BLACK))
}

pub fn secondary(key: &str, label: &str) -> El {
    pressable(row().key(key.to_owned()), label)
        .h(28.0)
        .px(13.0)
        .radius(14.0)
        .center()
        .fill(white(0.10))
        .hover_fill(white(0.17))
        .child(text(label.to_owned()).font(style(12.0, 500.0)).color(Color::WHITE))
}

/// Shows on `button` the keys that do the same.
pub fn with_keys(button: El, keys: String, color: Color) -> El {
    button.gap(7.0).shortcut_hint(keys.clone()).child(text(keys).font(style(11.0, 500.0)).color(color).a11y_hidden())
}

/// A button without a surface.
pub fn link(key: &str, label: &str) -> El {
    pressable(row().key(key.to_owned()), label)
        .h(28.0)
        .px(6.0)
        .center()
        .child(text(label.to_owned()).font(style(12.0, 500.0)).color(white(0.72)))
}

/// A button that does `act`, once it can be used.
pub fn enabled<S: 'static>(button: El, is_enabled: bool, act: impl Fn(&mut S) + 'static) -> El {
    if is_enabled { button.on_press(act) } else { button.opacity(0.45).disabled(true) }
}

/// How high `content` is in lines of `width`.
pub fn height(content: &str, font: TextStyle, width: f32) -> f32 {
    rune::text::measure(content, &[], font, Some(width)).1.ceil()
}

/// Text that is all there: as high as it needs to be, up to `most`, and from there on it scrolls.
pub struct Passage<'a> {
    pub key: &'static str,
    pub content: &'a str,
    pub font: TextStyle,
    pub color: Color,
    pub width: f32,
    pub most: f32,
}

impl Passage<'_> {
    fn whole(&self) -> f32 {
        height(self.content, self.font, self.width)
    }

    pub fn height(&self) -> f32 {
        self.whole().min(self.most)
    }

    pub fn view(&self) -> El {
        let content = text(self.content.to_owned()).w_full().font(self.font).color(self.color).wrap();
        let passage =
            col().key(self.key).w(self.width).h(self.height()).scroll(ScrollSpec { stick_bottom: false }).child(content);
        // The keyboard has to get there only if there is something to scroll.
        if self.whole() > self.most { reachable(passage).role("region").label(self.content.to_owned()) } else { passage }
    }
}

/// Fills what is left of a row.
pub fn space() -> El {
    el().grow(1.0)
}

pub fn line() -> El {
    el().w_full().h(1.0).fill(white(0.08))
}

/// A page's heading with one line under it.
pub fn heading(title: &str, subtitle: &str) -> El {
    col().gap(4.0).child(strong(title, 21.0).role("heading")).child(quiet(subtitle, 13.0).wrap())
}
