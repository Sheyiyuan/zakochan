//! Wayland-native runtime for `zakochan` built on `smithay-client-toolkit`,
//! `calloop`, `ksni`, and `ashpd` (zero GTK/GLib dependencies).

mod clipboard;
mod clipboard_io;
mod cursor;
mod egl;
mod ime;
mod input;
mod keymap;
mod layer_geometry;
mod output;
mod popup;
mod portal;
mod runtime;
mod seat;
mod state;
mod state_dispatch;
mod surface;
mod theme;
mod tray;
mod window;
mod window_map;
mod window_ops;

pub use clipboard::{CLIPBOARD_FORMAT_PNG, CLIPBOARD_FORMAT_TEXT};
pub use portal::{ParsedOpenUri, PortalWorker, validate_and_parse_open_uri};
pub use runtime::{ControlHandle, WaylandRuntime};
pub use tray::TrayMenuNode;

use std::ffi::c_void;

use zako_core::{
    CursorShape, InputRegion, KeyboardInteractivity, Layer, Modifiers, Rect, Size,
    ime::CaretRect,
    input::{Key, MouseButton, PointerKind, ScrollPhase},
};

/// Result error codes produced by [`WaylandRuntime`], mapping cleanly onto
/// `ZakoStatus` in `zako-ffi`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaylandError {
    InvalidArg(String),
    NotFound,
    Unsupported(String),
    Backend(String),
    AlreadyRunning(String),
}

impl std::fmt::Display for WaylandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidArg(msg) => write!(f, "invalid argument: {msg}"),
            Self::NotFound => write!(f, "resource not found"),
            Self::Unsupported(msg) => write!(f, "unsupported: {msg}"),
            Self::Backend(msg) => write!(f, "backend error: {msg}"),
            Self::AlreadyRunning(msg) => write!(f, "already running: {msg}"),
        }
    }
}

impl std::error::Error for WaylandError {}

/// Pixel formats accepted by `present_damage` and tray icon setters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    PremulBgra8,
    PremulRgba8,
    StraightRgba8,
}

/// Interactive resize edge matching `xdg_toplevel_resize_edge` / `ZAKO_RESIZE_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ResizeEdge {
    None = 0,
    Top = 1,
    Bottom = 2,
    Left = 4,
    TopLeft = 5,
    BottomLeft = 6,
    Right = 8,
    TopRight = 9,
    BottomRight = 10,
}

impl ResizeEdge {
    pub fn from_raw(raw: u32) -> Option<Self> {
        match raw {
            0 => Some(Self::None),
            1 => Some(Self::Top),
            2 => Some(Self::Bottom),
            4 => Some(Self::Left),
            5 => Some(Self::TopLeft),
            6 => Some(Self::BottomLeft),
            8 => Some(Self::Right),
            9 => Some(Self::TopRight),
            10 => Some(Self::BottomRight),
            _ => None,
        }
    }
}

/// Configuration passed when creating a [`WaylandRuntime`].
#[derive(Debug, Clone)]
pub struct RuntimeConfig {
    pub name: String,
    pub app_id: String,
    pub flags: u32,
}

/// Layer-shell parameters for `create_window`.
#[derive(Debug, Clone)]
pub struct LayerCreateParams {
    pub layer: Layer,
    pub namespace: String,
    pub display_id: Option<i64>,
    pub anchors: u32,
    pub exclusive_zone: i32,
    pub margins: [i32; 4],
    pub keyboard: KeyboardInteractivity,
}

/// Flyout placement side matching `ZAKO_SIDE_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlyoutSide {
    Bottom,
    Top,
    Right,
    Left,
}

/// Flyout alignment along the anchor edge matching `ZAKO_ALIGN_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlyoutAlign {
    Start,
    Center,
    End,
}

/// Flyout (`xdg_popup`) creation parameters passed from FFI into [`WaylandRuntime`].
#[derive(Debug, Clone)]
pub struct FlyoutCreateParams {
    pub parent_window_id: Option<u64>,
    pub tray_id: Option<u64>,
    pub anchor: Rect,
    pub gap: i32,
    pub side: FlyoutSide,
    pub align: FlyoutAlign,
    pub focusable: bool,
    pub popover: bool,
}

/// Text input (`zwp_text_input_v3`) configuration passed from FFI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextInputParams {
    pub active: bool,
    pub no_input_method: bool,
    pub multiline: bool,
    pub secure: bool,
    pub caret: CaretRect,
    pub surrounding_text: String,
    pub cursor_byte: usize,
    pub anchor_byte: usize,
    pub keyboard_kind: u8,
    pub return_key_kind: u8,
    pub capitalize_kind: u8,
    pub autocorrect_kind: u8,
}

/// Portal file-chooser parameters passed from FFI.
#[derive(Debug, Clone, Default)]
pub struct FileDialogParams {
    pub title: String,
    pub accept_label: String,
    pub directory: String,
    pub default_name: String,
    pub filters_spec: String,
    pub multiple: bool,
    pub folders: bool,
    pub modal: bool,
}

/// Portal desktop notification parameters passed from FFI.
#[derive(Debug, Clone, Default)]
pub struct NotificationParams {
    pub id: String,
    pub title: String,
    pub body: String,
}

/// Window creation parameters passed from FFI into [`WaylandRuntime`].
#[derive(Debug, Clone)]
pub struct WindowCreateParams {
    pub flags: u32,
    pub title: String,
    pub app_id: String,
    pub parent_window_id: Option<u64>,
    pub layer: Option<LayerCreateParams>,
    pub flyout: Option<FlyoutCreateParams>,
    pub bounds: Rect,
    pub min_size: Size,
    pub max_size: Size,
}

/// Tray creation parameters passed from FFI into [`WaylandRuntime`].
#[derive(Debug, Clone)]
pub struct TrayCreateParams {
    pub id: String,
    pub tooltip: String,
    pub title: String,
    pub menu_json: Option<String>,
    pub visible: bool,
    pub activatable: bool,
}

/// Surface metrics returned by `surface_metrics`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SurfaceMetrics {
    pub logical_width: f64,
    pub logical_height: f64,
    pub scale: f64,
    pub refresh_hz: f64,
}

/// Raw Wayland C pointers returned by `surface_native_handles`.
#[derive(Debug, Clone, Copy)]
pub struct NativeHandles {
    pub display: *mut c_void,
    pub surface: *mut c_void,
}

/// Application-level events queued for main-thread callback delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppEvent {
    Ready,
    Dispatch,
    QuitRequested,
    Terminating,
    ThemeChanged { is_dark: bool },
    DisplaysChanged,
    OpenFiles { paths_utf8: String },
}

/// Window-level events queued for main-thread callback delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowEvent {
    ShouldClose,
    Closed,
    Focused,
    Blurred,
    Resized(Rect),
    Moved(Rect),
    Maximized,
    Unmaximized,
    EnteredFullscreen,
    LeftFullscreen,
}

/// Surface-level events queued for main-thread callback delivery.
#[derive(Debug, Clone, PartialEq)]
pub enum SurfaceEventData {
    Frame {
        time_seconds: f64,
    },
    Resize {
        width: f64,
        height: f64,
        scale: f64,
        refresh_hz: f64,
    },
    PointerMove {
        x: f64,
        y: f64,
        mods: Modifiers,
        pointer_kind: PointerKind,
        time_seconds: f64,
    },
    PointerDown {
        x: f64,
        y: f64,
        button: MouseButton,
        clicks: u32,
        mods: Modifiers,
        pointer_kind: PointerKind,
        time_seconds: f64,
    },
    PointerUp {
        x: f64,
        y: f64,
        button: MouseButton,
        mods: Modifiers,
        pointer_kind: PointerKind,
        time_seconds: f64,
    },
    PointerLeave {
        x: f64,
        y: f64,
        mods: Modifiers,
        pointer_kind: PointerKind,
        time_seconds: f64,
    },
    PointerCancel {
        x: f64,
        y: f64,
        mods: Modifiers,
        pointer_kind: PointerKind,
        time_seconds: f64,
    },
    PointerScroll {
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
        precise: bool,
        phase: ScrollPhase,
        mods: Modifiers,
        pointer_kind: PointerKind,
        time_seconds: f64,
    },
    KeyPressed {
        key: Key,
        physical_key: Key,
        key_code: u16,
        mods: Modifiers,
        repeat: bool,
        text: Option<String>,
        time_seconds: f64,
    },
    KeyReleased {
        key: Key,
        physical_key: Key,
        key_code: u16,
        mods: Modifiers,
        time_seconds: f64,
    },
    ModifiersChanged {
        mods: Modifiers,
    },
    TextInput {
        text: String,
        replace: Option<(i32, i32)>,
    },
    TextComposition {
        text: String,
        caret_begin_byte: i32,
        caret_end_byte: i32,
        has_caret: bool,
        canceled: bool,
    },
    Focus,
    Blur,
    Shown,
    Hidden,
    Renew,
}

/// Tray events queued for main-thread callback delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayEvent {
    Clicked {
        activation_token: Option<String>,
    },
    RightClicked {
        activation_token: Option<String>,
    },
    MenuWillOpen,
    MenuItemClicked {
        menu_item_id: i32,
        activation_token: Option<String>,
    },
}

/// Unified event envelope collected during `calloop::EventLoop::dispatch`
/// and drained outside any `RefCell` borrow.
#[derive(Debug, Clone, PartialEq)]
pub enum PendingEvent {
    App(AppEvent),
    Window {
        window_id: u64,
        event: WindowEvent,
    },
    Surface {
        window_id: u64,
        event: SurfaceEventData,
    },
    Tray {
        tray_id: u64,
        event: TrayEvent,
    },
}

/// Window flags constants matching `ZAKO_WIN_*` in `zakochan.h`.
pub mod win_flags {
    pub const RESIZABLE: u32 = 1 << 0;
    pub const FOCUSABLE: u32 = 1 << 1;
    pub const FRAMELESS: u32 = 1 << 2;
    pub const TRANSPARENT: u32 = 1 << 3;
    pub const ALWAYS_ON_TOP: u32 = 1 << 4;
    pub const FULLSCREEN: u32 = 1 << 7;
    pub const MAXIMIZED: u32 = 1 << 8;
}

/// Layer anchor constants matching `ZAKO_ANCHOR_*` in `zakochan.h`.
pub mod anchor_flags {
    pub const TOP: u32 = 1 << 0;
    pub const BOTTOM: u32 = 1 << 1;
    pub const LEFT: u32 = 1 << 2;
    pub const RIGHT: u32 = 1 << 3;
}

pub use zako_core::DisplayInfo;
pub use zako_core::{CursorShape as CoreCursorShape, InputRegion as CoreInputRegion};

#[allow(dead_code)]
fn _assert_types(_: CursorShape, _: InputRegion) {}
