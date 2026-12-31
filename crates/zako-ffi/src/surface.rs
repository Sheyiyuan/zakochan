//! Surface and DamageSurface FFI symbols.

use std::ffi::c_void;

use zako_core::{CursorShape, Rect, ime::CaretRect};
use zako_desktop::{PixelFormat, TextInputParams};

use crate::abi::*;
use crate::{
    ZakoApp, check_out_ptr, ffi_catch_status, map_wayland_err, read_sized_struct, read_zako_str,
    with_runtime, with_runtime_mut, write_aligned_out,
};

fn parse_cursor_shape(raw: u8) -> Option<CursorShape> {
    Some(match raw {
        ZAKO_CURSOR_DEFAULT => CursorShape::Default,
        ZAKO_CURSOR_POINTER => CursorShape::Pointer,
        ZAKO_CURSOR_TEXT => CursorShape::Text,
        ZAKO_CURSOR_MOVE => CursorShape::Move,
        ZAKO_CURSOR_RESIZE_EW => CursorShape::ResizeEW,
        ZAKO_CURSOR_RESIZE_NS => CursorShape::ResizeNS,
        ZAKO_CURSOR_RESIZE_NWSE => CursorShape::ResizeNWSE,
        ZAKO_CURSOR_RESIZE_NESW => CursorShape::ResizeNESW,
        ZAKO_CURSOR_NOT_ALLOWED => CursorShape::NotAllowed,
        ZAKO_CURSOR_CROSSHAIR => CursorShape::Crosshair,
        ZAKO_CURSOR_GRAB => CursorShape::Grab,
        ZAKO_CURSOR_GRABBING => CursorShape::Grabbing,
        ZAKO_CURSOR_RESIZE_N => CursorShape::ResizeN,
        ZAKO_CURSOR_RESIZE_E => CursorShape::ResizeE,
        ZAKO_CURSOR_RESIZE_S => CursorShape::ResizeS,
        ZAKO_CURSOR_RESIZE_W => CursorShape::ResizeW,
        ZAKO_CURSOR_RESIZE_COLUMN => CursorShape::ResizeColumn,
        ZAKO_CURSOR_RESIZE_ROW => CursorShape::ResizeRow,
        ZAKO_CURSOR_VERTICAL_TEXT => CursorShape::VerticalText,
        ZAKO_CURSOR_COPY => CursorShape::Copy,
        ZAKO_CURSOR_ALIAS => CursorShape::Alias,
        ZAKO_CURSOR_CONTEXT_MENU => CursorShape::ContextMenu,
        ZAKO_CURSOR_NONE => CursorShape::None,
        ZAKO_CURSOR_PROGRESS => CursorShape::Progress,
        ZAKO_CURSOR_WAIT => CursorShape::Wait,
        ZAKO_CURSOR_HELP => CursorShape::Help,
        ZAKO_CURSOR_CELL => CursorShape::Cell,
        ZAKO_CURSOR_ZOOM_IN => CursorShape::ZoomIn,
        ZAKO_CURSOR_ZOOM_OUT => CursorShape::ZoomOut,
        ZAKO_CURSOR_ALL_SCROLL => CursorShape::AllScroll,
        ZAKO_CURSOR_NO_DROP => CursorShape::NoDrop,
        _ => return None,
    })
}

fn parse_pixel_format(raw: u32) -> Option<PixelFormat> {
    match raw {
        ZAKO_PIXEL_PREMUL_BGRA8 => Some(PixelFormat::PremulBgra8),
        ZAKO_PIXEL_PREMUL_RGBA8 => Some(PixelFormat::PremulRgba8),
        ZAKO_PIXEL_STRAIGHT_RGBA8 => Some(PixelFormat::StraightRgba8),
        _ => None,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_surface_metrics(
    app: *const ZakoApp,
    window_id: u64,
    out_metrics: *mut ZakoSurfaceMetrics,
) -> ZakoStatus {
    unsafe {
        with_runtime(app, |rt| {
            if let Err(code) = check_out_ptr(out_metrics) {
                return code;
            }
            match rt.surface_metrics(window_id) {
                Ok(m) => match write_aligned_out(
                    out_metrics,
                    ZakoSurfaceMetrics {
                        logical_width: m.logical_width,
                        logical_height: m.logical_height,
                        scale: m.scale,
                        refresh_hz: m.refresh_hz,
                    },
                ) {
                    Ok(()) => ZAKO_OK,
                    Err(code) => code,
                },
                Err(err) => map_wayland_err(err),
            }
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_surface_request_frame(
    app: *mut ZakoApp,
    window_id: u64,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.surface_request_frame(window_id)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_surface_is_occluded(
    app: *const ZakoApp,
    window_id: u64,
    out_occluded: *mut u8,
) -> ZakoStatus {
    unsafe {
        with_runtime(app, |rt| {
            if let Err(code) = check_out_ptr(out_occluded) {
                return code;
            }
            match rt.surface_is_occluded(window_id) {
                Ok(v) => match write_aligned_out(out_occluded, u8::from(v)) {
                    Ok(()) => ZAKO_OK,
                    Err(code) => code,
                },
                Err(err) => map_wayland_err(err),
            }
        })
    }
}

#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn zako_surface_present_damage(
    app: *mut ZakoApp,
    window_id: u64,
    pixels: *const u8,
    pixels_len: usize,
    stride: u32,
    width: u32,
    height: u32,
    pixel_format: u32,
    damage: *const ZakoRect,
    damage_count: usize,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            let Some(min_row_bytes) = (width as usize).checked_mul(4) else {
                return ZAKO_ERR_INVALID_ARG;
            };
            if pixels.is_null()
                || width == 0
                || height == 0
                || i32::try_from(width).is_err()
                || i32::try_from(height).is_err()
                || i32::try_from(min_row_bytes).is_err()
                || (stride as usize) < min_row_bytes
            {
                return ZAKO_ERR_INVALID_ARG;
            }
            let Some(required_bytes) = (stride as usize).checked_mul(height as usize) else {
                return ZAKO_ERR_INVALID_ARG;
            };
            if pixels_len < required_bytes || pixels_len > isize::MAX as usize {
                return ZAKO_ERR_INVALID_ARG;
            }
            let Some(fmt) = parse_pixel_format(pixel_format) else {
                return ZAKO_ERR_INVALID_ARG;
            };
            // Per zakochan.h, `damage == NULL || damage_count == 0` requests full-surface damage.
            let damage_rects: Vec<Rect> = if !damage.is_null() && damage_count > 0 {
                if !damage.is_aligned()
                    || damage_count
                        .checked_mul(std::mem::size_of::<ZakoRect>())
                        .is_none_or(|bytes| bytes > isize::MAX as usize)
                {
                    return ZAKO_ERR_INVALID_ARG;
                }
                std::slice::from_raw_parts(damage, damage_count)
                    .iter()
                    .copied()
                    .map(Rect::from)
                    .collect()
            } else {
                Vec::new()
            };

            let pixel_slice = std::slice::from_raw_parts(pixels, pixels_len);
            rt.surface_present_damage(
                window_id,
                pixel_slice,
                stride,
                width,
                height,
                fmt,
                &damage_rects,
            )
            .map(|()| ZAKO_OK)
            .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_surface_set_cursor(
    app: *mut ZakoApp,
    window_id: u64,
    cursor_shape: u8,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            let Some(shape) = parse_cursor_shape(cursor_shape) else {
                return ZAKO_ERR_INVALID_ARG;
            };
            rt.surface_set_cursor(window_id, shape)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_surface_set_text_input(
    app: *mut ZakoApp,
    window_id: u64,
    config: *const ZakoTextInputConfig,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            let cfg = match read_sized_struct(config) {
                Ok(c) => c,
                Err(code) => return code,
            };
            if !cfg.caret.x.is_finite()
                || !cfg.caret.y.is_finite()
                || !cfg.caret.width.is_finite()
                || !cfg.caret.height.is_finite()
            {
                return ZAKO_ERR_INVALID_ARG;
            }
            let surrounding_text = match read_zako_str(cfg.surrounding_text) {
                Ok(s) => s,
                Err(code) => return code,
            };
            if cfg.cursor_byte < 0
                || cfg.anchor_byte < 0
                || (cfg.cursor_byte as usize) > surrounding_text.len()
                || (cfg.anchor_byte as usize) > surrounding_text.len()
            {
                return ZAKO_ERR_INVALID_ARG;
            }
            let params = TextInputParams {
                active: (cfg.flags & ZAKO_TEXT_INPUT_ACTIVE) != 0,
                no_input_method: (cfg.flags & ZAKO_TEXT_INPUT_NO_INPUT_METHOD) != 0,
                multiline: (cfg.flags & ZAKO_TEXT_INPUT_MULTILINE) != 0,
                secure: (cfg.flags & ZAKO_TEXT_INPUT_SECURE) != 0,
                caret: CaretRect::new(
                    cfg.caret.x.round() as i32,
                    cfg.caret.y.round() as i32,
                    cfg.caret.width.round().max(1.0) as i32,
                    cfg.caret.height.round().max(1.0) as i32,
                ),
                surrounding_text,
                cursor_byte: cfg.cursor_byte as usize,
                anchor_byte: cfg.anchor_byte as usize,
                keyboard_kind: cfg.keyboard_kind,
                return_key_kind: cfg.return_key_kind,
                capitalize_kind: cfg.capitalize_kind,
                autocorrect_kind: cfg.autocorrect_kind,
            };
            rt.surface_set_text_input(window_id, params)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_surface_native_handles(
    app: *const ZakoApp,
    window_id: u64,
    out_handles: *mut ZakoNativeHandles,
) -> ZakoStatus {
    ffi_catch_status(|| {
        let zeroed = ZakoNativeHandles {
            backend_kind: 0,
            _pad: 0,
            display: std::ptr::null_mut(),
            surface: std::ptr::null_mut(),
            reserved: std::ptr::null_mut(),
        };
        if let Err(code) = unsafe { write_aligned_out(out_handles, zeroed) } {
            return code;
        }
        unsafe {
            with_runtime_mut(app, |rt| match rt.surface_native_handles(window_id) {
                Ok(h) => match write_aligned_out(
                    out_handles,
                    ZakoNativeHandles {
                        backend_kind: ZAKO_NATIVE_WAYLAND,
                        _pad: 0,
                        display: h.display,
                        surface: h.surface,
                        reserved: std::ptr::null_mut(),
                    },
                ) {
                    Ok(()) => ZAKO_OK,
                    Err(code) => code,
                },
                Err(err) => map_wayland_err(err),
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_surface_egl_window_create(
    app: *mut ZakoApp,
    window_id: u64,
    width: i32,
    height: i32,
    out_egl_window: *mut *mut c_void,
) -> ZakoStatus {
    ffi_catch_status(|| {
        if let Err(code) = unsafe { write_aligned_out(out_egl_window, std::ptr::null_mut()) } {
            return code;
        }
        unsafe {
            with_runtime_mut(app, |rt| {
                match rt.surface_egl_window_create(window_id, width, height) {
                    Ok(ptr) => match write_aligned_out(out_egl_window, ptr) {
                        Ok(()) => ZAKO_OK,
                        Err(code) => code,
                    },
                    Err(err) => map_wayland_err(err),
                }
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_surface_egl_window_resize(
    app: *mut ZakoApp,
    window_id: u64,
    width: i32,
    height: i32,
    dx: i32,
    dy: i32,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.surface_egl_window_resize(window_id, width, height, dx, dy)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_surface_egl_window_destroy(
    app: *mut ZakoApp,
    window_id: u64,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.surface_egl_window_destroy(window_id)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}
