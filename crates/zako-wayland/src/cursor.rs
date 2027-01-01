//! Cursor shape mapping for `wp_cursor_shape_v1` and HiDPI-aware `wayland-cursor`
//! (`xcursor`) fallback when a compositor does not expose `wp_cursor_shape_manager_v1`.

use std::collections::{HashMap, HashSet};

use smithay_client_toolkit::{compositor::CompositorState, shm::Shm};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    protocol::{wl_pointer, wl_surface},
};
use wayland_cursor::CursorTheme;
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape;
use zako_core::CursorShape;

use crate::state::WaylandState;

pub use zako_desktop::{cursor_shape_to_xcursor_names, resolve_cursor_pixel_size};

/// Convert buffer-pixel cursor dimensions and hotspot into surface-local
/// logical coordinates for `wl_surface.damage` (v<4) and `wl_pointer.set_cursor`.
pub const fn scale_cursor_damage_and_hotspot(
    buf_w: u32,
    buf_h: u32,
    hx: u32,
    hy: u32,
    scale: i32,
) -> ((i32, i32), (i32, i32)) {
    let s = if scale < 1 { 1 } else { scale };
    let logical_w = (buf_w as i32).saturating_add(s - 1) / s;
    let logical_h = (buf_h as i32).saturating_add(s - 1) / s;
    let lw = if logical_w < 1 { 1 } else { logical_w };
    let lh = if logical_h < 1 { 1 } else { logical_h };
    let hot_x = (hx as i32) / s;
    let hot_y = (hy as i32) / s;
    ((lw, lh), (hot_x, hot_y))
}

/// Map all 31 `zako_core::CursorShape` variants to `wp_cursor_shape_device_v1::Shape`.
/// Returns `None` for [`CursorShape::None`] (caller hides the cursor via `wl_pointer.set_cursor`).
pub fn cursor_shape_to_wp(shape: CursorShape) -> Option<Shape> {
    Some(match shape {
        CursorShape::Default => Shape::Default,
        CursorShape::Pointer => Shape::Pointer,
        CursorShape::Text => Shape::Text,
        CursorShape::Move => Shape::Move,
        CursorShape::ResizeEW => Shape::EwResize,
        CursorShape::ResizeNS => Shape::NsResize,
        CursorShape::ResizeNWSE => Shape::NwseResize,
        CursorShape::ResizeNESW => Shape::NeswResize,
        CursorShape::NotAllowed => Shape::NotAllowed,
        CursorShape::Crosshair => Shape::Crosshair,
        CursorShape::Grab => Shape::Grab,
        CursorShape::Grabbing => Shape::Grabbing,
        CursorShape::ResizeN => Shape::NResize,
        CursorShape::ResizeE => Shape::EResize,
        CursorShape::ResizeS => Shape::SResize,
        CursorShape::ResizeW => Shape::WResize,
        CursorShape::ResizeColumn => Shape::ColResize,
        CursorShape::ResizeRow => Shape::RowResize,
        CursorShape::VerticalText => Shape::VerticalText,
        CursorShape::Copy => Shape::Copy,
        CursorShape::Alias => Shape::Alias,
        CursorShape::ContextMenu => Shape::ContextMenu,
        CursorShape::None => return None,
        CursorShape::Progress => Shape::Progress,
        CursorShape::Wait => Shape::Wait,
        CursorShape::Help => Shape::Help,
        CursorShape::Cell => Shape::Cell,
        CursorShape::ZoomIn => Shape::ZoomIn,
        CursorShape::ZoomOut => Shape::ZoomOut,
        CursorShape::AllScroll => Shape::AllScroll,
        CursorShape::NoDrop => Shape::NoDrop,
        _ => Shape::Default,
    })
}

/// Lazily loaded per-scale `wayland-cursor` themes and dedicated cursor
/// `wl_surface` used when the compositor does not advertise `wp_cursor_shape_manager_v1`.
#[derive(Default)]
pub struct FallbackCursorState {
    themes: HashMap<u32, CursorTheme>,
    failed_sizes: HashSet<u32>,
    surface: Option<wl_surface::WlSurface>,
}

impl FallbackCursorState {
    /// Apply `shape` via `wl_pointer.set_cursor` using an XCursor theme buffer
    /// scaled for `integer_scale`. Returns `true` if a cursor request was sent.
    #[allow(clippy::too_many_arguments)]
    pub fn apply(
        &mut self,
        conn: &Connection,
        shm: &Shm,
        compositor: &CompositorState,
        qh: &QueueHandle<WaylandState>,
        pointer: &wl_pointer::WlPointer,
        serial: u32,
        shape: CursorShape,
        integer_scale: i32,
    ) -> bool {
        if shape == CursorShape::None {
            pointer.set_cursor(serial, None, 0, 0);
            return true;
        }
        let env_size = std::env::var("XCURSOR_SIZE").ok();
        let (scale, target_px) = resolve_cursor_pixel_size(env_size.as_deref(), integer_scale);
        if self.failed_sizes.contains(&target_px) {
            return false;
        }
        if let std::collections::hash_map::Entry::Vacant(e) = self.themes.entry(target_px) {
            let theme_name =
                std::env::var("XCURSOR_THEME").unwrap_or_else(|_| "default".to_owned());
            match CursorTheme::load_from_name(conn, shm.wl_shm().clone(), &theme_name, target_px) {
                Ok(theme) => {
                    e.insert(theme);
                }
                Err(_) => {
                    self.failed_sizes.insert(target_px);
                    return false;
                }
            }
        }
        let Some(theme) = self.themes.get_mut(&target_px) else {
            return false;
        };
        let names = cursor_shape_to_xcursor_names(shape);
        let chosen_name = names
            .iter()
            .copied()
            .find(|&name| theme.get_cursor(name).is_some_and(|c| c.image_count() > 0));
        let Some(name) = chosen_name else {
            return false;
        };
        let Some(cursor) = theme.get_cursor(name) else {
            return false;
        };
        let img = &cursor[0];
        let (w, h) = img.dimensions();
        let (hx, hy) = img.hotspot();
        let ((logical_w, logical_h), (hot_x, hot_y)) =
            scale_cursor_damage_and_hotspot(w, h, hx, hy, scale);

        let surface = self
            .surface
            .get_or_insert_with(|| compositor.create_surface(qh));
        if surface.version() >= 3 {
            surface.set_buffer_scale(scale);
        }
        surface.attach(Some(img), 0, 0);
        if surface.version() >= 4 {
            surface.damage_buffer(0, 0, w as i32, h as i32);
        } else {
            surface.damage(0, 0, logical_w, logical_h);
        }
        surface.commit();
        pointer.set_cursor(serial, Some(surface), hot_x, hot_y);
        true
    }

    pub fn destroy(&mut self) {
        if let Some(surface) = self.surface.take() {
            surface.destroy();
        }
        self.themes.clear();
        self.failed_sizes.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_SHAPES: [CursorShape; 31] = [
        CursorShape::Default,
        CursorShape::Pointer,
        CursorShape::Text,
        CursorShape::Move,
        CursorShape::ResizeEW,
        CursorShape::ResizeNS,
        CursorShape::ResizeNWSE,
        CursorShape::ResizeNESW,
        CursorShape::NotAllowed,
        CursorShape::Crosshair,
        CursorShape::Grab,
        CursorShape::Grabbing,
        CursorShape::ResizeN,
        CursorShape::ResizeE,
        CursorShape::ResizeS,
        CursorShape::ResizeW,
        CursorShape::ResizeColumn,
        CursorShape::ResizeRow,
        CursorShape::VerticalText,
        CursorShape::Copy,
        CursorShape::Alias,
        CursorShape::ContextMenu,
        CursorShape::None,
        CursorShape::Progress,
        CursorShape::Wait,
        CursorShape::Help,
        CursorShape::Cell,
        CursorShape::ZoomIn,
        CursorShape::ZoomOut,
        CursorShape::AllScroll,
        CursorShape::NoDrop,
    ];

    #[test]
    fn all_31_cursor_shapes_map_for_wp_and_xcursor() {
        for shape in ALL_SHAPES {
            if shape == CursorShape::None {
                assert_eq!(cursor_shape_to_wp(shape), None);
                assert!(cursor_shape_to_xcursor_names(shape).is_empty());
            } else {
                assert!(cursor_shape_to_wp(shape).is_some(), "{shape:?} missing wp shape");
                let names = cursor_shape_to_xcursor_names(shape);
                assert!(!names.is_empty(), "{shape:?} missing xcursor names");
                assert!(
                    names.contains(&"default") || names.contains(&"left_ptr"),
                    "{shape:?} should end with a universal fallback"
                );
            }
        }
        assert_eq!(cursor_shape_to_xcursor_names(CursorShape::Pointer)[0], "pointer");
        assert_eq!(cursor_shape_to_xcursor_names(CursorShape::Text)[0], "text");
        assert_eq!(cursor_shape_to_xcursor_names(CursorShape::ResizeEW)[0], "ew-resize");
        assert_eq!(cursor_shape_to_xcursor_names(CursorShape::Wait)[0], "wait");
    }

    #[test]
    fn xcursor_hidpi_size_damage_and_hotspot_scaling() {
        assert_eq!(resolve_cursor_pixel_size(None, 1), (1, 24));
        assert_eq!(resolve_cursor_pixel_size(None, 2), (2, 48));
        assert_eq!(resolve_cursor_pixel_size(Some("32"), 2), (2, 64));
        assert_eq!(resolve_cursor_pixel_size(Some("invalid"), 0), (1, 24));
        assert_eq!(
            scale_cursor_damage_and_hotspot(48, 48, 12, 10, 2),
            ((24, 24), (6, 5))
        );
        assert_eq!(
            scale_cursor_damage_and_hotspot(49, 49, 13, 11, 2),
            ((25, 25), (6, 5))
        );
    }
}
