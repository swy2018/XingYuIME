# 星语输入法 (XingYu IME) — App Store Connect 上架完整材料包 (iPhone & iPad)

> 对应已通过 GitHub Actions `macos-26` (Xcode 26 / iOS 26 SDK) 真机 `.xcarchive` 归档验证的 Universal iOS / iPadOS 工程 (`platforms/apple/project.yml`)。

---

## 1. 基本信息（App Information）

- **Primary Language**: Simplified Chinese (`zh-Hans`)
- **Additional Localizations**: English (U.S.) (`en-US`), Japanese (`ja`)
- **Category**: Primary `Utilities`（工具），Secondary `Productivity`（效率）
- **Price**: Free（免费，无内购、无广告、无订阅）
- **Support URL**: `https://swy2018.github.io/XingYuIME/`
- **Marketing URL**: `https://swy2018.github.io/XingYuIME/`
- **Privacy Policy URL**: `https://github.com/swy2018/XingYuIME/blob/main/PRIVACY.md`
- **Copyright**: `© 2026 XingYu IME Contributors (Apache-2.0)`
- **Age Rating**: `4+`（无暴力、无赌博、无广告追踪）

---

## 2. 三语商店元数据（直接复制粘贴至 App Store Connect）

### 简体中文 (`zh-Hans`)
- **名称 (App Name)**: `星语输入法`
- **副标题 (Subtitle)**: `开源中英日三语全拼双拼输入法`
- **宣传文本 (Promotional Text)**: `开源免费、零广告、零遥测的商业级中英日三语输入法。默认 100% 离线可用，支持全拼、8 套双拼、纯日语小假名、台湾繁体与万象 7 大专业词库。`
- **关键词 (Keywords)**: `输入法,双拼,小鹤双拼,日语输入法,繁体,拼音,离线键盘,三语,开源,万象词库`
- **应用描述 (Description)**:
```
星语输入法（XingYu IME）是一款免费开源（Apache-2.0）、零广告、零弹窗、零遥测的商业级中英日三语输入法，专为需要高频在中文、英文与日语间切换的专业人士与文字创作者打造。

【默认 100% 离线可用，无需开启「允许完全访问」】
星语将完整 Rust 输入法核心打包至本地：即使不开启「允许完全访问」，依然可以流畅使用全拼、8 套双拼、完整日语输入、台湾繁体转换与本机词频记忆。

【核心特性】
• 全拼与 8 套主流双拼：开箱即用全拼与超级简拼；内置小鹤、自然码、微软、智能 ABC、紫光、拼音加加、国标等 8 套主流双拼方案与 11 组模糊音，支持单键 a/e/o 直出（小鹤/自然码/微软等不冲突方案）。
• 纯正中·英·日三语输入：一键切换简体、台湾繁体、英文与完整日语输入法（支持 lla/xtsu 小假名与汉字假名转换）；长按元音快速输入欧洲变音字母（é à ü ñ ç）。
• iPad 专属宽屏专业键盘：独立数字行、Tab AI 混输键、[ / ] 以词定字键与一键收起键盘。
• 7 大万象官方可选专业词库：在宿主 App 中按需一键安装化学、医学、药品、动植物物种、诗词大全、国内方言、台风命名 7 套专业词库（CC-BY-4.0），安装后离线可用。
• 个人词库严格隔离：未登录时个人词频与置顶记忆 100% 仅保存在本机；登录自托管同步服务器后按账号物理隔离，绝不共享给其他用户，并支持随时在应用内一键永久注销删除账号。
• 可选私有 AI 混输：支持连接用户自托管的本地或局域网模型处理中英日超长混输句；密码框自动硬件旁路，绝不记录或上传。
```

### English (`en-US`)
- **App Name**: `XingYu IME`
- **Subtitle**: `Open-Source CN/EN/JP Keyboard`
- **Promotional Text**: `Free, open-source, zero-ad, zero-telemetry trilingual (Chinese, English & Japanese) keyboard. 100% offline by default with Quanpin, 8 Shuangpin schemes, Japanese kana/kanji, and 7 specialty dictionaries.`
- **Keywords**: `chinese keyboard,pinyin,shuangpin,japanese keyboard,ime,offline keyboard,open source,trilingual,xiaohe`
- **Description**:
```
XingYu IME is a free, open-source (Apache-2.0), zero-ad, zero-telemetry trilingual keyboard built for professionals who switch seamlessly between Chinese (Simplified & Taiwan Traditional), English, and Japanese.

100% Offline-First — No "Allow Full Access" Required
The complete Rust IME engine runs directly inside the keyboard extension. Full Quanpin, 8 Shuangpin schemes, Japanese kana/kanji input, Taiwan Traditional conversion, and local frequency learning all work offline without turning on Allow Full Access.

Key Features:
• Quanpin & 8 Shuangpin Schemes: Super-shorthand Quanpin plus 8 mainstream Shuangpin schemes (Xiaohe, Ziranma, Microsoft, ABC, Ziguang, Jiajia, GuoBiao, etc.) with single-key a/e/o vowel support and 11 fuzzy pinyin pairs.
• True CN · EN · JP Input: One-tap switching between Simplified Chinese, Taiwan Traditional, English, and full Japanese input (with small kana lla/xtsu and kanji conversion), plus long-press accented Latin letters.
• Dedicated iPad Pro Layout: Full-width iPad keyboard featuring a dedicated number row, bracket partial-word commit ([ / ]), and dismiss key.
• 7 Optional Specialty Dictionaries: Install Chemistry, Medicine, Pharmaceuticals, Flora & Fauna, Classical Poetry, Dialects, and Typhoon dictionaries (CC-BY-4.0) on demand in the host app for offline lookup.
• Strict Privacy & Account Isolation: Personal word frequency and pins stay local by default; optional self-hosted sync isolates data strictly per account and supports permanent in-app account deletion.
```

### 日本語 (`ja`)
- **App Name**: `星語入力 · XingYu IME`
- **Subtitle**: `無料オープンソース日中英キーボード`
- **Promotional Text**: `広告・テレメトリ一切なしのオープンソース日中英3言語キーボード。「フルアクセスを許可」不要で完全オフライン動作。全拼・8種の双拼・小仮名対応日本語入力・7種の専門辞書に対応。`
- **Keywords**: `中国語キーボード,ピンイン,双拼,日本語入力,オープンソース,オフライン,多言語,台湾繁体,IME`

---

## 3. App Privacy（隐私营养标签）填报指引

- **NSPrivacyTracking**: `No`（不跨 App/网站追踪用户，与 `PrivacyInfo.xcprivacy` 一致）
- **Data Collection**:
  - 由于星语输入法为开源软件且不运营强制官方服务器（云同步与 AI 均为用户自托管、默认关闭），在 App Store Connect 的 App Privacy 中勾选 **Data Not Collected**（若您未来部署公开托管同步服务器，再如实更新为「联系信息（邮箱）+ 用户内容（配置/词库）— 仅用于 App 功能、不用于追踪」）。

---

## 4. App Review Notes（审核备注 — 建议中英双语粘贴）

```
Thank you for reviewing XingYu IME (Apache-2.0 open-source trilingual keyboard).

1. Offline-First & Full Access Compliance (Guideline 2.5.1 / 5.1.1):
   - The keyboard extension works 100% offline WITHOUT enabling "Allow Full Access" (Quanpin, 8 Shuangpin schemes, Japanese kana/kanji, Taiwan Traditional, and local candidate learning).
   - "Allow Full Access" is strictly optional and ONLY used if the user configures their own self-hosted AI transliteration server or self-hosted sync server.
   - Secure/password text fields (`isSecureTextEntry`) automatically bypass the engine and never learn or transmit input.

2. No Forced Account & In-App Account Deletion (Guideline 5.1.1(v)):
   - No login is required to use the app or keyboard.
   - Users who optionally sign into a self-hosted sync server can permanently delete their account and all synced cloud data directly in the Host App under: "账号与同步" (Account & Sync) → "永久注销并删除账号" (calls `DELETE /v1/account/me`).
```

---

## 5. 上架执行命令（在已登录 Apple Developer 的 macOS / Xcode 26 上执行）

> **前置修改（一次性）**：在 Apple Developer Portal 注册您自己的 Team ID、Bundle ID 与 App Group（如 `group.com.<yourteam>.xingyuime`），并将 `platforms/apple/project.yml`、`Info.plist` 和 `.entitlements` 中的 `com.xingyuime.*` / `group.com.xingyuime.shared` 替换为您的专属 ID。

```bash
# 1. 拉取仓库并编译 3-Slice Universal XCFramework
git clone https://github.com/swy2018/XingYuIME.git && cd XingYuIME
rustup target add aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios aarch64-apple-darwin x86_64-apple-darwin
brew install xcodegen
./platforms/apple/scripts/build_xcframework.sh all
cd platforms/apple && xcodegen generate

# 2. 打开 Xcode 26 配置 Signing & Capabilities（Team + App Group）
open XingYuIME.xcodeproj
# 选择 Scheme: XingYuIME_iOS -> Any iOS Device (arm64) -> Product -> Archive -> Distribute App -> App Store Connect

# 或使用命令行一键归档与上传（需准备 App Store Connect API Key .p8）:
xcodebuild -project XingYuIME.xcodeproj -scheme XingYuIME_iOS -configuration Release \
  -destination 'generic/platform=iOS' -archivePath build/XingYuIME_iOS.xcarchive \
  DEVELOPMENT_TEAM="<YOUR_TEAM_ID>" archive
xcodebuild -exportArchive -archivePath build/XingYuIME_iOS.xcarchive \
  -exportOptionsPlist ExportOptions-AppStore.plist -exportPath build/export
xcrun altool --upload-app -f build/export/XingYuIME.ipa -t ios \
  --apiKey "<ASC_KEY_ID>" --apiIssuer "<ASC_ISSUER_ID>"
```
