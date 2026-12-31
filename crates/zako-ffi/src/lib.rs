//! C ABI v0 bindings (`libzakochan.so`) corresponding 1:1 with
//! `crates/zako-ffi/include/zakochan.h`.
//!
//! M0 freezes the ABI layout, version/feature negotiation, thread-affinity
//! checks, and memory ownership helpers. Wayland runtime dispatch is wired in
//! M1 (`ZK-002`) and M2 (`ZK-003`).
//!
//! # Safety Contract
//! All `extern "C"` functions in this crate follow the pointer-validity,
//! borrowing, and thread-affinity rules documented in `docs/abi-v0.md` and
//! `include/zakochan.h`.
#![allow(clippy::missing_safety_doc)]

pub mod abi;
pub mod app;
pub mod surface;
pub mod tray;
pub mod window;

pub use abi::*;
pub use app::*;
pub use surface::*;
pub use tray::*;
pub use window::*;

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::{self, ThreadId};

/// Main-thread-only mutable runtime state held behind interior mutability so
/// thread-safe FFI entrypoints (`zako_app_is_main_thread`, `signal`, `wake`,
/// `quit`) can safely share `&ZakoApp` without ever aliasing `&mut ZakoApp`.
pub(crate) struct AppMainState {
    pub(crate) _name: String,
    pub(crate) _app_id: String,
    pub(crate) _flags: u32,
    pub(crate) _callbacks: ZakoAppCallbacks,
    pub(crate) activation_token: Option<String>,
}

/// Opaque runtime application state owned by `zako-ffi`.
pub struct ZakoApp {
    pub(crate) main_thread: ThreadId,
    /// Tracks active calls inside `[thread-safe]` APIs to catch invalid
    /// concurrent `zako_app_destroy` calls.
    pub(crate) in_flight: AtomicUsize,
    /// True while a synchronous main-thread callback is executing.
    pub(crate) in_callback: Cell<bool>,
    pub(crate) main: RefCell<AppMainState>,
}

pub(crate) struct InFlightGuard<'a>(&'a ZakoApp);

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        self.0.in_flight.fetch_sub(1, Ordering::Release);
    }
}

impl ZakoApp {
    pub(crate) fn is_main_thread(&self) -> bool {
        thread::current().id() == self.main_thread
    }

    pub(crate) fn enter_thread_safe(&self) -> InFlightGuard<'_> {
        self.in_flight.fetch_add(1, Ordering::Acquire);
        InFlightGuard(self)
    }
}

/// Validate that `app` is non-null and the caller is on the owning main thread
/// before passing `&ZakoApp` to `f`.
pub(crate) unsafe fn with_main_thread<R>(
    app: *const ZakoApp,
    f: impl FnOnce(&ZakoApp) -> R,
) -> Result<R, ZakoStatus> {
    if app.is_null() {
        return Err(ZAKO_ERR_INVALID_ARG);
    }
    let app_ref = unsafe { &*app };
    if !app_ref.is_main_thread() {
        return Err(ZAKO_ERR_WRONG_THREAD);
    }
    Ok(f(app_ref))
}

pub(crate) unsafe fn check_main_thread(app: *const ZakoApp) -> Result<(), ZakoStatus> {
    unsafe { with_main_thread(app, |_| ()) }
}

/// Safely validate the 4-byte `struct_size` prefix through a raw pointer BEFORE
/// constructing a typed `&T` reference (preventing UB on shorter structs from
/// older clients).
pub(crate) unsafe fn read_sized_struct<'a, T>(ptr: *const T) -> Result<&'a T, ZakoStatus> {
    if ptr.is_null() {
        return Err(ZAKO_ERR_INVALID_ARG);
    }
    if !(ptr as usize).is_multiple_of(std::mem::align_of::<T>()) {
        return Err(ZAKO_ERR_INVALID_ARG);
    }
    let actual = unsafe { ptr.cast::<u32>().read_unaligned() };
    if actual as usize != std::mem::size_of::<T>() {
        return Err(ZAKO_ERR_ABI_MISMATCH);
    }
    Ok(unsafe { &*ptr })
}

pub(crate) unsafe fn read_zako_str(s: ZakoStr) -> Result<String, ZakoStatus> {
    if s.len == 0 {
        return Ok(String::new());
    }
    if s.ptr.is_null() || s.len > isize::MAX as usize {
        return Err(ZAKO_ERR_INVALID_ARG);
    }
    let bytes = unsafe { std::slice::from_raw_parts(s.ptr, s.len) };
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|_| ZAKO_ERR_INVALID_ARG)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, offset_of, size_of};

    #[test]
    fn abi_version_and_default_shm_feature() {
        assert_eq!(zako_abi_version(), 0);
        if cfg!(feature = "shm") {
            assert_ne!(zako_build_features() & ZAKO_FEATURE_SHM, 0);
        }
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

        // Key field-offset checks to catch same-sized field swaps.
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
    fn app_create_enforces_struct_size_and_main_thread_affinity() {
        let name = b"zero-pet";
        let app_id = b"com.sheyiyuan.zeropet";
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

        assert_eq!(
            unsafe { zako_app_create(&cfg, &cbs, &mut app) },
            ZAKO_ERR_ABI_MISMATCH
        );
        assert!(app.is_null());

        cfg.struct_size = size_of::<ZakoAppConfig>() as u32;
        assert_eq!(unsafe { zako_app_create(&cfg, &cbs, &mut app) }, ZAKO_OK);
        assert!(!app.is_null());
        assert_eq!(unsafe { zako_app_is_main_thread(app) }, 1);

        // Non-main thread calling main-thread APIs (including destroy and invalid token)
        // always gets ZAKO_ERR_WRONG_THREAD before parsing arguments.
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

        // Full-damage combinations in zako_surface_present_damage match header docs.
        let pixel = [0u8; 4];
        let dmg = ZakoRect {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        };
        for (dptr, dcnt) in [
            (std::ptr::null(), 0),
            (std::ptr::null(), 1),
            (&raw const dmg, 0),
            (&raw const dmg, 1),
        ] {
            assert_eq!(
                unsafe {
                    zako_surface_present_damage(
                        app,
                        1,
                        pixel.as_ptr(),
                        pixel.len(),
                        4,
                        1,
                        1,
                        ZAKO_PIXEL_PREMUL_BGRA8,
                        dptr,
                        dcnt,
                    )
                },
                ZAKO_ERR_NOT_IMPLEMENTED
            );
        }

        // Activation token staging + clearing works on main thread.
        let tok = b"xdg-tok-123";
        let tok_str = ZakoStr {
            ptr: tok.as_ptr(),
            len: tok.len(),
        };
        assert_eq!(unsafe { zako_app_set_activation_token(app, &tok_str) }, ZAKO_OK);
        assert_eq!(
            unsafe { zako_app_set_activation_token(app, std::ptr::null()) },
            ZAKO_OK
        );

        // Empty owned bytes uses null pointer (Go checkptr safe).
        let mut empty_owned = ZakoOwnedBytes::from_vec(Vec::new());
        assert!(empty_owned.ptr.is_null());
        unsafe { zako_bytes_free(&mut empty_owned) };

        let mut owned = ZakoOwnedBytes::from_vec(vec![1, 2, 3, 4]);
        unsafe { zako_bytes_free(&mut owned) };
        assert!(owned.ptr.is_null());
        assert_eq!(owned.len, 0);
        assert_eq!(owned.cap, 0);

        // DisplayList allocation + free round-trip (including empty & non-empty labels).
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
                rotation: 0,
                internal: true,
                primary: false,
            },
        ]);
        assert_eq!(list.len, 2);
        unsafe { zako_display_list_free(&mut list) };
        assert!(list.items.is_null());
        assert_eq!(list.len, 0);

        assert_eq!(unsafe { zako_app_destroy(app) }, ZAKO_OK);
        assert_eq!(unsafe { zako_app_destroy(std::ptr::null_mut()) }, ZAKO_OK);
    }
}
