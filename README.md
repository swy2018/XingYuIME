# 星语输入法 · XingYu IME

**纯 Rust 从零自研的新一代跨平台离线 AI 输入法 — 一套零拷贝内核贯通 Windows、macOS、Android 与 iPhone / iPad 四端，集成 AI 三语混输、开箱即用的内置离线三语语音、72.8 万词全功能日语、12 万词移动英语与零账号端到端加密同步。**

*Next-Generation Cross-Platform Offline AI IME engineered from scratch in pure Rust — powering Windows, macOS, Android, and iPhone & iPad from a single zero-copy core. Zero ads, zero telemetry, zero mandatory account. Created by Wanyan Su (Su Wanyan Software Studio).*

[![Website](https://img.shields.io/badge/Website-swy2018.github.io%2FXingYuIME-1A56DB.svg)](https://swy2018.github.io/XingYuIME/)
[![Releases](https://img.shields.io/github/v/release/swy2018/XingYuIME?color=1A56DB)](https://github.com/swy2018/XingYuIME/releases)
[![App Store](https://img.shields.io/badge/iOS%20%2F%20iPadOS-App%20Store%20(%240.99)-0D7A64.svg)](https://apps.apple.com/app/id6853008420)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-0B1629.svg)](LICENSE)

![星语输入法 XingYu IME — 纯 Rust 从零自研的新一代离线多语 AI 输入法](docs/assets/banner-v145-hero.webp)

> **独立自研架构**：星语输入法（XingYu IME，作者 **Wanyan Su / 苏晚颜软件工作室出品**）采用独立技术路线，不依赖第三方输入法框架。词库格式、形态学解码器、端侧神经网络重排器、本地自学习与端到端加密同步引擎均由纯 Rust 从零编写。  
> **官方网站**：[https://swy2018.github.io/XingYuIME/](https://swy2018.github.io/XingYuIME/)（支持中 / EN / 日本語，提供在线试打体验与四端官方下载）  
> **四端分发**：Windows、macOS 与 Android 客户端及纯 Rust 核心以 **Apache-2.0 永久免费开源**；**iPhone & iPad 版请通过 [Apple App Store](https://apps.apple.com/app/id6853008420) 获取**（\$0.99 一次性买断，无广告、无订阅、无追踪；iOS 客户端代码不随本仓库托管）。

---

> **升级提示**：**Windows / macOS** 从 `v1.4.0` 及更早版本升级时，由于 `v1.4.6` 起桌面安装包内置基础三语离线语音（约 255–304 MiB，高于旧版应用内更新器的体积上限），请直接从 [GitHub Releases](https://github.com/swy2018/XingYuIME/releases/latest) 下载最新安装程序 / DMG 覆盖安装（个人词库与设置完整保留）；**Android** 保持精简 APK（约 50–60 MiB，基础三语离线语音改在应用内按需下载），支持从所有旧版直接在应用内一键 OTA 覆盖更新。

## 核心特性

### 1. AI 三语混输与桌面本机模型一键部署

- **同句中、英、日自由混输**：按需按下 `Tab` 或移动端 AI 键触发，一句话中同时夹杂中文、英文术语与日语词汇也能准确直出，完整保留代码标识、路径与网址。
- **桌面端一键部署 7 款开源本机 AI（0.8B – 9B）**：无需手动安装 Ollama 或配置环境。Windows 与 macOS 设置中心自动检测本机内存与显卡并推荐合适档位，按需下载运行并支持 Vulkan / Metal 硬件加速，仅监听本机回环地址 `127.0.0.1`，随时可一键停用释放显存或彻底移除。
- **移动端轻量化接入**：Android 与 iOS 保持轻盈体积，不下载本地大模型，支持接入自托管接口、OpenAI 兼容服务或局域网桌面中继。

| 本机 AI 模型（Apache-2.0 · Q4_K_M） | 适用场景 | 建议配置 | 磁盘占用（模型 / 含引擎） | 运行占用 | 预期延迟 |
|---|---|---|---|---|---|
| **星语专精轻量 0.8B** | 中 / 英 / 日轻量混输 | 8 GB 内存 · 纯 CPU / 核显 | 0.50 GB / 约 **0.61 GB** | 0.9–1.2 GB | 80–180 ms |
| **星语专精平衡 2B** | 办公本常驻平衡档 | 8–16 GB 内存 · 2 GB+ 显存 / 8 GB Mac | 1.20 GB / 约 **1.31 GB** | 1.8–2.3 GB | 120–240 ms |
| **多语全能推荐 4B（默认推荐）** | 中 / 英 / 日多语全能 | 16 GB 内存 · 4 GB+ 独显 / 16 GB+ Mac | 2.55 GB / 约 **2.66 GB** | 3.4–4.0 GB | 180–350 ms |
| **中英极致专精 4B** | 中文与代码 / 术语 / URL 混输 | 16 GB 内存 · 4 GB+ 独显 / 16 GB+ Mac | 2.55 GB / 约 **2.66 GB** | 3.4–4.0 GB | 150–260 ms |
| **通用三语混输 Qwen3-4B** | 同句三语改写与语境补全 | 16 GB 内存 · 4 GB+ 独显 / 16 GB+ Mac | 2.33 GB / 约 **2.44 GB** | 3.2–3.8 GB | 200–400 ms |
| **通用三语旗舰 Qwen3-8B** | 复杂专业术语与跨语种敬语 | 8 GB+ 独显 / 16–24 GB+ Mac | 4.68 GB / 约 **4.79 GB** | 6.0–6.8 GB | 250–500 ms |
| **中英旗舰精度 9B** | 高配置桌面旗舰写作与研发 | 8–12 GB+ 独显 / 24 GB+ Mac | 5.29 GB / 约 **5.40 GB** | 6.8–7.5 GB | 300–550 ms |

### 2. 开箱即用的离线三语语音与桌面 AI 多语听写

![星语输入法离线语音听写与桌面本机 AI 架构](docs/assets/showcase-v145-voice-ai.webp)

- **基础中 / 英 / 日三语离线语音（桌面内置 · 安卓按需）**：Windows 与 macOS 安装包直接内置开箱即用；Android 在应用内按需下载轻量基础三语（保持约 50 MB 精简安装包并兼容全版本应用内 OTA 更新），随当前语言模式自动启用，自带智能标点与简繁自适应。
- **原生内嵌交互，无悬浮遮挡**：桌面端直接内嵌于候选窗并支持自定义全局快捷键（支持点按与按住说话）；Android 端在键盘区域原位展开听写面板，横竖屏零跳动。
- **桌面端可选高级 AI 多语与方言听写**：按需下载支持中英日同句混说、22 种中文方言以及大陆普通话与台湾国语自适应的本地语音模型；Android 端保持轻量化，仅通过远程或局域网接口接入高级 AI 语音。

| 语音模型档位 | 适用平台与能力 | 硬件要求 | 占用空间 | 协议 |
|---|---|---|---|---|
| **基础三语离线语音（中 / 英 / 日）** | Win / macOS 安装包内置 · Android 应用内按需下载（保持精简 APK），自动标点（Powered by Moonshine AI） | 任意 CPU / 手机 | 桌面已内置 · 安卓按需 | MIT / Moonshine Community License |
| **AI 轻量五语听写 (SenseVoice)** | 桌面可选 · 中 / 英 / 日 / 韩 / 粤离线识别 | 4 GB+ 内存 · 纯 CPU | 158 MB | MIT |
| **AI 多语方言轻巧版 (Qwen3-ASR 0.6B ONNX)** | 桌面可选 · 30 语 + 22 方言，纯 CPU 通用 | 8 GB+ 内存 · 纯 CPU | 838 MB | Apache-2.0 |
| **AI 多语方言 GPU 轻享版 (Qwen3-ASR 0.6B Q8)** | 桌面可选 · Vulkan / Metal GPU 加速 | 2 GB+ 显存 / 8 GB+ Apple Silicon | 0.95 GB | Apache-2.0 |
| **AI 多语方言旗舰版 (Qwen3-ASR 1.7B Q8)** | 桌面可选 · 高精度多语方言 + 局域网中继 | 4 GB+ 独显 / 16 GB+ Apple Silicon | 2.35 GB | Apache-2.0 |
| **远程接口 / 局域网中继** | Win / macOS / Android 可选 · 零本地占用直连桌面或私有服务 | 局域网 / HTTPS 接口 | 0 MB | — |

### 3. 全语种输入引擎与高负载稳定体验

- **中文输入**：44 万+ 核心词库叠加 11.17 MB 纯 Rust INT8 双向神经重排器；开箱支持全拼、8 套主流双拼（小鹤、自然码、智能 ABC、紫光、拼音加加、国标等）、11 组模糊音、长句部分选词暂存与退格逐段重选（撤销片段不污染词频）、台湾正体（`Ctrl+Shift+F`）、偏旁拆字（`Shift+U`）、人名模式（`Ctrl+Shift+R`），以及 23 套开源专业扩展词库（支持批量勾选下载、更新与删除，并支持本地导入 `.dict.yaml / .txt / .tsv`）。
- **全功能四端日语（72.8 万词形态学）**：728,656 词条搭配 2672×2672 词性矩阵；桌面端支持完整文节切分（`Space`、`←/→`、`Shift+←/→` 调整边界、`F6–F10` 转换假名与英数），移动端默认罗马字全键盘并支持一键切换原生 **12 键假名滑行输入（フリック入力）**。
- **全功能移动端英语（12 万词三栏）**：Android 与 iOS 配备系统级三栏建议条、键盘物理邻近加权纠错、缩略词自动补全、空格纠错后退格即时撤回、空闲语境预测，以及 `< 0.05 ms` 动态隐形触控热区（桌面英文保持原生直通，完美适配代码编辑器与终端）。
- **全功能移动端体验（系统原生手感 · 内存剪贴板 · 自动填充内联）**：Android 与 iOS 均提供贴顶紧凑候选栏、清晰的大号悬浮按键预览、键帽与候选词零淡出瞬时按压反馈、全宽防误触横向滑动与大热区展开按钮、默认静音无震动及低内存主动防护（iOS 默认皮肤与系统底栏零色差融合）；Android 键盘下方严格保留系统原生单行底栏并支持官方 Inline Autofill 协议（无缝承接 Bitwarden 等密码管理器与短信验证码），双端均提供纯内存剪贴板历史（不落盘、不同步、不学习）。
- **高负载低延迟与全屏游戏秒上屏**：纯 Rust 端侧神经重排内置 AVX2 / ARM64 NEON 硬件 SIMD 加速与精确候选缓存，搭配后台零阻塞预热、高优先级按键通道与游戏上屏快速路径，100% 满核负载下空格与数字键上屏中位延迟低至 **`0.06 ms`**；Windows 全屏 DirectX 游戏自动适配原生候选显示并默认屏蔽 Emoji 候选，告别卡顿、吞字与方块乱码。
- **全自动平滑更新（可随时关闭）**：Windows、macOS 与 Android 默认每 8 小时检查一次软件本体更新（检测到新版本后弹窗确认，并在取消前自动下载安装并实时显示进度条），已安装的扩展词库与已装语音/AI 模型默认每日自动检查更新；所有自动更新开关均可在设置中随时关闭或手动触发（iPhone & iPad 版遵循 App Store 规范，仅提供扩展词库更新）。

### 4. 离线隐私主权

- **核心输入 100% 本地离线**：零广告、零遥测、零强制账号，所有按键、候选解码、内置语音与本地词频仅保留在您的设备本地，绝不上传。可选的后台版本/词库/已装模型更新检查仅拉取公开版本元数据（不含任何个人数据），在设置中关闭对应开关即可零后台联网。
- **敏感输入自动隔离**：密码框、验证码、密钥、银行卡、手机号、邮箱与网址自动隔离，不参与本地学习、语音听写或 AI 请求；学习记录支持随时单条遗忘或一键清空。
- **零账号四端加密同步**：开启后使用自设口令经 `Argon2id + AES-256-GCM` 在本地完成端到端加密，通过您的网盘目录（OneDrive / iCloud Drive / Syncthing）、HTTPS WebDAV 或局域网自动合并（iPhone & iPad 另支持 Apple 原生 iCloud 私有同步）。

---

## 全语种纯离线实测对比

![星语输入法全语种纯离线实测对比](docs/assets/showcase-v145-benchmarks-privacy.webp)

全部对比均基于相同输入串的逐条配对测试，星语全程纯本地离线运行；端侧神经重排器训练前已严格剔除与评估集重叠的全部 3-gram 片段。

### 综合实测总览

| 语种与对照基线 | 样本量 | 星语实测（纯离线） | 对照基线 | 领先幅度 | 速度与核心表现 |
|---|---:|---:|---:|---:|---|
| **中文桌面 · VS 某市占率最高输入法** | `9,350` | **78.28%**（Top-9 `83.52%`） | `70.96%` | **`+7.32%`** | 逐字 **90.32%** vs `86.63%` · 独胜 **2.56×** |
| **中文移动 · VS 系统原生输入法** | `265` | **64.53%**（Top-9 `71.70%`） | `36.98%` | **`+27.55%`** | 逐字 **78.51%** vs `56.43%` · 独胜 **7.08×** |
| **日语全句 · VS 系统原生日语输入法** | `523` | **75.3%**（Top-3 `87.4%`） | `66.9%` | **`+8.4%`** | p50 **`0.11 ms`** vs `3.03 ms`（**27.5× 提速**） |
| **日语日常 · VS 系统原生日语输入法** | `88` | **87.5%**（Top-5 `96.6%`） | `75.0%` | **`+12.5%`** | 敬语、片假名与地名完整覆盖 |
| **移动英语纠错 · VS 系统原生英语键盘** | `128` | **99.2%**（127 / 128） | `96.1%` | **`+3.1%`** | p50 **`0.30 ms`** vs `2.05 ms`（**6.8× 提速**） |
| **移动英语缩略词与大小写 · VS 系统原生** | `39` | **100.0%**（39 / 39） | `87.2%` | **`+12.8%`** | 122 条有效词 **0 误改** · 语境预测 Top-3 **100%** |

### 中文全场景 12 类细分表现（VS 某市占率最高输入法 · `n = 9,350`）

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
| 日常口语短句 | `1,679` | `65.40%` | `66.23%` | `-0.83%` | `79.24%` vs `79.52%` |
| 日常口语中句 | `805` | `51.55%` | `51.80%` | `-0.25%` | `86.87%` vs `87.24%` |
| 专名实体（基础离线包） | `485` | `45.36%`（Top-9 `61.65%`） | `51.55%` | `-6.19%` | `63.98%` vs `66.93%` |
| 日常口语长句 | `569` | `30.05%` | `31.28%` | `-1.23%` | `86.55%` vs `86.58%` |

> **内存与自学习实测**：离线零拷贝引擎基础常驻内存仅 **`4.91 MB RSS`**；个人新词连续习惯记忆 **`70.0% → 100.0%`**，退格改错学习 **`0.0% → 80.0%`**，敏感凭据 **0 泄露**。

---

## 四端架构与分发渠道

| 平台 | 代码目录 | 技术实现 | 官方获取方式 |
|---|---|---|---|
| **Windows 10 / 11 (x64 + x86)** | [`platforms/windows/`](platforms/windows/) + [`apps/xingyu-studio/`](apps/xingyu-studio/) | 原生 C++ TSF + Direct2D 候选窗 + 纯 Rust 内核 + Tauri 2 设置中心 | [GitHub Releases](https://github.com/swy2018/XingYuIME/releases)（免费开源） |
| **macOS 13+ Universal2** | [`platforms/apple/macOS/`](platforms/apple/macOS/) | Swift 原生 `IMKInputController` + 异步悬浮候选窗 + SwiftUI 设置中心 | [GitHub Releases](https://github.com/swy2018/XingYuIME/releases)（Apple 公证，免费开源） |
| **Android 9 – 16 (API 26–36)** | [`platforms/android/`](platforms/android/) | 纯 Rust `arm64-v8a`（16KB 页对齐）+ 原生 Kotlin 键盘 | [GitHub Releases](https://github.com/swy2018/XingYuIME/releases)（官方签名 APK，免费开源） |
| **iPhone & iPad (16+)** | App Store 买断版（独立维护） | SwiftUI 宿主 + 原生 `UIInputViewController` 键盘扩展 | [Apple App Store](https://apps.apple.com/app/id6853008420)（\$0.99 一次性买断） |
| **自托管同步服务参考** | [`server/xingyu-sync-server/`](server/xingyu-sync-server/) | Rust Axum + SQLite WAL + CRDT 加密同步 | 免费开源（可选自建） |

---

## 从源码构建

### 1. 纯 Rust 核心引擎与单元测试
```bash
cargo test --workspace --locked
cargo test -p xingyu-core --no-default-features --locked
cargo build --workspace --release --locked
```

### 2. Android APK
```bash
rustup target add aarch64-linux-android
# 将 NDK_BIN 替换为本机 Android NDK LLVM prebuilt bin 目录（Linux: linux-x86_64，macOS: darwin-x86_64）
NDK_BIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin"
export CC_aarch64_linux_android="$NDK_BIN/aarch64-linux-android26-clang"
export AR_aarch64_linux_android="$NDK_BIN/llvm-ar"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$NDK_BIN/aarch64-linux-android26-clang"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384"
cargo build -p xingyu-ffi --release --target aarch64-linux-android --locked
mkdir -p platforms/android/app/src/main/jniLibs/arm64-v8a
cp target/aarch64-linux-android/release/libxingyu_ffi.so platforms/android/app/src/main/jniLibs/arm64-v8a/libxingyu_ffi.so
cd platforms/android && gradle assembleDebug
```

### 3. macOS Universal2（需在 macOS 上执行）
```bash
bash platforms/apple/scripts/build_xcframework.sh macos
cd platforms/apple && xcodegen generate --spec project.yml
xcodebuild -project XingYuIME.xcodeproj -scheme XingYuIME_macOS -configuration Release -derivedDataPath build build
cd ../..
bash scripts/stage_voice_builtin.sh macos \
  platforms/apple/build/Build/Products/Release/XingYuIME.app/Contents/Resources/voice_builtin \
  /tmp/xy_voice_cache \
  platforms/apple/build/Build/Products/Release/XingYuIME.app/Contents/Frameworks
```

### 4. Windows 安装包与设置中心
```powershell
pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/stage_voice_builtin.ps1 -Platform windows
cargo build -p xingyu-ffi --release --locked
cmake -S platforms/windows -B platforms/windows/build -A x64 && cmake --build platforms/windows/build --config Release
cmake -S platforms/windows -B platforms/windows/build_x86 -A Win32 && cmake --build platforms/windows/build_x86 --config Release --target XingYuTSF XingYuTSFCore
cd apps/xingyu-studio && pnpm install --frozen-lockfile && pnpm tauri build --no-bundle
cd ../..
pwsh -NoProfile -ExecutionPolicy Bypass -File platforms/windows/installer/build_installer.ps1 -Version 1.4.9
```

---

## 隐私、安全与开源协议

- **作者署名**：`Copyright © 2026 Wanyan Su`（应用「关于」页按系统语言展示「苏晚颜软件工作室出品 / 蘇晚顏軟體工作室出品 / Su Wanyan Software Studio」）。
- **隐私政策**：见 [`PRIVACY.md`](PRIVACY.md)。
- **安全政策**：见 [`SECURITY.md`](SECURITY.md)。
- **开源协议与第三方致谢**：纯 Rust 核心引擎、Windows / macOS / Android 客户端及同步参考服务基于 **[Apache License 2.0](LICENSE)** 开源；iPhone & iPad 版为 Apple App Store 一次性买断应用。内置基础离线语音 **Powered by Moonshine AI**（英语模型遵循 MIT，中/日语模型遵循 Moonshine AI Community License，详见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)）。
