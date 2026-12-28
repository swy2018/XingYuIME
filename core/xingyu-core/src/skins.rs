use crate::settings::AppearanceSettings;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

const PRESETS_JSON: &str = include_str!("../../../shared/skins/presets.json");

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SkinPreset {
    pub id: String,
    pub name: String,
    /// "light" | "dark" | "creative"
    pub category: String,
    /// "light" | "dark"
    pub mode: String,
    pub tagline: String,
    /// "solid" | "linear"
    pub fill_style: String,
    pub panel_bg: String,
    pub panel_bg2: String,
    pub gradient_angle: f32,
    pub panel_border: String,
    pub border_width: f32,
    pub panel_opacity: f32,
    pub shadow_strength: f32,
    pub divider_visible: bool,
    pub divider_color: String,
    pub preedit_text: String,
    pub text_color: String,
    pub label_color: String,
    pub comment_color: String,
    /// "bar" | "pill" | "underline" | "outline" | "block"
    pub highlight_style: String,
    pub hilite_bg: String,
    pub hilite_border: String,
    pub hilite_text: String,
    pub hilite_label: String,
    pub accent_color: String,
    pub pill_bg: String,
    pub pill_border: String,
    pub pill_hover_bg: String,
    pub corner_radius: f32,
    pub highlight_radius: f32,
    pub padding_x: f32,
    pub padding_y: f32,
}

/// Sparse user overrides over any built-in or saved skin preset.
/// Only explicitly customized fields are serialized so syncing stays lean and clean.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SkinOverrides {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill_style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel_bg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel_bg2: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gradient_angle: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel_border: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_width: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel_opacity: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow_strength: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub divider_visible: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub divider_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preedit_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight_style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hilite_bg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hilite_border: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hilite_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hilite_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corner_radius: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight_radius: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub padding_x: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub padding_y: Option<f32>,
}

impl SkinOverrides {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// User-authored saved skin based on any built-in preset + sparse overrides.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CustomSkinEntry {
    pub id: String,
    pub name: String,
    pub base_id: String,
    pub overrides: SkinOverrides,
}

impl Default for CustomSkinEntry {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: "我的自定义皮肤".into(),
            base_id: "porcelain_slate_light".into(),
            overrides: SkinOverrides::default(),
        }
    }
}

/// Single-source-of-truth resolved visual contract consumed identically by
/// Tauri Studio CSS, Windows Direct2D CandidateWindow, Android, macOS, and iOS.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ResolvedSkin {
    pub skin_id: String,
    pub name: String,
    pub mode: String,
    pub orientation: String,
    pub font_family: String,
    pub english_font_family: String,
    pub font_size: f32,
    pub font_weight: u16,
    pub font_contrast: f32,
    pub label_same_size: bool,
    pub label_spacing: f32,
    pub candidate_spacing: f32,
    pub hover_toolbar_enabled: bool,
    pub hover_delay_ms: u32,
    pub show_comment_badges: bool,
    pub fill_style: String,
    pub panel_bg: String,
    pub panel_bg2: String,
    pub gradient_angle: f32,
    pub panel_border: String,
    pub border_width: f32,
    pub panel_opacity: f32,
    pub shadow_strength: f32,
    pub divider_visible: bool,
    pub divider_color: String,
    pub preedit_text: String,
    pub text_color: String,
    pub label_color: String,
    pub comment_color: String,
    pub highlight_style: String,
    pub hilite_bg: String,
    pub hilite_border: String,
    pub hilite_text: String,
    pub hilite_label: String,
    pub accent_color: String,
    pub pill_bg: String,
    pub pill_border: String,
    pub pill_hover_bg: String,
    pub corner_radius: f32,
    pub highlight_radius: f32,
    pub padding_x: f32,
    pub padding_y: f32,
}

pub fn builtin_skins() -> &'static [SkinPreset] {
    static CACHE: OnceLock<Vec<SkinPreset>> = OnceLock::new();
    CACHE.get_or_init(|| {
        serde_json::from_str::<Vec<SkinPreset>>(PRESETS_JSON)
            .expect("embedded shared/skins/presets.json must be valid JSON")
    })
}

pub fn find_builtin_skin(id: &str) -> &'static SkinPreset {
    let legacy_mapped = match id {
        "sogou_twilight" => "obsidian_ink_dark",
        other => other,
    };
    let all = builtin_skins();
    all.iter()
        .find(|s| s.id == legacy_mapped)
        .unwrap_or(&all[0])
}

fn valid_hex_color(s: &str) -> Option<String> {
    let t = s.trim();
    if t.starts_with('#') && (t.len() == 7 || t.len() == 9) && t[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(t.to_ascii_uppercase())
    } else {
        None
    }
}

fn clamp_finite(v: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        fallback
    }
}

fn sanitize_fill_style(s: &str) -> Option<String> {
    match s {
        "solid" | "linear" => Some(s.into()),
        _ => None,
    }
}

fn sanitize_highlight_style(s: &str) -> Option<String> {
    match s {
        "bar" | "pill" | "underline" | "outline" | "block" => Some(s.into()),
        _ => None,
    }
}

fn apply_overrides(out: &mut ResolvedSkin, ov: &SkinOverrides) {
    if let Some(v) = ov.fill_style.as_deref().and_then(sanitize_fill_style) {
        out.fill_style = v;
    }
    if let Some(v) = ov.panel_bg.as_deref().and_then(valid_hex_color) {
        out.panel_bg = v;
    }
    if let Some(v) = ov.panel_bg2.as_deref().and_then(valid_hex_color) {
        out.panel_bg2 = v;
    }
    if let Some(v) = ov.gradient_angle {
        if v.is_finite() {
            out.gradient_angle = v.rem_euclid(360.0);
        }
    }
    if let Some(v) = ov.panel_border.as_deref().and_then(valid_hex_color) {
        out.panel_border = v;
    }
    if let Some(v) = ov.border_width {
        if v.is_finite() {
            out.border_width = v.clamp(0.0, 3.0);
        }
    }
    if let Some(v) = ov.panel_opacity {
        if v.is_finite() {
            out.panel_opacity = v.clamp(0.55, 1.0);
        }
    }
    if let Some(v) = ov.shadow_strength {
        if v.is_finite() {
            out.shadow_strength = v.clamp(0.0, 1.0);
        }
    }
    if let Some(v) = ov.divider_visible {
        out.divider_visible = v;
    }
    if let Some(v) = ov.divider_color.as_deref().and_then(valid_hex_color) {
        out.divider_color = v;
    }
    if let Some(v) = ov.preedit_text.as_deref().and_then(valid_hex_color) {
        out.preedit_text = v;
    }
    if let Some(v) = ov.text_color.as_deref().and_then(valid_hex_color) {
        out.text_color = v;
    }
    if let Some(v) = ov.label_color.as_deref().and_then(valid_hex_color) {
        out.label_color = v;
    }
    if let Some(v) = ov.comment_color.as_deref().and_then(valid_hex_color) {
        out.comment_color = v;
    }
    if let Some(v) = ov
        .highlight_style
        .as_deref()
        .and_then(sanitize_highlight_style)
    {
        out.highlight_style = v;
    }
    if let Some(v) = ov.hilite_bg.as_deref().and_then(valid_hex_color) {
        out.hilite_bg = v;
    }
    if let Some(v) = ov.hilite_border.as_deref().and_then(valid_hex_color) {
        out.hilite_border = v;
    }
    if let Some(v) = ov.hilite_text.as_deref().and_then(valid_hex_color) {
        out.hilite_text = v;
    }
    if let Some(v) = ov.hilite_label.as_deref().and_then(valid_hex_color) {
        out.hilite_label = v;
    }
    if let Some(v) = ov.accent_color.as_deref().and_then(valid_hex_color) {
        out.accent_color = v;
    }
    if let Some(v) = ov.corner_radius {
        if v.is_finite() {
            out.corner_radius = v.clamp(0.0, 24.0);
        }
    }
    if let Some(v) = ov.highlight_radius {
        if v.is_finite() {
            out.highlight_radius = v.clamp(0.0, 16.0);
        }
    }
    if let Some(v) = ov.padding_x {
        if v.is_finite() {
            out.padding_x = v.clamp(6.0, 26.0);
        }
    }
    if let Some(v) = ov.padding_y {
        if v.is_finite() {
            out.padding_y = v.clamp(4.0, 20.0);
        }
    }
}

fn apply_layout_only_overrides(out: &mut ResolvedSkin, ov: &SkinOverrides) {
    if let Some(v) = ov.border_width {
        if v.is_finite() {
            out.border_width = v.clamp(0.0, 3.0);
        }
    }
    if let Some(v) = ov.panel_opacity {
        if v.is_finite() {
            out.panel_opacity = v.clamp(0.55, 1.0);
        }
    }
    if let Some(v) = ov.shadow_strength {
        if v.is_finite() {
            out.shadow_strength = v.clamp(0.0, 1.0);
        }
    }
    if let Some(v) = ov.divider_visible {
        out.divider_visible = v;
    }
    if let Some(v) = ov
        .highlight_style
        .as_deref()
        .and_then(sanitize_highlight_style)
    {
        out.highlight_style = v;
    }
    if let Some(v) = ov.corner_radius {
        if v.is_finite() {
            out.corner_radius = v.clamp(0.0, 24.0);
        }
    }
    if let Some(v) = ov.highlight_radius {
        if v.is_finite() {
            out.highlight_radius = v.clamp(0.0, 16.0);
        }
    }
    if let Some(v) = ov.padding_x {
        if v.is_finite() {
            out.padding_x = v.clamp(6.0, 26.0);
        }
    }
    if let Some(v) = ov.padding_y {
        if v.is_finite() {
            out.padding_y = v.clamp(4.0, 20.0);
        }
    }
}

pub fn resolve_skin(ap: &AppearanceSettings) -> ResolvedSkin {
    resolve_skin_for_mode(ap, false)
}

pub fn resolve_skin_for_mode(ap: &AppearanceSettings, system_is_dark: bool) -> ResolvedSkin {
    let pick_entry = |id: &str| {
        let custom = ap.custom_skins.iter().find(|c| c.id == id);
        let base = match custom {
            Some(c) => find_builtin_skin(&c.base_id),
            None => find_builtin_skin(id),
        };
        (custom, base)
    };
    let (mut custom_entry, mut base) = pick_entry(&ap.theme);
    let mut switched_to_dark = false;
    if ap.follow_system_theme && system_is_dark && base.mode == "light" && !ap.dark_theme.is_empty() {
        (custom_entry, base) = pick_entry(&ap.dark_theme);
        switched_to_dark = true;
    }

    let mut out = ResolvedSkin {
        skin_id: custom_entry
            .map(|c| c.id.clone())
            .unwrap_or_else(|| base.id.clone()),
        name: custom_entry
            .map(|c| c.name.clone())
            .unwrap_or_else(|| base.name.clone()),
        mode: base.mode.clone(),
        orientation: if ap.orientation == "vertical" {
            "vertical".into()
        } else {
            "horizontal".into()
        },
        font_family: if ap.font_family.trim().is_empty() {
            "DengXian".into()
        } else {
            ap.font_family.clone()
        },
        english_font_family: if ap.english_font_family.trim().is_empty() {
            "DengXian".into()
        } else {
            ap.english_font_family.clone()
        },
        font_size: clamp_finite(ap.font_size, 10.0, 24.0, 13.5),
        font_weight: ap.font_weight.clamp(100, 900),
        font_contrast: clamp_finite(ap.font_contrast, 0.5, 2.5, 1.45),
        label_same_size: ap.label_same_size,
        label_spacing: clamp_finite(ap.label_spacing, 0.0, 12.0, 2.0),
        candidate_spacing: clamp_finite(ap.candidate_spacing, 4.0, 32.0, 14.0),
        hover_toolbar_enabled: ap.hover_toolbar_enabled,
        hover_delay_ms: ap.hover_delay_ms.clamp(40, 800),
        show_comment_badges: ap.show_comment_badges,
        fill_style: sanitize_fill_style(&base.fill_style).unwrap_or_else(|| "solid".into()),
        panel_bg: base.panel_bg.clone(),
        panel_bg2: base.panel_bg2.clone(),
        gradient_angle: if base.gradient_angle.is_finite() {
            base.gradient_angle.rem_euclid(360.0)
        } else {
            135.0
        },
        panel_border: base.panel_border.clone(),
        border_width: clamp_finite(base.border_width, 0.0, 3.0, 1.0),
        panel_opacity: clamp_finite(base.panel_opacity, 0.55, 1.0, 0.98),
        shadow_strength: clamp_finite(base.shadow_strength, 0.0, 1.0, 0.16),
        divider_visible: base.divider_visible,
        divider_color: base.divider_color.clone(),
        preedit_text: base.preedit_text.clone(),
        text_color: base.text_color.clone(),
        label_color: base.label_color.clone(),
        comment_color: base.comment_color.clone(),
        highlight_style: sanitize_highlight_style(&base.highlight_style)
            .unwrap_or_else(|| "bar".into()),
        hilite_bg: base.hilite_bg.clone(),
        hilite_border: base.hilite_border.clone(),
        hilite_text: base.hilite_text.clone(),
        hilite_label: base.hilite_label.clone(),
        accent_color: base.accent_color.clone(),
        pill_bg: base.pill_bg.clone(),
        pill_border: base.pill_border.clone(),
        pill_hover_bg: base.pill_hover_bg.clone(),
        corner_radius: clamp_finite(ap.corner_radius, 0.0, 24.0, base.corner_radius),
        highlight_radius: clamp_finite(base.highlight_radius, 0.0, 16.0, 7.0),
        padding_x: clamp_finite(base.padding_x, 6.0, 26.0, 12.0),
        padding_y: clamp_finite(base.padding_y, 4.0, 20.0, 9.0),
    };

    if let Some(c) = custom_entry {
        apply_overrides(&mut out, &c.overrides);
    }
    // SKIN01: When auto-switched to dark_theme, do NOT overlay light-theme workspace color overrides onto dark text!
    if switched_to_dark {
        apply_layout_only_overrides(&mut out, &ap.skin_overrides);
    } else {
        apply_overrides(&mut out, &ap.skin_overrides);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_all_13_builtin_skins_with_valid_hex_colors() {
        let skins = builtin_skins();
        assert_eq!(skins.len(), 13);
        for s in skins {
            assert!(valid_hex_color(&s.panel_bg).is_some(), "bad panel_bg in {}", s.id);
            assert!(valid_hex_color(&s.panel_bg2).is_some(), "bad panel_bg2 in {}", s.id);
            assert!(valid_hex_color(&s.text_color).is_some(), "bad text_color in {}", s.id);
            assert!(valid_hex_color(&s.hilite_bg).is_some(), "bad hilite_bg in {}", s.id);
            assert!(valid_hex_color(&s.accent_color).is_some(), "bad accent_color in {}", s.id);
        }
    }

    #[test]
    fn resolves_custom_skin_and_clamps_invalid_overrides() {
        let mut ap = AppearanceSettings::default();
        ap.theme = "custom_demo".into();
        ap.custom_skins.push(CustomSkinEntry {
            id: "custom_demo".into(),
            name: "测试定制".into(),
            base_id: "sakura_blossom".into(),
            overrides: SkinOverrides {
                accent_color: Some("#00aaff".into()),
                highlight_style: Some("underline".into()),
                panel_opacity: Some(2.5), // must clamp to 1.0
                panel_bg: Some("not-a-color".into()), // must keep base
                ..Default::default()
            },
        });
        ap.skin_overrides.border_width = Some(2.2);

        let r = resolve_skin(&ap);
        assert_eq!(r.name, "测试定制");
        assert_eq!(r.accent_color, "#00AAFF");
        assert_eq!(r.highlight_style, "underline");
        assert!((r.panel_opacity - 1.0).abs() < 1e-5);
        assert_eq!(r.panel_bg, "#FFF8FB");
        assert!((r.border_width - 2.2).abs() < 1e-5);
    }

    #[test]
    fn guards_nan_floats_and_preserves_base_on_invalid_enums() {
        let mut ap = AppearanceSettings::default();
        ap.theme = "sakura_blossom".into();
        ap.font_size = f32::NAN;
        ap.corner_radius = f32::INFINITY;
        ap.skin_overrides.fill_style = Some("bogus".into());
        ap.skin_overrides.highlight_style = Some("unknown".into());
        let r = resolve_skin(&ap);
        assert!(r.font_size.is_finite());
        assert!(r.corner_radius.is_finite());
        assert_eq!(r.fill_style, "linear");
        assert_eq!(r.highlight_style, "pill");
    }
}
