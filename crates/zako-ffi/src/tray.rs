//! Tray (StatusNotifierItem / ksni) and Clipboard FFI symbols.

use zako_wayland::{PixelFormat, TrayCreateParams};

use crate::abi::*;
use crate::{
    MAX_CLIPBOARD_WRITE_BYTES, ZakoApp, check_out_ptr, ffi_catch_status, map_wayland_err,
    read_aligned_ptr, read_sized_struct, read_zako_str, read_zako_str_allow_nul, with_runtime,
    with_runtime_mut, write_aligned_out, zero_out_ptr,
};

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_tray_create(
    app: *mut ZakoApp,
    config: *const ZakoTrayConfig,
    out_tray_id: *mut u64,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            if let Err(code) = check_out_ptr(out_tray_id) {
                return code;
            }
            let cfg = match read_sized_struct(config) {
                Ok(c) => c,
                Err(code) => return code,
            };
            let id = match read_zako_str(cfg.id) {
                Ok(s) => s,
                Err(code) => return code,
            };
            let tooltip = match read_zako_str(cfg.tooltip) {
                Ok(s) => s,
                Err(code) => return code,
            };
            let title = match read_zako_str(cfg.title) {
                Ok(s) => s,
                Err(code) => return code,
            };
            let menu_json = match read_zako_str(cfg.menu_json) {
                Ok(s) if s.is_empty() => None,
                Ok(s) => Some(s),
                Err(code) => return code,
            };
            let params = TrayCreateParams {
                id,
                tooltip,
                title,
                menu_json,
                visible: (cfg.flags & ZAKO_TRAY_VISIBLE) != 0,
                activatable: (cfg.flags & ZAKO_TRAY_ACTIVATABLE) != 0,
            };
            match rt.create_tray(params) {
                Ok(tray_id) => match write_aligned_out(out_tray_id, tray_id) {
                    Ok(()) => ZAKO_OK,
                    Err(code) => code,
                },
                Err(err) => map_wayland_err(err),
            }
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_tray_destroy(app: *mut ZakoApp, tray_id: u64) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.destroy_tray(tray_id)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_tray_set_tooltip(
    app: *mut ZakoApp,
    tray_id: u64,
    tooltip: *const ZakoStr,
) -> ZakoStatus {
    unsafe {
        with_runtime(app, |rt| {
            let raw = match read_aligned_ptr(tooltip) {
                Ok(v) => v,
                Err(code) => return code,
            };
            let s = match read_zako_str(raw) {
                Ok(s) => s,
                Err(code) => return code,
            };
            rt.set_tray_tooltip(tray_id, s)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_tray_set_title(
    app: *mut ZakoApp,
    tray_id: u64,
    title: *const ZakoStr,
) -> ZakoStatus {
    unsafe {
        with_runtime(app, |rt| {
            let raw = match read_aligned_ptr(title) {
                Ok(v) => v,
                Err(code) => return code,
            };
            let s = match read_zako_str(raw) {
                Ok(s) => s,
                Err(code) => return code,
            };
            rt.set_tray_title(tray_id, s)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_tray_set_visible(
    app: *mut ZakoApp,
    tray_id: u64,
    visible: u8,
) -> ZakoStatus {
    unsafe {
        with_runtime(app, |rt| {
            rt.set_tray_visible(tray_id, visible != 0)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_tray_set_activatable(
    app: *mut ZakoApp,
    tray_id: u64,
    activatable: u8,
) -> ZakoStatus {
    unsafe {
        with_runtime(app, |rt| {
            rt.set_tray_activatable(tray_id, activatable != 0)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_tray_set_menu_json(
    app: *mut ZakoApp,
    tray_id: u64,
    menu_json: *const ZakoStr,
) -> ZakoStatus {
    unsafe {
        with_runtime(app, |rt| {
            let raw = match read_aligned_ptr(menu_json) {
                Ok(v) => v,
                Err(code) => return code,
            };
            let s = match read_zako_str(raw) {
                Ok(s) => s,
                Err(code) => return code,
            };
            rt.set_tray_menu_json(tray_id, &s)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_tray_set_icon_rgba(
    app: *mut ZakoApp,
    tray_id: u64,
    pixels: *const u8,
    pixels_len: usize,
    width: u32,
    height: u32,
    pixel_format: u32,
) -> ZakoStatus {
    unsafe {
        with_runtime(app, |rt| {
            if pixels.is_null() && pixels_len == 0 && width == 0 && height == 0 {
                return rt
                    .set_tray_icon_rgba(tray_id, None, 0, 0, PixelFormat::PremulRgba8)
                    .map(|()| ZAKO_OK)
                    .unwrap_or_else(map_wayland_err);
            }
            if pixels.is_null()
                || width == 0
                || height == 0
                || i32::try_from(width).is_err()
                || i32::try_from(height).is_err()
            {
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
            let fmt = match pixel_format {
                ZAKO_PIXEL_PREMUL_RGBA8 => PixelFormat::PremulRgba8,
                ZAKO_PIXEL_STRAIGHT_RGBA8 => PixelFormat::StraightRgba8,
                _ => return ZAKO_ERR_INVALID_ARG,
            };
            let slice = std::slice::from_raw_parts(pixels, pixels_len);
            rt.set_tray_icon_rgba(tray_id, Some(slice), width, height, fmt)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_clipboard_write_text(
    app: *mut ZakoApp,
    text: *const ZakoStr,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            let raw = match read_aligned_ptr(text) {
                Ok(v) => v,
                Err(code) => return code,
            };
            let s = match read_zako_str_allow_nul(raw, MAX_CLIPBOARD_WRITE_BYTES) {
                Ok(s) => s,
                Err(code) => return code,
            };
            rt.clipboard_write_text(s)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_clipboard_write_png(
    app: *mut ZakoApp,
    png: *const ZakoBytes,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            let raw = match read_aligned_ptr(png) {
                Ok(v) => v,
                Err(code) => return code,
            };
            let bytes = if raw.len == 0 {
                Vec::new()
            } else {
                if raw.ptr.is_null() || raw.len > MAX_CLIPBOARD_WRITE_BYTES {
                    return ZAKO_ERR_INVALID_ARG;
                }
                std::slice::from_raw_parts(raw.ptr, raw.len).to_vec()
            };
            rt.clipboard_write_png(bytes)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_clipboard_read_text(
    app: *const ZakoApp,
    out_utf8: *mut ZakoOwnedBytes,
) -> ZakoStatus {
    ffi_catch_status(|| {
        if let Err(code) = unsafe { zero_out_ptr(out_utf8) } {
            return code;
        }
        unsafe {
            with_runtime(app, |rt| match rt.clipboard_read_text() {
                Ok(bytes) => match write_aligned_out(out_utf8, ZakoOwnedBytes::from_vec(bytes)) {
                    Ok(()) => ZAKO_OK,
                    Err(code) => code,
                },
                Err(err) => map_wayland_err(err),
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_clipboard_read_png(
    app: *const ZakoApp,
    out_png: *mut ZakoOwnedBytes,
) -> ZakoStatus {
    ffi_catch_status(|| {
        if let Err(code) = unsafe { zero_out_ptr(out_png) } {
            return code;
        }
        unsafe {
            with_runtime(app, |rt| match rt.clipboard_read_png() {
                Ok(bytes) => match write_aligned_out(out_png, ZakoOwnedBytes::from_vec(bytes)) {
                    Ok(()) => ZAKO_OK,
                    Err(code) => code,
                },
                Err(err) => map_wayland_err(err),
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_clipboard_formats(
    app: *mut ZakoApp,
    out_mask: *mut u32,
) -> ZakoStatus {
    ffi_catch_status(|| {
        if let Err(code) = unsafe { zero_out_ptr(out_mask) } {
            return code;
        }
        unsafe {
            with_runtime(app, |rt| {
                match write_aligned_out(out_mask, rt.clipboard_formats()) {
                    Ok(()) => ZAKO_OK,
                    Err(code) => code,
                }
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_clipboard_clear(app: *mut ZakoApp) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.clipboard_clear()
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}
