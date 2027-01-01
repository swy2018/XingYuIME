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
/// R18-23: Exact IEEE-754 integer ceiling (`2^53 - 1`, ~year 287,000 AD) shared across Rust & Apple Swift
/// so neither side ever accepts an epoch-ms timestamp that the other side truncates or silently drops!
pub const MAX_VALID_EPOCH_MS: i64 = 9_007_199_254_740_991;
/// R26-27 + R27-19: Strict epoch-day ceiling ensuring BOTH `day * 86_400_000` AND legacy end-of-day
/// `(day + 1) * 86_400_000 - 1` stay strictly `< MAX_VALID_EPOCH_MS` with room for `+1` monotonic advance!
pub const MAX_VALID_EPOCH_DAY: u32 = ((MAX_VALID_EPOCH_MS / 86_400_000) - 1) as u32;

/// R27-19: Clamp any derived epoch-day strictly into `0..=MAX_VALID_EPOCH_DAY` while keeping exact
/// millisecond timestamps up to `MAX_VALID_EPOCH_MS` valid for future merges and `validate_timestamps()`.
#[inline]
pub fn epoch_day_from_ms(ts_ms: i64) -> u32 {
    if ts_ms <= 0 {
        0
    } else {
        ((ts_ms.min(MAX_VALID_EPOCH_MS) / 86_400_000) as u32).min(MAX_VALID_EPOCH_DAY)
    }
}

/// R21-10: Compute a strictly monotonic epoch-ms timestamp `>= now_ms` and `> max(prev_timestamps)`
/// while strictly refusing to cross `MAX_VALID_EPOCH_MS` (`2^53 - 1`) or accept corrupt baselines!
pub fn next_monotonic_epoch_ms_after(prev_timestamps: &[i64]) -> Result<i64, String> {
    let mut max_prev = 0i64;
    for &ts in prev_timestamps {
        if !(0..=MAX_VALID_EPOCH_MS).contains(&ts) {
            return Err("基准时间戳超出合法范围".into());
        }
        if ts > max_prev {
            max_prev = ts;
        }
    }
    let next_min = max_prev
        .checked_add(1)
        .filter(|&v| v <= MAX_VALID_EPOCH_MS)
        .ok_or_else(|| "时间戳已达最大值上限，无法继续递增".to_string())?;
    let now_ms = chrono::Utc::now()
        .timestamp_millis()
        .clamp(0, MAX_VALID_EPOCH_MS);
    Ok(now_ms.max(next_min))
}
pub const MAX_PHRASE_KEYS: usize = 2500;
pub const MAX_PHRASES_PER_KEY: usize = 4;
pub const MAX_DEMOTION_KEYS: usize = 1200;
pub const MAX_DEMOTIONS_PER_KEY: usize = 4;
/// R25-11: Match the 50_000 count ceiling across all userdb tables so current-epoch penalties
/// above 500 are preserved faithfully without clipping.
pub const MAX_DEMOTION_PENALTY: u32 = 50_000;
pub const MAX_APP_DOMAINS: usize = 16;
pub const MAX_WORDS_PER_APP: usize = 128;
pub const MAX_WORD_DAYS: usize = 4096;
pub const MAX_BIGRAM_TIMESTAMPS: usize = 1536;
pub const MAX_FORGOTTEN_WORDS: usize = 2048;
const MAX_PY_KEY_BYTES: usize = 96;
const MAX_WORD_BYTES: usize = 32;
const MAX_LEARNABLE_WORD_BYTES: usize = 64;
const MAX_BIGRAM_KEY_BYTES: usize = 136;

/// R25-04/05/09: Unified monotonic total order for independent `(word_updated_ms, word_days)` maps:
/// takes `max` of explicit millisecond timestamp and epoch-day so a newer legacy day update
/// (`word_days = 20001 > word_updated_ms = day 19999`) is preserved idempotently (`R19-04`).
#[inline]
pub fn record_order_key(ts_ms: i64, day: u32) -> (i64, u8) {
    let ms_key = if ts_ms > 0 { (ts_ms, 1u8) } else { (0, 0u8) };
    let day_key = ((day as i64).saturating_mul(86_400_000), 0u8);
    ms_key.max(day_key)
}

/// R17-13 + R25-08/09: Authoritative monotonic total order for single-record structs (`LearnedPhrase`,
/// `DemotedWord`) where explicit `updated_at_ms > 0` takes precedence over `last_day`, falling back
/// to `(last_day * 86_400_000, 0)` strictly for legacy untimestamped records (`updated_at_ms == 0`).
#[inline]
pub fn entry_order_key(ts_ms: i64, day: u32) -> (i64, u8) {
    if ts_ms > 0 {
        (ts_ms, 1u8)
    } else {
        ((day as i64).saturating_mul(86_400_000), 0u8)
    }
}

/// R25-08: Effective total order for composite records (synthesized phrases & bigrams) carrying an
/// optional earliest-constituent timestamp (`origin_ts_ms` / `prev_ts_ms`): when present (`> 0`),
/// effective clear/tombstone survival is bounded by `min(base_order, (origin_ts_ms, 1))`, ensuring
/// whole-record LWW merge and clear/forget filtering share ONE associative total order!
#[inline]
pub fn effective_record_order_key(ts_ms: i64, day: u32, origin_ts_ms: i64) -> (i64, u8) {
    let base = entry_order_key(ts_ms, day);
    if origin_ts_ms > 0 {
        base.min((origin_ts_ms, 1u8))
    } else {
        base
    }
}

/// Tie-breaker ranking `origin_ts_ms == 0` (legacy / single-segment) above finite origins so the
/// entry surviving the widest set of clear watermarks always wins on equal effective order.
#[inline]
pub fn rank_origin_ts(origin_ts_ms: i64) -> i64 {
    if origin_ts_ms <= 0 {
        i64::MAX
    } else {
        origin_ts_ms
    }
}

/// R25-05: Unified monotonic total order for forget tombstones `(fg_day, fg_ms)`:
/// - Modern millisecond tombstone (`fg_ms > 0`): `(fg_ms, 1u8)`.
/// - Legacy day-only tombstone (`fg_ms == 0, fg_day > 0`): `(end_of_day(fg_day), 1u8)`,
///   killing all entries on UTC day `<= fg_day` while staying 100% associative with clears & ms tombstones!
#[inline]
pub fn tombstone_order_key(fg_day: u32, fg_ms: i64) -> (i64, u8) {
    if fg_day == 0 {
        return (0, 0u8);
    }
    if fg_ms > 0 {
        (fg_ms, 1u8)
    } else {
        let end_of_day = (fg_day as i64)
            .saturating_add(1)
            .saturating_mul(86_400_000)
            .saturating_sub(1);
        (end_of_day, 1u8)
    }
}

#[inline]
pub fn survives_clear_order(order: (i64, u8), eff_clear: i64) -> bool {
    eff_clear <= 0 || order >= (eff_clear, 1u8)
}

#[inline]
pub fn survives_tombstone_order(order: (i64, u8), fg_day: u32, fg_ms: i64) -> bool {
    fg_day == 0 || order > tombstone_order_key(fg_day, fg_ms)
}

/// R25-05 + R17-16: Merge one tombstone record `(other_day, other_ms_opt)` into `(fg_words, fg_ms_map)`
/// atomically using `tombstone_order_key`.
pub fn merge_tombstone_entry(
    fg_words: &mut BTreeMap<String, u32>,
    fg_ms_map: &mut BTreeMap<String, i64>,
    word: &str,
    other_day: u32,
    other_ms_opt: Option<i64>,
) -> bool {
    if !is_valid_learnable_key(word) || is_sensitive_forget_input(word) || other_day == 0 {
        return false;
    }
    let clean_other_ms = other_ms_opt
        .filter(|&ts| ts > 0 && ((ts / 86_400_000) as u32) >= other_day)
        .unwrap_or(0);
    let other_key = (
        tombstone_order_key(other_day, clean_other_ms),
        clean_other_ms,
        other_day,
    );
    let cur_day = fg_words.get(word).copied().unwrap_or(0);
    let cur_ms = if cur_day > 0 {
        fg_ms_map
            .get(word)
            .copied()
            .filter(|&ts| ts > 0 && ((ts / 86_400_000) as u32) >= cur_day)
            .unwrap_or(0)
    } else {
        0
    };
    let cur_key = (tombstone_order_key(cur_day, cur_ms), cur_ms, cur_day);
    if other_key > cur_key {
        fg_words.insert(word.to_string(), other_day);
        if clean_other_ms > 0 {
            fg_ms_map.insert(word.to_string(), clean_other_ms);
        } else {
            fg_ms_map.remove(word);
        }
        true
    } else {
        false
    }
}

/// R26-16: Epoch-reset-invariant Whole-Record LWW keys — always compare fields unaffected by
/// epoch count reset (`effective_order`, `updated_at_ms`, `last_day`, `origin`) BEFORE `count`/`penalty`!
#[inline]
pub fn phrase_lww_key(p: &LearnedPhrase) -> ((i64, u8), i64, u32, i64, u32) {
    (
        effective_record_order_key(p.updated_at_ms, p.last_day, p.origin_ts_ms),
        p.updated_at_ms.max(0),
        p.last_day,
        rank_origin_ts(p.origin_ts_ms),
        p.count.min(50_000),
    )
}

#[inline]
pub fn demotion_lww_key(d: &DemotedWord) -> ((i64, u8), i64, u32, u32) {
    (
        entry_order_key(d.updated_at_ms, d.last_day),
        d.updated_at_ms.max(0),
        d.last_day,
        d.penalty.min(MAX_DEMOTION_PENALTY),
    )
}

#[inline]
fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LearnedPhrase {
    pub word: String,
    pub count: u32,
    pub last_day: u32,
    /// R2-04: Millisecond mutation timestamp so same-day post-clear phrases survive remote clear watermarks.
    #[serde(default)]
    pub updated_at_ms: i64,
    /// R24-08: Earliest contributing segment commit timestamp (epoch-ms) for synthesized phrases so
    /// cross-clear phrases (`prev@pre + next@post`) are strictly dropped across clear watermarks!
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub origin_ts_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DemotedWord {
    pub word: String,
    pub penalty: u32,
    pub last_day: u32,
    /// R2-04: Millisecond mutation timestamp so same-day post-clear demotions survive remote clear watermarks.
    #[serde(default)]
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct UserEvolutionData {
    pub version: u32,
    /// Space-separated full pinyin (e.g. `"bao er ke cha jin"`) -> synthesized CJK phrases (Simplified key).
    pub phrases: BTreeMap<String, Vec<LearnedPhrase>>,
    /// Space-separated full pinyin -> demoted CJK words (implicit correction & backspace-retype).
    pub demotions: BTreeMap<String, Vec<DemotedWord>>,
    /// R25-12: Per-(pinyin, word) demotion clear tombstones (epoch-ms) so clearing a demotion on
    /// Device A suppresses stale older demotions from Device B during cross-device CRDT merge!
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub demotion_cleared_ms: BTreeMap<String, BTreeMap<String, i64>>,
    /// Last active epoch-day per Simplified word in `user_freq` for time-decayed recency scoring.
    pub word_days: BTreeMap<String, u32>,
    /// Bounded per-app domain word counts (`normalized_app_id -> { word_simp -> count }`).
    pub app_words: BTreeMap<String, BTreeMap<String, u32>>,
    /// R24-02 / R24-04: Per-(app, word) last local mutation timestamp (epoch-ms) so cross-clear
    /// epoch resets retain ONLY apps that actually learned the word after `eff_clear`!
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub app_word_updated_ms: BTreeMap<String, BTreeMap<String, i64>>,
    /// Anti-resurrection tombstones: normalized word key (CJK, JA, mixed, <= 64B) -> epoch-day when forgotten.
    pub forgotten_words: BTreeMap<String, u32>,
    /// R16-15: Per-tombstone millisecond timestamp (optional, backward-compatible) so pre-clear tombstones
    /// can never survive across a newer clear epoch while post-clear forgets are preserved accurately.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub forgotten_at_ms: BTreeMap<String, i64>,
    /// Per-word last local mutation timestamp (epoch-ms) for fine-grained post-clear CRDT merge.
    pub word_updated_ms: BTreeMap<String, i64>,
    /// Per-bigram last local mutation timestamp (epoch-ms) for fine-grained post-clear CRDT merge.
    pub bigram_updated_ms: BTreeMap<String, i64>,
    /// R23-02: Per-bigram previous-word commit timestamp (epoch-ms) so cross-clear bigrams (`prev@pre -> next@post`)
    /// are ALWAYS dropped even if `prev` is re-typed after clear and flushed to disk!
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bigram_prev_ts_ms: BTreeMap<String, i64>,
    /// Anti-resurrection watermark: epoch-ms when user explicitly cleared all learned evolution/freq data.
    pub cleared_at_ms: i64,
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

/// SYNC09: Accept any learnable normalized word key (CJK, Japanese, mixed, <= 64B, no control/tab/newline)
/// so forgotten Japanese/mixed/long words also receive anti-resurrection tombstones & per-entry timestamps.
#[inline]
pub fn is_valid_learnable_key(word: &str) -> bool {
    !word.is_empty()
        && word.len() <= MAX_LEARNABLE_WORD_BYTES
        && !word.chars().any(|c| c.is_control() || c == '\t' || c == '\n' || c == '\r')
}

/// R14-01..04: Single-source-of-truth user_freq word-key predicate rejecting control chars, oversized keys,
/// and sensitive inputs (emails, URLs, IPv4/IPv6, secrets) across every load/record/import/merge/export path!
#[inline]
pub fn is_safe_user_freq_key(word: &str) -> bool {
    is_valid_learnable_key(word) && !is_sensitive_forget_input(word)
}

/// R6-19 + R7-19 + R8-17: Prevent sensitive strings (emails, URLs incl. protocol-less
/// `www.example.com/path`, `example.com#private`, `example.com:8443`, `example.com/私密`,
/// long TLDs like `.technology`, credentials, card/phone/pure numbers) from creating or retaining
/// plaintext synced records/tombstones/timestamps!
#[inline]
pub fn is_sensitive_forget_input(word: &str) -> bool {
    let trimmed = word.trim();
    if trimmed.is_empty() {
        return false;
    }
    if crate::ai_client::contains_sensitive_secret(trimmed) {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains('@')
        || lower.contains("://")
        || lower.contains('=')
        || lower.starts_with("www.")
    {
        return true;
    }
    // R8-17 + R9-12: Split authority (host[:port]) cleanly before any `/`, `?`, or `#` (supporting non-ASCII paths/queries/fragments
    // like `example.com/私密`, `example.com#private`, `example.com:8443`, IPv4/IPv6 hosts like `127.0.0.1:8080/私密`
    // and `[::1]:8080/私密`, and long TLDs up to 24 ASCII letters!)
    let authority = lower
        .split(|c| matches!(c, '/' | '?' | '#'))
        .next()
        .unwrap_or("");
    let host = if let Some(rest) = authority.strip_prefix('[') {
        match rest.split_once(']') {
            Some((h, tail))
                if !h.is_empty()
                    && (tail.is_empty()
                        || tail.strip_prefix(':').is_some_and(|port| {
                            !port.is_empty()
                                && port.len() <= 5
                                && port.bytes().all(|b| b.is_ascii_digit())
                        })) =>
            {
                h
            }
            _ => authority,
        }
    } else if authority.matches(':').count() == 1 {
        match authority.rsplit_once(':') {
            Some((h, port))
                if !h.is_empty()
                    && !port.is_empty()
                    && port.len() <= 5
                    && port.bytes().all(|b| b.is_ascii_digit()) =>
            {
                h
            }
            _ => authority,
        }
    } else {
        authority
    };
    if host.parse::<std::net::IpAddr>().is_ok() {
        return true;
    }
    if host.contains('.') && host.is_ascii() {
        if let Some((left, tld)) = host.rsplit_once('.') {
            let valid_labels = !left.is_empty()
                && (2..=24).contains(&tld.len())
                && tld.bytes().all(|b| b.is_ascii_alphabetic())
                && host.split('.').all(|lbl| {
                    !lbl.is_empty()
                        && !lbl.starts_with('-')
                        && !lbl.ends_with('-')
                        && lbl
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                });
            if valid_labels {
                return true;
            }
        }
    }
    if lower.contains('/') && lower.is_ascii() && lower.len() >= 4 {
        return true;
    }
    trimmed.chars().any(|c| c.is_ascii_digit())
        && trimmed
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | ' ' | '(' | ')' | '/' | ':'))
}

/// R8-18: True when either word of a bigram key (`cn\tprev\tnext` or `prev\tnext`) is sensitive.
#[inline]
pub fn is_sensitive_bigram_key(bg: &str) -> bool {
    let mut it = bg.split('\t');
    match (it.next(), it.next(), it.next()) {
        (Some(_ns), Some(prev), Some(next)) => {
            is_sensitive_forget_input(prev) || is_sensitive_forget_input(next)
        }
        (Some(prev), Some(next), None) => {
            is_sensitive_forget_input(prev) || is_sensitive_forget_input(next)
        }
        _ => true,
    }
}

/// R9-10: Single-source-of-truth bigram key normalizer shared across `user_bigrams` and `bigram_updated_ms`!
/// Upgrades legacy 2-field keys (`prev\tnext`) into canonical 3-field keys (`cn\tprev\tnext` / `ja\tprev\tnext`)
/// while strictly rejecting control chars, oversized keys, unknown namespaces, and sensitive tokens.
pub fn normalize_bigram_key(k: &str) -> Option<String> {
    if k.is_empty()
        || k.len() > MAX_BIGRAM_KEY_BYTES
        || k.chars().any(|c| c.is_control() && c != '\t')
    {
        return None;
    }
    let mut parts = k.split('\t');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(lang), Some(prev), Some(next), None)
            if (lang == "cn" || lang == "ja" || lang == "en")
                && !prev.is_empty()
                && !next.is_empty()
                && prev.len() <= MAX_LEARNABLE_WORD_BYTES
                && next.len() <= MAX_LEARNABLE_WORD_BYTES
                && !is_sensitive_forget_input(prev)
                && !is_sensitive_forget_input(next) =>
        {
            Some(k.to_string())
        }
        (Some(prev), Some(next), None, None)
            if !prev.is_empty()
                && !next.is_empty()
                && prev.len() <= MAX_LEARNABLE_WORD_BYTES
                && next.len() <= MAX_LEARNABLE_WORD_BYTES
                && !is_sensitive_forget_input(prev)
                && !is_sensitive_forget_input(next) =>
        {
            let is_ja = prev
                .chars()
                .chain(next.chars())
                .any(|c| (0x3040..=0x30FF).contains(&(c as u32)));
            let norm = format!("{}\t{prev}\t{next}", if is_ja { "ja" } else { "cn" });
            (norm.len() <= MAX_BIGRAM_KEY_BYTES).then_some(norm)
        }
        _ => None,
    }
}

#[inline]
pub fn is_valid_bigram_key(bg: &str) -> bool {
    !bg.is_empty()
        && bg.len() <= MAX_BIGRAM_KEY_BYTES
        && bg.contains('\t')
        && !bg.chars().any(|c| c.is_control() && c != '\t')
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
/// R14-08 + R14-09 + R15-01 + R15-02: Validate RAW untrimmed input FIRST (rejecting control chars like `\t`/`\n`,
/// URLs `://`, and `?`/`#`/`@`/`=`), THEN trim Unicode whitespace, split by Unicode scalar `\` or `/`, verify
/// raw ASCII bytes (`0-9`, `A-Z`, `a-z`, `.`, `_`, `-`), and ASCII-lowercase (100% isomorphic to Swift `normalizeAppIdKey`!).
pub fn normalize_app_key(app_id: &str) -> Option<String> {
    if app_id.contains("://")
        || app_id
            .chars()
            .any(|c| c.is_control() || matches!(c, '?' | '#' | '@' | '='))
    {
        return None;
    }
    let trimmed = app_id.trim();
    if trimmed.is_empty() {
        return None;
    }
    let base_raw = trimmed
        .rsplit(|c| c == '\\' || c == '/')
        .next()
        .unwrap_or(trimmed)
        .trim();
    if base_raw.is_empty() || base_raw.len() > 64 {
        return None;
    }
    if !base_raw
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return None;
    }
    Some(base_raw.to_ascii_lowercase())
}

/// R19-18: Validate that raw JSON has NO duplicate keys at ANY nesting level (including objects inside arrays!).
/// When `require_root_object` is true, also requires the JSON root to be an object (`{...}`).
fn validate_json_no_dup_keys_inner(raw: &str, require_root_object: bool) -> std::io::Result<()> {
    struct NoDupValue;
    struct NoDupValueVisitor;
    impl<'de> serde::de::Deserialize<'de> for NoDupValue {
        fn deserialize<D: serde::de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            deserializer.deserialize_any(NoDupValueVisitor)
        }
    }
    impl<'de> serde::de::Visitor<'de> for NoDupValueVisitor {
        type Value = NoDupValue;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("any valid JSON value without duplicate object keys")
        }
        fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
            Ok(NoDupValue)
        }
        fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
            Ok(NoDupValue)
        }
        fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
            Ok(NoDupValue)
        }
        fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
            Ok(NoDupValue)
        }
        fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
            Ok(NoDupValue)
        }
        fn visit_string<E>(self, _: String) -> Result<Self::Value, E> {
            Ok(NoDupValue)
        }
        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(NoDupValue)
        }
        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(NoDupValue)
        }
        fn visit_some<D: serde::de::Deserializer<'de>>(
            self,
            d: D,
        ) -> Result<Self::Value, D::Error> {
            NoDupValue::deserialize(d)
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> Result<Self::Value, A::Error> {
            while seq.next_element::<NoDupValue>()?.is_some() {}
            Ok(NoDupValue)
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut seen = std::collections::HashSet::<String>::new();
            while let Some(k) = map.next_key::<String>()? {
                if !seen.insert(k.clone()) {
                    return Err(serde::de::Error::custom(format!(
                        "duplicate JSON object key: {k}"
                    )));
                }
                let _: NoDupValue = map.next_value()?;
            }
            Ok(NoDupValue)
        }
    }
    struct NoDupRootObject;
    impl<'de> serde::de::Deserialize<'de> for NoDupRootObject {
        fn deserialize<D: serde::de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct RootVisitor;
            impl<'de> serde::de::Visitor<'de> for RootVisitor {
                type Value = NoDupRootObject;
                fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                    f.write_str("a JSON object without duplicate keys")
                }
                fn visit_map<A: serde::de::MapAccess<'de>>(
                    self,
                    map: A,
                ) -> Result<Self::Value, A::Error> {
                    NoDupValueVisitor.visit_map(map)?;
                    Ok(NoDupRootObject)
                }
            }
            deserializer.deserialize_map(RootVisitor)
        }
    }
    let res = if require_root_object {
        serde_json::from_str::<NoDupRootObject>(raw).map(|_| ())
    } else {
        serde_json::from_str::<NoDupValue>(raw).map(|_| ())
    };
    res.map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("invalid JSON: {e}")))
}

pub fn validate_json_no_dup_keys(raw: &str) -> std::io::Result<()> {
    validate_json_no_dup_keys_inner(raw, false)
}

pub fn validate_json_root_object_no_dup_keys(raw: &str) -> std::io::Result<()> {
    validate_json_no_dup_keys_inner(raw, true)
}

/// R18-25 + R18-23 + R19-18: Strictly parse `UserEvolutionData` ensuring the JSON root is an OBJECT (`{...}`,
/// rejecting tuple-struct array roots like `[]` or `[1]`), rejecting duplicate keys at EVERY nesting level
/// (without going through `serde_json::Value`!), and checking all epoch-ms timestamps lie in `0..=MAX_VALID_EPOCH_MS`!
pub fn parse_evolution_json_object_strict(raw: &str) -> std::io::Result<UserEvolutionData> {
    validate_json_root_object_no_dup_keys(raw)?;
    let data: UserEvolutionData = serde_json::from_str(raw).map_err(|e| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("invalid evolution JSON: {e}"),
        )
    })?;
    data.validate_timestamps()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    Ok(data)
}

impl UserEvolutionData {
    pub fn validate_timestamps(&self) -> Result<(), String> {
        let valid_ts = |ts: i64| (0..=MAX_VALID_EPOCH_MS).contains(&ts);
        let valid_day = |d: u32| d <= MAX_VALID_EPOCH_DAY;
        if !valid_ts(self.cleared_at_ms)
            || self.word_days.values().any(|&d| !valid_day(d))
            || self.forgotten_words.values().any(|&d| !valid_day(d))
            || self.word_updated_ms.values().any(|&v| !valid_ts(v))
            || self.bigram_updated_ms.values().any(|&v| !valid_ts(v))
            || self.bigram_prev_ts_ms.values().any(|&v| !valid_ts(v))
            || self.forgotten_at_ms.values().any(|&v| !valid_ts(v))
            || self
                .app_word_updated_ms
                .values()
                .any(|m| m.values().any(|&v| !valid_ts(v)))
            || self
                .phrases
                .values()
                .any(|list| {
                    list.iter().any(|e| {
                        !valid_day(e.last_day)
                            || !valid_ts(e.updated_at_ms)
                            || !valid_ts(e.origin_ts_ms)
                    })
                })
            || self
                .demotions
                .values()
                .any(|list| list.iter().any(|e| !valid_day(e.last_day) || !valid_ts(e.updated_at_ms)))
            || self
                .demotion_cleared_ms
                .values()
                .any(|m| m.values().any(|&v| !valid_ts(v)))
        {
            return Err("builtin_user_evolution.json has out-of-range timestamps".into());
        }
        Ok(())
    }

    /// R26-23: Compute the minimum monotonic persistence timestamp strictly after BOTH `cleared_at_ms`
    /// AND any existing forget tombstone on `words`, so re-learning under a future clear watermark
    /// always beats the word's own tombstone!
    /// R26-23 + R29-18: Compute next valid mutation timestamp strictly exceeding BOTH `cleared_at_ms`
    /// and every target word's `forgotten_words`/`forgotten_at_ms` tombstone; returns `None` when any
    /// word's forget watermark is already at `MAX_VALID_EPOCH_MS` so callers NEVER emit a doomed op!
    pub fn try_next_mutation_ts_for_words(&self, words: &[&str]) -> Option<i64> {
        if self.cleared_at_ms > MAX_VALID_EPOCH_MS {
            return None;
        }
        let mut min_ts = chrono::Utc::now()
            .timestamp_millis()
            .max(self.cleared_at_ms)
            .clamp(1, MAX_VALID_EPOCH_MS);
        for &w in words {
            if let Some(&d) = self.forgotten_words.get(w) {
                let fg_ms = self
                    .forgotten_at_ms
                    .get(w)
                    .copied()
                    .filter(|&ts| ts > 0 && ((ts / 86_400_000) as u32) >= d)
                    .unwrap_or(0);
                let after_fg = tombstone_order_key(d, fg_ms)
                    .0
                    .checked_add(1)
                    .filter(|&v| v <= MAX_VALID_EPOCH_MS)?;
                if after_fg > min_ts {
                    min_ts = after_fg;
                }
            }
        }
        Some(min_ts)
    }

    pub fn next_mutation_ts_for_words(&self, words: &[&str]) -> i64 {
        self.try_next_mutation_ts_for_words(words)
            .unwrap_or(MAX_VALID_EPOCH_MS)
    }
    pub fn new() -> Self {
        Self {
            version: EVOLUTION_SCHEMA_VERSION,
            ..Default::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.phrases.is_empty()
            && self.demotions.is_empty()
            && self.demotion_cleared_ms.is_empty()
            && self.word_days.is_empty()
            && self.app_words.is_empty()
            && self.app_word_updated_ms.is_empty()
            && self.forgotten_words.is_empty()
            && self.forgotten_at_ms.is_empty()
            && self.word_updated_ms.is_empty()
            && self.bigram_updated_ms.is_empty()
            && self.bigram_prev_ts_ms.is_empty()
            && self.cleared_at_ms == 0
    }

    /// R17-22 + R18-25: Lenient raw unbounded load distinguishing missing/valid (`ok == true`) from corrupt/oversized/non-object (`ok == false`).
    pub fn load_lenient_unbounded_checked(path: &Path) -> (Self, bool) {
        match std::fs::metadata(path) {
            Ok(meta) => {
                if meta.len() > MAX_EVOLUTION_FILE_BYTES {
                    return (Self::new(), false);
                }
                let Ok(s) = std::fs::read_to_string(path) else {
                    return (Self::new(), false);
                };
                let Ok(mut data) = parse_evolution_json_object_strict(&s) else {
                    return (Self::new(), false);
                };
                data.sanitize_raw_entries_no_dedup();
                (data, true)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Self::new(), true),
            Err(_) => (Self::new(), false),
        }
    }

    pub fn load_lenient_unbounded(path: &Path) -> Self {
        Self::load_lenient_unbounded_checked(path).0
    }

    pub fn load_lenient(path: &Path) -> Self {
        let mut data = Self::load_lenient_unbounded(path);
        data.dedup_and_normalize_keys_unbounded();
        data.bound_limits();
        data
    }

    /// R20-08: Strict unsanitized load (validates object root, no duplicate keys, valid timestamps, <= 512 KiB)
    /// WITHOUT stripping invalid/sensitive entries so callers can diff final sanitized state against true RAW disk!
    pub fn load_strict_unsanitized(path: &Path) -> std::io::Result<Self> {
        match std::fs::metadata(path) {
            Ok(meta) => {
                if meta.len() > MAX_EVOLUTION_FILE_BYTES {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "builtin_user_evolution.json exceeds size limit",
                    ));
                }
                let raw = std::fs::read_to_string(path)?;
                parse_evolution_json_object_strict(&raw)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::new()),
            Err(e) => Err(e),
        }
    }

    pub fn load_strict_unbounded(path: &Path) -> std::io::Result<Self> {
        let mut data = Self::load_strict_unsanitized(path)?;
        // R17-12 + R17-13: Keep raw phrases/demotions un-deduped & raw bigram_updated_ms un-collapsed
        // so clear-watermark and tombstone filters evaluate each individual record FIRST!
        data.sanitize_raw_entries_no_dedup();
        Ok(data)
    }

    pub fn load_strict(path: &Path) -> std::io::Result<Self> {
        let mut data = Self::load_strict_unbounded(path)?;
        data.dedup_and_normalize_keys_unbounded();
        data.bound_limits();
        Ok(data)
    }

    /// R17-12 + R17-13 + R17-16: Validate & sanitize every individual entry WITHOUT collapsing duplicate
    /// `phrases`/`demotions` or 2-field/3-field `bigram_updated_ms` aliases so clear-watermark & tombstone
    /// filtering ALWAYS inspects each raw record's own timestamp BEFORE deduplication!
    pub fn sanitize_raw_entries_no_dedup(&mut self) {
        self.version = EVOLUTION_SCHEMA_VERSION;
        if self.cleared_at_ms < 0 {
            self.cleared_at_ms = 0;
        }
        // 1. Phrases (sanitize each item individually without collapsing duplicate words yet!)
        self.phrases.retain(|k, list| {
            list.retain_mut(|e| {
                if e.count == 0
                    || !is_safe_cjk_phrase(&e.word)
                    || !is_valid_py_key(k, e.word.chars().count())
                {
                    return false;
                }
                e.count = e.count.min(50_000);
                e.updated_at_ms = e.updated_at_ms.max(0);
                e.origin_ts_ms = e.origin_ts_ms.max(0);
                true
            });
            !list.is_empty()
        });

        // 2. Demotions (sanitize each item individually without collapsing duplicate words yet!)
        self.demotions.retain(|k, list| {
            if k.is_empty()
                || k.len() > MAX_PY_KEY_BYTES
                || k.chars().any(|c| c.is_control())
                || is_sensitive_forget_input(k)
            {
                return false;
            }
            list.retain_mut(|e| {
                if e.penalty == 0 || !is_safe_cjk_word(&e.word) {
                    return false;
                }
                e.penalty = e.penalty.min(MAX_DEMOTION_PENALTY);
                e.updated_at_ms = e.updated_at_ms.max(0);
                true
            });
            !list.is_empty()
        });
        self.demotion_cleared_ms.retain(|k, words| {
            if k.is_empty()
                || k.len() > MAX_PY_KEY_BYTES
                || k.chars().any(|c| c.is_control())
                || is_sensitive_forget_input(k)
            {
                return false;
            }
            words.retain(|w, ts| is_safe_cjk_word(w) && *ts > 0);
            !words.is_empty()
        });

        // 3. Word days
        self.word_days.retain(|k, d| is_safe_cjk_word(k) && *d > 0);

        // 4. App words + per-(app, word) timestamps (R25-07: keep RAW app keys un-normalized here so
        // Step 1 orphan pruning and Step 2/3 clear/tombstone filters evaluate exact raw keys BEFORE
        // case/path normalization in `dedup_and_normalize_keys_unbounded`!)
        self.app_words.retain(|app, words| {
            if normalize_app_key(app).is_none() {
                return false;
            }
            words.retain(|w, cnt| {
                if *cnt == 0 || !is_safe_cjk_word(w) {
                    return false;
                }
                *cnt = (*cnt).min(50_000);
                true
            });
            !words.is_empty()
        });
        let raw_apps_ref = &self.app_words;
        self.app_word_updated_ms.retain(|app, words| {
            if normalize_app_key(app).is_none() {
                return false;
            }
            let Some(live_app) = raw_apps_ref.get(app) else {
                return false;
            };
            words.retain(|w, ts| *ts > 0 && live_app.contains_key(w));
            !words.is_empty()
        });

        // 5. Tombstones (R17-16: drop any stale `forgotten_at_ms` whose epoch-day is older than `forgotten_words[k]`!)
        self.forgotten_words
            .retain(|k, d| is_valid_learnable_key(k) && !is_sensitive_forget_input(k) && *d > 0);
        let fg_ref = &self.forgotten_words;
        self.forgotten_at_ms.retain(|k, ts| {
            if *ts <= 0 {
                return false;
            }
            let Some(&fg_day) = fg_ref.get(k) else {
                return false;
            };
            let ts_day = (*ts / 86_400_000) as u32;
            ts_day >= fg_day
        });

        // 6. Per-record timestamps (keep raw bigram_updated_ms / bigram_prev_ts_ms keys un-collapsed until after per-key filter!)
        self.word_updated_ms
            .retain(|k, ts| is_valid_learnable_key(k) && !is_sensitive_forget_input(k) && *ts > 0);
        self.bigram_updated_ms
            .retain(|k, ts| *ts > 0 && normalize_bigram_key(k).is_some());
        self.bigram_prev_ts_ms
            .retain(|k, ts| *ts > 0 && normalize_bigram_key(k).is_some());
    }

    /// R17-12 + R17-13 + R25-07/08/09: Deduplicate surviving `phrases`/`demotions` and normalize surviving
    /// `app_words` & `bigram_updated_ms` keys via Whole-Record LWW strictly AFTER clear & tombstone filtering!
    pub fn dedup_and_normalize_keys_unbounded(&mut self) {
        self.phrases.retain(|_, list| {
            let mut by_word: BTreeMap<String, LearnedPhrase> = BTreeMap::new();
            for mut e in list.drain(..) {
                e.count = e.count.min(50_000);
                e.updated_at_ms = e.updated_at_ms.max(0);
                e.origin_ts_ms = e.origin_ts_ms.max(0);
                match by_word.get_mut(&e.word) {
                    Some(cur) => {
                        if phrase_lww_key(&e) > phrase_lww_key(cur) {
                            *cur = e;
                        }
                    }
                    None => {
                        by_word.insert(e.word.clone(), e);
                    }
                }
            }
            *list = by_word.into_values().collect();
            list.sort_by(|a, b| {
                b.count
                    .cmp(&a.count)
                    .then_with(|| b.last_day.cmp(&a.last_day))
                    .then_with(|| a.word.cmp(&b.word))
            });
            !list.is_empty()
        });

        self.demotions.retain(|_, list| {
            let mut by_word: BTreeMap<String, DemotedWord> = BTreeMap::new();
            for mut e in list.drain(..) {
                e.penalty = e.penalty.min(MAX_DEMOTION_PENALTY);
                e.updated_at_ms = e.updated_at_ms.max(0);
                match by_word.get_mut(&e.word) {
                    Some(cur) => {
                        if demotion_lww_key(&e) > demotion_lww_key(cur) {
                            *cur = e;
                        }
                    }
                    None => {
                        by_word.insert(e.word.clone(), e);
                    }
                }
            }
            *list = by_word.into_values().collect();
            list.sort_by(|a, b| {
                b.penalty
                    .cmp(&a.penalty)
                    .then_with(|| b.last_day.cmp(&a.last_day))
                    .then_with(|| a.word.cmp(&b.word))
            });
            !list.is_empty()
        });

        // R25-07: Normalize raw `app_words` + `app_word_updated_ms` keys via Whole-Record LWW!
        let old_app_ts = std::mem::take(&mut self.app_word_updated_ms);
        let mut norm_app_rec: BTreeMap<String, BTreeMap<String, (u32, i64)>> = BTreeMap::new();
        for (raw_app, words) in std::mem::take(&mut self.app_words) {
            let Some(norm_app) = normalize_app_key(&raw_app) else {
                continue;
            };
            let raw_ts_map = old_app_ts.get(&raw_app);
            let dst = norm_app_rec.entry(norm_app).or_default();
            for (w, cnt) in words {
                if cnt == 0 || !is_safe_cjk_word(&w) {
                    continue;
                }
                let c = cnt.min(50_000);
                let ts = raw_ts_map.and_then(|m| m.get(&w)).copied().unwrap_or(0).max(0);
                let cand_key = (record_order_key(ts, 0), ts, c);
                match dst.get_mut(&w) {
                    Some(cur) => {
                        let cur_key = (record_order_key(cur.1, 0), cur.1, cur.0);
                        if cand_key > cur_key {
                            *cur = (c, ts);
                        }
                    }
                    None => {
                        dst.insert(w, (c, ts));
                    }
                }
            }
        }
        let mut clean_apps: BTreeMap<String, BTreeMap<String, u32>> = BTreeMap::new();
        let mut clean_app_ts: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
        for (app, words) in norm_app_rec {
            if words.is_empty() {
                continue;
            }
            let mut w_map = BTreeMap::new();
            let mut t_map = BTreeMap::new();
            for (w, (c, ts)) in words {
                w_map.insert(w.clone(), c);
                if ts > 0 {
                    t_map.insert(w, ts);
                }
            }
            clean_apps.insert(app.clone(), w_map);
            if !t_map.is_empty() {
                clean_app_ts.insert(app, t_map);
            }
        }
        self.app_words = clean_apps;
        self.app_word_updated_ms = clean_app_ts;

        // Normalize raw bigram timestamps atomically as `(ts, prev_ts)` records by `effective_record_order_key`!
        let old_bg_prev = std::mem::take(&mut self.bigram_prev_ts_ms);
        let mut norm_bg: BTreeMap<String, (i64, i64)> = BTreeMap::new();
        for (k, ts) in std::mem::take(&mut self.bigram_updated_ms) {
            if ts <= 0 {
                continue;
            }
            if let Some(norm) = normalize_bigram_key(&k) {
                let prev_ts = old_bg_prev.get(&k).copied().unwrap_or(0).max(0);
                let cand_key = (
                    effective_record_order_key(ts, 0, prev_ts),
                    ts,
                    rank_origin_ts(prev_ts),
                );
                match norm_bg.get_mut(&norm) {
                    Some(cur) => {
                        let cur_key = (
                            effective_record_order_key(cur.0, 0, cur.1),
                            cur.0,
                            rank_origin_ts(cur.1),
                        );
                        if cand_key > cur_key {
                            *cur = (ts, prev_ts);
                        }
                    }
                    None => {
                        norm_bg.insert(norm, (ts, prev_ts));
                    }
                }
            }
        }
        let mut clean_bg_ts: BTreeMap<String, i64> = BTreeMap::new();
        let mut clean_bg_prev: BTreeMap<String, i64> = BTreeMap::new();
        for (norm, (ts, prev_ts)) in norm_bg {
            clean_bg_ts.insert(norm.clone(), ts);
            if prev_ts > 0 {
                clean_bg_prev.insert(norm, prev_ts);
            }
        }
        for (k, prev_ts) in old_bg_prev {
            if prev_ts <= 0 {
                continue;
            }
            if let Some(norm) = normalize_bigram_key(&k) {
                if !clean_bg_ts.contains_key(&norm) {
                    let slot = clean_bg_prev.entry(norm).or_insert(0);
                    if prev_ts > *slot {
                        *slot = prev_ts;
                    }
                }
            }
        }
        self.bigram_updated_ms = clean_bg_ts;
        self.bigram_prev_ts_ms = clean_bg_prev;
    }

    /// R16-07/08/09/16: Sanitize & deduplicate all keys/values WITHOUT truncating counts or timestamps.
    pub fn sanitize_keys_unbounded(&mut self) {
        self.sanitize_raw_entries_no_dedup();
        self.dedup_and_normalize_keys_unbounded();
    }

    /// R27-14 + R28-18 + R29-19: Perform purely structural hygiene on regenerable evolution tables
    /// WITHOUT premature arbitrary sub-table key caps (2500 phrases / 1200 demotions / 16 apps / 4096 days /
    /// 1536 bigrams) so associative CRDT merges NEVER drop surviving keys before the real 512 KiB /
    /// 4000-entry product storage budget in `try_bound_json_preserving_timestamps_ex`!
    pub fn bound_limits(&mut self) {
        self.phrases.retain(|_, v| !v.is_empty());
        self.demotions.retain(|_, v| !v.is_empty());
        self.demotion_cleared_ms.retain(|_, w| !w.is_empty());
        self.app_words.retain(|_, w| !w.is_empty());
        let apps_ref = &self.app_words;
        self.app_word_updated_ms.retain(|app, ws| {
            let Some(live_ws) = apps_ref.get(app) else {
                return false;
            };
            ws.retain(|w, _| live_ws.contains_key(w));
            !ws.is_empty()
        });
    }

    pub fn sanitize_and_bound(&mut self) {
        self.sanitize_keys_unbounded();
        self.bound_limits();
    }

    pub fn record_word_updated_ms(&mut self, word: &str, ts_ms: i64) {
        if !is_valid_learnable_key(word) || is_sensitive_forget_input(word) || ts_ms <= 0 {
            return;
        }
        let e = self.word_updated_ms.entry(word.to_string()).or_insert(0);
        if ts_ms > *e {
            *e = ts_ms;
        }
    }

    pub fn record_bigram_updated_ms(&mut self, bg_key: &str, ts_ms: i64) {
        let Some(norm_key) = normalize_bigram_key(bg_key) else {
            return;
        };
        if ts_ms <= 0 {
            return;
        }
        let e = self.bigram_updated_ms.entry(norm_key).or_insert(0);
        if ts_ms > *e {
            *e = ts_ms;
        }
    }

    /// R23-02: Persist the commit timestamp of a bigram's earliest constituent word (`prev_ts_ms`) so cross-clear
    /// bigrams (`prev@pre -> next@post` or vice versa) are dropped even after re-typing and flushing.
    pub fn record_bigram_prev_ts_ms(&mut self, bg_key: &str, prev_ts_ms: i64) {
        let Some(norm_key) = normalize_bigram_key(bg_key) else {
            return;
        };
        if prev_ts_ms <= 0 {
            return;
        }
        let e = self.bigram_prev_ts_ms.entry(norm_key).or_insert(0);
        if prev_ts_ms > *e {
            *e = prev_ts_ms;
        }
    }

    pub fn record_word_day(&mut self, word_simp: &str, day: u32) {
        if !is_safe_cjk_word(word_simp) || day == 0 {
            return;
        }
        let clean_day = day.min(MAX_VALID_EPOCH_DAY);
        self.word_days.insert(word_simp.to_string(), clean_day);
    }

    pub fn record_phrase_at_with_origin(
        &mut self,
        py_key: &str,
        word_simp: &str,
        delta: u32,
        day: u32,
        now_ms: i64,
        origin_ts_ms: i64,
    ) -> bool {
        if delta == 0 || !is_safe_cjk_phrase(word_simp) || !is_valid_py_key(py_key, word_simp.chars().count()) {
            return false;
        }
        // R24-07 + R25-12 + R28-14 + R29-16 + R30-13: Reject any phrase event whose causal origin
        // `eff_origin_ms` fails `self.cleared_at_ms` or `self.forgotten_words`/`forgotten_at_ms`
        // BEFORE mutating either `demotions` or `phrases` (keeping continuous & flushed counts identical)!
        let eff_ms = now_ms.max(self.cleared_at_ms).clamp(1, MAX_VALID_EPOCH_MS);
        let eff_origin_ms = if origin_ts_ms > 0 {
            origin_ts_ms.min(eff_ms)
        } else {
            eff_ms
        };
        if eff_origin_ms < self.cleared_at_ms {
            return false;
        }
        if let Some(&fd) = self.forgotten_words.get(word_simp) {
            let fms = self
                .forgotten_at_ms
                .get(word_simp)
                .copied()
                .filter(|&ts| ts > 0 && ((ts / 86_400_000) as u32) >= fd)
                .unwrap_or(0);
            if !survives_tombstone_order((eff_origin_ms, 1u8), fd, fms) {
                return false;
            }
        }
        {
            let mut cleared_any = false;
            if let Some(list) = self.demotions.get_mut(py_key) {
                let before = list.len();
                list.retain(|e| {
                    if e.word != word_simp {
                        return true;
                    }
                    entry_order_key(e.updated_at_ms, e.last_day) > (eff_origin_ms, 1u8)
                });
                cleared_any = list.len() != before;
                if list.is_empty() {
                    self.demotions.remove(py_key);
                }
            }
            if cleared_any {
                self.record_demotion_cleared_ms(py_key, word_simp, eff_origin_ms);
            }
        }
        let eff_day = day
            .min(MAX_VALID_EPOCH_DAY)
            .max(epoch_day_from_ms(eff_ms))
            .max(1);
        let list = self.phrases.entry(py_key.to_string()).or_default();
        if let Some(ex) = list.iter_mut().find(|e| e.word == word_simp) {
            ex.count = ex.count.saturating_add(delta).min(50_000);
            ex.last_day = ex.last_day.max(eff_day);
            ex.updated_at_ms = ex.updated_at_ms.max(eff_ms);
            ex.origin_ts_ms = ex.origin_ts_ms.max(eff_origin_ms);
        } else {
            list.push(LearnedPhrase {
                word: word_simp.to_string(),
                count: delta.min(50_000),
                last_day: eff_day,
                updated_at_ms: eff_ms,
                origin_ts_ms: eff_origin_ms,
            });
        }
        list.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| b.last_day.cmp(&a.last_day))
                .then_with(|| a.word.cmp(&b.word))
        });
        true
    }

    pub fn record_phrase_at(
        &mut self,
        py_key: &str,
        word_simp: &str,
        delta: u32,
        day: u32,
        now_ms: i64,
    ) -> bool {
        self.record_phrase_at_with_origin(py_key, word_simp, delta, day, now_ms, now_ms)
    }

    pub fn record_phrase(&mut self, py_key: &str, word_simp: &str, delta: u32, day: u32) -> bool {
        let now_ms = chrono::Utc::now()
            .timestamp_millis()
            .max(self.cleared_at_ms)
            .max(1);
        self.record_phrase_at(py_key, word_simp, delta, day, now_ms)
    }

    pub fn record_demotion_at(
        &mut self,
        py_key: &str,
        word_simp: &str,
        delta: u32,
        day: u32,
        now_ms: i64,
    ) -> bool {
        if delta == 0
            || py_key.is_empty()
            || py_key.len() > MAX_PY_KEY_BYTES
            || !is_safe_cjk_word(word_simp)
        {
            return false;
        }
        let prev_clr = self
            .demotion_cleared_ms
            .get(py_key)
            .and_then(|m| m.get(word_simp))
            .copied()
            .unwrap_or(0);
        // R28-17: Refuse to record a demotion if `prev_clr` is already at `MAX_VALID_EPOCH_MS` and
        // cannot be strictly exceeded (preventing a dead same-timestamp demotion & invalid pending_op)!
        let Some(min_after_clr) = prev_clr
            .checked_add(1)
            .filter(|&v| v <= MAX_VALID_EPOCH_MS)
        else {
            return false;
        };
        let eff_ms = now_ms
            .max(self.cleared_at_ms)
            .max(min_after_clr)
            .clamp(1, MAX_VALID_EPOCH_MS);
        let eff_day = day
            .min(MAX_VALID_EPOCH_DAY)
            .max(epoch_day_from_ms(eff_ms))
            .max(1);
        let list = self.demotions.entry(py_key.to_string()).or_default();
        if let Some(ex) = list.iter_mut().find(|e| e.word == word_simp) {
            ex.penalty = ex.penalty.saturating_add(delta).min(MAX_DEMOTION_PENALTY);
            ex.last_day = ex.last_day.max(eff_day);
            ex.updated_at_ms = ex.updated_at_ms.max(eff_ms);
        } else {
            list.push(DemotedWord {
                word: word_simp.to_string(),
                penalty: delta.min(MAX_DEMOTION_PENALTY),
                last_day: eff_day,
                updated_at_ms: eff_ms,
            });
        }
        list.sort_by(|a, b| {
            b.penalty
                .cmp(&a.penalty)
                .then_with(|| b.last_day.cmp(&a.last_day))
                .then_with(|| a.word.cmp(&b.word))
        });
        true
    }

    /// R27-17: Same as `record_demotion_at`, returning the exact effective timestamp applied so
    /// `pending_ops` replays with the identical timestamp instead of a pre-clamp wall clock!
    pub fn record_demotion_at_ts(
        &mut self,
        py_key: &str,
        word_simp: &str,
        delta: u32,
        day: u32,
        now_ms: i64,
    ) -> Option<i64> {
        if !self.record_demotion_at(py_key, word_simp, delta, day, now_ms) {
            return None;
        }
        self.demotions
            .get(py_key)
            .and_then(|list| list.iter().find(|e| e.word == word_simp))
            .map(|e| e.updated_at_ms)
    }

    pub fn record_demotion(&mut self, py_key: &str, word_simp: &str, delta: u32, day: u32) -> bool {
        let now_ms = chrono::Utc::now()
            .timestamp_millis()
            .max(self.cleared_at_ms)
            .max(1);
        self.record_demotion_at(py_key, word_simp, delta, day, now_ms)
    }

    /// R25-12: Record an explicit demotion-clear tombstone timestamp (used when clearing a live
    /// demotion or replaying `PendingLearnOpKind::ClearDemotion`) so older demotions from other
    /// devices never resurrect on merge.
    pub fn record_demotion_cleared_ms(&mut self, py_key: &str, word_simp: &str, ts_ms: i64) {
        if py_key.is_empty()
            || py_key.len() > MAX_PY_KEY_BYTES
            || py_key.chars().any(|c| c.is_control())
            || is_sensitive_forget_input(py_key)
            || !is_safe_cjk_word(word_simp)
        {
            return;
        }
        let eff_ms = ts_ms.max(self.cleared_at_ms).clamp(1, MAX_VALID_EPOCH_MS);
        let slot = self
            .demotion_cleared_ms
            .entry(py_key.to_string())
            .or_default()
            .entry(word_simp.to_string())
            .or_insert(0);
        if eff_ms > *slot {
            *slot = eff_ms;
        }
    }

    pub fn clear_demotion_at(&mut self, py_key: &str, word_simp: &str, now_ms: i64) -> bool {
        let mut prev_max_ts = 0i64;
        let removed = if let Some(list) = self.demotions.get_mut(py_key) {
            let before = list.len();
            for e in list.iter().filter(|e| e.word == word_simp) {
                let ord_ms = entry_order_key(e.updated_at_ms, e.last_day).0;
                if ord_ms > prev_max_ts {
                    prev_max_ts = ord_ms;
                }
            }
            list.retain(|e| e.word != word_simp);
            let rem = list.len() != before;
            if list.is_empty() {
                self.demotions.remove(py_key);
            }
            rem
        } else {
            false
        };
        if removed {
            let clr_ts = now_ms
                .max(self.cleared_at_ms)
                .max(prev_max_ts.saturating_add(1))
                .clamp(1, MAX_VALID_EPOCH_MS);
            self.record_demotion_cleared_ms(py_key, word_simp, clr_ts);
        }
        removed
    }

    /// R27-17: Clear a live demotion and return the exact effective tombstone timestamp recorded.
    pub fn clear_demotion_at_ts(&mut self, py_key: &str, word_simp: &str, now_ms: i64) -> Option<i64> {
        if !self.clear_demotion_at(py_key, word_simp, now_ms) {
            return None;
        }
        self.demotion_cleared_ms
            .get(py_key)
            .and_then(|m| m.get(word_simp))
            .copied()
    }

    pub fn clear_demotion(&mut self, py_key: &str, word_simp: &str) -> bool {
        let now_ms = chrono::Utc::now()
            .timestamp_millis()
            .max(self.cleared_at_ms)
            .clamp(1, MAX_VALID_EPOCH_MS);
        self.clear_demotion_at(py_key, word_simp, now_ms)
    }

    pub fn record_app_word_at(&mut self, app_id: &str, word_simp: &str, now_ms: i64) -> bool {
        if !is_safe_cjk_word(word_simp) {
            return false;
        }
        let Some(norm_app) = normalize_app_key(app_id) else {
            return false;
        };
        let eff_ms = now_ms.max(self.cleared_at_ms).max(1);
        let words = self.app_words.entry(norm_app.clone()).or_default();
        let c = words.entry(word_simp.to_string()).or_insert(0);
        *c = c.saturating_add(1).min(50_000);
        let ts_map = self.app_word_updated_ms.entry(norm_app).or_default();
        let ts_slot = ts_map.entry(word_simp.to_string()).or_insert(0);
        if eff_ms > *ts_slot {
            *ts_slot = eff_ms;
        }
        if words.len() > MAX_WORDS_PER_APP + 16 || self.app_words.len() > MAX_APP_DOMAINS + 4 {
            self.sanitize_and_bound();
        }
        true
    }

    pub fn record_app_word(&mut self, app_id: &str, word_simp: &str) -> bool {
        let now_ms = chrono::Utc::now()
            .timestamp_millis()
            .max(self.cleared_at_ms)
            .max(1);
        self.record_app_word_at(app_id, word_simp, now_ms)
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
        let mut max_existing_ts = 0i64;
        for list in self.phrases.values() {
            for e in list.iter().filter(|e| e.word == word_simp) {
                max_existing_ts = max_existing_ts.max(entry_order_key(e.updated_at_ms, e.last_day).0);
            }
        }
        for list in self.demotions.values() {
            for e in list.iter().filter(|e| e.word == word_simp) {
                max_existing_ts = max_existing_ts.max(entry_order_key(e.updated_at_ms, e.last_day).0);
            }
        }
        // R26-22: Fold any existing `demotion_cleared_ms` timestamps for `word_simp` into
        // `max_existing_ts` BEFORE removing them so the resulting forget tombstone dominates every
        // demotion those clears previously suppressed!
        for words in self.demotion_cleared_ms.values() {
            if let Some(&ms) = words.get(word_simp) {
                max_existing_ts = max_existing_ts.max(ms);
            }
        }
        if let Some(&d) = self.word_days.get(word_simp) {
            max_existing_ts = max_existing_ts.max((d as i64).saturating_mul(86_400_000));
        }
        if let Some(&ms) = self.word_updated_ms.get(word_simp) {
            max_existing_ts = max_existing_ts.max(ms);
        }
        for ws in self.app_word_updated_ms.values() {
            if let Some(&ms) = ws.get(word_simp) {
                max_existing_ts = max_existing_ts.max(ms);
            }
        }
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
        self.demotion_cleared_ms.retain(|_, words| {
            if words.remove(word_simp).is_some() {
                changed = true;
            }
            !words.is_empty()
        });
        if self.word_days.remove(word_simp).is_some() {
            changed = true;
        }
        if self.word_updated_ms.remove(word_simp).is_some() {
            changed = true;
        }
        let bg_ts_before = self.bigram_updated_ms.len();
        self.bigram_updated_ms.retain(|k, ts| {
            let mut it = k.split('\t');
            let touches = match (it.next(), it.next(), it.next()) {
                (Some(_ns), Some(prev), Some(next)) => prev == word_simp || next == word_simp,
                (Some(prev), Some(next), None) => prev == word_simp || next == word_simp,
                _ => false,
            };
            if touches {
                max_existing_ts = max_existing_ts.max(*ts);
                false
            } else {
                true
            }
        });
        if self.bigram_updated_ms.len() != bg_ts_before {
            changed = true;
        }
        let bg_prev_before = self.bigram_prev_ts_ms.len();
        self.bigram_prev_ts_ms.retain(|k, _| {
            let mut it = k.split('\t');
            match (it.next(), it.next(), it.next()) {
                (Some(_ns), Some(prev), Some(next)) => prev != word_simp && next != word_simp,
                (Some(prev), Some(next), None) => prev != word_simp && next != word_simp,
                _ => true,
            }
        });
        if self.bigram_prev_ts_ms.len() != bg_prev_before {
            changed = true;
        }
        self.app_words.retain(|_, words| {
            if words.remove(word_simp).is_some() {
                changed = true;
            }
            !words.is_empty()
        });
        self.app_word_updated_ms.retain(|_, words| {
            if words.remove(word_simp).is_some() {
                changed = true;
            }
            !words.is_empty()
        });
        // SYNC09 + R4-16 + R6-19 + R16-15 + R25-05: Emit tombstones with millisecond epoch timestamp
        // monotonically >= any existing local mutation timestamp for `word_simp`!
        if is_valid_learnable_key(word_simp) && !is_sensitive_forget_input(word_simp) {
            let now_ms = chrono::Utc::now()
                .timestamp_millis()
                .max(self.cleared_at_ms)
                .max(max_existing_ts)
                .clamp(1, MAX_VALID_EPOCH_MS);
            let today = epoch_day_from_ms(now_ms)
                .max(today_epoch_day().min(MAX_VALID_EPOCH_DAY))
                .max(1);
            if merge_tombstone_entry(
                &mut self.forgotten_words,
                &mut self.forgotten_at_ms,
                word_simp,
                today,
                Some(now_ms),
            ) {
                changed = true;
            }
        }
        changed
    }

    /// R4-16: Checked variant of `forget_word` that verifies the resulting evolution JSON still fits within
    /// `MAX_EVOLUTION_FILE_BYTES` (512 KiB) BEFORE mutating `self` — never silently truncating tombstones!
    pub fn try_forget_word(&mut self, word_simp: &str) -> std::io::Result<bool> {
        let mut candidate = self.clone();
        let changed = candidate.forget_word(word_simp);
        if changed {
            let _ = candidate.to_bounded_json_vec()?;
            *self = candidate;
        }
        Ok(changed)
    }

    /// R4-18 + R25-05/06/12: Filter ONE side's own `(user_freq, user_bigrams, self)` strictly against
    /// the combined `(forgotten, forgotten_at_ms, demotion_cleared_ms)` tombstones using unified total order!
    pub fn apply_external_tombstones_to_side(
        &mut self,
        forgotten: &BTreeMap<String, u32>,
        user_freq: &mut HashMap<String, u32>,
        user_bigrams: &mut HashMap<String, u32>,
    ) {
        let empty_ms = BTreeMap::new();
        let empty_dclr = BTreeMap::new();
        self.apply_external_tombstones_to_side_inner(
            forgotten,
            &empty_ms,
            &empty_dclr,
            user_freq,
            Some(user_bigrams),
        );
    }

    pub fn apply_external_tombstones_to_side_without_bigrams_full(
        &mut self,
        forgotten: &BTreeMap<String, u32>,
        forgotten_at_ms: &BTreeMap<String, i64>,
        demotion_cleared_ms: &BTreeMap<String, BTreeMap<String, i64>>,
        user_freq: &mut HashMap<String, u32>,
    ) {
        self.apply_external_tombstones_to_side_inner(
            forgotten,
            forgotten_at_ms,
            demotion_cleared_ms,
            user_freq,
            None,
        );
    }

    fn apply_external_tombstones_to_side_inner(
        &mut self,
        forgotten: &BTreeMap<String, u32>,
        forgotten_at_ms: &BTreeMap<String, i64>,
        demotion_cleared_ms: &BTreeMap<String, BTreeMap<String, i64>>,
        user_freq: &mut HashMap<String, u32>,
        user_bigrams_opt: Option<&mut HashMap<String, u32>>,
    ) {
        if forgotten.is_empty() && demotion_cleared_ms.is_empty() {
            return;
        }
        let fg_for = |w: &str| -> (u32, i64) {
            let Some(&d) = forgotten.get(w) else {
                return (0, 0);
            };
            let ms = forgotten_at_ms
                .get(w)
                .copied()
                .filter(|&ts| ts > 0 && ((ts / 86_400_000) as u32) >= d)
                .unwrap_or(0);
            (d, ms)
        };

        let mut side_dead_words: std::collections::HashSet<String> = std::collections::HashSet::new();
        for (word, &f_day) in forgotten {
            let (_, f_ms) = fg_for(word);
            let w_day = self.word_days.get(word).copied().unwrap_or(0);
            let w_ms = self.word_updated_ms.get(word).copied().unwrap_or(0);
            if !survives_tombstone_order(record_order_key(w_ms, w_day), f_day, f_ms) {
                side_dead_words.insert(word.clone());
            }
        }
        if !side_dead_words.is_empty() {
            user_freq.retain(|w, _| !side_dead_words.contains(w));
            self.word_days.retain(|w, _| !side_dead_words.contains(w));
            self.word_updated_ms.retain(|w, _| !side_dead_words.contains(w));
        }
        // R25-06 + R25-07: Evaluate EACH raw `(app, word)` against `forgotten` using its OWN
        // `app_word_updated_ms[app][word]` (never borrowing `word_updated_ms[word]`)!
        if !forgotten.is_empty() {
            let app_ts_ref = &self.app_word_updated_ms;
            self.app_words.retain(|raw_app, words| {
                words.retain(|w, _| {
                    if side_dead_words.contains(w) {
                        return false;
                    }
                    let (f_day, f_ms) = fg_for(w);
                    if f_day == 0 {
                        return true;
                    }
                    let a_ms = app_ts_ref
                        .get(raw_app)
                        .and_then(|m| m.get(w))
                        .copied()
                        .unwrap_or(0);
                    survives_tombstone_order(record_order_key(a_ms, 0), f_day, f_ms)
                });
                !words.is_empty()
            });
            let apps_ref = &self.app_words;
            self.app_word_updated_ms.retain(|raw_app, words| {
                let Some(live_ws) = apps_ref.get(raw_app) else {
                    return false;
                };
                words.retain(|w, _| live_ws.contains_key(w));
                !words.is_empty()
            });
        }
        if let Some(user_bigrams) = user_bigrams_opt {
            if !forgotten.is_empty() {
                let bg_ts = &self.bigram_updated_ms;
                let bg_prev = &self.bigram_prev_ts_ms;
                user_bigrams.retain(|k, _| {
                    let b_ms = bg_ts.get(k).copied().unwrap_or(0);
                    let p_ms = bg_prev.get(k).copied().unwrap_or(0);
                    let ord = effective_record_order_key(b_ms, 0, p_ms);
                    let mut it = k.split('\t');
                    match (it.next(), it.next(), it.next()) {
                        (Some(_ns), Some(prev), Some(next)) => {
                            let (pd, pm) = fg_for(prev);
                            let (nd, nm) = fg_for(next);
                            survives_tombstone_order(ord, pd, pm)
                                && survives_tombstone_order(ord, nd, nm)
                        }
                        (Some(prev), Some(next), None) => {
                            let (pd, pm) = fg_for(prev);
                            let (nd, nm) = fg_for(next);
                            survives_tombstone_order(ord, pd, pm)
                                && survives_tombstone_order(ord, nd, nm)
                        }
                        _ => true,
                    }
                });
                self.bigram_updated_ms
                    .retain(|k, _| user_bigrams.contains_key(k));
                self.bigram_prev_ts_ms
                    .retain(|k, _| user_bigrams.contains_key(k));
            }
        }
        if !forgotten.is_empty() {
            self.phrases.retain(|_, list| {
                list.retain(|e| {
                    let (f_day, f_ms) = fg_for(&e.word);
                    let ord = effective_record_order_key(e.updated_at_ms, e.last_day, e.origin_ts_ms);
                    survives_tombstone_order(ord, f_day, f_ms)
                });
                !list.is_empty()
            });
            self.demotion_cleared_ms.retain(|_, words| {
                words.retain(|w, ts| {
                    let (f_day, f_ms) = fg_for(w);
                    survives_tombstone_order((*ts, 1u8), f_day, f_ms)
                });
                !words.is_empty()
            });
        }
        self.demotions.retain(|py, list| {
            let clr_for_py = demotion_cleared_ms.get(py);
            list.retain(|e| {
                let ord = entry_order_key(e.updated_at_ms, e.last_day);
                let (f_day, f_ms) = fg_for(&e.word);
                if !survives_tombstone_order(ord, f_day, f_ms) {
                    return false;
                }
                if let Some(&clr_ms) = clr_for_py.and_then(|m| m.get(&e.word)) {
                    if ord <= (clr_ms, 1u8) {
                        return false;
                    }
                }
                true
            });
            !list.is_empty()
        });
    }

    /// R18-01: Apply tombstones to non-bigram side tables ONLY (leaving caller's raw `bigram_updated_ms` intact!).
    pub fn apply_external_tombstones_to_side_without_bigrams(
        &mut self,
        forgotten: &BTreeMap<String, u32>,
        user_freq: &mut HashMap<String, u32>,
    ) {
        let empty_ms = BTreeMap::new();
        let empty_dclr = BTreeMap::new();
        self.apply_external_tombstones_to_side_inner(
            forgotten,
            &empty_ms,
            &empty_dclr,
            user_freq,
            None,
        );
    }

    /// PERF03 + R4-18 + R25-05/06/12: Single O(N) pass anti-resurrection tombstone application across all maps.
    pub fn apply_tombstones_to_maps(
        &mut self,
        user_freq: &mut HashMap<String, u32>,
        user_bigrams: &mut HashMap<String, u32>,
    ) {
        if self.forgotten_words.is_empty() && self.demotion_cleared_ms.is_empty() {
            return;
        }
        let forgotten = self.forgotten_words.clone();
        let forgotten_ms = self.forgotten_at_ms.clone();
        let demotion_clr = self.demotion_cleared_ms.clone();
        self.apply_external_tombstones_to_side_inner(
            &forgotten,
            &forgotten_ms,
            &demotion_clr,
            user_freq,
            Some(user_bigrams),
        );
    }

    /// R16-09/16 + R25-04..R25-12: Whole-Record LWW merge of `other` into `self` WITHOUT prematurely
    /// bounding timestamps/maps so callers can prune timestamps to surviving `freq`/`bigrams` keys FIRST!
    pub fn merge_from_unbounded(&mut self, other: &UserEvolutionData) -> usize {
        let mut merged = 0usize;
        for (py, list) in &other.phrases {
            for e in list {
                if !is_safe_cjk_phrase(&e.word) || !is_valid_py_key(py, e.word.chars().count()) || e.count == 0 {
                    continue;
                }
                let mut cand = e.clone();
                cand.count = cand.count.min(50_000);
                cand.updated_at_ms = cand.updated_at_ms.max(0);
                cand.origin_ts_ms = cand.origin_ts_ms.max(0);
                let dst = self.phrases.entry(py.clone()).or_default();
                if let Some(ex) = dst.iter_mut().find(|x| x.word == cand.word) {
                    if phrase_lww_key(&cand) > phrase_lww_key(ex) {
                        *ex = cand;
                        merged += 1;
                    }
                } else {
                    dst.push(cand);
                    merged += 1;
                }
            }
        }
        for (py, list) in &other.demotions {
            if py.is_empty()
                || py.len() > MAX_PY_KEY_BYTES
                || py.chars().any(|c| c.is_control())
                || is_sensitive_forget_input(py)
            {
                continue;
            }
            for e in list {
                if !is_safe_cjk_word(&e.word) || e.penalty == 0 {
                    continue;
                }
                let mut cand = e.clone();
                cand.penalty = cand.penalty.min(MAX_DEMOTION_PENALTY);
                cand.updated_at_ms = cand.updated_at_ms.max(0);
                let dst = self.demotions.entry(py.clone()).or_default();
                if let Some(ex) = dst.iter_mut().find(|x| x.word == cand.word) {
                    if demotion_lww_key(&cand) > demotion_lww_key(ex) {
                        *ex = cand;
                        merged += 1;
                    }
                } else {
                    dst.push(cand);
                    merged += 1;
                }
            }
        }
        for (py, words) in &other.demotion_cleared_ms {
            if py.is_empty()
                || py.len() > MAX_PY_KEY_BYTES
                || py.chars().any(|c| c.is_control())
                || is_sensitive_forget_input(py)
            {
                continue;
            }
            let dst = self.demotion_cleared_ms.entry(py.clone()).or_default();
            for (w, &ts) in words {
                if is_safe_cjk_word(w) && ts > 0 {
                    let cur = dst.entry(w.clone()).or_insert(0);
                    if ts > *cur {
                        *cur = ts;
                        merged += 1;
                    }
                }
            }
        }
        // Merge `(word_updated_ms[w], word_days[w])` atomically by `record_order_key`!
        let mut all_word_keys: std::collections::BTreeSet<&String> = std::collections::BTreeSet::new();
        for k in other.word_days.keys() {
            all_word_keys.insert(k);
        }
        for k in other.word_updated_ms.keys() {
            all_word_keys.insert(k);
        }
        for w in all_word_keys {
            let other_d = other.word_days.get(w).copied().filter(|&d| d > 0 && is_safe_cjk_word(w)).unwrap_or(0);
            let other_ms = other.word_updated_ms.get(w).copied().filter(|&ts| ts > 0 && is_safe_user_freq_key(w)).unwrap_or(0);
            if other_d == 0 && other_ms == 0 {
                continue;
            }
            let cur_d = self.word_days.get(w).copied().unwrap_or(0);
            let cur_ms = self.word_updated_ms.get(w).copied().unwrap_or(0);
            let other_ord = (record_order_key(other_ms, other_d), other_ms, other_d);
            let cur_ord = (record_order_key(cur_ms, cur_d), cur_ms, cur_d);
            if other_ord > cur_ord {
                if other_d > 0 {
                    self.word_days.insert(w.clone(), other_d);
                } else {
                    self.word_days.remove(w);
                }
                if other_ms > 0 {
                    self.word_updated_ms.insert(w.clone(), other_ms);
                } else {
                    self.word_updated_ms.remove(w);
                }
                merged += 1;
            }
        }
        // Merge `(app_words[app][w], app_word_updated_ms[app][w])` atomically via Whole-Record LWW!
        for (app, words) in &other.app_words {
            let Some(norm_app) = normalize_app_key(app) else {
                continue;
            };
            let other_ts_map = other.app_word_updated_ms.get(app);
            for (w, &cnt) in words {
                if cnt == 0 || !is_safe_cjk_word(w) {
                    continue;
                }
                let cand_c = cnt.min(50_000);
                let cand_ts = other_ts_map.and_then(|m| m.get(w)).copied().unwrap_or(0).max(0);
                let cur_c = self
                    .app_words
                    .get(&norm_app)
                    .and_then(|m| m.get(w))
                    .copied()
                    .unwrap_or(0);
                let cur_ts = self
                    .app_word_updated_ms
                    .get(&norm_app)
                    .and_then(|m| m.get(w))
                    .copied()
                    .unwrap_or(0);
                let cand_key = (record_order_key(cand_ts, 0), cand_ts, cand_c);
                let cur_key = (record_order_key(cur_ts, 0), cur_ts, cur_c);
                if cur_c == 0 || cand_key > cur_key {
                    self.app_words
                        .entry(norm_app.clone())
                        .or_default()
                        .insert(w.clone(), cand_c);
                    if cand_ts > 0 {
                        self.app_word_updated_ms
                            .entry(norm_app.clone())
                            .or_default()
                            .insert(w.clone(), cand_ts);
                    } else if let Some(m) = self.app_word_updated_ms.get_mut(&norm_app) {
                        m.remove(w);
                    }
                    merged += 1;
                }
            }
        }
        // R17-16 + R25-05: Merge `(forgotten_words[w], forgotten_at_ms[w])` atomically via `tombstone_order_key`!
        for (w, &other_day) in &other.forgotten_words {
            let other_ms = other.forgotten_at_ms.get(w).copied();
            if merge_tombstone_entry(
                &mut self.forgotten_words,
                &mut self.forgotten_at_ms,
                w,
                other_day,
                other_ms,
            ) {
                merged += 1;
            }
        }
        // Merge `(bigram_updated_ms[k], bigram_prev_ts_ms[k])` atomically via `effective_record_order_key`!
        for (bg, &ts) in &other.bigram_updated_ms {
            if ts <= 0 {
                continue;
            }
            if let Some(norm) = normalize_bigram_key(bg) {
                let other_prev = other.bigram_prev_ts_ms.get(bg).copied().unwrap_or(0).max(0);
                let cur_ts = self.bigram_updated_ms.get(&norm).copied().unwrap_or(0);
                let cur_prev = self.bigram_prev_ts_ms.get(&norm).copied().unwrap_or(0);
                let cand_key = (
                    effective_record_order_key(ts, 0, other_prev),
                    ts,
                    rank_origin_ts(other_prev),
                );
                let cur_key = (
                    effective_record_order_key(cur_ts, 0, cur_prev),
                    cur_ts,
                    rank_origin_ts(cur_prev),
                );
                if cur_ts == 0 || cand_key > cur_key {
                    self.bigram_updated_ms.insert(norm.clone(), ts);
                    if other_prev > 0 {
                        self.bigram_prev_ts_ms.insert(norm, other_prev);
                    } else {
                        self.bigram_prev_ts_ms.remove(&norm);
                    }
                    merged += 1;
                }
            }
        }
        for (bg, &prev_ts) in &other.bigram_prev_ts_ms {
            if prev_ts <= 0 {
                continue;
            }
            if let Some(norm) = normalize_bigram_key(bg) {
                if !self.bigram_updated_ms.contains_key(&norm) {
                    let cur = self.bigram_prev_ts_ms.entry(norm).or_insert(0);
                    if prev_ts > *cur {
                        *cur = prev_ts;
                        merged += 1;
                    }
                }
            }
        }
        if other.cleared_at_ms > self.cleared_at_ms {
            self.cleared_at_ms = other.cleared_at_ms;
            merged += 1;
        }
        if merged > 0 {
            self.sanitize_keys_unbounded();
        }
        merged
    }

    pub fn merge_from(&mut self, other: &UserEvolutionData) -> usize {
        let merged = self.merge_from_unbounded(other);
        if merged > 0 {
            self.bound_limits();
        }
        merged
    }

    /// R17-08 + R18-06 + R18-07: Trim ONLY regenerable non-critical tables (`phrases`, `demotions`, `app_words`,
    /// and non-protected `word_days`) while preserving 100% of `word_updated_ms`, `bigram_updated_ms`,
    /// `forgotten_words`, `forgotten_at_ms` (`R18-06`), AND any `word_days` in `protected_word_days` (`R18-07`)!
    /// Returns `Ok(Some(bytes))` if within 512 KiB, or `Ok(None)` if caller must jointly shrink `freq`/`bigrams`!
    pub fn try_bound_json_preserving_timestamps_ex(
        &mut self,
        protected_word_days: &std::collections::HashSet<String>,
    ) -> std::io::Result<Option<Vec<u8>>> {
        self.sanitize_and_bound();
        let limit = MAX_EVOLUTION_FILE_BYTES as usize;
        let to_io = |e: serde_json::Error| std::io::Error::new(std::io::ErrorKind::InvalidData, e);
        let mut bytes = serde_json::to_vec(self).map_err(to_io)?;
        if bytes.len() <= limit {
            return Ok(Some(bytes));
        }
        let now = today_epoch_day();
        for round in 0..12 {
            if bytes.len() <= limit {
                return Ok(Some(bytes));
            }
            let trim_down_to_zero = round >= 9;
            if !self.phrases.is_empty() {
                if trim_down_to_zero {
                    self.phrases.clear();
                } else {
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
            }
            if !self.demotions.is_empty() {
                if trim_down_to_zero {
                    self.demotions.clear();
                } else {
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
            }
            // R26-20: NEVER trim or drop `demotion_cleared_ms` — protect demotion-clear tombstones
            // with the exact same fail-closed guarantee as `forgotten_words` / `forgotten_at_ms`!
            // R18-07: NEVER drop `word_days` entries in `protected_word_days` (legacy untimestamped words
            // relying on day-level activity to survive tombstones!); only trim non-protected `word_days`!
            if !self.word_days.is_empty() {
                let mut protected: BTreeMap<String, u32> = BTreeMap::new();
                let mut trimmable: Vec<(String, u32)> = Vec::new();
                for (k, &v) in &self.word_days {
                    if protected_word_days.contains(k) {
                        protected.insert(k.clone(), v);
                    } else {
                        trimmable.push((k.clone(), v));
                    }
                }
                if !trimmable.is_empty() {
                    if !trim_down_to_zero {
                        let target = (trimmable.len() * 3) / 4;
                        trimmable.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                        trimmable.truncate(target);
                        for (k, v) in trimmable {
                            protected.insert(k, v);
                        }
                    }
                    self.word_days = protected;
                }
            }
            if !self.app_words.is_empty() {
                if trim_down_to_zero {
                    self.app_words.clear();
                    self.app_word_updated_ms.clear();
                } else {
                    for words in self.app_words.values_mut() {
                        let target = (words.len() * 3) / 4;
                        let mut pairs: Vec<(String, u32)> = words.iter().map(|(k, &v)| (k.clone(), v)).collect();
                        pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                        pairs.truncate(target);
                        *words = pairs.into_iter().collect();
                    }
                    self.app_words.retain(|_, w| !w.is_empty());
                    let apps_ref = &self.app_words;
                    self.app_word_updated_ms.retain(|app, ws| {
                        let Some(live_ws) = apps_ref.get(app) else {
                            return false;
                        };
                        ws.retain(|w, _| live_ws.contains_key(w));
                        !ws.is_empty()
                    });
                }
            } else if !self.app_word_updated_ms.is_empty() {
                self.app_word_updated_ms.clear();
            }
            // R18-06: NEVER drop `forgotten_at_ms`! Same-day cross-device clear+forget reconciliation requires
            // exact millisecond timestamps; if tombstones exceed 512 KiB, caller must shrink counts or fail closed!
            bytes = serde_json::to_vec(self).map_err(to_io)?;
        }
        if bytes.len() <= limit {
            Ok(Some(bytes))
        } else {
            Ok(None)
        }
    }

    pub fn try_bound_json_preserving_timestamps(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        self.try_bound_json_preserving_timestamps_ex(&std::collections::HashSet::new())
    }

    /// R2-D05 + PERF02: Serialize strictly within `MAX_EVOLUTION_FILE_BYTES` (512 KiB) by deterministically
    /// trimming non-timestamp tables first, then timestamps if called standalone, and FAILING CLOSED if tombstones alone exceed 512 KiB.
    pub fn to_bounded_json_vec(&mut self) -> std::io::Result<Vec<u8>> {
        if let Some(bytes) = self.try_bound_json_preserving_timestamps()? {
            return Ok(bytes);
        }
        let limit = MAX_EVOLUTION_FILE_BYTES as usize;
        let to_io = |e: serde_json::Error| std::io::Error::new(std::io::ErrorKind::InvalidData, e);
        let mut bytes = serde_json::to_vec(self).map_err(to_io)?;
        for round in 0..12 {
            if bytes.len() <= limit {
                return Ok(bytes);
            }
            let trim_down_to_zero = round >= 9;
            if !self.word_updated_ms.is_empty() {
                if trim_down_to_zero {
                    self.word_updated_ms.clear();
                } else {
                    let target = (self.word_updated_ms.len() * 3) / 4;
                    let mut pairs: Vec<(String, i64)> = self.word_updated_ms.iter().map(|(k, &v)| (k.clone(), v)).collect();
                    pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                    pairs.truncate(target);
                    self.word_updated_ms = pairs.into_iter().collect();
                }
            }
            if !self.bigram_updated_ms.is_empty() {
                if trim_down_to_zero {
                    self.bigram_updated_ms.clear();
                    self.bigram_prev_ts_ms.clear();
                } else {
                    let target = (self.bigram_updated_ms.len() * 3) / 4;
                    let mut pairs: Vec<(String, i64)> = self.bigram_updated_ms.iter().map(|(k, &v)| (k.clone(), v)).collect();
                    pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                    pairs.truncate(target);
                    self.bigram_updated_ms = pairs.into_iter().collect();
                    self.bigram_prev_ts_ms
                        .retain(|k, _| self.bigram_updated_ms.contains_key(k));
                }
            } else if !self.bigram_prev_ts_ms.is_empty() {
                self.bigram_prev_ts_ms.clear();
            }
            bytes = serde_json::to_vec(self).map_err(to_io)?;
        }
        if bytes.len() > limit {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "evolution JSON ({} B, forgotten_words={}) exceeds {} B limit; refusing to drop tombstones",
                    bytes.len(),
                    self.forgotten_words.len(),
                    limit
                ),
            ));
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
