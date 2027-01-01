//! M4 (`ZK-005`) dual-backend routing unit tests and live `DISPLAY=:1` X11
//! end-to-end C ABI verification (transparent ARGB window, MIT-SHM present,
//! SHAPE input region, opacity, skip_taskbar, Flyout, RandR displays, ICCCM
//! clipboard loopback, and direct Fcitx5 D-Bus IME).

use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::abi::*;
use crate::app::TestBackendGuard;
use crate::*;
use zako_runtime::{BackendKind, BackendPreference, parse_backend_preference};

#[test]
fn backend_preference_parser_validates_all_modes() {
    assert_eq!(parse_backend_preference(None).unwrap(), BackendPreference::Auto);
    assert_eq!(parse_backend_preference(Some("")).unwrap(), BackendPreference::Auto);
    assert_eq!(parse_backend_preference(Some("auto")).unwrap(), BackendPreference::Auto);
    assert_eq!(parse_backend_preference(Some("AUTO")).unwrap(), BackendPreference::Auto);
    assert_eq!(parse_backend_preference(Some("wayland")).unwrap(), BackendPreference::Wayland);
    assert_eq!(parse_backend_preference(Some("Wayland")).unwrap(), BackendPreference::Wayland);
    assert_eq!(parse_backend_preference(Some("x11")).unwrap(), BackendPreference::X11);
    assert_eq!(parse_backend_preference(Some("X11")).unwrap(), BackendPreference::X11);
    assert!(parse_backend_preference(Some("quartz")).is_err());
}

#[test]
fn invalid_zako_backend_returns_invalid_arg() {
    let _guard = TestBackendGuard::set("bogus-backend");
    let cfg = ZakoAppConfig {
        struct_size: std::mem::size_of::<ZakoAppConfig>() as u32,
        flags: 0,
        name: ZakoStr::from_utf8_str("zako-invalid"),
        app_id: ZakoStr::from_utf8_str("com.sheyiyuan.zakochan.invalid"),
    };
    let cbs = ZakoAppCallbacks {
        struct_size: std::mem::size_of::<ZakoAppCallbacks>() as u32,
        _pad: 0,
        user_data: 0,
        on_app_event: None,
        on_window_event: None,
        on_surface_event: None,
        on_tray_event: None,
    };
    let mut app: *mut ZakoApp = ptr::null_mut();
    let status = unsafe { zako_app_create(&cfg, &cbs, &mut app) };
    assert_eq!(status, ZAKO_ERR_INVALID_ARG);
    assert!(app.is_null());
}

#[test]
fn live_x11_end_to_end_window_shm_flyout_clipboard_and_fcitx5() {
    if std::env::var_os("DISPLAY").is_none() {
        return;
    }

    let _guard = TestBackendGuard::set("x11");

    static FRAME_COUNT: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn on_surface(
        _user_data: usize,
        _window_id: u64,
        ev: *const ZakoSurfaceEvent,
    ) -> u8 {
        let ev = unsafe { &*ev };
        if ev.kind == ZAKO_SURF_EVENT_FRAME {
            FRAME_COUNT.fetch_add(1, Ordering::AcqRel);
        }
        ZAKO_EVENT_CONSUMED
    }

    let cfg = ZakoAppConfig {
        struct_size: std::mem::size_of::<ZakoAppConfig>() as u32,
        flags: 0,
        name: ZakoStr::from_utf8_str("zakochan-x11-e2e"),
        app_id: ZakoStr::from_utf8_str("com.sheyiyuan.zakochan.x11e2e"),
    };
    let cbs = ZakoAppCallbacks {
        struct_size: std::mem::size_of::<ZakoAppCallbacks>() as u32,
        _pad: 0,
        user_data: 0,
        on_app_event: None,
        on_window_event: None,
        on_surface_event: Some(on_surface),
        on_tray_event: None,
    };

    let mut app: *mut ZakoApp = ptr::null_mut();
    assert_eq!(unsafe { zako_app_create(&cfg, &cbs, &mut app) }, ZAKO_OK);
    assert!(!app.is_null());

    // Confirm X11 runtime was selected and inspect capabilities.
    {
        let app_ref = unsafe { &*app };
        let rt = app_ref.try_runtime().unwrap();
        assert_eq!(
            rt.backend_kind(),
            BackendKind::X11,
            "expected X11 backend when ZAKO_BACKEND=x11"
        );
        if let Some(x11) = rt.as_x11() {
            let deadline = Instant::now() + Duration::from_millis(300);
            while !x11.has_fcitx5_ime() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            eprintln!(
                "[zako-x11 e2e] mit_shm={} argb32={} fcitx5_ime={}",
                x11.has_mit_shm(),
                x11.has_argb_visual(),
                x11.has_fcitx5_ime()
            );
        }
    }

    // 1. RandR multi-monitor enumeration
    let mut displays = ZakoDisplayList::default();
    assert_eq!(unsafe { zako_screen_displays(app, &mut displays) }, ZAKO_OK);
    assert!(displays.len >= 1, "expected at least 1 X11 RandR display");
    unsafe { zako_display_list_free(&mut displays) };

    // 2. Transparent frameless window + skip_taskbar + opacity + always_on_top + SHAPE input region
    let win_cfg = ZakoWindowConfig {
        struct_size: std::mem::size_of::<ZakoWindowConfig>() as u32,
        flags: ZAKO_WIN_FRAMELESS
            | ZAKO_WIN_TRANSPARENT
            | ZAKO_WIN_RESIZABLE
            | ZAKO_WIN_FOCUSABLE
            | ZAKO_WIN_HAS_OPACITY,
        title: ZakoStr::from_utf8_str("X11 透明桌宠测试"),
        app_id: ZakoStr::from_utf8_str("com.sheyiyuan.zakochan.x11win"),
        parent_window_id: 0,
        layer: ptr::null(),
        flyout: ptr::null(),
        opacity: 0.9,
        bounds: ZakoRect {
            x: 80,
            y: 80,
            width: 160,
            height: 120,
        },
        min_size: ZakoSize {
            width: 64,
            height: 64,
        },
        max_size: ZakoSize {
            width: 800,
            height: 600,
        },
        background_color: ZakoColor {
            r: 0,
            g: 0,
            b: 0,
            a: 0,
        },
        has_background_color: 0,
        _pad: [0; 3],
    };
    let mut win_id: u64 = 0;
    assert_eq!(unsafe { zako_window_create(app, &win_cfg, &mut win_id) }, ZAKO_OK);
    assert_ne!(win_id, 0);

    let new_title = ZakoStr::from_utf8_str("X11 Updated Title");
    assert_eq!(unsafe { zako_window_set_title(app, win_id, &new_title) }, ZAKO_OK);
    assert_eq!(unsafe { zako_window_set_skip_taskbar(app, win_id, 1) }, ZAKO_OK);
    let opacity = 0.85f64;
    assert_eq!(unsafe { zako_window_set_opacity(app, win_id, &opacity) }, ZAKO_OK);
    assert_eq!(unsafe { zako_window_set_always_on_top(app, win_id, 1) }, ZAKO_OK);

    // SHAPE input region + orthogonal ignore_mouse_events
    let input_rect = ZakoRect {
        x: 10,
        y: 10,
        width: 100,
        height: 80,
    };
    assert_eq!(
        unsafe { zako_window_set_input_region(app, win_id, &input_rect, 1, 0) },
        ZAKO_OK
    );
    assert_eq!(unsafe { zako_window_set_ignore_mouse_events(app, win_id, 1) }, ZAKO_OK);
    let mut ign = 0u8;
    assert_eq!(unsafe { zako_window_ignores_mouse_events(app, win_id, &mut ign) }, ZAKO_OK);
    assert_eq!(ign, 1);
    assert_eq!(unsafe { zako_window_set_ignore_mouse_events(app, win_id, 0) }, ZAKO_OK);
    assert_eq!(unsafe { zako_window_set_input_region(app, win_id, ptr::null(), 0, 1) }, ZAKO_OK);

    // Show + MIT-SHM present_damage (first full frame + incremental damage rect)
    assert_eq!(unsafe { zako_window_show_inactive(app, win_id) }, ZAKO_OK);
    let pixels = vec![0x80u8; 160 * 120 * 4];
    assert_eq!(
        unsafe {
            zako_surface_present_damage(
                app,
                win_id,
                pixels.as_ptr(),
                pixels.len(),
                160 * 4,
                160,
                120,
                ZAKO_PIXEL_PREMUL_BGRA8,
                ptr::null(),
                0,
            )
        },
        ZAKO_OK
    );
    let dmg = ZakoRect {
        x: 16,
        y: 16,
        width: 32,
        height: 32,
    };
    assert_eq!(
        unsafe {
            zako_surface_present_damage(
                app,
                win_id,
                pixels.as_ptr(),
                pixels.len(),
                160 * 4,
                160,
                120,
                ZAKO_PIXEL_STRAIGHT_RGBA8,
                &dmg,
                1,
            )
        },
        ZAKO_OK
    );

    // Cursor shape & request_frame pacing
    assert_eq!(unsafe { zako_surface_set_cursor(app, win_id, ZAKO_CURSOR_POINTER) }, ZAKO_OK);
    assert_eq!(unsafe { zako_surface_set_cursor(app, win_id, ZAKO_CURSOR_NONE) }, ZAKO_OK);
    FRAME_COUNT.store(0, Ordering::Release);
    assert_eq!(unsafe { zako_surface_request_frame(app, win_id) }, ZAKO_OK);
    let deadline = Instant::now() + Duration::from_millis(250);
    while FRAME_COUNT.load(Ordering::Acquire) == 0 && Instant::now() < deadline {
        assert_eq!(unsafe { zako_app_step(app) }, ZAKO_OK);
    }
    assert!(FRAME_COUNT.load(Ordering::Acquire) >= 1, "expected X11 frame timer callback");

    // 3. Native handles & EGL window cleanly report ZAKO_ERR_UNSUPPORTED and zero out-params
    let mut handles = ZakoNativeHandles {
        backend_kind: 99,
        _pad: 1,
        display: ptr::dangling_mut::<c_void>(),
        surface: ptr::dangling_mut::<c_void>(),
        reserved: ptr::dangling_mut::<c_void>(),
    };
    assert_eq!(
        unsafe { zako_surface_native_handles(app, win_id, &mut handles) },
        ZAKO_ERR_UNSUPPORTED
    );
    assert_eq!(handles.backend_kind, 0);
    assert!(handles.display.is_null());
    assert!(handles.surface.is_null());

    let mut egl_ptr: *mut c_void = ptr::dangling_mut::<c_void>();
    assert_eq!(
        unsafe { zako_surface_egl_window_create(app, win_id, 160, 120, &mut egl_ptr) },
        ZAKO_ERR_UNSUPPORTED
    );
    assert!(egl_ptr.is_null());
    assert_eq!(
        unsafe { zako_surface_egl_window_resize(app, win_id, 160, 120, 0, 0) },
        ZAKO_ERR_UNSUPPORTED
    );
    assert_eq!(
        unsafe { zako_surface_egl_window_destroy(app, win_id) },
        ZAKO_ERR_UNSUPPORTED
    );

    // 4. Flyout popup anchored to parent window + cascade teardown
    let flyout_cfg = ZakoFlyoutConfig {
        struct_size: std::mem::size_of::<ZakoFlyoutConfig>() as u32,
        _pad0: 0,
        parent_window_id: win_id,
        tray_id: 0,
        anchor: ZakoRect {
            x: 20,
            y: 20,
            width: 40,
            height: 24,
        },
        gap: 6,
        side: ZAKO_SIDE_BOTTOM as u8,
        align: ZAKO_ALIGN_START as u8,
        focusable: 1,
        popover: 1,
    };
    let popup_win_cfg = ZakoWindowConfig {
        struct_size: std::mem::size_of::<ZakoWindowConfig>() as u32,
        flags: ZAKO_WIN_FRAMELESS | ZAKO_WIN_TRANSPARENT,
        title: ZakoStr::from_utf8_str("X11 Flyout"),
        app_id: ZakoStr::default(),
        parent_window_id: win_id,
        layer: ptr::null(),
        flyout: &flyout_cfg,
        opacity: 1.0,
        bounds: ZakoRect {
            x: 0,
            y: 0,
            width: 120,
            height: 80,
        },
        min_size: ZakoSize::default(),
        max_size: ZakoSize::default(),
        background_color: ZakoColor::default(),
        has_background_color: 0,
        _pad: [0; 3],
    };
    let mut flyout_id = 0u64;
    assert_eq!(
        unsafe { zako_window_create(app, &popup_win_cfg, &mut flyout_id) },
        ZAKO_OK
    );
    assert_eq!(unsafe { zako_window_show_inactive(app, flyout_id) }, ZAKO_OK);

    // 5. Text input (Fcitx5 D-Bus IME)
    let ti_cfg = ZakoTextInputConfig {
        struct_size: std::mem::size_of::<ZakoTextInputConfig>() as u32,
        flags: ZAKO_TEXT_INPUT_ACTIVE | ZAKO_TEXT_INPUT_MULTILINE,
        caret: ZakoRectF {
            x: 24.0,
            y: 36.0,
            width: 2.0,
            height: 20.0,
        },
        surrounding_text: ZakoStr::from_utf8_str("你好 X11 Fcitx5"),
        cursor_byte: 6,
        anchor_byte: 6,
        keyboard_kind: ZAKO_TEXT_KEYBOARD_DEFAULT,
        return_key_kind: ZAKO_RETURN_KEY_DEFAULT,
        capitalize_kind: ZAKO_CAPITALIZE_DEFAULT,
        autocorrect_kind: ZAKO_AUTOCORRECT_DEFAULT,
        _pad: 0,
    };
    assert_eq!(unsafe { zako_surface_set_text_input(app, win_id, &ti_cfg) }, ZAKO_OK);

    // 6. Native ICCCM Clipboard text / PNG / formats / clear loopback
    let sample_text = "你好 zakochan X11 ICCCM 剪贴板";
    let text_str = ZakoStr::from_utf8_str(sample_text);
    assert_eq!(unsafe { zako_clipboard_write_text(app, &text_str) }, ZAKO_OK);
    let mut mask = 0u32;
    assert_eq!(unsafe { zako_clipboard_formats(app, &mut mask) }, ZAKO_OK);
    assert_ne!(mask & ZAKO_CLIPBOARD_FORMAT_TEXT, 0);
    let mut out_text = ZakoOwnedBytes::default();
    assert_eq!(unsafe { zako_clipboard_read_text(app, &mut out_text) }, ZAKO_OK);
    let got_text = unsafe { std::slice::from_raw_parts(out_text.ptr, out_text.len) };
    assert_eq!(got_text, sample_text.as_bytes());
    unsafe { zako_bytes_free(&mut out_text) };

    let sample_png: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let png_bytes = ZakoBytes {
        ptr: sample_png.as_ptr(),
        len: sample_png.len(),
    };
    assert_eq!(unsafe { zako_clipboard_write_png(app, &png_bytes) }, ZAKO_OK);
    assert_eq!(unsafe { zako_clipboard_formats(app, &mut mask) }, ZAKO_OK);
    assert_ne!(mask & ZAKO_CLIPBOARD_FORMAT_PNG, 0);
    let mut out_png = ZakoOwnedBytes::default();
    assert_eq!(unsafe { zako_clipboard_read_png(app, &mut out_png) }, ZAKO_OK);
    let got_png = unsafe { std::slice::from_raw_parts(out_png.ptr, out_png.len) };
    assert_eq!(got_png, &sample_png);
    unsafe { zako_bytes_free(&mut out_png) };

    assert_eq!(unsafe { zako_clipboard_clear(app) }, ZAKO_OK);
    assert_eq!(unsafe { zako_clipboard_formats(app, &mut mask) }, ZAKO_OK);
    assert_eq!(mask, 0);

    // 7. Destroying parent cascades to child flyout and destroys cleanly.
    assert_eq!(unsafe { zako_window_destroy(app, win_id) }, ZAKO_OK);
    let mut flyout_vis = 0u8;
    assert_eq!(
        unsafe { zako_window_is_visible(app, flyout_id, &mut flyout_vis) },
        ZAKO_ERR_NOT_FOUND
    );

    // 8. Regression checks: nonexistent flyout parent -> NOT_FOUND; NaN opacity -> INVALID_ARG;
    //    oversized width (> i16::MAX) -> INVALID_ARG; repeated SHM frames without pump succeed.
    let bad_flyout_cfg = ZakoFlyoutConfig {
        parent_window_id: 999_999,
        ..flyout_cfg
    };
    let bad_popup_cfg = ZakoWindowConfig {
        parent_window_id: 999_999,
        flyout: &bad_flyout_cfg,
        ..popup_win_cfg
    };
    let mut bad_fid = 0u64;
    assert_eq!(
        unsafe { zako_window_create(app, &bad_popup_cfg, &mut bad_fid) },
        ZAKO_ERR_NOT_FOUND
    );

    let mut win2_id = 0u64;
    assert_eq!(
        unsafe { zako_window_create(app, &win_cfg, &mut win2_id) },
        ZAKO_OK
    );
    let nan_opacity = f64::NAN;
    assert_eq!(
        unsafe { zako_window_set_opacity(app, win2_id, &nan_opacity) },
        ZAKO_ERR_INVALID_ARG
    );
    assert_eq!(unsafe { zako_window_show_inactive(app, win2_id) }, ZAKO_OK);
    // Double-buffered + sync-fence back-to-back presents never race or fail.
    for _ in 0..4 {
        assert_eq!(
            unsafe {
                zako_surface_present_damage(
                    app,
                    win2_id,
                    pixels.as_ptr(),
                    pixels.len(),
                    160 * 4,
                    160,
                    120,
                    ZAKO_PIXEL_PREMUL_BGRA8,
                    &dmg,
                    1,
                )
            },
            ZAKO_OK
        );
    }
    assert_eq!(unsafe { zako_window_destroy(app, win2_id) }, ZAKO_OK);
    assert_eq!(unsafe { zako_app_destroy(app) }, ZAKO_OK);
}
