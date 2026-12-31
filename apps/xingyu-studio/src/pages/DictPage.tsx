import React, { useEffect, useMemo, useRef, useState } from "react";
import { Download, FileUp, Pin, Plus, RotateCcw, Search, ShieldCheck, Trash2 } from "lucide-react";
import { api } from "../api";
import { SwitchRow } from "../components/SwitchRow";
import type {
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
  onPatchDict: (patch: Partial<DictSettings>) => void;
  onPatchSync: (patch: Partial<SyncSettings>) => void;
  onE2eeSyncNow: () => Promise<void>;
  onTestE2eeWebdav: () => Promise<string>;
  onToggleLanE2eeRelay: (currentlyRunning: boolean) => Promise<string>;
  onInstallExtraDict: (id: string, name: string, approxSize: string) => Promise<ExtraDictStatus[] | null>;
  onImportCustomDict: () => Promise<ExtraDictStatus[] | null>;
  onRemoveExtraDict: (id: string, name: string) => Promise<ExtraDictStatus[] | null>;
  onPinWord: (schemaId: string, code: string, word: string) => Promise<void>;
  onDeleteWord: (schemaId: string, code: string, word: string) => Promise<void>;
  onClearPref: (schemaId: string, code: string, word: string) => Promise<void>;
  onImportLegacy: () => Promise<void>;
  onExportBackup: () => Promise<void>;
  onImportBackup: (replaceSettings: boolean) => Promise<void>;
}

export const DictPage: React.FC<DictPageProps> = ({
  settings,
  prefs,
  syncSaveVersion,
  onPatchDict,
  onPatchSync,
  onE2eeSyncNow,
  onTestE2eeWebdav,
  onToggleLanE2eeRelay,
  onInstallExtraDict,
  onImportCustomDict,
  onRemoveExtraDict,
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
  const [evoStats, setEvoStats] = useState<SelfEvolutionStats | null>(null);
  const [forgetWordInput, setForgetWordInput] = useState("");
  const [evoStatus, setEvoStatus] = useState("");
  const [evoBusy, setEvoBusy] = useState(false);
  const [dictSourceFilter, setDictSourceFilter] = useState<
    "all" | "wanxiang" | "zhwiki" | "thuocl" | "custom"
  >("all");
  const listReqSeqRef = useRef<number>(0);
  const relayReqSeqRef = useRef<number>(0);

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

  const handleInstallExtraDict = async (item: ExtraDictStatus) => {
    setBusyDictId(item.id);
    try {
      const list = await onInstallExtraDict(item.id, item.name, item.approx_size);
      if (list) {
        listReqSeqRef.current += 1;
        setExtraDicts(list);
      }
    } finally {
      setBusyDictId(null);
    }
  };

  const handleImportCustomDict = async () => {
    setBusyDictId("__custom_import__");
    try {
      const list = await onImportCustomDict();
      if (list) {
        listReqSeqRef.current += 1;
        setExtraDicts(list);
      }
    } finally {
      setBusyDictId(null);
    }
  };

  const visibleExtraDicts = useMemo(() => {
    if (dictSourceFilter === "all") return extraDicts;
    return extraDicts.filter((d) => {
      if (dictSourceFilter === "custom") return Boolean(d.is_custom || d.source === "custom");
      return (d.source || "wanxiang") === dictSourceFilter;
    });
  }, [extraDicts, dictSourceFilter]);

  const customDictCount = useMemo(
    () => extraDicts.filter((d) => Boolean(d.is_custom || d.source === "custom")).length,
    [extraDicts]
  );

  const handleToggleExtraDict = (item: ExtraDictStatus, enable: boolean) => {
    const cur = dict.enabled_extra_dicts ?? [];
    const next = enable
      ? Array.from(new Set([...cur, item.id]))
      : cur.filter((id) => id !== item.id);
    onPatchDict({ enabled_extra_dicts: next });
  };

  const handleRemoveExtraDict = async (item: ExtraDictStatus) => {
    setBusyDictId(item.id);
    try {
      const list = await onRemoveExtraDict(item.id, item.name);
      if (list) {
        listReqSeqRef.current += 1;
        setExtraDicts(list);
      }
    } finally {
      setBusyDictId(null);
    }
  };

  // Custom phrases form (Sogou 自定义短语)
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
          <h1 className="page-title">词库、自定义短语与置顶删词</h1>
          <p className="page-desc">
            管理专业扩展词库、自定义短语与本机置顶/删词偏好（默认 100% 离线保存在本机，仅在您主动开启并点击 E2EE 同步时经本地端到端加密同步至自选目录或节点）。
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
            导出个人备份 (.json)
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
            title="从 PC / Mac / Android / iOS 导出的备份文件恢复设置、短语、置顶删词与词频"
          >
            <FileUp size={15} />
            导入个人备份
          </button>
          <button
            type="button"
            className="btn"
            onClick={onImportLegacy}
            disabled={busy}
          >
            <Download size={15} />
            导入旧版 Rime 词频
          </button>
        </div>
      </div>

      {/* 0. 跨端零账号端到端加密自动同步（Folder / WebDAV / LAN） */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <ShieldCheck size={17} style={{ color: "var(--accent)" }} />
            <h2 className="card-title">跨端零账号端到端加密同步（E2EE）</h2>
          </div>
          <span className="badge badge-ok">Argon2id + AES-256-GCM</span>
        </div>
        <p className="field-hint" style={{ marginBottom: 12 }}>
          无需注册星语账号，点击「立即 E2EE 双向同步」时在本地以 Argon2id + AES-256-GCM 加密后与您的 OneDrive / iCloud Drive / WebDAV 或局域网节点手动双向合并（默认关闭，绝不后台静默联网，AI 密钥与本机应用列表绝不离开本机）。
        </p>

        <div className="segmented" role="group" aria-label="E2EE 同步方式" style={{ marginBottom: 12 }}>
          {[
            { id: "off", label: "关闭" },
            { id: "folder", label: "同步文件夹 (OneDrive/iCloud)" },
            { id: "webdav", label: "WebDAV (坚果云/NAS)" },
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
              <span className="field-label">端到端加密口令（各设备填写相同口令，仅存本机绝不上传）</span>
              <input
                className="input"
                type="password"
                placeholder="至少 4 位，建议 10 位以上混合口令"
                value={sync.e2ee_passphrase || ""}
                onChange={(e) => onPatchSync({ e2ee_passphrase: e.target.value })}
              />
            </label>

            {sync.e2ee_mode === "folder" && (
              <div style={{ display: "flex", gap: 8, alignItems: "flex-end" }}>
                <label className="field" style={{ flex: 1 }}>
                  <span className="field-label">同步文件夹路径（如 OneDrive\XingYuIME 或 iCloud Drive 目录）</span>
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
                  <span className="field-label">WebDAV 目录地址（含用户名/密码时强制 HTTPS；如 https://dav.jianguoyun.com/dav/XingYu）</span>
                  <input
                    className="input"
                    type="url"
                    placeholder="https://dav.jianguoyun.com/dav/XingYu"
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
                    <span className="field-label">WebDAV 用户名</span>
                    <input
                      className="input"
                      type="text"
                      value={sync.e2ee_webdav_username || ""}
                      onChange={(e) => onPatchSync({ e2ee_webdav_username: e.target.value })}
                    />
                  </label>
                  <label className="field">
                    <span className="field-label">应用专用密码（仅存本机，跨站修改地址自动清空）</span>
                    <input
                      className="input"
                      type="password"
                      value={sync.e2ee_webdav_password || ""}
                      onChange={(e) => onPatchSync({ e2ee_webdav_password: e.target.value })}
                    />
                  </label>
                </div>
                <SwitchRow
                  title="允许局域网匿名 HTTP WebDAV（不含账号密码）"
                  description="仅针对无认证的 192.168.x.x / 10.x.x.x / .local 内网节点；填写用户名或密码时始终强制 HTTPS"
                  checked={!!sync.allow_webdav_lan_http}
                  onChange={(v) => onPatchSync({ allow_webdav_lan_http: v })}
                />
              </>
            )}

            {sync.e2ee_mode === "lan" && (
              <>
                <label className="field">
                  <span className="field-label">对端局域网中继地址（例如 http://192.168.1.10:37890）</span>
                  <input
                    className="input"
                    type="url"
                    placeholder="http://192.168.x.x:37890"
                    value={sync.e2ee_lan_peer_url || ""}
                    onChange={(e) => onPatchSync({ e2ee_lan_peer_url: e.target.value })}
                  />
                </label>
                <SwitchRow
                  title="允许局域网 HTTP 中继通信"
                  description="同一家庭 Wi-Fi 下启用（载荷本身全程 AES-256-GCM 端到端加密）"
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
                    {relayRunning ? "停止本机局域网中继" : "在本机启动局域网中继 (:37890)"}
                  </button>
                  <span style={{ fontSize: 12, color: "var(--text-secondary)" }}>
                    供 Mac / Android / iPhone 填写本机局域网 IP 一键拉取/合并密文
                  </span>
                </div>
              </>
            )}

            {/* R2-42 + R3-04: Granular per-category E2EE consent toggles (`e2ee_sync_*`, decoupled from iCloud) */}
            <div className="stack" style={{ gap: 6, padding: "8px 10px", borderRadius: 8, background: "var(--bg-subtle)" }}>
              <span className="field-label">同步数据类别（关闭的类别绝不上传，也不覆盖远端数据）</span>
              <SwitchRow
                title="同步输入法与外观设置"
                description="拼音/双拼方案、外观主题与快捷键（始终剔除本机 AI 密钥与应用列表）"
                checked={sync.e2ee_sync_settings ?? true}
                onChange={(v) => onPatchSync({ e2ee_sync_settings: v })}
              />
              <SwitchRow
                title="同步候选偏好与自定义短语"
                description="置顶/排序/删词记录、个人自定义短语及删除墓碑"
                checked={sync.e2ee_sync_prefs ?? true}
                onChange={(v) => onPatchSync({ e2ee_sync_prefs: v })}
              />
              <SwitchRow
                title="同步学习词频与自进化数据"
                description="个人词频、二元记忆、自造词、纠错降权、遗忘与清空墓碑"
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
                  setE2eeMsg("正在执行端到端加密双向合并...");
                  try {
                    await onE2eeSyncNow();
                    setE2eeMsg("");
                  } finally {
                    setE2eeBusy(false);
                  }
                }}
              >
                {e2eeBusy ? "加密同步中..." : "立即 E2EE 双向同步"}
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
                  检测 WebDAV 连通性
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

      {/* 1. 词库自动更新与专业词库 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">主词库与扩展词库</h2>
            <p className="card-subtitle">
              内置高精度拼音主词库、完整日语词库与个人词频记忆，支持一键导入已有词库。
            </p>
          </div>
          <span className="badge badge-ok">离线优先 · 隐私安全</span>
        </div>

        <p className="field-hint" style={{ marginBottom: 12 }}>
          以下 23 套开源合规专业词库（万象 CC-BY-4.0 / 维基百科与词典 Unlicense / 清华 THUOCL MIT）均不随软件后台自动下载，仅在您主动点击「下载安装」时按需获取；同时支持导入本机自定义 Rime <code>.dict.yaml</code>（如白霜、雾凇或开源转换词库）或纯中文词表 <code>.txt</code>。
        </p>

        <div className="switch-list">
          <SwitchRow
            title="启用细胞 / 专业扩展词库（游戏、学术、二次元、IT）"
            description="按领域按需扩展游戏、学术、开发与流行新词，保持精准出词"
            checked={dict.use_extended_dicts}
            onChange={(v) => onPatchDict({ use_extended_dicts: v })}
          />
        </div>

        <div
          style={{
            marginTop: 14,
            padding: "10px 12px",
            borderRadius: 10,
            background: "var(--bg-surface-subtle)",
            border: "1px solid var(--border-subtle)",
            display: "flex",
            alignItems: "center",
            gap: 8,
            fontSize: 12.5,
            color: "var(--text-secondary)",
          }}
        >
          <ShieldCheck size={16} style={{ color: "var(--accent)", flexShrink: 0 }} />
          <span>
            <strong>默认纯本地离线存储 · 零账号零遥测：</strong>
            Windows / macOS / Android 无需注册账号，您的个人词频、二元联想、自定义短语与置顶/删词记忆默认 100% 仅保存在本机目录；仅当您主动开启并点击上方 E2EE 手动同步时，才会先在本机以 Argon2id + AES-256-GCM 加密后写入您自选的同步文件夹、WebDAV 服务器或局域网节点，公开安装包中不包含任何个人词库。
          </span>
        </div>
      </section>

      {/* 1.2 本地自进化词库管理（100% 离线隐私安全） */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">本地自进化词库（100% 离线学习）</h2>
            <p className="card-subtitle">
              自动从多段组词、人名、撤回重打纠错与分应用词频中持续进化；严格过滤密码、数字、网址、邮箱与英文凭据。默认仅保存在本机并可通过手动备份互通；仅当您在上方主动开启 E2EE 同步且勾选「学习词频、二元记忆与自进化词库」时，相关进化记录（含分应用词频、自造词与纠错规则）才会以本机加密密文同步至您指定的存储位置，可随时取消勾选关闭。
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
            二元联想：{evoStats.learned_bigrams} 条 · 已自适应应用：{evoStats.adapted_apps} 个
            {evoStats.top_phrases.length > 0
              ? ` · 近期高频自造词：${evoStats.top_phrases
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
                    ? `⚠️ 已从磁盘遗忘「${w}」，但通知正在运行的输入法服务重载失败，请稍后重试或重启输入法`
                    : `已从本机学习词库遗忘「${w}」`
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
              if (!window.confirm("确认清空本机所有动态词频、二元联想、自造词组与纠错降权记录？（不影响自定义短语与扩展词库）")) {
                return;
              }
              setEvoBusy(true);
              try {
                const res = await api.clearLearnedData();
                setEvoStats(res.data);
                setEvoStatus(
                  res.reload_status === "failed"
                    ? "⚠️ 已清空磁盘学习记录，但通知正在运行的输入法服务重载失败，请稍后重试或重启输入法"
                    : "已清空本机全部动态学习与自进化记录"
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

      {/* 1.5 专业扩展词库与本地自定义导入 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">专业扩展词库与本地导入</h2>
            <p className="card-subtitle">
              内置开源合规专业词库（CC-BY-4.0）、维基百科/词典（Unlicense）、清华 THUOCL（MIT）共 {extraDicts.filter((d) => !d.is_custom).length || 23} 套开源合规词库，并支持导入任意本地 Rime <code>.dict.yaml</code> 或中文词表 <code>.txt</code>。
            </p>
          </div>
          <div style={{ display: "flex", alignItems: "center", gap: 8, flexShrink: 0 }}>
            <span className="badge badge-accent">
              已启用 {extraDicts.filter((d) => d.enabled).length} / {extraDicts.length || 23}
            </span>
            <button
              type="button"
              className="btn btn-sm btn-primary"
              disabled={busyDictId !== null}
              onClick={handleImportCustomDict}
            >
              <FileUp size={13} />
              {busyDictId === "__custom_import__" ? "导入中..." : "导入本地词库"}
            </button>
          </div>
        </div>

        <div style={{ display: "flex", gap: 6, flexWrap: "wrap", marginBottom: 12 }}>
          {(
            [
              ["all", `全部 (${extraDicts.length || 23})`],
              ["custom", `本机导入 (${customDictCount})`],
              ["wanxiang", `专业与实体词库 · CC-BY-4.0 (${extraDicts.filter((d) => d.source === "wanxiang").length || 10})`],
              ["zhwiki", `维基百科与词典 · Unlicense (${extraDicts.filter((d) => d.source === "zhwiki").length || 3})`],
              ["thuocl", `清华 THUOCL · MIT (${extraDicts.filter((d) => d.source === "thuocl").length || 10})`],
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

        <div>
          {visibleExtraDicts.length === 0 && (
            <p className="field-hint" style={{ padding: "12px 0" }}>
              {dictSourceFilter === "custom"
                ? "尚未导入本机自定义词库。点击右上角「导入本地词库」即可导入白霜/雾凇/万象 .dict.yaml、词+拼音 .tsv 或纯中文词表 .txt。"
                : "正在加载词库目录..."}
            </p>
          )}
          {visibleExtraDicts.map((item) => {
            const isWorking = busyDictId === item.id;
            const licenseLabel = item.license || (item.is_custom ? "本地导入" : "CC-BY-4.0");
            return (
              <div key={item.id} className="item-row" style={{ gap: 12 }}>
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
                <div style={{ display: "flex", alignItems: "center", gap: 8, flexShrink: 0 }}>
                  {!item.installed ? (
                    <button
                      type="button"
                      className="btn btn-sm btn-primary"
                      disabled={busyDictId !== null}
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
                        disabled={busyDictId !== null}
                        onClick={() => handleToggleExtraDict(item, !item.enabled)}
                      >
                        {item.enabled ? "停用" : "启用"}
                      </button>
                      <button
                        type="button"
                        className="btn btn-sm btn-danger"
                        disabled={busyDictId !== null}
                        onClick={() => handleRemoveExtraDict(item)}
                      >
                        <Trash2 size={13} />
                        {item.is_custom ? "删除" : "卸载"}
                      </button>
                    </>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      </section>

      {/* 2. 自定义短语（符号快捷码与日期时间宏） */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">自定义短语设置</h2>
            <p className="card-subtitle">
              输入缩写直出符号、邮箱或动态日期（支持 $year / $month / $day / $hour / $minute），本地持久化保存。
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

      {/* 3. CRDT 置顶与删词管理 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">置顶与删词记忆（本机偏好管理）</h2>
            <p className="card-subtitle">
              按「方案 + 编码」精准隔离；打字时鼠标悬停在候选词上也能直接操作。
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
