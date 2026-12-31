//! Central SCTK protocol state and `Dispatch` / handler implementations.

use std::collections::{HashMap, VecDeque};
use std::time::Instant;

use calloop::LoopHandle;
use smithay_client_toolkit::{
    activation::{ActivationHandler, ActivationState, RequestData},
    compositor::{CompositorHandler, CompositorState},
    delegate_activation, delegate_compositor, delegate_keyboard, delegate_layer, delegate_output,
    delegate_pointer, delegate_registry, delegate_seat, delegate_shm, delegate_simple,
    delegate_xdg_shell, delegate_xdg_window,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState, SimpleGlobal},
    registry_handlers,
    seat::{Capability, SeatHandler, SeatState},
    shell::{
        WaylandSurface,
        wlr_layer::{LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
        xdg::{
            XdgShell,
            window::{Window as XdgWindow, WindowConfigure, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler},
};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    protocol::{wl_callback, wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface},
};
use wayland_protocols::wp::{
    cursor_shape::v1::client::{
        wp_cursor_shape_device_v1::{self, WpCursorShapeDeviceV1},
        wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
    },
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    relative_pointer::zv1::client::{
        zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
        zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
    },
    viewporter::client::{
        wp_viewport::{self, WpViewport},
        wp_viewporter::WpViewporter,
    },
};
use zako_core::{
    CursorShape, Modifiers,
    geometry::{fractional_scale_from_wp, scale_changed},
    input::MouseButton,
};

use crate::{
    AppEvent, PendingEvent, SurfaceEventData, WindowEvent,
    layer_geometry::layer_global_origin_from_margins,
    output::collect_output_entries,
    tray::{TrayChannelMsg, TrayHandle},
    window::{ManagedWindow, WindowRole},
};

/// Marker user-data for `wl_display.sync()` barrier used by the fallback layer drag path.
#[derive(Debug, Clone, Copy)]
pub struct DragSyncCallback {
    pub window_id: u64,
    pub drag_gen: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct LastClickState {
    pub window_id: u64,
    pub button: MouseButton,
    pub at: Instant,
    pub pos: (f64, f64),
    pub clicks: u32,
}

/// All mutable main-thread Wayland protocol state driven by `calloop`.
pub struct WaylandState {
    pub conn: Connection,
    pub registry_state: RegistryState,
    pub seat_state: SeatState,
    pub output_state: OutputState,
    pub compositor_state: CompositorState,
    pub shm: Shm,
    pub layer_shell: Option<LayerShell>,
    pub xdg_shell: Option<XdgShell>,
    pub activation_state: Option<ActivationState>,
    pub viewporter: Option<SimpleGlobal<WpViewporter, 1>>,
    pub fractional_scale_mgr: Option<SimpleGlobal<WpFractionalScaleManagerV1, 1>>,
    pub relative_pointer_mgr: Option<SimpleGlobal<ZwpRelativePointerManagerV1, 1>>,
    pub cursor_shape_mgr: Option<SimpleGlobal<WpCursorShapeManagerV1, 1>>,

    pub qh: QueueHandle<Self>,
    pub loop_handle: LoopHandle<'static, Self>,

    pub keyboard: Option<wl_keyboard::WlKeyboard>,
    pub keyboard_seat: Option<wl_seat::WlSeat>,
    pub pointer: Option<wl_pointer::WlPointer>,
    pub pointer_seat: Option<wl_seat::WlSeat>,
    pub relative_pointer: Option<ZwpRelativePointerV1>,
    pub cursor_shape_device: Option<WpCursorShapeDeviceV1>,

    pub modifiers: Modifiers,
    pub pointer_left_pressed: bool,
    pub pointer_enter_serial: Option<u32>,
    pub last_pointer_press_serial: Option<u32>,
    pub pointer_window_id: Option<u64>,
    pub current_cursor_shape: Option<(u64, CursorShape)>,
    pub focused_window_id: Option<u64>,
    pub last_click: Option<LastClickState>,

    pub app_id: String,
    pub activation_token: Option<String>,
    pub is_dark: bool,
    pub initial_outputs_seen: bool,

    pub windows: HashMap<u64, ManagedWindow>,
    pub next_window_id: u64,

    pub trays: HashMap<u64, TrayHandle>,
    pub next_tray_id: u64,
    pub tray_tx: calloop::channel::Sender<TrayChannelMsg>,

    pub pending_events: VecDeque<PendingEvent>,
    pub quit_pending: bool,
    pub exited: bool,
}

impl WaylandState {
    pub fn push_event(&mut self, ev: PendingEvent) {
        self.pending_events.push_back(ev);
    }

    pub fn window_id_for_surface(&self, surface: &wl_surface::WlSurface) -> Option<u64> {
        self.windows
            .values()
            .find(|w| w.matches_surface(surface))
            .map(|w| w.id)
    }

    pub fn flush_pending_surface_frames(&mut self) {
        let ids: Vec<u64> = self
            .windows
            .values()
            .filter(|w| w.surface.configured && w.surface.pending_frame.is_some())
            .map(|w| w.id)
            .collect();
        for win_id in ids {
            if let Some(win) = self.windows.get_mut(&win_id)
                && let Some(wl_surf) = win.wl_surface().cloned()
            {
                win.surface.flush_pending_frame(&wl_surf, &self.shm, &self.qh);
            }
        }
    }

    fn maybe_emit_scale_resize(&mut self, window_id: u64) {
        let emit = self.windows.get_mut(&window_id).and_then(|win| {
            let eff = win.surface.effective_scale();
            if scale_changed(win.surface.last_reported_scale, eff) {
                win.surface.last_reported_scale = eff;
                Some(win.surface.metrics())
            } else {
                None
            }
        });
        if let Some(m) = emit {
            self.push_event(PendingEvent::Surface {
                window_id,
                event: SurfaceEventData::Resize {
                    width: m.logical_width,
                    height: m.logical_height,
                    scale: m.scale,
                    refresh_hz: m.refresh_hz,
                },
            });
        }
    }
}

impl CompositorHandler for WaylandState {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        let Some(win_id) = self.window_id_for_surface(surface) else {
            return;
        };
        if let Some(win) = self.windows.get_mut(&win_id) {
            win.surface.integer_scale = new_factor.max(1);
        }
        self.maybe_emit_scale_resize(win_id);
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        time: u32,
    ) {
        let Some(win_id) = self.window_id_for_surface(surface) else {
            return;
        };
        if let Some(win) = self.windows.get_mut(&win_id) {
            win.surface.frame_pending = false;
            win.surface.flush_pending_frame(surface, &self.shm, &self.qh);
        }
        self.push_event(PendingEvent::Surface {
            window_id: win_id,
            event: SurfaceEventData::Frame {
                time_seconds: f64::from(time) / 1000.0,
            },
        });
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        output: &wl_output::WlOutput,
    ) {
        let Some(win_id) = self.window_id_for_surface(surface) else {
            return;
        };
        let refresh = self.output_state.info(output).and_then(|info| {
            info.modes
                .iter()
                .find(|m| m.current && m.refresh_rate > 0)
                .map(|m| f64::from(m.refresh_rate) / 1000.0)
        });
        if let Some(win) = self.windows.get_mut(&win_id) {
            if let Some(hz) = refresh {
                win.surface.refresh_hz = hz;
            }
            if let WindowRole::Layer(l) = &mut win.role
                && l.output.is_none()
            {
                l.output = Some(output.clone());
            }
        }
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for WaylandState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        if self.initial_outputs_seen {
            self.push_event(PendingEvent::App(AppEvent::DisplaysChanged));
        }
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        if self.initial_outputs_seen {
            self.push_event(PendingEvent::App(AppEvent::DisplaysChanged));
        }
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        for win in self.windows.values_mut() {
            if let WindowRole::Layer(l) = &mut win.role
                && l.output.as_ref() == Some(&output)
            {
                l.output = None;
            }
        }
        if self.initial_outputs_seen {
            self.push_event(PendingEvent::App(AppEvent::DisplaysChanged));
        }
    }
}

impl ShmHandler for WaylandState {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl LayerShellHandler for WaylandState {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, layer: &LayerSurface) {
        let Some(win_id) = self.window_id_for_surface(layer.wl_surface()) else {
            return;
        };
        self.close_window_confirmed(win_id);
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        let surface = layer.wl_surface();
        let Some(win_id) = self.window_id_for_surface(surface) else {
            return;
        };
        let entries = collect_output_entries(&self.output_state);
        let mut emit_resize = None;
        let mut emit_renew = false;
        if let Some(win) = self.windows.get_mut(&win_id) {
            let first_configure = !win.surface.configured;
            win.surface.configured = true;

            let old_w = win.surface.logical_width;
            let old_h = win.surface.logical_height;
            if configure.new_size.0 > 0 {
                win.surface.logical_width = configure.new_size.0;
                win.bounds.width = configure.new_size.0 as i32;
            }
            if configure.new_size.1 > 0 {
                win.surface.logical_height = configure.new_size.1;
                win.bounds.height = configure.new_size.1 as i32;
            }

            let size_changed =
                old_w != win.surface.logical_width || old_h != win.surface.logical_height;
            if size_changed
                && let WindowRole::Layer(l) = &win.role
                && let Some(mon) = l
                    .output
                    .as_ref()
                    .and_then(|o| entries.iter().find(|e| &e.output == o))
                    .or_else(|| entries.first())
            {
                let (gx, gy) = layer_global_origin_from_margins(
                    l.anchors,
                    mon.display.bounds,
                    l.margins,
                    win.bounds.width,
                    win.bounds.height,
                );
                win.bounds.x = gx;
                win.bounds.y = gy;
            }

            if first_configure {
                win.apply_input_region(&self.compositor_state);
                if win.needs_renew_on_map {
                    win.needs_renew_on_map = false;
                    emit_renew = win.surface.pending_frame.is_none();
                }
            }
            win.surface.flush_pending_frame(surface, &self.shm, qh);
            win.surface.flush_pending_frame_request(surface, qh);

            if first_configure || size_changed {
                win.surface.last_reported_scale = win.surface.effective_scale();
                emit_resize = Some((win.bounds, win.surface.metrics()));
            }
        }
        if emit_renew {
            self.push_event(PendingEvent::Surface {
                window_id: win_id,
                event: SurfaceEventData::Renew,
            });
        }
        if let Some((bounds, metrics)) = emit_resize {
            self.push_event(PendingEvent::Window {
                window_id: win_id,
                event: WindowEvent::Resized(bounds),
            });
            self.push_event(PendingEvent::Surface {
                window_id: win_id,
                event: SurfaceEventData::Resize {
                    width: metrics.logical_width,
                    height: metrics.logical_height,
                    scale: metrics.scale,
                    refresh_hz: metrics.refresh_hz,
                },
            });
        }
    }
}

impl WindowHandler for WaylandState {
    fn request_close(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, window: &XdgWindow) {
        let Some(win_id) = self.window_id_for_surface(window.wl_surface()) else {
            return;
        };
        self.push_event(PendingEvent::Window {
            window_id: win_id,
            event: WindowEvent::ShouldClose,
        });
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        window: &XdgWindow,
        configure: WindowConfigure,
        _serial: u32,
    ) {
        let surface = window.wl_surface();
        let Some(win_id) = self.window_id_for_surface(surface) else {
            return;
        };
        let mut emit_resize = None;
        let mut emit_renew = false;
        let mut state_events: Vec<WindowEvent> = Vec::new();
        if let Some(win) = self.windows.get_mut(&win_id) {
            let first_configure = !win.surface.configured;
            win.surface.configured = true;

            let old_w = win.surface.logical_width;
            let old_h = win.surface.logical_height;
            if let Some(w) = configure.new_size.0 {
                win.surface.logical_width = w.get();
                win.bounds.width = w.get() as i32;
            }
            if let Some(h) = configure.new_size.1 {
                win.surface.logical_height = h.get();
                win.bounds.height = h.get() as i32;
            }

            if let WindowRole::Xdg(x) = &mut win.role {
                let is_max = configure.is_maximized();
                if x.maximized != is_max {
                    x.maximized = is_max;
                    state_events.push(if is_max {
                        WindowEvent::Maximized
                    } else {
                        WindowEvent::Unmaximized
                    });
                }
                let is_fs = configure.is_fullscreen();
                if x.fullscreen != is_fs {
                    x.fullscreen = is_fs;
                    state_events.push(if is_fs {
                        WindowEvent::EnteredFullscreen
                    } else {
                        WindowEvent::LeftFullscreen
                    });
                }
            }

            if first_configure {
                win.apply_input_region(&self.compositor_state);
                if win.needs_renew_on_map {
                    win.needs_renew_on_map = false;
                    emit_renew = win.surface.pending_frame.is_none();
                }
            }
            win.surface.flush_pending_frame(surface, &self.shm, qh);
            win.surface.flush_pending_frame_request(surface, qh);

            let size_changed =
                old_w != win.surface.logical_width || old_h != win.surface.logical_height;
            if first_configure || size_changed {
                win.surface.last_reported_scale = win.surface.effective_scale();
                emit_resize = Some((win.bounds, win.surface.metrics()));
            }
        }
        if emit_renew {
            self.push_event(PendingEvent::Surface {
                window_id: win_id,
                event: SurfaceEventData::Renew,
            });
        }
        for ev in state_events {
            self.push_event(PendingEvent::Window {
                window_id: win_id,
                event: ev,
            });
        }
        if let Some((bounds, metrics)) = emit_resize {
            self.push_event(PendingEvent::Window {
                window_id: win_id,
                event: WindowEvent::Resized(bounds),
            });
            self.push_event(PendingEvent::Surface {
                window_id: win_id,
                event: SurfaceEventData::Resize {
                    width: metrics.logical_width,
                    height: metrics.logical_height,
                    scale: metrics.scale,
                    refresh_hz: metrics.refresh_hz,
                },
            });
        }
    }
}

impl SeatHandler for WaylandState {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _seat: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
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
            self.pointer_seat = Some(seat);
            self.pointer = Some(pointer);
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard
            && self.keyboard_seat.as_ref() == Some(&seat)
        {
            self.keyboard_seat = None;
            if let Some(kbd) = self.keyboard.take() {
                kbd.release();
            }
        }
        if capability == Capability::Pointer
            && self.pointer_seat.as_ref() == Some(&seat)
        {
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
    }

    fn remove_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        if self.keyboard_seat.as_ref() == Some(&seat) {
            self.keyboard_seat = None;
            if let Some(kbd) = self.keyboard.take() {
                kbd.release();
            }
        }
        if self.pointer_seat.as_ref() == Some(&seat) {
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
    }
}

impl ActivationHandler for WaylandState {
    type RequestData = RequestData;

    fn new_token(&mut self, token: String, _data: &Self::RequestData) {
        self.activation_token = Some(token);
    }
}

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

delegate_compositor!(WaylandState);
delegate_output!(WaylandState);
delegate_shm!(WaylandState);
delegate_seat!(WaylandState);
delegate_keyboard!(WaylandState);
delegate_pointer!(WaylandState);
delegate_layer!(WaylandState);
delegate_xdg_shell!(WaylandState);
delegate_xdg_window!(WaylandState);
delegate_activation!(WaylandState);
delegate_registry!(WaylandState);

delegate_simple!(WaylandState, WpViewporter, 1);
delegate_simple!(WaylandState, WpFractionalScaleManagerV1, 1);
delegate_simple!(WaylandState, ZwpRelativePointerManagerV1, 1);
delegate_simple!(WaylandState, WpCursorShapeManagerV1, 1);

impl ProvidesRegistryState for WaylandState {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}
