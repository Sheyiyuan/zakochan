//! Shared XCursor theme name mapping and pixel-size resolution for all 31
//! `zako_core::CursorShape` variants, reused by `zako-wayland` and `zako-x11`.

use zako_core::CursorShape;

/// Default logical cursor size (in pixels) used when loading an `xcursor` theme
/// and `XCURSOR_SIZE` is unset or invalid.
const DEFAULT_CURSOR_SIZE: u32 = 24;
const MAX_BASE_CURSOR_SIZE: u32 = 256;

/// Parse a base logical cursor size from an optional `XCURSOR_SIZE` value and
/// scale it by the target surface's integer buffer scale (`>= 1`).
pub fn resolve_cursor_pixel_size(env_size: Option<&str>, integer_scale: i32) -> (i32, u32) {
    let scale = integer_scale.max(1);
    let base = env_size
        .and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|&v| v > 0)
        .map(|v| v.min(MAX_BASE_CURSOR_SIZE))
        .unwrap_or(DEFAULT_CURSOR_SIZE);
    let px = base.saturating_mul(scale as u32);
    (scale, px)
}

/// Map all 31 `zako_core::CursorShape` variants to candidate XCursor theme names
/// (standard CSS / Wayland cursor-spec names followed by traditional X11 fallbacks).
/// Returns an empty slice for [`CursorShape::None`].
pub fn cursor_shape_to_xcursor_names(shape: CursorShape) -> &'static [&'static str] {
    match shape {
        CursorShape::Default => &["default", "left_ptr"],
        CursorShape::Pointer => &["pointer", "hand2", "hand1", "default", "left_ptr"],
        CursorShape::Text => &["text", "xterm", "ibeam", "default", "left_ptr"],
        CursorShape::Move => &["move", "fleur", "all-scroll", "default", "left_ptr"],
        CursorShape::ResizeEW => &[
            "ew-resize",
            "sb_h_double_arrow",
            "h_double_arrow",
            "size_hor",
            "default",
            "left_ptr",
        ],
        CursorShape::ResizeNS => &[
            "ns-resize",
            "sb_v_double_arrow",
            "v_double_arrow",
            "size_ver",
            "default",
            "left_ptr",
        ],
        CursorShape::ResizeNWSE => &[
            "nwse-resize",
            "bd_double_arrow",
            "size_fdiag",
            "default",
            "left_ptr",
        ],
        CursorShape::ResizeNESW => &[
            "nesw-resize",
            "fd_double_arrow",
            "size_bdiag",
            "default",
            "left_ptr",
        ],
        CursorShape::NotAllowed => &[
            "not-allowed",
            "crossed_circle",
            "forbidden",
            "no-drop",
            "default",
            "left_ptr",
        ],
        CursorShape::Crosshair => &["crosshair", "cross", "tcross", "default", "left_ptr"],
        CursorShape::Grab => &["grab", "openhand", "hand1", "default", "left_ptr"],
        CursorShape::Grabbing => &["grabbing", "closedhand", "dnd-move", "default", "left_ptr"],
        CursorShape::ResizeN => &["n-resize", "top_side", "ns-resize", "default", "left_ptr"],
        CursorShape::ResizeE => &["e-resize", "right_side", "ew-resize", "default", "left_ptr"],
        CursorShape::ResizeS => &["s-resize", "bottom_side", "ns-resize", "default", "left_ptr"],
        CursorShape::ResizeW => &["w-resize", "left_side", "ew-resize", "default", "left_ptr"],
        CursorShape::ResizeColumn => &[
            "col-resize",
            "split_h",
            "sb_h_double_arrow",
            "ew-resize",
            "default",
            "left_ptr",
        ],
        CursorShape::ResizeRow => &[
            "row-resize",
            "split_v",
            "sb_v_double_arrow",
            "ns-resize",
            "default",
            "left_ptr",
        ],
        CursorShape::VerticalText => &["vertical-text", "text", "xterm", "default", "left_ptr"],
        CursorShape::Copy => &["copy", "dnd-copy", "default", "left_ptr"],
        CursorShape::Alias => &["alias", "dnd-link", "link", "default", "left_ptr"],
        CursorShape::ContextMenu => &["context-menu", "default", "left_ptr"],
        CursorShape::None => &[],
        CursorShape::Progress => &[
            "progress",
            "left_ptr_watch",
            "half-busy",
            "watch",
            "default",
            "left_ptr",
        ],
        CursorShape::Wait => &["wait", "watch", "clock", "default", "left_ptr"],
        CursorShape::Help => &["help", "question_arrow", "whats_this", "default", "left_ptr"],
        CursorShape::Cell => &["cell", "plus", "crosshair", "default", "left_ptr"],
        CursorShape::ZoomIn => &["zoom-in", "default", "left_ptr"],
        CursorShape::ZoomOut => &["zoom-out", "default", "left_ptr"],
        CursorShape::AllScroll => &["all-scroll", "fleur", "move", "default", "left_ptr"],
        CursorShape::NoDrop => &[
            "no-drop",
            "dnd-no-drop",
            "not-allowed",
            "crossed_circle",
            "default",
            "left_ptr",
        ],
        _ => &["default", "left_ptr"],
    }
}
