//! Synchronous main-thread callback draining with zero held `RefCell` borrows.

use zako_desktop::{AppEvent, PendingEvent, SurfaceEventData, TrayEvent, WindowEvent};

use crate::abi::*;
use crate::{CallbackDepthGuard, ZakoApp};

/// Drain all queued [`PendingEvent`] items from `app.runtime`, releasing the
/// `RefCell` borrow BEFORE invoking each C callback so callbacks may freely
/// re-enter `zako_*` APIs or nested `zako_app_step`.
pub(crate) fn drain_pending_callbacks(app: &ZakoApp) {
    let _cb_guard = CallbackDepthGuard::enter(app);
    loop {
        let next = match app.runtime.try_borrow_mut() {
            Ok(mut rt) => rt.pop_pending_event(),
            Err(_) => break,
        };
        let Some(event) = next else {
            break;
        };
        match event {
            PendingEvent::App(app_ev) => {
                let res = dispatch_app_callback(&app.callbacks, &app_ev);
                if matches!(app_ev, AppEvent::QuitRequested) {
                    let allow = app.callbacks.on_app_event.is_none()
                        || (res & ZAKO_EVENT_CONSUMED) != 0;
                    if let Ok(mut rt) = app.runtime.try_borrow_mut() {
                        if allow {
                            rt.confirm_quit();
                        } else {
                            rt.cancel_quit();
                        }
                    }
                }
            }
            PendingEvent::Window { window_id, event } => {
                let res = dispatch_window_callback(&app.callbacks, window_id, event);
                if matches!(event, WindowEvent::ShouldClose) {
                    let allow = app.callbacks.on_window_event.is_none()
                        || (res & ZAKO_EVENT_CONSUMED) != 0;
                    if allow && let Ok(mut rt) = app.runtime.try_borrow_mut() {
                        rt.close_window_confirmed(window_id);
                    }
                }
            }
            PendingEvent::Surface { window_id, event } => {
                dispatch_surface_with_text_followup(&app.callbacks, window_id, &event, || {
                    app.runtime
                        .try_borrow()
                        .is_ok_and(|rt| rt.has_window(window_id))
                });
            }
            PendingEvent::Tray { tray_id, event } => {
                let _ = dispatch_tray_callback(&app.callbacks, tray_id, &event);
            }
            _ => {}
        }
    }
    if let Ok(rt) = app.runtime.try_borrow() {
        rt.flush();
    }
}

fn dispatch_surface_with_text_followup(
    cbs: &ZakoAppCallbacks,
    window_id: u64,
    event: &SurfaceEventData,
    window_alive: impl FnOnce() -> bool,
) {
    let res = dispatch_surface_callback(cbs, window_id, event);
    if let SurfaceEventData::KeyPressed {
        text: Some(text), ..
    } = event
        && (res & ZAKO_EVENT_HANDLED) == 0
        && window_alive()
    {
        let text_ev = SurfaceEventData::TextInput {
            text: text.clone(),
            replace: None,
        };
        let _ = dispatch_surface_callback(cbs, window_id, &text_ev);
    }
}

pub(crate) fn dispatch_app_callback(cbs: &ZakoAppCallbacks, ev: &AppEvent) -> u8 {
    let Some(cb) = cbs.on_app_event else {
        return ZAKO_EVENT_IGNORED;
    };
    let (kind, flags, text) = match ev {
        AppEvent::Ready => (ZAKO_APP_EVENT_READY, 0, ZakoStr::default()),
        AppEvent::Dispatch => (ZAKO_APP_EVENT_DISPATCH, 0, ZakoStr::default()),
        AppEvent::QuitRequested => (ZAKO_APP_EVENT_QUIT_REQUESTED, 0, ZakoStr::default()),
        AppEvent::Terminating => (ZAKO_APP_EVENT_TERMINATING, 0, ZakoStr::default()),
        AppEvent::ThemeChanged { is_dark } => (
            ZAKO_APP_EVENT_THEME_CHANGED,
            if *is_dark { ZAKO_APP_EVENT_FLAG_DARK } else { 0 },
            ZakoStr::default(),
        ),
        AppEvent::DisplaysChanged => (ZAKO_APP_EVENT_DISPLAYS_CHANGED, 0, ZakoStr::default()),
        AppEvent::OpenFiles { paths_utf8 } => (
            ZAKO_APP_EVENT_OPEN_FILES,
            0,
            ZakoStr::from_utf8_str(paths_utf8),
        ),
        AppEvent::ActivationToken { .. } => return ZAKO_EVENT_IGNORED,
        _ => return ZAKO_EVENT_IGNORED,
    };
    let c_ev = ZakoAppEvent {
        kind,
        flags,
        text,
        reserved: 0,
    };
    cb(cbs.user_data, &c_ev)
}

fn dispatch_window_callback(cbs: &ZakoAppCallbacks, window_id: u64, ev: WindowEvent) -> u8 {
    let Some(cb) = cbs.on_window_event else {
        return ZAKO_EVENT_IGNORED;
    };
    let (kind, bounds) = match ev {
        WindowEvent::ShouldClose => (ZAKO_WIN_EVENT_SHOULD_CLOSE, ZakoRect::default()),
        WindowEvent::Closed => (ZAKO_WIN_EVENT_CLOSED, ZakoRect::default()),
        WindowEvent::Focused => (ZAKO_WIN_EVENT_FOCUSED, ZakoRect::default()),
        WindowEvent::Blurred => (ZAKO_WIN_EVENT_BLURRED, ZakoRect::default()),
        WindowEvent::Resized(r) => (ZAKO_WIN_EVENT_RESIZED, r.into()),
        WindowEvent::Moved(r) => (ZAKO_WIN_EVENT_MOVED, r.into()),
        WindowEvent::Maximized => (ZAKO_WIN_EVENT_MAXIMIZED, ZakoRect::default()),
        WindowEvent::Unmaximized => (ZAKO_WIN_EVENT_UNMAXIMIZED, ZakoRect::default()),
        WindowEvent::EnteredFullscreen => (ZAKO_WIN_EVENT_ENTERED_FULLSCREEN, ZakoRect::default()),
        WindowEvent::LeftFullscreen => (ZAKO_WIN_EVENT_LEFT_FULLSCREEN, ZakoRect::default()),
        _ => return ZAKO_EVENT_IGNORED,
    };
    let c_ev = ZakoWindowEvent {
        kind,
        _pad: 0,
        bounds,
        reserved: 0,
    };
    cb(cbs.user_data, window_id, &c_ev)
}

pub(crate) fn dispatch_surface_callback(
    cbs: &ZakoAppCallbacks,
    window_id: u64,
    ev: &SurfaceEventData,
) -> u8 {
    let Some(cb) = cbs.on_surface_event else {
        return ZAKO_EVENT_IGNORED;
    };
    let c_ev = match ev {
        SurfaceEventData::Frame { time_seconds } => ZakoSurfaceEvent {
            kind: ZAKO_SURF_EVENT_FRAME,
            time_seconds: *time_seconds,
            ..Default::default()
        },
        SurfaceEventData::Resize {
            width,
            height,
            scale,
            refresh_hz,
        } => ZakoSurfaceEvent {
            kind: ZAKO_SURF_EVENT_RESIZE,
            x: *width,
            y: *height,
            scale: *scale,
            refresh_hz: *refresh_hz,
            ..Default::default()
        },
        SurfaceEventData::PointerMove {
            x,
            y,
            mods,
            pointer_kind,
            time_seconds,
        } => ZakoSurfaceEvent {
            kind: ZAKO_SURF_EVENT_POINTER_MOVE,
            x: *x,
            y: *y,
            mods: mods.bits(),
            pointer_kind: *pointer_kind as u8,
            time_seconds: *time_seconds,
            ..Default::default()
        },
        SurfaceEventData::PointerDown {
            x,
            y,
            button,
            clicks,
            mods,
            pointer_kind,
            time_seconds,
        } => ZakoSurfaceEvent {
            kind: ZAKO_SURF_EVENT_POINTER_DOWN,
            x: *x,
            y: *y,
            button: *button as u8,
            clicks: *clicks,
            mods: mods.bits(),
            pointer_kind: *pointer_kind as u8,
            time_seconds: *time_seconds,
            ..Default::default()
        },
        SurfaceEventData::PointerUp {
            x,
            y,
            button,
            mods,
            pointer_kind,
            time_seconds,
        } => ZakoSurfaceEvent {
            kind: ZAKO_SURF_EVENT_POINTER_UP,
            x: *x,
            y: *y,
            button: *button as u8,
            mods: mods.bits(),
            pointer_kind: *pointer_kind as u8,
            time_seconds: *time_seconds,
            ..Default::default()
        },
        SurfaceEventData::PointerLeave {
            x,
            y,
            mods,
            pointer_kind,
            time_seconds,
        } => ZakoSurfaceEvent {
            kind: ZAKO_SURF_EVENT_POINTER_LEAVE,
            x: *x,
            y: *y,
            mods: mods.bits(),
            pointer_kind: *pointer_kind as u8,
            time_seconds: *time_seconds,
            ..Default::default()
        },
        SurfaceEventData::PointerCancel {
            x,
            y,
            mods,
            pointer_kind,
            time_seconds,
        } => ZakoSurfaceEvent {
            kind: ZAKO_SURF_EVENT_POINTER_CANCEL,
            x: *x,
            y: *y,
            mods: mods.bits(),
            pointer_kind: *pointer_kind as u8,
            time_seconds: *time_seconds,
            ..Default::default()
        },
        SurfaceEventData::PointerScroll {
            x,
            y,
            dx,
            dy,
            precise,
            phase,
            mods,
            pointer_kind,
            time_seconds,
        } => ZakoSurfaceEvent {
            kind: ZAKO_SURF_EVENT_POINTER_SCROLL,
            flags: if *precise { ZAKO_SURF_FLAG_PRECISE } else { 0 },
            x: *x,
            y: *y,
            dx: *dx,
            dy: *dy,
            scroll_phase: *phase as u8,
            mods: mods.bits(),
            pointer_kind: *pointer_kind as u8,
            time_seconds: *time_seconds,
            ..Default::default()
        },
        SurfaceEventData::KeyPressed {
            key,
            physical_key,
            key_code,
            mods,
            repeat,
            text,
            time_seconds,
        } => ZakoSurfaceEvent {
            kind: ZAKO_SURF_EVENT_KEY_PRESSED,
            flags: if *repeat { ZAKO_SURF_FLAG_REPEAT } else { 0 },
            key: *key as u16,
            physical_key: *physical_key as u16,
            key_code: *key_code,
            mods: mods.bits(),
            text: text.as_deref().map(ZakoStr::from_utf8_str).unwrap_or_default(),
            time_seconds: *time_seconds,
            ..Default::default()
        },
        SurfaceEventData::KeyReleased {
            key,
            physical_key,
            key_code,
            mods,
            time_seconds,
        } => ZakoSurfaceEvent {
            kind: ZAKO_SURF_EVENT_KEY_RELEASED,
            key: *key as u16,
            physical_key: *physical_key as u16,
            key_code: *key_code,
            mods: mods.bits(),
            time_seconds: *time_seconds,
            ..Default::default()
        },
        SurfaceEventData::ModifiersChanged { mods } => ZakoSurfaceEvent {
            kind: ZAKO_SURF_EVENT_MODIFIERS_CHANGED,
            mods: mods.bits(),
            ..Default::default()
        },
        SurfaceEventData::TextInput { text, replace } => {
            let (flags, replace_start, replace_end) = match replace {
                Some((start, end)) => (ZAKO_SURF_FLAG_HAS_REPLACE, *start, *end),
                None => (0, 0, 0),
            };
            ZakoSurfaceEvent {
                kind: ZAKO_SURF_EVENT_TEXT_INPUT,
                flags,
                text: ZakoStr::from_utf8_str(text),
                replace_start,
                replace_end,
                ..Default::default()
            }
        }
        SurfaceEventData::TextComposition {
            text,
            caret_begin_byte,
            caret_end_byte,
            has_caret,
            canceled,
        } => {
            let mut flags = 0u32;
            if *has_caret {
                flags |= ZAKO_SURF_FLAG_HAS_CARET;
            }
            if *canceled {
                flags |= ZAKO_SURF_FLAG_CANCELED;
            }
            ZakoSurfaceEvent {
                kind: ZAKO_SURF_EVENT_TEXT_COMPOSITION,
                flags,
                text: ZakoStr::from_utf8_str(text),
                caret_begin_byte: *caret_begin_byte,
                caret_end_byte: *caret_end_byte,
                ..Default::default()
            }
        }
        SurfaceEventData::Focus => ZakoSurfaceEvent {
            kind: ZAKO_SURF_EVENT_FOCUS,
            ..Default::default()
        },
        SurfaceEventData::Blur => ZakoSurfaceEvent {
            kind: ZAKO_SURF_EVENT_BLUR,
            ..Default::default()
        },
        SurfaceEventData::Shown => ZakoSurfaceEvent {
            kind: ZAKO_SURF_EVENT_SHOWN,
            ..Default::default()
        },
        SurfaceEventData::Hidden => ZakoSurfaceEvent {
            kind: ZAKO_SURF_EVENT_HIDDEN,
            ..Default::default()
        },
        SurfaceEventData::Renew => ZakoSurfaceEvent {
            kind: ZAKO_SURF_EVENT_RENEW,
            ..Default::default()
        },
        _ => return ZAKO_EVENT_IGNORED,
    };
    cb(cbs.user_data, window_id, &c_ev)
}

fn dispatch_tray_callback(cbs: &ZakoAppCallbacks, tray_id: u64, ev: &TrayEvent) -> u8 {
    let Some(cb) = cbs.on_tray_event else {
        return ZAKO_EVENT_IGNORED;
    };
    let (kind, menu_item_id, tok) = match ev {
        TrayEvent::Clicked { activation_token } => {
            (ZAKO_TRAY_EVENT_CLICKED, 0, activation_token.as_deref())
        }
        TrayEvent::RightClicked { activation_token } => {
            (ZAKO_TRAY_EVENT_RIGHT_CLICKED, 0, activation_token.as_deref())
        }
        TrayEvent::MenuWillOpen => (ZAKO_TRAY_EVENT_MENU_WILL_OPEN, 0, None),
        TrayEvent::MenuItemClicked {
            menu_item_id,
            activation_token,
        } => (
            ZAKO_TRAY_EVENT_MENU_ITEM_CLICKED,
            *menu_item_id,
            activation_token.as_deref(),
        ),
        _ => return ZAKO_EVENT_IGNORED,
    };
    let c_ev = ZakoTrayEvent {
        kind,
        menu_item_id,
        activation_token: tok.map(ZakoStr::from_utf8_str).unwrap_or_default(),
        reserved: 0,
    };
    cb(cbs.user_data, tray_id, &c_ev)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use zako_core::{Modifiers, input::Key};

    struct RecordedEvents {
        kinds: RefCell<Vec<u32>>,
        return_flags: u8,
    }

    extern "C" fn record_surface_event(
        user_data: usize,
        _window_id: u64,
        ev: *const ZakoSurfaceEvent,
    ) -> u8 {
        let rec = unsafe { &*(user_data as *const RecordedEvents) };
        let ev = unsafe { &*ev };
        rec.kinds.borrow_mut().push(ev.kind);
        rec.return_flags
    }

    #[test]
    fn key_pressed_handled_suppresses_text_input_followup() {
        let key_ev = SurfaceEventData::KeyPressed {
            key: Key::KeyA,
            physical_key: Key::KeyA,
            key_code: 0x04,
            mods: Modifiers::NONE,
            repeat: false,
            text: Some("a".into()),
            time_seconds: 1.0,
        };

        let ignored = RecordedEvents {
            kinds: RefCell::new(Vec::new()),
            return_flags: ZAKO_EVENT_IGNORED,
        };
        let cbs_ignored = ZakoAppCallbacks {
            struct_size: std::mem::size_of::<ZakoAppCallbacks>() as u32,
            _pad: 0,
            user_data: (&raw const ignored) as usize,
            on_app_event: None,
            on_window_event: None,
            on_surface_event: Some(record_surface_event),
            on_tray_event: None,
        };
        dispatch_surface_with_text_followup(&cbs_ignored, 1, &key_ev, || true);
        assert_eq!(
            *ignored.kinds.borrow(),
            vec![ZAKO_SURF_EVENT_KEY_PRESSED, ZAKO_SURF_EVENT_TEXT_INPUT]
        );

        let handled = RecordedEvents {
            kinds: RefCell::new(Vec::new()),
            return_flags: ZAKO_EVENT_CONSUMED | ZAKO_EVENT_HANDLED,
        };
        let cbs_handled = ZakoAppCallbacks {
            struct_size: std::mem::size_of::<ZakoAppCallbacks>() as u32,
            _pad: 0,
            user_data: (&raw const handled) as usize,
            on_app_event: None,
            on_window_event: None,
            on_surface_event: Some(record_surface_event),
            on_tray_event: None,
        };
        dispatch_surface_with_text_followup(&cbs_handled, 1, &key_ev, || true);
        assert_eq!(*handled.kinds.borrow(), vec![ZAKO_SURF_EVENT_KEY_PRESSED]);

        // Also verify Renew dispatches ZAKO_SURF_EVENT_RENEW.
        handled.kinds.borrow_mut().clear();
        dispatch_surface_with_text_followup(&cbs_handled, 1, &SurfaceEventData::Renew, || true);
        assert_eq!(*handled.kinds.borrow(), vec![ZAKO_SURF_EVENT_RENEW]);
    }
}
