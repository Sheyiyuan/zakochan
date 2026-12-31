//! Keyboard modifier and evdev raw keycode mapping helpers shared by
//! `input.rs` and unit tests.

use smithay_client_toolkit::seat::keyboard::Modifiers as SctkModifiers;
use zako_core::{Modifiers, input::Key};

/// Convert SCTK modifier flags into `zako_core::Modifiers`.
pub fn sctk_modifiers_to_zako(m: SctkModifiers) -> Modifiers {
    let mut bits = 0u8;
    if m.shift {
        bits |= Modifiers::SHIFT.bits();
    }
    if m.ctrl {
        bits |= Modifiers::CTRL.bits();
    }
    if m.alt {
        bits |= Modifiers::ALT.bits();
    }
    if m.logo {
        bits |= Modifiers::SUPER.bits();
    }
    Modifiers::from_bits(bits)
}

/// Map a Linux evdev raw keycode (from `wl_keyboard`, already minus XKB's +8 offset
/// in SCTK `KeyEvent::raw_code`) to `(physical_key, usb_hid_usage_id)`.
pub fn evdev_keycode_to_physical_and_hid(raw_code: u32) -> (Key, u16) {
    match raw_code {
        1 => (Key::Escape, 0x29),
        2 => (Key::Key1, 0x1E),
        3 => (Key::Key2, 0x1F),
        4 => (Key::Key3, 0x20),
        5 => (Key::Key4, 0x21),
        6 => (Key::Key5, 0x22),
        7 => (Key::Key6, 0x23),
        8 => (Key::Key7, 0x24),
        9 => (Key::Key8, 0x25),
        10 => (Key::Key9, 0x26),
        11 => (Key::Key0, 0x27),
        12 => (Key::Minus, 0x2D),
        13 => (Key::Equal, 0x2E),
        14 => (Key::Backspace, 0x2A),
        15 => (Key::Tab, 0x2B),
        16 => (Key::KeyQ, 0x14),
        17 => (Key::KeyW, 0x1A),
        18 => (Key::KeyE, 0x08),
        19 => (Key::KeyR, 0x15),
        20 => (Key::KeyT, 0x17),
        21 => (Key::KeyY, 0x1C),
        22 => (Key::KeyU, 0x18),
        23 => (Key::KeyI, 0x0C),
        24 => (Key::KeyO, 0x12),
        25 => (Key::KeyP, 0x13),
        26 => (Key::BracketLeft, 0x2F),
        27 => (Key::BracketRight, 0x30),
        28 => (Key::Enter, 0x28),
        30 => (Key::KeyA, 0x04),
        31 => (Key::KeyS, 0x16),
        32 => (Key::KeyD, 0x07),
        33 => (Key::KeyF, 0x09),
        34 => (Key::KeyG, 0x0A),
        35 => (Key::KeyH, 0x0B),
        36 => (Key::KeyJ, 0x0D),
        37 => (Key::KeyK, 0x0E),
        38 => (Key::KeyL, 0x0F),
        39 => (Key::Semicolon, 0x33),
        40 => (Key::Quote, 0x34),
        41 => (Key::Backquote, 0x35),
        43 => (Key::Backslash, 0x31),
        44 => (Key::KeyZ, 0x1D),
        45 => (Key::KeyX, 0x1B),
        46 => (Key::KeyC, 0x06),
        47 => (Key::KeyV, 0x19),
        48 => (Key::KeyB, 0x05),
        49 => (Key::KeyN, 0x11),
        50 => (Key::KeyM, 0x10),
        51 => (Key::Comma, 0x36),
        52 => (Key::Period, 0x37),
        53 => (Key::Slash, 0x38),
        57 => (Key::Space, 0x2C),
        59 => (Key::F1, 0x3A),
        60 => (Key::F2, 0x3B),
        61 => (Key::F3, 0x3C),
        62 => (Key::F4, 0x3D),
        63 => (Key::F5, 0x3E),
        64 => (Key::F6, 0x3F),
        65 => (Key::F7, 0x40),
        66 => (Key::F8, 0x41),
        67 => (Key::F9, 0x42),
        68 => (Key::F10, 0x43),
        87 => (Key::F11, 0x44),
        88 => (Key::F12, 0x45),
        96 => (Key::Enter, 0x58),
        102 => (Key::Home, 0x4A),
        103 => (Key::Up, 0x52),
        104 => (Key::PageUp, 0x4B),
        105 => (Key::Left, 0x50),
        106 => (Key::Right, 0x4F),
        107 => (Key::End, 0x4D),
        108 => (Key::Down, 0x51),
        109 => (Key::PageDown, 0x4E),
        110 => (Key::Insert, 0x49),
        111 => (Key::Delete, 0x4C),
        127 => (Key::ContextMenu, 0x65),
        158 => (Key::Back, 0x00),
        159 => (Key::Forward, 0x00),
        _ => (Key::Unknown, 0),
    }
}
