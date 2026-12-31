//! Managed `wl_egl_window` lifecycle bound to a [`WaylandRuntime`] window surface.
//!
//! When built without `feature = "egl"`, all three operations cleanly return
//! [`WaylandError::Unsupported`] with zero EGL / `libloading` dependencies.

use std::ffi::c_void;

use crate::{WaylandError, WaylandRuntime};

impl WaylandRuntime {
    /// Create and attach a managed `wl_egl_window` to a mapped window surface.
    ///
    /// The returned raw `wl_egl_window*` pointer remains valid until
    /// [`Self::surface_egl_window_destroy`], window hide/unmap/remap, window
    /// destroy, or runtime drop—each of which tears down `wl_egl_window`
    /// strictly before the underlying `wl_surface` is destroyed.
    pub fn surface_egl_window_create(
        &mut self,
        window_id: u64,
        width: i32,
        height: i32,
    ) -> Result<*mut c_void, WaylandError> {
        #[cfg(not(feature = "egl"))]
        {
            let _ = (window_id, width, height);
            Err(WaylandError::Unsupported(
                "zakochan built without egl feature".into(),
            ))
        }

        #[cfg(feature = "egl")]
        {
            use std::ptr::NonNull;
            use wayland_client::Proxy;
            use zako_present::egl_window::{EglError, WaylandEglWindow, validate_egl_dimensions};

            validate_egl_dimensions(width, height).map_err(|err| match err {
                EglError::InvalidDimensions { .. } => WaylandError::InvalidArg(err.to_string()),
                other => WaylandError::Backend(other.to_string()),
            })?;

            let Some(win) = self.state.windows.get_mut(&window_id) else {
                return Err(WaylandError::NotFound);
            };
            if win.surface.egl_window.is_some() {
                return Err(WaylandError::AlreadyRunning(
                    "EGL window already exists for this surface; destroy it first".into(),
                ));
            }
            let Some(wl_surf) = win.wl_surface().cloned() else {
                return Err(WaylandError::InvalidArg(
                    "window surface is not mapped".into(),
                ));
            };
            let Some(raw_surface) = NonNull::new(wl_surf.id().as_ptr().cast::<c_void>()) else {
                return Err(WaylandError::Backend(
                    "mapped wl_surface has null proxy pointer".into(),
                ));
            };

            // Safety: `win.surface.egl_window` is the first field of `ShmSurfaceState`
            // and is dropped in `detach_protocols()` and before `win.role` on
            // `ManagedWindow` drop, strictly preceding `wl_surface` destruction.
            let egl_win = unsafe { WaylandEglWindow::new(raw_surface, width, height) }.map_err(
                |err| match err {
                    EglError::InvalidDimensions { .. } => WaylandError::InvalidArg(err.to_string()),
                    other => WaylandError::Backend(other.to_string()),
                },
            )?;
            let ptr = egl_win.as_ptr().as_ptr();
            win.surface.egl_window = Some(egl_win);
            win.surface.external_gpu_active = true;
            win.surface.sync_viewport_scale(&wl_surf);
            win.surface.flush_pending_frame_request(&wl_surf, &self.state.qh);
            let _ = self.state.conn.flush();
            Ok(ptr)
        }
    }

    /// Resize the managed `wl_egl_window` attached to `window_id`.
    pub fn surface_egl_window_resize(
        &mut self,
        window_id: u64,
        width: i32,
        height: i32,
        dx: i32,
        dy: i32,
    ) -> Result<(), WaylandError> {
        #[cfg(not(feature = "egl"))]
        {
            let _ = (window_id, width, height, dx, dy);
            Err(WaylandError::Unsupported(
                "zakochan built without egl feature".into(),
            ))
        }

        #[cfg(feature = "egl")]
        {
            use zako_present::egl_window::{EglError, validate_egl_dimensions};

            validate_egl_dimensions(width, height).map_err(|err| match err {
                EglError::InvalidDimensions { .. } => WaylandError::InvalidArg(err.to_string()),
                other => WaylandError::Backend(other.to_string()),
            })?;

            let Some(win) = self.state.windows.get_mut(&window_id) else {
                return Err(WaylandError::NotFound);
            };
            let Some(egl_win) = win.surface.egl_window.as_mut() else {
                return Err(WaylandError::NotFound);
            };
            egl_win.resize(width, height, dx, dy).map_err(|err| match err {
                EglError::InvalidDimensions { .. } => WaylandError::InvalidArg(err.to_string()),
                other => WaylandError::Backend(other.to_string()),
            })?;
            if let Some(wl_surf) = win.wl_surface().cloned() {
                win.surface.sync_viewport_scale(&wl_surf);
            }
            let _ = self.state.conn.flush();
            Ok(())
        }
    }

    /// Destroy the managed `wl_egl_window` attached to `window_id` (idempotent
    /// if the window exists but currently has no attached EGL window).
    pub fn surface_egl_window_destroy(&mut self, window_id: u64) -> Result<(), WaylandError> {
        #[cfg(not(feature = "egl"))]
        {
            let _ = window_id;
            Err(WaylandError::Unsupported(
                "zakochan built without egl feature".into(),
            ))
        }

        #[cfg(feature = "egl")]
        {
            let Some(win) = self.state.windows.get_mut(&window_id) else {
                return Err(WaylandError::NotFound);
            };
            win.surface.egl_window = None;
            let _ = self.state.conn.flush();
            Ok(())
        }
    }
}
