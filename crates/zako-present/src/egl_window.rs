//! Optional lightweight `wl_egl_window` + EGL 3.3 / GLES 3.0 helper for Wayland.
//!
//! Dynamically loads `libwayland-egl.so.1` and `libEGL.so.1` at runtime via
//! `libloading` with zero compile-time hard links to EGL or Wayland-EGL.

use std::ffi::{c_int, c_void};
use std::fmt;
use std::ptr::{self, NonNull};

use crate::egl_ffi::{
    EGL_ALPHA_SIZE, EGL_BLUE_SIZE, EGL_COLOR_BUFFER_TYPE, EGL_CONTEXT_MAJOR_VERSION,
    EGL_CONTEXT_MINOR_VERSION, EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT,
    EGL_CONTEXT_OPENGL_PROFILE_MASK, EGL_DRAW, EGL_FALSE, EGL_GREEN_SIZE, EGL_NONE,
    EGL_OPENGL_API, EGL_OPENGL_BIT, EGL_OPENGL_ES_API, EGL_OPENGL_ES3_BIT,
    EGL_PLATFORM_WAYLAND_KHR, EGL_READ, EGL_RED_SIZE, EGL_RENDERABLE_TYPE, EGL_RGB_BUFFER,
    EGL_SAMPLES, EGL_SURFACE_TYPE, EGL_WINDOW_BIT, EglApiTable, EglConfig, EglEnum, EglInt,
    WaylandEglApi, egl_api, wayland_egl_api,
};

/// Errors produced by [`WaylandEglWindow`] and [`WaylandEglContext`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EglError {
    InvalidDimensions { width: i32, height: i32 },
    LibraryLoad { library: &'static str, detail: String },
    SymbolMissing { library: &'static str, symbol: &'static str },
    CreateWindowFailed,
    NoMatchingConfig { api: EglApi },
    EglCallFailed { call: &'static str, egl_error: i32 },
}

impl fmt::Display for EglError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDimensions { width, height } => {
                write!(f, "invalid EGL window dimensions: {width}x{height} (must be >= 1)")
            }
            Self::LibraryLoad { library, detail } => {
                write!(f, "failed to dlopen {library}: {detail}")
            }
            Self::SymbolMissing { library, symbol } => {
                write!(f, "missing symbol {symbol} in {library}")
            }
            Self::CreateWindowFailed => write!(f, "wl_egl_window_create returned null"),
            Self::NoMatchingConfig { api } => {
                write!(f, "no matching RGBA 8-8-8-8 RGB EGL config found for {api:?}")
            }
            Self::EglCallFailed { call, egl_error } => {
                write!(f, "{call} failed (EGL error {egl_error:#06x})")
            }
        }
    }
}

impl std::error::Error for EglError {}

/// Graphics API selected by [`WaylandEglContext`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EglApi {
    /// Desktop OpenGL 3.3 Core Profile (preferred for MyGo compatibility).
    OpenGl33Core,
    /// OpenGL ES 3.0 fallback when desktop OpenGL is unavailable.
    OpenGlEs30,
}

impl EglApi {
    const fn as_egl_enum(self) -> EglEnum {
        match self {
            Self::OpenGl33Core => EGL_OPENGL_API,
            Self::OpenGlEs30 => EGL_OPENGL_ES_API,
        }
    }
}

/// Validate `wl_egl_window` width and height (both must be `>= 1`).
pub fn validate_egl_dimensions(width: i32, height: i32) -> Result<(), EglError> {
    if width < 1 || height < 1 {
        return Err(EglError::InvalidDimensions { width, height });
    }
    Ok(())
}

/// Owned RAII wrapper around a dynamically loaded `wl_egl_window*`.
///
/// Must be dropped strictly before the underlying `wl_surface` is destroyed.
pub struct WaylandEglWindow {
    api: &'static WaylandEglApi,
    ptr: NonNull<c_void>,
    width: i32,
    height: i32,
}

impl WaylandEglWindow {
    /// Create a `wl_egl_window` attached to `wl_surface`.
    ///
    /// # Safety
    /// - `wl_surface` must be a valid `wl_surface*` from an active Wayland connection.
    /// - The returned [`WaylandEglWindow`] **must be dropped strictly before**
    ///   `wl_surface` is destroyed.
    pub unsafe fn new(
        wl_surface: NonNull<c_void>,
        width: i32,
        height: i32,
    ) -> Result<Self, EglError> {
        validate_egl_dimensions(width, height)?;
        let api = wayland_egl_api()?;
        let raw = unsafe { (api.create)(wl_surface.as_ptr(), width as c_int, height as c_int) };
        let ptr = NonNull::new(raw).ok_or(EglError::CreateWindowFailed)?;
        Ok(Self {
            api,
            ptr,
            width,
            height,
        })
    }

    /// Resize the `wl_egl_window` to `(width, height)` with top-left attach offset `(dx, dy)`.
    pub fn resize(&mut self, width: i32, height: i32, dx: i32, dy: i32) -> Result<(), EglError> {
        validate_egl_dimensions(width, height)?;
        unsafe {
            (self.api.resize)(
                self.ptr.as_ptr(),
                width as c_int,
                height as c_int,
                dx as c_int,
                dy as c_int,
            );
        }
        self.width = width;
        self.height = height;
        Ok(())
    }

    /// Query the dimensions of the most recently attached buffer on this `wl_egl_window`.
    pub fn attached_size(&self) -> (i32, i32) {
        let mut w: c_int = 0;
        let mut h: c_int = 0;
        unsafe {
            (self.api.get_attached_size)(self.ptr.as_ptr(), &mut w, &mut h);
        }
        (w, h)
    }

    /// Last requested `(width, height)` passed to `new` or `resize`.
    pub fn requested_size(&self) -> (i32, i32) {
        (self.width, self.height)
    }

    /// Return the raw `wl_egl_window*` pointer for `eglCreateWindowSurface`.
    pub fn as_ptr(&self) -> NonNull<c_void> {
        self.ptr
    }
}

impl Drop for WaylandEglWindow {
    fn drop(&mut self) {
        unsafe {
            (self.api.destroy)(self.ptr.as_ptr());
        }
    }
}

/// Lightweight EGL surface + context helper bound to a [`WaylandEglWindow`].
///
/// Prefers OpenGL 3.3 Core Profile (compatible with MyGo's OpenGL 3.3 renderer)
/// with automatic fallback to OpenGL ES 3.0, using an 8-8-8-8 RGBA transparent
/// config and non-blocking `eglSwapInterval(0)`.
///
/// On `Drop`, releases current bindings and destroys `EGLSurface` before
/// `EGLContext`, deliberately preserving the shared `EGLDisplay` (no
/// `eglTerminate`) so other host EGL contexts on the same `wl_display` remain intact.
pub struct WaylandEglContext {
    api: &'static EglApiTable,
    display: NonNull<c_void>,
    surface: NonNull<c_void>,
    context: NonNull<c_void>,
    selected_api: EglApi,
    egl_version: (i32, i32),
}

impl WaylandEglContext {
    /// Create an 8-8-8-8 RGBA EGL surface and context for `(wl_display, egl_window)`.
    ///
    /// # Safety
    /// - `wl_display` must be the valid `wl_display*` owning `egl_window`'s `wl_surface`.
    /// - The returned [`WaylandEglContext`] **must be dropped strictly before**
    ///   `egl_window` and `wl_display` are destroyed.
    pub unsafe fn new(
        wl_display: NonNull<c_void>,
        egl_window: &WaylandEglWindow,
    ) -> Result<Self, EglError> {
        let api = egl_api()?;

        let raw_dpy = if let Some(get_plat) = api.get_platform_display {
            let dpy = unsafe { get_plat(EGL_PLATFORM_WAYLAND_KHR, wl_display.as_ptr(), ptr::null()) };
            if !dpy.is_null() {
                dpy
            } else {
                unsafe { (api.get_display)(wl_display.as_ptr()) }
            }
        } else {
            unsafe { (api.get_display)(wl_display.as_ptr()) }
        };
        let display = NonNull::new(raw_dpy).ok_or_else(|| EglError::EglCallFailed {
            call: "eglGetPlatformDisplay/eglGetDisplay",
            egl_error: unsafe { (api.get_error)() },
        })?;

        let mut major: EglInt = 0;
        let mut minor: EglInt = 0;
        if unsafe { (api.initialize)(display.as_ptr(), &mut major, &mut minor) } == EGL_FALSE {
            return Err(EglError::EglCallFailed {
                call: "eglInitialize",
                egl_error: unsafe { (api.get_error)() },
            });
        }

        // Prefer OpenGL 3.3 Core; fall back to OpenGL ES 3.0 if unavailable.
        let (selected_api, surface, context) =
            match unsafe { try_create_egl_pair(api, display, egl_window, EglApi::OpenGl33Core) } {
                Ok((surf, ctx)) => (EglApi::OpenGl33Core, surf, ctx),
                Err(_) => {
                    let (surf, ctx) = unsafe {
                        try_create_egl_pair(api, display, egl_window, EglApi::OpenGlEs30)?
                    };
                    (EglApi::OpenGlEs30, surf, ctx)
                }
            };

        Ok(Self {
            api,
            display,
            surface,
            context,
            selected_api,
            egl_version: (major, minor),
        })
    }

    const fn selected_api_enum(&self) -> EglEnum {
        self.selected_api.as_egl_enum()
    }

    /// Bind this EGL context and surface as current on the calling thread, and
    /// configure `eglSwapInterval(0)` so `eglSwapBuffers` never stalls Wayland.
    pub fn make_current(&self) -> Result<(), EglError> {
        if unsafe { (self.api.bind_api)(self.selected_api_enum()) } == EGL_FALSE {
            return Err(EglError::EglCallFailed {
                call: "eglBindAPI",
                egl_error: unsafe { (self.api.get_error)() },
            });
        }
        if unsafe {
            (self.api.make_current)(
                self.display.as_ptr(),
                self.surface.as_ptr(),
                self.surface.as_ptr(),
                self.context.as_ptr(),
            )
        } == EGL_FALSE
        {
            return Err(EglError::EglCallFailed {
                call: "eglMakeCurrent",
                egl_error: unsafe { (self.api.get_error)() },
            });
        }
        let _ = self.set_swap_interval(0);
        Ok(())
    }

    /// Unbind the current EGL context for this context's API on the calling thread.
    pub fn release_current(&self) -> Result<(), EglError> {
        if unsafe { (self.api.bind_api)(self.selected_api_enum()) } == EGL_FALSE {
            return Err(EglError::EglCallFailed {
                call: "eglBindAPI",
                egl_error: unsafe { (self.api.get_error)() },
            });
        }
        if unsafe {
            (self.api.make_current)(
                self.display.as_ptr(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        } == EGL_FALSE
        {
            return Err(EglError::EglCallFailed {
                call: "eglMakeCurrent(NULL)",
                egl_error: unsafe { (self.api.get_error)() },
            });
        }
        Ok(())
    }

    /// Set the EGL swap interval (0 = non-blocking on Wayland).
    pub fn set_swap_interval(&self, interval: i32) -> Result<(), EglError> {
        if unsafe { (self.api.swap_interval)(self.display.as_ptr(), interval) } == EGL_FALSE {
            return Err(EglError::EglCallFailed {
                call: "eglSwapInterval",
                egl_error: unsafe { (self.api.get_error)() },
            });
        }
        Ok(())
    }

    /// Present the back buffer to the Wayland compositor.
    pub fn swap_buffers(&self) -> Result<(), EglError> {
        if unsafe { (self.api.swap_buffers)(self.display.as_ptr(), self.surface.as_ptr()) }
            == EGL_FALSE
        {
            return Err(EglError::EglCallFailed {
                call: "eglSwapBuffers",
                egl_error: unsafe { (self.api.get_error)() },
            });
        }
        Ok(())
    }

    pub fn api(&self) -> EglApi {
        self.selected_api
    }

    pub fn egl_version(&self) -> (i32, i32) {
        self.egl_version
    }

    pub fn display(&self) -> NonNull<c_void> {
        self.display
    }

    pub fn surface(&self) -> NonNull<c_void> {
        self.surface
    }

    pub fn context(&self) -> NonNull<c_void> {
        self.context
    }
}

impl Drop for WaylandEglContext {
    fn drop(&mut self) {
        unsafe {
            let prev_api = (self.api.query_api)();
            let _ = (self.api.bind_api)(self.selected_api_enum());

            // Only unbind on the calling thread if THIS context or surface is
            // actually current, so dropping one window never clobbers another
            // window's active EGL context on the same thread.
            let cur_ctx = (self.api.get_current_context)();
            let cur_draw = (self.api.get_current_surface)(EGL_DRAW);
            let cur_read = (self.api.get_current_surface)(EGL_READ);
            if cur_ctx == self.context.as_ptr()
                || cur_draw == self.surface.as_ptr()
                || cur_read == self.surface.as_ptr()
            {
                let _ = (self.api.make_current)(
                    self.display.as_ptr(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                );
            }

            // Strictly destroy Surface before Context; never call eglTerminate
            // on a potentially shared wl_display EGLDisplay.
            let _ = (self.api.destroy_surface)(self.display.as_ptr(), self.surface.as_ptr());
            let _ = (self.api.destroy_context)(self.display.as_ptr(), self.context.as_ptr());

            if prev_api != 0 && prev_api != EGL_NONE as EglEnum {
                let _ = (self.api.bind_api)(prev_api);
            }
        }
    }
}

/// Candidate EGL config attributes used by [`select_exact_rgba8_config`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EglConfigCandidate {
    pub red: i32,
    pub green: i32,
    pub blue: i32,
    pub alpha: i32,
    pub color_buffer_type: i32,
    pub samples: i32,
}

/// Pick the index of the best exact RGBA 8-8-8-8 `EGL_RGB_BUFFER` config,
/// preferring `EGL_SAMPLES == 0` (or the lowest sample count if all are MSAA).
pub(crate) fn select_exact_rgba8_config(candidates: &[EglConfigCandidate]) -> Option<usize> {
    let mut best: Option<(usize, i32)> = None;
    for (idx, c) in candidates.iter().enumerate() {
        if c.red == 8
            && c.green == 8
            && c.blue == 8
            && c.alpha == 8
            && c.color_buffer_type == EGL_RGB_BUFFER
        {
            if c.samples == 0 {
                return Some(idx);
            }
            let samples = c.samples.max(0);
            if best.is_none_or(|(_, best_samples)| samples < best_samples) {
                best = Some((idx, samples));
            }
        }
    }
    best.map(|(idx, _)| idx)
}

unsafe fn query_config_attrib(
    api: &'static EglApiTable,
    display: NonNull<c_void>,
    config: EglConfig,
    attrib: EglInt,
) -> Option<i32> {
    let mut val: EglInt = 0;
    if unsafe { (api.get_config_attrib)(display.as_ptr(), config, attrib, &mut val) } == EGL_FALSE {
        return None;
    }
    Some(val)
}

unsafe fn choose_exact_rgba8_config(
    api: &'static EglApiTable,
    display: NonNull<c_void>,
    renderable_bit: EglInt,
    kind: EglApi,
) -> Result<EglConfig, EglError> {
    let config_attribs: [EglInt; 15] = [
        EGL_SURFACE_TYPE,
        EGL_WINDOW_BIT,
        EGL_COLOR_BUFFER_TYPE,
        EGL_RGB_BUFFER,
        EGL_RED_SIZE,
        8,
        EGL_GREEN_SIZE,
        8,
        EGL_BLUE_SIZE,
        8,
        EGL_ALPHA_SIZE,
        8,
        EGL_RENDERABLE_TYPE,
        renderable_bit,
        EGL_NONE,
    ];

    let mut total: EglInt = 0;
    if unsafe {
        (api.choose_config)(
            display.as_ptr(),
            config_attribs.as_ptr(),
            ptr::null_mut(),
            0,
            &mut total,
        )
    } == EGL_FALSE
    {
        return Err(EglError::EglCallFailed {
            call: "eglChooseConfig",
            egl_error: unsafe { (api.get_error)() },
        });
    }
    if total <= 0 {
        return Err(EglError::NoMatchingConfig { api: kind });
    }

    let mut raw_configs: Vec<EglConfig> = vec![ptr::null_mut(); total as usize];
    let mut fetched: EglInt = 0;
    if unsafe {
        (api.choose_config)(
            display.as_ptr(),
            config_attribs.as_ptr(),
            raw_configs.as_mut_ptr(),
            total,
            &mut fetched,
        )
    } == EGL_FALSE
    {
        return Err(EglError::EglCallFailed {
            call: "eglChooseConfig",
            egl_error: unsafe { (api.get_error)() },
        });
    }
    if fetched <= 0 {
        return Err(EglError::NoMatchingConfig { api: kind });
    }
    raw_configs.truncate((fetched as usize).min(raw_configs.len()));

    let mut candidates = Vec::with_capacity(raw_configs.len());
    let mut valid_configs = Vec::with_capacity(raw_configs.len());
    for cfg in raw_configs {
        if cfg.is_null() {
            continue;
        }
        let (Some(red), Some(green), Some(blue), Some(alpha), Some(color_buffer_type), Some(samples)) = (
            unsafe { query_config_attrib(api, display, cfg, EGL_RED_SIZE) },
            unsafe { query_config_attrib(api, display, cfg, EGL_GREEN_SIZE) },
            unsafe { query_config_attrib(api, display, cfg, EGL_BLUE_SIZE) },
            unsafe { query_config_attrib(api, display, cfg, EGL_ALPHA_SIZE) },
            unsafe { query_config_attrib(api, display, cfg, EGL_COLOR_BUFFER_TYPE) },
            unsafe { query_config_attrib(api, display, cfg, EGL_SAMPLES) },
        ) else {
            continue;
        };
        candidates.push(EglConfigCandidate {
            red,
            green,
            blue,
            alpha,
            color_buffer_type,
            samples,
        });
        valid_configs.push(cfg);
    }

    let idx = select_exact_rgba8_config(&candidates).ok_or(EglError::NoMatchingConfig { api: kind })?;
    Ok(valid_configs[idx])
}

unsafe fn try_create_egl_pair(
    api: &'static EglApiTable,
    display: NonNull<c_void>,
    egl_window: &WaylandEglWindow,
    kind: EglApi,
) -> Result<(NonNull<c_void>, NonNull<c_void>), EglError> {
    let (bind_enum, renderable_bit, ctx_attribs): (EglEnum, EglInt, &[EglInt]) = match kind {
        EglApi::OpenGl33Core => (
            EGL_OPENGL_API,
            EGL_OPENGL_BIT,
            &[
                EGL_CONTEXT_MAJOR_VERSION,
                3,
                EGL_CONTEXT_MINOR_VERSION,
                3,
                EGL_CONTEXT_OPENGL_PROFILE_MASK,
                EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT,
                EGL_NONE,
            ],
        ),
        EglApi::OpenGlEs30 => (
            EGL_OPENGL_ES_API,
            EGL_OPENGL_ES3_BIT,
            &[
                EGL_CONTEXT_MAJOR_VERSION,
                3,
                EGL_CONTEXT_MINOR_VERSION,
                0,
                EGL_NONE,
            ],
        ),
    };

    if unsafe { (api.bind_api)(bind_enum) } == EGL_FALSE {
        return Err(EglError::EglCallFailed {
            call: "eglBindAPI",
            egl_error: unsafe { (api.get_error)() },
        });
    }

    let config = unsafe { choose_exact_rgba8_config(api, display, renderable_bit, kind)? };

    let raw_ctx = unsafe {
        (api.create_context)(
            display.as_ptr(),
            config,
            ptr::null_mut(),
            ctx_attribs.as_ptr(),
        )
    };
    let Some(context) = NonNull::new(raw_ctx) else {
        return Err(EglError::EglCallFailed {
            call: "eglCreateContext",
            egl_error: unsafe { (api.get_error)() },
        });
    };

    let raw_surf = unsafe {
        (api.create_window_surface)(
            display.as_ptr(),
            config,
            egl_window.as_ptr().as_ptr(),
            ptr::null(),
        )
    };
    let Some(surface) = NonNull::new(raw_surf) else {
        let egl_error = unsafe { (api.get_error)() };
        unsafe {
            let _ = (api.destroy_context)(display.as_ptr(), context.as_ptr());
        }
        return Err(EglError::EglCallFailed {
            call: "eglCreateWindowSurface",
            egl_error,
        });
    };

    Ok((surface, context))
}

#[cfg(test)]
#[path = "egl_window_tests.rs"]
mod tests;
