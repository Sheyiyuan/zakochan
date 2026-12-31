//! Main `calloop` + pure-Rust `x11rb::RustConnection` runtime implementing the
//! full `zako-desktop` runtime contract (zero `libX11`, zero `libxcb`).

use std::collections::{HashMap, VecDeque};
use std::os::fd::{AsFd, BorrowedFd};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use calloop::{
    EventLoop, Interest, Mode, PostAction,
    channel::Event as ChannelEvent,
    generic::Generic,
    ping,
};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::randr::{self, ConnectionExt as _, NotifyMask};
use x11rb::protocol::shape;
use x11rb::protocol::xkb::{self, BoolCtrl, ConnectionExt as _, PerClientFlag};
use x11rb::protocol::xproto::{ChangeWindowAttributesAux, ConnectionExt as _, EventMask};
use x11rb::resource_manager;
use x11rb::rust_connection::RustConnection;
use zako_core::{CursorShape, DisplayInfo, InputRegion, Modifiers, Rect, Size};
use zako_desktop::{
    AppEvent, ControlHandle, PendingEvent, PixelFormat, PortalWorker, ResizeEdge, RuntimeConfig,
    RuntimeError, SurfaceMetrics, TextInputParams, TrayChannelMsg, TrayHandle, TrayCreateParams,
    WindowCreateParams, theme,
};

use crate::atoms::Atoms;
use crate::clipboard::X11Clipboard;
use crate::cursor::X11CursorCache;
use crate::display::{enumerate_displays, resolve_scale_factor};
use crate::dnd::XdndState;
use crate::event_loop::X11State;
use crate::ime::{Fcitx5ImeWorker, FcitxImeEvent};
use crate::input::{ClickTracker, X11Keymap};
use crate::surface::probe_mit_shm;
use crate::window::X11VisualInfo;

/// Lightweight `AsFd` wrapper around `Arc<RustConnection>` for `calloop::generic::Generic`.
struct X11FdSource(Arc<RustConnection>);

impl AsFd for X11FdSource {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.stream().as_fd()
    }
}

/// Enable XKB `DETECTABLE_AUTO_REPEAT` when the X server supports XKEYBOARD.
fn enable_detectable_auto_repeat<C: Connection>(conn: &C) {
    let supported = conn
        .xkb_use_extension(1, 0)
        .ok()
        .and_then(|c| c.reply().ok())
        .is_some_and(|r| r.supported);
    if !supported {
        return;
    }
    let _ = conn
        .xkb_per_client_flags(
            xkb::ID::USE_CORE_KBD.into(),
            PerClientFlag::DETECTABLE_AUTO_REPEAT,
            PerClientFlag::DETECTABLE_AUTO_REPEAT,
            BoolCtrl::default(),
            BoolCtrl::default(),
            BoolCtrl::default(),
        )
        .ok()
        .and_then(|c| c.reply().ok());
}

/// Main-thread pure-Rust X11 runtime combining `calloop`, `x11rb::RustConnection`,
/// direct Fcitx5 D-Bus IME (`zbus`), `ksni`, and `ashpd`.
pub struct X11Runtime {
    event_loop: EventLoop<'static, X11State>,
    pub(crate) state: X11State,
    portal_worker: Arc<PortalWorker>,
    theme_watcher: theme::ThemeWatcherHandle,
    quit_requested: Arc<AtomicBool>,
    ready_emitted: bool,
}

impl X11Runtime {
    /// Connect to X11 via `DISPLAY`, intern atoms, probe MIT-SHM/SHAPE/RandR/XKB,
    /// spawn desktop & Fcitx5 workers, and return `(runtime, control_handle)`.
    pub fn new(config: RuntimeConfig) -> Result<(Self, ControlHandle), RuntimeError> {
        let (conn, screen_num) = RustConnection::connect(None)
            .map_err(|err| RuntimeError::Backend(format!("X11 connect failed: {err}")))?;
        let conn = Arc::new(conn);

        let root = conn.setup().roots[screen_num].root;
        let atoms = Atoms::new(&*conn)
            .map_err(|err| RuntimeError::Backend(format!("X11 atom intern request failed: {err}")))?
            .reply()
            .map_err(|err| RuntimeError::Backend(format!("X11 atom intern reply failed: {err}")))?;

        let resource_db = resource_manager::new_from_default(&*conn)
            .unwrap_or_else(|_| resource_manager::Database::new_from_data(&[]));
        let scale_factor = resolve_scale_factor(Some(&resource_db));
        let visual = X11VisualInfo::select(&*conn, screen_num);
        let has_mit_shm = probe_mit_shm(&*conn);
        let has_shape = conn
            .extension_information(shape::X11_EXTENSION_NAME)
            .ok()
            .flatten()
            .is_some()
            && shape::query_version(&*conn)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some_and(|v| (v.major_version, v.minor_version) >= (1, 1));

        enable_detectable_auto_repeat(&*conn);

        // Listen for RandR monitor hotplug and root _NET_WORKAREA changes.
        if conn
            .extension_information(randr::X11_EXTENSION_NAME)
            .ok()
            .flatten()
            .is_some()
        {
            let _ = conn.randr_select_input(
                root,
                NotifyMask::SCREEN_CHANGE | NotifyMask::OUTPUT_CHANGE | NotifyMask::CRTC_CHANGE,
            );
        }
        let _ = conn.change_window_attributes(
            root,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        );

        let displays = enumerate_displays(&*conn, screen_num, &atoms, scale_factor);
        let cursor_cache = X11CursorCache::new(&*conn, screen_num, &resource_db);
        let clipboard = X11Clipboard::new(&*conn, screen_num)?;
        let keymap = X11Keymap::load(&*conn);

        let event_loop: EventLoop<'static, X11State> = EventLoop::try_new()
            .map_err(|err| RuntimeError::Backend(format!("calloop init failed: {err}")))?;
        let loop_handle = event_loop.handle();
        let loop_signal = event_loop.get_signal();

        let (dispatch_ping, ping_source) = ping::make_ping()
            .map_err(|err| RuntimeError::Backend(format!("calloop ping init failed: {err}")))?;
        let (tray_tx, tray_rx) = calloop::channel::channel::<TrayChannelMsg>();
        let (theme_tx, theme_rx) = calloop::channel::channel::<bool>();
        let (ime_tx, ime_rx) = calloop::channel::channel::<FcitxImeEvent>();

        let app_id = if config.app_id.is_empty() {
            config.name
        } else {
            config.app_id
        };

        let portal_worker = Arc::new(PortalWorker::spawn());
        let initial_dark = portal_worker.probe_initial_dark(theme::PORTAL_PROBE_TIMEOUT);
        let ime_worker = Fcitx5ImeWorker::spawn(app_id.clone(), ime_tx);

        let x11_source = Generic::new(X11FdSource(Arc::clone(&conn)), Interest::READ, Mode::Level);
        loop_handle
            .insert_source(x11_source, |readiness, _, s| {
                if readiness.error {
                    if s.conn_error.is_none() {
                        s.conn_error = Some("X11 socket hangup/error".into());
                    }
                    return Ok(PostAction::Remove);
                }
                if s.drain_x11_events().is_err() {
                    return Ok(PostAction::Remove);
                }
                if let Err(err) = s.conn.flush() {
                    s.conn_error = Some(format!("X11 flush failed: {err}"));
                    return Ok(PostAction::Remove);
                }
                Ok(PostAction::Continue)
            })
            .map_err(|err| RuntimeError::Backend(format!("X11 calloop source insert failed: {err}")))?;

        loop_handle
            .insert_source(ping_source, |_, _, s| {
                s.push_event(PendingEvent::App(AppEvent::Dispatch));
            })
            .map_err(|err| RuntimeError::Backend(format!("ping source insert failed: {err}")))?;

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
            .map_err(|err| RuntimeError::Backend(format!("tray channel insert failed: {err}")))?;

        loop_handle
            .insert_source(theme_rx, |evt, _, s| {
                if let ChannelEvent::Msg(is_dark) = evt
                    && s.is_dark != is_dark
                {
                    s.is_dark = is_dark;
                    s.push_event(PendingEvent::App(AppEvent::ThemeChanged { is_dark }));
                }
            })
            .map_err(|err| RuntimeError::Backend(format!("theme channel insert failed: {err}")))?;

        loop_handle
            .insert_source(ime_rx, |evt, _, s| {
                if let ChannelEvent::Msg(ime_ev) = evt {
                    s.handle_ime_event(ime_ev);
                }
            })
            .map_err(|err| RuntimeError::Backend(format!("ime channel insert failed: {err}")))?;

        let theme_watcher = theme::spawn_theme_watcher(theme_tx);
        let quit_requested = Arc::new(AtomicBool::new(false));
        let control = ControlHandle::new(dispatch_ping, loop_signal, Arc::clone(&quit_requested));

        let state = X11State {
            conn,
            conn_error: None,
            screen_num,
            root,
            atoms,
            visual,
            has_mit_shm,
            has_shape,
            loop_handle,
            started_at: Instant::now(),
            frame_timer_armed: false,
            app_id,
            activation_token: None,
            is_dark: initial_dark,
            scale_factor,
            displays,
            windows: HashMap::new(),
            xid_to_window: HashMap::new(),
            next_window_id: 1,
            cursor_cache,
            clipboard,
            dnd: XdndState::default(),
            keymap,
            click_tracker: ClickTracker::default(),
            modifiers: Modifiers::NONE,
            pressed_keycodes: [false; 256],
            last_root_pointer_px: (0, 0),
            has_root_pointer_px: false,
            pointer_window_id: None,
            focused_window_id: None,
            ime_worker,
            ime_active_window: None,
            ime_has_preedit: false,
            trays: HashMap::new(),
            next_tray_id: 1,
            tray_tx,
            pending_events: VecDeque::new(),
            quit_pending: false,
            exited: false,
        };
        let _ = state.conn.flush();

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

    /// True if MIT-SHM extension is active on this X11 connection.
    pub fn has_mit_shm(&self) -> bool {
        self.state.has_mit_shm
    }

    /// True if a 32-bit TrueColor ARGB visual is active for transparent windows.
    pub fn has_argb_visual(&self) -> bool {
        self.state.visual.has_alpha
    }

    /// True if the Fcitx5 D-Bus IME worker has established an active InputContext.
    pub fn has_fcitx5_ime(&self) -> bool {
        self.state.ime_worker.is_available()
    }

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

    pub fn poll_quit_flag(&mut self) -> bool {
        if self.quit_requested.swap(false, Ordering::AcqRel) && !self.state.quit_pending {
            self.state.quit_pending = true;
            self.state
                .push_event(PendingEvent::App(AppEvent::QuitRequested));
            return true;
        }
        false
    }

    /// Flush all queued X11 requests and drain incoming events in a loop until a full
    /// flush + drain pass produces 0 events and leaves no unflushed requests.
    fn flush_and_drain_all(&mut self) -> Result<(), RuntimeError> {
        loop {
            self.state.check_conn_error()?;
            if let Err(err) = self.state.conn.flush() {
                let msg = format!("X11 flush failed: {err}");
                self.state.conn_error = Some(msg.clone());
                return Err(RuntimeError::Backend(msg));
            }
            if self.state.drain_x11_events()? == 0 {
                return Ok(());
            }
        }
    }

    pub fn dispatch_once(&mut self, timeout: Option<Duration>) -> Result<(), RuntimeError> {
        self.state.check_conn_error()?;
        self.poll_quit_flag();
        self.flush_and_drain_all()?;
        let effective_timeout = if !self.state.pending_events.is_empty() || self.state.exited {
            Some(Duration::ZERO)
        } else {
            timeout
        };
        self.event_loop
            .dispatch(effective_timeout, &mut self.state)
            .map_err(|err| RuntimeError::Backend(format!("X11 event loop dispatch failed: {err}")))?;
        self.state.check_conn_error()?;
        self.flush_and_drain_all()?;
        self.poll_quit_flag();
        self.state.check_conn_error()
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

    pub fn pump_protocol_nonblocking(&mut self) {
        let _ = self.flush_and_drain_all();
        let _ = self
            .event_loop
            .dispatch(Some(Duration::ZERO), &mut self.state);
        let _ = self.flush_and_drain_all();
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
        self.state.displays.clone()
    }

    // ── Window Operations ───────────────────────────────────────────────────

    pub fn create_window(&mut self, params: WindowCreateParams) -> Result<u64, RuntimeError> {
        self.state.create_window(params)
    }

    pub fn destroy_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        self.state.destroy_window(window_id)
    }

    pub fn show_window(&mut self, window_id: u64, inactive: bool) -> Result<(), RuntimeError> {
        self.state.show_window(window_id, inactive)
    }

    pub fn hide_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        self.state.hide_window(window_id)
    }

    pub fn is_window_visible(&self, window_id: u64) -> Result<bool, RuntimeError> {
        self.state
            .windows
            .get(&window_id)
            .map(|w| w.visible)
            .ok_or(RuntimeError::NotFound)
    }

    pub fn request_close_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        self.state.request_close_window(window_id)
    }

    pub fn close_window_confirmed(&mut self, window_id: u64) {
        self.state.close_window_confirmed(window_id);
    }

    pub fn set_window_title(&mut self, window_id: u64, title: String) -> Result<(), RuntimeError> {
        self.state.set_window_title(window_id, title)
    }

    pub fn set_window_bounds(&mut self, window_id: u64, bounds: Rect) -> Result<(), RuntimeError> {
        self.state.set_window_bounds(window_id, bounds)
    }

    pub fn get_window_bounds(&self, window_id: u64) -> Result<Rect, RuntimeError> {
        self.state
            .windows
            .get(&window_id)
            .map(|w| w.bounds)
            .ok_or(RuntimeError::NotFound)
    }

    pub fn set_window_min_size(&mut self, window_id: u64, size: Size) -> Result<(), RuntimeError> {
        self.state.set_window_min_size(window_id, size)
    }

    pub fn set_window_max_size(&mut self, window_id: u64, size: Size) -> Result<(), RuntimeError> {
        self.state.set_window_max_size(window_id, size)
    }

    pub fn set_window_resizable(
        &mut self,
        window_id: u64,
        resizable: bool,
    ) -> Result<(), RuntimeError> {
        self.state.set_window_resizable(window_id, resizable)
    }

    pub fn focus_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        self.state.focus_window(window_id)
    }

    pub fn blur_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        self.state.blur_window(window_id)
    }

    pub fn is_window_focused(&self, window_id: u64) -> Result<bool, RuntimeError> {
        self.state
            .windows
            .get(&window_id)
            .map(|w| w.focused)
            .ok_or(RuntimeError::NotFound)
    }

    pub fn minimize_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        self.state.minimize_window(window_id)
    }

    pub fn set_window_maximized(
        &mut self,
        window_id: u64,
        maximized: bool,
    ) -> Result<(), RuntimeError> {
        self.state.set_window_maximized(window_id, maximized)
    }

    pub fn set_window_fullscreen(
        &mut self,
        window_id: u64,
        fullscreen: bool,
    ) -> Result<(), RuntimeError> {
        self.state.set_window_fullscreen(window_id, fullscreen)
    }

    pub fn set_always_on_top(
        &mut self,
        window_id: u64,
        always_on_top: bool,
    ) -> Result<(), RuntimeError> {
        self.state.set_always_on_top(window_id, always_on_top)
    }

    pub fn set_window_skip_taskbar(
        &mut self,
        window_id: u64,
        skip_taskbar: bool,
    ) -> Result<(), RuntimeError> {
        self.state.set_window_skip_taskbar(window_id, skip_taskbar)
    }

    pub fn set_window_opacity(
        &mut self,
        window_id: u64,
        opacity: f64,
    ) -> Result<(), RuntimeError> {
        self.state.set_window_opacity(window_id, opacity)
    }

    pub fn set_window_ignore_mouse_events(
        &mut self,
        window_id: u64,
        ignore: bool,
    ) -> Result<(), RuntimeError> {
        self.state.set_window_ignore_mouse_events(window_id, ignore)
    }

    pub fn window_ignores_mouse_events(&self, window_id: u64) -> Result<bool, RuntimeError> {
        self.state
            .windows
            .get(&window_id)
            .map(|w| w.ignore_mouse_events)
            .ok_or(RuntimeError::NotFound)
    }

    pub fn set_window_input_region(
        &mut self,
        window_id: u64,
        region: InputRegion,
    ) -> Result<(), RuntimeError> {
        self.state.set_window_input_region(window_id, region)
    }

    pub fn start_window_drag(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        self.state.start_window_drag(window_id)
    }

    pub fn start_window_resize(
        &mut self,
        window_id: u64,
        edge: ResizeEdge,
    ) -> Result<(), RuntimeError> {
        self.state.start_window_resize(window_id, edge)
    }

    // ── Surface Operations ──────────────────────────────────────────────────

    pub fn surface_metrics(&self, window_id: u64) -> Result<SurfaceMetrics, RuntimeError> {
        self.state
            .windows
            .get(&window_id)
            .map(|w| w.surface.metrics())
            .ok_or(RuntimeError::NotFound)
    }

    pub fn surface_request_frame(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        let visible = {
            let Some(win) = self.state.windows.get_mut(&window_id) else {
                return Err(RuntimeError::NotFound);
            };
            win.surface.frame_requested = true;
            win.visible
        };
        if visible {
            self.state.arm_frame_timer();
        }
        Ok(())
    }

    pub fn surface_is_occluded(&self, window_id: u64) -> Result<bool, RuntimeError> {
        self.state
            .windows
            .get(&window_id)
            .map(|w| w.surface.occluded)
            .ok_or(RuntimeError::NotFound)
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
    ) -> Result<(), RuntimeError> {
        let Some(win) = self.state.windows.get_mut(&window_id) else {
            return Err(RuntimeError::NotFound);
        };
        win.surface.present_damage(
            &*self.state.conn,
            win.xid,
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
    ) -> Result<(), RuntimeError> {
        let Some(win) = self.state.windows.get_mut(&window_id) else {
            return Err(RuntimeError::NotFound);
        };
        win.cursor_shape = shape;
        let xid = win.xid;
        self.state
            .cursor_cache
            .apply_to_window(&*self.state.conn, self.state.root, xid, shape);
        let _ = self.state.conn.flush();
        Ok(())
    }

    pub fn surface_set_text_input(
        &mut self,
        window_id: u64,
        params: TextInputParams,
    ) -> Result<(), RuntimeError> {
        self.state.set_surface_text_input(window_id, params)
    }

    // ── Clipboard Operations ────────────────────────────────────────────────

    pub fn clipboard_write_text(&mut self, text: String) -> Result<(), RuntimeError> {
        self.state
            .clipboard
            .write_text(&*self.state.conn, &self.state.atoms, text)
    }

    pub fn clipboard_write_png(&mut self, png: Vec<u8>) -> Result<(), RuntimeError> {
        self.state
            .clipboard
            .write_png(&*self.state.conn, &self.state.atoms, png)
    }

    pub fn clipboard_read_text(&self) -> Result<Vec<u8>, RuntimeError> {
        self.state
            .clipboard
            .read_text(&*self.state.conn, &self.state.atoms)
    }

    pub fn clipboard_read_png(&self) -> Result<Vec<u8>, RuntimeError> {
        self.state
            .clipboard
            .read_png(&*self.state.conn, &self.state.atoms)
    }

    pub fn clipboard_formats(&self) -> u32 {
        self.state
            .clipboard
            .formats(&*self.state.conn, &self.state.atoms)
    }

    pub fn clipboard_clear(&mut self) -> Result<(), RuntimeError> {
        self.state
            .clipboard
            .clear(&*self.state.conn, &self.state.atoms)
    }

    // ── Tray Operations ─────────────────────────────────────────────────────

    pub fn create_tray(&mut self, params: TrayCreateParams) -> Result<u64, RuntimeError> {
        let tray_id = self.state.next_tray_id;
        self.state.next_tray_id = self.state.next_tray_id.saturating_add(1);
        let handle = TrayHandle::spawn(tray_id, params, self.state.tray_tx.clone())?;
        self.state.trays.insert(tray_id, handle);
        Ok(tray_id)
    }

    pub fn destroy_tray(&mut self, tray_id: u64) -> Result<(), RuntimeError> {
        let Some(mut handle) = self.state.trays.remove(&tray_id) else {
            return Err(RuntimeError::NotFound);
        };
        handle.shutdown();
        self.state
            .pending_events
            .retain(|ev| !matches!(ev, PendingEvent::Tray { tray_id: id, .. } if *id == tray_id));
        Ok(())
    }

    pub fn set_tray_tooltip(&self, tray_id: u64, tooltip: String) -> Result<(), RuntimeError> {
        let Some(handle) = self.state.trays.get(&tray_id) else {
            return Err(RuntimeError::NotFound);
        };
        handle.set_tooltip(tooltip);
        Ok(())
    }

    pub fn set_tray_title(&self, tray_id: u64, title: String) -> Result<(), RuntimeError> {
        let Some(handle) = self.state.trays.get(&tray_id) else {
            return Err(RuntimeError::NotFound);
        };
        handle.set_title(title);
        Ok(())
    }

    pub fn set_tray_visible(&self, tray_id: u64, visible: bool) -> Result<(), RuntimeError> {
        let Some(handle) = self.state.trays.get(&tray_id) else {
            return Err(RuntimeError::NotFound);
        };
        handle.set_visible(visible);
        Ok(())
    }

    pub fn set_tray_activatable(&self, tray_id: u64, activatable: bool) -> Result<(), RuntimeError> {
        let Some(handle) = self.state.trays.get(&tray_id) else {
            return Err(RuntimeError::NotFound);
        };
        handle.set_activatable(activatable);
        Ok(())
    }

    pub fn set_tray_menu_json(&self, tray_id: u64, menu_json: &str) -> Result<(), RuntimeError> {
        let Some(handle) = self.state.trays.get(&tray_id) else {
            return Err(RuntimeError::NotFound);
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
    ) -> Result<(), RuntimeError> {
        let Some(handle) = self.state.trays.get(&tray_id) else {
            return Err(RuntimeError::NotFound);
        };
        handle.set_icon_rgba(pixels, width, height, format)
    }
}

impl Drop for X11Runtime {
    fn drop(&mut self) {
        self.portal_worker.shutdown();
        self.theme_watcher.shutdown();
        self.state.ime_worker.shutdown();
        let trays: Vec<TrayHandle> = self.state.trays.drain().map(|(_, h)| h).collect();
        for mut h in trays {
            h.shutdown();
        }
        let ids: Vec<u64> = self.state.windows.keys().copied().collect();
        for id in ids {
            let _ = self.state.destroy_window(id);
        }
        self.state.clipboard.destroy(&*self.state.conn);
        self.state.cursor_cache.destroy(&*self.state.conn);
        self.state.visual.destroy(&*self.state.conn);
        let _ = self.state.conn.flush();
    }
}
