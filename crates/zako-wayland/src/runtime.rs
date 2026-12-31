//! Main `calloop` + Wayland runtime and lock-free cross-thread [`ControlHandle`].

use std::collections::{HashMap, VecDeque};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use calloop::{EventLoop, LoopSignal, channel::Event as ChannelEvent, ping};
use calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::{
    activation::ActivationState,
    compositor::CompositorState,
    data_device_manager::DataDeviceManagerState,
    output::OutputState,
    primary_selection::PrimarySelectionManagerState,
    registry::{RegistryState, SimpleGlobal},
    seat::SeatState,
    shell::{wlr_layer::LayerShell, xdg::XdgShell},
    shm::Shm,
};
use wayland_client::{Connection, globals::registry_queue_init};
use wayland_protocols::wp::{
    cursor_shape::v1::client::wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
    fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    relative_pointer::zv1::client::zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
    text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    viewporter::client::wp_viewporter::WpViewporter,
};
use zako_core::{CursorShape, DisplayInfo, InputRegion, Modifiers, Rect, Size};

use crate::{
    AppEvent, NativeHandles, PendingEvent, PixelFormat, ResizeEdge, RuntimeConfig, SurfaceMetrics,
    TextInputParams, TrayCreateParams, WaylandError, WindowCreateParams,
    clipboard::ClipboardState,
    cursor::FallbackCursorState,
    ime::ImeState,
    output::collect_displays,
    portal::PortalWorker,
    state::WaylandState,
    surface::ShmSurfaceState,
    theme,
    tray::{TrayChannelMsg, TrayHandle},
};

/// Thread-safe, lock-free handle for signaling, waking, and quitting a
/// [`WaylandRuntime`] from any thread without touching `RefCell`.
#[derive(Clone)]
pub struct ControlHandle {
    dispatch_ping: ping::Ping,
    loop_signal: LoopSignal,
    quit_requested: Arc<AtomicBool>,
}

impl ControlHandle {
    /// Schedule a coalesced `AppEvent::Dispatch` on the main thread.
    pub fn signal(&self) {
        self.dispatch_ping.ping();
    }

    /// Wake a blocking `step()` call immediately.
    pub fn wake(&self) {
        self.loop_signal.wakeup();
    }

    /// Request the event loop to quit (`QuitRequested` will be evaluated on the main thread).
    pub fn request_quit(&self) {
        self.quit_requested.store(true, Ordering::Release);
        self.loop_signal.wakeup();
    }
}

/// Main-thread Wayland runtime combining `calloop`, SCTK, `ksni`, and `ashpd`.
pub struct WaylandRuntime {
    event_loop: EventLoop<'static, WaylandState>,
    pub(crate) state: WaylandState,
    portal_worker: Arc<PortalWorker>,
    theme_watcher: theme::ThemeWatcherHandle,
    quit_requested: Arc<AtomicBool>,
    ready_emitted: bool,
}

impl WaylandRuntime {
    /// Connect to Wayland, bind globals, perform the initial roundtrip, and
    /// return `(runtime, control_handle)`.
    pub fn new(config: RuntimeConfig) -> Result<(Self, ControlHandle), WaylandError> {
        let conn = Connection::connect_to_env()
            .map_err(|err| WaylandError::Backend(format!("Wayland connect failed: {err}")))?;
        let (globals, mut event_queue) = registry_queue_init::<WaylandState>(&conn)
            .map_err(|err| WaylandError::Backend(format!("Wayland registry init failed: {err}")))?;
        let qh = event_queue.handle();

        let compositor_state = CompositorState::bind(&globals, &qh)
            .map_err(|err| WaylandError::Backend(format!("wl_compositor bind failed: {err}")))?;
        let shm = Shm::bind(&globals, &qh)
            .map_err(|err| WaylandError::Backend(format!("wl_shm bind failed: {err}")))?;
        let output_state = OutputState::new(&globals, &qh);
        let seat_state = SeatState::new(&globals, &qh);

        let layer_shell = LayerShell::bind(&globals, &qh).ok();
        let xdg_shell = XdgShell::bind(&globals, &qh).ok();
        let activation_state = ActivationState::bind(&globals, &qh).ok();
        let data_device_mgr = DataDeviceManagerState::bind(&globals, &qh).ok();
        let primary_selection_mgr = PrimarySelectionManagerState::bind(&globals, &qh).ok();
        let text_input_mgr = SimpleGlobal::<ZwpTextInputManagerV3, 1>::bind(&globals, &qh).ok();
        let viewporter = SimpleGlobal::<WpViewporter, 1>::bind(&globals, &qh).ok();
        let fractional_scale_mgr =
            SimpleGlobal::<WpFractionalScaleManagerV1, 1>::bind(&globals, &qh).ok();
        let relative_pointer_mgr =
            SimpleGlobal::<ZwpRelativePointerManagerV1, 1>::bind(&globals, &qh).ok();
        let cursor_shape_mgr =
            SimpleGlobal::<WpCursorShapeManagerV1, 1>::bind(&globals, &qh).ok();

        let event_loop: EventLoop<'static, WaylandState> = EventLoop::try_new()
            .map_err(|err| WaylandError::Backend(format!("calloop init failed: {err}")))?;
        let loop_handle = event_loop.handle();
        let loop_signal = event_loop.get_signal();

        let (dispatch_ping, ping_source) = ping::make_ping()
            .map_err(|err| WaylandError::Backend(format!("calloop ping init failed: {err}")))?;
        let (tray_tx, tray_rx) = calloop::channel::channel::<TrayChannelMsg>();
        let (theme_tx, theme_rx) = calloop::channel::channel::<bool>();

        let portal_worker = Arc::new(PortalWorker::spawn());
        let initial_dark = portal_worker.probe_initial_dark(theme::PORTAL_PROBE_TIMEOUT);

        let mut state = WaylandState {
            conn: conn.clone(),
            registry_state: RegistryState::new(&globals),
            seat_state,
            output_state,
            compositor_state,
            shm,
            layer_shell,
            xdg_shell,
            activation_state,
            data_device_mgr,
            primary_selection_mgr,
            text_input_mgr,
            viewporter,
            fractional_scale_mgr,
            relative_pointer_mgr,
            cursor_shape_mgr,

            qh,
            loop_handle: loop_handle.clone(),

            keyboard: None,
            keyboard_seat: None,
            pointer: None,
            pointer_seat: None,
            touch: None,
            touch_seat: None,
            relative_pointer: None,
            cursor_shape_device: None,
            fallback_cursor: FallbackCursorState::default(),

            modifiers: Modifiers::NONE,
            pointer_left_pressed: false,
            last_pointer_pos: (0.0, 0.0),
            pointer_enter_serial: None,
            last_pointer_press_serial: None,
            last_input_serial: 0,
            last_interaction: None,
            pointer_window_id: None,
            active_touch: None,
            current_cursor_shape: None,
            keyboard_focus_window_id: None,
            focused_window_id: None,
            last_click: None,

            ime: ImeState::default(),
            clipboard: ClipboardState::default(),

            app_id: if config.app_id.is_empty() {
                config.name
            } else {
                config.app_id
            },
            activation_token: None,
            is_dark: initial_dark,
            initial_outputs_seen: false,

            windows: HashMap::new(),
            next_window_id: 1,

            trays: HashMap::new(),
            next_tray_id: 1,
            tray_tx,

            pending_events: VecDeque::new(),
            quit_pending: false,
            exited: false,
        };

        // Ensure initial wl_output and wl_seat globals have advertised their properties.
        event_queue
            .roundtrip(&mut state)
            .map_err(|err| WaylandError::Backend(format!("initial Wayland roundtrip failed: {err}")))?;
        // Bind clipboard and text-input devices for any seats already present before SeatHandler::new_seat.
        let initial_seats: Vec<_> = state.seat_state.seats().collect();
        for seat in &initial_seats {
            state.bind_clipboard_for_seat(seat);
            state.bind_text_input_for_seat(seat, false);
        }
        state.initial_outputs_seen = true;

        WaylandSource::new(conn, event_queue)
            .insert(loop_handle.clone())
            .map_err(|err| WaylandError::Backend(format!("WaylandSource insert failed: {err}")))?;

        loop_handle
            .insert_source(ping_source, |_, _, s| {
                s.push_event(PendingEvent::App(AppEvent::Dispatch));
            })
            .map_err(|err| WaylandError::Backend(format!("ping source insert failed: {err}")))?;

        loop_handle
            .insert_source(tray_rx, |evt, _, s| {
                if let ChannelEvent::Msg(msg) = evt
                    && s.trays.contains_key(&msg.tray_id)
                {
                    s.push_event(PendingEvent::Tray {
                        tray_id: msg.tray_id,
                        event: msg.event,
                    });
                }
            })
            .map_err(|err| WaylandError::Backend(format!("tray channel insert failed: {err}")))?;

        loop_handle
            .insert_source(theme_rx, |evt, _, s| {
                if let ChannelEvent::Msg(is_dark) = evt
                    && s.is_dark != is_dark
                {
                    s.is_dark = is_dark;
                    s.push_event(PendingEvent::App(AppEvent::ThemeChanged { is_dark }));
                }
            })
            .map_err(|err| WaylandError::Backend(format!("theme channel insert failed: {err}")))?;

        // Spawn the portal theme watcher only after roundtrip and all calloop sources succeed.
        let theme_watcher = theme::spawn_theme_watcher(theme_tx);

        let quit_requested = Arc::new(AtomicBool::new(false));
        let control = ControlHandle {
            dispatch_ping,
            loop_signal,
            quit_requested: Arc::clone(&quit_requested),
        };

        Ok((
            Self {
                event_loop,
                state,
                portal_worker,
                theme_watcher,
                quit_requested,
                ready_emitted: false,
            },
            control,
        ))
    }

    /// Queue `AppEvent::Ready` once on first `run()` invocation.
    pub fn ensure_ready_queued(&mut self) {
        if !self.ready_emitted {
            self.ready_emitted = true;
            self.state.exited = false;
            self.state.push_event(PendingEvent::App(AppEvent::Ready));
        }
    }

    pub fn is_exited(&self) -> bool {
        self.state.exited
    }

    /// Check atomic quit request flag and enqueue `AppEvent::QuitRequested` if
    /// not already pending.
    pub fn poll_quit_flag(&mut self) -> bool {
        if self.quit_requested.swap(false, Ordering::AcqRel) && !self.state.quit_pending {
            self.state.quit_pending = true;
            self.state
                .push_event(PendingEvent::App(AppEvent::QuitRequested));
            return true;
        }
        false
    }

    /// Run one `calloop::EventLoop::dispatch` cycle, coalesce layer drags, and
    /// flush the Wayland socket. Does NOT invoke any C callbacks.
    pub fn dispatch_once(&mut self, timeout: Option<Duration>) -> Result<(), WaylandError> {
        self.poll_quit_flag();
        let _ = self.state.conn.flush();
        let effective_timeout = if !self.state.pending_events.is_empty() || self.state.exited {
            Some(Duration::ZERO)
        } else {
            timeout
        };
        self.event_loop
            .dispatch(effective_timeout, &mut self.state)
            .map_err(|err| WaylandError::Backend(format!("event loop dispatch failed: {err}")))?;
        self.poll_quit_flag();
        self.state.flush_layer_drags();
        self.state.flush_pending_surface_frames();
        let _ = self.state.conn.flush();
        Ok(())
    }

    pub fn has_window(&self, window_id: u64) -> bool {
        self.state.windows.contains_key(&window_id)
    }

    pub fn pop_pending_event(&mut self) -> Option<PendingEvent> {
        self.state.pending_events.pop_front()
    }

    pub fn confirm_quit(&mut self) {
        self.state.quit_pending = false;
        self.state.exited = true;
        self.state
            .push_event(PendingEvent::App(AppEvent::Terminating));
    }

    pub fn cancel_quit(&mut self) {
        self.state.quit_pending = false;
    }

    /// Non-blocking Wayland protocol pump (answers `xdg_wm_base::ping` and
    /// flushes socket) without invoking any C/Go callbacks. Safe to call in
    /// short intervals while waiting on a background modal portal dialog.
    pub fn pump_protocol_nonblocking(&mut self) {
        let _ = self.state.conn.flush();
        let _ = self
            .event_loop
            .dispatch(Some(Duration::ZERO), &mut self.state);
        let _ = self.state.conn.flush();
    }

    pub fn flush(&self) {
        let _ = self.state.conn.flush();
    }

    // ── App & Screen Queries ────────────────────────────────────────────────

    pub fn is_dark(&self) -> bool {
        self.state.is_dark
    }

    pub fn set_activation_token(&mut self, token: Option<String>) {
        self.state.activation_token = token;
    }

    pub fn take_activation_token(&mut self) -> Option<String> {
        self.state.activation_token.take()
    }

    pub fn portal_worker(&self) -> Arc<PortalWorker> {
        Arc::clone(&self.portal_worker)
    }

    pub fn displays(&self) -> Vec<DisplayInfo> {
        collect_displays(&self.state.output_state)
    }

    // ── Window Operations ───────────────────────────────────────────────────

    pub fn create_window(&mut self, params: WindowCreateParams) -> Result<u64, WaylandError> {
        self.state.create_window(params)
    }

    pub fn destroy_window(&mut self, window_id: u64) -> Result<(), WaylandError> {
        self.state.destroy_window(window_id)
    }

    pub fn show_window(&mut self, window_id: u64, inactive: bool) -> Result<(), WaylandError> {
        self.state.show_window(window_id, inactive)
    }

    pub fn hide_window(&mut self, window_id: u64) -> Result<(), WaylandError> {
        self.state.hide_window(window_id)
    }

    pub fn is_window_visible(&self, window_id: u64) -> Result<bool, WaylandError> {
        self.state
            .windows
            .get(&window_id)
            .map(|w| w.visible)
            .ok_or(WaylandError::NotFound)
    }

    pub fn request_close_window(&mut self, window_id: u64) -> Result<(), WaylandError> {
        self.state.request_close_window(window_id)
    }

    pub fn close_window_confirmed(&mut self, window_id: u64) {
        self.state.close_window_confirmed(window_id);
    }

    pub fn set_window_title(&mut self, window_id: u64, title: String) -> Result<(), WaylandError> {
        self.state.set_window_title(window_id, title)
    }

    pub fn set_window_bounds(&mut self, window_id: u64, bounds: Rect) -> Result<(), WaylandError> {
        self.state.set_window_bounds(window_id, bounds)
    }

    pub fn get_window_bounds(&self, window_id: u64) -> Result<Rect, WaylandError> {
        self.state
            .windows
            .get(&window_id)
            .map(|w| w.bounds)
            .ok_or(WaylandError::NotFound)
    }

    pub fn set_window_min_size(&mut self, window_id: u64, size: Size) -> Result<(), WaylandError> {
        self.state.set_window_min_size(window_id, size)
    }

    pub fn set_window_max_size(&mut self, window_id: u64, size: Size) -> Result<(), WaylandError> {
        self.state.set_window_max_size(window_id, size)
    }

    pub fn set_window_resizable(
        &mut self,
        window_id: u64,
        resizable: bool,
    ) -> Result<(), WaylandError> {
        self.state.set_window_resizable(window_id, resizable)
    }

    pub fn focus_window(&mut self, window_id: u64) -> Result<(), WaylandError> {
        self.state.focus_window(window_id)
    }

    pub fn blur_window(&mut self, window_id: u64) -> Result<(), WaylandError> {
        self.state.blur_window(window_id)
    }

    pub fn is_window_focused(&self, window_id: u64) -> Result<bool, WaylandError> {
        self.state
            .windows
            .get(&window_id)
            .map(|w| w.focused)
            .ok_or(WaylandError::NotFound)
    }

    pub fn minimize_window(&mut self, window_id: u64) -> Result<(), WaylandError> {
        self.state.minimize_window(window_id)
    }

    pub fn set_window_maximized(
        &mut self,
        window_id: u64,
        maximized: bool,
    ) -> Result<(), WaylandError> {
        self.state.set_window_maximized(window_id, maximized)
    }

    pub fn set_window_fullscreen(
        &mut self,
        window_id: u64,
        fullscreen: bool,
    ) -> Result<(), WaylandError> {
        self.state.set_window_fullscreen(window_id, fullscreen)
    }

    pub fn set_always_on_top(
        &mut self,
        window_id: u64,
        always_on_top: bool,
    ) -> Result<(), WaylandError> {
        self.state.set_always_on_top(window_id, always_on_top)
    }

    pub fn set_window_ignore_mouse_events(
        &mut self,
        window_id: u64,
        ignore: bool,
    ) -> Result<(), WaylandError> {
        self.state.set_window_ignore_mouse_events(window_id, ignore)
    }

    pub fn window_ignores_mouse_events(&self, window_id: u64) -> Result<bool, WaylandError> {
        self.state
            .windows
            .get(&window_id)
            .map(|w| w.ignore_mouse_events)
            .ok_or(WaylandError::NotFound)
    }

    pub fn set_window_input_region(
        &mut self,
        window_id: u64,
        region: InputRegion,
    ) -> Result<(), WaylandError> {
        self.state.set_window_input_region(window_id, region)
    }

    pub fn start_window_drag(&mut self, window_id: u64) -> Result<(), WaylandError> {
        self.state.start_window_drag(window_id)
    }

    pub fn start_window_resize(
        &mut self,
        window_id: u64,
        edge: ResizeEdge,
    ) -> Result<(), WaylandError> {
        self.state.start_window_resize(window_id, edge)
    }

    // ── Surface Operations ──────────────────────────────────────────────────

    pub fn surface_metrics(&self, window_id: u64) -> Result<SurfaceMetrics, WaylandError> {
        self.state
            .windows
            .get(&window_id)
            .map(|w| w.surface.metrics())
            .ok_or(WaylandError::NotFound)
    }

    pub fn surface_request_frame(&mut self, window_id: u64) -> Result<(), WaylandError> {
        let Some(win) = self.state.windows.get_mut(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        let wl_surf = win.wl_surface().cloned();
        win.surface.request_frame(wl_surf.as_ref(), &self.state.qh);
        let _ = self.state.conn.flush();
        Ok(())
    }

    pub fn surface_is_occluded(&self, window_id: u64) -> Result<bool, WaylandError> {
        self.state
            .windows
            .get(&window_id)
            .map(|w| w.surface.occluded)
            .ok_or(WaylandError::NotFound)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn surface_present_damage(
        &mut self,
        window_id: u64,
        pixels: &[u8],
        stride: u32,
        width: u32,
        height: u32,
        format: PixelFormat,
        damage: &[Rect],
    ) -> Result<(), WaylandError> {
        let Some(win) = self.state.windows.get_mut(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        let wl_surf = win.wl_surface().cloned();
        win.surface.present_damage(
            wl_surf.as_ref(),
            &self.state.shm,
            &self.state.qh,
            pixels,
            stride,
            width,
            height,
            format,
            damage,
        )?;
        let _ = self.state.conn.flush();
        Ok(())
    }

    pub fn surface_set_cursor(
        &mut self,
        window_id: u64,
        shape: CursorShape,
    ) -> Result<(), WaylandError> {
        let Some(win) = self.state.windows.get_mut(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        win.cursor_shape = shape;
        self.state.apply_cursor_for_window(window_id, false);
        let _ = self.state.conn.flush();
        Ok(())
    }

    pub fn surface_set_text_input(
        &mut self,
        window_id: u64,
        params: TextInputParams,
    ) -> Result<(), WaylandError> {
        self.state.set_surface_text_input(window_id, params)
    }

    pub fn surface_native_handles(&mut self, window_id: u64) -> Result<NativeHandles, WaylandError> {
        let Some(win) = self.state.windows.get_mut(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        let wl_surf = win.wl_surface().cloned();
        let handles = ShmSurfaceState::native_handles(&self.state.conn, wl_surf.as_ref());
        if !handles.surface.is_null() {
            win.surface.external_gpu_active = true;
            if let Some(surface) = wl_surf.as_ref() {
                win.surface.sync_viewport_scale(surface);
                win.surface.flush_pending_frame_request(surface, &self.state.qh);
            }
            let _ = self.state.conn.flush();
        }
        Ok(handles)
    }

    // ── Clipboard Operations ────────────────────────────────────────────────

    pub fn clipboard_write_text(&mut self, text: String) -> Result<(), WaylandError> {
        self.state.clipboard_write_text(text)
    }

    pub fn clipboard_write_png(&mut self, png: Vec<u8>) -> Result<(), WaylandError> {
        self.state.clipboard_write_png(png)
    }

    pub fn clipboard_read_text(&self) -> Result<Vec<u8>, WaylandError> {
        self.state.clipboard_read_text()
    }

    pub fn clipboard_read_png(&self) -> Result<Vec<u8>, WaylandError> {
        self.state.clipboard_read_png()
    }

    pub fn clipboard_formats(&self) -> u32 {
        self.state.clipboard_formats()
    }

    pub fn clipboard_clear(&mut self) -> Result<(), WaylandError> {
        self.state.clipboard_clear()
    }

    // ── Tray Operations ─────────────────────────────────────────────────────

    pub fn create_tray(&mut self, params: TrayCreateParams) -> Result<u64, WaylandError> {
        let tray_id = self.state.next_tray_id;
        self.state.next_tray_id = self.state.next_tray_id.saturating_add(1);
        let handle = TrayHandle::spawn(tray_id, params, self.state.tray_tx.clone())?;
        self.state.trays.insert(tray_id, handle);
        Ok(tray_id)
    }

    pub fn destroy_tray(&mut self, tray_id: u64) -> Result<(), WaylandError> {
        let Some(mut handle) = self.state.trays.remove(&tray_id) else {
            return Err(WaylandError::NotFound);
        };
        handle.shutdown();
        self.state
            .pending_events
            .retain(|ev| !matches!(ev, PendingEvent::Tray { tray_id: id, .. } if *id == tray_id));
        Ok(())
    }

    pub fn set_tray_tooltip(&self, tray_id: u64, tooltip: String) -> Result<(), WaylandError> {
        let Some(handle) = self.state.trays.get(&tray_id) else {
            return Err(WaylandError::NotFound);
        };
        handle.set_tooltip(tooltip);
        Ok(())
    }

    pub fn set_tray_title(&self, tray_id: u64, title: String) -> Result<(), WaylandError> {
        let Some(handle) = self.state.trays.get(&tray_id) else {
            return Err(WaylandError::NotFound);
        };
        handle.set_title(title);
        Ok(())
    }

    pub fn set_tray_visible(&self, tray_id: u64, visible: bool) -> Result<(), WaylandError> {
        let Some(handle) = self.state.trays.get(&tray_id) else {
            return Err(WaylandError::NotFound);
        };
        handle.set_visible(visible);
        Ok(())
    }

    pub fn set_tray_activatable(&self, tray_id: u64, activatable: bool) -> Result<(), WaylandError> {
        let Some(handle) = self.state.trays.get(&tray_id) else {
            return Err(WaylandError::NotFound);
        };
        handle.set_activatable(activatable);
        Ok(())
    }

    pub fn set_tray_menu_json(&self, tray_id: u64, menu_json: &str) -> Result<(), WaylandError> {
        let Some(handle) = self.state.trays.get(&tray_id) else {
            return Err(WaylandError::NotFound);
        };
        handle.set_menu_json(menu_json)
    }

    pub fn set_tray_icon_rgba(
        &self,
        tray_id: u64,
        pixels: Option<&[u8]>,
        width: u32,
        height: u32,
        format: PixelFormat,
    ) -> Result<(), WaylandError> {
        let Some(handle) = self.state.trays.get(&tray_id) else {
            return Err(WaylandError::NotFound);
        };
        handle.set_icon_rgba(pixels, width, height, format)
    }
}

impl Drop for WaylandRuntime {
    fn drop(&mut self) {
        self.portal_worker.shutdown();
        self.theme_watcher.shutdown();
        self.state.clipboard.shutdown();
        self.state.ime.destroy();
        self.state.fallback_cursor.destroy();
        let trays: Vec<TrayHandle> = self.state.trays.drain().map(|(_, h)| h).collect();
        for mut h in trays {
            h.shutdown();
        }
        self.state.unmap_all_windows_ordered();
        let _ = self.state.conn.flush();
    }
}
