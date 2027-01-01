//! Pure-Rust X11 runtime for `zakochan` built on `x11rb::rust_connection::RustConnection`,
//! `calloop`, `zbus` (direct Fcitx5 D-Bus IME), and shared `zako-desktop` services.
//!
//! Links zero `libX11`, zero `libxcb`, zero GTK, and zero GLib.

mod atoms;
mod clipboard;
mod cursor;
mod display;
mod dnd;
mod event_loop;
#[cfg(feature = "ime-dbus")]
mod ime;
mod input;
mod runtime;
mod surface;
mod tray_ops;
mod window;
mod window_ops;
mod window_state;

pub use runtime::X11Runtime;
pub use zako_desktop::*;

#[cfg(test)]
mod tests_cr;
