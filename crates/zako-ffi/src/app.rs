//! Library info, memory release, application lifecycle, and screen FFI symbols.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use crate::abi::*;
use crate::{
    AppMainState, ZakoApp, check_main_thread, read_sized_struct, read_zako_str, with_main_thread,
};

#[unsafe(no_mangle)]
pub extern "C" fn zako_abi_version() -> u32 {
    ZAKO_ABI_VERSION
}

#[unsafe(no_mangle)]
pub extern "C" fn zako_build_features() -> u32 {
    zako_present::compiled_features_mask()
}

/// # Safety
/// `bytes` must be null or point to a [`ZakoOwnedBytes`] produced by zakochan.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_bytes_free(bytes: *mut ZakoOwnedBytes) {
    if bytes.is_null() {
        return;
    }
    let owned = unsafe { &mut *bytes };
    if !owned.ptr.is_null() && owned.cap > 0 && owned.len <= owned.cap {
        // `u8` has no Drop; passing len=0 avoids reading uninitialized bytes.
        drop(unsafe { Vec::from_raw_parts(owned.ptr, 0, owned.cap) });
    }
    owned.ptr = std::ptr::null_mut();
    owned.len = 0;
    owned.cap = 0;
}

/// # Safety
/// `list` must be null or point to a [`ZakoDisplayList`] produced by
/// [`zako_screen_displays`] / [`ZakoDisplayList::from_displays`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_display_list_free(list: *mut ZakoDisplayList) {
    if list.is_null() {
        return;
    }
    let owned = unsafe { &mut *list };
    if !owned.items.is_null() && owned.len > 0 && owned.len == owned.cap {
        let items = unsafe {
            Box::from_raw(std::ptr::slice_from_raw_parts_mut(owned.items, owned.len))
        };
        for item in items.iter() {
            if !item.label.ptr.is_null() && item.label.len > 0 {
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
}

/// # Safety
/// `config`, `callbacks`, and `out_app` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_create(
    config: *const ZakoAppConfig,
    callbacks: *const ZakoAppCallbacks,
    out_app: *mut *mut ZakoApp,
) -> ZakoStatus {
    if out_app.is_null() {
        return ZAKO_ERR_INVALID_ARG;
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

    let app = Box::new(ZakoApp {
        main_thread: thread::current().id(),
        in_flight: AtomicUsize::new(0),
        in_callback: Cell::new(false),
        main: RefCell::new(AppMainState {
            _name: name,
            _app_id: app_id,
            _flags: cfg.flags,
            _callbacks: *cbs,
            activation_token: None,
        }),
    });
    unsafe {
        *out_app = Box::into_raw(app);
    }
    ZAKO_OK
}

/// # Safety
/// `app` must be null or a handle created by [`zako_app_create`] on the same
/// thread. Per the shutdown protocol in `docs/abi-v0.md`, callers must stop
/// issuing new `[thread-safe]` calls and wait for in-flight calls to return
/// before calling `zako_app_destroy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_destroy(app: *mut ZakoApp) -> ZakoStatus {
    if app.is_null() {
        return ZAKO_OK;
    }
    let ready = match unsafe {
        with_main_thread(app, |app_ref| {
            if app_ref.in_callback.get() || app_ref.in_flight.load(Ordering::Acquire) > 0 {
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
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_run(app: *mut ZakoApp) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_step(app: *mut ZakoApp) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_is_main_thread(app: *const ZakoApp) -> u8 {
    if app.is_null() {
        return 0;
    }
    let app_ref = unsafe { &*app };
    let _guard = app_ref.enter_thread_safe();
    u8::from(app_ref.is_main_thread())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_signal(app: *const ZakoApp) -> ZakoStatus {
    if app.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    let _guard = unsafe { &*app }.enter_thread_safe();
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_wake(app: *const ZakoApp) -> ZakoStatus {
    if app.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    let _guard = unsafe { &*app }.enter_thread_safe();
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_quit(app: *const ZakoApp) -> ZakoStatus {
    if app.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    let _guard = unsafe { &*app }.enter_thread_safe();
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_theme_is_dark(
    app: *const ZakoApp,
    out_is_dark: *mut u8,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if out_is_dark.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_app_set_activation_token(
    app: *mut ZakoApp,
    token: *const ZakoStr,
) -> ZakoStatus {
    match unsafe {
        with_main_thread(app, |app_ref| {
            let parsed = if token.is_null() {
                None
            } else {
                match read_zako_str(*token) {
                    Ok(s) if s.is_empty() => None,
                    Ok(s) => Some(s),
                    Err(code) => return code,
                }
            };
            app_ref.main.borrow_mut().activation_token = parsed;
            ZAKO_OK
        })
    } {
        Ok(status) => status,
        Err(code) => code,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_screen_displays(
    app: *const ZakoApp,
    out_list: *mut ZakoDisplayList,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if out_list.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}
