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

/* ZakoPixelFormat */
pub const ZAKO_PIXEL_PREMUL_BGRA8: u32 = 0;
pub const ZAKO_PIXEL_PREMUL_RGBA8: u32 = 1;
pub const ZAKO_PIXEL_STRAIGHT_RGBA8: u32 = 2;

/* ZakoLayer */
pub const ZAKO_LAYER_BACKGROUND: u32 = 0;
pub const ZAKO_LAYER_BOTTOM: u32 = 1;
pub const ZAKO_LAYER_TOP: u32 = 2;
pub const ZAKO_LAYER_OVERLAY: u32 = 3;

/* ZakoLayerAnchor */
pub const ZAKO_ANCHOR_TOP: u32 = 1 << 0;
pub const ZAKO_ANCHOR_BOTTOM: u32 = 1 << 1;
pub const ZAKO_ANCHOR_LEFT: u32 = 1 << 2;
pub const ZAKO_ANCHOR_RIGHT: u32 = 1 << 3;

/* ZakoKeyboardInteractivity */
pub const ZAKO_KEYBOARD_NONE: u32 = 0;
pub const ZAKO_KEYBOARD_EXCLUSIVE: u32 = 1;
pub const ZAKO_KEYBOARD_ON_DEMAND: u32 = 2;

/* ZakoFlyoutSide */
pub const ZAKO_SIDE_BOTTOM: u32 = 0;
pub const ZAKO_SIDE_TOP: u32 = 1;
pub const ZAKO_SIDE_RIGHT: u32 = 2;
pub const ZAKO_SIDE_LEFT: u32 = 3;

/* ZakoFlyoutAlign */
pub const ZAKO_ALIGN_START: u32 = 0;
pub const ZAKO_ALIGN_CENTER: u32 = 1;
pub const ZAKO_ALIGN_END: u32 = 2;

/* ZakoResizeEdge */
pub const ZAKO_RESIZE_NONE: u32 = 0;
pub const ZAKO_RESIZE_TOP: u32 = 1;
pub const ZAKO_RESIZE_BOTTOM: u32 = 2;
pub const ZAKO_RESIZE_LEFT: u32 = 4;
pub const ZAKO_RESIZE_TOP_LEFT: u32 = 5;
pub const ZAKO_RESIZE_BOTTOM_LEFT: u32 = 6;
pub const ZAKO_RESIZE_RIGHT: u32 = 8;
pub const ZAKO_RESIZE_TOP_RIGHT: u32 = 9;
pub const ZAKO_RESIZE_BOTTOM_RIGHT: u32 = 10;

/* ZakoAppFlags */
pub const ZAKO_APP_BACKGROUND: u32 = 1 << 0;

/* ZakoWindowFlags */
pub const ZAKO_WIN_RESIZABLE: u32 = 1 << 0;
pub const ZAKO_WIN_FOCUSABLE: u32 = 1 << 1;
pub const ZAKO_WIN_FRAMELESS: u32 = 1 << 2;
pub const ZAKO_WIN_TRANSPARENT: u32 = 1 << 3;
pub const ZAKO_WIN_ALWAYS_ON_TOP: u32 = 1 << 4;
pub const ZAKO_WIN_SKIP_TASKBAR: u32 = 1 << 5;
pub const ZAKO_WIN_CENTER: u32 = 1 << 6;
pub const ZAKO_WIN_FULLSCREEN: u32 = 1 << 7;
pub const ZAKO_WIN_MAXIMIZED: u32 = 1 << 8;
pub const ZAKO_WIN_MOVABLE: u32 = 1 << 9;
pub const ZAKO_WIN_MINIMIZABLE: u32 = 1 << 10;
pub const ZAKO_WIN_MAXIMIZABLE: u32 = 1 << 11;
pub const ZAKO_WIN_CLOSABLE: u32 = 1 << 12;
pub const ZAKO_WIN_HAS_SHADOW: u32 = 1 << 13;
pub const ZAKO_WIN_MODAL: u32 = 1 << 14;
pub const ZAKO_WIN_VISIBLE_ON_ALL_WORKSPACES: u32 = 1 << 15;
pub const ZAKO_WIN_HAS_OPACITY: u32 = 1 << 16;

/* ZakoTrayFlags */
pub const ZAKO_TRAY_VISIBLE: u32 = 1 << 0;
pub const ZAKO_TRAY_ACTIVATABLE: u32 = 1 << 1;

/* ZakoTextInputFlags */
pub const ZAKO_TEXT_INPUT_ACTIVE: u32 = 1 << 0;
pub const ZAKO_TEXT_INPUT_NO_INPUT_METHOD: u32 = 1 << 1;
pub const ZAKO_TEXT_INPUT_MULTILINE: u32 = 1 << 2;
pub const ZAKO_TEXT_INPUT_SECURE: u32 = 1 << 3;

/* ZakoTextKeyboardKind (aligned with mygo/internal/platform.KeyboardKind) */
pub const ZAKO_TEXT_KEYBOARD_DEFAULT: u8 = 0;
pub const ZAKO_TEXT_KEYBOARD_EMAIL: u8 = 1;
pub const ZAKO_TEXT_KEYBOARD_NUMBER: u8 = 2;
pub const ZAKO_TEXT_KEYBOARD_DECIMAL: u8 = 3;
pub const ZAKO_TEXT_KEYBOARD_PHONE: u8 = 4;
pub const ZAKO_TEXT_KEYBOARD_URL: u8 = 5;
pub const ZAKO_TEXT_KEYBOARD_SEARCH: u8 = 6;
pub const ZAKO_TEXT_KEYBOARD_ASCII: u8 = 7;

/* ZakoReturnKeyKind (aligned with mygo/internal/platform.ReturnKeyKind) */
pub const ZAKO_RETURN_KEY_DEFAULT: u8 = 0;
pub const ZAKO_RETURN_KEY_DONE: u8 = 1;
pub const ZAKO_RETURN_KEY_GO: u8 = 2;
pub const ZAKO_RETURN_KEY_NEXT: u8 = 3;
pub const ZAKO_RETURN_KEY_SEARCH: u8 = 4;
pub const ZAKO_RETURN_KEY_SEND: u8 = 5;

/* ZakoCapitalizeKind (aligned with mygo/internal/platform.CapitalizeKind) */
pub const ZAKO_CAPITALIZE_DEFAULT: u8 = 0;
pub const ZAKO_CAPITALIZE_NONE: u8 = 1;
pub const ZAKO_CAPITALIZE_WORDS: u8 = 2;
pub const ZAKO_CAPITALIZE_SENTENCES: u8 = 3;
pub const ZAKO_CAPITALIZE_CHARACTERS: u8 = 4;

/* ZakoAutocorrectKind (aligned with mygo/internal/platform.AutocorrectKind) */
pub const ZAKO_AUTOCORRECT_DEFAULT: u8 = 0;
pub const ZAKO_AUTOCORRECT_ON: u8 = 1;
pub const ZAKO_AUTOCORRECT_OFF: u8 = 2;

/* ZakoClipboardFormatMask */
pub const ZAKO_CLIPBOARD_FORMAT_TEXT: u32 = zako_desktop::CLIPBOARD_FORMAT_TEXT;
pub const ZAKO_CLIPBOARD_FORMAT_PNG: u32 = zako_desktop::CLIPBOARD_FORMAT_PNG;

/* ZakoFileDialogFlags */
pub const ZAKO_FILE_DIALOG_MULTIPLE: u32 = 1 << 0;
pub const ZAKO_FILE_DIALOG_FOLDERS: u32 = 1 << 1;
pub const ZAKO_FILE_DIALOG_MODAL: u32 = 1 << 2;

/* ZakoModifiers */
pub const ZAKO_MOD_SHIFT: u8 = 1 << 0;
pub const ZAKO_MOD_CTRL: u8 = 1 << 1;
pub const ZAKO_MOD_ALT: u8 = 1 << 2;
pub const ZAKO_MOD_SUPER: u8 = 1 << 3;

/* ZakoMouseButton */
pub const ZAKO_BUTTON_PRIMARY: u8 = 0;
pub const ZAKO_BUTTON_SECONDARY: u8 = 1;
pub const ZAKO_BUTTON_MIDDLE: u8 = 2;

/* ZakoPointerKind */
pub const ZAKO_POINTER_MOUSE: u8 = 0;
pub const ZAKO_POINTER_PEN: u8 = 1;
pub const ZAKO_POINTER_TOUCH: u8 = 2;

/* ZakoScrollPhase */
pub const ZAKO_SCROLL_PHASE_NONE: u8 = 0;
pub const ZAKO_SCROLL_PHASE_BEGAN: u8 = 1;
pub const ZAKO_SCROLL_PHASE_MOVED: u8 = 2;
pub const ZAKO_SCROLL_PHASE_ENDED: u8 = 3;
pub const ZAKO_SCROLL_PHASE_CANCELED: u8 = 4;

/* ZakoCursorShape */
pub const ZAKO_CURSOR_DEFAULT: u8 = 0;
pub const ZAKO_CURSOR_POINTER: u8 = 1;
pub const ZAKO_CURSOR_TEXT: u8 = 2;
pub const ZAKO_CURSOR_MOVE: u8 = 3;
pub const ZAKO_CURSOR_RESIZE_EW: u8 = 4;
pub const ZAKO_CURSOR_RESIZE_NS: u8 = 5;
pub const ZAKO_CURSOR_RESIZE_NWSE: u8 = 6;
pub const ZAKO_CURSOR_RESIZE_NESW: u8 = 7;
pub const ZAKO_CURSOR_NOT_ALLOWED: u8 = 8;
pub const ZAKO_CURSOR_CROSSHAIR: u8 = 9;
pub const ZAKO_CURSOR_GRAB: u8 = 10;
pub const ZAKO_CURSOR_GRABBING: u8 = 11;
pub const ZAKO_CURSOR_RESIZE_N: u8 = 12;
pub const ZAKO_CURSOR_RESIZE_E: u8 = 13;
pub const ZAKO_CURSOR_RESIZE_S: u8 = 14;
pub const ZAKO_CURSOR_RESIZE_W: u8 = 15;
pub const ZAKO_CURSOR_RESIZE_COLUMN: u8 = 16;
pub const ZAKO_CURSOR_RESIZE_ROW: u8 = 17;
pub const ZAKO_CURSOR_VERTICAL_TEXT: u8 = 18;
pub const ZAKO_CURSOR_COPY: u8 = 19;
pub const ZAKO_CURSOR_ALIAS: u8 = 20;
pub const ZAKO_CURSOR_CONTEXT_MENU: u8 = 21;
pub const ZAKO_CURSOR_NONE: u8 = 22;
pub const ZAKO_CURSOR_PROGRESS: u8 = 23;
pub const ZAKO_CURSOR_WAIT: u8 = 24;
pub const ZAKO_CURSOR_HELP: u8 = 25;
pub const ZAKO_CURSOR_CELL: u8 = 26;
pub const ZAKO_CURSOR_ZOOM_IN: u8 = 27;
pub const ZAKO_CURSOR_ZOOM_OUT: u8 = 28;
pub const ZAKO_CURSOR_ALL_SCROLL: u8 = 29;
pub const ZAKO_CURSOR_NO_DROP: u8 = 30;

/* ZakoKey (matches zakochan.h and mygo/internal/platform.Key, 0..77) */
pub const ZAKO_KEY_UNKNOWN: u16 = 0;
pub const ZAKO_KEY_ENTER: u16 = 1;
pub const ZAKO_KEY_ESCAPE: u16 = 2;
pub const ZAKO_KEY_BACKSPACE: u16 = 3;
pub const ZAKO_KEY_TAB: u16 = 4;
pub const ZAKO_KEY_SPACE: u16 = 5;
pub const ZAKO_KEY_DELETE: u16 = 6;
pub const ZAKO_KEY_INSERT: u16 = 7;
pub const ZAKO_KEY_HOME: u16 = 8;
pub const ZAKO_KEY_END: u16 = 9;
pub const ZAKO_KEY_PAGE_UP: u16 = 10;
pub const ZAKO_KEY_PAGE_DOWN: u16 = 11;
pub const ZAKO_KEY_LEFT: u16 = 12;
pub const ZAKO_KEY_RIGHT: u16 = 13;
pub const ZAKO_KEY_UP: u16 = 14;
pub const ZAKO_KEY_DOWN: u16 = 15;
pub const ZAKO_KEY_F1: u16 = 16;
pub const ZAKO_KEY_F12: u16 = 27;
pub const ZAKO_KEY_MINUS: u16 = 28;
pub const ZAKO_KEY_EQUAL: u16 = 29;
pub const ZAKO_KEY_COMMA: u16 = 30;
pub const ZAKO_KEY_PERIOD: u16 = 31;
pub const ZAKO_KEY_SLASH: u16 = 32;
pub const ZAKO_KEY_SEMICOLON: u16 = 33;
pub const ZAKO_KEY_QUOTE: u16 = 34;
pub const ZAKO_KEY_BRACKET_LEFT: u16 = 35;
pub const ZAKO_KEY_BRACKET_RIGHT: u16 = 36;
pub const ZAKO_KEY_BACKSLASH: u16 = 37;
pub const ZAKO_KEY_BACKQUOTE: u16 = 38;
pub const ZAKO_KEY_CONTEXT_MENU: u16 = 39;
pub const ZAKO_KEY_0: u16 = 40;
pub const ZAKO_KEY_9: u16 = 49;
pub const ZAKO_KEY_A: u16 = 50;
pub const ZAKO_KEY_Z: u16 = 75;
pub const ZAKO_KEY_BACK: u16 = 76;
pub const ZAKO_KEY_FORWARD: u16 = 77;

/* ZakoAppEventKind */
pub const ZAKO_APP_EVENT_READY: u32 = 1;
pub const ZAKO_APP_EVENT_DISPATCH: u32 = 2;
pub const ZAKO_APP_EVENT_QUIT_REQUESTED: u32 = 3;
pub const ZAKO_APP_EVENT_TERMINATING: u32 = 4;
pub const ZAKO_APP_EVENT_THEME_CHANGED: u32 = 5;
pub const ZAKO_APP_EVENT_DISPLAYS_CHANGED: u32 = 6;
pub const ZAKO_APP_EVENT_OPEN_FILES: u32 = 7;
pub const ZAKO_APP_EVENT_FLAG_DARK: u32 = 1 << 0;

/* ZakoWindowEventKind */
pub const ZAKO_WIN_EVENT_SHOULD_CLOSE: u32 = 1;
pub const ZAKO_WIN_EVENT_CLOSED: u32 = 2;
pub const ZAKO_WIN_EVENT_FOCUSED: u32 = 3;
pub const ZAKO_WIN_EVENT_BLURRED: u32 = 4;
pub const ZAKO_WIN_EVENT_RESIZED: u32 = 5;
pub const ZAKO_WIN_EVENT_MOVED: u32 = 6;
pub const ZAKO_WIN_EVENT_MINIMIZED: u32 = 7;
pub const ZAKO_WIN_EVENT_RESTORED: u32 = 8;
pub const ZAKO_WIN_EVENT_MAXIMIZED: u32 = 9;
pub const ZAKO_WIN_EVENT_UNMAXIMIZED: u32 = 10;
pub const ZAKO_WIN_EVENT_ENTERED_FULLSCREEN: u32 = 11;
pub const ZAKO_WIN_EVENT_LEFT_FULLSCREEN: u32 = 12;

/* ZakoSurfaceEventKind */
pub const ZAKO_SURF_EVENT_FRAME: u32 = 0;
pub const ZAKO_SURF_EVENT_RESIZE: u32 = 1;
pub const ZAKO_SURF_EVENT_POINTER_MOVE: u32 = 2;
pub const ZAKO_SURF_EVENT_POINTER_DOWN: u32 = 3;
pub const ZAKO_SURF_EVENT_POINTER_UP: u32 = 4;
pub const ZAKO_SURF_EVENT_POINTER_CANCEL: u32 = 5;
pub const ZAKO_SURF_EVENT_POINTER_LEAVE: u32 = 6;
pub const ZAKO_SURF_EVENT_POINTER_SCROLL: u32 = 7;
pub const ZAKO_SURF_EVENT_POINTER_ZOOM: u32 = 8;
pub const ZAKO_SURF_EVENT_KEY_PRESSED: u32 = 9;
pub const ZAKO_SURF_EVENT_KEY_RELEASED: u32 = 10;
pub const ZAKO_SURF_EVENT_MODIFIERS_CHANGED: u32 = 11;
pub const ZAKO_SURF_EVENT_RAW_KEY_PRESSED: u32 = 12;
pub const ZAKO_SURF_EVENT_RAW_KEY_RELEASED: u32 = 13;
pub const ZAKO_SURF_EVENT_TEXT_INPUT: u32 = 14;
pub const ZAKO_SURF_EVENT_TEXT_COMPOSITION: u32 = 15;
pub const ZAKO_SURF_EVENT_FOCUS: u32 = 16;
pub const ZAKO_SURF_EVENT_BLUR: u32 = 17;
pub const ZAKO_SURF_EVENT_SHOWN: u32 = 25;
pub const ZAKO_SURF_EVENT_HIDDEN: u32 = 26;
pub const ZAKO_SURF_EVENT_RENEW: u32 = 30;

/* ZakoSurfaceEventFlags */
pub const ZAKO_SURF_FLAG_REPEAT: u32 = 1 << 0;
pub const ZAKO_SURF_FLAG_PRECISE: u32 = 1 << 1;
pub const ZAKO_SURF_FLAG_MOMENTUM: u32 = 1 << 2;
pub const ZAKO_SURF_FLAG_HAS_REPLACE: u32 = 1 << 3;
pub const ZAKO_SURF_FLAG_HAS_CARET: u32 = 1 << 4;
pub const ZAKO_SURF_FLAG_CANCELED: u32 = 1 << 5;

/* ZakoTrayEventKind */
pub const ZAKO_TRAY_EVENT_CLICKED: u32 = 1;
pub const ZAKO_TRAY_EVENT_RIGHT_CLICKED: u32 = 2;
pub const ZAKO_TRAY_EVENT_MENU_WILL_OPEN: u32 = 3;
pub const ZAKO_TRAY_EVENT_MENU_ITEM_CLICKED: u32 = 4;
pub const ZAKO_TRAY_EVENT_APPEARANCE_CHANGED: u32 = 5;

/* Callback return bitmask */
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

impl ZakoStr {
    pub fn from_utf8_str(s: &str) -> Self {
        if s.is_empty() {
            Self::default()
        } else {
            Self {
                ptr: s.as_ptr(),
                len: s.len(),
            }
        }
    }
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
                refresh_hz: d.refresh_hz,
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

impl Default for ZakoSurfaceEvent {
    fn default() -> Self {
        Self {
            kind: 0,
            flags: 0,
            x: 0.0,
            y: 0.0,
            dx: 0.0,
            dy: 0.0,
            scale: 0.0,
            refresh_hz: 0.0,
            time_seconds: 0.0,
            text: ZakoStr::default(),
            replace_start: 0,
            replace_end: 0,
            caret_begin_byte: -1,
            caret_end_byte: -1,
            clicks: 0,
            key: 0,
            physical_key: 0,
            key_code: 0,
            mods: 0,
            button: 0,
            pointer_kind: 0,
            scroll_phase: 0,
            _pad: [0; 2],
        }
    }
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

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ZakoFileDialogConfig {
    pub struct_size: u32,
    pub flags: u32,
    pub title: ZakoStr,
    pub accept_label: ZakoStr,
    pub directory: ZakoStr,
    pub default_name: ZakoStr,
    pub filters_spec: ZakoStr,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ZakoNotificationConfig {
    pub struct_size: u32,
    pub flags: u32,
    pub id: ZakoStr,
    pub title: ZakoStr,
    pub body: ZakoStr,
}
