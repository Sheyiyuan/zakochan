//! X11 EWMH window states (focus, minimize, maximize, fullscreen, always-on-top,
//! skip-taskbar, opacity), SHAPE input regions / click-through, `_NET_WM_MOVERESIZE`,
//! and Fcitx5 D-Bus IME synchronization & event dispatch.

use x11rb::connection::Connection;
use x11rb::protocol::shape::{self, SK, SO};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, CLIENT_MESSAGE_EVENT, ClientMessageData, ClientMessageEvent, ClipOrdering,
    ConnectionExt as _, EventMask, InputFocus, PropMode, Rectangle, Window,
};
use x11rb::wrapper::ConnectionExt as _;
use zako_core::{InputRegion, KeyboardInteractivity, Rect, Size};
#[cfg(feature = "ime-dbus")]
use zako_core::input::{is_direct_text_allowed, xkb_keysym_to_key};
use zako_desktop::{ResizeEdge, RuntimeError, TextInputParams};
#[cfg(feature = "ime-dbus")]
use zako_desktop::{PendingEvent, SurfaceEventData};

use crate::atoms::{
    NET_WM_MOVERESIZE_MOVE, NET_WM_MOVERESIZE_SIZE_BOTTOM, NET_WM_MOVERESIZE_SIZE_BOTTOMLEFT,
    NET_WM_MOVERESIZE_SIZE_BOTTOMRIGHT, NET_WM_MOVERESIZE_SIZE_LEFT, NET_WM_MOVERESIZE_SIZE_RIGHT,
    NET_WM_MOVERESIZE_SIZE_TOP, NET_WM_MOVERESIZE_SIZE_TOPLEFT, NET_WM_MOVERESIZE_SIZE_TOPRIGHT,
    NET_WM_STATE_ADD, NET_WM_STATE_REMOVE,
};
use crate::display::logical_to_px;
use crate::event_loop::X11State;
#[cfg(feature = "ime-dbus")]
use crate::ime::{
    FcitxImeEvent, compute_delete_surrounding_byte_range, fcitx_key_state_to_modifiers,
    text_input_to_fcitx_capability,
};
#[cfg(feature = "ime-dbus")]
use crate::input::keysym_to_utf8;
use crate::window::{X11WindowKind, opacity_to_cardinal};

const WM_SIZE_HINTS_US_POSITION: u32 = 1 << 0;
const WM_SIZE_HINTS_P_POSITION: u32 = 1 << 2;
const WM_SIZE_HINTS_P_MIN_SIZE: u32 = 1 << 4;
const WM_SIZE_HINTS_P_MAX_SIZE: u32 = 1 << 5;

impl X11State {
    pub(crate) fn apply_size_hints_raw(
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
    pub(crate) fn send_net_active_window(&self, xid: Window) {
        let ev = ClientMessageEvent {
            response_type: CLIENT_MESSAGE_EVENT,
            format: 32,
            sequence: 0,
            window: xid,
            type_: self.atoms._NET_ACTIVE_WINDOW,
            data: ClientMessageData::from([1u32, x11rb::CURRENT_TIME, 0, 0, 0]),
        };
        let _ = self.conn.send_event(
            false,
            self.root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            ev,
        );
    }

    pub fn focus_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        let Some(win) = self.windows.get(&window_id) else {
            return Err(RuntimeError::NotFound);
        };
        let xid = win.xid;
        self.send_net_active_window(xid);
        let _ = self
            .conn
            .set_input_focus(InputFocus::POINTER_ROOT, xid, x11rb::CURRENT_TIME);
        let _ = self.conn.flush();
        Ok(())
    }

    pub fn blur_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        if !self.windows.contains_key(&window_id) {
            return Err(RuntimeError::NotFound);
        }
        if self.focused_window_id == Some(window_id) {
            let _ = self.conn.set_input_focus(
                InputFocus::POINTER_ROOT,
                self.root,
                x11rb::CURRENT_TIME,
            );
            let _ = self.conn.flush();
        }
        Ok(())
    }

    pub fn minimize_window(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        let Some(win) = self.windows.get(&window_id) else {
            return Err(RuntimeError::NotFound);
        };
        let ev = ClientMessageEvent {
            response_type: CLIENT_MESSAGE_EVENT,
            format: 32,
            sequence: 0,
            window: win.xid,
            type_: self.atoms.WM_CHANGE_STATE,
            data: ClientMessageData::from([3u32, 0, 0, 0, 0]), // IconicState = 3
        };
        let _ = self.conn.send_event(
            false,
            self.root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            ev,
        );
        let _ = self.conn.flush();
        Ok(())
    }

    pub fn set_window_maximized(
        &mut self,
        window_id: u64,
        maximized: bool,
    ) -> Result<(), RuntimeError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(RuntimeError::NotFound);
        };
        let xid = win.xid;
        let visible = win.visible;
        // For already-mapped windows, let `on_net_wm_state_changed` drive the real edge.
        if !visible {
            win.maximized = maximized;
        }
        self.send_net_wm_state(
            xid,
            visible,
            maximized,
            self.atoms._NET_WM_STATE_MAXIMIZED_HORZ,
            self.atoms._NET_WM_STATE_MAXIMIZED_VERT,
        );
        Ok(())
    }

    pub fn set_window_fullscreen(
        &mut self,
        window_id: u64,
        fullscreen: bool,
    ) -> Result<(), RuntimeError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(RuntimeError::NotFound);
        };
        let xid = win.xid;
        let visible = win.visible;
        // For already-mapped windows, let `on_net_wm_state_changed` drive the real edge.
        if !visible {
            win.fullscreen = fullscreen;
        }
        self.send_net_wm_state(
            xid,
            visible,
            fullscreen,
            self.atoms._NET_WM_STATE_FULLSCREEN,
            0,
        );
        Ok(())
    }

    pub fn set_always_on_top(
        &mut self,
        window_id: u64,
        always_on_top: bool,
    ) -> Result<(), RuntimeError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(RuntimeError::NotFound);
        };
        win.always_on_top = always_on_top;
        let xid = win.xid;
        let visible = win.visible;
        self.send_net_wm_state(xid, visible, always_on_top, self.atoms._NET_WM_STATE_ABOVE, 0);
        Ok(())
    }

    pub fn set_layer_keyboard_interactivity(
        &mut self,
        window_id: u64,
        mode: KeyboardInteractivity,
    ) -> Result<(), RuntimeError> {
        let (xid, visible, focusable) = {
            let Some(win) = self.windows.get_mut(&window_id) else {
                return Err(RuntimeError::NotFound);
            };
            match &mut win.kind {
                X11WindowKind::Layer(l) => {
                    l.keyboard = mode;
                    win.focusable = !matches!(mode, KeyboardInteractivity::None);
                    (win.xid, win.visible, win.focusable)
                }
                X11WindowKind::Toplevel | X11WindowKind::Flyout(_) => {
                    return Err(RuntimeError::Unsupported(
                        "set_layer_keyboard_interactivity is only supported on layer windows"
                            .into(),
                    ));
                }
            }
        };
        let hints: [u32; 9] = [1, u32::from(focusable), 0, 0, 0, 0, 0, 0, 0];
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            xid,
            AtomEnum::WM_HINTS,
            AtomEnum::WM_HINTS,
            &hints,
        );
        if visible && mode == KeyboardInteractivity::Exclusive {
            self.send_net_active_window(xid);
        }
        let _ = self.conn.flush();
        Ok(())
    }

    pub fn set_window_skip_taskbar(
        &mut self,
        window_id: u64,
        skip_taskbar: bool,
    ) -> Result<(), RuntimeError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(RuntimeError::NotFound);
        };
        win.skip_taskbar = skip_taskbar;
        let xid = win.xid;
        let visible = win.visible;
        self.send_net_wm_state(
            xid,
            visible,
            skip_taskbar,
            self.atoms._NET_WM_STATE_SKIP_TASKBAR,
            self.atoms._NET_WM_STATE_SKIP_PAGER,
        );
        Ok(())
    }

    pub fn set_window_opacity(
        &mut self,
        window_id: u64,
        opacity: f64,
    ) -> Result<(), RuntimeError> {
        if !opacity.is_finite() {
            return Err(RuntimeError::InvalidArg("opacity must be finite".into()));
        }
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(RuntimeError::NotFound);
        };
        win.opacity = Some(opacity.clamp(0.0, 1.0));
        let card = opacity_to_cardinal(opacity);
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            win.xid,
            self.atoms._NET_WM_WINDOW_OPACITY,
            self.atoms.CARDINAL,
            &[card],
        );
        let _ = self.conn.flush();
        Ok(())
    }

    fn send_net_wm_state(
        &self,
        xid: Window,
        mapped: bool,
        enable: bool,
        atom1: Atom,
        atom2: Atom,
    ) {
        if mapped {
            let action = if enable {
                NET_WM_STATE_ADD
            } else {
                NET_WM_STATE_REMOVE
            };
            let ev = ClientMessageEvent {
                response_type: CLIENT_MESSAGE_EVENT,
                format: 32,
                sequence: 0,
                window: xid,
                type_: self.atoms._NET_WM_STATE,
                data: ClientMessageData::from([action, atom1, atom2, 1, 0]),
            };
            let _ = self.conn.send_event(
                false,
                self.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                ev,
            );
        } else {
            let mut states: Vec<Atom> = self
                .conn
                .get_property(false, xid, self.atoms._NET_WM_STATE, self.atoms.ATOM, 0, 32)
                .ok()
                .and_then(|c| c.reply().ok())
                .and_then(|r| r.value32().map(|it| it.collect()))
                .unwrap_or_default();
            for a in [atom1, atom2].into_iter().filter(|&a| a != 0) {
                if enable {
                    if !states.contains(&a) {
                        states.push(a);
                    }
                } else {
                    states.retain(|&x| x != a);
                }
            }
            let _ = self.conn.change_property32(
                PropMode::REPLACE,
                xid,
                self.atoms._NET_WM_STATE,
                self.atoms.ATOM,
                &states,
            );
        }
        let _ = self.conn.flush();
    }

    pub fn set_window_ignore_mouse_events(
        &mut self,
        window_id: u64,
        ignore: bool,
    ) -> Result<(), RuntimeError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(RuntimeError::NotFound);
        };
        win.ignore_mouse_events = ignore;
        self.apply_window_input_shape(window_id);
        let _ = self.conn.flush();
        Ok(())
    }

    pub fn set_window_input_region(
        &mut self,
        window_id: u64,
        region: InputRegion,
    ) -> Result<(), RuntimeError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(RuntimeError::NotFound);
        };
        win.input_region = region;
        self.apply_window_input_shape(window_id);
        let _ = self.conn.flush();
        Ok(())
    }

    pub(crate) fn apply_window_input_shape(&self, window_id: u64) {
        if !self.has_shape {
            return;
        }
        let Some(win) = self.windows.get(&window_id) else {
            return;
        };
        if win.ignore_mouse_events {
            let _ = shape::rectangles(
                &*self.conn,
                SO::SET,
                SK::INPUT,
                ClipOrdering::UNSORTED,
                win.xid,
                0,
                0,
                &[],
            );
            return;
        }
        match &win.input_region {
            InputRegion::Full => {
                let _ = shape::mask(&*self.conn, SO::SET, SK::INPUT, win.xid, 0, 0, x11rb::NONE);
            }
            InputRegion::Rects(rects) => {
                let scale = self.scale_factor;
                let xrects: Vec<Rectangle> = rects
                    .iter()
                    .filter(|r| !r.is_empty())
                    .map(|r| Rectangle {
                        x: logical_to_px(r.x, scale).clamp(i32::from(i16::MIN), i32::from(i16::MAX))
                            as i16,
                        y: logical_to_px(r.y, scale).clamp(i32::from(i16::MIN), i32::from(i16::MAX))
                            as i16,
                        width: logical_to_px(r.width, scale).clamp(1, i32::from(u16::MAX)) as u16,
                        height: logical_to_px(r.height, scale).clamp(1, i32::from(u16::MAX)) as u16,
                    })
                    .collect();
                let _ = shape::rectangles(
                    &*self.conn,
                    SO::SET,
                    SK::INPUT,
                    ClipOrdering::UNSORTED,
                    win.xid,
                    0,
                    0,
                    &xrects,
                );
            }
        }
    }

    pub fn start_window_drag(&mut self, window_id: u64) -> Result<(), RuntimeError> {
        self.send_moveresize(window_id, NET_WM_MOVERESIZE_MOVE)
    }

    pub fn start_window_resize(
        &mut self,
        window_id: u64,
        edge: ResizeEdge,
    ) -> Result<(), RuntimeError> {
        let dir = match edge {
            ResizeEdge::None => return Ok(()),
            ResizeEdge::TopLeft => NET_WM_MOVERESIZE_SIZE_TOPLEFT,
            ResizeEdge::Top => NET_WM_MOVERESIZE_SIZE_TOP,
            ResizeEdge::TopRight => NET_WM_MOVERESIZE_SIZE_TOPRIGHT,
            ResizeEdge::Right => NET_WM_MOVERESIZE_SIZE_RIGHT,
            ResizeEdge::BottomRight => NET_WM_MOVERESIZE_SIZE_BOTTOMRIGHT,
            ResizeEdge::Bottom => NET_WM_MOVERESIZE_SIZE_BOTTOM,
            ResizeEdge::BottomLeft => NET_WM_MOVERESIZE_SIZE_BOTTOMLEFT,
            ResizeEdge::Left => NET_WM_MOVERESIZE_SIZE_LEFT,
        };
        self.send_moveresize(window_id, dir)
    }

    fn send_moveresize(&mut self, window_id: u64, direction: u32) -> Result<(), RuntimeError> {
        let Some(win) = self.windows.get(&window_id) else {
            return Err(RuntimeError::NotFound);
        };
        let xid = win.xid;
        let _ = self.conn.ungrab_pointer(x11rb::CURRENT_TIME);
        if !self.has_root_pointer_px
            && let Ok(cookie) = self.conn.query_pointer(self.root)
            && let Ok(reply) = cookie.reply()
        {
            self.last_root_pointer_px = (reply.root_x, reply.root_y);
            self.has_root_pointer_px = true;
        }
        let (rx, ry) = self.last_root_pointer_px;
        let ev = ClientMessageEvent {
            response_type: CLIENT_MESSAGE_EVENT,
            format: 32,
            sequence: 0,
            window: xid,
            type_: self.atoms._NET_WM_MOVERESIZE,
            data: ClientMessageData::from([rx as u32, ry as u32, direction, 1, 1]),
        };
        let _ = self.conn.send_event(
            false,
            self.root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            ev,
        );
        let _ = self.conn.flush();
        Ok(())
    }

    pub fn set_surface_text_input(
        &mut self,
        window_id: u64,
        params: TextInputParams,
    ) -> Result<(), RuntimeError> {
        let Some(win) = self.windows.get_mut(&window_id) else {
            return Err(RuntimeError::NotFound);
        };
        #[cfg(feature = "ime-dbus")]
        {
            win.text_input = Some(params);
            if self.focused_window_id == Some(window_id) {
                self.sync_ime_for_focused_window();
            }
        }
        #[cfg(not(feature = "ime-dbus"))]
        {
            let _ = (win, params);
        }
        Ok(())
    }

    /// Refresh Fcitx5 cursor rectangle using accurate physical root coordinates.
    #[cfg(feature = "ime-dbus")]
    pub(crate) fn update_ime_cursor_rect(&mut self, wid: u64) {
        if !self.ime_worker.is_available() {
            return;
        }
        let Some((xid, caret, fallback_origin)) = self.windows.get(&wid).and_then(|w| {
            w.text_input
                .as_ref()
                .map(|p| (w.xid, p.caret, w.root_origin_px))
        }) else {
            return;
        };
        let (origin_x, origin_y) = self
            .conn
            .translate_coordinates(xid, self.root, 0, 0)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| (i32::from(r.dst_x), i32::from(r.dst_y)))
            .unwrap_or(fallback_origin);
        if let Some(win) = self.windows.get_mut(&wid) {
            win.root_origin_px = (origin_x, origin_y);
        }
        let scale = self.scale_factor;
        let rx = origin_x.saturating_add(logical_to_px(caret.x, scale));
        let ry = origin_y.saturating_add(logical_to_px(caret.y, scale));
        let rw = logical_to_px(caret.w.max(1), scale).max(1);
        let rh = logical_to_px(caret.h.max(1), scale).max(1);
        self.ime_worker.set_cursor_rect(rx, ry, rw, rh);
    }

    pub(crate) fn sync_ime_for_focused_window(&mut self) {
        #[cfg(feature = "ime-dbus")]
        {
            let Some(wid) = self.focused_window_id else {
                self.deactivate_ime();
                return;
            };
            let Some(params) = self.windows.get(&wid).and_then(|w| w.text_input.clone()) else {
                self.deactivate_ime();
                return;
            };

            if !params.active || params.no_input_method {
                self.deactivate_ime();
                return;
            }

            if self.ime_worker.is_available() {
                let caps = text_input_to_fcitx_capability(&params);
                self.ime_worker.set_capability(caps);
                if self.ime_active_window != Some(wid) {
                    self.ime_worker.focus_in();
                    self.ime_active_window = Some(wid);
                }
                self.update_ime_cursor_rect(wid);
                self.ime_worker.set_surrounding_text(
                    &params.surrounding_text,
                    params.cursor_byte,
                    params.anchor_byte,
                );
            }
        }
    }

    pub(crate) fn deactivate_ime(&mut self) {
        #[cfg(feature = "ime-dbus")]
        if let Some(wid) = self.ime_active_window.take() {
            if self.ime_has_preedit {
                self.ime_has_preedit = false;
                self.push_event(PendingEvent::Surface {
                    window_id: wid,
                    event: SurfaceEventData::TextComposition {
                        text: String::new(),
                        caret_begin_byte: -1,
                        caret_end_byte: -1,
                        has_caret: false,
                        canceled: true,
                    },
                });
            }
            self.ime_worker.reset();
            self.ime_worker.focus_out();
        }
    }

    /// Dispatch an asynchronous Fcitx5 D-Bus IME signal on the main thread.
    #[cfg(feature = "ime-dbus")]
    pub fn handle_ime_event(&mut self, ev: FcitxImeEvent) {
        match ev {
            FcitxImeEvent::Connected => {
                self.sync_ime_for_focused_window();
                return;
            }
            FcitxImeEvent::Disconnected => {
                if let Some(wid) = self.ime_active_window.take()
                    && self.ime_has_preedit
                {
                    self.ime_has_preedit = false;
                    self.push_event(PendingEvent::Surface {
                        window_id: wid,
                        event: SurfaceEventData::TextComposition {
                            text: String::new(),
                            caret_begin_byte: -1,
                            caret_end_byte: -1,
                            has_caret: false,
                            canceled: true,
                        },
                    });
                }
                return;
            }
            _ => {}
        }

        let Some(wid) = self.ime_active_window.or(self.focused_window_id) else {
            return;
        };
        if !self.windows.contains_key(&wid) {
            return;
        }
        match ev {
            FcitxImeEvent::Connected | FcitxImeEvent::Disconnected => {}
            FcitxImeEvent::Commit(text) => {
                if self.ime_has_preedit {
                    self.ime_has_preedit = false;
                    self.push_event(PendingEvent::Surface {
                        window_id: wid,
                        event: SurfaceEventData::TextComposition {
                            text: String::new(),
                            caret_begin_byte: -1,
                            caret_end_byte: -1,
                            has_caret: false,
                            canceled: false,
                        },
                    });
                }
                self.push_event(PendingEvent::Surface {
                    window_id: wid,
                    event: SurfaceEventData::TextInput {
                        text,
                        replace: None,
                    },
                });
            }
            FcitxImeEvent::Preedit { text, cursor_byte } => {
                if text.is_empty() {
                    if !self.ime_has_preedit {
                        return;
                    }
                    self.ime_has_preedit = false;
                    self.push_event(PendingEvent::Surface {
                        window_id: wid,
                        event: SurfaceEventData::TextComposition {
                            text: String::new(),
                            caret_begin_byte: -1,
                            caret_end_byte: -1,
                            has_caret: false,
                            canceled: true,
                        },
                    });
                } else {
                    self.ime_has_preedit = true;
                    self.push_event(PendingEvent::Surface {
                        window_id: wid,
                        event: SurfaceEventData::TextComposition {
                            text,
                            caret_begin_byte: cursor_byte,
                            caret_end_byte: cursor_byte,
                            has_caret: cursor_byte >= 0,
                            canceled: false,
                        },
                    });
                }
            }
            FcitxImeEvent::DeleteSurrounding {
                offset_chars,
                nchar,
            } => {
                let range = self.windows.get_mut(&wid).and_then(|win| {
                    let ti = win.text_input.as_mut()?;
                    let (start_byte, end_byte) = compute_delete_surrounding_byte_range(
                        &ti.surrounding_text,
                        ti.cursor_byte,
                        offset_chars,
                        nchar,
                    )?;
                    ti.surrounding_text.drain(start_byte..end_byte);
                    ti.cursor_byte = start_byte;
                    ti.anchor_byte = start_byte;
                    Some((start_byte as i32, end_byte as i32))
                });
                if let Some((start_byte, end_byte)) = range {
                    self.push_event(PendingEvent::Surface {
                        window_id: wid,
                        event: SurfaceEventData::TextInput {
                            text: String::new(),
                            replace: Some((start_byte, end_byte)),
                        },
                    });
                }
            }
            FcitxImeEvent::ForwardKey {
                keysym,
                state,
                is_release,
            } => {
                let mods = fcitx_key_state_to_modifiers(state);
                let key = xkb_keysym_to_key(keysym);
                let time_seconds = self.elapsed_seconds();
                if is_release {
                    self.push_event(PendingEvent::Surface {
                        window_id: wid,
                        event: SurfaceEventData::KeyReleased {
                            key,
                            physical_key: key,
                            key_code: 0,
                            mods,
                            time_seconds,
                        },
                    });
                } else {
                    let text = keysym_to_utf8(keysym).filter(|s| is_direct_text_allowed(mods, s));
                    self.push_event(PendingEvent::Surface {
                        window_id: wid,
                        event: SurfaceEventData::KeyPressed {
                            key,
                            physical_key: key,
                            key_code: 0,
                            mods,
                            repeat: false,
                            text,
                            time_seconds,
                        },
                    });
                }
            }
        }
    }
}
