//! Shared display-protocol-independent desktop services, event contracts,
//! and runtime parameter types reused by `zako-wayland`, `zako-x11`, and `zako-ffi`.

pub mod clipboard_util;
pub mod cursor_util;
pub mod keymap_util;
#[cfg(feature = "portal")]
pub mod portal;
#[cfg(feature = "portal")]
pub mod theme;
#[cfg(feature = "tray")]
pub mod tray;

pub use clipboard_util::{
    CLIPBOARD_FORMAT_PNG, CLIPBOARD_FORMAT_TEXT, formats_mask_for_local_content,
    formats_mask_for_mimes, parse_uri_list_paths, select_offer_mime_for_kind,
};
pub use cursor_util::{cursor_shape_to_xcursor_names, resolve_cursor_pixel_size};
pub use keymap_util::evdev_keycode_to_physical_and_hid;
#[cfg(feature = "portal")]
pub use portal::{ParsedOpenUri, PortalWorker, validate_and_parse_open_uri};
#[cfg(feature = "portal")]
pub use theme::{
    PORTAL_PROBE_TIMEOUT, ThemeWatcherHandle, map_color_scheme_is_dark, spawn_theme_watcher,
};
#[cfg(feature = "tray")]
pub use tray::{TrayChannelMsg, TrayHandle, parse_menu_json};

/// One node in a system tray menu tree accepted by `create_tray`,
/// `set_tray_menu`, and `set_tray_menu_json`.
///
/// Accepts both `"type"`/`"children"` and Go-binding aliases `"kind"`/`"submenu"`,
/// as well as optional `"visible"` (defaults to `true`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "tray", derive(serde::Serialize, serde::Deserialize))]
pub struct TrayMenuNode {
    #[cfg_attr(feature = "tray", serde(default))]
    pub id: i32,
    #[cfg_attr(
        feature = "tray",
        serde(rename = "type", alias = "kind", default = "default_tray_item_type")
    )]
    pub item_type: String,
    #[cfg_attr(feature = "tray", serde(default))]
    pub label: String,
    #[cfg_attr(feature = "tray", serde(default = "default_tray_true"))]
    pub enabled: bool,
    #[cfg_attr(feature = "tray", serde(default = "default_tray_true"))]
    pub visible: bool,
    #[cfg_attr(feature = "tray", serde(default))]
    pub checked: bool,
    #[cfg_attr(feature = "tray", serde(default, alias = "submenu"))]
    pub children: Vec<TrayMenuNode>,
}

impl Default for TrayMenuNode {
    /// Returns an enabled, visible `"normal"` menu item with `id = 0`.
    fn default() -> Self {
        Self {
            id: 0,
            item_type: "normal".to_owned(),
            label: String::new(),
            enabled: true,
            visible: true,
            checked: false,
            children: Vec::new(),
        }
    }
}

#[cfg(feature = "tray")]
fn default_tray_item_type() -> String {
    "normal".to_owned()
}

#[cfg(feature = "tray")]
const fn default_tray_true() -> bool {
    true
}

/// Backward-compatible alias for [`TrayMenuNode`].
pub type TrayMenuItem = TrayMenuNode;

use std::ffi::c_void;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use calloop::{LoopSignal, ping};
use zako_core::{
    CursorShape, InputRegion, KeyboardInteractivity, Layer, Modifiers, Rect, Size,
    ime::CaretRect,
    input::{Key, MouseButton, PointerKind, ScrollPhase},
};

pub use zako_core::{DisplayInfo, SurfaceEvent};
pub use zako_core::{CursorShape as CoreCursorShape, InputRegion as CoreInputRegion};

/// Thread-safe, lock-free handle for signaling, waking, and quitting a
/// backend `calloop` runtime from any thread without touching `RefCell`.
#[derive(Clone)]
pub struct ControlHandle {
    dispatch_ping: ping::Ping,
    loop_signal: LoopSignal,
    quit_requested: Arc<AtomicBool>,
}

impl ControlHandle {
    /// Construct a new control handle bound to a `calloop` event loop.
    pub fn new(
        dispatch_ping: ping::Ping,
        loop_signal: LoopSignal,
        quit_requested: Arc<AtomicBool>,
    ) -> Self {
        Self {
            dispatch_ping,
            loop_signal,
            quit_requested,
        }
    }

    /// Schedule a coalesced `AppEvent::Dispatch` on the main thread.
    pub fn signal(&self) {
        self.dispatch_ping.ping();
    }

    /// Wake a blocking `step()` call immediately.
    pub fn wake(&self) {
        self.loop_signal.wakeup();
    }

    /// Request the event loop to quit (`QuitRequested` will be evaluated on the main thread).
    pub fn request_quit(&self) {
        self.quit_requested.store(true, Ordering::Release);
        self.loop_signal.wakeup();
    }
}

/// Result error codes produced by display runtimes, mapping cleanly onto
/// `ZakoStatus` in `zako-ffi`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeError {
    InvalidArg(String),
    NotFound,
    Unsupported(String),
    Backend(String),
    AlreadyRunning(String),
}

impl std::fmt::Display for RuntimeError {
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

impl std::error::Error for RuntimeError {}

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

/// Configuration passed when creating a backend runtime.
///
/// [`Default`] yields empty `name`/`app_id` and `flags = 0` so callers can use
/// struct update syntax (`RuntimeConfig { name: "my-app".into(), ..Default::default() }`).
#[derive(Debug, Clone, Default)]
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
    /// When `true` and the Wayland compositor lacks `zwlr_layer_shell_v1`
    /// (e.g., GNOME Mutter), degrade gracefully to a frameless `xdg_toplevel`
    /// (`WindowDecorations::RequestClient`) instead of returning `Unsupported`.
    pub fallback_toplevel: bool,
}

impl Default for LayerCreateParams {
    fn default() -> Self {
        Self {
            layer: Layer::Top,
            namespace: String::new(),
            display_id: None,
            anchors: 0,
            exclusive_zone: 0,
            margins: [0; 4],
            keyboard: KeyboardInteractivity::OnDemand,
            fallback_toplevel: false,
        }
    }
}

/// Flyout placement side matching `ZAKO_SIDE_*` (defaults to [`FlyoutSide::Bottom`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FlyoutSide {
    #[default]
    Bottom,
    Top,
    Right,
    Left,
}

/// Flyout alignment along the anchor edge matching `ZAKO_ALIGN_*` (defaults to [`FlyoutAlign::Start`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FlyoutAlign {
    #[default]
    Start,
    Center,
    End,
}

/// Flyout creation parameters passed into the active backend runtime.
///
/// [`Default`] places the flyout below the anchor (`FlyoutSide::Bottom`,
/// `FlyoutAlign::Start`) with zero gap, `focusable = false`, and `popover = false`.
#[derive(Debug, Clone, Default)]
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

/// Text input configuration passed to `surface_set_text_input`.
///
/// [`Default`] represents an inactive text field with empty surrounding text and
/// default [`text_traits`] hints.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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

/// Window creation parameters passed into the active backend runtime.
///
/// [`Default`] constructs an empty toplevel configuration so callers can specify
/// only the fields they need with `..Default::default()`.
#[derive(Debug, Clone, Default)]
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

/// Tray creation parameters passed into the active backend runtime.
///
/// [`Default`] creates a `visible: true`, `activatable: true` tray entry with
/// empty metadata and no initial JSON menu.
#[derive(Debug, Clone)]
pub struct TrayCreateParams {
    pub id: String,
    pub tooltip: String,
    pub title: String,
    pub menu_json: Option<String>,
    pub visible: bool,
    pub activatable: bool,
}

impl Default for TrayCreateParams {
    /// Returns a visible, activatable tray configuration with empty metadata.
    fn default() -> Self {
        Self {
            id: String::new(),
            tooltip: String::new(),
            title: String::new(),
            menu_json: None,
            visible: true,
            activatable: true,
        }
    }
}

/// Surface metrics returned by `surface_metrics`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SurfaceMetrics {
    pub logical_width: f64,
    pub logical_height: f64,
    pub scale: f64,
    pub refresh_hz: f64,
}

/// Raw native C pointers returned by `surface_native_handles`.
#[derive(Debug, Clone, Copy)]
pub struct NativeHandles {
    pub display: *mut c_void,
    pub surface: *mut c_void,
}

/// Application-level events queued for main-thread callback delivery.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppEvent {
    Ready,
    Dispatch,
    QuitRequested,
    Terminating,
    ThemeChanged { is_dark: bool },
    DisplaysChanged,
    OpenFiles { paths_utf8: String },
    /// Result of an asynchronous `request_activation_token` call.
    /// `token` is `None` if unsupported, timed out (120ms), or no active surface was available.
    ActivationToken {
        request_id: u64,
        token: Option<String>,
    },
}

/// Window-level events queued for main-thread callback delivery.
#[non_exhaustive]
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
#[non_exhaustive]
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
#[non_exhaustive]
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
#[non_exhaustive]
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
    pub const SKIP_TASKBAR: u32 = 1 << 5;
    pub const CENTER: u32 = 1 << 6;
    pub const FULLSCREEN: u32 = 1 << 7;
    pub const MAXIMIZED: u32 = 1 << 8;
    pub const MOVABLE: u32 = 1 << 9;
    pub const MINIMIZABLE: u32 = 1 << 10;
    pub const MAXIMIZABLE: u32 = 1 << 11;
    pub const CLOSABLE: u32 = 1 << 12;
    pub const HAS_SHADOW: u32 = 1 << 13;
    pub const MODAL: u32 = 1 << 14;
    pub const VISIBLE_ON_ALL_WORKSPACES: u32 = 1 << 15;
    pub const HAS_OPACITY: u32 = 1 << 16;
}

/// Layer anchor constants matching `ZAKO_ANCHOR_*` in `zakochan.h`.
pub mod anchor_flags {
    pub const TOP: u32 = 1 << 0;
    pub const BOTTOM: u32 = 1 << 1;
    pub const LEFT: u32 = 1 << 2;
    pub const RIGHT: u32 = 1 << 3;
}

/// Frozen `TextInputParams` trait constants aligned 1:1 with `zakochan.h` and
/// `mygo/internal/platform/surface.go`.
pub mod text_traits {
    pub const KEYBOARD_DEFAULT: u8 = 0;
    pub const KEYBOARD_EMAIL: u8 = 1;
    pub const KEYBOARD_NUMBER: u8 = 2;
    pub const KEYBOARD_DECIMAL: u8 = 3;
    pub const KEYBOARD_PHONE: u8 = 4;
    pub const KEYBOARD_URL: u8 = 5;
    pub const KEYBOARD_SEARCH: u8 = 6;
    pub const KEYBOARD_ASCII: u8 = 7;

    pub const CAPITALIZE_DEFAULT: u8 = 0;
    pub const CAPITALIZE_NONE: u8 = 1;
    pub const CAPITALIZE_WORDS: u8 = 2;
    pub const CAPITALIZE_SENTENCES: u8 = 3;
    pub const CAPITALIZE_CHARACTERS: u8 = 4;

    pub const AUTOCORRECT_DEFAULT: u8 = 0;
    pub const AUTOCORRECT_ON: u8 = 1;
    pub const AUTOCORRECT_OFF: u8 = 2;
}

#[allow(dead_code)]
fn _assert_types(_: CursorShape, _: InputRegion) {}
