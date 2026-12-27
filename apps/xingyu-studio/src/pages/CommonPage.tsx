import React, { useState } from "react";
import { Plus, X } from "lucide-react";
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
    title: "简体中文（主力拼音）",
    desc: "默认标准全拼，可随时开启小鹤/自然码/微软等 8 种双拼与辅助码",
  },
  {
    id: "wanxiang_pro_tw",
    title: "台湾正体中文",
    desc: "快捷键 Ctrl+Shift+F 无感切换，完整支持台湾用词与正体字形",
  },
  {
    id: "jaroomaji",
    title: "完整日语输入法",
    desc: "快捷键 Ctrl+Shift+J 无感切换，独立罗马音假名与汉字转换",
  },
];

const SHUANGPIN_SCHEMES = [
  { id: "xiaohe", label: "小鹤双拼（支持音形辅助码）" },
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
  const [newEnApp, setNewEnApp] = useState("");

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

  return (
    <div className="stack">
      <div className="page-head">
        <div>
          <h1 className="page-title">常用设置</h1>
          <p className="page-desc">
            配置默认语言状态、全拼/双拼模式、模糊音、词频学习与全程序/全屏游戏自动兼容。
          </p>
        </div>
      </div>

      {/* 1. 初始状态 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">默认状态</h2>
            <p className="card-subtitle">
              每次新窗口打开输入法时的初始语言、标点与简繁模式。
            </p>
          </div>
        </div>

        <div className="grid-3" style={{ marginBottom: 16 }}>
          <div className="field">
            <span className="field-label">初始中英文</span>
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

      {/* 2. 拼音模式（默认全拼，支持 8 种主流双拼与辅助码） */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">拼音模式与双拼方案</h2>
            <p className="card-subtitle">
              开箱默认标准全拼；进阶用户可一键开启小鹤、自然码、微软、智能 ABC 等 8 套主流双拼方案。
            </p>
          </div>
          <div className="segmented">
            <button
              type="button"
              className="seg-opt"
              aria-pressed={inp.input_mode === "quanpin"}
              onClick={() => onPatchInput({ input_mode: "quanpin" })}
            >
              全拼（默认）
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
          <div className="grid-2" style={{ marginBottom: 14 }}>
            <label className="field">
              <span className="field-label">双拼键位方案</span>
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
        )}

        <div className="switch-list">
          {inp.input_mode === "shuangpin" && (
            <SwitchRow
              title="双拼展开全拼提示（wo'ui [wo'shi]）"
              description="输入双拼编码时同步显示对应全拼，方便上手与校验"
              checked={inp.full_pinyin_preedit}
              onChange={(v) => onPatchInput({ full_pinyin_preedit: v })}
            />
          )}
          {inp.input_mode === "shuangpin" && inp.shuangpin_scheme === "xiaohe" && (
            <>
              <SwitchRow
                title="启用小鹤音形辅助码筛选（Shift 大写触发）"
                description="双拼后按 Shift 输入大写形码（如 uiH）或 /h 精准筛选重码字，避免连打小写误触生僻字"
                checked={inp.xiaohe_aux_enabled}
                onChange={(v) => onPatchInput({ xiaohe_aux_enabled: v })}
              />
              <SwitchRow
                title="默认关闭拆字提示（按快捷键 Ctrl+C 临时展开）"
                description="保持候选栏紧凑清爽，需要查拆字时随用随开"
                checked={!inp.chaifen_default_on}
                onChange={(v) => onPatchInput({ chaifen_default_on: !v })}
              />
            </>
          )}
          {inp.input_mode === "quanpin" ? (
            <SwitchRow
              title="启用超级简拼（如 rwkk → 让我看看、zg → 中国）"
              description="全拼模式下支持多字首字母简拼与混拼，与主流全拼输入法体验一致"
              checked={inp.super_jianpin}
              onChange={(v) => onPatchInput({ super_jianpin: v })}
            />
          ) : (
            <SwitchRow
              title="末字声母简拼（如 bir → 比如）"
              description="双拼模式下默认仅允许末字只打声母，兼顾提速与低重码率"
              checked={inp.last_initial_enabled}
              onChange={(v) => onPatchInput({ last_initial_enabled: v })}
            />
          )}
        </div>
      </section>

      {/* 3. 智能输入习惯 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">词频学习与智能输入</h2>
          </div>
        </div>
        <div className="switch-list">
          <SwitchRow
            title="自动调频（记住常用词顺序）"
            description="常选词条自动提前，与 CRDT 手动置顶完美配合"
            checked={inp.learn_freq}
            onChange={(v) => onPatchInput({ learn_freq: v })}
          />
          <SwitchRow
            title="动态组词与新词记忆"
            description="自动学习你的个人专有词组和固定搭配"
            checked={inp.learn_new_word}
            onChange={(v) => onPatchInput({ learn_new_word: v })}
          />
          <SwitchRow
            title="网址 / 邮箱智能补全"
            description="中文状态下输入 http://、www.、@gmail.com 等自动识别英文补全"
            checked={inp.url_email_completion}
            onChange={(v) => onPatchInput({ url_email_completion: v })}
          />
          <SwitchRow
            title="英文专有名词智能大小写（如 macbookpro → MacBook Pro）"
            description="自动修正高频科技与品牌专有名词大小写，中英混排更省心"
            checked={inp.brand_case_autocorrect}
            onChange={(v) => onPatchInput({ brand_case_autocorrect: v })}
          />
          <SwitchRow
            title="拼音自动纠错"
            description="自动纠正轻微相邻键误按（默认关闭，保持输入确定性）"
            checked={inp.pinyin_correction}
            onChange={(v) => onPatchInput({ pinyin_correction: v })}
          />
          <SwitchRow
            title="成对符号自动补全（括号 / 引号）"
            description="输入左括号或左引号时自动补全右半部分"
            checked={inp.symbol_pair_completion}
            onChange={(v) => onPatchInput({ symbol_pair_completion: v })}
          />
          <SwitchRow
            title="数字后自动切换英文标点（如 3.14）"
            description="输入数字紧跟句号或冒号时自动输出半角标点"
            checked={inp.smart_punct_after_number}
            onChange={(v) => onPatchInput({ smart_punct_after_number: v })}
          />
        </div>
      </section>

      {/* 4. 模糊音设置 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">模糊音设置</h2>
            <p className="card-subtitle">
              开启后可按个人发音习惯自由勾选平翘舌、前后鼻音等模糊音分组。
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

      {/* 5. 全程序与游戏自动兼容 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">全程序与游戏兼容</h2>
            <p className="card-subtitle">
              全局自动适配各类全屏与无边框游戏及桌面应用，无需手动维护游戏白名单。
            </p>
          </div>
        </div>

        <div className="switch-list" style={{ marginBottom: 14 }}>
          <SwitchRow
            title="全游戏自动直画兼容（TSF UI-Less + 非内嵌悬浮）"
            description="遇到 DirectX 全屏游戏自动启用游戏内原生候选绘制，默认中文、不吞键、不丢候选框"
            checked={compat.auto_game_compat}
            onChange={(v) => onPatchCompat({ auto_game_compat: v })}
          />
          <SwitchRow
            title="不同应用窗口独立记忆中英文状态"
            description="切回终端保持英文、切回聊天或游戏自动恢复中文，各窗口互不干扰"
            checked={compat.per_app_state_memory}
            onChange={(v) => onPatchCompat({ per_app_state_memory: v })}
          />
        </div>

        <div className="field">
          <span className="field-label">
            指定程序初始默认英文（可选，自由增删）
          </span>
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
              placeholder="输入程序名（如 code.exe）"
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
    </div>
  );
};
