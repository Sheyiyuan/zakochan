//! Pure-Rust X11 keyboard mapping (`GetKeyboardMapping` + `xkeysym`) and
//! pointer/scroll/double-click normalization.

use std::time::Instant;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, KeyButMask};
use xkeysym::Keysym;
use zako_core::input::{
    DEFAULT_SCROLL_STEP_DIPS, Key, Modifiers, MouseButton, is_direct_text_allowed,
    is_within_double_click_window, xkb_keysym_to_key,
};
use zako_desktop::evdev_keycode_to_physical_and_hid;

/// Cached X11 core keyboard & modifier mapping.
pub struct X11Keymap {
    min_keycode: u8,
    keysyms_per_keycode: u8,
    keysyms: Vec<u32>,
    alt_mask: u16,
    super_mask: u16,
    num_lock_mask: u16,
    mode_switch_mask: u16,
}

impl X11Keymap {
    pub fn load<C: Connection>(conn: &C) -> Self {
        let mut map = Self {
            min_keycode: conn.setup().min_keycode,
            keysyms_per_keycode: 1,
            keysyms: Vec::new(),
            alt_mask: u16::from(KeyButMask::MOD1),
            super_mask: u16::from(KeyButMask::MOD4),
            num_lock_mask: u16::from(KeyButMask::MOD2),
            mode_switch_mask: 0,
        };
        map.refresh(conn);
        map
    }

    pub fn refresh<C: Connection>(&mut self, conn: &C) {
        let min_kc = conn.setup().min_keycode;
        let max_kc = conn.setup().max_keycode;
        let count = max_kc.saturating_sub(min_kc).saturating_add(1);
        if let Ok(cookie) = conn.get_keyboard_mapping(min_kc, count)
            && let Ok(reply) = cookie.reply()
        {
            self.min_keycode = min_kc;
            self.keysyms_per_keycode = reply.keysyms_per_keycode.max(1);
            self.keysyms = reply.keysyms;
        }
        self.refresh_modifiers(conn);
    }

    fn refresh_modifiers<C: Connection>(&mut self, conn: &C) {
        let Ok(cookie) = conn.get_modifier_mapping() else {
            return;
        };
        let Ok(reply) = cookie.reply() else {
            return;
        };
        let per_mod = usize::from(reply.keycodes_per_modifier());
        if per_mod == 0 {
            return;
        }
        let mod_bits: [u16; 8] = [
            u16::from(KeyButMask::SHIFT),
            u16::from(KeyButMask::LOCK),
            u16::from(KeyButMask::CONTROL),
            u16::from(KeyButMask::MOD1),
            u16::from(KeyButMask::MOD2),
            u16::from(KeyButMask::MOD3),
            u16::from(KeyButMask::MOD4),
            u16::from(KeyButMask::MOD5),
        ];
        let mut alt_mask = 0u16;
        let mut super_mask = 0u16;
        let mut num_lock_mask = 0u16;
        let mut mode_switch_mask = 0u16;
        for (mod_idx, &bit) in mod_bits.iter().enumerate().skip(3) {
            let start = mod_idx * per_mod;
            let end = (start + per_mod).min(reply.keycodes.len());
            for &kc in &reply.keycodes[start..end] {
                if kc == 0 {
                    continue;
                }
                let ks = self.lookup_keysym_raw(kc, 0);
                match ks {
                    0xffe9 | 0xffea => alt_mask |= bit,         // Alt_L / Alt_R
                    0xffeb | 0xffec => super_mask |= bit,       // Super_L / Super_R
                    0xff7f => num_lock_mask |= bit,             // XK_Num_Lock
                    0xff7e | 0xfe03 => mode_switch_mask |= bit, // Mode_switch / ISO_Level3_Shift
                    _ => {}
                }
            }
        }
        self.alt_mask = if alt_mask != 0 {
            alt_mask
        } else {
            u16::from(KeyButMask::MOD1)
        };
        self.super_mask = if super_mask != 0 {
            super_mask
        } else {
            u16::from(KeyButMask::MOD4)
        };
        self.num_lock_mask = if num_lock_mask != 0 {
            num_lock_mask
        } else {
            u16::from(KeyButMask::MOD2)
        };
        self.mode_switch_mask = mode_switch_mask;
    }

    pub fn modifiers_from_state(&self, state: KeyButMask) -> Modifiers {
        let raw = u16::from(state);
        let mut bits = 0u8;
        if (raw & u16::from(KeyButMask::SHIFT)) != 0 {
            bits |= Modifiers::SHIFT.bits();
        }
        if (raw & u16::from(KeyButMask::CONTROL)) != 0 {
            bits |= Modifiers::CTRL.bits();
        }
        if (raw & self.alt_mask) != 0 {
            bits |= Modifiers::ALT.bits();
        }
        if (raw & self.super_mask) != 0 {
            bits |= Modifiers::SUPER.bits();
        }
        Modifiers::from_bits(bits)
    }

    /// Translate an X11 keycode and modifier state into:
    /// `(keysym, logical_key, physical_key, hid_code, modifiers, direct_utf8_text)`.
    pub fn translate_key(
        &self,
        keycode: u8,
        state: KeyButMask,
    ) -> (u32, Key, Key, u16, Modifiers, Option<String>) {
        let mods = self.modifiers_from_state(state);
        let raw = u16::from(state);
        let shifted = (raw & u16::from(KeyButMask::SHIFT)) != 0;
        let caps_lock = (raw & u16::from(KeyButMask::LOCK)) != 0;
        let num_lock = self.num_lock_mask != 0 && (raw & self.num_lock_mask) != 0;

        // Honor XKB layout group bits (13..=14) first, then legacy Mode_switch.
        let xkb_group = usize::from((raw >> 13) & 0x3);
        let group = if xkb_group != 0 {
            xkb_group
        } else if self.mode_switch_mask != 0 && (raw & self.mode_switch_mask) != 0 {
            1
        } else {
            0
        };
        let mut group_offset = group * 2;
        if group_offset != 0
            && self.lookup_keysym_raw(keycode, group_offset) == 0
            && self.lookup_keysym_raw(keycode, group_offset + 1) == 0
        {
            group_offset = 0;
        }

        let unshifted_ks = self.lookup_keysym_raw(keycode, group_offset);
        let shifted_ks = self.lookup_keysym_raw(keycode, group_offset + 1);

        let keysym = resolve_keysym_with_locks(unshifted_ks, shifted_ks, shifted, caps_lock, num_lock);

        let key = xkb_keysym_to_key(keysym);
        let evdev_code = u32::from(keycode.saturating_sub(8));
        let (physical_key, key_code) = evdev_keycode_to_physical_and_hid(evdev_code);

        let text = keysym_to_utf8(keysym).filter(|s| is_direct_text_allowed(mods, s));
        (keysym, key, physical_key, key_code, mods, text)
    }

    fn lookup_keysym_raw(&self, keycode: u8, col: usize) -> u32 {
        let per = usize::from(self.keysyms_per_keycode);
        if keycode < self.min_keycode || per == 0 || col >= per {
            return 0;
        }
        let idx = usize::from(keycode - self.min_keycode) * per + col;
        self.keysyms.get(idx).copied().unwrap_or(0)
    }
}

/// Apply standard X11 Shift / CapsLock / NumLock resolution to a key's (level0, level1) pair.
fn resolve_keysym_with_locks(
    unshifted_ks: u32,
    shifted_ks: u32,
    shifted: bool,
    caps_lock: bool,
    num_lock: bool,
) -> u32 {
    if is_keypad_keysym(shifted_ks) {
        return if num_lock {
            if shifted { unshifted_ks } else { shifted_ks }
        } else if shifted {
            shifted_ks
        } else {
            unshifted_ks
        };
    }

    let (lower_ks, upper_ks) = if shifted_ks == 0 {
        (unshifted_ks, uppercase_latin_keysym(unshifted_ks))
    } else {
        (unshifted_ks, shifted_ks)
    };

    match (shifted, caps_lock) {
        (false, false) => unshifted_ks,
        (false, true) => {
            if is_latin_lower(lower_ks) {
                upper_ks
            } else {
                unshifted_ks
            }
        }
        (true, true) => {
            if is_latin_lower(lower_ks) && is_latin_upper(upper_ks) {
                lower_ks
            } else {
                upper_ks
            }
        }
        (true, false) => upper_ks,
    }
}

fn is_keypad_keysym(ks: u32) -> bool {
    (0xff80..=0xffbd).contains(&ks)
}

fn is_latin_lower(ks: u32) -> bool {
    (0x0061..=0x007a).contains(&ks)
}

fn is_latin_upper(ks: u32) -> bool {
    (0x0041..=0x005a).contains(&ks)
}

fn uppercase_latin_keysym(ks: u32) -> u32 {
    if is_latin_lower(ks) { ks - 0x20 } else { ks }
}

/// Return the [`Modifiers`] flag toggled by a modifier keysym itself (`Shift`/`Ctrl`/`Alt`/`Super`).
pub fn modifier_flag_for_keysym(keysym: u32) -> Modifiers {
    match keysym {
        0xffe1 | 0xffe2 => Modifiers::SHIFT,                  // Shift_L / Shift_R
        0xffe3 | 0xffe4 => Modifiers::CTRL,                   // Control_L / Control_R
        0xffe9 | 0xffea => Modifiers::ALT,                    // Alt_L / Alt_R
        0xffeb | 0xffec | 0xffe7 | 0xffe8 => Modifiers::SUPER, // Super_L/R / Meta_L/R
        _ => Modifiers::NONE,
    }
}

/// Compute post-event [`Modifiers`] for a `KeyPress` or `KeyRelease` event,
/// compensating for X11 reporting pre-key modifier state on modifier keys themselves.
pub fn effective_modifiers_for_key(base_mods: Modifiers, keysym: u32, pressed: bool) -> Modifiers {
    let flag = modifier_flag_for_keysym(keysym);
    if flag == Modifiers::NONE {
        return base_mods;
    }
    if pressed {
        Modifiers::from_bits(base_mods.bits() | flag.bits())
    } else {
        Modifiers::from_bits(base_mods.bits() & !flag.bits())
    }
}

/// Convert an X11 keysym to a printable UTF-8 string using pure-Rust `xkeysym`.
pub fn keysym_to_utf8(keysym: u32) -> Option<String> {
    if keysym == 0 {
        return None;
    }
    Keysym::new(keysym)
        .key_char()
        .filter(|ch| !ch.is_control())
        .map(|ch| ch.to_string())
}

/// Classified X11 mouse button action.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum X11PointerButton {
    Button(MouseButton),
    Scroll { dx: f64, dy: f64 },
    Ignored,
}

/// Map an X11 button detail (`1..=9`) to a mouse button or scroll delta.
pub fn classify_x11_button(detail: u8) -> X11PointerButton {
    match detail {
        1 => X11PointerButton::Button(MouseButton::Primary),
        2 => X11PointerButton::Button(MouseButton::Middle),
        3 => X11PointerButton::Button(MouseButton::Secondary),
        4 => X11PointerButton::Scroll {
            dx: 0.0,
            dy: -DEFAULT_SCROLL_STEP_DIPS,
        },
        5 => X11PointerButton::Scroll {
            dx: 0.0,
            dy: DEFAULT_SCROLL_STEP_DIPS,
        },
        6 => X11PointerButton::Scroll {
            dx: -DEFAULT_SCROLL_STEP_DIPS,
            dy: 0.0,
        },
        7 => X11PointerButton::Scroll {
            dx: DEFAULT_SCROLL_STEP_DIPS,
            dy: 0.0,
        },
        _ => X11PointerButton::Ignored,
    }
}

#[derive(Debug, Clone, Copy)]
struct LastClick {
    window_id: u64,
    button: MouseButton,
    at: Instant,
    pos: (f64, f64),
    clicks: u32,
}

/// Tracks multi-click sequences per window/button.
#[derive(Debug, Default)]
pub struct ClickTracker {
    last: Option<LastClick>,
}

impl ClickTracker {
    pub fn record_click(&mut self, window_id: u64, button: MouseButton, pos: (f64, f64)) -> u32 {
        let now = Instant::now();
        let clicks = match self.last {
            Some(prev)
                if prev.window_id == window_id
                    && prev.button == button
                    && is_within_double_click_window(now.duration_since(prev.at), prev.pos, pos) =>
            {
                prev.clicks.saturating_add(1)
            }
            _ => 1,
        };
        self.last = Some(LastClick {
            window_id,
            button,
            at: now,
            pos,
            clicks,
        });
        clicks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_keymap(min_keycode: u8, per: u8, keysyms: Vec<u32>) -> X11Keymap {
        X11Keymap {
            min_keycode,
            keysyms_per_keycode: per,
            keysyms,
            alt_mask: u16::from(KeyButMask::MOD1),
            super_mask: u16::from(KeyButMask::MOD4),
            num_lock_mask: u16::from(KeyButMask::MOD2),
            mode_switch_mask: u16::from(KeyButMask::MOD5),
        }
    }

    #[test]
    fn lookup_keysym_raw_never_reads_across_adjacent_keycode_rows() {
        // Keycode 10 has 2 cols ('a', 'A'); keycode 11 has ('b', 'B').
        let km = synthetic_keymap(10, 2, vec![0x0061, 0x0041, 0x0062, 0x0042]);
        assert_eq!(km.lookup_keysym_raw(10, 0), 0x0061);
        assert_eq!(km.lookup_keysym_raw(10, 1), 0x0041);
        // col >= per MUST return 0 instead of reading keycode 11's 'b'/'B'.
        assert_eq!(km.lookup_keysym_raw(10, 2), 0);
        assert_eq!(km.lookup_keysym_raw(10, 3), 0);
    }

    #[test]
    fn caps_lock_shift_num_lock_and_xkb_group_work_correctly() {
        // 4 cols per keycode: [group0_unshifted, group0_shifted, group1_unshifted, group1_shifted]
        // kc 10: 'a'/'A' in group 0, 'ф' (0x06c6) / 'Ф' (0x06e6) in group 1
        // kc 11: '1'/'!' in group 0
        // kc 12: KP_End (0xff9c) / KP_1 (0xffb1)
        let km = synthetic_keymap(
            10,
            4,
            vec![
                0x0061, 0x0041, 0x06c6, 0x06e6,
                0x0031, 0x0021, 0, 0,
                0xff9c, 0xffb1, 0, 0,
            ],
        );

        // CapsLock alone -> 'A'; CapsLock + Shift -> 'a'
        let (ks_caps, _, _, _, _, txt_caps) = km.translate_key(10, KeyButMask::LOCK);
        assert_eq!(ks_caps, 0x0041);
        assert_eq!(txt_caps.as_deref(), Some("A"));

        let (ks_caps_shift, _, _, _, _, txt_cs) =
            km.translate_key(10, KeyButMask::LOCK | KeyButMask::SHIFT);
        assert_eq!(ks_caps_shift, 0x0061);
        assert_eq!(txt_cs.as_deref(), Some("a"));

        // Digit '1': CapsLock alone stays '1'; CapsLock + Shift gives '!'
        let (ks_num_caps, _, _, _, _, _) = km.translate_key(11, KeyButMask::LOCK);
        assert_eq!(ks_num_caps, 0x0031);
        let (ks_num_cs, _, _, _, _, _) =
            km.translate_key(11, KeyButMask::LOCK | KeyButMask::SHIFT);
        assert_eq!(ks_num_cs, 0x0021);

        // Keypad with NumLock (MOD2) -> KP_1 ('1'); NumLock + Shift -> KP_End
        let (ks_kp, _, _, _, _, txt_kp) = km.translate_key(12, KeyButMask::MOD2);
        assert_eq!(ks_kp, 0xffb1);
        assert_eq!(txt_kp.as_deref(), Some("1"));
        let (ks_kp_shift, _, _, _, _, _) =
            km.translate_key(12, KeyButMask::MOD2 | KeyButMask::SHIFT);
        assert_eq!(ks_kp_shift, 0xff9c);

        // XKB group 1 via state bits 13..=14
        let grp1 = KeyButMask::from(1u16 << 13);
        let (ks_grp1, _, _, _, _, _) = km.translate_key(10, grp1);
        assert_eq!(ks_grp1, 0x06c6);
    }

    #[test]
    fn effective_modifiers_updates_immediately_on_modifier_press_and_release() {
        assert_eq!(
            effective_modifiers_for_key(Modifiers::NONE, 0xffe1, true),
            Modifiers::SHIFT
        );
        assert_eq!(
            effective_modifiers_for_key(Modifiers::SHIFT, 0xffe1, false),
            Modifiers::NONE
        );
        assert_eq!(
            effective_modifiers_for_key(Modifiers::CTRL, 0xffeb, true),
            Modifiers::CTRL.union(Modifiers::SUPER)
        );
        assert_eq!(
            effective_modifiers_for_key(Modifiers::CTRL.union(Modifiers::ALT), 0xffe9, false),
            Modifiers::CTRL
        );
    }

    #[test]
    fn keysym_to_utf8_and_button_classification_behave_accurately() {
        assert_eq!(keysym_to_utf8(0x0061).as_deref(), Some("a"));
        assert_eq!(keysym_to_utf8(0x0041).as_deref(), Some("A"));
        assert_eq!(keysym_to_utf8(0x0020).as_deref(), Some(" "));
        assert_eq!(keysym_to_utf8(0xff1b), None);

        assert_eq!(
            classify_x11_button(1),
            X11PointerButton::Button(MouseButton::Primary)
        );
        assert_eq!(
            classify_x11_button(2),
            X11PointerButton::Button(MouseButton::Middle)
        );
        assert_eq!(
            classify_x11_button(3),
            X11PointerButton::Button(MouseButton::Secondary)
        );
        assert_eq!(
            classify_x11_button(4),
            X11PointerButton::Scroll {
                dx: 0.0,
                dy: -DEFAULT_SCROLL_STEP_DIPS
            }
        );
        assert_eq!(
            classify_x11_button(5),
            X11PointerButton::Scroll {
                dx: 0.0,
                dy: DEFAULT_SCROLL_STEP_DIPS
            }
        );
        assert_eq!(classify_x11_button(9), X11PointerButton::Ignored);
    }

    #[test]
    fn click_tracker_increments_within_window_and_resets_across_buttons() {
        let mut tracker = ClickTracker::default();
        assert_eq!(tracker.record_click(1, MouseButton::Primary, (50.0, 50.0)), 1);
        assert_eq!(tracker.record_click(1, MouseButton::Primary, (51.0, 51.0)), 2);
        assert_eq!(tracker.record_click(1, MouseButton::Secondary, (51.0, 51.0)), 1);
    }
}
