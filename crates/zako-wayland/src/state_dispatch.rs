//! Auxiliary Wayland `Dispatch` implementations for relative pointer, drag
//! sync barriers, cursor shape, viewporter, and fractional scale protocols.

use wayland_client::{Connection, Dispatch, QueueHandle, protocol::wl_callback};
use wayland_protocols::wp::{
    cursor_shape::v1::client::wp_cursor_shape_device_v1::{self, WpCursorShapeDeviceV1},
    fractional_scale::v1::client::wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    relative_pointer::zv1::client::zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
    viewporter::client::wp_viewport::{self, WpViewport},
};
use zako_core::geometry::fractional_scale_from_wp;

use crate::{
    state::{DragSyncCallback, WaylandState},
    window::WindowRole,
};

impl Dispatch<ZwpRelativePointerV1, ()> for WaylandState {
    fn event(
        state: &mut Self,
        _proxy: &ZwpRelativePointerV1,
        event: zwp_relative_pointer_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let zwp_relative_pointer_v1::Event::RelativeMotion { dx, dy, .. } = event {
            for win in state.windows.values_mut() {
                if let WindowRole::Layer(l) = &mut win.role
                    && l.dragging
                {
                    l.pending_drag_dx += dx;
                    l.pending_drag_dy += dy;
                    break;
                }
            }
        }
    }
}

impl Dispatch<wl_callback::WlCallback, DragSyncCallback> for WaylandState {
    fn event(
        state: &mut Self,
        _proxy: &wl_callback::WlCallback,
        event: wl_callback::Event,
        data: &DragSyncCallback,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_callback::Event::Done { .. })
            && let Some(win) = state.windows.get_mut(&data.window_id)
            && let WindowRole::Layer(l) = &mut win.role
            && l.drag_gen == data.drag_gen
        {
            l.fallback_sync_pending = false;
        }
    }
}

impl Dispatch<WpCursorShapeDeviceV1, ()> for WaylandState {
    fn event(
        _state: &mut Self,
        _proxy: &WpCursorShapeDeviceV1,
        _event: wp_cursor_shape_device_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WpViewport, ()> for WaylandState {
    fn event(
        _state: &mut Self,
        _proxy: &WpViewport,
        _event: wp_viewport::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WpFractionalScaleV1, u64> for WaylandState {
    fn event(
        state: &mut Self,
        proxy: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        window_id: &u64,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let wp_fractional_scale_v1::Event::PreferredScale { scale } = event else {
            return;
        };
        let Some(new_scale) = fractional_scale_from_wp(scale) else {
            return;
        };
        if let Some(win) = state.windows.get_mut(window_id) {
            if win.surface.fractional_scale_obj.as_ref() != Some(proxy) {
                return;
            }
            win.surface.fractional_scale = Some(new_scale);
        } else {
            return;
        }
        state.maybe_emit_scale_resize(*window_id);
    }
}
