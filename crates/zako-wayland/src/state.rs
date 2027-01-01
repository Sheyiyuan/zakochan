//! Central SCTK protocol state and handler implementations.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use calloop::LoopHandle;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    data_device_manager::DataDeviceManagerState,
    delegate_compositor, delegate_data_device, delegate_keyboard, delegate_layer, delegate_output,
    delegate_pointer, delegate_primary_selection, delegate_registry, delegate_seat, delegate_shm,
    delegate_simple, delegate_touch, delegate_xdg_popup, delegate_xdg_shell, delegate_xdg_window,
    output::{OutputHandler, OutputState},
    primary_selection::PrimarySelectionManagerState,
    registry::{ProvidesRegistryState, RegistryState, SimpleGlobal},
    registry_handlers,
    seat::SeatState,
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
    Connection, QueueHandle,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface, wl_touch},
};
use wayland_protocols::{
    wp::{
        cursor_shape::v1::client::{
            wp_cursor_shape_device_v1::WpCursorShapeDeviceV1,
            wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
        },
        fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        relative_pointer::zv1::client::{
            zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
            zwp_relative_pointer_v1::ZwpRelativePointerV1,
        },
        text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3,
        viewporter::client::wp_viewporter::WpViewporter,
    },
    xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1,
};
use zako_core::{CursorShape, Modifiers, geometry::scale_changed, input::MouseButton};

#[cfg(feature = "tray")]
use crate::{TrayChannelMsg, TrayHandle};
use crate::{
    AppEvent, PendingEvent, SurfaceEventData, WindowEvent,
    activation::PendingActivation,
    clipboard::ClipboardState,
    cursor::FallbackCursorState,
    ime::ImeState,
    layer_geometry::layer_global_origin_from_margins,
    output::collect_output_entries,
    window::{ManagedWindow, WindowRole},
};

/// Maximum age for an implicit-grab serial passed to `xdg_popup.grab()`.
pub const POPUP_GRAB_SERIAL_MAX_AGE: Duration = Duration::from_millis(500);

/// Pure helper checking whether an interaction serial is fresh and unconsumed
/// for `xdg_popup.grab()`.
pub fn is_popup_grab_serial_fresh(age: Duration, consumed: bool) -> bool {
    !consumed && age <= POPUP_GRAB_SERIAL_MAX_AGE
}

/// Latest user interaction serial recorded across pointer, keyboard, and touch
/// events for safe, single-use `xdg_popup.grab(seat, serial)`.
#[derive(Debug, Clone)]
pub struct InteractionSerial {
    pub seat: wl_seat::WlSeat,
    pub serial: u32,
    pub at: Instant,
    pub consumed: bool,
}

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

#[derive(Debug, Clone, Copy)]
pub struct ActiveTouchState {
    pub id: i32,
    pub window_id: u64,
    pub pos: (f64, f64),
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
    pub activation_state: Option<SimpleGlobal<XdgActivationV1, 1>>,
    pub data_device_mgr: Option<DataDeviceManagerState>,
    pub primary_selection_mgr: Option<PrimarySelectionManagerState>,
    pub text_input_mgr: Option<SimpleGlobal<ZwpTextInputManagerV3, 1>>,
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
    pub touch: Option<wl_touch::WlTouch>,
    pub touch_seat: Option<wl_seat::WlSeat>,
    pub relative_pointer: Option<ZwpRelativePointerV1>,
    pub cursor_shape_device: Option<WpCursorShapeDeviceV1>,
    pub fallback_cursor: FallbackCursorState,

    pub modifiers: Modifiers,
    pub pointer_left_pressed: bool,
    pub last_pointer_pos: (f64, f64),
    pub pointer_enter_serial: Option<u32>,
    pub last_pointer_press_serial: Option<u32>,
    pub last_input_serial: u32,
    pub last_interaction: Option<InteractionSerial>,
    /// Read-only copy of the latest `(wl_seat, serial)` across pointer press/release,
    /// keyboard press/release, and touch down, preserved independently of
    /// single-use `xdg_popup.grab()` serial consumption.
    pub last_activation_serial: Option<(wl_seat::WlSeat, u32)>,
    pub pointer_window_id: Option<u64>,
    pub active_touch: Option<ActiveTouchState>,
    pub current_cursor_shape: Option<(u64, CursorShape)>,
    /// Window currently holding `wl_keyboard` enter focus (strictly maintained
    /// by `wl_keyboard::enter/leave` and keyboard teardown).
    pub keyboard_focus_window_id: Option<u64>,
    /// Logical focused/activated window tracked across `wl_keyboard` and
    /// `xdg_toplevel::ACTIVATED`.
    pub focused_window_id: Option<u64>,
    pub last_click: Option<LastClickState>,

    pub ime: ImeState,
    pub clipboard: ClipboardState,

    pub app_id: String,
    pub activation_token: Option<String>,
    pub next_activation_request_id: u64,
    pub pending_activation_requests: HashMap<u64, PendingActivation>,
    pub is_dark: bool,
    pub initial_outputs_seen: bool,

    pub windows: HashMap<u64, ManagedWindow>,
    pub next_window_id: u64,

    #[cfg(feature = "tray")]
    pub trays: HashMap<u64, TrayHandle>,
    #[cfg(feature = "tray")]
    pub next_tray_id: u64,
    #[cfg(feature = "tray")]
    pub tray_tx: calloop::channel::Sender<TrayChannelMsg>,

    pub pending_events: VecDeque<PendingEvent>,
    pub quit_pending: bool,
    pub exited: bool,
}

impl WaylandState {
    pub fn push_event(&mut self, ev: PendingEvent) {
        self.pending_events.push_back(ev);
    }

    pub fn record_interaction_serial(&mut self, seat: Option<&wl_seat::WlSeat>, serial: u32) {
        self.last_input_serial = serial;
        if let Some(seat) = seat {
            self.last_activation_serial = Some((seat.clone(), serial));
            self.last_interaction = Some(InteractionSerial {
                seat: seat.clone(),
                serial,
                at: Instant::now(),
                consumed: false,
            });
        }
    }

    /// Consume the most recent interaction serial for `xdg_popup.grab()` if it
    /// is still fresh (`<= 500ms`) and unconsumed.
    pub fn take_fresh_popup_grab(&mut self) -> Option<(wl_seat::WlSeat, u32)> {
        let entry = self.last_interaction.as_mut()?;
        if is_popup_grab_serial_fresh(entry.at.elapsed(), entry.consumed) {
            entry.consumed = true;
            Some((entry.seat.clone(), entry.serial))
        } else {
            None
        }
    }

    pub fn window_id_for_surface(&self, surface: &wl_surface::WlSurface) -> Option<u64> {
        self.windows
            .values()
            .find(|w| w.matches_surface(surface))
            .map(|w| w.id)
    }

    /// Edge-triggered focus/blur synchronization shared by `wl_keyboard` and
    /// `xdg_toplevel` `ACTIVATED` state changes so events are never duplicated.
    pub fn apply_window_focus_change(&mut self, win_id: u64, focused: bool) {
        if focused {
            if self.focused_window_id == Some(win_id)
                && self.windows.get(&win_id).is_some_and(|w| w.focused)
            {
                return;
            }
            if let Some(prev_id) = self.focused_window_id.replace(win_id)
                && prev_id != win_id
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
            if let Some(win) = self.windows.get_mut(&win_id)
                && !win.focused
            {
                win.focused = true;
                self.push_event(PendingEvent::Window {
                    window_id: win_id,
                    event: WindowEvent::Focused,
                });
                self.push_event(PendingEvent::Surface {
                    window_id: win_id,
                    event: SurfaceEventData::Focus,
                });
            }
        } else {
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

    pub(crate) fn maybe_emit_scale_resize(&mut self, window_id: u64) {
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
            win.surface.sync_viewport_scale(surface);
        }
        if self.pointer_window_id == Some(win_id) {
            self.apply_cursor_for_window(win_id, true);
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
            win.surface.sync_viewport_scale(surface);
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
        let mut activated_edge: Option<bool> = None;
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
                let is_act = configure.is_activated();
                if x.activated != is_act {
                    x.activated = is_act;
                    activated_edge = Some(is_act);
                }
            }

            if first_configure {
                win.apply_input_region(&self.compositor_state);
                if win.needs_renew_on_map {
                    win.needs_renew_on_map = false;
                    emit_renew = win.surface.pending_frame.is_none();
                }
            }
            win.surface.sync_viewport_scale(surface);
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
        if let Some(is_act) = activated_edge {
            self.apply_window_focus_change(win_id, is_act);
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

delegate_compositor!(WaylandState);
delegate_output!(WaylandState);
delegate_shm!(WaylandState);
delegate_seat!(WaylandState);
delegate_keyboard!(WaylandState);
delegate_pointer!(WaylandState);
delegate_touch!(WaylandState);
delegate_layer!(WaylandState);
delegate_xdg_shell!(WaylandState);
delegate_xdg_window!(WaylandState);
delegate_xdg_popup!(WaylandState);
delegate_data_device!(WaylandState);
delegate_primary_selection!(WaylandState);
delegate_registry!(WaylandState);

delegate_simple!(WaylandState, XdgActivationV1, 1);
delegate_simple!(WaylandState, WpViewporter, 1);
delegate_simple!(WaylandState, WpFractionalScaleManagerV1, 1);
delegate_simple!(WaylandState, ZwpRelativePointerManagerV1, 1);
delegate_simple!(WaylandState, WpCursorShapeManagerV1, 1);
delegate_simple!(WaylandState, ZwpTextInputManagerV3, 1);

impl ProvidesRegistryState for WaylandState {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}
