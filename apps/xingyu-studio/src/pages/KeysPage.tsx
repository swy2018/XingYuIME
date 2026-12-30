import React from "react";
import { SwitchRow } from "../components/SwitchRow";
import type { HotkeySettings, InputSettings, XingYuSettings } from "../types";

interface KeysPageProps {
  settings: XingYuSettings;
  onPatchHotkeys: (patch: Partial<HotkeySettings>) => void;
  onPatchInput: (patch: Partial<InputSettings>) => void;
}

// DOC04-A: Authoritative built-in kernel fixed shortcut definitions — display ONLY shortcuts implemented
// in the default built-in engine (never advertising unimplemented Rime-only or placeholder bindings!).
const KERNEL_FIXED_HOTKEYS: {
  id: string;
  shortcut: string;
  title: string;
  desc: string;
}[] = [
  { id: "ai_trigger", shortcut: "Tab", title: "中英日 AI 混输改写", desc: "按需触发（需先在「AI 混输」页手动启用），平时打字零干扰" },
  { id: "toggle_tw", shortcut: "Ctrl+Shift+F", title: "切换台湾正体中文", desc: "不切系统输入法直出台湾正体（仅转换字形，不替换地域用词）" },
  { id: "toggle_ja", shortcut: "Ctrl+Shift+J", title: "切换完整日语输入模式", desc: "QWERTY 罗马音/假名/汉字转换，组词时支持 F6 平假名 / F7 片假名 / F8 半角片假名 / F9 全角英数 / F10 半角英数" },
  { id: "accent_picker", shortcut: "Ctrl+Shift+'", title: "呼出戴帽字母面板", desc: "é / è / ê / ç / ñ / ü 等欧洲变音字母" },
  { id: "name_mode", shortcut: "Ctrl+Shift+R", title: "智能人名模式（百家姓+人名用字）", desc: "支持全拼与 8 套双拼专精人名组词，选中后自动记入个人词库" },
  { id: "radical_lookup", shortcut: "Shift+U", title: "拆字与五笔画反查（附读音）", desc: "空闲时按 Shift+U 输入部件拼音（如 huohuohuo→焱）或 hspzn 五笔画；连打大写缩写（如 USB/UI）自动直出英文" },
  { id: "v_magic", shortcut: "v（全拼空闲）", title: "V 模式（中文数字/金额/日期/算式）", desc: "全拼模式下空闲输入 v 进入数字转大写、人民币金额、日期与四则计算（如 v1234、v2026.5.1、v(3+5)*2）" },
  { id: "kaomoji", shortcut: "Ctrl+Shift+E", title: "颜文字快捷面板", desc: "按需呼出精选颜文字面板，日常打字零干扰" },
  { id: "toggle_chaifen", shortcut: "Ctrl+C", title: "组词中临时展开/收起拆字提示", desc: "仅在打字组词中生效，不冲突日常复制操作" },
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
            自定义中英文切换键、回车行为、候选翻页键与二三候选快捷键，并查看内置系统功能热键参考。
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
              <span>候选窗鼠标滚轮翻页</span>
            </label>
          </div>
        </div>

        <div className="grid-2" style={{ marginBottom: 14 }}>
          <label className="field">
            <span className="field-label">第二、三候选快捷上屏键</span>
            <select
              className="select"
              value={hk.second_third_cand_key === "semicolon_quote" ? "semicolon_quote" : "none"}
              onChange={(e) =>
                onPatchHotkeys({ second_third_cand_key: e.target.value })
              }
            >
              <option value="none">关闭（仅用数字键 2 / 3，默认）</option>
              <option value="semicolon_quote">分号 (;) 与引号 (') 选第 2 / 3 项</option>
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

      {/* 3. 系统与星语专属快捷键（内置默认热键参考） */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">系统内置功能快捷键（参考）</h2>
            <p className="card-subtitle">
              以下为当前版本内核内置的固定组合键（只读展示，暂不支持重映射；上方中英切换、回车、翻页及选词键均可自由自定义并即时生效）。
            </p>
          </div>
        </div>

        <div className="grid-2">
          {KERNEL_FIXED_HOTKEYS.map((item) => (
            <div
              key={item.id}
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
                readOnly
                tabIndex={-1}
                style={{
                  inlineSize: 144,
                  textAlign: "center",
                  fontFamily: "var(--font-mono)",
                  fontSize: 12.5,
                  fontWeight: 600,
                  opacity: 0.85,
                  cursor: "default",
                }}
                value={item.shortcut}
                aria-label={`${item.title}（内置快捷键）`}
              />
            </div>
          ))}
        </div>
      </section>
    </div>
  );
};
