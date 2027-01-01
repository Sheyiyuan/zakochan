//! `xdg_popup` (`ZakoFlyoutConfig`) positioning, post-order descendant
//! teardown, parent binding (for `xdg_toplevel`, `xdg_popup`, and
//! `zwlr_layer_shell_v1` parents), and `PopupHandler`.

use std::collections::HashSet;

use smithay_client_toolkit::{
    compositor::CompositorState,
    shell::{
        wlr_layer::SurfaceKind,
        xdg::{
            XdgPositioner, XdgShell, XdgSurface as SctkXdgSurface,
            popup::{Popup, PopupConfigure, PopupHandler},
            window::WindowDecorations,
        },
    },
    shm::Shm,
};
use wayland_client::{Connection, QueueHandle, protocol::wl_seat};
use wayland_protocols::wp::{
    fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    viewporter::client::wp_viewporter::WpViewporter,
};
use wayland_protocols::xdg::shell::client::xdg_positioner::{
    Anchor as XdgAnchor, ConstraintAdjustment, Gravity as XdgGravity, XdgPositioner as RawPos,
};
use wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface;
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::ZwlrLayerSurfaceV1;
use zako_core::{CursorShape, InputRegion, KeyboardInteractivity, Layer, Rect};

use crate::{
    FlyoutAlign, FlyoutCreateParams, FlyoutSide, PendingEvent, SurfaceEventData, WaylandError,
    WindowCreateParams, WindowEvent, anchor_flags,
    output::{OutputEntry, resolve_target_output},
    state::WaylandState,
    surface::ShmSurfaceState,
    window::{LayerWindowState, ManagedWindow, WindowRole, XdgWindowState},
};

/// Pure, unit-testable `xdg_positioner` specification derived from
/// [`FlyoutSide`], [`FlyoutAlign`], `anchor`, `gap`, and popup dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PositionerSpec {
    pub size: (i32, i32),
    pub anchor_rect: (i32, i32, i32, i32),
    pub anchor: XdgAnchor,
    pub gravity: XdgGravity,
    pub offset: (i32, i32),
    pub constraint_adjustment: ConstraintAdjustment,
}

/// Compute `xdg_positioner` parameters from a [`FlyoutCreateParams`] layout.
pub fn compute_positioner_spec(
    popup_size: (i32, i32),
    anchor: Rect,
    side: FlyoutSide,
    align: FlyoutAlign,
    gap: i32,
) -> PositionerSpec {
    let size = (popup_size.0.max(1), popup_size.1.max(1));
    let anchor_rect = (anchor.x, anchor.y, anchor.width.max(1), anchor.height.max(1));
    let neg_gap = gap.saturating_neg();

    let (xdg_anchor, gravity, offset) = match (side, align) {
        (FlyoutSide::Bottom, FlyoutAlign::Start) => {
            (XdgAnchor::BottomLeft, XdgGravity::BottomRight, (0, gap))
        }
        (FlyoutSide::Bottom, FlyoutAlign::Center) => {
            (XdgAnchor::Bottom, XdgGravity::Bottom, (0, gap))
        }
        (FlyoutSide::Bottom, FlyoutAlign::End) => {
            (XdgAnchor::BottomRight, XdgGravity::BottomLeft, (0, gap))
        }
        (FlyoutSide::Top, FlyoutAlign::Start) => {
            (XdgAnchor::TopLeft, XdgGravity::TopRight, (0, neg_gap))
        }
        (FlyoutSide::Top, FlyoutAlign::Center) => (XdgAnchor::Top, XdgGravity::Top, (0, neg_gap)),
        (FlyoutSide::Top, FlyoutAlign::End) => {
            (XdgAnchor::TopRight, XdgGravity::TopLeft, (0, neg_gap))
        }
        (FlyoutSide::Right, FlyoutAlign::Start) => {
            (XdgAnchor::TopRight, XdgGravity::BottomRight, (gap, 0))
        }
        (FlyoutSide::Right, FlyoutAlign::Center) => {
            (XdgAnchor::Right, XdgGravity::Right, (gap, 0))
        }
        (FlyoutSide::Right, FlyoutAlign::End) => {
            (XdgAnchor::BottomRight, XdgGravity::TopRight, (gap, 0))
        }
        (FlyoutSide::Left, FlyoutAlign::Start) => {
            (XdgAnchor::TopLeft, XdgGravity::BottomLeft, (neg_gap, 0))
        }
        (FlyoutSide::Left, FlyoutAlign::Center) => {
            (XdgAnchor::Left, XdgGravity::Left, (neg_gap, 0))
        }
        (FlyoutSide::Left, FlyoutAlign::End) => {
            (XdgAnchor::BottomLeft, XdgGravity::TopLeft, (neg_gap, 0))
        }
    };

    let constraint_adjustment = ConstraintAdjustment::FlipX
        | ConstraintAdjustment::FlipY
        | ConstraintAdjustment::SlideX
        | ConstraintAdjustment::SlideY
        | ConstraintAdjustment::ResizeX
        | ConstraintAdjustment::ResizeY;

    PositionerSpec {
        size,
        anchor_rect,
        anchor: xdg_anchor,
        gravity,
        offset,
        constraint_adjustment,
    }
}

impl PositionerSpec {
    pub fn apply(&self, pos: &RawPos) {
        pos.set_size(self.size.0, self.size.1);
        pos.set_anchor_rect(
            self.anchor_rect.0,
            self.anchor_rect.1,
            self.anchor_rect.2,
            self.anchor_rect.3,
        );
        pos.set_anchor(self.anchor);
        pos.set_gravity(self.gravity);
        pos.set_offset(self.offset.0, self.offset.1);
        pos.set_constraint_adjustment(self.constraint_adjustment);
    }
}

/// Center a popup of `popup_size` inside `work_area` (used when a parentless
/// tray flyout provides an empty anchor rect).
pub fn compute_centered_in_work_area(popup_size: (i32, i32), work_area: Rect) -> (i32, i32) {
    let pw = popup_size.0.max(1);
    let ph = popup_size.1.max(1);
    if work_area.is_empty() {
        return (0, 0);
    }
    let dx = work_area.width.saturating_sub(pw) / 2;
    let dy = work_area.height.saturating_sub(ph) / 2;
    let max_x = work_area.right().saturating_sub(pw).max(work_area.x);
    let max_y = work_area.bottom().saturating_sub(ph).max(work_area.y);
    (
        work_area.x.saturating_add(dx).clamp(work_area.x, max_x),
        work_area.y.saturating_add(dy).clamp(work_area.y, max_y),
    )
}

/// Compute global bounds for a parentless (e.g. tray-anchored) flyout degraded
/// to an overlay layer or frameless toplevel window, clamped within `work_area`.
pub fn compute_fallback_flyout_origin(
    popup_size: (i32, i32),
    anchor: Rect,
    side: FlyoutSide,
    align: FlyoutAlign,
    gap: i32,
    work_area: Rect,
) -> (i32, i32) {
    let pw = popup_size.0.max(1);
    let ph = popup_size.1.max(1);
    let aw = anchor.width.max(0);
    let ah = anchor.height.max(0);

    let (mut x, mut y) = match side {
        FlyoutSide::Bottom => {
            let x = match align {
                FlyoutAlign::Start => anchor.x,
                FlyoutAlign::Center => anchor.x.saturating_add((aw.saturating_sub(pw)) / 2),
                FlyoutAlign::End => anchor.x.saturating_add(aw).saturating_sub(pw),
            };
            (x, anchor.y.saturating_add(ah).saturating_add(gap))
        }
        FlyoutSide::Top => {
            let x = match align {
                FlyoutAlign::Start => anchor.x,
                FlyoutAlign::Center => anchor.x.saturating_add((aw.saturating_sub(pw)) / 2),
                FlyoutAlign::End => anchor.x.saturating_add(aw).saturating_sub(pw),
            };
            (x, anchor.y.saturating_sub(ph).saturating_sub(gap))
        }
        FlyoutSide::Right => {
            let y = match align {
                FlyoutAlign::Start => anchor.y,
                FlyoutAlign::Center => anchor.y.saturating_add((ah.saturating_sub(ph)) / 2),
                FlyoutAlign::End => anchor.y.saturating_add(ah).saturating_sub(ph),
            };
            (anchor.x.saturating_add(aw).saturating_add(gap), y)
        }
        FlyoutSide::Left => {
            let y = match align {
                FlyoutAlign::Start => anchor.y,
                FlyoutAlign::Center => anchor.y.saturating_add((ah.saturating_sub(ph)) / 2),
                FlyoutAlign::End => anchor.y.saturating_add(ah).saturating_sub(ph),
            };
            (anchor.x.saturating_sub(pw).saturating_sub(gap), y)
        }
    };

    if !work_area.is_empty() {
        let max_x = work_area.right().saturating_sub(pw).max(work_area.x);
        let max_y = work_area.bottom().saturating_sub(ph).max(work_area.y);
        x = x.clamp(work_area.x, max_x);
        y = y.clamp(work_area.y, max_y);
    }
    (x, y)
}

/// Pure, cycle-safe post-order collector over `(popup_id, parent_id)` edges.
/// Deepest descendant popups appear first; among siblings, newer (higher ID)
/// popups appear first so topmost grabs are torn down before parents.
pub fn collect_descendant_popups_postorder_from_edges(
    root_id: u64,
    popup_edges: &[(u64, u64)],
) -> Vec<u64> {
    fn visit(
        node: u64,
        edges: &[(u64, u64)],
        visited: &mut HashSet<u64>,
        out: &mut Vec<u64>,
    ) {
        let mut children: Vec<u64> = edges
            .iter()
            .filter_map(|&(child, parent)| (parent == node).then_some(child))
            .collect();
        children.sort_unstable_by(|a, b| b.cmp(a));
        for child in children {
            if visited.insert(child) {
                visit(child, edges, visited, out);
                out.push(child);
            }
        }
    }

    let mut visited = HashSet::new();
    visited.insert(root_id);
    let mut out = Vec::new();
    visit(root_id, popup_edges, &mut visited, &mut out);
    out
}

/// Parent surface handle resolved before mapping an `xdg_popup`.
pub enum PopupParent {
    Xdg(XdgSurface),
    Layer(ZwlrLayerSurfaceV1),
}

/// Role-specific state for an `xdg_popup` flyout window.
pub struct PopupWindowState {
    pub popup: Option<Popup>,
    pub flyout: FlyoutCreateParams,
    pub reposition_token: u32,
}

impl ManagedWindow {
    /// Map this window as an `xdg_popup` attached to `parent`.
    #[allow(clippy::too_many_arguments)]
    pub fn map_popup_surface(
        &mut self,
        compositor: &CompositorState,
        xdg_shell: &XdgShell,
        shm: &Shm,
        viewporter: Option<&WpViewporter>,
        fractional_scale_mgr: Option<&WpFractionalScaleManagerV1>,
        parent: &PopupParent,
        grab: Option<(&wl_seat::WlSeat, u32)>,
        qh: &QueueHandle<WaylandState>,
    ) -> Result<(), WaylandError> {
        let crate::window::WindowRole::Popup(p) = &mut self.role else {
            return Err(WaylandError::Unsupported("not a popup window".into()));
        };
        self.surface.detach_protocols();
        p.popup = None;

        let positioner = XdgPositioner::new(xdg_shell)
            .map_err(|err| WaylandError::Backend(format!("xdg_positioner create failed: {err}")))?;
        let spec = compute_positioner_spec(
            (self.bounds.width.max(1), self.bounds.height.max(1)),
            p.flyout.anchor,
            p.flyout.side,
            p.flyout.align,
            p.flyout.gap,
        );
        spec.apply(&positioner);

        let wl_surface = compositor.create_surface(qh);
        if let Err(err) = self.surface.attach_protocols(
            self.id,
            &wl_surface,
            shm,
            viewporter,
            fractional_scale_mgr,
            qh,
        ) {
            wl_surface.destroy();
            return Err(err);
        }

        let xdg_parent = match parent {
            PopupParent::Xdg(s) => Some(s),
            PopupParent::Layer(_) => None,
        };
        let popup = match Popup::from_surface(xdg_parent, &positioner, qh, wl_surface, xdg_shell) {
            Ok(pop) => pop,
            Err(err) => {
                self.surface.detach_protocols();
                return Err(WaylandError::Backend(format!(
                    "xdg_popup create failed: {err}"
                )));
            }
        };

        if self.ever_mapped {
            self.needs_renew_on_map = true;
        } else {
            self.ever_mapped = true;
        }

        if let PopupParent::Layer(wlr_layer) = parent {
            wlr_layer.get_popup(popup.xdg_popup());
        }
        if p.flyout.popover
            && let Some((seat, serial)) = grab
        {
            popup.xdg_popup().grab(seat, serial);
        }

        p.popup = Some(popup);
        self.apply_input_region(compositor);
        if let crate::window::WindowRole::Popup(p) = &self.role
            && let Some(pop) = &p.popup
        {
            pop.wl_surface().commit();
        }
        Ok(())
    }
}

impl WaylandState {
    /// Collect all descendant `WindowRole::Popup` IDs under `root_id` in
    /// post-order (deepest/topmost child popups first).
    pub fn collect_descendant_popups_postorder(&self, root_id: u64) -> Vec<u64> {
        let edges: Vec<(u64, u64)> = self
            .windows
            .values()
            .filter_map(|w| match &w.role {
                WindowRole::Popup(p) => p.flyout.parent_window_id.map(|pid| (w.id, pid)),
                WindowRole::Layer(_) | WindowRole::Xdg(_) => None,
            })
            .collect();
        collect_descendant_popups_postorder_from_edges(root_id, &edges)
    }

    /// Collect every `WindowRole::Popup` in the runtime in post-order (deepest
    /// descendants before parents) for safe teardown on `WaylandRuntime::drop`.
    pub fn collect_all_popups_postorder(&self) -> Vec<u64> {
        let edges: Vec<(u64, u64)> = self
            .windows
            .values()
            .filter_map(|w| match &w.role {
                WindowRole::Popup(p) => p.flyout.parent_window_id.map(|pid| (w.id, pid)),
                WindowRole::Layer(_) | WindowRole::Xdg(_) => None,
            })
            .collect();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut non_popups: Vec<u64> = self
            .windows
            .values()
            .filter(|w| !matches!(w.role, WindowRole::Popup(_)))
            .map(|w| w.id)
            .collect();
        non_popups.sort_unstable_by(|a, b| b.cmp(a));
        for root in non_popups {
            for id in collect_descendant_popups_postorder_from_edges(root, &edges) {
                if seen.insert(id) {
                    out.push(id);
                }
            }
        }
        let mut orphan_popups: Vec<u64> = self
            .windows
            .values()
            .filter(|w| matches!(w.role, WindowRole::Popup(_)) && !seen.contains(&w.id))
            .map(|w| w.id)
            .collect();
        orphan_popups.sort_unstable_by(|a, b| b.cmp(a));
        for id in orphan_popups {
            for desc in collect_descendant_popups_postorder_from_edges(id, &edges) {
                if seen.insert(desc) {
                    out.push(desc);
                }
            }
            if seen.insert(id) {
                out.push(id);
            }
        }
        out
    }
}

/// Resolve the live Wayland parent surface for a popup's `parent_window_id`.
pub fn resolve_popup_parent(state: &WaylandState, parent_window_id: u64) -> Option<PopupParent> {
    let parent = state.windows.get(&parent_window_id)?;
    match &parent.role {
        WindowRole::Xdg(x) => {
            x.window.as_ref().map(|w| PopupParent::Xdg(w.xdg_surface().clone()))
        }
        WindowRole::Popup(p) => {
            p.popup.as_ref().map(|pop| PopupParent::Xdg(pop.xdg_surface().clone()))
        }
        WindowRole::Layer(l) => l.layer_surface.as_ref().map(|ls| match ls.kind() {
            SurfaceKind::Wlr(wlr) => PopupParent::Layer(wlr.clone()),
            _ => unreachable!("unsupported layer surface kind"),
        }),
    }
}

/// Construct a [`ManagedWindow`] for a `ZakoFlyoutConfig` creation request:
/// - With `parent_window_id`: native `xdg_popup`.
/// - Without `parent_window_id` (e.g. tray-anchored): `Layer::Overlay` fallback
///   when `zwlr_layer_shell_v1` is available (centered in primary `work_area`
///   when `tray_id.is_some() && anchor.is_empty()`), or frameless `xdg_toplevel`.
pub fn build_flyout_window(
    state: &WaylandState,
    id: u64,
    flyout: FlyoutCreateParams,
    params: &WindowCreateParams,
    entries: &[OutputEntry],
) -> Result<ManagedWindow, WaylandError> {
    let logical_w = params.bounds.width.max(1) as u32;
    let logical_h = params.bounds.height.max(1) as u32;

    if let Some(pid) = flyout.parent_window_id {
        if state.xdg_shell.is_none() {
            return Err(WaylandError::Unsupported(
                "compositor does not support xdg_wm_base".into(),
            ));
        }
        if !state.windows.contains_key(&pid) {
            return Err(WaylandError::NotFound);
        }
        let target = entries.first();
        return Ok(ManagedWindow {
            id,
            visible: false,
            focused: false,
            ever_mapped: false,
            needs_renew_on_map: false,
            bounds: Rect::new(0, 0, logical_w as i32, logical_h as i32),
            input_region: InputRegion::Full,
            ignore_mouse_events: false,
            cursor_shape: CursorShape::Default,
            surface: ShmSurfaceState::new(
                logical_w,
                logical_h,
                target.map(|e| e.display.scale_factor),
                target.map_or(60.0, |e| e.display.refresh_hz),
            ),
            role: WindowRole::Popup(Box::new(PopupWindowState {
                popup: None,
                flyout,
                reposition_token: 0,
            })),
        });
    }

    if state.layer_shell.is_some() {
        let tray_centered = flyout.tray_id.is_some() && flyout.anchor.is_empty();
        let target = if tray_centered {
            entries.first()
        } else {
            let anchor_center = (
                flyout.anchor.x.saturating_add(flyout.anchor.width / 2),
                flyout.anchor.y.saturating_add(flyout.anchor.height / 2),
            );
            resolve_target_output(entries, None, Some(anchor_center))
        };
        let mon_bounds = target.map_or(Rect::new(0, 0, 1920, 1080), |e| e.display.bounds);
        let work_area = target.map_or(mon_bounds, |e| e.display.work_area);
        let (gx, gy) = if tray_centered {
            compute_centered_in_work_area((logical_w as i32, logical_h as i32), work_area)
        } else {
            compute_fallback_flyout_origin(
                (logical_w as i32, logical_h as i32),
                flyout.anchor,
                flyout.side,
                flyout.align,
                flyout.gap,
                work_area,
            )
        };
        let local_x = gx.saturating_sub(mon_bounds.x);
        let local_y = gy.saturating_sub(mon_bounds.y);
        let kb = if flyout.focusable {
            KeyboardInteractivity::OnDemand
        } else {
            KeyboardInteractivity::None
        };
        return Ok(ManagedWindow {
            id,
            visible: false,
            focused: false,
            ever_mapped: false,
            needs_renew_on_map: false,
            bounds: Rect::new(gx, gy, logical_w as i32, logical_h as i32),
            input_region: InputRegion::Full,
            ignore_mouse_events: false,
            cursor_shape: CursorShape::Default,
            surface: ShmSurfaceState::new(
                logical_w,
                logical_h,
                target.map(|e| e.display.scale_factor),
                target.map_or(60.0, |e| e.display.refresh_hz),
            ),
            role: WindowRole::Layer(Box::new(LayerWindowState {
                layer_surface: None,
                layer: Layer::Overlay,
                preferred_top_layer: Layer::Overlay,
                namespace: if params.app_id.is_empty() {
                    "zako-flyout".into()
                } else {
                    params.app_id.clone()
                },
                display_id: target.map(|e| e.display.id),
                follow_active_output: false,
                output: target.map(|e| e.output.clone()),
                anchors: anchor_flags::TOP | anchor_flags::LEFT,
                exclusive_zone: -1,
                margins: [local_y, 0, 0, local_x],
                configured_keyboard: kb,
                active_keyboard: kb,
                dragging: false,
                pending_drag_dx: 0.0,
                pending_drag_dy: 0.0,
                drag_pos_f: (f64::from(local_x), f64::from(local_y)),
                fallback_grab_local: None,
                fallback_sync_pending: false,
                drag_gen: 0,
                latest_pointer_pos: (0.0, 0.0),
            })),
        });
    }

    if state.xdg_shell.is_some() {
        let target = entries.first();
        let app_id = if params.app_id.is_empty() {
            state.app_id.clone()
        } else {
            params.app_id.clone()
        };
        return Ok(ManagedWindow {
            id,
            visible: false,
            focused: false,
            ever_mapped: false,
            needs_renew_on_map: false,
            bounds: Rect::new(0, 0, logical_w as i32, logical_h as i32),
            input_region: InputRegion::Full,
            ignore_mouse_events: false,
            cursor_shape: CursorShape::Default,
            surface: ShmSurfaceState::new(
                logical_w,
                logical_h,
                target.map(|e| e.display.scale_factor),
                target.map_or(60.0, |e| e.display.refresh_hz),
            ),
            role: WindowRole::Xdg(Box::new(XdgWindowState {
                window: None,
                title: params.title.clone(),
                app_id,
                parent_window_id: None,
                decorations: WindowDecorations::RequestClient,
                min_size: params.min_size,
                max_size: params.max_size,
                resizable: false,
                maximized: false,
                fullscreen: false,
                activated: false,
                requested_maximized: false,
                requested_fullscreen: false,
            })),
        });
    }

    Err(WaylandError::Unsupported(
        "compositor supports neither zwlr_layer_shell_v1 nor xdg_wm_base".into(),
    ))
}

impl PopupHandler for WaylandState {
    fn configure(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        popup: &Popup,
        config: PopupConfigure,
    ) {
        let surface = popup.wl_surface();
        let Some(win_id) = self.window_id_for_surface(surface) else {
            return;
        };
        let mut emit_resize = None;
        let mut emit_renew = false;
        if let Some(win) = self.windows.get_mut(&win_id) {
            let first_configure = !win.surface.configured;
            win.surface.configured = true;

            let old_w = win.surface.logical_width;
            let old_h = win.surface.logical_height;
            win.bounds.x = config.position.0;
            win.bounds.y = config.position.1;
            if config.width > 0 {
                win.surface.logical_width = config.width as u32;
                win.bounds.width = config.width;
            }
            if config.height > 0 {
                win.surface.logical_height = config.height as u32;
                win.bounds.height = config.height;
            }

            if first_configure {
                win.apply_input_region(&self.compositor_state);
                if win.needs_renew_on_map {
                    win.needs_renew_on_map = false;
                    emit_renew = win.surface.pending_frame.is_none();
                }
            }
            win.surface.sync_viewport_scale(surface);
            win.surface.flush_pending_frame(surface, &self.shm, qh);
            win.surface.flush_pending_frame_request(surface, qh);

            let size_changed =
                old_w != win.surface.logical_width || old_h != win.surface.logical_height;
            if first_configure || size_changed {
                win.surface.last_reported_scale = win.surface.effective_scale();
                emit_resize = Some((win.bounds, win.surface.metrics()));
            }
        }
        if emit_renew {
            self.push_event(PendingEvent::Surface {
                window_id: win_id,
                event: SurfaceEventData::Renew,
            });
        }
        if let Some((bounds, metrics)) = emit_resize {
            self.push_event(PendingEvent::Window {
                window_id: win_id,
                event: WindowEvent::Resized(bounds),
            });
            self.push_event(PendingEvent::Surface {
                window_id: win_id,
                event: SurfaceEventData::Resize {
                    width: metrics.logical_width,
                    height: metrics.logical_height,
                    scale: metrics.scale,
                    refresh_hz: metrics.refresh_hz,
                },
            });
        }
    }

    fn done(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, popup: &Popup) {
        let Some(win_id) = self.window_id_for_surface(popup.wl_surface()) else {
            return;
        };
        self.close_window_confirmed(win_id);
    }
}

#[cfg(test)]
#[path = "popup_tests.rs"]
mod tests;
