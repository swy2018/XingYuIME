# 星语输入法 · XingYu IME

**面向中·英·日三语专业人士的成熟商业级词库、系统级移动端体验、零广告零遥测跨平台五端输入法**  
*Commercial-Grade Lexicon & System-Grade Mobile UX, Zero-Telemetry Trilingual (CN / EN / JP) IME for Windows, macOS, Android (Free & Open Source, Apache-2.0) and iPhone / iPad (Apple App Store).*

[![Website](https://img.shields.io/badge/Website-swy2018.github.io%2FXingYuIME-1D57D8.svg)](https://swy2018.github.io/XingYuIME/)
[![Releases](https://img.shields.io/github/v/release/swy2018/XingYuIME?color=2563EB)](https://github.com/swy2018/XingYuIME/releases)
[![App Store](https://img.shields.io/badge/iOS%20%2F%20iPadOS-App%20Store%20(%240.99)-0D9488.svg)](https://apps.apple.com/app/id6853008420)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-2563EB.svg)](LICENSE)

> **官方网站**：[https://swy2018.github.io/XingYuIME/](https://swy2018.github.io/XingYuIME/)（中 / EN / 日本語三语官网、13 套皮肤桌面与移动端实时在线预览、全平台下载入口）  
> **分发说明**：Windows / macOS / Android 客户端及 Rust 核心引擎永久**免费开源（Apache-2.0）**；**iPhone / iPad 版请直接前往 [Apple App Store](https://apps.apple.com/app/id6853008420) 下载**（$0.99 一次性买断，无广告、无订阅、无遥测；iOS 客户端源码不随本公开仓库托管）。

<p align="center">
  <img src="docs/assets/hero-showcase-v120.webp" alt="星语输入法 v1.2.0 五端全景预览：44 万+ 成熟商业级离线词库与 107 万+ N-gram、本地零遥测自我进化、Windows 热更新内核、macOS 原生双态星/英图标、Android/iOS 系统级原生单行移动键盘" width="100%">
</p>

---

## ✨ 为什么选择星语输入法？

市面上商业输入法广告与遥测泛滥，而传统开源输入法门槛高、多端体验割裂。**星语输入法**桌面端（Windows / macOS）提供**成熟商业级离线词库与高效桌面打字体验**，移动端（Android / iPhone / iPad）提供**系统级原生键盘体验**，砍掉一切广告、弹窗与数据上报，并针对 **中文（简/台繁）+ 英文 + 日语** 高频切换的科研、开发与职场专业人士深度打磨——**装完即用，桌面与移动各自做到极致**。

<p align="center">
  <img src="docs/assets/showcase-features-v120.webp" alt="星语输入法 v1.2.0 核心进阶能力：44 万+ 离线词库与 107 万+ N-gram、100% 本地离线自我进化引擎、系统级原生无限滚动移动键盘、多后端私有 AI 与跨端迁移" width="100%">
</p>

### 核心特性一览

| 维度 | 核心特性 |
|---|---|
| **成熟商业级离线语言包 & 全拼 / 8 套双拼** | 内置零拷贝 `XYLM` 语言包（**44 万+ 合规开源中文词条 + 107 万+ 统计 N-gram 模型 + 4.2 万英文与品牌词 + 4 万上下文联想触发**），混合中英 Viterbi 整句引擎与紧凑 Arena 扩展词库让全拼与 8 套双拼在长短句、中文数字量词（`三百二十`、`八点半`）、中英混排（`买了台Mac和iPad`、`RTX5080`）与网址邮箱直通上均有亚毫秒级精准表现。 |
| **100% 本地离线自我进化引擎（四端透明可控）** | 自然打字自动合成个人常用新短语、退格重打自动降权纠错，配合 30 天衰减与分应用领域亲和度，越打越懂你；内置严格纯中文隐私清洗器，**自动拒存一切密码、API Key、手机号、邮箱与网址**，体积硬控在 `512 KiB` 内；四端设置中心均提供实时统计查看、单条遗忘与一键清空，零云端按键上报。 |
| **人名模式 (`Ctrl+Shift+R`) · `Shift+U` 拆字 · `V 模式` · 颜文字** | 内置**智能中文人名模式**（`Ctrl+Shift+R`，百家姓 + 常用名专精解码，如 `liwei → 李伟 / 李威 / 李薇`）、**`Shift+U` 偏旁拆字 / 五笔反查**（`Umumu → 林 [木·木]`）、全拼空闲 **`V 模式`**（中文数字/人民币大写/日期/四则算式）与 `Ctrl+Shift+E` 颜文字面板。 |
| **桌面双输入框同步 & 移动端系统级原生单行顶栏** | **Windows 与 macOS 桌面端**保留应用输入框 + 悬浮候选栏同步双框显示、滚轮翻页与游戏/终端 `non_inline_apps` 非内嵌保护；**Android / iOS / iPadOS 移动端**遵循统一系统级原生键盘规范——待上屏字母仅显示在应用输入框内，顶栏恒定单行 `44dp/44pt` 无双框清爽布局。 |
| **系统级原生移动键盘体验（Android / iOS / iPadOS 1:1 统一）** | 默认空闲顶栏展示**上下文多词无框联想预测**（结合前文语境，如「三区11号楼二」→ `楼 / 单元 / 号 / 层`）；展开面板为**单行发丝线无限滚动网格**（`词频 / 词组 / 单字` 顶部胶囊切换，无分页翻页、无卡片边框）；底行 **`⚙` 二级快捷菜单**，组词时无缝切换为极简几何矢量 **`AI`** 图标；空格键右下角内嵌淡灰方案角标，支持九宫格 T9 / 26 键秒切与空格滑光标。 |
| **中·英·日三语无缝切换 & 专业日语** | `Shift` 轻触秒切中/英、`Caps Lock` 直输英文、`Ctrl+Shift+F` 切换**台湾繁体 (`繁`)**、`Ctrl+Shift+J` 切换**专业日语输入法 (`あ`)**（支持长复合罗马音 `hoshinoerika → 星野絵里香`、`lla`/`xtsu` 小假名与 **`F6–F10` 平假/片假/半角片假/全半角英数一键转换**）；`Ctrl+Shift+'` 或移动端长按元音快速输入欧洲变音字母 (`é à ü ñ ç ß`)。 |
| **Windows 高负载零丢键 / 热更新内核 & macOS 极致跟手** | Windows 采用永久 Shim + 版本化热更新 Core DLL 双架构（升级后运行中的旧窗口无需重启即自动热切至新版内核），启用 `HIGH_PRIORITY_CLASS`、Win11 EcoQoS 豁免与单程 1-RTT 光标合包，支持**桌面全端自定义快捷键**与**右键任务栏「中」一键呼出完整设置菜单**；macOS 配备原生 **`22×16`「星 / 英」双态模板菜单栏图标**、异步合并渲染候选窗（单键热态低至 ~4 ms）、Caps Lock 独立大写锁定、Shift 切中英与 **Apple 公证一键安装 DMG**。 |
| **新一代多后端私有 AI 混输 & 跨端个人词库迁移** | 平时打字 100% 离线零干扰；遇到长句中英日混输，按 `Tab` 或点 `AI` 即可调用自托管星语 `/v1/convert`、OpenAI `/v1/chat/completions` 或本地 Ollama `/api/generate` / `/api/chat` 接口，一次返回 3–5 条 N-best 候选并内置本地 LRU 缓存与请求前敏感信息（密钥/手机号/身份证号/邮箱）自动脱敏。全平台内置标准 **JSON 个人词库/置顶/短语/设置一键导出与导入**（自动剥离本机 AI 密钥）。 |
| **隐私安全隔离 & 18 套合规开源词库** | 全端密码框自动旁路隔离，**输入含 `?token=` 等查询参数的网址或邮箱直通上屏且绝不写入词频与二元联想**；桌面与 Android **100% 纯本地离线存储**，iOS / iPadOS 默认通过 Apple 原生 iCloud 键值同步（无需星语账号，随时可关）；内置 **18 套商业合规开源专业词库**（万象 7 套 CC-BY-4.0 / 维基百科、维基词典、网络流行语 Unlicense / 清华 THUOCL 8 套 MIT）按需下载，并支持五端导入本地 `.dict.yaml` / `.txt` / `.tsv` 词库。 |

### 🖥️ 星语设置中心 · XingYu Studio 实机界面

| 13 套主题与候选窗 1:1 实时预览 | 18 套专业开源词库与本地自定义导入 |
|---|---|
| ![星语设置中心外观与主题](docs/assets/studio-appearance.webp) | ![星语设置中心词库管理](docs/assets/studio-dict.webp) |

---

## 📱 五端架构与支持矩阵

| 平台 | 实现路径 | 核心技术 | 分发形态 |
|---|---|---|---|
| **Windows (x64 + x86)** | [`platforms/windows/`](platforms/windows/) + [`apps/xingyu-studio/`](apps/xingyu-studio/) | 原生 C++ TSF + Direct2D/DirectComposition + 1-RTT 高优管道 + Rust Core + Tauri 2 设置中心 | GitHub Releases 免费（`.exe` / `.zip`） |
| **Android (API 26–36)** | [`platforms/android/`](platforms/android/) | Rust `arm64-v8a` JNI（**16KB ELF 页对齐**）+ 原生 Kotlin `InputMethodService`（系统级单行顶栏/发丝线无限滚动展开/`⚙` 快捷菜单/极简矢量 `AI`/九宫格/单手模式）+ Material 设置中心 | GitHub Releases 免费（持久签名 `.apk`） |
| **macOS Universal2 (Intel + Apple Silicon)** | [`platforms/apple/macOS/`](platforms/apple/macOS/) | Swift 原生 `IMKInputController` + 原生「星」模板菜单栏图标 + 悬浮 `NSPanel` + SwiftUI 设置中心（`arm64` + `x86_64`，纯本地离线） | GitHub Releases 免费（Apple 公证 `.dmg` / `.zip`） |
| **iPhone & iPad (iOS / iPadOS 16+)** | App Store 独立商业版（闭源维护） | SwiftUI 宿主 App + `UIInputViewController`（与 Android 1:1 统一系统级单行顶栏/发丝线无限滚动展开/`⚙` 快捷菜单/极简矢量 `AI`/九宫格/iPad 宽屏 + Apple 原生 iCloud 同步） | [Apple App Store](https://apps.apple.com/app/id6853008420)（$0.99 一次性买断） |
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
cmake -S platforms/windows -B platforms/windows/build_x86 -A Win32 && cmake --build platforms/windows/build_x86 --config Release --target XingYuTSF XingYuTSFCore
cd apps/xingyu-studio && pnpm install --frozen-lockfile && pnpm tauri build --no-bundle
cd ../..
# 打包单文件商业级 Inno Setup 安装程序 (XingYuIME-1.2.0-Setup-x64.exe + .sha256)
pwsh -NoProfile -ExecutionPolicy Bypass -File platforms/windows/installer/build_installer.ps1 -Version 1.2.0
```

---

## 🔒 隐私、安全与开源协议

- **隐私政策**：见 [`PRIVACY.md`](PRIVACY.md)（零遥测、零广告、密码框与网址令牌自动隔离、桌面与 Android 纯本地离线存储、iPhone/iPad 原生 Apple iCloud 键值同步〔需登录系统 Apple 账户、无需星语账号〕）。
- **安全说明**：见 [`SECURITY.md`](SECURITY.md)。
- **开源协议**：本仓库中的 Rust 核心引擎、Windows / macOS / Android 客户端及自托管云同步服务端以 **[Apache License 2.0](LICENSE)** 免费开源；iOS / iPadOS 版为 Apple App Store 独立买断版（源码不随公开仓库分发）。第三方开源组件与 CC-BY-4.0 基础词库归属详见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)。
