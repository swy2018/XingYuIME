import React, { useState } from "react";
import { Plus, RotateCcw, ShieldCheck, X } from "lucide-react";
import { SwitchRow } from "../components/SwitchRow";
import type { AppCompatSettings, XingYuSettings } from "../types";

interface AdvancedPageProps {
  settings: XingYuSettings;
  onPatchCompat: (patch: Partial<AppCompatSettings>) => void;
  onResetDefaults: () => Promise<void>;
}

export const AdvancedPage: React.FC<AdvancedPageProps> = ({
  settings,
  onPatchCompat,
  onResetDefaults,
}) => {
  const compat = settings.app_compat;
  const [newEnApp, setNewEnApp] = useState("");
  const [confirmingReset, setConfirmingReset] = useState(false);

  const addEnglishApp = () => {
    const clean = newEnApp.trim().toLowerCase();
    if (!clean) return;
    const normalized = clean.endsWith(".exe") ? clean : `${clean}.exe`;
    if (!compat.english_default_apps.includes(normalized)) {
      onPatchCompat({
        english_default_apps: [...compat.english_default_apps, normalized],
      });
    }
    setNewEnApp("");
  };

  const removeEnglishApp = (app: string) => {
    onPatchCompat({
      english_default_apps: compat.english_default_apps.filter((a) => a !== app),
    });
  };

  const handleReset = async () => {
    if (!confirmingReset) {
      setConfirmingReset(true);
      window.setTimeout(() => setConfirmingReset(false), 4000);
      return;
    }
    setConfirmingReset(false);
    await onResetDefaults();
  };

  return (
    <div className="stack">
      <div className="page-head">
        <div>
          <h1 className="page-title">高级设置</h1>
          <p className="page-desc">
            管理各应用的默认输入语言状态与配置重置。
          </p>
        </div>
      </div>

      {/* 1. 应用输入状态 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">应用输入状态</h2>
            <p className="card-subtitle">
              按窗口独立保持中英文状态，或指定常用开发工具默认进入英文输入。
            </p>
          </div>
        </div>

        <div className="switch-list" style={{ marginBottom: 14 }}>
          <SwitchRow
            title="按应用独立记忆中英文状态"
            description="在编辑器、终端与聊天窗口间切换时，自动恢复各自的中英文状态"
            checked={compat.per_app_state_memory}
            onChange={(v) => onPatchCompat({ per_app_state_memory: v })}
          />
        </div>

        <div className="field">
          <span className="field-label">默认使用英文输入的应用</span>
          <div
            style={{
              display: "flex",
              flexWrap: "wrap",
              gap: 6,
              marginBottom: 8,
            }}
          >
            {compat.english_default_apps.map((app) => (
              <span key={app} className="code-chip">
                {app}
                <button
                  type="button"
                  className="chip-remove"
                  aria-label={`移除 ${app}`}
                  onClick={() => removeEnglishApp(app)}
                >
                  <X size={12} />
                </button>
              </span>
            ))}
          </div>
          <div style={{ display: "flex", gap: 8, maxInlineSize: 360 }}>
            <input
              className="input"
              placeholder="输入进程名（如 code.exe）"
              value={newEnApp}
              onChange={(e) => setNewEnApp(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  addEnglishApp();
                }
              }}
            />
            <button type="button" className="btn" onClick={addEnglishApp}>
              <Plus size={15} />
              添加
            </button>
          </div>
        </div>
      </section>

      {/* 2. 配置重置 */}
      <section className="card">
        <div className="card-head">
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <ShieldCheck size={17} style={{ color: "var(--ok)" }} />
            <div>
              <h2 className="card-title">恢复默认设置</h2>
              <p className="card-subtitle">
                将输入、外观与快捷键还原为默认配置，保留您的自定义短语、已安装词库与 AI 接口地址。
              </p>
            </div>
          </div>
          <button
            type="button"
            className={`btn ${confirmingReset ? "btn-danger" : ""}`}
            onClick={handleReset}
          >
            <RotateCcw size={15} />
            {confirmingReset ? "再次点击确认重置" : "恢复默认"}
          </button>
        </div>
      </section>
    </div>
  );
};
