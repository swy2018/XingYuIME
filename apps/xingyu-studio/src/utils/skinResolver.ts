import type {
  AppearanceSettings,
  CustomSkinEntry,
  SkinOverrides,
  SkinPreset,
} from "../types";

export interface ResolvedVisualSkin {
  id: string;
  name: string;
  mode: string;
  fill_style: string;
  panel_bg: string;
  panel_bg2: string;
  gradient_angle: number;
  panel_border: string;
  border_width: number;
  panel_opacity: number;
  shadow_strength: number;
  divider_visible: boolean;
  divider_color: string;
  preedit_text: string;
  text_color: string;
  label_color: string;
  comment_color: string;
  highlight_style: string;
  hilite_bg: string;
  hilite_border: string;
  hilite_text: string;
  hilite_label: string;
  accent_color: string;
  pill_bg: string;
  pill_border: string;
  pill_hover_bg: string;
  corner_radius: number;
  highlight_radius: number;
  padding_x: number;
  padding_y: number;
}

const FALLBACK_SKIN: SkinPreset = {
  id: "porcelain_slate_light",
  name: "青瓷浅蓝",
  category: "light",
  mode: "light",
  tagline: "品牌蓝白 · 侧边强调条",
  fill_style: "solid",
  panel_bg: "#F8FBFF",
  panel_bg2: "#EEF5FF",
  gradient_angle: 135,
  panel_border: "#D5E2F2",
  border_width: 1,
  panel_opacity: 0.98,
  shadow_strength: 0.16,
  divider_visible: false,
  divider_color: "#DCE6F4",
  preedit_text: "#182233",
  text_color: "#182233",
  label_color: "#5B6E8C",
  comment_color: "#64748B",
  highlight_style: "bar",
  hilite_bg: "#EAF2FF",
  hilite_border: "#BFD7FA",
  hilite_text: "#0F3D8A",
  hilite_label: "#2563EB",
  accent_color: "#2563EB",
  pill_bg: "#FFFFFF",
  pill_border: "#93C5FD",
  pill_hover_bg: "#E0F2FE",
  corner_radius: 10,
  highlight_radius: 7,
  padding_x: 12,
  padding_y: 9,
};

export function isHexColor(s: string | undefined): s is string {
  return typeof s === "string" && /^#[0-9a-fA-F]{6}([0-9a-fA-F]{2})?$/.test(s.trim());
}

export function hexToRgba(hex: string, alphaMultiplier = 1): string {
  const clean = isHexColor(hex) ? hex.trim() : "#FFFFFF";
  const r = parseInt(clean.slice(1, 3), 16);
  const g = parseInt(clean.slice(3, 5), 16);
  const b = parseInt(clean.slice(5, 7), 16);
  const baseA = clean.length === 9 ? parseInt(clean.slice(7, 9), 16) / 255 : 1;
  const a = Math.max(0, Math.min(1, baseA * alphaMultiplier));
  return `rgba(${r}, ${g}, ${b}, ${a.toFixed(3)})`;
}

function relativeLuminance(hex: string): number {
  const clean = isHexColor(hex) ? hex.trim() : "#FFFFFF";
  const toLinear = (c: number) => {
    const s = c / 255;
    return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
  };
  const r = toLinear(parseInt(clean.slice(1, 3), 16));
  const g = toLinear(parseInt(clean.slice(3, 5), 16));
  const b = toLinear(parseInt(clean.slice(5, 7), 16));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

export function contrastRatio(hexA: string, hexB: string): number {
  const l1 = relativeLuminance(hexA);
  const l2 = relativeLuminance(hexB);
  const lighter = Math.max(l1, l2);
  const darker = Math.min(l1, l2);
  return (lighter + 0.05) / (darker + 0.05);
}

function applyOverrides(base: ResolvedVisualSkin, ov?: SkinOverrides): ResolvedVisualSkin {
  if (!ov) return base;
  const out = { ...base };
  if (ov.fill_style === "solid" || ov.fill_style === "linear") out.fill_style = ov.fill_style;
  if (isHexColor(ov.panel_bg)) out.panel_bg = ov.panel_bg.toUpperCase();
  if (isHexColor(ov.panel_bg2)) out.panel_bg2 = ov.panel_bg2.toUpperCase();
  if (typeof ov.gradient_angle === "number" && Number.isFinite(ov.gradient_angle)) {
    out.gradient_angle = ((ov.gradient_angle % 360) + 360) % 360;
  }
  if (isHexColor(ov.panel_border)) out.panel_border = ov.panel_border.toUpperCase();
  if (typeof ov.border_width === "number" && Number.isFinite(ov.border_width)) {
    out.border_width = Math.max(0, Math.min(3, ov.border_width));
  }
  if (typeof ov.panel_opacity === "number" && Number.isFinite(ov.panel_opacity)) {
    out.panel_opacity = Math.max(0.55, Math.min(1, ov.panel_opacity));
  }
  if (typeof ov.shadow_strength === "number" && Number.isFinite(ov.shadow_strength)) {
    out.shadow_strength = Math.max(0, Math.min(1, ov.shadow_strength));
  }
  if (typeof ov.divider_visible === "boolean") out.divider_visible = ov.divider_visible;
  if (isHexColor(ov.divider_color)) out.divider_color = ov.divider_color.toUpperCase();
  if (isHexColor(ov.preedit_text)) out.preedit_text = ov.preedit_text.toUpperCase();
  if (isHexColor(ov.text_color)) out.text_color = ov.text_color.toUpperCase();
  if (isHexColor(ov.label_color)) out.label_color = ov.label_color.toUpperCase();
  if (isHexColor(ov.comment_color)) out.comment_color = ov.comment_color.toUpperCase();
  if (
    ov.highlight_style === "bar" ||
    ov.highlight_style === "pill" ||
    ov.highlight_style === "underline" ||
    ov.highlight_style === "outline" ||
    ov.highlight_style === "block"
  ) {
    out.highlight_style = ov.highlight_style;
  }
  if (isHexColor(ov.hilite_bg)) out.hilite_bg = ov.hilite_bg.toUpperCase();
  if (isHexColor(ov.hilite_border)) out.hilite_border = ov.hilite_border.toUpperCase();
  if (isHexColor(ov.hilite_text)) out.hilite_text = ov.hilite_text.toUpperCase();
  if (isHexColor(ov.hilite_label)) out.hilite_label = ov.hilite_label.toUpperCase();
  if (isHexColor(ov.accent_color)) out.accent_color = ov.accent_color.toUpperCase();
  if (typeof ov.corner_radius === "number" && Number.isFinite(ov.corner_radius)) {
    out.corner_radius = Math.max(0, Math.min(24, ov.corner_radius));
  }
  if (typeof ov.highlight_radius === "number" && Number.isFinite(ov.highlight_radius)) {
    out.highlight_radius = Math.max(0, Math.min(16, ov.highlight_radius));
  }
  if (typeof ov.padding_x === "number" && Number.isFinite(ov.padding_x)) {
    out.padding_x = Math.max(6, Math.min(26, ov.padding_x));
  }
  if (typeof ov.padding_y === "number" && Number.isFinite(ov.padding_y)) {
    out.padding_y = Math.max(4, Math.min(20, ov.padding_y));
  }
  return out;
}

export function resolvePresetWithEntry(
  builtins: SkinPreset[],
  custom?: CustomSkinEntry,
  presetId?: string
): ResolvedVisualSkin {
  const targetId = custom ? custom.base_id : presetId ?? "porcelain_slate_light";
  const mapped = targetId === "sogou_twilight" ? "obsidian_ink_dark" : targetId;
  const base = builtins.find((s) => s.id === mapped) ?? builtins[0] ?? FALLBACK_SKIN;
  const resolved: ResolvedVisualSkin = {
    ...base,
    id: custom ? custom.id : base.id,
    name: custom ? custom.name : base.name,
  };
  return custom ? applyOverrides(resolved, custom.overrides) : resolved;
}

export function resolveAppearanceSkin(
  ap: AppearanceSettings,
  builtins: SkinPreset[]
): ResolvedVisualSkin {
  const custom = (ap.custom_skins ?? []).find((c) => c.id === ap.theme);
  const targetId = custom ? custom.base_id : ap.theme;
  const mapped = targetId === "sogou_twilight" ? "obsidian_ink_dark" : targetId;
  const basePreset =
    builtins.find((s) => s.id === mapped) ?? builtins[0] ?? FALLBACK_SKIN;
  // Exact same resolution precedence as Rust skins::resolve_skin:
  // preset defaults -> global corner_radius -> custom entry overrides -> working skin_overrides
  const safeRadius = Number.isFinite(ap.corner_radius)
    ? Math.max(0, Math.min(24, ap.corner_radius))
    : basePreset.corner_radius;
  const base: ResolvedVisualSkin = {
    ...basePreset,
    id: custom ? custom.id : basePreset.id,
    name: custom ? custom.name : basePreset.name,
    corner_radius: safeRadius,
  };
  const withCustom = custom ? applyOverrides(base, custom.overrides) : base;
  return applyOverrides(withCustom, ap.skin_overrides);
}

export function panelBackgroundCss(skin: ResolvedVisualSkin): string {
  if (skin.fill_style === "linear") {
    return `linear-gradient(${skin.gradient_angle}deg, ${hexToRgba(skin.panel_bg, skin.panel_opacity)}, ${hexToRgba(skin.panel_bg2, skin.panel_opacity)})`;
  }
  return hexToRgba(skin.panel_bg, skin.panel_opacity);
}

export function panelShadowCss(skin: ResolvedVisualSkin): string {
  const s = Math.max(0, Math.min(1, skin.shadow_strength));
  if (s <= 0.01) return "none";
  return `0 ${Math.round(8 + s * 14)}px ${Math.round(18 + s * 28)}px -6px rgba(10, 18, 36, ${(s * 0.72).toFixed(2)}), 0 2px 6px rgba(10, 18, 36, ${(s * 0.35).toFixed(2)})`;
}

export function hasActiveOverrides(ov?: SkinOverrides): boolean {
  if (!ov) return false;
  return Object.values(ov).some((v) => v !== undefined);
}
