import React, { useCallback, useEffect, useRef, useState } from "react";
import {
  Activity,
  CheckCircle2,
  Cpu,
  Download,
  HardDrive,
  Play,
  RefreshCw,
  Sparkles,
  Square,
  Trash2,
  XCircle,
  Zap,
} from "lucide-react";
import { api } from "../api";
import { SwitchRow } from "../components/SwitchRow";
import type {
  AdvancedSettings,
  AiHealthReport,
  AiSettings,
  AssetUpdateProgress,
  AssetUpdateReport,
  AutoUpdateStatusView,
  LocalAiActionResponse,
  LocalAiDeployResponse,
  LocalAiModelView,
  LocalAiQuickTestResult,
  LocalAiStatus,
  XingYuSettings,
} from "../types";

interface AiPageProps {
  settings: XingYuSettings;
  autoUpdateStatus: AutoUpdateStatusView | null;
  modelUpdateProgress: AssetUpdateProgress | null;
  updatingModels: boolean;
  modelsUpdatedVersion: number;
  onPatchAi: (patch: Partial<AiSettings>) => void;
  onPatchAdvanced: (patch: Partial<AdvancedSettings>) => void;
  onTestAi: (endpoint: string, token: string) => Promise<AiHealthReport>;
  onDeployLocalAi: (
    modelId: string,
    mirrorMode: "auto" | "hf",
    gpuMode: "auto" | "cpu"
  ) => Promise<LocalAiDeployResponse>;
  onStopLocalAi: () => Promise<LocalAiActionResponse>;
  onDeleteLocalAiModel: (modelId: string) => Promise<LocalAiActionResponse>;
  onUninstallLocalAiRuntime: () => Promise<LocalAiActionResponse>;
  onUpdateModels: () => Promise<AssetUpdateReport | null>;
}

function fmtModelCheckTime(ms?: number): string {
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

function fmtBytes(bytes: number): string {
  if (!bytes || bytes <= 0) return "0 MB";
  if (bytes >= 1024 * 1024 * 1024) {
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  }
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function fmtSpeed(bps: number): string {
  if (!bps || bps <= 0) return "";
  if (bps >= 1024 * 1024) return `${(bps / (1024 * 1024)).toFixed(1)} MB/s`;
  return `${(bps / 1024).toFixed(0)} KB/s`;
}

function fitBadgeClass(fit: string): string {
  if (fit === "recommended") return "badge-accent";
  if (fit === "supported") return "badge-ok";
  if (fit === "tight") return "badge-muted";
  return "badge-danger";
}

export const AiPage: React.FC<AiPageProps> = ({
  settings,
  autoUpdateStatus,
  modelUpdateProgress,
  updatingModels,
  modelsUpdatedVersion,
  onPatchAi,
  onPatchAdvanced,
  onTestAi,
  onDeployLocalAi,
  onStopLocalAi,
  onDeleteLocalAiModel,
  onUninstallLocalAiRuntime,
  onUpdateModels,
}) => {
  const ai = settings.ai;
  const [testing, setTesting] = useState(false);
  const [report, setReport] = useState<AiHealthReport | null>(null);

  // One-click local AI state
  const [localStatus, setLocalStatus] = useState<LocalAiStatus | null>(null);
  const [loadingLocal, setLoadingLocal] = useState(true);
  const [deployingId, setDeployingId] = useState<string | null>(null);
  const [mutatingLocal, setMutatingLocal] = useState(false);
  const [mirrorMode, setMirrorMode] = useState<"auto" | "hf">("auto");
  const [gpuMode, setGpuMode] = useState<"auto" | "cpu">("auto");
  const [localNotice, setLocalNotice] = useState<{ text: string; isError?: boolean } | null>(null);
  const [quickSample, setQuickSample] = useState(
    "mingtian shangwu de huiyi gai dao shi dian le, please check calendar"
  );
  const [quickTesting, setQuickTesting] = useState(false);
  const [quickResult, setQuickResult] = useState<LocalAiQuickTestResult | null>(null);
  const pollTimerRef = useRef<number | null>(null);

  const refreshLocalStatus = useCallback(async () => {
    try {
      const st = await api.localAiStatus();
      setLocalStatus(st);
      if (!st.task.busy) {
        setDeployingId((prev) => (prev && !st.task.busy ? prev : null));
      }
    } catch (e) {
      setLocalNotice({ text: `读取本机 AI 状态失败：${String(e)}`, isError: true });
    } finally {
      setLoadingLocal(false);
    }
  }, []);

  useEffect(() => {
    refreshLocalStatus();
  }, [refreshLocalStatus, modelsUpdatedVersion]);

  const isBusy = Boolean(deployingId || mutatingLocal || updatingModels || localStatus?.task.busy);

  useEffect(() => {
    if (!isBusy) {
      if (pollTimerRef.current !== null) {
        window.clearInterval(pollTimerRef.current);
        pollTimerRef.current = null;
      }
      return;
    }
    pollTimerRef.current = window.setInterval(() => {
      api.localAiStatus().then(setLocalStatus).catch(() => {});
    }, 600);
    return () => {
      if (pollTimerRef.current !== null) {
        window.clearInterval(pollTimerRef.current);
        pollTimerRef.current = null;
      }
    };
  }, [isBusy]);

  const runHealthTest = async () => {
    setTesting(true);
    try {
      const res = await onTestAi(ai.endpoint_url, ai.api_token);
      setReport(res);
    } finally {
      setTesting(false);
    }
  };

  const handleDeployModel = async (model: LocalAiModelView) => {
    if (isBusy) return;
    setLocalNotice(null);
    setQuickResult(null);
    setDeployingId(model.id);
    try {
      const res = await onDeployLocalAi(model.id, mirrorMode, gpuMode);
      setLocalStatus(res.outcome.status);
      if (!res.settings_applied) {
        setLocalNotice({
          text:
            res.settings_warning ||
            `本机 AI「${res.outcome.model_name}」已启动，但保留了您当前的自定义接口配置。`,
          isError: true,
        });
      } else if (res.reload_status === "failed") {
        setLocalNotice({
          text: `本机 AI「${res.outcome.model_name}」已启动并保存配置，但未能通知输入法刷新，请重启输入法后再试。`,
          isError: true,
        });
      } else if (res.reload_status === "not_running") {
        setLocalNotice({
          text: `已部署「${res.outcome.model_name}」（${res.outcome.backend}），切换到星语输入法后即可使用。`,
        });
      } else {
        setLocalNotice({
          text: `已部署并启用「${res.outcome.model_name}」（${res.outcome.backend}），组词时按 Tab 即可触发 AI 混输。`,
        });
      }
    } catch (e) {
      await refreshLocalStatus();
      const msg = String(e);
      setLocalNotice({
        text: msg.includes("已取消") ? "已取消下载（断点进度已保留，下次点击可续传）" : `部署失败：${msg}`,
        isError: !msg.includes("已取消"),
      });
    } finally {
      setDeployingId(null);
    }
  };

  const handleCancelDeploy = async () => {
    try {
      const tid = localStatus?.task.task_id;
      await api.localAiCancel(tid && tid > 0 ? tid : undefined);
    } catch {
      // ignore
    }
  };

  const handleStopServer = async () => {
    if (isBusy) return;
    setLocalNotice(null);
    setMutatingLocal(true);
    try {
      const res = await onStopLocalAi();
      setLocalStatus(res.status);
      setQuickResult(null);
      if (res.settings_disabled && res.reload_status === "failed") {
        setLocalNotice({
          text: "已停止本地 AI 服务并停用本地配置，但未能通知输入法刷新，请重启输入法后生效。",
          isError: true,
        });
      } else {
        setLocalNotice({
          text: res.settings_disabled
            ? "已停止本地 AI 服务并释放内存，关联本地接口已停用。"
            : "已停止本地 AI 服务并释放内存。",
        });
      }
    } catch (e) {
      setLocalNotice({ text: `停止失败：${String(e)}`, isError: true });
    } finally {
      setMutatingLocal(false);
    }
  };

  const handleDeleteModel = async (model: LocalAiModelView) => {
    if (isBusy) return;
    setLocalNotice(null);
    setMutatingLocal(true);
    try {
      const res = await onDeleteLocalAiModel(model.id);
      setLocalStatus(res.status);
      setQuickResult(null);
      if (res.settings_disabled && res.reload_status === "failed") {
        setLocalNotice({
          text: `已删除「${model.name}」（释放 ${fmtBytes(res.freed_bytes)}），但未能通知输入法刷新，请重启输入法。`,
          isError: true,
        });
      } else {
        setLocalNotice({
          text: `已删除「${model.name}」，释放磁盘空间 ${fmtBytes(res.freed_bytes)}${
            res.settings_disabled ? "（关联本地配置已停用）" : ""
          }。`,
        });
      }
    } catch (e) {
      setLocalNotice({ text: `删除模型失败：${String(e)}`, isError: true });
    } finally {
      setMutatingLocal(false);
    }
  };

  const handleUninstallRuntime = async () => {
    if (isBusy) return;
    setLocalNotice(null);
    setMutatingLocal(true);
    try {
      const res = await onUninstallLocalAiRuntime();
      setLocalStatus(res.status);
      setQuickResult(null);
      if (res.settings_disabled && res.reload_status === "failed") {
        setLocalNotice({
          text: `已卸载本地推理组件（释放 ${fmtBytes(res.freed_bytes)}），但未能通知输入法刷新，请重启输入法。`,
          isError: true,
        });
      } else {
        setLocalNotice({
          text: `已卸载本地推理组件（释放 ${fmtBytes(res.freed_bytes)}，已下载的模型文件已保留${
            res.settings_disabled ? "，关联本地配置已停用" : ""
          }）。`,
        });
      }
    } catch (e) {
      setLocalNotice({ text: `卸载引擎失败：${String(e)}`, isError: true });
    } finally {
      setMutatingLocal(false);
    }
  };

  const handleQuickTest = async () => {
    setQuickTesting(true);
    setQuickResult(null);
    try {
      const res = await api.localAiQuickTest(quickSample);
      setQuickResult(res);
    } catch (e) {
      setQuickResult({
        ok: false,
        text: "",
        candidates: [],
        latency_ms: 0,
        model_id: localStatus?.active_model_id ?? "",
        error: String(e),
      });
    } finally {
      setQuickTesting(false);
    }
  };

  const handleCheckAndUpdateModels = async () => {
    if (isBusy) return;
    setLocalNotice(null);
    const rep = await onUpdateModels();
    await refreshLocalStatus();
    if (rep) {
      setLocalNotice({
        text: rep.summary || `模型更新检查完成：已检查 ${rep.checked} 项，更新 ${rep.updated} 项`,
        isError: rep.failed > 0,
      });
    }
  };

  const hw = localStatus?.hardware;
  const task = localStatus?.task;

  return (
    <div className="stack">
      <div className="page-head">
        <div>
          <h1 className="page-title">AI 混输</h1>
          <p className="page-desc">
            支持一键部署离线本地模型，也可连接外部 OpenAI 或 Ollama 兼容接口进行中英日混合改写。
          </p>
        </div>
        <div className="page-actions">
          <button
            type="button"
            className="btn"
            disabled={isBusy}
            onClick={() => void handleCheckAndUpdateModels()}
          >
            <RefreshCw size={14} />
            {updatingModels ? "检查中…" : "检查模型更新"}
          </button>
          <button
            type="button"
            className="btn"
            disabled={isBusy}
            onClick={refreshLocalStatus}
          >
            <RefreshCw size={14} />
            刷新状态
          </button>
          <button
            type="button"
            className="btn btn-primary"
            disabled={testing || isBusy}
            onClick={runHealthTest}
          >
            <Activity size={15} />
            {testing ? "测试中…" : "测试连接"}
          </button>
        </div>
      </div>

      {/* Section 1: One-Click Local AI Deployer */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
            <Zap size={18} style={{ color: "var(--accent)" }} />
            <div>
              <h2 className="card-title">本地离线模型</h2>
              <p className="card-subtitle">
                首次部署时自动下载推理组件与所选开源模型，全部推理在本机离线运行，不上传输入内容。
              </p>
            </div>
          </div>
          {localStatus && (
            <span
              className={`badge ${
                localStatus.server_running && localStatus.server_healthy
                  ? "badge-ok"
                  : "badge-muted"
              }`}
            >
              {localStatus.server_running && localStatus.server_healthy
                ? `运行中 · ${localStatus.server_backend}`
                : "未运行"}
            </span>
          )}
        </div>

        <div className="switch-list" style={{ marginBottom: 12 }}>
          <SwitchRow
            title="自动更新已安装的本地模型"
            description={`每日检查已安装的 AI 与语音模型更新（上次检查：${fmtModelCheckTime(autoUpdateStatus?.state.last_model_update_ms)}${autoUpdateStatus?.state.last_model_summary ? ` · ${autoUpdateStatus.state.last_model_summary}` : ""}）`}
            checked={settings.advanced.auto_update_models ?? autoUpdateStatus?.auto_update_models ?? true}
            disabled={isBusy}
            onChange={(v) => onPatchAdvanced({ auto_update_models: v })}
          />
        </div>

        {/* Live Model Auto-Update Progress Bar (UP08: isolated from dict updates) */}
        {modelUpdateProgress &&
          (updatingModels || modelUpdateProgress.stage === "done" || modelUpdateProgress.stage === "error") && (
            <div
              role="status"
              aria-live="polite"
              className={`progress-panel ${modelUpdateProgress.stage === "error" ? "is-error" : ""}`}
              style={{ marginTop: 0, marginBottom: 14 }}
            >
              <div className="progress-head">
                <span style={{ fontWeight: 600 }}>{modelUpdateProgress.message}</span>
                <span className="progress-meta">
                  {modelUpdateProgress.total > 0
                    ? `${modelUpdateProgress.current_index}/${modelUpdateProgress.total} · `
                    : ""}
                  {Math.round(Math.max(0, Math.min(100, modelUpdateProgress.percent)))}%
                </span>
              </div>
              {modelUpdateProgress.stage !== "error" && (
                <div
                  className="progress-track"
                  role="progressbar"
                  aria-valuemin={0}
                  aria-valuemax={100}
                  aria-valuenow={Math.round(Math.max(0, Math.min(100, modelUpdateProgress.percent)))}
                >
                  <div
                    className="progress-fill"
                    style={{ width: `${Math.max(2, Math.min(100, modelUpdateProgress.percent))}%` }}
                  />
                </div>
              )}
            </div>
          )}

        {/* Detected Hardware & Storage Summary Bar */}
        {hw && (
          <div
            style={{
              display: "grid",
              gridTemplateColumns: "repeat(auto-fit, minmax(210px, 1fr))",
              gap: 10,
              padding: 12,
              borderRadius: 11,
              background: "var(--bg-surface-subtle)",
              border: "1px solid var(--border-subtle)",
              marginBottom: 14,
            }}
          >
            <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
              <Cpu size={16} style={{ color: "var(--accent)", flexShrink: 0 }} />
              <div>
                <div style={{ fontSize: 11.5, color: "var(--text-secondary)" }}>本机检测配置</div>
                <div style={{ fontSize: 13, fontWeight: 650 }}>
                  内存 {hw.total_ram_gb.toFixed(1)} GB ·{" "}
                  {hw.gpu_vram_gb > 0
                    ? `${hw.gpu_name} (${hw.gpu_vram_gb.toFixed(1)} GB)`
                    : hw.gpu_name}
                </div>
              </div>
            </div>

            <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
              <HardDrive size={16} style={{ color: "var(--accent)", flexShrink: 0 }} />
              <div>
                <div style={{ fontSize: 11.5, color: "var(--text-secondary)" }}>
                  推理引擎 ({localStatus?.runtime_version}) · 已占空间
                </div>
                <div style={{ fontSize: 13, fontWeight: 650 }}>
                  {localStatus?.runtime_installed ? "引擎已就绪" : "首次部署自动下载"} · 总占{" "}
                  {fmtBytes(localStatus?.total_disk_bytes ?? 0)}
                </div>
              </div>
            </div>
          </div>
        )}

        {/* Controls: Mirror, Accelerator, Stop / Uninstall */}
        <div
          style={{
            display: "flex",
            flexWrap: "wrap",
            alignItems: "flex-end",
            justifyContent: "space-between",
            gap: 12,
            marginBottom: 14,
          }}
        >
          <div style={{ display: "flex", flexWrap: "wrap", gap: 12, flex: 1, minWidth: 280 }}>
            <label className="field" style={{ flex: 1, minWidth: 200 }}>
              <span className="field-label">下载源</span>
              <select
                className="select"
                disabled={isBusy}
                value={mirrorMode}
                onChange={(e) => setMirrorMode(e.target.value as "auto" | "hf")}
              >
                <option value="auto">加速镜像优先（推荐）</option>
                <option value="hf">官方源直连</option>
              </select>
            </label>

            <label className="field" style={{ flex: 1, minWidth: 200 }}>
              <span className="field-label">计算加速</span>
              <select
                className="select"
                disabled={isBusy}
                value={gpuMode}
                onChange={(e) => setGpuMode(e.target.value as "auto" | "cpu")}
              >
                <option value="auto">自动 GPU 加速（异常时自动回退至 CPU）</option>
                <option value="cpu">仅使用 CPU（不占用显存）</option>
              </select>
            </label>
          </div>

          <div style={{ display: "flex", gap: 8, flexShrink: 0 }}>
            {localStatus?.server_running && (
              <button
                type="button"
                className="btn"
                disabled={isBusy}
                onClick={handleStopServer}
              >
                <Square size={13} />
                停止本机 AI
              </button>
            )}
            {localStatus?.runtime_installed && (
              <button
                type="button"
                className="btn"
                disabled={isBusy}
                onClick={handleUninstallRuntime}
                title="仅删除推理引擎二进制，保留已下载的模型权重文件"
              >
                <Trash2 size={13} />
                卸载引擎
              </button>
            )}
          </div>
        </div>

        {/* Live Download / Deploy Progress Bar */}
        {task && (isBusy || task.phase === "error" || task.phase === "cancelled") && task.message && (
          <div
            style={{
              padding: 12,
              borderRadius: 11,
              marginBottom: 14,
              border: `1px solid ${task.phase === "error" ? "var(--danger, #dc2626)" : "var(--accent)"}`,
              background: "var(--bg-surface-subtle)",
            }}
          >
            <div
              style={{
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                gap: 10,
                marginBottom: isBusy ? 8 : 0,
              }}
            >
              <div style={{ fontSize: 13, fontWeight: 600 }}>
                {task.message}
                {isBusy && task.total_bytes > 0 && (
                  <span style={{ fontWeight: 400, color: "var(--text-secondary)", marginLeft: 8 }}>
                    {fmtBytes(task.downloaded_bytes)} / {fmtBytes(task.total_bytes)}
                    {task.speed_bps > 0 ? ` · ${fmtSpeed(task.speed_bps)}` : ""}
                  </span>
                )}
              </div>
              {isBusy && task.task_id > 0 && (
                <button type="button" className="btn" onClick={handleCancelDeploy}>
                  取消
                </button>
              )}
            </div>
            {isBusy && (
              <div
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
                    width: `${Math.max(2, Math.min(100, task.percent))}%`,
                    background: "var(--accent)",
                    transition: "width 0.25s ease",
                  }}
                />
              </div>
            )}
          </div>
        )}

        {/* Operation Feedback Toast */}
        {localNotice && (
          <div
            style={{
              padding: "10px 12px",
              borderRadius: 10,
              marginBottom: 14,
              fontSize: 13,
              background: "var(--bg-surface-subtle)",
              border: `1px solid ${localNotice.isError ? "#dc2626" : "var(--ok)"}`,
              color: localNotice.isError ? "#dc2626" : "inherit",
            }}
          >
            {localNotice.text}
          </div>
        )}

        {/* Live Quick Test Strip when Local Server is Healthy */}
        {localStatus?.server_running && localStatus.server_healthy && (
          <div
            style={{
              padding: 12,
              borderRadius: 11,
              marginBottom: 14,
              background: "var(--bg-surface-subtle)",
              border: "1px solid var(--border-subtle)",
            }}
          >
            <div style={{ fontSize: 12.5, fontWeight: 650, marginBottom: 8 }}>
              快速测试（当前模型：{localStatus.active_model_id}）
            </div>
            <div style={{ display: "flex", gap: 8 }}>
              <input
                className="input"
                style={{ flex: 1 }}
                value={quickSample}
                onChange={(e) => setQuickSample(e.target.value)}
                placeholder="输入一句中/英/日混输拼音或罗马音"
              />
              <button
                type="button"
                className="btn btn-primary"
                disabled={quickTesting}
                onClick={handleQuickTest}
              >
                <Play size={13} />
                {quickTesting ? "推理中..." : "实测转换"}
              </button>
            </div>
            {quickResult && (
              <div style={{ marginTop: 8, fontSize: 13 }}>
                {quickResult.ok ? (
                  <div>
                    <span className="badge badge-ok" style={{ marginRight: 8 }}>
                      {quickResult.latency_ms} ms
                    </span>
                    <strong>{quickResult.text}</strong>
                  </div>
                ) : (
                  <span style={{ color: "#dc2626" }}>推理失败：{quickResult.error}</span>
                )}
              </div>
            )}
          </div>
        )}

        {/* Curated 7-Model Comparison & One-Click Deploy List */}
        {loadingLocal ? (
          <div style={{ padding: 16, fontSize: 13, color: "var(--text-secondary)" }}>
            正在检测本机硬件配置与可选模型清单...
          </div>
        ) : (
          <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
            {(localStatus?.models ?? []).map((m) => {
              const isTargetBusy = isBusy && (deployingId === m.id || task?.target_model_id === m.id);
              return (
                <div
                  key={m.id}
                  style={{
                    padding: "13px 14px",
                    borderRadius: 12,
                    border: `1px solid ${
                      m.active
                        ? "var(--ok)"
                        : m.fit === "recommended"
                          ? "var(--accent)"
                          : "var(--border-subtle)"
                    }`,
                    background: "var(--bg-surface-subtle)",
                    display: "flex",
                    flexDirection: "column",
                    gap: 8,
                  }}
                >
                  <div
                    style={{
                      display: "flex",
                      justifyContent: "space-between",
                      alignItems: "flex-start",
                      gap: 12,
                      flexWrap: "wrap",
                    }}
                  >
                    <div>
                      <div style={{ display: "flex", alignItems: "center", gap: 7, flexWrap: "wrap" }}>
                        <span style={{ fontSize: 14.5, fontWeight: 700 }}>{m.name}</span>
                        <span className={`badge ${fitBadgeClass(m.fit)}`}>{m.fit_label}</span>
                        <span className="badge badge-muted">
                          {m.params_label} · {m.quant_label} · {m.license}
                        </span>
                        {m.active && <span className="badge badge-ok">运行中</span>}
                        {!m.active && m.installed && <span className="badge badge-ok">已下载</span>}
                        {!m.installed && m.partial_bytes > 0 && (
                          <span className="badge badge-muted">
                            断点已下 {fmtBytes(m.partial_bytes)}
                          </span>
                        )}
                      </div>
                      <div style={{ fontSize: 12.5, color: "var(--text-secondary)", marginTop: 4 }}>
                        {m.summary}
                      </div>
                    </div>

                    <div style={{ display: "flex", gap: 7, flexShrink: 0 }}>
                      {m.installed && (
                        <button
                          type="button"
                          className="btn"
                          disabled={isBusy}
                          onClick={() => handleDeleteModel(m)}
                          title="删除该模型 GGUF 文件释放空间"
                        >
                          <Trash2 size={13} />
                          删除
                        </button>
                      )}
                      <button
                        type="button"
                        className={`btn ${m.active ? "" : "btn-primary"}`}
                        disabled={isBusy || m.active || !hw?.runtime_supported}
                        onClick={() => handleDeployModel(m)}
                      >
                        {m.active ? (
                          <>
                            <CheckCircle2 size={14} />
                            当前已部署
                          </>
                        ) : isTargetBusy ? (
                          <>
                            <RefreshCw size={14} />
                            部署中...
                          </>
                        ) : m.installed ? (
                          <>
                            <Play size={14} />
                            一键启动使用
                          </>
                        ) : (
                          <>
                            <Download size={14} />
                            下载并部署 ({fmtBytes(m.size_bytes)})
                          </>
                        )}
                      </button>
                    </div>
                  </div>

                  {/* Explicit Specs Row: Required Hardware, Disk Footprint, Runtime RAM & Speed */}
                  <div
                    style={{
                      display: "grid",
                      gridTemplateColumns: "repeat(auto-fit, minmax(210px, 1fr))",
                      gap: 8,
                      paddingTop: 6,
                      borderTop: "1px dashed var(--border-subtle)",
                      fontSize: 12,
                    }}
                  >
                    <div>
                      <span style={{ color: "var(--text-secondary)" }}>适用语种：</span>
                      <strong>{m.languages}</strong>
                    </div>
                    <div>
                      <span style={{ color: "var(--text-secondary)" }}>所需配置：</span>
                      <strong>{m.hardware_summary}</strong>
                    </div>
                    <div>
                      <span style={{ color: "var(--text-secondary)" }}>占用空间：</span>
                      <strong>{m.disk_summary}</strong>
                    </div>
                    <div>
                      <span style={{ color: "var(--text-secondary)" }}>运行内存 / 速度：</span>
                      <strong>
                        约 {m.runtime_ram_min_gb.toFixed(1)}–{m.runtime_ram_rec_gb.toFixed(1)} GB ·{" "}
                        {m.speed_hint}
                      </strong>
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        )}

        {hw && (
          <div style={{ fontSize: 11.5, color: "var(--text-secondary)", marginTop: 12 }}>
            {hw.runtime_note} · 本地存储路径：<code>{localStatus?.local_ai_dir}</code>
          </div>
        )}
      </section>

      {/* Section 2: Custom External / NAS / Ollama / OpenAI Gateway */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <Sparkles size={17} style={{ color: "var(--accent)" }} />
            <div>
              <h2 className="card-title">AI 接口配置</h2>
              <p className="card-subtitle">
                部署本地模型后会自动填入下方配置；也可手动连接 Ollama、局域网服务或 OpenAI 兼容接口。
              </p>
            </div>
          </div>
          {report && (
            <span
              className={`badge ${report.reachable ? "badge-ok" : "badge-danger"}`}
            >
              {report.reachable ? (
                <CheckCircle2 size={13} />
              ) : (
                <XCircle size={13} />
              )}
              {report.detail}
            </span>
          )}
        </div>

        <div className="switch-list" style={{ marginBottom: 14 }}>
          <SwitchRow
            title="启用 AI 混输"
            description="常规输入不触发请求；遇到中英日混写句时按 Tab 键一键转换"
            checked={ai.enabled}
            disabled={isBusy}
            onChange={(v) => onPatchAi({ enabled: v })}
          />
          <SwitchRow
            title="触发时附带近期输入上下文"
            description="仅在手动按 Tab 触发时附带最近少量已输入前文，自动过滤敏感内容"
            checked={Boolean(ai.send_context)}
            disabled={isBusy}
            onChange={(v) => onPatchAi({ send_context: v })}
          />
        </div>

        <div className="grid-2">
          <label className="field">
            <span className="field-label">接口地址（OpenAI / Ollama 兼容）</span>
            <input
              className="input"
              disabled={isBusy}
              placeholder="http://127.0.0.1:18791/v1/chat/completions"
              value={ai.endpoint_url}
              onChange={(e) => onPatchAi({ endpoint_url: e.target.value })}
            />
          </label>

          <label className="field">
            <span className="field-label">API 密钥（仅存本机）</span>
            <input
              type="password"
              className="input"
              disabled={isBusy}
              placeholder="本机服务可留空（公网地址携带密钥需使用 HTTPS）"
              value={ai.api_token}
              onChange={(e) => onPatchAi({ api_token: e.target.value })}
            />
          </label>

          <label className="field">
            <span className="field-label">模型名称</span>
            <input
              className="input"
              disabled={isBusy}
              placeholder="如 qwen3-4b / gpt-4o-mini"
              value={ai.model_name ?? ""}
              onChange={(e) => onPatchAi({ model_name: e.target.value })}
            />
          </label>

          <label className="field">
            <span className="field-label">触发方式</span>
            <select
              className="select"
              disabled={isBusy}
              value="on_demand_tab"
              onChange={(e) => onPatchAi({ trigger_mode: e.target.value })}
            >
              <option value="on_demand_tab">按需触发（Tab 键）</option>
            </select>
          </label>

          <label className="field">
            <span className="field-label">超时时间 (ms)</span>
            <input
              type="number"
              className="input"
              disabled={isBusy}
              min={1500}
              max={20000}
              step={500}
              value={ai.timeout_ms}
              onChange={(e) =>
                onPatchAi({ timeout_ms: Number(e.target.value) || 8000 })
              }
            />
          </label>
        </div>
      </section>
    </div>
  );
};
