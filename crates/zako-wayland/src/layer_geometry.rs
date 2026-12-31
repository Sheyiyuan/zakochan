//! Pure `zwlr_layer_shell_v1` edge-anchor margin and global-origin conversions.

use zako_core::Rect;

use crate::anchor_flags;

fn clamp_i32(v: i64) -> i32 {
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Preserve a layer surface's edge-anchoring direction while converting desired
/// global `bounds` on target monitor `mon` into `(effective_anchors, margins)`
/// in `zwlr_layer_surface_v1::set_margin` order `[top, right, bottom, left]`.
pub(crate) fn compute_layer_anchors_and_margins(
    anchors: u32,
    mon: Rect,
    bounds: Rect,
) -> (u32, [i32; 4]) {
    let has_top = (anchors & anchor_flags::TOP) != 0;
    let has_bottom = (anchors & anchor_flags::BOTTOM) != 0;
    let has_left = (anchors & anchor_flags::LEFT) != 0;
    let has_right = (anchors & anchor_flags::RIGHT) != 0;

    let mut eff_anchors = anchors;

    let (margin_left, margin_right) = if has_right && !has_left {
        let right = (i64::from(mon.x) + i64::from(mon.width))
            - (i64::from(bounds.x) + i64::from(bounds.width));
        (0, clamp_i32(right))
    } else if has_left && has_right {
        let left = i64::from(bounds.x) - i64::from(mon.x);
        let right = (i64::from(mon.x) + i64::from(mon.width))
            - (i64::from(bounds.x) + i64::from(bounds.width));
        (clamp_i32(left), clamp_i32(right))
    } else {
        if !has_left {
            eff_anchors |= anchor_flags::LEFT;
        }
        let left = i64::from(bounds.x) - i64::from(mon.x);
        (clamp_i32(left), 0)
    };

    let (margin_top, margin_bottom) = if has_bottom && !has_top {
        let bottom = (i64::from(mon.y) + i64::from(mon.height))
            - (i64::from(bounds.y) + i64::from(bounds.height));
        (0, clamp_i32(bottom))
    } else if has_top && has_bottom {
        let top = i64::from(bounds.y) - i64::from(mon.y);
        let bottom = (i64::from(mon.y) + i64::from(mon.height))
            - (i64::from(bounds.y) + i64::from(bounds.height));
        (clamp_i32(top), clamp_i32(bottom))
    } else {
        if !has_top {
            eff_anchors |= anchor_flags::TOP;
        }
        let top = i64::from(bounds.y) - i64::from(mon.y);
        (clamp_i32(top), 0)
    };

    (eff_anchors, [margin_top, margin_right, margin_bottom, margin_left])
}

/// Inverse of [`compute_layer_anchors_and_margins`]: derive the global `(x, y)`
/// origin of a layer surface on monitor `mon` from its `anchors`, `margins`
/// (`[top, right, bottom, left]`), and logical `(width, height)`.
pub(crate) fn layer_global_origin_from_margins(
    anchors: u32,
    mon: Rect,
    margins: [i32; 4],
    width: i32,
    height: i32,
) -> (i32, i32) {
    let has_top = (anchors & anchor_flags::TOP) != 0;
    let has_bottom = (anchors & anchor_flags::BOTTOM) != 0;
    let has_left = (anchors & anchor_flags::LEFT) != 0;
    let has_right = (anchors & anchor_flags::RIGHT) != 0;

    let gx = if has_right && !has_left {
        i64::from(mon.x) + i64::from(mon.width) - i64::from(width) - i64::from(margins[1])
    } else if !has_left && !has_right {
        i64::from(mon.x) + (i64::from(mon.width) - i64::from(width)) / 2
    } else {
        i64::from(mon.x) + i64::from(margins[3])
    };
    let gy = if has_bottom && !has_top {
        i64::from(mon.y) + i64::from(mon.height) - i64::from(height) - i64::from(margins[2])
    } else if !has_top && !has_bottom {
        i64::from(mon.y) + (i64::from(mon.height) - i64::from(height)) / 2
    } else {
        i64::from(mon.y) + i64::from(margins[0])
    };
    (clamp_i32(gx), clamp_i32(gy))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anchor_flags::{BOTTOM, LEFT, RIGHT, TOP};

    #[test]
    fn layer_bounds_preserves_all_four_corner_anchors() {
        let mon = Rect::new(0, 0, 1920, 1080);

        // TOP | LEFT
        let b_tl = Rect::new(24, 36, 320, 96);
        let (a_tl, m_tl) = compute_layer_anchors_and_margins(TOP | LEFT, mon, b_tl);
        assert_eq!(a_tl, TOP | LEFT);
        assert_eq!(m_tl, [36, 0, 0, 24]);
        assert_eq!(
            layer_global_origin_from_margins(a_tl, mon, m_tl, b_tl.width, b_tl.height),
            (24, 36)
        );

        // TOP | RIGHT
        let b_tr = Rect::new(1580, 40, 320, 96);
        let (a_tr, m_tr) = compute_layer_anchors_and_margins(TOP | RIGHT, mon, b_tr);
        assert_eq!(a_tr, TOP | RIGHT);
        assert_eq!(m_tr, [40, 20, 0, 0]);
        assert_eq!(
            layer_global_origin_from_margins(a_tr, mon, m_tr, b_tr.width, b_tr.height),
            (1580, 40)
        );

        // BOTTOM | LEFT
        let b_bl = Rect::new(16, 960, 320, 96);
        let (a_bl, m_bl) = compute_layer_anchors_and_margins(BOTTOM | LEFT, mon, b_bl);
        assert_eq!(a_bl, BOTTOM | LEFT);
        assert_eq!(m_bl, [0, 0, 24, 16]);
        assert_eq!(
            layer_global_origin_from_margins(a_bl, mon, m_bl, b_bl.width, b_bl.height),
            (16, 960)
        );

        // BOTTOM | RIGHT (e.g. track-change overlay card in bottom-right corner)
        let b_br = Rect::new(1584, 968, 320, 96);
        let (a_br, m_br) = compute_layer_anchors_and_margins(BOTTOM | RIGHT, mon, b_br);
        assert_eq!(a_br, BOTTOM | RIGHT);
        assert_eq!(m_br, [0, 16, 16, 0]);
        assert_eq!(
            layer_global_origin_from_margins(a_br, mon, m_br, b_br.width, b_br.height),
            (1584, 968)
        );

        // Unanchored (0) promotes to TOP | LEFT so margins take effect.
        let (a_none, m_none) = compute_layer_anchors_and_margins(0, mon, b_tl);
        assert_eq!(a_none, TOP | LEFT);
        assert_eq!(m_none, [36, 0, 0, 24]);

        // Dual-edge bar (TOP | LEFT | RIGHT) preserves all three anchors.
        let bar = Rect::new(100, 12, 1720, 40);
        let (a_bar, m_bar) = compute_layer_anchors_and_margins(TOP | LEFT | RIGHT, mon, bar);
        assert_eq!(a_bar, TOP | LEFT | RIGHT);
        assert_eq!(m_bar, [12, 100, 0, 100]);
    }

    #[test]
    fn layer_bounds_handles_negative_multimonitor_and_offscreen_negative_margins() {
        // Left/upper secondary monitor with negative global origin: [-1920..0) x [-200..880).
        let neg_mon = Rect::new(-1920, -200, 1920, 1080);

        // BOTTOM | RIGHT card 16px inside bottom-right corner of negative monitor.
        let card_in = Rect::new(-336, 768, 320, 96);
        let (a, m) = compute_layer_anchors_and_margins(BOTTOM | RIGHT, neg_mon, card_in);
        assert_eq!(a, BOTTOM | RIGHT);
        assert_eq!(m, [0, 16, 16, 0]);
        assert_eq!(
            layer_global_origin_from_margins(a, neg_mon, m, 320, 96),
            (-336, 768)
        );

        // Slide card 120px off the right edge -> negative right margin = -120.
        let card_slide_out = Rect::new(-200, 768, 320, 96);
        let (a_out, m_out) =
            compute_layer_anchors_and_margins(BOTTOM | RIGHT, neg_mon, card_slide_out);
        assert_eq!(a_out, BOTTOM | RIGHT);
        assert_eq!(m_out, [0, -120, 16, 0]);
        assert_eq!(
            layer_global_origin_from_margins(a_out, neg_mon, m_out, 320, 96),
            (-200, 768)
        );

        // Slide TOP | LEFT window off top-left edge -> negative top & left margins.
        let tl_off = Rect::new(-2000, -260, 200, 100);
        let (a_tl, m_tl) = compute_layer_anchors_and_margins(TOP | LEFT, neg_mon, tl_off);
        assert_eq!(a_tl, TOP | LEFT);
        assert_eq!(m_tl, [-60, 0, 0, -80]);
        assert_eq!(
            layer_global_origin_from_margins(a_tl, neg_mon, m_tl, 200, 100),
            (-2000, -260)
        );
    }
}
