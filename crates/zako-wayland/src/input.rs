//! Wayland pointer, keyboard, touch, cursor shape, and relative-pointer input handling.

use std::time::Instant;

use smithay_client_toolkit::seat::{
    keyboard::{
        KeyEvent as SctkKeyEvent, KeyboardHandler, Keysym, Modifiers as SctkModifiers, RawModifiers,
    },
    pointer::{
        BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, PointerEvent as SctkPointerEvent,
        PointerEventKind as SctkPointerEventKind, PointerHandler,
    },
    touch::TouchHandler,
};
use wayland_client::{
    Connection, QueueHandle,
    protocol::{wl_keyboard, wl_pointer, wl_surface, wl_touch},
};
use zako_core::{
    Modifiers,
    input::{
        DEFAULT_SCROLL_STEP_DIPS, MouseButton, PointerKind, ScrollPhase, is_direct_text_allowed,
        is_within_double_click_window, scroll_delta_dips, xkb_keysym_to_key,
    },
};

use crate::{
    PendingEvent, SurfaceEventData,
    cursor::cursor_shape_to_wp,
    keymap::{evdev_keycode_to_physical_and_hid, sctk_modifiers_to_zako},
    state::{ActiveTouchState, LastClickState, WaylandState},
};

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
        let Some((shape, integer_scale)) = self
            .windows
            .get(&window_id)
            .map(|w| (w.cursor_shape, w.surface.integer_scale.max(1)))
        else {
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
                } else if let Some(pointer) = &self.pointer {
                    let applied = self.fallback_cursor.apply(
                        &self.conn,
                        &self.shm,
                        &self.compositor_state,
                        &self.qh,
                        pointer,
                        serial,
                        shape,
                        integer_scale,
                    );
                    if applied {
                        self.current_cursor_shape = Some((window_id, shape));
                    }
                }
            }
        }
    }

    pub fn handle_key_press_or_repeat(&mut self, event: &SctkKeyEvent, repeat: bool) {
        let Some(window_id) = self.keyboard_focus_window_id else {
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

            // Always update serial & end any active layer drag when BTN_LEFT is released,
            // even outside our surface.
            if let SctkPointerEventKind::Release { button, serial, .. } = event.kind {
                let seat = self.pointer_seat.clone();
                self.record_interaction_serial(seat.as_ref(), serial);
                if button == BTN_LEFT {
                    self.pointer_left_pressed = false;
                    self.finish_all_layer_drags();
                }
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
                    self.last_pointer_pos = event.position;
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
                    self.last_pointer_pos = event.position;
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
                    let seat = self.pointer_seat.clone();
                    self.record_interaction_serial(seat.as_ref(), serial);
                    self.last_pointer_pos = event.position;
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
                    self.last_pointer_pos = event.position;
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
        serial: u32,
        _raw: &[u32],
        _keysyms: &[Keysym],
    ) {
        self.last_input_serial = serial;
        let Some(win_id) = self.window_id_for_surface(surface) else {
            self.keyboard_focus_window_id = None;
            return;
        };
        self.keyboard_focus_window_id = Some(win_id);
        self.apply_window_focus_change(win_id, true);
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
            self.keyboard_focus_window_id = None;
            return;
        };
        if self.keyboard_focus_window_id == Some(win_id) {
            self.keyboard_focus_window_id = None;
        }
        self.apply_window_focus_change(win_id, false);
    }

    fn press_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        serial: u32,
        event: SctkKeyEvent,
    ) {
        let seat = self.keyboard_seat.clone();
        self.record_interaction_serial(seat.as_ref(), serial);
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
        serial: u32,
        event: SctkKeyEvent,
    ) {
        let seat = self.keyboard_seat.clone();
        self.record_interaction_serial(seat.as_ref(), serial);
        let Some(window_id) = self.keyboard_focus_window_id else {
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
        if let Some(window_id) = self.keyboard_focus_window_id {
            self.push_event(PendingEvent::Surface {
                window_id,
                event: SurfaceEventData::ModifiersChanged { mods: mapped },
            });
        }
    }
}

/// Pure primary-touch state machine helper shared by `TouchHandler` and unit tests.
pub fn step_touch_down(
    active: &mut Option<ActiveTouchState>,
    window_id: u64,
    id: i32,
    pos: (f64, f64),
    mods: Modifiers,
    time: u32,
) -> Option<PendingEvent> {
    if active.is_some() {
        return None;
    }
    *active = Some(ActiveTouchState { id, window_id, pos });
    Some(PendingEvent::Surface {
        window_id,
        event: SurfaceEventData::PointerDown {
            x: pos.0,
            y: pos.1,
            button: MouseButton::Primary,
            clicks: 1,
            mods,
            pointer_kind: PointerKind::Touch,
            time_seconds: f64::from(time) / 1000.0,
        },
    })
}

pub fn step_touch_motion(
    active: &mut Option<ActiveTouchState>,
    id: i32,
    pos: (f64, f64),
    mods: Modifiers,
    time: u32,
) -> Option<PendingEvent> {
    let t = active.as_mut().filter(|t| t.id == id)?;
    t.pos = pos;
    Some(PendingEvent::Surface {
        window_id: t.window_id,
        event: SurfaceEventData::PointerMove {
            x: pos.0,
            y: pos.1,
            mods,
            pointer_kind: PointerKind::Touch,
            time_seconds: f64::from(time) / 1000.0,
        },
    })
}

pub fn step_touch_up(
    active: &mut Option<ActiveTouchState>,
    id: i32,
    mods: Modifiers,
    time: u32,
) -> Option<PendingEvent> {
    if active.is_none_or(|t| t.id != id) {
        return None;
    }
    let t = active.take()?;
    Some(PendingEvent::Surface {
        window_id: t.window_id,
        event: SurfaceEventData::PointerUp {
            x: t.pos.0,
            y: t.pos.1,
            button: MouseButton::Primary,
            mods,
            pointer_kind: PointerKind::Touch,
            time_seconds: f64::from(time) / 1000.0,
        },
    })
}

pub fn step_touch_cancel(
    active: &mut Option<ActiveTouchState>,
    mods: Modifiers,
) -> Option<PendingEvent> {
    let t = active.take()?;
    Some(PendingEvent::Surface {
        window_id: t.window_id,
        event: SurfaceEventData::PointerCancel {
            x: t.pos.0,
            y: t.pos.1,
            mods,
            pointer_kind: PointerKind::Touch,
            time_seconds: 0.0,
        },
    })
}

impl TouchHandler for WaylandState {
    fn down(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _touch: &wl_touch::WlTouch,
        serial: u32,
        time: u32,
        surface: wl_surface::WlSurface,
        id: i32,
        position: (f64, f64),
    ) {
        let seat = self.touch_seat.clone();
        self.record_interaction_serial(seat.as_ref(), serial);
        self.last_pointer_press_serial = Some(serial);
        let Some(win_id) = self.window_id_for_surface(&surface) else {
            return;
        };
        if let Some(ev) = step_touch_down(
            &mut self.active_touch,
            win_id,
            id,
            position,
            self.modifiers,
            time,
        ) {
            self.push_event(ev);
        }
    }

    fn up(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _touch: &wl_touch::WlTouch,
        serial: u32,
        time: u32,
        id: i32,
    ) {
        self.last_input_serial = serial;
        if let Some(ev) = step_touch_up(&mut self.active_touch, id, self.modifiers, time) {
            self.push_event(ev);
        }
    }

    fn motion(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _touch: &wl_touch::WlTouch,
        time: u32,
        id: i32,
        position: (f64, f64),
    ) {
        if let Some(ev) =
            step_touch_motion(&mut self.active_touch, id, position, self.modifiers, time)
        {
            self.push_event(ev);
        }
    }

    fn shape(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _touch: &wl_touch::WlTouch,
        _id: i32,
        _major: f64,
        _minor: f64,
    ) {
    }

    fn orientation(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _touch: &wl_touch::WlTouch,
        _id: i32,
        _orientation: f64,
    ) {
    }

    fn cancel(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _touch: &wl_touch::WlTouch) {
        if let Some(ev) = step_touch_cancel(&mut self.active_touch, self.modifiers) {
            self.push_event(ev);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape;
    use zako_core::{CursorShape, input::Key};

    use crate::state::{POPUP_GRAB_SERIAL_MAX_AGE, is_popup_grab_serial_fresh};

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

    #[test]
    fn popup_grab_serial_freshness_enforces_age_and_single_use() {
        assert!(is_popup_grab_serial_fresh(Duration::from_millis(0), false));
        assert!(is_popup_grab_serial_fresh(POPUP_GRAB_SERIAL_MAX_AGE, false));
        assert!(!is_popup_grab_serial_fresh(
            POPUP_GRAB_SERIAL_MAX_AGE + Duration::from_millis(1),
            false
        ));
        assert!(!is_popup_grab_serial_fresh(Duration::from_millis(10), true));
    }

    #[test]
    fn touch_tracks_primary_point_and_ignores_secondary_fingers() {
        let mut active = None;
        let down1 = step_touch_down(&mut active, 7, 0, (12.0, 24.0), Modifiers::NONE, 1000);
        assert!(matches!(
            down1,
            Some(PendingEvent::Surface {
                window_id: 7,
                event: SurfaceEventData::PointerDown {
                    x: 12.0,
                    y: 24.0,
                    button: MouseButton::Primary,
                    pointer_kind: PointerKind::Touch,
                    ..
                }
            })
        ));
        assert!(step_touch_down(&mut active, 7, 1, (50.0, 60.0), Modifiers::NONE, 1010).is_none());
        assert!(step_touch_motion(&mut active, 1, (55.0, 65.0), Modifiers::NONE, 1020).is_none());

        let mv = step_touch_motion(&mut active, 0, (20.0, 30.0), Modifiers::SHIFT, 1030);
        assert!(matches!(
            mv,
            Some(PendingEvent::Surface {
                window_id: 7,
                event: SurfaceEventData::PointerMove {
                    x: 20.0,
                    y: 30.0,
                    pointer_kind: PointerKind::Touch,
                    ..
                }
            })
        ));

        let up = step_touch_up(&mut active, 0, Modifiers::NONE, 1040);
        assert!(matches!(
            up,
            Some(PendingEvent::Surface {
                window_id: 7,
                event: SurfaceEventData::PointerUp {
                    x: 20.0,
                    y: 30.0,
                    button: MouseButton::Primary,
                    pointer_kind: PointerKind::Touch,
                    ..
                }
            })
        ));
        assert!(active.is_none());

        let _ = step_touch_down(&mut active, 7, 2, (5.0, 6.0), Modifiers::NONE, 2000);
        let cancel = step_touch_cancel(&mut active, Modifiers::NONE);
        assert!(matches!(
            cancel,
            Some(PendingEvent::Surface {
                window_id: 7,
                event: SurfaceEventData::PointerCancel {
                    x: 5.0,
                    y: 6.0,
                    pointer_kind: PointerKind::Touch,
                    ..
                }
            })
        ));
        assert!(active.is_none());
    }
}
