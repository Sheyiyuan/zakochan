//! Library info, memory release, application lifecycle, and screen FFI symbols.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use zako_desktop::RuntimeConfig;

use crate::abi::*;
use crate::{
    BackendRuntime, RunGuard, ZakoApp, check_out_ptr, drain_pending_callbacks, ffi_catch_status,
    ffi_catch_u8, ffi_catch_u32, ffi_catch_void, map_runtime_err, read_aligned_ptr,
    read_sized_struct, read_zako_str, with_main_thread, with_main_thread_status, with_runtime,
    with_runtime_mut, write_aligned_out, zero_out_ptr,
};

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

fn create_backend_runtime(
    config: RuntimeConfig,
) -> Result<(BackendRuntime, zako_desktop::ControlHandle), zako_desktop::RuntimeError> {
    #[cfg(test)]
    if let Some(raw) = TEST_BACKEND_OVERRIDE.with(|cell| cell.borrow().clone()) {
        let pref = zako_runtime::BackendPreference::parse(Some(&raw))?;
        return BackendRuntime::new_with_preference(config, pref);
    }
    BackendRuntime::new(config)
}

#[unsafe(no_mangle)]
pub extern "C" fn zako_abi_version() -> u32 {
    ffi_catch_u32(|| ZAKO_ABI_VERSION)
}

/// Bitmask of presentation features compiled into `zako-ffi` itself.
///
/// `ZAKO_FEATURE_SHM` is always set because `wl_shm` is the baseline channel
/// compiled unconditionally into `zako-wayland` / `zako-ffi`.
pub const fn compiled_ffi_features_mask() -> u32 {
    let mut mask = ZAKO_FEATURE_SHM;
    if cfg!(feature = "wgpu") {
        mask |= ZAKO_FEATURE_WGPU;
    }
    if cfg!(feature = "egl") {
        mask |= ZAKO_FEATURE_EGL;
    }
    mask
}

#[unsafe(no_mangle)]
pub extern "C" fn zako_build_features() -> u32 {
    ffi_catch_u32(compiled_ffi_features_mask)
}

/// # Safety
/// `bytes` must be null or point to a [`ZakoOwnedBytes`] produced by zakochan.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_bytes_free(bytes: *mut ZakoOwnedBytes) {
    ffi_catch_void(|| {
        if bytes.is_null() || !bytes.is_aligned() {
            return;
        }
        let owned = unsafe { &mut *bytes };
        if !owned.ptr.is_null()
            && owned.cap > 0
            && owned.len <= owned.cap
            && owned.cap <= isize::MAX as usize
        {
            // `u8` has no Drop; passing len=0 avoids reading uninitialized bytes.
            drop(unsafe { Vec::from_raw_parts(owned.ptr, 0, owned.cap) });
        }
        owned.ptr = std::ptr::null_mut();
        owned.len = 0;
        owned.cap = 0;
    });
}

/// # Safety
/// `list` must be null or point to a [`ZakoDisplayList`] produced by
/// [`zako_screen_displays`] / [`ZakoDisplayList::from_displays`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_display_list_free(list: *mut ZakoDisplayList) {
    ffi_catch_void(|| {
        if list.is_null() || !list.is_aligned() {
            return;
        }
        let owned = unsafe { &mut *list };
        let valid_items = !owned.items.is_null()
            && owned.items.is_aligned()
            && owned.len > 0
            && owned.len == owned.cap
            && owned.cap <= isize::MAX as usize
            && owned
                .len
                .checked_mul(std::mem::size_of::<ZakoDisplayInfo>())
                .is_some_and(|bytes| bytes <= isize::MAX as usize);
        if valid_items {
            let items = unsafe {
                Box::from_raw(std::ptr::slice_from_raw_parts_mut(owned.items, owned.len))
            };
            for item in items.iter() {
                if !item.label.ptr.is_null()
                    && item.label.len > 0
                    && item.label.len <= isize::MAX as usize
                {
                    drop(unsafe {
                        Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                            item.label.ptr.cast_mut(),
                            item.label.len,
                        ))
                    });
                }
            }
            drop(items);
        }
        owned.items = std::ptr::null_mut();
        owned.len = 0;
        owned.cap = 0;
    });
}

/// # Safety
/// `config`, `callbacks`, and `out_app` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_create(
    config: *const ZakoAppConfig,
    callbacks: *const ZakoAppCallbacks,
    out_app: *mut *mut ZakoApp,
) -> ZakoStatus {
    ffi_catch_status(|| {
        if let Err(code) = unsafe { write_aligned_out(out_app, std::ptr::null_mut()) } {
            return code;
        }
        let cfg = match unsafe { read_sized_struct(config) } {
            Ok(c) => c,
            Err(code) => return code,
        };
        let cbs = match unsafe { read_sized_struct(callbacks) } {
            Ok(c) => c,
            Err(code) => return code,
        };
        let name = match unsafe { read_zako_str(cfg.name) } {
            Ok(s) => s,
            Err(code) => return code,
        };
        let app_id = match unsafe { read_zako_str(cfg.app_id) } {
            Ok(s) => s,
            Err(code) => return code,
        };

        let (runtime, control) = match create_backend_runtime(RuntimeConfig {
            name,
            app_id,
            flags: cfg.flags,
        }) {
            Ok(pair) => pair,
            Err(err) => return map_runtime_err(err),
        };

        let app = Box::new(ZakoApp {
            main_thread: thread::current().id(),
            in_flight: AtomicUsize::new(0),
            callback_depth: Cell::new(0),
            is_running: Cell::new(false),
            control,
            callbacks: *cbs,
            runtime: RefCell::new(runtime),
        });
        if let Err(code) = unsafe { write_aligned_out(out_app, Box::into_raw(app)) } {
            return code;
        }
        ZAKO_OK
    })
}

/// # Safety
/// `app` must be null or a handle created by [`zako_app_create`] on the same
/// thread. Per the shutdown protocol in `docs/abi-v0.md`, callers must stop
/// issuing new `[thread-safe]` calls and wait for in-flight calls to return
/// before calling `zako_app_destroy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_destroy(app: *mut ZakoApp) -> ZakoStatus {
    ffi_catch_status(|| {
        if app.is_null() {
            return ZAKO_OK;
        }
        let ready = match unsafe {
            with_main_thread(app, |app_ref| {
                if app_ref.is_running.get()
                    || app_ref.callback_depth.get() > 0
                    || app_ref.in_flight.load(Ordering::Acquire) > 0
                    || app_ref.runtime.try_borrow_mut().is_err()
                {
                    Err(ZAKO_ERR_ALREADY_RUNNING)
                } else {
                    Ok(())
                }
            })
        } {
            Ok(res) => res,
            Err(code) => return code,
        };
        if let Err(code) = ready {
            return code;
        }
        drop(unsafe { Box::from_raw(app) });
        ZAKO_OK
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_run(app: *mut ZakoApp) -> ZakoStatus {
    unsafe {
        with_main_thread_status(app, |app_ref| {
            let _run_guard = match RunGuard::enter(app_ref) {
                Ok(g) => g,
                Err(code) => return code,
            };
            {
                let Ok(mut rt) = app_ref.try_runtime_mut() else {
                    return ZAKO_ERR_ALREADY_RUNNING;
                };
                rt.ensure_ready_queued();
            }
            drain_pending_callbacks(app_ref);

            loop {
                let exited = match app_ref.try_runtime() {
                    Ok(rt) => rt.is_exited(),
                    Err(code) => return code,
                };
                if exited {
                    break;
                }
                let res = {
                    let Ok(mut rt) = app_ref.try_runtime_mut() else {
                        return ZAKO_ERR_ALREADY_RUNNING;
                    };
                    rt.dispatch_once(None)
                };
                if let Err(err) = res {
                    return map_runtime_err(err);
                }
                drain_pending_callbacks(app_ref);
            }
            ZAKO_OK
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_step(app: *mut ZakoApp) -> ZakoStatus {
    unsafe {
        with_main_thread_status(app, |app_ref| {
            let res = {
                let Ok(mut rt) = app_ref.try_runtime_mut() else {
                    return ZAKO_ERR_ALREADY_RUNNING;
                };
                rt.dispatch_once(None)
            };
            if let Err(err) = res {
                return map_runtime_err(err);
            }
            drain_pending_callbacks(app_ref);
            ZAKO_OK
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_is_main_thread(app: *const ZakoApp) -> u8 {
    ffi_catch_u8(|| {
        if app.is_null() || !app.is_aligned() {
            return 0;
        }
        let app_ref = unsafe { &*app };
        let _guard = app_ref.enter_thread_safe();
        u8::from(app_ref.is_main_thread())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_signal(app: *const ZakoApp) -> ZakoStatus {
    ffi_catch_status(|| {
        if app.is_null() || !app.is_aligned() {
            return ZAKO_ERR_INVALID_ARG;
        }
        let app_ref = unsafe { &*app };
        let _guard = app_ref.enter_thread_safe();
        app_ref.control.signal();
        ZAKO_OK
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_wake(app: *const ZakoApp) -> ZakoStatus {
    ffi_catch_status(|| {
        if app.is_null() || !app.is_aligned() {
            return ZAKO_ERR_INVALID_ARG;
        }
        let app_ref = unsafe { &*app };
        let _guard = app_ref.enter_thread_safe();
        app_ref.control.wake();
        ZAKO_OK
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_quit(app: *const ZakoApp) -> ZakoStatus {
    ffi_catch_status(|| {
        if app.is_null() || !app.is_aligned() {
            return ZAKO_ERR_INVALID_ARG;
        }
        let app_ref = unsafe { &*app };
        let _guard = app_ref.enter_thread_safe();
        app_ref.control.request_quit();
        ZAKO_OK
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_theme_is_dark(
    app: *const ZakoApp,
    out_is_dark: *mut u8,
) -> ZakoStatus {
    unsafe {
        with_runtime(app, |rt| {
            if let Err(code) = check_out_ptr(out_is_dark) {
                return code;
            }
            let dark = rt.is_dark();
            match write_aligned_out(out_is_dark, u8::from(dark)) {
                Ok(()) => ZAKO_OK,
                Err(code) => code,
            }
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_set_activation_token(
    app: *mut ZakoApp,
    token: *const ZakoStr,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            let parsed = if token.is_null() {
                None
            } else {
                let raw = match read_aligned_ptr(token) {
                    Ok(v) => v,
                    Err(code) => return code,
                };
                match read_zako_str(raw) {
                    Ok(s) if s.is_empty() => None,
                    Ok(s) => Some(s),
                    Err(code) => return code,
                }
            };
            rt.set_activation_token(parsed);
            ZAKO_OK
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_screen_displays(
    app: *const ZakoApp,
    out_list: *mut ZakoDisplayList,
) -> ZakoStatus {
    ffi_catch_status(|| {
        if let Err(code) = unsafe { zero_out_ptr(out_list) } {
            return code;
        }
        unsafe {
            with_runtime(app, |rt| {
                let displays = rt.displays();
                match write_aligned_out(out_list, ZakoDisplayList::from_displays(&displays)) {
                    Ok(()) => ZAKO_OK,
                    Err(code) => code,
                }
            })
        }
    })
}
