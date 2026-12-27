# 星语输入法 Apple 上架与发布指南 (App Store & macOS Universal2)

本指南覆盖 **iPhone / iPad App Store 免费上架** 与 **macOS Universal2 (Intel + Apple Silicon) 公证分发** 的全部技术与合规项。

## 1. 架构与合规摘要

| 平台 | 分发渠道 | 架构 | 沙盒与合规要点 |
|---|---|---|---|
| **iPhone (iOS 16+)** | Apple App Store (免费) | `arm64` | 键盘扩展默认完全离线可用（不强制开启「允许完全访问」）；内存 < 20 MB；内置 `PrivacyInfo.xcprivacy`；内嵌应用内账号永久注销 (`DELETE /v1/account/me`) 符合 Guideline 5.1.1(v) |
| **iPad (iPadOS 16+)** | Apple App Store (免费，同一 Universal 包) | `arm64` | 自适应 iPad 全宽专业键盘（独立数字行、`Tab ✨AI`、`[` `]` 以词定字、收起键盘键） |
| **macOS (13+)** | GitHub Releases (`.dmg`/`.pkg` 公证) | Universal2 (`arm64` + `x86_64`) | Apple `InputMethodKit` 输入法须安装至 `~/Library/Input Methods/XingYuIME.app`（Mac App Store 沙盒不允许 IMK 注册），支持 Developer ID 签名与 `notarytool` 公证 |

## 2. 在 macOS 上构建 XCFramework 与 Xcode 工程

```bash
# 1. 安装 Rust Apple 目标与 XcodeGen
rustup target add \
  aarch64-apple-darwin x86_64-apple-darwin \
  aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios
brew install xcodegen

# 2. 编译 3-Slice Universal XCFramework（永不混用真机与模拟器 arm64）
chmod +x platforms/apple/scripts/build_xcframework.sh
./platforms/apple/scripts/build_xcframework.sh all

# 3. 生成 XingYuIME.xcodeproj
cd platforms/apple && xcodegen generate
```

## 3. App Store Connect (iPhone + iPad) 上架步骤

1. **Apple Developer 证书与标识符**：
   - 在 Developer Portal 创建 App Group（如 `group.com.yourteam.xingyuime`），并更新 `project.yml`、两个 `Info.plist` (`XingYuAppGroupIdentifier`) 和两个 `.entitlements` 中的 Bundle ID / App Group ID。
   - 分别为宿主 App (`com.yourteam.xingyuime`) 与键盘扩展 (`com.yourteam.xingyuime.keyboard`) 启用同一个 App Group。
2. **Xcode 26 / iOS 26 SDK Archive & Upload**：
   - App Store Connect 要求使用 **Xcode 26 及 iOS 26 SDK** 构建归档；本仓库 GitHub Actions 已包含 `ios-ipados-xcode26-archive` (`macos-26` Runner) 持续验证真机 `.xcarchive` 归档编译。
   - 在本地 Mac Xcode 26 中选择 Scheme `XingYuIME_iOS` → `Any iOS Device (arm64)` → `Product → Archive` → `Distribute App → App Store Connect`。
3. **App Privacy（隐私标签）填写建议**：
   - **是否追踪用户**：否 (`NSPrivacyTracking = false`)。
   - **是否收集数据**：如果仅作为离线输入法且不运营官方强制云端（仅支持用户自托管同步节点），选择 **Data Not Collected**；若未来运营官方公开同步服务器，需如实勾选「联系信息（邮箱）与用户内容（用户配置/词库）— 不关联追踪、仅用于 App 功能」。
4. **App Review 审核备注（Review Notes）**：
   - 明确说明：键盘在 **未开启「允许完全访问」** 时即可 100% 离线完成全拼/双拼/日语/繁简/表情输入；「允许完全访问」仅用于用户自行配置的 AI 混输或自托管云同步，且绝不上传密码框输入。
   - 账号注销路径：**AI与同步 → 永久注销并删除账号**（直接调用 `DELETE /v1/account/me` 永久删除）。

## 4. macOS Universal2 安装与公证分发

发布工作流 `.github/workflows/release.yml` 支持自动 Developer ID 签名、`notarytool` 公证、`stapler` 装订与 `spctl` Gatekeeper 校验：
- 在仓库 Secrets 中配置以下 6 项即可自动产出已签名公证的 `XingYuIME-macOS-Universal2-signed-notarized.zip`：
  - `APPLE_DEVELOPER_ID_CERT_P12`（Base64 编码的 Developer ID Application `.p12` 证书）
  - `APPLE_DEVELOPER_ID_CERT_PASSWORD`
  - `APPLE_SIGNING_IDENTITY`（例如 `Developer ID Application: Your Name (TEAMID)`）
  - `APPLE_NOTARY_APPLE_ID`、`APPLE_NOTARY_PASSWORD`（App-Specific Password）、`APPLE_NOTARY_TEAM_ID`
- 若未配置上述 Secrets（如社区 Fork），工作流会明确产出标记为 `XingYuIME-macOS-Universal2-unsigned.zip` 的未签名社区构建包。

```bash
# 编译 Universal2 (Intel + Apple Silicon) Release 包
xcodebuild -project platforms/apple/XingYuIME.xcodeproj \
  -scheme XingYuIME_macOS -configuration Release \
  -derivedDataPath platforms/apple/build/macos build

# 本地安装测试
cp -R platforms/apple/build/macos/Build/Products/Release/XingYuIME.app ~/Library/Input\ Methods/
killall XingYuIME || true
# 注销并重新登录后，在「系统设置 → 键盘 → 输入法 → 编辑 → 添加」中启用「星语输入法」
```
