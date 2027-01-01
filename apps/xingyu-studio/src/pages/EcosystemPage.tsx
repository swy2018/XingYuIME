import React from "react";
import { BookMarked, Cpu, Download, Globe, RefreshCw, ShieldCheck, Smartphone, Terminal } from "lucide-react";
import { SwitchRow } from "../components/SwitchRow";
import type {
  AdvancedSettings,
  AppUpdateInfo,
  AppUpdateProgress,
  AssetUpdateProgress,
  AssetUpdateReport,
  AutoUpdateStatusView,
  ExtraDictStatus,
  XingYuSettings,
} from "../types";

interface EcosystemPageProps {
  platform: string;
  appVersion: string;
  dataDir: string;
  deviceId: string;
  serverRunning: boolean;
  settings: XingYuSettings;
  updateInfo: AppUpdateInfo | null;
  updateProgress: AppUpdateProgress | null;
  checkingUpdate: boolean;
  installingUpdate: boolean;
  autoUpdateStatus: AutoUpdateStatusView | null;
  dictUpdateProgress: AssetUpdateProgress | null;
  modelUpdateProgress: AssetUpdateProgress | null;
  updatingDicts: boolean;
  updatingModels: boolean;
  onCheckUpdate: () => void;
  onInstallUpdate: () => void;
  onPatchAdvanced: (patch: Partial<AdvancedSettings>) => void;
  onUpdateExtraDicts: (
    dictIds?: string[]
  ) => Promise<{ report: AssetUpdateReport; dicts: ExtraDictStatus[]; reload_failed?: boolean } | null>;
  onUpdateModels: () => Promise<AssetUpdateReport | null>;
}

function fmtLastCheckTime(ms?: number): string {
  if (!ms || ms <= 0) return "尚未检查";
  try {
    return new Date(ms).toLocaleString("zh-CN", {
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return "已检查";
  }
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
    return "蘇晚顏軟體工作室";
  }
  if (lang.startsWith("ja")) {
    return "Su Wanyan Software Studio";
  }
  if (lang.startsWith("zh")) {
    return "苏晚颜软件工作室";
  }
  return "Su Wanyan Software Studio";
}

const PLATFORMS = [
  {
    name: "Windows 10 / 11",
    stack: "桌面原生候选窗 · 全拼/双拼、日语输入、本地 AI 混输与离线语音听写",
    status: "免费开源",
    ready: true,
  },
  {
    name: "macOS 13+",
    stack: "支持 Apple Silicon 与 Intel · 中英日混输、自定义皮肤与离线语音听写",
    status: "免费开源",
    ready: true,
  },
  {
    name: "Android 9+",
    stack: "26 键与九宫格 · 日语 12 键滑动输入 · 离线基础语音听写",
    status: "免费开源",
    ready: true,
  },
  {
    name: "iPhone & iPad",
    stack: "iOS / iPadOS 16+ · 原生 iCloud 与端到端加密同步",
    status: "App Store · $0.99",
    ready: true,
  },
];

const AssetProgressCard: React.FC<{
  label: string;
  progress: AssetUpdateProgress;
}> = ({ label, progress }) => (
  <div
    role="status"
    aria-live="polite"
    className={`progress-panel ${progress.stage === "error" ? "is-error" : ""}`}
  >
    <div className="progress-head">
      <span style={{ fontWeight: 600 }}>
        <span className="badge badge-accent" style={{ marginInlineEnd: 8 }}>
          {label}
        </span>
        {progress.message}
      </span>
      <span className="progress-meta">
        {progress.total > 0 ? `${progress.current_index}/${progress.total} · ` : ""}
        {Math.round(Math.max(0, Math.min(100, progress.percent)))}%
      </span>
    </div>
    {progress.stage !== "error" && (
      <div
        className="progress-track"
        role="progressbar"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(Math.max(0, Math.min(100, progress.percent)))}
      >
        <div
          className="progress-fill"
          style={{ width: `${Math.max(2, Math.min(100, progress.percent))}%` }}
        />
      </div>
    )}
  </div>
);

export const EcosystemPage: React.FC<EcosystemPageProps> = ({
  platform,
  appVersion,
  dataDir,
  deviceId,
  serverRunning,
  settings,
  updateInfo,
  updateProgress,
  checkingUpdate,
  installingUpdate,
  autoUpdateStatus,
  dictUpdateProgress,
  modelUpdateProgress,
  updatingDicts,
  updatingModels,
  onCheckUpdate,
  onInstallUpdate,
  onPatchAdvanced,
  onUpdateExtraDicts,
  onUpdateModels,
}) => {
  const sizeMb =
    updateInfo && updateInfo.installer_size > 0
      ? `${(updateInfo.installer_size / (1024 * 1024)).toFixed(1)} MB`
      : "";
  const appUpdaterSupported = platform === "windows" && (autoUpdateStatus?.app_supported ?? true);
  const autoUpdateApp = settings.advanced.auto_update_app ?? autoUpdateStatus?.auto_update_app ?? true;
  const autoUpdateDicts = settings.advanced.auto_update_dicts ?? autoUpdateStatus?.auto_update_dicts ?? true;
  const autoUpdateModels = settings.advanced.auto_update_models ?? autoUpdateStatus?.auto_update_models ?? true;
  const intervalHours = settings.advanced.app_update_interval_hours ?? autoUpdateStatus?.app_update_interval_hours ?? 8;

  const showDictProgress =
    dictUpdateProgress &&
    (updatingDicts || dictUpdateProgress.stage === "done" || dictUpdateProgress.stage === "error");
  const showModelProgress =
    modelUpdateProgress &&
    (updatingModels || modelUpdateProgress.stage === "done" || modelUpdateProgress.stage === "error");

  return (
    <div className="stack">
      <div className="page-head">
        <div>
          <h1 className="page-title">更新与关于</h1>
          <p className="page-desc">
            管理软件、扩展词库与本地模型的自动更新，查看跨平台支持与运行环境。
          </p>
        </div>
      </div>

      {/* Software & Asset Updates */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
            <RefreshCw size={17} style={{ color: "var(--accent)" }} />
            <h2 className="card-title">版本与更新</h2>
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
                  : `当前版本 v${appVersion}`}
            </div>
            <div style={{ fontSize: 12.5, color: "var(--text-secondary)", marginTop: 4 }}>
              {appUpdaterSupported
                ? "更新过程自动保留您的个人词库与设置，并在安装前校验安装包完整性。"
                : "当前平台的软件更新通过系统应用商店或官方安装包提供。"}
            </div>
            {appUpdaterSupported && (
              <div style={{ fontSize: 12, color: "var(--text-muted)", marginTop: 4 }}>
                上次检查：{fmtLastCheckTime(autoUpdateStatus?.state.last_app_check_ms)}
              </div>
            )}
          </div>
          <div style={{ display: "flex", gap: 8, flexShrink: 0 }}>
            {appUpdaterSupported && (
              <>
                <button
                  type="button"
                  className="btn"
                  disabled={checkingUpdate || installingUpdate}
                  onClick={onCheckUpdate}
                >
                  <RefreshCw size={14} />
                  {checkingUpdate ? "检查中…" : "检查更新"}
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
                          ? "校验中…"
                          : updateProgress?.stage === "launching"
                            ? "启动中…"
                            : "下载中…"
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
              <span style={{ fontWeight: 600 }}>{updateProgress.message}</span>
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

        {/* Auto-update schedule toggles */}
        <div
          className="switch-list"
          style={{ marginTop: 14, paddingTop: 10, borderTop: "1px solid var(--border-subtle)" }}
        >
          {appUpdaterSupported && (
            <SwitchRow
              title="自动检查并更新软件"
              description={`每 ${intervalHours} 小时检查一次新版本，发现更新后提示下载安装`}
              checked={autoUpdateApp}
              onChange={(v) => onPatchAdvanced({ auto_update_app: v })}
            />
          )}
          <SwitchRow
            title="自动更新已安装的扩展词库"
            description="每日检查已安装的扩展词库更新，不会下载未安装词库"
            checked={autoUpdateDicts}
            onChange={(v) => onPatchAdvanced({ auto_update_dicts: v })}
          />
          <SwitchRow
            title="自动更新已安装的 AI 与语音模型"
            description="每日检查已部署的本地模型组件更新"
            checked={autoUpdateModels}
            onChange={(v) => onPatchAdvanced({ auto_update_models: v })}
          />
        </div>

        {/* Manual extra dict & model update actions + independent progress panels (UP08) */}
        <div style={{ marginTop: 10, borderTop: "1px solid var(--border-subtle)" }}>
          <div className="item-row" style={{ borderTop: "none" }}>
            <div style={{ display: "flex", alignItems: "flex-start", gap: 9 }}>
              <BookMarked size={15} style={{ color: "var(--accent)", marginTop: 3, flexShrink: 0 }} />
              <div style={{ minWidth: 0 }}>
                <div style={{ fontWeight: 600, fontSize: 13.5 }}>扩展词库</div>
                <div style={{ fontSize: 12.5, color: "var(--text-secondary)", marginTop: 2 }}>
                  上次检查：{fmtLastCheckTime(autoUpdateStatus?.state.last_dict_update_ms)}
                  {autoUpdateStatus?.state.last_dict_summary
                    ? ` · ${autoUpdateStatus.state.last_dict_summary}`
                    : ""}
                </div>
              </div>
            </div>
            <button
              type="button"
              className="btn btn-sm"
              disabled={updatingDicts}
              onClick={() => void onUpdateExtraDicts()}
            >
              <RefreshCw size={13} />
              {updatingDicts ? "更新中…" : "检查词库更新"}
            </button>
          </div>
          {showDictProgress && dictUpdateProgress && (
            <AssetProgressCard label="词库更新" progress={dictUpdateProgress} />
          )}

          <div className="item-row">
            <div style={{ display: "flex", alignItems: "flex-start", gap: 9 }}>
              <Cpu size={15} style={{ color: "var(--accent)", marginTop: 3, flexShrink: 0 }} />
              <div style={{ minWidth: 0 }}>
                <div style={{ fontWeight: 600, fontSize: 13.5 }}>AI 与语音模型</div>
                <div style={{ fontSize: 12.5, color: "var(--text-secondary)", marginTop: 2 }}>
                  上次检查：{fmtLastCheckTime(autoUpdateStatus?.state.last_model_update_ms)}
                  {autoUpdateStatus?.state.last_model_summary
                    ? ` · ${autoUpdateStatus.state.last_model_summary}`
                    : ""}
                </div>
              </div>
            </div>
            <button
              type="button"
              className="btn btn-sm"
              disabled={updatingModels}
              onClick={() => void onUpdateModels()}
            >
              <RefreshCw size={13} />
              {updatingModels ? "更新中…" : "检查模型更新"}
            </button>
          </div>
          {showModelProgress && modelUpdateProgress && (
            <AssetProgressCard label="模型更新" progress={modelUpdateProgress} />
          )}
        </div>
      </section>

      {/* Platform Matrix */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
            <Globe size={17} style={{ color: "var(--accent)" }} />
            <h2 className="card-title">跨平台支持</h2>
          </div>
        </div>

        <div>
          {PLATFORMS.map((p) => (
            <div key={p.name} className="item-row">
              <div style={{ flex: "1 1 auto", minWidth: 0 }}>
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
            <h2 className="card-title">隐私与许可</h2>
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
              本地隐私
            </div>
            <p style={{ fontSize: 12.5, color: "var(--text-secondary)", marginTop: 6 }}>
              输入解码、词频学习与短语记忆均在本地离线完成，密码输入框不留存任何内容；无广告、无遥测上报，跨设备同步默认关闭。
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
              开源许可
            </div>
            <p style={{ fontSize: 12.5, color: "var(--text-secondary)", marginTop: 6 }}>
              {studioCreditLabel()} · Copyright © 2026 Wanyan Su。核心代码基于 Apache-2.0 开源协议发布，完整第三方许可声明请参阅 THIRD_PARTY_NOTICES.md。
            </p>
          </div>
        </div>
      </section>

      {/* Local Diagnostics */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
            <Terminal size={17} style={{ color: "var(--text-secondary)" }} />
            <h2 className="card-title">运行环境</h2>
          </div>
        </div>
        <div className="item-row">
          <span style={{ color: "var(--text-secondary)" }}>版本与平台</span>
          <span className="code-chip">v{appVersion} · {platform}</span>
        </div>
        <div className="item-row">
          <span style={{ color: "var(--text-secondary)" }}>输入法服务状态</span>
          <span className={`badge ${serverRunning ? "badge-ok" : "badge-muted"}`}>
            {serverRunning ? "运行中" : "待机"}
          </span>
        </div>
        <div className="item-row">
          <span style={{ color: "var(--text-secondary)" }}>设备标识</span>
          <span className="code-chip">{deviceId}</span>
        </div>
        <div className="item-row">
          <span style={{ color: "var(--text-secondary)" }}>本地数据目录</span>
          <span className="code-chip">{dataDir}</span>
        </div>
      </section>
    </div>
  );
};
