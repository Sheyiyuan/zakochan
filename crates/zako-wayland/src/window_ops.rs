//! Window geometry/state setters, orthogonal `InputRegion` / `ignore_mouse_events`,
//! and cross-monitor layer drag operations on [`WaylandState`].

use smithay_client_toolkit::shell::{
    WaylandSurface,
    wlr_layer::{Anchor, KeyboardInteractivity as WlrKeyboard, SurfaceKind},
    xdg::XdgPositioner,
};
use wayland_client::Proxy;
use wayland_protocols::xdg::shell::client::xdg_toplevel;
use zako_core::{
    InputRegion, KeyboardInteractivity, Layer, Rect, Size,
    geometry::{DEFAULT_LAYER_DRAG_THRESHOLD, LayerDragTarget, resolve_layer_drag},
};

use crate::{
    PendingEvent, ResizeEdge, SurfaceEventData, WaylandError, WindowEvent, anchor_flags,
    ime::effective_layer_for_ime,
    layer_geometry::compute_layer_anchors_and_margins,
    output::{collect_output_entries, resolve_target_output},
    popup::compute_positioner_spec,
    state::{DragSyncCallback, WaylandState},
    window::{WindowRole, apply_xdg_size_hints, to_wlr_anchors, to_wlr_keyboard, to_wlr_layer},
};

fn to_xdg_resize_edge(edge: ResizeEdge) -> xdg_toplevel::ResizeEdge {
    match edge {
        ResizeEdge::None => xdg_toplevel::ResizeEdge::None,
        ResizeEdge::Top => xdg_toplevel::ResizeEdge::Top,
        ResizeEdge::Bottom => xdg_toplevel::ResizeEdge::Bottom,
        ResizeEdge::Left => xdg_toplevel::ResizeEdge::Left,
        ResizeEdge::TopLeft => xdg_toplevel::ResizeEdge::TopLeft,
        ResizeEdge::BottomLeft => xdg_toplevel::ResizeEdge::BottomLeft,
        ResizeEdge::Right => xdg_toplevel::ResizeEdge::Right,
        ResizeEdge::TopRight => xdg_toplevel::ResizeEdge::TopRight,
        ResizeEdge::BottomRight => xdg_toplevel::ResizeEdge::BottomRight,
    }
}

impl WaylandState {
    pub fn set_window_bounds(&mut self, window_id: u64, bounds: Rect) -> Result<(), WaylandError> {
        let entries = collect_output_entries(&self.output_state);
        let viewporter = self.viewporter.as_ref().and_then(|g| g.get().ok()).cloned();
        let frac_mgr = self
            .fractional_scale_mgr
            .as_ref()
            .and_then(|g| g.get().ok())
            .cloned();

        let needs_layer_remap = self.windows.get(&window_id).is_some_and(|win| {
            if let WindowRole::Layer(l) = &win.role
                && l.layer_surface.is_some()
            {
                let req_w = if bounds.width > 0 {
                    bounds.width
                } else {
                    win.bounds.width.max(1)
                };
                let req_h = if bounds.height > 0 {
                    bounds.height
                } else {
                    win.bounds.height.max(1)
                };
                let center = (
                    bounds.x.saturating_add(req_w / 2),
                    bounds.y.saturating_add(req_h / 2),
                );
                let target_out =
                    resolve_target_output(&entries, None, Some(center)).map(|e| e.output.clone());
                target_out.is_some() && l.output != target_out
            } else {
                false
            }
        });
        if needs_layer_remap {
            self.prepare_layer_remap(window_id);
        }

        let (moved, resized, new_bounds, new_metrics);
        {
            let Some(win) = self.windows.get_mut(&window_id) else {
                return Err(WaylandError::NotFound);
            };
            let old_bounds = win.bounds;
            let req_w = if bounds.width > 0 {
                bounds.width
            } else {
                old_bounds.width.max(1)
            };
            let req_h = if bounds.height > 0 {
                bounds.height
            } else {
                old_bounds.height.max(1)
            };

            match &mut win.role {
                WindowRole::Layer(l) => {
                    let target_rect = Rect::new(bounds.x, bounds.y, req_w, req_h);
                    let center = (
                        target_rect.x.saturating_add(req_w / 2),
                        target_rect.y.saturating_add(req_h / 2),
                    );
                    let target = resolve_target_output(&entries, None, Some(center));
                    let mon_bounds =
                        target.map_or(Rect::new(0, 0, 1920, 1080), |e| e.display.bounds);
                    let target_out = target.map(|e| e.output.clone());
                    let target_display_id = target.map(|e| e.display.id);
                    let local_x = target_rect.x.saturating_sub(mon_bounds.x);
                    let local_y = target_rect.y.saturating_sub(mon_bounds.y);
                    let (eff_anchors, margins) =
                        compute_layer_anchors_and_margins(l.anchors, mon_bounds, target_rect);

                    let output_changed = target_out.is_some() && l.output != target_out;
                    l.anchors = eff_anchors;
                    l.margins = margins;
                    l.drag_pos_f = (f64::from(local_x), f64::from(local_y));
                    if let Some(t) = target {
                        win.surface.refresh_hz = t.display.refresh_hz;
                    }
                    win.bounds = target_rect;
                    win.surface.logical_width = req_w as u32;
                    win.surface.logical_height = req_h as u32;

                    if output_changed {
                        l.output = target_out;
                        l.display_id = target_display_id;
                        if let Some(t) = target {
                            win.surface.fractional_scale = Some(t.display.scale_factor);
                        }
                        if l.layer_surface.is_some()
                            && let Some(layer_shell) = self.layer_shell.as_ref()
                        {
                            win.map_layer_surface(
                                &self.compositor_state,
                                layer_shell,
                                &self.shm,
                                viewporter.as_ref(),
                                frac_mgr.as_ref(),
                                &self.qh,
                            )?;
                        }
                    } else if let Some(ls) = &l.layer_surface {
                        ls.set_anchor(to_wlr_anchors(l.anchors));
                        ls.set_margin(l.margins[0], l.margins[1], l.margins[2], l.margins[3]);
                        if bounds.width > 0 && bounds.height > 0 {
                            ls.set_size(req_w as u32, req_h as u32);
                        }
                        win.surface.sync_viewport_scale(ls.wl_surface());
                        ls.commit();
                    }
                }
                WindowRole::Xdg(x) => {
                    win.bounds = Rect::new(old_bounds.x, old_bounds.y, req_w, req_h);
                    win.surface.logical_width = req_w as u32;
                    win.surface.logical_height = req_h as u32;
                    if let Some(w) = &x.window {
                        apply_xdg_size_hints(w, x.min_size, x.max_size, x.resizable, win.bounds);
                        win.surface.sync_viewport_scale(w.wl_surface());
                        w.commit();
                    }
                }
                WindowRole::Popup(p) => {
                    win.bounds = Rect::new(old_bounds.x, old_bounds.y, req_w, req_h);
                    win.surface.logical_width = req_w as u32;
                    win.surface.logical_height = req_h as u32;
                    if let Some(pop) = &p.popup {
                        win.surface.sync_viewport_scale(pop.wl_surface());
                        if pop.xdg_popup().version() >= 3
                            && let Some(xdg_shell) = self.xdg_shell.as_ref()
                            && let Ok(positioner) = XdgPositioner::new(xdg_shell)
                        {
                            let spec = compute_positioner_spec(
                                (req_w, req_h),
                                p.flyout.anchor,
                                p.flyout.side,
                                p.flyout.align,
                                p.flyout.gap,
                            );
                            spec.apply(&positioner);
                            p.reposition_token = p.reposition_token.wrapping_add(1);
                            pop.reposition(&positioner, p.reposition_token);
                        }
                    }
                }
            }

            new_bounds = win.bounds;
            new_metrics = win.surface.metrics();
            moved = (old_bounds.x, old_bounds.y) != (new_bounds.x, new_bounds.y);
            resized =
                (old_bounds.width, old_bounds.height) != (new_bounds.width, new_bounds.height);
        }

        if moved {
            self.push_event(PendingEvent::Window {
                window_id,
                event: WindowEvent::Moved(new_bounds),
            });
        }
        if resized {
            self.push_event(PendingEvent::Window {
                window_id,
                event: WindowEvent::Resized(new_bounds),
            });
            self.push_event(PendingEvent::Surface {
                window_id,
                event: SurfaceEventData::Resize {
                    width: new_metrics.logical_width,
                    height: new_metrics.logical_height,
                    scale: new_metrics.scale,
                    refresh_hz: new_metrics.refresh_hz,
                },
            });
        }
        let _ = self.conn.flush();
        Ok(())
    }

    pub fn set_window_title(&mut self, window_id: u64, title: String) -> Result<(), WaylandError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        if let WindowRole::Xdg(x) = &mut win.role {
            x.title = title;
            if let Some(w) = &x.window {
                w.set_title(&x.title);
                w.commit();
            }
            let _ = self.conn.flush();
        }
        Ok(())
    }

    pub fn set_window_min_size(&mut self, window_id: u64, size: Size) -> Result<(), WaylandError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        if let WindowRole::Xdg(x) = &mut win.role {
            x.min_size = size;
            if let Some(w) = &x.window {
                apply_xdg_size_hints(w, x.min_size, x.max_size, x.resizable, win.bounds);
                w.commit();
            }
            let _ = self.conn.flush();
        }
        Ok(())
    }

    pub fn set_window_max_size(&mut self, window_id: u64, size: Size) -> Result<(), WaylandError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        if let WindowRole::Xdg(x) = &mut win.role {
            x.max_size = size;
            if let Some(w) = &x.window {
                apply_xdg_size_hints(w, x.min_size, x.max_size, x.resizable, win.bounds);
                w.commit();
            }
            let _ = self.conn.flush();
        }
        Ok(())
    }

    pub fn set_window_resizable(
        &mut self,
        window_id: u64,
        resizable: bool,
    ) -> Result<(), WaylandError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        if let WindowRole::Xdg(x) = &mut win.role {
            x.resizable = resizable;
            if let Some(w) = &x.window {
                apply_xdg_size_hints(w, x.min_size, x.max_size, x.resizable, win.bounds);
                w.commit();
            }
            let _ = self.conn.flush();
        }
        Ok(())
    }

    pub fn focus_window(&mut self, window_id: u64) -> Result<(), WaylandError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        if let WindowRole::Layer(l) = &mut win.role {
            let kb = match l.configured_keyboard {
                KeyboardInteractivity::None => KeyboardInteractivity::OnDemand,
                other => other,
            };
            l.active_keyboard = kb;
            if let Some(ls) = &l.layer_surface {
                ls.set_keyboard_interactivity(to_wlr_keyboard(kb));
                ls.commit();
            }
        }
        if let Some(token) = self.activation_token.take()
            && let Some(activation) = self.activation_state.as_ref().and_then(|g| g.get().ok())
            && let Some(wl_surf) = win.wl_surface()
        {
            activation.activate(token, wl_surf);
        }
        let _ = self.conn.flush();
        Ok(())
    }

    pub fn blur_window(&mut self, window_id: u64) -> Result<(), WaylandError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        if let WindowRole::Layer(l) = &mut win.role {
            l.active_keyboard = KeyboardInteractivity::None;
            if let Some(ls) = &l.layer_surface {
                ls.set_keyboard_interactivity(WlrKeyboard::None);
                ls.commit();
            }
            let _ = self.conn.flush();
        }
        Ok(())
    }

    pub fn set_always_on_top(
        &mut self,
        window_id: u64,
        always_on_top: bool,
    ) -> Result<(), WaylandError> {
        let viewporter = self.viewporter.as_ref().and_then(|g| g.get().ok()).cloned();
        let frac_mgr = self
            .fractional_scale_mgr
            .as_ref()
            .and_then(|g| g.get().ok())
            .cloned();

        let needs_v1_remap = self.windows.get(&window_id).is_some_and(|win| {
            if let WindowRole::Layer(l) = &win.role {
                let target_layer = if always_on_top {
                    l.preferred_top_layer
                } else {
                    Layer::Bottom
                };
                if l.layer == target_layer {
                    return false;
                }
                let can_set_live = l.layer_surface.as_ref().is_some_and(|ls| {
                    matches!(ls.kind(), SurfaceKind::Wlr(wlr) if wlr.version() >= 2)
                });
                !can_set_live && l.layer_surface.is_some()
            } else {
                false
            }
        });
        if needs_v1_remap {
            self.prepare_layer_remap(window_id);
        }

        let ime_active_for_win = self.ime.enabled_window_id == Some(window_id);
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        match &mut win.role {
            WindowRole::Layer(l) => {
                let target_layer = if always_on_top {
                    l.preferred_top_layer
                } else {
                    Layer::Bottom
                };
                if l.layer == target_layer {
                    return Ok(());
                }
                l.layer = target_layer;
                let can_set_live = l.layer_surface.as_ref().is_some_and(|ls| {
                    matches!(ls.kind(), SurfaceKind::Wlr(wlr) if wlr.version() >= 2)
                });
                if can_set_live {
                    let eff_layer =
                        effective_layer_for_ime(target_layer, ime_active_for_win, true);
                    if target_layer == Layer::Overlay && eff_layer == Layer::Top {
                        self.ime.lowered_overlay_window = Some(window_id);
                    } else if self.ime.lowered_overlay_window == Some(window_id) {
                        self.ime.lowered_overlay_window = None;
                    }
                    if let Some(ls) = &l.layer_surface {
                        ls.set_layer(to_wlr_layer(eff_layer));
                    }
                    win.apply_input_region(&self.compositor_state);
                    if let WindowRole::Layer(l) = &win.role
                        && let Some(ls) = &l.layer_surface
                    {
                        ls.commit();
                    }
                } else if l.layer_surface.is_some()
                    && let Some(layer_shell) = self.layer_shell.as_ref()
                {
                    if self.ime.lowered_overlay_window == Some(window_id) {
                        self.ime.lowered_overlay_window = None;
                    }
                    win.map_layer_surface(
                        &self.compositor_state,
                        layer_shell,
                        &self.shm,
                        viewporter.as_ref(),
                        frac_mgr.as_ref(),
                        &self.qh,
                    )?;
                }
                let _ = self.conn.flush();
                Ok(())
            }
            WindowRole::Xdg(_) | WindowRole::Popup(_) => Err(WaylandError::Unsupported(
                "xdg surface does not support always_on_top on Wayland".into(),
            )),
        }
    }

    pub fn set_window_ignore_mouse_events(
        &mut self,
        window_id: u64,
        ignore: bool,
    ) -> Result<(), WaylandError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        win.ignore_mouse_events = ignore;
        win.apply_input_region(&self.compositor_state);
        if let Some(surf) = win.wl_surface() {
            surf.commit();
        }
        let _ = self.conn.flush();
        Ok(())
    }

    pub fn set_window_input_region(
        &mut self,
        window_id: u64,
        region: InputRegion,
    ) -> Result<(), WaylandError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        win.input_region = region;
        win.apply_input_region(&self.compositor_state);
        if let Some(surf) = win.wl_surface() {
            surf.commit();
        }
        let _ = self.conn.flush();
        Ok(())
    }

    pub fn minimize_window(&mut self, window_id: u64) -> Result<(), WaylandError> {
        let Some(win) = self.windows.get(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        match &win.role {
            WindowRole::Xdg(x) => {
                if let Some(w) = &x.window {
                    w.set_minimized();
                    let _ = self.conn.flush();
                }
                Ok(())
            }
            WindowRole::Layer(_) | WindowRole::Popup(_) => Err(WaylandError::Unsupported(
                "only xdg_toplevel windows can be minimized".into(),
            )),
        }
    }

    pub fn set_window_maximized(
        &mut self,
        window_id: u64,
        maximized: bool,
    ) -> Result<(), WaylandError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        match &mut win.role {
            WindowRole::Xdg(x) => {
                x.requested_maximized = maximized;
                if let Some(w) = &x.window {
                    if maximized {
                        w.set_maximized();
                    } else {
                        w.unset_maximized();
                    }
                    let _ = self.conn.flush();
                }
                Ok(())
            }
            WindowRole::Layer(_) | WindowRole::Popup(_) => Err(WaylandError::Unsupported(
                "only xdg_toplevel windows can be maximized".into(),
            )),
        }
    }

    pub fn set_window_fullscreen(
        &mut self,
        window_id: u64,
        fullscreen: bool,
    ) -> Result<(), WaylandError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        match &mut win.role {
            WindowRole::Xdg(x) => {
                x.requested_fullscreen = fullscreen;
                if let Some(w) = &x.window {
                    if fullscreen {
                        w.set_fullscreen(None);
                    } else {
                        w.unset_fullscreen();
                    }
                    let _ = self.conn.flush();
                }
                Ok(())
            }
            WindowRole::Layer(_) | WindowRole::Popup(_) => Err(WaylandError::Unsupported(
                "only xdg_toplevel windows support xdg fullscreen".into(),
            )),
        }
    }

    pub fn start_window_drag(&mut self, window_id: u64) -> Result<(), WaylandError> {
        let entries = collect_output_entries(&self.output_state);
        let pointer_left_pressed = self.pointer_left_pressed;
        let pointer_seat = self.pointer_seat.clone();
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        match &mut win.role {
            WindowRole::Xdg(x) => {
                let Some(w) = &x.window else {
                    return Ok(());
                };
                let Some(seat) = pointer_seat.as_ref() else {
                    return Err(WaylandError::Unsupported("no pointer wl_seat available".into()));
                };
                let Some(serial) = self.last_pointer_press_serial else {
                    return Ok(());
                };
                w.xdg_toplevel()._move(seat, serial);
                let _ = self.conn.flush();
                Ok(())
            }
            WindowRole::Layer(l) => {
                if !pointer_left_pressed {
                    return Ok(());
                }
                let mon_origin = l
                    .output
                    .as_ref()
                    .and_then(|o| entries.iter().find(|e| &e.output == o))
                    .or_else(|| entries.first())
                    .map_or((0, 0), |e| (e.display.bounds.x, e.display.bounds.y));
                let local_x = win.bounds.x.saturating_sub(mon_origin.0);
                let local_y = win.bounds.y.saturating_sub(mon_origin.1);
                l.anchors = anchor_flags::TOP | anchor_flags::LEFT;
                l.margins = [local_y, 0, 0, local_x];
                l.dragging = true;
                l.pending_drag_dx = 0.0;
                l.pending_drag_dy = 0.0;
                l.drag_pos_f = (f64::from(local_x), f64::from(local_y));
                l.fallback_grab_local = Some(l.latest_pointer_pos);
                l.fallback_sync_pending = false;
                l.drag_gen = l.drag_gen.wrapping_add(1);
                Ok(())
            }
            WindowRole::Popup(_) => Err(WaylandError::Unsupported(
                "popup surfaces cannot be interactively dragged".into(),
            )),
        }
    }

    pub fn start_window_resize(
        &mut self,
        window_id: u64,
        edge: ResizeEdge,
    ) -> Result<(), WaylandError> {
        let Some(win) = self.windows.get(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        match &win.role {
            WindowRole::Xdg(x) => {
                let Some(w) = &x.window else {
                    return Ok(());
                };
                let Some(seat) = self.pointer_seat.as_ref() else {
                    return Err(WaylandError::Unsupported("no pointer wl_seat available".into()));
                };
                let Some(serial) = self.last_pointer_press_serial else {
                    return Ok(());
                };
                w.resize(seat, serial, to_xdg_resize_edge(edge));
                let _ = self.conn.flush();
                Ok(())
            }
            WindowRole::Layer(_) | WindowRole::Popup(_) => Err(WaylandError::Unsupported(
                "interactive resize is only supported on xdg_toplevel windows".into(),
            )),
        }
    }

    /// Coalesce accumulated `zwp_relative_pointer_v1` deltas for any actively
    /// dragged layer window into a single margin update or cross-monitor switch.
    pub fn flush_layer_drags(&mut self) {
        let dragging_ids: Vec<u64> = self
            .windows
            .values()
            .filter_map(|w| match &w.role {
                WindowRole::Layer(l)
                    if l.dragging && (l.pending_drag_dx != 0.0 || l.pending_drag_dy != 0.0) =>
                {
                    Some(w.id)
                }
                _ => None,
            })
            .collect();

        for win_id in dragging_ids {
            let (dx, dy) = match self.windows.get_mut(&win_id) {
                Some(w) => match &mut w.role {
                    WindowRole::Layer(l) => (
                        std::mem::take(&mut l.pending_drag_dx),
                        std::mem::take(&mut l.pending_drag_dy),
                    ),
                    _ => continue,
                },
                None => continue,
            };
            self.apply_layer_drag_step(win_id, dx, dy, false);
        }
    }

    pub fn finish_all_layer_drags(&mut self) {
        self.flush_layer_drags();
        for win in self.windows.values_mut() {
            if let WindowRole::Layer(l) = &mut win.role
                && l.dragging
            {
                l.dragging = false;
                l.pending_drag_dx = 0.0;
                l.pending_drag_dy = 0.0;
                l.fallback_grab_local = None;
                l.fallback_sync_pending = false;
                l.drag_gen = l.drag_gen.wrapping_add(1);
            }
        }
    }

    pub fn step_fallback_layer_drag(&mut self, window_id: u64) {
        let step = self.windows.get(&window_id).and_then(|w| match &w.role {
            WindowRole::Layer(l) if l.dragging && !l.fallback_sync_pending => {
                let (gx, gy) = l.fallback_grab_local?;
                let dx = l.latest_pointer_pos.0 - gx;
                let dy = l.latest_pointer_pos.1 - gy;
                (dx.abs() >= 0.5 || dy.abs() >= 0.5).then_some((dx, dy))
            }
            _ => None,
        });
        if let Some((dx, dy)) = step {
            self.apply_layer_drag_step(window_id, dx, dy, true);
        }
    }

    fn apply_layer_drag_step(&mut self, window_id: u64, dx: f64, dy: f64, send_sync: bool) {
        let entries = collect_output_entries(&self.output_state);
        let monitor_rects: Vec<Rect> = entries.iter().map(|e| e.display.bounds).collect();
        let viewporter = self.viewporter.as_ref().and_then(|g| g.get().ok()).cloned();
        let frac_mgr = self
            .fractional_scale_mgr
            .as_ref()
            .and_then(|g| g.get().ok())
            .cloned();

        let mut remap_needed = false;
        let moved_bounds;
        {
            let Some(win) = self.windows.get_mut(&window_id) else {
                return;
            };
            let WindowRole::Layer(l) = &mut win.role else {
                return;
            };

            let old_mx = l.drag_pos_f.0.round() as i32;
            let old_my = l.drag_pos_f.1.round() as i32;
            l.drag_pos_f.0 += dx;
            l.drag_pos_f.1 += dy;
            let target_mx = l.drag_pos_f.0.round() as i32;
            let target_my = l.drag_pos_f.1.round() as i32;
            if target_mx == old_mx && target_my == old_my {
                return;
            }

            let step = (target_mx.saturating_sub(old_mx), target_my.saturating_sub(old_my));
            let cur_mon_idx = l
                .output
                .as_ref()
                .and_then(|o| entries.iter().position(|e| &e.output == o))
                .unwrap_or(0);
            let win_size = (
                win.surface.logical_width.max(1) as i32,
                win.surface.logical_height.max(1) as i32,
            );

            match resolve_layer_drag(
                &monitor_rects,
                cur_mon_idx,
                (old_mx, old_my),
                step,
                win_size,
                DEFAULT_LAYER_DRAG_THRESHOLD,
            ) {
                LayerDragTarget::SameMonitor(nx, ny) => {
                    l.margins = [ny, 0, 0, nx];
                    let mon_origin = monitor_rects
                        .get(cur_mon_idx)
                        .map_or((0, 0), |r| (r.x, r.y));
                    win.bounds.x = mon_origin.0.saturating_add(nx);
                    win.bounds.y = mon_origin.1.saturating_add(ny);
                    if let Some(ls) = &l.layer_surface {
                        ls.set_anchor(Anchor::TOP | Anchor::LEFT);
                        ls.set_margin(ny, 0, 0, nx);
                        ls.commit();
                        if send_sync {
                            self.conn.display().sync(
                                &self.qh,
                                DragSyncCallback {
                                    window_id,
                                    drag_gen: l.drag_gen,
                                },
                            );
                            l.fallback_sync_pending = true;
                        }
                    }
                    moved_bounds = Some(win.bounds);
                }
                LayerDragTarget::SwitchMonitor { index, x, y } => {
                    if let Some(entry) = entries.get(index) {
                        let frac_x = l.drag_pos_f.0 - f64::from(target_mx);
                        let frac_y = l.drag_pos_f.1 - f64::from(target_my);
                        l.output = Some(entry.output.clone());
                        l.display_id = Some(entry.display.id);
                        l.margins = [y, 0, 0, x];
                        l.drag_pos_f = (f64::from(x) + frac_x, f64::from(y) + frac_y);
                        // Destroying the old wl_surface drops the compositor's implicit pointer
                        // grab and may suppress BTN_LEFT Release, so end the drag cleanly.
                        l.dragging = false;
                        l.pending_drag_dx = 0.0;
                        l.pending_drag_dy = 0.0;
                        l.fallback_grab_local = None;
                        l.fallback_sync_pending = false;
                        l.drag_gen = l.drag_gen.wrapping_add(1);
                        self.pointer_left_pressed = false;
                        win.bounds.x = entry.display.bounds.x.saturating_add(x);
                        win.bounds.y = entry.display.bounds.y.saturating_add(y);
                        win.surface.refresh_hz = entry.display.refresh_hz;
                        win.surface.fractional_scale = Some(entry.display.scale_factor);
                        remap_needed = true;
                        moved_bounds = Some(win.bounds);
                    } else {
                        moved_bounds = None;
                    }
                }
            }
        }

        if remap_needed {
            self.prepare_layer_remap(window_id);
            if let Some(layer_shell) = self.layer_shell.as_ref()
                && let Some(win) = self.windows.get_mut(&window_id)
            {
                let _ = win.map_layer_surface(
                    &self.compositor_state,
                    layer_shell,
                    &self.shm,
                    viewporter.as_ref(),
                    frac_mgr.as_ref(),
                    &self.qh,
                );
            }
        }

        if let Some(bounds) = moved_bounds {
            self.push_event(PendingEvent::Window {
                window_id,
                event: WindowEvent::Moved(bounds),
            });
            let _ = self.conn.flush();
        }
    }
}
