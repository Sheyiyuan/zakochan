//! Protocol-independent keyboard, pointer, and scroll normalization types.
//!
//! Enum discriminants for [`Key`], [`Modifiers`], [`PointerKind`],
//! [`MouseButton`], and [`ScrollPhase`] mirror `mygo/internal/platform` so the
//! C ABI layer can pass them without remapping tables.

use std::time::Duration;

/// Default maximum time interval between two clicks to count as a double-click.
pub const DOUBLE_CLICK_MAX_MS: u64 = 300;

/// Default maximum logical Euclidean distance (DIPs) between two clicks to
/// count as a double-click.
pub const DOUBLE_CLICK_MAX_DIST: f64 = 6.0;

/// Logical key identifiers aligned 1:1 with `mygo/internal/platform.Key`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum Key {
    #[default]
    Unknown = 0,
    Enter = 1,
    Escape = 2,
    Backspace = 3,
    Tab = 4,
    Space = 5,
    Delete = 6,
    Insert = 7,
    Home = 8,
    End = 9,
    PageUp = 10,
    PageDown = 11,
    Left = 12,
    Right = 13,
    Up = 14,
    Down = 15,
    F1 = 16,
    F2 = 17,
    F3 = 18,
    F4 = 19,
    F5 = 20,
    F6 = 21,
    F7 = 22,
    F8 = 23,
    F9 = 24,
    F10 = 25,
    F11 = 26,
    F12 = 27,
    Minus = 28,
    Equal = 29,
    Comma = 30,
    Period = 31,
    Slash = 32,
    Semicolon = 33,
    Quote = 34,
    BracketLeft = 35,
    BracketRight = 36,
    Backslash = 37,
    Backquote = 38,
    ContextMenu = 39,
    Key0 = 40,
    Key1 = 41,
    Key2 = 42,
    Key3 = 43,
    Key4 = 44,
    Key5 = 45,
    Key6 = 46,
    Key7 = 47,
    Key8 = 48,
    Key9 = 49,
    KeyA = 50,
    KeyB = 51,
    KeyC = 52,
    KeyD = 53,
    KeyE = 54,
    KeyF = 55,
    KeyG = 56,
    KeyH = 57,
    KeyI = 58,
    KeyJ = 59,
    KeyK = 60,
    KeyL = 61,
    KeyM = 62,
    KeyN = 63,
    KeyO = 64,
    KeyP = 65,
    KeyQ = 66,
    KeyR = 67,
    KeyS = 68,
    KeyT = 69,
    KeyU = 70,
    KeyV = 71,
    KeyW = 72,
    KeyX = 73,
    KeyY = 74,
    KeyZ = 75,
    Back = 76,
    Forward = 77,
}

/// Modifier bitmask aligned with `mygo/internal/platform.Modifiers`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct Modifiers(pub u8);

impl Modifiers {
    pub const NONE: Self = Self(0);
    pub const SHIFT: Self = Self(1 << 0);
    pub const CTRL: Self = Self(1 << 1);
    pub const ALT: Self = Self(1 << 2);
    pub const SUPER: Self = Self(1 << 3);

    pub const fn from_bits(bits: u8) -> Self {
        Self(bits & 0x0f)
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn shift(self) -> bool {
        self.contains(Self::SHIFT)
    }

    pub const fn ctrl(self) -> bool {
        self.contains(Self::CTRL)
    }

    pub const fn alt(self) -> bool {
        self.contains(Self::ALT)
    }

    pub const fn super_key(self) -> bool {
        self.contains(Self::SUPER)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum PointerKind {
    #[default]
    Mouse = 0,
    Pen = 1,
    Touch = 2,
}

#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum MouseButton {
    #[default]
    Primary = 0,
    Secondary = 1,
    Middle = 2,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ScrollPhase {
    #[default]
    None = 0,
    Began = 1,
    Moved = 2,
    Ended = 3,
    Canceled = 4,
}

#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerEventKind {
    Move,
    Down { button: MouseButton, clicks: u32 },
    Up { button: MouseButton },
    Cancel,
    Leave,
    Scroll {
        dx: f64,
        dy: f64,
        precise: bool,
        momentum: bool,
        phase: ScrollPhase,
    },
    Zoom { scale: f64, rotation: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointerEvent {
    pub kind: PointerEventKind,
    pub pointer: PointerKind,
    pub x: f64,
    pub y: f64,
    pub mods: Modifiers,
    pub time_ms: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KeyEvent {
    pub pressed: bool,
    pub raw: bool,
    pub key: Key,
    pub physical_key: Key,
    /// USB HID Keyboard/Keypad Page (0x07) usage ID.
    pub code: u16,
    pub mods: Modifiers,
    pub repeat: bool,
    pub time_ms: f64,
    pub text: Option<String>,
}

/// Default logical scroll distance (DIPs) per discrete mouse wheel detent for
/// [`scroll_delta_dips`].
pub const DEFAULT_SCROLL_STEP_DIPS: f64 = 40.0;

/// Convert Wayland pointer scroll axis values into a signed detent step count
/// (`> 0.0` = scroll up / zoom in, `< 0.0` = scroll down / zoom out), matching
/// `scene`'s zoom/detent convention.
///
/// For `mygo`-style `PointerScroll` events (unclamped DIPs where `> 0.0`
/// scrolls down), use [`scroll_delta_dips`] instead.
///
/// Priority matches `wl_pointer` v8+:
/// 1. `value120` (120 = 1 wheel detent)
/// 2. `discrete` (legacy integer detents)
/// 3. `absolute` (surface-coordinate continuous scroll, deadzone `<= 0.01`,
///    scaled by `1/15` and clamped to `[-3.0, 3.0]`).
pub fn scroll_steps(value120: i32, discrete: i32, absolute: f64) -> Option<f32> {
    if value120 != 0 {
        Some(-(value120 as f32) / 120.0)
    } else if discrete != 0 {
        Some(-(discrete as f32))
    } else if absolute.is_finite() && absolute.abs() > 0.01 {
        Some((-(absolute as f32) / 15.0).clamp(-3.0, 3.0))
    } else {
        None
    }
}

/// Convert Wayland pointer scroll axis values into `(delta_dips, precise)`
/// aligned with `mygo/internal/platform.SurfaceEvent` (`PointerScroll`):
/// positive values scroll down/right (same sign as `wl_pointer::axis`),
/// continuous touchpad deltas are preserved unclamped with `precise = true`,
/// and discrete wheel detents scale by `step_dips` with `precise = false`.
pub fn scroll_delta_dips(
    value120: i32,
    discrete: i32,
    absolute: f64,
    step_dips: f64,
) -> Option<(f64, bool)> {
    let step = if step_dips.is_finite() && step_dips > 0.0 {
        step_dips
    } else {
        DEFAULT_SCROLL_STEP_DIPS
    };
    let result = if value120 != 0 {
        Some(((f64::from(value120) / 120.0) * step, false))
    } else if discrete != 0 {
        Some((f64::from(discrete) * step, false))
    } else if absolute.is_finite() && absolute != 0.0 {
        Some((absolute, true))
    } else {
        None
    };
    result.filter(|(d, _)| d.is_finite())
}

/// Return `true` when two clicks fall within the double-click time and
/// logical distance window.
pub fn is_within_double_click_window(
    elapsed: Duration,
    prev_pos: (f64, f64),
    pos: (f64, f64),
) -> bool {
    elapsed <= Duration::from_millis(DOUBLE_CLICK_MAX_MS)
        && (pos.0 - prev_pos.0).hypot(pos.1 - prev_pos.1) <= DOUBLE_CLICK_MAX_DIST
}

/// Return `true` when direct keyboard UTF-8 text should be inserted rather than
/// suppressed by command modifiers or control characters.
pub fn is_direct_text_allowed(mods: Modifiers, utf8: &str) -> bool {
    !mods.ctrl()
        && !mods.alt()
        && !mods.super_key()
        && !utf8.is_empty()
        && utf8.chars().all(|c| !c.is_control())
}

/// Map a raw XKB keysym to a protocol-independent [`Key`].
pub fn xkb_keysym_to_key(keysym: u32) -> Key {
    match keysym {
        0xff0d | 0xff8d => Key::Enter,
        0xff1b => Key::Escape,
        0xff08 => Key::Backspace,
        0xff09 | 0xfe20 => Key::Tab,
        0x0020 => Key::Space,
        0xffff | 0xff9f => Key::Delete,
        0xff63 | 0xff9e => Key::Insert,
        0xff50 | 0xff95 => Key::Home,
        0xff57 | 0xff9c => Key::End,
        0xff55 | 0xff9a => Key::PageUp,
        0xff56 | 0xff9b => Key::PageDown,
        0xff51 | 0xff96 => Key::Left,
        0xff53 | 0xff98 => Key::Right,
        0xff52 | 0xff97 => Key::Up,
        0xff54 | 0xff99 => Key::Down,
        0xffbe => Key::F1,
        0xffbf => Key::F2,
        0xffc0 => Key::F3,
        0xffc1 => Key::F4,
        0xffc2 => Key::F5,
        0xffc3 => Key::F6,
        0xffc4 => Key::F7,
        0xffc5 => Key::F8,
        0xffc6 => Key::F9,
        0xffc7 => Key::F10,
        0xffc8 => Key::F11,
        0xffc9 => Key::F12,
        0x002d | 0xffad => Key::Minus,
        0x003d => Key::Equal,
        0x002c => Key::Comma,
        0x002e | 0xffae => Key::Period,
        0x002f | 0xffaf => Key::Slash,
        0x003b => Key::Semicolon,
        0x0027 => Key::Quote,
        0x005b => Key::BracketLeft,
        0x005d => Key::BracketRight,
        0x005c => Key::Backslash,
        0x0060 => Key::Backquote,
        0xff67 => Key::ContextMenu,
        0x0030 | 0xffb0 => Key::Key0,
        0x0031 | 0xffb1 => Key::Key1,
        0x0032 | 0xffb2 => Key::Key2,
        0x0033 | 0xffb3 => Key::Key3,
        0x0034 | 0xffb4 => Key::Key4,
        0x0035 | 0xffb5 => Key::Key5,
        0x0036 | 0xffb6 => Key::Key6,
        0x0037 | 0xffb7 => Key::Key7,
        0x0038 | 0xffb8 => Key::Key8,
        0x0039 | 0xffb9 => Key::Key9,
        0x0041 | 0x0061 => Key::KeyA,
        0x0042 | 0x0062 => Key::KeyB,
        0x0043 | 0x0063 => Key::KeyC,
        0x0044 | 0x0064 => Key::KeyD,
        0x0045 | 0x0065 => Key::KeyE,
        0x0046 | 0x0066 => Key::KeyF,
        0x0047 | 0x0067 => Key::KeyG,
        0x0048 | 0x0068 => Key::KeyH,
        0x0049 | 0x0069 => Key::KeyI,
        0x004a | 0x006a => Key::KeyJ,
        0x004b | 0x006b => Key::KeyK,
        0x004c | 0x006c => Key::KeyL,
        0x004d | 0x006d => Key::KeyM,
        0x004e | 0x006e => Key::KeyN,
        0x004f | 0x006f => Key::KeyO,
        0x0050 | 0x0070 => Key::KeyP,
        0x0051 | 0x0071 => Key::KeyQ,
        0x0052 | 0x0072 => Key::KeyR,
        0x0053 | 0x0073 => Key::KeyS,
        0x0054 | 0x0074 => Key::KeyT,
        0x0055 | 0x0075 => Key::KeyU,
        0x0056 | 0x0076 => Key::KeyV,
        0x0057 | 0x0077 => Key::KeyW,
        0x0058 | 0x0078 => Key::KeyX,
        0x0059 | 0x0079 => Key::KeyY,
        0x005a | 0x007a => Key::KeyZ,
        0x1008_ff26 => Key::Back,
        0x1008_ff27 => Key::Forward,
        _ => Key::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_steps_handles_value120_discrete_and_continuous_axes() {
        assert_eq!(scroll_steps(-120, 5, 90.0), Some(1.0));
        assert_eq!(scroll_steps(240, -2, -30.0), Some(-2.0));
        assert_eq!(scroll_steps(-60, 0, 0.0), Some(0.5));

        assert_eq!(scroll_steps(0, -1, 45.0), Some(1.0));
        assert_eq!(scroll_steps(0, 3, -45.0), Some(-3.0));

        assert_eq!(scroll_steps(0, 0, -15.0), Some(1.0));
        assert_eq!(scroll_steps(0, 0, 30.0), Some(-2.0));
        assert_eq!(scroll_steps(0, 0, -120.0), Some(3.0));
        assert_eq!(scroll_steps(0, 0, 120.0), Some(-3.0));

        assert_eq!(scroll_steps(0, 0, 0.0), None);
        assert_eq!(scroll_steps(0, 0, 0.01), None);
        assert_eq!(scroll_steps(0, 0, -0.005), None);
        assert_eq!(scroll_steps(0, 0, f64::NAN), None);
    }

    #[test]
    fn double_click_window_checks_time_and_distance() {
        assert!(is_within_double_click_window(
            Duration::from_millis(300),
            (10.0, 20.0),
            (13.0, 24.0)
        ));
        assert!(!is_within_double_click_window(
            Duration::from_millis(301),
            (10.0, 20.0),
            (10.0, 20.0)
        ));
        assert!(!is_within_double_click_window(
            Duration::from_millis(100),
            (10.0, 20.0),
            (17.0, 20.0)
        ));
    }

    #[test]
    fn direct_text_and_xkb_keysym_mapping() {
        assert!(is_direct_text_allowed(Modifiers::NONE, "中"));
        assert!(is_direct_text_allowed(Modifiers::SHIFT, "A"));
        assert!(!is_direct_text_allowed(Modifiers::CTRL, "c"));
        assert!(!is_direct_text_allowed(Modifiers::ALT, "x"));
        assert!(!is_direct_text_allowed(Modifiers::NONE, "\n"));
        assert!(!is_direct_text_allowed(Modifiers::NONE, ""));

        assert_eq!(xkb_keysym_to_key(0xff0d), Key::Enter);
        assert_eq!(xkb_keysym_to_key(0xff8d), Key::Enter);
        assert_eq!(xkb_keysym_to_key(0xff95), Key::Home);
        assert_eq!(xkb_keysym_to_key(0xff9f), Key::Delete);
        assert_eq!(xkb_keysym_to_key(0xffb0), Key::Key0);
        assert_eq!(xkb_keysym_to_key(0xffae), Key::Period);
        assert_eq!(xkb_keysym_to_key(0xffaf), Key::Slash);
        assert_eq!(xkb_keysym_to_key(0x002b), Key::Unknown);
        assert_eq!(xkb_keysym_to_key(0x0061), Key::KeyA);
        assert_eq!(xkb_keysym_to_key(0x0041), Key::KeyA);
        assert_eq!(xkb_keysym_to_key(0xffc9), Key::F12);
        assert_eq!(xkb_keysym_to_key(0xdead_beef), Key::Unknown);

        assert_eq!(scroll_delta_dips(120, 0, 0.0, 40.0), Some((40.0, false)));
        assert_eq!(scroll_delta_dips(0, -1, 0.0, 40.0), Some((-40.0, false)));
        assert_eq!(scroll_delta_dips(0, 0, 125.5, 40.0), Some((125.5, true)));
        assert_eq!(scroll_delta_dips(0, 0, 0.0, 40.0), None);
        assert_eq!(scroll_delta_dips(240, 0, 0.0, f64::MAX), None);
    }
}
