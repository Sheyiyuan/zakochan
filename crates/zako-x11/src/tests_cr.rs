//! Adversarial CR regression tests verifying X11 runtime invariants:
//! IME preedit cancel suppression, multibyte DeleteSurroundingText, ForwardKey upper-bit
//! modifiers, PRIMARY selection isolation, mapped maximize/fullscreen edge deferral,
//! Flyout reposition on show, entry dimension validation, and conn_error propagation.

use std::time::Duration;

use x11rb::protocol::xproto::ConnectionExt as _;
use zako_core::ime::CaretRect;
use zako_core::{CursorShape, Modifiers, Rect, Size};
use zako_desktop::{
    FlyoutAlign, FlyoutCreateParams, FlyoutSide, PendingEvent, PixelFormat, RuntimeConfig,
    RuntimeError, SurfaceEventData, TextInputParams, WindowCreateParams,
    cursor_shape_to_xcursor_names,
};

use crate::X11Runtime;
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

    // 4. IME events: empty preedit suppressed when inactive, cancel emitted when active,
    //    multibyte DeleteSurroundingText updates snapshot & emits non-negative byte range,
    //    ForwardKey preserves upper-bit Super2 modifier.
    rt.state.focused_window_id = Some(wid);
    rt.state.ime_active_window = Some(wid);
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
