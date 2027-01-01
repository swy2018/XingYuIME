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
    title: "简体中文",
    desc: "支持全拼及常用双拼方案，内置完整离线词库",
  },
  {
    id: "wanxiang_pro_tw",
    title: "台湾正体",
    desc: "可按 Ctrl+Shift+F 快速切换，保持原有表达习惯",
  },
  {
    id: "jaroomaji",
    title: "日语输入",
    desc: "可按 Ctrl+Shift+J 快速切换，支持罗马音假名与汉字转换",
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
            配置默认输入方案、候选词数量与应用兼容选项。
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
            title="启用小鹤音形辅助码"
            description="按 Shift 输入大写形码或以 / 引导，精准筛选重码字"
            checked={inp.xiaohe_aux_enabled}
            onChange={(v) => onPatchInput({ xiaohe_aux_enabled: v })}
          />
          <SwitchRow
            title="默认显示拆字提示"
            description="关闭时可在组词过程中按 Ctrl+C 临时展开"
            checked={inp.chaifen_default_on}
            onChange={(v) => onPatchInput({ chaifen_default_on: v })}
          />
          <SwitchRow
            title="以词定字（按 [ 选首字，按 ] 选末字）"
            description="选中多字词时截取首字或末字上屏"
            checked={inp.partial_commit_brackets}
            onChange={(v) => onPatchInput({ partial_commit_brackets: v })}
          />
          <SwitchRow
            title="双拼时显示全拼提示"
            description="在编码栏同步显示对应全拼（如 wo'ui [wo'shi]）"
            checked={inp.full_pinyin_preedit}
            onChange={(v) => onPatchInput({ full_pinyin_preedit: v })}
          />
          <SwitchRow
            title="候选中显示 Emoji 与国旗符号"
            description="输入对应词语时在候选栏提供原生 Emoji 建议"
            checked={inp.emoji_enabled}
            onChange={(v) => onPatchInput({ emoji_enabled: v })}
          />
        </div>
      </section>

      {/* Game & Terminal Compatibility */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">应用兼容设置</h2>
            <p className="card-subtitle">
              自动适配全屏游戏与开发终端的输入状态。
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
