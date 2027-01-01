# zakochan

[中文](README.md) | English

A native Linux desktop window shell runtime with zero GTK, GLib, AppIndicator, `libX11`, or `libxcb` dependencies, supporting both native Wayland and pure-Rust X11 backends.

`zakochan` provides a pure-Rust umbrella crate (`zakochan`), a frozen 73-symbol C ABI v0 shared library (`libzakochan.so`), and zero-CGO Go bindings (`purego`).

## Features

- **Minimal runtime dependencies**: Links no GTK, GLib, GObject, GIO, AppIndicator, `libX11`, or `libxcb`. Only 6 base Linux system libraries are dynamically linked: `libwayland-client`, `libxkbcommon`, `libffi`, `libm`, `libgcc_s`, and `libc`.
- **Native Wayland backend**: Built on `calloop` and `smithay-client-toolkit`, supporting `zwlr_layer_shell_v1`, `xdg_toplevel`, `xdg_decoration`, `xdg_popup`, `wp_viewporter`, fractional scaling, multi-buffer `wl_shm` incremental damage presentation, `zwp_text_input_v3` IME, native clipboard and file DnD, and optional managed `wl_egl_window` lifecycles.
- **Pure-Rust X11 backend**: Built on `x11rb::rust_connection::RustConnection`, `calloop`, and `zbus` without linking any X11 C libraries; supports 32-bit ARGB transparency, EWMH / ICCCM / Motif window management, overlay layers and popups, `SHAPE` click-through input regions, `MIT-SHM` incremental presentation with `PutImage` fallback, RandR multi-monitor and DPI scaling, `xcursor`, ICCCM clipboard, `Xdnd` v5 drag-and-drop, and Fcitx5 D-Bus IME.
- **Unified desktop services**: XDG Desktop Portal integration via `ashpd` (file dialogs, OpenURI, notifications, dark/light theme watching) and StatusNotifierItem system tray with DBusMenu via `ksni`.
- **Multi-language integration**: Consume directly from Rust, load `libzakochan.so` + [`zakochan.h`](crates/zako-ffi/include/zakochan.h) from C or any FFI host, or use the zero-CGO Go bindings in [`bindings/go`](bindings/go).

## Artifacts & Footprint

Linux `x86_64` release build reference:

| Variant | Build Command | Size | Archive | Notes |
| --- | --- | --- | --- | --- |
| `shm` (default) | `cargo build --locked --release -p zako-ffi` | ~6.3 MiB | ~2.6 MiB | Pure software `wl_shm` / `MIT-SHM` presentation; zero GPU / EGL / Mesa dynamic links |
| `egl` | `cargo build --locked --release -p zako-ffi --features egl` | ~6.3 MiB | ~2.6 MiB | Enables `zako_surface_egl_window_*` via runtime `dlopen` of `libwayland-egl.so.1` |

Both variants export the exact same 73 `zako_*` C ABI symbols; calling EGL window functions on the `shm` variant returns `ZAKO_ERR_UNSUPPORTED`.

## Workspace Layout

### Rust Crates

| Crate | Description |
| --- | --- |
| [`zakochan`](crates/zakochan) | Pure-Rust umbrella crate providing dual-backend [`Runtime`](crates/zakochan/src/runtime.rs), feature flags, and unified re-exports |
| [`zako-core`](crates/zako-core) | Protocol-independent core with zero third-party deps and `#![forbid(unsafe_code)]`: geometry/scaling, layer drag, IME state machine, clipboard MIME/URI, and input normalization |
| [`zako-present`](crates/zako-present) | Pixel format conversion and incremental damage blitting, plus optional `wgpu` and `egl` presentation helpers |
| [`zako-desktop`](crates/zako-desktop) | Shared runtime contracts and D-Bus desktop services (Portal, theme watcher, system tray) |
| [`zako-wayland`](crates/zako-wayland) | Native Wayland runtime implementation |
| [`zako-x11`](crates/zako-x11) | Pure-Rust X11 runtime implementation |

### C ABI & Bindings

| Path | Description |
| --- | --- |
| [`crates/zako-ffi`](crates/zako-ffi) | C ABI v0 shared library `libzakochan.so` and single header [`zakochan.h`](crates/zako-ffi/include/zakochan.h) |
| [`bindings/go`](bindings/go) | Zero-CGO Go bindings for Linux `amd64`, `arm64`, and `loong64` |
| [`docs/abi-v0.md`](docs/abi-v0.md) | C ABI v0 contract, threading model, and object lifecycle rules |

## Quick Start

### Rust

```toml
# Linux only; for cross-platform crates place under target-specific dependencies:
[target.'cfg(target_os = "linux")'.dependencies]
# Default: shm + wayland + x11 + tray + portal + ime-dbus
zakochan = "0.1"

# Lightweight zero-tokio launcher (Wayland + wl_shm only; zero tokio/ashpd/ksni/zbus)
# zakochan = { version = "0.1", default-features = false, features = ["shm", "wayland"] }

# Zero-tokio dual backend (Wayland + pure-Rust X11)
# zakochan = { version = "0.1", default-features = false, features = ["shm", "wayland", "x11"] }

# Pure-Rust X11 only
# zakochan = { version = "0.1", default-features = false, features = ["shm", "x11"] }
```

```rust
use std::time::Duration;
use zakochan::{
    AppEvent, PendingEvent, Rect, Runtime, RuntimeConfig, WindowCreateParams, win_flags,
};

fn main() -> Result<(), zakochan::RuntimeError> {
    let (mut rt, control) = Runtime::new(RuntimeConfig {
        name: "hello-zakochan".into(),
        app_id: "org.example.hello".into(),
        ..Default::default()
    })?;

    let win = rt.create_window(WindowCreateParams {
        flags: win_flags::RESIZABLE | win_flags::FOCUSABLE | win_flags::CLOSABLE,
        title: "Hello zakochan".into(),
        app_id: "org.example.hello".into(),
        bounds: Rect::new(0, 0, 640, 480),
        ..Default::default()
    })?;
    rt.show_window(win, false)?;

    rt.ensure_ready_queued();
    while !rt.is_exited() {
        rt.dispatch_once(Some(Duration::from_millis(16)))?;
        while let Some(ev) = rt.pop_pending_event() {
            if matches!(ev, PendingEvent::App(AppEvent::QuitRequested)) {
                rt.confirm_quit();
                control.wake();
            }
        }
    }
    Ok(())
}
```

### C

```c
#include "zakochan.h"
#include <string.h>

static uint8_t on_app_event(uintptr_t user_data, const ZakoAppEvent *ev) {
    (void)user_data;
    if (ev->kind == ZAKO_APP_EVENT_QUIT_REQUESTED) {
        return ZAKO_EVENT_CONSUMED;
    }
    return ZAKO_EVENT_IGNORED;
}

int main(void) {
    const char *name = "hello-c";
    const char *app_id = "org.example.helloc";

    ZakoAppConfig cfg = {
        .struct_size = sizeof(ZakoAppConfig),
        .flags = 0,
        .name = { (const uint8_t *)name, strlen(name) },
        .app_id = { (const uint8_t *)app_id, strlen(app_id) },
    };
    ZakoAppCallbacks cbs = {
        .struct_size = sizeof(ZakoAppCallbacks),
        .on_app_event = on_app_event,
    };

    ZakoApp *app = NULL;
    if (zako_app_create(&cfg, &cbs, &app) != ZAKO_OK) {
        return 1;
    }
    zako_app_run(app);
    zako_app_destroy(app);
    return 0;
}
```

### Go

```go
package main

import (
	"log"
	"runtime"

	zakochan "github.com/sheyiyuan/zakochan/bindings/go"
)

func main() {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()

	lib, err := zakochan.Open("")
	if err != nil {
		log.Fatal(err)
	}
	defer lib.Close()

	app, err := lib.CreateApp(
		zakochan.AppOptions{Name: "hello-go", AppID: "org.example.hellogo"},
		zakochan.Callbacks{
			OnAppEvent: func(ev zakochan.AppEventData) uint8 {
				if ev.Kind == zakochan.AppEventQuitRequested {
					return zakochan.EventConsumed
				}
				return zakochan.EventIgnored
			},
		},
	)
	if err != nil {
		log.Fatal(err)
	}
	defer app.Destroy()

	_ = app.Run()
}
```

## Backend Selection

Control the runtime backend with the `ZAKO_BACKEND` environment variable:

| Value | Behavior |
| --- | --- |
| `auto` or unset | Prefers Wayland, falling back to pure-Rust X11 if Wayland is unavailable and `DISPLAY` is set; uses X11 directly when only `DISPLAY` is set |
| `wayland` | Forces the native Wayland backend |
| `x11` | Forces the pure-Rust X11 backend |

## Scope & Limitations

- Linux only; does not include a layout engine, text shaper, or widget toolkit.
- End-to-end verified on KDE Plasma 6 (Wayland and XWayland) with Fcitx5.
- X11 IME supports Fcitx5 over D-Bus; IBus and XIM are not supported.
- `surface_native_handles` and `surface_egl_window_*` are Wayland-only and return `ZAKO_ERR_UNSUPPORTED` on X11.
- `set_window_skip_taskbar` and `set_window_opacity` return `ZAKO_ERR_UNSUPPORTED` on Wayland and are supported natively on X11.
- Go bindings target 64-bit LP64 Linux (`amd64`, `arm64`, `loong64`).

## Building & Testing

```bash
cargo test --locked --workspace --all-features
cargo build --locked --release -p zako-ffi
```

## License

Copyright (c) 2026 Sheyiyuan.

Dual-licensed under **MIT OR Apache-2.0**:

- [LICENSE-APACHE](LICENSE-APACHE)
- [LICENSE-MIT](LICENSE-MIT)
