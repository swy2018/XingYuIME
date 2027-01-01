# 星语输入法 · XingYu IME

**纯 Rust 从零自研的新一代离线隐私 AI 输入法 — 不依附第三方输入法框架换壳，一套零拷贝纯 Rust 核心贯通 Windows、macOS、Android 与 iPhone / iPad 四端，全面集成 AI 三语混输、候选框内嵌双轨离线语音听写、一键部署 7 款本机 AI、72.8 万词全功能日语、12 万词移动英语与零账号 E2EE 同步。**

*Next-Generation Offline-First AI IME built 100% from scratch in pure Rust — powering Windows, macOS, Android, and iPhone & iPad from one zero-copy core. Zero ads, zero telemetry, zero mandatory account: uniting AI trilingual mixed input, inline dual-track offline voice dictation, 1-click 7-model local AI, 728k morphological Japanese, and 120k Mobile English. Created by Wanyan Su (Su Wanyan Software Studio).*

[![Website](https://img.shields.io/badge/Website-swy2018.github.io%2FXingYuIME-1A56DB.svg)](https://swy2018.github.io/XingYuIME/)
[![Releases](https://img.shields.io/github/v/release/swy2018/XingYuIME?color=1A56DB)](https://github.com/swy2018/XingYuIME/releases)
[![App Store](https://img.shields.io/badge/iOS%20%2F%20iPadOS-App%20Store%20(%240.99)-0D7A64.svg)](https://apps.apple.com/app/id6853008420)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-0B1629.svg)](LICENSE)

![星语输入法 XingYu IME v1.4.0 — 纯 Rust 从零自研 · 离线隐私 · 下一代 AI 多语与语音输入法](docs/assets/banner-v140-hero.webp)

> **纯 Rust 独立自研路线声明**：星语输入法（XingYu IME，作者 **Wanyan Su / 苏晚颜软件工作室出品**）不基于任何第三方输入法框架做皮肤或配置换壳——零拷贝语言包格式（`XYLM` / `XYJA` / `XYEN`）、形态学 Viterbi/N-Best 解码器、`11.17 MB` 纯 Rust INT8 双向 SwiGLU 神经重排器（`XYNR v1`）、本地自我进化、双轨离线语音路由与 `Argon2id + AES-256-GCM` E2EE 同步引擎全部由纯 Rust 独立研发实现。  
> **官方网站**：[https://swy2018.github.io/XingYuIME/](https://swy2018.github.io/XingYuIME/)（中 / EN / 日本語三语官网，支持在线体验 AI 三语混输、候选框内嵌语音、方案 B 移动语音、日语 12 键フリック、移动英语三栏与 13 套内置主题）  
> **四端分发说明**：Windows / macOS / Android 客户端与纯 Rust 核心引擎以 **Apache-2.0 永久免费开源**（内置实时进度条与 SHA-256 验签自更新）；**iPhone & iPad 版请前往 [Apple App Store](https://apps.apple.com/app/id6853008420) 获取**（\$0.99 一次性买断，无广告、无订阅、无遥测；iOS 客户端源码不随本公开仓库托管）。

---

## 一、100% 离线隐私主权：你敲下的每一个字，只属于你

- **默认完全离线，零广告、零遥测、零强制账号**：中/日/英全部核心词库、端侧 INT8 神经重排、本机 AI 推理与双轨语音听写均默认在你的设备内部闭环完成，不向任何外部服务器上报按键或统计行为。
- **密码框、验证码与敏感凭据硬件级隔离**：四端遇到密码框、OTP、API Key、凭据赋值、手机号、银行卡、邮箱或网址时，自动静默阻断语音采集、本地词频学习与 AI 触发；只读编辑器上下文永不污染本地学习库，个人新词可随时**单条遗忘或一键清空**。
- **本机 AI 环回隔离与按需 SHA-256 验签**：桌面端部署的本机 AI 服务强制绑定 `127.0.0.1` 并启用独立随机 Bearer 令牌鉴权；全部按需下载的语音/AI 模型与三端自动更新包均在安装运行前执行严格流式 `SHA-256` 校验。
- **零账号四端 E2EE 端到端加密同步（默认关闭）**：开启后由你自设口令经 **Argon2id + AES-256-GCM** 在端侧加密，通过你自己掌控的同步文件夹（OneDrive / iCloud Drive / Syncthing）、HTTPS WebDAV 或局域网完成 CRDT 无冲突合并（iPhone & iPad 另支持 Apple 原生 iCloud KVS），服务商与开发者均无法解密。

---

## 二、v1.4.0 核心亮点：双轨离线语音 × 一键部署 7 款本机 AI

![星语输入法 v1.4.0 双轨离线语音听写与桌面一键部署 7 款离线本机 AI](docs/assets/showcase-v140-voice-ai.webp)

### 1. 安装包零膨胀的双轨离线语音听写（Windows / macOS / Android）

所有语音模型均在设置中按需一键下载、`SHA-256` 强校验、可随时删除回收全部空间，并将**基础单语极速听写**与**AI 多语混合方言听写**彻底拆分为独立开关：

- **拒绝碍眼悬浮胶囊，原生原位交互**：
  - **桌面端（Windows / macOS）**：候选框内嵌入单色极简麦克风入口，并支持在设置中自由录制全局快捷键（同时支持「点按开/关」与「按住说话」模式）；触发后候选框**原位平滑变形**为内嵌听写卡（单语 / AI 开关、简繁切换、实时声纹、计时与确认/取消），风格同步跟随全部 13 套皮肤。
  - **移动端（Android · 方案 B）**：紧贴系统原生交互习惯，由键盘右下角原生入口点击后在键盘区域**原位展开**内嵌听写面板，横竖屏零高度跳动，并支持 **0 MB 手机占用局域网直连自家电脑 1.7B 旗舰引擎**（独立随机 Bearer 令牌保护）。
- **三层两岸自适应路由**：自动识别大陆普通话与台湾国语，输出大陆简体或台湾正体（含 `s2twp` 台湾习惯用词），同时在混句中完整保护日语假名与汉字不被误转。

| 轨道与模型档位 | 适用平台与定位 | 所需配置 | 下载空间（按需） | 开源协议 |
|---|---|---|---|---|
| **轨道 A · 基础单语（中 / 英 / 日）** (`Moonshine v2`) | Win / macOS / Android · 随当前输入法语言自动极速听写（自带标点） | 任意 CPU / 手机（零独显） | 中 **95 MB** / 英 **29 MB** / 日 **46 MB** | MIT |
| **轨道 B · AI 轻量五语** (`SenseVoice INT8`) | Win / macOS / Android · 中/英/日/韩/粤极速离线混输 | 4 GB+ 内存 · 纯 CPU / 手机 | **158 MB** | MIT |
| **轨道 B · AI 全方言轻巧版** (`Qwen3-ASR 0.6B ONNX`) | Win / macOS / Android · 30 语 + 22 种中文方言全端离线 | 6–8 GB+ 内存 · 纯 CPU / 手机 | **838 MB** | Apache-2.0 |
| **轨道 B · AI 桌面 GPU 版** (`Qwen3-ASR 0.6B GGUF`) | Win / macOS · Vulkan / Metal GPU 加速三语混输 | 2 GB+ 显存 / 8 GB+ Apple Silicon | **0.95 GB** | Apache-2.0 |
| **轨道 B · AI 桌面旗舰版** (`Qwen3-ASR 1.7B GGUF`) | Win / macOS · 三语混输 + 22 方言最高精度（支持局域网中继宿主） | 4–6 GB+ 显存 / 16 GB+ Apple Silicon | **2.35 GB** | Apache-2.0 |
| **轨道 B · 局域网中继 / 自定义私有 API** | Android / 桌面 · 0 MB 直连自家电脑 1.7B 引擎或自托管接口 | 同一局域网 + 随机 Bearer 令牌 | **0 MB** | — |

### 2. 桌面一键下载并部署 7 款离线本机 AI（0.8B – 9B）

无需手动安装 Ollama 或 Python：Windows（Studio 设置中心 →「AI 混输引擎」）与 macOS（原生设置 →「AI 混输」）均自动检测本机内存与显卡并推荐最适档位，内置官方 `llama.cpp` 引擎（约 `0.11 GB`，支持国内加速镜像回退、断点续传、`SHA-256` 强校验、Vulkan / Metal GPU 加速与首帧预热），按需 `Tab` 显式触发同句中/英/日三语混输，随时一键停止释放显存或彻底删除：

| 模型名称（Apache-2.0 · Q4_K_M） | 适用语种与定位 | 建议硬件配置 | 占用空间（模型 / 含引擎总计） | 运行内存 / 显存 | 预期延迟 |
|---|---|---|---|---|---|
| **星语专精轻量 0.8B** (`Transliteration-3.0-0.8B`) | 超轻极速 · 中/英/日（12 语） | 8 GB 内存 · 纯 CPU / 轻薄本核显 | 0.50 GB / 约 **0.61 GB** | 0.9–1.2 GB | 80–180 ms |
| **星语专精平衡 2B** (`Transliteration-3.0-2B`) | 轻巧平衡 · 中/英/日（12 语） | 8–16 GB 内存 · 2 GB+ 显存 / 8 GB Mac | 1.20 GB / 约 **1.31 GB** | 1.8–2.3 GB | 120–240 ms |
| **多语全能推荐 4B（默认推荐）** (`Transliteration-3.4-4B`) | 12 语全能标杆 · 中/英/日 + 欧亚 9 语 | 16 GB 内存 · 4 GB+ 独显 / 16 GB+ Mac | 2.55 GB / 约 **2.66 GB** | 3.4–4.0 GB | 180–350 ms |
| **中英极致专精 4B** (`Transliteration-3.5-zh-4B`) | 中英高速 · 中文 + 代码 / URL | 16 GB 内存 · 4 GB+ 独显 / 16 GB+ Mac | 2.55 GB / 约 **2.66 GB** | 3.4–4.0 GB | 150–260 ms |
| **通用三语混输 Qwen3-4B** (`Qwen3-4B`) | 同句中英日混输直出 | 16 GB 内存 · 4 GB+ 独显 / 16 GB+ Mac | 2.33 GB / 约 **2.44 GB** | 3.2–3.8 GB | 200–400 ms |
| **通用三语旗舰 Qwen3-8B** (`Qwen3-8B`) | 复杂专业术语与跨语种敬语 | 8 GB+ 独显 / 16–24 GB+ Mac | 4.68 GB / 约 **4.79 GB** | 6.0–6.8 GB | 250–500 ms |
| **中英旗舰精度 9B** (`Transliteration-3.5-zh-9B`) | 中英离线精度天花板 | 8–12 GB+ 独显 / 24 GB+ Mac | 5.29 GB / 约 **5.40 GB** | 6.8–7.5 GB | 300–550 ms |

---

## 三、全语种纯离线严格零泄漏实测对比

![星语输入法中英日全语种纯离线实测对比与 100% 离线隐私架构](docs/assets/showcase-v140-benchmarks-privacy.webp)

全部数据均来自相同输入串的逐条配对实测，星语全程 **100% 纯本地离线运行**（零云端候选作弊）。端侧 `11.17 MB` 纯 Rust INT8 双向 SwiGLU 神经重排器训练前已严格过滤评估集全部 3-gram 重叠（拦截 `5,962,140` 条碰撞与 `5,728` 条增强命中）。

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

> **本地自我进化与资源占用实测**：OOV 新词连续习惯记忆 **`70.0% → 100.0%`**（`20/20`）；退格重打自动纠错 **`0.0% → 80.0%`**（`8/10`）；密码 / API Key / OTP / 凭据 **`0 泄露`**；全零拷贝只读语言包（`XYLM` / `XYJA` / `XYEN` / `XYNR`）映射至只读常量段，离线核心基础常驻仅 **`4.91 MB RSS`**。

---

## 四、全能多语输入体验与四端架构矩阵

- **中文全能体验**：44 万+ 开源词条 + 107 万+ 统计 N-gram + 11.17 MB 纯 Rust INT8 神经重排；全拼默认开箱即用，内置全部 8 套主流双拼、11 组模糊音、台湾正体（`Ctrl+Shift+F`）、偏旁拆字（`Shift+U`）、人名模式（`Ctrl+Shift+R`）、23 套商业合规开源专业词库 + 四端 `.dict.yaml / .txt / .tsv` 导入、小键盘数字直通网址邮箱补全。
- **全功能四端日语（72.8 万词形态学）**：728,656 词条 + 2672×2672 词性矩阵；桌面端支持完整文节切分（`Space`、`←/→`、`Shift+←/→` 伸缩、`F6–F10` 转假名/半英），移动端配备原生 **12 キー・フリック入力（五瓣十字滑行 + `゛゜小` 循环）** 与罗马字全键盘一键切换。
- **全功能移动端英语（12 万词三栏）**：仅 Android / iOS 启用（桌面英文维持纯直通适配终端与 IDE），具备系统级三栏建议条、99.2% QWERTY 物理邻近加权纠错、100% 缩略词自动补全、空格纠错后**退格秒撤**、空闲语境次词预测与 `< 0.05 ms` 动态 26 键隐形热区。
- **打磨到位的桌面与移动细节**：13 套内置精选主题（跟随系统深浅色与 1:1 实时预览）、候选词悬停一键置顶/隐去、Shift 切中英（已打字母先上屏再切）+ 独立 Caps Lock、Windows 永久 Shim 免重启热更新、三端实时进度条与速率显示自更新。

| 平台 | 代码位置 | 核心技术栈 | 官方分发渠道 |
|---|---|---|---|
| **Windows 10 / 11 (x64 + x86)** | [`platforms/windows/`](platforms/windows/) + [`apps/xingyu-studio/`](apps/xingyu-studio/) | 原生 C++ TSF（永久热更新 Shim + Core）+ Direct2D 候选窗（内嵌语音 + 文节高亮）+ 纯 Rust Core + Tauri 2 设置中心 | [GitHub Releases](https://github.com/swy2018/XingYuIME/releases) 免费开源（`.exe` / `.zip` + SHA-256） |
| **macOS 13+ Universal2** | [`platforms/apple/macOS/`](platforms/apple/macOS/) | Swift 原生 `IMKInputController`（原生文节下划线、内嵌语音与 `Shift` 切中英）+ 异步 `NSPanel` + SwiftUI 设置中心 | [GitHub Releases](https://github.com/swy2018/XingYuIME/releases) 免费开源（Apple 公证 `.dmg` / `.zip`） |
| **Android 9 – 16 (API 26–36)** | [`platforms/android/`](platforms/android/) | 纯 Rust `arm64-v8a` JNI（16KB 页对齐）+ 原生 Kotlin IME（方案 B 内嵌语音 + 12 键フリック + 三栏英语 + 动态热区） | [GitHub Releases](https://github.com/swy2018/XingYuIME/releases) 免费开源（官方持久签名 `.apk` + SHA-256） |
| **iPhone & iPad (16+)** | App Store 独立买断版（闭源维护） | SwiftUI 宿主 + `UIInputViewController`（12 键日语フリック + 三栏英语 + 动态热区 + Apple 原生 iCloud / E2EE） | [Apple App Store](https://apps.apple.com/app/id6853008420)（\$0.99 一次性买断） |
| **自托管同步参考实现** | [`server/xingyu-sync-server/`](server/xingyu-sync-server/) | Rust Axum + SQLite WAL + Argon2id + CRDT 无冲突合并（默认不启用） | 免费开源（源码参考） |

---

## 五、从源码构建（v1.4.0）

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
```bash
./platforms/apple/scripts/build_xcframework.sh macos
cd platforms/apple && xcodegen generate --spec project.yml
xcodebuild -project XingYuIME.xcodeproj -scheme XingYuIME_macOS -configuration Release build
```

### 4. Windows TSF (x64 + x86)、Studio 设置中心与 Inno Setup 安装包
```powershell
cargo build -p xingyu-ffi --release --locked
cmake -S platforms/windows -B platforms/windows/build_x64 -A x64 && cmake --build platforms/windows/build_x64 --config Release
cmake -S platforms/windows -B platforms/windows/build_x86 -A Win32 && cmake --build platforms/windows/build_x86 --config Release --target XingYuTSF XingYuTSFCore
cd apps/xingyu-studio && pnpm install --frozen-lockfile && pnpm tauri build --no-bundle
cd ../..
pwsh -NoProfile -ExecutionPolicy Bypass -File platforms/windows/installer/build_installer.ps1 -Version 1.4.0
```

---

## 隐私、安全、署名与开源协议

- **作者署名**：`Copyright © 2026 Wanyan Su`（软件「关于」页按系统语言自适应展示「苏晚颜软件工作室出品 / 蘇晚顏軟體工作室出品 / Su Wanyan Software Studio」）。
- **隐私政策**：见 [`PRIVACY.md`](PRIVACY.md)（零广告、零遥测、密码框与敏感凭据硬隔离、只读上下文永不写入学习库）。
- **安全说明**：见 [`SECURITY.md`](SECURITY.md)。
- **开源协议**：纯 Rust 核心引擎、Windows / macOS / Android 客户端及同步参考实现以 **[Apache License 2.0](LICENSE)** 永久免费开源；iPhone & iPad 版为 Apple App Store 独立买断版。第三方开源依赖与词库归属详见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)。
