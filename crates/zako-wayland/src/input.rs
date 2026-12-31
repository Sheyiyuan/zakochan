//! Wayland pointer, keyboard, cursor shape, and relative-pointer input handling.

use std::time::Instant;

use smithay_client_toolkit::seat::{
    keyboard::{KeyEvent as SctkKeyEvent, KeyboardHandler, Keysym, Modifiers as SctkModifiers, RawModifiers},
    pointer::{
        BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, PointerEvent as SctkPointerEvent,
        PointerEventKind as SctkPointerEventKind, PointerHandler,
    },
};
use wayland_client::{
    Connection, QueueHandle,
    protocol::{wl_keyboard, wl_pointer, wl_surface},
};
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape;
use zako_core::{
    CursorShape, Modifiers,
    input::{
        DEFAULT_SCROLL_STEP_DIPS, Key, MouseButton, PointerKind, ScrollPhase,
        is_direct_text_allowed, is_within_double_click_window, scroll_delta_dips,
        xkb_keysym_to_key,
    },
};

use crate::{
    PendingEvent, SurfaceEventData, WindowEvent,
    state::{LastClickState, WaylandState},
};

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

/// Map all 31 `zako_core::CursorShape` variants to `wp_cursor_shape_device_v1::Shape`.
/// Returns `None` for [`CursorShape::None`] (caller hides the cursor via `wl_pointer.set_cursor`).
pub fn cursor_shape_to_wp(shape: CursorShape) -> Option<Shape> {
    Some(match shape {
        CursorShape::Default => Shape::Default,
        CursorShape::Pointer => Shape::Pointer,
        CursorShape::Text => Shape::Text,
        CursorShape::Move => Shape::Move,
        CursorShape::ResizeEW => Shape::EwResize,
        CursorShape::ResizeNS => Shape::NsResize,
        CursorShape::ResizeNWSE => Shape::NwseResize,
        CursorShape::ResizeNESW => Shape::NeswResize,
        CursorShape::NotAllowed => Shape::NotAllowed,
        CursorShape::Crosshair => Shape::Crosshair,
        CursorShape::Grab => Shape::Grab,
        CursorShape::Grabbing => Shape::Grabbing,
        CursorShape::ResizeN => Shape::NResize,
        CursorShape::ResizeE => Shape::EResize,
        CursorShape::ResizeS => Shape::SResize,
        CursorShape::ResizeW => Shape::WResize,
        CursorShape::ResizeColumn => Shape::ColResize,
        CursorShape::ResizeRow => Shape::RowResize,
        CursorShape::VerticalText => Shape::VerticalText,
        CursorShape::Copy => Shape::Copy,
        CursorShape::Alias => Shape::Alias,
        CursorShape::ContextMenu => Shape::ContextMenu,
        CursorShape::None => return None,
        CursorShape::Progress => Shape::Progress,
        CursorShape::Wait => Shape::Wait,
        CursorShape::Help => Shape::Help,
        CursorShape::Cell => Shape::Cell,
        CursorShape::ZoomIn => Shape::ZoomIn,
        CursorShape::ZoomOut => Shape::ZoomOut,
        CursorShape::AllScroll => Shape::AllScroll,
        CursorShape::NoDrop => Shape::NoDrop,
    })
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

fn map_mouse_button(button: u32) -> Option<MouseButton> {
    match button {
        BTN_LEFT => Some(MouseButton::Primary),
        BTN_RIGHT => Some(MouseButton::Secondary),
        BTN_MIDDLE => Some(MouseButton::Middle),
        _ => None,
    }
}

impl WaylandState {
    /// Apply the requested [`CursorShape`] to the active pointer if the pointer
    /// is currently inside `window_id`.
    pub fn apply_cursor_for_window(&mut self, window_id: u64, force: bool) {
        if self.pointer_window_id != Some(window_id) {
            return;
        }
        let Some(serial) = self.pointer_enter_serial else {
            return;
        };
        let Some(shape) = self.windows.get(&window_id).map(|w| w.cursor_shape) else {
            return;
        };
        if !force && self.current_cursor_shape == Some((window_id, shape)) {
            return;
        }
        match cursor_shape_to_wp(shape) {
            None => {
                if let Some(pointer) = &self.pointer {
                    pointer.set_cursor(serial, None, 0, 0);
                    self.current_cursor_shape = Some((window_id, shape));
                }
            }
            Some(wp_shape) => {
                if let Some(device) = &self.cursor_shape_device {
                    device.set_shape(serial, wp_shape);
                    self.current_cursor_shape = Some((window_id, shape));
                }
            }
        }
    }

    pub fn handle_key_press_or_repeat(&mut self, event: &SctkKeyEvent, repeat: bool) {
        let Some(window_id) = self.focused_window_id else {
            return;
        };
        let key = xkb_keysym_to_key(event.keysym.raw());
        let (physical_key, key_code) = evdev_keycode_to_physical_and_hid(event.raw_code);
        let mods = self.modifiers;
        let time_seconds = f64::from(event.time) / 1000.0;
        let direct_text = event
            .utf8
            .as_deref()
            .filter(|s| is_direct_text_allowed(mods, s))
            .map(str::to_owned);

        self.push_event(PendingEvent::Surface {
            window_id,
            event: SurfaceEventData::KeyPressed {
                key,
                physical_key,
                key_code,
                mods,
                repeat,
                text: direct_text,
                time_seconds,
            },
        });
    }
}

impl PointerHandler for WaylandState {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _pointer: &wl_pointer::WlPointer,
        events: &[SctkPointerEvent],
    ) {
        let mut fallback_drag_window: Option<u64> = None;

        for event in events {
            let window_id = self.window_id_for_surface(&event.surface);

            // Always end any active layer drag when BTN_LEFT is released, even outside our surface.
            if matches!(event.kind, SctkPointerEventKind::Release { button, .. } if button == BTN_LEFT) {
                self.pointer_left_pressed = false;
                self.finish_all_layer_drags();
            }

            let Some(win_id) = window_id else {
                continue;
            };

            if matches!(event.kind, SctkPointerEventKind::Press { button, .. } if button == BTN_LEFT) {
                self.pointer_left_pressed = true;
            }

            let (x, y) = event.position;
            let mods = self.modifiers;

            match event.kind {
                SctkPointerEventKind::Enter { serial } => {
                    self.pointer_enter_serial = Some(serial);
                    self.pointer_window_id = Some(win_id);
                    // Force fresh cursor application on surface enter.
                    self.current_cursor_shape = None;
                    if let Some(win) = self.windows.get_mut(&win_id) {
                        win.update_pointer_pos(event.position);
                    }
                    self.apply_cursor_for_window(win_id, true);
                    self.push_event(PendingEvent::Surface {
                        window_id: win_id,
                        event: SurfaceEventData::PointerMove {
                            x,
                            y,
                            mods,
                            pointer_kind: PointerKind::Mouse,
                            time_seconds: 0.0,
                        },
                    });
                }
                SctkPointerEventKind::Leave { .. } => {
                    if self.pointer_window_id == Some(win_id) {
                        self.pointer_window_id = None;
                    }
                    if self.current_cursor_shape.is_some_and(|(id, _)| id == win_id) {
                        self.current_cursor_shape = None;
                    }
                    self.push_event(PendingEvent::Surface {
                        window_id: win_id,
                        event: SurfaceEventData::PointerLeave {
                            x,
                            y,
                            mods,
                            pointer_kind: PointerKind::Mouse,
                            time_seconds: 0.0,
                        },
                    });
                }
                SctkPointerEventKind::Motion { time } => {
                    self.pointer_window_id = Some(win_id);
                    if let Some(win) = self.windows.get_mut(&win_id) {
                        win.update_pointer_pos(event.position);
                        if win.is_layer_dragging() {
                            fallback_drag_window = Some(win_id);
                        }
                    }
                    self.push_event(PendingEvent::Surface {
                        window_id: win_id,
                        event: SurfaceEventData::PointerMove {
                            x,
                            y,
                            mods,
                            pointer_kind: PointerKind::Mouse,
                            time_seconds: f64::from(time) / 1000.0,
                        },
                    });
                }
                SctkPointerEventKind::Press {
                    time,
                    button,
                    serial,
                } => {
                    self.last_pointer_press_serial = Some(serial);
                    if let Some(win) = self.windows.get_mut(&win_id) {
                        win.update_pointer_pos(event.position);
                    }
                    if let Some(btn) = map_mouse_button(button) {
                        let now = Instant::now();
                        let clicks = match self.last_click {
                            Some(prev)
                                if prev.window_id == win_id
                                    && prev.button == btn
                                    && is_within_double_click_window(
                                        now.saturating_duration_since(prev.at),
                                        prev.pos,
                                        event.position,
                                    ) =>
                            {
                                prev.clicks.saturating_add(1)
                            }
                            _ => 1,
                        };
                        self.last_click = Some(LastClickState {
                            window_id: win_id,
                            button: btn,
                            at: now,
                            pos: event.position,
                            clicks,
                        });
                        self.push_event(PendingEvent::Surface {
                            window_id: win_id,
                            event: SurfaceEventData::PointerDown {
                                x,
                                y,
                                button: btn,
                                clicks,
                                mods,
                                pointer_kind: PointerKind::Mouse,
                                time_seconds: f64::from(time) / 1000.0,
                            },
                        });
                    }
                }
                SctkPointerEventKind::Release { time, button, .. } => {
                    if let Some(btn) = map_mouse_button(button) {
                        self.push_event(PendingEvent::Surface {
                            window_id: win_id,
                            event: SurfaceEventData::PointerUp {
                                x,
                                y,
                                button: btn,
                                mods,
                                pointer_kind: PointerKind::Mouse,
                                time_seconds: f64::from(time) / 1000.0,
                            },
                        });
                    }
                }
                SctkPointerEventKind::Axis {
                    time,
                    horizontal,
                    vertical,
                    ..
                } => {
                    let h = scroll_delta_dips(
                        horizontal.value120,
                        horizontal.discrete,
                        horizontal.absolute,
                        DEFAULT_SCROLL_STEP_DIPS,
                    );
                    let v = scroll_delta_dips(
                        vertical.value120,
                        vertical.discrete,
                        vertical.absolute,
                        DEFAULT_SCROLL_STEP_DIPS,
                    );
                    if h.is_some() || v.is_some() {
                        let (dx, h_precise) = h.unwrap_or((0.0, false));
                        let (dy, v_precise) = v.unwrap_or((0.0, false));
                        let precise = (h.is_some() && h_precise) || (v.is_some() && v_precise);
                        let phase = if horizontal.stop || vertical.stop {
                            ScrollPhase::Ended
                        } else if precise {
                            ScrollPhase::Moved
                        } else {
                            ScrollPhase::None
                        };
                        self.push_event(PendingEvent::Surface {
                            window_id: win_id,
                            event: SurfaceEventData::PointerScroll {
                                x,
                                y,
                                dx,
                                dy,
                                precise,
                                phase,
                                mods,
                                pointer_kind: PointerKind::Mouse,
                                time_seconds: f64::from(time) / 1000.0,
                            },
                        });
                    }
                }
            }
        }

        // Fallback surface-local layer drag when zwp_relative_pointer_v1 is unavailable.
        if let Some(win_id) = fallback_drag_window
            && self.relative_pointer.is_none()
        {
            self.step_fallback_layer_drag(win_id);
        }
    }
}

impl KeyboardHandler for WaylandState {
    fn enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _serial: u32,
        _raw: &[u32],
        _keysyms: &[Keysym],
    ) {
        let Some(win_id) = self.window_id_for_surface(surface) else {
            return;
        };
        if self.focused_window_id == Some(win_id) {
            return;
        }
        if let Some(prev_id) = self.focused_window_id.replace(win_id)
            && let Some(prev) = self.windows.get_mut(&prev_id)
            && prev.focused
        {
            prev.focused = false;
            self.push_event(PendingEvent::Window {
                window_id: prev_id,
                event: WindowEvent::Blurred,
            });
            self.push_event(PendingEvent::Surface {
                window_id: prev_id,
                event: SurfaceEventData::Blur,
            });
        }
        if let Some(win) = self.windows.get_mut(&win_id) {
            win.focused = true;
        }
        self.push_event(PendingEvent::Window {
            window_id: win_id,
            event: WindowEvent::Focused,
        });
        self.push_event(PendingEvent::Surface {
            window_id: win_id,
            event: SurfaceEventData::Focus,
        });
    }

    fn leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _serial: u32,
    ) {
        let Some(win_id) = self.window_id_for_surface(surface) else {
            return;
        };
        if self.focused_window_id == Some(win_id) {
            self.focused_window_id = None;
        }
        if let Some(win) = self.windows.get_mut(&win_id)
            && win.focused
        {
            win.focused = false;
            self.push_event(PendingEvent::Window {
                window_id: win_id,
                event: WindowEvent::Blurred,
            });
            self.push_event(PendingEvent::Surface {
                window_id: win_id,
                event: SurfaceEventData::Blur,
            });
        }
    }

    fn press_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        event: SctkKeyEvent,
    ) {
        self.handle_key_press_or_repeat(&event, false);
    }

    fn repeat_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        event: SctkKeyEvent,
    ) {
        self.handle_key_press_or_repeat(&event, true);
    }

    fn release_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        event: SctkKeyEvent,
    ) {
        let Some(window_id) = self.focused_window_id else {
            return;
        };
        let key = xkb_keysym_to_key(event.keysym.raw());
        let (physical_key, key_code) = evdev_keycode_to_physical_and_hid(event.raw_code);
        self.push_event(PendingEvent::Surface {
            window_id,
            event: SurfaceEventData::KeyReleased {
                key,
                physical_key,
                key_code,
                mods: self.modifiers,
                time_seconds: f64::from(event.time) / 1000.0,
            },
        });
    }

    fn update_modifiers(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        modifiers: SctkModifiers,
        _raw_modifiers: RawModifiers,
        _layout: u32,
    ) {
        let mapped = sctk_modifiers_to_zako(modifiers);
        if self.modifiers == mapped {
            return;
        }
        self.modifiers = mapped;
        if let Some(window_id) = self.focused_window_id {
            self.push_event(PendingEvent::Surface {
                window_id,
                event: SurfaceEventData::ModifiersChanged { mods: mapped },
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_cursor_shapes_map_cleanly() {
        assert_eq!(cursor_shape_to_wp(CursorShape::None), None);
        assert_eq!(cursor_shape_to_wp(CursorShape::Default), Some(Shape::Default));
        assert_eq!(cursor_shape_to_wp(CursorShape::Pointer), Some(Shape::Pointer));
        assert_eq!(cursor_shape_to_wp(CursorShape::NoDrop), Some(Shape::NoDrop));
        assert_eq!(cursor_shape_to_wp(CursorShape::ResizeNWSE), Some(Shape::NwseResize));
    }

    #[test]
    fn evdev_keycodes_map_to_expected_physical_keys_and_hid() {
        assert_eq!(evdev_keycode_to_physical_and_hid(1), (Key::Escape, 0x29));
        assert_eq!(evdev_keycode_to_physical_and_hid(30), (Key::KeyA, 0x04));
        assert_eq!(evdev_keycode_to_physical_and_hid(28), (Key::Enter, 0x28));
        assert_eq!(evdev_keycode_to_physical_and_hid(9999), (Key::Unknown, 0));
    }
}
