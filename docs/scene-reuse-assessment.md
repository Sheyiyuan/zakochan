# `scene` 复用 `zako-core` / `zako-present` / `zako-wayland` 技术评估（ZK-004）

- **评估对象**：`/home/syy/code/scene`（`v0.1.0-rc1`，Rust 2024，`GPL-3.0-or-later`，`src/` 共 65,833 LOC）
- **对照基线**：`/home/syy/code/zakochan`（Rust 2024，`MIT OR Apache-2.0`）：
  - `crates/zako-core`（2,370 LOC，`#![forbid(unsafe_code)]`，零第三方依赖）
  - `crates/zako-present`（2,593 LOC，其中默认 `shm` 路径 `lib.rs` + `pixel.rs` 共 536 LOC、`#![forbid(unsafe_code)]` 且仅依赖 `zako-core`；可选 `wgpu` / `egl` 模块占 2,057 LOC）
  - `crates/zako-wayland`（10,445 LOC，SCTK + `calloop` + `ksni` + `ashpd`）
- **核心结论**：
  1. **强烈推荐推进 Phase 1（`scene` 依赖 `zako-core`）与 Phase 2（`scene` 依赖 `zako-present`）**：零架构侵入、许可证单向完全兼容（`GPL-3.0-or-later` 可直接依赖 `MIT OR Apache-2.0`），可消除约 **1,450–1,600 LOC** 重复实现与单测，并同步将 `zako-core` 中已经加固过的 5 类真实线上坑点反哺给 `scene`。
  2. **不建议整包用 `zako-wayland::WaylandRuntime` 替换 `scene` 的 `DaemonState`**：两者运行模型和抽象边界不同；未来 Phase 3 仅建议将 `zako-wayland` 中与 `WaylandState` 解耦的少量协议原语（如 `xcursor` 回退、`SIGPIPE`/超时安全管道 I/O、独立 `zbus::Connection` 的 Portal 监听、KWin IME 避让规则）抽成可组合模块按需复用。

---

## 1. `scene` 架构与 Wayland 底层模块组织

`scene` 是单 crate（同时含 `src/lib.rs` 22 LOC 与 `src/main.rs` 612 LOC），采用「纯 Rust 核心逻辑 + 单线程 `calloop` Wayland 守护进程 + 独立后台线程（托盘 / Portal / 录屏 / OCR / RPC）」架构，依赖栈与 `zako-wayland` 几乎完全一致：

| 依赖 | `scene/Cargo.toml` | `zako-wayland/Cargo.toml` |
| --- | --- | --- |
| `smithay-client-toolkit` | `0.20` | `0.20` |
| `wayland-client` | `0.31` | `0.31`（`features = ["system"]`） |
| `wayland-protocols` | `0.32`（`client, staging, unstable`） | `0.32`（`client, staging, unstable`） |
| `wayland-protocols-wlr` | `0.3`（`client`） | `0.3`（`client`） |
| `calloop` / `calloop-wayland-source` | `0.14` / `0.4` | `0.14` / `0.4` |
| `ksni` / `ashpd` / `tokio` / `futures-util` | `0.3` / `0.13` / `1` / `0.3` | `0.3` / `0.13` / `1` / `0.3` |

各底层子系统在 `scene` 中的分布：

1. **Wayland 守护进程与事件循环**（`src/wayland/`，顶层 17 文件 8,679 LOC，含子目录共 3 万余 LOC）：
   - `src/wayland/mod.rs`（714 LOC）：`run_daemon()` 与 `DaemonState`，绑定 `CompositorState`、`LayerShell`、`Shm`、`DataDeviceManagerState`、`WpViewporter`、`WpFractionalScaleManagerV1`、`ZwpRelativePointerManagerV1`、`WpCursorShapeManagerV1`、`ZwpTextInputManagerV3`，在 `calloop` 中接入 Wayland、Unix JSON-RPC、托盘、GlobalShortcuts、录屏完成、主题变化、OCR 完成与 150ms 光标闪烁定时器。
   - `src/wayland/handlers.rs`（601 LOC）：`CompositorHandler`、`OutputHandler`、`LayerShellHandler`、`SeatHandler` 与 `redraw_dirty_surfaces()`。
   - `src/wayland/wayland_dispatch.rs`（341 LOC）：`ShmHandler`、`DataDeviceHandler`/`DataOfferHandler`/`DataSourceHandler`、`Dispatch<ZwpRelativePointerV1>`、`Dispatch<WlCallback, DragSyncCallback>`、`Dispatch<WpFractionalScaleV1, ScaleTarget>` 及 `delegate_*!` 宏。
2. **坐标、缩放与跨屏拖拽**：
   - `src/geometry.rs`（829 LOC）：`RectF`、`RectI`、`MonitorRect`、选区 8 手柄命中/缩放、窗口吸附、工具栏/放大镜防越界布局、`PinTransform`、`LayerDragTarget` / `resolve_layer_drag()`、`physical_size()`。
   - `src/image_io.rs`（585 LOC）：`logical_rect_to_physical_bounds()`（L212-238）及 `file_uri_to_path()`（L347-383）。
   - `effective_scale()` 在 6 个 LayerShell 表面各自手写一份（见 §2）。
3. **屏幕枚举与多屏映射**：
   - `src/wayland/multi_monitor.rs`（528 LOC）：`collect_output_descriptors()` / `collect_monitors()`（L17-88）提取 `wl_output` 几何与旋转后模式分辨率，后续 L231-528 面向 `skypath-core` 做 4 轮多屏流匹配与联合桌面切片。
4. **Layer Shell 表面管理**：
   - 全部 6 类窗口均为 `zwlr_layer_shell_v1`（无 `xdg_toplevel`/`xdg_popup`），分散在 `overlay/`（截图遮罩）、`pin/window.rs`（贴图）、`pin/toolbar_surface.rs`（贴图标注栏）、`pin/menu.rs`（右键菜单）、`record_hud/`（录屏 HUD）、`scroll_hud/`（长截图 HUD）；每类各自持有 `LayerSurface` + `WpViewport` + `WpFractionalScaleV1` + `SlotPool` + `Pixmap` + `integer_scale/fractional_scale/configured/needs_redraw/frame_pending`。
5. **输入与 IME**：
   - `src/wayland/pointer.rs`（446 LOC）+ `pointer_pin.rs`（415 LOC）+ `keyboard.rs`（634 LOC）+ `pin/mod.rs:21-31`（`scroll_steps`）+ 5 处分散的双击判定。
   - `src/ime.rs`（678 LOC）：纯 Rust UTF-8 文本缓冲与 `zwp_text_input_v3` 双缓冲状态机。
   - `src/wayland/ime_bridge.rs`（678 LOC）：将 `ZwpTextInputV3` 路由到 6 种 `ActiveTextTarget`（Overlay/Pin/RecordHud 的文本编辑与字体搜索）。
   - 光标形态仅实现 `wp_cursor_shape_v1`（`src/wayland/mod.rs:646-713`），**无 `xcursor` 回退**。
6. **剪贴板、托盘与 Portal**：
   - `src/clipboard.rs`（607 LOC）：MIME 常量与协商、`path_to_file_uri`、`WaylandClipboard`（`wl_data_source` 写通道）+ `wl-copy`/`wl-paste` 外部命令回退。
   - `src/tray.rs`（851 LOC）：`ksni` 强类型菜单（绑定 `TraySnapshot` / `Action`）+ `tiny-skia` 程序化渲染 32/64px SVG 图标与 `premul_rgba_to_straight_argb32_be`。
   - `src/portal_theme.rs`（145 LOC）：`ashpd::desktop::settings::Settings` 启动 150ms 探测与实时监听。
   - `src/image_io.rs:291-344`：`ashpd::desktop::file_chooser::SaveFileRequest`。
   - `src/shortcuts.rs`（137 LOC）：`ashpd::desktop::global_shortcuts::GlobalShortcuts`（`zakochan` 侧无对应模块）。
7. **软件渲染与像素转换**：
   - 全部 UI 基于 `tiny-skia` + `cosmic-text` 离屏绘制到 `Pixmap`，再逐表面转换为 `wl_shm::Format::Argb8888`：
     - `src/theme/blit.rs:315-326`：`copy_pixmap_to_shm_argb8888()`
     - `src/tray.rs:665-685`：`premul_rgba_to_straight_argb32_be()`
     - `src/text/render.rs:709-730`：`premul_pixmap_to_straight_rgba()`

---

## 2. 模块重叠矩阵（精确到文件、类型与行数）

`zako-core` 与 `zako-present` 原本就是从 `scene` 提炼并加固而来，因此协议无关层与像素层呈高度同源关系。

### 2.1 与 `zako-core` 高度重叠（可直接复用）

| 能力域 | `scene` 位置与符号 | `scene` 重复行数 | `zako-core` 对应位置与符号 | 重叠度与差异摘要 |
| --- | --- | --- | --- | --- |
| **IME 双缓冲状态机** | `src/ime.rs:1-678`<br>`CaretRectLogical`, `PreeditState`, `PendingImeEvents`, `DoneOutcome`, `ComposedView`, `TextInputState` | **678 LOC**<br>(429 实现 + 249 单测) | `crates/zako-core/src/ime.rs:1-482`<br>+ `ime_tests.rs:1-326`<br>`CaretRect`, `Preedit`, `DoneOutcome`, `ComposedView`, `TextInputState`, `surrounding_text_window` | **~95% 重叠**。`zako-core` 是严格超集：补齐了 `anchor` 选区、改用标准库 `floor/ceil_char_boundary`、`surrounding_text_window` 返回零拷贝 `(&str, i32, i32)` 并增加 UTF-16/rune 转换。 |
| **坐标 / 缩放 / 物理尺寸 / 跨屏拖拽** | `src/geometry.rs:78-106` (`MonitorRect`), `478-569` (`LayerDragTarget`, `resolve_layer_drag`, `physical_size`), `738-792,825-827` (单测)<br>`src/image_io.rs:212-238` (`logical_rect_to_physical_bounds`)<br>6 处 `effective_scale()`：`overlay/mod.rs:329`, `pin/window.rs:62`, `pin/menu.rs:158`, `pin/toolbar_surface.rs:186`, `record_hud/mod.rs:221`, `scroll_hud/mod.rs:174`<br>`wayland_dispatch.rs:239-316` (`scale/120.0`, `1e-4` 去重) | **~295 LOC**<br>(180 + 27 + 48 + 40) | `crates/zako-core/src/lib.rs:43-71` (`Rect`)<br>`crates/zako-core/src/geometry.rs:1-401`<br>`fractional_scale_from_wp`, `effective_scale`, `scale_changed`, `physical_size`, `logical_rect_to_physical_bounds`, `LayerDragTarget`, `resolve_layer_drag` | **~90% 重叠**。`MonitorRect` 与 `zako_core::Rect` 字段/方法完全同构；`zako-core` 的 `resolve_layer_drag` 升级为中心点迟滞 + 面积比较，修复了跨屏边界抖动问题。 |
| **剪贴板 MIME / File URI / 异步写管道** | `src/clipboard.rs:28-211` (`MIME_*`, `ClipboardContent`, `ClipboardMimeKind`, `path_to_file_uri`, `is_*_mime`, `select_preferred_mime`), `280-287` (写线程), `463-607` (单测)<br>`src/image_io.rs:347-383` (`file_uri_to_path`, `hex_val`) | **~355 LOC**<br>(184 + 8 + 145 + 37，扣除部分 `wl-copy` 测试) | `crates/zako-core/src/clipboard.rs:1-516`<br>`MIME_*`, `ClipboardContent`, `ClipboardMimeKind`, `path_to_file_uri`, `file_uri_to_path`, `is_*_mime`, `select_preferred_mime`, `spawn_pipe_writer` | **~95% 重叠**。`zako-core` 修复了 `is_text_mime` 误收非 UTF-8 charset、`file_uri_to_path` 忽略大小写/拒绝 `%00`、以及无上限 `thread::spawn`（限制 `MAX_CONCURRENT_PIPE_WRITERS = 8`）。 |
| **滚轮 / 双击 / 直出文本归一化** | `src/wayland/pin/mod.rs:21-31` (`scroll_steps`) + `pin/tests.rs:63`<br>`src/wayland/pin/window.rs:44-45,655-662` (`is_within_double_click_window`, 300ms/6px)<br>`editor/pointer.rs:15-16,90-93` & `overlay/pointer.rs:26-27,481-482` (320ms/8px)<br>`overlay/state.rs:25-26,63-64` & `pin/toolbar_surface.rs:48-49` (400ms/8px)<br>`editor/text_session.rs:168-174` (直出文本过滤) | **~85 LOC** | `crates/zako-core/src/input.rs:1-448`<br>`scroll_steps`, `is_within_double_click_window`, `is_direct_text_allowed`, `Modifiers`, `xkb_keysym_to_key` | **~80% 重叠**。`scroll_steps` 在 `zako-core` 增加了 `absolute.is_finite()` 防护；双击判定需补充可配置窗口参数的 helper 以覆盖 320ms/400ms 场景。 |

### 2.2 与 `zako-present` 高度重叠（低成本复用）

| 能力域 | `scene` 位置与符号 | `scene` 重复行数 | `zako-present` 对应位置与符号 | 重叠度与差异摘要 |
| --- | --- | --- | --- | --- |
| **SHM ARGB8888 转换** | `src/theme/blit.rs:315-326` (`copy_pixmap_to_shm_argb8888`) + `theme/tests.rs:98-108` | ~25 LOC | `crates/zako-present/src/pixel.rs:11-21` (`rgba_premul_to_shm_argb8888`) | **100% 逐行一致**。`scene` 只需保留一行薄封装 `rgba_premul_to_shm_argb8888(pixmap.data(), dst)`。 |
| **SNI 托盘大端 ARGB32 转换** | `src/tray.rs:665-685` (`premul_rgba_to_straight_argb32_be`) + `tray.rs:692-706` (单测) | ~36 LOC | `crates/zako-present/src/pixel.rs:245-266` (`premul_rgba_to_sni_argb32_be`) | **100% 逻辑一致**，且 `zako-present` 增加了 `len & !3` 非 4 字节对齐保护。 |
| **Premul → Straight RGBA 反预乘** | `src/text/render.rs:709-730` (`premul_pixmap_to_straight_rgba`) | ~22 LOC | `crates/zako-present/src/pixel.rs:222-241` (`rgba_premul_to_straight`) | **100% 逻辑一致**。 |

### 2.3 与 `zako-wayland` 的结构性重叠（中长期可选抽取，不宜整包替换）

| 能力域 | `scene` 位置与行数 | `zako-wayland` 位置与行数 | 关键差异与复用可行性 |
| --- | --- | --- | --- |
| **多屏 `wl_output` 枚举** | `wayland/multi_monitor.rs:17-88` (~72 LOC) | `output.rs:1-173` (173 LOC) | 旋转后模式分辨率与缩放推导几乎相同；但 `scene` 额外需要原始 `location`/`mode_size` 供 `skypath-core` 4 轮匹配与联合桌面切片（L231-528），适合抽共享元数据提取而非替换整模块。 |
| **Surface SHM / Viewport / Scale 管理** | 6 个表面分散实现（`overlay/mod.rs`, `pin/window.rs`, `pin/menu.rs`, `pin/toolbar_surface.rs`, `record_hud/mod.rs`, `scroll_hud/mod.rs`） | `surface.rs:1-783` (`ShmSurfaceState`) | `zako-wayland` 已封装多槽位增量 damage 同步与协议对象防泄漏；但当前绑定 `QueueHandle<WaylandState>`，需泛型化 `QueueHandle<D>` 后才能给 `scene` 复用。 |
| **光标形态 + `xcursor` 回退** | `wayland/mod.rs:646-713` (68 LOC，无回退) | `cursor.rs:1-361` (`FallbackCursorState`) | `zako-wayland` 补齐了 HiDPI `wayland-cursor` 回退（解决无 `wp_cursor_shape_v1` 合成器下光标不变化的问题），泛型化 `QueueHandle<D>` 后非常适合被 `scene` 复用。 |
| **剪贴板管道 I/O** | `clipboard.rs:215-324` (`WaylandClipboard`) + `wl-copy`/`wl-paste` | `clipboard.rs:1-731` + `clipboard_io.rs:1-207` (`SigpipeSafePipeWriter`, `read_fd_bounded`) | `clipboard_io.rs` 的 `O_NONBLOCK` + `SIGPIPE` 屏蔽 + 2s 写超时可直接消除 `scene` 慢速粘贴端导致写线程永久挂死的风险；但 `scene` CLI 仍需保留 `wl-copy`/`wl-paste` 无头通道。 |
| **IME 协议桥** | `wayland/ime_bridge.rs:1-678` | `ime.rs:1-747` (`effective_layer_for_ime` 等) | `scene` 的 6 种 `ActiveTextTarget` 是领域逻辑，不宜合并；但 `zako-wayland/src/ime.rs:92-102` 的 **KWin `Layer::Overlay → Layer::Top` 动态避让规则** 可直接抽入 `zako-core::ime` 供 `scene` 复用（避免 `scene` 的 Overlay 遮挡 Fcitx5 候选框）。 |
| **Portal 主题监听与文件保存** | `portal_theme.rs:1-145` + `image_io.rs:291-344` | `theme.rs:1-193` + `portal.rs:1-742` | `zako-wayland` 修复了两大隐蔽坑（私用 `zbus::Connection` 防 `ashpd` 全局 `OnceLock` 污染 + `oneshot` 优雅停机）；但注意 **`NoPreference` 语义相反**（`scene` 映射为 `Dark`，`zakochan` 映射为 `Light`），抽公共原语时须回调/透传原始 `ColorScheme`。 |
| **系统托盘 (`ksni`)** | `tray.rs:1-851` | `tray.rs:1-618` | 复用 ROI 较低：`scene` 使用强类型 `TraySnapshot` + `Action` 构建菜单，`zako-wayland` 使用面向 FFI 的 `menu_json` 动态树；仅建议借鉴后者的启动/关闭超时保护（`TRAY_SPAWN_TIMEOUT` / `TRAY_SHUTDOWN_TIMEOUT`）。 |
| **`scene` 专属领域模块（不迁移）** | `fast_capture/`、`record/`、`scroll/`、`annotate/`、`vision/`、`shortcuts.rs`、`protocol/`、`history.rs`、`session.rs`、`theme/`、`text/`、`icons/` | 无 | 均为截图/贴图/录屏/长截图/标注/OCR 专属能力，严格保留在 `scene`。 |

---

## 3. 复用 `zako-core` / `zako-present` 需补齐的小接口差异

整体来看，`zako-core` 与 `zako-present` **已经具备 90%+ 的即插即用条件**，仅需做 4 处极小、完全向后兼容的接口补齐或适配：

1. **`zako-core/src/input.rs`：增加可配置阈值的双击窗口函数**
   - 现状：`is_within_double_click_window` 硬编码 `DOUBLE_CLICK_MAX_MS = 300`、`DOUBLE_CLICK_MAX_DIST = 6.0`（仅匹配 `scene/src/wayland/pin/window.rs:44-45`）。
   - 差异：`scene` 中标注编辑器与截图遮罩使用 `320ms / 8.0px`（`editor/pointer.rs:15-16`, `overlay/pointer.rs:26-27`），拖拽手柄复位使用 `400ms / 8.0px`（`overlay/state.rs:25-26`, `pin/toolbar_surface.rs:48-49`）。
   - 补齐：在 `zako-core::input` 新增 `pub fn is_within_click_window(elapsed: Duration, prev_pos: (f64, f64), pos: (f64, f64), max_elapsed: Duration, max_dist: f64) -> bool`，原函数委托给它即可。
2. **`zako-core/src/geometry.rs`：确认 `resolve_layer_drag` 语义升级与 `RectI` 转换**
   - 类型对齐：`scene::geometry::MonitorRect`（`x, y, width, height: i32`）可直接改为 `pub type MonitorRect = zako_core::Rect;`（方法 `new/right/bottom/contains` 完全一致，调用方零改动）。
   - `logical_rect_to_physical_bounds`：`scene/src/image_io.rs:212` 接收 `RectI`（`w, h: u32`），`zako-core` 接收 `Rect`（`width, height: i32`），在 `scene` 侧用 3 行转换桥接（`Rect::new(r.x, r.y, r.w.min(i32::MAX as u32) as i32, ...)`）。
   - 行为差异（重要）：`scene/src/geometry.rs:507-513` 原实现只要任一边缘越界 > 40px 就切屏（易在屏缝抖动），`zako-core/src/geometry.rs:160-238` 改为「中心点进入目标屏死区 + 目标屏重叠面积严格大于当前屏」。迁移后 `scene/src/geometry.rs:738-792` 的旧单测预期需同步更新为迟滞模型语义。
3. **`zako-core/src/ime.rs`：类型别名与 `surrounding_text_window` 返回值适配**
   - 命名：`scene` 可在 `src/ime.rs` 中以 `pub use zako_core::ime::{CaretRect as CaretRectLogical, Preedit as PreeditState, ComposedView, DoneOutcome, TextInputState};` 保持全仓库 40+ 处引用零 diff（或后续统一重命名）。
   - `surrounding_text_window()`：`zako-core` 返回零拷贝 `(&str, i32, i32)`，`scene/src/wayland/ime_bridge.rs:271,361` 缓存的是 `Option<(String, i32, i32)>`；适配只需在调用处 `.to_owned()` 或直接按切片比对（反而减少一次堆分配）。
   - 可选增强：将 `zako-wayland/src/ime.rs:92-102` 的纯函数 `effective_layer_for_ime(Layer, bool, bool) -> Layer` 下沉至 `zako-core::ime`，供两个项目共享 KWin 候选框防遮挡规则。
4. **`zako-core/src/clipboard.rs`：`WaylandClipboard` 写管道接入**
   - `scene/src/clipboard.rs` 保留 `WaylandClipboard`、`write_external`/`read_external`（无头 `wl-copy`/`wl-paste`），其顶部 L28-211 全部 `pub use zako_core::clipboard::{...}`；`handle_send_request`（L266-288）改调 `zako_core::clipboard::spawn_pipe_writer(File::from(OwnedFd::from(write_pipe)), payload)`，自动获得并发上限保护。
   - `scene/src/image_io.rs:347-383` 直接 `pub use zako_core::clipboard::file_uri_to_path;` 删除重复实现。

---

## 4. 迁移收益（代码减重 + 坑点消除）

### 4.1 量化减重估算

| 阶段 | 复用 crate | `scene` 可删除重复代码（含对应单测） | 说明 |
| --- | --- | --- | --- |
| **Phase 1** | `zako-core` | **~1,350 – 1,420 LOC** | `src/ime.rs` (~670)、`src/clipboard.rs` + `image_io::file_uri_to_path` (~355)、`src/geometry.rs` + `image_io::logical_rect_to_physical_bounds` + 6 处 `effective_scale` + `wayland_dispatch` 缩放去重 (~270)、`scroll_steps` + 双击判定 (~55) |
| **Phase 2** | `zako-present`（`default-features = false, features = ["shm"]`） | **~85 – 100 LOC** | `copy_pixmap_to_shm_argb8888`、`premul_rgba_to_straight_argb32_be`、`premul_pixmap_to_straight_rgba` 及对应单测；后续若 `scene` 需要局部 damage 刷新可直接用 `blit_*_rect` |
| **Phase 3（可选）** | `zako-wayland` 抽离后的协议原语 | **~350 – 600 LOC** | 统一 6 个表面的 `ShmSurface` / `wp_viewport` / `wp_fractional_scale_v1` 样板、复用 `FallbackCursorState`、`SigpipeSafePipeWriter`、隔离 `zbus::Connection` 的 Portal 主题监听 |

### 4.2 直接消除的真实坑点（`zakochan` 已修复、`scene` 尚未同步）

1. **跨屏拖拽屏缝振荡**：`scene/src/geometry.rs:507-540` 无中心点迟滞与当前屏面积对比，在双屏接缝微抖时可能来回重建 `LayerSurface`；复用 `zako-core::geometry::resolve_layer_drag` 直接根治，并支持非相邻断开屏幕间隙。
2. **剪贴板非 UTF-8 乱码与线程洪泛**：`scene/src/clipboard.rs:174` 接受任意 `text/plain;*`（包含 `iso-8859-1`），且 `handle_send_request`（L280）无并发上限；复用 `zako-core::clipboard` 自动校验 `charset` 并限制 `MAX_CONCURRENT_PIPE_WRITERS = 8`。
3. **`file://` URI 解码边界漏洞**：`scene/src/image_io.rs:347-374` 区分 `file://` 与 `localhost/` 大小写且未拒绝 `%00` 嵌入空字节；复用 `zako-core::clipboard::file_uri_to_path` 一并修复。
4. **滚轮 `NaN` 与缩放非有限值边界**：`scene/src/wayland/pin/mod.rs:26` 与 6 处 `effective_scale()` 未过滤 `NaN`/非正 `fractional_scale`；复用 `zako-core` 统一兜底。
5. **（Phase 3）`ashpd` 全局 `SESSION` `OnceLock` 污染与线程泄漏**：`scene/src/portal_theme.rs:86,97` 与 `image_io.rs:303` 在临时 `current_thread` Tokio 运行时里调用 `Settings::new()` / 默认 `SaveFileRequest`，存在与 `zako-wayland/src/theme.rs:5-7` 同源的 D-Bus 全局连接跨运行时污染风险，且 `scene-portal-theme` 为 detached 线程无优雅退出。
6. **（Phase 3）无 `wp_cursor_shape_v1` 合成器下光标失效**：`scene` 复用 `zako-wayland/src/cursor.rs` 的 `FallbackCursorState` 可补齐老版本 wlroots/Weston 兼容。

---

## 5. 迁移风险与约束评估

| 风险项 | 级别 | 具体说明与缓解措施 |
| --- | --- | --- |
| **依赖引入方式（多仓开发 vs 发布）** | 中 | `scene` 与 `zakochan` 目前为两个独立 Git 仓库。开发期可用 `path = "../zakochan/crates/zako-core"` 或 Git tag + rev 锁定；发布 `scene` 到 crates.io / AUR / 源码打包（`packaging/package.sh`）前需将 `zako-core` / `zako-present` 发布或使用稳定 Git tag 并在 `Cargo.lock` 锁定，避免 `packaging/package.sh` 离线构建断裂。 |
| **许可证单向性** | 低（需守规） | `scene`（`GPL-3.0-or-later`）依赖 `zako-core`/`zako-present`（`MIT OR Apache-2.0`）完全合法；但后续在 `scene` 中发现的通用修复若需合入 `zakochan`，必须由原作者以 `MIT OR Apache-2.0` 提交，不能无授权回抄社区 GPL 补丁。 |
| **跨屏贴图拖拽手感微变** | 低 | `resolve_layer_drag` 从「边缘越界 40px 切屏」变为「窗口中心进入目标屏 40px 且重叠面积更大才切屏」，更抗抖动，但对宽贴图而言用户需要拖过半个窗口宽度才会切换显示器；建议在 `scene` 实际多屏 KDE Plasma 6 上手工验证拖拽手感并更新 `geometry.rs` 单测。 |
| **编译时间与传递依赖** | 极低 | `zako-core` 零依赖、`zako-present` 仅依赖 `zako-core`，两者在 `shm` 默认构建下均为 `#![forbid(unsafe_code)]`，引入后几乎零编译增量，不引入任何额外 `Cargo.lock` crate。 |
| **Phase 3 过度抽象风险** | 中高 | 若强行将 `scene` 的 `DaemonState` 塞进 `zako-wayland::WaylandRuntime`，会与 `scene` 的 `skypath-core`、Unix RPC、GlobalShortcuts、6 种定制 LayerShell 表面产生严重阻抗失配。**必须坚守边界：只复用无状态/泛型协议原语，不合并事件循环所有权。** |

---

## 6. 分阶段实施建议

### Phase 1：接入 `zako-core`（推荐近期立项，工作量 ~0.5–1 人天）
1. 在 `zako-core` 补齐两处极小增强（保持零依赖与 `#![forbid(unsafe_code)]`）：
   - `zako-core/src/input.rs` 增加可配置阈值的 `is_within_click_window(...)`。
   - （可选）将 `effective_layer_for_ime` 从 `zako-wayland/src/ime.rs:92-102` 下沉到 `zako-core/src/ime.rs`。
2. `scene/Cargo.toml` 增加 `zako-core` 依赖，按模块逐一替换并保留原有 re-export 别名降低改动面：
   - `src/ime.rs` → 直接 re-export `zako_core::ime::*`（删除 600+ 行重复代码）；
   - `src/geometry.rs` → `pub type MonitorRect = zako_core::Rect;`，`LayerDragTarget` / `resolve_layer_drag` / `physical_size` 复用 `zako_core::geometry`，同步更新多屏拖拽单测；
   - `src/image_io.rs` → `logical_rect_to_physical_bounds` 委托 `zako_core::geometry`，`file_uri_to_path` 直接 `pub use zako_core::clipboard::file_uri_to_path`；
   - `src/clipboard.rs` → MIME 常量/判定、`ClipboardContent`、`path_to_file_uri`、`select_preferred_mime`、`spawn_pipe_writer` 全部切换至 `zako_core::clipboard`；
   - `src/wayland/` → 6 处 `effective_scale()`、`wayland_dispatch.rs` 缩放解析/去重、`pin/mod.rs::scroll_steps`、5 处双击窗口判定、文本直出过滤统一调用 `zako_core`。
3. 验收：`cargo test` + `cargo clippy --all-targets -- -D warnings` 全绿，KDE Plasma 6 实机回归 Fcitx5 中文输入、跨屏拖拽贴图、剪贴板图文复制粘贴。

### Phase 2：接入 `zako-present`（工作量 ~0.2 人天，可与 Phase 1 合并完成）
1. `scene/Cargo.toml` 引入 `zako-present = { ..., default-features = false, features = ["shm"] }`。
2. 替换 3 处纯像素循环：
   - `src/theme/blit.rs:315-326` → 调用 `zako_present::pixel::rgba_premul_to_shm_argb8888`；
   - `src/tray.rs:665-685` → 调用 `zako_present::pixel::premul_rgba_to_sni_argb32_be`；
   - `src/text/render.rs:709-730` → 调用 `zako_present::pixel::rgba_premul_to_straight`。

### Phase 3：从 `zako-wayland` 按需抽离独立协议原语（中长期，视维护需求触发）
仅在 `zakochan` 完成 M2/M3 稳定期且出现第二次跨项目修坑需求时执行，避免提前抽象：
1. 将 `zako-wayland` 中与 `WaylandState` 无关的底层组件泛型化（`QueueHandle<D>`）并公开或拆分为轻量子 crate（如 `zako-wayland-primitives`）：
   - `FallbackCursorState`（`cursor.rs`）→ 为 `scene` 补齐无 `wp_cursor_shape_v1` 合成器的 `xcursor` 回退；
   - `SigpipeSafePipeWriter` / `read_fd_bounded`（`clipboard_io.rs`）→ 消除 `scene` 剪贴板写管道阻塞风险；
   - `ShmSurfaceState`（`surface.rs`）→ 收敛 `scene` 6 个 LayerShell 表面的 `SlotPool` + `WpViewport` + `WpFractionalScaleV1` 样板，并引入多缓冲增量 damage；
   - 独立 `zbus::Connection` 的 Portal `Settings` 监听（透传原始 `ColorScheme` 给调用方决定 `NoPreference` 默认值）。
2. 明确**不合并**：`WaylandRuntime` 事件循环所有权、`ksni` 业务菜单、`skypath-core` 多屏流匹配、`GlobalShortcuts`、`fast_capture`、`record`/`scroll`/`annotate`/`vision`。
