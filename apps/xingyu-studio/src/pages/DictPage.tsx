import React, { useEffect, useMemo, useRef, useState } from "react";
import { Download, FileUp, Pin, Plus, RefreshCw, RotateCcw, Search, ShieldCheck, Trash2 } from "lucide-react";
import { api } from "../api";
import { SwitchRow } from "../components/SwitchRow";
import type {
  AdvancedSettings,
  AssetUpdateProgress,
  AssetUpdateReport,
  AutoUpdateStatusView,
  CustomPhraseEntry,
  DictSettings,
  ExtraDictStatus,
  PrefRecord,
  SelfEvolutionStats,
  SyncSettings,
  XingYuSettings,
} from "../types";

interface DictPageProps {
  settings: XingYuSettings;
  prefs: PrefRecord[];
  syncSaveVersion: number;
  autoUpdateStatus: AutoUpdateStatusView | null;
  dictUpdateProgress: AssetUpdateProgress | null;
  updatingDicts: boolean;
  extraDictsSyncSnapshot: { seq: number; dicts: ExtraDictStatus[] } | null;
  onPatchDict: (patch: Partial<DictSettings>) => void;
  onPatchAdvanced: (patch: Partial<AdvancedSettings>) => void;
  onPatchSync: (patch: Partial<SyncSettings>) => void;
  onE2eeSyncNow: () => Promise<void>;
  onTestE2eeWebdav: () => Promise<string>;
  onToggleLanE2eeRelay: (currentlyRunning: boolean) => Promise<string>;
  onInstallExtraDict: (id: string, name: string, approxSize: string) => Promise<ExtraDictStatus[] | null>;
  onImportCustomDict: () => Promise<ExtraDictStatus[] | null>;
  onRemoveExtraDict: (id: string, name: string) => Promise<ExtraDictStatus[] | null>;
  onUpdateExtraDicts: (
    dictIds?: string[]
  ) => Promise<{
    report: AssetUpdateReport;
    dicts: ExtraDictStatus[];
    reload_failed?: boolean;
    reload_error?: string;
  } | null>;
  onPinWord: (schemaId: string, code: string, word: string) => Promise<void>;
  onDeleteWord: (schemaId: string, code: string, word: string) => Promise<void>;
  onClearPref: (schemaId: string, code: string, word: string) => Promise<void>;
  onImportLegacy: () => Promise<void>;
  onExportBackup: () => Promise<void>;
  onImportBackup: (replaceSettings: boolean) => Promise<void>;
}

interface DictBatchOp {
  kind: "install" | "remove";
  current: number;
  total: number;
  currentName: string;
}

function isCustomDictEntry(d: ExtraDictStatus): boolean {
  return Boolean(d.is_custom || d.source === "custom");
}

function fmtDictCheckTime(ms?: number): string {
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

export const DictPage: React.FC<DictPageProps> = ({
  settings,
  prefs,
  syncSaveVersion,
  autoUpdateStatus,
  dictUpdateProgress,
  updatingDicts,
  extraDictsSyncSnapshot,
  onPatchDict,
  onPatchAdvanced,
  onPatchSync,
  onE2eeSyncNow,
  onTestE2eeWebdav,
  onToggleLanE2eeRelay,
  onInstallExtraDict,
  onImportCustomDict,
  onRemoveExtraDict,
  onUpdateExtraDicts,
  onPinWord,
  onDeleteWord,
  onClearPref,
  onImportLegacy,
  onExportBackup,
  onImportBackup,
}) => {
  const dict = settings.dict;
  const sync = settings.sync;
  const [e2eeBusy, setE2eeBusy] = useState(false);
  const [e2eeMsg, setE2eeMsg] = useState("");
  const [relayRunning, setRelayRunning] = useState(false);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<"all" | "pin" | "delete">("all");
  const [newSchema, setNewSchema] = useState("wanxiang_pro");
  const [newCode, setNewCode] = useState("");
  const [newWord, setNewWord] = useState("");
  const [busy, setBusy] = useState(false);
  const [extraDicts, setExtraDicts] = useState<ExtraDictStatus[]>([]);
  const [busyDictId, setBusyDictId] = useState<string | null>(null);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set());
  const [batchOp, setBatchOp] = useState<DictBatchOp | null>(null);
  const [batchNotice, setBatchNotice] = useState<{ text: string; isError?: boolean } | null>(null);
  const [confirmBatchIds, setConfirmBatchIds] = useState<string[] | null>(null);
  const [confirmCustomDeleteId, setConfirmCustomDeleteId] = useState<string | null>(null);
  const [evoStats, setEvoStats] = useState<SelfEvolutionStats | null>(null);
  const [forgetWordInput, setForgetWordInput] = useState("");
  const [evoStatus, setEvoStatus] = useState("");
  const [evoBusy, setEvoBusy] = useState(false);
  const [dictSourceFilter, setDictSourceFilter] = useState<
    "all" | "wanxiang" | "zhwiki" | "thuocl" | "custom"
  >("all");
  const listReqSeqRef = useRef<number>(0);
  const relayReqSeqRef = useRef<number>(0);
  const lastAppliedSyncSeqRef = useRef<number>(extraDictsSyncSnapshot?.seq ?? 0);
  const mountedRef = useRef<boolean>(true);
  const confirmTimerRef = useRef<number | null>(null);
  const confirmBatchTimerRef = useRef<number | null>(null);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      if (confirmTimerRef.current !== null) {
        window.clearTimeout(confirmTimerRef.current);
      }
      if (confirmBatchTimerRef.current !== null) {
        window.clearTimeout(confirmBatchTimerRef.current);
      }
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    api
      .getSelfEvolutionStats()
      .then((s) => {
        if (!cancelled) setEvoStats(s);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, []);

  // R3-29 + R4-30: Query backend LAN relay status on mount AND strictly AFTER every committed backend
  // settings save (`syncSaveVersion`), discarding stale responses by monotonic request sequence!
  useEffect(() => {
    let cancelled = false;
    const reqSeq = ++relayReqSeqRef.current;
    api
      .getLanE2eeRelayStatus()
      .then((running) => {
        if (!cancelled && reqSeq === relayReqSeqRef.current) {
          setRelayRunning(Boolean(running));
        }
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [syncSaveVersion]);

  // BAR03-G: Version-tag listExtraDicts queries so late responses can NEVER overwrite a newer install/remove list!
  useEffect(() => {
    let cancelled = false;
    const reqSeq = ++listReqSeqRef.current;
    api
      .listExtraDicts()
      .then((list) => {
        if (!cancelled && reqSeq === listReqSeqRef.current) {
          setExtraDicts(list);
        }
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [dict.enabled_extra_dicts]);

  // Keep DictPage list in sync when background daily auto-update completes in App.tsx (ignore snapshots predating mount)
  useEffect(() => {
    if (!extraDictsSyncSnapshot || extraDictsSyncSnapshot.seq <= lastAppliedSyncSeqRef.current) {
      return;
    }
    lastAppliedSyncSeqRef.current = extraDictsSyncSnapshot.seq;
    listReqSeqRef.current += 1;
    setExtraDicts(extraDictsSyncSnapshot.dicts);
  }, [extraDictsSyncSnapshot]);

  // Safely reconcile selectedIds whenever the dict catalog changes (e.g. removed custom dicts)
  useEffect(() => {
    const validIds = new Set(extraDicts.map((d) => d.id));
    setSelectedIds((prev) => {
      if (prev.size === 0) return prev;
      let changed = false;
      const next = new Set<string>();
      for (const id of prev) {
        if (validIds.has(id)) next.add(id);
        else changed = true;
      }
      return changed ? next : prev;
    });
  }, [extraDicts]);

  const isDictOpBusy = busyDictId !== null || batchOp !== null || updatingDicts;

  const clearConfirmBatch = () => {
    setConfirmBatchIds(null);
    if (confirmBatchTimerRef.current !== null) {
      window.clearTimeout(confirmBatchTimerRef.current);
      confirmBatchTimerRef.current = null;
    }
  };

  const clearConfirmRemove = () => {
    clearConfirmBatch();
    setConfirmCustomDeleteId(null);
    if (confirmTimerRef.current !== null) {
      window.clearTimeout(confirmTimerRef.current);
      confirmTimerRef.current = null;
    }
  };

  // ST01: Always clear batch delete confirmation whenever selection changes (including catalog reconciliation).
  useEffect(() => {
    clearConfirmBatch();
  }, [selectedIds]);

  const toggleSelectDict = (id: string) => {
    clearConfirmRemove();
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const handleInstallExtraDict = async (item: ExtraDictStatus) => {
    if (isDictOpBusy) return;
    setBusyDictId(item.id);
    try {
      const list = await onInstallExtraDict(item.id, item.name, item.approx_size);
      if (list && mountedRef.current) {
        listReqSeqRef.current += 1;
        setExtraDicts(list);
      }
    } finally {
      if (mountedRef.current) setBusyDictId(null);
    }
  };

  const handleImportCustomDict = async () => {
    if (isDictOpBusy) return;
    setBusyDictId("__custom_import__");
    try {
      const list = await onImportCustomDict();
      if (list && mountedRef.current) {
        listReqSeqRef.current += 1;
        setExtraDicts(list);
      }
    } finally {
      if (mountedRef.current) setBusyDictId(null);
    }
  };

  const visibleExtraDicts = useMemo(() => {
    if (dictSourceFilter === "all") return extraDicts;
    return extraDicts.filter((d) => {
      if (dictSourceFilter === "custom") return isCustomDictEntry(d);
      return (d.source || "wanxiang") === dictSourceFilter;
    });
  }, [extraDicts, dictSourceFilter]);

  const customDictCount = useMemo(
    () => extraDicts.filter((d) => isCustomDictEntry(d)).length,
    [extraDicts]
  );

  const selectedUninstalledOfficial = useMemo(
    () => extraDicts.filter((d) => selectedIds.has(d.id) && !d.installed && !isCustomDictEntry(d)),
    [extraDicts, selectedIds]
  );

  const selectedInstalledOfficial = useMemo(
    () => extraDicts.filter((d) => selectedIds.has(d.id) && d.installed && !isCustomDictEntry(d)),
    [extraDicts, selectedIds]
  );

  const selectedInstalledAll = useMemo(
    () => extraDicts.filter((d) => selectedIds.has(d.id) && d.installed),
    [extraDicts, selectedIds]
  );

  const selectedInstalledIdsSorted = useMemo(
    () => selectedInstalledAll.map((d) => d.id).sort(),
    [selectedInstalledAll]
  );

  const isBatchRemoveArmedForCurrent = useMemo(() => {
    if (!confirmBatchIds || confirmBatchIds.length !== selectedInstalledIdsSorted.length) {
      return false;
    }
    return confirmBatchIds.every((id, idx) => id === selectedInstalledIdsSorted[idx]);
  }, [confirmBatchIds, selectedInstalledIdsSorted]);

  const handleSelectVisibleAll = () => {
    clearConfirmRemove();
    setSelectedIds(new Set(visibleExtraDicts.map((d) => d.id)));
  };

  const handleSelectVisibleInstalled = () => {
    clearConfirmRemove();
    setSelectedIds(new Set(visibleExtraDicts.filter((d) => d.installed).map((d) => d.id)));
  };

  const handleClearSelection = () => {
    clearConfirmRemove();
    setSelectedIds(new Set());
  };

  const handleUpdateAllInstalledDicts = async () => {
    if (isDictOpBusy) return;
    clearConfirmRemove();
    setBatchNotice(null);
    const res = await onUpdateExtraDicts();
    if (!mountedRef.current) return;
    if (res) {
      listReqSeqRef.current += 1;
      setExtraDicts(res.dicts);
      const baseText =
        res.report.summary || `已检查 ${res.report.checked} 套词库，更新 ${res.report.updated} 套`;
      setBatchNotice({
        text: res.reload_failed
          ? res.reload_error
            ? `${baseText}；${res.reload_error}，请点击顶部「重试刷新」或重启输入法`
            : `${baseText}；但未能通知输入法重载新词库，请点击顶部「重试刷新」或重启输入法`
          : baseText,
        isError: res.report.failed > 0 || Boolean(res.reload_failed),
      });
    }
  };

  const handleBatchInstall = async () => {
    const targets = selectedUninstalledOfficial;
    if (targets.length === 0 || isDictOpBusy) return;
    clearConfirmRemove();
    setBatchNotice(null);
    let succeeded = 0;
    let failed = 0;
    const succeededIds = new Set<string>();
    for (let i = 0; i < targets.length; i++) {
      const item = targets[i];
      if (mountedRef.current) {
        setBatchOp({
          kind: "install",
          current: i + 1,
          total: targets.length,
          currentName: item.name,
        });
      }
      const list = await onInstallExtraDict(item.id, item.name, item.approx_size);
      if (list) {
        succeeded += 1;
        succeededIds.add(item.id);
        if (mountedRef.current) {
          listReqSeqRef.current += 1;
          setExtraDicts(list);
        }
      } else {
        failed += 1;
      }
    }
    if (!mountedRef.current) return;
    setBatchOp(null);
    setSelectedIds((prev) => {
      const next = new Set(prev);
      for (const id of succeededIds) next.delete(id);
      return next;
    });
    setBatchNotice({
      text:
        failed > 0
          ? `批量下载安装完成：成功 ${succeeded} 套，失败 ${failed} 套（失败项已保留勾选以便重试）`
          : `批量下载安装完成：已安装并启用 ${succeeded} 套扩展词库`,
      isError: failed > 0,
    });
  };

  const handleBatchUpdate = async () => {
    const targetIds = selectedInstalledOfficial.map((d) => d.id);
    if (targetIds.length === 0 || isDictOpBusy) return;
    clearConfirmRemove();
    setBatchNotice(null);
    const res = await onUpdateExtraDicts(targetIds);
    if (!mountedRef.current) return;
    if (res) {
      listReqSeqRef.current += 1;
      setExtraDicts(res.dicts);
      if (res.report.failed === 0) {
        setSelectedIds((prev) => {
          const next = new Set(prev);
          for (const id of targetIds) next.delete(id);
          return next;
        });
      }
      const baseText =
        res.report.summary || `批量检查 ${res.report.checked} 套词库，更新 ${res.report.updated} 套`;
      setBatchNotice({
        text: res.reload_failed
          ? res.reload_error
            ? `${baseText}；${res.reload_error}，请点击顶部「重试刷新」或重启输入法`
            : `${baseText}；但未能通知输入法重载新词库，请点击顶部「重试刷新」或重启输入法`
          : baseText,
        isError: res.report.failed > 0 || Boolean(res.reload_failed),
      });
    }
  };

  const handleBatchRemove = async () => {
    const targets = selectedInstalledAll;
    if (targets.length === 0 || isDictOpBusy) return;
    const currentTargetIdsSorted = targets.map((d) => d.id).sort();
    const matchesArmed =
      confirmBatchIds !== null &&
      confirmBatchIds.length === currentTargetIdsSorted.length &&
      confirmBatchIds.every((id, idx) => id === currentTargetIdsSorted[idx]);
    // ST01: Bind confirmation strictly to the exact sorted target ID set; if targets changed during the
    // 4.5s window (e.g., another checked dict became installed), re-arm without deleting and reset timer.
    if (!matchesArmed) {
      clearConfirmRemove();
      setConfirmBatchIds(currentTargetIdsSorted);
      confirmBatchTimerRef.current = window.setTimeout(() => {
        if (mountedRef.current) setConfirmBatchIds(null);
        confirmBatchTimerRef.current = null;
      }, 4500);
      return;
    }
    clearConfirmRemove();
    setBatchNotice(null);
    let succeeded = 0;
    let failed = 0;
    const removedIds = new Set<string>();
    for (let i = 0; i < targets.length; i++) {
      const item = targets[i];
      if (mountedRef.current) {
        setBatchOp({
          kind: "remove",
          current: i + 1,
          total: targets.length,
          currentName: item.name,
        });
      }
      const list = await onRemoveExtraDict(item.id, item.name);
      if (list) {
        succeeded += 1;
        removedIds.add(item.id);
        if (mountedRef.current) {
          listReqSeqRef.current += 1;
          setExtraDicts(list);
        }
      } else {
        failed += 1;
      }
    }
    if (!mountedRef.current) return;
    setBatchOp(null);
    setSelectedIds((prev) => {
      const next = new Set(prev);
      for (const id of removedIds) next.delete(id);
      return next;
    });
    setBatchNotice({
      text:
        failed > 0
          ? `批量卸载/删除完成：成功 ${succeeded} 套，失败 ${failed} 套（失败项已保留勾选）`
          : `批量卸载/删除完成：已移除 ${succeeded} 套扩展词库`,
      isError: failed > 0,
    });
  };

  const handleToggleExtraDict = (item: ExtraDictStatus, enable: boolean) => {
    const cur = dict.enabled_extra_dicts ?? [];
    const next = enable
      ? Array.from(new Set([...cur, item.id]))
      : cur.filter((id) => id !== item.id);
    if (enable && !dict.use_extended_dicts) {
      onPatchDict({ use_extended_dicts: true, enabled_extra_dicts: next });
    } else {
      onPatchDict({ enabled_extra_dicts: next });
    }
  };

  const handleRemoveExtraDict = async (item: ExtraDictStatus) => {
    if (isDictOpBusy) return;
    // R2-08 + R3-10: Require explicit two-step confirmation before permanently deleting locally imported custom dicts.
    if (isCustomDictEntry(item) && confirmCustomDeleteId !== item.id) {
      clearConfirmRemove();
      setConfirmCustomDeleteId(item.id);
      confirmTimerRef.current = window.setTimeout(() => {
        if (mountedRef.current) setConfirmCustomDeleteId(null);
        confirmTimerRef.current = null;
      }, 5000);
      return;
    }
    clearConfirmRemove();
    setBusyDictId(item.id);
    try {
      const list = await onRemoveExtraDict(item.id, item.name);
      if (list && mountedRef.current) {
        listReqSeqRef.current += 1;
        setExtraDicts(list);
      }
    } finally {
      if (mountedRef.current) setBusyDictId(null);
    }
  };

  // Custom phrases form
  const [phraseAbbr, setPhraseAbbr] = useState("");
  const [phraseRank, setPhraseRank] = useState(1);
  const [phraseText, setPhraseText] = useState("");

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return prefs.filter((p) => {
      if (filter === "pin" && p.op.kind !== "Pin") return false;
      if (filter === "delete" && p.op.kind !== "Delete") return false;
      if (!q) return true;
      return (
        p.code.toLowerCase().includes(q) ||
        p.word.toLowerCase().includes(q) ||
        p.schema_id.toLowerCase().includes(q)
      );
    });
  }, [prefs, query, filter]);

  const pinCount = prefs.filter((p) => p.op.kind === "Pin").length;
  const delCount = prefs.filter((p) => p.op.kind === "Delete").length;

  const handleAddPref = async (kind: "pin" | "delete") => {
    if (!newCode.trim() || !newWord.trim()) return;
    setBusy(true);
    try {
      if (kind === "pin") {
        await onPinWord(newSchema, newCode.trim(), newWord.trim());
      } else {
        await onDeleteWord(newSchema, newCode.trim(), newWord.trim());
      }
      setNewCode("");
      setNewWord("");
    } finally {
      setBusy(false);
    }
  };

  const handleAddPhrase = () => {
    const abbr = phraseAbbr.trim().toLowerCase();
    const text = phraseText.trim();
    if (!abbr || !text) return;
    const entry: CustomPhraseEntry = {
      abbr,
      rank: Math.max(1, Math.min(9, phraseRank)),
      text,
      enabled: true,
    };
    const existsIdx = dict.custom_phrases.findIndex(
      (p) => p.abbr === abbr && p.text === text
    );
    const next =
      existsIdx >= 0
        ? dict.custom_phrases.map((p, i) => (i === existsIdx ? entry : p))
        : [entry, ...dict.custom_phrases];
    onPatchDict({ custom_phrases: next });
    setPhraseAbbr("");
    setPhraseText("");
  };

  const handleDeletePhrase = (idx: number) => {
    onPatchDict({
      custom_phrases: dict.custom_phrases.filter((_, i) => i !== idx),
    });
  };

  return (
    <div className="stack">
      <div className="page-head">
        <div>
          <h1 className="page-title">词库与同步</h1>
          <p className="page-desc">
            管理扩展词库、自定义短语、置顶屏蔽词及本地个人数据；全部数据默认仅保存在本机。
          </p>
        </div>
        <div className="page-actions" style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
          <button
            type="button"
            className="btn btn-primary"
            onClick={async () => {
              setBusy(true);
              try {
                await onExportBackup();
              } finally {
                setBusy(false);
              }
            }}
            disabled={busy}
          >
            <Download size={15} />
            导出备份
          </button>
          <button
            type="button"
            className="btn"
            onClick={async () => {
              setBusy(true);
              try {
                await onImportBackup(true);
              } finally {
                setBusy(false);
              }
            }}
            disabled={busy}
            title="从其他设备导出的备份文件恢复设置、短语与词频"
          >
            <FileUp size={15} />
            导入备份
          </button>
          <button
            type="button"
            className="btn"
            onClick={onImportLegacy}
            disabled={busy}
          >
            <Download size={15} />
            导入外部词频
          </button>
        </div>
      </div>

      {/* 0. 跨设备私有加密同步 */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <ShieldCheck size={17} style={{ color: "var(--accent)" }} />
            <h2 className="card-title">私有加密同步</h2>
          </div>
          <span className="badge badge-ok">端到端加密</span>
        </div>
        <p className="field-hint" style={{ marginBottom: 12 }}>
          无需账号，数据在本机加密后按需同步至自选目录、WebDAV 或局域网设备；AI 密钥与本机应用列表不参与同步。
        </p>

        <div className="segmented" role="group" aria-label="同步方式" style={{ marginBottom: 12 }}>
          {[
            { id: "off", label: "关闭" },
            { id: "folder", label: "同步文件夹" },
            { id: "webdav", label: "WebDAV" },
            { id: "lan", label: "局域网直连" },
          ].map((m) => (
            <button
              key={m.id}
              type="button"
              className="seg-opt"
              aria-pressed={(sync.e2ee_mode || "off") === m.id}
              onClick={async () => {
                // UI02: Automatically stop an active LAN relay listener when leaving LAN mode!
                if (m.id !== "lan" && relayRunning) {
                  try {
                    const stopMsg = await onToggleLanE2eeRelay(true);
                    const stillRunning = await api.getLanE2eeRelayStatus().catch(() => false);
                    setRelayRunning(stillRunning);
                    setE2eeMsg(stopMsg);
                  } catch (err) {
                    setE2eeMsg(`停止局域网中继失败: ${err}`);
                  }
                }
                onPatchSync({ e2ee_mode: m.id });
              }}
            >
              {m.label}
            </button>
          ))}
        </div>

        {/* UI02: Independent active LAN relay banner & stop button, always visible while listening regardless of selected mode */}
        {relayRunning && sync.e2ee_mode !== "lan" && (
          <div
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 8,
              padding: "8px 10px",
              marginBottom: 12,
              borderRadius: 8,
              border: "1px solid var(--border)",
              background: "var(--bg-subtle)",
            }}
          >
            <span style={{ fontSize: 12 }}>
              本机局域网中继仍在监听端口 :{sync.e2ee_lan_listen_port || 37890}
            </span>
            <button
              type="button"
              className="btn"
              onClick={async () => {
                try {
                  const m = await onToggleLanE2eeRelay(true);
                  const stillRunning = await api.getLanE2eeRelayStatus().catch(() => false);
                  setRelayRunning(stillRunning);
                  setE2eeMsg(m);
                } catch (err) {
                  setE2eeMsg(String(err));
                }
              }}
            >
              停止本机局域网中继
            </button>
          </div>
        )}

        {(sync.e2ee_mode || "off") !== "off" && (
          <div className="stack" style={{ gap: 10 }}>
            <label className="field">
              <span className="field-label">加密口令（各设备保持一致，仅存本机）</span>
              <input
                className="input"
                type="password"
                placeholder="至少 4 位，建议 10 位以上"
                value={sync.e2ee_passphrase || ""}
                onChange={(e) => onPatchSync({ e2ee_passphrase: e.target.value })}
              />
            </label>

            {sync.e2ee_mode === "folder" && (
              <div style={{ display: "flex", gap: 8, alignItems: "flex-end" }}>
                <label className="field" style={{ flex: 1 }}>
                  <span className="field-label">同步目录路径（如 OneDrive 或 iCloud Drive 文件夹）</span>
                  <input
                    className="input"
                    type="text"
                    placeholder="选择或粘贴本地网盘同步目录"
                    value={sync.e2ee_folder_path || ""}
                    onChange={(e) => onPatchSync({ e2ee_folder_path: e.target.value })}
                  />
                </label>
                <button
                  type="button"
                  className="btn"
                  onClick={async () => {
                    const p = await api.pickE2eeSyncFolder();
                    if (p) onPatchSync({ e2ee_folder_path: p });
                  }}
                >
                  选择文件夹
                </button>
              </div>
            )}

            {sync.e2ee_mode === "webdav" && (
              <>
                <label className="field">
                  <span className="field-label">WebDAV 目录地址（填写凭据时需使用 HTTPS）</span>
                  <input
                    className="input"
                    type="url"
                    placeholder="https://dav.example.com/xingyu"
                    value={sync.e2ee_webdav_url || ""}
                    onChange={(e) => {
                      const nextUrl = e.target.value;
                      // R2-28: Clear stored WebDAV credentials immediately when switching to a different origin!
                      const originOf = (raw: string) => {
                        try {
                          const u = new URL(raw.trim());
                          const p = u.port || (u.protocol === "https:" ? "443" : "80");
                          return `${u.protocol.toLowerCase()}//${u.hostname.toLowerCase()}:${p}`;
                        } catch {
                          return "";
                        }
                      };
                      const prevOrig = (sync.e2ee_webdav_cred_origin || originOf(sync.e2ee_webdav_url || "")).toLowerCase();
                      const nextOrig = originOf(nextUrl);
                      // R2-28 + R3-01: Clear stored WebDAV credentials on cross-origin change OR when URL becomes empty/invalid!
                      if (!nextOrig || (prevOrig && prevOrig !== nextOrig)) {
                        onPatchSync({
                          e2ee_webdav_url: nextUrl,
                          e2ee_webdav_username: "",
                          e2ee_webdav_password: "",
                          e2ee_webdav_cred_origin: "",
                        });
                      } else {
                        onPatchSync({ e2ee_webdav_url: nextUrl });
                      }
                    }}
                  />
                </label>
                <div className="grid-2" style={{ gap: 8 }}>
                  <label className="field">
                    <span className="field-label">用户名</span>
                    <input
                      className="input"
                      type="text"
                      value={sync.e2ee_webdav_username || ""}
                      onChange={(e) => onPatchSync({ e2ee_webdav_username: e.target.value })}
                    />
                  </label>
                  <label className="field">
                    <span className="field-label">应用专用密码（切换服务器地址时自动清空）</span>
                    <input
                      className="input"
                      type="password"
                      value={sync.e2ee_webdav_password || ""}
                      onChange={(e) => onPatchSync({ e2ee_webdav_password: e.target.value })}
                    />
                  </label>
                </div>
                <SwitchRow
                  title="允许局域网匿名 HTTP WebDAV"
                  description="仅限无账号密码的内网地址；配置用户名或密码时强制使用 HTTPS"
                  checked={!!sync.allow_webdav_lan_http}
                  onChange={(v) => onPatchSync({ allow_webdav_lan_http: v })}
                />
              </>
            )}

            {sync.e2ee_mode === "lan" && (
              <>
                <label className="field">
                  <span className="field-label">局域网对端地址（如 http://192.168.1.10:37890）</span>
                  <input
                    className="input"
                    type="url"
                    placeholder="http://192.168.x.x:37890"
                    value={sync.e2ee_lan_peer_url || ""}
                    onChange={(e) => onPatchSync({ e2ee_lan_peer_url: e.target.value })}
                  />
                </label>
                <SwitchRow
                  title="允许局域网 HTTP 传输"
                  description="在同一局域网内同步时启用（同步内容全程保持端到端加密）"
                  checked={sync.allow_lan_http}
                  onChange={(v) => onPatchSync({ allow_lan_http: v })}
                />
                <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
                  <button
                    type="button"
                    className="btn"
                    onClick={async () => {
                      try {
                        const m = await onToggleLanE2eeRelay(relayRunning);
                        const runningNow = await api.getLanE2eeRelayStatus().catch(() => !relayRunning);
                        setRelayRunning(runningNow);
                        setE2eeMsg(m);
                      } catch (err) {
                        setE2eeMsg(String(err));
                      }
                    }}
                  >
                    {relayRunning ? "停止本机局域网中继" : "启动本机局域网中继 (:37890)"}
                  </button>
                  <span style={{ fontSize: 12, color: "var(--text-secondary)" }}>
                    供同一局域网下的其他设备连接同步
                  </span>
                </div>
              </>
            )}

            {/* R2-42 + R3-04: Granular per-category E2EE consent toggles (`e2ee_sync_*`, decoupled from iCloud) */}
            <div className="stack" style={{ gap: 6, padding: "8px 10px", borderRadius: 8, background: "var(--bg-subtle)" }}>
              <span className="field-label">同步内容</span>
              <SwitchRow
                title="输入法与外观设置"
                description="拼音方案、外观主题与快捷键（不含 AI 密钥与应用列表）"
                checked={sync.e2ee_sync_settings ?? true}
                onChange={(v) => onPatchSync({ e2ee_sync_settings: v })}
              />
              <SwitchRow
                title="候选偏好与自定义短语"
                description="置顶、屏蔽词与个人自定义短语"
                checked={sync.e2ee_sync_prefs ?? true}
                onChange={(v) => onPatchSync({ e2ee_sync_prefs: v })}
              />
              <SwitchRow
                title="个人词频与学习记忆"
                description="常用词频、上下文联想与已遗忘词条记录"
                checked={sync.e2ee_sync_userdb ?? true}
                onChange={(v) => onPatchSync({ e2ee_sync_userdb: v })}
              />
            </div>

            <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center" }}>
              <button
                type="button"
                className="btn btn-primary"
                disabled={e2eeBusy}
                onClick={async () => {
                  setE2eeBusy(true);
                  setE2eeMsg("正在执行加密同步…");
                  try {
                    await onE2eeSyncNow();
                    setE2eeMsg("");
                  } finally {
                    setE2eeBusy(false);
                  }
                }}
              >
                {e2eeBusy ? "同步中…" : "立即同步"}
              </button>
              {sync.e2ee_mode === "webdav" && (
                <button
                  type="button"
                  className="btn"
                  disabled={e2eeBusy}
                  onClick={async () => {
                    setE2eeBusy(true);
                    try {
                      const msg = await onTestE2eeWebdav();
                      setE2eeMsg(msg);
                    } catch (err) {
                      setE2eeMsg(String(err));
                    } finally {
                      setE2eeBusy(false);
                    }
                  }}
                >
                  测试连接
                </button>
              )}
              {(e2eeMsg || sync.e2ee_last_status) && (
                <span style={{ fontSize: 12.5, color: "var(--text-secondary)" }}>
                  {e2eeMsg || sync.e2ee_last_status}
                </span>
              )}
            </div>
          </div>
        )}
      </section>

      {/* 1. 个人学习记录管理 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">个人学习记录</h2>
            <p className="card-subtitle">
              输入法在本地持续记录您的常用词频与组词习惯，密码、网址与邮箱内容会自动过滤，可随时遗忘单词或全部清空。
            </p>
          </div>
          <span className="badge badge-ok">
            {evoStats
              ? `词频 ${evoStats.learned_words} · 自造词 ${evoStats.synthesized_phrases} · 纠错 ${evoStats.correction_rules}`
              : "读取中…"}
          </span>
        </div>

        {evoStats && (
          <p className="field-hint" style={{ marginBottom: 10 }}>
            上下文联想 {evoStats.learned_bigrams} 条 · 已适配应用 {evoStats.adapted_apps} 个
            {evoStats.top_phrases.length > 0
              ? ` · 近期常用：${evoStats.top_phrases
                  .slice(0, 6)
                  .map((p) => p.word)
                  .join("、")}`
              : ""}
          </p>
        )}

        <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center" }}>
          <input
            className="input"
            style={{ flex: "1 1 220px" }}
            placeholder="输入要遗忘的词条（如误打词）"
            value={forgetWordInput}
            onChange={(e) => setForgetWordInput(e.target.value)}
          />
          <button
            type="button"
            className="btn"
            disabled={evoBusy || !forgetWordInput.trim()}
            onClick={async () => {
              const w = forgetWordInput.trim();
              if (!w) return;
              setEvoBusy(true);
              try {
                const res = await api.forgetLearnedWord(w);
                setEvoStats(res.data);
                setForgetWordInput("");
                setEvoStatus(
                  res.reload_status === "failed"
                    ? `已遗忘「${w}」，但未能通知输入法刷新，请稍后重试或重启输入法`
                    : `已遗忘「${w}」`
                );
              } catch (err) {
                setEvoStatus(`遗忘失败：${String(err)}`);
              } finally {
                setEvoBusy(false);
              }
            }}
          >
            遗忘该词
          </button>
          <button
            type="button"
            className="btn btn-danger"
            disabled={evoBusy}
            onClick={async () => {
              if (!window.confirm("确认清空本机所有动态词频、联想记忆与自造词记录？（不影响自定义短语与扩展词库）")) {
                return;
              }
              setEvoBusy(true);
              try {
                const res = await api.clearLearnedData();
                setEvoStats(res.data);
                setEvoStatus(
                  res.reload_status === "failed"
                    ? "已清空本地学习记录，但未能通知输入法刷新，请稍后重试或重启输入法"
                    : "已清空本机学习记录"
                );
              } catch (err) {
                setEvoStatus(`清空失败：${String(err)}`);
              } finally {
                setEvoBusy(false);
              }
            }}
          >
            <Trash2 size={14} />
            清空学习记录
          </button>
        </div>
        {evoStatus && (
          <p className="field-hint" style={{ marginTop: 8 }}>
            {evoStatus}
          </p>
        )}
      </section>

      {/* 1.5 专业扩展词库与本地导入 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">扩展词库</h2>
            <p className="card-subtitle">
              按需下载开源专业词库，或导入本地 <code>.dict.yaml</code>、<code>.tsv</code> 与纯文本词表。
            </p>
          </div>
          <div style={{ display: "flex", alignItems: "center", gap: 8, flexShrink: 0, flexWrap: "wrap" }}>
            <span className="badge badge-accent">
              已启用 {extraDicts.filter((d) => d.enabled).length} / {extraDicts.length || 23}
            </span>
            <button
              type="button"
              className="btn btn-sm"
              disabled={isDictOpBusy}
              onClick={() => void handleUpdateAllInstalledDicts()}
            >
              <RefreshCw size={13} />
              {updatingDicts ? "更新中…" : "更新已装词库"}
            </button>
            <button
              type="button"
              className="btn btn-sm btn-primary"
              disabled={isDictOpBusy}
              onClick={handleImportCustomDict}
            >
              <FileUp size={13} />
              {busyDictId === "__custom_import__" ? "导入中…" : "导入本地词库"}
            </button>
          </div>
        </div>

        <div className="switch-list" style={{ marginBottom: 12 }}>
          <SwitchRow
            title="启用已安装的扩展词库"
            description="关闭后将临时停用所有已安装的扩展词库，保留本地文件"
            checked={dict.use_extended_dicts}
            disabled={isDictOpBusy}
            onChange={(v) => onPatchDict({ use_extended_dicts: v })}
          />
          <SwitchRow
            title="自动更新已安装的扩展词库"
            description={`每日检查已安装词库更新（上次检查：${fmtDictCheckTime(autoUpdateStatus?.state.last_dict_update_ms)}${autoUpdateStatus?.state.last_dict_summary ? ` · ${autoUpdateStatus.state.last_dict_summary}` : ""}）`}
            checked={settings.advanced.auto_update_dicts ?? autoUpdateStatus?.auto_update_dicts ?? true}
            disabled={isDictOpBusy}
            onChange={(v) => onPatchAdvanced({ auto_update_dicts: v })}
          />
        </div>

        {dictUpdateProgress &&
          (updatingDicts || dictUpdateProgress.stage === "done" || dictUpdateProgress.stage === "error") && (
            <div
              role="status"
              aria-live="polite"
              className={`progress-panel ${dictUpdateProgress.stage === "error" ? "is-error" : ""}`}
              style={{ marginTop: 0, marginBottom: 12 }}
            >
              <div className="progress-head">
                <span style={{ fontWeight: 600 }}>{dictUpdateProgress.message}</span>
                <span className="progress-meta">
                  {dictUpdateProgress.total > 0
                    ? `${dictUpdateProgress.current_index}/${dictUpdateProgress.total} · `
                    : ""}
                  {Math.round(Math.max(0, Math.min(100, dictUpdateProgress.percent)))}%
                </span>
              </div>
              {dictUpdateProgress.stage !== "error" && (
                <div
                  className="progress-track"
                  role="progressbar"
                  aria-valuemin={0}
                  aria-valuemax={100}
                  aria-valuenow={Math.round(Math.max(0, Math.min(100, dictUpdateProgress.percent)))}
                >
                  <div
                    className="progress-fill"
                    style={{ width: `${Math.max(2, Math.min(100, dictUpdateProgress.percent))}%` }}
                  />
                </div>
              )}
            </div>
          )}

        {batchOp && (
          <div role="status" aria-live="polite" className="progress-panel" style={{ marginTop: 0, marginBottom: 12 }}>
            <div className="progress-head">
              <span style={{ fontWeight: 600 }}>
                {batchOp.kind === "install" ? "正在批量下载安装" : "正在批量卸载/删除"}：{batchOp.currentName}
              </span>
              <span className="progress-meta">
                {batchOp.current} / {batchOp.total}
              </span>
            </div>
            <div
              className="progress-track"
              role="progressbar"
              aria-valuemin={0}
              aria-valuemax={batchOp.total}
              aria-valuenow={batchOp.current}
            >
              <div
                className="progress-fill"
                style={{ width: `${Math.max(4, Math.round((batchOp.current / Math.max(1, batchOp.total)) * 100))}%` }}
              />
            </div>
          </div>
        )}

        {batchNotice && (
          <div
            role="status"
            style={{
              padding: "9px 12px",
              borderRadius: 10,
              marginBottom: 12,
              fontSize: 12.5,
              background: batchNotice.isError ? "var(--danger-soft)" : "var(--bg-surface-subtle)",
              border: `1px solid ${batchNotice.isError ? "color-mix(in srgb, var(--danger) 40%, transparent)" : "var(--border-subtle)"}`,
              color: batchNotice.isError ? "var(--danger)" : "var(--text-primary)",
            }}
          >
            {batchNotice.text}
          </div>
        )}

        <div style={{ display: "flex", gap: 6, flexWrap: "wrap", marginBottom: 10 }}>
          {(
            [
              ["all", `全部 (${extraDicts.length || 23})`],
              ["custom", `本地导入 (${customDictCount})`],
              ["wanxiang", `专业词库 (${extraDicts.filter((d) => d.source === "wanxiang").length || 10})`],
              ["zhwiki", `百科词典 (${extraDicts.filter((d) => d.source === "zhwiki").length || 3})`],
              ["thuocl", `清华 THUOCL (${extraDicts.filter((d) => d.source === "thuocl").length || 10})`],
            ] as const
          ).map(([key, label]) => (
            <button
              key={key}
              type="button"
              className={`btn btn-sm ${dictSourceFilter === key ? "btn-primary" : ""}`}
              onClick={() => setDictSourceFilter(key)}
            >
              {label}
            </button>
          ))}
        </div>

        <div className="dict-quick-bar">
          <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center" }}>
            <button
              type="button"
              className="btn btn-sm"
              disabled={isDictOpBusy || visibleExtraDicts.length === 0}
              onClick={handleSelectVisibleAll}
            >
              全选当前列表
            </button>
            <button
              type="button"
              className="btn btn-sm"
              disabled={isDictOpBusy || visibleExtraDicts.every((d) => !d.installed)}
              onClick={handleSelectVisibleInstalled}
            >
              仅选已安装
            </button>
            <button
              type="button"
              className="btn btn-sm"
              disabled={isDictOpBusy || selectedIds.size === 0}
              onClick={handleClearSelection}
            >
              取消全选
            </button>
          </div>
          {selectedIds.size > 0 && (
            <span className="badge badge-accent">已选 {selectedIds.size} 项</span>
          )}
        </div>

        {selectedIds.size > 0 && (
          <div className="dict-batch-bar" role="region" aria-label="词库批量操作栏">
            <span style={{ fontSize: 13, fontWeight: 600 }}>
              批量操作（已勾选 {selectedIds.size} 项）
            </span>
            <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
              <button
                type="button"
                className="btn btn-sm btn-primary"
                disabled={isDictOpBusy || selectedUninstalledOfficial.length === 0}
                onClick={() => void handleBatchInstall()}
              >
                <Download size={13} />
                批量下载安装 ({selectedUninstalledOfficial.length})
              </button>
              <button
                type="button"
                className="btn btn-sm"
                disabled={isDictOpBusy || selectedInstalledOfficial.length === 0}
                onClick={() => void handleBatchUpdate()}
              >
                <RefreshCw size={13} />
                批量更新 ({selectedInstalledOfficial.length})
              </button>
              <button
                type="button"
                className="btn btn-sm btn-danger"
                disabled={isDictOpBusy || selectedInstalledAll.length === 0}
                onClick={() => void handleBatchRemove()}
              >
                <Trash2 size={13} />
                {isBatchRemoveArmedForCurrent
                  ? selectedInstalledAll.some((d) => isCustomDictEntry(d))
                    ? `再次点击确认永久删除（含 ${selectedInstalledAll.filter((d) => isCustomDictEntry(d)).length} 套本地自定义词库，共 ${selectedInstalledAll.length} 套）`
                    : `再次点击确认卸载 (${selectedInstalledAll.length})`
                  : `批量卸载/删除 (${selectedInstalledAll.length})`}
              </button>
            </div>
          </div>
        )}

        <div>
          {visibleExtraDicts.length === 0 && (
            <p className="field-hint" style={{ padding: "12px 0" }}>
              {dictSourceFilter === "custom"
                ? "尚未导入本地词库。点击右上角「导入本地词库」可导入 .dict.yaml、.tsv 或纯中文词表 .txt。"
                : "正在加载词库列表…"}
            </p>
          )}
          {visibleExtraDicts.map((item) => {
            const isWorking = busyDictId === item.id;
            const licenseLabel = item.license || (isCustomDictEntry(item) ? "本地导入" : "CC-BY-4.0");
            const isSelected = selectedIds.has(item.id);
            return (
              <div key={item.id} className="item-row" style={{ gap: 12 }}>
                <div className="dict-check-wrap">
                  <input
                    type="checkbox"
                    className="dict-checkbox"
                    aria-label={`选择词库 ${item.name}`}
                    checked={isSelected}
                    disabled={isDictOpBusy}
                    onChange={() => toggleSelectDict(item.id)}
                  />
                  <div style={{ minWidth: 0, flex: 1 }}>
                    <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                      <strong style={{ fontSize: 14.5 }}>{item.name}</strong>
                      <span className="code-chip">{item.id}</span>
                      <span className="badge badge-muted">{licenseLabel}</span>
                      <span className="badge badge-muted">{item.approx_size}</span>
                      {item.installed && (
                        <span className={`badge ${item.enabled ? "badge-ok" : "badge-muted"}`}>
                          {item.enabled ? "已启用" : "已下载(未启用)"}
                          {item.entry_count > 0 ? ` · ${item.entry_count.toLocaleString()} 词` : ""}
                        </span>
                      )}
                    </div>
                    <div style={{ fontSize: 12.5, color: "var(--text-secondary)", marginTop: 3 }}>
                      {item.description}
                    </div>
                  </div>
                </div>
                <div style={{ display: "flex", alignItems: "center", gap: 8, flexShrink: 0 }}>
                  {!item.installed ? (
                    <button
                      type="button"
                      className="btn btn-sm btn-primary"
                      disabled={isDictOpBusy}
                      onClick={() => handleInstallExtraDict(item)}
                    >
                      <Download size={13} />
                      {isWorking ? "下载中..." : "下载安装"}
                    </button>
                  ) : (
                    <>
                      <button
                        type="button"
                        className={`btn btn-sm ${item.enabled ? "" : "btn-primary"}`}
                        disabled={isDictOpBusy}
                        onClick={() => handleToggleExtraDict(item, !item.enabled)}
                      >
                        {item.enabled ? "停用" : "启用"}
                      </button>
                      <button
                        type="button"
                        className="btn btn-sm btn-danger"
                        disabled={isDictOpBusy}
                        onClick={() => handleRemoveExtraDict(item)}
                      >
                        <Trash2 size={13} />
                        {isCustomDictEntry(item)
                          ? confirmCustomDeleteId === item.id
                            ? "确认永久删除"
                            : "删除"
                          : "卸载"}
                      </button>
                    </>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      </section>

      {/* 2. 自定义短语 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">自定义短语</h2>
            <p className="card-subtitle">
              输入缩写快速输出常用文本、符号或日期宏（支持 $year / $month / $day / $hour / $minute）。
            </p>
          </div>
          <span className="badge badge-accent">{dict.custom_phrases.length} 条</span>
        </div>

        <div
          style={{
            display: "grid",
            gridTemplateColumns: "140px 84px 1fr auto",
            gap: 10,
            alignItems: "end",
            marginBottom: 14,
          }}
        >
          <label className="field">
            <span className="field-label">缩写编码</span>
            <input
              className="input"
              placeholder="如 aaerfa / mymail"
              value={phraseAbbr}
              onChange={(e) => setPhraseAbbr(e.target.value)}
            />
          </label>
          <label className="field">
            <span className="field-label">候选位</span>
            <input
              type="number"
              className="input"
              min={1}
              max={9}
              value={phraseRank}
              onChange={(e) => setPhraseRank(Number(e.target.value) || 1)}
            />
          </label>
          <label className="field">
            <span className="field-label">展开内容</span>
            <input
              className="input"
              placeholder="如 α / ✅ / name@example.com"
              value={phraseText}
              onChange={(e) => setPhraseText(e.target.value)}
            />
          </label>
          <button
            type="button"
            className="btn btn-primary"
            disabled={!phraseAbbr.trim() || !phraseText.trim()}
            onClick={handleAddPhrase}
          >
            <Plus size={15} />
            添加短语
          </button>
        </div>

        <div>
          {dict.custom_phrases.map((item, idx) => (
            <div key={`${item.abbr}-${item.text}-${idx}`} className="item-row">
              <div style={{ display: "flex", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
                <span className="code-chip">{item.abbr}</span>
                <span className="badge badge-muted">第 {item.rank} 位</span>
                <strong style={{ fontSize: 14.5 }}>{item.text}</strong>
              </div>
              <button
                type="button"
                className="btn btn-sm btn-danger"
                onClick={() => handleDeletePhrase(idx)}
              >
                <Trash2 size={13} />
                删除
              </button>
            </div>
          ))}
        </div>
      </section>

      {/* 3. 置顶与屏蔽词 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">置顶与屏蔽词</h2>
            <p className="card-subtitle">
              按方案与编码单独记录；打字时鼠标悬停候选词也可直接置顶或隐藏。
            </p>
          </div>
          <div style={{ position: "relative", minInlineSize: 210 }}>
            <Search
              size={15}
              style={{
                position: "absolute",
                left: 11,
                top: "50%",
                transform: "translateY(-50%)",
                color: "var(--text-muted)",
                pointerEvents: "none",
              }}
            />
            <input
              className="input"
              style={{ paddingInlineStart: 34 }}
              placeholder="搜索编码或词条..."
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
          </div>
        </div>

        <div
          style={{
            display: "grid",
            gridTemplateColumns: "140px 1fr 1fr auto auto",
            gap: 10,
            alignItems: "end",
            marginBottom: 14,
          }}
        >
          <label className="field">
            <span className="field-label">方案</span>
            <select
              className="select"
              value={newSchema}
              onChange={(e) => setNewSchema(e.target.value)}
            >
              <option value="wanxiang_pro">简体双拼</option>
              <option value="wanxiang_pro_tw">台湾正体</option>
              <option value="jaroomaji">日语模式</option>
            </select>
          </label>
          <label className="field">
            <span className="field-label">编码</span>
            <input
              className="input"
              placeholder="woui"
              value={newCode}
              onChange={(e) => setNewCode(e.target.value)}
            />
          </label>
          <label className="field">
            <span className="field-label">词条</span>
            <input
              className="input"
              placeholder="卧室"
              value={newWord}
              onChange={(e) => setNewWord(e.target.value)}
            />
          </label>
          <button
            type="button"
            className="btn btn-primary"
            disabled={busy || !newCode.trim() || !newWord.trim()}
            onClick={() => handleAddPref("pin")}
          >
            <Plus size={15} />
            固定首位
          </button>
          <button
            type="button"
            className="btn btn-danger"
            disabled={busy || !newCode.trim() || !newWord.trim()}
            onClick={() => handleAddPref("delete")}
          >
            <Trash2 size={15} />
            隐藏删词
          </button>
        </div>

        <div style={{ marginBottom: 12 }}>
          <div className="segmented" role="group" aria-label="筛选规则类型">
            <button
              type="button"
              className="seg-opt"
              aria-pressed={filter === "all"}
              onClick={() => setFilter("all")}
            >
              全部 ({prefs.length})
            </button>
            <button
              type="button"
              className="seg-opt"
              aria-pressed={filter === "pin"}
              onClick={() => setFilter("pin")}
            >
              已置顶 ({pinCount})
            </button>
            <button
              type="button"
              className="seg-opt"
              aria-pressed={filter === "delete"}
              onClick={() => setFilter("delete")}
            >
              已隐藏 ({delCount})
            </button>
          </div>
        </div>

        {filtered.length === 0 ? (
          <div
            style={{
              padding: "28px 12px",
              textAlign: "center",
              color: "var(--text-secondary)",
              fontSize: 13.5,
            }}
          >
            {prefs.length === 0
              ? "还没有置顶或删词记录，可在上方新增或点右上角导入外部词频记忆。"
              : "没有匹配当前筛选条件的记录。"}
          </div>
        ) : (
          <div>
            {filtered.map((rec) => (
              <div
                key={`${rec.schema_id}:${rec.code}:${rec.word}`}
                className="item-row"
              >
                <div style={{ display: "flex", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
                  <span
                    className={`badge ${
                      rec.op.kind === "Pin" ? "badge-accent" : "badge-danger"
                    }`}
                  >
                    {rec.op.kind === "Pin" ? (
                      <>
                        <Pin size={11} /> 固定第 {rec.op.slot} 位
                      </>
                    ) : (
                      <>
                        <Trash2 size={11} /> 已屏蔽
                      </>
                    )}
                  </span>
                  <strong style={{ fontSize: 15 }}>{rec.word}</strong>
                  <span className="code-chip">{rec.code}</span>
                  <span style={{ fontSize: 12, color: "var(--text-muted)" }}>
                    {rec.schema_id}
                  </span>
                </div>

                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() => onClearPref(rec.schema_id, rec.code, rec.word)}
                >
                  <RotateCcw size={13} />
                  还原默认
                </button>
              </div>
            ))}
          </div>
        )}
      </section>
    </div>
  );
};
