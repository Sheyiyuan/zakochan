//! Multi-monitor `wl_output` enumeration and display geometry helpers.

use smithay_client_toolkit::output::{OutputInfo, OutputState};
use wayland_client::protocol::wl_output;
use zako_core::{DisplayInfo, Rect};

/// Snapshot pairing a bound `wl_output` with its resolved [`DisplayInfo`].
#[derive(Debug, Clone)]
pub struct OutputEntry {
    pub output: wl_output::WlOutput,
    pub display: DisplayInfo,
}

fn transform_to_rotation_degrees(transform: wl_output::Transform) -> i32 {
    match transform {
        wl_output::Transform::_90 | wl_output::Transform::Flipped90 => 90,
        wl_output::Transform::_180 | wl_output::Transform::Flipped180 => 180,
        wl_output::Transform::_270 | wl_output::Transform::Flipped270 => 270,
        _ => 0,
    }
}

fn is_internal_connector(name: Option<&str>) -> bool {
    let Some(name) = name else {
        return false;
    };
    let upper = name.to_ascii_uppercase();
    upper.starts_with("EDP") || upper.starts_with("LVDS") || upper.starts_with("DSI")
}

fn display_info_from_output(info: &OutputInfo) -> DisplayInfo {
    let (x, y) = info.logical_position.unwrap_or(info.location);
    let rotation = transform_to_rotation_degrees(info.transform);
    let rotated = rotation == 90 || rotation == 270;

    let current_mode = info.modes.iter().find(|m| m.current);
    let mode_size = current_mode.map(|m| {
        if rotated {
            (m.dimensions.1, m.dimensions.0)
        } else {
            m.dimensions
        }
    });
    let refresh_hz = current_mode
        .filter(|m| m.refresh_rate > 0)
        .map_or(60.0, |m| f64::from(m.refresh_rate) / 1000.0);

    let (w, h) = info
        .logical_size
        .filter(|&(lw, lh)| lw > 0 && lh > 0)
        .unwrap_or_else(|| {
            mode_size
                .map(|(mw, mh)| {
                    let s = info.scale_factor.max(1);
                    ((mw / s).max(1), (mh / s).max(1))
                })
                .unwrap_or((1920, 1080))
        });

    let scale_factor = mode_size
        .and_then(|(mw, _)| {
            if w > 0 && mw > 0 {
                let ratio = f64::from(mw) / f64::from(w);
                if ratio.is_finite() && ratio > 0.1 {
                    Some(ratio)
                } else {
                    None
                }
            } else {
                None
            }
        })
        .unwrap_or_else(|| f64::from(info.scale_factor.max(1)));

    let label = info
        .name
        .clone()
        .or_else(|| {
            if !info.model.is_empty() {
                Some(info.model.clone())
            } else {
                None
            }
        })
        .unwrap_or_else(|| format!("wl_output-{}", info.id));

    let bounds = Rect::new(x, y, w, h);
    let internal = is_internal_connector(info.name.as_deref());

    DisplayInfo {
        id: i64::from(info.id),
        label,
        bounds,
        work_area: bounds,
        scale_factor,
        refresh_hz,
        rotation,
        internal,
        primary: false,
    }
}

/// Collect all currently advertised Wayland outputs with primary display placed
/// first (`primary == true`).
pub fn collect_output_entries(output_state: &OutputState) -> Vec<OutputEntry> {
    let mut entries: Vec<OutputEntry> = output_state
        .outputs()
        .filter_map(|output| {
            let info = output_state.info(&output)?;
            Some(OutputEntry {
                output,
                display: display_info_from_output(&info),
            })
        })
        .collect();

    if entries.is_empty() {
        return entries;
    }

    // Prefer the monitor whose logical bounds contain (0, 0) as primary;
    // otherwise fall back to the first advertised output.
    let primary_idx = entries
        .iter()
        .position(|e| e.display.bounds.contains(0, 0))
        .unwrap_or(0);
    if primary_idx != 0 {
        let primary = entries.remove(primary_idx);
        entries.insert(0, primary);
    }
    entries[0].display.primary = true;
    entries
}

/// Collect only [`DisplayInfo`] snapshots (primary display first).
pub fn collect_displays(output_state: &OutputState) -> Vec<DisplayInfo> {
    collect_output_entries(output_state)
        .into_iter()
        .map(|e| e.display)
        .collect()
}

/// Find the best matching output for an optional `display_id` or global point.
pub fn resolve_target_output(
    entries: &[OutputEntry],
    display_id: Option<i64>,
    global_point: Option<(i32, i32)>,
) -> Option<&OutputEntry> {
    if let Some(id) = display_id
        && let Some(found) = entries.iter().find(|e| e.display.id == id)
    {
        return Some(found);
    }
    if let Some((px, py)) = global_point {
        if let Some(found) = entries.iter().find(|e| e.display.bounds.contains(px, py)) {
            return Some(found);
        }
        // Fallback: closest monitor center.
        let p2x = i64::from(px) * 2;
        let p2y = i64::from(py) * 2;
        if let Some(closest) = entries.iter().min_by_key(|e| {
            let b = e.display.bounds;
            let cx2 = i64::from(b.x) * 2 + i64::from(b.width);
            let cy2 = i64::from(b.y) * 2 + i64::from(b.height);
            let dx = p2x - cx2;
            let dy = p2y - cy2;
            dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy))
        }) {
            return Some(closest);
        }
    }
    entries.first()
}
