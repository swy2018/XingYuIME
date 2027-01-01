import React, { useState } from "react";
import { SwitchRow } from "../components/SwitchRow";
import { canonicalizeHotkeySpec } from "../hotkeyCanonical";
import type { HotkeySettings, InputSettings, XingYuSettings } from "../types";

interface KeysPageProps {
  settings: XingYuSettings;
  onPatchHotkeys: (patch: Partial<HotkeySettings>) => void;
  onPatchInput: (patch: Partial<InputSettings>) => void;
}

type HotkeyField =
  | "ai_trigger"
  | "toggle_tw"
  | "toggle_ja"
  | "accent_picker"
  | "toggle_name_mode"
  | "toggle_radical"
  | "kaomoji"
  | "toggle_chaifen";

type HotkeyScope = "global" | "composing" | "idle_cn";

const CUSTOMIZABLE_HOTKEYS: {
  id: HotkeyField;
  defaultShortcut: string;
  scope: HotkeyScope;
  title: string;
  desc: string;
}[] = [
  { id: "ai_trigger", defaultShortcut: "Tab", scope: "composing", title: "中英日 AI 混输改写", desc: "组词中按需触发（需先在「AI 混输」页手动启用），平时打字零干扰" },
  { id: "toggle_tw", defaultShortcut: "Ctrl+Shift+F", scope: "global", title: "切换台湾正体中文", desc: "不切系统输入法直出台湾正体（仅转换字形，不替换地域用词）" },
  { id: "toggle_ja", defaultShortcut: "Ctrl+Shift+J", scope: "global", title: "切换完整日语输入模式", desc: "QWERTY 罗马音/假名/汉字转换，组词时支持 F6–F10 假名与全半角转换" },
  { id: "accent_picker", defaultShortcut: "Ctrl+Shift+'", scope: "global", title: "呼出戴帽字母面板", desc: "é / è / ê / ç / ñ / ü 等欧洲变音字母" },
  { id: "toggle_name_mode", defaultShortcut: "Ctrl+Shift+R", scope: "global", title: "智能人名模式（百家姓+人名用字）", desc: "支持全拼与 8 套双拼专精人名组词，选中后自动记入个人词库" },
  { id: "toggle_radical", defaultShortcut: "Shift+U", scope: "idle_cn", title: "拆字与五笔画反查（附读音）", desc: "中文空闲时触发（默认 Shift+U，连打 USB/UI 等大写缩写自动直出英文）" },
  { id: "kaomoji", defaultShortcut: "Ctrl+Shift+E", scope: "global", title: "颜文字快捷面板", desc: "按需呼出精选颜文字面板，日常打字零干扰" },
  { id: "toggle_chaifen", defaultShortcut: "Ctrl+C", scope: "composing", title: "组词中临时展开/收起拆字提示", desc: "仅在中文打字组词中生效，空闲时不冲突日常复制操作" },
];

const CODE_TO_KEY_NAME: Record<string, string> = {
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

function mapEventToKeyToken(e: React.KeyboardEvent): string | null {
  const { code } = e;
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1[0-2])$/.test(code)) return code;
  if (CODE_TO_KEY_NAME[code]) return CODE_TO_KEY_NAME[code];
  return null;
}

function validateRecordedHotkey(
  ctrl: boolean,
  shift: boolean,
  alt: boolean,
  keyTok: string,
  scope: HotkeyScope
): string | null {
  if (alt && !ctrl && !shift && (keyTok === "Tab" || keyTok === "F4")) {
    return "不可占用系统保留快捷键（Alt+Tab / Alt+F4）";
  }
  const isFn = /^F([1-9]|1[0-2])$/.test(keyTok);
  const isAlpha = /^[A-Z]$/.test(keyTok);
  const hasCtrlOrAlt = ctrl || alt;
  if (scope === "global" && !hasCtrlOrAlt && !isFn) {
    return "全局快捷键需包含 Ctrl / Alt 组合键，或使用 F1–F12";
  }
  if (scope === "composing" && !hasCtrlOrAlt && !isFn && keyTok !== "Tab") {
    return "组词快捷键支持 Tab、F1–F12 或包含 Ctrl / Alt 的组合键";
  }
  if (scope === "idle_cn" && !hasCtrlOrAlt && !isFn && !(shift && !ctrl && !alt && isAlpha)) {
    return "反查快捷键支持 Shift+字母、F1–F12 或包含 Ctrl / Alt 的组合键";
  }
  return null;
}

export const KeysPage: React.FC<KeysPageProps> = ({
  settings,
  onPatchHotkeys,
  onPatchInput,
}) => {
  const hk = settings.hotkeys;
  const inp = settings.input;
  const [recordingId, setRecordingId] = useState<HotkeyField | null>(null);
  const [recordError, setRecordError] = useState<string>("");

  const handleRecordKeyDown = (
    e: React.KeyboardEvent<HTMLButtonElement>,
    item: (typeof CUSTOMIZABLE_HOTKEYS)[number]
  ) => {
    if (recordingId !== item.id) return;
    e.preventDefault();
    e.stopPropagation();

    if (["Control", "Shift", "Alt", "Meta"].includes(e.key)) {
      return;
    }
    if (e.key === "Escape" && !e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey) {
      setRecordingId(null);
      setRecordError("");
      return;
    }
    if ((e.key === "Backspace" || e.key === "Delete") && !e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey) {
      onPatchHotkeys({ [item.id]: "" });
      setRecordingId(null);
      setRecordError("");
      return;
    }
    if (e.metaKey) {
      setRecordError("不支持 Win / Command 键作为输入法快捷键");
      return;
    }
    const keyTok = mapEventToKeyToken(e);
    if (!keyTok) {
      setRecordError("暂不支持该按键，请使用字母、数字、常用符号、Tab、Space 或 F1–F12");
      return;
    }
    const err = validateRecordedHotkey(e.ctrlKey, e.shiftKey, e.altKey, keyTok, item.scope);
    if (err) {
      setRecordError(err);
      return;
    }
    const parts: string[] = [];
    if (e.ctrlKey) parts.push("Ctrl");
    if (e.altKey) parts.push("Alt");
    if (e.shiftKey) parts.push("Shift");
    parts.push(keyTok);
    const formatted = parts.join("+");
    const formattedCanon = canonicalizeHotkeySpec(formatted, item.scope);

    // Check duplicate against other customizable hotkeys AND voice global hotkeys (R210 + R307 + R504 scope parity!)
    const conflict = CUSTOMIZABLE_HOTKEYS.find(
      (other) =>
        other.id !== item.id &&
        formattedCanon !== null &&
        canonicalizeHotkeySpec(hk[other.id] ?? other.defaultShortcut, other.scope) === formattedCanon
    );
    if (conflict) {
      setRecordError(`快捷键 ${formatted} 与「${conflict.title}」冲突，请换一个组合键`);
      return;
    }
    const voiceBaseCanon = canonicalizeHotkeySpec(settings.voice?.base_hotkey, "global");
    const voiceAiCanon = canonicalizeHotkeySpec(settings.voice?.ai_hotkey, "global");
    if (formattedCanon && voiceBaseCanon === formattedCanon) {
      setRecordError(`快捷键 ${formatted} 与「基础单语语音听写」冲突，请换一个组合键`);
      return;
    }
    if (formattedCanon && voiceAiCanon === formattedCanon) {
      setRecordError(`快捷键 ${formatted} 与「AI 多语混输语音听写」冲突，请换一个组合键`);
      return;
    }

    onPatchHotkeys({ [item.id]: formatted });
    setRecordingId(null);
    setRecordError("");
  };

  const handleResetDefaults = () => {
    const voiceBaseCanon = canonicalizeHotkeySpec(settings.voice?.base_hotkey, "global");
    const voiceAiCanon = canonicalizeHotkeySpec(settings.voice?.ai_hotkey, "global");
    for (const item of CUSTOMIZABLE_HOTKEYS) {
      const defCanon = canonicalizeHotkeySpec(item.defaultShortcut, item.scope);
      if (defCanon && voiceBaseCanon === defCanon) {
        setRecordError(`无法恢复默认：${item.defaultShortcut}（${item.title}）与「基础单语语音听写」冲突`);
        return;
      }
      if (defCanon && voiceAiCanon === defCanon) {
        setRecordError(`无法恢复默认：${item.defaultShortcut}（${item.title}）与「AI 多语混输语音听写」冲突`);
        return;
      }
    }
    const patch: Partial<HotkeySettings> = {};
    for (const item of CUSTOMIZABLE_HOTKEYS) {
      patch[item.id] = item.defaultShortcut;
    }
    onPatchHotkeys(patch);
    setRecordingId(null);
    setRecordError("");
  };

  return (
    <div className="stack">
      <div className="page-head">
        <div>
          <h1 className="page-title">按键与快捷键</h1>
          <p className="page-desc">
            自定义中英文切换键、回车行为、候选翻页键、二三候选快捷键，以及全部星语功能快捷键（修改后立即生效）。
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

      {/* 3. 自定义功能快捷键 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">自定义功能快捷键</h2>
            <p className="card-subtitle">
              点击任意快捷键按钮后直接按下新组合键即可生效；录入时按 Backspace 清空禁用，按 Esc 取消。
            </p>
          </div>
          <button
            type="button"
            className="btn btn-sm"
            onClick={handleResetDefaults}
          >
            恢复默认快捷键
          </button>
        </div>

        {recordError && (
          <div
            style={{
              marginBottom: 12,
              padding: "8px 12px",
              borderRadius: 9,
              fontSize: 12.5,
              color: "var(--danger)",
              background: "var(--danger-soft)",
            }}
          >
            {recordError}
          </div>
        )}

        <div className="grid-2">
          {CUSTOMIZABLE_HOTKEYS.map((item) => {
            const currentVal = (hk[item.id] ?? item.defaultShortcut).trim();
            const isRecording = recordingId === item.id;
            return (
              <div
                key={item.id}
                style={{
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 10,
                  padding: "10px 12px",
                  borderRadius: 11,
                  border: isRecording
                    ? "1px solid var(--accent)"
                    : "1px solid var(--border-subtle)",
                  background: "var(--bg-surface-subtle)",
                }}
              >
                <div style={{ minWidth: 0 }}>
                  <div style={{ fontSize: 13.5, fontWeight: 600 }}>{item.title}</div>
                  <div style={{ fontSize: 12, color: "var(--text-secondary)" }}>
                    {item.desc}
                  </div>
                </div>
                <div style={{ display: "flex", alignItems: "center", gap: 6, flexShrink: 0 }}>
                  <button
                    type="button"
                    className={isRecording ? "btn btn-sm btn-primary" : "btn btn-sm"}
                    style={{
                      minInlineSize: 124,
                      fontFamily: "var(--font-mono)",
                      fontSize: 12,
                      fontWeight: 600,
                    }}
                    onClick={() => {
                      setRecordError("");
                      setRecordingId(isRecording ? null : item.id);
                    }}
                    onKeyDown={(e) => handleRecordKeyDown(e, item)}
                    onBlur={() => {
                      if (isRecording) {
                        setRecordingId(null);
                      }
                    }}
                    title="点击后按下新快捷键；Backspace 禁用，Esc 取消"
                  >
                    {isRecording ? "请按键…" : currentVal || "已禁用"}
                  </button>
                  {currentVal && !isRecording && (
                    <button
                      type="button"
                      className="btn btn-sm"
                      style={{ padding: "0 8px", opacity: 0.72 }}
                      onClick={() => {
                        onPatchHotkeys({ [item.id]: "" });
                        setRecordError("");
                      }}
                      title="清空并禁用此快捷键"
                      aria-label={`禁用${item.title}快捷键`}
                    >
                      ×
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>

        <p style={{ marginTop: 12, fontSize: 12, color: "var(--text-secondary)" }}>
          说明：全拼空闲时直接输入 <code>v</code> + 数字/算式/日期即可进入 V 模式（人民币大写、四则计算、日期、罗马数字）。
        </p>
      </section>
    </div>
  );
};
