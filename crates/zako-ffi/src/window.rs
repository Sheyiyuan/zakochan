//! Window and InputRegion FFI symbols.

use crate::abi::*;
use crate::{ZakoApp, check_main_thread, read_sized_struct};

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_create(
    app: *mut ZakoApp,
    config: *const ZakoWindowConfig,
    out_window_id: *mut u64,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if out_window_id.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    let cfg = match unsafe { read_sized_struct(config) } {
        Ok(c) => c,
        Err(code) => return code,
    };
    if (cfg.flags & ZAKO_WIN_HAS_OPACITY) != 0 && !cfg.opacity.is_finite() {
        return ZAKO_ERR_INVALID_ARG;
    }
    if !cfg.layer.is_null()
        && let Err(code) = unsafe { read_sized_struct(cfg.layer) }
    {
        return code;
    }
    if !cfg.flyout.is_null()
        && let Err(code) = unsafe { read_sized_struct(cfg.flyout) }
    {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_destroy(app: *mut ZakoApp, _window_id: u64) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_show(app: *mut ZakoApp, _window_id: u64) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_show_inactive(
    app: *mut ZakoApp,
    _window_id: u64,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_hide(app: *mut ZakoApp, _window_id: u64) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_is_visible(
    app: *const ZakoApp,
    _window_id: u64,
    out_visible: *mut u8,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if out_visible.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_close(app: *mut ZakoApp, _window_id: u64) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_title(
    app: *mut ZakoApp,
    _window_id: u64,
    title: *const ZakoStr,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if title.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_bounds(
    app: *mut ZakoApp,
    _window_id: u64,
    bounds: *const ZakoRect,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if bounds.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_get_bounds(
    app: *const ZakoApp,
    _window_id: u64,
    out_bounds: *mut ZakoRect,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if out_bounds.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_min_size(
    app: *mut ZakoApp,
    _window_id: u64,
    size: *const ZakoSize,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if size.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_max_size(
    app: *mut ZakoApp,
    _window_id: u64,
    size: *const ZakoSize,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if size.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_resizable(
    app: *mut ZakoApp,
    _window_id: u64,
    _resizable: u8,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_focus(app: *mut ZakoApp, _window_id: u64) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_blur(app: *mut ZakoApp, _window_id: u64) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_is_focused(
    app: *const ZakoApp,
    _window_id: u64,
    out_focused: *mut u8,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if out_focused.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_minimize(app: *mut ZakoApp, _window_id: u64) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_maximize(app: *mut ZakoApp, _window_id: u64) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_unmaximize(app: *mut ZakoApp, _window_id: u64) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_restore(app: *mut ZakoApp, _window_id: u64) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_fullscreen(
    app: *mut ZakoApp,
    _window_id: u64,
    _fullscreen: u8,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_always_on_top(
    app: *mut ZakoApp,
    _window_id: u64,
    _always_on_top: u8,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_skip_taskbar(
    app: *mut ZakoApp,
    _window_id: u64,
    _skip_taskbar: u8,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_opacity(
    app: *mut ZakoApp,
    _window_id: u64,
    opacity: *const f64,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if opacity.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    let val = unsafe { *opacity };
    if !val.is_finite() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_ignore_mouse_events(
    app: *mut ZakoApp,
    _window_id: u64,
    _ignore: u8,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_ignores_mouse_events(
    app: *const ZakoApp,
    _window_id: u64,
    out_ignore: *mut u8,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if out_ignore.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_input_region(
    app: *mut ZakoApp,
    _window_id: u64,
    rects: *const ZakoRect,
    count: usize,
    full_surface: u8,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if full_surface == 0
        && count > 0
        && (rects.is_null()
            || !(rects as usize).is_multiple_of(std::mem::align_of::<ZakoRect>())
            || count
                .checked_mul(std::mem::size_of::<ZakoRect>())
                .is_none_or(|bytes| bytes > isize::MAX as usize))
    {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_start_drag(app: *mut ZakoApp, _window_id: u64) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_start_resize(
    app: *mut ZakoApp,
    _window_id: u64,
    edge: u32,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if !matches!(edge, 0 | 1 | 2 | 4 | 5 | 6 | 8 | 9 | 10) {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}
