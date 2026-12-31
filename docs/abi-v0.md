# zakochan C ABI v0 Contract

Header: [`crates/zako-ffi/include/zakochan.h`](../crates/zako-ffi/include/zakochan.h)  
Implementation crate: [`crates/zako-ffi`](../crates/zako-ffi/src/lib.rs)  
Go bindings: [`bindings/go`](../bindings/go/abi.go)

`zakochan` exposes a stable, zero-GTK Wayland/Linux native shell library (`libzakochan.so`) designed to be consumed from Go via `purego` (`CGO_ENABLED=0`) as well as C/C++ or Rust hosts.

---

## 1. ABI & `purego` Design Rules

1. **Version & Feature Discovery**
   - `zako_abi_version()` returns `ZAKO_ABI_VERSION` (`0`).
   - `zako_build_features()` returns a bitmask of compiled presentation backends (`ZAKO_FEATURE_SHM`, `ZAKO_FEATURE_WGPU`, `ZAKO_FEATURE_EGL`).
   - Every extensible configuration struct begins with `uint32_t struct_size`. Callers must initialize it to `sizeof(Struct)`; `zakochan` reads the 4-byte prefix through a raw pointer before dereferencing the full struct, rejecting mismatches with `ZAKO_ERR_ABI_MISMATCH`.
   - Supported target ABI for v0: 64-bit LP64 Linux (`amd64`, `arm64`, `loong64`).
2. **Pointer-Only Structs, Pointer-Only Floats & Scalar Returns**
   - No struct is passed or returned by value across the FFI boundary.
   - No exported function or callback takes a floating-point parameter by value (e.g. `zako_window_set_opacity` takes `const double *opacity`), making **all 64 exported symbols** uniformly safe with `purego.SyscallN`.
   - All functions return scalar status codes (`ZakoStatus`, `0 == ZAKO_OK`, `< 0` error) or scalar values (`uint32_t`, `uint8_t`).
   - No C `_Bool` or C `enum` types appear in structs. Every struct uses fixed-width integers and explicit padding so C11, Rust `#[repr(C)]`, and Go (`structs.HostLayout`) share identical sizes and field offsets.
3. **Callback Budget (`purego.NewCallback` Safe)**
   - `purego.NewCallback` has a hard process-wide limit (~2000 callbacks, never freed).
   - `zakochan` registers at most **4 global callbacks** once in `ZakoAppCallbacks` (`on_app_event`, `on_window_event`, `on_surface_event`, `on_tray_event`).
   - Callback parameters are strictly integer/pointer registers (`user_data`, `id`, `const Zako*Event*`) with `uint8_t` return value—no floating-point register arguments.
4. **UTF-8 & Memory Ownership**
   - Strings use `ZakoStr { ptr, len }` (UTF-8, not NUL-terminated).
   - Pointers passed into `zako_*` calls are borrowed for the call only; `zakochan` copies anything it retains.
   - Pointers inside event structs delivered to callbacks are valid only during that callback invocation; hosts must copy immediately.
   - Buffers allocated by `zakochan` (`ZakoOwnedBytes`, `ZakoDisplayList`) must be freed with `zako_bytes_free` / `zako_display_list_free`. Never free them with libc `free` or Go runtime allocators.

---

## 2. Threading & Event Loop Contract

Aligned with `mygo/internal/platform`:

- **Main thread**: The OS thread calling `zako_app_create` owns the `ZakoApp` instance. Calling main-thread-only APIs from another thread returns `ZAKO_ERR_WRONG_THREAD`.
- **Thread-safe APIs** (callable from any thread/goroutine):
  - `zako_abi_version`, `zako_build_features`
  - `zako_bytes_free`, `zako_display_list_free`
  - `zako_app_is_main_thread`
  - `zako_app_signal` (coalesced cross-thread wake -> delivers `ZAKO_APP_EVENT_DISPATCH` on main thread)
  - `zako_app_wake` (unblocks a pending `zako_app_step`)
  - `zako_app_quit`
- **Synchronous main-thread callbacks**: All 4 callback pointers run synchronously on the main thread with no held `RefCell` borrow across callbacks. Callbacks return a `uint8_t` bitmask (`ZAKO_EVENT_IGNORED = 0`, `ZAKO_EVENT_CONSUMED = 1 << 0`, `ZAKO_EVENT_HANDLED = 1 << 1`) so cancelable/consumable events (`QUIT_REQUESTED`, `SHOULD_CLOSE`, `KEY_PRESSED`, `POINTER_SCROLL`, `TEXT_COMPOSITION`) convey both consumption and `mygo`'s `Handled` signal synchronously.
- **Shutdown protocol**: Before calling `zako_app_destroy(app)` on the main thread, the host must stop issuing new `[thread-safe]` calls and wait for all in-flight calls to return. Calling `zako_app_destroy` from a worker thread returns `ZAKO_ERR_WRONG_THREAD`; calling it while a callback or `[thread-safe]` call is active returns `ZAKO_ERR_ALREADY_RUNNING`.
- **Nested waits (`Step` / `Wake`)**: `zako_app_step` processes one blocking poll/dispatch turn until either at least one native event runs or `zako_app_wake` is invoked, supporting `mygo`'s `await(ch)` loop without busy spinning.

---

## 3. Mapping to `mygo/internal/platform`

| `mygo/internal/platform` | `zakochan` C ABI v0 | Notes |
| --- | --- | --- |
| `Backend` (`Init`, `Run`, `Quit`, `IsMainThread`, `Signal`, `Step`, `Wake`, `Theme`, `WithActivationToken`) | `zako_app_create`, `zako_app_destroy`, `zako_app_run`, `zako_app_quit`, `zako_app_is_main_thread`, `zako_app_signal`, `zako_app_step`, `zako_app_wake`, `zako_app_theme_is_dark`, `zako_app_set_activation_token` | `ZakoAppEvent` delivers `Ready`, `Dispatch`, `QuitRequested`, `Terminating`, `ThemeChanged`, `DisplaysChanged`. `zako_app_destroy` enforces main-thread affinity and returns `ZakoStatus`. |
| `Window` + Layer Shell / Flyout | `zako_window_create` (`ZakoWindowConfig` + optional `ZakoLayerConfig` / `ZakoFlyoutConfig`), lifecycle & state setters, `start_drag`, `start_resize` | `layer == NULL` creates `xdg_toplevel`; non-null creates `zwlr_layer_shell_v1` (with graceful `ZAKO_ERR_UNSUPPORTED` on compositors like GNOME without layer-shell). |
| `InputRegionWindow` | `zako_window_set_input_region`, `zako_window_set_ignore_mouse_events` | Strictly orthogonal: `ignore_mouse_events = 1` overrides the input region without discarding it. `full_surface = 1` restores full hit-testing; `full_surface = 0, count = 0` makes the surface click-through. |
| `Surface` & `DamageSurface` | `zako_surface_metrics`, `zako_surface_request_frame`, `zako_surface_is_occluded`, `zako_surface_present_damage`, `zako_surface_set_cursor`, `zako_surface_set_text_input`, `zako_surface_native_handles` | `ZAKO_PIXEL_PREMUL_BGRA8` matches `mygo`'s premultiplied BGRA CPU frames directly with zero channel swizzle for `wl_shm::Format::Argb8888`. Submitted `(width, height)` device pixels are authoritative for the SHM buffer while `wp_viewport` maps back to logical surface DIPs (compatible with `mygo`'s `f32` `ceil` `FramePixels`). `damage == NULL` or `damage_count == 0` marks full surface damage. |
| `TextInputState` | `zako_surface_set_text_input` (`ZakoTextInputConfig`) + `ZAKO_SURF_EVENT_TEXT_INPUT` / `TEXT_COMPOSITION` | Offsets in C ABI v0 are **UTF-8 byte offsets** matching `zako-core::ime` and `zwp_text_input_v3`; `caret_begin_byte` / `caret_end_byte` preserve preedit selection ranges (`-1` = hidden caret). Go bindings convert to/from rune or UTF-16 indices. |
| `Tray` (`ksni` / SNI) | `zako_tray_create`, `zako_tray_destroy`, setters, `zako_tray_set_icon_rgba`, `ZakoTrayEvent` | Accepts premultiplied or straight RGBA8 icon pixels and converts internally to SNI big-endian ARGB32. `ZakoTrayEvent.activation_token` carries XDG activation tokens for focus handoff. |
| `Screen` | `zako_screen_displays`, `zako_display_list_free` | Primary display is ordered first (`primary = 1`). |
| `Clipboard` | `zako_clipboard_write_text`, `write_png`, `read_text`, `read_png`, `clear` | M1/M2 implement native Wayland data-device / data-control pipe I/O on detached worker threads. |

---

## 4. Milestone Status

- **M0 (`ZK-001`)**: Workspace, Tier 1 `zako-core` / `zako-present` modules, C ABI v0 header/docs/layout tests, Go ABI bindings skeleton. Unimplemented runtime entrypoints return `ZAKO_ERR_NOT_IMPLEMENTED`.
- **M1 (`ZK-002`)**: `calloop` + SCTK loop, `zwlr_layer_shell_v1`, fractional scale + `wp_viewporter`, `wl_shm` multi-buffer incremental damage, `ksni` tray, portal dark theme, and `mygo` Wayland/X11 router.
- **M2 (`ZK-003`)**: `xdg_toplevel` / `xdg_decoration` / `xdg_popup`, `zwp_text_input_v3` (including KWin `Layer::Top` avoidance and double-commit), clipboard/DnD, portal dialogs/notifications.
- **M3 (`ZK-004`)**: `zako-present` `wgpu` / `egl` GPU submission channels and prebuilt release artifacts (`shm-only` and `full-wgpu` variants).
