//! Zero-GTK, zero-`libX11` native Linux desktop shell runtime.
//!
//! `zakochan` provides a unified, main-thread [`Runtime`] that automatically
//! routes between native Wayland ([`wayland`] via `smithay-client-toolkit`) and
//! pure-Rust X11 ([`x11`] via `x11rb::rust_connection::RustConnection`) according
//! to `ZAKO_BACKEND` (`auto` | `wayland` | `x11`) and `WAYLAND_DISPLAY` /
//! `DISPLAY`.
//!
//! # Feature Flags
//!
//! - `default`: enables `shm`, `wayland`, `x11`, `tray`, `portal`, and `ime-dbus`.
//! - `shm`: software `wl_shm` / X11 `MIT-SHM` pixel presentation helpers.
//! - `wayland`: compiles the [`wayland`] (`zako-wayland`) backend.
//! - `x11`: compiles the [`x11`] (`zako-x11`) pure-Rust X11 backend.
//! - `tray`: enables StatusNotifierItem (`ksni`) system tray support.
//! - `portal`: enables XDG Desktop Portal (`ashpd`) file chooser, URI open,
//!   notifications, and dark-theme watcher support.
//! - `ime-dbus`: enables the X11 Fcitx5 D-Bus IME worker (`zbus`).
//! - `wgpu`: enables transparent Wayland `wgpu` presentation in [`present`].
//! - `egl`: enables dynamically loaded `wl_egl_window` + EGL helpers in
//!   [`present`] and [`wayland`] (when `wayland` is also enabled).
//!
//! Disabling `tray`, `portal`, and `ime-dbus` (for example
//! `--no-default-features --features "shm,wayland,x11"`) builds a lightweight
//! runtime with zero `tokio`, `ashpd`, `ksni`, or `zbus` dependencies.
//!
//! # Quick Start
//!
//! ```no_run
//! use std::time::Duration;
//! use zakochan::{
//!     AppEvent, PendingEvent, Rect, Runtime, RuntimeConfig, WindowCreateParams, win_flags,
//! };
//!
//! fn main() -> Result<(), zakochan::RuntimeError> {
//!     let (mut rt, control) = Runtime::new(RuntimeConfig {
//!         name: "hello-zakochan".into(),
//!         app_id: "org.example.hello".into(),
//!         ..Default::default()
//!     })?;
//!
//!     let _win = rt.create_window(WindowCreateParams {
//!         flags: win_flags::RESIZABLE | win_flags::FOCUSABLE | win_flags::CLOSABLE,
//!         title: "Hello zakochan".into(),
//!         app_id: "org.example.hello".into(),
//!         bounds: Rect::new(0, 0, 640, 480),
//!         ..Default::default()
//!     })?;
//!
//!     rt.ensure_ready_queued();
//!     while !rt.is_exited() {
//!         rt.dispatch_once(Some(Duration::from_millis(16)))?;
//!         while let Some(ev) = rt.pop_pending_event() {
//!             if matches!(ev, PendingEvent::App(AppEvent::QuitRequested)) {
//!                 rt.confirm_quit();
//!                 control.wake();
//!             }
//!         }
//!     }
//!     Ok(())
//! }
//! ```

pub mod runtime;

pub use zako_core as core;
pub use zako_desktop as desktop;
pub use zako_present as present;
#[cfg(feature = "wayland")]
pub use zako_wayland as wayland;
#[cfg(feature = "x11")]
pub use zako_x11 as x11;

pub use runtime::{BackendKind, BackendPreference, Runtime, parse_backend_preference};

pub use zako_core::{
    CaretRect, CursorShape, DisplayInfo, InputRegion, Key, KeyboardInteractivity, Layer, Modifiers,
    MouseButton, PhysicalSize, Point, PointerKind, Rect, ScrollPhase, Size,
};
#[cfg(feature = "portal")]
pub use zako_desktop::{ParsedOpenUri, PortalWorker, validate_and_parse_open_uri};
pub use zako_desktop::{
    AppEvent, CLIPBOARD_FORMAT_PNG, CLIPBOARD_FORMAT_TEXT, ControlHandle, FileDialogParams,
    FlyoutAlign, FlyoutCreateParams, FlyoutSide, LayerCreateParams, NativeHandles,
    NotificationParams, PendingEvent, PixelFormat, ResizeEdge, RuntimeConfig, RuntimeError,
    SurfaceEventData, SurfaceMetrics, TextInputParams, TrayCreateParams, TrayEvent, TrayMenuItem,
    TrayMenuNode, WindowCreateParams, WindowEvent, anchor_flags, text_traits, win_flags,
};
pub use zako_present::{FEATURE_EGL, FEATURE_SHM, FEATURE_WGPU, compiled_features_mask};
