//! M2 (`ZK-003`) LP64 ABI layout, event dispatch, and live Wayland end-to-end tests.

use super::*;
use std::cell::RefCell;
use std::mem::{align_of, offset_of, size_of};
use std::thread;
use zako_core::{
    Modifiers,
    input::{Key, PointerKind},
};
use zako_wayland::{AppEvent, SurfaceEventData};

use crate::dispatch::{dispatch_app_callback, dispatch_surface_callback};

#[test]
#[cfg(target_pointer_width = "64")]
fn m2_additive_portal_struct_layouts_match_lp64_contract() {
    assert_eq!(
        (
            size_of::<ZakoFileDialogConfig>(),
            align_of::<ZakoFileDialogConfig>()
        ),
        (88, 8)
    );
    assert_eq!(offset_of!(ZakoFileDialogConfig, struct_size), 0);
    assert_eq!(offset_of!(ZakoFileDialogConfig, flags), 4);
    assert_eq!(offset_of!(ZakoFileDialogConfig, title), 8);
    assert_eq!(offset_of!(ZakoFileDialogConfig, accept_label), 24);
    assert_eq!(offset_of!(ZakoFileDialogConfig, directory), 40);
    assert_eq!(offset_of!(ZakoFileDialogConfig, default_name), 56);
    assert_eq!(offset_of!(ZakoFileDialogConfig, filters_spec), 72);

    assert_eq!(
        (
            size_of::<ZakoNotificationConfig>(),
            align_of::<ZakoNotificationConfig>()
        ),
        (56, 8)
    );
    assert_eq!(offset_of!(ZakoNotificationConfig, struct_size), 0);
    assert_eq!(offset_of!(ZakoNotificationConfig, flags), 4);
    assert_eq!(offset_of!(ZakoNotificationConfig, id), 8);
    assert_eq!(offset_of!(ZakoNotificationConfig, title), 24);
    assert_eq!(offset_of!(ZakoNotificationConfig, body), 40);
}

#[test]
fn m2_ime_touch_key_release_and_open_files_dispatch_fields() {
    struct CapturedSurfaceEvent {
        kind: u32,
        flags: u32,
        replace_start: i32,
        replace_end: i32,
        caret_begin_byte: i32,
        caret_end_byte: i32,
        pointer_kind: u8,
        key: u16,
        text: String,
    }

    struct Capture {
        surface_events: RefCell<Vec<CapturedSurfaceEvent>>,
        app_events: RefCell<Vec<(u32, String)>>,
    }

    extern "C" fn on_app(user_data: usize, ev: *const ZakoAppEvent) -> u8 {
        let cap = unsafe { &*(user_data as *const Capture) };
        let ev = unsafe { &*ev };
        let text = if ev.text.len == 0 {
            String::new()
        } else {
            unsafe {
                std::str::from_utf8(std::slice::from_raw_parts(ev.text.ptr, ev.text.len))
                    .unwrap()
                    .to_owned()
            }
        };
        cap.app_events.borrow_mut().push((ev.kind, text));
        ZAKO_EVENT_CONSUMED
    }

    extern "C" fn on_surf(user_data: usize, _win: u64, ev: *const ZakoSurfaceEvent) -> u8 {
        let cap = unsafe { &*(user_data as *const Capture) };
        let ev = unsafe { &*ev };
        let text = if ev.text.len == 0 {
            String::new()
        } else {
            unsafe {
                std::str::from_utf8(std::slice::from_raw_parts(ev.text.ptr, ev.text.len))
                    .unwrap()
                    .to_owned()
            }
        };
        cap.surface_events.borrow_mut().push(CapturedSurfaceEvent {
            kind: ev.kind,
            flags: ev.flags,
            replace_start: ev.replace_start,
            replace_end: ev.replace_end,
            caret_begin_byte: ev.caret_begin_byte,
            caret_end_byte: ev.caret_end_byte,
            pointer_kind: ev.pointer_kind,
            key: ev.key,
            text,
        });
        ZAKO_EVENT_CONSUMED
    }

    let cap = Capture {
        surface_events: RefCell::new(Vec::new()),
        app_events: RefCell::new(Vec::new()),
    };
    let cbs = ZakoAppCallbacks {
        struct_size: size_of::<ZakoAppCallbacks>() as u32,
        _pad: 0,
        user_data: (&raw const cap) as usize,
        on_app_event: Some(on_app),
        on_window_event: None,
        on_surface_event: Some(on_surf),
        on_tray_event: None,
    };

    dispatch_surface_callback(
        &cbs,
        1,
        &SurfaceEventData::TextInput {
            text: "你好".into(),
            replace: Some((3, 6)),
        },
    );
    dispatch_surface_callback(
        &cbs,
        1,
        &SurfaceEventData::TextComposition {
            text: "nihao".into(),
            caret_begin_byte: 0,
            caret_end_byte: 5,
            has_caret: true,
            canceled: false,
        },
    );
    dispatch_surface_callback(
        &cbs,
        1,
        &SurfaceEventData::TextComposition {
            text: String::new(),
            caret_begin_byte: -1,
            caret_end_byte: -1,
            has_caret: false,
            canceled: true,
        },
    );
    dispatch_surface_callback(
        &cbs,
        1,
        &SurfaceEventData::PointerCancel {
            x: 10.0,
            y: 20.0,
            mods: Modifiers::NONE,
            pointer_kind: PointerKind::Touch,
            time_seconds: 0.0,
        },
    );
    dispatch_surface_callback(
        &cbs,
        1,
        &SurfaceEventData::KeyReleased {
            key: Key::Enter,
            physical_key: Key::Enter,
            key_code: 0x28,
            mods: Modifiers::CTRL,
            time_seconds: 1.5,
        },
    );
    dispatch_app_callback(
        &cbs,
        &AppEvent::OpenFiles {
            paths_utf8: "/tmp/a.png\n/tmp/b.png".into(),
        },
    );

    let se = cap.surface_events.borrow();
    assert_eq!(se.len(), 5);
    assert_eq!(se[0].kind, ZAKO_SURF_EVENT_TEXT_INPUT);
    assert_eq!(se[0].flags, ZAKO_SURF_FLAG_HAS_REPLACE);
    assert_eq!((se[0].replace_start, se[0].replace_end), (3, 6));
    assert_eq!(se[0].text, "你好");

    assert_eq!(se[1].kind, ZAKO_SURF_EVENT_TEXT_COMPOSITION);
    assert_eq!(se[1].flags, ZAKO_SURF_FLAG_HAS_CARET);
    assert_eq!((se[1].caret_begin_byte, se[1].caret_end_byte), (0, 5));
    assert_eq!(se[1].text, "nihao");

    assert_eq!(se[2].kind, ZAKO_SURF_EVENT_TEXT_COMPOSITION);
    assert_eq!(se[2].flags, ZAKO_SURF_FLAG_CANCELED);
    assert_eq!((se[2].caret_begin_byte, se[2].caret_end_byte), (-1, -1));

    assert_eq!(se[3].kind, ZAKO_SURF_EVENT_POINTER_CANCEL);
    assert_eq!(se[3].pointer_kind, ZAKO_POINTER_TOUCH);

    assert_eq!(se[4].kind, ZAKO_SURF_EVENT_KEY_RELEASED);
    assert_eq!(se[4].key, ZAKO_KEY_ENTER);

    let ae = cap.app_events.borrow();
    assert_eq!(ae.len(), 1);
    assert_eq!(ae[0].0, ZAKO_APP_EVENT_OPEN_FILES);
    assert_eq!(ae[0].1, "/tmp/a.png\n/tmp/b.png");
}

#[test]
fn wayland_m2_desktop_popup_ime_clipboard_and_portal_smoke() {
    let has_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    if !has_wayland {
        return;
    }

    let name = b"zakochan-m2-smoke";
    let app_id = b"com.sheyiyuan.zakochan.m2smoke";
    let cfg = ZakoAppConfig {
        struct_size: size_of::<ZakoAppConfig>() as u32,
        flags: 0,
        name: ZakoStr {
            ptr: name.as_ptr(),
            len: name.len(),
        },
        app_id: ZakoStr {
            ptr: app_id.as_ptr(),
            len: app_id.len(),
        },
    };
    let cbs = ZakoAppCallbacks {
        struct_size: size_of::<ZakoAppCallbacks>() as u32,
        _pad: 0,
        user_data: 0,
        on_app_event: None,
        on_window_event: None,
        on_surface_event: None,
        on_tray_event: None,
    };
    let mut app: *mut ZakoApp = std::ptr::null_mut();
    assert_eq!(unsafe { zako_app_create(&cfg, &cbs, &mut app) }, ZAKO_OK);
    assert!(!app.is_null());

    // 1. xdg_toplevel (SSD + CSD) state & decoration lifecycle.
    let title = b"Zakochan M2 Window";
    let xdg_cfg = ZakoWindowConfig {
        struct_size: size_of::<ZakoWindowConfig>() as u32,
        flags: ZAKO_WIN_RESIZABLE | ZAKO_WIN_FOCUSABLE,
        title: ZakoStr {
            ptr: title.as_ptr(),
            len: title.len(),
        },
        app_id: ZakoStr::default(),
        parent_window_id: 0,
        layer: std::ptr::null(),
        flyout: std::ptr::null(),
        opacity: 1.0,
        bounds: ZakoRect {
            x: 0,
            y: 0,
            width: 320,
            height: 240,
        },
        min_size: ZakoSize {
            width: 160,
            height: 120,
        },
        max_size: ZakoSize {
            width: 1280,
            height: 960,
        },
        background_color: ZakoColor::default(),
        has_background_color: 0,
        _pad: [0; 3],
    };
    let mut xdg_id = 0u64;
    assert_eq!(
        unsafe { zako_window_create(app, &xdg_cfg, &mut xdg_id) },
        ZAKO_OK
    );
    assert_eq!(unsafe { zako_window_show(app, xdg_id) }, ZAKO_OK);
    assert_eq!(unsafe { zako_window_maximize(app, xdg_id) }, ZAKO_OK);
    assert_eq!(unsafe { zako_window_unmaximize(app, xdg_id) }, ZAKO_OK);
    assert_eq!(unsafe { zako_window_set_fullscreen(app, xdg_id, 1) }, ZAKO_OK);
    assert_eq!(unsafe { zako_window_restore(app, xdg_id) }, ZAKO_OK);
    assert_eq!(unsafe { zako_window_set_resizable(app, xdg_id, 0) }, ZAKO_OK);
    assert_eq!(unsafe { zako_window_set_resizable(app, xdg_id, 1) }, ZAKO_OK);

    // 2. xdg_popup (ZakoFlyoutConfig) parented to xdg_toplevel.
    let flyout_cfg = ZakoFlyoutConfig {
        struct_size: size_of::<ZakoFlyoutConfig>() as u32,
        _pad0: 0,
        parent_window_id: xdg_id,
        tray_id: 0,
        anchor: ZakoRect {
            x: 20,
            y: 20,
            width: 60,
            height: 24,
        },
        gap: 6,
        side: ZAKO_SIDE_BOTTOM as u8,
        align: ZAKO_ALIGN_START as u8,
        focusable: 1,
        popover: 1,
    };
    let popup_win_cfg = ZakoWindowConfig {
        struct_size: size_of::<ZakoWindowConfig>() as u32,
        flags: ZAKO_WIN_FRAMELESS | ZAKO_WIN_TRANSPARENT,
        title: ZakoStr::default(),
        app_id: ZakoStr::default(),
        parent_window_id: xdg_id,
        layer: std::ptr::null(),
        flyout: &flyout_cfg,
        opacity: 1.0,
        bounds: ZakoRect {
            x: 0,
            y: 0,
            width: 180,
            height: 120,
        },
        min_size: ZakoSize::default(),
        max_size: ZakoSize::default(),
        background_color: ZakoColor::default(),
        has_background_color: 0,
        _pad: [0; 3],
    };
    let mut popup_id = 0u64;
    assert_eq!(
        unsafe { zako_window_create(app, &popup_win_cfg, &mut popup_id) },
        ZAKO_OK
    );
    assert_eq!(unsafe { zako_window_show(app, popup_id) }, ZAKO_OK);
    // Pump one live compositor cycle to verify KWin accepts xdg_toplevel + xdg_decoration + xdg_popup with zero protocol errors.
    assert_eq!(unsafe { zako_app_wake(app) }, ZAKO_OK);
    assert_eq!(unsafe { zako_app_step(app) }, ZAKO_OK);
    assert_eq!(unsafe { zako_window_destroy(app, popup_id) }, ZAKO_OK);

    // Layer::Overlay parent + layer-parented xdg_popup (LayerSurface::get_popup) + KWin Overlay IME avoidance path.
    let ns = b"zakochan-m2-overlay";
    let overlay_layer_cfg = ZakoLayerConfig {
        struct_size: size_of::<ZakoLayerConfig>() as u32,
        layer: ZAKO_LAYER_OVERLAY,
        namespace_name: ZakoStr {
            ptr: ns.as_ptr(),
            len: ns.len(),
        },
        display_id: 0,
        anchors: ZAKO_ANCHOR_TOP | ZAKO_ANCHOR_LEFT,
        exclusive_zone: -1,
        margins: [16, 0, 0, 16],
        keyboard: ZAKO_KEYBOARD_ON_DEMAND,
        has_display_id: 0,
        _pad: [0; 3],
    };
    let overlay_win_cfg = ZakoWindowConfig {
        layer: &overlay_layer_cfg,
        flyout: std::ptr::null(),
        ..xdg_cfg
    };
    let mut overlay_id = 0u64;
    if unsafe { zako_window_create(app, &overlay_win_cfg, &mut overlay_id) } == ZAKO_OK {
        assert_eq!(unsafe { zako_window_show_inactive(app, overlay_id) }, ZAKO_OK);
        let layer_flyout_cfg = ZakoFlyoutConfig {
            parent_window_id: overlay_id,
            popover: 0,
            ..flyout_cfg
        };
        let layer_popup_cfg = ZakoWindowConfig {
            parent_window_id: overlay_id,
            flyout: &layer_flyout_cfg,
            ..popup_win_cfg
        };
        let mut layer_popup_id = 0u64;
        assert_eq!(
            unsafe { zako_window_create(app, &layer_popup_cfg, &mut layer_popup_id) },
            ZAKO_OK
        );
        assert_eq!(unsafe { zako_window_show(app, layer_popup_id) }, ZAKO_OK);
        assert_eq!(unsafe { zako_app_wake(app) }, ZAKO_OK);
        assert_eq!(unsafe { zako_app_step(app) }, ZAKO_OK);
        assert_eq!(unsafe { zako_window_destroy(app, layer_popup_id) }, ZAKO_OK);
        assert_eq!(unsafe { zako_window_destroy(app, overlay_id) }, ZAKO_OK);
    }

    // Parentless tray-anchored flyout degrades gracefully.
    let tray_flyout_cfg = ZakoFlyoutConfig {
        parent_window_id: 0,
        tray_id: 1,
        ..flyout_cfg
    };
    let tray_popup_win_cfg = ZakoWindowConfig {
        flyout: &tray_flyout_cfg,
        ..popup_win_cfg
    };
    let mut tray_popup_id = 0u64;
    assert_eq!(
        unsafe { zako_window_create(app, &tray_popup_win_cfg, &mut tray_popup_id) },
        ZAKO_OK
    );
    assert_eq!(unsafe { zako_window_destroy(app, tray_popup_id) }, ZAKO_OK);

    // Invalid flyout side is rejected cleanly.
    let bad_flyout = ZakoFlyoutConfig {
        side: 99,
        ..flyout_cfg
    };
    let bad_popup_cfg = ZakoWindowConfig {
        flyout: &bad_flyout,
        ..popup_win_cfg
    };
    let mut dummy_id = 0u64;
    assert_eq!(
        unsafe { zako_window_create(app, &bad_popup_cfg, &mut dummy_id) },
        ZAKO_ERR_INVALID_ARG
    );

    // 3. zwp_text_input_v3 IME enable / caret update / disable on xdg_toplevel.
    let surrounding = "你好 zakochan";
    let ime_enable = ZakoTextInputConfig {
        struct_size: size_of::<ZakoTextInputConfig>() as u32,
        flags: ZAKO_TEXT_INPUT_ACTIVE | ZAKO_TEXT_INPUT_MULTILINE,
        caret: ZakoRectF {
            x: 32.0,
            y: 48.0,
            width: 2.0,
            height: 22.0,
        },
        surrounding_text: ZakoStr {
            ptr: surrounding.as_ptr(),
            len: surrounding.len(),
        },
        cursor_byte: 6,
        anchor_byte: 6,
        keyboard_kind: 0,
        return_key_kind: 0,
        capitalize_kind: 0,
        autocorrect_kind: 0,
        _pad: 0,
    };
    assert_eq!(
        unsafe { zako_surface_set_text_input(app, xdg_id, &ime_enable) },
        ZAKO_OK
    );
    let ime_disable = ZakoTextInputConfig {
        flags: 0,
        ..ime_enable
    };
    assert_eq!(
        unsafe { zako_surface_set_text_input(app, xdg_id, &ime_disable) },
        ZAKO_OK
    );
    assert_eq!(
        unsafe { zako_surface_set_text_input(app, 999_999, &ime_enable) },
        ZAKO_ERR_NOT_FOUND
    );

    // 4. Native Wayland clipboard write -> read -> PNG -> clear loopback.
    let sample_text = "你好 zakochan M2 剪贴板";
    let text_arg = ZakoStr {
        ptr: sample_text.as_ptr(),
        len: sample_text.len(),
    };
    assert_eq!(unsafe { zako_clipboard_write_text(app, &text_arg) }, ZAKO_OK);
    let mut read_back = ZakoOwnedBytes::default();
    assert_eq!(
        unsafe { zako_clipboard_read_text(app, &mut read_back) },
        ZAKO_OK
    );
    let got_str = unsafe {
        std::str::from_utf8(std::slice::from_raw_parts(read_back.ptr, read_back.len)).unwrap()
    };
    assert_eq!(got_str, sample_text);
    unsafe { zako_bytes_free(&mut read_back) };

    let fake_png = [137u8, 80, 78, 71, 13, 10, 26, 10];
    let png_arg = ZakoBytes {
        ptr: fake_png.as_ptr(),
        len: fake_png.len(),
    };
    assert_eq!(unsafe { zako_clipboard_write_png(app, &png_arg) }, ZAKO_OK);
    let mut read_png = ZakoOwnedBytes::default();
    assert_eq!(
        unsafe { zako_clipboard_read_png(app, &mut read_png) },
        ZAKO_OK
    );
    let got_png = unsafe { std::slice::from_raw_parts(read_png.ptr, read_png.len) };
    assert_eq!(got_png, &fake_png);
    unsafe { zako_bytes_free(&mut read_png) };

    assert_eq!(unsafe { zako_clipboard_clear(app) }, ZAKO_OK);

    // 5. Portal FFI ABI/arg/thread validation (without triggering blocking GUI dialogs).
    let bad_fd_cfg = ZakoFileDialogConfig {
        struct_size: 4,
        flags: 0,
        title: ZakoStr::default(),
        accept_label: ZakoStr::default(),
        directory: ZakoStr::default(),
        default_name: ZakoStr::default(),
        filters_spec: ZakoStr::default(),
    };
    let mut out_paths = ZakoOwnedBytes::default();
    assert_eq!(
        unsafe { zako_portal_open_file(app, &bad_fd_cfg, &mut out_paths) },
        ZAKO_ERR_ABI_MISMATCH
    );
    assert_eq!(
        unsafe { zako_portal_save_file(app, &bad_fd_cfg, &mut out_paths) },
        ZAKO_ERR_ABI_MISMATCH
    );
    let empty_str = ZakoStr::default();
    assert_eq!(
        unsafe { zako_portal_open_uri(app, &empty_str) },
        ZAKO_ERR_INVALID_ARG
    );
    let bad_notif = ZakoNotificationConfig {
        struct_size: 4,
        flags: 0,
        id: ZakoStr::default(),
        title: ZakoStr::default(),
        body: ZakoStr::default(),
    };
    assert_eq!(
        unsafe { zako_portal_show_notification(app, &bad_notif) },
        ZAKO_ERR_ABI_MISMATCH
    );
    assert_eq!(
        unsafe { zako_portal_remove_notification(app, &empty_str) },
        ZAKO_ERR_INVALID_ARG
    );

    let app_addr = app as usize;
    let wrong_thread = thread::spawn(move || {
        let ptr = app_addr as *mut ZakoApp;
        let s = ZakoStr::default();
        unsafe { zako_portal_open_uri(ptr, &s) }
    })
    .join()
    .unwrap();
    assert_eq!(wrong_thread, ZAKO_ERR_WRONG_THREAD);

    assert_eq!(unsafe { zako_window_destroy(app, xdg_id) }, ZAKO_OK);
    assert_eq!(unsafe { zako_app_destroy(app) }, ZAKO_OK);
}
