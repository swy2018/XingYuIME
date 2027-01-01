import React from "react";
import { Download, Globe, RefreshCw, ShieldCheck, Smartphone, Terminal } from "lucide-react";
import type { AppUpdateInfo, AppUpdateProgress } from "../types";

interface EcosystemPageProps {
  platform: string;
  appVersion: string;
  dataDir: string;
  deviceId: string;
  serverRunning: boolean;
  updateInfo: AppUpdateInfo | null;
  updateProgress: AppUpdateProgress | null;
  checkingUpdate: boolean;
  installingUpdate: boolean;
  onCheckUpdate: () => void;
  onInstallUpdate: () => void;
}

function fmtUpdateBytes(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function fmtUpdateSpeed(bps: number): string {
  if (bps >= 1024 * 1024) return `${(bps / (1024 * 1024)).toFixed(1)} MB/s`;
  if (bps >= 1024) return `${Math.round(bps / 1024)} KB/s`;
  return `${bps} B/s`;
}

function studioCreditLabel(): string {
  const lang = (
    (typeof navigator !== "undefined" && (navigator.languages?.[0] || navigator.language)) ||
    "zh-CN"
  ).toLowerCase();
  if (lang.startsWith("zh-tw") || lang.startsWith("zh-hk") || lang.startsWith("zh-mo") || lang.includes("hant")) {
    return "蘇晚顏軟體工作室出品";
  }
  if (lang.startsWith("ja")) {
    return "Su Wanyan Software Studio 制作";
  }
  if (lang.startsWith("zh")) {
    return "苏晚颜软件工作室出品";
  }
  return "Created by Su Wanyan Software Studio";
}

const PLATFORMS = [
  {
    name: "Windows 10 / 11",
    stack: "纯 Rust 自研内核 + x64/x86 双架构热更新 TSF · Direct2D 候选窗 · 离线神经整句 / 72.8 万词日语文节切分 & F6–F10 · SHA-256 自更新",
    status: "免费开源",
    ready: true,
  },
  {
    name: "Android 9 – 16",
    stack: "纯 Rust arm64-v8a (16KB 页对齐) · 26键/九宫格 T9 · 原生 12 键日语フリック · 12 万词英语三栏纠错 · 动态热区 · SHA-256 自更新",
    status: "免费开源",
    ready: true,
  },
  {
    name: "iPhone & iPad",
    stack: "iOS / iPadOS 16+ · 纯 Rust 离线内核 · 26键/九宫格 T9 · 12 键日语フリック · 英语三栏纠错 · 原生 iCloud 与四端 E2EE 同步",
    status: "App Store · $0.99",
    ready: true,
  },
  {
    name: "macOS 13+",
    stack: "Universal2 (Apple Silicon + Intel) · InputMethodKit · 离线神经整句 / 72.8 万词日语文节切分 & F6–F10 · Apple 公证自更新",
    status: "免费开源",
    ready: true,
  },
];

export const EcosystemPage: React.FC<EcosystemPageProps> = ({
  platform,
  appVersion,
  dataDir,
  deviceId,
  serverRunning,
  updateInfo,
  updateProgress,
  checkingUpdate,
  installingUpdate,
  onCheckUpdate,
  onInstallUpdate,
}) => {
  const sizeMb =
    updateInfo && updateInfo.installer_size > 0
      ? `${(updateInfo.installer_size / (1024 * 1024)).toFixed(1)} MB`
      : "";

  return (
    <div className="stack">
      <div className="page-head">
        <div>
          <h1 className="page-title">四端生态与版本更新</h1>
          <p className="page-desc">
            纯 Rust 从零自研新一代 AI 多语言输入法，独立引擎路线贯通桌面与移动四端（简繁中 / 英 / 日全功能混输）：Windows / macOS / Android 免费开源，iPhone / iPad 前往 App Store 买断下载，全端零广告零遥测。
          </p>
        </div>
      </div>

      {/* Built-in SHA-256 Verified Self-Updater */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
            <RefreshCw size={17} style={{ color: "var(--accent)" }} />
            <h2 className="card-title">软件版本与在线自更新</h2>
          </div>
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <span className="badge badge-muted">{studioCreditLabel()}</span>
            <span className="badge badge-accent">v{appVersion}</span>
          </div>
        </div>

        <div className="item-row" style={{ alignItems: "flex-start" }}>
          <div>
            <div style={{ fontWeight: 650 }}>
              {updateInfo?.has_update
                ? `发现新版本 v${updateInfo.latest_version}${sizeMb ? ` · ${sizeMb}` : ""}`
                : updateInfo
                  ? `当前已是最新版本 v${updateInfo.current_version}`
                  : `当前已安装星语输入法 v${appVersion}`}
            </div>
            <div style={{ fontSize: 12.5, color: "var(--text-secondary)", marginTop: 4 }}>
              {platform === "windows"
                ? "Windows 端从官方 GitHub Releases 拉取安装包，并在启动安装向导前强制执行流式 SHA-256 哈希校验；更新全程自动保留你的个人词库与设置。"
                : "Apple 平台随 App Store 自动推送更新；Windows 与 Android 端内置 SHA-256 校验自更新。"}
            </div>
            {updateInfo?.has_update && updateInfo.expected_sha256 && (
              <div style={{ fontSize: 11.5, color: "var(--text-secondary)", marginTop: 6, fontFamily: "monospace" }}>
                SHA-256: {updateInfo.expected_sha256.slice(0, 16)}…{updateInfo.expected_sha256.slice(-16)}
              </div>
            )}
          </div>
          <div style={{ display: "flex", gap: 8, flexShrink: 0 }}>
            {platform === "windows" && (
              <>
                <button
                  type="button"
                  className="btn"
                  disabled={checkingUpdate || installingUpdate}
                  onClick={onCheckUpdate}
                >
                  <RefreshCw size={14} />
                  {checkingUpdate ? "检查中..." : "检查更新"}
                </button>
                {updateInfo?.has_update && (
                  <button
                    type="button"
                    className="btn btn-primary"
                    disabled={checkingUpdate || installingUpdate}
                    onClick={onInstallUpdate}
                  >
                    <Download size={14} />
                    {installingUpdate
                      ? updateProgress && updateProgress.total_bytes > 0 && updateProgress.stage === "downloading"
                        ? `下载中 ${Math.round(updateProgress.percent)}%`
                        : updateProgress?.stage === "verifying"
                          ? "校验中..."
                          : updateProgress?.stage === "launching"
                            ? "启动中..."
                            : "下载校验中..."
                      : `更新至 v${updateInfo.latest_version}`}
                  </button>
                )}
              </>
            )}
          </div>
        </div>

        {updateProgress && (installingUpdate || updateProgress.stage === "done" || updateProgress.stage === "error") && (
          <div
            role="status"
            aria-live="polite"
            style={{
              marginTop: 12,
              padding: 12,
              borderRadius: 11,
              border: `1px solid ${
                updateProgress.stage === "error"
                  ? "var(--danger, #dc2626)"
                  : "color-mix(in srgb, var(--accent) 45%, transparent)"
              }`,
              background: "var(--bg-surface-subtle)",
            }}
          >
            <div
              style={{
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                gap: 10,
                flexWrap: "wrap",
                marginBottom: updateProgress.stage === "error" ? 0 : 8,
                fontSize: 13,
              }}
            >
              <span style={{ fontWeight: 600 }}>
                {updateProgress.message}
              </span>
              {updateProgress.stage === "downloading" && (
                <span
                  style={{
                    color: "var(--text-secondary)",
                    fontVariantNumeric: "tabular-nums",
                    fontSize: 12.5,
                  }}
                >
                  {updateProgress.total_bytes > 0
                    ? `${Math.round(updateProgress.percent)}% · ${fmtUpdateBytes(updateProgress.downloaded_bytes)} / ${fmtUpdateBytes(updateProgress.total_bytes)}`
                    : fmtUpdateBytes(updateProgress.downloaded_bytes)}
                  {updateProgress.speed_bps > 0 ? ` · ${fmtUpdateSpeed(updateProgress.speed_bps)}` : ""}
                </span>
              )}
              {(updateProgress.stage === "verifying" ||
                updateProgress.stage === "launching" ||
                updateProgress.stage === "done") && (
                <span style={{ color: "var(--accent)", fontWeight: 600, fontVariantNumeric: "tabular-nums" }}>
                  100%
                </span>
              )}
            </div>
            {updateProgress.stage !== "error" && (
              <div
                role="progressbar"
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={Math.round(Math.max(0, Math.min(100, updateProgress.percent)))}
                style={{
                  height: 7,
                  borderRadius: 99,
                  background: "var(--border-subtle)",
                  overflow: "hidden",
                }}
              >
                <div
                  style={{
                    height: "100%",
                    width: `${
                      updateProgress.stage === "downloading" && updateProgress.total_bytes === 0
                        ? 35
                        : Math.max(2, Math.min(100, updateProgress.percent))
                    }%`,
                    background: "var(--accent)",
                    transition: "width 0.2s ease",
                  }}
                />
              </div>
            )}
          </div>
        )}
      </section>

      {/* Platform Matrix */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
            <Globe size={17} style={{ color: "var(--accent)" }} />
            <h2 className="card-title">四端统一架构</h2>
          </div>
          <span className="badge badge-accent">共享 xingyu-core</span>
        </div>

        <div>
          {PLATFORMS.map((p) => (
            <div key={p.name} className="item-row">
              <div>
                <div style={{ fontWeight: 650 }}>{p.name}</div>
                <div style={{ fontSize: 12.5, color: "var(--text-secondary)" }}>
                  {p.stack}
                </div>
              </div>
              <span className={`badge ${p.ready ? "badge-ok" : "badge-muted"}`}>
                {p.status}
              </span>
            </div>
          ))}
        </div>
      </section>

      {/* Open-Source & Privacy Pledge */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
            <ShieldCheck size={17} style={{ color: "var(--ok)" }} />
            <h2 className="card-title">开源协议与隐私边界</h2>
          </div>
          <span className="badge badge-ok">Apache-2.0</span>
        </div>

        <div className="grid-2">
          <div
            style={{
              padding: 14,
              borderRadius: 11,
              background: "var(--bg-surface-subtle)",
              border: "1px solid var(--border-subtle)",
            }}
          >
            <div style={{ display: "flex", alignItems: "center", gap: 7, fontWeight: 650 }}>
              <ShieldCheck size={15} style={{ color: "var(--accent)" }} />
              零遥测与个人词库隔离
            </div>
            <p style={{ fontSize: 12.5, color: "var(--text-secondary)", marginTop: 6 }}>
              所有打字解码、词频与二元联想学习、置顶/删词记忆均在本地离线完成。Windows / macOS / Android 无需注册账号、100% 仅存本机；iPhone / iPad 通过 Apple 原生 iCloud 在本人设备间私有同步，密码框自动零留存。
            </p>
          </div>
          <div
            style={{
              padding: 14,
              borderRadius: 11,
              background: "var(--bg-surface-subtle)",
              border: "1px solid var(--border-subtle)",
            }}
          >
            <div style={{ display: "flex", alignItems: "center", gap: 7, fontWeight: 650 }}>
              <Smartphone size={15} style={{ color: "var(--accent)" }} />
              许可协议与第三方署名
            </div>
            <p style={{ fontSize: 12.5, color: "var(--text-secondary)", marginTop: 6 }}>
              {studioCreditLabel()} · Copyright © 2026 Wanyan Su。纯 Rust 从零自研跨平台引擎，Windows / macOS / Android 与核心源码以 Apache-2.0 协议永久免费开源，iOS / iPadOS 版在 App Store 以 $0.99 一次性买断分发；全端完整保留全部开源词库与第三方许可声明（详见 THIRD_PARTY_NOTICES.md）。
            </p>
          </div>
        </div>
      </section>

      {/* Local Diagnostics */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
            <Terminal size={17} style={{ color: "var(--text-secondary)" }} />
            <h2 className="card-title">本机运行环境</h2>
          </div>
        </div>
        <div className="item-row">
          <span style={{ color: "var(--text-secondary)" }}>当前版本与平台</span>
          <span className="code-chip">v{appVersion} · {platform}</span>
        </div>
        <div className="item-row">
          <span style={{ color: "var(--text-secondary)" }}>Windows 悬浮窗服务 (Named Pipe)</span>
          <span className={`badge ${serverRunning ? "badge-ok" : "badge-muted"}`}>
            {serverRunning ? "正在运行" : "待机（按需启动或体验演示）"}
          </span>
        </div>
        <div className="item-row">
          <span style={{ color: "var(--text-secondary)" }}>设备唯一标识</span>
          <span className="code-chip">{deviceId}</span>
        </div>
        <div className="item-row">
          <span style={{ color: "var(--text-secondary)" }}>本地配置目录</span>
          <span className="code-chip">{dataDir}</span>
        </div>
      </section>
    </div>
  );
};
