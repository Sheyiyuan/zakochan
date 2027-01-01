//! `SeatHandler` implementation coordinating keyboard, pointer, touch,
//! `zwp_text_input_v3`, and Wayland clipboard/primary-selection devices.

use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use wayland_client::{Connection, QueueHandle, protocol::wl_seat};
use zako_core::input::PointerKind;

use crate::{PendingEvent, SurfaceEventData, input::step_touch_cancel, state::WaylandState};

impl SeatHandler for WaylandState {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.bind_clipboard_for_seat(&seat);
        self.bind_text_input_for_seat(&seat, false);
    }

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        self.bind_clipboard_for_seat(&seat);

        if capability == Capability::Keyboard
            && self.keyboard.is_none()
            && let Ok(kbd) = self.seat_state.get_keyboard_with_repeat(
                qh,
                &seat,
                None,
                self.loop_handle.clone(),
                Box::new(|state, _wl_kbd, event| {
                    state.handle_key_press_or_repeat(&event, true);
                }),
            )
        {
            self.keyboard_seat = Some(seat.clone());
            self.keyboard = Some(kbd);
            self.bind_text_input_for_seat(&seat, true);
        }

        if capability == Capability::Pointer
            && self.pointer.is_none()
            && let Ok(pointer) = self.seat_state.get_pointer(qh, &seat)
        {
            if let Some(mgr) = self
                .relative_pointer_mgr
                .as_ref()
                .and_then(|g| g.get().ok())
            {
                self.relative_pointer = Some(mgr.get_relative_pointer(&pointer, qh, ()));
            }
            if let Some(mgr) = self.cursor_shape_mgr.as_ref().and_then(|g| g.get().ok()) {
                self.cursor_shape_device = Some(mgr.get_pointer(&pointer, qh, ()));
            }
            self.pointer_seat = Some(seat.clone());
            self.pointer = Some(pointer);
        }

        if capability == Capability::Touch
            && self.touch.is_none()
            && let Ok(touch) = self.seat_state.get_touch(qh, &seat)
        {
            self.touch_seat = Some(seat);
            self.touch = Some(touch);
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard && self.keyboard_seat.as_ref() == Some(&seat) {
            self.release_keyboard_resources(&seat);
        }
        if capability == Capability::Pointer && self.pointer_seat.as_ref() == Some(&seat) {
            self.release_pointer_resources();
        }
        if capability == Capability::Touch && self.touch_seat.as_ref() == Some(&seat) {
            self.release_touch_resources();
        }
    }

    fn remove_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        if self.keyboard_seat.as_ref() == Some(&seat) {
            self.release_keyboard_resources(&seat);
        } else {
            self.unbind_text_input_for_seat(&seat);
        }
        if self.pointer_seat.as_ref() == Some(&seat) {
            self.release_pointer_resources();
        }
        if self.touch_seat.as_ref() == Some(&seat) {
            self.release_touch_resources();
        }
        if self
            .last_activation_serial
            .as_ref()
            .is_some_and(|(s, _)| s == &seat)
        {
            self.last_activation_serial = None;
        }
        if self
            .last_interaction
            .as_ref()
            .is_some_and(|i| i.seat == seat)
        {
            self.last_interaction = None;
        }
        self.unbind_clipboard_for_seat(&seat);
    }
}

impl WaylandState {
    fn release_keyboard_resources(&mut self, seat: &wl_seat::WlSeat) {
        self.keyboard_seat = None;
        self.keyboard_focus_window_id = None;
        if let Some(kbd) = self.keyboard.take() {
            kbd.release();
        }
        self.unbind_text_input_for_seat(seat);
    }

    fn release_pointer_resources(&mut self) {
        if self.pointer_left_pressed
            && let Some(win_id) = self.pointer_window_id
        {
            let (x, y) = self.last_pointer_pos;
            self.push_event(PendingEvent::Surface {
                window_id: win_id,
                event: SurfaceEventData::PointerCancel {
                    x,
                    y,
                    mods: self.modifiers,
                    pointer_kind: PointerKind::Mouse,
                    time_seconds: 0.0,
                },
            });
        }
        self.pointer_seat = None;
        self.pointer_left_pressed = false;
        self.finish_all_layer_drags();
        if let Some(csd) = self.cursor_shape_device.take() {
            csd.destroy();
        }
        if let Some(rp) = self.relative_pointer.take() {
            rp.destroy();
        }
        self.pointer_enter_serial = None;
        self.pointer_window_id = None;
        self.current_cursor_shape = None;
        if let Some(ptr) = self.pointer.take() {
            ptr.release();
        }
    }

    fn release_touch_resources(&mut self) {
        if let Some(ev) = step_touch_cancel(&mut self.active_touch, self.modifiers) {
            self.push_event(ev);
        }
        self.touch_seat = None;
        if let Some(touch) = self.touch.take() {
            touch.release();
        }
    }
}
