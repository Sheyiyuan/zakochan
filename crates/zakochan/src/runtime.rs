//! Unified display-server runtime routing between native Wayland
//! (`zako-wayland`) and pure-Rust X11 (`zako-x11`).

use std::str::FromStr;
#[cfg(feature = "portal")]
use std::sync::Arc;
use std::time::Duration;

use zako_core::{DisplayInfo, InputRegion, KeyboardInteractivity, Rect, Size};
#[cfg(feature = "portal")]
use zako_desktop::PortalWorker;
use zako_desktop::{
    ControlHandle, PendingEvent, ResizeEdge, RuntimeConfig, RuntimeError, WindowCreateParams,
};
#[cfg(feature = "wayland")]
use zako_wayland::WaylandRuntime;
#[cfg(feature = "x11")]
use zako_x11::X11Runtime;

#[path = "runtime_ops.rs"]
mod ops;

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;

/// Display backend selection policy, typically parsed from `ZAKO_BACKEND`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum BackendPreference {
    /// Automatic selection based on `WAYLAND_DISPLAY` / `WAYLAND_SOCKET` and
    /// `DISPLAY` (preferring Wayland with fallback to X11 when both are enabled).
    #[default]
    Auto,
    /// Force the native Wayland runtime (`zako-wayland`).
    Wayland,
    /// Force the pure-Rust X11 runtime (`zako-x11`).
    X11,
}

impl BackendPreference {
    /// Parse a `ZAKO_BACKEND` value (`None`, `""`, `"auto"`, `"wayland"`, `"x11"`).
    ///
    /// Parsing is case-insensitive and ignores leading/trailing ASCII whitespace.
    pub fn parse(raw: Option<&str>) -> Result<Self, RuntimeError> {
        match raw.map(str::trim) {
            None | Some("") => Ok(Self::Auto),
            Some(v) if v.eq_ignore_ascii_case("auto") => Ok(Self::Auto),
            Some(v) if v.eq_ignore_ascii_case("wayland") => Ok(Self::Wayland),
            Some(v) if v.eq_ignore_ascii_case("x11") => Ok(Self::X11),
            Some(other) => Err(RuntimeError::InvalidArg(format!(
                "unsupported ZAKO_BACKEND value: {other}"
            ))),
        }
    }
}

impl FromStr for BackendPreference {
    type Err = RuntimeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(Some(s))
    }
}

/// Parse a `ZAKO_BACKEND` value (`None`, `""`, `"auto"`, `"wayland"`, `"x11"`).
pub fn parse_backend_preference(raw: Option<&str>) -> Result<BackendPreference, RuntimeError> {
    BackendPreference::parse(raw)
}

/// Active display server backend powering a [`Runtime`] instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BackendKind {
    /// Native Wayland (`zako-wayland`).
    Wayland,
    /// Pure-Rust X11 (`zako-x11`).
    X11,
}

#[allow(clippy::large_enum_variant)]
pub(super) enum RuntimeInner {
    #[cfg(feature = "wayland")]
    Wayland(WaylandRuntime),
    #[cfg(feature = "x11")]
    X11(X11Runtime),
    #[cfg(not(any(feature = "wayland", feature = "x11")))]
    #[allow(dead_code)]
    Disabled(std::convert::Infallible),
}

/// Unified main-thread Linux shell runtime routing operations to the active
/// Wayland or pure-Rust X11 backend.
///
/// Construct with [`Runtime::new`] (which honours `ZAKO_BACKEND`) or
/// [`Runtime::new_with_preference`]. Drive the event loop with
/// [`Runtime::dispatch_once`] and drain [`PendingEvent`]s with
/// [`Runtime::pop_pending_event`]. Cross-thread signaling, wakeups, and quit
/// requests use the paired [`ControlHandle`].
pub struct Runtime {
    pub(super) inner: RuntimeInner,
}

macro_rules! delegate_runtime {
    ($self:expr, $method:ident ( $($arg:expr),* $(,)? )) => {{
        #[cfg(not(any(feature = "wayland", feature = "x11")))]
        let _ = ($($arg,)*);
        match &$self.inner {
            #[cfg(feature = "wayland")]
            $crate::runtime::RuntimeInner::Wayland(r) => r.$method($($arg),*),
            #[cfg(feature = "x11")]
            $crate::runtime::RuntimeInner::X11(r) => r.$method($($arg),*),
            #[cfg(not(any(feature = "wayland", feature = "x11")))]
            $crate::runtime::RuntimeInner::Disabled(never) => match *never {},
        }
    }};
}
pub(super) use delegate_runtime;

macro_rules! delegate_runtime_mut {
    ($self:expr, $method:ident ( $($arg:expr),* $(,)? )) => {{
        #[cfg(not(any(feature = "wayland", feature = "x11")))]
        let _ = ($($arg,)*);
        match &mut $self.inner {
            #[cfg(feature = "wayland")]
            $crate::runtime::RuntimeInner::Wayland(r) => r.$method($($arg),*),
            #[cfg(feature = "x11")]
            $crate::runtime::RuntimeInner::X11(r) => r.$method($($arg),*),
            #[cfg(not(any(feature = "wayland", feature = "x11")))]
            $crate::runtime::RuntimeInner::Disabled(never) => match *never {},
        }
    }};
}
pub(super) use delegate_runtime_mut;

/// Compute the ordered list of backends to attempt given preference, display
/// environment presence, and compiled Cargo features.
pub(crate) fn plan_backend_attempts(
    pref: BackendPreference,
    has_wayland_env: bool,
    has_x11_env: bool,
    wayland_compiled: bool,
    x11_compiled: bool,
) -> Result<Vec<BackendKind>, RuntimeError> {
    if !wayland_compiled && !x11_compiled {
        return Err(RuntimeError::Unsupported(
            "no display backend is enabled (enable the `wayland` and/or `x11` Cargo feature)"
                .into(),
        ));
    }

    match pref {
        BackendPreference::Wayland => {
            if wayland_compiled {
                Ok(vec![BackendKind::Wayland])
            } else {
                Err(RuntimeError::Unsupported(
                    "Wayland backend requested, but the `wayland` Cargo feature is disabled".into(),
                ))
            }
        }
        BackendPreference::X11 => {
            if x11_compiled {
                Ok(vec![BackendKind::X11])
            } else {
                Err(RuntimeError::Unsupported(
                    "X11 backend requested, but the `x11` Cargo feature is disabled".into(),
                ))
            }
        }
        BackendPreference::Auto => match (wayland_compiled, x11_compiled) {
            (true, true) => {
                if has_wayland_env && has_x11_env {
                    Ok(vec![BackendKind::Wayland, BackendKind::X11])
                } else if has_wayland_env {
                    Ok(vec![BackendKind::Wayland])
                } else if has_x11_env {
                    Ok(vec![BackendKind::X11])
                } else {
                    Ok(vec![BackendKind::Wayland])
                }
            }
            (true, false) => {
                if !has_wayland_env && has_x11_env {
                    Err(RuntimeError::Unsupported(
                        "X11 display detected (`DISPLAY` is set), but the `x11` Cargo feature is disabled"
                            .into(),
                    ))
                } else {
                    Ok(vec![BackendKind::Wayland])
                }
            }
            (false, true) => {
                if has_wayland_env && !has_x11_env {
                    Err(RuntimeError::Unsupported(
                        "Wayland display detected, but the `wayland` Cargo feature is disabled"
                            .into(),
                    ))
                } else {
                    Ok(vec![BackendKind::X11])
                }
            }
            (false, false) => unreachable!("checked above"),
        },
    }
}

fn has_wayland_display_env() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        || std::env::var_os("WAYLAND_SOCKET").is_some_and(|v| !v.is_empty())
}

fn has_x11_display_env() -> bool {
    std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty())
}

impl Runtime {
    /// Connect to a display backend selected via the `ZAKO_BACKEND` environment
    /// variable (`auto` | `wayland` | `x11`, defaulting to `auto`) and display
    /// environment variables (`WAYLAND_DISPLAY` / `WAYLAND_SOCKET` / `DISPLAY`).
    pub fn new(config: RuntimeConfig) -> Result<(Self, ControlHandle), RuntimeError> {
        let env_backend = std::env::var("ZAKO_BACKEND").ok();
        let pref = BackendPreference::parse(env_backend.as_deref())?;
        Self::new_with_preference(config, pref)
    }

    /// Connect to a display backend using an explicit [`BackendPreference`]
    /// instead of reading `ZAKO_BACKEND`.
    pub fn new_with_preference(
        config: RuntimeConfig,
        preference: BackendPreference,
    ) -> Result<(Self, ControlHandle), RuntimeError> {
        let attempts = plan_backend_attempts(
            preference,
            has_wayland_display_env(),
            has_x11_display_env(),
            cfg!(feature = "wayland"),
            cfg!(feature = "x11"),
        )?;

        #[cfg(not(any(feature = "wayland", feature = "x11")))]
        let _ = (&config, &attempts);

        let mut last_err = None;
        for kind in attempts {
            let attempt_cfg = config.clone();
            let res: Result<(Self, ControlHandle), RuntimeError> = match kind {
                BackendKind::Wayland => {
                    #[cfg(feature = "wayland")]
                    {
                        WaylandRuntime::new(attempt_cfg)
                            .map(|(rt, ctrl)| (Self { inner: RuntimeInner::Wayland(rt) }, ctrl))
                    }
                    #[cfg(not(feature = "wayland"))]
                    {
                        let _ = attempt_cfg;
                        Err(RuntimeError::Unsupported(
                            "Wayland backend is not compiled in".into(),
                        ))
                    }
                }
                BackendKind::X11 => {
                    #[cfg(feature = "x11")]
                    {
                        X11Runtime::new(attempt_cfg)
                            .map(|(rt, ctrl)| (Self { inner: RuntimeInner::X11(rt) }, ctrl))
                    }
                    #[cfg(not(feature = "x11"))]
                    {
                        let _ = attempt_cfg;
                        Err(RuntimeError::Unsupported(
                            "X11 backend is not compiled in".into(),
                        ))
                    }
                }
            };
            match res {
                Ok(pair) => return Ok(pair),
                Err(err) => last_err = Some(err),
            }
        }

        Err(last_err.unwrap_or_else(|| {
            RuntimeError::Unsupported("no display backend available".into())
        }))
    }

    /// Return which display backend is active for this runtime instance.
    pub fn backend_kind(&self) -> BackendKind {
        match &self.inner {
            #[cfg(feature = "wayland")]
            RuntimeInner::Wayland(_) => BackendKind::Wayland,
            #[cfg(feature = "x11")]
            RuntimeInner::X11(_) => BackendKind::X11,
            #[cfg(not(any(feature = "wayland", feature = "x11")))]
            RuntimeInner::Disabled(never) => match *never {},
        }
    }

    /// Borrow the underlying [`WaylandRuntime`] if the Wayland backend is active.
    #[cfg(feature = "wayland")]
    pub fn as_wayland(&self) -> Option<&WaylandRuntime> {
        match &self.inner {
            RuntimeInner::Wayland(r) => Some(r),
            #[cfg(feature = "x11")]
            RuntimeInner::X11(_) => None,
        }
    }

    /// Mutably borrow the underlying [`WaylandRuntime`] if the Wayland backend is active.
    #[cfg(feature = "wayland")]
    pub fn as_wayland_mut(&mut self) -> Option<&mut WaylandRuntime> {
        match &mut self.inner {
            RuntimeInner::Wayland(r) => Some(r),
            #[cfg(feature = "x11")]
            RuntimeInner::X11(_) => None,
        }
    }

    /// Borrow the underlying [`X11Runtime`] if the X11 backend is active.
    #[cfg(feature = "x11")]
    pub fn as_x11(&self) -> Option<&X11Runtime> {
        match &self.inner {
            #[cfg(feature = "wayland")]
            RuntimeInner::Wayland(_) => None,
            RuntimeInner::X11(r) => Some(r),
        }
    }

    /// Mutably borrow the underlying [`X11Runtime`] if the X11 backend is active.
    #[cfg(feature = "x11")]
    pub fn as_x11_mut(&mut self) -> Option<&mut X11Runtime> {
        match &mut self.inner {
            #[cfg(feature = "wayland")]
            RuntimeInner::Wayland(_) => None,
            RuntimeInner::X11(r) => Some(r),
        }
    }

    // ── Event Loop & Application Operations ─────────────────────────────────

    /// Enqueue the initial `AppEvent::Ready` once per runtime lifetime.
    pub fn ensure_ready_queued(&mut self) {
        delegate_runtime_mut!(self, ensure_ready_queued());
    }

    /// Return `true` once shutdown has been confirmed and the event loop should exit.
    pub fn is_exited(&self) -> bool {
        delegate_runtime!(self, is_exited())
    }

    /// Run a single iteration of the underlying `calloop` event loop.
    pub fn dispatch_once(&mut self, timeout: Option<Duration>) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, dispatch_once(timeout))
    }

    /// Check whether a window with the given ID currently exists.
    pub fn has_window(&self, window_id: u64) -> bool {
        delegate_runtime!(self, has_window(window_id))
    }

    /// Pop the next queued event produced by [`Self::dispatch_once`].
    pub fn pop_pending_event(&mut self) -> Option<PendingEvent> {
        delegate_runtime_mut!(self, pop_pending_event())
    }

    /// Confirm an in-flight `AppEvent::QuitRequested` and mark the runtime for exit.
    pub fn confirm_quit(&mut self) {
        delegate_runtime_mut!(self, confirm_quit());
    }

    /// Cancel an in-flight `AppEvent::QuitRequested` and keep running.
    pub fn cancel_quit(&mut self) {
        delegate_runtime_mut!(self, cancel_quit());
    }

    /// Pump pending display-server protocol messages without blocking.
    pub fn pump_protocol_nonblocking(&mut self) {
        delegate_runtime_mut!(self, pump_protocol_nonblocking());
    }

    /// Flush outgoing requests to the display server.
    pub fn flush(&self) {
        delegate_runtime!(self, flush());
    }

    /// Return `true` if the active backend natively supports Wayland
    /// `zwlr_layer_shell_v1` (`false` on X11 or Wayland compositors without
    /// `zwlr_layer_shell_v1`).
    pub fn has_layer_shell(&self) -> bool {
        delegate_runtime!(self, has_layer_shell())
    }

    /// Return `true` if the active backend natively supports Wayland
    /// `xdg_activation_v1` (`false` on X11 or compositors without it).
    pub fn has_activation(&self) -> bool {
        delegate_runtime!(self, has_activation())
    }

    /// Return the current desktop dark-theme state reported by the XDG portal.
    pub fn is_dark(&self) -> bool {
        delegate_runtime!(self, is_dark())
    }

    /// Store or clear the pending `xdg-activation` / startup-notification token.
    pub fn set_activation_token(&mut self, token: Option<String>) {
        delegate_runtime_mut!(self, set_activation_token(token));
    }

    /// Consume and return the pending activation token, if any.
    pub fn take_activation_token(&mut self) -> Option<String> {
        delegate_runtime_mut!(self, take_activation_token())
    }

    /// Return a handle to the shared D-Bus XDG Desktop Portal worker.
    #[cfg(feature = "portal")]
    pub fn portal_worker(&self) -> Arc<PortalWorker> {
        delegate_runtime!(self, portal_worker())
    }

    /// Return all currently connected displays in logical coordinates.
    pub fn displays(&self) -> Vec<DisplayInfo> {
        delegate_runtime!(self, displays())
    }

    // ── Window Operations ───────────────────────────────────────────────────

    /// Create a new toplevel, layer-shell, or flyout window and return its ID.
    ///
    /// Returns [`RuntimeError::InvalidArg`] if both `params.layer` and
    /// `params.flyout` are set.
    pub fn create_window(&mut self, params: WindowCreateParams) -> Result<u64, RuntimeError> {
        if params.layer.is_some() && params.flyout.is_some() {
            return Err(RuntimeError::InvalidArg(
                "layer and flyout cannot both be set".into(),
            ));
        }
        delegate_runtime_mut!(self, create_window(params))
    }

    /// Destroy an existing window (and any child flyouts).
    pub fn destroy_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, destroy_window(window_id))
    }

    /// Show a window; when `inactive` is `true`, avoid stealing keyboard focus where supported.
    pub fn show_window(&mut self, window_id: u64, inactive: bool) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, show_window(window_id, inactive))
    }

    /// Hide a window without destroying it.
    pub fn hide_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, hide_window(window_id))
    }

    /// Query whether a window is currently visible.
    pub fn is_window_visible(&self, window_id: u64) -> Result<bool, RuntimeError> {
        delegate_runtime!(self, is_window_visible(window_id))
    }

    /// Request a window to close, emitting `WindowEvent::ShouldClose`.
    pub fn request_close_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, request_close_window(window_id))
    }

    /// Complete a close request after the application approved `WindowEvent::ShouldClose`.
    pub fn close_window_confirmed(&mut self, window_id: u64) {
        delegate_runtime_mut!(self, close_window_confirmed(window_id));
    }

    /// Update a window's title.
    pub fn set_window_title(&mut self, window_id: u64, title: String) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, set_window_title(window_id, title))
    }

    /// Update a window's logical bounds.
    pub fn set_window_bounds(&mut self, window_id: u64, bounds: Rect) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, set_window_bounds(window_id, bounds))
    }

    /// Read a window's current logical bounds.
    pub fn get_window_bounds(&self, window_id: u64) -> Result<Rect, RuntimeError> {
        delegate_runtime!(self, get_window_bounds(window_id))
    }

    /// Set a window's minimum logical size.
    pub fn set_window_min_size(&mut self, window_id: u64, size: Size) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, set_window_min_size(window_id, size))
    }

    /// Set a window's maximum logical size.
    pub fn set_window_max_size(&mut self, window_id: u64, size: Size) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, set_window_max_size(window_id, size))
    }

    /// Enable or disable user-initiated window resizing.
    pub fn set_window_resizable(
        &mut self,
        window_id: u64,
        resizable: bool,
    ) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, set_window_resizable(window_id, resizable))
    }

    /// Request input focus for a window.
    pub fn focus_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, focus_window(window_id))
    }

    /// Relinquish focus from a window where supported.
    pub fn blur_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, blur_window(window_id))
    }

    /// Query whether a window currently holds keyboard focus.
    pub fn is_window_focused(&self, window_id: u64) -> Result<bool, RuntimeError> {
        delegate_runtime!(self, is_window_focused(window_id))
    }

    /// Minimize a window.
    pub fn minimize_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, minimize_window(window_id))
    }

    /// Maximize or unmaximize a window.
    pub fn set_window_maximized(
        &mut self,
        window_id: u64,
        maximized: bool,
    ) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, set_window_maximized(window_id, maximized))
    }

    /// Enter or leave fullscreen mode for a window.
    pub fn set_window_fullscreen(
        &mut self,
        window_id: u64,
        fullscreen: bool,
    ) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, set_window_fullscreen(window_id, fullscreen))
    }

    /// Toggle whether a window stays above normal windows.
    pub fn set_always_on_top(
        &mut self,
        window_id: u64,
        always_on_top: bool,
    ) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, set_always_on_top(window_id, always_on_top))
    }

    /// Dynamically update keyboard interactivity on a layer window.
    ///
    /// On Wayland this updates `zwlr_layer_surface_v1::set_keyboard_interactivity`
    /// and commits; on X11 it updates local focusability and sends
    /// `_NET_ACTIVE_WINDOW` when switching a visible layer window to
    /// [`KeyboardInteractivity::Exclusive`].
    pub fn set_layer_keyboard_interactivity(
        &mut self,
        window_id: u64,
        mode: KeyboardInteractivity,
    ) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, set_layer_keyboard_interactivity(window_id, mode))
    }

    /// Toggle the skip-taskbar hint (supported on X11; returns
    /// [`RuntimeError::Unsupported`] on Wayland).
    pub fn set_window_skip_taskbar(
        &mut self,
        window_id: u64,
        skip_taskbar: bool,
    ) -> Result<(), RuntimeError> {
        #[cfg(not(any(feature = "wayland", feature = "x11")))]
        let _ = (window_id, skip_taskbar);
        match &mut self.inner {
            #[cfg(feature = "wayland")]
            RuntimeInner::Wayland(r) => {
                let _ = skip_taskbar;
                let _ = r.is_window_visible(window_id)?;
                Err(RuntimeError::Unsupported(
                    "skip_taskbar is not supported on Wayland".into(),
                ))
            }
            #[cfg(feature = "x11")]
            RuntimeInner::X11(r) => r.set_window_skip_taskbar(window_id, skip_taskbar),
            #[cfg(not(any(feature = "wayland", feature = "x11")))]
            RuntimeInner::Disabled(never) => match *never {},
        }
    }

    /// Set overall window opacity in `[0.0, 1.0]` (supported on X11; returns
    /// [`RuntimeError::Unsupported`] on Wayland).
    pub fn set_window_opacity(
        &mut self,
        window_id: u64,
        opacity: f64,
    ) -> Result<(), RuntimeError> {
        #[cfg(not(any(feature = "wayland", feature = "x11")))]
        let _ = (window_id, opacity);
        match &mut self.inner {
            #[cfg(feature = "wayland")]
            RuntimeInner::Wayland(r) => {
                let _ = opacity;
                let _ = r.is_window_visible(window_id)?;
                Err(RuntimeError::Unsupported(
                    "window opacity is not supported on Wayland".into(),
                ))
            }
            #[cfg(feature = "x11")]
            RuntimeInner::X11(r) => r.set_window_opacity(window_id, opacity),
            #[cfg(not(any(feature = "wayland", feature = "x11")))]
            RuntimeInner::Disabled(never) => match *never {},
        }
    }

    /// Toggle click-through (pointer passthrough) on a window without discarding
    /// its configured [`InputRegion`].
    pub fn set_window_ignore_mouse_events(
        &mut self,
        window_id: u64,
        ignore: bool,
    ) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, set_window_ignore_mouse_events(window_id, ignore))
    }

    /// Query whether a window currently ignores mouse events.
    pub fn window_ignores_mouse_events(&self, window_id: u64) -> Result<bool, RuntimeError> {
        delegate_runtime!(self, window_ignores_mouse_events(window_id))
    }

    /// Configure the pointer hit-test [`InputRegion`] for a window.
    pub fn set_window_input_region(
        &mut self,
        window_id: u64,
        region: InputRegion,
    ) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, set_window_input_region(window_id, region))
    }

    /// Begin an interactive compositor/window-manager drag for a window.
    pub fn start_window_drag(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, start_window_drag(window_id))
    }

    /// Begin an interactive compositor/window-manager resize from `edge`.
    pub fn start_window_resize(
        &mut self,
        window_id: u64,
        edge: ResizeEdge,
    ) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, start_window_resize(window_id, edge))
    }
}
