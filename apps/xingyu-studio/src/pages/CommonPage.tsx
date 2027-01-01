import React from "react";
import { SwitchRow } from "../components/SwitchRow";
import type {
  AppCompatSettings,
  FuzzyPinyinSettings,
  InputSettings,
  XingYuSettings,
} from "../types";

interface CommonPageProps {
  settings: XingYuSettings;
  onPatchInput: (patch: Partial<InputSettings>) => void;
  onPatchFuzzy: (patch: Partial<FuzzyPinyinSettings>) => void;
  onPatchCompat: (patch: Partial<AppCompatSettings>) => void;
}

const SCHEMAS = [
  {
    id: "wanxiang_pro",
    title: "简体中文",
    desc: "支持全拼及多种双拼方案，按需切换",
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

const SHUANGPIN_SCHEMES = [
  { id: "xiaohe", label: "小鹤双拼" },
  { id: "ziranma", label: "自然码双拼" },
  { id: "sogou", label: "搜狗双拼" },
  { id: "ms", label: "微软双拼" },
  { id: "abc", label: "智能 ABC 双拼" },
  { id: "ziguang", label: "紫光双拼" },
  { id: "pyjj", label: "拼音加加双拼" },
  { id: "gb", label: "国标双拼" },
];

const FUZZY_PAIRS: { key: keyof Omit<FuzzyPinyinSettings, "enabled">; label: string }[] = [
  { key: "z_zh", label: "z = zh" },
  { key: "c_ch", label: "c = ch" },
  { key: "s_sh", label: "s = sh" },
  { key: "l_n", label: "l = n" },
  { key: "f_h", label: "f = h" },
  { key: "r_l", label: "r = l" },
  { key: "an_ang", label: "an = ang" },
  { key: "en_eng", label: "en = eng" },
  { key: "in_ing", label: "in = ing" },
  { key: "ian_iang", label: "ian = iang" },
  { key: "uan_uang", label: "uan = uang" },
];

export const CommonPage: React.FC<CommonPageProps> = ({
  settings,
  onPatchInput,
  onPatchFuzzy,
  onPatchCompat,
}) => {
  const inp = settings.input;
  const compat = settings.app_compat;

  return (
    <div className="stack">
      <div className="page-head">
        <div>
          <h1 className="page-title">常用设置</h1>
          <p className="page-desc">
            配置初始输入状态、拼音与双拼方案、模糊音、输入辅助及 Emoji 候选显示。
          </p>
        </div>
      </div>

      {/* 1. 默认状态 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">默认状态</h2>
            <p className="card-subtitle">
              新建窗口时的初始语言、标点与字符形态。
            </p>
          </div>
        </div>

        <div className="grid-3" style={{ marginBottom: 16 }}>
          <div className="field">
            <span className="field-label">初始语言</span>
            <div className="segmented">
              <button
                type="button"
                className="seg-opt"
                aria-pressed={inp.initial_chinese}
                onClick={() => onPatchInput({ initial_chinese: true })}
              >
                中文
              </button>
              <button
                type="button"
                className="seg-opt"
                aria-pressed={!inp.initial_chinese}
                onClick={() => onPatchInput({ initial_chinese: false })}
              >
                英文
              </button>
            </div>
          </div>

          <div className="field">
            <span className="field-label">默认标点</span>
            <div className="segmented">
              <button
                type="button"
                className="seg-opt"
                aria-pressed={!inp.ascii_punct_default}
                onClick={() => onPatchInput({ ascii_punct_default: false })}
              >
                中文标点
              </button>
              <button
                type="button"
                className="seg-opt"
                aria-pressed={inp.ascii_punct_default}
                onClick={() => onPatchInput({ ascii_punct_default: true })}
              >
                英文标点
              </button>
            </div>
          </div>

          <div className="field">
            <span className="field-label">字符形态</span>
            <div className="segmented">
              <button
                type="button"
                className="seg-opt"
                aria-pressed={!inp.full_shape_default}
                onClick={() => onPatchInput({ full_shape_default: false })}
              >
                半角
              </button>
              <button
                type="button"
                className="seg-opt"
                aria-pressed={inp.full_shape_default}
                onClick={() => onPatchInput({ full_shape_default: true })}
              >
                全角
              </button>
            </div>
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

      {/* 2. 拼音模式与双拼方案 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">拼音模式</h2>
            <p className="card-subtitle">
              选择全拼或常用双拼方案，修改后即时生效。
            </p>
          </div>
          <div className="segmented">
            <button
              type="button"
              className="seg-opt"
              aria-pressed={inp.input_mode === "quanpin"}
              onClick={() => onPatchInput({ input_mode: "quanpin" })}
            >
              全拼
            </button>
            <button
              type="button"
              className="seg-opt"
              aria-pressed={inp.input_mode === "shuangpin"}
              onClick={() => onPatchInput({ input_mode: "shuangpin" })}
            >
              双拼
            </button>
          </div>
        </div>

        {inp.input_mode === "shuangpin" && (
          <>
            <div className="grid-2" style={{ marginBottom: 14 }}>
              <label className="field">
                <span className="field-label">双拼方案</span>
                <select
                  className="select"
                  value={inp.shuangpin_scheme}
                  onChange={(e) =>
                    onPatchInput({ shuangpin_scheme: e.target.value })
                  }
                >
                  {SHUANGPIN_SCHEMES.map((sp) => (
                    <option key={sp.id} value={sp.id}>
                      {sp.label}
                    </option>
                  ))}
                </select>
              </label>
            </div>

            <div className="switch-list">
              <SwitchRow
                title="双拼时显示全拼提示"
                description="在编码栏同步显示对应全拼（如 wo'ui [wo'shi]）"
                checked={inp.full_pinyin_preedit}
                onChange={(v) => onPatchInput({ full_pinyin_preedit: v })}
              />
              {inp.shuangpin_scheme === "xiaohe" && (
                <>
                  <SwitchRow
                    title="启用小鹤音形辅助码"
                    description="按 Shift 输入大写形码或以 / 引导，精准筛选重码字"
                    checked={inp.xiaohe_aux_enabled}
                    onChange={(v) => onPatchInput({ xiaohe_aux_enabled: v })}
                  />
                  <SwitchRow
                    title="默认显示拆字提示"
                    description="关闭时可按 Ctrl+C 在组词过程中临时展开"
                    checked={inp.chaifen_default_on}
                    onChange={(v) => onPatchInput({ chaifen_default_on: v })}
                  />
                </>
              )}
            </div>
          </>
        )}
      </section>

      {/* 3. 模糊音 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">模糊音</h2>
            <p className="card-subtitle">
              按个人发音习惯勾选需要合并识别的声母与韵母。
            </p>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={inp.fuzzy.enabled}
            aria-label="启用模糊音"
            className="toggle-btn"
            onClick={() => onPatchFuzzy({ enabled: !inp.fuzzy.enabled })}
          >
            <span className="toggle-thumb" />
          </button>
        </div>

        {inp.fuzzy.enabled && (
          <div className="check-grid">
            {FUZZY_PAIRS.map((item) => (
              <label key={item.key} className="check-pill">
                <input
                  type="checkbox"
                  checked={inp.fuzzy[item.key]}
                  onChange={(e) =>
                    onPatchFuzzy({ [item.key]: e.target.checked })
                  }
                />
                <span>{item.label}</span>
              </label>
            ))}
          </div>
        )}
      </section>

      {/* 4. 输入辅助 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">输入辅助</h2>
            <p className="card-subtitle">
              按个人打字习惯按需开启拼音容错纠错与成对符号自动补全。
            </p>
          </div>
        </div>
        <div className="switch-list">
          <SwitchRow
            title="拼音容错与邻键纠错"
            description="自动纠正轻微相邻键误按（默认关闭，保持编码确定性）"
            checked={inp.pinyin_correction}
            onChange={(v) => onPatchInput({ pinyin_correction: v })}
          />
          <SwitchRow
            title="中文成对括号与引号自动补全"
            description="输入左括号或左引号时自动补全对应的右半符号"
            checked={inp.symbol_pair_completion}
            onChange={(v) => onPatchInput({ symbol_pair_completion: v })}
          />
        </div>
      </section>

      {/* 5. Emoji 候选 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">Emoji 候选</h2>
          </div>
        </div>
        <div className="switch-list">
          <SwitchRow
            title="候选中显示 Emoji 与国旗符号"
            description="输入对应词语时在候选栏提供原生 Emoji 建议"
            checked={inp.emoji_enabled}
            onChange={(v) => onPatchInput({ emoji_enabled: v })}
          />
          <SwitchRow
            title="全屏游戏中自动隐藏 Emoji"
            description="避免游戏字体缺失导致显示方框，切回桌面应用后自动恢复"
            checked={compat.disable_emoji_in_games ?? true}
            onChange={(v) => onPatchCompat({ disable_emoji_in_games: v })}
          />
        </div>
      </section>
    </div>
  );
};
