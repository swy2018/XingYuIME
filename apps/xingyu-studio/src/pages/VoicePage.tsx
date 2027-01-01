import React, { useCallback, useEffect, useRef, useState } from "react";
import {
  CheckCircle2,
  Cpu,
  Download,
  HardDrive,
  Keyboard,
  Mic,
  Radio,
  RefreshCw,
  ShieldCheck,
  Sparkles,
  Square,
  Trash2,
  Wifi,
} from "lucide-react";

const VOICE_CODE_TO_KEY_NAME: Record<string, string> = {
  Tab: "Tab",
  Space: "Space",
  Quote: "'",
  Semicolon: ";",
  Comma: ",",
  Period: ".",
  Slash: "/",
  Minus: "-",
  Equal: "=",
  BracketLeft: "[",
  BracketRight: "]",
  Backslash: "\\",
  Backquote: "`",
};

function mapVoiceKeyEventToToken(e: React.KeyboardEvent): string | null {
  const { code } = e;
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1[0-2])$/.test(code)) return code;
  if (VOICE_CODE_TO_KEY_NAME[code]) return VOICE_CODE_TO_KEY_NAME[code];
  return null;
}

function validateVoiceGlobalHotkey(
  ctrl: boolean,
  shift: boolean,
  alt: boolean,
  keyTok: string
): string | null {
  if (alt && !ctrl && !shift && (keyTok === "Tab" || keyTok === "F4")) {
    return "不可占用系统保留快捷键（Alt+Tab / Alt+F4）";
  }
  const isFn = /^F([1-9]|1[0-2])$/.test(keyTok);
  if (!ctrl && !alt && !isFn) {
    return "全局语音快捷键需包含 Ctrl / Alt 组合键，或使用 F1–F12";
  }
  return null;
}
import { api } from "../api";
import { canonicalizeHotkeySpec } from "../hotkeyCanonical";
import { SwitchRow } from "../components/SwitchRow";
import type {
  VoiceHudSnapshot,
  VoiceModelView,
  VoiceSettings,
  VoiceStatus,
  VoiceTranscribeResult,
  XingYuSettings,
} from "../types";

interface VoicePageProps {
  settings: XingYuSettings;
  onPatchVoice: (patch: Partial<VoiceSettings>) => void;
  onFlushSettings: () => Promise<boolean>;
}

const DEFAULT_VOICE: VoiceSettings = {
  base_enabled: false,
  ai_mixed_enabled: false,
  ai_model_id: "ai_qwen3_1_7b_gguf",
  mandarin_variant: "auto",
  trigger_mode: "toggle",
  base_hotkey: "Ctrl+Alt+S",
  ai_hotkey: "Ctrl+Alt+V",
  llm_polish: false,
  idle_unload_mins: 5,
  download_source: "auto",
  gpu_mode: "auto",
  custom_api_url: "",
  custom_api_token: "",
  custom_api_model: "qwen3-asr",
  lan_relay_enabled: false,
  lan_relay_port: 18793,
  lan_relay_token: "",
};

function fmtBytes(bytes: number): string {
  if (!bytes || bytes <= 0) return "0 MB";
  const gb = bytes / (1024 * 1024 * 1024);
  if (gb >= 1.0) return `${gb.toFixed(2)} GB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function fmtSpeed(bps: number): string {
  if (!bps || bps <= 0) return "";
  if (bps >= 1024 * 1024) return `${(bps / (1024 * 1024)).toFixed(1)} MB/s`;
  return `${Math.round(bps / 1024)} KB/s`;
}

function genRandomToken(): string {
  const chars = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
  const arr = new Uint8Array(24);
  crypto.getRandomValues(arr);
  return "xyv_" + Array.from(arr, (b) => chars[b % chars.length]).join("");
}

function extractVoiceUrlOrigin(raw: string): string {
  try {
    const u = new URL(raw.trim());
    const proto = u.protocol.toLowerCase();
    const host = u.hostname.toLowerCase();
    const port = u.port || (proto === "https:" ? "443" : proto === "http:" ? "80" : "0");
    return `${proto}//${host}:${port}`;
  } catch {
    return "";
  }
}

// N12 + N15: Module-level monotonic generations surviving VoicePage tab unmount/remount!
let globalStudioMicSeq = 0;
let globalVoiceEditGen = 0;

export const VoicePage: React.FC<VoicePageProps> = ({ settings, onPatchVoice, onFlushSettings }) => {
  const voice: VoiceSettings = { ...DEFAULT_VOICE, ...(settings.voice ?? {}) };
  const [status, setStatus] = useState<VoiceStatus | null>(null);
  const [deployingId, setDeployingId] = useState<string | null>(null);
  const [mutating, setMutating] = useState(false);
  const [notice, setNotice] = useState<{ text: string; isError?: boolean } | null>(null);

  // Live Microphone Test Bench
  const [testMode, setTestMode] = useState<"base_zh" | "base_en" | "base_ja" | "ai">("ai");
  const [startingMic, setStartingMic] = useState(false);
  const [recording, setRecording] = useState(false);
  const [transcribing, setTranscribing] = useState(false);
  const [recordingHotkeyTarget, setRecordingHotkeyTarget] = useState<"base_hotkey" | "ai_hotkey" | null>(null);
  const [hotkeyErr, setHotkeyErr] = useState<string>("");
  const [hud, setHud] = useState<VoiceHudSnapshot | null>(null);
  const [testResult, setTestResult] = useState<VoiceTranscribeResult | null>(null);
  const mountedRef = useRef(true);
  const recordingRef = useRef(false);
  const activeCaptureIdRef = useRef<number>(0);
  const customApiOriginRef = useRef(extractVoiceUrlOrigin(voice.custom_api_url));

  const patchVoiceTracked = useCallback(
    (patch: Partial<VoiceSettings>) => {
      globalVoiceEditGen += 1;
      onPatchVoice(patch);
    },
    [onPatchVoice]
  );

  useEffect(() => {
    recordingRef.current = recording;
  }, [recording]);

  // A07 + N12: Advance global mic epoch AND cancel ONLY this session's capture_id on unmount/tab hide!
  useEffect(() => {
    mountedRef.current = true;
    const cancelIfActive = () => {
      const nextEp = ++globalStudioMicSeq;
      const cid = activeCaptureIdRef.current;
      activeCaptureIdRef.current = 0;
      if (recordingRef.current || cid > 0) {
        recordingRef.current = false;
        setStartingMic(false);
        setRecording(false);
        setHud(null);
        void api.voiceCancelCapture(cid > 0 ? cid : undefined, nextEp).catch(() => {});
      } else {
        void api.voiceCancelCapture(undefined, nextEp).catch(() => {});
      }
    };
    const onVis = () => {
      if (document.hidden) cancelIfActive();
    };
    document.addEventListener("visibilitychange", onVis);
    return () => {
      mountedRef.current = false;
      document.removeEventListener("visibilitychange", onVis);
      cancelIfActive();
    };
  }, []);

  const refreshStatus = useCallback(async () => {
    try {
      const s = await api.voiceStatus();
      setStatus(s);
    } catch {
      // ignore non-Tauri preview
    }
  }, []);

  useEffect(() => {
    void refreshStatus();
  }, [refreshStatus]);

  const task = status?.task;
  const isBusy = Boolean(deployingId || mutating || task?.busy);

  useEffect(() => {
    if (!deployingId && !task?.busy) return;
    const t = window.setInterval(() => {
      void refreshStatus();
    }, 350);
    return () => window.clearInterval(t);
  }, [deployingId, task?.busy, refreshStatus]);

  const finishAndTranscribe = useCallback(async (expectedCid: number) => {
    if (!recordingRef.current) return;
    globalStudioMicSeq += 1;
    recordingRef.current = false;
    activeCaptureIdRef.current = 0;
    setRecording(false);
    setTranscribing(true);
    try {
      const res = await api.voiceStopAndTranscribe(expectedCid || undefined);
      if (!mountedRef.current) return;
      setTestResult(res);
      if (!res.ok) {
        setNotice({ text: res.error || "识别失败", isError: true });
      }
      await refreshStatus();
    } catch (e) {
      if (!mountedRef.current) return;
      setNotice({ text: `转写失败：${e}`, isError: true });
    } finally {
      if (mountedRef.current) setTranscribing(false);
    }
  }, [refreshStatus]);

  useEffect(() => {
    if (!recording) return;
    const t = window.setInterval(async () => {
      try {
        const snap = await api.voicePollHud();
        if (!mountedRef.current) return;
        setHud(snap);
        // B09: Consume 60s limit_reached ONLY for our own active capture_id!
        if (
          snap.state === "limit_reached" &&
          recordingRef.current &&
          snap.capture_id === activeCaptureIdRef.current
        ) {
          void finishAndTranscribe(activeCaptureIdRef.current);
        }
      } catch {
        // ignore
      }
    }, 90);
    return () => window.clearInterval(t);
  }, [recording, finishAndTranscribe]);

  const baseModels = (status?.models ?? []).filter((m) => m.track === "base");
  const aiModels = (status?.models ?? []).filter((m) => m.track === "ai");

  const handleDeploy = async (model: VoiceModelView) => {
    if (isBusy) return;
    setNotice(null);
    setDeployingId(model.id);
    // N15: Capture module-wide shared settings edit generation so remount or mid-download edits are NEVER clobbered!
    const preGen = globalVoiceEditGen;
    const wasAlreadyInstalled = model.installed;
    try {
      const st = await api.voiceDeployModel(model.id, voice.download_source, voice.gpu_mode);
      if (!mountedRef.current) return;
      setStatus(st);
      if (!wasAlreadyInstalled && globalVoiceEditGen === preGen) {
        if (model.track === "base" && !voice.base_enabled) {
          patchVoiceTracked({ base_enabled: true });
        } else if (model.track === "ai" && !voice.ai_mixed_enabled) {
          patchVoiceTracked({ ai_mixed_enabled: true, ai_model_id: model.id });
        }
      }
      setNotice({
        text: wasAlreadyInstalled
          ? `「${model.name}」与推理运行时已完成 SHA-256 校验并修复就绪！`
          : `「${model.name}」已通过 SHA-256 校验并部署就绪！`,
      });
    } catch (e) {
      if (!mountedRef.current) return;
      await refreshStatus();
      const msg = String(e).trim();
      const isCleanCancel = msg === "已取消下载";
      setNotice({
        text: isCleanCancel ? "已取消下载并清理临时文件" : `部署失败：${msg}`,
        isError: !isCleanCancel,
      });
    } finally {
      if (mountedRef.current) setDeployingId(null);
    }
  };

  const handleDeleteModel = async (model: VoiceModelView) => {
    if (isBusy) return;
    setMutating(true);
    setNotice(null);
    try {
      const res = await api.voiceDeleteModel(model.id);
      setStatus(res.status);
      setNotice({ text: `已删除「${model.name}」，释放磁盘空间 ${fmtBytes(res.freed_bytes)}。` });
    } catch (e) {
      setNotice({ text: `删除失败：${e}`, isError: true });
    } finally {
      setMutating(false);
    }
  };

  const handleStopServers = async () => {
    if (isBusy) return;
    setMutating(true);
    try {
      const res = await api.voiceStopServer();
      setStatus(res.status);
      setNotice({
        text: res.stopped
          ? "已停止本机语音推理进程并释放语音显存与内存缓存。"
          : "已清理设置中心语音缓存（当前未检测到运行中的本机推理进程或输入法主服务）。",
      });
    } catch (e) {
      setNotice({ text: `释放失败：${e}`, isError: true });
    } finally {
      setMutating(false);
    }
  };

  const handleUninstallSherpa = async () => {
    if (isBusy) return;
    setMutating(true);
    try {
      const res = await api.voiceUninstallRuntime();
      setStatus(res.status);
      setNotice({ text: `已卸载 sherpa-onnx 轻量引擎（释放 ${fmtBytes(res.freed_bytes)}）。` });
    } catch (e) {
      setNotice({ text: `卸载失败：${e}`, isError: true });
    } finally {
      setMutating(false);
    }
  };

  const handleToggleMicTest = async () => {
    if (transcribing || startingMic) return;
    if (!recording) {
      setNotice(null);
      setTestResult(null);
      setStartingMic(true);
      const mySeq = ++globalStudioMicSeq;
      const expectedModelId = voice.ai_model_id;
      const expectedApiOrigin = extractVoiceUrlOrigin(voice.custom_api_url);
      const expectedApiUrl = voice.custom_api_url.trim();
      try {
        // N02: Flush any pending/debounced voice settings save BEFORE snapshotting backend voice config!
        const flushed = await onFlushSettings();
        if (!mountedRef.current || document.hidden || globalStudioMicSeq !== mySeq) {
          return;
        }
        if (!flushed) {
          setNotice({ text: "⚠️ 语音配置尚未保存成功，请先确认配置无误后再试音。", isError: true });
          return;
        }
        const track: "base" | "ai" = testMode === "ai" ? "ai" : "base";
        const lang =
          testMode === "base_en" ? "en" : testMode === "base_ja" ? "ja" : "zh";
        const isTw = voice.mandarin_variant === "zh_tw";
        const snap = await api.voiceStartCapture(track, lang, isTw, {
          expectedModelId: track === "ai" ? expectedModelId : undefined,
          expectedApiOrigin:
            track === "ai" && expectedModelId === "ai_custom_api"
              ? expectedApiOrigin
              : undefined,
          expectedApiUrl:
            track === "ai" && expectedModelId === "ai_custom_api"
              ? expectedApiUrl
              : undefined,
          ownerEpoch: mySeq,
        });
        const cid = snap.capture_id ?? 0;
        // A07 + N12: Discard late capture start cleanly using ONLY its OWN capture_id
        // (NEVER pass globalStudioMicSeq here — that watermark equals a newly remounted request's epoch!)
        if (!mountedRef.current || document.hidden || globalStudioMicSeq !== mySeq) {
          if (cid > 0) void api.voiceCancelCapture(cid).catch(() => {});
          return;
        }
        activeCaptureIdRef.current = cid;
        recordingRef.current = true;
        setHud(snap);
        setRecording(true);
      } catch (e) {
        if (!mountedRef.current || globalStudioMicSeq !== mySeq) return;
        setNotice({ text: `启动麦克风失败：${e}`, isError: true });
      } finally {
        if (mountedRef.current) setStartingMic(false);
      }
    } else {
      await finishAndTranscribe(activeCaptureIdRef.current);
    }
  };

  const handleCancelMicTest = async () => {
    const nextEp = ++globalStudioMicSeq;
    const cid = activeCaptureIdRef.current;
    activeCaptureIdRef.current = 0;
    recordingRef.current = false;
    setStartingMic(false);
    setRecording(false);
    setHud(null);
    try {
      await api.voiceCancelCapture(cid > 0 ? cid : undefined, nextEp);
    } catch {
      // ignore
    }
  };

  const handleToggleLanRelay = async () => {
    setMutating(true);
    setNotice(null);
    try {
      if (status?.lan_relay_running) {
        const st = await api.voiceStopLanRelay();
        setStatus(st);
        patchVoiceTracked({ lan_relay_enabled: false });
        setNotice({ text: "局域网语音中继已停止。" });
      } else {
        let tok = voice.lan_relay_token.trim();
        if (tok.length < 12) {
          tok = genRandomToken();
          patchVoiceTracked({ lan_relay_token: tok });
        }
        // N21: Flush token save FIRST, let backend bind & persist lan_relay_enabled ONLY on verified bind!
        const flushed = await onFlushSettings();
        if (!flushed) {
          setNotice({ text: "中继令牌保存失败，已取消启动", isError: true });
          return;
        }
        const st = await api.voiceStartLanRelay();
        setStatus(st);
        patchVoiceTracked({ lan_relay_enabled: true });
        setNotice({ text: `局域网语音中继已启动（端口 :${st.lan_relay_port}），手机端可直接连接！` });
      }
    } catch (e) {
      await refreshStatus();
      setNotice({ text: `中继操作失败：${e}`, isError: true });
    } finally {
      setMutating(false);
    }
  };

  const findVoiceHotkeyConflict = (
    field: "base_hotkey" | "ai_hotkey",
    formatted: string
  ): string | null => {
    const candCanon = canonicalizeHotkeySpec(formatted, "global");
    if (!candCanon) return null;

    const otherField = field === "base_hotkey" ? "ai_hotkey" : "base_hotkey";
    const otherCanon = canonicalizeHotkeySpec(voice[otherField], "global");
    if (otherCanon && otherCanon === candCanon) {
      return `快捷键 ${formatted} 与「${otherField === "ai_hotkey" ? "AI 多语混输听写" : "基础单语听写"}」冲突，请换一个组合键`;
    }

    const hk = settings.hotkeys;
    // V12 + R210 + R307 + R504: Use `??` and compare ParsedHotkey-parity canonical specs with exact HotkeyScope!
    const generalSpecs: [string, "global" | "composing" | "idle_cn", string][] = [
      [hk.ai_trigger ?? "Tab", "composing", "AI 混输改写"],
      [hk.toggle_tw ?? "Ctrl+Shift+F", "global", "切换台湾正体"],
      [hk.toggle_ja ?? "Ctrl+Shift+J", "global", "切换日语模式"],
      [hk.accent_picker ?? "Ctrl+Shift+'", "global", "戴帽字母面板"],
      [hk.toggle_name_mode ?? "Ctrl+Shift+R", "global", "智能人名模式"],
      [hk.toggle_radical ?? "Shift+U", "idle_cn", "拆字反查"],
      [hk.kaomoji ?? "Ctrl+Shift+E", "global", "颜文字面板"],
      [hk.toggle_chaifen ?? "Ctrl+C", "global", "拆字提示"],
    ];
    const conflictGeneral = generalSpecs.find(([val, scope]) => {
      const c = canonicalizeHotkeySpec(val, scope);
      return c !== null && c === candCanon;
    });
    if (conflictGeneral) {
      return `快捷键 ${formatted} 与「${conflictGeneral[2]}」冲突，请换一个组合键`;
    }
    return null;
  };

  const handleRecordVoiceHotkey = (
    e: React.KeyboardEvent<HTMLButtonElement>,
    field: "base_hotkey" | "ai_hotkey"
  ) => {
    if (recordingHotkeyTarget !== field) return;
    e.preventDefault();
    e.stopPropagation();

    if (["Control", "Shift", "Alt", "Meta"].includes(e.key)) return;
    if (e.key === "Escape" && !e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey) {
      setRecordingHotkeyTarget(null);
      setHotkeyErr("");
      return;
    }
    if ((e.key === "Backspace" || e.key === "Delete") && !e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey) {
      patchVoiceTracked({ [field]: "none" });
      setRecordingHotkeyTarget(null);
      setHotkeyErr("");
      return;
    }
    if (e.metaKey) {
      setHotkeyErr("不支持 Win / Command 键作为全局语音快捷键");
      return;
    }
    const keyTok = mapVoiceKeyEventToToken(e);
    if (!keyTok) {
      setHotkeyErr("暂不支持该按键，请使用字母、数字、常用符号、Space、Tab 或 F1–F12");
      return;
    }
    const err = validateVoiceGlobalHotkey(e.ctrlKey, e.shiftKey, e.altKey, keyTok);
    if (err) {
      setHotkeyErr(err);
      return;
    }
    const parts: string[] = [];
    if (e.ctrlKey) parts.push("Ctrl");
    if (e.altKey) parts.push("Alt");
    if (e.shiftKey) parts.push("Shift");
    parts.push(keyTok);
    const formatted = parts.join("+");

    const conflictErr = findVoiceHotkeyConflict(field, formatted);
    if (conflictErr) {
      setHotkeyErr(conflictErr);
      return;
    }

    patchVoiceTracked({ [field]: formatted });
    setRecordingHotkeyTarget(null);
    setHotkeyErr("");
  };

  const formatHotkeyDisplay = (raw: string) => {
    const s = (raw || "").trim();
    if (!s || s.toLowerCase() === "none" || s.toLowerCase() === "off") return "未设置（已禁用）";
    return s.split("+").join(" + ");
  };

  return (
    <div className="stack">
      <div className="page-head">
        <div>
          <h1 className="page-title">双轨离线语音听写（基础单语 × AI 多语方言）</h1>
          <p className="page-desc">
            安装包零内置、零膨胀：<strong>基础单语极速听写</strong>按当前中/英/日模式自动启用极小单语引擎（29–95 MB）；
            <strong>AI 混合与方言听写</strong>专门独立开关，支持中英日同句混输、22 种中文方言及大陆普通话/台湾国语三层自适应。
          </p>
        </div>
      </div>

      {/* Overview & Live Download Progress */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
            <Mic size={17} style={{ color: "var(--accent)" }} />
            <h2 className="card-title">语音引擎总览与一键试音</h2>
          </div>
          <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
            <span className="badge badge-muted">
              <HardDrive size={12} style={{ marginRight: 4 }} />
              语音占用 {fmtBytes(status?.total_disk_bytes ?? 0)}
            </span>
            {(status?.llama_asr_running || status?.sherpa_runtime_installed) && (
              <button type="button" className="btn" disabled={isBusy} onClick={handleStopServers}>
                <Square size={12} /> 释放内存/显存
              </button>
            )}
            <button type="button" className="btn" onClick={() => void refreshStatus()}>
              <RefreshCw size={13} /> 刷新
            </button>
          </div>
        </div>

        {/* Live Progress */}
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
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 10, marginBottom: isBusy ? 8 : 0 }}>
              <div style={{ fontSize: 13, fontWeight: 600 }}>
                {task.message}
                {isBusy && task.total_bytes > 0 && (
                  <span style={{ fontWeight: 400, color: "var(--text-secondary)", marginLeft: 8, fontVariantNumeric: "tabular-nums" }}>
                    {fmtBytes(task.downloaded_bytes)} / {fmtBytes(task.total_bytes)}
                    {task.speed_bps > 0 ? ` · ${fmtSpeed(task.speed_bps)}` : ""}
                  </span>
                )}
              </div>
              {isBusy && task.task_id > 0 && (
                <button
                  type="button"
                  className="btn"
                  disabled={!task.task_id}
                  onClick={() => {
                    if (task.task_id > 0) void api.voiceCancelDownload(task.task_id);
                  }}
                >
                  取消
                </button>
              )}
            </div>
            {isBusy && (
              <div style={{ height: 7, borderRadius: 99, background: "var(--border-subtle)", overflow: "hidden" }}>
                <div
                  style={{
                    height: "100%",
                    width: `${Math.max(2, Math.min(100, task.percent))}%`,
                    background: "var(--accent)",
                    transition: "width 0.2s ease",
                  }}
                />
              </div>
            )}
          </div>
        )}

        {notice && (
          <div
            role="status"
            style={{
              padding: "9px 12px",
              borderRadius: 10,
              marginBottom: 14,
              fontSize: 13,
              background: notice.isError ? "rgba(220,38,38,0.08)" : "rgba(37,99,235,0.08)",
              border: `1px solid ${notice.isError ? "rgba(220,38,38,0.3)" : "rgba(37,99,235,0.28)"}`,
              color: notice.isError ? "var(--danger, #dc2626)" : "var(--text-primary)",
            }}
          >
            {notice.text}
          </div>
        )}

        {/* Interactive Mic Test Bench */}
        <div
          style={{
            padding: 14,
            borderRadius: 12,
            border: "1px solid var(--border-subtle)",
            background: "var(--bg-surface-subtle)",
          }}
        >
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
            <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
              {(
                [
                  ["base_zh", "基础·中文 (95MB)"],
                  ["base_en", "基础·英语 (29MB)"],
                  ["base_ja", "基础·日语 (46MB)"],
                  ["ai", "AI 混合 & 方言"],
                ] as const
              ).map(([id, label]) => (
                <button
                  key={id}
                  type="button"
                  className={`btn ${testMode === id ? "btn-primary" : ""}`}
                  disabled={recording || transcribing}
                  onClick={() => setTestMode(id)}
                >
                  {label}
                </button>
              ))}
            </div>
            <div style={{ display: "flex", gap: 8 }}>
              <button
                type="button"
                className={`btn ${recording ? "btn-danger" : "btn-primary"}`}
                disabled={transcribing || startingMic}
                onClick={handleToggleMicTest}
              >
                <Mic size={14} />
                {transcribing
                  ? hud?.is_remote
                    ? "正在上传至自定义 API 转写..."
                    : "正在离线识别转写..."
                  : startingMic
                    ? "正在打开麦克风..."
                    : recording
                      ? "停止并识别"
                      : "开始麦克风试音"}
              </button>
              {recording && (
                <button type="button" className="btn" onClick={handleCancelMicTest}>
                  取消
                </button>
              )}
            </div>
          </div>

          {recording && hud && (
            <div style={{ display: "flex", alignItems: "center", gap: 12, marginTop: 12 }}>
              <span className="badge badge-accent">{hud.lang_badge}</span>
              <div style={{ display: "flex", alignItems: "flex-end", gap: 4, height: 26 }}>
                {(hud.bars ?? []).map((bar, i) => (
                  <div
                    key={i}
                    style={{
                      width: 4,
                      height: `${Math.max(15, bar)}%`,
                      borderRadius: 4,
                      background: "var(--accent)",
                      transition: "height 0.08s linear",
                    }}
                  />
                ))}
              </div>
              <span style={{ fontSize: 12.5, color: "var(--text-secondary)", fontVariantNumeric: "tabular-nums" }}>
                {(hud.duration_ms / 1000).toFixed(1)}s · 正在聆听…
              </span>
            </div>
          )}

          {testResult && testResult.ok && (
            <div
              style={{
                marginTop: 12,
                padding: 10,
                borderRadius: 9,
                background: "var(--bg-surface)",
                border: "1px solid var(--border-subtle)",
              }}
            >
              <div style={{ fontSize: 15, fontWeight: 600, marginBottom: 4 }}>{testResult.text}</div>
              <div style={{ fontSize: 12, color: "var(--text-secondary)", display: "flex", gap: 10, flexWrap: "wrap" }}>
                <span>模型: {testResult.model_id}</span>
                <span>语种: {testResult.detected_lang || "auto"}</span>
                <span>简繁/口音: {testResult.detected_variant}</span>
                {testResult.dialect_label && <span>方言: {testResult.dialect_label}</span>}
                <span>耗时: {testResult.latency_ms} ms</span>
              </div>
            </div>
          )}
        </div>
      </section>

      {/* Global Hotkeys & Trigger Mode (Desktop free hotkey recorder) */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
            <Keyboard size={17} style={{ color: "var(--accent)" }} />
            <h2 className="card-title">桌面端全局语音快捷键（空输入框也可原地唤起）</h2>
          </div>
          <span className="badge badge-muted">输入框内联听写 · 零悬浮胶囊</span>
        </div>

        <p style={{ fontSize: 12.5, color: "var(--text-secondary)", marginBottom: 12 }}>
          平时打字可直接点击候选框右上角麦克风启动（右键切换轨道）；不打字时在任意输入框按全局快捷键，光标处原地展开与当前皮肤一致的内联语音框（按 Esc 取消）。
        </p>

        {hotkeyErr && (
          <div
            style={{
              marginBottom: 12,
              padding: "8px 12px",
              borderRadius: 9,
              fontSize: 12.5,
              background: "rgba(220,38,38,0.08)",
              border: "1px solid rgba(220,38,38,0.28)",
              color: "var(--danger, #dc2626)",
            }}
          >
            {hotkeyErr}
          </div>
        )}

        <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(240px, 1fr))", gap: 12 }}>
          {(
            [
              {
                field: "base_hotkey" as const,
                title: "基础单语听写 · 全局快捷键",
                desc: "按当前输入法中/英/日模式自动选轻量模型",
                def: "Ctrl+Alt+S",
              },
              {
                field: "ai_hotkey" as const,
                title: "AI 多语混输听写 · 全局快捷键",
                desc: "中英日混输 + 22 方言 + 两岸自适应",
                def: "Ctrl+Alt+V",
              },
            ] as const
          ).map((item) => {
            const isRec = recordingHotkeyTarget === item.field;
            const curVal = voice[item.field] || "";
            const isDisabled = !curVal || curVal.toLowerCase() === "none" || curVal.toLowerCase() === "off";
            return (
              <div
                key={item.field}
                style={{
                  padding: 13,
                  borderRadius: 11,
                  border: `1.5px solid ${isRec ? "var(--accent)" : "var(--border-subtle)"}`,
                  background: isRec
                    ? "color-mix(in srgb, var(--accent) 6%, var(--bg-surface-subtle))"
                    : "var(--bg-surface-subtle)",
                  display: "flex",
                  flexDirection: "column",
                  gap: 9,
                }}
              >
                <div>
                  <div style={{ fontWeight: 600, fontSize: 13.5 }}>{item.title}</div>
                  <div style={{ fontSize: 12, color: "var(--text-secondary)", marginTop: 2 }}>{item.desc}</div>
                </div>
                <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                  <button
                    type="button"
                    className={`btn ${isRec ? "btn-primary" : ""}`}
                    style={{
                      flex: 1,
                      justifyContent: "center",
                      fontFamily: isRec ? "inherit" : "ui-monospace, Consolas, monospace",
                      fontWeight: 600,
                    }}
                    onClick={() => {
                      setHotkeyErr("");
                      setRecordingHotkeyTarget(isRec ? null : item.field);
                    }}
                    onKeyDown={(e) => handleRecordVoiceHotkey(e, item.field)}
                    onBlur={() => {
                      if (recordingHotkeyTarget === item.field) setRecordingHotkeyTarget(null);
                    }}
                  >
                    {isRec ? "请直接按下组合键…（Esc 取消）" : formatHotkeyDisplay(curVal)}
                  </button>
                  {!isDisabled && !isRec && (
                    <button
                      type="button"
                      className="btn"
                      title="清空并禁用此全局快捷键"
                      onClick={() => {
                        setHotkeyErr("");
                        patchVoiceTracked({ [item.field]: "none" });
                      }}
                    >
                      清空
                    </button>
                  )}
                  {curVal !== item.def && !isRec && (
                    <button
                      type="button"
                      className="btn"
                      title={`恢复默认 ${item.def}`}
                      onClick={() => {
                        const conflictErr = findVoiceHotkeyConflict(item.field, item.def);
                        if (conflictErr) {
                          setHotkeyErr(conflictErr);
                          return;
                        }
                        setHotkeyErr("");
                        patchVoiceTracked({ [item.field]: item.def });
                      }}
                    >
                      默认
                    </button>
                  )}
                </div>
              </div>
            );
          })}

          <div
            style={{
              padding: 13,
              borderRadius: 11,
              border: "1px solid var(--border-subtle)",
              background: "var(--bg-surface-subtle)",
              display: "flex",
              flexDirection: "column",
              gap: 9,
            }}
          >
            <div>
              <div style={{ fontWeight: 600, fontSize: 13.5 }}>全局快捷键触发方式</div>
              <div style={{ fontSize: 12, color: "var(--text-secondary)", marginTop: 2 }}>
                「点按」适合长段口述，「按住说话」松手自动上屏
              </div>
            </div>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6 }}>
              {(
                [
                  ["toggle", "点按开/关"],
                  ["hold", "按住说话"],
                ] as const
              ).map(([mode, label]) => (
                <button
                  key={mode}
                  type="button"
                  className={`btn ${(voice.trigger_mode || "toggle") === mode ? "btn-primary" : ""}`}
                  style={{ justifyContent: "center" }}
                  onClick={() => patchVoiceTracked({ trigger_mode: mode })}
                >
                  {label}
                </button>
              ))}
            </div>
          </div>
        </div>
      </section>

      {/* Track A: Base Ultra-Small Monolingual Dictation */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
            <Radio size={17} style={{ color: "var(--accent)" }} />
            <h2 className="card-title">轨道 A · 基础单语极速听写（按输入法模式自动切换）</h2>
          </div>
          <span className="badge badge-muted">全三语总计仅 137 MB</span>
        </div>

        <SwitchRow
          title="启用基础单语极速听写"
          description="中文模式自动启用 95 MB 中文模型（自带标点，简/繁随模式自动同步）、英文模式自动启用 29 MB 英语模型、日语模式自动启用 46 MB 日语模型，零显卡需求、秒级出字。"
          checked={voice.base_enabled}
          onChange={(v) => patchVoiceTracked({ base_enabled: v })}
        />

        <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(240px, 1fr))", gap: 10, marginTop: 12 }}>
          {baseModels.map((m) => (
            <div
              key={m.id}
              style={{
                padding: 12,
                borderRadius: 11,
                border: `1px solid ${m.installed ? "color-mix(in srgb, var(--accent) 40%, transparent)" : "var(--border-subtle)"}`,
                background: "var(--bg-surface-subtle)",
                display: "flex",
                flexDirection: "column",
                justifyContent: "space-between",
                gap: 8,
              }}
            >
              <div>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6 }}>
                  <strong style={{ fontSize: 13.5 }}>{m.name}</strong>
                  <span className="badge badge-muted">{m.badge}</span>
                </div>
                <p style={{ fontSize: 12, color: "var(--text-secondary)", margin: "6px 0" }}>{m.summary}</p>
                <div style={{ fontSize: 11.5, color: "var(--text-secondary)" }}>
                  硬件: {m.hardware_req} · 延迟: {m.expected_latency}
                </div>
              </div>
              <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
                {m.installed ? (
                  <>
                    {status?.sherpa_runtime_installed ? (
                      <span style={{ fontSize: 12, color: "var(--accent)", display: "inline-flex", alignItems: "center", gap: 4 }}>
                        <CheckCircle2 size={14} /> 已就绪 ({fmtBytes(m.disk_bytes)})
                      </span>
                    ) : (
                      <span style={{ fontSize: 12, color: "#d97706", display: "inline-flex", alignItems: "center", gap: 4 }}>
                        模型已下载，运行时待校验修复 ({fmtBytes(m.disk_bytes)})
                      </span>
                    )}
                    <button
                      type="button"
                      className="btn"
                      style={{ marginLeft: "auto" }}
                      disabled={isBusy}
                      title="重新校验模型与运行时完整性"
                      onClick={() => void handleDeploy(m)}
                    >
                      <RefreshCw size={13} /> 校验
                    </button>
                    <button
                      type="button"
                      className="btn"
                      disabled={isBusy}
                      onClick={() => void handleDeleteModel(m)}
                    >
                      <Trash2 size={13} /> 删除
                    </button>
                  </>
                ) : (
                  <>
                    <button
                      type="button"
                      className="btn btn-primary"
                      disabled={isBusy}
                      onClick={() => void handleDeploy(m)}
                    >
                      <Download size={13} /> 一键下载 ({fmtBytes(m.total_size_bytes)})
                    </button>
                    {m.disk_bytes > 0 && (
                      <button
                        type="button"
                        className="btn"
                        disabled={isBusy}
                        title="清理残留的未完成下载缓存"
                        onClick={() => void handleDeleteModel(m)}
                      >
                        <Trash2 size={13} /> 清缓存 ({fmtBytes(m.disk_bytes)})
                      </button>
                    )}
                  </>
                )}
              </div>
            </div>
          ))}
        </div>

        {status?.sherpa_runtime_installed && (
          <div style={{ marginTop: 10, display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: 12, color: "var(--text-secondary)" }}>
            <span>
              <ShieldCheck size={13} style={{ verticalAlign: "middle", marginRight: 4 }} />
              已安装轻量 sherpa-onnx {status.sherpa_runtime_version} 运行时（{fmtBytes(status.sherpa_runtime_bytes)}，SHA-256 已校验）
            </span>
            <button type="button" className="btn" disabled={isBusy} onClick={() => void handleUninstallSherpa()}>
              卸载轻量引擎
            </button>
          </div>
        )}
      </section>

      {/* Track B: AI Multilingual Mixed + 22 Dialects + Mainland/Taiwan Adaptive */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
            <Sparkles size={17} style={{ color: "var(--accent)" }} />
            <h2 className="card-title">轨道 B · AI 多语言混合与 22 种中文方言听写（独立启用）</h2>
          </div>
          <span className="badge badge-accent">中英日混输 · 两岸口音自适应</span>
        </div>

        <SwitchRow
          title="启用 AI 多语言混合 + 方言自适应听写"
          description="支持同句中/英/日自由混输、22 种中文方言（粤/川/吴/闽南/东北/河南/湖南等）以及大陆普通话/台湾国语三层自适应切换。"
          checked={voice.ai_mixed_enabled}
          onChange={(v) => patchVoiceTracked({ ai_mixed_enabled: v })}
        />

        <div className="item-row">
          <div>
            <div style={{ fontWeight: 600 }}>大陆普通话 / 台湾国语自适应模式</div>
            <div style={{ fontSize: 12.5, color: "var(--text-secondary)" }}>
              「自动自适应」综合输入法状态、闽南语/台湾特征词与端侧声学口音分析自动切换大陆简体或台湾正体用词（软件↔軟體、视频↔影片、地铁↔捷運）。
            </div>
          </div>
          <div style={{ display: "flex", gap: 6 }}>
            {(
              [
                ["auto", "自动自适应"],
                ["zh_cn", "锁定大陆简体"],
                ["zh_tw", "锁定台湾正体"],
              ] as const
            ).map(([val, label]) => (
              <button
                key={val}
                type="button"
                className={`btn ${voice.mandarin_variant === val ? "btn-primary" : ""}`}
                onClick={() => {
                  // R306: Persisted save commits variant override inside Rust core; never mutate override before save!
                  patchVoiceTracked({ mandarin_variant: val });
                }}
              >
                {label}
              </button>
            ))}
          </div>
        </div>

        <div className="item-row">
          <div>
            <div style={{ fontWeight: 600 }}>下载源与计算后端</div>
            <div style={{ fontSize: 12.5, color: "var(--text-secondary)" }}>
              国内优先 hf-mirror 加速镜像并执行 SHA-256 强校验；GPU 加速自动复用 Vulkan / Metal。
            </div>
          </div>
          <div style={{ display: "flex", gap: 8 }}>
            <select
              className="select"
              value={voice.download_source}
              onChange={(e) => patchVoiceTracked({ download_source: e.target.value })}
            >
              <option value="auto">国内镜像优先（推荐）</option>
              <option value="official">官方源直连</option>
            </select>
            <select
              className="select"
              value={voice.gpu_mode}
              onChange={(e) => patchVoiceTracked({ gpu_mode: e.target.value })}
            >
              <option value="auto">自动 GPU 加速</option>
              <option value="cpu">仅 CPU 运行</option>
            </select>
          </div>
        </div>

        <SwitchRow
          title="听写后可选经本机离线 AI（127.0.0.1）去口头禅润色"
          description="自动清理“呃、那个、就是说”等口语填充词并修正口误回改（仅在「AI 混输」页已启用本机环回离线 AI 时生效，绝不向公网转发本地听写文本）。"
          checked={voice.llm_polish}
          onChange={(v) => patchVoiceTracked({ llm_polish: v })}
        />

        <div className="item-row">
          <div>
            <div style={{ fontWeight: 600 }}>空闲自动卸载语音模型</div>
            <div style={{ fontSize: 12.5, color: "var(--text-secondary)" }}>
              长时间不使用语音听写时自动释放显存与内存（设为「常驻」可保证每次 0.2s 极速响应）。
            </div>
          </div>
          <select
            className="select"
            value={String(voice.idle_unload_mins)}
            onChange={(e) => patchVoiceTracked({ idle_unload_mins: Number(e.target.value) })}
          >
            <option value="0">常驻不卸载（推荐 16GB+ 显存/内存）</option>
            <option value="3">3 分钟空闲自动卸载</option>
            <option value="5">5 分钟空闲自动卸载（默认）</option>
            <option value="15">15 分钟空闲自动卸载</option>
          </select>
        </div>

        {/* 4 Offline AI Tiers */}
        <div style={{ display: "grid", gap: 10, marginTop: 12 }}>
          {aiModels.map((m) => {
            const selected = voice.ai_model_id === m.id;
            return (
              <div
                key={m.id}
                style={{
                  padding: 13,
                  borderRadius: 11,
                  border: `1.5px solid ${selected ? "var(--accent)" : "var(--border-subtle)"}`,
                  background: selected ? "color-mix(in srgb, var(--accent) 5%, var(--bg-surface-subtle))" : "var(--bg-surface-subtle)",
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  gap: 12,
                  flexWrap: "wrap",
                }}
              >
                <div style={{ flex: "1 1 320px" }}>
                  <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                    <strong style={{ fontSize: 14 }}>{m.name}</strong>
                    <span className="badge badge-muted">{m.badge}</span>
                    {selected && <span className="badge badge-accent">当前选中</span>}
                    {m.installed &&
                      !(m.engine === "LlamaServerAsr"
                        ? status?.llama_runtime_installed
                        : status?.sherpa_runtime_installed) && (
                        <span className="badge badge-muted" style={{ color: "#d97706" }}>
                          运行时待校验修复
                        </span>
                      )}
                  </div>
                  <div style={{ fontSize: 12.5, color: "var(--text-secondary)", marginTop: 4 }}>{m.summary}</div>
                  <div style={{ fontSize: 11.5, color: "var(--text-secondary)", marginTop: 5, display: "flex", gap: 12, flexWrap: "wrap" }}>
                    <span><Cpu size={12} style={{ verticalAlign: "middle", marginRight: 3 }} />{m.hardware_req}</span>
                    <span>占用: {fmtBytes(m.total_size_bytes)}</span>
                    <span>运行: {m.ram_vram_req}</span>
                    <span>速度: {m.expected_latency}</span>
                  </div>
                </div>
                <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
                  {m.installed ? (
                    <>
                      <button
                        type="button"
                        className={`btn ${selected ? "btn-primary" : ""}`}
                        onClick={() => patchVoiceTracked({ ai_model_id: m.id, ai_mixed_enabled: true })}
                      >
                        {selected ? "已启用" : "切换使用"}
                      </button>
                      <button
                        type="button"
                        className="btn"
                        disabled={isBusy}
                        title="重新校验模型与当前后端(GPU/CPU)运行时归档"
                        onClick={() => void handleDeploy(m)}
                      >
                        <RefreshCw size={13} /> 校验/修复
                      </button>
                      <button type="button" className="btn" disabled={isBusy} onClick={() => void handleDeleteModel(m)}>
                        <Trash2 size={13} /> 删除
                      </button>
                    </>
                  ) : (
                    <>
                      <button
                        type="button"
                        className="btn btn-primary"
                        disabled={isBusy}
                        onClick={() => void handleDeploy(m)}
                      >
                        <Download size={13} /> 一键部署 ({fmtBytes(m.total_size_bytes)})
                      </button>
                      {m.disk_bytes > 0 && (
                        <button
                          type="button"
                          className="btn"
                          disabled={isBusy}
                          title="清理残留的未完成下载缓存"
                          onClick={() => void handleDeleteModel(m)}
                        >
                          <Trash2 size={13} /> 清缓存 ({fmtBytes(m.disk_bytes)})
                        </button>
                      )}
                    </>
                  )}
                </div>
              </div>
            );
          })}

          {/* 0 MB Custom API Tier */}
          <div
            style={{
              padding: 13,
              borderRadius: 11,
              border: `1.5px solid ${voice.ai_model_id === "ai_custom_api" ? "var(--accent)" : "var(--border-subtle)"}`,
              background: "var(--bg-surface-subtle)",
            }}
          >
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
              <div>
                <strong>0 MB · 自定义私有 / 云端 ASR API（或局域网另一台电脑）</strong>
                <div style={{ fontSize: 12, color: "var(--text-secondary)", marginTop: 2 }}>
                  兼容 OpenAI <code>/v1/audio/transcriptions</code> 协议（如自建 GPU、阿里云 DashScope 或局域网星语语音中继），零本机硬盘占用。
                </div>
              </div>
              <button
                type="button"
                className={`btn ${voice.ai_model_id === "ai_custom_api" ? "btn-primary" : ""}`}
                onClick={() => patchVoiceTracked({ ai_model_id: "ai_custom_api", ai_mixed_enabled: true })}
              >
                {voice.ai_model_id === "ai_custom_api" ? "已选用 0 MB API" : "选用 0 MB API"}
              </button>
            </div>
            {voice.ai_model_id === "ai_custom_api" && (
              <div style={{ display: "grid", gap: 8, marginTop: 10 }}>
                <input
                  className="input"
                  placeholder="API 地址，如 https://api.example.com/v1/audio/transcriptions 或 http://192.168.1.50:18793/v1/audio/transcriptions"
                  value={voice.custom_api_url}
                  onChange={(e) => {
                    const nextUrl = e.target.value;
                    const nextOrigin = extractVoiceUrlOrigin(nextUrl);
                    const prevOrigin = customApiOriginRef.current;
                    // A14: Immediately clear Bearer token whenever API origin changes or URL clears!
                    const originChanged =
                      !nextOrigin || (prevOrigin !== "" && prevOrigin !== nextOrigin);
                    customApiOriginRef.current = nextOrigin;
                    if (originChanged && voice.custom_api_token) {
                      patchVoiceTracked({ custom_api_url: nextUrl, custom_api_token: "" });
                      setNotice({ text: "⚠️ 语音 API 来源已变更，已自动清空旧 Bearer Token 以防凭据泄露。" });
                    } else {
                      patchVoiceTracked({ custom_api_url: nextUrl });
                    }
                  }}
                />
                <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
                  <input
                    className="input"
                    type="password"
                    placeholder="Bearer API Token（可选）"
                    value={voice.custom_api_token}
                    onChange={(e) =>
                      patchVoiceTracked({
                        custom_api_url: voice.custom_api_url,
                        custom_api_token: e.target.value,
                      })
                    }
                  />
                  <input
                    className="input"
                    placeholder="模型名（如 qwen3-asr / whisper-1）"
                    value={voice.custom_api_model}
                    onChange={(e) => patchVoiceTracked({ custom_api_model: e.target.value })}
                  />
                </div>
              </div>
            )}
          </div>
        </div>
      </section>

      {/* Desktop LAN Voice Relay for Android / iOS */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 9 }}>
            <Wifi size={17} style={{ color: "var(--accent)" }} />
            <h2 className="card-title">局域网语音中继（手机直连本机旗舰 1.7B 引擎）</h2>
          </div>
          <span className={`badge ${status?.lan_relay_running ? "badge-accent" : "badge-muted"}`}>
            {status?.lan_relay_running ? `运行中 :${status.lan_relay_port}` : "未启动"}
          </span>
        </div>

        <div className="item-row" style={{ alignItems: "flex-start" }}>
          <div style={{ flex: 1 }}>
            <div style={{ fontWeight: 600 }}>让同局域网手机零耗电享用本机电脑 GPU 语音识别</div>
            <div style={{ fontSize: 12.5, color: "var(--text-secondary)", marginTop: 4 }}>
              开启后本机开放带随机 Bearer 令牌校验的局域网接口（默认端口 {voice.lan_relay_port}），在 Android 端「语音输入 → 局域网直连」填入下方地址与令牌即可直连本机 Qwen3-ASR 1.7B。
            </div>
            {status?.lan_relay_running && status.lan_relay_urls.length > 0 && (
              <div style={{ marginTop: 8, padding: 10, borderRadius: 8, background: "var(--bg-surface-subtle)", fontFamily: "monospace", fontSize: 12 }}>
                <div>接口地址: {status.lan_relay_urls[0]}</div>
                <div style={{ marginTop: 4 }}>鉴权令牌: {voice.lan_relay_token}</div>
              </div>
            )}
          </div>
          <div style={{ display: "flex", gap: 8 }}>
            <button type="button" className={`btn ${status?.lan_relay_running ? "" : "btn-primary"}`} disabled={mutating} onClick={() => void handleToggleLanRelay()}>
              {status?.lan_relay_running ? "停止局域网中继" : "启动局域网中继"}
            </button>
          </div>
        </div>
      </section>
    </div>
  );
};
