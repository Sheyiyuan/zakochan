//! Wayland-native runtime for `zakochan` built on `smithay-client-toolkit`,
//! `calloop`, and shared `zako-desktop` (`ksni`, `ashpd`) services (zero GTK/GLib).

mod activation;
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
mod runtime;
mod seat;
mod state;
mod state_dispatch;
mod surface;
mod tray_ops;
mod window;
mod window_map;
mod window_ops;

pub use runtime::WaylandRuntime;
pub use zako_desktop::*;

/// Backward-compatible error alias for [`zako_desktop::RuntimeError`].
pub type WaylandError = RuntimeError;
