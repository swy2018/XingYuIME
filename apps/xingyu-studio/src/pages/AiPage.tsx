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
  AiHealthReport,
  AiSettings,
  LocalAiActionResponse,
  LocalAiDeployResponse,
  LocalAiModelView,
  LocalAiQuickTestResult,
  LocalAiStatus,
  XingYuSettings,
} from "../types";

interface AiPageProps {
  settings: XingYuSettings;
  onPatchAi: (patch: Partial<AiSettings>) => void;
  onTestAi: (endpoint: string, token: string) => Promise<AiHealthReport>;
  onDeployLocalAi: (
    modelId: string,
    mirrorMode: "auto" | "hf",
    gpuMode: "auto" | "cpu"
  ) => Promise<LocalAiDeployResponse>;
  onStopLocalAi: () => Promise<LocalAiActionResponse>;
  onDeleteLocalAiModel: (modelId: string) => Promise<LocalAiActionResponse>;
  onUninstallLocalAiRuntime: () => Promise<LocalAiActionResponse>;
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
  onPatchAi,
  onTestAi,
  onDeployLocalAi,
  onStopLocalAi,
  onDeleteLocalAiModel,
  onUninstallLocalAiRuntime,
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
    "jintian de demo yijing fa gei tokyo team le otsukaresamadeshita"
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
  }, [refreshLocalStatus]);

  const isBusy = Boolean(deployingId || mutatingLocal || localStatus?.task.busy);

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
            `本机 AI「${res.outcome.model_name}」已在 127.0.0.1:${res.outcome.port} 启动，但未覆盖您新修改的自定义网关配置。`,
          isError: true,
        });
      } else if (res.reload_status === "failed") {
        setLocalNotice({
          text: `本机 AI「${res.outcome.model_name}」已启动并写入配置，但运行中的输入法进程未能热重载（旧 AI 网关可能仍在生效），请手动重启输入法服务后再试。`,
          isError: true,
        });
      } else if (res.reload_status === "not_running") {
        setLocalNotice({
          text: `已部署「${res.outcome.model_name}」（${res.outcome.backend} · 127.0.0.1:${res.outcome.port}）并保存配置，切换到星语输入法后即生效。`,
        });
      } else {
        setLocalNotice({
          text: `已部署并热重载启用「${res.outcome.model_name}」（${res.outcome.backend} · 127.0.0.1:${res.outcome.port}），输入框按 Tab 即可实时体验本机 AI 混输！`,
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
          text: "已停止本机 AI 服务并停用本机网关配置，但运行中的输入法未能热重载，请重启星语服务以确保生效。",
          isError: true,
        });
      } else {
        setLocalNotice({
          text: res.settings_disabled
            ? "已停止本机 AI 推理服务并自动停用该本机网关配置（显存与内存已立即释放）。"
            : "已停止本机 AI 推理服务（显存与内存已立即释放）。",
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
          text: `已删除「${model.name}」（释放 ${fmtBytes(res.freed_bytes)}）并停用本机网关，但输入法热重载失败，请重启服务。`,
          isError: true,
        });
      } else {
        setLocalNotice({
          text: `已删除「${model.name}」，释放磁盘空间 ${fmtBytes(res.freed_bytes)}${
            res.settings_disabled ? "（关联本机 AI 配置已自动停用）" : ""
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
          text: `已卸载本机推理引擎（释放 ${fmtBytes(res.freed_bytes)}）并停用本机网关，但输入法热重载失败，请重启服务。`,
          isError: true,
        });
      } else {
        setLocalNotice({
          text: `已卸载本机推理引擎（释放 ${fmtBytes(res.freed_bytes)}，已下载的模型权重文件已保留${
            res.settings_disabled ? "，关联本机 AI 配置已自动停用" : ""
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

  const hw = localStatus?.hardware;
  const task = localStatus?.task;

  return (
    <div className="stack">
      <div className="page-head">
        <div>
          <h1 className="page-title">AI 混输引擎</h1>
          <p className="page-desc">
            支持一键下载并部署 100% 离线本机 AI（免装 Ollama / Python，全程 SHA-256 校验），也兼容外部 OpenAI / Ollama / 自托管网关。
          </p>
        </div>
        <div className="page-actions">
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
            {testing ? "测速中..." : "AI 网关实时测速"}
          </button>
        </div>
      </div>

      {/* Section 1: One-Click Local AI Deployer */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
            <Zap size={18} style={{ color: "var(--accent)" }} />
            <div>
              <h2 className="card-title">一键下载并部署本机 AI（100% 离线隐私）</h2>
              <p className="card-subtitle">
                自动拉取官方 llama.cpp 推理引擎（约 17–30 MB）与所选 Apache-2.0 开源 GGUF 模型，仅监听本机回环端口（默认 18791，占用时自动避让）并生成每次部署独立的随机 Bearer 认证令牌，彻底隔离代理与外网。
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
              <span className="field-label">模型下载源</span>
              <select
                className="select"
                disabled={isBusy}
                value={mirrorMode}
                onChange={(e) => setMirrorMode(e.target.value as "auto" | "hf")}
              >
                <option value="auto">自动优选加速镜像（中国大陆直连优先，失败回退 HF）</option>
                <option value="hf">HuggingFace 官方直连（失败回退镜像）</option>
              </select>
            </label>

            <label className="field" style={{ flex: 1, minWidth: 200 }}>
              <span className="field-label">推理加速方式</span>
              <select
                className="select"
                disabled={isBusy}
                value={gpuMode}
                onChange={(e) => setGpuMode(e.target.value as "auto" | "cpu")}
              >
                <option value="auto">自动 GPU 加速（Vulkan / Metal，异常自动回退 CPU）</option>
                <option value="cpu">仅使用 CPU 运行（不占用显卡显存）</option>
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
              实时本机混输测试（当前模型：{localStatus.active_model_id} · 127.0.0.1:{localStatus.server_port}）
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
            {hw.runtime_note} · 模型与引擎统一存放在 <code>{localStatus?.local_ai_dir}</code>，卸载或删除模型可 100% 彻底释放磁盘空间。
          </div>
        )}
      </section>

      {/* Section 2: Custom External / NAS / Ollama / OpenAI Gateway */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <Sparkles size={17} style={{ color: "var(--accent)" }} />
            <div>
              <h2 className="card-title">自定义 AI 混输网关（本机 / 局域网 / 云端通用）</h2>
              <p className="card-subtitle">
                一键部署本机 AI 后会自动填充下方配置；您也可以随时手动切换为 Ollama、局域网 NAS 或 OpenAI 兼容接口。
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
            title="启用 AI 混输能力"
            description="平时正常中文打字零触发、零延迟；遇到中英日混写长句时按 Tab 一键改写"
            checked={ai.enabled}
            disabled={isBusy}
            onChange={(v) => onPatchAi({ enabled: v })}
          />
          <SwitchRow
            title="显式触发时附带本机最近上屏上下文（可选）"
            description="默认关闭；开启后仅在您手动按 Tab 触发 AI 改写时附带最多 32 字本机已上屏前文，并经本地脱敏过滤器清洗"
            checked={Boolean(ai.send_context)}
            disabled={isBusy}
            onChange={(v) => onPatchAi({ send_context: v })}
          />
        </div>

        <div className="grid-2">
          <label className="field">
            <span className="field-label">推理接口地址（星语 /v1/convert · OpenAI · Ollama）</span>
            <input
              className="input"
              disabled={isBusy}
              placeholder="http://127.0.0.1:18791/v1/chat/completions"
              value={ai.endpoint_url}
              onChange={(e) => onPatchAi({ endpoint_url: e.target.value })}
            />
          </label>

          <label className="field">
            <span className="field-label">访问令牌 (Bearer Token，仅存本地绝不同步)</span>
            <input
              type="password"
              className="input"
              disabled={isBusy}
              placeholder="本机服务留空即可（公网地址携带令牌强制 HTTPS）"
              value={ai.api_token}
              onChange={(e) => onPatchAi({ api_token: e.target.value })}
            />
          </label>

          <label className="field">
            <span className="field-label">模型名称（OpenAI / Ollama / 本机 llama-server 必填）</span>
            <input
              className="input"
              disabled={isBusy}
              placeholder="如 transliteration-3.4-4b / qwen3-4b / gpt-4o-mini"
              value={ai.model_name ?? ""}
              onChange={(e) => onPatchAi({ model_name: e.target.value })}
            />
          </label>

          <label className="field">
            <span className="field-label">触发策略</span>
            <select
              className="select"
              disabled={isBusy}
              value="on_demand_tab"
              onChange={(e) => onPatchAi({ trigger_mode: e.target.value })}
            >
              <option value="on_demand_tab">按需 Tab / AI 显式触发（零后台打扰）</option>
            </select>
          </label>

          <label className="field">
            <span className="field-label">请求超时上限 (ms)</span>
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
