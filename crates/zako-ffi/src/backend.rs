//! Dual-backend runtime router (`WaylandRuntime` | `X11Runtime`) driven by
//! `ZAKO_BACKEND` (`auto` | `wayland` | `x11`) and `WAYLAND_DISPLAY` / `DISPLAY`.

use std::ffi::c_void;
use std::sync::Arc;
use std::time::Duration;

use zako_core::{CursorShape, DisplayInfo, InputRegion, Rect, Size};
use zako_desktop::{
    ControlHandle, NativeHandles, PendingEvent, PixelFormat, PortalWorker, ResizeEdge,
    RuntimeConfig, RuntimeError, SurfaceMetrics, TextInputParams, TrayCreateParams,
    WindowCreateParams,
};
use zako_wayland::WaylandRuntime;
use zako_x11::X11Runtime;

/// Parsed value of the `ZAKO_BACKEND` environment variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendPreference {
    Auto,
    Wayland,
    X11,
}

/// Parse `ZAKO_BACKEND` (`None`, `""`, `"auto"`, `"wayland"`, `"x11"`).
pub fn parse_backend_preference(raw: Option<&str>) -> Result<BackendPreference, RuntimeError> {
    match raw.map(str::trim) {
        None | Some("") => Ok(BackendPreference::Auto),
        Some(v) if v.eq_ignore_ascii_case("auto") => Ok(BackendPreference::Auto),
        Some(v) if v.eq_ignore_ascii_case("wayland") => Ok(BackendPreference::Wayland),
        Some(v) if v.eq_ignore_ascii_case("x11") => Ok(BackendPreference::X11),
        Some(other) => Err(RuntimeError::InvalidArg(format!(
            "unsupported ZAKO_BACKEND value: {other}"
        ))),
    }
}

/// Unified runtime enum routing C ABI operations to either Wayland or pure-Rust X11.
#[allow(clippy::large_enum_variant)]
pub enum BackendRuntime {
    Wayland(WaylandRuntime),
    X11(X11Runtime),
}

#[cfg(test)]
std::thread_local! {
    static TEST_BACKEND_OVERRIDE: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) struct TestBackendGuard {
    prev: Option<String>,
}

#[cfg(test)]
impl TestBackendGuard {
    pub(crate) fn set(val: &str) -> Self {
        let prev = TEST_BACKEND_OVERRIDE.with(|cell| cell.borrow_mut().replace(val.to_owned()));
        Self { prev }
    }
}

#[cfg(test)]
impl Drop for TestBackendGuard {
    fn drop(&mut self) {
        TEST_BACKEND_OVERRIDE.with(|cell| {
            *cell.borrow_mut() = self.prev.take();
        });
    }
}

fn read_backend_env() -> Option<String> {
    #[cfg(test)]
    if let Some(v) = TEST_BACKEND_OVERRIDE.with(|cell| cell.borrow().clone()) {
        return Some(v);
    }
    std::env::var("ZAKO_BACKEND").ok()
}

impl BackendRuntime {
    /// Connect to the selected backend using `ZAKO_BACKEND` and display environment variables.
    pub fn new(config: RuntimeConfig) -> Result<(Self, ControlHandle), RuntimeError> {
        let env_backend = read_backend_env();
        let pref = parse_backend_preference(env_backend.as_deref())?;

        match pref {
            BackendPreference::Wayland => {
                let (rt, ctrl) = WaylandRuntime::new(config)?;
                Ok((Self::Wayland(rt), ctrl))
            }
            BackendPreference::X11 => {
                let (rt, ctrl) = X11Runtime::new(config)?;
                Ok((Self::X11(rt), ctrl))
            }
            BackendPreference::Auto => {
                let has_wayland = std::env::var_os("WAYLAND_DISPLAY")
                    .is_some_and(|v| !v.is_empty())
                    || std::env::var_os("WAYLAND_SOCKET").is_some_and(|v| !v.is_empty());
                let has_x11 = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());

                if has_wayland {
                    match WaylandRuntime::new(config.clone()) {
                        Ok((rt, ctrl)) => return Ok((Self::Wayland(rt), ctrl)),
                        Err(wl_err) => {
                            if has_x11 {
                                let (rt, ctrl) = X11Runtime::new(config)?;
                                return Ok((Self::X11(rt), ctrl));
                            }
                            return Err(wl_err);
                        }
                    }
                }

                if has_x11 {
                    let (rt, ctrl) = X11Runtime::new(config)?;
                    return Ok((Self::X11(rt), ctrl));
                }

                let (rt, ctrl) = WaylandRuntime::new(config)?;
                Ok((Self::Wayland(rt), ctrl))
            }
        }
    }

    #[cfg(test)]
    pub fn is_x11(&self) -> bool {
        matches!(self, Self::X11(_))
    }

    pub fn ensure_ready_queued(&mut self) {
        match self {
            Self::Wayland(r) => r.ensure_ready_queued(),
            Self::X11(r) => r.ensure_ready_queued(),
        }
    }

    pub fn is_exited(&self) -> bool {
        match self {
            Self::Wayland(r) => r.is_exited(),
            Self::X11(r) => r.is_exited(),
        }
    }

    pub fn dispatch_once(&mut self, timeout: Option<Duration>) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.dispatch_once(timeout),
            Self::X11(r) => r.dispatch_once(timeout),
        }
    }

    pub fn has_window(&self, window_id: u64) -> bool {
        match self {
            Self::Wayland(r) => r.has_window(window_id),
            Self::X11(r) => r.has_window(window_id),
        }
    }

    pub fn pop_pending_event(&mut self) -> Option<PendingEvent> {
        match self {
            Self::Wayland(r) => r.pop_pending_event(),
            Self::X11(r) => r.pop_pending_event(),
        }
    }

    pub fn confirm_quit(&mut self) {
        match self {
            Self::Wayland(r) => r.confirm_quit(),
            Self::X11(r) => r.confirm_quit(),
        }
    }

    pub fn cancel_quit(&mut self) {
        match self {
            Self::Wayland(r) => r.cancel_quit(),
            Self::X11(r) => r.cancel_quit(),
        }
    }

    pub fn pump_protocol_nonblocking(&mut self) {
        match self {
            Self::Wayland(r) => r.pump_protocol_nonblocking(),
            Self::X11(r) => r.pump_protocol_nonblocking(),
        }
    }

    pub fn flush(&self) {
        match self {
            Self::Wayland(r) => r.flush(),
            Self::X11(r) => r.flush(),
        }
    }

    pub fn is_dark(&self) -> bool {
        match self {
            Self::Wayland(r) => r.is_dark(),
            Self::X11(r) => r.is_dark(),
        }
    }

    pub fn set_activation_token(&mut self, token: Option<String>) {
        match self {
            Self::Wayland(r) => r.set_activation_token(token),
            Self::X11(r) => r.set_activation_token(token),
        }
    }

    pub fn take_activation_token(&mut self) -> Option<String> {
        match self {
            Self::Wayland(r) => r.take_activation_token(),
            Self::X11(r) => r.take_activation_token(),
        }
    }

    pub fn portal_worker(&self) -> Arc<PortalWorker> {
        match self {
            Self::Wayland(r) => r.portal_worker(),
            Self::X11(r) => r.portal_worker(),
        }
    }

    pub fn displays(&self) -> Vec<DisplayInfo> {
        match self {
            Self::Wayland(r) => r.displays(),
            Self::X11(r) => r.displays(),
        }
    }

    // ── Window Operations ───────────────────────────────────────────────────

    pub fn create_window(&mut self, params: WindowCreateParams) -> Result<u64, RuntimeError> {
        match self {
            Self::Wayland(r) => r.create_window(params),
            Self::X11(r) => r.create_window(params),
        }
    }

    pub fn destroy_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.destroy_window(window_id),
            Self::X11(r) => r.destroy_window(window_id),
        }
    }

    pub fn show_window(&mut self, window_id: u64, inactive: bool) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.show_window(window_id, inactive),
            Self::X11(r) => r.show_window(window_id, inactive),
        }
    }

    pub fn hide_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.hide_window(window_id),
            Self::X11(r) => r.hide_window(window_id),
        }
    }

    pub fn is_window_visible(&self, window_id: u64) -> Result<bool, RuntimeError> {
        match self {
            Self::Wayland(r) => r.is_window_visible(window_id),
            Self::X11(r) => r.is_window_visible(window_id),
        }
    }

    pub fn request_close_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.request_close_window(window_id),
            Self::X11(r) => r.request_close_window(window_id),
        }
    }

    pub fn close_window_confirmed(&mut self, window_id: u64) {
        match self {
            Self::Wayland(r) => r.close_window_confirmed(window_id),
            Self::X11(r) => r.close_window_confirmed(window_id),
        }
    }

    pub fn set_window_title(&mut self, window_id: u64, title: String) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.set_window_title(window_id, title),
            Self::X11(r) => r.set_window_title(window_id, title),
        }
    }

    pub fn set_window_bounds(&mut self, window_id: u64, bounds: Rect) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.set_window_bounds(window_id, bounds),
            Self::X11(r) => r.set_window_bounds(window_id, bounds),
        }
    }

    pub fn get_window_bounds(&self, window_id: u64) -> Result<Rect, RuntimeError> {
        match self {
            Self::Wayland(r) => r.get_window_bounds(window_id),
            Self::X11(r) => r.get_window_bounds(window_id),
        }
    }

    pub fn set_window_min_size(&mut self, window_id: u64, size: Size) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.set_window_min_size(window_id, size),
            Self::X11(r) => r.set_window_min_size(window_id, size),
        }
    }

    pub fn set_window_max_size(&mut self, window_id: u64, size: Size) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.set_window_max_size(window_id, size),
            Self::X11(r) => r.set_window_max_size(window_id, size),
        }
    }

    pub fn set_window_resizable(
        &mut self,
        window_id: u64,
        resizable: bool,
    ) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.set_window_resizable(window_id, resizable),
            Self::X11(r) => r.set_window_resizable(window_id, resizable),
        }
    }

    pub fn focus_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.focus_window(window_id),
            Self::X11(r) => r.focus_window(window_id),
        }
    }

    pub fn blur_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.blur_window(window_id),
            Self::X11(r) => r.blur_window(window_id),
        }
    }

    pub fn is_window_focused(&self, window_id: u64) -> Result<bool, RuntimeError> {
        match self {
            Self::Wayland(r) => r.is_window_focused(window_id),
            Self::X11(r) => r.is_window_focused(window_id),
        }
    }

    pub fn minimize_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.minimize_window(window_id),
            Self::X11(r) => r.minimize_window(window_id),
        }
    }

    pub fn set_window_maximized(
        &mut self,
        window_id: u64,
        maximized: bool,
    ) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.set_window_maximized(window_id, maximized),
            Self::X11(r) => r.set_window_maximized(window_id, maximized),
        }
    }

    pub fn set_window_fullscreen(
        &mut self,
        window_id: u64,
        fullscreen: bool,
    ) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.set_window_fullscreen(window_id, fullscreen),
            Self::X11(r) => r.set_window_fullscreen(window_id, fullscreen),
        }
    }

    pub fn set_always_on_top(
        &mut self,
        window_id: u64,
        always_on_top: bool,
    ) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.set_always_on_top(window_id, always_on_top),
            Self::X11(r) => r.set_always_on_top(window_id, always_on_top),
        }
    }

    pub fn set_window_skip_taskbar(
        &mut self,
        window_id: u64,
        skip_taskbar: bool,
    ) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => {
                let _ = r.is_window_visible(window_id)?;
                Err(RuntimeError::Unsupported(
                    "skip_taskbar is not supported on Wayland".into(),
                ))
            }
            Self::X11(r) => r.set_window_skip_taskbar(window_id, skip_taskbar),
        }
    }

    pub fn set_window_opacity(
        &mut self,
        window_id: u64,
        opacity: f64,
    ) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => {
                let _ = r.is_window_visible(window_id)?;
                Err(RuntimeError::Unsupported(
                    "window opacity is not supported on Wayland".into(),
                ))
            }
            Self::X11(r) => r.set_window_opacity(window_id, opacity),
        }
    }

    pub fn set_window_ignore_mouse_events(
        &mut self,
        window_id: u64,
        ignore: bool,
    ) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.set_window_ignore_mouse_events(window_id, ignore),
            Self::X11(r) => r.set_window_ignore_mouse_events(window_id, ignore),
        }
    }

    pub fn window_ignores_mouse_events(&self, window_id: u64) -> Result<bool, RuntimeError> {
        match self {
            Self::Wayland(r) => r.window_ignores_mouse_events(window_id),
            Self::X11(r) => r.window_ignores_mouse_events(window_id),
        }
    }

    pub fn set_window_input_region(
        &mut self,
        window_id: u64,
        region: InputRegion,
    ) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.set_window_input_region(window_id, region),
            Self::X11(r) => r.set_window_input_region(window_id, region),
        }
    }

    pub fn start_window_drag(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.start_window_drag(window_id),
            Self::X11(r) => r.start_window_drag(window_id),
        }
    }

    pub fn start_window_resize(
        &mut self,
        window_id: u64,
        edge: ResizeEdge,
    ) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.start_window_resize(window_id, edge),
            Self::X11(r) => r.start_window_resize(window_id, edge),
        }
    }

    // ── Surface Operations ──────────────────────────────────────────────────

    pub fn surface_metrics(&self, window_id: u64) -> Result<SurfaceMetrics, RuntimeError> {
        match self {
            Self::Wayland(r) => r.surface_metrics(window_id),
            Self::X11(r) => r.surface_metrics(window_id),
        }
    }

    pub fn surface_request_frame(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.surface_request_frame(window_id),
            Self::X11(r) => r.surface_request_frame(window_id),
        }
    }

    pub fn surface_is_occluded(&self, window_id: u64) -> Result<bool, RuntimeError> {
        match self {
            Self::Wayland(r) => r.surface_is_occluded(window_id),
            Self::X11(r) => r.surface_is_occluded(window_id),
        }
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
        match self {
            Self::Wayland(r) => {
                r.surface_present_damage(window_id, pixels, stride, width, height, format, damage)
            }
            Self::X11(r) => {
                r.surface_present_damage(window_id, pixels, stride, width, height, format, damage)
            }
        }
    }

    pub fn surface_set_cursor(
        &mut self,
        window_id: u64,
        shape: CursorShape,
    ) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.surface_set_cursor(window_id, shape),
            Self::X11(r) => r.surface_set_cursor(window_id, shape),
        }
    }

    pub fn surface_set_text_input(
        &mut self,
        window_id: u64,
        params: TextInputParams,
    ) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.surface_set_text_input(window_id, params),
            Self::X11(r) => r.surface_set_text_input(window_id, params),
        }
    }

    pub fn surface_native_handles(&mut self, window_id: u64) -> Result<NativeHandles, RuntimeError> {
        match self {
            Self::Wayland(r) => r.surface_native_handles(window_id),
            Self::X11(r) => {
                let _ = r.is_window_visible(window_id)?;
                Err(RuntimeError::Unsupported(
                    "Wayland native handles are unsupported on X11".into(),
                ))
            }
        }
    }

    pub fn surface_egl_window_create(
        &mut self,
        window_id: u64,
        width: i32,
        height: i32,
    ) -> Result<*mut c_void, RuntimeError> {
        match self {
            Self::Wayland(r) => r.surface_egl_window_create(window_id, width, height),
            Self::X11(_) => Err(RuntimeError::Unsupported(
                "wl_egl_window is unsupported on X11".into(),
            )),
        }
    }

    pub fn surface_egl_window_resize(
        &mut self,
        window_id: u64,
        width: i32,
        height: i32,
        dx: i32,
        dy: i32,
    ) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.surface_egl_window_resize(window_id, width, height, dx, dy),
            Self::X11(_) => Err(RuntimeError::Unsupported(
                "wl_egl_window is unsupported on X11".into(),
            )),
        }
    }

    pub fn surface_egl_window_destroy(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.surface_egl_window_destroy(window_id),
            Self::X11(_) => Err(RuntimeError::Unsupported(
                "wl_egl_window is unsupported on X11".into(),
            )),
        }
    }

    // ── Clipboard Operations ────────────────────────────────────────────────

    pub fn clipboard_write_text(&mut self, text: String) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.clipboard_write_text(text),
            Self::X11(r) => r.clipboard_write_text(text),
        }
    }

    pub fn clipboard_write_png(&mut self, png: Vec<u8>) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.clipboard_write_png(png),
            Self::X11(r) => r.clipboard_write_png(png),
        }
    }

    pub fn clipboard_read_text(&self) -> Result<Vec<u8>, RuntimeError> {
        match self {
            Self::Wayland(r) => r.clipboard_read_text(),
            Self::X11(r) => r.clipboard_read_text(),
        }
    }

    pub fn clipboard_read_png(&self) -> Result<Vec<u8>, RuntimeError> {
        match self {
            Self::Wayland(r) => r.clipboard_read_png(),
            Self::X11(r) => r.clipboard_read_png(),
        }
    }

    pub fn clipboard_formats(&self) -> u32 {
        match self {
            Self::Wayland(r) => r.clipboard_formats(),
            Self::X11(r) => r.clipboard_formats(),
        }
    }

    pub fn clipboard_clear(&mut self) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.clipboard_clear(),
            Self::X11(r) => r.clipboard_clear(),
        }
    }

    // ── Tray Operations ─────────────────────────────────────────────────────

    pub fn create_tray(&mut self, params: TrayCreateParams) -> Result<u64, RuntimeError> {
        match self {
            Self::Wayland(r) => r.create_tray(params),
            Self::X11(r) => r.create_tray(params),
        }
    }

    pub fn destroy_tray(&mut self, tray_id: u64) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.destroy_tray(tray_id),
            Self::X11(r) => r.destroy_tray(tray_id),
        }
    }

    pub fn set_tray_tooltip(&self, tray_id: u64, tooltip: String) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.set_tray_tooltip(tray_id, tooltip),
            Self::X11(r) => r.set_tray_tooltip(tray_id, tooltip),
        }
    }

    pub fn set_tray_title(&self, tray_id: u64, title: String) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.set_tray_title(tray_id, title),
            Self::X11(r) => r.set_tray_title(tray_id, title),
        }
    }

    pub fn set_tray_visible(&self, tray_id: u64, visible: bool) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.set_tray_visible(tray_id, visible),
            Self::X11(r) => r.set_tray_visible(tray_id, visible),
        }
    }

    pub fn set_tray_activatable(&self, tray_id: u64, activatable: bool) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.set_tray_activatable(tray_id, activatable),
            Self::X11(r) => r.set_tray_activatable(tray_id, activatable),
        }
    }

    pub fn set_tray_menu_json(&self, tray_id: u64, menu_json: &str) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.set_tray_menu_json(tray_id, menu_json),
            Self::X11(r) => r.set_tray_menu_json(tray_id, menu_json),
        }
    }

    pub fn set_tray_icon_rgba(
        &self,
        tray_id: u64,
        pixels: Option<&[u8]>,
        width: u32,
        height: u32,
        format: PixelFormat,
    ) -> Result<(), RuntimeError> {
        match self {
            Self::Wayland(r) => r.set_tray_icon_rgba(tray_id, pixels, width, height, format),
            Self::X11(r) => r.set_tray_icon_rgba(tray_id, pixels, width, height, format),
        }
    }
}
