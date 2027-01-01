//! Central X11 protocol state, X11 event dispatch, auto-repeat lookahead,
//! popover dismissal, and demand-driven frame pacing timer.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use calloop::{
    LoopHandle,
    timer::{TimeoutAction, Timer},
};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    ConnectionExt as _, EventMask, NotifyDetail, NotifyMode, Visibility, Window,
};
use x11rb::rust_connection::RustConnection;
use zako_core::{
    DisplayInfo, Modifiers, Rect,
    input::{Key, PointerKind, ScrollPhase, is_direct_text_allowed},
};
#[cfg(feature = "tray")]
use zako_desktop::{TrayChannelMsg, TrayHandle};
use zako_desktop::{AppEvent, PendingEvent, RuntimeError, SurfaceEventData, WindowEvent};

use crate::atoms::Atoms;
use crate::clipboard::X11Clipboard;
use crate::cursor::X11CursorCache;
use crate::display::{enumerate_displays, px_to_logical};
use crate::dnd::XdndState;
#[cfg(feature = "ime-dbus")]
use crate::ime::Fcitx5ImeWorker;
use crate::input::{
    ClickTracker, X11Keymap, X11PointerButton, classify_x11_button, effective_modifiers_for_key,
    keysym_to_utf8,
};
use crate::window::{X11ManagedWindow, X11VisualInfo, X11WindowKind};

/// Central main-thread state owned by [`crate::X11Runtime`].
pub struct X11State {
    pub conn: Arc<RustConnection>,
    pub conn_error: Option<String>,
    pub screen_num: usize,
    pub root: Window,
    pub atoms: Atoms,
    pub visual: X11VisualInfo,
    pub has_mit_shm: bool,
    pub has_shape: bool,

    pub loop_handle: LoopHandle<'static, X11State>,
    pub started_at: Instant,
    pub frame_timer_armed: bool,

    pub app_id: String,
    pub activation_token: Option<String>,
    pub next_activation_request_id: u64,
    pub is_dark: bool,
    pub scale_factor: f64,
    pub displays: Vec<DisplayInfo>,

    pub windows: HashMap<u64, X11ManagedWindow>,
    pub xid_to_window: HashMap<Window, u64>,
    pub next_window_id: u64,

    pub cursor_cache: X11CursorCache,
    pub clipboard: X11Clipboard,
    pub dnd: XdndState,
    pub keymap: X11Keymap,
    pub click_tracker: ClickTracker,
    pub modifiers: Modifiers,
    pub pressed_keycodes: [bool; 256],
    pub last_root_pointer_px: (i16, i16),
    pub has_root_pointer_px: bool,
    pub pointer_window_id: Option<u64>,
    pub focused_window_id: Option<u64>,

    #[cfg(feature = "ime-dbus")]
    pub ime_worker: Fcitx5ImeWorker,
    #[cfg(feature = "ime-dbus")]
    pub ime_active_window: Option<u64>,
    #[cfg(feature = "ime-dbus")]
    pub ime_has_preedit: bool,

    #[cfg(feature = "tray")]
    pub trays: HashMap<u64, TrayHandle>,
    #[cfg(feature = "tray")]
    pub next_tray_id: u64,
    #[cfg(feature = "tray")]
    pub tray_tx: calloop::channel::Sender<TrayChannelMsg>,

    pub pending_events: VecDeque<PendingEvent>,
    pub quit_pending: bool,
    pub exited: bool,
}

impl X11State {
    pub fn push_event(&mut self, ev: PendingEvent) {
        self.pending_events.push_back(ev);
    }

    pub fn elapsed_seconds(&self) -> f64 {
        self.started_at.elapsed().as_secs_f64()
    }

    pub fn check_conn_error(&self) -> Result<(), RuntimeError> {
        if let Some(ref msg) = self.conn_error {
            return Err(RuntimeError::Backend(msg.clone()));
        }
        Ok(())
    }

    /// Arm the demand-driven frame pacing timer if not already scheduled and at
    /// least one visible window requested a frame. Zero wakeups when idle.
    pub fn arm_frame_timer(&mut self) {
        if self.frame_timer_armed {
            return;
        }
        let min_hz = self
            .windows
            .values()
            .filter(|w| w.visible && w.surface.frame_requested)
            .map(|w| w.surface.refresh_hz)
            .fold(0.0f64, f64::max);
        if min_hz <= 0.0 {
            return;
        }
        let interval_ms = (1000.0 / min_hz.clamp(30.0, 240.0)).round().max(4.0) as u64;
        self.frame_timer_armed = true;
        let _ = self.loop_handle.insert_source(
            Timer::from_duration(Duration::from_millis(interval_ms)),
            |_, _, state| {
                state.frame_timer_armed = false;
                let now = state.elapsed_seconds();
                let ready_ids: Vec<u64> = state
                    .windows
                    .values_mut()
                    .filter_map(|w| {
                        if w.visible && w.surface.frame_requested {
                            w.surface.frame_requested = false;
                            Some(w.window_id)
                        } else {
                            None
                        }
                    })
                    .collect();
                for window_id in ready_ids {
                    state.push_event(PendingEvent::Surface {
                        window_id,
                        event: SurfaceEventData::Frame { time_seconds: now },
                    });
                }
                TimeoutAction::Drop
            },
        );
    }

    fn poll_next_x11_event(&mut self) -> Result<Option<Event>, RuntimeError> {
        if let Some(ev) = self.clipboard.deferred_events.borrow_mut().pop_front() {
            return Ok(Some(ev));
        }
        match self.conn.poll_for_event() {
            Ok(opt) => Ok(opt),
            Err(err) => {
                let msg = format!("X11 connection error: {err}");
                self.conn_error = Some(msg.clone());
                Err(RuntimeError::Backend(msg))
            }
        }
    }

    /// Drain deferred and newly received X11 protocol events without blocking,
    /// propagating connection errors and collapsing synthetic X11 auto-repeat pairs.
    pub fn drain_x11_events(&mut self) -> Result<usize, RuntimeError> {
        self.check_conn_error()?;
        let mut count = 0usize;
        while let Some(ev) = self.poll_next_x11_event()? {
            if let Event::KeyRelease(rel) = ev {
                // Fallback auto-repeat detection: discard synthetic KeyRelease immediately
                // followed by a same-timestamp KeyPress for the same keycode & window.
                match self.poll_next_x11_event()? {
                    Some(Event::KeyPress(press))
                        if press.detail == rel.detail
                            && press.time == rel.time
                            && press.event == rel.event =>
                    {
                        self.on_key_event(press, true, true);
                        count += 2;
                        continue;
                    }
                    Some(other) => {
                        self.clipboard.deferred_events.borrow_mut().push_front(other);
                    }
                    None => {}
                }
                self.on_key_event(rel, false, false);
                count += 1;
                continue;
            }
            self.handle_x11_event(ev);
            count += 1;
        }
        self.clipboard.reap_stale_incr_sends(&*self.conn);
        Ok(count)
    }

    fn handle_x11_event(&mut self, event: Event) {
        match event {
            Event::Expose(ev) => {
                if let Some(&wid) = self.xid_to_window.get(&ev.window)
                    && let Some(win) = self.windows.get_mut(&wid)
                {
                    let rect = Rect::new(
                        i32::from(ev.x),
                        i32::from(ev.y),
                        i32::from(ev.width),
                        i32::from(ev.height),
                    );
                    win.surface.redraw_exposed(&*self.conn, win.xid, rect);
                }
            }
            Event::ShmCompletion(ev) => {
                if let Some(&wid) = self.xid_to_window.get(&ev.drawable)
                    && let Some(win) = self.windows.get_mut(&wid)
                {
                    win.surface.on_shm_completion(ev.shmseg);
                }
            }
            Event::ConfigureNotify(ev) => self.on_configure_notify(ev),
            Event::VisibilityNotify(ev) => {
                if let Some(&wid) = self.xid_to_window.get(&ev.window)
                    && let Some(win) = self.windows.get_mut(&wid)
                {
                    win.surface.occluded = ev.state == Visibility::FULLY_OBSCURED;
                }
            }
            Event::FocusIn(ev) => self.on_focus_change(ev.event, ev.mode, ev.detail, true),
            Event::FocusOut(ev) => self.on_focus_change(ev.event, ev.mode, ev.detail, false),
            Event::ButtonPress(ev) => self.on_button_event(ev, true),
            Event::ButtonRelease(ev) => self.on_button_event(ev, false),
            Event::MotionNotify(ev) => self.on_motion_notify(ev),
            Event::EnterNotify(ev) => {
                self.last_root_pointer_px = (ev.root_x, ev.root_y);
                self.has_root_pointer_px = true;
                if let Some(&wid) = self.xid_to_window.get(&ev.event) {
                    self.pointer_window_id = Some(wid);
                    if let Some(shape) = self.windows.get(&wid).map(|w| w.cursor_shape) {
                        self.cursor_cache
                            .apply_to_window(&*self.conn, self.root, ev.event, shape);
                    }
                }
            }
            Event::LeaveNotify(ev) => {
                if matches!(ev.mode, NotifyMode::GRAB | NotifyMode::UNGRAB) {
                    return;
                }
                if let Some(&wid) = self.xid_to_window.get(&ev.event) {
                    if self.pointer_window_id == Some(wid) {
                        self.pointer_window_id = None;
                    }
                    let mods = self.keymap.modifiers_from_state(ev.state);
                    let scale = self.scale_factor.max(0.5);
                    self.push_event(PendingEvent::Surface {
                        window_id: wid,
                        event: SurfaceEventData::PointerLeave {
                            x: f64::from(ev.event_x) / scale,
                            y: f64::from(ev.event_y) / scale,
                            mods,
                            pointer_kind: PointerKind::Mouse,
                            time_seconds: self.elapsed_seconds(),
                        },
                    });
                }
            }
            Event::KeyPress(ev) => self.on_key_event(ev, true, false),
            Event::KeyRelease(ev) => self.on_key_event(ev, false, false),
            Event::MappingNotify(_) => {
                self.keymap.refresh(&*self.conn);
            }
            Event::PropertyNotify(ev) => {
                self.clipboard.handle_property_notify(&*self.conn, &ev);
                if ev.atom == self.atoms._NET_WM_STATE {
                    self.on_net_wm_state_changed(ev.window);
                } else if ev.window == self.root && ev.atom == self.atoms._NET_WORKAREA {
                    self.refresh_displays_and_notify();
                }
            }
            Event::ClientMessage(ev) => self.on_client_message(ev),
            Event::SelectionRequest(req) => {
                let is_managed = self.xid_to_window.contains_key(&req.requestor);
                self.clipboard
                    .handle_selection_request(&*self.conn, &self.atoms, &req, is_managed);
            }
            Event::SelectionClear(ev) => {
                self.clipboard.on_selection_clear(&self.atoms, ev.selection);
            }
            Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_) => {
                self.refresh_displays_and_notify();
            }
            _ => {}
        }
    }

    fn on_configure_notify(&mut self, ev: x11rb::protocol::xproto::ConfigureNotifyEvent) {
        let Some(&wid) = self.xid_to_window.get(&ev.window) else {
            return;
        };
        let scale = self.scale_factor;
        let (root_x, root_y) = self
            .conn
            .translate_coordinates(ev.window, self.root, 0, 0)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| (i32::from(r.dst_x), i32::from(r.dst_y)))
            .unwrap_or((i32::from(ev.x), i32::from(ev.y)));

        let new_bounds = Rect::new(
            px_to_logical(root_x, scale),
            px_to_logical(root_y, scale),
            px_to_logical(i32::from(ev.width), scale).max(1),
            px_to_logical(i32::from(ev.height), scale).max(1),
        );

        let (moved, resized, refresh_hz) = {
            let Some(win) = self.windows.get_mut(&wid) else {
                return;
            };
            let old = win.bounds;
            let moved = old.x != new_bounds.x || old.y != new_bounds.y;
            let resized = old.width != new_bounds.width || old.height != new_bounds.height;
            win.bounds = new_bounds;
            #[cfg(feature = "ime-dbus")]
            {
                win.root_origin_px = (root_x, root_y);
            }
            win.surface.logical_width = f64::from(new_bounds.width);
            win.surface.logical_height = f64::from(new_bounds.height);
            (moved, resized, win.surface.refresh_hz)
        };

        if moved {
            self.push_event(PendingEvent::Window {
                window_id: wid,
                event: WindowEvent::Moved(new_bounds),
            });
            #[cfg(feature = "ime-dbus")]
            if self.ime_active_window == Some(wid) {
                self.update_ime_cursor_rect(wid);
            }
        }
        if resized {
            self.push_event(PendingEvent::Window {
                window_id: wid,
                event: WindowEvent::Resized(new_bounds),
            });
            self.push_event(PendingEvent::Surface {
                window_id: wid,
                event: SurfaceEventData::Resize {
                    width: f64::from(new_bounds.width),
                    height: f64::from(new_bounds.height),
                    scale,
                    refresh_hz,
                },
            });
        }
    }

    fn is_popover_flyout(&self, window_id: u64) -> bool {
        self.windows.get(&window_id).is_some_and(|w| {
            w.visible && matches!(&w.kind, X11WindowKind::Flyout(f) if f.popover)
        })
    }

    fn is_descendant_of(&self, mut candidate: u64, ancestor: u64) -> bool {
        let mut depth = 0usize;
        while depth < 16 {
            if candidate == ancestor {
                return true;
            }
            let Some(pid) = self.windows.get(&candidate).and_then(|w| w.parent_window_id) else {
                return false;
            };
            candidate = pid;
            depth += 1;
        }
        false
    }

    fn dismiss_popover_flyouts_except(&mut self, keep_window: Option<u64>) -> bool {
        let to_close: Vec<u64> = self
            .windows
            .keys()
            .copied()
            .filter(|&fid| {
                self.is_popover_flyout(fid)
                    && !keep_window.is_some_and(|k| self.is_descendant_of(k, fid))
            })
            .collect();
        let closed_any = !to_close.is_empty();
        for fid in to_close {
            self.close_window_confirmed(fid);
        }
        closed_any
    }

    fn on_focus_change(
        &mut self,
        xid: Window,
        mode: NotifyMode,
        detail: NotifyDetail,
        focused: bool,
    ) {
        if matches!(mode, NotifyMode::GRAB | NotifyMode::UNGRAB)
            || matches!(
                detail,
                NotifyDetail::POINTER | NotifyDetail::INFERIOR | NotifyDetail::POINTER_ROOT
            )
        {
            return;
        }
        let Some(&wid) = self.xid_to_window.get(&xid) else {
            return;
        };

        if focused {
            // Clean up any previously focused window before focusing `wid`.
            if let Some(prev_wid) = self.focused_window_id
                && prev_wid != wid
            {
                if let Some(prev) = self.windows.get_mut(&prev_wid) {
                    prev.focused = false;
                }
                self.pressed_keycodes.fill(false);
                self.deactivate_ime();
                self.push_event(PendingEvent::Window {
                    window_id: prev_wid,
                    event: WindowEvent::Blurred,
                });
                self.push_event(PendingEvent::Surface {
                    window_id: prev_wid,
                    event: SurfaceEventData::Blur,
                });
            }
            let changed = match self.windows.get_mut(&wid) {
                Some(win) if !win.focused => {
                    win.focused = true;
                    true
                }
                _ => false,
            };
            if !changed {
                return;
            }
            self.focused_window_id = Some(wid);
            self.dismiss_popover_flyouts_except(Some(wid));
            self.push_event(PendingEvent::Window {
                window_id: wid,
                event: WindowEvent::Focused,
            });
            self.push_event(PendingEvent::Surface {
                window_id: wid,
                event: SurfaceEventData::Focus,
            });
            self.sync_ime_for_focused_window();
        } else {
            let changed = match self.windows.get_mut(&wid) {
                Some(win) if win.focused => {
                    win.focused = false;
                    true
                }
                _ => false,
            };
            if !changed {
                return;
            }
            self.pressed_keycodes.fill(false);
            if self.modifiers != Modifiers::NONE {
                self.modifiers = Modifiers::NONE;
                self.push_event(PendingEvent::Surface {
                    window_id: wid,
                    event: SurfaceEventData::ModifiersChanged {
                        mods: Modifiers::NONE,
                    },
                });
            }
            if self.focused_window_id == Some(wid) {
                self.focused_window_id = None;
                self.deactivate_ime();
            }
            self.push_event(PendingEvent::Window {
                window_id: wid,
                event: WindowEvent::Blurred,
            });
            self.push_event(PendingEvent::Surface {
                window_id: wid,
                event: SurfaceEventData::Blur,
            });

            // Dismiss popover flyouts belonging to `wid` (or `wid` itself if it's a popover)
            // unless X11 focus moved directly into that popover or one of its descendants.
            let new_focus_wid = self
                .conn
                .get_input_focus()
                .ok()
                .and_then(|c| c.reply().ok())
                .and_then(|r| self.xid_to_window.get(&r.focus).copied());
            let to_close: Vec<u64> = self
                .windows
                .iter()
                .filter_map(|(&fid, w)| {
                    let is_pop =
                        w.visible && matches!(&w.kind, X11WindowKind::Flyout(f) if f.popover);
                    let related = fid == wid || w.parent_window_id == Some(wid);
                    if is_pop
                        && related
                        && !new_focus_wid.is_some_and(|nf| self.is_descendant_of(nf, fid))
                    {
                        Some(fid)
                    } else {
                        None
                    }
                })
                .collect();
            for fid in to_close {
                self.close_window_confirmed(fid);
            }
        }
    }

    fn on_button_event(&mut self, ev: x11rb::protocol::xproto::ButtonPressEvent, pressed: bool) {
        self.last_root_pointer_px = (ev.root_x, ev.root_y);
        self.has_root_pointer_px = true;
        let Some(&wid) = self.xid_to_window.get(&ev.event) else {
            return;
        };
        if pressed {
            self.dismiss_popover_flyouts_except(Some(wid));
        }
        let mods = self.keymap.modifiers_from_state(ev.state);
        self.update_modifiers(wid, mods);
        let scale = self.scale_factor.max(0.5);
        let x = f64::from(ev.event_x) / scale;
        let y = f64::from(ev.event_y) / scale;
        let time_seconds = self.elapsed_seconds();

        match classify_x11_button(ev.detail) {
            X11PointerButton::Button(button) => {
                if pressed {
                    let clicks = self.click_tracker.record_click(wid, button, (x, y));
                    self.push_event(PendingEvent::Surface {
                        window_id: wid,
                        event: SurfaceEventData::PointerDown {
                            x,
                            y,
                            button,
                            clicks,
                            mods,
                            pointer_kind: PointerKind::Mouse,
                            time_seconds,
                        },
                    });
                } else {
                    self.push_event(PendingEvent::Surface {
                        window_id: wid,
                        event: SurfaceEventData::PointerUp {
                            x,
                            y,
                            button,
                            mods,
                            pointer_kind: PointerKind::Mouse,
                            time_seconds,
                        },
                    });
                }
            }
            X11PointerButton::Scroll { dx, dy } if pressed => {
                self.push_event(PendingEvent::Surface {
                    window_id: wid,
                    event: SurfaceEventData::PointerScroll {
                        x,
                        y,
                        dx,
                        dy,
                        precise: false,
                        phase: ScrollPhase::None,
                        mods,
                        pointer_kind: PointerKind::Mouse,
                        time_seconds,
                    },
                });
            }
            _ => {}
        }
    }

    fn on_motion_notify(&mut self, ev: x11rb::protocol::xproto::MotionNotifyEvent) {
        self.last_root_pointer_px = (ev.root_x, ev.root_y);
        self.has_root_pointer_px = true;
        let Some(&wid) = self.xid_to_window.get(&ev.event) else {
            return;
        };
        let mods = self.keymap.modifiers_from_state(ev.state);
        self.update_modifiers(wid, mods);
        let scale = self.scale_factor.max(0.5);
        self.push_event(PendingEvent::Surface {
            window_id: wid,
            event: SurfaceEventData::PointerMove {
                x: f64::from(ev.event_x) / scale,
                y: f64::from(ev.event_y) / scale,
                mods,
                pointer_kind: PointerKind::Mouse,
                time_seconds: self.elapsed_seconds(),
            },
        });
    }

    fn on_key_event(
        &mut self,
        ev: x11rb::protocol::xproto::KeyPressEvent,
        pressed: bool,
        force_repeat: bool,
    ) {
        let Some(&wid) = self.xid_to_window.get(&ev.event) else {
            return;
        };
        let repeat = if pressed {
            force_repeat || self.pressed_keycodes[usize::from(ev.detail)]
        } else {
            false
        };
        self.pressed_keycodes[usize::from(ev.detail)] = pressed;

        let (keysym, key, physical_key, key_code, base_mods, _) =
            self.keymap.translate_key(ev.detail, ev.state);
        let mods = effective_modifiers_for_key(base_mods, keysym, pressed);
        self.update_modifiers(wid, mods);

        if pressed && key == Key::Escape && self.dismiss_popover_flyouts_except(None) {
            return;
        }

        #[cfg(feature = "ime-dbus")]
        if self.ime_active_window == Some(wid) && self.ime_worker.is_available() {
            let consumed = self.ime_worker.process_key_event(
                keysym,
                u32::from(ev.detail),
                u32::from(u16::from(ev.state)),
                !pressed,
                ev.time,
            );
            if consumed {
                return;
            }
        }

        let time_seconds = self.elapsed_seconds();
        if pressed {
            let text = keysym_to_utf8(keysym).filter(|s| is_direct_text_allowed(mods, s));
            self.push_event(PendingEvent::Surface {
                window_id: wid,
                event: SurfaceEventData::KeyPressed {
                    key,
                    physical_key,
                    key_code,
                    mods,
                    repeat,
                    text,
                    time_seconds,
                },
            });
        } else {
            self.push_event(PendingEvent::Surface {
                window_id: wid,
                event: SurfaceEventData::KeyReleased {
                    key,
                    physical_key,
                    key_code,
                    mods,
                    time_seconds,
                },
            });
        }
    }

    fn update_modifiers(&mut self, wid: u64, mods: Modifiers) {
        if self.modifiers != mods {
            self.modifiers = mods;
            self.push_event(PendingEvent::Surface {
                window_id: wid,
                event: SurfaceEventData::ModifiersChanged { mods },
            });
        }
    }

    fn on_net_wm_state_changed(&mut self, xid: Window) {
        let Some(&wid) = self.xid_to_window.get(&xid) else {
            return;
        };
        let states: Vec<u32> = self
            .conn
            .get_property(false, xid, self.atoms._NET_WM_STATE, self.atoms.ATOM, 0, 32)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|it| it.collect()))
            .unwrap_or_default();

        let is_max = states.contains(&self.atoms._NET_WM_STATE_MAXIMIZED_HORZ)
            && states.contains(&self.atoms._NET_WM_STATE_MAXIMIZED_VERT);
        let is_fs = states.contains(&self.atoms._NET_WM_STATE_FULLSCREEN);

        let (max_edge, fs_edge) = {
            let Some(win) = self.windows.get_mut(&wid) else {
                return;
            };
            let me = (win.maximized != is_max).then_some(is_max);
            let fe = (win.fullscreen != is_fs).then_some(is_fs);
            win.maximized = is_max;
            win.fullscreen = is_fs;
            (me, fe)
        };

        if let Some(m) = max_edge {
            self.push_event(PendingEvent::Window {
                window_id: wid,
                event: if m {
                    WindowEvent::Maximized
                } else {
                    WindowEvent::Unmaximized
                },
            });
        }
        if let Some(f) = fs_edge {
            self.push_event(PendingEvent::Window {
                window_id: wid,
                event: if f {
                    WindowEvent::EnteredFullscreen
                } else {
                    WindowEvent::LeftFullscreen
                },
            });
        }
    }

    fn on_client_message(&mut self, ev: x11rb::protocol::xproto::ClientMessageEvent) {
        let data = ev.data.as_data32();
        if ev.type_ == self.atoms.WM_PROTOCOLS {
            if data[0] == self.atoms.WM_DELETE_WINDOW
                && let Some(&wid) = self.xid_to_window.get(&ev.window)
            {
                self.push_event(PendingEvent::Window {
                    window_id: wid,
                    event: WindowEvent::ShouldClose,
                });
            } else if data[0] == self.atoms._NET_WM_PING {
                let mut reply = ev;
                reply.window = self.root;
                let _ = self.conn.send_event(
                    false,
                    self.root,
                    EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                    reply,
                );
                let _ = self.conn.flush();
            }
            return;
        }

        if let Some(paths_utf8) =
            self.dnd
                .handle_client_message(&*self.conn, &self.atoms, &self.clipboard, &ev)
        {
            self.push_event(PendingEvent::App(AppEvent::OpenFiles { paths_utf8 }));
        }
    }

    fn refresh_displays_and_notify(&mut self) {
        let updated = enumerate_displays(&*self.conn, self.screen_num, &self.atoms, self.scale_factor);
        if updated != self.displays {
            self.displays = updated;
            self.push_event(PendingEvent::App(AppEvent::DisplaysChanged));
        }
    }
}
