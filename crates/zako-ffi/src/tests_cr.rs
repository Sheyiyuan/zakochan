//! Adversarial CR regression tests for C ABI safety, NUL/length validation,
//! out-parameter zero-initialization, clipboard formats, nested popups, and
//! clean PortalWorker / ThemeWatcher lifecycle.

use super::*;
use std::mem::size_of;

#[test]
fn frozen_text_trait_and_clipboard_format_constants_match_contract() {
    assert_eq!(ZAKO_TEXT_KEYBOARD_DEFAULT, 0);
    assert_eq!(ZAKO_TEXT_KEYBOARD_EMAIL, 1);
    assert_eq!(ZAKO_TEXT_KEYBOARD_NUMBER, 2);
    assert_eq!(ZAKO_TEXT_KEYBOARD_DECIMAL, 3);
    assert_eq!(ZAKO_TEXT_KEYBOARD_PHONE, 4);
    assert_eq!(ZAKO_TEXT_KEYBOARD_URL, 5);
    assert_eq!(ZAKO_TEXT_KEYBOARD_SEARCH, 6);
    assert_eq!(ZAKO_TEXT_KEYBOARD_ASCII, 7);

    assert_eq!(ZAKO_RETURN_KEY_DEFAULT, 0);
    assert_eq!(ZAKO_RETURN_KEY_DONE, 1);
    assert_eq!(ZAKO_RETURN_KEY_GO, 2);
    assert_eq!(ZAKO_RETURN_KEY_NEXT, 3);
    assert_eq!(ZAKO_RETURN_KEY_SEARCH, 4);
    assert_eq!(ZAKO_RETURN_KEY_SEND, 5);

    assert_eq!(ZAKO_CAPITALIZE_DEFAULT, 0);
    assert_eq!(ZAKO_CAPITALIZE_NONE, 1);
    assert_eq!(ZAKO_CAPITALIZE_WORDS, 2);
    assert_eq!(ZAKO_CAPITALIZE_SENTENCES, 3);
    assert_eq!(ZAKO_CAPITALIZE_CHARACTERS, 4);

    assert_eq!(ZAKO_AUTOCORRECT_DEFAULT, 0);
    assert_eq!(ZAKO_AUTOCORRECT_ON, 1);
    assert_eq!(ZAKO_AUTOCORRECT_OFF, 2);

    assert_eq!(ZAKO_CLIPBOARD_FORMAT_TEXT, 1 << 0);
    assert_eq!(ZAKO_CLIPBOARD_FORMAT_PNG, 1 << 1);
}

#[test]
fn read_zako_str_rejects_embedded_nul_and_oversized_inputs() {
    let with_nul = b"hello\0world";
    let res = unsafe {
        read_zako_str(ZakoStr {
            ptr: with_nul.as_ptr(),
            len: with_nul.len(),
        })
    };
    assert_eq!(res, Err(ZAKO_ERR_INVALID_ARG));

    // Oversized (> 4 MiB) rejected without attempting huge allocation or slice read.
    let res_big = unsafe {
        read_zako_str(ZakoStr {
            ptr: with_nul.as_ptr(),
            len: MAX_FFI_STRING_BYTES + 1,
        })
    };
    assert_eq!(res_big, Err(ZAKO_ERR_INVALID_ARG));

    // Clipboard text helper allows embedded NUL up to 32 MiB and rejects > 32 MiB.
    let res_clip_ok = unsafe {
        read_zako_str_allow_nul(
            ZakoStr {
                ptr: with_nul.as_ptr(),
                len: with_nul.len(),
            },
            MAX_CLIPBOARD_WRITE_BYTES,
        )
    };
    assert_eq!(res_clip_ok.as_deref(), Ok("hello\0world"));

    let res_clip_big = unsafe {
        read_zako_str_allow_nul(
            ZakoStr {
                ptr: with_nul.as_ptr(),
                len: MAX_CLIPBOARD_WRITE_BYTES + 1,
            },
            MAX_CLIPBOARD_WRITE_BYTES,
        )
    };
    assert_eq!(res_clip_big, Err(ZAKO_ERR_INVALID_ARG));
}

#[test]
fn out_parameters_are_zero_initialized_even_on_early_error_paths() {
    let bogus_ptr = 0xDEAD_BEEFusize as *mut u8;

    let mut out_app = 0xCAFE_BABEusize as *mut ZakoApp;
    assert_eq!(
        unsafe { zako_app_create(std::ptr::null(), std::ptr::null(), &mut out_app) },
        ZAKO_ERR_INVALID_ARG
    );
    assert!(out_app.is_null());

    let mut out_list = ZakoDisplayList {
        items: bogus_ptr.cast(),
        len: 99,
        cap: 99,
    };
    assert_eq!(
        unsafe { zako_screen_displays(std::ptr::null(), &mut out_list) },
        ZAKO_ERR_INVALID_ARG
    );
    assert!(out_list.items.is_null());
    assert_eq!((out_list.len, out_list.cap), (0, 0));
    unsafe { zako_display_list_free(&mut out_list) };

    let mut out_text = ZakoOwnedBytes {
        ptr: bogus_ptr,
        len: 42,
        cap: 42,
    };
    assert_eq!(
        unsafe { zako_clipboard_read_text(std::ptr::null(), &mut out_text) },
        ZAKO_ERR_INVALID_ARG
    );
    assert!(out_text.ptr.is_null());
    assert_eq!((out_text.len, out_text.cap), (0, 0));
    unsafe { zako_bytes_free(&mut out_text) };

    let mut out_png = ZakoOwnedBytes {
        ptr: bogus_ptr,
        len: 42,
        cap: 42,
    };
    assert_eq!(
        unsafe { zako_clipboard_read_png(std::ptr::null(), &mut out_png) },
        ZAKO_ERR_INVALID_ARG
    );
    assert!(out_png.ptr.is_null());
    assert_eq!((out_png.len, out_png.cap), (0, 0));
    unsafe { zako_bytes_free(&mut out_png) };

    let mut out_mask = 0xFFFF_FFFFu32;
    assert_eq!(
        unsafe { zako_clipboard_formats(std::ptr::null_mut(), &mut out_mask) },
        ZAKO_ERR_INVALID_ARG
    );
    assert_eq!(out_mask, 0);

    let mut out_open = ZakoOwnedBytes {
        ptr: bogus_ptr,
        len: 10,
        cap: 10,
    };
    assert_eq!(
        unsafe { zako_portal_open_file(std::ptr::null_mut(), std::ptr::null(), &mut out_open) },
        ZAKO_ERR_INVALID_ARG
    );
    assert!(out_open.ptr.is_null());
    assert_eq!((out_open.len, out_open.cap), (0, 0));
    unsafe { zako_bytes_free(&mut out_open) };

    let mut out_save = ZakoOwnedBytes {
        ptr: bogus_ptr,
        len: 10,
        cap: 10,
    };
    assert_eq!(
        unsafe { zako_portal_save_file(std::ptr::null_mut(), std::ptr::null(), &mut out_save) },
        ZAKO_ERR_INVALID_ARG
    );
    assert!(out_save.ptr.is_null());
    assert_eq!((out_save.len, out_save.cap), (0, 0));
    unsafe { zako_bytes_free(&mut out_save) };
}

#[test]
fn wayland_cr_regressions_formats_nested_popups_flags_and_multi_lifecycle() {
    let has_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    if !has_wayland {
        return;
    }

    let name = b"zakochan-cr-smoke";
    let app_id = b"com.sheyiyuan.zakochan.crsmoke";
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

    // Create & destroy once to prove PortalWorker/theme never poison ashpd::SESSION.
    let mut app1: *mut ZakoApp = std::ptr::null_mut();
    assert_eq!(unsafe { zako_app_create(&cfg, &cbs, &mut app1) }, ZAKO_OK);
    assert_eq!(unsafe { zako_app_destroy(app1) }, ZAKO_OK);

    // Second runtime lifecycle on the same process.
    let mut app: *mut ZakoApp = std::ptr::null_mut();
    assert_eq!(unsafe { zako_app_create(&cfg, &cbs, &mut app) }, ZAKO_OK);

    // 1. Unknown flags in FileDialogConfig and NotificationConfig are rejected,
    //    and out_paths is guaranteed zeroed.
    let bad_flags_fd = ZakoFileDialogConfig {
        struct_size: size_of::<ZakoFileDialogConfig>() as u32,
        flags: 1 << 3,
        title: ZakoStr::default(),
        accept_label: ZakoStr::default(),
        directory: ZakoStr::default(),
        default_name: ZakoStr::default(),
        filters_spec: ZakoStr::default(),
    };
    let mut out_paths = ZakoOwnedBytes {
        ptr: 0x1234usize as *mut u8,
        len: 7,
        cap: 7,
    };
    assert_eq!(
        unsafe { zako_portal_open_file(app, &bad_flags_fd, &mut out_paths) },
        ZAKO_ERR_INVALID_ARG
    );
    assert!(out_paths.ptr.is_null());
    assert_eq!((out_paths.len, out_paths.cap), (0, 0));

    let nid = b"n1";
    let ntitle = b"Title";
    let bad_flags_notif = ZakoNotificationConfig {
        struct_size: size_of::<ZakoNotificationConfig>() as u32,
        flags: 1,
        id: ZakoStr {
            ptr: nid.as_ptr(),
            len: nid.len(),
        },
        title: ZakoStr {
            ptr: ntitle.as_ptr(),
            len: ntitle.len(),
        },
        body: ZakoStr::default(),
    };
    assert_eq!(
        unsafe { zako_portal_show_notification(app, &bad_flags_notif) },
        ZAKO_ERR_INVALID_ARG
    );

    // 2. Invalid open_uri does not consume staged activation_token.
    let tok = b"test-activation-token";
    let tok_str = ZakoStr {
        ptr: tok.as_ptr(),
        len: tok.len(),
    };
    assert_eq!(unsafe { zako_app_set_activation_token(app, &tok_str) }, ZAKO_OK);
    let bad_uri = b"not a valid uri :::";
    let bad_uri_str = ZakoStr {
        ptr: bad_uri.as_ptr(),
        len: bad_uri.len(),
    };
    assert_eq!(unsafe { zako_portal_open_uri(app, &bad_uri_str) }, ZAKO_ERR_INVALID_ARG);
    let still_staged = unsafe { (&*app).try_runtime_mut().unwrap().take_activation_token() };
    assert_eq!(still_staged.as_deref(), Some("test-activation-token"));

    // 3. Clipboard formats lightweight probe + oversized PNG write cap.
    let sample_text = b"zakochan-formats-test";
    let text_arg = ZakoStr {
        ptr: sample_text.as_ptr(),
        len: sample_text.len(),
    };
    assert_eq!(unsafe { zako_clipboard_write_text(app, &text_arg) }, ZAKO_OK);
    let mut mask = 0u32;
    assert_eq!(unsafe { zako_clipboard_formats(app, &mut mask) }, ZAKO_OK);
    assert_eq!(mask, ZAKO_CLIPBOARD_FORMAT_TEXT);

    let fake_png = [137u8, 80, 78, 71, 13, 10, 26, 10];
    let png_arg = ZakoBytes {
        ptr: fake_png.as_ptr(),
        len: fake_png.len(),
    };
    assert_eq!(unsafe { zako_clipboard_write_png(app, &png_arg) }, ZAKO_OK);
    assert_eq!(unsafe { zako_clipboard_formats(app, &mut mask) }, ZAKO_OK);
    assert_eq!(mask, ZAKO_CLIPBOARD_FORMAT_PNG);

    let huge_png = ZakoBytes {
        ptr: fake_png.as_ptr(),
        len: MAX_CLIPBOARD_WRITE_BYTES + 1,
    };
    assert_eq!(unsafe { zako_clipboard_write_png(app, &huge_png) }, ZAKO_ERR_INVALID_ARG);

    assert_eq!(unsafe { zako_clipboard_clear(app) }, ZAKO_OK);
    assert_eq!(unsafe { zako_clipboard_formats(app, &mut mask) }, ZAKO_OK);
    assert_eq!(mask, 0);

    // 4. Nested popups (parent -> child1 -> child2): hide/destroy parent must
    //    tear down descendants post-order without protocol errors; reposition on
    //    mapped popup succeeds; failed show keeps visible == 0.
    let xdg_cfg = ZakoWindowConfig {
        struct_size: size_of::<ZakoWindowConfig>() as u32,
        flags: ZAKO_WIN_RESIZABLE | ZAKO_WIN_FOCUSABLE,
        title: ZakoStr::default(),
        app_id: ZakoStr::default(),
        parent_window_id: 0,
        layer: std::ptr::null(),
        flyout: std::ptr::null(),
        opacity: 1.0,
        bounds: ZakoRect {
            x: 0,
            y: 0,
            width: 300,
            height: 200,
        },
        min_size: ZakoSize::default(),
        max_size: ZakoSize::default(),
        background_color: ZakoColor::default(),
        has_background_color: 0,
        _pad: [0; 3],
    };
    let mut parent_id = 0u64;
    assert_eq!(unsafe { zako_window_create(app, &xdg_cfg, &mut parent_id) }, ZAKO_OK);

    // Embedded NUL in window title rejected without panic.
    let nul_title = b"bad\0title";
    let nul_title_str = ZakoStr {
        ptr: nul_title.as_ptr(),
        len: nul_title.len(),
    };
    assert_eq!(
        unsafe { zako_window_set_title(app, parent_id, &nul_title_str) },
        ZAKO_ERR_INVALID_ARG
    );

    let fly1 = ZakoFlyoutConfig {
        struct_size: size_of::<ZakoFlyoutConfig>() as u32,
        _pad0: 0,
        parent_window_id: parent_id,
        tray_id: 0,
        anchor: ZakoRect {
            x: 10,
            y: 10,
            width: 40,
            height: 20,
        },
        gap: 4,
        side: ZAKO_SIDE_BOTTOM as u8,
        align: ZAKO_ALIGN_START as u8,
        focusable: 1,
        popover: 0,
    };
    let popup1_cfg = ZakoWindowConfig {
        flyout: &fly1,
        parent_window_id: parent_id,
        bounds: ZakoRect {
            x: 0,
            y: 0,
            width: 140,
            height: 90,
        },
        ..xdg_cfg
    };
    let mut popup1_id = 0u64;
    assert_eq!(unsafe { zako_window_create(app, &popup1_cfg, &mut popup1_id) }, ZAKO_OK);

    // Showing popup while parent is still unmapped fails and MUST NOT mark popup visible.
    assert_eq!(unsafe { zako_window_show(app, popup1_id) }, ZAKO_ERR_UNSUPPORTED);
    let mut vis = 1u8;
    assert_eq!(unsafe { zako_window_is_visible(app, popup1_id, &mut vis) }, ZAKO_OK);
    assert_eq!(vis, 0);

    // Map parent -> popup1 -> popup2, resize/reposition popup1, then hide parent.
    assert_eq!(unsafe { zako_window_show(app, parent_id) }, ZAKO_OK);
    assert_eq!(unsafe { zako_window_show(app, popup1_id) }, ZAKO_OK);
    let fly2 = ZakoFlyoutConfig {
        parent_window_id: popup1_id,
        ..fly1
    };
    let popup2_cfg = ZakoWindowConfig {
        flyout: &fly2,
        parent_window_id: popup1_id,
        ..popup1_cfg
    };
    let mut popup2_id = 0u64;
    assert_eq!(unsafe { zako_window_create(app, &popup2_cfg, &mut popup2_id) }, ZAKO_OK);
    assert_eq!(unsafe { zako_window_show(app, popup2_id) }, ZAKO_OK);

    let new_bounds = ZakoRect {
        x: 0,
        y: 0,
        width: 180,
        height: 110,
    };
    assert_eq!(unsafe { zako_window_set_bounds(app, popup1_id, &new_bounds) }, ZAKO_OK);
    assert_eq!(unsafe { zako_app_wake(app) }, ZAKO_OK);
    assert_eq!(unsafe { zako_app_step(app) }, ZAKO_OK);

    // Hiding parent tears down popup2 then popup1 in post-order before parent.
    assert_eq!(unsafe { zako_window_hide(app, parent_id) }, ZAKO_OK);
    assert_eq!(unsafe { zako_window_is_visible(app, popup2_id, &mut vis) }, ZAKO_OK);
    assert_eq!(vis, 0);
    assert_eq!(unsafe { zako_window_is_visible(app, popup1_id, &mut vis) }, ZAKO_OK);
    assert_eq!(vis, 0);

    // Re-show chain, then destroy parent directly (cascading post-order destroy).
    assert_eq!(unsafe { zako_window_show(app, parent_id) }, ZAKO_OK);
    assert_eq!(unsafe { zako_window_show(app, popup1_id) }, ZAKO_OK);
    assert_eq!(unsafe { zako_window_show(app, popup2_id) }, ZAKO_OK);
    assert_eq!(unsafe { zako_window_destroy(app, parent_id) }, ZAKO_OK);
    assert_eq!(unsafe { zako_window_is_visible(app, popup1_id, &mut vis) }, ZAKO_ERR_NOT_FOUND);
    assert_eq!(unsafe { zako_window_is_visible(app, popup2_id, &mut vis) }, ZAKO_ERR_NOT_FOUND);
    assert_eq!(unsafe { zako_app_wake(app) }, ZAKO_OK);
    assert_eq!(unsafe { zako_app_step(app) }, ZAKO_OK);

    assert_eq!(unsafe { zako_app_destroy(app) }, ZAKO_OK);
}
