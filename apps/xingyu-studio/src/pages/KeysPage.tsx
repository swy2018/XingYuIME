import React from "react";
import { SwitchRow } from "../components/SwitchRow";
import type { HotkeySettings, InputSettings, XingYuSettings } from "../types";

interface KeysPageProps {
  settings: XingYuSettings;
  onPatchHotkeys: (patch: Partial<HotkeySettings>) => void;
  onPatchInput: (patch: Partial<InputSettings>) => void;
}

const HOTKEY_FIELDS: {
  key: keyof Pick<
    HotkeySettings,
    | "ai_trigger"
    | "toggle_tw"
    | "toggle_ja"
    | "accent_picker"
    | "kaomoji"
    | "toggle_chaifen"
    | "candidate_menu"
  >;
  title: string;
  desc: string;
}[] = [
  { key: "ai_trigger", title: "中英日 AI 混输改写", desc: "按需触发，平时打字零干扰" },
  { key: "toggle_tw", title: "切换台湾正体中文", desc: "不切系统输入法直出台湾正体" },
  { key: "toggle_ja", title: "切换完整日语输入模式", desc: "独立罗马音/假名/汉字转换" },
  { key: "accent_picker", title: "呼出戴帽字母面板", desc: "é / è / ê / ç / ñ / ü 等变音字母" },
  { key: "kaomoji", title: "呼出颜文字面板", desc: "日常打字隐藏，按快捷键再展开" },
  { key: "toggle_chaifen", title: "展开/收起小鹤拆字提示", desc: "默认收起保持简洁，随查随关" },
  { key: "candidate_menu", title: "键盘候选词管理菜单", desc: "纯键盘置顶 / 删词 / 调序 / 还原" },
];

export const KeysPage: React.FC<KeysPageProps> = ({
  settings,
  onPatchHotkeys,
  onPatchInput,
}) => {
  const hk = settings.hotkeys;
  const inp = settings.input;

  return (
    <div className="stack">
      <div className="page-head">
        <div>
          <h1 className="page-title">按键与快捷键</h1>
          <p className="page-desc">
            自定义中英文切换键、回车行为、候选翻页键、二三候选快捷键与全部系统功能热键。
          </p>
        </div>
      </div>

      {/* 1. 中英文切换与回车行为 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">中英文切换与回车键</h2>
          </div>
        </div>

        <div className="grid-2" style={{ marginBottom: 14 }}>
          <label className="field">
            <span className="field-label">中英文切换键</span>
            <select
              className="select"
              value={hk.cn_en_switch}
              onChange={(e) => onPatchHotkeys({ cn_en_switch: e.target.value })}
            >
              <option value="shift">Shift（默认）</option>
              <option value="lshift">仅左 Shift</option>
              <option value="rshift">仅右 Shift</option>
              <option value="ctrl">Ctrl</option>
              <option value="none">无（仅通过系统快捷键切换）</option>
            </select>
          </label>

          <label className="field">
            <span className="field-label">输入编码时按 Enter 回车键</span>
            <select
              className="select"
              value={hk.enter_key_behavior}
              onChange={(e) =>
                onPatchHotkeys({ enter_key_behavior: e.target.value })
              }
            >
              <option value="commit_raw">直接上屏已输入的英文字母（默认）</option>
              <option value="clear">清除当前编码</option>
            </select>
          </label>
        </div>

        <div className="switch-list">
          <SwitchRow
            title="中文输入过程中按 Shift 直接上屏英文并切换"
            description="正在输入拼音时轻按 Shift，直接将当前英文字母上屏并切至英文模式"
            checked={hk.shift_commit_ascii}
            onChange={(v) => onPatchHotkeys({ shift_commit_ascii: v })}
          />
        </div>
      </section>

      {/* 2. 翻页键与二三候选 / 以词定字 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">候选翻页、二三候选与以词定字</h2>
          </div>
        </div>

        <div className="field" style={{ marginBottom: 14 }}>
          <span className="field-label">候选翻页键（可多选，PageUp/PageDown 始终可用）</span>
          <div className="check-grid">
            <label className="check-pill">
              <input
                type="checkbox"
                checked={hk.page_comma_period}
                onChange={(e) =>
                  onPatchHotkeys({ page_comma_period: e.target.checked })
                }
              />
              <span>逗号 / 句号 ( , . )</span>
            </label>
            <label className="check-pill">
              <input
                type="checkbox"
                checked={hk.page_minus_equal}
                onChange={(e) =>
                  onPatchHotkeys({ page_minus_equal: e.target.checked })
                }
              />
              <span>减号 / 等号 ( - = )</span>
            </label>
            <label className="check-pill">
              <input
                type="checkbox"
                checked={hk.page_brackets}
                onChange={(e) => {
                  const checked = e.target.checked;
                  onPatchHotkeys({ page_brackets: checked });
                  if (checked && inp.partial_commit_brackets) {
                    onPatchInput({ partial_commit_brackets: false });
                  }
                }}
              />
              <span>方括号 ( [ ] )</span>
            </label>
            <label className="check-pill">
              <input
                type="checkbox"
                checked={hk.page_mouse_wheel}
                onChange={(e) =>
                  onPatchHotkeys({ page_mouse_wheel: e.target.checked })
                }
              />
              <span>鼠标滚轮翻页</span>
            </label>
          </div>
        </div>

        <div className="grid-2" style={{ marginBottom: 14 }}>
          <label className="field">
            <span className="field-label">第二、三候选快捷上屏键</span>
            <select
              className="select"
              value={hk.second_third_cand_key}
              onChange={(e) =>
                onPatchHotkeys({ second_third_cand_key: e.target.value })
              }
            >
              <option value="none">关闭（仅用数字键 2 / 3，默认）</option>
              <option value="semicolon_quote">分号 (;) 与引号 (') 选第 2 / 3 项</option>
              <option value="ctrl_lr">左 Ctrl / 右 Ctrl 选第 2 / 3 项</option>
              <option value="shift_lr">左 Shift / 右 Shift 选第 2 / 3 项</option>
            </select>
          </label>
        </div>

        <div className="switch-list">
          <SwitchRow
            title="启用「以词定字」（按 [ 取首字，按 ] 取末字）"
            description="如输入 bwjk（北京），按 [ 上屏「北」、按 ] 上屏「京」（与方括号翻页互斥）"
            checked={inp.partial_commit_brackets}
            onChange={(v) => {
              onPatchInput({ partial_commit_brackets: v });
              if (v && hk.page_brackets) {
                onPatchHotkeys({ page_brackets: false });
              }
            }}
          />
        </div>
      </section>

      {/* 3. 系统与星语专属快捷键（可自由自定义） */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">系统功能快捷键</h2>
            <p className="card-subtitle">
              所有组合键均可自定义，跨 Windows / macOS / 移动端同步保存。
            </p>
          </div>
        </div>

        <div className="grid-2">
          {HOTKEY_FIELDS.map((item) => (
            <div
              key={item.key}
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 12,
                padding: "10px 12px",
                borderRadius: 11,
                border: "1px solid var(--border-subtle)",
                background: "var(--bg-surface-subtle)",
              }}
            >
              <div>
                <div style={{ fontSize: 13.5, fontWeight: 600 }}>{item.title}</div>
                <div style={{ fontSize: 12, color: "var(--text-secondary)" }}>
                  {item.desc}
                </div>
              </div>
              <input
                className="input"
                style={{
                  inlineSize: 144,
                  textAlign: "center",
                  fontFamily: "var(--font-mono)",
                  fontSize: 12.5,
                  fontWeight: 600,
                }}
                value={hk[item.key]}
                aria-label={item.title}
                onChange={(e) =>
                  onPatchHotkeys({ [item.key]: e.target.value })
                }
              />
            </div>
          ))}
        </div>
      </section>
    </div>
  );
};
