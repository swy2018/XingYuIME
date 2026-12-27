import React, { useMemo, useState } from "react";
import {
  ArrowLeft,
  ArrowRight,
  Pin,
  RotateCcw,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import type { AppearanceSettings, SkinPreset } from "../types";
import {
  hexToRgba,
  panelBackgroundCss,
  panelShadowCss,
  resolveAppearanceSkin,
  resolvePresetWithEntry,
  type ResolvedVisualSkin,
} from "../utils/skinResolver";

const INITIAL_DEMO = ["我是", "卧室", "我市", "卧式", "我", "握", "窝"];

type SkinFilter = "all" | "light" | "dark" | "creative" | "custom";

interface CandidateStageProps {
  appearance: AppearanceSettings;
  builtinSkins: SkinPreset[];
  inputMode: string;
  fullPinyinPreedit: boolean;
  onSelectSkin: (skinId: string, defaultCornerRadius: number) => void;
  onDeleteCustomSkin: (customId: string) => void;
}

function getCandidateHighlightStyle(
  skin: ResolvedVisualSkin,
  isHi: boolean
): React.CSSProperties {
  if (!isHi) {
    return {
      background: "transparent",
      border: "1px solid transparent",
      color: skin.text_color,
      borderRadius: `${skin.highlight_radius}px`,
    };
  }
  const common: React.CSSProperties = {
    color: skin.hilite_text,
    borderRadius: `${skin.highlight_radius}px`,
  };
  switch (skin.highlight_style) {
    case "underline":
      return {
        ...common,
        background: hexToRgba(skin.hilite_bg, 0.45),
        border: "1px solid transparent",
        boxShadow: `inset 0 -2.5px 0 0 ${skin.accent_color}`,
      };
    case "outline":
      return {
        ...common,
        background: hexToRgba(skin.hilite_bg, 0.85),
        border: `1.5px solid ${skin.hilite_border}`,
      };
    case "pill":
      return {
        ...common,
        background: skin.hilite_bg,
        border: `1px solid ${skin.hilite_border}`,
      };
    case "block":
      return {
        ...common,
        background: skin.hilite_bg,
        border: "1px solid transparent",
      };
    case "bar":
    default:
      return {
        ...common,
        background: skin.hilite_bg,
        border: `1px solid ${skin.hilite_border}`,
      };
  }
}

function renderSwatchHighlightChip(skin: ResolvedVisualSkin): React.CSSProperties {
  const base: React.CSSProperties = {
    padding: "2px 7px",
    borderRadius: `${Math.min(8, skin.highlight_radius)}px`,
    color: skin.hilite_text,
    lineHeight: 1.35,
  };
  switch (skin.highlight_style) {
    case "underline":
      return {
        ...base,
        background: hexToRgba(skin.hilite_bg, 0.5),
        boxShadow: `inset 0 -2px 0 0 ${skin.accent_color}`,
      };
    case "outline":
      return {
        ...base,
        background: hexToRgba(skin.hilite_bg, 0.85),
        border: `1.5px solid ${skin.hilite_border}`,
      };
    case "pill":
    case "block":
      return {
        ...base,
        background: skin.hilite_bg,
      };
    case "bar":
    default:
      return {
        ...base,
        background: skin.hilite_bg,
        borderLeft: `3px solid ${skin.accent_color}`,
      };
  }
}

export const CandidateStage: React.FC<CandidateStageProps> = ({
  appearance,
  builtinSkins,
  inputMode,
  fullPinyinPreedit,
  onSelectSkin,
  onDeleteCustomSkin,
}) => {
  const [words, setWords] = useState<string[]>(INITIAL_DEMO);
  const [pinnedSet, setPinnedSet] = useState<Set<string>>(() => new Set(["卧室"]));
  const [selectedIdx, setSelectedIdx] = useState<number>(0);
  const [filter, setFilter] = useState<SkinFilter>("all");

  const resolved = useMemo(
    () => resolveAppearanceSkin(appearance, builtinSkins),
    [appearance, builtinSkins]
  );

  const customSkins = appearance.custom_skins ?? [];

  const filteredBuiltins = useMemo(() => {
    if (filter === "custom") return [];
    if (filter === "all") return builtinSkins;
    return builtinSkins.filter((s) => s.category === filter);
  }, [builtinSkins, filter]);

  const showCustomList = filter === "all" || filter === "custom";

  const pinWord = (idx: number) => {
    const w = words[idx];
    const next = [w, ...words.filter((_, i) => i !== idx)];
    setWords(next);
    setPinnedSet((prev) => new Set(prev).add(w));
    setSelectedIdx(0);
  };

  const moveWord = (idx: number, delta: -1 | 1) => {
    const target = idx + delta;
    if (target < 0 || target >= words.length) return;
    const next = [...words];
    [next[idx], next[target]] = [next[target], next[idx]];
    setWords(next);
    setSelectedIdx(target);
  };

  const hideWord = (idx: number) => {
    if (words.length <= 1) return;
    const next = words.filter((_, i) => i !== idx);
    setWords(next);
    setSelectedIdx((prev) => Math.min(prev, next.length - 1));
  };

  const resetDemo = () => {
    setWords(INITIAL_DEMO);
    setPinnedSet(new Set(["卧室"]));
    setSelectedIdx(0);
  };

  const contrastBoost = Math.max(0, (appearance.font_contrast - 1.0) * 0.28);
  const strokeShadow =
    contrastBoost > 0.02
      ? `0 0 ${contrastBoost.toFixed(2)}px currentColor`
      : undefined;

  return (
    <div className="stack" style={{ gap: 16 }}>
      <div className="stage-surface">
        <div className="stage-hint">
          <Sparkles size={14} />
          <span>
            {appearance.hover_toolbar_enabled
              ? `当前皮肤「${resolved.name}」· 悬停候选词可体验置顶 / 删词 / 调序`
              : `当前皮肤「${resolved.name}」· 实时预览（已关闭悬停工具条）`}
          </span>
        </div>

        <button
          type="button"
          className="btn btn-sm stage-reset"
          onClick={resetDemo}
          title="重置演示候选"
        >
          <RotateCcw size={13} />
          重置演示
        </button>

        <div
          className="ime-window"
          style={{
            background: panelBackgroundCss(resolved),
            border:
              resolved.border_width > 0.05
                ? `${resolved.border_width}px solid ${resolved.panel_border}`
                : "none",
            borderRadius: `${resolved.corner_radius}px`,
            padding: `${resolved.padding_y}px ${resolved.padding_x}px`,
            boxShadow: panelShadowCss(resolved),
            fontFamily:
              !appearance.font_family || appearance.font_family === "system"
                ? 'system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", "Microsoft YaHei UI", "PingFang SC", "Noto Sans CJK SC", sans-serif'
                : `"${appearance.font_family}", system-ui, "Microsoft YaHei UI", "PingFang SC", sans-serif`,
          }}
        >
          <div
            className="ime-preedit-row"
            style={{
              color: resolved.label_color,
              paddingBottom: resolved.divider_visible ? 7 : 0,
              borderBottom: resolved.divider_visible
                ? `1px solid ${resolved.divider_color}`
                : "none",
            }}
          >
            <div>
              <span style={{ color: resolved.preedit_text, fontWeight: 550 }}>
                {inputMode === "shuangpin" ? "wo'ui" : "wo'shi"}
              </span>
              <span
                className="ime-caret"
                style={{ background: resolved.accent_color }}
              />
              {inputMode === "shuangpin" && fullPinyinPreedit && (
                <span style={{ marginInlineStart: 10, opacity: 0.85 }}>
                  [wo'shi]
                </span>
              )}
            </div>
            <div style={{ display: "inline-flex", alignItems: "center", gap: 8 }}>
              <span style={{ fontSize: 12, opacity: 0.72 }}>‹ ›</span>
              <span
                style={{
                  fontSize: 11,
                  fontWeight: 650,
                  padding: "1px 6px",
                  borderRadius: 5,
                  background: hexToRgba(resolved.accent_color, 0.14),
                  color: resolved.accent_color,
                }}
              >
                中
              </span>
            </div>
          </div>

          <div
            className="ime-cands"
            style={{
              flexDirection:
                appearance.orientation === "vertical" ? "column" : "row",
              alignItems:
                appearance.orientation === "vertical" ? "stretch" : "center",
              gap:
                appearance.orientation === "vertical"
                  ? `${Math.max(2, Math.min(8, appearance.candidate_spacing * 0.3)).toFixed(1)}px`
                  : `${Math.max(4, appearance.candidate_spacing)}px`,
            }}
          >
            {words.map((word, idx) => {
              const isHi = idx === selectedIdx;
              const isPinned = pinnedSet.has(word);
              return (
                <div key={word} className="ime-cand-wrap">
                  {appearance.hover_toolbar_enabled && (
                    <div
                      className="hover-pill"
                      role="toolbar"
                      aria-label={`管理候选词 ${word}`}
                    >
                      <button
                        type="button"
                        className="pill-action"
                        onClick={() => pinWord(idx)}
                        title="固定首位"
                      >
                        <Pin size={11} />
                        置顶
                      </button>
                      <button
                        type="button"
                        className="pill-action"
                        onClick={() => moveWord(idx, -1)}
                        disabled={idx === 0}
                        aria-label="左移一位"
                        title="前移一位"
                      >
                        <ArrowLeft size={11} />
                      </button>
                      <button
                        type="button"
                        className="pill-action"
                        onClick={() => moveWord(idx, 1)}
                        disabled={idx === words.length - 1}
                        aria-label="右移一位"
                        title="后移一位"
                      >
                        <ArrowRight size={11} />
                      </button>
                      <button
                        type="button"
                        className="pill-action danger"
                        onClick={() => hideWord(idx)}
                        title="删词隐藏"
                      >
                        <Trash2 size={11} />
                        删词
                      </button>
                    </div>
                  )}

                  <button
                    type="button"
                    className="ime-cand"
                    onClick={() => setSelectedIdx(idx)}
                    style={{
                      ...getCandidateHighlightStyle(resolved, isHi),
                      fontSize: `${appearance.font_size + 2}px`,
                      fontWeight: appearance.font_weight,
                      textShadow: strokeShadow,
                    }}
                  >
                    {isHi && resolved.highlight_style === "bar" && (
                      <span
                        className="ime-cand-bar"
                        style={{ background: resolved.accent_color }}
                      />
                    )}
                    <span
                      style={{
                        color: isHi
                          ? resolved.hilite_label
                          : resolved.label_color,
                        fontSize: appearance.label_same_size ? "1em" : "0.84em",
                        marginInlineEnd: `${appearance.label_spacing + 2}px`,
                        fontVariantNumeric: "tabular-nums",
                      }}
                    >
                      {idx + 1}.
                    </span>
                    <span>{word}</span>
                    {isPinned && (
                      <span
                        style={{
                          marginInlineStart: 4,
                          fontSize: "0.66em",
                          color: isHi
                            ? resolved.hilite_label
                            : resolved.accent_color,
                          opacity: 0.9,
                        }}
                        title="已固定排序"
                      >
                        •
                      </span>
                    )}
                  </button>
                </div>
              );
            })}
          </div>
        </div>
      </div>

      {/* Category Filter Pills */}
      <div className="skin-filter-bar">
        <div className="segmented" role="tablist" aria-label="皮肤分类">
          {(
            [
              { id: "all", label: `全部 (${builtinSkins.length + customSkins.length})` },
              { id: "light", label: "浅色经典" },
              { id: "dark", label: "深色暗夜" },
              { id: "creative", label: "渐变与创意" },
              { id: "custom", label: `我的皮肤 (${customSkins.length})` },
            ] as { id: SkinFilter; label: string }[]
          ).map((tab) => (
            <button
              key={tab.id}
              type="button"
              role="tab"
              className="seg-opt"
              aria-selected={filter === tab.id}
              aria-pressed={filter === tab.id}
              onClick={() => setFilter(tab.id)}
            >
              {tab.label}
            </button>
          ))}
        </div>
      </div>

      {/* Visual Skin Gallery */}
      <div className="skin-grid">
        {showCustomList &&
          customSkins.map((entry) => {
            const preview = resolvePresetWithEntry(builtinSkins, entry);
            const active = appearance.theme === entry.id;
            return (
              <div
                key={entry.id}
                className="swatch-card swatch-card-custom"
                data-selected={active ? "true" : "false"}
              >
                <button
                  type="button"
                  className="swatch-main-btn"
                  aria-pressed={active}
                  onClick={() => onSelectSkin(entry.id, preview.corner_radius)}
                >
                  <div
                    className="swatch-preview"
                    style={{
                      background: panelBackgroundCss(preview),
                      border:
                        preview.border_width > 0.05
                          ? `${preview.border_width}px solid ${preview.panel_border}`
                          : "1px solid transparent",
                      borderRadius: `${Math.min(10, preview.corner_radius)}px`,
                      color: preview.text_color,
                    }}
                  >
                    <span style={renderSwatchHighlightChip(preview)}>
                      1.星语
                    </span>
                    <span style={{ opacity: 0.78 }}>2.定制</span>
                  </div>
                  <div className="swatch-meta">
                    <span className="swatch-name">{entry.name}</span>
                    <span className="swatch-tag">自定义皮肤</span>
                  </div>
                </button>
                <button
                  type="button"
                  className="swatch-del-btn"
                  aria-label={`删除皮肤 ${entry.name}`}
                  title="删除此自定义皮肤"
                  onClick={() => onDeleteCustomSkin(entry.id)}
                >
                  <X size={13} />
                </button>
              </div>
            );
          })}

        {filteredBuiltins.map((s) => {
          const preview = resolvePresetWithEntry(builtinSkins, undefined, s.id);
          return (
            <button
              key={s.id}
              type="button"
              className="swatch-card"
              aria-pressed={appearance.theme === s.id}
              onClick={() => onSelectSkin(s.id, s.corner_radius)}
            >
              <div
                className="swatch-preview"
                style={{
                  background: panelBackgroundCss(preview),
                  border:
                    preview.border_width > 0.05
                      ? `${preview.border_width}px solid ${preview.panel_border}`
                      : "1px solid transparent",
                  borderRadius: `${Math.min(10, preview.corner_radius)}px`,
                  color: preview.text_color,
                }}
              >
                <span style={renderSwatchHighlightChip(preview)}>1.星语</span>
                <span style={{ opacity: 0.78 }}>2.输入</span>
              </div>
              <div className="swatch-meta">
                <span className="swatch-name">{s.name}</span>
                <span className="swatch-tag">{s.tagline}</span>
              </div>
            </button>
          );
        })}

        {filter === "custom" && customSkins.length === 0 && (
          <div className="empty-skin-hint">
            还没有保存的自定义皮肤。在下方「皮肤深度自定义工坊」调出你喜欢的配色后，点击「另存为我的皮肤」即可保存在这里并同步到五端。
          </div>
        )}
      </div>
    </div>
  );
};
