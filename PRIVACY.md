# 星语输入法隐私政策 / XingYu IME Privacy Policy

*最后更新 / Last Updated: 2026-12-28*

## 中文声明

**星语输入法（XingYu IME）是一款面向中·英·日三语专业人士的跨平台输入法（Windows / macOS / Android 免费开源并遵循 Apache-2.0，iPhone / iPad 通过 Apple App Store 一次性买断分发）。全五端共同坚守「零遥测、零广告、零数据变现、本地离线优先」原则。**

1. **零遥测与零第三方追踪**
   - 本软件不包含任何广告 SDK、统计分析 SDK、崩溃上报追踪器或用户行为埋点。
   - 所有日常打字功能——包括全拼、8 套双拼方案、完整日语输入、台湾繁体转换、欧洲变音字母、符号/Emoji/国旗候选与本地词频记忆——均在您的设备本地 100% 离线运行。
2. **个人词库严格隐私隔离**
   - 您的个人学习词频、置顶/排序/删词偏好及个人自定义短语**默认仅保存在当前设备本地**；公开开源仓库中不包含任何个人词库或用户数据。
   - 登录自托管云同步后，您的个人词库仅与您本人的登录账号绑定并在您本人的设备间私有同步，**绝不向其他用户共享或汇总训练**。
3. **可选专业扩展词库（按需下载）**
   - 设置中心提供万象官方 7 套可选专业扩展词库（化学、医学、药品、动植物物种、诗词、方言、台风，CC-BY-4.0）。
   - 软件绝不在后台自动下载；仅当您在设置中心主动点击「下载安装」时，才会向 GitHub (`raw.githubusercontent.com/amzxyz/rime-wanxiang-data`) 发起 HTTPS 下载请求，且可随时一键移除。
4. **密码框与敏感信息硬隔离**
   - Windows TSF (`InputScope`)、macOS (`IsSecureEventInputEnabled`)、Android (`TYPE_TEXT_VARIATION_PASSWORD`) 及 iOS/iPadOS (`isSecureTextEntry`) 在检测到密码、PIN 或敏感输入框时，均自动禁用组词、禁用本地词频学习、禁用 AI 混输，按键直接安全透传给目标应用。
5. **iOS / iPadOS「允许完全访问」说明**
   - 您**无需**开启「允许完全访问」即可完整离线使用星语键盘的全部核心输入功能。
   - 仅当您主动希望使用「按需 AI 混输」或通过主应用同步扩展端偏好/词频时，才需按需开启「允许完全访问」。主应用的登录令牌（`auth_session.json`）与 AI `api_token` 严格隔离于主应用私有沙盒，绝不写入键盘扩展可读的 App Group 容器。
6. **按需 AI 混输（默认关闭，每台设备独立授权）**
   - 默认关闭，日常打字绝不向任何 AI 服务器发送按键。
   - 仅当您在本机手动开启并配置推理接口地址（如自托管 NAS、本机 Ollama 或 OpenAI 兼容接口）且显式按下 `Tab` / `✨AI` 触发键时，才会向您配置的节点发送以下 JSON 字段：`raw_code`（当前待转换的拼音/编码串）、`mode`（任务模式）、`input_mode`（全拼/双拼）、`shuangpin_scheme`（双拼方案名），以及可选的 `context`（桌面端可为空；**iOS/iPadOS 键盘扩展完全不发送 `context` 字段**，绝不读取周围文档文本）与 `rejected_outputs`（重算时排除已拒绝候选用）。
   - **自托管 / 用户自选 AI 节点的数据保护、保留与撤回说明**：星语输入法不运营任何云端 AI 服务，也不集成任何第三方 AI SDK；该功能专为**用户自托管的本机或私有局域网推理节点**（如本机 Ollama 或家庭 NAS 上的开源模型）设计，输入数据始终在用户自有设备/内网中处理，由用户 100% 掌控数据保护、留存与删除（不落盘、无第三方留存）。若用户主动将接口地址指向第三方外部 OpenAI 兼容 API，该选择完全由用户自主发起，用户须仅选择具备同等或更高隐私与安全保护标准的受信任服务商；用户随时可在设置中关闭 AI 混输开关或清空接口地址以立即撤回授权。
   - 本机 AI 开关、接口地址与 `api_token` 仅保存于当前设备本地，**绝不随云同步上传或被远端覆盖**。
7. **可选自托管云同步：收集字段、传输安全、数据保留与删除权**
   - **账号与设备标识字段**：仅当您主动在自托管同步节点注册/登录时，同步服务器才会存储您提交的 `username`（用户名）、`email`（邮箱）、密码的 Argon2id 单向哈希值，以及设备标识 `device_id`、`device_name`、`platform`（用于多端会话与增量同步）。
   - **按类别显式授权（上下行双向过滤）**：Windows / macOS / Android / iOS / iPadOS 五端均提供独立分类开关，客户端请求与服务端响应均严格按您的勾选范围过滤：
     1. 输入方案与皮肤设置（自动剔除本机 AI 开关/地址/Token、同步地址及本机应用兼容名单）；
     2. 置顶/排序/删词 CRDT 偏好（及在您明确勾选该类时同步个人自定义短语）；
     3. 个人学习词频快照（Base64 JSON，与本人账号严格隔离）。
   - **传输加密与局域网明文例外**：云同步与账号接口**默认强制 HTTPS/TLS**。仅对本机回环地址（`localhost` / `127.0.0.1` / `::1`）允许本地调试 HTTP；对私有局域网 HTTP 节点（RFC1918 私网 IP / `.local` 自托管 NAS），仅在您于客户端中主动勾选「允许局域网/自托管 HTTP 明文节点」开关后方才放行，并明确提示明文传输风险。
   - **数据保留与撤回/永久删除权**：本地数据仅保存于您的设备直至您清除数据或卸载应用；云端数据仅在您的账号存续期间保留于您自行选择的同步服务器。您可随时取消勾选任意同步类别、退出登录（保留本地个人词库），或随时在五端任意客户端点击 **「永久注销并删除账号」**（调用 `DELETE /v1/account/me`），立即从同步服务器永久删除您的账号、邮箱、设备记录及全部云端同步数据。

---

## English Privacy Policy

**XingYu IME is a trilingual (Chinese / English / Japanese) cross-platform input method (free & open-source under Apache-2.0 on Windows, macOS, and Android; distributed as a one-time paid app on the Apple App Store for iPhone & iPad) built with zero telemetry, zero ads, and offline-first privacy across all platforms.**

1. **Zero Telemetry & Offline-First Core**: XingYu IME contains no analytics, advertising SDKs, crash trackers, or background keystroke logging. All typing—Quanpin, 8 Shuangpin schemes, full Japanese Romaji/Kana, Taiwan Traditional conversion, accented European letters, emoji/flag candidates, and local frequency learning—runs 100% locally on-device.
2. **Strict Personal Dictionary Isolation**: Your learned word frequencies, pinned/deleted candidate preferences, and personal custom phrases are stored **locally on your device by default**. Zero personal dictionaries are included in the public repository. If you opt into self-hosted sync, your personal dictionary syncs privately under your own account only and is never shared with other users.
3. **Optional Specialty Dictionaries (On-Demand Only)**: Seven official Wanxiang specialty dictionaries (`huaxue`, `yixue`, `yaopin`, `wuzhong`, `shici`, `fangyan`, `taifeng`; CC-BY-4.0) are offered in Settings. None are fetched automatically; downloading occurs over HTTPS from GitHub (`raw.githubusercontent.com/amzxyz/rime-wanxiang-data`) strictly when you click Install, and each can be removed at any time.
4. **Password & Sensitive Input Isolation**: Windows TSF (`InputScope`), macOS (`IsSecureEventInputEnabled`), Android (`TYPE_TEXT_VARIATION_PASSWORD`), and iOS/iPadOS (`isSecureTextEntry`) automatically detect password/PIN/sensitive fields and completely bypass composition, frequency learning, and AI features.
5. **iOS / iPadOS "Allow Full Access"**: Full Access is **not required** for core offline typing. It is only needed if you explicitly opt into on-demand AI conversion or App Group exchange with the Host App. Host authentication tokens (`auth_session.json`) and AI API tokens remain strictly inside the Host App's private sandbox and are never copied into the Keyboard Extension's App Group container.
6. **Opt-In AI Mixed Input (Off by Default, Per-Device Authorization)**: Disabled by default. Keystrokes are never transmitted unless you manually enable AI on that device, configure your own inference endpoint (e.g., self-hosted NAS, local Ollama, or OpenAI-compatible server), and explicitly press `Tab` / `✨AI`. Only the following JSON fields are sent to your configured endpoint: `raw_code`, `mode`, `input_mode`, `shuangpin_scheme`, and optional `context` (**omitted completely on iOS/iPadOS Keyboard Extension**—never reads surrounding document text) and `rejected_outputs` (for re-roll exclusions).
   - **Self-Hosted / User-Supplied AI Endpoint Protection, Retention & Withdrawal (Apple Guideline 5.1.1(i))**: XingYu IME operates no hosted AI backend and bundles no third-party AI SDK. This opt-in feature is designed for **user-owned local or private-LAN self-hosted inference servers** (such as local Ollama or an on-premise NAS model), where the user maintains full, equivalent-or-stronger data protection, zero third-party retention, and immediate deletion control. If you voluntarily enter an external third-party OpenAI-compatible API endpoint of your choice, you do so directly under your own account and must ensure that provider offers equal or greater privacy protection; you may withdraw consent immediately at any time by disabling AI Mixed Input or clearing the endpoint URL in Settings. Per-device AI opt-in, endpoint URL, and `api_token` are never uploaded to or overwritten by cloud sync.
7. **Optional Self-Hosted Cloud Sync — Data Collected, Transport Security, Retention & Deletion Rights (Apple Guideline 5.1.1(i) & 5.1.1(v))**:
   - **Account & Device Fields**: Only if you explicitly register/sign in on a self-hosted sync server does that server store your `username`, `email`, Argon2id password hash, and device metadata (`device_id`, `device_name`, `platform`).
   - **Per-Category User Consent (Enforced on Both Upload & Download)**: All five platforms (Windows, macOS, Android, iOS, iPadOS) provide separate opt-in toggles enforced by both client upload filtering and server download filtering:
     1. Input scheme & appearance settings (strictly excluding local AI opt-in/endpoint/token, sync URL, and per-device app compatibility lists);
     2. Candidate pin/order/delete CRDT preferences (and personal custom phrases only when this category is enabled);
     3. Personal learned word-frequency snapshot (Base64 JSON, strictly scoped to your account).
   - **Transport Security (HTTPS/TLS Default + Explicit LAN HTTP Opt-In)**: Sync and auth endpoints enforce **HTTPS/TLS by default**. Loopback (`localhost`, `127.0.0.1`, `::1`) permits local HTTP for self-testing; private LAN HTTP endpoints (RFC1918 private IPs or `.local` hosts) are blocked by default and allowed **only** if you explicitly enable the client's *"Allow Private LAN HTTP"* toggle, acknowledging cleartext LAN transport.
   - **Data Retention, Consent Withdrawal & Account Deletion**: Local data remains on-device until cleared or uninstalled. Synced data is retained on your chosen self-hosted server only while your account exists. You may revoke any sync category at any time, sign out (keeping local personal dictionaries on-device), or permanently delete your account, email, device bindings, and all synced server records from any client via **Delete Account** (`DELETE /v1/account/me`).

For security or privacy inquiries, please open an issue on our GitHub repository.
