use crate::skins::{CustomSkinEntry, SkinOverrides};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FuzzyPinyinSettings {
    pub enabled: bool,
    pub z_zh: bool,
    pub c_ch: bool,
    pub s_sh: bool,
    pub l_n: bool,
    pub f_h: bool,
    pub r_l: bool,
    pub an_ang: bool,
    pub en_eng: bool,
    pub in_ing: bool,
    pub ian_iang: bool,
    pub uan_uang: bool,
}

impl Default for FuzzyPinyinSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            z_zh: false,
            c_ch: false,
            s_sh: false,
            l_n: false,
            f_h: false,
            r_l: false,
            an_ang: false,
            en_eng: false,
            in_ing: false,
            ian_iang: false,
            uan_uang: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct InputSettings {
    pub schema_id: String,
    /// "quanpin" (default) | "shuangpin"
    pub input_mode: String,
    /// "xiaohe" | "ziranma" | "sogou" | "ms" | "abc" | "ziguang" | "pyjj" | "gb"
    pub shuangpin_scheme: String,
    pub initial_chinese: bool,
    pub full_shape_default: bool,
    pub page_size: u8,
    pub xiaohe_aux_enabled: bool,
    pub chaifen_default_on: bool,
    /// Quanpin super-jianpin (e.g. rwkk -> 让我看看, zg -> 中国), enabled by default in Quanpin
    pub super_jianpin: bool,
    /// Shuangpin last-syllable initial abbreviation (e.g. bir -> 比如)
    pub last_initial_enabled: bool,
    pub partial_commit_brackets: bool,
    pub emoji_enabled: bool,
    pub kaomoji_shortcut_only: bool,
    pub full_pinyin_preedit: bool,
    pub ascii_punct_default: bool,
    pub learn_freq: bool,
    pub learn_new_word: bool,
    pub pinyin_correction: bool,
    pub symbol_pair_completion: bool,
    pub smart_punct_after_number: bool,
    pub url_email_completion: bool,
    pub brand_case_autocorrect: bool,
    /// Mobile Chinese keyboard layout: "qwerty" (26-key, default) | "t9" (9-key)
    pub mobile_layout: String,
    /// Mobile keyboard height scale: "compact" | "normal" (default) | "tall"
    pub keyboard_height: String,
    /// Mobile one-handed mode: "off" (default) | "left" | "right"
    pub one_handed_mode: String,
    /// Mobile key press haptic feedback
    pub haptic_feedback: bool,
    /// Mobile key press enlarged popup preview bubble
    pub key_popup_preview: bool,
    /// Mobile English sentence-start auto capitalization (iOS / Gboard standard)
    pub auto_capitalize: bool,
    /// Mobile English double-space period shortcut (iOS / Gboard standard)
    pub double_space_period: bool,
    /// Contextual next-word prediction bar after committing a word
    pub next_word_prediction: bool,
    pub fuzzy: FuzzyPinyinSettings,
}

impl Default for InputSettings {
    fn default() -> Self {
        Self {
            schema_id: "wanxiang_pro".to_string(),
            input_mode: "quanpin".to_string(),
            shuangpin_scheme: "xiaohe".to_string(),
            initial_chinese: true,
            full_shape_default: false,
            page_size: 9,
            xiaohe_aux_enabled: false,
            chaifen_default_on: false,
            super_jianpin: true,
            last_initial_enabled: true,
            partial_commit_brackets: true,
            emoji_enabled: true,
            kaomoji_shortcut_only: true,
            // Mobile keyboards have narrow preedit bars, so default expanded full-pinyin bracket OFF on Android/iOS
            full_pinyin_preedit: !cfg!(any(target_os = "android", target_os = "ios")),
            ascii_punct_default: false,
            learn_freq: true,
            learn_new_word: true,
            pinyin_correction: false,
            symbol_pair_completion: false,
            smart_punct_after_number: true,
            url_email_completion: true,
            brand_case_autocorrect: true,
            mobile_layout: "qwerty".to_string(),
            keyboard_height: "normal".to_string(),
            one_handed_mode: "off".to_string(),
            haptic_feedback: true,
            key_popup_preview: true,
            auto_capitalize: true,
            double_space_period: true,
            next_word_prediction: true,
            fuzzy: FuzzyPinyinSettings::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FloatingBarSettings {
    pub show_floating_bar: bool,
    pub auto_hide_edge: bool,
    pub show_taskbar_mode_icon: bool,
    pub show_cn_en_btn: bool,
    pub show_trad_ja_btn: bool,
    pub show_punct_btn: bool,
    pub show_shape_btn: bool,
    pub show_ai_badge_btn: bool,
    pub show_symbol_btn: bool,
    pub show_settings_btn: bool,
}

impl Default for FloatingBarSettings {
    fn default() -> Self {
        Self {
            show_floating_bar: true,
            auto_hide_edge: false,
            show_taskbar_mode_icon: true,
            show_cn_en_btn: true,
            show_trad_ja_btn: true,
            show_punct_btn: true,
            show_shape_btn: true,
            show_ai_badge_btn: true,
            show_symbol_btn: true,
            show_settings_btn: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppearanceSettings {
    pub theme: String,
    pub dark_theme: String,
    pub follow_system_theme: bool,
    /// "horizontal" | "vertical"
    pub orientation: String,
    pub cursor_follow: bool,
    pub font_family: String,
    pub english_font_family: String,
    pub override_skin_font: bool,
    pub font_size: f32,
    pub font_weight: u16,
    /// DirectWrite contrast boost (1.0 = default, 1.35-1.6 = crisp fuller strokes on light bg)
    pub font_contrast: f32,
    pub label_same_size: bool,
    pub label_spacing: f32,
    pub candidate_spacing: f32,
    pub corner_radius: f32,
    pub hover_toolbar_enabled: bool,
    pub hover_delay_ms: u32,
    pub acrylic_backdrop: bool,
    pub show_comment_badges: bool,
    pub floating_bar: FloatingBarSettings,
    pub skin_overrides: SkinOverrides,
    pub custom_skins: Vec<CustomSkinEntry>,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            theme: "porcelain_slate_light".to_string(),
            dark_theme: "porcelain_slate_dark".to_string(),
            follow_system_theme: true,
            orientation: "horizontal".to_string(),
            cursor_follow: true,
            font_family: "system".to_string(),
            english_font_family: "system".to_string(),
            override_skin_font: true,
            font_size: 13.5,
            font_weight: 400,
            font_contrast: 1.45,
            label_same_size: true,
            label_spacing: 2.0,
            candidate_spacing: 14.0,
            corner_radius: 10.0,
            hover_toolbar_enabled: true,
            hover_delay_ms: 140,
            acrylic_backdrop: false,
            show_comment_badges: false,
            floating_bar: FloatingBarSettings::default(),
            skin_overrides: SkinOverrides::default(),
            custom_skins: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AiSettings {
    pub enabled: bool,
    pub trigger_mode: String,
    pub endpoint_url: String,
    pub api_token: String,
    pub timeout_ms: u64,
    pub model_label: String,
    /// Optional model identifier sent to OpenAI-compatible (`/chat/completions`) or Ollama (`/api/generate`) endpoints
    pub model_name: String,
    /// Opt-in privacy-bounded local rolling context (max 60 chars in current non-sensitive field, never persisted)
    pub send_context: bool,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            // A05: Default OFF (opt-in) to match PRIVACY.md zero-network-by-default guarantee
            enabled: false,
            trigger_mode: "on_demand_tab".to_string(),
            endpoint_url: String::new(),
            api_token: String::new(),
            timeout_ms: 8000,
            model_label: "UnimeType 0.8B".to_string(),
            model_name: String::new(),
            send_context: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HotkeySettings {
    /// "shift" | "lshift" | "rshift" | "ctrl" | "none"
    pub cn_en_switch: String,
    pub shift_commit_ascii: bool,
    /// "commit_raw" | "clear"
    pub enter_key_behavior: String,
    /// "none" | "semicolon_quote" | "ctrl_lr" | "shift_lr"
    pub second_third_cand_key: String,
    pub page_comma_period: bool,
    pub page_minus_equal: bool,
    pub page_brackets: bool,
    pub page_mouse_wheel: bool,
    pub toggle_tw: String,
    pub toggle_ja: String,
    pub accent_picker: String,
    pub candidate_menu: String,
    pub kaomoji: String,
    pub toggle_chaifen: String,
    pub ai_trigger: String,
    pub toggle_name_mode: String,
    pub toggle_radical: String,
}

impl Default for HotkeySettings {
    fn default() -> Self {
        Self {
            cn_en_switch: "shift".to_string(),
            shift_commit_ascii: true,
            enter_key_behavior: "commit_raw".to_string(),
            second_third_cand_key: "none".to_string(),
            page_comma_period: false,
            page_minus_equal: true,
            page_brackets: false,
            page_mouse_wheel: true,
            toggle_tw: "Ctrl+Shift+F".to_string(),
            toggle_ja: "Ctrl+Shift+J".to_string(),
            accent_picker: "Ctrl+Shift+'".to_string(),
            candidate_menu: "F2".to_string(),
            kaomoji: "Ctrl+Shift+E".to_string(),
            toggle_chaifen: "Ctrl+C".to_string(),
            ai_trigger: "Tab".to_string(),
            toggle_name_mode: "Ctrl+Shift+R".to_string(),
            toggle_radical: "Shift+U".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyScope {
    /// Active globally whenever XingYu IME is focused (requires Ctrl/Alt or F1-F12)
    Global,
    /// Active only during composition (allows Tab, F1-F12, or Ctrl/Alt combos)
    ComposingOnly,
    /// Active only when idle in Chinese mode (allows Shift+<letter>, F1-F12, or Ctrl/Alt combos)
    IdleChineseOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedHotkey {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// Canonical X11/IBus keycode (lowercase letter, unshifted ASCII punct, 0x20 Space, 0xFF09 Tab, 0xFFBE..=0xFFC9 F1..F12)
    pub keycode: i32,
    /// Windows Virtual-Key code
    pub win_vk: u16,
}

/// Normalize an incoming X11/IBus keycode to its unshifted, lowercase base key for hotkey matching.
pub fn normalize_hotkey_keycode(keycode: i32) -> i32 {
    if (b'A' as i32..=b'Z' as i32).contains(&keycode) {
        return keycode + 32;
    }
    match keycode {
        0x22 => 0x27, // '"' -> '\''
        0x3A => 0x3B, // ':' -> ';'
        0x3C => 0x2C, // '<' -> ','
        0x3E => 0x2E, // '>' -> '.'
        0x3F => 0x2F, // '?' -> '/'
        0x5F => 0x2D, // '_' -> '-'
        0x2B => 0x3D, // '+' -> '='
        0x7B => 0x5B, // '{' -> '['
        0x7D => 0x5D, // '}' -> ']'
        0x7C => 0x5C, // '|' -> '\\'
        0x7E => 0x60, // '~' -> '`'
        0x21 => b'1' as i32,
        0x40 => b'2' as i32,
        0x23 => b'3' as i32,
        0x24 => b'4' as i32,
        0x25 => b'5' as i32,
        0x5E => b'6' as i32,
        0x26 => b'7' as i32,
        0x2A => b'8' as i32,
        0x28 => b'9' as i32,
        0x29 => b'0' as i32,
        _ => keycode,
    }
}

impl ParsedHotkey {
    pub fn parse_scoped(spec: &str, scope: HotkeyScope) -> Option<Self> {
        let trimmed = spec.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("none")
            || trimmed.eq_ignore_ascii_case("off")
            || trimmed.eq_ignore_ascii_case("disabled")
        {
            return None;
        }
        // Handle literal '+' key at end (e.g. "Ctrl++", "Ctrl+Shift++")
        let mut tokens: Vec<&str> = Vec::new();
        let mut work = trimmed;
        let mut trailing_plus = false;
        if work == "+" {
            trailing_plus = true;
            work = "";
        } else if let Some(prefix) = work.strip_suffix("++") {
            trailing_plus = true;
            work = prefix;
        }
        if !work.is_empty() {
            for part in work.split('+') {
                let p = part.trim();
                if p.is_empty() {
                    return None;
                }
                tokens.push(p);
            }
        }
        if trailing_plus {
            tokens.push("+");
        }
        if tokens.is_empty() {
            return None;
        }

        let mut ctrl = false;
        let mut shift = false;
        let mut alt = false;
        let mut key_token: Option<&str> = None;

        for tok in tokens {
            let low = tok.to_ascii_lowercase();
            match low.as_str() {
                "ctrl" | "control" | "⌃" => ctrl = true,
                "shift" | "⇧" => shift = true,
                "alt" | "option" | "opt" | "⌥" => alt = true,
                "cmd" | "command" | "meta" | "win" | "super" | "⌘" => return None,
                _ => {
                    if key_token.is_some() {
                        return None;
                    }
                    key_token = Some(tok);
                }
            }
        }

        let key_str = key_token?;
        let key_low = key_str.to_ascii_lowercase();
        let (keycode, win_vk): (i32, u16) = match key_low.as_str() {
            "tab" => (0xFF09, 0x09),
            "space" => (0x20, 0x20),
            "'" | "\"" | "quote" | "apostrophe" => (b'\'' as i32, 0xDE),
            ";" | ":" | "semicolon" => (b';' as i32, 0xBA),
            "," | "<" | "comma" => (b',' as i32, 0xBC),
            "." | ">" | "period" => (b'.' as i32, 0xBE),
            "/" | "?" | "slash" => (b'/' as i32, 0xBF),
            "-" | "_" | "minus" => (b'-' as i32, 0xBD),
            "=" | "+" | "equal" | "plus" => (b'=' as i32, 0xBB),
            "[" | "{" | "bracketleft" => (b'[' as i32, 0xDB),
            "]" | "}" | "bracketright" => (b']' as i32, 0xDD),
            "\\" | "|" | "backslash" => (b'\\' as i32, 0xDC),
            "`" | "~" | "backquote" | "grave" => (b'`' as i32, 0xC0),
            _ if key_low.starts_with('f') && key_low.len() >= 2 && key_low.len() <= 3 => {
                let n: u16 = key_low[1..].parse().ok()?;
                if !(1..=12).contains(&n) {
                    return None;
                }
                (0xFFBE + (n as i32 - 1), 0x70 + (n - 1))
            }
            _ if key_str.len() == 1 => {
                let b = key_str.as_bytes()[0];
                if b.is_ascii_alphabetic() {
                    (b.to_ascii_lowercase() as i32, b.to_ascii_uppercase() as u16)
                } else if b.is_ascii_digit() {
                    (b as i32, b as u16)
                } else {
                    return None;
                }
            }
            _ => return None,
        };

        // Block OS-reserved system combos (Alt+Tab, Alt+F4)
        if alt && !ctrl && !shift && (keycode == 0xFF09 || keycode == 0xFFC1) {
            return None;
        }

        let is_fn = (0xFFBE..=0xFFC9).contains(&keycode);
        let is_alpha = (b'a' as i32..=b'z' as i32).contains(&keycode);
        let has_ctrl_or_alt = ctrl || alt;

        let allowed = match scope {
            HotkeyScope::Global => has_ctrl_or_alt || is_fn,
            HotkeyScope::ComposingOnly => has_ctrl_or_alt || is_fn || keycode == 0xFF09,
            HotkeyScope::IdleChineseOnly => {
                has_ctrl_or_alt || is_fn || (shift && !ctrl && !alt && is_alpha)
            }
        };
        if !allowed {
            return None;
        }

        Some(Self {
            ctrl,
            shift,
            alt,
            keycode,
            win_vk,
        })
    }

    pub fn is_plain_shift_alpha(&self) -> bool {
        !self.ctrl && !self.alt && self.shift && (b'a' as i32..=b'z' as i32).contains(&self.keycode)
    }

    pub fn matches_key(&self, keycode: i32, mask: i32) -> bool {
        if (mask & (1 << 30)) != 0 {
            return false;
        }
        let shift = (mask & (1 << 0)) != 0;
        let ctrl = (mask & (1 << 2)) != 0;
        let alt = (mask & (1 << 3)) != 0;
        if ctrl != self.ctrl || shift != self.shift || alt != self.alt {
            return false;
        }
        normalize_hotkey_keycode(keycode) == self.keycode
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CustomPhraseEntry {
    pub abbr: String,
    pub rank: u8,
    pub text: String,
    pub enabled: bool,
}

impl Default for CustomPhraseEntry {
    fn default() -> Self {
        Self {
            abbr: String::new(),
            rank: 1,
            text: String::new(),
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DictSettings {
    /// Hours between automatic dictionary updates (0 = manual only)
    pub auto_update_hours: u32,
    pub use_extended_dicts: bool,
    pub custom_phrases: Vec<CustomPhraseEntry>,
    /// User-selected optional Wanxiang specialty dictionaries (allowlisted IDs: huaxue, yixue, yaopin, wuzhong, shici, fangyan, taifeng)
    pub enabled_extra_dicts: Vec<String>,
}

impl Default for DictSettings {
    fn default() -> Self {
        Self {
            auto_update_hours: 8,
            use_extended_dicts: true,
            custom_phrases: vec![
                CustomPhraseEntry { abbr: "rq".into(), rank: 2, text: "$year-$month-$day".into(), enabled: true },
                CustomPhraseEntry { abbr: "sj".into(), rank: 2, text: "$hour:$minute".into(), enabled: true },
                CustomPhraseEntry { abbr: "aerfa".into(), rank: 2, text: "α".into(), enabled: true },
                CustomPhraseEntry { abbr: "qiuhe".into(), rank: 2, text: "∑".into(), enabled: true },
                CustomPhraseEntry { abbr: "sanjiao".into(), rank: 2, text: "△".into(), enabled: true },
                CustomPhraseEntry { abbr: "dui".into(), rank: 2, text: "✅".into(), enabled: true },
            ],
            enabled_extra_dicts: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppCompatSettings {
    /// Automatically enable DirectX / fullscreen game UI-Less + non-inline compatibility for all games
    pub auto_game_compat: bool,
    /// Remember independent CN/EN state per foreground app window
    pub per_app_state_memory: bool,
    pub non_inline_apps: Vec<String>,
    pub english_default_apps: Vec<String>,
}

impl Default for AppCompatSettings {
    fn default() -> Self {
        Self {
            auto_game_compat: true,
            per_app_state_memory: true,
            non_inline_apps: Vec::new(),
            english_default_apps: vec![
                "cmd.exe".into(),
                "pwsh.exe".into(),
                "powershell.exe".into(),
                "wt.exe".into(),
                "windowsterminal.exe".into(),
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AdvancedSettings {
    pub block_image_stickers: bool,
    pub local_typing_stats: bool,
    pub clipboard_quick_paste: bool,
    pub start_on_boot: bool,
}

impl Default for AdvancedSettings {
    fn default() -> Self {
        Self {
            block_image_stickers: true,
            local_typing_stats: true,
            clipboard_quick_paste: true,
            start_on_boot: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SyncSettings {
    pub server_url: String,
    pub auto_sync_minutes: u32,
    pub sync_settings: bool,
    pub sync_prefs: bool,
    pub sync_userdb: bool,
    /// NEW-PRIV02: Explicit opt-in required to allow cleartext HTTP on private LAN (RFC1918/.local) sync nodes.
    pub allow_lan_http: bool,
}

impl Default for SyncSettings {
    fn default() -> Self {
        Self {
            server_url: String::new(),
            auto_sync_minutes: 15,
            sync_settings: true,
            sync_prefs: true,
            sync_userdb: true,
            allow_lan_http: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct XingYuSettings {
    pub schema_version: u32,
    pub updated_at_ms: i64,
    pub input: InputSettings,
    pub appearance: AppearanceSettings,
    pub ai: AiSettings,
    pub hotkeys: HotkeySettings,
    pub dict: DictSettings,
    pub app_compat: AppCompatSettings,
    pub advanced: AdvancedSettings,
    pub sync: SyncSettings,
}

impl Default for XingYuSettings {
    fn default() -> Self {
        Self {
            schema_version: 2,
            updated_at_ms: 0,
            input: InputSettings::default(),
            appearance: AppearanceSettings::default(),
            ai: AiSettings::default(),
            hotkeys: HotkeySettings::default(),
            dict: DictSettings::default(),
            app_compat: AppCompatSettings::default(),
            advanced: AdvancedSettings::default(),
            sync: SyncSettings::default(),
        }
    }
}

impl XingYuSettings {
    pub fn load_or_default(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(raw) => match serde_json::from_str(&raw) {
                Ok(parsed) => parsed,
                Err(_) => {
                    backup_corrupt_file(path);
                    Self::default()
                }
            },
            Err(_) => Self::default(),
        }
    }

    pub fn save_atomic(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let data = serde_json::to_vec_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        atomic_write_bytes(path, &data)
    }

    /// LWW merge: adopts remote settings if remote timestamp is strictly newer.
    /// SYNC01 / NEW-PRIV01 / NEW-PRIV04: Strictly preserves per-device AI opt-in/endpoint/token,
    /// per-device sync consent/node settings, per-device app_compat process lists, and local custom phrases
    /// when `sync_prefs` is disabled.
    pub fn merge_remote(&mut self, remote: &XingYuSettings) -> bool {
        if remote.updated_at_ms > self.updated_at_ms {
            let local_ai_enabled = self.ai.enabled;
            let local_ai_endpoint = self.ai.endpoint_url.clone();
            let local_ai_token = self.ai.api_token.clone();
            let local_ai_model = self.ai.model_name.clone();
            let local_ai_send_ctx = self.ai.send_context;
            let local_sync = self.sync.clone();
            let local_app_compat = self.app_compat.clone();
            let local_custom_phrases = self.dict.custom_phrases.clone();
            *self = remote.clone();
            self.ai.enabled = local_ai_enabled;
            self.ai.endpoint_url = local_ai_endpoint;
            self.ai.api_token = local_ai_token;
            self.ai.model_name = local_ai_model;
            self.ai.send_context = local_ai_send_ctx;
            self.sync = local_sync;
            self.app_compat = local_app_compat;
            if !self.sync.sync_prefs {
                self.dict.custom_phrases = local_custom_phrases;
            }
            true
        } else {
            false
        }
    }
}

pub fn backup_corrupt_file(path: &Path) {
    if path.exists() {
        let mut os = path.as_os_str().to_os_string();
        os.push(".corrupt");
        let dst = Path::new(&os);
        if fs::copy(path, dst).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(dst, fs::Permissions::from_mode(0o600));
            }
        }
    }
}

#[cfg(windows)]
fn replace_file_atomic(tmp: &Path, target: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    unsafe extern "system" {
        fn MoveFileExW(lp_existing: *const u16, lp_new: *const u16, dw_flags: u32) -> i32;
    }
    let src: Vec<u16> = tmp.as_os_str().encode_wide().chain(Some(0)).collect();
    let dst: Vec<u16> = target.as_os_str().encode_wide().chain(Some(0)).collect();
    let ok = unsafe {
        MoveFileExW(
            src.as_ptr(),
            dst.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
fn replace_file_atomic(tmp: &Path, target: &Path) -> std::io::Result<()> {
    fs::rename(tmp, target)
}

/// BAR02 / BAR03-E / MIG01: Kernel-enforced cross-process advisory file lock (`LockFileEx` on Windows,
/// `flock` on Unix) via `std::fs::File::try_lock()`. Never stolen by wall-clock timeouts, never unlinked
/// while another holder owns it, and automatically released by the OS on drop or crash!
pub fn with_file_lock<T, F>(data_dir: &Path, lock_filename: &str, f: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String>,
{
    fs::create_dir_all(data_dir).map_err(|e| format!("创建数据目录失败: {e}"))?;
    let lock_path = data_dir.join(lock_filename);
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .open(&lock_path)
        .map_err(|e| format!("打开跨进程锁文件 {} 失败: {e}", lock_path.display()))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) => {
                if std::time::Instant::now() >= deadline {
                    return Err(format!("等待跨进程写锁 {lock_filename} 超时"));
                }
                std::thread::sleep(std::time::Duration::from_millis(12));
            }
            Err(std::fs::TryLockError::Error(e)) => {
                return Err(format!("获取跨进程写锁 {lock_filename} 失败: {e}"));
            }
        }
    }
    let _guard = file;
    f()
}

/// BAR02 / BAR03-E: Cross-process OS file lock guarding read-modify-write updates to `settings.json`
/// across XingYuServer, XingYuStudio, FFI updates, sync, and extra-dict operations.
pub fn with_settings_lock<T, F>(data_dir: &Path, f: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String>,
{
    with_file_lock(data_dir, ".xingyu_settings.lock", f)
}

/// MIG01: Cross-process OS file lock serializing session migration, login, logout, and sync-rev resets.
pub fn with_migrate_lock<T, F>(data_dir: &Path, f: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String>,
{
    with_file_lock(data_dir, ".xingyu_migrate.lock", f)
}

pub fn atomic_write_bytes(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let stem = target
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "xingyu".into());
    let tmp = parent.join(format!(
        "{stem}.tmp.{}.{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    {
        #[cfg(unix)]
        let mut f = {
            use std::os::unix::fs::OpenOptionsExt;
            fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(&tmp)?
        };
        #[cfg(not(unix))]
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    match replace_file_atomic(&tmp, target) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backward_compat_deserializes_v1_settings_cleanly() {
        let v1_json = r#"{"schema_version":1,"updated_at_ms":100,"input":{"schema_id":"wanxiang_pro","page_size":9}}"#;
        let parsed: XingYuSettings = serde_json::from_str(v1_json).unwrap();
        assert_eq!(parsed.input.schema_id, "wanxiang_pro");
        assert!(parsed.app_compat.auto_game_compat);
        assert!(parsed.appearance.floating_bar.show_floating_bar);
        assert!(!parsed.dict.custom_phrases.is_empty());
        assert_eq!(parsed.hotkeys.toggle_name_mode, "Ctrl+Shift+R");
        assert_eq!(parsed.hotkeys.toggle_radical, "Shift+U");
    }

    #[test]
    fn parsed_hotkey_handles_defaults_custom_combos_and_guards() {
        let tw = ParsedHotkey::parse_scoped("Ctrl+Shift+F", HotkeyScope::Global).unwrap();
        assert!(tw.matches_key(b'F' as i32, (1 << 0) | (1 << 2)));
        assert!(tw.matches_key(b'f' as i32, (1 << 0) | (1 << 2) | (1 << 1))); // CapsLock ignored
        assert!(!tw.matches_key(b'F' as i32, (1 << 0) | (1 << 2) | (1 << 30))); // Release rejected

        let acc = ParsedHotkey::parse_scoped("Ctrl+Shift+'", HotkeyScope::Global).unwrap();
        assert!(acc.matches_key(b'"' as i32, (1 << 0) | (1 << 2)));
        assert!(acc.matches_key(b'\'' as i32, (1 << 0) | (1 << 2)));
        assert_eq!(acc.win_vk, 0xDE);

        let alt_combo = ParsedHotkey::parse_scoped("Ctrl+Alt+T", HotkeyScope::Global).unwrap();
        assert!(alt_combo.matches_key(b't' as i32, (1 << 2) | (1 << 3)));
        assert!(!alt_combo.matches_key(b't' as i32, 1 << 2));

        let fn_key = ParsedHotkey::parse_scoped("F4", HotkeyScope::ComposingOnly).unwrap();
        assert!(fn_key.matches_key(0xFFC1, 0));
        assert_eq!(fn_key.win_vk, 0x73);

        let rad = ParsedHotkey::parse_scoped("Shift+U", HotkeyScope::IdleChineseOnly).unwrap();
        assert!(rad.is_plain_shift_alpha());
        assert!(rad.matches_key(b'U' as i32, 1 << 0));

        // Guardrails: reject bare letters/Tab globally, OS Alt+Tab / Alt+F4, Cmd/Win, and empty/none
        assert!(ParsedHotkey::parse_scoped("", HotkeyScope::Global).is_none());
        assert!(ParsedHotkey::parse_scoped("none", HotkeyScope::Global).is_none());
        assert!(ParsedHotkey::parse_scoped("A", HotkeyScope::Global).is_none());
        assert!(ParsedHotkey::parse_scoped("Shift+A", HotkeyScope::Global).is_none());
        assert!(ParsedHotkey::parse_scoped("Tab", HotkeyScope::Global).is_none());
        assert!(ParsedHotkey::parse_scoped("Tab", HotkeyScope::ComposingOnly).is_some());
        assert!(ParsedHotkey::parse_scoped("Alt+Tab", HotkeyScope::Global).is_none());
        assert!(ParsedHotkey::parse_scoped("Alt+F4", HotkeyScope::Global).is_none());
        assert!(ParsedHotkey::parse_scoped("Cmd+K", HotkeyScope::Global).is_none());
    }
}
