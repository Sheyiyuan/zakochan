# zakochan C ABI v0 Contract

Header: [`crates/zako-ffi/include/zakochan.h`](../crates/zako-ffi/include/zakochan.h)  
Implementation crate: [`crates/zako-ffi`](../crates/zako-ffi/src/lib.rs)  
Go bindings: [`bindings/go`](../bindings/go/abi.go)

`zakochan` exposes a stable, zero-GTK, zero-`libX11`/zero-`libxcb` Wayland + pure-Rust X11 native shell library (`libzakochan.so`) designed to be consumed from Go via `purego` (`CGO_ENABLED=0`) as well as C/C++ or Rust hosts. Backend selection is controlled via `ZAKO_BACKEND=auto|wayland|x11`.

---

## 1. ABI & `purego` Design Rules

1. **Version & Feature Discovery**
   - `zako_abi_version()` returns `ZAKO_ABI_VERSION` (`0`).
   - `zako_build_features()` returns a bitmask of presentation features compiled into `zako-ffi` itself (`ZAKO_FEATURE_SHM` is always set as the baseline `wl_shm` channel; `ZAKO_FEATURE_EGL` is set when `feature = "egl"` is enabled; `ZAKO_FEATURE_WGPU` is set when `feature = "wgpu"` is enabled and targets Rust `zako-present` / `rlib` hosts). Prebuilt `cdylib` (`libzakochan.so`) releases provide two variants: `shm` (`0x1`, zero GPU/EGL dependencies) and `egl` (`0x5`, `SHM | EGL` for MyGo/OpenGL hosts).
   - Every extensible configuration struct begins with `uint32_t struct_size`. Callers must initialize it to `sizeof(Struct)`; `zakochan` reads the 4-byte prefix through a raw pointer before dereferencing the full struct, rejecting mismatches with `ZAKO_ERR_ABI_MISMATCH`.
   - Supported target ABI for v0: 64-bit LP64 Linux (`amd64`, `arm64`, `loong64`).
2. **Pointer-Only Structs, Pointer-Only Floats & Scalar Returns**
   - No struct is passed or returned by value across the FFI boundary.
   - No exported function or callback takes a floating-point parameter by value (e.g. `zako_window_set_opacity` takes `const double *opacity`), making **all 73 exported symbols** (64 frozen M0/M1 symbols + 6 additive M2 Portal/Clipboard symbols + 3 additive M3 EGL window symbols) uniformly safe with `purego.SyscallN`.
   - All functions return scalar status codes (`ZakoStatus`, `0 == ZAKO_OK`, `< 0` error) or scalar values (`uint32_t`, `uint8_t`).
   - No C `_Bool` or C `enum` types appear in structs. Every struct (22 frozen core structs + 2 additive M2 Portal structs = 24 total) uses fixed-width integers and explicit padding so C11, Rust `#[repr(C)]`, and Go (`structs.HostLayout`) share identical sizes and field offsets.
3. **Callback Budget (`purego.NewCallback` Safe)**
   - `purego.NewCallback` has a hard process-wide limit (~2000 callbacks, never freed).
   - `zakochan` registers at most **4 global callbacks** once in `ZakoAppCallbacks` (`on_app_event`, `on_window_event`, `on_surface_event`, `on_tray_event`).
   - Callback parameters are strictly integer/pointer registers (`user_data`, `id`, `const Zako*Event*`) with `uint8_t` return value—no floating-point register arguments.
4. **UTF-8, Bounds & Memory Ownership**
   - Strings use `ZakoStr { ptr, len }` (UTF-8, not NUL-terminated). General config/title/IME/portal/tray strings are capped at `4 MiB` and reject embedded NUL (`\0`) bytes with `ZAKO_ERR_INVALID_ARG`; clipboard writes (`zako_clipboard_write_text` / `zako_clipboard_write_png`) are capped at `32 MiB`.
   - Reserved or unknown flag bits in extensible structs (e.g. `ZakoFileDialogConfig.flags` outside `0..=0b111`, `ZakoNotificationConfig.flags != 0`) must be `0` and otherwise return `ZAKO_ERR_INVALID_ARG`.
   - Output parameters (`out_app`, `out_list`, `out_utf8`, `out_png`, `out_mask`, `out_paths_utf8`, `out_path_utf8`, `out_egl_window`) are zero-initialized immediately on function entry so cleanup and error paths remain safe.
   - Multi-path UTF-8 payloads (`ZAKO_APP_EVENT_OPEN_FILES`, `zako_portal_open_file`) use `\n` as the path delimiter; filenames containing literal `\n` characters are a known boundary and are not split-safe.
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
| `Backend` (`Init`, `Run`, `Quit`, `IsMainThread`, `Signal`, `Step`, `Wake`, `Theme`, `WithActivationToken`) | `zako_app_create`, `zako_app_destroy`, `zako_app_run`, `zako_app_quit`, `zako_app_is_main_thread`, `zako_app_signal`, `zako_app_step`, `zako_app_wake`, `zako_app_theme_is_dark`, `zako_app_set_activation_token` | `ZakoAppEvent` delivers `Ready`, `Dispatch`, `QuitRequested`, `Terminating`, `ThemeChanged`, `DisplaysChanged`, and `OpenFiles` (DnD `text/uri-list`, `\n`-separated UTF-8 paths in `text`). `zako_app_destroy` enforces main-thread affinity and returns `ZakoStatus`. |
| `Window` + Layer Shell / Flyout | `zako_window_create` (`ZakoWindowConfig` + optional `ZakoLayerConfig` / `ZakoFlyoutConfig`), lifecycle & state setters, `start_drag`, `start_resize` | `layer == NULL && flyout == NULL` creates `xdg_toplevel` with `zxdg_decoration_manager_v1` SSD/CSD negotiation; `layer != NULL` creates `zwlr_layer_shell_v1`; `flyout != NULL` creates `xdg_popup` (supporting both `xdg_toplevel` and `LayerSurface` parents, degrading to `Overlay` layer or frameless toplevel when `parent_window_id == 0`). |
| `InputRegionWindow` | `zako_window_set_input_region`, `zako_window_set_ignore_mouse_events` | Strictly orthogonal: `ignore_mouse_events = 1` overrides the input region without discarding it. `full_surface = 1` restores full hit-testing; `full_surface = 0, count = 0` makes the surface click-through. |
| `Surface` & `DamageSurface` | `zako_surface_metrics`, `zako_surface_request_frame`, `zako_surface_is_occluded`, `zako_surface_present_damage`, `zako_surface_set_cursor`, `zako_surface_set_text_input`, `zako_surface_native_handles`, `zako_surface_egl_window_create`, `zako_surface_egl_window_resize`, `zako_surface_egl_window_destroy` | `ZAKO_PIXEL_PREMUL_BGRA8` matches `mygo`'s premultiplied BGRA CPU frames directly with zero channel swizzle for `wl_shm::Format::Argb8888`. Submitted `(width, height)` device pixels are authoritative for the SHM buffer while `wp_viewport` maps back to logical surface DIPs (and stays synced for external GPU/EGL surfaces across configure, bounds updates, and EGL window create/resize; `zako_surface_request_frame` is also active for configured GPU/EGL surfaces). Cursor supports `wp_cursor_shape_v1` with `wayland-cursor` (`xcursor`) fallback; `wl_touch` maps primary touch onto `ZAKO_POINTER_TOUCH`. The 3 additive M3 EGL window symbols are always exported (`ZAKO_ERR_UNSUPPORTED` on `shm` builds). **External `EGLSurface` / `wgpu::Surface` destruction contract**: callers MUST call `eglDestroySurface` (or drop their `wgpu::Surface`) strictly BEFORE calling `zako_window_hide`, `zako_window_destroy`, `zako_surface_egl_window_destroy`, or `zako_app_destroy`; upon receiving `ZAKO_SURF_EVENT_RENEW` or `ZAKO_WIN_EVENT_CLOSED`, the previous `wl_surface*` and `wl_egl_window*` are already invalid and MUST NOT be reused. |
| `TextInputState` | `zako_surface_set_text_input` (`ZakoTextInputConfig` + frozen `ZAKO_TEXT_KEYBOARD_*` / `ZAKO_RETURN_KEY_*` / `ZAKO_CAPITALIZE_*` / `ZAKO_AUTOCORRECT_*`) + `ZAKO_SURF_EVENT_TEXT_INPUT` / `TEXT_COMPOSITION` | `zwp_text_input_v3` double-buffered staging, double-commit for KWin + Fcitx5 caret tracking, and KWin `Layer::Overlay` -> `Layer::Top` dynamic avoidance during active IME. Offsets are **UTF-8 byte offsets**; `caret_begin_byte` / `caret_end_byte` preserve preedit selection (`-1` = hidden caret). |
| `Tray` (`ksni` / SNI) | `zako_tray_create`, `zako_tray_destroy`, setters, `zako_tray_set_icon_rgba`, `ZakoTrayEvent` | Accepts premultiplied or straight RGBA8 icon pixels and converts internally to SNI big-endian ARGB32. `ZakoTrayEvent.activation_token` carries XDG activation tokens for focus handoff. |
| `Screen` | `zako_screen_displays`, `zako_display_list_free` | Primary display is ordered first (`primary = 1`). |
| `Clipboard` | `zako_clipboard_write_text`, `write_png`, `read_text`, `read_png`, `formats`, `clear` | Native Wayland `wl_data_device_manager` + optional `zwp_primary_selection_v1` (with isolated primary payload), lightweight `zako_clipboard_formats` (`ZAKO_CLIPBOARD_FORMAT_TEXT | PNG`, zero pipe I/O), zero-pipe self-read loopback, `SIGPIPE`-safe detached pipe writers, bounded `poll` reads (`500ms`, `32 MiB`), and `text/uri-list` file DnD (`ZAKO_APP_EVENT_OPEN_FILES`). |
| `Portal` (additive M2) | `zako_portal_open_file`, `zako_portal_save_file`, `zako_portal_open_uri`, `zako_portal_show_notification`, `zako_portal_remove_notification` | Uses `ZakoFileDialogConfig` (LP64: 88 bytes, align 8; `flags` only `0..=0b111`) and `ZakoNotificationConfig` (LP64: 56 bytes, align 8; `flags` must be `0`). Executes on a managed background portal worker with private `zbus::Connection` (no `ashpd` global `SESSION` poisoning, zero `RefMut` held across waits). Dialog cancellation returns `ZAKO_OK` with empty `ZakoOwnedBytes`; `open_uri` validates URIs before consuming staged XDG activation tokens. |

---

## 4. Milestone Status

- **M0 (`ZK-001`)**: Workspace, Tier 1 `zako-core` / `zako-present` modules, C ABI v0 header/docs/layout tests, Go ABI bindings skeleton. Unimplemented runtime entrypoints return `ZAKO_ERR_NOT_IMPLEMENTED`.
- **M1 (`ZK-002`)**: `calloop` + SCTK loop, `zwlr_layer_shell_v1`, fractional scale + `wp_viewporter`, `wl_shm` multi-buffer incremental damage, `ksni` tray, portal dark theme, and `mygo` Wayland/X11 router.
- **M2 (`ZK-003`)**: `xdg_toplevel` / `xdg_decoration` / `xdg_popup`, `zwp_text_input_v3` (including KWin `Layer::Top` avoidance and double-commit), clipboard/DnD, portal dialogs/notifications.
- **M3 (`ZK-004`)**: `zako-present` `wgpu` / `egl` GPU submission channels, managed `wl_egl_window` C ABI (`zako_surface_egl_window_*`), HiDPI `wp_viewport` + `request_frame` GPU synchronization, and stripped/LTO prebuilt `cdylib` release artifacts (`shm` and `egl` variants).
- **M4 (`ZK-005`)**: Shared `zako-desktop` crate (`PortalWorker` / `ThemeWatcher` / `TrayHandle` + runtime contracts), pure-Rust `zako-x11` backend (`x11rb::RustConnection` + `MIT-SHM` + `SHAPE` + RandR + ICCCM clipboard/`INCR` + `Xdnd` v5 + direct Fcitx5 D-Bus IME via `zbus`, zero `libX11`/`libxcb`), and `ZAKO_BACKEND=auto|wayland|x11` dual-backend routing in `zako-ffi` (enabling `zako_window_set_skip_taskbar` and `zako_window_set_opacity` on X11 while preserving all 73 symbols and 24 structs unchanged).
