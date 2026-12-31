//! Fractional scaling and cross-monitor layer drag geometry, adapted from
//! `scene/src/geometry.rs`.
//!
//! Coordinates are logical DIPs unless a function explicitly converts to
//! physical buffer pixels.

use crate::Rect;

/// Denominator defined by `wp_fractional_scale_v1::preferred_scale`.
pub const FRACTIONAL_SCALE_DENOMINATOR: f64 = 120.0;

/// Deduplication threshold for fractional scale updates.
pub const FRACTIONAL_SCALE_EPSILON: f64 = 1e-4;

/// Default logical overshoot threshold (DIPs) before switching a layer surface
/// to an adjacent monitor during drag.
pub const DEFAULT_LAYER_DRAG_THRESHOLD: i32 = 40;

/// Result of resolving a layer-surface drag step across one or more monitors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerDragTarget {
    /// Keep the surface anchored on its current monitor at `(x, y)` (monitor-local DIPs).
    SameMonitor(i32, i32),
    /// Re-anchor the surface onto `monitors[index]` at monitor-local `(x, y)`.
    SwitchMonitor { index: usize, x: i32, y: i32 },
}

/// Convert a `wp_fractional_scale_v1` scale value (1/120ths) to a floating
/// scale factor. Returns `None` when the protocol reports `0`.
pub fn fractional_scale_from_wp(scale_120: u32) -> Option<f64> {
    if scale_120 == 0 {
        None
    } else {
        Some(f64::from(scale_120) / FRACTIONAL_SCALE_DENOMINATOR)
    }
}

/// Resolve the effective surface scale factor.
///
/// Wayland fractional scales require `wp_viewport` to map physical buffers back
/// to logical surface dimensions. Without a viewport, callers must fall back to
/// the integer `wl_surface::set_buffer_scale` factor.
pub fn effective_scale(integer_scale: i32, fractional_scale: Option<f64>, has_viewport: bool) -> f64 {
    if has_viewport
        && let Some(scale) = fractional_scale
        && scale.is_finite()
        && scale > 0.0
    {
        return scale;
    }
    f64::from(integer_scale.max(1))
}

/// Return `true` when `new_scale` differs meaningfully from `old_scale`.
pub fn scale_changed(old_scale: f64, new_scale: f64) -> bool {
    if !old_scale.is_finite() || !new_scale.is_finite() {
        return true;
    }
    (old_scale - new_scale).abs() > FRACTIONAL_SCALE_EPSILON
}

/// Convert logical `(width, height)` to physical buffer pixels at `scale` using
/// `f64` rounding (Wayland / `scene` convention).
///
/// Non-finite or non-positive scales fall back to `1.0`. Non-zero logical
/// dimensions are clamped to at least `1` physical pixel; zero stays zero.
pub fn physical_size(logical_w: u32, logical_h: u32, scale: f64) -> (u32, u32) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let map = |v: u32| -> u32 {
        if v == 0 {
            0
        } else {
            ((v as f64) * scale).round().max(1.0) as u32
        }
    };
    (map(logical_w), map(logical_h))
}

/// Convert logical `(width, height)` to device frame pixels using `mygo`'s
/// exact `platform.FramePixels` formula (`ceil(f64::from(logical * scale))`
/// where the product is evaluated in `f32`).
///
/// Non-positive or non-finite inputs clamp to `0`.
pub fn frame_pixels_f32_ceil(logical_w: f32, logical_h: f32, scale: f32) -> (u32, u32) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let map = |v: f32| -> u32 {
        if !v.is_finite() || v <= 0.0 {
            0
        } else {
            let prod = v * scale;
            if !prod.is_finite() || prod <= 0.0 {
                0
            } else {
                f64::from(prod).ceil().clamp(1.0, f64::from(u32::MAX)) as u32
            }
        }
    };
    (map(logical_w), map(logical_h))
}

/// Map a logical rectangle inside `(logical_w, logical_h)` to inclusive-exclusive
/// physical pixel bounds `(x0, y0, x1, y1)` inside `(physical_w, physical_h)`.
///
/// Uses floor on the leading edge and ceil on the trailing edge so fractional
/// damage or crop regions never leave stale border pixels uncovered.
pub fn logical_rect_to_physical_bounds(
    physical_w: u32,
    physical_h: u32,
    logical_w: u32,
    logical_h: u32,
    rect: Rect,
) -> Option<(u32, u32, u32, u32)> {
    if physical_w == 0 || physical_h == 0 || logical_w == 0 || logical_h == 0 || rect.is_empty() {
        return None;
    }

    let lx0 = rect.x.max(0) as u64;
    let ly0 = rect.y.max(0) as u64;
    let lx1 = (i64::from(rect.x) + i64::from(rect.width)).clamp(0, i64::from(logical_w)) as u64;
    let ly1 = (i64::from(rect.y) + i64::from(rect.height)).clamp(0, i64::from(logical_h)) as u64;
    if lx1 <= lx0 || ly1 <= ly0 {
        return None;
    }

    let pw = u64::from(physical_w);
    let ph = u64::from(physical_h);
    let lw = u64::from(logical_w);
    let lh = u64::from(logical_h);

    let x0 = ((lx0 * pw) / lw).min(pw - 1);
    let y0 = ((ly0 * ph) / lh).min(ph - 1);
    let x1 = (lx1 * pw).div_ceil(lw).clamp(x0 + 1, pw);
    let y1 = (ly1 * ph).div_ceil(lh).clamp(y0 + 1, ph);

    Some((x0 as u32, y0 as u32, x1 as u32, y1 as u32))
}

/// Resolve a drag step for a `zwlr_layer_shell_v1` surface anchored to
/// `monitors[cur_idx]` using monitor-local coordinates.
///
/// Switching uses genuine center-point hysteresis so small jitter across a
/// monitor seam cannot oscillate outputs:
/// 1. The proposed surface center must lie inside a different monitor `target`
///    and penetrate strictly past `target`'s inward deadband (`min(threshold,
///    target_dim / 2)` along each axis), AND
/// 2. `target` must overlap strictly more of the surface area than the current
///    monitor (or tie when the current monitor has zero overlap, e.g. after
///    crossing a gap between disconnected monitors).
///
/// Callers dragging across gaps between disconnected outputs should keep an
/// unbounded logical drag accumulator separate from any clamped display origin.
pub fn resolve_layer_drag(
    monitors: &[Rect],
    cur_idx: usize,
    cur_pos: (i32, i32),
    delta: (i32, i32),
    win_size: (i32, i32),
    threshold: i32,
) -> LayerDragTarget {
    let next_x = cur_pos.0.saturating_add(delta.0);
    let next_y = cur_pos.1.saturating_add(delta.1);

    let Some(cur) = monitors.get(cur_idx) else {
        return LayerDragTarget::SameMonitor(next_x, next_y);
    };

    let gw = i64::from(win_size.0.max(1));
    let gh = i64::from(win_size.1.max(1));
    let thresh = i64::from(threshold.max(0));

    let gx0 = i64::from(cur.x) + i64::from(next_x);
    let gy0 = i64::from(cur.y) + i64::from(next_y);
    let gx1 = gx0 + gw;
    let gy1 = gy0 + gh;
    // Use doubled center coordinates `(cx2, cy2)` to avoid integer `/ 2` bias.
    let cx2 = gx0 + gx1;
    let cy2 = gy0 + gy1;

    let cur_ox =
        (gx1.min(i64::from(cur.x) + i64::from(cur.width)) - gx0.max(i64::from(cur.x))).max(0);
    let cur_oy =
        (gy1.min(i64::from(cur.y) + i64::from(cur.height)) - gy0.max(i64::from(cur.y))).max(0);
    let cur_area = cur_ox.saturating_mul(cur_oy);

    let mut best: Option<(usize, i64)> = None;
    for (idx, m) in monitors.iter().enumerate() {
        if idx == cur_idx || m.is_empty() {
            continue;
        }
        let mx0 = i64::from(m.x);
        let my0 = i64::from(m.y);
        let mw = i64::from(m.width);
        let mh = i64::from(m.height);
        let mx1 = mx0 + mw;
        let my1 = my0 + mh;

        // Require center to penetrate inside `m` beyond the seam deadband.
        let dead_x = thresh.min((mw - 1).max(0) / 2);
        let dead_y = thresh.min((mh - 1).max(0) / 2);
        let in_x = cx2 > 2 * (mx0 + dead_x) && cx2 < 2 * (mx1 - dead_x);
        let in_y = cy2 > 2 * (my0 + dead_y) && cy2 < 2 * (my1 - dead_y);
        if !in_x || !in_y {
            continue;
        }

        let ox = gx1.min(mx1) - gx0.max(mx0);
        let oy = gy1.min(my1) - gy0.max(my0);
        if ox > 0 && oy > 0 {
            let area = ox.saturating_mul(oy);
            if area > cur_area && best.is_none_or(|(_, best_area)| area > best_area) {
                best = Some((idx, area));
            }
        }
    }

    if let Some((target_idx, _)) = best {
        let target = monitors[target_idx];
        let local_x = (gx0 - i64::from(target.x))
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        let local_y = (gy0 - i64::from(target.y))
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        LayerDragTarget::SwitchMonitor {
            index: target_idx,
            x: local_x,
            y: local_y,
        }
    } else {
        LayerDragTarget::SameMonitor(next_x, next_y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_layer_drag_hysteresis_prevents_seam_oscillation() {
        // Horizontal dual monitor with left monitor at negative X origin.
        let horiz = [
            Rect::new(-1920, 0, 1920, 1080),
            Rect::new(0, 0, 2560, 1440),
        ];

        // Crossing midpoint by only 20px (<= 40px deadband) stays on monitor 1.
        assert_eq!(
            resolve_layer_drag(&horiz, 1, (10, 100), (-130, 0), (200, 150), 40),
            LayerDragTarget::SameMonitor(-120, 100)
        );
        // Crossing midpoint by 41px (> 40px deadband) switches to monitor 0 at local x = 1779.
        assert_eq!(
            resolve_layer_drag(&horiz, 1, (10, 100), (-151, 0), (200, 150), 40),
            LayerDragTarget::SwitchMonitor {
                index: 0,
                x: 1779,
                y: 100,
            }
        );
        // Back-and-forth 2px or even 60px jitter across the seam MUST NOT oscillate back.
        assert_eq!(
            resolve_layer_drag(&horiz, 0, (1779, 100), (2, 0), (200, 150), 40),
            LayerDragTarget::SameMonitor(1781, 100)
        );
        assert_eq!(
            resolve_layer_drag(&horiz, 0, (1779, 100), (60, 0), (200, 150), 40),
            LayerDragTarget::SameMonitor(1839, 100)
        );
        // Exact equal-area seam jitter (1819 +2 -> 1821) stays on monitor 0 (deadband = 40).
        assert_eq!(
            resolve_layer_drag(
                &[Rect::new(0, 0, 1920, 1080), Rect::new(1920, 0, 1920, 1080)],
                0,
                (1819, 100),
                (2, 0),
                (200, 150),
                40
            ),
            LayerDragTarget::SameMonitor(1821, 100)
        );
        // Dragging right past monitor 1's 40px deadband switches to monitor 1.
        assert_eq!(
            resolve_layer_drag(&horiz, 0, (1779, 200), (82, 0), (200, 150), 40),
            LayerDragTarget::SwitchMonitor {
                index: 1,
                x: -59,
                y: 200,
            }
        );

        // Vertical dual monitor with top monitor at negative Y origin and mixed widths.
        let vert = [
            Rect::new(0, -1080, 1920, 1080),
            Rect::new(0, 0, 2560, 1440),
        ];
        // Center at y = -41 (> 40px into top monitor): top = -116 -> local y on top = 964.
        assert_eq!(
            resolve_layer_drag(&vert, 1, (500, 10), (0, -126), (200, 150), 40),
            LayerDragTarget::SwitchMonitor {
                index: 0,
                x: 500,
                y: 964,
            }
        );
        assert_eq!(
            resolve_layer_drag(&vert, 0, (500, 964), (0, 82), (200, 150), 40),
            LayerDragTarget::SwitchMonitor {
                index: 1,
                x: 500,
                y: -34,
            }
        );

        // Disconnected monitors with a gap: dragging into the gap stays on SameMonitor
        // until the window center enters the target monitor past its deadband.
        let gapped = [
            Rect::new(0, 0, 1920, 1080),
            Rect::new(2220, 0, 1920, 1080),
        ];
        assert_eq!(
            resolve_layer_drag(&gapped, 0, (1900, 20), (50, 0), (200, 150), 40),
            LayerDragTarget::SameMonitor(1950, 20)
        );
        assert_eq!(
            resolve_layer_drag(&gapped, 0, (1950, 20), (211, 0), (200, 150), 40),
            LayerDragTarget::SwitchMonitor {
                index: 1,
                x: -59,
                y: 20,
            }
        );
    }

    #[test]
    fn resolve_layer_drag_stays_when_no_neighbor_or_invalid_index() {
        let single = [Rect::new(0, 0, 1920, 1080)];
        assert_eq!(
            resolve_layer_drag(&single, 0, (0, 0), (-100, 0), (200, 150), 40),
            LayerDragTarget::SameMonitor(-100, 0)
        );
        assert_eq!(
            resolve_layer_drag(&single, 3, (10, 20), (5, -5), (200, 150), 40),
            LayerDragTarget::SameMonitor(15, 15)
        );
    }

    #[test]
    fn physical_size_scales_and_handles_edge_cases() {
        assert_eq!(physical_size(1920, 1080, 1.25), (2400, 1350));
        assert_eq!(physical_size(100, 50, 1.5), (150, 75));
        assert_eq!(physical_size(0, 10, 2.0), (0, 20));
        assert_eq!(physical_size(1, 1, 0.1), (1, 1));
        assert_eq!(physical_size(100, 200, 0.0), (100, 200));
        assert_eq!(physical_size(100, 200, -1.5), (100, 200));
        assert_eq!(physical_size(100, 200, f64::NAN), (100, 200));
        assert_eq!(physical_size(100, 200, f64::INFINITY), (100, 200));

        // mygo FramePixels parity: f32 product + ceil (`1.2f32` > 1.2 in IEEE-754,
        // so both `25 * 1.2f32` and `100 * 1.2f32` round up to 31 and 121).
        assert_eq!(frame_pixels_f32_ceil(101.0, 201.0, 1.25), (127, 252));
        assert_eq!(frame_pixels_f32_ceil(25.0, 100.0, 1.2), (31, 121));
        assert_eq!(frame_pixels_f32_ceil(100.0, 50.0, 1.5), (150, 75));
        assert_eq!(frame_pixels_f32_ceil(0.0, -5.0, 1.5), (0, 0));
    }

    #[test]
    fn fractional_scale_and_effective_scale_invariants() {
        assert_eq!(fractional_scale_from_wp(0), None);
        assert_eq!(fractional_scale_from_wp(150), Some(1.25));
        assert_eq!(effective_scale(2, Some(1.25), true), 1.25);
        assert_eq!(effective_scale(2, Some(1.25), false), 2.0);
        assert_eq!(effective_scale(0, None, true), 1.0);
        assert!(!scale_changed(1.25, 1.25005));
        assert!(scale_changed(1.25, 1.251));
    }

    #[test]
    fn logical_rect_to_physical_bounds_covers_fractional_edges() {
        // 1.25x scale: 100x80 logical -> 125x100 physical.
        // Logical [1, 1, 3, 3) => [1.25..5.0) => floor(1.25)=1, ceil(5.0)=5.
        assert_eq!(
            logical_rect_to_physical_bounds(125, 100, 100, 80, Rect::new(1, 1, 3, 3)),
            Some((1, 1, 5, 5))
        );
        // Out-of-bounds crop clamps cleanly.
        assert_eq!(
            logical_rect_to_physical_bounds(125, 100, 100, 80, Rect::new(-10, 70, 50, 50)),
            Some((0, 87, 50, 100))
        );
        assert_eq!(
            logical_rect_to_physical_bounds(125, 100, 100, 80, Rect::new(200, 0, 10, 10)),
            None
        );
    }
}
