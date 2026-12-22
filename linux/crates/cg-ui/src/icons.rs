//! Lucide icons (ISC licence).

use lucide_static_svg::Icon as Lucide;
use rune::Icon;

macro_rules! icons {
    ($($name:ident = $icon:ident),* $(,)?) => {
        $(pub static $name: Icon = Icon { name: Lucide::$icon.name(), view: 24.0, body: Lucide::$icon.svg_str() };)*
    };
}

icons! {
    ARROW_UP = ArrowUp,
    BRAIN = Brain,
    CENTER = AlignCenterVertical,
    CHECK = Check,
    CHEVRON_DOWN = ChevronDown,
    CHEVRON_LEFT = ChevronLeft,
    CLOCK = Clock,
    KEYBOARD = Keyboard,
    MIC = Mic,
    MIC_OFF = MicOff,
    POINTER = MousePointer2,
    REFRESH = RotateCw,
    SCREEN = Monitor,
    SETTINGS = Settings,
    SLIDERS = SlidersHorizontal,
    TRASH = Trash,
    CLOSE = X,
    HIDE = EyeOff,
}

/// Lucide has no filled variant.
pub static STOP: Icon =
    Icon { name: "stop", view: 24.0, body: r#"<rect x="6" y="6" width="12" height="12" rx="2.5" fill="currentColor"/>"# };
