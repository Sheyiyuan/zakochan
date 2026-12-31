//! Unit and end-to-end FFI regression tests for `zako-ffi`.

use super::*;
use std::mem::{align_of, offset_of, size_of};
use std::sync::atomic::AtomicU32;

#[test]
fn abi_version_and_default_shm_feature() {
    assert_eq!(zako_abi_version(), 0);
    if cfg!(feature = "shm") {
        assert_ne!(zako_build_features() & ZAKO_FEATURE_SHM, 0);
    }
    assert_eq!(ZAKO_KEY_UNKNOWN, 0);
    assert_eq!(ZAKO_KEY_F1, 16);
    assert_eq!(ZAKO_KEY_F12, 27);
    assert_eq!(ZAKO_KEY_0, 40);
    assert_eq!(ZAKO_KEY_9, 49);
    assert_eq!(ZAKO_KEY_A, 50);
    assert_eq!(ZAKO_KEY_Z, 75);
    assert_eq!(ZAKO_KEY_BACK, 76);
    assert_eq!(ZAKO_KEY_FORWARD, 77);
}

#[test]
fn ffi_catch_helpers_trap_panics_without_unwinding() {
    assert_eq!(ffi_catch_status(|| panic!("boom")), ZAKO_ERR_BACKEND);
    assert_eq!(ffi_catch_u8(|| panic!("boom")), 0);
    assert_eq!(ffi_catch_u32(|| panic!("boom")), 0);
    ffi_catch_void(|| panic!("boom"));
}

#[test]
fn raw_pointer_alignment_and_free_guards_reject_misaligned_and_oversized() {
    let buf = [0u8; 64];
    let misaligned_u64 = unsafe { buf.as_ptr().add(1) }.cast::<u64>();
    assert_eq!(
        unsafe { read_aligned_ptr(misaligned_u64) },
        Err(ZAKO_ERR_INVALID_ARG)
    );
    assert_eq!(
        unsafe { write_aligned_out(misaligned_u64.cast_mut(), 42) },
        Err(ZAKO_ERR_INVALID_ARG)
    );

    let misaligned_app = unsafe { buf.as_ptr().add(1) }.cast::<ZakoApp>();
    assert_eq!(unsafe { zako_app_is_main_thread(misaligned_app) }, 0);
    assert_eq!(unsafe { zako_app_signal(misaligned_app) }, ZAKO_ERR_INVALID_ARG);
    assert_eq!(unsafe { zako_app_wake(misaligned_app) }, ZAKO_ERR_INVALID_ARG);
    assert_eq!(unsafe { zako_app_quit(misaligned_app) }, ZAKO_ERR_INVALID_ARG);
    assert_eq!(
        unsafe { zako_app_destroy(misaligned_app.cast_mut()) },
        ZAKO_ERR_INVALID_ARG
    );

    let mut out_app_buf = [0u8; 32];
    let misaligned_out_app = unsafe { out_app_buf.as_mut_ptr().add(1) }.cast::<*mut ZakoApp>();
    let cfg = ZakoAppConfig {
        struct_size: size_of::<ZakoAppConfig>() as u32,
        flags: 0,
        name: ZakoStr::default(),
        app_id: ZakoStr::default(),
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
    assert_eq!(
        unsafe { zako_app_create(&cfg, &cbs, misaligned_out_app) },
        ZAKO_ERR_INVALID_ARG
    );

    // Misaligned / oversized free calls must safely no-op without UB.
    let misaligned_bytes = unsafe { out_app_buf.as_mut_ptr().add(1) }.cast::<ZakoOwnedBytes>();
    unsafe { zako_bytes_free(misaligned_bytes) };
    let misaligned_list = unsafe { out_app_buf.as_mut_ptr().add(1) }.cast::<ZakoDisplayList>();
    unsafe { zako_display_list_free(misaligned_list) };

    let mut bogus_bytes = ZakoOwnedBytes {
        ptr: out_app_buf.as_mut_ptr(),
        len: 1,
        cap: usize::MAX,
    };
    unsafe { zako_bytes_free(&mut bogus_bytes) };
    assert!(bogus_bytes.ptr.is_null());
    assert_eq!(bogus_bytes.cap, 0);

    let mut bogus_list = ZakoDisplayList {
        items: out_app_buf.as_mut_ptr().cast::<ZakoDisplayInfo>(),
        len: usize::MAX / 2,
        cap: usize::MAX / 2,
    };
    unsafe { zako_display_list_free(&mut bogus_list) };
    assert!(bogus_list.items.is_null());
    assert_eq!(bogus_list.len, 0);
}

#[test]
#[cfg(target_pointer_width = "64")]
fn struct_sizes_alignments_and_offsets_match_frozen_lp64_layout() {
    assert_eq!((size_of::<ZakoStr>(), align_of::<ZakoStr>()), (16, 8));
    assert_eq!((size_of::<ZakoBytes>(), align_of::<ZakoBytes>()), (16, 8));
    assert_eq!((size_of::<ZakoOwnedBytes>(), align_of::<ZakoOwnedBytes>()), (24, 8));
    assert_eq!((size_of::<ZakoRect>(), align_of::<ZakoRect>()), (16, 4));
    assert_eq!((size_of::<ZakoRectF>(), align_of::<ZakoRectF>()), (32, 8));
    assert_eq!((size_of::<ZakoSize>(), align_of::<ZakoSize>()), (8, 4));
    assert_eq!((size_of::<ZakoColor>(), align_of::<ZakoColor>()), (4, 1));
    assert_eq!((size_of::<ZakoDisplayInfo>(), align_of::<ZakoDisplayInfo>()), (80, 8));
    assert_eq!((size_of::<ZakoDisplayList>(), align_of::<ZakoDisplayList>()), (24, 8));
    assert_eq!((size_of::<ZakoLayerConfig>(), align_of::<ZakoLayerConfig>()), (64, 8));
    assert_eq!((size_of::<ZakoFlyoutConfig>(), align_of::<ZakoFlyoutConfig>()), (48, 8));
    assert_eq!((size_of::<ZakoWindowConfig>(), align_of::<ZakoWindowConfig>()), (112, 8));
    assert_eq!((size_of::<ZakoSurfaceMetrics>(), align_of::<ZakoSurfaceMetrics>()), (32, 8));
    assert_eq!((size_of::<ZakoNativeHandles>(), align_of::<ZakoNativeHandles>()), (32, 8));
    assert_eq!((size_of::<ZakoTextInputConfig>(), align_of::<ZakoTextInputConfig>()), (72, 8));
    assert_eq!((size_of::<ZakoTrayConfig>(), align_of::<ZakoTrayConfig>()), (72, 8));
    assert_eq!((size_of::<ZakoAppEvent>(), align_of::<ZakoAppEvent>()), (32, 8));
    assert_eq!((size_of::<ZakoWindowEvent>(), align_of::<ZakoWindowEvent>()), (32, 8));
    assert_eq!((size_of::<ZakoSurfaceEvent>(), align_of::<ZakoSurfaceEvent>()), (112, 8));
    assert_eq!((size_of::<ZakoTrayEvent>(), align_of::<ZakoTrayEvent>()), (32, 8));
    assert_eq!((size_of::<ZakoAppCallbacks>(), align_of::<ZakoAppCallbacks>()), (48, 8));
    assert_eq!((size_of::<ZakoAppConfig>(), align_of::<ZakoAppConfig>()), (40, 8));

    assert_eq!(offset_of!(ZakoDisplayInfo, label), 24);
    assert_eq!(offset_of!(ZakoDisplayInfo, primary), 77);
    assert_eq!(offset_of!(ZakoLayerConfig, margins), 40);
    assert_eq!(offset_of!(ZakoLayerConfig, keyboard), 56);
    assert_eq!(offset_of!(ZakoWindowConfig, layer), 48);
    assert_eq!(offset_of!(ZakoWindowConfig, opacity), 64);
    assert_eq!(offset_of!(ZakoWindowConfig, has_background_color), 108);
    assert_eq!(offset_of!(ZakoSurfaceEvent, time_seconds), 56);
    assert_eq!(offset_of!(ZakoSurfaceEvent, text), 64);
    assert_eq!(offset_of!(ZakoSurfaceEvent, caret_begin_byte), 88);
    assert_eq!(offset_of!(ZakoSurfaceEvent, caret_end_byte), 92);
    assert_eq!(offset_of!(ZakoSurfaceEvent, key), 100);
    assert_eq!(offset_of!(ZakoSurfaceEvent, scroll_phase), 109);
    assert_eq!(offset_of!(ZakoAppCallbacks, on_tray_event), 40);
}

#[test]
fn short_aligned_config_prefix_is_rejected_without_reading_past_prefix() {
    #[repr(align(8))]
    struct ShortPrefix(#[allow(dead_code)] u32);

    let short = ShortPrefix(4);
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
    let status = unsafe {
        zako_app_create(
            (&raw const short).cast::<ZakoAppConfig>(),
            &cbs,
            &mut app,
        )
    };
    assert_eq!(status, ZAKO_ERR_ABI_MISMATCH);
    assert!(app.is_null());
}

#[test]
fn owned_bytes_and_display_list_memory_roundtrip() {
    let mut empty_owned = ZakoOwnedBytes::from_vec(Vec::new());
    assert!(empty_owned.ptr.is_null());
    unsafe { zako_bytes_free(&mut empty_owned) };

    let mut owned = ZakoOwnedBytes::from_vec(vec![1, 2, 3, 4]);
    unsafe { zako_bytes_free(&mut owned) };
    assert!(owned.ptr.is_null());
    assert_eq!(owned.len, 0);
    assert_eq!(owned.cap, 0);

    let mut empty_list = ZakoDisplayList::from_displays(&[]);
    assert!(empty_list.items.is_null());
    unsafe { zako_display_list_free(&mut empty_list) };

    let mut list = ZakoDisplayList::from_displays(&[
        zako_core::DisplayInfo {
            id: 1,
            label: "DP-1".into(),
            bounds: zako_core::Rect::new(0, 0, 2560, 1440),
            work_area: zako_core::Rect::new(0, 0, 2560, 1400),
            scale_factor: 1.25,
            refresh_hz: 144.0,
            rotation: 0,
            internal: false,
            primary: true,
        },
        zako_core::DisplayInfo {
            id: 2,
            label: String::new(),
            bounds: zako_core::Rect::new(-1920, 0, 1920, 1080),
            work_area: zako_core::Rect::new(-1920, 0, 1920, 1080),
            scale_factor: 1.0,
            refresh_hz: 60.0,
            rotation: 0,
            internal: true,
            primary: false,
        },
    ]);
    assert_eq!(list.len, 2);
    let first = unsafe { &*list.items };
    assert_eq!(first.refresh_hz, 144.0);
    assert_eq!(first.primary, 1);
    unsafe { zako_display_list_free(&mut list) };
    assert!(list.items.is_null());
    assert_eq!(list.len, 0);
}

#[test]
fn wayland_runtime_smoke_end_to_end() {
    let name = b"zakochan-smoke";
    let app_id = b"com.sheyiyuan.zakochan.smoke";
    let mut cfg = ZakoAppConfig {
        struct_size: 0,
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

    struct SmokeCounters {
        dispatch_count: AtomicU32,
        quit_requested: AtomicU32,
        terminating: AtomicU32,
        destroy_inside_cb_status: Cell<ZakoStatus>,
        app_ptr: Cell<*mut ZakoApp>,
    }

    extern "C" fn on_app_event(user_data: usize, ev: *const ZakoAppEvent) -> u8 {
        let counters = unsafe { &*(user_data as *const SmokeCounters) };
        let ev = unsafe { &*ev };
        match ev.kind {
            ZAKO_APP_EVENT_DISPATCH => {
                counters.dispatch_count.fetch_add(1, Ordering::SeqCst);
                let st = unsafe { zako_app_destroy(counters.app_ptr.get()) };
                counters.destroy_inside_cb_status.set(st);
                ZAKO_EVENT_CONSUMED
            }
            ZAKO_APP_EVENT_QUIT_REQUESTED => {
                counters.quit_requested.fetch_add(1, Ordering::SeqCst);
                ZAKO_EVENT_CONSUMED
            }
            ZAKO_APP_EVENT_TERMINATING => {
                counters.terminating.fetch_add(1, Ordering::SeqCst);
                ZAKO_EVENT_IGNORED
            }
            _ => ZAKO_EVENT_IGNORED,
        }
    }

    let counters = Box::new(SmokeCounters {
        dispatch_count: AtomicU32::new(0),
        quit_requested: AtomicU32::new(0),
        terminating: AtomicU32::new(0),
        destroy_inside_cb_status: Cell::new(ZAKO_OK),
        app_ptr: Cell::new(std::ptr::null_mut()),
    });

    let cbs = ZakoAppCallbacks {
        struct_size: size_of::<ZakoAppCallbacks>() as u32,
        _pad: 0,
        user_data: (&raw const *counters) as usize,
        on_app_event: Some(on_app_event),
        on_window_event: None,
        on_surface_event: None,
        on_tray_event: None,
    };
    let mut app: *mut ZakoApp = std::ptr::null_mut();

    assert_eq!(
        unsafe { zako_app_create(&cfg, &cbs, &mut app) },
        ZAKO_ERR_ABI_MISMATCH
    );
    assert!(app.is_null());

    cfg.struct_size = size_of::<ZakoAppConfig>() as u32;
    let has_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    let create_status = unsafe { zako_app_create(&cfg, &cbs, &mut app) };
    if !has_wayland {
        assert_eq!(create_status, ZAKO_ERR_BACKEND);
        assert!(app.is_null());
        return;
    }
    assert_eq!(create_status, ZAKO_OK);
    assert!(!app.is_null());
    counters.app_ptr.set(app);
    assert_eq!(unsafe { zako_app_is_main_thread(app) }, 1);

    // Non-main thread calling main-thread APIs gets ZAKO_ERR_WRONG_THREAD.
    let app_addr = app as usize;
    let (is_main_other, step_other, destroy_other, tok_other) = thread::spawn(move || {
        let ptr = app_addr as *mut ZakoApp;
        let bad_utf8 = [0xffu8, 0xfe];
        let bad_str = ZakoStr {
            ptr: bad_utf8.as_ptr(),
            len: bad_utf8.len(),
        };
        let is_main = unsafe { zako_app_is_main_thread(ptr) };
        let step = unsafe { zako_app_step(ptr) };
        let destroy = unsafe { zako_app_destroy(ptr) };
        let tok = unsafe { zako_app_set_activation_token(ptr, &bad_str) };
        (is_main, step, destroy, tok)
    })
    .join()
    .unwrap();
    assert_eq!(is_main_other, 0);
    assert_eq!(step_other, ZAKO_ERR_WRONG_THREAD);
    assert_eq!(destroy_other, ZAKO_ERR_WRONG_THREAD);
    assert_eq!(tok_other, ZAKO_ERR_WRONG_THREAD);

    // Validate i32::MAX entry checks and text-input validation.
    let dummy_px = [0u8; 16];
    assert_eq!(
        unsafe {
            zako_surface_present_damage(
                app,
                1,
                dummy_px.as_ptr(),
                dummy_px.len(),
                u32::MAX,
                (i32::MAX as u32) / 4 + 1,
                1,
                ZAKO_PIXEL_PREMUL_BGRA8,
                std::ptr::null(),
                0,
            )
        },
        ZAKO_ERR_INVALID_ARG
    );
    assert_eq!(
        unsafe {
            zako_tray_set_icon_rgba(
                app,
                1,
                dummy_px.as_ptr(),
                dummy_px.len(),
                (i32::MAX as u32) + 1,
                1,
                ZAKO_PIXEL_STRAIGHT_RGBA8,
            )
        },
        ZAKO_ERR_INVALID_ARG
    );
    let bad_caret_cfg = ZakoTextInputConfig {
        struct_size: size_of::<ZakoTextInputConfig>() as u32,
        flags: ZAKO_TEXT_INPUT_ACTIVE,
        caret: ZakoRectF {
            x: f64::NAN,
            y: 0.0,
            width: 1.0,
            height: 10.0,
        },
        surrounding_text: ZakoStr::default(),
        cursor_byte: 0,
        anchor_byte: 0,
        keyboard_kind: 0,
        return_key_kind: 0,
        capitalize_kind: 0,
        autocorrect_kind: 0,
        _pad: 0,
    };
    assert_eq!(
        unsafe { zako_surface_set_text_input(app, 1, &bad_caret_cfg) },
        ZAKO_ERR_INVALID_ARG
    );
    let bad_text_cfg = ZakoTextInputConfig {
        caret: ZakoRectF::default(),
        surrounding_text: ZakoStr {
            ptr: std::ptr::null(),
            len: 4,
        },
        ..bad_caret_cfg
    };
    assert_eq!(
        unsafe { zako_surface_set_text_input(app, 1, &bad_text_cfg) },
        ZAKO_ERR_INVALID_ARG
    );

    // Displays query + primary check + refresh_hz check.
    let mut displays = ZakoDisplayList::default();
    assert_eq!(unsafe { zako_screen_displays(app, &mut displays) }, ZAKO_OK);
    if displays.len > 0 {
        let first = unsafe { &*displays.items };
        assert_eq!(first.primary, 1);
        assert!(first.refresh_hz > 0.0);
    }
    unsafe { zako_display_list_free(&mut displays) };

    let mut is_dark = 255u8;
    assert_eq!(unsafe { zako_app_theme_is_dark(app, &mut is_dark) }, ZAKO_OK);
    assert!(is_dark <= 1);

    // Layer window creation + input region + ignore mouse + present damage.
    let ns = b"zakochan-smoke-layer";
    let layer_cfg = ZakoLayerConfig {
        struct_size: size_of::<ZakoLayerConfig>() as u32,
        layer: ZAKO_LAYER_TOP,
        namespace_name: ZakoStr {
            ptr: ns.as_ptr(),
            len: ns.len(),
        },
        display_id: 0,
        anchors: ZAKO_ANCHOR_TOP | ZAKO_ANCHOR_LEFT,
        exclusive_zone: -1,
        margins: [10, 0, 0, 10],
        keyboard: ZAKO_KEYBOARD_NONE,
        has_display_id: 0,
        _pad: [0; 3],
    };
    let win_cfg = ZakoWindowConfig {
        struct_size: size_of::<ZakoWindowConfig>() as u32,
        flags: ZAKO_WIN_TRANSPARENT | ZAKO_WIN_FRAMELESS,
        title: ZakoStr::default(),
        app_id: ZakoStr::default(),
        parent_window_id: 0,
        layer: &layer_cfg,
        flyout: std::ptr::null(),
        opacity: 1.0,
        bounds: ZakoRect {
            x: 10,
            y: 10,
            width: 64,
            height: 64,
        },
        min_size: ZakoSize::default(),
        max_size: ZakoSize::default(),
        background_color: ZakoColor::default(),
        has_background_color: 0,
        _pad: [0; 3],
    };
    let mut win_id = 0u64;
    let win_status = unsafe { zako_window_create(app, &win_cfg, &mut win_id) };
    if win_status == ZAKO_OK {
        assert_ne!(win_id, 0);
        let mut vis = 255u8;
        let mut occluded = 255u8;
        assert_eq!(unsafe { zako_window_is_visible(app, win_id, &mut vis) }, ZAKO_OK);
        assert_eq!(vis, 0);
        assert_eq!(unsafe { zako_surface_is_occluded(app, win_id, &mut occluded) }, ZAKO_OK);
        assert_eq!(occluded, 1);

        assert_eq!(unsafe { zako_window_show_inactive(app, win_id) }, ZAKO_OK);
        assert_eq!(unsafe { zako_window_show_inactive(app, win_id) }, ZAKO_OK);
        assert_eq!(unsafe { zako_window_is_visible(app, win_id, &mut vis) }, ZAKO_OK);
        assert_eq!(vis, 1);

        let mut handles = ZakoNativeHandles {
            backend_kind: 0,
            _pad: 0,
            display: std::ptr::null_mut(),
            surface: std::ptr::null_mut(),
            reserved: std::ptr::null_mut(),
        };
        assert_eq!(
            unsafe { zako_surface_native_handles(app, win_id, &mut handles) },
            ZAKO_OK
        );
        assert_eq!(handles.backend_kind, ZAKO_NATIVE_WAYLAND);
        assert!(!handles.display.is_null());
        assert!(!handles.surface.is_null());

        let hit_rect = ZakoRect {
            x: 4,
            y: 4,
            width: 32,
            height: 32,
        };
        assert_eq!(
            unsafe { zako_window_set_input_region(app, win_id, &hit_rect, 1, 0) },
            ZAKO_OK
        );
        assert_eq!(
            unsafe { zako_window_set_ignore_mouse_events(app, win_id, 1) },
            ZAKO_OK
        );
        let mut ignored = 0u8;
        assert_eq!(
            unsafe { zako_window_ignores_mouse_events(app, win_id, &mut ignored) },
            ZAKO_OK
        );
        assert_eq!(ignored, 1);
        assert_eq!(
            unsafe { zako_window_set_ignore_mouse_events(app, win_id, 0) },
            ZAKO_OK
        );

        let new_bounds = ZakoRect {
            x: 24,
            y: 36,
            width: 96,
            height: 80,
        };
        assert_eq!(
            unsafe { zako_window_set_bounds(app, win_id, &new_bounds) },
            ZAKO_OK
        );
        let mut got_bounds = ZakoRect::default();
        assert_eq!(
            unsafe { zako_window_get_bounds(app, win_id, &mut got_bounds) },
            ZAKO_OK
        );
        assert_eq!(got_bounds, new_bounds);
        assert_eq!(unsafe { zako_window_set_always_on_top(app, win_id, 0) }, ZAKO_OK);
        assert_eq!(unsafe { zako_window_set_always_on_top(app, win_id, 1) }, ZAKO_OK);

        let mut metrics = ZakoSurfaceMetrics::default();
        assert_eq!(unsafe { zako_surface_metrics(app, win_id, &mut metrics) }, ZAKO_OK);
        assert_eq!(metrics.logical_width, 96.0);
        assert_eq!(metrics.logical_height, 80.0);
        assert!(metrics.scale > 0.0);

        occluded = 255u8;
        assert_eq!(unsafe { zako_surface_is_occluded(app, win_id, &mut occluded) }, ZAKO_OK);
        assert_eq!(occluded, 0);
        assert_eq!(
            unsafe { zako_surface_set_cursor(app, win_id, ZAKO_CURSOR_POINTER) },
            ZAKO_OK
        );
        assert_eq!(unsafe { zako_surface_request_frame(app, win_id) }, ZAKO_OK);

        let pixels = vec![0x40u8; 64 * 64 * 4];
        let dmg = ZakoRect {
            x: 0,
            y: 0,
            width: 16,
            height: 16,
        };
        assert_eq!(
            unsafe {
                zako_surface_present_damage(
                    app,
                    win_id,
                    pixels.as_ptr(),
                    pixels.len(),
                    64 * 4,
                    64,
                    64,
                    ZAKO_PIXEL_PREMUL_BGRA8,
                    std::ptr::null(),
                    0,
                )
            },
            ZAKO_OK
        );
        assert_eq!(
            unsafe {
                zako_surface_present_damage(
                    app,
                    win_id,
                    pixels.as_ptr(),
                    pixels.len(),
                    64 * 4,
                    64,
                    64,
                    ZAKO_PIXEL_PREMUL_BGRA8,
                    &dmg,
                    1,
                )
            },
            ZAKO_OK
        );
        assert_eq!(unsafe { zako_window_hide(app, win_id) }, ZAKO_OK);
        assert_eq!(unsafe { zako_window_is_visible(app, win_id, &mut vis) }, ZAKO_OK);
        assert_eq!(vis, 0);
        assert_eq!(unsafe { zako_surface_is_occluded(app, win_id, &mut occluded) }, ZAKO_OK);
        assert_eq!(occluded, 1);
        assert_eq!(unsafe { zako_window_show_inactive(app, win_id) }, ZAKO_OK);
        assert_eq!(unsafe { zako_window_is_visible(app, win_id, &mut vis) }, ZAKO_OK);
        assert_eq!(vis, 1);
        assert_eq!(unsafe { zako_window_hide(app, win_id) }, ZAKO_OK);
        assert_eq!(unsafe { zako_window_destroy(app, win_id) }, ZAKO_OK);
    } else {
        assert_eq!(win_status, ZAKO_ERR_UNSUPPORTED);
    }

    // Basic xdg_toplevel creation & teardown.
    let xdg_title = b"zakochan-xdg-smoke";
    let xdg_cfg = ZakoWindowConfig {
        struct_size: size_of::<ZakoWindowConfig>() as u32,
        flags: ZAKO_WIN_RESIZABLE | ZAKO_WIN_FRAMELESS | ZAKO_WIN_TRANSPARENT,
        title: ZakoStr {
            ptr: xdg_title.as_ptr(),
            len: xdg_title.len(),
        },
        app_id: ZakoStr::default(),
        parent_window_id: 0,
        layer: std::ptr::null(),
        flyout: std::ptr::null(),
        opacity: 1.0,
        bounds: ZakoRect {
            x: 0,
            y: 0,
            width: 120,
            height: 90,
        },
        min_size: ZakoSize {
            width: 64,
            height: 64,
        },
        max_size: ZakoSize::default(),
        background_color: ZakoColor::default(),
        has_background_color: 0,
        _pad: [0; 3],
    };
    let mut xdg_id = 0u64;
    let xdg_status = unsafe { zako_window_create(app, &xdg_cfg, &mut xdg_id) };
    if xdg_status == ZAKO_OK {
        assert_ne!(xdg_id, 0);
        assert_eq!(unsafe { zako_window_destroy(app, xdg_id) }, ZAKO_OK);
    }

    // System tray create + setters + clean shutdown.
    let tray_id_str = b"com.sheyiyuan.zakochan.smoke";
    let tray_menu = br#"[{"id":1,"type":"normal","label":"Ping"}]"#;
    let tray_cfg = ZakoTrayConfig {
        struct_size: size_of::<ZakoTrayConfig>() as u32,
        flags: ZAKO_TRAY_VISIBLE | ZAKO_TRAY_ACTIVATABLE,
        id: ZakoStr {
            ptr: tray_id_str.as_ptr(),
            len: tray_id_str.len(),
        },
        tooltip: ZakoStr::default(),
        title: ZakoStr::default(),
        menu_json: ZakoStr {
            ptr: tray_menu.as_ptr(),
            len: tray_menu.len(),
        },
    };
    let mut tray_id = 0u64;
    let tray_status = unsafe { zako_tray_create(app, &tray_cfg, &mut tray_id) };
    if tray_status == ZAKO_OK {
        assert_ne!(tray_id, 0);
        let icon_px = [255u8; 4 * 4 * 4];
        assert_eq!(
            unsafe {
                zako_tray_set_icon_rgba(
                    app,
                    tray_id,
                    icon_px.as_ptr(),
                    icon_px.len(),
                    4,
                    4,
                    ZAKO_PIXEL_STRAIGHT_RGBA8,
                )
            },
            ZAKO_OK
        );
        assert_eq!(
            unsafe { zako_tray_set_icon_rgba(app, tray_id, std::ptr::null(), 0, 0, 0, 0) },
            ZAKO_OK
        );
        assert_eq!(unsafe { zako_tray_destroy(app, tray_id) }, ZAKO_OK);
    }

    // Cross-thread signal + wake + step + callback-destroy rejection + quit.
    let sig_thread = thread::spawn(move || {
        let ptr = app_addr as *const ZakoApp;
        assert_eq!(unsafe { zako_app_signal(ptr) }, ZAKO_OK);
        assert_eq!(unsafe { zako_app_wake(ptr) }, ZAKO_OK);
    });
    sig_thread.join().unwrap();

    assert_eq!(unsafe { zako_app_step(app) }, ZAKO_OK);
    if counters.dispatch_count.load(Ordering::SeqCst) == 0 {
        assert_eq!(unsafe { zako_app_step(app) }, ZAKO_OK);
    }
    assert!(counters.dispatch_count.load(Ordering::SeqCst) >= 1);
    assert_eq!(
        counters.destroy_inside_cb_status.get(),
        ZAKO_ERR_ALREADY_RUNNING
    );

    assert_eq!(unsafe { zako_app_quit(app) }, ZAKO_OK);
    assert_eq!(unsafe { zako_app_step(app) }, ZAKO_OK);
    assert_eq!(counters.quit_requested.load(Ordering::SeqCst), 1);
    assert_eq!(counters.terminating.load(Ordering::SeqCst), 1);

    assert_eq!(unsafe { zako_app_destroy(app) }, ZAKO_OK);
    assert_eq!(unsafe { zako_app_destroy(std::ptr::null_mut()) }, ZAKO_OK);
}
