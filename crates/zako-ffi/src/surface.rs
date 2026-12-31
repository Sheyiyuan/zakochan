//! Surface and DamageSurface FFI symbols.

use zako_core::CursorShape;

use crate::abi::*;
use crate::{ZakoApp, check_main_thread, read_sized_struct};

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_surface_metrics(
    app: *const ZakoApp,
    _window_id: u64,
    out_metrics: *mut ZakoSurfaceMetrics,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if out_metrics.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_surface_request_frame(
    app: *mut ZakoApp,
    _window_id: u64,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_surface_is_occluded(
    app: *const ZakoApp,
    _window_id: u64,
    out_occluded: *mut u8,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if out_occluded.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn zako_surface_present_damage(
    app: *mut ZakoApp,
    _window_id: u64,
    pixels: *const u8,
    pixels_len: usize,
    stride: u32,
    width: u32,
    height: u32,
    pixel_format: u32,
    damage: *const ZakoRect,
    damage_count: usize,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    let Some(min_row_bytes) = (width as usize).checked_mul(4) else {
        return ZAKO_ERR_INVALID_ARG;
    };
    if pixels.is_null() || width == 0 || height == 0 || (stride as usize) < min_row_bytes {
        return ZAKO_ERR_INVALID_ARG;
    }
    let Some(required_bytes) = (stride as usize).checked_mul(height as usize) else {
        return ZAKO_ERR_INVALID_ARG;
    };
    if pixels_len < required_bytes || pixels_len > isize::MAX as usize {
        return ZAKO_ERR_INVALID_ARG;
    }
    if pixel_format > ZAKO_PIXEL_STRAIGHT_RGBA8 {
        return ZAKO_ERR_INVALID_ARG;
    }
    // Per zakochan.h, `damage == NULL || damage_count == 0` requests full-surface damage.
    if !damage.is_null()
        && damage_count > 0
        && (!(damage as usize).is_multiple_of(std::mem::align_of::<ZakoRect>())
            || damage_count
                .checked_mul(std::mem::size_of::<ZakoRect>())
                .is_none_or(|bytes| bytes > isize::MAX as usize))
    {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_surface_set_cursor(
    app: *mut ZakoApp,
    _window_id: u64,
    cursor_shape: u8,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if cursor_shape > CursorShape::NoDrop as u8 {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_surface_set_text_input(
    app: *mut ZakoApp,
    _window_id: u64,
    config: *const ZakoTextInputConfig,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    let cfg = match unsafe { read_sized_struct(config) } {
        Ok(c) => c,
        Err(code) => return code,
    };
    if cfg.cursor_byte < 0
        || cfg.anchor_byte < 0
        || (cfg.cursor_byte as usize) > cfg.surrounding_text.len
        || (cfg.anchor_byte as usize) > cfg.surrounding_text.len
    {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_surface_native_handles(
    app: *const ZakoApp,
    _window_id: u64,
    out_handles: *mut ZakoNativeHandles,
) -> ZakoStatus {
    if let Err(code) = unsafe { check_main_thread(app) } {
        return code;
    }
    if out_handles.is_null() {
        return ZAKO_ERR_INVALID_ARG;
    }
    ZAKO_ERR_NOT_IMPLEMENTED
}
