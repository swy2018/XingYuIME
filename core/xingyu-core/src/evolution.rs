//! Local, 100% offline, privacy-safe Self-Evolution Engine for XingYu IME.
//!
//! Learns continuously from real typing without uploading a single byte:
//! 1. **Auto-Phrase Synthesis (自造词)**: synthesizes 2..=8 char OOV CJK phrases from multi-segment
//!    partial commits, sequential clause commits, Name Mode commits, and accepted AI phrases.
//! 2. **Implicit Correction & Backspace-Rewrite Learning (隐式正负反馈 + 撤回纠错)**: demotes skipped
//!    Top-1 homophones on non-Top-1 picks or Backspace-undo + immediate retype.
//! 3. **Time-Decayed Recency (时间衰减防污染)**: smoothly decays stale counts over 30-day windows so
//!    one-off typos fade away while active vocabulary stays crisp.
//! 4. **Per-App Domain Affinity (分应用词汇自适应)**: bounded local vocabulary boosts per active app
//!    (e.g. IDE/Terminal vs messaging apps).

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

pub const EVOLUTION_SCHEMA_VERSION: u32 = 1;
pub const MAX_EVOLUTION_FILE_BYTES: u64 = 512 * 1024;
pub const MAX_PHRASE_KEYS: usize = 2500;
pub const MAX_PHRASES_PER_KEY: usize = 4;
pub const MAX_DEMOTION_KEYS: usize = 1200;
pub const MAX_DEMOTIONS_PER_KEY: usize = 4;
pub const MAX_APP_DOMAINS: usize = 16;
pub const MAX_WORDS_PER_APP: usize = 128;
pub const MAX_WORD_DAYS: usize = 4096;
const MAX_PY_KEY_BYTES: usize = 96;
const MAX_WORD_BYTES: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LearnedPhrase {
    pub word: String,
    pub count: u32,
    pub last_day: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DemotedWord {
    pub word: String,
    pub penalty: u32,
    pub last_day: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct UserEvolutionData {
    pub version: u32,
    /// Space-separated full pinyin (e.g. `"bao er ke cha jin"`) -> synthesized CJK phrases (Simplified key).
    pub phrases: BTreeMap<String, Vec<LearnedPhrase>>,
    /// Space-separated full pinyin -> demoted CJK words (implicit correction & backspace-retype).
    pub demotions: BTreeMap<String, Vec<DemotedWord>>,
    /// Last active epoch-day per Simplified word in `user_freq` for time-decayed recency scoring.
    pub word_days: BTreeMap<String, u32>,
    /// Bounded per-app domain word counts (`normalized_app_id -> { word_simp -> count }`).
    pub app_words: BTreeMap<String, BTreeMap<String, u32>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvolutionPhraseView {
    pub pinyin: String,
    pub word: String,
    pub count: u32,
    pub last_day: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelfEvolutionStats {
    pub learned_words: usize,
    pub learned_bigrams: usize,
    pub synthesized_phrases: usize,
    pub correction_rules: usize,
    pub adapted_apps: usize,
    pub top_phrases: Vec<EvolutionPhraseView>,
    pub top_words: Vec<(String, u32)>,
}

#[inline]
pub fn today_epoch_day() -> u32 {
    (chrono::Utc::now().timestamp().max(0) as u64 / 86_400) as u32
}

/// Smooth 30-day recency decay: active words keep full weight while stale one-off typos fade naturally.
#[inline]
pub fn decay_weight(raw_count: u32, last_day: u32, now_day: u32) -> f64 {
    if raw_count == 0 {
        return 0.0;
    }
    let elapsed = now_day.saturating_sub(last_day) as f64;
    (raw_count as f64) / (1.0 + elapsed / 30.0)
}

#[inline]
pub fn is_cjk_ideograph_ch(c: char) -> bool {
    matches!(
        c as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2EBEF
    )
}

/// Strict privacy scrubber: only pure CJK phrases (2..=8 ideographs) are eligible for phrase synthesis.
/// Zero ASCII, digits, URLs, emails, phone numbers, IDs, or tokens can ever enter `phrases`.
#[inline]
pub fn is_safe_cjk_phrase(word: &str) -> bool {
    if word.is_empty() || word.len() > MAX_WORD_BYTES {
        return false;
    }
    let mut cnt = 0usize;
    for c in word.chars() {
        if !is_cjk_ideograph_ch(c) {
            return false;
        }
        cnt += 1;
        if cnt > 8 {
            return false;
        }
    }
    cnt >= 2
}

/// Strict privacy scrubber for single or multi-char pure CJK words (1..=8 ideographs).
#[inline]
pub fn is_safe_cjk_word(word: &str) -> bool {
    if word.is_empty() || word.len() > MAX_WORD_BYTES {
        return false;
    }
    let mut cnt = 0usize;
    for c in word.chars() {
        if !is_cjk_ideograph_ch(c) {
            return false;
        }
        cnt += 1;
        if cnt > 8 {
            return false;
        }
    }
    cnt >= 1
}

/// Validate normalized space-separated pinyin key (`"bao er ke cha jin"`).
#[inline]
pub fn is_valid_py_key(py_key: &str, expected_chars: usize) -> bool {
    if py_key.is_empty() || py_key.len() > MAX_PY_KEY_BYTES || expected_chars == 0 {
        return false;
    }
    let mut syl_cnt = 0usize;
    for syl in py_key.split(' ') {
        if syl.is_empty()
            || syl.len() > 6
            || !syl.bytes().all(|b| b.is_ascii_lowercase())
        {
            return false;
        }
        syl_cnt += 1;
    }
    syl_cnt == expected_chars
}

/// Normalize OS app identifier (`C:\...\Code.exe` / `com.apple.Terminal` -> `"code.exe"` / `"com.apple.terminal"`).
pub fn normalize_app_key(app_id: &str) -> Option<String> {
    let trimmed = app_id.trim();
    if trimmed.is_empty() {
        return None;
    }
    let base = trimmed
        .rsplit(|c| c == '\\' || c == '/')
        .next()
        .unwrap_or(trimmed)
        .trim()
        .to_ascii_lowercase();
    if base.is_empty() || base.len() > 64 {
        return None;
    }
    if !base
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return None;
    }
    Some(base)
}

impl UserEvolutionData {
    pub fn new() -> Self {
        Self {
            version: EVOLUTION_SCHEMA_VERSION,
            ..Default::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.phrases.is_empty()
            && self.demotions.is_empty()
            && self.word_days.is_empty()
            && self.app_words.is_empty()
    }

    pub fn load_lenient(path: &Path) -> Self {
        let mut data = std::fs::metadata(path)
            .ok()
            .filter(|m| m.len() <= MAX_EVOLUTION_FILE_BYTES)
            .and_then(|_| std::fs::read_to_string(path).ok())
            .and_then(|s| serde_json::from_str::<Self>(&s).ok())
            .unwrap_or_else(Self::new);
        data.sanitize_and_bound();
        data
    }

    pub fn load_strict(path: &Path) -> std::io::Result<Self> {
        match std::fs::metadata(path) {
            Ok(meta) => {
                if meta.len() > MAX_EVOLUTION_FILE_BYTES {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "builtin_user_evolution.json exceeds size limit",
                    ));
                }
                let raw = std::fs::read_to_string(path)?;
                let mut data: Self = serde_json::from_str(&raw).map_err(|e| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("invalid evolution JSON: {e}"),
                    )
                })?;
                data.sanitize_and_bound();
                Ok(data)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::new()),
            Err(e) => Err(e),
        }
    }

    pub fn sanitize_and_bound(&mut self) {
        self.version = EVOLUTION_SCHEMA_VERSION;
        // 1. Phrases (D14: collapse duplicates by word via map BEFORE ranking sort & truncate!)
        self.phrases.retain(|k, list| {
            let mut by_word: BTreeMap<String, (u32, u32)> = BTreeMap::new();
            for e in list.drain(..) {
                if e.count > 0
                    && is_safe_cjk_phrase(&e.word)
                    && is_valid_py_key(k, e.word.chars().count())
                {
                    let c = e.count.min(50_000);
                    let slot = by_word.entry(e.word).or_insert((0, 0));
                    slot.0 = slot.0.max(c);
                    slot.1 = slot.1.max(e.last_day);
                }
            }
            *list = by_word
                .into_iter()
                .map(|(word, (count, last_day))| LearnedPhrase { word, count, last_day })
                .collect();
            list.sort_by(|a, b| {
                b.count
                    .cmp(&a.count)
                    .then_with(|| b.last_day.cmp(&a.last_day))
                    .then_with(|| a.word.cmp(&b.word))
            });
            list.truncate(MAX_PHRASES_PER_KEY);
            !list.is_empty()
        });
        if self.phrases.len() > MAX_PHRASE_KEYS {
            let now = today_epoch_day();
            let mut scored: Vec<(String, f64)> = self
                .phrases
                .iter()
                .map(|(k, v)| {
                    let best = v
                        .iter()
                        .map(|e| decay_weight(e.count, e.last_day, now))
                        .fold(0.0f64, f64::max);
                    (k.clone(), best)
                })
                .collect();
            scored.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let keep: std::collections::HashSet<String> =
                scored.into_iter().take(MAX_PHRASE_KEYS).map(|(k, _)| k).collect();
            self.phrases.retain(|k, _| keep.contains(k));
        }

        // 2. Demotions (D14: collapse duplicates by word via map BEFORE ranking sort & truncate!)
        self.demotions.retain(|k, list| {
            if k.is_empty() || k.len() > MAX_PY_KEY_BYTES {
                return false;
            }
            let mut by_word: BTreeMap<String, (u32, u32)> = BTreeMap::new();
            for e in list.drain(..) {
                if e.penalty > 0 && is_safe_cjk_word(&e.word) {
                    let p = e.penalty.min(500);
                    let slot = by_word.entry(e.word).or_insert((0, 0));
                    slot.0 = slot.0.max(p);
                    slot.1 = slot.1.max(e.last_day);
                }
            }
            *list = by_word
                .into_iter()
                .map(|(word, (penalty, last_day))| DemotedWord { word, penalty, last_day })
                .collect();
            list.sort_by(|a, b| {
                b.penalty
                    .cmp(&a.penalty)
                    .then_with(|| b.last_day.cmp(&a.last_day))
                    .then_with(|| a.word.cmp(&b.word))
            });
            list.truncate(MAX_DEMOTIONS_PER_KEY);
            !list.is_empty()
        });
        if self.demotions.len() > MAX_DEMOTION_KEYS {
            let now = today_epoch_day();
            let mut scored: Vec<(String, f64)> = self
                .demotions
                .iter()
                .map(|(k, v)| {
                    let best = v
                        .iter()
                        .map(|e| decay_weight(e.penalty, e.last_day, now))
                        .fold(0.0f64, f64::max);
                    (k.clone(), best)
                })
                .collect();
            scored.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let keep: std::collections::HashSet<String> =
                scored.into_iter().take(MAX_DEMOTION_KEYS).map(|(k, _)| k).collect();
            self.demotions.retain(|k, _| keep.contains(k));
        }

        // 3. Word days (D07: enforce strict CJK-only scrubber so zero ASCII/digits/PII ever enter evolution)
        self.word_days.retain(|k, d| is_safe_cjk_word(k) && *d > 0);
        if self.word_days.len() > MAX_WORD_DAYS {
            let mut pairs: Vec<(String, u32)> = self.word_days.iter().map(|(k, &v)| (k.clone(), v)).collect();
            pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            pairs.truncate(MAX_WORD_DAYS);
            self.word_days = pairs.into_iter().collect();
        }

        // 4. App words
        let mut clean_apps: BTreeMap<String, BTreeMap<String, u32>> = BTreeMap::new();
        for (app, words) in std::mem::take(&mut self.app_words) {
            let Some(norm_app) = normalize_app_key(&app) else {
                continue;
            };
            let entry = clean_apps.entry(norm_app).or_default();
            for (w, cnt) in words {
                if cnt > 0 && is_safe_cjk_word(&w) {
                    let cur = entry.entry(w).or_insert(0);
                    *cur = (*cur).max(cnt.min(50_000));
                }
            }
        }
        for words in clean_apps.values_mut() {
            if words.len() > MAX_WORDS_PER_APP {
                let mut pairs: Vec<(String, u32)> = words.iter().map(|(k, &v)| (k.clone(), v)).collect();
                pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                pairs.truncate(MAX_WORDS_PER_APP);
                *words = pairs.into_iter().collect();
            }
        }
        clean_apps.retain(|_, w| !w.is_empty());
        if clean_apps.len() > MAX_APP_DOMAINS {
            let mut scored: Vec<(String, u64)> = clean_apps
                .iter()
                .map(|(a, ws)| (a.clone(), ws.values().map(|&v| v as u64).sum()))
                .collect();
            scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let keep: std::collections::HashSet<String> =
                scored.into_iter().take(MAX_APP_DOMAINS).map(|(k, _)| k).collect();
            clean_apps.retain(|k, _| keep.contains(k));
        }
        self.app_words = clean_apps;
    }

    pub fn record_word_day(&mut self, word_simp: &str, day: u32) {
        if !is_safe_cjk_word(word_simp) || day == 0 {
            return;
        }
        self.word_days.insert(word_simp.to_string(), day);
        if self.word_days.len() > MAX_WORD_DAYS + 64 {
            let mut pairs: Vec<(String, u32)> = self.word_days.iter().map(|(k, &v)| (k.clone(), v)).collect();
            pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            pairs.truncate(MAX_WORD_DAYS);
            self.word_days = pairs.into_iter().collect();
        }
    }

    pub fn record_phrase(&mut self, py_key: &str, word_simp: &str, delta: u32, day: u32) -> bool {
        if delta == 0 || !is_safe_cjk_phrase(word_simp) || !is_valid_py_key(py_key, word_simp.chars().count()) {
            return false;
        }
        // Picking/synthesizing a phrase clears any prior demotion on that exact (py_key, word_simp)
        if let Some(dlist) = self.demotions.get_mut(py_key) {
            dlist.retain(|d| d.word != word_simp);
            if dlist.is_empty() {
                self.demotions.remove(py_key);
            }
        }
        let list = self.phrases.entry(py_key.to_string()).or_default();
        if let Some(ex) = list.iter_mut().find(|e| e.word == word_simp) {
            ex.count = ex.count.saturating_add(delta).min(50_000);
            ex.last_day = ex.last_day.max(day);
        } else {
            list.push(LearnedPhrase {
                word: word_simp.to_string(),
                count: delta.min(50_000),
                last_day: day,
            });
        }
        list.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| b.last_day.cmp(&a.last_day)));
        list.truncate(MAX_PHRASES_PER_KEY);
        if self.phrases.len() > MAX_PHRASE_KEYS + 32 {
            self.sanitize_and_bound();
        }
        true
    }

    pub fn record_demotion(&mut self, py_key: &str, word_simp: &str, delta: u32, day: u32) -> bool {
        if delta == 0
            || py_key.is_empty()
            || py_key.len() > MAX_PY_KEY_BYTES
            || !is_safe_cjk_word(word_simp)
        {
            return false;
        }
        let list = self.demotions.entry(py_key.to_string()).or_default();
        if let Some(ex) = list.iter_mut().find(|e| e.word == word_simp) {
            ex.penalty = ex.penalty.saturating_add(delta).min(500);
            ex.last_day = ex.last_day.max(day);
        } else {
            list.push(DemotedWord {
                word: word_simp.to_string(),
                penalty: delta.min(500),
                last_day: day,
            });
        }
        list.sort_by(|a, b| b.penalty.cmp(&a.penalty).then_with(|| b.last_day.cmp(&a.last_day)));
        list.truncate(MAX_DEMOTIONS_PER_KEY);
        if self.demotions.len() > MAX_DEMOTION_KEYS + 32 {
            self.sanitize_and_bound();
        }
        true
    }

    pub fn clear_demotion(&mut self, py_key: &str, word_simp: &str) -> bool {
        if let Some(list) = self.demotions.get_mut(py_key) {
            let before = list.len();
            list.retain(|e| e.word != word_simp);
            let removed = list.len() != before;
            if list.is_empty() {
                self.demotions.remove(py_key);
            }
            return removed;
        }
        false
    }

    pub fn record_app_word(&mut self, app_id: &str, word_simp: &str) -> bool {
        if !is_safe_cjk_word(word_simp) {
            return false;
        }
        let Some(norm_app) = normalize_app_key(app_id) else {
            return false;
        };
        let words = self.app_words.entry(norm_app).or_default();
        let c = words.entry(word_simp.to_string()).or_insert(0);
        *c = c.saturating_add(1).min(50_000);
        if words.len() > MAX_WORDS_PER_APP + 16 || self.app_words.len() > MAX_APP_DOMAINS + 4 {
            self.sanitize_and_bound();
        }
        true
    }

    #[inline]
    pub fn demotion_penalty(&self, py_key: &str, word_simp: &str, now_day: u32) -> f64 {
        self.demotions
            .get(py_key)
            .and_then(|list| list.iter().find(|d| d.word == word_simp))
            .map(|d| decay_weight(d.penalty, d.last_day, now_day))
            .unwrap_or(0.0)
    }

    #[inline]
    pub fn app_word_count(&self, app_id: &str, word_simp: &str) -> u32 {
        if app_id.is_empty() || self.app_words.is_empty() {
            return 0;
        }
        self.app_words
            .get(app_id)
            .and_then(|m| m.get(word_simp))
            .copied()
            .unwrap_or(0)
    }

    pub fn decayed_user_freq(&self, user_freq: &HashMap<String, u32>, word_simp: &str, now_day: u32) -> f64 {
        let raw = user_freq.get(word_simp).copied().unwrap_or(0);
        if raw == 0 {
            return 0.0;
        }
        match self.word_days.get(word_simp).copied() {
            Some(last_day) => decay_weight(raw, last_day, now_day),
            None => raw as f64,
        }
    }

    pub fn forget_word(&mut self, word_simp: &str) -> bool {
        let mut changed = false;
        self.phrases.retain(|_, list| {
            let before = list.len();
            list.retain(|e| e.word != word_simp);
            if list.len() != before {
                changed = true;
            }
            !list.is_empty()
        });
        self.demotions.retain(|_, list| {
            let before = list.len();
            list.retain(|e| e.word != word_simp);
            if list.len() != before {
                changed = true;
            }
            !list.is_empty()
        });
        if self.word_days.remove(word_simp).is_some() {
            changed = true;
        }
        self.app_words.retain(|_, words| {
            if words.remove(word_simp).is_some() {
                changed = true;
            }
            !words.is_empty()
        });
        changed
    }

    pub fn merge_from(&mut self, other: &UserEvolutionData) -> usize {
        let mut merged = 0usize;
        for (py, list) in &other.phrases {
            for e in list {
                if !is_safe_cjk_phrase(&e.word) || !is_valid_py_key(py, e.word.chars().count()) || e.count == 0 {
                    continue;
                }
                let dst = self.phrases.entry(py.clone()).or_default();
                if let Some(ex) = dst.iter_mut().find(|x| x.word == e.word) {
                    let next_c = ex.count.max(e.count).min(50_000);
                    let next_d = ex.last_day.max(e.last_day);
                    if next_c != ex.count || next_d != ex.last_day {
                        ex.count = next_c;
                        ex.last_day = next_d;
                        merged += 1;
                    }
                } else {
                    dst.push(e.clone());
                    merged += 1;
                }
            }
        }
        for (py, list) in &other.demotions {
            if py.is_empty() || py.len() > MAX_PY_KEY_BYTES {
                continue;
            }
            for e in list {
                if !is_safe_cjk_word(&e.word) || e.penalty == 0 {
                    continue;
                }
                let dst = self.demotions.entry(py.clone()).or_default();
                if let Some(ex) = dst.iter_mut().find(|x| x.word == e.word) {
                    let next_p = ex.penalty.max(e.penalty).min(500);
                    let next_d = ex.last_day.max(e.last_day);
                    if next_p != ex.penalty || next_d != ex.last_day {
                        ex.penalty = next_p;
                        ex.last_day = next_d;
                        merged += 1;
                    }
                } else {
                    dst.push(e.clone());
                    merged += 1;
                }
            }
        }
        for (w, &day) in &other.word_days {
            if is_safe_cjk_word(w) && day > 0 {
                let cur = self.word_days.entry(w.clone()).or_insert(0);
                if day > *cur {
                    *cur = day;
                    merged += 1;
                }
            }
        }
        for (app, words) in &other.app_words {
            let Some(norm_app) = normalize_app_key(app) else {
                continue;
            };
            let dst = self.app_words.entry(norm_app).or_default();
            for (w, &cnt) in words {
                if cnt > 0 && is_safe_cjk_word(w) {
                    let cur = dst.entry(w.clone()).or_insert(0);
                    let next = (*cur).max(cnt.min(50_000));
                    if next != *cur {
                        *cur = next;
                        merged += 1;
                    }
                }
            }
        }
        if merged > 0 {
            self.sanitize_and_bound();
        }
        merged
    }

    /// R2-D05: Serialize strictly within `MAX_EVOLUTION_FILE_BYTES` (512 KiB) by deterministically
    /// trimming lowest-decayed entries if the full sanitized maps would ever exceed the 512 KiB limit.
    pub fn to_bounded_json_vec(&mut self) -> Result<Vec<u8>, serde_json::Error> {
        self.sanitize_and_bound();
        let limit = MAX_EVOLUTION_FILE_BYTES as usize;
        let mut bytes = serde_json::to_vec(self)?;
        if bytes.len() <= limit {
            return Ok(bytes);
        }
        let now = today_epoch_day();
        for _ in 0..12 {
            if bytes.len() <= limit {
                break;
            }
            // Progressively trim each map by 25% keeping highest-value/most-recent entries
            if self.phrases.len() > 64 {
                let target = (self.phrases.len() * 3) / 4;
                let mut scored: Vec<(String, f64)> = self
                    .phrases
                    .iter()
                    .map(|(k, v)| {
                        let best = v.iter().map(|e| decay_weight(e.count, e.last_day, now)).fold(0.0f64, f64::max);
                        (k.clone(), best)
                    })
                    .collect();
                scored.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                let keep: std::collections::HashSet<String> = scored.into_iter().take(target).map(|(k, _)| k).collect();
                self.phrases.retain(|k, _| keep.contains(k));
            }
            if self.demotions.len() > 64 {
                let target = (self.demotions.len() * 3) / 4;
                let mut scored: Vec<(String, f64)> = self
                    .demotions
                    .iter()
                    .map(|(k, v)| {
                        let best = v.iter().map(|e| decay_weight(e.penalty, e.last_day, now)).fold(0.0f64, f64::max);
                        (k.clone(), best)
                    })
                    .collect();
                scored.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                let keep: std::collections::HashSet<String> = scored.into_iter().take(target).map(|(k, _)| k).collect();
                self.demotions.retain(|k, _| keep.contains(k));
            }
            if self.word_days.len() > 128 {
                let target = (self.word_days.len() * 3) / 4;
                let mut pairs: Vec<(String, u32)> = self.word_days.iter().map(|(k, &v)| (k.clone(), v)).collect();
                pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                pairs.truncate(target);
                self.word_days = pairs.into_iter().collect();
            }
            if self.app_words.len() > 2 {
                for words in self.app_words.values_mut() {
                    if words.len() > 16 {
                        let target = (words.len() * 3) / 4;
                        let mut pairs: Vec<(String, u32)> = words.iter().map(|(k, &v)| (k.clone(), v)).collect();
                        pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                        pairs.truncate(target);
                        *words = pairs.into_iter().collect();
                    }
                }
            }
            bytes = serde_json::to_vec(self)?;
        }
        Ok(bytes)
    }

    pub fn stats(
        &self,
        user_freq: &HashMap<String, u32>,
        user_bigrams: &HashMap<String, u32>,
    ) -> SelfEvolutionStats {
        let mut all_phrases: Vec<EvolutionPhraseView> = Vec::new();
        for (py, list) in &self.phrases {
            for e in list {
                all_phrases.push(EvolutionPhraseView {
                    pinyin: py.clone(),
                    word: e.word.clone(),
                    count: e.count,
                    last_day: e.last_day,
                });
            }
        }
        let synthesized_phrases = all_phrases.len();
        all_phrases.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| b.last_day.cmp(&a.last_day)).then_with(|| a.word.cmp(&b.word)));
        all_phrases.truncate(40);

        let correction_rules: usize = self.demotions.values().map(|v| v.len()).sum();
        let mut top_words: Vec<(String, u32)> = user_freq
            .iter()
            .map(|(k, &v)| (k.clone(), v))
            .collect();
        top_words.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        top_words.truncate(40);

        SelfEvolutionStats {
            learned_words: user_freq.len(),
            learned_bigrams: user_bigrams.len(),
            synthesized_phrases,
            correction_rules,
            adapted_apps: self.app_words.len(),
            top_phrases: all_phrases,
            top_words,
        }
    }
}
