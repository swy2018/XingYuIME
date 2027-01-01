# 星语输入法 · XingYu IME

**新一代纯 Rust 从零自研 AI 多语言输入法 — 独立跨平台四端引擎路线（非第三方输入法框架换壳），一套纯 Rust 离线核心贯通 Windows / macOS / Android / iPhone & iPad，支持简繁中 / 英 / 日全功能混输，全语种实测全面领先竞品，零广告零遥测**  
*Next-Generation Multilingual AI IME built from scratch in pure Rust — one unified zero-copy offline engine powering Windows, macOS, Android, and iPhone & iPad with full Simplified/Traditional Chinese, Japanese (728k morphological + 12-key Flick + Bunsetsu), and Mobile English (120k 3-slot autocorrect). Free & open source (Apache-2.0) on Windows, macOS, and Android; one-time purchase on Apple App Store for iPhone & iPad. Created by Wanyan Su.*

[![Website](https://img.shields.io/badge/Website-swy2018.github.io%2FXingYuIME-1A56DB.svg)](https://swy2018.github.io/XingYuIME/)
[![Releases](https://img.shields.io/github/v/release/swy2018/XingYuIME?color=1A56DB)](https://github.com/swy2018/XingYuIME/releases)
[![App Store](https://img.shields.io/badge/iOS%20%2F%20iPadOS-App%20Store%20(%240.99)-0D7A64.svg)](https://apps.apple.com/app/id6853008420)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-0C172B.svg)](LICENSE)

> **架构路线声明**：星语输入法（XingYu IME）坚持**纯 Rust 从零自研跨平台四端引擎路线**（独立词典二进制格式、独立 Viterbi/N-Best 形态学解码器、独立 11.17 MB 纯 Rust INT8 双向神经重排器、独立零账号 E2EE 同步协议），并非基于第三方输入法框架的皮肤或配置方案。  
> **官方网站**：[https://swy2018.github.io/XingYuIME/](https://swy2018.github.io/XingYuIME/)（中 / EN / 日本語三语官网、在线交互试打含日语 12 键フリック与移动端英语三栏纠错、13 套原生主题预览与全语种实测榜单）  
> **分发说明**：Windows / macOS / Android 客户端与纯 Rust 核心引擎永久**免费开源（Apache-2.0）**；**iPhone / iPad 版请前往 [Apple App Store](https://apps.apple.com/app/id6853008420) 下载**（\$0.99 一次性买断，无广告、无订阅、无遥测；iOS 客户端源码不随本公开仓库托管）。

---

## 全语种严格零泄漏实测对比（100% 纯离线 · 全面领先竞品）

所有对比均来自相同输入串的逐条同源实测，星语全程 **100% 纯本地离线运行**（不依赖任何云端候选）。端侧 11.17 MB INT8 双向神经重排模型在训练前**严格过滤评估集全部 3-gram 重叠**（拦截 `5,962,140` 条评估重叠与 `5,728` 条增强碰撞，句子级与窗口级双重互斥划分）。

### 1. 中 / 日 / 英三大语种综合战绩总览

| 语种与对照基线 | 评测样本量 | 星语实测（纯离线） | 对照基线 | 领先幅度 | 核心速度 / 独胜比 |
|---|---:|---:|---:|---:|---|
| **中文桌面 · VS 某市占率最高输入法** | `9,350` | **78.28%**（Top-9 `83.52%`） | `70.96%` | **`+7.32%`** | 逐字 **90.32%** vs `86.63%` · 独胜 **2.56×**（1,123 : 439） |
| **中文移动 · VS 系统原生输入法** | `265` | **64.53%**（Top-9 `71.70%`） | `36.98%` | **`+27.55%`** | 逐字 **78.51%** vs `56.43%` · 独胜 **7.08×**（85 : 12） |
| **日语全句 · VS 系统原生日语输入法**（金标集） | `523` | **75.3%**（Top-3 `87.4%`） | `66.9%` | **`+8.4%`** | p50 **`0.11 ms`** vs `3.03 ms`（**27.5× 提速**） |
| **日语日常 · VS 系统原生日语输入法**（敬语/片假名/地名） | `88` | **87.5%**（Top-5 `96.6%`） | `75.0%` | **`+12.5%`** | 72.8 万词形态学 + 2672×2672 品词矩阵 |
| **移动英语纠错 · VS 系统原生英语键盘** | `128` | **99.2%**（127 / 128） | `96.1%` | **`+3.1%`** | p50 **`0.30 ms`** vs `2.05 ms`（**6.8× 提速**） |
| **移动英语缩略词与大小写 · VS 系统原生** | `39` | **100.0%**（39 / 39） | `87.2%` | **`+12.8%`** | 122 条有效词/技术词 **100.0% 零误改** · 语境预测 Top-3 **100%** |

### 2. 中文全场景 12 类细分表现（VS 某市占率最高输入法 · `n = 9,350`）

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

> **本地自我进化与资源占用实测**：OOV 新词连续习惯记忆 **`70.0% → 100.0%`**（`20/20`）；退格重打自动纠错 **`0.0% → 80.0%`**（`8/10`）；密码、API Key、凭据赋值、手机号、银行卡、邮箱与链接 **`0 泄露`**；零拷贝只读二进制语言包（`XYLM` / `XYJA` / `XYEN` / `XYNR`）映射至常量段，零脏堆内存膨胀，离线核心基础常驻 **`4.91 MB RSS`**。

---

## 四大核心自研引擎支柱

| 工程支柱 | 纯 Rust 从零自研能力边界 |
|---|---|
| **01 · 端侧 AI 神经重排 × 100% 本地自我进化** | 44 万+ 开源中文词条与 107 万+ 统计 N-gram 之上叠加 **11.17 MB 纯 Rust INT8 双向 SwiGLU 神经重排器（`XYNR v1`，`11.35M` 参数，零 Python/外部推理框架依赖）**。本地自我进化自动学习新短语与退格改错，严格隐私清洗器隔离密码与凭据；可选按需私有 AI 混输（默认关闭，按 `Tab` 或移动端 `AI` 键触发，离机前自动 PII 脱敏）。 |
| **02 · 全功能四端日语形态学引擎（72.8 万词）** | 编译开源形态学全词库（**728,656 词条 · 415,751 读音 · 2672×2672 词性转移矩阵 · 8,227 语境预测触发器 · 739 读音纠错**）为零拷贝 `XYJA` 包。**桌面端（Windows / macOS）**支持完整文节切分（`Space` 进入文节、`←/→` 切换文节、`Shift+←/→` 动态伸缩边界、`F6–F10` 全半角与原始罗马字转换，Direct2D 与 AppKit 原生高亮当前文节）；**移动端（Android / iOS）**配备真正原生 **12 キー・フリック入力（五瓣十字滑行、连按循环、`゛゜小` 浊音小假名循环）** 与一键切换罗马字全键盘。 |
| **03 · 全功能移动端英语内核（12 万词三栏）** | 仅在 Android / iOS 启用（桌面 Windows / macOS 保持纯直通无打扰）。零拷贝 `XYEN` 包内含 **120,000 英语词条、237k SymSpell 索引、72k 二元/三元语境搭配**。提供系统级三栏建议条（`"原文"` ｜ **智能主纠错** ｜ 次选补全）、QWERTY 物理键盘邻近加权纠错（99.2%）、缩略词自动补全（100%）、空格/标点纠错后**退格即时撤回**、智能尾空格、空闲三栏语境次词预测，以及密码/URL/邮箱/OTP 敏感栏硬隔离。 |
| **04 · 零账号四端 E2EE 同步 × 双端分规范工程** | 免注册官方账号，默认关闭，开启后通过 **Argon2id + AES-256-GCM** 经本地同步文件夹 / HTTPS WebDAV / 局域网双向同步，iPhone & iPad 同步支持 **Apple 原生 iCloud KVS**。桌面端提供双输入框预览、全套自定义快捷键、小键盘网址邮箱补全、Windows 永久 Shim 免重启热更新与 macOS Universal2；移动端提供系统级单行交互、`< 0.05 ms` 动态 26 键隐形热区、九宫格 T9 / 26 键秒切与 13 套精调主题。 |

---

## 四端架构与官方分发矩阵

| 平台 | 代码位置 | 核心技术栈 | 官方分发渠道 |
|---|---|---|---|
| **Windows (x64 + x86)** | [`platforms/windows/`](platforms/windows/) + [`apps/xingyu-studio/`](apps/xingyu-studio/) | 原生 C++ TSF（热更新 Shim + Core）+ Direct2D 文节高亮候选窗 + 纯 Rust Core + Tauri 2 设置中心 | [GitHub Releases](https://github.com/swy2018/XingYuIME/releases) 免费（`.exe` / `.zip` + SHA-256） |
| **macOS Universal2 (13+)** | [`platforms/apple/macOS/`](platforms/apple/macOS/) | Swift 原生 `IMKInputController`（原生文节下划线与 `Shift` 切中英）+ 异步 `NSPanel` + SwiftUI 设置中心 | [GitHub Releases](https://github.com/swy2018/XingYuIME/releases) 免费（Apple 公证 `.dmg` / `.zip`） |
| **Android (API 26–36)** | [`platforms/android/`](platforms/android/) | 纯 Rust `arm64-v8a` JNI（16KB 页对齐）+ 原生 Kotlin IME（12 键日语フリック + 三栏英语 + 动态热区） | [GitHub Releases](https://github.com/swy2018/XingYuIME/releases) 免费（官方持久签名 `.apk` + SHA-256） |
| **iPhone & iPad (16+)** | App Store 独立买断版（闭源维护） | SwiftUI 宿主 + `UIInputViewController`（12 键日语フリック + 三栏英语 + 动态热区 + iCloud / E2EE） | [Apple App Store](https://apps.apple.com/app/id6853008420)（\$0.99 一次性买断） |
| **自托管同步参考实现** | [`server/xingyu-sync-server/`](server/xingyu-sync-server/) | Rust Axum + SQLite WAL + Argon2id + CRDT 无冲突合并（默认不启用） | 免费开源（源码参考） |

---

## 本地构建指南

### 1. 纯 Rust 核心引擎与全量单测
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
pwsh -NoProfile -ExecutionPolicy Bypass -File platforms/windows/installer/build_installer.ps1 -Version 1.3.0
```

---

## 隐私、安全、署名与开源协议

- **作者署名**：`Copyright © 2026 Wanyan Su`（各客户端「关于」页按系统语言自适应展示「苏晚颜软件工作室出品 / 蘇晚顏軟體工作室出品 / Su Wanyan Software Studio」）。
- **隐私政策**：见 [`PRIVACY.md`](PRIVACY.md)（零遥测、零广告、密码框与凭据/网址/OTP 硬隔离、只读编辑器上下文永不写入学习库）。
- **安全说明**：见 [`SECURITY.md`](SECURITY.md)。
- **开源协议**：本仓库中的纯 Rust 核心引擎、Windows / macOS / Android 客户端及同步参考实现以 **[Apache License 2.0](LICENSE)** 永久免费开源；iOS / iPadOS 版为 Apple App Store 独立买断版。全部第三方依赖与开源词库归属详见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)。
