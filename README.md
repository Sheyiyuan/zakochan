# zakochan

中文 | [English](README.en.md)

不依赖 GTK、GLib、AppIndicator、`libX11` 与 `libxcb` 的 Linux 原生桌面窗口壳层运行时，同时支持原生 Wayland 与纯 Rust X11 双后端。

提供纯 Rust 主包 `zakochan`、73 符号冻结的 C ABI v0 动态库 `libzakochan.so`，以及免 CGO 的 Go `purego` 绑定。

## 特性

- **极简运行时依赖**：不链接 GTK、GLib、GObject、GIO、AppIndicator、`libX11` 与 `libxcb`，仅依赖 6 个 Linux 基础系统库：`libwayland-client`、`libxkbcommon`、`libffi`、`libm`、`libgcc_s`、`libc`。
- **原生 Wayland 后端**：基于 `calloop` 与 `smithay-client-toolkit`，支持 `zwlr_layer_shell_v1`、`xdg_toplevel`、`xdg_decoration`、`xdg_popup`、`wp_viewporter`、分数倍缩放、多缓冲 `wl_shm` 增量脏区提交、`zwp_text_input_v3` 输入法、原生剪贴板与文件拖放，以及可选 `wl_egl_window` 生命周期管理。
- **纯 Rust X11 后端**：基于 `x11rb::rust_connection::RustConnection`、`calloop` 与 `zbus`，不链接任何 X11 C 库；支持 32-bit ARGB 透明窗口、EWMH / ICCCM / Motif 窗口属性、悬浮层与弹出窗口、`SHAPE` 精确点击穿透、`MIT-SHM` 增量提交与 `PutImage` 回退、RandR 多屏与 DPI 缩放、`xcursor`、ICCCM 剪贴板、`Xdnd` v5 拖放，以及 Fcitx5 D-Bus 输入法。
- **统一桌面服务**：通过 `ashpd` 接入 XDG Desktop Portal（文件选择、打开 URI、桌面通知、深浅色主题监听），通过 `ksni` 提供 StatusNotifierItem 系统托盘与 DBusMenu。
- **多语言接入**：支持 Rust 直接依赖、C / 任意 FFI 宿主加载 `libzakochan.so` + [`zakochan.h`](crates/zako-ffi/include/zakochan.h)，以及 [`bindings/go`](bindings/go) 零 CGO 绑定。

## 产物与体积

Linux `x86_64` Release 构建参考：

| 变体 | 构建命令 | 体积 | 压缩包 | 说明 |
| --- | --- | --- | --- | --- |
| `shm`（默认） | `cargo build --locked --release -p zako-ffi` | ~6.3 MiB | ~2.6 MiB | 纯软件 `wl_shm` / `MIT-SHM` 呈现，零 GPU / EGL / Mesa 动态链接 |
| `egl` | `cargo build --locked --release -p zako-ffi --features egl` | ~6.3 MiB | ~2.6 MiB | 启用 `zako_surface_egl_window_*`，运行时按需加载 `libwayland-egl.so.1` |

两种变体导出完全相同的 73 个 `zako_*` C ABI 符号；在 `shm` 变体上调用 EGL 窗口接口会返回 `ZAKO_ERR_UNSUPPORTED`。

## Workspace 结构

### Rust Crates

| Crate | 说明 |
| --- | --- |
| [`zakochan`](crates/zakochan) | 纯 Rust 主包：提供双后端自动路由 [`Runtime`](crates/zakochan/src/runtime.rs)、按需 feature 裁剪与统一重导出 |
| [`zako-core`](crates/zako-core) | 协议无关核心，零第三方依赖且禁用 `unsafe`：几何缩放、层拖拽、IME 状态机、剪贴板 MIME/URI 与输入归一化 |
| [`zako-present`](crates/zako-present) | 像素格式转换与增量脏区拷贝，以及可选 `wgpu`、`egl` 呈现支持 |
| [`zako-desktop`](crates/zako-desktop) | 共享运行时契约与 D-Bus 桌面服务（Portal、主题监听、系统托盘） |
| [`zako-wayland`](crates/zako-wayland) | 原生 Wayland 运行时实现 |
| [`zako-x11`](crates/zako-x11) | 纯 Rust X11 运行时实现 |

### C ABI 与绑定

| 目录 | 说明 |
| --- | --- |
| [`crates/zako-ffi`](crates/zako-ffi) | C ABI v0 动态库 `libzakochan.so` 与单头文件 [`zakochan.h`](crates/zako-ffi/include/zakochan.h) |
| [`bindings/go`](bindings/go) | 零 CGO Go 绑定，支持 Linux `amd64`、`arm64`、`loong64` |
| [`docs/abi-v0.md`](docs/abi-v0.md) | C ABI v0 契约、线程模型与对象生命周期规范 |

## 快速开始

### Rust

```toml
# 仅支持 Linux；跨平台项目建议放在 target-specific 依赖段下：
[target.'cfg(target_os = "linux")'.dependencies]
# 默认启用 shm + wayland + x11 + tray + portal + ime-dbus
zakochan = "0.1"

# 轻量零 tokio 启动器（仅 Wayland + wl_shm，不引入 tokio/ashpd/ksni/zbus）
# zakochan = { version = "0.1", default-features = false, features = ["shm", "wayland"] }

# 零 tokio 双后端（Wayland + 纯 Rust X11）
# zakochan = { version = "0.1", default-features = false, features = ["shm", "wayland", "x11"] }

# 仅纯 Rust X11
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

## 后端路由

可通过环境变量 `ZAKO_BACKEND` 控制运行时选择的后端：

| 值 | 行为 |
| --- | --- |
| `auto` 或未设置 | 优先连接 Wayland，若不可用且 `DISPLAY` 有效则回退到纯 Rust X11；仅设置 `DISPLAY` 时直接使用 X11 |
| `wayland` | 强制使用 Wayland 后端 |
| `x11` | 强制使用纯 Rust X11 后端 |

## 适用范围与限制

- 仅支持 Linux，不含布局引擎、文本排版或控件库。
- 当前已在 KDE Plasma 6（Wayland 与 XWayland）+ Fcitx5 环境下完成端到端实测。
- X11 后端输入法仅支持 Fcitx5 D-Bus，不支持 IBus 与 XIM。
- `surface_native_handles` 与 `surface_egl_window_*` 仅支持 Wayland，X11 下返回 `ZAKO_ERR_UNSUPPORTED`。
- Wayland 下 `set_window_skip_taskbar` 与 `set_window_opacity` 返回 `ZAKO_ERR_UNSUPPORTED`，X11 下原生支持。
- Go 绑定仅支持 64 位 LP64 Linux（`amd64`、`arm64`、`loong64`）。

## 从源码构建与测试

```bash
cargo test --locked --workspace --all-features
cargo build --locked --release -p zako-ffi
```

## 许可证

Copyright (c) 2026 Sheyiyuan.

采用 **MIT OR Apache-2.0** 双重许可：

- [LICENSE-APACHE](LICENSE-APACHE)
- [LICENSE-MIT](LICENSE-MIT)
