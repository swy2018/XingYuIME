# 星语输入法 · XingYu IME

**面向中·英·日三语专业人士的商业级、零广告、零遥测跨平台五端输入法**  
*Commercial-Grade, Zero-Telemetry Trilingual (CN / EN / JP) IME for Windows, macOS, Android (Free & Open Source, Apache-2.0) and iPhone / iPad (Apple App Store).*

[![Website](https://img.shields.io/badge/Website-swy2018.github.io%2FXingYuIME-1D57D8.svg)](https://swy2018.github.io/XingYuIME/)
[![Releases](https://img.shields.io/github/v/release/swy2018/XingYuIME?color=2563EB)](https://github.com/swy2018/XingYuIME/releases)
[![App Store](https://img.shields.io/badge/iOS%20%2F%20iPadOS-App%20Store%20(%240.99)-0D9488.svg)](https://apps.apple.com/app/id6853008420)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-2563EB.svg)](LICENSE)

> **官方网站**：[https://swy2018.github.io/XingYuIME/](https://swy2018.github.io/XingYuIME/)（中 / EN / 日本語三语官网、13 套皮肤在线实时预览与全平台下载入口）
> **分发说明**：Windows / macOS / Android 客户端及 Rust 核心引擎永久**免费开源（Apache-2.0）**；**iPhone / iPad 版请直接前往 [Apple App Store](https://apps.apple.com/app/id6853008420) 下载**（$0.99 一次性买断，无广告、无订阅、无遥测；iOS 客户端源码不随本公开仓库托管）。

---

## ✨ 为什么选择星语输入法？

市面上商业输入法广告与遥测泛滥，而传统开源输入法门槛高、多端体验割裂。**星语输入法**对标主流商业输入法的完整功能与打字手感，砍掉一切广告、弹窗与数据上报，并针对 **中文（简/台繁）+ 英文 + 日语** 高频切换的科研、开发与职场专业人士深度打磨——**装完即用，五端体验一致**。

### 核心特性一览

| 维度 | 商业级特性 |
|---|---|
| **全拼、8 套双拼 & 离线整句引擎** | 内置 **Beam-3 Viterbi DP + 二元语言模型** 离线整句解码与**下一个词上下文联想预测**；默认即用**全拼**（支持 `rwkk → 让我看看` 超级简拼、11 组模糊音、`bir → 比如` 末字首字母）；一键切换 **小鹤 / 自然码 / 微软 / 智能 ABC / 紫光 / 拼音加加 / 国标等全 8 套双拼**，Windows 端通过 Prism 缓存实现 **<100ms 方案秒切**。 |
| **中·英·日三语无缝切换 & 专业日语** | `Shift` 轻触秒切中/英、`Caps Lock` 直输英文、`Ctrl+Shift+F` 切换**台湾繁体 (`繁`)**、`Ctrl+Shift+J` 切换**专业日语输入法 (`あ`)**（支持长复合罗马音如 `hoshinoerika → 星野絵里香`、`la`/`lla`/`xa` 小假名、外来语扩展罗马音，以及 **`F6–F10` 平假/片假/半角片假/全角英数/半角英数一键转换**）；`Ctrl+Shift+'` 或移动端长按元音快速输入**欧洲变音字母** (`é à ü ñ ç ß`)。 |
| **移动端旗舰手感（Android / iOS / iPadOS）** | 原生**中文九宫格（T9）与 26 键一键切换**（含左侧拼音分词条与退格自动解锁）、**下一个词上下文联想栏**、**空格键左右滑动移动光标**、英文三态 Shift / 大写锁定 / **句首自动大写** / **双击空格自动句号**、顶行长按输入 `1–0` 数字与完整符号/希腊/数学/Emoji 面板、**竖屏单手模式**、三档键盘高度、加速长按退格与按键气泡预览。 |
| **按需 AI 三语混输** | 平时打字 100% 离线零干扰；遇到长句中英日混输（如 `womingtianzai zemi youge presentation yaozuo → 我明天在ゼミ有个presentation要做`），按 `Tab` 或点 `✨AI` 即可调用您自托管的兼容星语转换协议（`POST /v1/convert`）的本机/NAS 推理网关异步给出精准候选。 |
| **高效率输入细节** | `[` `]` **以词定字**、鼠标悬停/移动端长按候选词**置顶 / 前移 / 后移 / 删词隐藏**、数字后智能半角标点 (`3.14` / `12:30`)、成对符号补全、希腊/数学/箭头符号 (`aerfa → α`, `qiuhe → ∑`, `sanjiaoxing → △`, `dui → ✅/√`)、技术品牌自动大小写 (`macbookpro → MacBook Pro`)、Emoji 候选。 |
| **五端原生体验 & 13 套皮肤** | 全端默认遵循**各操作系统原生默认字体**（Windows 微软雅黑 UI / Apple SF+苹方 / Android Roboto+Noto CJK），内置 **13 套浅色/暗夜/渐变/高对比主题** 并支持深度自定义。 |
| **纯本地离线隐私 & 18 套开源词库** | Windows 端原生 UI-Less TSF (x64 + x86) + Direct2D/DirectComposition 渲染，全屏/无边框游戏自动隐藏状态栏且保持中文输入；全端密码框强制旁路隔离；**Windows / macOS / Android 100% 纯本地离线存储，无需注册登录**；**iPhone / iPad 在已登录系统 Apple 账户（iCloud）时默认启用 Apple 原生 iCloud 键值同步**（范围包括输入设置、外观、置顶/删词偏好、**自定义短语的缩写与正文**及本地词频，不含 AI 配置与密钥；无需注册星语账号，可在宿主 App 或系统 iCloud 设置中按项或全局关闭，详见 [`PRIVACY.md`](PRIVACY.md)）；内置 **18 套商业合规开源专业词库**（万象 7 套 CC-BY-4.0 / 维基百科、维基词典、网络流行语 Unlicense / 清华 THUOCL 8 套 MIT）按需自选下载安装，并支持**全五端导入本地自定义 `.dict.yaml` / `.txt` / `.tsv` 词库**（如雾凇/白霜等，纯词表自动标注拼音）。 |

---

## 📱 五端架构与支持矩阵

| 平台 | 实现路径 | 核心技术 | 分发形态 |
|---|---|---|---|
| **Windows (x64 + x86)** | [`platforms/windows/`](platforms/windows/) + [`apps/xingyu-studio/`](apps/xingyu-studio/) | 原生 C++ TSF + Direct2D/DirectComposition + Rust Core + Tauri 2 设置中心 | GitHub Releases 免费（`.exe` / `.zip`） |
| **Android (API 26–36)** | [`platforms/android/`](platforms/android/) | Rust `arm64-v8a` JNI（**16KB ELF 页对齐**）+ 原生 Kotlin `InputMethodService`（含九宫格/26键/联想预测/空格滑光标/单手模式）+ Material 设置中心 | GitHub Releases 免费（`.apk`） |
| **macOS Universal2 (Intel + Apple Silicon)** | [`platforms/apple/macOS/`](platforms/apple/macOS/) | Swift 原生 `IMKInputController` + 悬浮 `NSPanel` + SwiftUI 设置中心（`arm64` + `x86_64`，纯本地离线） | GitHub Releases 免费（公证 `.zip`） |
| **iPhone & iPad (iOS / iPadOS 16+)** | App Store 独立商业版（闭源维护） | SwiftUI 宿主 App + `UIInputViewController`（九宫格/26键/联想预测/空格滑光标/iPad 宽屏 + Apple 原生 iCloud 同步，需登录系统 Apple 账户、无需星语账号） | [Apple App Store](https://apps.apple.com/app/id6853008420)（$0.99 一次性买断） |
| **可选开源同步服务参考实现** | [`server/xingyu-sync-server/`](server/xingyu-sync-server/) | Rust Axum + SQLite WAL + Argon2id + CRDT 无冲突合并（桌面与 Android 端默认纯本地离线不启用） | 免费开源（源码参考） |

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

### 3. macOS Universal2（在 macOS 上执行）
详见 [`platforms/apple/APP_STORE_CHECKLIST.md`](platforms/apple/APP_STORE_CHECKLIST.md)：
```bash
./platforms/apple/scripts/build_xcframework.sh macos
cd platforms/apple && xcodegen generate
xcodebuild -project XingYuIME.xcodeproj -scheme XingYuIME_macOS -configuration Release build
```
> iPhone / iPad 客户端请直接前往 [Apple App Store](https://apps.apple.com/app/id6853008420) 下载使用。

### 4. Windows TSF (x64 + x86)、Studio 设置中心与 Inno Setup 正式安装包
```powershell
cargo build -p xingyu-ffi --release
cmake -S platforms/windows -B platforms/windows/build -A x64 && cmake --build platforms/windows/build --config Release
cmake -S platforms/windows -B platforms/windows/build_x86 -A Win32 && cmake --build platforms/windows/build_x86 --config Release --target XingYuTSF
cd apps/xingyu-studio && pnpm install --frozen-lockfile && pnpm tauri build --no-bundle
cd ../..
# 打包单文件商业级 Inno Setup 安装程序 (XingYuIME-1.1.3-Setup-x64.exe + .sha256)
pwsh -NoProfile -ExecutionPolicy Bypass -File platforms/windows/installer/build_installer.ps1 -Version 1.1.3
```

---

## 🔒 隐私、安全与开源协议

- **隐私政策**：见 [`PRIVACY.md`](PRIVACY.md)（零遥测、零广告、密码框自动隔离、桌面与 Android 纯本地离线存储、iPhone/iPad 原生 Apple iCloud 键值同步〔需登录系统 Apple 账户、无需星语账号〕）。
- **安全说明**：见 [`SECURITY.md`](SECURITY.md)。
- **开源协议**：本仓库中的 Rust 核心引擎、Windows / macOS / Android 客户端及自托管云同步服务端以 **[Apache License 2.0](LICENSE)** 免费开源；iOS / iPadOS 版为 Apple App Store 独立买断版（源码不随公开仓库分发）。第三方开源组件与 CC-BY-4.0 基础词库归属详见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)。
