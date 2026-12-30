# 星语输入法 · XingYu IME

**面向中·英·日三语专业人士的跨平台原生输入法 — 商业级离线语言模型、100% 本地自我进化、系统级移动端体验、零广告零遥测**  
*Native Cross-Platform Trilingual (CN / EN / JP) IME powered by a unified Rust offline core — free & open source (Apache-2.0) on Windows, macOS, and Android, and one-time purchase on Apple App Store for iPhone & iPad.*

[![Website](https://img.shields.io/badge/Website-swy2018.github.io%2FXingYuIME-1D57D8.svg)](https://swy2018.github.io/XingYuIME/)
[![Releases](https://img.shields.io/github/v/release/swy2018/XingYuIME?color=2563EB)](https://github.com/swy2018/XingYuIME/releases)
[![App Store](https://img.shields.io/badge/iOS%20%2F%20iPadOS-App%20Store%20(%240.99)-0D9488.svg)](https://apps.apple.com/app/id6853008420)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-2563EB.svg)](LICENSE)

> **官方网站**：[https://swy2018.github.io/XingYuIME/](https://swy2018.github.io/XingYuIME/)（中 / EN / 日本語三语官网、13 套皮肤桌面与移动端实时预览、全平台官方下载）  
> **分发说明**：Windows / macOS / Android 客户端及 Rust 核心引擎永久**免费开源（Apache-2.0）**；**iPhone / iPad 版请前往 [Apple App Store](https://apps.apple.com/app/id6853008420) 下载**（$0.99 一次性买断，无广告、无订阅、无遥测；iOS 客户端源码不随本公开仓库托管）。

<p align="center">
  <img src="docs/assets/hero-showcase-v120.webp" alt="星语输入法五端产品全景：桌面端双输入框中英混排预览与移动端系统级原生单行候选键盘" width="100%">
</p>

---

## ✨ 产品设计理念

**星语输入法**用一套统一的 Rust 离线引擎贯通 Windows、macOS、Android、iPhone 与 iPad，彻底去除广告、弹窗与云端行为采集：桌面端专注**成熟商业级离线精准度、自由快捷键与高性能原生体验**，移动端遵循**系统级原生单行交互规范**，为高频切换中文（简/台繁）、技术英文与专业日语的工程师、研究者与创作者提供静谧、稳定、开箱即用的日常输入工具。

<p align="center">
  <img src="docs/assets/showcase-features-v120.webp" alt="星语输入法三大核心架构：移动端上下文联想与无框无限滚动展开、44万+ 离线词库与本地自我进化引擎、按需私有 AI 与本地隐私脱敏" width="100%">
</p>

### 核心能力一览

| 维度 | 核心能力 |
|---|---|
| **44 万+ 商用级离线语言模型** | 零拷贝内存映射开源语言包（**44 万+ 合规中文词条 · 107 万+ 统计 N-gram · 4.2 万英文与技术品牌词 · 4 万语境联想触发**），全拼与八大双拼方案全面支持尾声母整句、中英混排、中文数词量词、网址邮箱直通，离线解码亚毫秒响应。 |
| **100% 本地离线自我进化引擎** | 日常打字自动合成个人常用新短语，退格重打自动降权纠错，结合 30 天衰减与分应用领域亲和度持续贴合表达习惯；内置严格纯中文隐私清洗器，**自动拒存密码、API Key、数字串、邮箱与链接**；四端设置中心均提供可视化统计、单条精准遗忘与一键清空。 |
| **专业语言与高效辅助模式** | 内置**中文人名模式**（`Ctrl+Shift+R`）、**偏旁拆字反查**（`Shift+U`）、**V 模式**大写金额与算式、**颜文字面板**（`Ctrl+Shift+E`）；一键切换**台湾正体**（`Ctrl+Shift+F`）、**专业日语输入**（`Ctrl+Shift+J`，支持复合罗马音分词、小假名与 `F6–F10` 假名/全半角英数转换）及**欧洲变音字母**（`Ctrl+Shift+'`）。 |
| **桌面原生工程打磨与自由改键** | 桌面端保留双输入框实时预览与全端自定义快捷键。Windows 采用**永久 Shim + 版本化热更新核心**架构（升级后运行中的旧窗口无需重启即自动切换新版），高负载下稳定不丢键并支持右键任务栏图标直达完整设置；macOS 配备原生双态菜单栏模板图标、异步合并渲染候选窗、紧凑内存扩展词库与 Apple 公证一键安装 DMG。 |
| **系统级移动端统一体验** | Android、iPhone 与 iPad 共享一致的系统级单行顶栏交互：空框清爽预测、有前文结合本地语境智能联想；展开面板采用无框单行发丝线无限滚动（`词频 / 词组 / 单字` 切换）；底行快捷菜单、极简矢量 `AI` 键、九宫格 / 26 键秒切与空格滑光标一应俱全。 |
| **按需私有 AI 混输与安全迁移** | 默认关闭，日常打字绝不联网；显式按下 `Tab` 或移动端 `AI` 键即可直连自建网关、OpenAI 兼容接口或本地 Ollama，离机前自动脱敏密钥、手机号、身份证与银行卡号。全平台支持标准 **JSON 个人备份一键导出/导入**（自动剥离本机密钥）。 |
| **端侧隐私边界与 18 套开源专业词库** | 全端密码框与安全控件自动旁路，含令牌链接与邮箱永不写入词库；桌面与 Android 100% 纯本地离线，iOS / iPadOS 默认提供 Apple 原生 iCloud 键值同步（无需星语账号，随时可关）。内置 **18 套商业合规开源专业词库**（CC-BY-4.0 / Unlicense / MIT）按需装卸，并支持五端导入标准开源词表（`.dict.yaml` / `.txt` / `.tsv`）。 |

### 🖥️ 星语设置中心 · XingYu Studio 实机界面

| 13 套主题与候选窗 1:1 实时预览 | 本地自进化词库管理与 18 套专业开源词库 |
|---|---|
| ![星语设置中心外观与主题](docs/assets/studio-appearance.webp) | ![星语设置中心词库与自进化管理](docs/assets/studio-dict.webp) |

---

## 📱 五端架构与分发矩阵

| 平台 | 实现路径 | 核心技术 | 分发形态 |
|---|---|---|---|
| **Windows (x64 + x86)** | [`platforms/windows/`](platforms/windows/) + [`apps/xingyu-studio/`](apps/xingyu-studio/) | 原生 C++ TSF（热更新 Shim + Core 双架构）+ Direct2D/DirectComposition + Rust Core + Tauri 2 设置中心 | GitHub Releases 免费（`.exe` / `.zip`） |
| **Android (API 26–36)** | [`platforms/android/`](platforms/android/) | Rust `arm64-v8a` JNI（16KB ELF 页对齐）+ 原生 Kotlin `InputMethodService` + Material 设置中心 | GitHub Releases 免费（官方持久签名 `.apk`） |
| **macOS Universal2 (13+)** | [`platforms/apple/macOS/`](platforms/apple/macOS/) | Swift 原生 `IMKInputController` + 异步合并渲染 `NSPanel` + SwiftUI 设置中心（`arm64` + `x86_64`） | GitHub Releases 免费（Apple 公证 `.dmg` / `.zip`） |
| **iPhone & iPad (16+)** | App Store 独立买断版（闭源维护） | SwiftUI 宿主 App + `UIInputViewController`（与 Android 统一系统级体验 + Apple 原生 iCloud 同步） | [Apple App Store](https://apps.apple.com/app/id6853008420)（$0.99 一次性买断） |
| **自托管同步参考实现** | [`server/xingyu-sync-server/`](server/xingyu-sync-server/) | Rust Axum + SQLite WAL + Argon2id + CRDT 无冲突合并（桌面与 Android 默认纯本地不启用） | 免费开源（源码参考） |

---

## 🛠️ 本地构建指南

### 1. Rust 核心与同步服务（全平台通用）
```bash
cargo test --workspace
cargo build --workspace --release
```

### 2. Android APK（16KB 页对齐）
```bash
rustup target add aarch64-linux-android
RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384" cargo build -p xingyu-ffi --release --target aarch64-linux-android
cd platforms/android && gradle assembleDebug
```

### 3. macOS Universal2（在 macOS 上执行）
详见 [`platforms/apple/APP_STORE_CHECKLIST.md`](platforms/apple/APP_STORE_CHECKLIST.md)：
```bash
./platforms/apple/scripts/build_xcframework.sh macos
cd platforms/apple && xcodegen generate
xcodebuild -project XingYuIME.xcodeproj -scheme XingYuIME_macOS -configuration Release build
```

### 4. Windows TSF (x64 + x86)、Studio 设置中心与 Inno Setup 正式安装包
```powershell
cargo build -p xingyu-ffi --release
cmake -S platforms/windows -B platforms/windows/build -A x64 && cmake --build platforms/windows/build --config Release
cmake -S platforms/windows -B platforms/windows/build_x86 -A Win32 && cmake --build platforms/windows/build_x86 --config Release --target XingYuTSF XingYuTSFCore
cd apps/xingyu-studio && pnpm install --frozen-lockfile && pnpm tauri build --no-bundle
cd ../..
pwsh -NoProfile -ExecutionPolicy Bypass -File platforms/windows/installer/build_installer.ps1 -Version 1.2.0
```

---

## 🔒 隐私、安全与开源协议

- **隐私政策**：见 [`PRIVACY.md`](PRIVACY.md)（零遥测、零广告、纯中文本地自我进化脱敏、密码框与网址令牌自动隔离）。
- **安全说明**：见 [`SECURITY.md`](SECURITY.md)。
- **开源协议**：本仓库中的 Rust 核心引擎、Windows / macOS / Android 客户端及自托管同步参考实现以 **[Apache License 2.0](LICENSE)** 免费开源；iOS / iPadOS 版为 Apple App Store 独立买断版。第三方开源组件与 CC-BY-4.0 基础词库归属详见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)。
