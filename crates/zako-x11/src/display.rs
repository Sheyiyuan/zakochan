//! RandR multi-monitor enumeration, `_NET_WORKAREA` parsing, and DPI/scale resolution.

use x11rb::connection::Connection;
use x11rb::protocol::randr::{self, ConnectionExt as _, Rotation};
use x11rb::protocol::xproto::{ConnectionExt as _, Window};
use x11rb::resource_manager::Database;
use zako_core::{DisplayInfo, Rect};

use crate::atoms::Atoms;

/// Minimum and maximum clamped logical scale factor.
const MIN_SCALE: f64 = 0.5;
const MAX_SCALE: f64 = 4.0;

/// Parse the logical scale factor from `Xft.dpi` and optional `QT_SCALE_FACTOR` / `GDK_SCALE`
/// environment variables. Invalid or out-of-range values gracefully fall back to `1.0`.
pub fn parse_scale_factor(
    xft_dpi: Option<&str>,
    qt_scale: Option<&str>,
    gdk_scale: Option<&str>,
) -> f64 {
    if let Some(raw) = qt_scale
        && let Ok(v) = raw.trim().parse::<f64>()
        && v.is_finite()
        && v > 0.0
    {
        return v.clamp(MIN_SCALE, MAX_SCALE);
    }
    if let Some(raw) = gdk_scale
        && let Ok(v) = raw.trim().parse::<f64>()
        && v.is_finite()
        && v > 0.0
    {
        return v.clamp(MIN_SCALE, MAX_SCALE);
    }
    if let Some(raw) = xft_dpi
        && let Ok(dpi) = raw.trim().parse::<f64>()
        && dpi.is_finite()
        && dpi > 0.0
    {
        let scale = dpi / 96.0;
        if scale.is_finite() && scale > 0.0 {
            return scale.clamp(MIN_SCALE, MAX_SCALE);
        }
    }
    1.0
}

/// Resolve the X11 logical scale factor using `RESOURCE_MANAGER` (`Xft.dpi`) and
/// standard desktop scale environment variables (`QT_SCALE_FACTOR`, `GDK_SCALE`).
pub fn resolve_scale_factor(db: Option<&Database>) -> f64 {
    let xft_dpi = db.and_then(|d| d.get_string("Xft.dpi", "").map(str::to_owned));
    let qt_scale = std::env::var("QT_SCALE_FACTOR").ok();
    let gdk_scale = std::env::var("GDK_SCALE").ok();
    parse_scale_factor(
        xft_dpi.as_deref(),
        qt_scale.as_deref(),
        gdk_scale.as_deref(),
    )
}

/// Convert physical X11 pixels to logical DIPs.
#[inline]
pub fn px_to_logical(px: i32, scale: f64) -> i32 {
    if !scale.is_finite() || scale <= 0.0 {
        return px;
    }
    (f64::from(px) / scale).round() as i32
}

/// Convert logical DIPs to physical X11 pixels.
#[inline]
pub fn logical_to_px(dip: i32, scale: f64) -> i32 {
    if !scale.is_finite() || scale <= 0.0 {
        return dip;
    }
    (f64::from(dip) * scale).round() as i32
}

/// Compute mode refresh rate in Hz from RandR `ModeInfo` fields.
pub fn compute_mode_refresh_hz(dot_clock: u32, htotal: u16, vtotal: u16) -> f64 {
    let denom = u64::from(htotal) * u64::from(vtotal);
    if dot_clock == 0 || denom == 0 {
        return 60.0;
    }
    let hz = f64::from(dot_clock) / (denom as f64);
    if hz.is_finite() && (1.0..=1000.0).contains(&hz) {
        hz
    } else {
        60.0
    }
}

/// Map RandR rotation flags to clockwise degrees (`0`, `90`, `180`, `270`).
pub fn randr_rotation_degrees(rot: Rotation) -> i32 {
    if rot.contains(Rotation::ROTATE90) {
        90
    } else if rot.contains(Rotation::ROTATE180) {
        180
    } else if rot.contains(Rotation::ROTATE270) {
        270
    } else {
        0
    }
}

/// Heuristic for detecting built-in laptop panels from RandR output names.
pub fn is_internal_output_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.starts_with("EDP")
        || upper.starts_with("LVDS")
        || upper.starts_with("DSI")
        || upper.starts_with("PANEL")
}

/// Intersect a monitor's logical bounds with the desktop's global logical `_NET_WORKAREA`.
pub fn intersect_work_area(bounds: Rect, net_workarea: Option<Rect>) -> Rect {
    let Some(wa) = net_workarea else {
        return bounds;
    };
    let x0 = bounds.x.max(wa.x);
    let y0 = bounds.y.max(wa.y);
    let x1 = bounds.right().min(wa.right());
    let y1 = bounds.bottom().min(wa.bottom());
    if x1 > x0 && y1 > y0 {
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    } else {
        bounds
    }
}

/// Query EWMH `_NET_WORKAREA` for the active desktop and return it in logical DIPs.
pub fn query_net_workarea<C: Connection>(
    conn: &C,
    root: Window,
    atoms: &Atoms,
    scale: f64,
) -> Option<Rect> {
    let desktop_idx = conn
        .get_property(false, root, atoms._NET_CURRENT_DESKTOP, atoms.CARDINAL, 0, 1)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| r.value32()?.next())
        .unwrap_or(0) as usize;

    let reply = conn
        .get_property(false, root, atoms._NET_WORKAREA, atoms.CARDINAL, 0, 64)
        .ok()?
        .reply()
        .ok()?;
    let vals: Vec<u32> = reply.value32()?.collect();
    if vals.len() < 4 {
        return None;
    }
    let base = if (desktop_idx + 1) * 4 <= vals.len() {
        desktop_idx * 4
    } else {
        0
    };
    let x = px_to_logical(vals[base] as i32, scale);
    let y = px_to_logical(vals[base + 1] as i32, scale);
    let w = px_to_logical(vals[base + 2] as i32, scale);
    let h = px_to_logical(vals[base + 3] as i32, scale);
    (w > 0 && h > 0).then_some(Rect::new(x, y, w, h))
}

/// Enumerate active monitors via RandR 1.3+ (falling back to root screen dimensions)
/// with the primary monitor ordered first.
pub fn enumerate_displays<C: Connection>(
    conn: &C,
    screen_num: usize,
    atoms: &Atoms,
    scale: f64,
) -> Vec<DisplayInfo> {
    let screen = &conn.setup().roots[screen_num];
    let root = screen.root;
    let net_workarea = query_net_workarea(conn, root, atoms, scale);

    let mut displays = enumerate_randr_displays(conn, root, net_workarea, scale);
    if displays.is_empty() {
        let w = px_to_logical(i32::from(screen.width_in_pixels), scale).max(1);
        let h = px_to_logical(i32::from(screen.height_in_pixels), scale).max(1);
        let bounds = Rect::new(0, 0, w, h);
        displays.push(DisplayInfo {
            id: 1,
            label: "X11-Default".into(),
            bounds,
            work_area: intersect_work_area(bounds, net_workarea),
            scale_factor: scale,
            refresh_hz: 60.0,
            rotation: 0,
            internal: false,
            primary: true,
        });
    } else {
        if !displays.iter().any(|d| d.primary) {
            displays[0].primary = true;
        }
        displays.sort_by(|a, b| b.primary.cmp(&a.primary).then_with(|| a.id.cmp(&b.id)));
    }
    displays
}

fn enumerate_randr_displays<C: Connection>(
    conn: &C,
    root: Window,
    net_workarea: Option<Rect>,
    scale: f64,
) -> Vec<DisplayInfo> {
    let has_randr = conn
        .extension_information(randr::X11_EXTENSION_NAME)
        .ok()
        .flatten()
        .is_some();
    if !has_randr {
        return Vec::new();
    }

    let resources = match conn
        .randr_get_screen_resources_current(root)
        .ok()
        .and_then(|c| c.reply().ok())
    {
        Some(res) => (res.config_timestamp, res.outputs, res.modes),
        None => match conn
            .randr_get_screen_resources(root)
            .ok()
            .and_then(|c| c.reply().ok())
        {
            Some(res) => (res.config_timestamp, res.outputs, res.modes),
            None => return Vec::new(),
        },
    };
    let (config_ts, outputs, modes) = resources;

    let primary_output = conn
        .randr_get_output_primary(root)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.output)
        .unwrap_or(0);

    let mut out = Vec::new();
    for output in outputs {
        let Some(info) = conn
            .randr_get_output_info(output, config_ts)
            .ok()
            .and_then(|c| c.reply().ok())
        else {
            continue;
        };
        if info.crtc == 0 || info.connection == randr::Connection::DISCONNECTED {
            continue;
        }
        let Some(crtc) = conn
            .randr_get_crtc_info(info.crtc, config_ts)
            .ok()
            .and_then(|c| c.reply().ok())
        else {
            continue;
        };
        if crtc.width == 0 || crtc.height == 0 {
            continue;
        }

        let label = String::from_utf8_lossy(&info.name).into_owned();
        let refresh_hz = modes
            .iter()
            .find(|m| m.id == crtc.mode)
            .map(|m| compute_mode_refresh_hz(m.dot_clock, m.htotal, m.vtotal))
            .unwrap_or(60.0);
        let bounds = Rect::new(
            px_to_logical(i32::from(crtc.x), scale),
            px_to_logical(i32::from(crtc.y), scale),
            px_to_logical(i32::from(crtc.width), scale).max(1),
            px_to_logical(i32::from(crtc.height), scale).max(1),
        );
        let work_area = intersect_work_area(bounds, net_workarea);
        let internal = is_internal_output_name(&label);

        out.push(DisplayInfo {
            id: i64::from(output),
            label,
            bounds,
            work_area,
            scale_factor: scale,
            refresh_hz,
            rotation: randr_rotation_degrees(crtc.rotation),
            internal,
            primary: output == primary_output,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_factor_parses_xft_dpi_and_env_overrides() {
        assert!((parse_scale_factor(None, None, None) - 1.0).abs() < 1e-6);
        assert!((parse_scale_factor(Some("144"), None, None) - 1.5).abs() < 1e-6);
        assert!((parse_scale_factor(Some("192"), None, None) - 2.0).abs() < 1e-6);
        assert!((parse_scale_factor(Some("96"), Some("1.25"), None) - 1.25).abs() < 1e-6);
        assert!((parse_scale_factor(Some("96"), None, Some("2")) - 2.0).abs() < 1e-6);
        assert!((parse_scale_factor(Some("invalid"), Some("NaN"), Some("-1")) - 1.0).abs() < 1e-6);
        assert!((parse_scale_factor(Some("9600"), None, None) - 4.0).abs() < 1e-6);
    }

    #[test]
    fn refresh_rate_and_workarea_intersection_behave_cleanly() {
        // 1920x1080 @ 60Hz typical CVT timing
        let hz = compute_mode_refresh_hz(148_500_000, 2200, 1125);
        assert!((hz - 60.0).abs() < 0.05);
        assert_eq!(compute_mode_refresh_hz(0, 0, 0), 60.0);

        let mon = Rect::new(0, 0, 1920, 1080);
        let wa = Rect::new(0, 32, 1920, 1008);
        assert_eq!(intersect_work_area(mon, Some(wa)), wa);

        let mon2 = Rect::new(1920, 0, 1920, 1080);
        assert_eq!(intersect_work_area(mon2, Some(wa)), mon2);

        assert!(is_internal_output_name("eDP-1"));
        assert!(is_internal_output_name("LVDS1"));
        assert!(!is_internal_output_name("DP-2"));
        assert!(!is_internal_output_name("HDMI-A-1"));
    }
}
