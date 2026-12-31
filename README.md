# 星语输入法 · XingYu IME

**一套纯 Rust 离线核心贯通五端的跨平台原生输入法 — 11.17 MB 纯 Rust INT8 双向神经重排、零账号五端 E2EE 双向同步、100% 本地自我进化、桌面商业级精度 × 移动系统级手感，零广告零遥测**  
*Native Cross-Platform Trilingual (CN / EN / JP) IME powered by one unified pure-Rust offline engine — free & open source (Apache-2.0) on Windows, macOS, and Android, and one-time purchase on Apple App Store for iPhone & iPad. Created by Wanyan Su.*

[![Website](https://img.shields.io/badge/Website-swy2018.github.io%2FXingYuIME-1C4ED8.svg)](https://swy2018.github.io/XingYuIME/)
[![Releases](https://img.shields.io/github/v/release/swy2018/XingYuIME?color=1C4ED8)](https://github.com/swy2018/XingYuIME/releases)
[![App Store](https://img.shields.io/badge/iOS%20%2F%20iPadOS-App%20Store%20(%240.99)-0F766E.svg)](https://apps.apple.com/app/id6853008420)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-11151D.svg)](LICENSE)

> **官方网站**：[https://swy2018.github.io/XingYuIME/](https://swy2018.github.io/XingYuIME/)（中 / EN / 日本語三语官网、交互式实况试打、13 套原生皮肤实时切换、全场景零泄漏实测表与官方下载）  
> **分发说明**：Windows / macOS / Android 客户端与纯 Rust 核心引擎永久**免费开源（Apache-2.0）**；**iPhone / iPad 版请前往 [Apple App Store](https://apps.apple.com/app/id6853008420) 下载**（\$0.99 一次性买断，无广告、无订阅、无遥测；iOS 客户端源码不随本公开仓库托管）。

<p align="center">
  <img src="docs/assets/banner-hero-v121.webp" alt="星语输入法五端产品全景：桌面端双输入框实时预览与移动端系统级单行交互及动态 26 键触控热区" width="100%">
</p>

---

## 零泄漏实测对比（100% 纯离线 · 无云端联想）

端侧神经重排模型在训练阶段**严格过滤评估集全部 3-gram 重叠**（拦截 `5,962,140` 条评估重叠与 `5,728` 条增强碰撞，SHA-256 锁定评估集清单，句子级与窗口级双重互斥划分）。以下全部结果均来自相同输入串的逐条配对实测，星语全程 100% 离线运行：

<p align="center">
  <img src="docs/assets/chart-benchmarks-v121.webp" alt="星语输入法零泄漏同源实测对比图：VS 某市占率最高输入法与 VS 系统原生输入法各场景准确率及本地自我进化指标" width="100%">
</p>

### 1. 综合指标总览

| 对照基线 | 评测样本量 | 星语 Top-1（纯离线） | 基线 Top-1 | Top-1 差值 | 逐字准确率（星语 vs 基线） | 单方独胜比（Wins） |
|---|---:|---:|---:|---:|---:|---:|
| **VS 某市占率最高输入法**（桌面同源） | `9,350` | **78.28%**（Top-9 `83.52%`） | `70.96%` | **`+7.32%`** | **90.32%** vs `86.63%`（`+3.69%`） | **1,123 : 439**（**2.56×**） |
| **VS 系统原生输入法**（移动同源） | `265` | **64.53%**（Top-9 `71.70%`） | `36.98%` | **`+27.55%`** | **78.51%** vs `56.43%`（`+22.08%`） | **85 : 12**（**7.08×**） |

### 2. 全场景 12 类细分表现（VS 某市占率最高输入法 · `n = 9,350`）

| 场景分类 | 样本数 | 星语 Top-1（纯离线） | 基线 Top-1 | 差值 | 逐字准确率（星语 vs 基线） |
|---|---:|---:|---:|---:|---:|
| 网址直通（URL） | `149` | **100.00%** | `77.18%` | **`+22.82%`** | `100.00%` vs `93.25%` |
| 中文数词与量词 | `432` | **98.84%** | `65.28%` | **`+33.56%`** | `99.28%` vs `84.53%` |
| 邮箱自动识别 | `160` | **98.75%** | `47.50%` | **`+51.25%`** | `99.32%` vs `84.44%` |
| 缩略与尾声母整句 | `600` | **95.83%** | `86.33%` | **`+9.50%`** | `96.25%` vs `92.60%` |
| 高频常用词组 | `3,348` | **94.59%** | `87.28%` | **`+7.31%`** | `95.93%` vs `90.29%` |
| 中英混排与品牌词 | `602` | **88.54%** | `63.95%` | **`+24.59%`** | `97.72%` vs `89.12%` |
| 标点与符号混输 | `482` | **78.01%** | `77.18%` | **`+0.83%`** | `95.98%` vs `96.24%` |
| 技术字面量与术语 | `39` | **76.92%** | `20.51%` | **`+56.41%`** | `90.13%` vs `68.85%` |
| 日常口语短句（纯离线） | `1,679` | `65.40%` | `66.23%` | `-0.83%` | `79.24%` vs `79.52%` |
| 日常口语中句（纯离线） | `805` | `51.55%` | `51.80%` | `-0.25%` | `86.87%` vs `87.24%` |
| 专名实体（基础离线包） | `485` | `45.36%`（Top-9 `61.65%`） | `51.55%` | `-6.19%` | `63.98%` vs `66.93%` |
| 日常口语长句（纯离线） | `569` | `30.05%` | `31.28%` | `-1.23%` | `86.55%` vs `86.58%` |

> **本地自我进化与资源占用实测**：OOV 新词连续习惯记忆 **`70.0% → 100.0%`**（`20/20`）；退格重打自动纠错 **`0.0% → 80.0%`**（`8/10`）；密码、API Key、凭据赋值、手机号、银行卡、邮箱与链接 **`0 泄露`**；离线核心基础常驻内存 **`4.91 MB RSS`**。冷门专名实体可通过内置 **23 套商业合规开源百科/人名/地名/学科词库**按需进一步扩展。

---

## 三大核心工程支柱

<p align="center">
  <img src="docs/assets/arch-three-pillars-v121.webp" alt="星语输入法三大核心支柱架构：纯 Rust INT8 双向神经重排、零账号五端 E2EE 双向同步、双端分规范原生工程与动态 26 键触控热区" width="100%">
</p>

| 工程支柱 | 核心实现与能力边界 |
|---|---|
| **01 · 纯 Rust INT8 双向神经重排与本地自我进化** | 零拷贝内存映射开源语言包（**44 万+ 中文词条 · 107 万+ N-gram · 4.2 万英文与品牌词**）之上叠加 **11.17 MB 纯 Rust INT8 双向 SwiGLU 神经重排器（`XYNR v1`，`11.35M` 参数，自归一化直算无需 Softmax，覆盖完整候选长度，零 Python/外部 SDK 依赖）**。本地自我进化自动学习新短语与退格纠错，内置严格隐私过滤，五端支持单条精准遗忘与一键清空。 |
| **02 · 零账号五端 E2EE 双向同步与隐私隔离** | 无需注册任何官方账号，默认完全关闭，开启后手动触发 **Argon2id + AES-256-GCM** 端侧加密双向同步：支持**本地同步文件夹**（OneDrive / iCloud Drive / Syncthing）、**WebDAV**（坚果云 / Nextcloud，含凭据强制 HTTPS）与**局域网节点**（HMAC 质询）；iPhone / iPad 同时支持 **Apple 原生 iCloud KVS**。三类数据独立开关、CRDT 无冲突合并与删词墓碑不复活；AI 密钥、同步口令与密码框永不离机。 |
| **03 · 双端分规范原生工程与动态 26 键热区** | **桌面端（Windows & macOS）**保留双输入框预览、`[ / ]` 以词定字、自定义快捷键、Windows 永久 Shim 热更新（旧窗口免重启升级）、macOS Universal2 双态模板菜单栏图标与 Shift 切中英。**移动端（Android 16KB & iOS/iPadOS）**严格遵循系统级单行交互、上下文多词预测、无框单行发丝线无限展开、九宫格 T9 / 26 键秒切、极简矢量 `AI` 键及 **`< 0.05 ms` 动态 26 键隐形触控热区自适应**。 |
| **专业三语、23 套开源词库与按需私有 AI** | 一键切换**台湾正体**（`Ctrl+Shift+F`）、**专业日语**（`Ctrl+Shift+J`，支持复合罗马音与 `F6–F10`）、**人名模式**（`Ctrl+Shift+R`）、**偏旁拆字**（`Shift+U`）与**欧洲变音字母**。内置 **23 套开源专业/百科/实体词库**（CC-BY-4.0 / Unlicense / MIT）与五端 `.dict.yaml`/`.txt`/`.tsv` 导入。私有 AI 混输默认关闭，按 `Tab` 或移动端 `AI` 键触发，离机前自动 PII 脱敏。 |

### 星语设置中心 · XingYu Studio 实机界面

| 13 套主题与候选窗 1:1 实时预览 | 本地自进化词库管理与 23 套开源专业词库 |
|---|---|
| ![星语设置中心外观与主题](docs/assets/studio-appearance.webp) | ![星语设置中心词库与自进化管理](docs/assets/studio-dict.webp) |

---

## 五端架构与分发矩阵

| 平台 | 代码位置 | 核心技术栈 | 官方分发渠道 |
|---|---|---|---|
| **Windows (x64 + x86)** | [`platforms/windows/`](platforms/windows/) + [`apps/xingyu-studio/`](apps/xingyu-studio/) | 原生 C++ TSF（热更新 Shim + Core 双架构）+ Direct2D/DirectComposition + Rust Core + Tauri 2 设置中心 | [GitHub Releases](https://github.com/swy2018/XingYuIME/releases) 免费（`.exe` / `.zip` + SHA-256） |
| **macOS Universal2 (13+)** | [`platforms/apple/macOS/`](platforms/apple/macOS/) | Swift 原生 `IMKInputController` + 异步合并渲染 `NSPanel` + SwiftUI 设置中心（`arm64` + `x86_64`） | [GitHub Releases](https://github.com/swy2018/XingYuIME/releases) 免费（Apple 公证 `.dmg` / `.zip`） |
| **Android (API 26–36)** | [`platforms/android/`](platforms/android/) | Rust `arm64-v8a` JNI（Android 15/16 16KB 页对齐）+ 原生 Kotlin `InputMethodService` + Material 设置中心 | [GitHub Releases](https://github.com/swy2018/XingYuIME/releases) 免费（官方持久签名 `.apk` + SHA-256） |
| **iPhone & iPad (16+)** | App Store 独立买断版（闭源维护） | SwiftUI 宿主 App + `UIInputViewController`（系统级单行交互 + 动态热区 + Apple 原生 iCloud 与五端 E2EE） | [Apple App Store](https://apps.apple.com/app/id6853008420)（\$0.99 一次性买断） |
| **自托管同步参考实现** | [`server/xingyu-sync-server/`](server/xingyu-sync-server/) | Rust Axum + SQLite WAL + Argon2id + CRDT 无冲突合并（桌面与 Android 默认纯本地不启用） | 免费开源（源码参考） |

---

## 本地构建指南

### 1. Rust 核心引擎与全量单测
```bash
cargo test --workspace --locked
cargo test -p xingyu-core --no-default-features --locked
cargo build --workspace --release --locked
```

### 2. Android APK（16KB 页对齐）
```bash
rustup target add aarch64-linux-android
RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384" cargo build -p xingyu-ffi --release --target aarch64-linux-android --locked
cd platforms/android && gradle assembleDebug
```

### 3. macOS Universal2（在 macOS 上执行）
详见 [`platforms/apple/APP_STORE_CHECKLIST.md`](platforms/apple/APP_STORE_CHECKLIST.md)：
```bash
./platforms/apple/scripts/build_xcframework.sh macos
cd platforms/apple && xcodegen generate
xcodebuild -project XingYuIME.xcodeproj -scheme XingYuIME_macOS -configuration Release build
```

### 4. Windows TSF (x64 + x86)、Studio 设置中心与 Inno Setup 安装包
```powershell
cargo build -p xingyu-ffi --release --locked
cmake -S platforms/windows -B platforms/windows/build_x64 -A x64 && cmake --build platforms/windows/build_x64 --config Release
cmake -S platforms/windows -B platforms/windows/build_x86 -A Win32 && cmake --build platforms/windows/build_x86 --config Release --target XingYuTSF XingYuTSFCore
cd apps/xingyu-studio && pnpm install --frozen-lockfile && pnpm tauri build --no-bundle
cd ../..
pwsh -NoProfile -ExecutionPolicy Bypass -File platforms/windows/installer/build_installer.ps1 -Version 1.2.5
```

---

## 隐私、安全、署名与开源协议

- **作者署名**：`Copyright © 2026 Wanyan Su`（各客户端「关于」页支持按系统语言自适应展示工作室出品标识）。
- **隐私政策**：见 [`PRIVACY.md`](PRIVACY.md)（零遥测、零广告、纯中文脱敏本地自进化、密码框与凭据/网址令牌全端硬隔离）。
- **安全说明**：见 [`SECURITY.md`](SECURITY.md)。
- **开源协议**：本仓库中的纯 Rust 核心引擎、Windows / macOS / Android 客户端及同步参考实现以 **[Apache License 2.0](LICENSE)** 永久免费开源；iOS / iPadOS 版为 Apple App Store 独立买断版。全部第三方依赖与 CC-BY-4.0 / MIT / Unlicense 开源词库归属详见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)。
