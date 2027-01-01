//! Window lifecycle and `zwlr_layer_shell_v1` / `xdg_toplevel` surface mapping.

use smithay_client_toolkit::{
    compositor::{CompositorState, Region},
    shell::{
        WaylandSurface,
        wlr_layer::LayerSurface,
        xdg::{
            popup::Popup,
            window::{Window as XdgWindow, WindowDecorations},
        },
    },
};
use wayland_client::protocol::{wl_output, wl_surface};
use zako_core::{CursorShape, InputRegion, KeyboardInteractivity, Layer, Rect, Size};

pub use crate::window_map::{apply_xdg_size_hints, to_wlr_anchors, to_wlr_keyboard, to_wlr_layer};
use crate::{
    PendingEvent, SurfaceEventData, WaylandError, WindowCreateParams, WindowEvent,
    input::step_touch_cancel,
    layer_geometry::{compute_layer_anchors_and_margins, layer_global_origin_from_margins},
    output::{collect_output_entries, resolve_target_output},
    popup::{PopupWindowState, build_flyout_window, resolve_popup_parent},
    state::WaylandState,
    surface::ShmSurfaceState,
    win_flags,
    window_map::{
        LayerWindowResolution, resolve_fallback_toplevel_size, resolve_layer_window_role,
    },
};
use zako_core::input::PointerKind;

/// Role-specific state for a `zwlr_layer_shell_v1` window.
pub struct LayerWindowState {
    pub layer_surface: Option<LayerSurface>,
    pub layer: Layer,
    pub preferred_top_layer: Layer,
    pub namespace: String,
    pub display_id: Option<i64>,
    pub follow_active_output: bool,
    pub output: Option<wl_output::WlOutput>,
    pub anchors: u32,
    pub exclusive_zone: i32,
    pub margins: [i32; 4], // [top, right, bottom, left]
    pub configured_keyboard: KeyboardInteractivity,
    pub active_keyboard: KeyboardInteractivity,
    pub dragging: bool,
    pub pending_drag_dx: f64,
    pub pending_drag_dy: f64,
    pub drag_pos_f: (f64, f64),
    pub fallback_grab_local: Option<(f64, f64)>,
    pub fallback_sync_pending: bool,
    pub drag_gen: u64,
    pub latest_pointer_pos: (f64, f64),
}

/// Role-specific state for an `xdg_toplevel` window.
pub struct XdgWindowState {
    pub window: Option<XdgWindow>,
    pub title: String,
    pub app_id: String,
    pub parent_window_id: Option<u64>,
    pub decorations: WindowDecorations,
    pub min_size: Size,
    pub max_size: Size,
    pub resizable: bool,
    pub maximized: bool,
    pub fullscreen: bool,
    pub activated: bool,
    pub requested_maximized: bool,
    pub requested_fullscreen: bool,
}

pub enum WindowRole {
    Layer(Box<LayerWindowState>),
    Xdg(Box<XdgWindowState>),
    Popup(Box<PopupWindowState>),
}

/// A managed Wayland window (`zwlr_layer_shell_v1`, `xdg_toplevel`, or `xdg_popup`).
///
/// Field drop order invariant: `surface` MUST remain declared strictly before `role`
/// so `surface.egl_window`, `viewport`, and `fractional_scale_obj` always drop before
/// the role object tears down the underlying `wl_surface`.
pub struct ManagedWindow {
    pub id: u64,
    pub visible: bool,
    pub focused: bool,
    pub ever_mapped: bool,
    pub needs_renew_on_map: bool,
    pub bounds: Rect,
    pub input_region: InputRegion,
    pub ignore_mouse_events: bool,
    pub cursor_shape: CursorShape,
    /// Must stay declared before `role` (enforces drop order before `wl_surface`).
    pub surface: ShmSurfaceState,
    pub role: WindowRole,
}

impl ManagedWindow {
    pub fn wl_surface(&self) -> Option<&wl_surface::WlSurface> {
        match &self.role {
            WindowRole::Layer(l) => l.layer_surface.as_ref().map(WaylandSurface::wl_surface),
            WindowRole::Xdg(x) => x.window.as_ref().map(WaylandSurface::wl_surface),
            WindowRole::Popup(p) => p.popup.as_ref().map(Popup::wl_surface),
        }
    }

    pub fn matches_surface(&self, surface: &wl_surface::WlSurface) -> bool {
        self.wl_surface() == Some(surface)
    }

    pub fn update_pointer_pos(&mut self, pos: (f64, f64)) {
        if let WindowRole::Layer(l) = &mut self.role {
            l.latest_pointer_pos = pos;
        }
    }

    pub fn is_layer_dragging(&self) -> bool {
        matches!(&self.role, WindowRole::Layer(l) if l.dragging)
    }

    /// Apply effective input region taking `ignore_mouse_events` into account
    /// without discarding `self.input_region`.
    pub fn apply_input_region(&self, compositor: &CompositorState) {
        let Some(wl_surface) = self.wl_surface() else {
            return;
        };
        if self.ignore_mouse_events {
            if let Ok(empty) = Region::new(compositor) {
                wl_surface.set_input_region(Some(empty.wl_region()));
            }
            return;
        }
        match &self.input_region {
            InputRegion::Full => {
                wl_surface.set_input_region(None);
            }
            InputRegion::Rects(rects) => {
                if let Ok(region) = Region::new(compositor) {
                    for r in rects {
                        if !r.is_empty() {
                            region.add(r.x, r.y, r.width, r.height);
                        }
                    }
                    wl_surface.set_input_region(Some(region.wl_region()));
                }
            }
        }
    }

    /// Tear down all Wayland objects owned by this window.
    pub fn unmap_surface(&mut self) {
        self.surface.detach_protocols();
        match &mut self.role {
            WindowRole::Layer(l) => {
                l.dragging = false;
                l.pending_drag_dx = 0.0;
                l.pending_drag_dy = 0.0;
                l.fallback_grab_local = None;
                l.fallback_sync_pending = false;
                l.drag_gen = l.drag_gen.wrapping_add(1);
                l.layer_surface = None;
                if l.follow_active_output {
                    l.output = None;
                }
            }
            WindowRole::Xdg(x) => {
                x.window = None;
                x.activated = false;
                x.maximized = false;
                x.fullscreen = false;
            }
            WindowRole::Popup(p) => {
                p.popup = None;
            }
        }
    }
}

impl WaylandState {
    pub fn create_window(&mut self, params: WindowCreateParams) -> Result<u64, WaylandError> {
        if params.layer.is_some() && params.flyout.is_some() {
            return Err(WaylandError::InvalidArg(
                "layer and flyout cannot both be set".into(),
            ));
        }

        let entries = collect_output_entries(&self.output_state);
        let id = self.next_window_id;
        self.next_window_id = self.next_window_id.saturating_add(1);

        let mut fallback_layer_cfg = None;
        let win = if let Some(flyout) = params.flyout.clone() {
            build_flyout_window(self, id, flyout, &params, &entries)?
        } else {
            let resolved_layer = if let Some(layer_cfg) = params.layer {
                match resolve_layer_window_role(
                    self.layer_shell.is_some(),
                    self.xdg_shell.is_some(),
                    layer_cfg.fallback_toplevel,
                )? {
                    LayerWindowResolution::LayerShell => Some(layer_cfg),
                    LayerWindowResolution::FallbackFramelessToplevel => {
                        fallback_layer_cfg = Some(layer_cfg);
                        None
                    }
                }
            } else {
                None
            };
            if let Some(layer_cfg) = resolved_layer {
                let follow_active_output =
                    layer_cfg.display_id.is_none() && params.bounds.x == 0 && params.bounds.y == 0;
                let target_pt = if params.bounds.width > 0 && params.bounds.height > 0 {
                    (
                        params.bounds.x.saturating_add(params.bounds.width / 2),
                        params.bounds.y.saturating_add(params.bounds.height / 2),
                    )
                } else {
                    (params.bounds.x, params.bounds.y)
                };
                let target = resolve_target_output(&entries, layer_cfg.display_id, Some(target_pt));
                let mon_bounds = target.map_or(Rect::new(0, 0, 1920, 1080), |e| e.display.bounds);
                let init_scale = target.map(|e| e.display.scale_factor);
                let refresh_hz = target.map_or(60.0, |e| e.display.refresh_hz);
                let output = if follow_active_output {
                    None
                } else {
                    target.map(|e| e.output.clone())
                };
                let resolved_display_id = if follow_active_output {
                    None
                } else {
                    target.map(|e| e.display.id).or(layer_cfg.display_id)
                };

                let logical_w = if params.bounds.width > 0 {
                    params.bounds.width as u32
                } else {
                    mon_bounds.width.max(1) as u32
                };
                let logical_h = if params.bounds.height > 0 {
                    params.bounds.height as u32
                } else {
                    mon_bounds.height.max(1) as u32
                };

                let mut anchors = layer_cfg.anchors;
                let mut margins = layer_cfg.margins;
                if margins == [0, 0, 0, 0] && (params.bounds.x != 0 || params.bounds.y != 0) {
                    let (eff_anchors, derived) = compute_layer_anchors_and_margins(
                        anchors,
                        mon_bounds,
                        Rect::new(
                            params.bounds.x,
                            params.bounds.y,
                            logical_w as i32,
                            logical_h as i32,
                        ),
                    );
                    anchors = eff_anchors;
                    margins = derived;
                }

                let (global_x, global_y) = layer_global_origin_from_margins(
                    anchors,
                    mon_bounds,
                    margins,
                    logical_w as i32,
                    logical_h as i32,
                );
                let local_x = global_x.saturating_sub(mon_bounds.x);
                let local_y = global_y.saturating_sub(mon_bounds.y);
                let preferred_top_layer = match layer_cfg.layer {
                    Layer::Overlay => Layer::Overlay,
                    _ => Layer::Top,
                };
                let initial_kb = if layer_cfg.keyboard == KeyboardInteractivity::Exclusive {
                    KeyboardInteractivity::None
                } else {
                    layer_cfg.keyboard
                };

                ManagedWindow {
                    id,
                    visible: false,
                    focused: false,
                    ever_mapped: false,
                    needs_renew_on_map: false,
                    bounds: Rect::new(global_x, global_y, logical_w as i32, logical_h as i32),
                    input_region: InputRegion::Full,
                    ignore_mouse_events: false,
                    cursor_shape: CursorShape::Default,
                    surface: ShmSurfaceState::new(logical_w, logical_h, init_scale, refresh_hz),
                    role: WindowRole::Layer(Box::new(LayerWindowState {
                        layer_surface: None,
                        layer: layer_cfg.layer,
                        preferred_top_layer,
                        namespace: layer_cfg.namespace,
                        display_id: resolved_display_id,
                        follow_active_output,
                        output,
                        anchors,
                        exclusive_zone: layer_cfg.exclusive_zone,
                        margins,
                        configured_keyboard: layer_cfg.keyboard,
                        active_keyboard: initial_kb,
                        dragging: false,
                        pending_drag_dx: 0.0,
                        pending_drag_dy: 0.0,
                        drag_pos_f: (f64::from(local_x), f64::from(local_y)),
                        fallback_grab_local: None,
                        fallback_sync_pending: false,
                        drag_gen: 0,
                        latest_pointer_pos: (0.0, 0.0),
                    })),
                }
            } else {
                if self.xdg_shell.is_none() {
                    return Err(WaylandError::Unsupported(
                        "compositor does not support xdg_wm_base".into(),
                    ));
                }
                let target = if let Some(ref fb) = fallback_layer_cfg {
                    resolve_target_output(&entries, fb.display_id, None)
                } else {
                    entries.first()
                };
                let init_scale = target.map(|e| e.display.scale_factor);
                let refresh_hz = target.map_or(60.0, |e| e.display.refresh_hz);
                let (logical_w, logical_h) = if let Some(ref fb) = fallback_layer_cfg {
                    resolve_fallback_toplevel_size(
                        params.bounds,
                        target.map(|e| e.display.bounds),
                        fb.anchors,
                        fb.margins,
                    )
                } else {
                    (
                        params.bounds.width.max(1) as u32,
                        params.bounds.height.max(1) as u32,
                    )
                };
                let frameless =
                    fallback_layer_cfg.is_some() || (params.flags & win_flags::FRAMELESS) != 0;
                let decorations = if frameless {
                    WindowDecorations::RequestClient
                } else {
                    WindowDecorations::RequestServer
                };
                let app_id = if params.app_id.is_empty() {
                    self.app_id.clone()
                } else {
                    params.app_id
                };
                let resizable = (params.flags & win_flags::RESIZABLE) != 0;
                let maximized = (params.flags & win_flags::MAXIMIZED) != 0;
                let fullscreen = (params.flags & win_flags::FULLSCREEN) != 0;

                ManagedWindow {
                    id,
                    visible: false,
                    focused: false,
                    ever_mapped: false,
                    needs_renew_on_map: false,
                    bounds: Rect::new(0, 0, logical_w as i32, logical_h as i32),
                    input_region: InputRegion::Full,
                    ignore_mouse_events: false,
                    cursor_shape: CursorShape::Default,
                    surface: ShmSurfaceState::new(logical_w, logical_h, init_scale, refresh_hz),
                    role: WindowRole::Xdg(Box::new(XdgWindowState {
                        window: None,
                        title: params.title,
                        app_id,
                        parent_window_id: params.parent_window_id,
                        decorations,
                        min_size: params.min_size,
                        max_size: params.max_size,
                        resizable,
                        maximized: false,
                        fullscreen: false,
                        activated: false,
                        requested_maximized: maximized,
                        requested_fullscreen: fullscreen,
                    })),
                }
            }
        };

        self.windows.insert(id, win);
        Ok(id)
    }

    /// Prepare a layer surface for `wl_surface` reconstruction by unmapping
    /// descendant popups in post-order and detaching active IME state.
    pub fn prepare_layer_remap(&mut self, window_id: u64) {
        for child_id in self.collect_descendant_popups_postorder(window_id) {
            self.hide_single_window(child_id);
        }
        self.cleanup_ime_for_window(window_id, false);
    }

    /// Unmap every managed window during runtime teardown, destroying all
    /// `xdg_popup` surfaces in post-order (deepest child first) before parents.
    pub fn unmap_all_windows_ordered(&mut self) {
        for popup_id in self.collect_all_popups_postorder() {
            if let Some(mut w) = self.windows.remove(&popup_id) {
                w.surface.clear_pending_frame();
                w.unmap_surface();
            }
        }
        let rest: Vec<_> = self.windows.drain().map(|(_, w)| w).collect();
        for mut w in rest {
            w.surface.clear_pending_frame();
            w.unmap_surface();
        }
    }

    fn destroy_single_window(&mut self, window_id: u64, emit_closed: bool) {
        self.cleanup_ime_for_window(window_id, true);
        let Some(mut win) = self.windows.remove(&window_id) else {
            return;
        };
        if self.focused_window_id == Some(window_id) {
            self.focused_window_id = None;
        }
        if self.keyboard_focus_window_id == Some(window_id) {
            self.keyboard_focus_window_id = None;
        }
        if self.pointer_window_id == Some(window_id) {
            self.pointer_window_id = None;
            if self.pointer_left_pressed {
                self.pointer_left_pressed = false;
                self.finish_all_layer_drags();
            }
        }
        if self.active_touch.is_some_and(|t| t.window_id == window_id) {
            self.active_touch = None;
        }
        if self
            .current_cursor_shape
            .is_some_and(|(id, _)| id == window_id)
        {
            self.current_cursor_shape = None;
        }
        win.surface.clear_pending_frame();
        win.unmap_surface();
        self.pending_events.retain(|ev| {
            !matches!(
                ev,
                PendingEvent::Window { window_id: id, .. }
                    | PendingEvent::Surface { window_id: id, .. }
                    if *id == window_id
            )
        });
        if emit_closed {
            self.push_event(PendingEvent::Window {
                window_id,
                event: WindowEvent::Closed,
            });
        }
    }

    pub fn destroy_window(&mut self, window_id: u64) -> Result<(), WaylandError> {
        if !self.windows.contains_key(&window_id) {
            return Err(WaylandError::NotFound);
        }
        for child_id in self.collect_descendant_popups_postorder(window_id) {
            self.destroy_single_window(child_id, true);
        }
        self.destroy_single_window(window_id, false);
        let _ = self.conn.flush();
        Ok(())
    }

    pub fn show_window(&mut self, window_id: u64, inactive: bool) -> Result<(), WaylandError> {
        let viewporter = self.viewporter.as_ref().and_then(|g| g.get().ok()).cloned();
        let frac_mgr = self
            .fractional_scale_mgr
            .as_ref()
            .and_then(|g| g.get().ok())
            .cloned();

        let parent_id = self
            .windows
            .get(&window_id)
            .and_then(|win| match &win.role {
                WindowRole::Xdg(x) => x.parent_window_id,
                WindowRole::Popup(p) => p.flyout.parent_window_id,
                WindowRole::Layer(_) => None,
            });
        let parent_xdg = parent_id.and_then(|pid| {
            self.windows.get(&pid).and_then(|pw| match &pw.role {
                WindowRole::Xdg(px) => px.window.clone(),
                WindowRole::Layer(_) | WindowRole::Popup(_) => None,
            })
        });
        let (popup_parent, needs_popup_grab) = match self.windows.get(&window_id).map(|w| &w.role) {
            Some(WindowRole::Popup(p)) if p.popup.is_none() => {
                let pid = p
                    .flyout
                    .parent_window_id
                    .ok_or_else(|| WaylandError::InvalidArg("popup missing parent".into()))?;
                let resolved = resolve_popup_parent(self, pid).ok_or_else(|| {
                    WaylandError::Unsupported("flyout parent window is not mapped".into())
                })?;
                (Some(resolved), p.flyout.popover)
            }
            _ => (None, false),
        };
        let popup_grab = if needs_popup_grab {
            self.take_fresh_popup_grab()
        } else {
            None
        };

        let was_visible;
        {
            let Some(win) = self.windows.get_mut(&window_id) else {
                return Err(WaylandError::NotFound);
            };
            was_visible = win.visible;

            match &mut win.role {
                WindowRole::Layer(l) => {
                    let target_kb = if inactive {
                        KeyboardInteractivity::None
                    } else {
                        l.configured_keyboard
                    };
                    let kb_changed = l.active_keyboard != target_kb;
                    l.active_keyboard = target_kb;
                    if l.layer_surface.is_none() {
                        let Some(layer_shell) = self.layer_shell.as_ref() else {
                            return Err(WaylandError::Unsupported(
                                "layer shell unavailable".into(),
                            ));
                        };
                        win.map_layer_surface(
                            &self.compositor_state,
                            layer_shell,
                            &self.shm,
                            viewporter.as_ref(),
                            frac_mgr.as_ref(),
                            &self.qh,
                        )?;
                    } else if kb_changed && let Some(ls) = &l.layer_surface {
                        ls.set_keyboard_interactivity(to_wlr_keyboard(target_kb));
                        ls.commit();
                    }
                }
                WindowRole::Xdg(x) => {
                    if x.window.is_none() {
                        let Some(xdg_shell) = self.xdg_shell.as_ref() else {
                            return Err(WaylandError::Unsupported("xdg shell unavailable".into()));
                        };
                        win.map_xdg_surface(
                            &self.compositor_state,
                            xdg_shell,
                            &self.shm,
                            viewporter.as_ref(),
                            frac_mgr.as_ref(),
                            &self.qh,
                        )?;
                        if let Some(parent) = parent_xdg.as_ref()
                            && let WindowRole::Xdg(x) = &win.role
                            && let Some(child) = &x.window
                        {
                            child.set_parent(Some(parent));
                            child.commit();
                        }
                    }
                }
                WindowRole::Popup(p) => {
                    if p.popup.is_none() {
                        let Some(xdg_shell) = self.xdg_shell.as_ref() else {
                            return Err(WaylandError::Unsupported("xdg shell unavailable".into()));
                        };
                        let Some(parent) = popup_parent.as_ref() else {
                            return Err(WaylandError::Unsupported(
                                "flyout parent window is not mapped".into(),
                            ));
                        };
                        win.map_popup_surface(
                            &self.compositor_state,
                            xdg_shell,
                            &self.shm,
                            viewporter.as_ref(),
                            frac_mgr.as_ref(),
                            parent,
                            popup_grab.as_ref().map(|(s, ser)| (s, *ser)),
                            &self.qh,
                        )?;
                    }
                }
            }

            win.visible = true;
            win.surface.occluded = false;

            if !inactive
                && let Some(token) = self.activation_token.take()
                && let Some(activation) = self.activation_state.as_ref().and_then(|g| g.get().ok())
                && let Some(wl_surf) = win.wl_surface()
            {
                activation.activate(token, wl_surf);
            }

            if let Some(wl_surf) = win.wl_surface().cloned() {
                win.surface
                    .flush_pending_frame(&wl_surf, &self.shm, &self.qh);
            }
        }

        if !was_visible {
            self.push_event(PendingEvent::Surface {
                window_id,
                event: SurfaceEventData::Shown,
            });
        }
        let _ = self.conn.flush();
        Ok(())
    }

    fn hide_single_window(&mut self, window_id: u64) {
        self.cleanup_ime_for_window(window_id, false);
        if self.active_touch.is_some_and(|t| t.window_id == window_id)
            && let Some(ev) = step_touch_cancel(&mut self.active_touch, self.modifiers)
        {
            self.push_event(ev);
        }
        if self.pointer_window_id == Some(window_id) {
            if self.pointer_left_pressed {
                let (x, y) = self.last_pointer_pos;
                self.pointer_left_pressed = false;
                self.finish_all_layer_drags();
                self.push_event(PendingEvent::Surface {
                    window_id,
                    event: SurfaceEventData::PointerCancel {
                        x,
                        y,
                        mods: self.modifiers,
                        pointer_kind: PointerKind::Mouse,
                        time_seconds: 0.0,
                    },
                });
            }
            self.pointer_window_id = None;
        }
        if self.focused_window_id == Some(window_id) {
            self.focused_window_id = None;
        }
        if self.keyboard_focus_window_id == Some(window_id) {
            self.keyboard_focus_window_id = None;
        }
        if self
            .current_cursor_shape
            .is_some_and(|(id, _)| id == window_id)
        {
            self.current_cursor_shape = None;
        }
        let Some(win) = self.windows.get_mut(&window_id) else {
            return;
        };
        let was_visible = win.visible;
        let was_focused = win.focused;
        win.visible = false;
        win.focused = false;
        win.surface.occluded = true;
        win.surface.clear_pending_frame();
        win.unmap_surface();
        if was_focused {
            self.push_event(PendingEvent::Window {
                window_id,
                event: WindowEvent::Blurred,
            });
            self.push_event(PendingEvent::Surface {
                window_id,
                event: SurfaceEventData::Blur,
            });
        }
        if was_visible {
            self.push_event(PendingEvent::Surface {
                window_id,
                event: SurfaceEventData::Hidden,
            });
        }
    }

    pub fn hide_window(&mut self, window_id: u64) -> Result<(), WaylandError> {
        if !self.windows.contains_key(&window_id) {
            return Err(WaylandError::NotFound);
        }
        for child_id in self.collect_descendant_popups_postorder(window_id) {
            self.hide_single_window(child_id);
        }
        self.hide_single_window(window_id);
        let _ = self.conn.flush();
        Ok(())
    }

    pub fn request_close_window(&mut self, window_id: u64) -> Result<(), WaylandError> {
        if !self.windows.contains_key(&window_id) {
            return Err(WaylandError::NotFound);
        }
        self.push_event(PendingEvent::Window {
            window_id,
            event: WindowEvent::ShouldClose,
        });
        Ok(())
    }

    pub fn close_window_confirmed(&mut self, window_id: u64) {
        if self.destroy_window(window_id).is_ok() {
            self.push_event(PendingEvent::Window {
                window_id,
                event: WindowEvent::Closed,
            });
        }
    }
}

#[cfg(test)]
#[path = "window_tests.rs"]
mod tests;
