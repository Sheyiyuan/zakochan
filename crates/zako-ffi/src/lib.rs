//! C ABI v0 bindings (`libzakochan.so`) corresponding 1:1 with
//! `crates/zako-ffi/include/zakochan.h`.
//!
//! # Safety Contract
//! All `extern "C"` functions in this crate follow the pointer-validity,
//! borrowing, and thread-affinity rules documented in `docs/abi-v0.md` and
//! `include/zakochan.h`.
#![allow(clippy::missing_safety_doc)]

pub mod abi;
pub mod app;
mod dispatch;
pub mod portal;
pub mod surface;
pub mod tray;
pub mod window;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_cr;
#[cfg(test)]
mod tests_m2;
#[cfg(test)]
mod tests_m3;
#[cfg(test)]
mod tests_x11;

pub use abi::*;
pub use app::*;
pub use portal::*;
pub use surface::*;
pub use tray::*;
pub use window::*;

pub(crate) use dispatch::drain_pending_callbacks;

use std::cell::{Cell, Ref, RefCell, RefMut};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::{self, ThreadId};

use zako_desktop::{ControlHandle, RuntimeError};

pub(crate) use zako_runtime::Runtime as BackendRuntime;

/// Opaque runtime application state owned by `zako-ffi`.
///
/// Thread-safe control methods (`signal`, `wake`, `quit`) operate exclusively
/// on [`Self::control`] and never borrow [`Self::runtime`]. All C callbacks
/// run with zero held `RefCell` borrows and a tracked [`Self::callback_depth`].
pub struct ZakoApp {
    pub(crate) main_thread: ThreadId,
    /// Tracks active calls inside `[thread-safe]` APIs to catch invalid
    /// concurrent `zako_app_destroy` calls.
    pub(crate) in_flight: AtomicUsize,
    /// Active nesting depth of synchronous main-thread C callbacks.
    pub(crate) callback_depth: Cell<usize>,
    /// True while `zako_app_run` is active.
    pub(crate) is_running: Cell<bool>,
    /// Lock-free cross-thread control handle.
    pub(crate) control: ControlHandle,
    /// Immutable C callbacks registered at `zako_app_create`.
    pub(crate) callbacks: ZakoAppCallbacks,
    /// Main-thread-only display backend runtime (Wayland or X11).
    pub(crate) runtime: RefCell<BackendRuntime>,
}

pub(crate) struct InFlightGuard<'a>(&'a ZakoApp);

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        self.0.in_flight.fetch_sub(1, Ordering::Release);
    }
}

pub(crate) struct CallbackDepthGuard<'a>(&'a ZakoApp);

impl<'a> CallbackDepthGuard<'a> {
    pub(crate) fn enter(app: &'a ZakoApp) -> Self {
        app.callback_depth.set(app.callback_depth.get() + 1);
        Self(app)
    }
}

impl Drop for CallbackDepthGuard<'_> {
    fn drop(&mut self) {
        self.0
            .callback_depth
            .set(self.0.callback_depth.get().saturating_sub(1));
    }
}

pub(crate) struct RunGuard<'a>(&'a ZakoApp);

impl<'a> RunGuard<'a> {
    pub(crate) fn enter(app: &'a ZakoApp) -> Result<Self, ZakoStatus> {
        if app.is_running.get() {
            return Err(ZAKO_ERR_ALREADY_RUNNING);
        }
        app.is_running.set(true);
        Ok(Self(app))
    }
}

impl Drop for RunGuard<'_> {
    fn drop(&mut self) {
        self.0.is_running.set(false);
    }
}

impl ZakoApp {
    pub(crate) fn is_main_thread(&self) -> bool {
        thread::current().id() == self.main_thread
    }

    pub(crate) fn enter_thread_safe(&self) -> InFlightGuard<'_> {
        self.in_flight.fetch_add(1, Ordering::Acquire);
        InFlightGuard(self)
    }

    pub(crate) fn try_runtime(&self) -> Result<Ref<'_, BackendRuntime>, ZakoStatus> {
        self.runtime
            .try_borrow()
            .map_err(|_| ZAKO_ERR_ALREADY_RUNNING)
    }

    pub(crate) fn try_runtime_mut(&self) -> Result<RefMut<'_, BackendRuntime>, ZakoStatus> {
        self.runtime
            .try_borrow_mut()
            .map_err(|_| ZAKO_ERR_ALREADY_RUNNING)
    }
}

#[inline]
pub(crate) fn ffi_catch_status(f: impl FnOnce() -> ZakoStatus) -> ZakoStatus {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(ZAKO_ERR_BACKEND)
}

#[inline]
pub(crate) fn ffi_catch_u8(f: impl FnOnce() -> u8) -> u8 {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(0)
}

#[inline]
pub(crate) fn ffi_catch_u32(f: impl FnOnce() -> u32) -> u32 {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(0)
}

#[inline]
pub(crate) fn ffi_catch_void(f: impl FnOnce()) {
    let _ = catch_unwind(AssertUnwindSafe(f));
}

pub(crate) fn map_runtime_err(err: RuntimeError) -> ZakoStatus {
    match err {
        RuntimeError::InvalidArg(_) => ZAKO_ERR_INVALID_ARG,
        RuntimeError::NotFound => ZAKO_ERR_NOT_FOUND,
        RuntimeError::Unsupported(_) => ZAKO_ERR_UNSUPPORTED,
        RuntimeError::Backend(_) => ZAKO_ERR_BACKEND,
        RuntimeError::AlreadyRunning(_) => ZAKO_ERR_ALREADY_RUNNING,
        _ => ZAKO_ERR_BACKEND,
    }
}

pub(crate) use map_runtime_err as map_wayland_err;

/// Validate that `app` is non-null, naturally aligned, and the caller is on the
/// owning main thread before passing `&ZakoApp` to `f`.
pub(crate) unsafe fn with_main_thread<R>(
    app: *const ZakoApp,
    f: impl FnOnce(&ZakoApp) -> R,
) -> Result<R, ZakoStatus> {
    if app.is_null() || !app.is_aligned() {
        return Err(ZAKO_ERR_INVALID_ARG);
    }
    let app_ref = unsafe { &*app };
    if !app_ref.is_main_thread() {
        return Err(ZAKO_ERR_WRONG_THREAD);
    }
    Ok(f(app_ref))
}

pub(crate) unsafe fn with_main_thread_status(
    app: *const ZakoApp,
    f: impl FnOnce(&ZakoApp) -> ZakoStatus,
) -> ZakoStatus {
    ffi_catch_status(|| match unsafe { with_main_thread(app, f) } {
        Ok(status) => status,
        Err(code) => code,
    })
}

pub(crate) unsafe fn with_runtime(
    app: *const ZakoApp,
    f: impl FnOnce(&BackendRuntime) -> ZakoStatus,
) -> ZakoStatus {
    unsafe {
        with_main_thread_status(app, |app_ref| match app_ref.try_runtime() {
            Ok(rt) => f(&rt),
            Err(code) => code,
        })
    }
}

pub(crate) unsafe fn with_runtime_mut(
    app: *const ZakoApp,
    f: impl FnOnce(&mut BackendRuntime) -> ZakoStatus,
) -> ZakoStatus {
    unsafe {
        with_main_thread_status(app, |app_ref| match app_ref.try_runtime_mut() {
            Ok(mut rt) => f(&mut rt),
            Err(code) => code,
        })
    }
}

/// Safely read a `Copy` value from a raw C pointer after checking non-null and natural alignment.
pub(crate) unsafe fn read_aligned_ptr<T: Copy>(ptr: *const T) -> Result<T, ZakoStatus> {
    if ptr.is_null() || !ptr.is_aligned() {
        return Err(ZAKO_ERR_INVALID_ARG);
    }
    Ok(unsafe { *ptr })
}

/// Validate that a writable C out-pointer is non-null and naturally aligned.
pub(crate) fn check_out_ptr<T>(ptr: *mut T) -> Result<(), ZakoStatus> {
    if ptr.is_null() || !ptr.is_aligned() {
        return Err(ZAKO_ERR_INVALID_ARG);
    }
    Ok(())
}

/// Maximum byte length for general FFI config/title/IME/portal/tray strings (4 MiB).
pub(crate) const MAX_FFI_STRING_BYTES: usize = 4 * 1024 * 1024;

/// Maximum byte length for clipboard write payloads (32 MiB, matching read limit).
pub(crate) const MAX_CLIPBOARD_WRITE_BYTES: usize = 32 * 1024 * 1024;

/// Validate an aligned writable C out-pointer and immediately zero-initialize it
/// so any subsequent error path leaves the output safe for `zako_*_free`.
pub(crate) unsafe fn zero_out_ptr<T: Default>(ptr: *mut T) -> Result<(), ZakoStatus> {
    check_out_ptr(ptr)?;
    unsafe {
        *ptr = T::default();
    }
    Ok(())
}

/// Safely write a value through a raw C out-pointer after checking non-null and natural alignment.
pub(crate) unsafe fn write_aligned_out<T>(ptr: *mut T, val: T) -> Result<(), ZakoStatus> {
    check_out_ptr(ptr)?;
    unsafe {
        *ptr = val;
    }
    Ok(())
}

/// Safely validate the 4-byte `struct_size` prefix through a raw pointer BEFORE
/// constructing a typed `&T` reference (preventing UB on shorter structs from
/// older clients).
pub(crate) unsafe fn read_sized_struct<'a, T>(ptr: *const T) -> Result<&'a T, ZakoStatus> {
    if ptr.is_null() || !ptr.is_aligned() {
        return Err(ZAKO_ERR_INVALID_ARG);
    }
    let actual = unsafe { ptr.cast::<u32>().read_unaligned() };
    if actual as usize != std::mem::size_of::<T>() {
        return Err(ZAKO_ERR_ABI_MISMATCH);
    }
    Ok(unsafe { &*ptr })
}

/// Read a UTF-8 `ZakoStr` bounded by `MAX_FFI_STRING_BYTES` and rejecting
/// embedded NUL (`\0`) bytes so Wayland/D-Bus `CString` conversions can never panic.
pub(crate) unsafe fn read_zako_str(s: ZakoStr) -> Result<String, ZakoStatus> {
    if s.len == 0 {
        return Ok(String::new());
    }
    if s.ptr.is_null() || s.len > MAX_FFI_STRING_BYTES {
        return Err(ZAKO_ERR_INVALID_ARG);
    }
    let bytes = unsafe { std::slice::from_raw_parts(s.ptr, s.len) };
    if bytes.contains(&0) {
        return Err(ZAKO_ERR_INVALID_ARG);
    }
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|_| ZAKO_ERR_INVALID_ARG)
}

/// Read a UTF-8 `ZakoStr` for raw clipboard pipe writes, allowing embedded NUL
/// bytes up to `max_bytes`.
pub(crate) unsafe fn read_zako_str_allow_nul(
    s: ZakoStr,
    max_bytes: usize,
) -> Result<String, ZakoStatus> {
    if s.len == 0 {
        return Ok(String::new());
    }
    if s.ptr.is_null() || s.len > max_bytes {
        return Err(ZAKO_ERR_INVALID_ARG);
    }
    let bytes = unsafe { std::slice::from_raw_parts(s.ptr, s.len) };
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|_| ZAKO_ERR_INVALID_ARG)
}
