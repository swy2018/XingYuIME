# 星语输入法隐私政策 / XingYu IME Privacy Policy

*最后更新 / Last Updated: 2026-12-31*

## 中文声明

**星语输入法（XingYu IME）是一款面向中·英·日三语专业人士的跨平台输入法（Windows / macOS / Android 免费开源并遵循 Apache-2.0，iPhone / iPad 通过 Apple App Store 一次性买断分发）。全五端共同坚守「零遥测、零广告、零数据变现、本地离线优先」原则。**

1. **零遥测与零第三方追踪**
   - 本软件不包含任何广告 SDK、统计分析 SDK、崩溃上报追踪器或用户行为埋点。
   - 所有日常打字功能——包括全拼、8 套双拼方案、完整日语输入、台湾繁体转换、欧洲变音字母、符号/Emoji/国旗候选、本地词频记忆与 **100% 本地离线自我进化**（自动新词合成、退格纠错降权与分应用领域亲和度，内置严格纯中文隐私清洗器，拒绝保存任何 ASCII/数字/密码/密钥/手机号/邮箱/网址，且可在各端设置中随时查看、单条遗忘或一键清空）——均在您的设备本地 100% 离线运行。
2. **个人词库纯本地存储与 Apple 原生 iCloud 同步**
   - **Windows、macOS 与 Android 端**：您的个人学习词频、二元联想记忆、置顶/排序/删词偏好、皮肤外观与自定义短语 **100% 仅保存在本机**，无任何在线注册、登录或第三方账号同步功能；公开开源仓库中不包含任何个人词库或用户数据。
   - **iPhone 与 iPad 端（App Store 版）**：在您登录个人 Apple 账户并开启系统 iCloud 时，宿主应用默认通过 Apple 官方原生 **iCloud 键值存储（`NSUbiquitousKeyValueStore`）** 在您本人的 iPhone 与 iPad 间自动同步输入方案/外观设置（严格剔除本机 AI 开关、接口地址与密钥）、置顶/删词偏好、自定义短语（缩写与短语文本，受「同步偏好与短语」开关控制）与学习词频，**无需注册任何星语账号或密码，数据不经过任何第三方服务器**；您可随时在宿主应用内单独关闭任一同步项。未登录 iCloud 或关闭同步时完全离线运行于本机。
3. **可选专业扩展词库（按需下载）**
   - 设置中心提供万象官方 7 套可选专业扩展词库（化学、医学、药品、动植物物种、诗词、方言、台风，CC-BY-4.0）。
   - 软件绝不在后台自动下载；仅当您在设置中心主动点击「下载安装」时，才会向 GitHub (`raw.githubusercontent.com/amzxyz/rime-wanxiang-data`) 发起 HTTPS 下载请求，且可随时一键移除。
4. **密码框与敏感信息硬隔离**
   - Windows TSF (`InputScope`)、macOS (`IsSecureEventInputEnabled`)、Android (`TYPE_TEXT_VARIATION_PASSWORD`) 及 iOS/iPadOS (`isSecureTextEntry`) 在检测到密码、PIN 或敏感输入框时，均自动禁用组词、禁用本地词频学习、禁用 AI 混输，按键直接安全透传给目标应用。
5. **iOS / iPadOS「允许完全访问」说明**
   - 您**无需**开启「允许完全访问」即可完整离线使用星语键盘的全部核心输入功能（含全拼、双拼、九宫格 T9、日语、台湾正体、离线联想预测等）。
   - 仅当您主动希望使用「按需 AI 混输」或通过宿主应用在键盘扩展与本机 App Group 间读写共享设置/词频时，才需按需开启「允许完全访问」。AI `api_token` 仅持久化保存在当前设备本地沙盒、绝不参与 iCloud 同步；仅在您主动触发 AI 混输或点击连通性测试时，作为 `Authorization: Bearer` 鉴权头发送至您自行配置的 AI 推理接口（公网地址强制 HTTPS）。
6. **按需 AI 混输（默认关闭，每台设备独立授权）**
   - 默认关闭，日常打字绝不向任何 AI 服务器发送按键。
   - 仅当您在本机手动开启并配置兼容星语转换协议（`POST /v1/convert`）、OpenAI（`/v1/chat/completions`）或本地 Ollama（`/api/generate`、`/api/chat`）的推理接口且显式按下 `Tab` / `AI` 触发键时，才会向您配置的节点发送当次待转换编码与模式参数；**请求前内置本地敏感信息脱敏过滤器**（自动拦截并替换 API 密钥、Bearer Token、手机号、身份证号、银行卡号与邮箱地址）。可选上下文默认关闭，开启后仅附带最近最多 32 字本机已上屏前文；在移动端（Android / iOS / iPadOS）非密码输入框内，为实现上下文词语联想预测，输入法仅在**本地内存中只读获取光标前最多 32 个字符**，绝不落盘、绝不参与 AI 上下文外发。
   - **自托管 / 用户自选 AI 节点的数据保护、保留与撤回说明**：星语输入法不运营任何云端 AI 服务，也不集成任何第三方 AI SDK；该功能专为**用户自托管的本机或私有局域网推理网关**（兼容 `POST /v1/convert` 协议的自建服务，例如接入本机 Ollama 或家庭 NAS 开源模型的轻量网关）设计，输入数据始终在用户自有设备/内网中处理，由用户 100% 掌控数据保护、留存与删除（不落盘、无第三方留存）。若用户主动将接口地址指向自行部署或外部的兼容网关，该选择完全由用户自主发起，用户须仅选择具备同等或更高隐私与安全保护标准的受信任节点；用户随时可在设置中关闭 AI 混输开关或清空接口地址以立即撤回授权。
   - 本机 AI 开关、接口地址与 `api_token` 仅保存于当前设备本地，**绝不随云同步上传或被远端覆盖**。
7. **数据保留、删除权与 iCloud 同步范围**
   - **Windows / macOS / Android**：本软件在普通离线输入场景下不收集、不上传任何账号或个人输入数据（仅在用户主动开启并显式触发 AI 混输时，将当次 `raw_code` 等请求字段发往用户自配端点）。个人词库与设置仅保存于您的设备本地目录；其中 Windows 卸载程序默认保留 `%LOCALAPPDATA%\XingYuIME` 下的个人词库与配置以防误删，您可随时手动删除该目录以彻底清除。
   - **iPhone / iPad（Apple iCloud 键值存储）**：iCloud 仅存储同步所需的非敏感输入配置（已剔除本机 AI 配置与设备专属选项）、置顶/删词偏好、自定义短语（缩写与文本，受「同步偏好与短语」开关控制）与个人词频摘要，由您本人的 Apple ID 与 Apple iCloud 隐私策略保护，开发者无法访问、读取或汇聚您的任何数据。您可随时在宿主应用内关闭 iCloud 同步，或在系统「设置 → Apple 账户 → iCloud」中关闭本应用的 iCloud 权限及清除数据。

---

## English Privacy Policy

**XingYu IME is a trilingual (Chinese / English / Japanese) cross-platform input method (free & open-source under Apache-2.0 on Windows, macOS, and Android; distributed as a one-time paid app on the Apple App Store for iPhone & iPad) built with zero telemetry, zero ads, and offline-first privacy across all platforms.**

1. **Zero Telemetry & Offline-First Core**: XingYu IME contains no analytics, advertising SDKs, crash trackers, or background keystroke logging. All typing—Quanpin, 8 Shuangpin schemes, full Japanese Romaji/Kana, Taiwan Traditional conversion, accented European letters, emoji/flag candidates, local frequency learning, and the **100% local offline Self-Evolution Engine** (auto-phrase synthesis, backspace-retype correction, and bounded per-app affinity, strictly scrubbed to pure CJK with zero ASCII/digits/passwords/tokens/phones/emails persisted, and fully inspectable/forgettable/clearable in Settings on every platform)—runs 100% locally on-device.
2. **Local-Only Personal Storage & Native Apple iCloud Sync (Apple Account Required, No XingYu Account)**:
   - **Windows, macOS, and Android**: Your learned word frequencies, bigram predictions, pinned/deleted candidate preferences, themes, and personal custom phrases are stored **100% locally on your device** with no online login, registration, or third-party sync account. Zero personal dictionaries are included in the public repository.
   - **iPhone & iPad (App Store Edition)**: When signed into your system Apple Account (iCloud) on your Apple devices, the Host App uses Apple's native **iCloud Key-Value Storage (`NSUbiquitousKeyValueStore`)** by default (individually toggleable in Settings) to sync input schemes/themes (strictly excluding local AI toggles, endpoints, and API tokens), pin/delete preferences, custom phrases (abbreviation and phrase text, governed by the "Sync Preferences & Phrases" toggle), and learned frequencies directly between your own iPhone and iPad — **no separate XingYu account or XingYu password, and no third-party server**. Works 100% offline whenever iCloud is unavailable or disabled.
3. **Optional Specialty Dictionaries (On-Demand Only)**: Seven official Wanxiang specialty dictionaries (`huaxue`, `yixue`, `yaopin`, `wuzhong`, `shici`, `fangyan`, `taifeng`; CC-BY-4.0) are offered in Settings. None are fetched automatically; downloading occurs over HTTPS from GitHub (`raw.githubusercontent.com/amzxyz/rime-wanxiang-data`) strictly when you click Install, and each can be removed at any time.
4. **Password & Sensitive Input Isolation**: Windows TSF (`InputScope`), macOS (`IsSecureEventInputEnabled`), Android (`TYPE_TEXT_VARIATION_PASSWORD`), and iOS/iPadOS (`isSecureTextEntry`) automatically detect password/PIN/sensitive fields and completely bypass composition, frequency learning, and AI features.
5. **iOS / iPadOS "Allow Full Access"**: Full Access is **not required** for core offline typing (Quanpin, 8 Shuangpin schemes, 9-key T9, Japanese, Taiwan Traditional, and offline next-word predictions). It is only needed if you explicitly opt into on-demand AI conversion or App Group sharing with the Host App. Any local AI `api_token` is persisted strictly on-device and never synced to iCloud; it is transmitted as an `Authorization: Bearer` header solely to your user-configured AI endpoint when you explicitly trigger AI conversion or run a manual connectivity test (HTTPS required for public hosts).
6. **Opt-In AI Mixed Input & Local In-Memory Context (Off by Default, Per-Device Authorization)**: Disabled by default. Keystrokes are never transmitted unless you manually enable AI on that device, configure your own inference endpoint (XingYu `POST /v1/convert`, OpenAI `/chat/completions`, or local Ollama `/api/generate` & `/api/chat`), and explicitly press `Tab` / `AI`. A **local pre-upload PII/secret scrubber** automatically redacts API keys, Bearer tokens, phone numbers, national IDs, bank card numbers, and email addresses before any request leaves the device. Optional context forwarding is off by default (at most 32 locally committed characters when opted in). On mobile (Android / iOS / iPadOS), solely to power offline contextual next-word prediction in non-password fields, the keyboard reads at most the **32 characters immediately preceding the cursor strictly in local memory** — architecturally isolated from AI context, never persisted to disk, and never transmitted over the network.
   - **Self-Hosted / User-Supplied AI Endpoint Protection, Retention & Withdrawal (Apple Guideline 5.1.1(i))**: XingYu IME operates no hosted AI backend and bundles no third-party AI SDK. This opt-in feature is designed for **user-owned local or private-LAN self-hosted `POST /v1/convert` inference gateways** (such as a local Ollama bridge or an on-premise NAS model gateway), where the user maintains full, equivalent-or-stronger data protection, zero third-party retention, and immediate deletion control. If you voluntarily point the endpoint URL to an external compatible gateway of your choice, you do so directly under your own control and must ensure that node offers equal or greater privacy protection; you may withdraw consent immediately at any time by disabling AI Mixed Input or clearing the endpoint URL in Settings. Per-device AI opt-in, endpoint URL, and `api_token` are never uploaded to or overwritten by cloud sync.
7. **Data Retention, Deletion & Apple iCloud Scope**:
   - **Windows, macOS, and Android**: During standard offline typing, XingYu IME collects or uploads zero account or typing data (except the per-request `raw_code` fields sent directly to your configured AI endpoint when you explicitly opt in and trigger AI). All personal dictionaries and preferences stay solely on your device; note that the Windows uninstaller preserves `%LOCALAPPDATA%\XingYuIME` by default to protect your personal dictionary—delete that folder manually if you wish to erase all local data.
   - **iPhone & iPad (Apple iCloud KVS)**: Only non-sensitive input settings (strictly excluding local AI settings/tokens), candidate preferences, custom phrases (abbreviations & text, governed by "Sync Preferences & Phrases"), and personal frequency summaries are synced through your own Apple ID via `NSUbiquitousKeyValueStore`. The developer cannot access, read, or aggregate your iCloud data. You may disable sync or erase local/iCloud data at any time in the Host App or iOS Settings → Apple Account → iCloud.

For security or privacy inquiries, please open an issue on our GitHub repository.
