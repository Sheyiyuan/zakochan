//! Tray (StatusNotifierItem / ksni) and Clipboard FFI symbols.

use crate::abi::*;
use crate::{ZakoApp, check_main_thread, read_sized_struct};

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_tray_create(
    app: *mut ZakoApp,
    config: *const ZakoTrayConfig,
    out_tray_id: *mut u64,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if out_tray_id.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    if let Err(code) = unsafe { read_sized_struct(config) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_tray_destroy(app: *mut ZakoApp, _tray_id: u64) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_tray_set_tooltip(
    app: *mut ZakoApp,
    _tray_id: u64,
    tooltip: *const ZakoStr,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if tooltip.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_tray_set_title(
    app: *mut ZakoApp,
    _tray_id: u64,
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
pub unsafe extern "C" fn zako_tray_set_visible(
    app: *mut ZakoApp,
    _tray_id: u64,
    _visible: u8,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_tray_set_activatable(
    app: *mut ZakoApp,
    _tray_id: u64,
    _activatable: u8,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_tray_set_menu_json(
    app: *mut ZakoApp,
    _tray_id: u64,
    menu_json: *const ZakoStr,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if menu_json.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_tray_set_icon_rgba(
    app: *mut ZakoApp,
    _tray_id: u64,
    pixels: *const u8,
    pixels_len: usize,
    width: u32,
    height: u32,
    pixel_format: u32,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if pixels.is_null() && pixels_len == 0 && width == 0 && height == 0 {
        return ZAKO_ERR_NOT_IMPLEMENTED;
    }
    if pixels.is_null() || width == 0 || height == 0 {
        return ZAKO_ERR_INVALID_ARG;
    }
    let Some(required) = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        return ZAKO_ERR_INVALID_ARG;
    };
    if pixels_len < required || pixels_len > isize::MAX as usize {
        return ZAKO_ERR_INVALID_ARG;
    }
    if pixel_format != ZAKO_PIXEL_PREMUL_RGBA8 && pixel_format != ZAKO_PIXEL_STRAIGHT_RGBA8 {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_clipboard_write_text(
    app: *mut ZakoApp,
    text: *const ZakoStr,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if text.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_clipboard_write_png(
    app: *mut ZakoApp,
    png: *const ZakoBytes,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if png.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_clipboard_read_text(
    app: *const ZakoApp,
    out_utf8: *mut ZakoOwnedBytes,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if out_utf8.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_clipboard_read_png(
    app: *const ZakoApp,
    out_png: *mut ZakoOwnedBytes,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if out_png.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_clipboard_clear(app: *mut ZakoApp) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}
