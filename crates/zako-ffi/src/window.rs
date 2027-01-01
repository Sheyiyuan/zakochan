//! Window and InputRegion FFI symbols.

use zako_core::{InputRegion, KeyboardInteractivity, Layer, Rect, Size};
use zako_desktop::{
    FlyoutAlign, FlyoutCreateParams, FlyoutSide, LayerCreateParams, ResizeEdge, WindowCreateParams,
};

use crate::abi::*;
use crate::{
    ZakoApp, check_out_ptr, map_wayland_err, read_aligned_ptr, read_sized_struct, read_zako_str,
    with_runtime, with_runtime_mut, write_aligned_out,
};

fn parse_layer(raw: u32) -> Result<Layer, ZakoStatus> {
    match raw {
        ZAKO_LAYER_BACKGROUND => Ok(Layer::Background),
        ZAKO_LAYER_BOTTOM => Ok(Layer::Bottom),
        ZAKO_LAYER_TOP => Ok(Layer::Top),
        ZAKO_LAYER_OVERLAY => Ok(Layer::Overlay),
        _ => Err(ZAKO_ERR_INVALID_ARG),
    }
}

fn parse_keyboard(raw: u32) -> Result<KeyboardInteractivity, ZakoStatus> {
    match raw {
        ZAKO_KEYBOARD_NONE => Ok(KeyboardInteractivity::None),
        ZAKO_KEYBOARD_EXCLUSIVE => Ok(KeyboardInteractivity::Exclusive),
        ZAKO_KEYBOARD_ON_DEMAND => Ok(KeyboardInteractivity::OnDemand),
        _ => Err(ZAKO_ERR_INVALID_ARG),
    }
}

fn parse_flyout_side(raw: u8) -> Result<FlyoutSide, ZakoStatus> {
    match u32::from(raw) {
        ZAKO_SIDE_BOTTOM => Ok(FlyoutSide::Bottom),
        ZAKO_SIDE_TOP => Ok(FlyoutSide::Top),
        ZAKO_SIDE_RIGHT => Ok(FlyoutSide::Right),
        ZAKO_SIDE_LEFT => Ok(FlyoutSide::Left),
        _ => Err(ZAKO_ERR_INVALID_ARG),
    }
}

fn parse_flyout_align(raw: u8) -> Result<FlyoutAlign, ZakoStatus> {
    match u32::from(raw) {
        ZAKO_ALIGN_START => Ok(FlyoutAlign::Start),
        ZAKO_ALIGN_CENTER => Ok(FlyoutAlign::Center),
        ZAKO_ALIGN_END => Ok(FlyoutAlign::End),
        _ => Err(ZAKO_ERR_INVALID_ARG),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_create(
    app: *mut ZakoApp,
    config: *const ZakoWindowConfig,
    out_window_id: *mut u64,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            if let Err(code) = check_out_ptr(out_window_id) {
                return code;
            }
            let cfg = match read_sized_struct(config) {
                Ok(c) => c,
                Err(code) => return code,
            };
            if (cfg.flags & ZAKO_WIN_HAS_OPACITY) != 0 && !cfg.opacity.is_finite() {
                return ZAKO_ERR_INVALID_ARG;
            }
            let title = match read_zako_str(cfg.title) {
                Ok(s) => s,
                Err(code) => return code,
            };
            let app_id = match read_zako_str(cfg.app_id) {
                Ok(s) => s,
                Err(code) => return code,
            };
            if !cfg.layer.is_null() && !cfg.flyout.is_null() {
                return ZAKO_ERR_INVALID_ARG;
            }
            let flyout = if cfg.flyout.is_null() {
                None
            } else {
                let fc = match read_sized_struct(cfg.flyout) {
                    Ok(c) => c,
                    Err(code) => return code,
                };
                let side = match parse_flyout_side(fc.side) {
                    Ok(s) => s,
                    Err(code) => return code,
                };
                let align = match parse_flyout_align(fc.align) {
                    Ok(a) => a,
                    Err(code) => return code,
                };
                Some(FlyoutCreateParams {
                    parent_window_id: (fc.parent_window_id != 0).then_some(fc.parent_window_id),
                    tray_id: (fc.tray_id != 0).then_some(fc.tray_id),
                    anchor: fc.anchor.into(),
                    gap: fc.gap,
                    side,
                    align,
                    focusable: fc.focusable != 0,
                    popover: fc.popover != 0,
                })
            };
            let layer = if cfg.layer.is_null() {
                None
            } else {
                let lc = match read_sized_struct(cfg.layer) {
                    Ok(c) => c,
                    Err(code) => return code,
                };
                let parsed_layer = match parse_layer(lc.layer) {
                    Ok(l) => l,
                    Err(code) => return code,
                };
                let parsed_kb = match parse_keyboard(lc.keyboard) {
                    Ok(kb) => kb,
                    Err(code) => return code,
                };
                let namespace = match read_zako_str(lc.namespace_name) {
                    Ok(s) => s,
                    Err(code) => return code,
                };
                Some(LayerCreateParams {
                    layer: parsed_layer,
                    namespace,
                    display_id: (lc.has_display_id != 0).then_some(lc.display_id),
                    anchors: lc.anchors,
                    exclusive_zone: lc.exclusive_zone,
                    margins: lc.margins,
                    keyboard: parsed_kb,
                    fallback_toplevel: false,
                })
            };

            let params = WindowCreateParams {
                flags: cfg.flags,
                title,
                app_id,
                parent_window_id: (cfg.parent_window_id != 0).then_some(cfg.parent_window_id),
                layer,
                flyout,
                bounds: cfg.bounds.into(),
                min_size: Size {
                    width: cfg.min_size.width,
                    height: cfg.min_size.height,
                },
                max_size: Size {
                    width: cfg.max_size.width,
                    height: cfg.max_size.height,
                },
            };

            match rt.create_window(params) {
                Ok(id) => {
                    if (cfg.flags & ZAKO_WIN_HAS_OPACITY) != 0 {
                        let _ = rt.set_window_opacity(id, cfg.opacity);
                    }
                    match write_aligned_out(out_window_id, id) {
                        Ok(()) => ZAKO_OK,
                        Err(code) => code,
                    }
                }
                Err(err) => map_wayland_err(err),
            }
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_destroy(app: *mut ZakoApp, window_id: u64) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.destroy_window(window_id)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_show(app: *mut ZakoApp, window_id: u64) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.show_window(window_id, false)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_show_inactive(
    app: *mut ZakoApp,
    window_id: u64,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.show_window(window_id, true)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_hide(app: *mut ZakoApp, window_id: u64) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.hide_window(window_id)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_is_visible(
    app: *const ZakoApp,
    window_id: u64,
    out_visible: *mut u8,
) -> ZakoStatus {
    unsafe {
        with_runtime(app, |rt| {
            if let Err(code) = check_out_ptr(out_visible) {
                return code;
            }
            match rt.is_window_visible(window_id) {
                Ok(v) => match write_aligned_out(out_visible, u8::from(v)) {
                    Ok(()) => ZAKO_OK,
                    Err(code) => code,
                },
                Err(err) => map_wayland_err(err),
            }
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_close(app: *mut ZakoApp, window_id: u64) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.request_close_window(window_id)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_title(
    app: *mut ZakoApp,
    window_id: u64,
    title: *const ZakoStr,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            let raw = match read_aligned_ptr(title) {
                Ok(v) => v,
                Err(code) => return code,
            };
            let s = match read_zako_str(raw) {
                Ok(s) => s,
                Err(code) => return code,
            };
            rt.set_window_title(window_id, s)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_bounds(
    app: *mut ZakoApp,
    window_id: u64,
    bounds: *const ZakoRect,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            let raw = match read_aligned_ptr(bounds) {
                Ok(v) => v,
                Err(code) => return code,
            };
            rt.set_window_bounds(window_id, raw.into())
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_get_bounds(
    app: *const ZakoApp,
    window_id: u64,
    out_bounds: *mut ZakoRect,
) -> ZakoStatus {
    unsafe {
        with_runtime(app, |rt| {
            if let Err(code) = check_out_ptr(out_bounds) {
                return code;
            }
            match rt.get_window_bounds(window_id) {
                Ok(r) => match write_aligned_out(out_bounds, r.into()) {
                    Ok(()) => ZAKO_OK,
                    Err(code) => code,
                },
                Err(err) => map_wayland_err(err),
            }
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_min_size(
    app: *mut ZakoApp,
    window_id: u64,
    size: *const ZakoSize,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            let sz = match read_aligned_ptr(size) {
                Ok(v) => v,
                Err(code) => return code,
            };
            rt.set_window_min_size(
                window_id,
                Size {
                    width: sz.width,
                    height: sz.height,
                },
            )
            .map(|()| ZAKO_OK)
            .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_max_size(
    app: *mut ZakoApp,
    window_id: u64,
    size: *const ZakoSize,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            let sz = match read_aligned_ptr(size) {
                Ok(v) => v,
                Err(code) => return code,
            };
            rt.set_window_max_size(
                window_id,
                Size {
                    width: sz.width,
                    height: sz.height,
                },
            )
            .map(|()| ZAKO_OK)
            .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_resizable(
    app: *mut ZakoApp,
    window_id: u64,
    resizable: u8,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.set_window_resizable(window_id, resizable != 0)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_focus(app: *mut ZakoApp, window_id: u64) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.focus_window(window_id)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_blur(app: *mut ZakoApp, window_id: u64) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.blur_window(window_id)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_is_focused(
    app: *const ZakoApp,
    window_id: u64,
    out_focused: *mut u8,
) -> ZakoStatus {
    unsafe {
        with_runtime(app, |rt| {
            if let Err(code) = check_out_ptr(out_focused) {
                return code;
            }
            match rt.is_window_focused(window_id) {
                Ok(f) => match write_aligned_out(out_focused, u8::from(f)) {
                    Ok(()) => ZAKO_OK,
                    Err(code) => code,
                },
                Err(err) => map_wayland_err(err),
            }
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_minimize(app: *mut ZakoApp, window_id: u64) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.minimize_window(window_id)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_maximize(app: *mut ZakoApp, window_id: u64) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.set_window_maximized(window_id, true)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_unmaximize(app: *mut ZakoApp, window_id: u64) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.set_window_maximized(window_id, false)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_restore(app: *mut ZakoApp, window_id: u64) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            if let Err(err) = rt.set_window_maximized(window_id, false) {
                return map_wayland_err(err);
            }
            rt.set_window_fullscreen(window_id, false)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_fullscreen(
    app: *mut ZakoApp,
    window_id: u64,
    fullscreen: u8,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.set_window_fullscreen(window_id, fullscreen != 0)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_always_on_top(
    app: *mut ZakoApp,
    window_id: u64,
    always_on_top: u8,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.set_always_on_top(window_id, always_on_top != 0)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_skip_taskbar(
    app: *mut ZakoApp,
    window_id: u64,
    skip_taskbar: u8,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.set_window_skip_taskbar(window_id, skip_taskbar != 0)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_opacity(
    app: *mut ZakoApp,
    window_id: u64,
    opacity: *const f64,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            let val = match read_aligned_ptr(opacity) {
                Ok(v) => v,
                Err(code) => return code,
            };
            if !val.is_finite() {
                return ZAKO_ERR_INVALID_ARG;
            }
            rt.set_window_opacity(window_id, val)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_ignore_mouse_events(
    app: *mut ZakoApp,
    window_id: u64,
    ignore: u8,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.set_window_ignore_mouse_events(window_id, ignore != 0)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_ignores_mouse_events(
    app: *const ZakoApp,
    window_id: u64,
    out_ignore: *mut u8,
) -> ZakoStatus {
    unsafe {
        with_runtime(app, |rt| {
            if let Err(code) = check_out_ptr(out_ignore) {
                return code;
            }
            match rt.window_ignores_mouse_events(window_id) {
                Ok(v) => match write_aligned_out(out_ignore, u8::from(v)) {
                    Ok(()) => ZAKO_OK,
                    Err(code) => code,
                },
                Err(err) => map_wayland_err(err),
            }
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_set_input_region(
    app: *mut ZakoApp,
    window_id: u64,
    rects: *const ZakoRect,
    count: usize,
    full_surface: u8,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            let region = if full_surface != 0 {
                InputRegion::Full
            } else if count == 0 {
                InputRegion::Rects(Vec::new())
            } else {
                if rects.is_null()
                    || !rects.is_aligned()
                    || count
                        .checked_mul(std::mem::size_of::<ZakoRect>())
                        .is_none_or(|bytes| bytes > isize::MAX as usize)
                {
                    return ZAKO_ERR_INVALID_ARG;
                }
                let slice = std::slice::from_raw_parts(rects, count);
                InputRegion::Rects(slice.iter().copied().map(Rect::from).collect())
            };
            rt.set_window_input_region(window_id, region)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_start_drag(app: *mut ZakoApp, window_id: u64) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            rt.start_window_drag(window_id)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zako_window_start_resize(
    app: *mut ZakoApp,
    window_id: u64,
    edge: u32,
) -> ZakoStatus {
    unsafe {
        with_runtime_mut(app, |rt| {
            let Some(parsed) = ResizeEdge::from_raw(edge) else {
                return ZAKO_ERR_INVALID_ARG;
            };
            rt.start_window_resize(window_id, parsed)
                .map(|()| ZAKO_OK)
                .unwrap_or_else(map_wayland_err)
        })
    }
}
