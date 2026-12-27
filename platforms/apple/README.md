# 星语输入法 · macOS / iOS / iPadOS 客户端（Phase 3）

## 架构
- **共享核心**：通过 `cargo build --target aarch64-apple-darwin` / `aarch64-apple-ios` 打包统一 `XingYuCore.xcframework`，供 Swift 直接调用 `xingyu_core.h` C-ABI。
- **macOS**：原生 `IMKit` (`IMKInputController`) 轻量候选壳 + 共用 `apps/xingyu-studio`（Tauri 2 macOS）设置与用户中心。
- **iOS / iPadOS**：原生 `UIInputViewController` Keyboard Extension + App Group 共享词库/配置容器 + 共用 `apps/xingyu-studio`（Tauri 2 iOS）宿主应用，支持 iPad 硬件键盘快捷键。
- **构建方式**：由于 Apple 签名与 Xcode 编译需 macOS 环境，已配套 `.github/workflows/build-all.yml` 中的 `macos-latest` CI 流水线自动构建。
