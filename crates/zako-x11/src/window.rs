//! X11 visual/colormap selection (32-bit TrueColor ARGB + root fallback),
//! managed window model, and pure geometry helpers for Layer-shell and Flyout windows.

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    Colormap, ColormapAlloc, ConnectionExt as _, Depth, Format, ImageOrder, VisualClass, Visualid,
    Window,
};
use zako_core::{CursorShape, DisplayInfo, InputRegion, Rect, Size};
#[cfg(feature = "ime-dbus")]
use zako_desktop::TextInputParams;
use zako_desktop::{
    FlyoutAlign, FlyoutCreateParams, FlyoutSide, LayerCreateParams, anchor_flags,
};

use crate::surface::X11SurfaceState;

/// Pure visual selection helper verifying little-endian 32-bit ARGB8888 format
/// (`B,G,R,A` in memory, exact 8-bit channel masks, and 32bpp pixmap format).
pub fn find_argb32_visual_id(
    image_byte_order: ImageOrder,
    pixmap_formats: &[Format],
    allowed_depths: &[Depth],
) -> Option<Visualid> {
    if image_byte_order != ImageOrder::LSB_FIRST {
        return None;
    }
    let has_32bpp = pixmap_formats
        .iter()
        .any(|pf| pf.depth == 32 && pf.bits_per_pixel == 32);
    if !has_32bpp {
        return None;
    }
    allowed_depths.iter().find_map(|d| {
        if d.depth != 32 {
            return None;
        }
        d.visuals.iter().find_map(|v| {
            (v.class == VisualClass::TRUE_COLOR
                && v.bits_per_rgb_value == 8
                && v.red_mask == 0x00ff_0000
                && v.green_mask == 0x0000_ff00
                && v.blue_mask == 0x0000_00ff)
                .then_some(v.visual_id)
        })
    })
}

/// Selected X11 visual, depth, and colormap (32-bit ARGB when available).
#[derive(Debug, Clone, Copy)]
pub struct X11VisualInfo {
    pub depth: u8,
    pub visual_id: Visualid,
    pub colormap: Colormap,
    pub owns_colormap: bool,
    pub has_alpha: bool,
}

impl X11VisualInfo {
    /// Prefer a 32-bit TrueColor ARGB visual with exact ARGB8888 channel masks and
    /// an isolated colormap; smoothly fall back to the root screen visual otherwise.
    pub fn select<C: Connection>(conn: &C, screen_num: usize) -> Self {
        let setup = conn.setup();
        let screen = &setup.roots[screen_num];
        let argb_visual = find_argb32_visual_id(
            setup.image_byte_order,
            &setup.pixmap_formats,
            &screen.allowed_depths,
        );

        if let Some(visual_id) = argb_visual
            && let Ok(cmap) = conn.generate_id()
            && conn
                .create_colormap(ColormapAlloc::NONE, cmap, screen.root, visual_id)
                .is_ok()
        {
            return Self {
                depth: 32,
                visual_id,
                colormap: cmap,
                owns_colormap: true,
                has_alpha: true,
            };
        }

        Self {
            depth: screen.root_depth,
            visual_id: screen.root_visual,
            colormap: screen.default_colormap,
            owns_colormap: false,
            has_alpha: false,
        }
    }

    pub fn destroy<C: Connection>(&mut self, conn: &C) {
        if self.owns_colormap {
            let _ = conn.free_colormap(self.colormap);
            self.owns_colormap = false;
        }
    }
}

/// High-level role of an X11 managed window.
#[derive(Debug, Clone)]
pub enum X11WindowKind {
    Toplevel,
    Layer(LayerCreateParams),
    Flyout(FlyoutCreateParams),
}

/// Managed X11 window state tracked by `X11State`.
pub struct X11ManagedWindow {
    pub window_id: u64,
    pub xid: Window,
    pub kind: X11WindowKind,
    #[allow(dead_code)]
    pub flags: u32,
    pub title: String,
    pub bounds: Rect,
    #[cfg(feature = "ime-dbus")]
    pub root_origin_px: (i32, i32),
    pub has_explicit_position: bool,
    pub min_size: Size,
    pub max_size: Size,
    pub resizable: bool,
    pub focusable: bool,
    pub visible: bool,
    pub focused: bool,
    pub maximized: bool,
    pub fullscreen: bool,
    pub always_on_top: bool,
    pub skip_taskbar: bool,
    pub opacity: Option<f64>,
    pub ignore_mouse_events: bool,
    pub input_region: InputRegion,
    pub cursor_shape: CursorShape,
    pub parent_window_id: Option<u64>,
    pub child_popups: Vec<u64>,
    pub surface: X11SurfaceState,
    #[cfg(feature = "ime-dbus")]
    pub text_input: Option<TextInputParams>,
    pub override_redirect: bool,
}

/// Convert a normalized window opacity `0.0..=1.0` to an EWMH `_NET_WM_WINDOW_OPACITY` cardinal.
/// Intercepts `NaN` safely as fully opaque (`u32::MAX`).
pub fn opacity_to_cardinal(opacity: f64) -> u32 {
    if opacity.is_nan() {
        return u32::MAX;
    }
    let clamped = opacity.clamp(0.0, 1.0);
    (clamped * f64::from(u32::MAX)).round() as u32
}

/// Resolve the target monitor work area for a layer-shell window (`display_id` or primary).
pub fn resolve_target_work_area(displays: &[DisplayInfo], display_id: Option<i64>) -> Rect {
    if let Some(target_id) = display_id
        && let Some(d) = displays.iter().find(|d| d.id == target_id)
    {
        return d.work_area;
    }
    displays
        .iter()
        .find(|d| d.primary)
        .or_else(|| displays.first())
        .map(|d| d.work_area)
        .unwrap_or_else(|| Rect::new(0, 0, 1920, 1080))
}

/// Find the work area of the monitor containing logical point `(x, y)`, falling back to primary.
pub fn resolve_work_area_for_point(displays: &[DisplayInfo], x: i32, y: i32) -> Rect {
    if let Some(d) = displays.iter().find(|d| {
        x >= d.bounds.x && x < d.bounds.right() && y >= d.bounds.y && y < d.bounds.bottom()
    }) {
        return d.work_area;
    }
    resolve_target_work_area(displays, None)
}

/// Resolve the monitor work area containing a flyout's parent center or anchor point.
pub fn resolve_flyout_work_area(
    displays: &[DisplayInfo],
    flyout: &FlyoutCreateParams,
    parent_bounds: Option<Rect>,
) -> Rect {
    if let Some(pb) = parent_bounds {
        let cx = pb.x.saturating_add(pb.width / 2);
        let cy = pb.y.saturating_add(pb.height / 2);
        return resolve_work_area_for_point(displays, cx, cy);
    }
    if flyout.anchor.width > 0
        || flyout.anchor.height > 0
        || flyout.anchor.x != 0
        || flyout.anchor.y != 0
    {
        let cx = flyout.anchor.x.saturating_add(flyout.anchor.width / 2);
        let cy = flyout.anchor.y.saturating_add(flyout.anchor.height / 2);
        return resolve_work_area_for_point(displays, cx, cy);
    }
    resolve_target_work_area(displays, None)
}

/// Compute logical global bounds for a layer-shell window emulated on X11,
/// honoring target display `work_area`, `anchors` (`TOP`/`BOTTOM`/`LEFT`/`RIGHT`),
/// and `margins` (`[top, right, bottom, left]`).
pub fn compute_layer_x11_bounds(
    layer: &LayerCreateParams,
    work_area: Rect,
    requested: Rect,
) -> Rect {
    let has_top = (layer.anchors & anchor_flags::TOP) != 0;
    let has_bottom = (layer.anchors & anchor_flags::BOTTOM) != 0;
    let has_left = (layer.anchors & anchor_flags::LEFT) != 0;
    let has_right = (layer.anchors & anchor_flags::RIGHT) != 0;

    let [m_top, m_right, m_bottom, m_left] = layer.margins;

    let width = if has_left && has_right && requested.width <= 0 {
        (work_area.width - m_left - m_right).max(1)
    } else {
        requested.width.max(1)
    };
    let height = if has_top && has_bottom && requested.height <= 0 {
        (work_area.height - m_top - m_bottom).max(1)
    } else {
        requested.height.max(1)
    };

    let x = if has_left && has_right {
        work_area.x.saturating_add(m_left)
    } else if has_right {
        work_area
            .right()
            .saturating_sub(width)
            .saturating_sub(m_right)
    } else if has_left {
        work_area.x.saturating_add(m_left)
    } else if requested.x != 0 {
        requested.x
    } else {
        work_area.x + (work_area.width - width) / 2
    };

    let y = if has_top && has_bottom {
        work_area.y.saturating_add(m_top)
    } else if has_bottom {
        work_area
            .bottom()
            .saturating_sub(height)
            .saturating_sub(m_bottom)
    } else if has_top {
        work_area.y.saturating_add(m_top)
    } else if requested.y != 0 {
        requested.y
    } else {
        work_area.y + (work_area.height - height) / 2
    };

    Rect::new(x, y, width, height)
}

/// Compute logical global bounds for a Flyout popup anchored to `parent_bounds`
/// (if present, interpreting `flyout.anchor` as parent-local coordinates) or to
/// `work_area` directly, clamping inside `work_area` to prevent clipping off-screen.
pub fn compute_flyout_x11_bounds(
    flyout: &FlyoutCreateParams,
    parent_bounds: Option<Rect>,
    work_area: Rect,
    requested_size: Rect,
) -> Rect {
    let w = requested_size.width.max(1);
    let h = requested_size.height.max(1);

    let anchor_global = match parent_bounds {
        Some(pb) => Rect::new(
            pb.x.saturating_add(flyout.anchor.x),
            pb.y.saturating_add(flyout.anchor.y),
            flyout.anchor.width.max(0),
            flyout.anchor.height.max(0),
        ),
        None => {
            if flyout.anchor.width > 0
                || flyout.anchor.height > 0
                || flyout.anchor.x != 0
                || flyout.anchor.y != 0
            {
                flyout.anchor
            } else {
                Rect::new(
                    work_area.x + work_area.width / 2,
                    work_area.y + work_area.height / 2,
                    0,
                    0,
                )
            }
        }
    };

    let gap = flyout.gap;
    let align_axis = |start: i32, anchor_len: i32, popup_len: i32| -> i32 {
        match flyout.align {
            FlyoutAlign::Start => start,
            FlyoutAlign::Center => start + (anchor_len - popup_len) / 2,
            FlyoutAlign::End => start + anchor_len - popup_len,
        }
    };

    let (mut x, mut y) = match flyout.side {
        FlyoutSide::Bottom => (
            align_axis(anchor_global.x, anchor_global.width, w),
            anchor_global.bottom().saturating_add(gap),
        ),
        FlyoutSide::Top => (
            align_axis(anchor_global.x, anchor_global.width, w),
            anchor_global.y.saturating_sub(h).saturating_sub(gap),
        ),
        FlyoutSide::Right => (
            anchor_global.right().saturating_add(gap),
            align_axis(anchor_global.y, anchor_global.height, h),
        ),
        FlyoutSide::Left => (
            anchor_global.x.saturating_sub(w).saturating_sub(gap),
            align_axis(anchor_global.y, anchor_global.height, h),
        ),
    };

    let max_x = work_area.right().saturating_sub(w).max(work_area.x);
    let max_y = work_area.bottom().saturating_sub(h).max(work_area.y);
    x = x.clamp(work_area.x, max_x);
    y = y.clamp(work_area.y, max_y);

    Rect::new(x, y, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use x11rb::protocol::xproto::Visualtype;
    use zako_core::{KeyboardInteractivity, Layer};

    #[test]
    fn opacity_cardinal_clamps_and_guards_nan() {
        assert_eq!(opacity_to_cardinal(0.0), 0);
        assert_eq!(opacity_to_cardinal(-1.0), 0);
        assert_eq!(opacity_to_cardinal(f64::NEG_INFINITY), 0);
        assert_eq!(opacity_to_cardinal(1.0), u32::MAX);
        assert_eq!(opacity_to_cardinal(2.5), u32::MAX);
        assert_eq!(opacity_to_cardinal(f64::INFINITY), u32::MAX);
        assert_eq!(opacity_to_cardinal(f64::NAN), u32::MAX);
        let half = opacity_to_cardinal(0.5);
        assert!((i64::from(half) - i64::from(u32::MAX / 2)).abs() <= 1);
    }

    #[test]
    fn argb32_visual_selection_enforces_exact_masks_bpp_and_endianness() {
        let good_visual = Visualtype {
            visual_id: 0x42,
            class: VisualClass::TRUE_COLOR,
            bits_per_rgb_value: 8,
            colormap_entries: 256,
            red_mask: 0x00ff_0000,
            green_mask: 0x0000_ff00,
            blue_mask: 0x0000_00ff,
        };
        let bgr_visual = Visualtype {
            visual_id: 0x41,
            red_mask: 0x0000_00ff,
            green_mask: 0x0000_ff00,
            blue_mask: 0x00ff_0000,
            ..good_visual
        };
        let ten_bit_visual = Visualtype {
            visual_id: 0x40,
            bits_per_rgb_value: 10,
            ..good_visual
        };
        let depths = vec![Depth {
            depth: 32,
            visuals: vec![ten_bit_visual, bgr_visual, good_visual],
        }];
        let fmt32 = vec![Format {
            depth: 32,
            bits_per_pixel: 32,
            scanline_pad: 32,
        }];
        let fmt24 = vec![Format {
            depth: 24,
            bits_per_pixel: 32,
            scanline_pad: 32,
        }];

        assert_eq!(
            find_argb32_visual_id(ImageOrder::LSB_FIRST, &fmt32, &depths),
            Some(0x42)
        );
        assert_eq!(
            find_argb32_visual_id(ImageOrder::MSB_FIRST, &fmt32, &depths),
            None
        );
        assert_eq!(
            find_argb32_visual_id(ImageOrder::LSB_FIRST, &fmt24, &depths),
            None
        );
    }

    #[test]
    fn layer_bounds_places_bottom_right_card_on_work_area() {
        let wa = Rect::new(0, 32, 1920, 1008);
        let layer = LayerCreateParams {
            layer: Layer::Overlay,
            namespace: "pet".into(),
            display_id: None,
            anchors: anchor_flags::BOTTOM | anchor_flags::RIGHT,
            exclusive_zone: 0,
            margins: [0, 16, 20, 0],
            keyboard: KeyboardInteractivity::OnDemand,
            fallback_toplevel: false,
        };
        let rect = compute_layer_x11_bounds(&layer, wa, Rect::new(0, 0, 300, 120));
        assert_eq!(
            rect,
            Rect::new(1920 - 300 - 16, 32 + 1008 - 120 - 20, 300, 120)
        );
    }

    #[test]
    fn flyout_bounds_uses_parent_monitor_work_area_on_multimonitor() {
        let displays = vec![
            DisplayInfo {
                id: 1,
                label: "DP-1".into(),
                bounds: Rect::new(0, 0, 1920, 1080),
                work_area: Rect::new(0, 0, 1920, 1040),
                scale_factor: 1.0,
                refresh_hz: 60.0,
                rotation: 0,
                internal: false,
                primary: true,
            },
            DisplayInfo {
                id: 2,
                label: "DP-2".into(),
                bounds: Rect::new(1920, 0, 1920, 1080),
                work_area: Rect::new(1920, 0, 1920, 1040),
                scale_factor: 1.0,
                refresh_hz: 60.0,
                rotation: 0,
                internal: false,
                primary: false,
            },
        ];
        let parent_on_second = Rect::new(2200, 200, 400, 300);
        let flyout = FlyoutCreateParams {
            parent_window_id: Some(1),
            tray_id: None,
            anchor: Rect::new(10, 20, 30, 10),
            gap: 8,
            side: FlyoutSide::Bottom,
            align: FlyoutAlign::Start,
            focusable: true,
            popover: true,
        };
        let wa = resolve_flyout_work_area(&displays, &flyout, Some(parent_on_second));
        assert_eq!(wa, Rect::new(1920, 0, 1920, 1040));
        let rect = compute_flyout_x11_bounds(&flyout, Some(parent_on_second), wa, Rect::new(0, 0, 200, 100));
        assert_eq!(rect, Rect::new(2210, 238, 200, 100));
    }
}
