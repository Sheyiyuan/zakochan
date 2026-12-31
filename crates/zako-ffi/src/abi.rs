//! `#[repr(C)]` ABI v0 types, status codes, and constants corresponding 1:1
//! with `crates/zako-ffi/include/zakochan.h`.

use std::ffi::c_void;
use zako_core::{DisplayInfo, Rect};

/// Frozen C ABI major version.
pub const ZAKO_ABI_VERSION: u32 = 0;

pub const ZAKO_FEATURE_SHM: u32 = zako_present::FEATURE_SHM;
pub const ZAKO_FEATURE_WGPU: u32 = zako_present::FEATURE_WGPU;
pub const ZAKO_FEATURE_EGL: u32 = zako_present::FEATURE_EGL;

pub type ZakoStatus = i32;
pub const ZAKO_OK: ZakoStatus = 0;
pub const ZAKO_ERR_INVALID_ARG: ZakoStatus = -1;
pub const ZAKO_ERR_WRONG_THREAD: ZakoStatus = -2;
pub const ZAKO_ERR_NOT_FOUND: ZakoStatus = -3;
pub const ZAKO_ERR_UNSUPPORTED: ZakoStatus = -4;
pub const ZAKO_ERR_NOT_IMPLEMENTED: ZakoStatus = -5;
pub const ZAKO_ERR_BACKEND: ZakoStatus = -6;
pub const ZAKO_ERR_ABI_MISMATCH: ZakoStatus = -7;
pub const ZAKO_ERR_ALREADY_RUNNING: ZakoStatus = -8;

pub const ZAKO_PIXEL_PREMUL_BGRA8: u32 = 0;
pub const ZAKO_PIXEL_PREMUL_RGBA8: u32 = 1;
pub const ZAKO_PIXEL_STRAIGHT_RGBA8: u32 = 2;

pub const ZAKO_WIN_HAS_OPACITY: u32 = 1 << 16;

pub const ZAKO_EVENT_IGNORED: u8 = 0;
pub const ZAKO_EVENT_CONSUMED: u8 = 1 << 0;
pub const ZAKO_EVENT_HANDLED: u8 = 1 << 1;

pub const ZAKO_NATIVE_WAYLAND: u32 = 1;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ZakoStr {
    pub ptr: *const u8,
    pub len: usize,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ZakoBytes {
    pub ptr: *const u8,
    pub len: usize,
}

#[repr(C)]
#[derive(Debug)]
pub struct ZakoOwnedBytes {
    pub ptr: *mut u8,
    pub len: usize,
    pub cap: usize,
}

impl Default for ZakoOwnedBytes {
    fn default() -> Self {
        Self {
            ptr: std::ptr::null_mut(),
            len: 0,
            cap: 0,
        }
    }
}

impl ZakoOwnedBytes {
    /// Wrap a Rust `Vec<u8>` for transfer across the C ABI. Returns a zeroed
    /// (null-pointer) struct for empty vectors so Go `checkptr` never observes
    /// `NonNull::dangling()`. Caller must release via [`crate::app::zako_bytes_free`].
    pub fn from_vec(mut vec: Vec<u8>) -> Self {
        if vec.is_empty() || vec.capacity() == 0 {
            return Self::default();
        }
        let out = Self {
            ptr: vec.as_mut_ptr(),
            len: vec.len(),
            cap: vec.capacity(),
        };
        std::mem::forget(vec);
        out
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ZakoRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl From<ZakoRect> for Rect {
    fn from(r: ZakoRect) -> Self {
        Self::new(r.x, r.y, r.width, r.height)
    }
}

impl From<Rect> for ZakoRect {
    fn from(r: Rect) -> Self {
        Self {
            x: r.x,
            y: r.y,
            width: r.width,
            height: r.height,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ZakoRectF {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ZakoSize {
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ZakoColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ZakoDisplayInfo {
    pub id: i64,
    pub scale_factor: f64,
    pub refresh_hz: f64,
    pub label: ZakoStr,
    pub bounds: ZakoRect,
    pub work_area: ZakoRect,
    pub rotation: i32,
    pub internal: u8,
    pub primary: u8,
    pub _pad: [u8; 2],
}

#[repr(C)]
#[derive(Debug)]
pub struct ZakoDisplayList {
    pub items: *mut ZakoDisplayInfo,
    pub len: usize,
    pub cap: usize,
}

impl Default for ZakoDisplayList {
    fn default() -> Self {
        Self {
            items: std::ptr::null_mut(),
            len: 0,
            cap: 0,
        }
    }
}

impl ZakoDisplayList {
    /// Construct an owned C display list from `DisplayInfo` snapshots.
    ///
    /// Empty lists and empty labels use null pointers; non-empty labels are
    /// allocated as exact-sized boxed byte slices and freed in
    /// [`crate::app::zako_display_list_free`].
    pub fn from_displays(displays: &[DisplayInfo]) -> Self {
        if displays.is_empty() {
            return Self::default();
        }
        let mut items = Vec::with_capacity(displays.len());
        for d in displays {
            let label = if d.label.is_empty() {
                ZakoStr::default()
            } else {
                let boxed: Box<[u8]> = d.label.as_bytes().to_vec().into_boxed_slice();
                let len = boxed.len();
                let ptr = Box::into_raw(boxed) as *const u8;
                ZakoStr { ptr, len }
            };
            items.push(ZakoDisplayInfo {
                id: d.id,
                scale_factor: d.scale_factor,
                refresh_hz: 0.0,
                label,
                bounds: d.bounds.into(),
                work_area: d.work_area.into(),
                rotation: d.rotation,
                internal: u8::from(d.internal),
                primary: u8::from(d.primary),
                _pad: [0; 2],
            });
        }
        let boxed_items: Box<[ZakoDisplayInfo]> = items.into_boxed_slice();
        let len = boxed_items.len();
        let ptr = Box::into_raw(boxed_items) as *mut ZakoDisplayInfo;
        Self {
            items: ptr,
            len,
            cap: len,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ZakoLayerConfig {
    pub struct_size: u32,
    pub layer: u32,
    pub namespace_name: ZakoStr,
    pub display_id: i64,
    pub anchors: u32,
    pub exclusive_zone: i32,
    pub margins: [i32; 4],
    pub keyboard: u32,
    pub has_display_id: u8,
    pub _pad: [u8; 3],
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ZakoFlyoutConfig {
    pub struct_size: u32,
    pub _pad0: u32,
    pub parent_window_id: u64,
    pub tray_id: u64,
    pub anchor: ZakoRect,
    pub gap: i32,
    pub side: u8,
    pub align: u8,
    pub focusable: u8,
    pub popover: u8,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ZakoWindowConfig {
    pub struct_size: u32,
    pub flags: u32,
    pub title: ZakoStr,
    pub app_id: ZakoStr,
    pub parent_window_id: u64,
    pub layer: *const ZakoLayerConfig,
    pub flyout: *const ZakoFlyoutConfig,
    pub opacity: f64,
    pub bounds: ZakoRect,
    pub min_size: ZakoSize,
    pub max_size: ZakoSize,
    pub background_color: ZakoColor,
    pub has_background_color: u8,
    pub _pad: [u8; 3],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ZakoSurfaceMetrics {
    pub logical_width: f64,
    pub logical_height: f64,
    pub scale: f64,
    pub refresh_hz: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ZakoNativeHandles {
    pub backend_kind: u32,
    pub _pad: u32,
    pub display: *mut c_void,
    pub surface: *mut c_void,
    pub reserved: *mut c_void,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ZakoTextInputConfig {
    pub struct_size: u32,
    pub flags: u32,
    pub caret: ZakoRectF,
    pub surrounding_text: ZakoStr,
    pub cursor_byte: i32,
    pub anchor_byte: i32,
    pub keyboard_kind: u8,
    pub return_key_kind: u8,
    pub capitalize_kind: u8,
    pub autocorrect_kind: u8,
    pub _pad: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ZakoTrayConfig {
    pub struct_size: u32,
    pub flags: u32,
    pub id: ZakoStr,
    pub tooltip: ZakoStr,
    pub title: ZakoStr,
    pub menu_json: ZakoStr,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ZakoAppEvent {
    pub kind: u32,
    pub flags: u32,
    pub text: ZakoStr,
    pub reserved: u64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ZakoWindowEvent {
    pub kind: u32,
    pub _pad: u32,
    pub bounds: ZakoRect,
    pub reserved: u64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ZakoSurfaceEvent {
    pub kind: u32,
    pub flags: u32,
    pub x: f64,
    pub y: f64,
    pub dx: f64,
    pub dy: f64,
    pub scale: f64,
    pub refresh_hz: f64,
    pub time_seconds: f64,
    pub text: ZakoStr,
    pub replace_start: i32,
    pub replace_end: i32,
    pub caret_begin_byte: i32,
    pub caret_end_byte: i32,
    pub clicks: u32,
    pub key: u16,
    pub physical_key: u16,
    pub key_code: u16,
    pub mods: u8,
    pub button: u8,
    pub pointer_kind: u8,
    pub scroll_phase: u8,
    pub _pad: [u8; 2],
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ZakoTrayEvent {
    pub kind: u32,
    pub menu_item_id: i32,
    pub activation_token: ZakoStr,
    pub reserved: u64,
}

pub type ZakoAppEventFn = Option<extern "C" fn(user_data: usize, ev: *const ZakoAppEvent) -> u8>;
pub type ZakoWindowEventFn =
    Option<extern "C" fn(user_data: usize, window_id: u64, ev: *const ZakoWindowEvent) -> u8>;
pub type ZakoSurfaceEventFn =
    Option<extern "C" fn(user_data: usize, window_id: u64, ev: *const ZakoSurfaceEvent) -> u8>;
pub type ZakoTrayEventFn =
    Option<extern "C" fn(user_data: usize, tray_id: u64, ev: *const ZakoTrayEvent) -> u8>;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ZakoAppCallbacks {
    pub struct_size: u32,
    pub _pad: u32,
    pub user_data: usize,
    pub on_app_event: ZakoAppEventFn,
    pub on_window_event: ZakoWindowEventFn,
    pub on_surface_event: ZakoSurfaceEventFn,
    pub on_tray_event: ZakoTrayEventFn,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ZakoAppConfig {
    pub struct_size: u32,
    pub flags: u32,
    pub name: ZakoStr,
    pub app_id: ZakoStr,
}
