//! Keyboard modifier and evdev raw keycode mapping helpers shared by
//! `input.rs` and unit tests.

use smithay_client_toolkit::seat::keyboard::Modifiers as SctkModifiers;
use zako_core::Modifiers;

pub use zako_desktop::evdev_keycode_to_physical_and_hid;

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
