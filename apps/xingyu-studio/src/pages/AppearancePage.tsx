import React, { useEffect, useMemo, useState } from "react";
import {
  AlertTriangle,
  BookmarkPlus,
  CheckCircle2,
  Copy,
  Download,
  MonitorPlay,
  Palette,
  RefreshCw,
  RotateCcw,
  Settings,
  Sparkles,
} from "lucide-react";
import { CandidateStage } from "../components/CandidateStage";
import { SwitchRow } from "../components/SwitchRow";
import type {
  AppearanceSettings,
  CustomSkinEntry,
  FloatingBarSettings,
  InputSettings,
  SkinOverrides,
  SkinPreset,
  XingYuSettings,
} from "../types";
import {
  contrastRatio,
  hasActiveOverrides,
  isHexColor,
  resolveAppearanceSkin,
} from "../utils/skinResolver";

interface AppearancePageProps {
  settings: XingYuSettings;
  builtinSkins: SkinPreset[];
  hasWindowsServer: boolean;
  onPatchAppearance: (patch: Partial<AppearanceSettings>) => void;
  onPatchFloatingBar: (patch: Partial<FloatingBarSettings>) => void;
  onPatchInput: (patch: Partial<InputSettings>) => void;
  onLaunchDemo: () => void;
  onHotReload: () => void;
  onNotify: (text: string, isError?: boolean) => void;
}

const FONT_OPTIONS = [
  { value: "system", label: "系统默认字体（推荐 · 四端自适应）" },
  { value: "Microsoft YaHei UI", label: "微软雅黑 UI (Windows)" },
  { value: "DengXian", label: "等线 DengXian" },
  { value: "Noto Sans SC", label: "思源黑体 Noto Sans SC" },
  { value: "PingFang SC", label: "苹方 PingFang SC (macOS / iOS)" },
  { value: "Sarasa Gothic SC", label: "更纱黑体 Sarasa Gothic SC" },
];

const HIGHLIGHT_STYLES: { id: string; label: string; desc: string }[] = [
  { id: "bar", label: "左侧竖条", desc: "柔和底色 + 品牌竖条" },
  { id: "pill", label: "实心胶囊", desc: "饱满胶囊高亮选中" },
  { id: "underline", label: "底部下划线", desc: "极简轻盈底部划线" },
  { id: "outline", label: "描边外框", desc: "清晰主题色外描边" },
  { id: "block", label: "整块反色", desc: "经典整块色块高亮" },
];

type StudioTab = "colors" | "surface" | "share";

interface ColorFieldProps {
  label: string;
  value: string;
  onChange: (hex: string) => void;
}

const ColorField: React.FC<ColorFieldProps> = ({ label, value, onChange }) => {
  const normalized = isHexColor(value) ? value.trim().toUpperCase() : "#2563EB";
  const pickerHex = normalized.slice(0, 7);
  const alphaSuffix = normalized.length === 9 ? normalized.slice(7, 9) : "";
  const [draft, setDraft] = useState(normalized);

  useEffect(() => {
    setDraft(normalized);
  }, [normalized]);

  return (
    <div className="color-field">
      <span className="color-field-label">{label}</span>
      <div className="color-input-row">
        <label className="color-swatch-btn" title={`选择${label}`}>
          <input
            type="color"
            value={pickerHex}
            onChange={(e) =>
              onChange(`${e.target.value.toUpperCase()}${alphaSuffix}`)
            }
            aria-label={label}
          />
          <span
            className="color-swatch-fill"
            style={{ backgroundColor: normalized }}
          />
        </label>
        <input
          type="text"
          className="input color-hex-input"
          value={draft}
          maxLength={9}
          spellCheck={false}
          aria-label={`${label} 十六进制色值`}
          onChange={(e) => {
            const raw = e.target.value.trim().toUpperCase();
            setDraft(raw);
            if (isHexColor(raw)) {
              onChange(raw);
            }
          }}
          onBlur={() => setDraft(normalized)}
        />
      </div>
    </div>
  );
};

export const AppearancePage: React.FC<AppearancePageProps> = ({
  settings,
  builtinSkins,
  hasWindowsServer,
  onPatchAppearance,
  onPatchFloatingBar,
  onPatchInput,
  onLaunchDemo,
  onHotReload,
  onNotify,
}) => {
  const ap = settings.appearance;
  const fb = ap.floating_bar;
  const [studioTab, setStudioTab] = useState<StudioTab>("colors");
  const [newSkinName, setNewSkinName] = useState("");
  const [importText, setImportText] = useState("");

  const resolved = useMemo(
    () => resolveAppearanceSkin(ap, builtinSkins),
    [ap, builtinSkins]
  );

  const overridesCount = useMemo(
    () =>
      Object.values(ap.skin_overrides ?? {}).filter((v) => v !== undefined)
        .length,
    [ap.skin_overrides]
  );

  const patchOverrides = (patch: Partial<SkinOverrides>) => {
    const next: SkinOverrides = { ...(ap.skin_overrides ?? {}), ...patch };
    const apPatch: Partial<AppearanceSettings> = { skin_overrides: next };
    if (typeof patch.corner_radius === "number") {
      apPatch.corner_radius = patch.corner_radius;
    }
    onPatchAppearance(apPatch);
  };

  const handleSelectSkin = (skinId: string, defaultCornerRadius: number) => {
    if (skinId === ap.theme) return;
    onPatchAppearance({
      theme: skinId,
      corner_radius: defaultCornerRadius,
      skin_overrides: {},
    });
  };

  const handleResetOverrides = () => {
    const custom = (ap.custom_skins ?? []).find((c) => c.id === ap.theme);
    const preset = builtinSkins.find(
      (s) => s.id === (custom ? custom.base_id : ap.theme)
    );
    const baseRadius =
      custom?.overrides.corner_radius ?? preset?.corner_radius ?? 10;
    onPatchAppearance({
      skin_overrides: {},
      corner_radius: baseRadius,
    });
    onNotify("已还原当前皮肤的预设外观");
  };

  const handleSaveCustomSkin = () => {
    const name = Array.from(newSkinName.trim()).slice(0, 32).join("");
    if (!name) {
      onNotify("请先输入自定义皮肤名称", true);
      return;
    }
    const existingCustom = (ap.custom_skins ?? []).find(
      (c) => c.id === ap.theme
    );
    const baseId = existingCustom ? existingCustom.base_id : ap.theme;
    const mergedOverrides: SkinOverrides = {
      ...(existingCustom?.overrides ?? {}),
      ...(ap.skin_overrides ?? {}),
      corner_radius: resolved.corner_radius,
    };
    const newId = `custom_${Date.now()}`;
    const entry: CustomSkinEntry = {
      id: newId,
      name,
      base_id: baseId,
      overrides: mergedOverrides,
    };
    onPatchAppearance({
      custom_skins: [...(ap.custom_skins ?? []), entry],
      theme: newId,
      skin_overrides: {},
    });
    setNewSkinName("");
    onNotify(`已保存自定义皮肤「${name}」（已保存到本机配置）`);
  };

  const handleDeleteCustomSkin = (customId: string) => {
    const nextList = (ap.custom_skins ?? []).filter((c) => c.id !== customId);
    const patch: Partial<AppearanceSettings> = { custom_skins: nextList };
    if (ap.theme === customId) {
      patch.theme = "porcelain_slate_light";
      patch.corner_radius = 10;
      patch.skin_overrides = {};
    }
    if (ap.dark_theme === customId) {
      patch.dark_theme = "porcelain_slate_dark";
    }
    onPatchAppearance(patch);
    onNotify("已删除该自定义皮肤");
  };

  const exportPayload = useMemo(() => {
    const existingCustom = (ap.custom_skins ?? []).find(
      (c) => c.id === ap.theme
    );
    return JSON.stringify(
      {
        name: newSkinName.trim() || `${resolved.name} · 定制版`,
        base_id: existingCustom ? existingCustom.base_id : ap.theme,
        overrides: {
          ...(existingCustom?.overrides ?? {}),
          ...(ap.skin_overrides ?? {}),
          corner_radius: resolved.corner_radius,
        },
      },
      null,
      2
    );
  }, [ap.custom_skins, ap.skin_overrides, ap.theme, newSkinName, resolved]);

  const handleCopySkinJson = async () => {
    try {
      await navigator.clipboard.writeText(exportPayload);
      onNotify("已复制皮肤 JSON 配置码到剪贴板");
    } catch {
      onNotify("复制失败，请手动选中下方代码复制", true);
    }
  };

  const handleImportSkinJson = () => {
    try {
      const parsed: unknown = JSON.parse(importText);
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
        throw new Error("根节点必须是 JSON 对象");
      }
      const rec = parsed as Record<string, unknown>;
      if (
        typeof rec.base_id !== "string" ||
        !builtinSkins.some((s) => s.id === rec.base_id)
      ) {
        throw new Error("缺少有效的内置基底皮肤 base_id");
      }
      if (
        rec.overrides !== undefined &&
        (typeof rec.overrides !== "object" ||
          rec.overrides === null ||
          Array.isArray(rec.overrides))
      ) {
        throw new Error("overrides 必须是对象");
      }
      const basePreset = builtinSkins.find((s) => s.id === rec.base_id)!;
      const nameRaw = typeof rec.name === "string" ? rec.name.trim() : "";
      const name =
        Array.from(nameRaw).slice(0, 32).join("") || `${basePreset.name} · 导入`;
      const rawOv = (rec.overrides as Record<string, unknown> | undefined) ?? {};
      const overrides: SkinOverrides = {};
      if (rawOv.fill_style === "solid" || rawOv.fill_style === "linear") {
        overrides.fill_style = rawOv.fill_style;
      }
      if (
        rawOv.highlight_style === "bar" ||
        rawOv.highlight_style === "pill" ||
        rawOv.highlight_style === "underline" ||
        rawOv.highlight_style === "outline" ||
        rawOv.highlight_style === "block"
      ) {
        overrides.highlight_style = rawOv.highlight_style;
      }
      if (typeof rawOv.divider_visible === "boolean") {
        overrides.divider_visible = rawOv.divider_visible;
      }
      const hexKeys = [
        "panel_bg",
        "panel_bg2",
        "panel_border",
        "divider_color",
        "preedit_text",
        "text_color",
        "label_color",
        "comment_color",
        "hilite_bg",
        "hilite_border",
        "hilite_text",
        "hilite_label",
        "accent_color",
      ] as const;
      for (const k of hexKeys) {
        if (typeof rawOv[k] === "string" && isHexColor(rawOv[k] as string)) {
          overrides[k] = (rawOv[k] as string).trim().toUpperCase();
        }
      }
      const numBounds: Record<
        | "gradient_angle"
        | "border_width"
        | "panel_opacity"
        | "shadow_strength"
        | "corner_radius"
        | "highlight_radius"
        | "padding_x"
        | "padding_y",
        [number, number]
      > = {
        gradient_angle: [0, 360],
        border_width: [0, 3],
        panel_opacity: [0.55, 1],
        shadow_strength: [0, 1],
        corner_radius: [0, 24],
        highlight_radius: [0, 16],
        padding_x: [6, 26],
        padding_y: [4, 20],
      };
      for (const [k, [lo, hi]] of Object.entries(numBounds) as [
        keyof typeof numBounds,
        [number, number],
      ][]) {
        const val = rawOv[k];
        if (typeof val === "number" && Number.isFinite(val)) {
          if (k === "gradient_angle") {
            overrides[k] = ((val % 360) + 360) % 360;
          } else {
            overrides[k] = Math.max(lo, Math.min(hi, val));
          }
        }
      }
      const newId = `custom_${Date.now()}`;
      const entry: CustomSkinEntry = {
        id: newId,
        name,
        base_id: basePreset.id,
        overrides,
      };
      onPatchAppearance({
        custom_skins: [...(ap.custom_skins ?? []), entry],
        theme: newId,
        corner_radius: overrides.corner_radius ?? basePreset.corner_radius,
        skin_overrides: {},
      });
      setImportText("");
      onNotify(`已导入并应用皮肤「${name}」`);
    } catch (err) {
      onNotify(
        `皮肤 JSON 导入失败：${err instanceof Error ? err.message : "格式无效"}`,
        true
      );
    }
  };

  const textContrast =
    resolved.fill_style === "linear"
      ? Math.min(
          contrastRatio(resolved.text_color, resolved.panel_bg),
          contrastRatio(resolved.text_color, resolved.panel_bg2)
        )
      : contrastRatio(resolved.text_color, resolved.panel_bg);
  const hiliteContrast =
    resolved.highlight_style === "underline"
      ? resolved.fill_style === "linear"
        ? Math.min(
            contrastRatio(resolved.hilite_text, resolved.panel_bg),
            contrastRatio(resolved.hilite_text, resolved.panel_bg2)
          )
        : contrastRatio(resolved.hilite_text, resolved.panel_bg)
      : contrastRatio(resolved.hilite_text, resolved.hilite_bg);
  const contrastHealthy = textContrast >= 4.5 && hiliteContrast >= 4.5;
  const isTranslucentPanel = resolved.panel_opacity < 0.95;

  return (
    <div className="stack">
      <div className="page-head">
        <div>
          <h1 className="page-title">外观与悬浮状态栏</h1>
          <p className="page-desc">
            内置 13 套多风格主题皮肤，支持深度自定义配色、渐变、高亮形态、透明度与阴影，并与 Windows Direct2D 候选窗 1:1 实时同步。
          </p>
        </div>
        <div className="page-actions">
          {hasWindowsServer && (
            <>
              <button
                type="button"
                className="btn btn-primary"
                onClick={onLaunchDemo}
              >
                <MonitorPlay size={16} />
                体验实机 Direct2D 悬浮窗
              </button>
              <button type="button" className="btn" onClick={onHotReload}>
                <RefreshCw size={15} />
                热应用
              </button>
            </>
          )}
        </div>
      </div>

      {/* 1. Live Interactive Candidate Stage & Categorized 13-Skin Library */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">实时候选窗预览与内置皮肤库</h2>
            <p className="card-subtitle">
              覆盖浅色、暗夜、宣纸、樱花、极光、赛博、高对比等多样视觉结构；点击即可预览并热应用。
            </p>
          </div>
          <span className="badge badge-accent">所见即所得 · 1:1 渲染</span>
        </div>

        <CandidateStage
          appearance={ap}
          builtinSkins={builtinSkins}
          inputMode={settings.input.input_mode}
          fullPinyinPreedit={settings.input.full_pinyin_preedit}
          onSelectSkin={handleSelectSkin}
          onDeleteCustomSkin={handleDeleteCustomSkin}
        />
      </section>

      {/* 2. Deep Skin Customizer Studio */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2
              className="card-title"
              style={{ display: "inline-flex", alignItems: "center", gap: 7 }}
            >
              <Palette size={17} />
              皮肤深度自定义工坊
            </h2>
            <p className="card-subtitle">
              在任意内置皮肤基础上微调色彩、背景渐变、高亮风格、边框阴影与留白，满意后可另存为专属皮肤并保存在本机。
            </p>
          </div>
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            {hasActiveOverrides(ap.skin_overrides) && (
              <>
                <span className="badge badge-accent">
                  已微调 {overridesCount} 项
                </span>
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={handleResetOverrides}
                >
                  <RotateCcw size={13} />
                  还原预设
                </button>
              </>
            )}
          </div>
        </div>

        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            flexWrap: "wrap",
            gap: 10,
            marginBottom: 16,
          }}
        >
          <div className="segmented" role="tablist" aria-label="皮肤自定义维度">
            <button
              type="button"
              role="tab"
              className="seg-opt"
              aria-selected={studioTab === "colors"}
              aria-pressed={studioTab === "colors"}
              onClick={() => setStudioTab("colors")}
            >
              配色与渐变
            </button>
            <button
              type="button"
              role="tab"
              className="seg-opt"
              aria-selected={studioTab === "surface"}
              aria-pressed={studioTab === "surface"}
              onClick={() => setStudioTab("surface")}
            >
              高亮形态与质感
            </button>
            <button
              type="button"
              role="tab"
              className="seg-opt"
              aria-selected={studioTab === "share"}
              aria-pressed={studioTab === "share"}
              onClick={() => setStudioTab("share")}
            >
              另存与导入导出
            </button>
          </div>

          <div
            className={`contrast-pill ${contrastHealthy ? "ok" : "warn"}`}
            title="WCAG 可读性对比度检测（建议 ≥ 4.5:1）"
          >
            {contrastHealthy ? (
              <CheckCircle2 size={14} aria-hidden="true" />
            ) : (
              <AlertTriangle size={14} aria-hidden="true" />
            )}
            <span>
              正文 {textContrast.toFixed(1)}:1 · 高亮 {hiliteContrast.toFixed(1)}
              :1{isTranslucentPanel ? "（半透估算）" : ""}
            </span>
          </div>
        </div>

        {studioTab === "colors" && (
          <div className="stack" style={{ gap: 16 }}>
            <div className="grid-2">
              <div className="field">
                <span className="field-label">候选窗背景填充模式</span>
                <div className="segmented">
                  <button
                    type="button"
                    className="seg-opt"
                    aria-pressed={resolved.fill_style === "solid"}
                    onClick={() => patchOverrides({ fill_style: "solid" })}
                  >
                    纯色底板
                  </button>
                  <button
                    type="button"
                    className="seg-opt"
                    aria-pressed={resolved.fill_style === "linear"}
                    onClick={() => patchOverrides({ fill_style: "linear" })}
                  >
                    双色线性渐变
                  </button>
                </div>
              </div>

              {resolved.fill_style === "linear" && (
                <div className="slider-row">
                  <div className="slider-meta">
                    <span>渐变方向角度</span>
                    <span className="slider-val">
                      {Math.round(resolved.gradient_angle)}°
                    </span>
                  </div>
                  <input
                    type="range"
                    className="range"
                    min={0}
                    max={355}
                    step={5}
                    value={resolved.gradient_angle}
                    onChange={(e) =>
                      patchOverrides({ gradient_angle: Number(e.target.value) })
                    }
                  />
                </div>
              )}
            </div>

            <div>
              <div className="sub-group-title">面板与线条色彩</div>
              <div className="color-grid">
                <ColorField
                  label="面板主底色"
                  value={resolved.panel_bg}
                  onChange={(v) => patchOverrides({ panel_bg: v })}
                />
                {resolved.fill_style === "linear" && (
                  <ColorField
                    label="渐变副底色"
                    value={resolved.panel_bg2}
                    onChange={(v) => patchOverrides({ panel_bg2: v })}
                  />
                )}
                <ColorField
                  label="窗口边框色"
                  value={resolved.panel_border}
                  onChange={(v) => patchOverrides({ panel_border: v })}
                />
                <ColorField
                  label="分隔线颜色"
                  value={resolved.divider_color}
                  onChange={(v) => patchOverrides({ divider_color: v })}
                />
              </div>
            </div>

            <div>
              <div className="sub-group-title">文字与选中高亮配色</div>
              <div className="color-grid">
                <ColorField
                  label="预输入拼音色"
                  value={resolved.preedit_text}
                  onChange={(v) => patchOverrides({ preedit_text: v })}
                />
                <ColorField
                  label="候选文字色"
                  value={resolved.text_color}
                  onChange={(v) => patchOverrides({ text_color: v })}
                />
                <ColorField
                  label="数字序号色"
                  value={resolved.label_color}
                  onChange={(v) => patchOverrides({ label_color: v })}
                />
                <ColorField
                  label="主题强调色"
                  value={resolved.accent_color}
                  onChange={(v) => patchOverrides({ accent_color: v })}
                />
                <ColorField
                  label="高亮底色"
                  value={resolved.hilite_bg}
                  onChange={(v) => patchOverrides({ hilite_bg: v })}
                />
                <ColorField
                  label="高亮边框色"
                  value={resolved.hilite_border}
                  onChange={(v) => patchOverrides({ hilite_border: v })}
                />
                <ColorField
                  label="高亮文字色"
                  value={resolved.hilite_text}
                  onChange={(v) => patchOverrides({ hilite_text: v })}
                />
                <ColorField
                  label="高亮序号色"
                  value={resolved.hilite_label}
                  onChange={(v) => patchOverrides({ hilite_label: v })}
                />
              </div>
            </div>
          </div>
        )}

        {studioTab === "surface" && (
          <div className="stack" style={{ gap: 16 }}>
            <div className="field">
              <span className="field-label">首选项高亮样式</span>
              <div className="highlight-style-grid">
                {HIGHLIGHT_STYLES.map((hs) => (
                  <button
                    key={hs.id}
                    type="button"
                    className="choice-card"
                    aria-pressed={resolved.highlight_style === hs.id}
                    onClick={() => patchOverrides({ highlight_style: hs.id })}
                  >
                    <span className="choice-title">{hs.label}</span>
                    <span className="choice-sub">{hs.desc}</span>
                  </button>
                ))}
              </div>
            </div>

            <div className="grid-2">
              <div className="slider-row">
                <div className="slider-meta">
                  <span>候选窗不透明度</span>
                  <span className="slider-val">
                    {Math.round(resolved.panel_opacity * 100)}%
                  </span>
                </div>
                <input
                  type="range"
                  className="range"
                  min={0.55}
                  max={1.0}
                  step={0.01}
                  value={resolved.panel_opacity}
                  onChange={(e) =>
                    patchOverrides({ panel_opacity: Number(e.target.value) })
                  }
                />
              </div>

              <div className="slider-row">
                <div className="slider-meta">
                  <span>窗口边框粗细</span>
                  <span className="slider-val">
                    {resolved.border_width.toFixed(1)} px
                  </span>
                </div>
                <input
                  type="range"
                  className="range"
                  min={0}
                  max={3}
                  step={0.2}
                  value={resolved.border_width}
                  onChange={(e) =>
                    patchOverrides({ border_width: Number(e.target.value) })
                  }
                />
              </div>

              <div className="slider-row">
                <div className="slider-meta">
                  <span>阴影立体感强度</span>
                  <span className="slider-val">
                    {Math.round(resolved.shadow_strength * 100)}%
                  </span>
                </div>
                <input
                  type="range"
                  className="range"
                  min={0}
                  max={1}
                  step={0.02}
                  value={resolved.shadow_strength}
                  onChange={(e) =>
                    patchOverrides({ shadow_strength: Number(e.target.value) })
                  }
                />
              </div>

              <div className="slider-row">
                <div className="slider-meta">
                  <span>窗口圆角半径</span>
                  <span className="slider-val">
                    {Math.round(resolved.corner_radius)} px
                  </span>
                </div>
                <input
                  type="range"
                  className="range"
                  min={0}
                  max={22}
                  step={1}
                  value={resolved.corner_radius}
                  onChange={(e) =>
                    patchOverrides({ corner_radius: Number(e.target.value) })
                  }
                />
              </div>

              <div className="slider-row">
                <div className="slider-meta">
                  <span>高亮块圆角半径</span>
                  <span className="slider-val">
                    {Math.round(resolved.highlight_radius)} px
                  </span>
                </div>
                <input
                  type="range"
                  className="range"
                  min={0}
                  max={16}
                  step={1}
                  value={resolved.highlight_radius}
                  onChange={(e) =>
                    patchOverrides({ highlight_radius: Number(e.target.value) })
                  }
                />
              </div>

              <div className="slider-row">
                <div className="slider-meta">
                  <span>候选词间距</span>
                  <span className="slider-val">
                    {Math.round(ap.candidate_spacing)} px
                  </span>
                </div>
                <input
                  type="range"
                  className="range"
                  min={6}
                  max={26}
                  step={1}
                  value={ap.candidate_spacing}
                  onChange={(e) =>
                    onPatchAppearance({
                      candidate_spacing: Number(e.target.value),
                    })
                  }
                />
              </div>

              <div className="slider-row">
                <div className="slider-meta">
                  <span>面板左右内边距</span>
                  <span className="slider-val">
                    {Math.round(resolved.padding_x)} px
                  </span>
                </div>
                <input
                  type="range"
                  className="range"
                  min={6}
                  max={24}
                  step={1}
                  value={resolved.padding_x}
                  onChange={(e) =>
                    patchOverrides({ padding_x: Number(e.target.value) })
                  }
                />
              </div>

              <div className="slider-row">
                <div className="slider-meta">
                  <span>面板上下内边距</span>
                  <span className="slider-val">
                    {Math.round(resolved.padding_y)} px
                  </span>
                </div>
                <input
                  type="range"
                  className="range"
                  min={4}
                  max={18}
                  step={1}
                  value={resolved.padding_y}
                  onChange={(e) =>
                    patchOverrides({ padding_y: Number(e.target.value) })
                  }
                />
              </div>
            </div>

            <div className="switch-list">
              <SwitchRow
                title="显示预输入行与候选词分隔线"
                description="在拼音编码行与候选词之间增加一道细分隔线，提升信息层级"
                checked={resolved.divider_visible}
                onChange={(v) => patchOverrides({ divider_visible: v })}
              />
            </div>
          </div>
        )}

        {studioTab === "share" && (
          <div className="stack" style={{ gap: 14 }}>
            <div className="field">
              <span className="field-label">将当前配色另存为我的专属皮肤</span>
              <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
                <input
                  className="input"
                  style={{ flex: "1 1 220px" }}
                  placeholder="给这套皮肤起个名字（如：午夜青瓷）"
                  value={newSkinName}
                  onChange={(e) => setNewSkinName(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      handleSaveCustomSkin();
                    }
                  }}
                />
                <button
                  type="button"
                  className="btn btn-primary"
                  onClick={handleSaveCustomSkin}
                >
                  <BookmarkPlus size={15} />
                  另存为我的皮肤
                </button>
              </div>
            </div>

            <div className="grid-2">
              <div className="field">
                <div
                  style={{
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                  }}
                >
                  <span className="field-label">导出当前皮肤配置码</span>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={handleCopySkinJson}
                  >
                    <Copy size={13} />
                    复制 JSON
                  </button>
                </div>
                <textarea
                  className="input skin-json-box"
                  readOnly
                  rows={5}
                  value={exportPayload}
                />
              </div>

              <div className="field">
                <div
                  style={{
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                  }}
                >
                  <span className="field-label">粘贴导入他人分享的皮肤</span>
                  <button
                    type="button"
                    className="btn btn-sm btn-primary"
                    disabled={!importText.trim()}
                    onClick={handleImportSkinJson}
                  >
                    <Download size={13} />
                    导入并应用
                  </button>
                </div>
                <textarea
                  className="input skin-json-box"
                  rows={5}
                  placeholder='粘贴皮肤 JSON（含 "name"、"base_id"、"overrides"）...'
                  value={importText}
                  onChange={(e) => setImportText(e.target.value)}
                />
              </div>
            </div>
          </div>
        )}
      </section>

      {/* 3. 候选窗排布（横竖排 / 候选个数 / 光标跟随） */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">候选窗排布与候选个数</h2>
          </div>
        </div>

        <div className="grid-2" style={{ marginBottom: 14 }}>
          <div className="field">
            <span className="field-label">候选词排列方向</span>
            <div className="segmented">
              <button
                type="button"
                className="seg-opt"
                aria-pressed={ap.orientation === "horizontal"}
                onClick={() => onPatchAppearance({ orientation: "horizontal" })}
              >
                横排显示（默认）
              </button>
              <button
                type="button"
                className="seg-opt"
                aria-pressed={ap.orientation === "vertical"}
                onClick={() => onPatchAppearance({ orientation: "vertical" })}
              >
                竖排显示
              </button>
            </div>
          </div>

          <div className="field">
            <span className="field-label">每页候选词个数</span>
            <div className="segmented">
              {[5, 7, 9].map((n) => (
                <button
                  key={n}
                  type="button"
                  className="seg-opt"
                  aria-pressed={settings.input.page_size === n}
                  onClick={() => onPatchInput({ page_size: n })}
                >
                  {n} 个
                </button>
              ))}
            </div>
          </div>
        </div>

        <div className="switch-list">
          <SwitchRow
            title="候选窗光标跟随"
            description="候选框始终紧贴光标位置弹出，屏幕边缘自动防遮挡"
            checked={ap.cursor_follow}
            onChange={(v) => onPatchAppearance({ cursor_follow: v })}
          />
          <SwitchRow
            title="序号与候选词等大显示"
            description="保持数字序号与汉字基线齐平，横排阅读更舒展清晰"
            checked={ap.label_same_size}
            onChange={(v) => onPatchAppearance({ label_same_size: v })}
          />
          <SwitchRow
            title="深浅皮肤跟随操作系统"
            description="根据系统浅色/深色模式自动切换对应皮肤"
            checked={ap.follow_system_theme}
            onChange={(v) => onPatchAppearance({ follow_system_theme: v })}
          />
          <SwitchRow
            title="启用悬浮窗磨砂通透背景"
            description="在支持透明合成的系统上呈现轻盈柔和的半透质感"
            checked={ap.acrylic_backdrop}
            onChange={(v) => onPatchAppearance({ acrylic_backdrop: v })}
          />
        </div>
      </section>

      {/* 4. 桌面悬浮状态栏定制 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">桌面悬浮状态栏（悬浮按钮）</h2>
            <p className="card-subtitle">
              自由勾选悬浮状态栏上显示的快捷按钮，清爽极简、零广告图标。
            </p>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={fb.show_floating_bar}
            aria-label="显示桌面悬浮状态栏"
            className="toggle-btn"
            onClick={() =>
              onPatchFloatingBar({ show_floating_bar: !fb.show_floating_bar })
            }
          >
            <span className="toggle-thumb" />
          </button>
        </div>

        {fb.show_floating_bar && (
          <>
            <div className="floatbar-stage" aria-label="悬浮状态栏实时预览">
              <div className="floatbar-pill">
                <img
                  src="/xingyu-logo.png"
                  alt=""
                  style={{ inlineSize: 20, blockSize: 20, borderRadius: 5 }}
                />
                {fb.show_cn_en_btn && (
                  <span className="floatbar-btn accent">中</span>
                )}
                {fb.show_trad_ja_btn && (
                  <span className="floatbar-btn">繁 / あ</span>
                )}
                {fb.show_punct_btn && <span className="floatbar-btn">。，</span>}
                {fb.show_shape_btn !== false && <span className="floatbar-btn">半</span>}
                {fb.show_ai_badge_btn && (
                  <span className="floatbar-btn accent">
                    <Sparkles size={13} />
                    AI
                  </span>
                )}
                {fb.show_symbol_btn && <span className="floatbar-btn">éΩ</span>}
                <span className="floatbar-sep" />
                {fb.show_settings_btn && (
                  <span className="floatbar-btn" title="打开设置中心">
                    <Settings size={14} />
                  </span>
                )}
              </div>
            </div>

            <div className="check-grid" style={{ marginBottom: 14 }}>
              <label className="check-pill">
                <input
                  type="checkbox"
                  checked={fb.show_cn_en_btn}
                  onChange={(e) =>
                    onPatchFloatingBar({ show_cn_en_btn: e.target.checked })
                  }
                />
                <span>中 / 英切换</span>
              </label>
              <label className="check-pill">
                <input
                  type="checkbox"
                  checked={fb.show_trad_ja_btn}
                  onChange={(e) =>
                    onPatchFloatingBar({ show_trad_ja_btn: e.target.checked })
                  }
                />
                <span>繁 / 日切换</span>
              </label>
              <label className="check-pill">
                <input
                  type="checkbox"
                  checked={fb.show_punct_btn}
                  onChange={(e) =>
                    onPatchFloatingBar({ show_punct_btn: e.target.checked })
                  }
                />
                <span>中英标点</span>
              </label>
              <label className="check-pill">
                <input
                  type="checkbox"
                  checked={fb.show_shape_btn !== false}
                  onChange={(e) =>
                    onPatchFloatingBar({ show_shape_btn: e.target.checked })
                  }
                />
                <span>全 / 半角</span>
              </label>
              <label className="check-pill">
                <input
                  type="checkbox"
                  checked={fb.show_ai_badge_btn}
                  onChange={(e) =>
                    onPatchFloatingBar({ show_ai_badge_btn: e.target.checked })
                  }
                />
                <span>AI 混输状态</span>
              </label>
              <label className="check-pill">
                <input
                  type="checkbox"
                  checked={fb.show_symbol_btn}
                  onChange={(e) =>
                    onPatchFloatingBar({ show_symbol_btn: e.target.checked })
                  }
                />
                <span>符号/戴帽字</span>
              </label>
              <label className="check-pill">
                <input
                  type="checkbox"
                  checked={fb.show_settings_btn}
                  onChange={(e) =>
                    onPatchFloatingBar({ show_settings_btn: e.target.checked })
                  }
                />
                <span>设置中心入口</span>
              </label>
            </div>
          </>
        )}

        <div className="switch-list">
          <SwitchRow
            title="悬浮状态栏贴边自动半隐"
            description="拖到屏幕左右边缘时自动收起，鼠标靠近再滑出"
            checked={fb.auto_hide_edge}
            onChange={(v) => onPatchFloatingBar({ auto_hide_edge: v })}
          />
          <SwitchRow
            title="任务栏显示极简「中 / 英 / 繁 / あ」状态字标"
            description="极简高辨识度单字状态图标，切换中/英/繁/日模式一眼分辨"
            checked={fb.show_taskbar_mode_icon}
            onChange={(v) => onPatchFloatingBar({ show_taskbar_mode_icon: v })}
          />
        </div>
      </section>

      {/* 5. 字体与 DirectWrite 笔画对比度 */}
      <section className="card">
        <div className="card-head">
          <div>
            <h2 className="card-title">字体与笔画清晰度</h2>
            <p className="card-subtitle">
              独立设置中/英文字体并增强 DirectWrite 对比度，让等线在浅色皮肤下同样清晰饱满。
            </p>
          </div>
        </div>

        <div className="grid-3">
          <label className="field">
            <span className="field-label">中文字体</span>
            <select
              className="select"
              value={ap.font_family}
              onChange={(e) =>
                onPatchAppearance({ font_family: e.target.value })
              }
            >
              {FONT_OPTIONS.map((f) => (
                <option key={f.value} value={f.value}>
                  {f.label}
                </option>
              ))}
            </select>
          </label>

          <label className="field">
            <span className="field-label">英文 / 数字字体</span>
            <select
              className="select"
              value={ap.english_font_family}
              onChange={(e) =>
                onPatchAppearance({ english_font_family: e.target.value })
              }
            >
              {FONT_OPTIONS.map((f) => (
                <option key={f.value} value={f.value}>
                  {f.label}
                </option>
              ))}
            </select>
          </label>

          <label className="field">
            <span className="field-label">字重</span>
            <select
              className="select"
              value={ap.font_weight}
              onChange={(e) =>
                onPatchAppearance({ font_weight: Number(e.target.value) })
              }
            >
              <option value={400}>400 · 常规 Regular（推荐）</option>
              <option value={500}>500 · 中等 Medium</option>
              <option value={600}>600 · 半粗 SemiBold</option>
            </select>
          </label>
        </div>

        <div className="grid-2" style={{ marginTop: 16 }}>
          <div className="slider-row">
            <div className="slider-meta">
              <span>候选字号</span>
              <span className="slider-val">{ap.font_size.toFixed(1)} pt</span>
            </div>
            <input
              type="range"
              className="range"
              min={11}
              max={20}
              step={0.5}
              value={ap.font_size}
              onChange={(e) =>
                onPatchAppearance({ font_size: Number(e.target.value) })
              }
            />
          </div>

          <div className="slider-row">
            <div className="slider-meta">
              <span>笔画对比度增强 (DirectWrite)</span>
              <span className="slider-val">{ap.font_contrast.toFixed(2)}×</span>
            </div>
            <input
              type="range"
              className="range"
              min={1.0}
              max={1.8}
              step={0.05}
              value={ap.font_contrast}
              onChange={(e) =>
                onPatchAppearance({ font_contrast: Number(e.target.value) })
              }
            />
          </div>
        </div>

        <div className="switch-list" style={{ marginTop: 14 }}>
          <SwitchRow
            title="忽略皮肤自带字体，始终使用以上自选字体"
            description="切换皮肤时保留以上自选字体与字重，避免观感跳变"
            checked={ap.override_skin_font}
            onChange={(v) => onPatchAppearance({ override_skin_font: v })}
          />
          <SwitchRow
            title="启用鼠标悬停候选微操作胶囊"
            description="悬停在候选词上自动弹出「置顶 / 左移 / 右移 / 删词」按钮"
            checked={ap.hover_toolbar_enabled}
            onChange={(v) => onPatchAppearance({ hover_toolbar_enabled: v })}
          />
        </div>

        {ap.hover_toolbar_enabled && (
          <div className="slider-row" style={{ marginTop: 12 }}>
            <div className="slider-meta">
              <span>悬停弹出延迟（防扫过误触）</span>
              <span className="slider-val">{ap.hover_delay_ms} ms</span>
            </div>
            <input
              type="range"
              className="range"
              min={60}
              max={400}
              step={20}
              value={ap.hover_delay_ms}
              onChange={(e) =>
                onPatchAppearance({ hover_delay_ms: Number(e.target.value) })
              }
            />
          </div>
        )}
      </section>
    </div>
  );
};
