//! Dynamic `libwayland-egl.so.1` and `libEGL.so.1` FFI symbol tables and constants.

use std::ffi::{c_int, c_uint, c_void};
use std::sync::OnceLock;

use libloading::Library;

use crate::egl_window::EglError;

pub(crate) type WlEglWindowCreateFn =
    unsafe extern "C" fn(surface: *mut c_void, width: c_int, height: c_int) -> *mut c_void;
pub(crate) type WlEglWindowResizeFn =
    unsafe extern "C" fn(egl_window: *mut c_void, width: c_int, height: c_int, dx: c_int, dy: c_int);
pub(crate) type WlEglWindowGetAttachedSizeFn =
    unsafe extern "C" fn(egl_window: *mut c_void, width: *mut c_int, height: *mut c_int);
pub(crate) type WlEglWindowDestroyFn = unsafe extern "C" fn(egl_window: *mut c_void);

pub(crate) type EglBoolean = c_uint;
pub(crate) type EglEnum = c_uint;
pub(crate) type EglInt = i32;
pub(crate) type EglDisplay = *mut c_void;
pub(crate) type EglConfig = *mut c_void;
pub(crate) type EglSurface = *mut c_void;
pub(crate) type EglContext = *mut c_void;

pub(crate) const EGL_FALSE: EglBoolean = 0;
pub(crate) const EGL_NONE: EglInt = 0x3038;
pub(crate) const EGL_ALPHA_SIZE: EglInt = 0x3021;
pub(crate) const EGL_BLUE_SIZE: EglInt = 0x3022;
pub(crate) const EGL_GREEN_SIZE: EglInt = 0x3023;
pub(crate) const EGL_RED_SIZE: EglInt = 0x3024;
pub(crate) const EGL_SAMPLES: EglInt = 0x3031;
pub(crate) const EGL_SURFACE_TYPE: EglInt = 0x3033;
pub(crate) const EGL_COLOR_BUFFER_TYPE: EglInt = 0x303F;
pub(crate) const EGL_RENDERABLE_TYPE: EglInt = 0x3040;
pub(crate) const EGL_DRAW: EglInt = 0x3059;
pub(crate) const EGL_READ: EglInt = 0x305A;
pub(crate) const EGL_RGB_BUFFER: EglInt = 0x308E;
pub(crate) const EGL_WINDOW_BIT: EglInt = 0x0004;
pub(crate) const EGL_OPENGL_BIT: EglInt = 0x0008;
pub(crate) const EGL_OPENGL_ES3_BIT: EglInt = 0x0040;
pub(crate) const EGL_OPENGL_ES_API: EglEnum = 0x30A0;
pub(crate) const EGL_OPENGL_API: EglEnum = 0x30A2;
pub(crate) const EGL_CONTEXT_MAJOR_VERSION: EglInt = 0x3098;
pub(crate) const EGL_CONTEXT_MINOR_VERSION: EglInt = 0x30FB;
pub(crate) const EGL_CONTEXT_OPENGL_PROFILE_MASK: EglInt = 0x30FD;
pub(crate) const EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT: EglInt = 0x0000_0001;
pub(crate) const EGL_PLATFORM_WAYLAND_KHR: EglEnum = 0x31D8;

pub(crate) type EglGetPlatformDisplayFn = unsafe extern "C" fn(
    platform: EglEnum,
    native_display: *mut c_void,
    attrib_list: *const isize,
) -> EglDisplay;
pub(crate) type EglGetDisplayFn = unsafe extern "C" fn(display_id: *mut c_void) -> EglDisplay;
pub(crate) type EglInitializeFn =
    unsafe extern "C" fn(dpy: EglDisplay, major: *mut EglInt, minor: *mut EglInt) -> EglBoolean;
pub(crate) type EglBindApiFn = unsafe extern "C" fn(api: EglEnum) -> EglBoolean;
pub(crate) type EglQueryApiFn = unsafe extern "C" fn() -> EglEnum;
pub(crate) type EglChooseConfigFn = unsafe extern "C" fn(
    dpy: EglDisplay,
    attrib_list: *const EglInt,
    configs: *mut EglConfig,
    config_size: EglInt,
    num_config: *mut EglInt,
) -> EglBoolean;
pub(crate) type EglGetConfigAttribFn = unsafe extern "C" fn(
    dpy: EglDisplay,
    config: EglConfig,
    attribute: EglInt,
    value: *mut EglInt,
) -> EglBoolean;
pub(crate) type EglCreateWindowSurfaceFn = unsafe extern "C" fn(
    dpy: EglDisplay,
    config: EglConfig,
    win: *mut c_void,
    attrib_list: *const EglInt,
) -> EglSurface;
pub(crate) type EglCreateContextFn = unsafe extern "C" fn(
    dpy: EglDisplay,
    config: EglConfig,
    share_context: EglContext,
    attrib_list: *const EglInt,
) -> EglContext;
pub(crate) type EglMakeCurrentFn = unsafe extern "C" fn(
    dpy: EglDisplay,
    draw: EglSurface,
    read: EglSurface,
    ctx: EglContext,
) -> EglBoolean;
pub(crate) type EglGetCurrentContextFn = unsafe extern "C" fn() -> EglContext;
pub(crate) type EglGetCurrentSurfaceFn = unsafe extern "C" fn(readdraw: EglInt) -> EglSurface;
pub(crate) type EglSwapIntervalFn =
    unsafe extern "C" fn(dpy: EglDisplay, interval: EglInt) -> EglBoolean;
pub(crate) type EglSwapBuffersFn =
    unsafe extern "C" fn(dpy: EglDisplay, surface: EglSurface) -> EglBoolean;
pub(crate) type EglDestroySurfaceFn =
    unsafe extern "C" fn(dpy: EglDisplay, surface: EglSurface) -> EglBoolean;
pub(crate) type EglDestroyContextFn =
    unsafe extern "C" fn(dpy: EglDisplay, ctx: EglContext) -> EglBoolean;
pub(crate) type EglGetErrorFn = unsafe extern "C" fn() -> EglInt;

pub(crate) struct WaylandEglApi {
    _lib: Library,
    pub(crate) create: WlEglWindowCreateFn,
    pub(crate) resize: WlEglWindowResizeFn,
    pub(crate) get_attached_size: WlEglWindowGetAttachedSizeFn,
    pub(crate) destroy: WlEglWindowDestroyFn,
}

// Safety: `WaylandEglApi` holds an immutable `Library` handle and plain C
// function pointers loaded once for the lifetime of the process.
unsafe impl Send for WaylandEglApi {}
unsafe impl Sync for WaylandEglApi {}

/// Cached for the lifetime of the process: keeping Mesa `libwayland-egl.so.1`
/// resident avoids unsafe `dlclose` teardown of driver TLS and global dispatch state.
static WAYLAND_EGL_API: OnceLock<Result<WaylandEglApi, EglError>> = OnceLock::new();

pub(crate) fn wayland_egl_api() -> Result<&'static WaylandEglApi, EglError> {
    WAYLAND_EGL_API
        .get_or_init(|| {
            const LIB_NAME: &str = "libwayland-egl.so.1";
            // Safety: Standard system shared library loaded once and kept alive.
            let lib = unsafe { Library::new(LIB_NAME) }.map_err(|err| EglError::LibraryLoad {
                library: LIB_NAME,
                detail: err.to_string(),
            })?;

            let create = unsafe {
                load_sym::<WlEglWindowCreateFn>(&lib, LIB_NAME, b"wl_egl_window_create\0")?
            };
            let resize = unsafe {
                load_sym::<WlEglWindowResizeFn>(&lib, LIB_NAME, b"wl_egl_window_resize\0")?
            };
            let get_attached_size = unsafe {
                load_sym::<WlEglWindowGetAttachedSizeFn>(
                    &lib,
                    LIB_NAME,
                    b"wl_egl_window_get_attached_size\0",
                )?
            };
            let destroy = unsafe {
                load_sym::<WlEglWindowDestroyFn>(&lib, LIB_NAME, b"wl_egl_window_destroy\0")?
            };

            Ok(WaylandEglApi {
                _lib: lib,
                create,
                resize,
                get_attached_size,
                destroy,
            })
        })
        .as_ref()
        .map_err(Clone::clone)
}

pub(crate) struct EglApiTable {
    _lib: Library,
    pub(crate) get_platform_display: Option<EglGetPlatformDisplayFn>,
    pub(crate) get_display: EglGetDisplayFn,
    pub(crate) initialize: EglInitializeFn,
    pub(crate) bind_api: EglBindApiFn,
    pub(crate) query_api: EglQueryApiFn,
    pub(crate) choose_config: EglChooseConfigFn,
    pub(crate) get_config_attrib: EglGetConfigAttribFn,
    pub(crate) create_window_surface: EglCreateWindowSurfaceFn,
    pub(crate) create_context: EglCreateContextFn,
    pub(crate) make_current: EglMakeCurrentFn,
    pub(crate) get_current_context: EglGetCurrentContextFn,
    pub(crate) get_current_surface: EglGetCurrentSurfaceFn,
    pub(crate) swap_interval: EglSwapIntervalFn,
    pub(crate) swap_buffers: EglSwapBuffersFn,
    pub(crate) destroy_surface: EglDestroySurfaceFn,
    pub(crate) destroy_context: EglDestroyContextFn,
    pub(crate) get_error: EglGetErrorFn,
}

// Safety: `EglApiTable` holds an immutable `Library` handle and plain C
// function pointers loaded once for the lifetime of the process.
unsafe impl Send for EglApiTable {}
unsafe impl Sync for EglApiTable {}

/// Cached for the lifetime of the process: keeping Mesa / libglvnd `libEGL.so.1`
/// resident is strictly safer than unloading driver DSOs via `dlclose`, which can
/// corrupt thread-local GL dispatch tables or atexit handlers in host processes.
static EGL_API: OnceLock<Result<EglApiTable, EglError>> = OnceLock::new();

pub(crate) fn egl_api() -> Result<&'static EglApiTable, EglError> {
    EGL_API
        .get_or_init(|| {
            const LIB_NAME: &str = "libEGL.so.1";
            // Safety: Standard system shared library loaded once and kept alive.
            let lib = unsafe { Library::new(LIB_NAME) }.map_err(|err| EglError::LibraryLoad {
                library: LIB_NAME,
                detail: err.to_string(),
            })?;

            let get_platform_display = unsafe {
                load_sym::<EglGetPlatformDisplayFn>(&lib, LIB_NAME, b"eglGetPlatformDisplay\0")
                    .ok()
            };
            let get_display =
                unsafe { load_sym::<EglGetDisplayFn>(&lib, LIB_NAME, b"eglGetDisplay\0")? };
            let initialize =
                unsafe { load_sym::<EglInitializeFn>(&lib, LIB_NAME, b"eglInitialize\0")? };
            let bind_api = unsafe { load_sym::<EglBindApiFn>(&lib, LIB_NAME, b"eglBindAPI\0")? };
            let query_api =
                unsafe { load_sym::<EglQueryApiFn>(&lib, LIB_NAME, b"eglQueryAPI\0")? };
            let choose_config =
                unsafe { load_sym::<EglChooseConfigFn>(&lib, LIB_NAME, b"eglChooseConfig\0")? };
            let get_config_attrib = unsafe {
                load_sym::<EglGetConfigAttribFn>(&lib, LIB_NAME, b"eglGetConfigAttrib\0")?
            };
            let create_window_surface = unsafe {
                load_sym::<EglCreateWindowSurfaceFn>(&lib, LIB_NAME, b"eglCreateWindowSurface\0")?
            };
            let create_context =
                unsafe { load_sym::<EglCreateContextFn>(&lib, LIB_NAME, b"eglCreateContext\0")? };
            let make_current =
                unsafe { load_sym::<EglMakeCurrentFn>(&lib, LIB_NAME, b"eglMakeCurrent\0")? };
            let get_current_context = unsafe {
                load_sym::<EglGetCurrentContextFn>(&lib, LIB_NAME, b"eglGetCurrentContext\0")?
            };
            let get_current_surface = unsafe {
                load_sym::<EglGetCurrentSurfaceFn>(&lib, LIB_NAME, b"eglGetCurrentSurface\0")?
            };
            let swap_interval =
                unsafe { load_sym::<EglSwapIntervalFn>(&lib, LIB_NAME, b"eglSwapInterval\0")? };
            let swap_buffers =
                unsafe { load_sym::<EglSwapBuffersFn>(&lib, LIB_NAME, b"eglSwapBuffers\0")? };
            let destroy_surface =
                unsafe { load_sym::<EglDestroySurfaceFn>(&lib, LIB_NAME, b"eglDestroySurface\0")? };
            let destroy_context =
                unsafe { load_sym::<EglDestroyContextFn>(&lib, LIB_NAME, b"eglDestroyContext\0")? };
            let get_error =
                unsafe { load_sym::<EglGetErrorFn>(&lib, LIB_NAME, b"eglGetError\0")? };

            Ok(EglApiTable {
                _lib: lib,
                get_platform_display,
                get_display,
                initialize,
                bind_api,
                query_api,
                choose_config,
                get_config_attrib,
                create_window_surface,
                create_context,
                make_current,
                get_current_context,
                get_current_surface,
                swap_interval,
                swap_buffers,
                destroy_surface,
                destroy_context,
                get_error,
            })
        })
        .as_ref()
        .map_err(Clone::clone)
}

unsafe fn load_sym<T: Copy>(
    lib: &Library,
    lib_name: &'static str,
    symbol: &'static [u8],
) -> Result<T, EglError> {
    let sym = unsafe { lib.get::<T>(symbol) }.map_err(|_| {
        let name = std::str::from_utf8(&symbol[..symbol.len().saturating_sub(1)])
            .unwrap_or("<non-utf8>");
        EglError::SymbolMissing {
            library: lib_name,
            symbol: name,
        }
    })?;
    Ok(*sym)
}
