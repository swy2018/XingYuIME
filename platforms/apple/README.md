# 星语输入法 · Apple 平台（macOS Universal2）

## 架构与分发
- **共享核心**：通过 `./scripts/build_xcframework.sh macos` 编译 `XingYuCore.xcframework`（Universal2: `arm64` + `x86_64`），供 Swift 直接调用 `xingyu_core.h` C-ABI。
- **macOS (13+)**：原生 `InputMethodKit` (`IMKInputController`) + 无焦点抢占候选窗 (`NSPanel`) + SwiftUI 设置中心 + 内置 SHA-256 与 Apple Developer ID 签名公证校验自更新。以 Apache-2.0 协议在本仓库免费开源。
- **iPhone / iPad (iOS / iPadOS 16+)**：请直接前往 [Apple App Store](https://apps.apple.com/app/id6853008420) 下载使用（$0.99 一次性买断，无广告、无订阅、无遥测；iOS 客户端源码由维护者私有维护，不随公开仓库托管）。
- **构建指南**：详见 [`APP_STORE_CHECKLIST.md`](APP_STORE_CHECKLIST.md)。
