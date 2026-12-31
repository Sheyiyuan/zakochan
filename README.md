# zakochan

Zero-GTK, zero-libX11 Wayland + pure-Rust X11 native shell core and C ABI v0 library (`libzakochan.so`), written in Rust with zero-cgo Go (`purego`) bindings.

## Workspace Layout

- `crates/zako-core` — Protocol-independent core logic (`#![forbid(unsafe_code)]`, zero third-party deps): `text-input-v3` IME state machine, fractional scaling & layer-drag geometry, clipboard MIME/URI helpers, and input/scroll normalization.
- `crates/zako-present` — Pixel format conversion (`wl_shm`/X11 ARGB8888, incremental damage blit, SNI big-endian ARGB32; default `shm` build is `#![forbid(unsafe_code)]`) plus optional `wgpu` (transparent Vulkan/GLES Wayland presentation for Rust hosts) and `egl` (dynamically loaded `wl_egl_window` + OpenGL 3.3 Core / GLES 3.0 context) backends.
- `crates/zako-desktop` — Shared display-protocol-independent runtime contracts (`ControlHandle`, `RuntimeError`, event/config enums) and isolated D-Bus desktop services (`PortalWorker`, `ThemeWatcher`, `ksni` `TrayHandle`) reused by both Wayland and X11.
- `crates/zako-wayland` — Single-threaded `calloop` + SCTK Wayland runtime (`zwlr_layer_shell_v1`, `xdg_toplevel` / `xdg_decoration` / `xdg_popup`, `wp_viewporter` + `wp_fractional_scale_v1`, multi-buffer `wl_shm` incremental damage, `zwp_text_input_v3`, clipboard/DnD, and optional managed `wl_egl_window` lifecycle).
- `crates/zako-x11` — Pure-Rust `x11rb::rust_connection::RustConnection` + `calloop` + `zbus` X11 runtime (zero `libX11` / zero `libxcb`): 32-bit TrueColor ARGB transparency, EWMH/ICCCM/Motif frameless/layer/flyout emulation, `SHAPE` click-through/input regions, `MIT-SHM` (`IPC_RMID`) with chunked `PutImage` fallback, RandR + `Xft.dpi`, `xcursor`, ICCCM clipboard (`CLIPBOARD`/`PRIMARY`/`INCR`), `Xdnd` v5, and direct Fcitx5 D-Bus IME (zero XIM).
- `crates/zako-ffi` — C ABI v0 library (`cdylib` `libzakochan.so` + `rlib`, **73 exported `zako_*` symbols**) with automatic dual-backend routing (`ZAKO_BACKEND=auto|wayland|x11`) and C11 header (`crates/zako-ffi/include/zakochan.h`).
- `bindings/go` — Zero-cgo (`CGO_ENABLED=0` / `purego`) Go bindings (`structs.HostLayout`, `amd64`/`arm64`/`loong64`).
- `docs/abi-v0.md` — C ABI v0 contract, threading/shutdown/EGL lifecycle rules, and `mygo/internal/platform` mapping.
- `docs/scene-reuse-assessment.md` — Technical assessment for sharing `zako-core` / `zako-present` / `zako-wayland` primitives with `scene`.

## Prebuilt Shared Library Variants (`cdylib`)

| Variant | Build Command | `zako_build_features()` | Description |
| --- | --- | --- | --- |
| `shm` (default) | `cargo build --locked --release -p zako-ffi` | `0x1` (`SHM`) | Pure `wl_shm` / X11 `MIT-SHM` software presentation; zero Vulkan/EGL/GL/DRM/Mesa/GTK/libX11/libxcb dynamic links. |
| `egl` | `cargo build --locked --release -p zako-ffi --features egl` | `0x5` (`SHM \| EGL`) | Adds managed `wl_egl_window` lifecycle (`zako_surface_egl_window_*`) via runtime `dlopen` (`libwayland-egl.so.1`) for MyGo / OpenGL hosts; zero GTK/libX11/libxcb dynamic links. |

## Backend Routing (`ZAKO_BACKEND`)

- `auto` (default / unset): prefers Wayland when `WAYLAND_DISPLAY` is set (falling back to X11 if Wayland connection fails and `DISPLAY` is set), or selects X11 automatically when only `DISPLAY` is set.
- `wayland`: forces the native Wayland runtime (`zako-wayland`).
- `x11`: forces the pure-Rust X11 runtime (`zako-x11`, zero `libX11` / `libxcb`).

> Note: `ZAKO_FEATURE_WGPU` (`0x2`) targets Rust `zako-present` / `rlib` hosts consuming `WgpuSurface` directly; both `shm` and `egl` `cdylib` artifacts export the exact same 73 `zako_*` symbols (`zako_surface_egl_window_*` cleanly returns `ZAKO_ERR_UNSUPPORTED` on `shm` builds).

## Quick Verification

```bash
cargo check --locked --no-default-features -p zako-present -p zako-wayland -p zako-ffi
cargo test --locked --workspace
cargo test --locked --workspace --all-features
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
gcc -std=c11 -Wall -Wextra -Wpedantic -Werror -fsyntax-only -x c crates/zako-ffi/include/zakochan.h
clang -std=c11 -Wall -Wextra -Wpedantic -Werror -fsyntax-only -x c crates/zako-ffi/include/zakochan.h
cargo build --locked --release -p zako-ffi
bash scripts/verify-release-artifact.sh --variant shm --so target/release/libzakochan.so
(cd bindings/go && CGO_ENABLED=0 go test -count=1 ./... && go test -count=1 -race ./... && go vet ./...)
```

## License

Copyright (c) 2026 Sheyiyuan.

Dual-licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

at your option.
