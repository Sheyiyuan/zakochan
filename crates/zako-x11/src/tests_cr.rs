//! Adversarial CR regression tests verifying X11 runtime invariants:
//! IME preedit cancel suppression, multibyte DeleteSurroundingText, ForwardKey upper-bit
//! modifiers, PRIMARY selection isolation, mapped maximize/fullscreen edge deferral,
//! Flyout reposition on show, entry dimension validation, and conn_error propagation.

use std::time::Duration;

use x11rb::protocol::xproto::ConnectionExt as _;
use zako_core::ime::CaretRect;
use zako_core::{CursorShape, KeyboardInteractivity, Modifiers, Rect, Size};
use zako_desktop::{
    AppEvent, FlyoutAlign, FlyoutCreateParams, FlyoutSide, LayerCreateParams, PendingEvent,
    PixelFormat, RuntimeConfig, RuntimeError, SurfaceEventData, TextInputParams,
    WindowCreateParams, WindowEvent, cursor_shape_to_xcursor_names,
};

use crate::X11Runtime;
#[cfg(feature = "ime-dbus")]
use crate::ime::{FCITX_KEY_STATE_CTRL, FCITX_KEY_STATE_SUPER2, FcitxImeEvent};

#[test]
fn cursor_diagonal_fallbacks_do_not_invert_orientation() {
    let nwse = cursor_shape_to_xcursor_names(CursorShape::ResizeNWSE);
    assert!(nwse.contains(&"bd_double_arrow"));
    assert!(nwse.contains(&"size_fdiag"));
    assert!(!nwse.contains(&"fd_double_arrow"));

    let nesw = cursor_shape_to_xcursor_names(CursorShape::ResizeNESW);
    assert!(nesw.contains(&"fd_double_arrow"));
    assert!(nesw.contains(&"size_bdiag"));
    assert!(!nesw.contains(&"bd_double_arrow"));
}

#[test]
fn live_x11_cr_regressions_ime_clipboard_flyout_surface_and_conn_error() {
    if std::env::var_os("DISPLAY").is_none() {
        return;
    }

    let (mut rt, _ctrl) = X11Runtime::new(RuntimeConfig {
        name: "zako-x11-cr-test".into(),
        app_id: "com.sheyiyuan.zakochan.crtest".into(),
        flags: 0,
    })
    .expect("X11Runtime::new failed on live DISPLAY");

    let wid = rt
        .create_window(WindowCreateParams {
            flags: 0,
            title: "CR Test".into(),
            app_id: String::new(),
            parent_window_id: None,
            layer: None,
            flyout: None,
            bounds: Rect::new(100, 120, 200, 150),
            min_size: Size::default(),
            max_size: Size::default(),
        })
        .expect("create_window failed");
    rt.show_window(wid, true).expect("show_window failed");

    // 1. Mapped window maximize/fullscreen does NOT mutate cached flags before WM property edge.
    assert!(!rt.state.windows[&wid].maximized);
    assert!(!rt.state.windows[&wid].fullscreen);
    rt.set_window_maximized(wid, true).unwrap();
    rt.set_window_fullscreen(wid, true).unwrap();
    assert!(
        !rt.state.windows[&wid].maximized,
        "mapped maximize must wait for _NET_WM_STATE PropertyNotify edge"
    );
    assert!(
        !rt.state.windows[&wid].fullscreen,
        "mapped fullscreen must wait for _NET_WM_STATE PropertyNotify edge"
    );

    // 2. Entry dimension check rejects > i16::MAX without touching surface state.
    let err = rt.surface_present_damage(
        wid,
        &[0u8; 16],
        4,
        40_000,
        1,
        PixelFormat::PremulBgra8,
        &[],
    );
    assert!(matches!(err, Err(RuntimeError::InvalidArg(_))));

    // 3. Flyout recalculates bounds against parent's latest bounds on show_window.
    let fid = rt
        .create_window(WindowCreateParams {
            flags: 0,
            title: "CR Flyout".into(),
            app_id: String::new(),
            parent_window_id: Some(wid),
            layer: None,
            flyout: Some(FlyoutCreateParams {
                parent_window_id: Some(wid),
                tray_id: None,
                anchor: Rect::new(10, 10, 20, 20),
                gap: 4,
                side: FlyoutSide::Bottom,
                align: FlyoutAlign::Start,
                focusable: false,
                popover: true,
            }),
            bounds: Rect::new(0, 0, 80, 40),
            min_size: Size::default(),
            max_size: Size::default(),
        })
        .expect("create flyout failed");
    rt.set_window_bounds(wid, Rect::new(300, 250, 200, 150))
        .unwrap();
    rt.show_window(fid, true).unwrap();
    let fbounds = rt.get_window_bounds(fid).unwrap();
    assert_eq!(fbounds.x, 310);
    assert_eq!(fbounds.y, 284);

    // 4. Text input & IME events.
    rt.state.focused_window_id = Some(wid);
    rt.surface_set_text_input(
        wid,
        TextInputParams {
            active: true,
            no_input_method: false,
            multiline: false,
            secure: false,
            caret: CaretRect::new(12, 14, 2, 18),
            surrounding_text: "你好世界".into(),
            cursor_byte: 6,
            anchor_byte: 6,
            keyboard_kind: 0,
            return_key_kind: 0,
            capitalize_kind: 0,
            autocorrect_kind: 0,
        },
    )
    .unwrap();
    rt.state.pending_events.clear();

    #[cfg(feature = "ime-dbus")]
    {
        rt.state.ime_active_window = Some(wid);

        // Empty preedit while ime_has_preedit == false -> suppressed.
        rt.state.handle_ime_event(FcitxImeEvent::Preedit {
            text: String::new(),
            cursor_byte: -1,
        });
        assert!(rt.state.pending_events.is_empty());

        // Non-empty preedit -> then empty preedit emits canceled=true.
        rt.state.handle_ime_event(FcitxImeEvent::Preedit {
            text: "ni".into(),
            cursor_byte: 2,
        });
        rt.state.handle_ime_event(FcitxImeEvent::Preedit {
            text: String::new(),
            cursor_byte: -1,
        });
        let ev1 = rt.pop_pending_event().unwrap();
        let ev2 = rt.pop_pending_event().unwrap();
        assert!(matches!(
            ev1,
            PendingEvent::Surface {
                event: SurfaceEventData::TextComposition {
                    ref text,
                    canceled: false,
                    ..
                },
                ..
            } if text == "ni"
        ));
        assert!(matches!(
            ev2,
            PendingEvent::Surface {
                event: SurfaceEventData::TextComposition {
                    ref text,
                    canceled: true,
                    ..
                },
                ..
            } if text.is_empty()
        ));

        // DeleteSurroundingText(-1, 1) on "你好世界" at byte 6 deletes "好" (bytes 3..6).
        rt.state.handle_ime_event(FcitxImeEvent::DeleteSurrounding {
            offset_chars: -1,
            nchar: 1,
        });
        let del_ev = rt.pop_pending_event().unwrap();
        assert!(matches!(
            del_ev,
            PendingEvent::Surface {
                event: SurfaceEventData::TextInput {
                    ref text,
                    replace: Some((3, 6)),
                },
                ..
            } if text.is_empty()
        ));
        let ti = rt.state.windows[&wid].text_input.as_ref().unwrap();
        assert_eq!(ti.surrounding_text, "你世界");
        assert_eq!(ti.cursor_byte, 3);

        // ForwardKey with Ctrl + Super2 (1 << 26) retains Super modifier.
        rt.state.handle_ime_event(FcitxImeEvent::ForwardKey {
            keysym: 0x0061,
            state: FCITX_KEY_STATE_CTRL | FCITX_KEY_STATE_SUPER2,
            is_release: false,
        });
        let fk_ev = rt.pop_pending_event().unwrap();
        assert!(matches!(
            fk_ev,
            PendingEvent::Surface {
                event: SurfaceEventData::KeyPressed { mods, .. },
                ..
            } if mods == Modifiers::CTRL.union(Modifiers::SUPER)
        ));
    }

    // 4b. X11 request_activation_token rejects NUL app_id, validates window_id,
    // and emits token: None uniformly.
    assert!(!rt.has_layer_shell());
    assert!(!rt.has_activation());
    assert!(matches!(
        rt.request_activation_token(wid, Some("org.example\0bad")),
        Err(RuntimeError::InvalidArg(_))
    ));
    assert!(matches!(
        rt.request_activation_token(999_999, Some("org.example.none")),
        Err(RuntimeError::NotFound)
    ));
    // Mutual exclusion of layer && flyout.
    assert!(matches!(
        rt.create_window(WindowCreateParams {
            layer: Some(LayerCreateParams::default()),
            flyout: Some(FlyoutCreateParams::default()),
            ..WindowCreateParams::default()
        }),
        Err(RuntimeError::InvalidArg(_))
    ));

    // 4c. show_window(wid, true) sets _NET_WM_USER_TIME=0; subsequent show_window(wid, false)
    // deletes _NET_WM_USER_TIME so the window can regain focus.
    let xid = rt.state.windows[&wid].xid;
    let user_time_before = rt
        .state
        .conn
        .get_property(
            false,
            xid,
            rt.state.atoms._NET_WM_USER_TIME,
            rt.state.atoms.CARDINAL,
            0,
            1,
        )
        .unwrap()
        .reply()
        .unwrap();
    assert_eq!(user_time_before.value32().and_then(|mut it| it.next()), Some(0));
    rt.show_window(wid, false).unwrap();
    let user_time_after = rt
        .state
        .conn
        .get_property(
            false,
            xid,
            rt.state.atoms._NET_WM_USER_TIME,
            rt.state.atoms.CARDINAL,
            0,
            1,
        )
        .unwrap()
        .reply()
        .unwrap();
    assert_eq!(user_time_after.length, 0, "_NET_WM_USER_TIME must be cleared on active show");

    // 4d. hide_window while focused clears pressed_keycodes/modifiers and emits Blurred + Blur.
    rt.state.windows.get_mut(&wid).unwrap().focused = true;
    rt.state.focused_window_id = Some(wid);
    rt.state.pressed_keycodes[38] = true;
    rt.state.modifiers = Modifiers::CTRL;
    rt.state.pending_events.clear();
    rt.hide_window(wid).unwrap();
    assert!(!rt.state.pressed_keycodes[38]);
    assert_eq!(rt.state.modifiers, Modifiers::NONE);
    let mut saw_blurred = false;
    let mut saw_blur = false;
    let mut saw_hidden = false;
    while let Some(ev) = rt.pop_pending_event() {
        match ev {
            PendingEvent::Window {
                window_id,
                event: WindowEvent::Blurred,
            } if window_id == wid => saw_blurred = true,
            PendingEvent::Surface {
                window_id,
                event: SurfaceEventData::Blur,
            } if window_id == wid => saw_blur = true,
            PendingEvent::Surface {
                window_id,
                event: SurfaceEventData::Hidden,
            } if window_id == wid => saw_hidden = true,
            _ => {}
        }
    }
    assert!(saw_blurred && saw_blur && saw_hidden);

    // 4e. set_layer_keyboard_interactivity works on Layer windows and rejects Toplevel.
    assert!(matches!(
        rt.set_layer_keyboard_interactivity(wid, KeyboardInteractivity::Exclusive),
        Err(RuntimeError::Unsupported(_))
    ));
    let layer_wid = rt
        .create_window(WindowCreateParams {
            layer: Some(LayerCreateParams {
                keyboard: KeyboardInteractivity::OnDemand,
                ..LayerCreateParams::default()
            }),
            bounds: Rect::new(0, 0, 320, 120),
            ..WindowCreateParams::default()
        })
        .expect("create layer window on X11 failed");
    rt.set_layer_keyboard_interactivity(layer_wid, KeyboardInteractivity::Exclusive)
        .expect("set_layer_keyboard_interactivity on X11 layer failed");
    assert!(rt.state.windows[&layer_wid].focusable);
    rt.set_layer_keyboard_interactivity(layer_wid, KeyboardInteractivity::None)
        .unwrap();
    assert!(!rt.state.windows[&layer_wid].focusable);
    let _ = rt.destroy_window(layer_wid);

    rt.state.pending_events.clear();
    let req1 = rt
        .request_activation_token(wid, Some("org.example.launched"))
        .expect("X11 request_activation_token should succeed for valid window");
    let req2 = rt
        .request_activation_token(wid, None)
        .expect("second X11 request_activation_token should succeed");
    assert_eq!(req2, req1 + 1);
    assert_eq!(
        rt.pop_pending_event(),
        Some(PendingEvent::App(AppEvent::ActivationToken {
            request_id: req1,
            token: None,
        }))
    );
    assert_eq!(
        rt.pop_pending_event(),
        Some(PendingEvent::App(AppEvent::ActivationToken {
            request_id: req2,
            token: None,
        }))
    );

    // 5. Clipboard write_text / clear must NOT hijack PRIMARY selection owner.
    let primary_before = rt
        .state
        .conn
        .get_selection_owner(rt.state.atoms.PRIMARY)
        .unwrap()
        .reply()
        .unwrap()
        .owner;
    rt.clipboard_write_text("clipboard-only".into()).unwrap();
    let primary_after_write = rt
        .state
        .conn
        .get_selection_owner(rt.state.atoms.PRIMARY)
        .unwrap()
        .reply()
        .unwrap()
        .owner;
    assert_ne!(primary_after_write, rt.state.clipboard.selection_window);
    assert_eq!(primary_after_write, primary_before);
    rt.clipboard_clear().unwrap();

    // 6. Connection error recorded on X11State propagates immediately out of dispatch_once.
    rt.state.conn_error = Some("simulated X server disconnect".into());
    assert!(matches!(
        rt.dispatch_once(Some(Duration::ZERO)),
        Err(RuntimeError::Backend(_))
    ));
}
