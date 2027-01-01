//! Protocol-independent types for native Linux surfaces. Geometry is in logical
//! device-independent pixels (DIPs) unless explicitly marked physical.
#![forbid(unsafe_code)]

pub mod clipboard;
pub mod geometry;
pub mod ime;
pub mod input;

pub use ime::CaretRect;
pub use input::{Key, KeyEvent, Modifiers, MouseButton, PointerEvent, PointerKind, ScrollPhase};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WindowId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SurfaceId(pub u64);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PhysicalSize {
    pub width: u32,
    pub height: u32,
}

impl Size {
    pub fn to_physical(self, scale: f64) -> PhysicalSize {
        let (width, height) = geometry::physical_size(self.width, self.height, scale);
        PhysicalSize { width, height }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self { x, y, width, height }
    }

    pub const fn right(self) -> i32 {
        self.x.saturating_add(self.width)
    }

    pub const fn bottom(self) -> i32 {
        self.y.saturating_add(self.height)
    }

    pub const fn contains(self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }

    pub const fn is_empty(self) -> bool {
        self.width <= 0 || self.height <= 0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DisplayInfo {
    pub id: i64,
    pub label: String,
    pub bounds: Rect,
    pub work_area: Rect,
    pub scale_factor: f64,
    pub refresh_hz: f64,
    pub rotation: i32,
    pub internal: bool,
    pub primary: bool,
}

/// A missing region accepts all input. An explicit empty list accepts none.
/// Ignoring mouse events overrides this setting without discarding it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum InputRegion {
    #[default]
    Full,
    Rects(Vec<Rect>),
}

/// Values follow mygo's platform.Cursor.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum CursorShape {
    #[default]
    Default,
    Pointer,
    Text,
    Move,
    ResizeEW,
    ResizeNS,
    ResizeNWSE,
    ResizeNESW,
    NotAllowed,
    Crosshair,
    Grab,
    Grabbing,
    ResizeN,
    ResizeE,
    ResizeS,
    ResizeW,
    ResizeColumn,
    ResizeRow,
    VerticalText,
    Copy,
    Alias,
    ContextMenu,
    None,
    Progress,
    Wait,
    Help,
    Cell,
    ZoomIn,
    ZoomOut,
    AllScroll,
    NoDrop,
}

/// Events for a single surface. Text offsets are UTF-8 byte offsets, matching
/// [`ime`] and the C ABI v0 contract (`docs/abi-v0.md`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum SurfaceEvent {
    Frame { time_seconds: f64 },
    Resize { size: Size, scale: f64, refresh_hz: f64 },
    Pointer(PointerEvent),
    Key(KeyEvent),
    TextInput { text: String, replace: Option<std::ops::Range<usize>> },
    TextComposition { text: String, cursor: Option<(usize, usize)> },
    Focus,
    Blur,
    Renew,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Layer {
    Background,
    Bottom,
    Top,
    Overlay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum KeyboardInteractivity {
    None,
    Exclusive,
    OnDemand,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerConfig {
    pub namespace: String,
    pub display_id: Option<i64>,
    pub layer: Layer,
    /// Top, bottom, left, right use bits 0 through 3 respectively.
    pub anchors: u32,
    /// Clockwise from the top edge.
    pub margins: [i32; 4],
    pub exclusive_zone: i32,
    pub keyboard: KeyboardInteractivity,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowConfig {
    pub title: String,
    pub bounds: Rect,
    pub min_size: Size,
    pub max_size: Size,
    pub resizable: bool,
    pub focusable: bool,
    pub frameless: bool,
    pub transparent: bool,
    /// None selects an xdg toplevel.
    pub layer: Option<LayerConfig>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TraySpec {
    pub id: String,
    pub tooltip: String,
    pub menu_json: Option<String>,
}
