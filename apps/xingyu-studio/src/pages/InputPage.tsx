import React from "react";
import { SwitchRow } from "../components/SwitchRow";
import type { InputSettings, XingYuSettings } from "../types";

interface InputPageProps {
  settings: XingYuSettings;
  onPatchInput: (patch: Partial<InputSettings>) => void;
}

const SCHEMAS = [
  {
    id: "wanxiang_pro",
    title: "万象 · 小鹤双拼（简）",
    desc: "主力方案：小鹤双拼 + 辅助码 + 尾声母整句 + 成熟商业级离线词库",
  },
  {
    id: "wanxiang_pro_tw",
    title: "万象 · 台湾繁体中文",
    desc: "快捷键 Ctrl+Shift+F 一键切换，完整支持台湾用词与正体字形",
  },
  {
    id: "jaroomaji",
    title: "完整日语罗马音模式",
    desc: "快捷键 Ctrl+Shift+J 一键切换，独立完整日语假名/汉字转换引擎",
  },
];

export const InputPage: React.FC<InputPageProps> = ({
  settings,
  onPatchInput,
}) => {
  const inp = settings.input;

  return (
    <div className="stack">
      <div className="page-head">
        <div>
          <h1 className="page-title">输入方案与习惯</h1>
          <p className="page-desc">
            融合成熟商业级桌面输入习惯与小鹤双拼/音形高效输入，全部偏好本地保存并支持跨端一键迁移。
          </p>
        </div>
      </div>

      {/* Schema selector cards */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">默认输入方案</h2>
            <p className="card-subtitle">
              日常打字时仍可通过快捷键随时在简体、台湾繁体和完整日语之间无感切换。
            </p>
          </div>
        </div>
        <div className="grid-3">
          {SCHEMAS.map((s) => (
            <button
              key={s.id}
              type="button"
              className="choice-card"
              aria-pressed={inp.schema_id === s.id}
              onClick={() => onPatchInput({ schema_id: s.id })}
            >
              <span className="choice-title">{s.title}</span>
              <span className="choice-sub">{s.desc}</span>
            </button>
          ))}
        </div>
      </section>

      {/* Candidate Count */}
      <section className="card">
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 16,
            flexWrap: "wrap",
          }}
        >
          <div>
            <h2 className="card-title">每页候选词数量</h2>
            <p className="card-subtitle">
              推荐 7 或 9 候选，减少翻页次数，横排视野清晰紧凑。
            </p>
          </div>
          <div className="segmented" role="group" aria-label="每页候选词数量">
            {[5, 7, 9].map((n) => (
              <button
                key={n}
                type="button"
                className="seg-opt"
                aria-pressed={inp.page_size === n}
                onClick={() => onPatchInput({ page_size: n })}
              >
                {n} 候选
              </button>
            ))}
          </div>
        </div>
      </section>

      {/* Core Input Behavior Toggles */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">编码、简拼与符号行为</h2>
          </div>
        </div>
        <div className="switch-list">
          <SwitchRow
            title="启用小鹤音形辅助码筛选（Shift 大写触发）"
            description="双拼后按 Shift 输入大写形码（如 uiH）或 /h 精准筛选重码字，避免连打小写误触生僻字"
            checked={inp.xiaohe_aux_enabled}
            onChange={(v) => onPatchInput({ xiaohe_aux_enabled: v })}
          />
          <SwitchRow
            title="默认关闭拆字提示（按快捷键再展开）"
            description="保持候选窗清爽紧凑，需要查小鹤拆法时按 Ctrl+C 临时展开"
            checked={!inp.chaifen_default_on}
            onChange={(v) => onPatchInput({ chaifen_default_on: !v })}
          />
          <SwitchRow
            title="尾声母简拼整句（如 bir → 比如、womkt → 我明天）"
            description="仅允许最后一个字只打声母，严禁全声母乱匹配（拒绝 rwkk）"
            checked={inp.last_initial_enabled}
            onChange={(v) => onPatchInput({ last_initial_enabled: v })}
          />
          <SwitchRow
            title="以词定字（按 [ 选首字，按 ] 选末字）"
            description="如输入 bwjk（北京），按 [ 上屏「北」、按 ] 上屏「京」"
            checked={inp.partial_commit_brackets}
            onChange={(v) => onPatchInput({ partial_commit_brackets: v })}
          />
          <SwitchRow
            title="候选框内展开全拼提示（wo'ui [wo'shi]）"
            description="输入编码留在悬浮窗内而非干扰正文，并同步显示对应全拼"
            checked={inp.full_pinyin_preedit}
            onChange={(v) => onPatchInput({ full_pinyin_preedit: v })}
          />
          <SwitchRow
            title="候选内嵌 Emoji 与完整国旗（含 🇹🇼）"
            description="在候选中直接提供语义 Emoji 与常用符号提示，拒绝图片表情包"
            checked={inp.emoji_enabled}
            onChange={(v) => onPatchInput({ emoji_enabled: v })}
          />
          <SwitchRow
            title="颜文字仅通过快捷键召唤"
            description="日常打字绝不弹出颜文字干扰选词，按 Ctrl+Shift+E 才呼出"
            checked={inp.kaomoji_shortcut_only}
            onChange={(v) => onPatchInput({ kaomoji_shortcut_only: v })}
          />
        </div>
      </section>

      {/* Game & Terminal Compatibility */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">游戏防吞键与终端默认英文</h2>
            <p className="card-subtitle">
              游戏内默认中文且禁止内嵌预编辑，避免 CS2 / Dota2 / WoW / FF14 / 燕云十六声丢键或错位。
            </p>
          </div>
        </div>
        <div className="grid-2">
          <div>
            <div className="field-label" style={{ marginBottom: 8 }}>
              非内嵌模式游戏白名单（保持中文输入）
            </div>
            <div style={{ display: "flex", flexWrap: "wrap", gap: 6 }}>
              {settings.app_compat.non_inline_apps.map((app) => (
                <span key={app} className="code-chip">
                  {app}
                </span>
              ))}
            </div>
          </div>
          <div>
            <div className="field-label" style={{ marginBottom: 8 }}>
              终端自动默认英文模式
            </div>
            <div style={{ display: "flex", flexWrap: "wrap", gap: 6 }}>
              {settings.app_compat.english_default_apps.map((app) => (
                <span key={app} className="code-chip">
                  {app}
                </span>
              ))}
            </div>
          </div>
        </div>
      </section>
    </div>
  );
};
