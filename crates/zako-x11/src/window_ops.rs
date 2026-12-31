//! X11 window creation, mapping/unmapping lifecycle, title, bounds, and ICCCM size hints.

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConfigureWindowAux, ConnectionExt as _, CreateGCAux, CreateWindowAux,
    EventMask, InputFocus, PropMode, StackMode, UNMAP_NOTIFY_EVENT, UnmapNotifyEvent, Window,
    WindowClass,
};
use x11rb::wrapper::ConnectionExt as _;
use zako_core::{InputRegion, Layer, Rect, Size};
use zako_desktop::{
    PendingEvent, RuntimeError, SurfaceEventData, WindowCreateParams, WindowEvent, win_flags,
};

use crate::atoms::{MOTIF_HINTS_DECORATED, MOTIF_HINTS_FRAMELESS, NET_WM_DESKTOP_ALL};
use crate::display::logical_to_px;
use crate::dnd::XdndState;
use crate::event_loop::X11State;
use crate::surface::X11SurfaceState;
use crate::window::{
    X11ManagedWindow, X11WindowKind, compute_flyout_x11_bounds, compute_layer_x11_bounds,
    resolve_flyout_work_area, resolve_target_work_area,
};

const WM_SIZE_HINTS_US_POSITION: u32 = 1 << 0;
const WM_SIZE_HINTS_P_POSITION: u32 = 1 << 2;
const WM_SIZE_HINTS_P_MIN_SIZE: u32 = 1 << 4;
const WM_SIZE_HINTS_P_MAX_SIZE: u32 = 1 << 5;

impl X11State {
    pub fn create_window(&mut self, params: WindowCreateParams) -> Result<u64, RuntimeError> {
        let scale = self.scale_factor;
        let primary_refresh = self
            .displays
            .first()
            .map(|d| d.refresh_hz)
            .unwrap_or(60.0);

        let (kind, logical_bounds, override_redirect, parent_id, has_explicit_position) =
            if let Some(layer) = params.layer {
                let wa = resolve_target_work_area(&self.displays, layer.display_id);
                let bounds = compute_layer_x11_bounds(&layer, wa, params.bounds);
                (X11WindowKind::Layer(layer), bounds, false, None, true)
            } else if let Some(flyout) = params.flyout {
                let parent_id = flyout.parent_window_id;
                let parent_bounds = if let Some(pid) = parent_id {
                    let Some(parent) = self.windows.get(&pid) else {
                        return Err(RuntimeError::NotFound);
                    };
                    Some(parent.bounds)
                } else {
                    None
                };
                let wa = resolve_flyout_work_area(&self.displays, &flyout, parent_bounds);
                let bounds = compute_flyout_x11_bounds(&flyout, parent_bounds, wa, params.bounds);
                (X11WindowKind::Flyout(flyout), bounds, true, parent_id, true)
            } else {
                let w = params.bounds.width.max(1);
                let h = params.bounds.height.max(1);
                let centered = (params.flags & win_flags::CENTER) != 0;
                let (x, y) = if centered {
                    let wa = resolve_target_work_area(&self.displays, None);
                    (wa.x + (wa.width - w) / 2, wa.y + (wa.height - h) / 2)
                } else {
                    (params.bounds.x, params.bounds.y)
                };
                let explicit_pos = centered || params.bounds.x != 0 || params.bounds.y != 0;
                (
                    X11WindowKind::Toplevel,
                    Rect::new(x, y, w, h),
                    false,
                    params.parent_window_id,
                    explicit_pos,
                )
            };

        let px_x_i32 = logical_to_px(logical_bounds.x, scale);
        let px_y_i32 = logical_to_px(logical_bounds.y, scale);
        let px_x = px_x_i32.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        let px_y = px_y_i32.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        let px_w = logical_to_px(logical_bounds.width, scale).clamp(1, i32::from(u16::MAX)) as u16;
        let px_h = logical_to_px(logical_bounds.height, scale).clamp(1, i32::from(u16::MAX)) as u16;

        let xid = self
            .conn
            .generate_id()
            .map_err(|e| RuntimeError::Backend(format!("X11 generate_id failed: {e}")))?;

        let event_mask = EventMask::EXPOSURE
            | EventMask::STRUCTURE_NOTIFY
            | EventMask::PROPERTY_CHANGE
            | EventMask::VISIBILITY_CHANGE
            | EventMask::FOCUS_CHANGE
            | EventMask::KEY_PRESS
            | EventMask::KEY_RELEASE
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION
            | EventMask::ENTER_WINDOW
            | EventMask::LEAVE_WINDOW;

        let attrs = CreateWindowAux::new()
            .background_pixel(0)
            .border_pixel(0)
            .colormap(self.visual.colormap)
            .override_redirect(u32::from(override_redirect))
            .event_mask(event_mask);

        self.conn
            .create_window(
                self.visual.depth,
                xid,
                self.root,
                px_x,
                px_y,
                px_w,
                px_h,
                0,
                WindowClass::INPUT_OUTPUT,
                self.visual.visual_id,
                &attrs,
            )
            .map_err(|e| RuntimeError::Backend(format!("X11 create_window failed: {e}")))?;

        let gc = match self.conn.generate_id() {
            Ok(id) => id,
            Err(e) => {
                let _ = self.conn.destroy_window(xid);
                return Err(RuntimeError::Backend(format!(
                    "X11 generate_id(GC) failed: {e}"
                )));
            }
        };
        if let Err(e) = self
            .conn
            .create_gc(gc, xid, &CreateGCAux::new().graphics_exposures(0))
        {
            let _ = self.conn.destroy_window(xid);
            return Err(RuntimeError::Backend(format!("X11 create_gc failed: {e}")));
        }

        // Set WM_PROTOCOLS (WM_DELETE_WINDOW + _NET_WM_PING)
        let protocols = [self.atoms.WM_DELETE_WINDOW, self.atoms._NET_WM_PING];
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            xid,
            self.atoms.WM_PROTOCOLS,
            self.atoms.ATOM,
            &protocols,
        );

        // Set _NET_WM_PID
        let pid = std::process::id();
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            xid,
            self.atoms._NET_WM_PID,
            self.atoms.CARDINAL,
            &[pid],
        );

        // Set WM_CLASS (instance\0class\0)
        let class_name = if params.app_id.is_empty() {
            self.app_id.as_str()
        } else {
            params.app_id.as_str()
        };
        let wm_class = format!("{class_name}\0{class_name}\0");
        let _ = self.conn.change_property8(
            PropMode::REPLACE,
            xid,
            self.atoms.WM_CLASS,
            self.atoms.STRING,
            wm_class.as_bytes(),
        );

        // Set initial title
        self.write_title_properties(xid, &params.title);

        let is_layer = matches!(kind, X11WindowKind::Layer(_));
        let is_flyout = matches!(kind, X11WindowKind::Flyout(_));
        let frameless = (params.flags & win_flags::FRAMELESS) != 0 || is_layer || is_flyout;
        let always_on_top = (params.flags & win_flags::ALWAYS_ON_TOP) != 0
            || matches!(
                &kind,
                X11WindowKind::Layer(l) if matches!(l.layer, Layer::Top | Layer::Overlay)
            );
        let skip_taskbar = (params.flags & win_flags::SKIP_TASKBAR) != 0 || is_layer || is_flyout;
        let sticky_desktop = (params.flags & win_flags::VISIBLE_ON_ALL_WORKSPACES) != 0 || is_layer;
        let maximized = (params.flags & win_flags::MAXIMIZED) != 0 && !is_layer && !is_flyout;
        let fullscreen = (params.flags & win_flags::FULLSCREEN) != 0 && !is_layer && !is_flyout;
        let resizable = (params.flags & win_flags::RESIZABLE) != 0 && !is_layer && !is_flyout;
        let focusable = match &kind {
            X11WindowKind::Flyout(f) => f.focusable,
            X11WindowKind::Layer(l) => !matches!(l.keyboard, zako_core::KeyboardInteractivity::None),
            X11WindowKind::Toplevel => {
                params.flags == 0 || (params.flags & win_flags::FOCUSABLE) != 0
            }
        };

        // Window type
        let win_type = match &kind {
            X11WindowKind::Flyout(_) => self.atoms._NET_WM_WINDOW_TYPE_POPUP_MENU,
            X11WindowKind::Layer(l) => match l.layer {
                Layer::Background => self.atoms._NET_WM_WINDOW_TYPE_DESKTOP,
                Layer::Bottom => self.atoms._NET_WM_WINDOW_TYPE_UTILITY,
                Layer::Top | Layer::Overlay => self.atoms._NET_WM_WINDOW_TYPE_UTILITY,
            },
            X11WindowKind::Toplevel => self.atoms._NET_WM_WINDOW_TYPE_NORMAL,
        };
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            xid,
            self.atoms._NET_WM_WINDOW_TYPE,
            self.atoms.ATOM,
            &[win_type],
        );

        // Motif frameless hints
        let motif = if frameless {
            MOTIF_HINTS_FRAMELESS
        } else {
            MOTIF_HINTS_DECORATED
        };
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            xid,
            self.atoms._MOTIF_WM_HINTS,
            self.atoms._MOTIF_WM_HINTS,
            &motif,
        );

        // Initial _NET_WM_STATE atoms
        let mut initial_states: Vec<Atom> = Vec::new();
        if always_on_top {
            initial_states.push(self.atoms._NET_WM_STATE_ABOVE);
        }
        if matches!(
            &kind,
            X11WindowKind::Layer(l) if matches!(l.layer, Layer::Background | Layer::Bottom)
        ) {
            initial_states.push(self.atoms._NET_WM_STATE_BELOW);
        }
        if skip_taskbar {
            initial_states.push(self.atoms._NET_WM_STATE_SKIP_TASKBAR);
            initial_states.push(self.atoms._NET_WM_STATE_SKIP_PAGER);
        }
        if maximized {
            initial_states.push(self.atoms._NET_WM_STATE_MAXIMIZED_HORZ);
            initial_states.push(self.atoms._NET_WM_STATE_MAXIMIZED_VERT);
        }
        if fullscreen {
            initial_states.push(self.atoms._NET_WM_STATE_FULLSCREEN);
        }
        if (params.flags & win_flags::MODAL) != 0 {
            initial_states.push(self.atoms._NET_WM_STATE_MODAL);
        }
        if !initial_states.is_empty() {
            let _ = self.conn.change_property32(
                PropMode::REPLACE,
                xid,
                self.atoms._NET_WM_STATE,
                self.atoms.ATOM,
                &initial_states,
            );
        }

        // Sticky across all workspaces for layer-shell or VISIBLE_ON_ALL_WORKSPACES
        if sticky_desktop {
            let _ = self.conn.change_property32(
                PropMode::REPLACE,
                xid,
                self.atoms._NET_WM_DESKTOP,
                self.atoms.CARDINAL,
                &[NET_WM_DESKTOP_ALL],
            );
        }

        // Transient parent if specified
        if let Some(pid) = parent_id
            && let Some(parent_xid) = self.windows.get(&pid).map(|w| w.xid)
        {
            let _ = self.conn.change_property32(
                PropMode::REPLACE,
                xid,
                AtomEnum::WM_TRANSIENT_FOR,
                AtomEnum::WINDOW,
                &[parent_xid],
            );
        }

        // WM_HINTS input flag for non-focusable windows
        if !focusable {
            let hints: [u32; 9] = [1, 0, 0, 0, 0, 0, 0, 0, 0]; // InputHint = 1, input = False
            let _ = self.conn.change_property32(
                PropMode::REPLACE,
                xid,
                AtomEnum::WM_HINTS,
                AtomEnum::WM_HINTS,
                &hints,
            );
        }

        // Advertise Xdnd v5 on non-flyout windows
        if !is_flyout {
            XdndState::mark_window_aware(&*self.conn, &self.atoms, xid);
        }

        let window_id = self.next_window_id;
        self.next_window_id = self.next_window_id.saturating_add(1);

        let surface = X11SurfaceState::new(
            gc,
            self.visual.depth,
            logical_bounds.width,
            logical_bounds.height,
            scale,
            primary_refresh,
            self.has_mit_shm,
        );

        let win = X11ManagedWindow {
            window_id,
            xid,
            kind,
            flags: params.flags,
            title: params.title,
            bounds: logical_bounds,
            root_origin_px: (px_x_i32, px_y_i32),
            has_explicit_position,
            min_size: params.min_size,
            max_size: params.max_size,
            resizable,
            focusable,
            visible: false,
            focused: false,
            maximized,
            fullscreen,
            always_on_top,
            skip_taskbar,
            opacity: None,
            ignore_mouse_events: false,
            input_region: InputRegion::Full,
            cursor_shape: zako_core::CursorShape::Default,
            parent_window_id: parent_id,
            child_popups: Vec::new(),
            surface,
            text_input: None,
            override_redirect,
        };

        self.apply_size_hints_raw(
            xid,
            logical_bounds,
            win.min_size,
            win.max_size,
            win.resizable,
            win.has_explicit_position,
        );

        self.xid_to_window.insert(xid, window_id);
        self.windows.insert(window_id, win);

        if is_flyout
            && let Some(pid) = parent_id
            && let Some(parent) = self.windows.get_mut(&pid)
        {
            parent.child_popups.push(window_id);
        }

        let _ = self.conn.flush();
        Ok(window_id)
    }

    pub fn destroy_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        if !self.windows.contains_key(&window_id) {
            return Err(RuntimeError::NotFound);
        }
        self.destroy_window_recursive(window_id);
        let _ = self.conn.flush();
        Ok(())
    }

    fn destroy_window_recursive(&mut self, window_id: u64) {
        let children: Vec<u64> = self
            .windows
            .get(&window_id)
            .map(|w| w.child_popups.clone())
            .unwrap_or_default();
        for child_id in children {
            self.destroy_window_recursive(child_id);
            self.push_event(PendingEvent::Window {
                window_id: child_id,
                event: WindowEvent::Closed,
            });
        }

        if let Some(mut win) = self.windows.remove(&window_id) {
            if let Some(pid) = win.parent_window_id
                && let Some(parent) = self.windows.get_mut(&pid)
            {
                parent.child_popups.retain(|&id| id != window_id);
            }
            if self.focused_window_id == Some(window_id) {
                self.focused_window_id = None;
                self.deactivate_ime();
            }
            if self.pointer_window_id == Some(window_id) {
                self.pointer_window_id = None;
            }
            self.xid_to_window.remove(&win.xid);
            win.surface.destroy(&*self.conn);
            let _ = self.conn.destroy_window(win.xid);
        }
    }

    pub fn show_window(&mut self, window_id: u64, inactive: bool) -> Result<(), RuntimeError> {
        // Recompute flyout position against parent's latest bounds & monitor work area.
        let refreshed_flyout_bounds = self.windows.get(&window_id).and_then(|win| {
            if let X11WindowKind::Flyout(ref flyout) = win.kind {
                let parent_bounds = win
                    .parent_window_id
                    .and_then(|pid| self.windows.get(&pid))
                    .map(|p| p.bounds);
                let wa = resolve_flyout_work_area(&self.displays, flyout, parent_bounds);
                Some(compute_flyout_x11_bounds(
                    flyout,
                    parent_bounds,
                    wa,
                    win.bounds,
                ))
            } else {
                None
            }
        });

        let (xid, bounds, already_visible, focusable, override_redirect, explicit_pos) = {
            let Some(win) = self.windows.get_mut(&window_id) else {
                return Err(RuntimeError::NotFound);
            };
            if let Some(new_b) = refreshed_flyout_bounds {
                win.bounds = new_b;
                win.surface.logical_width = f64::from(new_b.width);
                win.surface.logical_height = f64::from(new_b.height);
                win.root_origin_px = (
                    logical_to_px(new_b.x, self.scale_factor),
                    logical_to_px(new_b.y, self.scale_factor),
                );
            }
            let was_vis = win.visible;
            win.visible = true;
            (
                win.xid,
                win.bounds,
                was_vis,
                win.focusable,
                win.override_redirect,
                win.has_explicit_position,
            )
        };

        if inactive || !focusable {
            let _ = self.conn.change_property32(
                PropMode::REPLACE,
                xid,
                self.atoms._NET_WM_USER_TIME,
                self.atoms.CARDINAL,
                &[0],
            );
        }

        let px_w = logical_to_px(bounds.width, self.scale_factor).max(1) as u32;
        let px_h = logical_to_px(bounds.height, self.scale_factor).max(1) as u32;
        let mut cfg = ConfigureWindowAux::new().width(px_w).height(px_h);
        if explicit_pos || override_redirect {
            let px_x = logical_to_px(bounds.x, self.scale_factor);
            let px_y = logical_to_px(bounds.y, self.scale_factor);
            cfg = cfg.x(px_x).y(px_y);
        }
        let _ = self.conn.configure_window(xid, &cfg);

        self.conn
            .map_window(xid)
            .map_err(|e| RuntimeError::Backend(format!("X11 map_window failed: {e}")))?;
        if override_redirect {
            let _ = self.conn.configure_window(
                xid,
                &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
            );
            if focusable && !inactive {
                let _ = self.conn.set_input_focus(
                    InputFocus::POINTER_ROOT,
                    xid,
                    x11rb::CURRENT_TIME,
                );
            }
        }

        self.apply_window_input_shape(window_id);
        let _ = self.conn.flush();

        if !already_visible {
            let metrics = self
                .windows
                .get(&window_id)
                .map(|w| w.surface.metrics())
                .unwrap_or_default();
            self.push_event(PendingEvent::Surface {
                window_id,
                event: SurfaceEventData::Shown,
            });
            self.push_event(PendingEvent::Surface {
                window_id,
                event: SurfaceEventData::Resize {
                    width: metrics.logical_width,
                    height: metrics.logical_height,
                    scale: metrics.scale,
                    refresh_hz: metrics.refresh_hz,
                },
            });
            if self
                .windows
                .get(&window_id)
                .is_some_and(|w| w.surface.frame_requested)
            {
                self.arm_frame_timer();
            }
        }
        Ok(())
    }

    pub fn hide_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        let Some(win) = self.windows.get(&window_id) else {
            return Err(RuntimeError::NotFound);
        };
        let children = win.child_popups.clone();
        for child_id in children {
            let _ = self.hide_window(child_id);
        }
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Ok(());
        };
        let was_visible = win.visible;
        win.visible = false;
        win.focused = false;
        let xid = win.xid;
        let override_redirect = win.override_redirect;
        let _ = self.conn.unmap_window(xid);
        // ICCCM §4.1.4 XWithdrawWindow: send synthetic UnmapNotify to root for WM-managed windows.
        if !override_redirect {
            let unmap_ev = UnmapNotifyEvent {
                response_type: UNMAP_NOTIFY_EVENT,
                sequence: 0,
                event: self.root,
                window: xid,
                from_configure: false,
            };
            let _ = self.conn.send_event(
                false,
                self.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                unmap_ev,
            );
        }
        if self.focused_window_id == Some(window_id) {
            self.focused_window_id = None;
            self.deactivate_ime();
        }
        let _ = self.conn.flush();
        if was_visible {
            self.push_event(PendingEvent::Surface {
                window_id,
                event: SurfaceEventData::Hidden,
            });
        }
        Ok(())
    }

    pub fn request_close_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        if !self.windows.contains_key(&window_id) {
            return Err(RuntimeError::NotFound);
        }
        self.push_event(PendingEvent::Window {
            window_id,
            event: WindowEvent::ShouldClose,
        });
        Ok(())
    }

    pub fn close_window_confirmed(&mut self, window_id: u64) {
        if self.windows.contains_key(&window_id) {
            self.destroy_window_recursive(window_id);
            let _ = self.conn.flush();
            self.push_event(PendingEvent::Window {
                window_id,
                event: WindowEvent::Closed,
            });
        }
    }

    pub fn set_window_title(&mut self, window_id: u64, title: String) -> Result<(), RuntimeError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(RuntimeError::NotFound);
        };
        win.title = title.clone();
        let xid = win.xid;
        self.write_title_properties(xid, &title);
        let _ = self.conn.flush();
        Ok(())
    }

    fn write_title_properties(&self, xid: Window, title: &str) {
        let _ = self.conn.change_property8(
            PropMode::REPLACE,
            xid,
            self.atoms._NET_WM_NAME,
            self.atoms.UTF8_STRING,
            title.as_bytes(),
        );
        let _ = self.conn.change_property8(
            PropMode::REPLACE,
            xid,
            self.atoms.WM_NAME,
            self.atoms.STRING,
            title.as_bytes(),
        );
    }

    pub fn set_window_bounds(&mut self, window_id: u64, bounds: Rect) -> Result<(), RuntimeError> {
        let (xid, min_sz, max_sz, resizable, eff_bounds) = {
            let Some(win) = self.windows.get_mut(&window_id) else {
                return Err(RuntimeError::NotFound);
            };
            let b = Rect::new(bounds.x, bounds.y, bounds.width.max(1), bounds.height.max(1));
            win.bounds = b;
            win.has_explicit_position = true;
            win.root_origin_px = (
                logical_to_px(b.x, self.scale_factor),
                logical_to_px(b.y, self.scale_factor),
            );
            win.surface.logical_width = f64::from(b.width);
            win.surface.logical_height = f64::from(b.height);
            (win.xid, win.min_size, win.max_size, win.resizable, b)
        };

        let px_x = logical_to_px(eff_bounds.x, self.scale_factor);
        let px_y = logical_to_px(eff_bounds.y, self.scale_factor);
        let px_w = logical_to_px(eff_bounds.width, self.scale_factor).max(1) as u32;
        let px_h = logical_to_px(eff_bounds.height, self.scale_factor).max(1) as u32;

        self.apply_size_hints_raw(xid, eff_bounds, min_sz, max_sz, resizable, true);
        self.conn
            .configure_window(
                xid,
                &ConfigureWindowAux::new()
                    .x(px_x)
                    .y(px_y)
                    .width(px_w)
                    .height(px_h),
            )
            .map_err(|e| RuntimeError::Backend(format!("X11 configure_window failed: {e}")))?;
        let _ = self.conn.flush();
        Ok(())
    }

    pub fn set_window_min_size(&mut self, window_id: u64, size: Size) -> Result<(), RuntimeError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(RuntimeError::NotFound);
        };
        win.min_size = size;
        let (xid, bounds, max_sz, resizable, explicit) = (
            win.xid,
            win.bounds,
            win.max_size,
            win.resizable,
            win.has_explicit_position,
        );
        self.apply_size_hints_raw(xid, bounds, size, max_sz, resizable, explicit);
        let _ = self.conn.flush();
        Ok(())
    }

    pub fn set_window_max_size(&mut self, window_id: u64, size: Size) -> Result<(), RuntimeError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(RuntimeError::NotFound);
        };
        win.max_size = size;
        let (xid, bounds, min_sz, resizable, explicit) = (
            win.xid,
            win.bounds,
            win.min_size,
            win.resizable,
            win.has_explicit_position,
        );
        self.apply_size_hints_raw(xid, bounds, min_sz, size, resizable, explicit);
        let _ = self.conn.flush();
        Ok(())
    }

    pub fn set_window_resizable(
        &mut self,
        window_id: u64,
        resizable: bool,
    ) -> Result<(), RuntimeError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(RuntimeError::NotFound);
        };
        win.resizable = resizable;
        let (xid, bounds, min_sz, max_sz, explicit) = (
            win.xid,
            win.bounds,
            win.min_size,
            win.max_size,
            win.has_explicit_position,
        );
        self.apply_size_hints_raw(xid, bounds, min_sz, max_sz, resizable, explicit);
        let _ = self.conn.flush();
        Ok(())
    }

    fn apply_size_hints_raw(
        &self,
        xid: Window,
        bounds: Rect,
        min_size: Size,
        max_size: Size,
        resizable: bool,
        explicit_position: bool,
    ) {
        let mut hints = [0u32; 18];
        let mut flags = 0u32;
        if explicit_position {
            flags |= WM_SIZE_HINTS_P_POSITION | WM_SIZE_HINTS_US_POSITION;
            hints[1] = logical_to_px(bounds.x, self.scale_factor) as u32;
            hints[2] = logical_to_px(bounds.y, self.scale_factor) as u32;
        }
        if !resizable {
            let pw = logical_to_px(bounds.width, self.scale_factor).max(1) as u32;
            let ph = logical_to_px(bounds.height, self.scale_factor).max(1) as u32;
            flags |= WM_SIZE_HINTS_P_MIN_SIZE | WM_SIZE_HINTS_P_MAX_SIZE;
            hints[5] = pw;
            hints[6] = ph;
            hints[7] = pw;
            hints[8] = ph;
        } else {
            if min_size.width > 0 || min_size.height > 0 {
                flags |= WM_SIZE_HINTS_P_MIN_SIZE;
                hints[5] = logical_to_px(min_size.width as i32, self.scale_factor).max(1) as u32;
                hints[6] = logical_to_px(min_size.height as i32, self.scale_factor).max(1) as u32;
            }
            if max_size.width > 0 || max_size.height > 0 {
                flags |= WM_SIZE_HINTS_P_MAX_SIZE;
                hints[7] = logical_to_px(max_size.width as i32, self.scale_factor).max(1) as u32;
                hints[8] = logical_to_px(max_size.height as i32, self.scale_factor).max(1) as u32;
            }
        }
        hints[0] = flags;
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            xid,
            AtomEnum::WM_NORMAL_HINTS,
            AtomEnum::WM_SIZE_HINTS,
            &hints,
        );
    }
}
