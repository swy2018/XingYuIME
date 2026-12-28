# 星语输入法 Apple 平台构建与分发说明 (macOS Universal2 & App Store)

本指南说明本公开仓库中 **macOS Universal2 (Intel + Apple Silicon)** 的本地构建、签名与公证流程；**iPhone / iPad 版**为 App Store 商业买断版（$0.99 一次性买断，无广告无订阅），源码由维护者私有维护，最终用户请直接前往 [Apple App Store](https://apps.apple.com/app/id6853008420) 下载。

## 1. 架构与分发摘要

| 平台 | 分发渠道 | 架构 | 说明 |
|---|---|---|---|
| **macOS (13+)** | GitHub Releases (免费开源，公证 `.zip`) | Universal2 (`arm64` + `x86_64`) | Apple `InputMethodKit` 输入法须安装至 `~/Library/Input Methods/XingYuIME.app`（Mac App Store 沙盒不允许 IMK 注册），支持 Developer ID 签名、`notarytool` 公证与内置 SHA-256 自更新 |
| **iPhone / iPad (iOS / iPadOS 16+)** | [Apple App Store](https://apps.apple.com/app/id6853008420)（$0.99 一次性买断） | `arm64` | 键盘扩展默认完全离线可用（不强制开启「允许完全访问」）；含 iPad 全宽专业布局；随 App Store 自动更新 |

## 2. 在 macOS 上构建公开版 macOS Universal2

```bash
# 1. 安装 Rust macOS 目标与 XcodeGen
rustup target add aarch64-apple-darwin x86_64-apple-darwin
brew install xcodegen

# 2. 编译 macOS Universal2 XCFramework
chmod +x platforms/apple/scripts/build_xcframework.sh
./platforms/apple/scripts/build_xcframework.sh macos

# 3. 生成 XingYuIME.xcodeproj（公开仓库包含 XingYuIME_macOS 目标）
cd platforms/apple && xcodegen generate
```

## 3. macOS Universal2 安装与公证分发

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
