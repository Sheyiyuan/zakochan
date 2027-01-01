//! M3 (`ZK-004`) GPU presentation (`wgpu` + `egl`) and additive EGL window C ABI tests.

use std::ffi::c_void;
use std::mem::size_of;
use std::thread;

use super::*;

#[test]
fn m3_feature_bitmask_matches_cargo_features() {
    let features = zako_build_features();
    assert_ne!(
        features & ZAKO_FEATURE_SHM,
        0,
        "ZAKO_FEATURE_SHM must always be set as baseline channel"
    );
    assert_eq!(
        (features & ZAKO_FEATURE_WGPU) != 0,
        cfg!(feature = "wgpu"),
        "ZAKO_FEATURE_WGPU mismatch"
    );
    assert_eq!(
        (features & ZAKO_FEATURE_EGL) != 0,
        cfg!(feature = "egl"),
        "ZAKO_FEATURE_EGL mismatch"
    );
}

#[test]
fn m3_egl_window_ffi_out_ptr_zeroed_on_null_app_and_invalid_out_ptr() {
    // Null out pointer -> ZAKO_ERR_INVALID_ARG.
    assert_eq!(
        unsafe { zako_surface_egl_window_create(std::ptr::null_mut(), 1, 64, 64, std::ptr::null_mut()) },
        ZAKO_ERR_INVALID_ARG
    );

    // Non-null out pointer is zero-initialized immediately on entry even when app is null.
    let mut sentinel: *mut c_void = 0x1234usize as *mut c_void;
    assert_eq!(
        unsafe { zako_surface_egl_window_create(std::ptr::null_mut(), 1, 64, 64, &mut sentinel) },
        ZAKO_ERR_INVALID_ARG
    );
    assert!(sentinel.is_null());

    assert_eq!(
        unsafe { zako_surface_egl_window_resize(std::ptr::null_mut(), 1, 64, 64, 0, 0) },
        ZAKO_ERR_INVALID_ARG
    );
    assert_eq!(
        unsafe { zako_surface_egl_window_destroy(std::ptr::null_mut(), 1) },
        ZAKO_ERR_INVALID_ARG
    );
}

#[test]
fn wayland_m3_egl_window_ffi_lifecycle_and_safety() {
    if !std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) {
        return;
    }

    let name = b"zakochan-m3-egl-ffi";
    let app_id = b"com.sheyiyuan.zakochan.m3eglffi";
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

    let win_cfg = ZakoWindowConfig {
        struct_size: size_of::<ZakoWindowConfig>() as u32,
        flags: ZAKO_WIN_FRAMELESS | ZAKO_WIN_TRANSPARENT | ZAKO_WIN_RESIZABLE,
        title: ZakoStr::default(),
        app_id: ZakoStr::default(),
        parent_window_id: 0,
        layer: std::ptr::null(),
        flyout: std::ptr::null(),
        opacity: 1.0,
        bounds: ZakoRect {
            x: 0,
            y: 0,
            width: 128,
            height: 96,
        },
        min_size: ZakoSize::default(),
        max_size: ZakoSize::default(),
        background_color: ZakoColor::default(),
        has_background_color: 0,
        _pad: [0; 3],
    };
    let mut win_id = 0u64;
    assert_eq!(
        unsafe { zako_window_create(app, &win_cfg, &mut win_id) },
        ZAKO_OK
    );

    // Wrong-thread check applies uniformly regardless of egl feature.
    let app_addr = app as usize;
    let wrong_thread = thread::spawn(move || {
        let ptr = app_addr as *mut ZakoApp;
        let mut out: *mut c_void = 0xDEADusize as *mut c_void;
        let st_create = unsafe { zako_surface_egl_window_create(ptr, win_id, 64, 64, &mut out) };
        let st_resize = unsafe { zako_surface_egl_window_resize(ptr, win_id, 64, 64, 0, 0) };
        let st_destroy = unsafe { zako_surface_egl_window_destroy(ptr, win_id) };
        (st_create, out.is_null(), st_resize, st_destroy)
    })
    .join()
    .unwrap();
    assert_eq!(
        wrong_thread,
        (
            ZAKO_ERR_WRONG_THREAD,
            true,
            ZAKO_ERR_WRONG_THREAD,
            ZAKO_ERR_WRONG_THREAD
        )
    );

    #[cfg(not(feature = "egl"))]
    {
        let mut egl_win: *mut c_void = 0xCAFEusize as *mut c_void;
        assert_eq!(
            unsafe { zako_surface_egl_window_create(app, win_id, 128, 96, &mut egl_win) },
            ZAKO_ERR_UNSUPPORTED
        );
        assert!(egl_win.is_null());
        assert_eq!(
            unsafe { zako_surface_egl_window_resize(app, win_id, 160, 120, 0, 0) },
            ZAKO_ERR_UNSUPPORTED
        );
        assert_eq!(
            unsafe { zako_surface_egl_window_destroy(app, win_id) },
            ZAKO_ERR_UNSUPPORTED
        );
    }

    #[cfg(feature = "egl")]
    {
        // Unmapped window (not yet shown) cannot host a wl_egl_window.
        let mut egl_win: *mut c_void = 0xCAFEusize as *mut c_void;
        assert_eq!(
            unsafe { zako_surface_egl_window_create(app, win_id, 128, 96, &mut egl_win) },
            ZAKO_ERR_INVALID_ARG
        );
        assert!(egl_win.is_null());

        // Map window, then validate zero-dimension rejection, create, duplicate rejection, resize, destroy.
        assert_eq!(unsafe { zako_window_show_inactive(app, win_id) }, ZAKO_OK);

        assert_eq!(
            unsafe { zako_surface_egl_window_create(app, win_id, 0, 96, &mut egl_win) },
            ZAKO_ERR_INVALID_ARG
        );
        assert!(egl_win.is_null());

        assert_eq!(
            unsafe { zako_surface_egl_window_create(app, win_id, 128, 96, &mut egl_win) },
            ZAKO_OK
        );
        assert!(!egl_win.is_null());

        // Duplicate create without destroy is rejected cleanly without leaking.
        let mut dup: *mut c_void = 0xBEEFusize as *mut c_void;
        assert_eq!(
            unsafe { zako_surface_egl_window_create(app, win_id, 128, 96, &mut dup) },
            ZAKO_ERR_ALREADY_RUNNING
        );
        assert!(dup.is_null());

        // Resize succeeds on valid dimensions and rejects invalid dimensions.
        assert_eq!(
            unsafe { zako_surface_egl_window_resize(app, win_id, 0, 120, 0, 0) },
            ZAKO_ERR_INVALID_ARG
        );
        assert_eq!(
            unsafe { zako_surface_egl_window_resize(app, win_id, 160, 120, 0, 0) },
            ZAKO_OK
        );

        // Explicit destroy is idempotent; resize after destroy returns NOT_FOUND.
        assert_eq!(
            unsafe { zako_surface_egl_window_destroy(app, win_id) },
            ZAKO_OK
        );
        assert_eq!(
            unsafe { zako_surface_egl_window_destroy(app, win_id) },
            ZAKO_OK
        );
        assert_eq!(
            unsafe { zako_surface_egl_window_resize(app, win_id, 160, 120, 0, 0) },
            ZAKO_ERR_NOT_FOUND
        );

        // Re-create, then hide window: hide MUST auto-destroy wl_egl_window before wl_surface!
        assert_eq!(
            unsafe { zako_surface_egl_window_create(app, win_id, 128, 96, &mut egl_win) },
            ZAKO_OK
        );
        assert!(!egl_win.is_null());
        assert_eq!(unsafe { zako_window_hide(app, win_id) }, ZAKO_OK);
        assert_eq!(
            unsafe { zako_surface_egl_window_resize(app, win_id, 160, 120, 0, 0) },
            ZAKO_ERR_NOT_FOUND
        );

        // Show again, create wl_egl_window, and verify window_destroy tears it down safely.
        assert_eq!(unsafe { zako_window_show_inactive(app, win_id) }, ZAKO_OK);
        assert_eq!(
            unsafe { zako_surface_egl_window_create(app, win_id, 96, 64, &mut egl_win) },
            ZAKO_OK
        );
        assert!(!egl_win.is_null());
    }

    assert_eq!(unsafe { zako_window_destroy(app, win_id) }, ZAKO_OK);
    assert_eq!(unsafe { zako_app_destroy(app) }, ZAKO_OK);
}

#[cfg(feature = "wgpu")]
#[test]
fn wayland_m3_wgpu_transparent_surface_live_present_and_resize() {
    use zako_present::wgpu_surface::{
        WaylandRawHandles, WgpuPixelFormat, WgpuPresentError, WgpuSurface, WgpuSurfaceConfig,
    };
    use zako_runtime::wayland::WaylandRuntime;
    use zako_runtime::{RuntimeConfig, WindowCreateParams, win_flags};

    if !std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) {
        return;
    }

    let (mut rt, _ctrl) = WaylandRuntime::new(RuntimeConfig {
        name: "zakochan-wgpu-live".into(),
        app_id: "com.sheyiyuan.zakochan.wgpulive".into(),
        flags: 0,
    })
    .expect("WaylandRuntime::new failed");

    let win_id = rt
        .create_window(WindowCreateParams {
            flags: win_flags::FRAMELESS | win_flags::TRANSPARENT | win_flags::RESIZABLE,
            title: "zakochan wgpu live".into(),
            app_id: "com.sheyiyuan.zakochan.wgpulive".into(),
            parent_window_id: None,
            layer: None,
            flyout: None,
            bounds: zako_core::Rect::new(0, 0, 128, 96),
            min_size: zako_core::Size::default(),
            max_size: zako_core::Size::default(),
        })
        .expect("create_window failed");
    rt.show_window(win_id, true).expect("show_window failed");
    rt.pump_protocol_nonblocking();

    let raw = rt
        .surface_native_handles(win_id)
        .expect("surface_native_handles failed");
    let handles = WaylandRawHandles::from_raw_ptrs(raw.display, raw.surface)
        .expect("non-null Wayland native handles");

    // Scope WgpuSurface strictly inside WaylandRuntime lifetime.
    {
        let res = unsafe {
            WgpuSurface::new(
                handles,
                WgpuSurfaceConfig {
                    width: 128,
                    height: 96,
                    scale_numerator: 150, // 1.25x fractional scale => 160x120
                    transparent: true,
                    fifo_vsync: true,
                },
            )
        };
        let mut gpu = match res {
            Ok(s) => s,
            Err(WgpuPresentError::NoAdapter(reason)) => {
                eprintln!("[skip] no compatible wgpu GPU adapter available: {reason}");
                rt.destroy_window(win_id).expect("destroy_window failed");
                return;
            }
            Err(err) => panic!("WgpuSurface::new failed unexpectedly: {err}"),
        };

        assert_eq!(gpu.physical_size(), (160, 120));
        eprintln!(
            "[wgpu live] format={:?} alpha_mode={:?} present_mode={:?} physical={:?}",
            gpu.format(),
            gpu.alpha_mode(),
            gpu.present_mode(),
            gpu.physical_size()
        );

        // Present multiple consecutive premultiplied semi-transparent BGRA8 frames
        // to verify queue.submit() flushes staging buffers with zero leak/error.
        let mut bgra = vec![0u8; 160 * 120 * 4];
        for frame_idx in 0u8..4 {
            for px in bgra.as_chunks_mut::<4>().0 {
                *px = [0x40 + frame_idx * 10, 0x30, 0x10, 0x80];
            }
            gpu.present_pixels(&bgra, 160 * 4, WgpuPixelFormat::PremulBgra8, 160, 120)
                .expect("present_pixels (PremulBgra8) failed");
            rt.surface_request_frame(win_id)
                .expect("surface_request_frame on wgpu surface failed");
            rt.pump_protocol_nonblocking();
        }

        // Fractional resize to 1.5x (180/120) on 120x80 logical => 180x120 physical.
        let resized = gpu
            .resize_logical(120, 80, 180)
            .expect("resize_logical failed");
        assert_eq!(resized, (180, 120));

        // Present multiple consecutive frames at resized dimensions (verifies no UAF after resize).
        let mut rgba = vec![0u8; 180 * 120 * 4];
        for frame_idx in 0u8..4 {
            for px in rgba.as_chunks_mut::<4>().0 {
                *px = [0x20 + frame_idx * 10, 0x70, 0x40, 0xA0];
            }
            gpu.present_pixels(&rgba, 180 * 4, WgpuPixelFormat::PremulRgba8, 180, 120)
                .expect("present_pixels (PremulRgba8 after resize) failed");
            rt.pump_protocol_nonblocking();
        }
    }

    rt.destroy_window(win_id).expect("destroy_window failed");
}

#[cfg(feature = "egl")]
#[test]
fn wayland_m3_egl_window_and_context_live_swap() {
    use std::ptr::NonNull;
    use zako_present::egl_window::{WaylandEglContext, WaylandEglWindow};
    use zako_runtime::wayland::WaylandRuntime;
    use zako_runtime::{RuntimeConfig, WindowCreateParams, win_flags};

    if !std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) {
        return;
    }

    let (mut rt, _ctrl) = WaylandRuntime::new(RuntimeConfig {
        name: "zakochan-egl-live".into(),
        app_id: "com.sheyiyuan.zakochan.egllive".into(),
        flags: 0,
    })
    .expect("WaylandRuntime::new failed");

    let win_id = rt
        .create_window(WindowCreateParams {
            flags: win_flags::FRAMELESS | win_flags::TRANSPARENT | win_flags::RESIZABLE,
            title: "zakochan egl live".into(),
            app_id: "com.sheyiyuan.zakochan.egllive".into(),
            parent_window_id: None,
            layer: None,
            flyout: None,
            bounds: zako_core::Rect::new(0, 0, 128, 96),
            min_size: zako_core::Size::default(),
            max_size: zako_core::Size::default(),
        })
        .expect("create_window failed");
    rt.show_window(win_id, true).expect("show_window failed");
    rt.pump_protocol_nonblocking();

    let raw = rt
        .surface_native_handles(win_id)
        .expect("surface_native_handles failed");
    let display = NonNull::new(raw.display).expect("non-null wl_display");
    let surface = NonNull::new(raw.surface).expect("non-null wl_surface");

    // Strictly destroy WaylandEglContext -> WaylandEglWindow -> WaylandRuntime.
    {
        let mut egl_win = unsafe { WaylandEglWindow::new(surface, 128, 96) }
            .expect("WaylandEglWindow::new failed");
        assert_eq!(egl_win.requested_size(), (128, 96));

        egl_win
            .resize(192, 144, 0, 0)
            .expect("WaylandEglWindow::resize failed");
        assert_eq!(egl_win.requested_size(), (192, 144));
        let initial_attached = egl_win.attached_size();
        eprintln!("[egl live] initial attached_size={initial_attached:?}");

        match unsafe { WaylandEglContext::new(display, &egl_win) } {
            Ok(ctx) => {
                ctx.make_current().expect("eglMakeCurrent failed");
                ctx.swap_buffers().expect("eglSwapBuffers failed");
                rt.surface_request_frame(win_id)
                    .expect("surface_request_frame on EGL surface failed");
                rt.pump_protocol_nonblocking();
                let attached_after = egl_win.attached_size();
                eprintln!(
                    "[egl live] api={:?} egl_version={:?} attached_after_swap={attached_after:?}",
                    ctx.api(),
                    ctx.egl_version()
                );
                assert_eq!(attached_after, (192, 144));

                // Context isolation regression: creating & dropping a second EGL context
                // on a sibling window while `ctx` is current must NOT unbind `ctx`.
                let win_id_b = rt
                    .create_window(WindowCreateParams {
                        flags: win_flags::FRAMELESS | win_flags::TRANSPARENT,
                        title: "zakochan egl live B".into(),
                        app_id: "com.sheyiyuan.zakochan.egllive".into(),
                        parent_window_id: None,
                        layer: None,
                        flyout: None,
                        bounds: zako_core::Rect::new(0, 0, 64, 64),
                        min_size: zako_core::Size::default(),
                        max_size: zako_core::Size::default(),
                    })
                    .expect("create_window B failed");
                rt.show_window(win_id_b, true).expect("show_window B failed");
                rt.pump_protocol_nonblocking();
                let raw_b = rt
                    .surface_native_handles(win_id_b)
                    .expect("surface_native_handles B failed");
                let surf_b = NonNull::new(raw_b.surface).expect("non-null wl_surface B");
                {
                    let egl_win_b = unsafe { WaylandEglWindow::new(surf_b, 64, 64) }
                        .expect("WaylandEglWindow B failed");
                    let ctx_b = unsafe { WaylandEglContext::new(display, &egl_win_b) }
                        .expect("WaylandEglContext B failed");
                    // Re-ensure ctx (window A) is current, then drop ctx_b!
                    ctx.make_current().expect("re-bind ctx A failed");
                    drop(ctx_b);
                    drop(egl_win_b);
                }
                rt.destroy_window(win_id_b).expect("destroy_window B failed");
                // ctx A must still be able to swap cleanly without re-binding.
                ctx.swap_buffers().expect("ctx A swap_buffers after dropping ctx B failed");

                ctx.release_current().expect("release_current failed");
                drop(ctx);
            }
            Err(err) => {
                eprintln!("[skip] EGL context creation unavailable in this environment: {err}");
            }
        }
        drop(egl_win);
    }

    rt.destroy_window(win_id).expect("destroy_window failed");
}
