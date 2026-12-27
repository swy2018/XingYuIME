import React, { useMemo, useState } from "react";
import { Download, Pin, Plus, RotateCcw, Search, Trash2 } from "lucide-react";
import type { PrefRecord } from "../types";

interface PrefsPageProps {
  prefs: PrefRecord[];
  onPinWord: (schemaId: string, code: string, word: string) => Promise<void>;
  onDeleteWord: (schemaId: string, code: string, word: string) => Promise<void>;
  onClearPref: (schemaId: string, code: string, word: string) => Promise<void>;
  onImportLegacy: () => Promise<void>;
}

export const PrefsPage: React.FC<PrefsPageProps> = ({
  prefs,
  onPinWord,
  onDeleteWord,
  onClearPref,
  onImportLegacy,
}) => {
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<"all" | "pin" | "delete">("all");
  const [newSchema, setNewSchema] = useState("wanxiang_pro");
  const [newCode, setNewCode] = useState("");
  const [newWord, setNewWord] = useState("");
  const [busy, setBusy] = useState(false);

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

  const handleAdd = async (kind: "pin" | "delete") => {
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

  return (
    <div className="stack">
      <div className="page-head">
        <div>
          <h1 className="page-title">置顶与删词记忆</h1>
          <p className="page-desc">
            基于 CRDT 冲突自由合并引擎：按「方案 + 编码」精准隔离，删除的词绝不会在多端同步后复活。
          </p>
        </div>
        <div className="page-actions">
          <button
            type="button"
            className="btn"
            onClick={onImportLegacy}
            disabled={busy}
          >
            <Download size={15} />
            导入旧版 Rime 记忆
          </button>
        </div>
      </div>

      {/* Quick Add Rule */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">快速新增规则</h2>
            <p className="card-subtitle">
              输入编码和目标词条，一键设为首位或永久屏蔽（同样可在打字时鼠标悬停候选词操作）。
            </p>
          </div>
        </div>

        <div
          style={{
            display: "grid",
            gridTemplateColumns: "150px 1fr 1fr auto auto",
            gap: 10,
            alignItems: "end",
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
              <option value="wanxiang_pro_tw">台湾繁体</option>
              <option value="jaroomaji">日语模式</option>
            </select>
          </label>
          <label className="field">
            <span className="field-label">编码（如 woui）</span>
            <input
              className="input"
              placeholder="woui"
              value={newCode}
              onChange={(e) => setNewCode(e.target.value)}
            />
          </label>
          <label className="field">
            <span className="field-label">词条（如 卧室）</span>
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
            onClick={() => handleAdd("pin")}
          >
            <Plus size={15} />
            固定首位
          </button>
          <button
            type="button"
            className="btn btn-danger"
            disabled={busy || !newCode.trim() || !newWord.trim()}
            onClick={() => handleAdd("delete")}
          >
            <Trash2 size={15} />
            隐藏删词
          </button>
        </div>
      </section>

      {/* Search & List */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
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

          <div style={{ position: "relative", minInlineSize: 220 }}>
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

        {filtered.length === 0 ? (
          <div
            style={{
              padding: "36px 12px",
              textAlign: "center",
              color: "var(--text-secondary)",
              fontSize: 13.5,
            }}
          >
            {prefs.length === 0
              ? "还没有保存任何置顶或删词记录。你可以点击右上角「导入旧版 Rime 记忆」，或在上方手动添加。"
              : "没有匹配当前筛选条件的记录。"}
          </div>
        ) : (
          <div>
            {filtered.map((rec) => {
              return (
                <div
                  key={`${rec.schema_id}:${rec.code}:${rec.word}`}
                  className="item-row"
                >
                  <div style={{ display: "flex", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
                    <span
                      className={`badge ${rec.op.kind === "Pin" ? "badge-accent" : "badge-danger"}`}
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
              );
            })}
          </div>
        )}
      </section>
    </div>
  );
};
