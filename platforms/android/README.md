# 星语输入法 · Android 客户端（Phase 2）

## 架构
- **共享核心**：通过 `cargo ndk -t arm64-v8a build --release -p xingyu-ffi` 将 `core/xingyu-core` 编译为 `libxingyu_ffi.so`，零重复业务逻辑。
- **输入法服务**：Kotlin `InputMethodService`（9 键 / 26 键小鹤双拼与音形，候选词长按弹出 `📌置顶 / 🗑️删词 / 移位` 悬浮菜单，异步 AI 混输按钮）。
- **设置与用户中心**：共用 `apps/xingyu-studio`（Tauri 2 Mobile），与桌面端共享同一套搜狗全功能属性设置、外观工坊、自定义短语与 `/v1/auth/*` + `/v1/sync/exchange` 同步协议。

> 本机已预装 `aarch64-linux-android` Rust 目标与 Android SDK，可在 Phase 1 验收后直接开始构建真机 APK。
