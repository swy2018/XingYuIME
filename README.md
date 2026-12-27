# 星语输入法 · XingYu IME

**面向中·英·日三语专业人士的商业级、零广告、零遥测、免费开源五端输入法**  
*Commercial-Grade, Zero-Telemetry, Open-Source Trilingual (CN / EN / JP) IME for Windows, macOS, Android, iOS & iPadOS.*

[![Website](https://img.shields.io/badge/Website-swy2018.github.io%2FXingYuIME-1D57D8.svg)](https://swy2018.github.io/XingYuIME/)
[![Releases](https://img.shields.io/github/v/release/swy2018/XingYuIME?color=2563EB)](https://github.com/swy2018/XingYuIME/releases)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-2563EB.svg)](LICENSE)

> **官方网站**：[https://swy2018.github.io/XingYuIME/](https://swy2018.github.io/XingYuIME/)（中 / EN / 日本語三语官网、13 套皮肤在线实时预览与五端直达下载）

---

## ✨ 为什么选择星语输入法？

市面上商业输入法广告与遥测泛滥，而传统开源输入法门槛高、多端体验割裂。**星语输入法**对标主流商业输入法的完整功能与打字手感，砍掉一切广告、弹窗与数据上报，并针对 **中文（简/台繁）+ 英文 + 日语** 高频切换的科研、开发与职场专业人士深度打磨——**装完即用，五端体验一致**。

### 核心特性一览

| 维度 | 商业级特性 |
|---|---|
| **全拼 & 8 套主流双拼** | 默认即用**全拼**（支持 `rwkk → 让我看看` 超级简拼、11 组模糊音、`bir → 比如` 末字首字母）；一键切换 **小鹤 / 自然码 / 搜狗 / 微软 / 智能 ABC / 紫光 / 拼音加加 / 国标** 全 8 套双拼，支持双拼预输入展开全拼提示 `[wo'shi]`，Windows 端通过 Prism 缓存实现 **<100ms 方案秒切**。 |
| **中·英·日三语无缝切换** | `Shift` 轻触秒切中/英、`Caps Lock` 直输英文、`Ctrl+Shift+F` 切换**台湾繁体 (`繁`)**、`Ctrl+Shift+J` 切换**完整日语输入法 (`あ`)**（支持 `la`/`lla`/`xa` 小假名、片假名、海量学术/科研/工程/敬语词库）、`Ctrl+Shift+'` 或移动端长按元音快速输入**欧洲变音字母** (`é à ü ñ ç ß`)。 |
| **按需 AI 三语混输** | 平时打字 100% 离线零干扰；遇到长句中英日混输（如 `womingtianzai zemi youge presentation yaozuo → 我明天在ゼミ有个presentation要做`），按 `Tab` 或点 `✨AI` 即可调用您自己的 NAS / Ollama / OpenAI 兼容模型异步给出精准候选。 |
| **搜狗级效率细节** | `[` `]` **以词定字**、鼠标悬停/移动端长按候选词**置顶 / 前移 / 后移 / 删词隐藏**（CRDT 无冲突跨端同步）、数字后智能半角标点 (`3.14` / `12:30`)、成对符号补全、希腊/数学/箭头符号 (`aerfa → α`, `qiuhe → ∑`, `sanjiaoxing → △`, `dui → ✅/√`)、技术品牌自动大小写 (`macbookpro → MacBook Pro`)、Emoji 与各国国旗 (`taiwan → 🇹🇼`, `riben → 🇯🇵`)。 |
| **五端原生体验 & 13 套皮肤** | 全端默认遵循**各操作系统原生默认字体**（Windows 微软雅黑 UI / Apple SF+苹方 / Android Roboto+Noto CJK），内置 **13 套浅色/暗夜/渐变/高对比主题** 并支持深度自定义与云同步。 |
| **游戏友好与零遥测隐私** | Windows 端原生 UI-Less TSF (x64 + x86) + Direct2D/DirectComposition 渲染，全屏/无边框游戏自动隐藏状态栏且保持中文输入；全端密码框强制旁路隔离；**个人词库未登录仅存本机、登录后仅本人账号私有同步，绝不共享给其他用户**；内置万象官方全部 **7 套专业扩展词库**（化学/医学/药品/物种/诗词/方言/台风，CC-BY-4.0）按需自选下载安装。 |

---

## 📱 五端架构与支持矩阵

| 平台 | 实现路径 | 核心技术 | 分发形态 |
|---|---|---|---|
| **Windows (x64 + x86)** | [`platforms/windows/`](platforms/windows/) + [`apps/xingyu-studio/`](apps/xingyu-studio/) | 原生 C++ TSF + Direct2D/DirectComposition + Rust Core + Tauri 2 设置中心 | Inno Setup `.exe` 安装程序 & 绿色 `.zip` |
| **Android (API 26–36)** | [`platforms/android/`](platforms/android/) | Rust `arm64-v8a` JNI（**16KB ELF 页对齐**）+ 原生 Kotlin `InputMethodService` + Material 设置中心 | GitHub Releases (`.apk`) |
| **macOS Universal2 (Intel + Apple Silicon)** | [`platforms/apple/macOS/`](platforms/apple/macOS/) | Swift 原生 `IMKInputController` + 悬浮 `NSPanel` + SwiftUI 设置中心（`arm64` + `x86_64`） | GitHub Releases (`.app`/`.dmg`) |
| **iPhone (iOS 16+)** | [`platforms/apple/iOS/`](platforms/apple/iOS/) | SwiftUI 宿主 App + `UIInputViewController`（无完全访问 100% 离线可用，<20MB 内存） | Apple App Store（免费） |
| **iPad (iPadOS 16+)** | [`platforms/apple/iOS/`](platforms/apple/iOS/) | iPad 专属全宽专业布局（独立数字行、`Tab ✨AI`、`[` `]` 以词定字、收起键盘键） | Apple App Store（免费） |
| **自托管云同步服务端** | [`server/xingyu-sync-server/`](server/xingyu-sync-server/) | Rust Axum + SQLite WAL + Argon2id + CRDT 无冲突合并 + `DELETE /v1/account/me` | Docker / 单二进制 |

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
# 配置 NDK clang 与 16KB 对齐链接参数后编译 libxingyu_ffi.so 到 platforms/android/app/src/main/jniLibs/arm64-v8a/
RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384" cargo build -p xingyu-ffi --release --target aarch64-linux-android
cd platforms/android && gradle assembleDebug
```

### 3. macOS Universal2 & iOS / iPadOS（在 macOS 上执行）
详见 [`platforms/apple/APP_STORE_CHECKLIST.md`](platforms/apple/APP_STORE_CHECKLIST.md)：
```bash
./platforms/apple/scripts/build_xcframework.sh all
cd platforms/apple && xcodegen generate
```

### 4. Windows TSF (x64 + x86)、Studio 设置中心与 Inno Setup 正式安装包
```powershell
cargo build -p xingyu-ffi --release
cmake -S platforms/windows -B platforms/windows/build -A x64 && cmake --build platforms/windows/build --config Release
cmake -S platforms/windows -B platforms/windows/build_x86 -A Win32 && cmake --build platforms/windows/build_x86 --config Release --target XingYuTSF
cd apps/xingyu-studio && pnpm install --frozen-lockfile && pnpm tauri build --no-bundle
# 打包单文件商业级 Inno Setup 安装程序 (XingYuIME-1.0.0-Setup-x64.exe + .sha256)
pwsh -NoProfile -ExecutionPolicy Bypass -File platforms/windows/installer/build_installer.ps1 -Version 1.0.0
```

---

## 🔒 隐私、安全与开源协议

- **隐私政策**：见 [`PRIVACY.md`](PRIVACY.md)（零遥测、零广告、密码框自动隔离、支持应用内一键永久注销账号）。
- **安全说明**：见 [`SECURITY.md`](SECURITY.md)。
- **开源协议**：本项目以 **[Apache License 2.0](LICENSE)** 免费开源；第三方开源组件与 CC-BY-4.0 基础词库归属详见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)。
