//! Wayland role-surface mapping helpers for `zwlr_layer_shell_v1` and `xdg_toplevel`.

use smithay_client_toolkit::{
    compositor::CompositorState,
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity as WlrKeyboard, Layer as WlrLayer, LayerShell},
        xdg::{XdgShell, window::Window as XdgWindow},
    },
    shm::Shm,
};
use wayland_client::QueueHandle;
use wayland_protocols::wp::{
    fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    viewporter::client::wp_viewporter::WpViewporter,
};
use zako_core::{KeyboardInteractivity, Layer, Rect, Size};

use crate::{
    WaylandError, anchor_flags,
    state::WaylandState,
    window::{ManagedWindow, WindowRole},
};

/// Resolution outcome for creating a `LayerCreateParams` window on Wayland.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LayerWindowResolution {
    LayerShell,
    FallbackFramelessToplevel,
}

/// Pure policy deciding whether a layer window uses `zwlr_layer_shell_v1`,
/// degrades to a frameless `xdg_toplevel`, or returns `Unsupported`.
pub(crate) fn resolve_layer_window_role(
    has_layer_shell: bool,
    has_xdg_shell: bool,
    fallback_toplevel: bool,
) -> Result<LayerWindowResolution, WaylandError> {
    if has_layer_shell {
        return Ok(LayerWindowResolution::LayerShell);
    }
    if !fallback_toplevel {
        return Err(WaylandError::Unsupported(
            "compositor does not support zwlr_layer_shell_v1".into(),
        ));
    }
    if has_xdg_shell {
        Ok(LayerWindowResolution::FallbackFramelessToplevel)
    } else {
        Err(WaylandError::Unsupported(
            "compositor supports neither zwlr_layer_shell_v1 nor xdg_wm_base".into(),
        ))
    }
}

/// Default fallback logical dimensions when a stretched `LayerCreateParams`
/// window (`bounds.width <= 0 || bounds.height <= 0`) degrades to an `xdg_toplevel`.
pub(crate) const DEFAULT_FALLBACK_TOPLEVEL_WIDTH: u32 = 640;
pub(crate) const DEFAULT_FALLBACK_TOPLEVEL_HEIGHT: u32 = 480;

/// Compute sensible non-1x1 fallback `xdg_toplevel` dimensions when
/// `fallback_toplevel == true` and the caller passed non-positive bounds
/// (common for stretched `zwlr_layer_shell_v1` panels/launchers).
pub(crate) fn resolve_fallback_toplevel_size(
    bounds: Rect,
    mon_bounds: Option<Rect>,
    anchors: u32,
    margins: [i32; 4],
) -> (u32, u32) {
    let stretch_x = (anchors & (anchor_flags::LEFT | anchor_flags::RIGHT))
        == (anchor_flags::LEFT | anchor_flags::RIGHT);
    let stretch_y = (anchors & (anchor_flags::TOP | anchor_flags::BOTTOM))
        == (anchor_flags::TOP | anchor_flags::BOTTOM);

    let width = if bounds.width > 0 {
        bounds.width as u32
    } else if stretch_x {
        mon_bounds.map_or(DEFAULT_FALLBACK_TOPLEVEL_WIDTH, |m| {
            m.width
                .saturating_sub(margins[3])
                .saturating_sub(margins[1])
                .max(1) as u32
        })
    } else {
        mon_bounds.map_or(DEFAULT_FALLBACK_TOPLEVEL_WIDTH, |m| {
            m.width.min(DEFAULT_FALLBACK_TOPLEVEL_WIDTH as i32).max(1) as u32
        })
    };

    let height = if bounds.height > 0 {
        bounds.height as u32
    } else if stretch_y {
        mon_bounds.map_or(DEFAULT_FALLBACK_TOPLEVEL_HEIGHT, |m| {
            m.height
                .saturating_sub(margins[0])
                .saturating_sub(margins[2])
                .max(1) as u32
        })
    } else {
        mon_bounds.map_or(DEFAULT_FALLBACK_TOPLEVEL_HEIGHT, |m| {
            m.height.min(DEFAULT_FALLBACK_TOPLEVEL_HEIGHT as i32).max(1) as u32
        })
    };

    (width.max(1), height.max(1))
}

impl WaylandState {
    pub fn set_layer_keyboard_interactivity(
        &mut self,
        window_id: u64,
        mode: KeyboardInteractivity,
    ) -> Result<(), WaylandError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(WaylandError::NotFound);
        };
        match &mut win.role {
            WindowRole::Layer(l) => {
                l.configured_keyboard = mode;
                l.active_keyboard = mode;
                if let Some(ls) = &l.layer_surface {
                    ls.set_keyboard_interactivity(to_wlr_keyboard(mode));
                    ls.commit();
                    let _ = self.conn.flush();
                }
                Ok(())
            }
            WindowRole::Xdg(_) | WindowRole::Popup(_) => Err(WaylandError::Unsupported(
                "set_layer_keyboard_interactivity is only supported on layer windows".into(),
            )),
        }
    }
}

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

impl ManagedWindow {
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
        if x.requested_maximized {
            win.set_maximized();
        }
        if x.requested_fullscreen {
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
