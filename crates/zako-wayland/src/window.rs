//! Window lifecycle and `zwlr_layer_shell_v1` / `xdg_toplevel` surface mapping.

use smithay_client_toolkit::{
    compositor::{CompositorState, Region},
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity as WlrKeyboard, Layer as WlrLayer, LayerShell,
            LayerSurface,
        },
        xdg::{
            XdgShell,
            window::{Window as XdgWindow, WindowDecorations},
        },
    },
    shm::Shm,
};
use wayland_client::{
    QueueHandle,
    protocol::{wl_output, wl_surface},
};
use wayland_protocols::wp::{
    fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    viewporter::client::wp_viewporter::WpViewporter,
};
use zako_core::{CursorShape, InputRegion, KeyboardInteractivity, Layer, Rect, Size};

use crate::{
    PendingEvent, SurfaceEventData, WaylandError, WindowCreateParams, WindowEvent, anchor_flags,
    layer_geometry::{compute_layer_anchors_and_margins, layer_global_origin_from_margins},
    output::{collect_output_entries, resolve_target_output},
    state::WaylandState,
    surface::ShmSurfaceState,
    win_flags,
};

pub fn to_wlr_layer(layer: Layer) -> WlrLayer {
    match layer {
        Layer::Background => WlrLayer::Background,
        Layer::Bottom => WlrLayer::Bottom,
        Layer::Top => WlrLayer::Top,
        Layer::Overlay => WlrLayer::Overlay,
    }
}

pub fn to_wlr_keyboard(kb: KeyboardInteractivity) -> WlrKeyboard {
    match kb {
        KeyboardInteractivity::None => WlrKeyboard::None,
        KeyboardInteractivity::Exclusive => WlrKeyboard::Exclusive,
        KeyboardInteractivity::OnDemand => WlrKeyboard::OnDemand,
    }
}

pub fn to_wlr_anchors(bits: u32) -> Anchor {
    let mut a = Anchor::empty();
    if (bits & anchor_flags::TOP) != 0 {
        a |= Anchor::TOP;
    }
    if (bits & anchor_flags::BOTTOM) != 0 {
        a |= Anchor::BOTTOM;
    }
    if (bits & anchor_flags::LEFT) != 0 {
        a |= Anchor::LEFT;
    }
    if (bits & anchor_flags::RIGHT) != 0 {
        a |= Anchor::RIGHT;
    }
    a
}

/// Role-specific state for a `zwlr_layer_shell_v1` window.
pub struct LayerWindowState {
    pub layer_surface: Option<LayerSurface>,
    pub layer: Layer,
    pub preferred_top_layer: Layer,
    pub namespace: String,
    pub display_id: Option<i64>,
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
}

pub enum WindowRole {
    Layer(Box<LayerWindowState>),
    Xdg(Box<XdgWindowState>),
}

/// A managed Wayland window (either `zwlr_layer_shell_v1` or `xdg_toplevel`).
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
    pub surface: ShmSurfaceState,
    pub role: WindowRole,
}

impl ManagedWindow {
    pub fn wl_surface(&self) -> Option<&wl_surface::WlSurface> {
        match &self.role {
            WindowRole::Layer(l) => l.layer_surface.as_ref().map(WaylandSurface::wl_surface),
            WindowRole::Xdg(x) => x.window.as_ref().map(WaylandSurface::wl_surface),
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
            }
            WindowRole::Xdg(x) => {
                x.window = None;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn map_layer_surface(
        &mut self,
        compositor: &CompositorState,
        layer_shell: &LayerShell,
        shm: &Shm,
        viewporter: Option<&WpViewporter>,
        fractional_scale_mgr: Option<&WpFractionalScaleManagerV1>,
        qh: &QueueHandle<WaylandState>,
    ) -> Result<(), WaylandError> {
        let WindowRole::Layer(l) = &mut self.role else {
            return Err(WaylandError::Unsupported("not a layer window".into()));
        };
        self.surface.detach_protocols();
        l.layer_surface = None;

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
        if self.ever_mapped {
            self.needs_renew_on_map = true;
        } else {
            self.ever_mapped = true;
        }

        let ns = if l.namespace.is_empty() {
            None
        } else {
            Some(l.namespace.as_str())
        };
        let layer_surf = layer_shell.create_layer_surface(
            qh,
            wl_surface,
            to_wlr_layer(l.layer),
            ns,
            l.output.as_ref(),
        );
        layer_surf.set_anchor(to_wlr_anchors(l.anchors));
        layer_surf.set_exclusive_zone(l.exclusive_zone);
        layer_surf.set_margin(l.margins[0], l.margins[1], l.margins[2], l.margins[3]);
        let req_w = self.bounds.width.max(0) as u32;
        let req_h = self.bounds.height.max(0) as u32;
        layer_surf.set_size(req_w, req_h);
        layer_surf.set_keyboard_interactivity(to_wlr_keyboard(l.active_keyboard));

        l.layer_surface = Some(layer_surf);
        self.apply_input_region(compositor);
        if let WindowRole::Layer(l) = &self.role
            && let Some(ls) = &l.layer_surface
        {
            ls.commit();
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn map_xdg_surface(
        &mut self,
        compositor: &CompositorState,
        xdg_shell: &XdgShell,
        shm: &Shm,
        viewporter: Option<&WpViewporter>,
        fractional_scale_mgr: Option<&WpFractionalScaleManagerV1>,
        qh: &QueueHandle<WaylandState>,
    ) -> Result<(), WaylandError> {
        let WindowRole::Xdg(x) = &mut self.role else {
            return Err(WaylandError::Unsupported("not an xdg window".into()));
        };
        self.surface.detach_protocols();
        x.window = None;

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
        if self.ever_mapped {
            self.needs_renew_on_map = true;
        } else {
            self.ever_mapped = true;
        }

        let win = xdg_shell.create_window(wl_surface, x.decorations, qh);
        if !x.title.is_empty() {
            win.set_title(&x.title);
        }
        if !x.app_id.is_empty() {
            win.set_app_id(&x.app_id);
        }
        apply_xdg_size_hints(&win, x.min_size, x.max_size, x.resizable, self.bounds);
        if x.maximized {
            win.set_maximized();
        }
        if x.fullscreen {
            win.set_fullscreen(None);
        }
        x.window = Some(win);
        self.apply_input_region(compositor);
        if let WindowRole::Xdg(x) = &self.role
            && let Some(w) = &x.window
        {
            w.commit();
        }
        Ok(())
    }
}

pub fn apply_xdg_size_hints(
    win: &XdgWindow,
    min_size: Size,
    max_size: Size,
    resizable: bool,
    bounds: Rect,
) {
    if !resizable && bounds.width > 0 && bounds.height > 0 {
        let sz = (bounds.width as u32, bounds.height as u32);
        win.set_min_size(Some(sz));
        win.set_max_size(Some(sz));
    } else {
        let min = (min_size.width > 0 || min_size.height > 0)
            .then_some((min_size.width, min_size.height));
        let max = (max_size.width > 0 || max_size.height > 0)
            .then_some((max_size.width, max_size.height));
        win.set_min_size(min);
        win.set_max_size(max);
    }
}

impl WaylandState {
    pub fn create_window(&mut self, params: WindowCreateParams) -> Result<u64, WaylandError> {
        let entries = collect_output_entries(&self.output_state);
        let id = self.next_window_id;
        self.next_window_id = self.next_window_id.saturating_add(1);

        let win = if let Some(layer_cfg) = params.layer {
            if self.layer_shell.is_none() {
                return Err(WaylandError::Unsupported(
                    "compositor does not support zwlr_layer_shell_v1".into(),
                ));
            }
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
            let output = target.map(|e| e.output.clone());
            let resolved_display_id = target.map(|e| e.display.id).or(layer_cfg.display_id);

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
                    Rect::new(params.bounds.x, params.bounds.y, logical_w as i32, logical_h as i32),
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
            let target = entries.first();
            let init_scale = target.map(|e| e.display.scale_factor);
            let refresh_hz = target.map_or(60.0, |e| e.display.refresh_hz);
            let logical_w = params.bounds.width.max(1) as u32;
            let logical_h = params.bounds.height.max(1) as u32;
            let frameless = (params.flags & win_flags::FRAMELESS) != 0;
            let decorations = if frameless {
                WindowDecorations::None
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
                    maximized,
                    fullscreen,
                })),
            }
        };

        self.windows.insert(id, win);
        Ok(id)
    }

    pub fn destroy_window(&mut self, window_id: u64) -> Result<(), WaylandError> {
        let Some(mut win) = self.windows.remove(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        if self.focused_window_id == Some(window_id) {
            self.focused_window_id = None;
        }
        if self.pointer_window_id == Some(window_id) {
            self.pointer_window_id = None;
        }
        if self.current_cursor_shape.is_some_and(|(id, _)| id == window_id) {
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

        let parent_id = self.windows.get(&window_id).and_then(|win| match &win.role {
            WindowRole::Xdg(x) => x.parent_window_id,
            WindowRole::Layer(_) => None,
        });
        let parent_xdg = parent_id.and_then(|pid| {
            self.windows.get(&pid).and_then(|pw| match &pw.role {
                WindowRole::Xdg(px) => px.window.clone(),
                WindowRole::Layer(_) => None,
            })
        });

        let was_visible;
        {
            let Some(win) = self.windows.get_mut(&window_id) else {
                return Err(WaylandError::NotFound);
            };
            was_visible = win.visible;
            win.visible = true;
            win.surface.occluded = false;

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
                            return Err(WaylandError::Unsupported("layer shell unavailable".into()));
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
            }

            if !inactive
                && let Some(token) = self.activation_token.take()
                && let Some(activation) = &self.activation_state
                && let Some(wl_surf) = win.wl_surface()
            {
                activation.activate::<Self>(wl_surf, token);
            }

            if let Some(wl_surf) = win.wl_surface().cloned() {
                win.surface.flush_pending_frame(&wl_surf, &self.shm, &self.qh);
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

    pub fn hide_window(&mut self, window_id: u64) -> Result<(), WaylandError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        let was_visible = win.visible;
        let was_focused = win.focused;
        win.visible = false;
        win.focused = false;
        win.surface.occluded = true;
        if self.focused_window_id == Some(window_id) {
            self.focused_window_id = None;
        }
        if self.pointer_window_id == Some(window_id) {
            self.pointer_window_id = None;
        }
        if self.current_cursor_shape.is_some_and(|(id, _)| id == window_id) {
            self.current_cursor_shape = None;
        }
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
