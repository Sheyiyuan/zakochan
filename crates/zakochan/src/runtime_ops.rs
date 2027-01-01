//! Surface, clipboard, and system tray operations forwarded by [`super::Runtime`].

use std::ffi::c_void;

use zako_core::{CursorShape, Rect};
use zako_desktop::{
    NativeHandles, PixelFormat, RuntimeError, SurfaceMetrics, TextInputParams, TrayCreateParams,
    TrayMenuNode,
};

use super::{Runtime, RuntimeInner, delegate_runtime, delegate_runtime_mut};

impl Runtime {
    // ── Surface Operations ──────────────────────────────────────────────────

    /// Query logical dimensions, scale factor, and refresh rate for a surface.
    pub fn surface_metrics(&self, window_id: u64) -> Result<SurfaceMetrics, RuntimeError> {
        delegate_runtime!(self, surface_metrics(window_id))
    }

    /// Schedule a frame callback (`SurfaceEventData::Frame`) for a surface.
    pub fn surface_request_frame(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, surface_request_frame(window_id))
    }

    /// Query whether a surface is currently occluded.
    pub fn surface_is_occluded(&self, window_id: u64) -> Result<bool, RuntimeError> {
        delegate_runtime!(self, surface_is_occluded(window_id))
    }

    /// Upload pixel data to a surface via `wl_shm` or X11 `MIT-SHM` with
    /// optional incremental damage rectangles.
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
        delegate_runtime_mut!(
            self,
            surface_present_damage(window_id, pixels, stride, width, height, format, damage)
        )
    }

    /// Set the pointer cursor shape for a surface.
    pub fn surface_set_cursor(
        &mut self,
        window_id: u64,
        shape: CursorShape,
    ) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, surface_set_cursor(window_id, shape))
    }

    /// Update IME / text-input state, caret rectangle, and surrounding text.
    pub fn surface_set_text_input(
        &mut self,
        window_id: u64,
        params: TextInputParams,
    ) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, surface_set_text_input(window_id, params))
    }

    /// Retrieve raw Wayland `wl_display` / `wl_surface` handles for GPU
    /// integration (returns [`RuntimeError::Unsupported`] on X11).
    pub fn surface_native_handles(&mut self, window_id: u64) -> Result<NativeHandles, RuntimeError> {
        #[cfg(not(any(feature = "wayland", feature = "x11")))]
        let _ = window_id;
        match &mut self.inner {
            #[cfg(feature = "wayland")]
            RuntimeInner::Wayland(r) => r.surface_native_handles(window_id),
            #[cfg(feature = "x11")]
            RuntimeInner::X11(r) => {
                let _ = r.is_window_visible(window_id)?;
                Err(RuntimeError::Unsupported(
                    "Wayland native handles are unsupported on X11".into(),
                ))
            }
            #[cfg(not(any(feature = "wayland", feature = "x11")))]
            RuntimeInner::Disabled(never) => match *never {},
        }
    }

    /// Create a managed `wl_egl_window` for `window_id` (requires Wayland + `egl` feature).
    pub fn surface_egl_window_create(
        &mut self,
        window_id: u64,
        width: i32,
        height: i32,
    ) -> Result<*mut c_void, RuntimeError> {
        #[cfg(not(any(feature = "wayland", feature = "x11")))]
        let _ = (window_id, width, height);
        match &mut self.inner {
            #[cfg(feature = "wayland")]
            RuntimeInner::Wayland(r) => r.surface_egl_window_create(window_id, width, height),
            #[cfg(feature = "x11")]
            RuntimeInner::X11(_) => {
                let _ = (window_id, width, height);
                Err(RuntimeError::Unsupported(
                    "wl_egl_window is unsupported on X11".into(),
                ))
            }
            #[cfg(not(any(feature = "wayland", feature = "x11")))]
            RuntimeInner::Disabled(never) => match *never {},
        }
    }

    /// Resize a managed `wl_egl_window` (requires Wayland + `egl` feature).
    pub fn surface_egl_window_resize(
        &mut self,
        window_id: u64,
        width: i32,
        height: i32,
        dx: i32,
        dy: i32,
    ) -> Result<(), RuntimeError> {
        #[cfg(not(any(feature = "wayland", feature = "x11")))]
        let _ = (window_id, width, height, dx, dy);
        match &mut self.inner {
            #[cfg(feature = "wayland")]
            RuntimeInner::Wayland(r) => r.surface_egl_window_resize(window_id, width, height, dx, dy),
            #[cfg(feature = "x11")]
            RuntimeInner::X11(_) => {
                let _ = (window_id, width, height, dx, dy);
                Err(RuntimeError::Unsupported(
                    "wl_egl_window is unsupported on X11".into(),
                ))
            }
            #[cfg(not(any(feature = "wayland", feature = "x11")))]
            RuntimeInner::Disabled(never) => match *never {},
        }
    }

    /// Destroy a managed `wl_egl_window` (requires Wayland + `egl` feature).
    pub fn surface_egl_window_destroy(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        #[cfg(not(any(feature = "wayland", feature = "x11")))]
        let _ = window_id;
        match &mut self.inner {
            #[cfg(feature = "wayland")]
            RuntimeInner::Wayland(r) => r.surface_egl_window_destroy(window_id),
            #[cfg(feature = "x11")]
            RuntimeInner::X11(_) => {
                let _ = window_id;
                Err(RuntimeError::Unsupported(
                    "wl_egl_window is unsupported on X11".into(),
                ))
            }
            #[cfg(not(any(feature = "wayland", feature = "x11")))]
            RuntimeInner::Disabled(never) => match *never {},
        }
    }

    // ── Clipboard Operations ────────────────────────────────────────────────

    /// Write UTF-8 text to the system clipboard.
    pub fn clipboard_write_text(&mut self, text: String) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, clipboard_write_text(text))
    }

    /// Write PNG-encoded image bytes to the system clipboard.
    pub fn clipboard_write_png(&mut self, png: Vec<u8>) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, clipboard_write_png(png))
    }

    /// Read UTF-8 text bytes from the system clipboard.
    pub fn clipboard_read_text(&self) -> Result<Vec<u8>, RuntimeError> {
        delegate_runtime!(self, clipboard_read_text())
    }

    /// Read PNG-encoded image bytes from the system clipboard.
    pub fn clipboard_read_png(&self) -> Result<Vec<u8>, RuntimeError> {
        delegate_runtime!(self, clipboard_read_png())
    }

    /// Return a bitmask of currently available clipboard formats (`CLIPBOARD_FORMAT_*`).
    pub fn clipboard_formats(&self) -> u32 {
        delegate_runtime!(self, clipboard_formats())
    }

    /// Clear clipboard contents owned by this application.
    pub fn clipboard_clear(&mut self) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, clipboard_clear())
    }

    // ── Tray Operations ─────────────────────────────────────────────────────

    /// Create a StatusNotifierItem (`ksni`) system tray icon and return its ID.
    pub fn create_tray(&mut self, params: TrayCreateParams) -> Result<u64, RuntimeError> {
        delegate_runtime_mut!(self, create_tray(params))
    }

    /// Destroy an existing system tray icon.
    pub fn destroy_tray(&mut self, tray_id: u64) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, destroy_tray(tray_id))
    }

    /// Update a tray icon's tooltip text.
    pub fn set_tray_tooltip(&self, tray_id: u64, tooltip: String) -> Result<(), RuntimeError> {
        delegate_runtime!(self, set_tray_tooltip(tray_id, tooltip))
    }

    /// Update a tray icon's title.
    pub fn set_tray_title(&self, tray_id: u64, title: String) -> Result<(), RuntimeError> {
        delegate_runtime!(self, set_tray_title(tray_id, title))
    }

    /// Show or hide a tray icon.
    pub fn set_tray_visible(&self, tray_id: u64, visible: bool) -> Result<(), RuntimeError> {
        delegate_runtime!(self, set_tray_visible(tray_id, visible))
    }

    /// Toggle whether left-clicking the tray icon emits `TrayEvent::Clicked`.
    pub fn set_tray_activatable(&self, tray_id: u64, activatable: bool) -> Result<(), RuntimeError> {
        delegate_runtime!(self, set_tray_activatable(tray_id, activatable))
    }

    /// Update a tray icon's DBusMenu structure directly from pure-Rust [`TrayMenuNode`] items.
    pub fn set_tray_menu(
        &mut self,
        tray_id: u64,
        items: Vec<TrayMenuNode>,
    ) -> Result<(), RuntimeError> {
        delegate_runtime_mut!(self, set_tray_menu(tray_id, items))
    }

    /// Update a tray icon's DBusMenu structure from a JSON definition.
    pub fn set_tray_menu_json(&self, tray_id: u64, menu_json: &str) -> Result<(), RuntimeError> {
        delegate_runtime!(self, set_tray_menu_json(tray_id, menu_json))
    }

    /// Update a tray icon's bitmap image from raw pixel data.
    pub fn set_tray_icon_rgba(
        &self,
        tray_id: u64,
        pixels: Option<&[u8]>,
        width: u32,
        height: u32,
        format: PixelFormat,
    ) -> Result<(), RuntimeError> {
        delegate_runtime!(
            self,
            set_tray_icon_rgba(tray_id, pixels, width, height, format)
        )
    }

    // ── Activation Token Operations ─────────────────────────────────────────

    /// Request an asynchronous `xdg_activation_v1` startup token associated
    /// with `window_id` and optional target `app_id`.
    ///
    /// Callers (such as application launchers) should invoke this **before**
    /// hiding the window, wait for [`zako_desktop::AppEvent::ActivationToken`],
    /// and then hide the window and spawn the target process.
    ///
    /// On X11, or on Wayland when `xdg_activation_v1` is unavailable or the
    /// window is unmapped, this immediately queues an `ActivationToken` event
    /// with `token: None`.
    pub fn request_activation_token(
        &mut self,
        window_id: u64,
        app_id: Option<&str>,
    ) -> Result<u64, RuntimeError> {
        delegate_runtime_mut!(self, request_activation_token(window_id, app_id))
    }
}
