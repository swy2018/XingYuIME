//! Native-grade Zero-Copy Mobile English IME Engine (`shared/dicts/xingyu_en.xyen`, format `XYEN` v1).
//!
//! Embedded in `__DATA_CONST` via `include_bytes!` (zero dirty heap RAM on iOS/Android):
//! - 120,000 mobile-calibrated English words (AOSP LatinIME Apache-2.0 + SymSpell MIT + modern tech/contractions)
//! - Contraction & classic typo shortcuts (`dont` -> `don't`, `im` -> `I'm`, `teh` -> `the`, `recieve` -> `receive`)
//! - SymSpell 1-delete inverted index (237k entries) + QWERTY keyboard-proximity weighted Damerau-Levenshtein
//! - 72k+ real English bigrams + curated 2-word trigram continuations for contextual next-word prediction
//! - Sub-0.05 ms English next-letter probability weights `[f32; 26]` for adaptive 26-key hitboxes
//!
//! NOTE: Desktop PC/macOS ASCII mode remains pure direct passthrough unless `mobile_en_composing` is explicitly enabled.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::lm_store::fnv1a_64;

static XYEN_BYTES: &[u8] = include_bytes!("../../../shared/dicts/xingyu_en.xyen");
static EN_STORE: OnceLock<Option<EnStore>> = OnceLock::new();

#[inline]
fn read_u16(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

#[inline]
fn read_u32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline]
fn read_u64(buf: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ])
}

#[derive(Clone, Copy)]
struct Sec {
    off: usize,
    cnt: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct EnWordEntry {
    pub word: &'static str,
    pub flags: u8,
    pub freq_q16: u16,
}

impl EnWordEntry {
    #[inline]
    pub fn has_upper(self) -> bool {
        (self.flags & 1) != 0
    }
    #[inline]
    pub fn is_contraction(self) -> bool {
        (self.flags & 2) != 0
    }
    #[inline]
    pub fn is_common(self) -> bool {
        (self.flags & 4) != 0
    }
}

pub struct EnStore {
    data: &'static [u8],
    str_pool: &'static [u8],
    words: Sec,       // 8B: off(u32), len(u8), flags(u8), freq_q16(u16) — sorted by ASCII lower
    shortcuts: Sec,   // 12B: key_hash(u64), word_idx(u32)
    symspell_del: Sec,// 12B: del_hash(u64), word_idx(u32)
    bigrams: Sec,     // 14B: prev_hash(u64), next_word_idx(u32), score_q16(u16)
    trigrams: Sec,    // 16B: ctx_hash(u64), str_off(u32), str_len(u32)
}

impl EnStore {
    pub fn global() -> Option<&'static EnStore> {
        EN_STORE.get_or_init(|| Self::parse(XYEN_BYTES)).as_ref()
    }

    fn parse(data: &'static [u8]) -> Option<Self> {
        if data.len() < 96 || &data[0..4] != b"XYEN" {
            return None;
        }
        if read_u32(data, 4) != 1 {
            return None;
        }
        let read_sec = |idx: usize, elem: usize| -> Option<Sec> {
            let base = 16 + idx * 8;
            let off = read_u32(data, base) as usize;
            let cnt = read_u32(data, base + 4) as usize;
            if cnt == 0 {
                return Some(Sec { off: 0, cnt: 0 });
            }
            let bytes = cnt.checked_mul(elem)?;
            if off.checked_add(bytes)? > data.len() {
                return None;
            }
            Some(Sec { off, cnt })
        };
        let s0 = read_sec(0, 1)?;
        let str_pool = if s0.cnt > 0 {
            &data[s0.off..s0.off + s0.cnt]
        } else {
            &[]
        };
        Some(Self {
            data,
            str_pool,
            words: read_sec(1, 8)?,
            shortcuts: read_sec(2, 12)?,
            symspell_del: read_sec(3, 12)?,
            bigrams: read_sec(4, 14)?,
            trigrams: read_sec(5, 16)?,
        })
    }

    #[inline]
    fn pool_str(&self, off: usize, len: usize) -> Option<&'static str> {
        let end = off.checked_add(len)?;
        if end > self.str_pool.len() {
            return None;
        }
        std::str::from_utf8(&self.str_pool[off..end]).ok()
    }

    #[inline]
    pub fn word_at(&self, idx: usize) -> Option<EnWordEntry> {
        if idx >= self.words.cnt {
            return None;
        }
        let base = self.words.off + idx * 8;
        let off = read_u32(self.data, base) as usize;
        let len = self.data[base + 4] as usize;
        let flags = self.data[base + 5];
        let freq_q16 = read_u16(self.data, base + 6);
        let word = self.pool_str(off, len)?;
        Some(EnWordEntry {
            word,
            flags,
            freq_q16,
        })
    }

    #[inline]
    fn cmp_ascii_lower(word: &str, target_lower: &str) -> Ordering {
        let mut a = word.bytes().map(|b| b.to_ascii_lowercase());
        let mut b = target_lower.bytes();
        loop {
            match (a.next(), b.next()) {
                (Some(x), Some(y)) => match x.cmp(&y) {
                    Ordering::Equal => continue,
                    ord => return ord,
                },
                (None, None) => return Ordering::Equal,
                (None, Some(_)) => return Ordering::Less,
                (Some(_), None) => return Ordering::Greater,
            }
        }
    }

    fn lower_bound_word(&self, prefix_lower: &str) -> usize {
        let mut lo = 0usize;
        let mut hi = self.words.cnt;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let Some(e) = self.word_at(mid) else {
                break;
            };
            if Self::cmp_ascii_lower(e.word, prefix_lower) == Ordering::Less {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    pub fn lookup_exact(&self, lower: &str) -> Option<EnWordEntry> {
        if lower.is_empty() || self.words.cnt == 0 {
            return None;
        }
        let idx = self.lower_bound_word(lower);
        let e = self.word_at(idx)?;
        if Self::cmp_ascii_lower(e.word, lower) == Ordering::Equal {
            Some(e)
        } else {
            None
        }
    }

    pub fn lookup_shortcut(&self, lower: &str) -> Option<EnWordEntry> {
        if lower.is_empty() || self.shortcuts.cnt == 0 {
            return None;
        }
        let target = fnv1a_64(lower.as_bytes());
        let mut lo = 0usize;
        let mut hi = self.shortcuts.cnt;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let h = read_u64(self.data, self.shortcuts.off + mid * 12);
            match h.cmp(&target) {
                Ordering::Less => lo = mid + 1,
                Ordering::Greater => hi = mid,
                Ordering::Equal => {
                    let widx = read_u32(self.data, self.shortcuts.off + mid * 12 + 8) as usize;
                    return self.word_at(widx);
                }
            }
        }
        None
    }

    pub fn lookup_prefix(&self, prefix_lower: &str, limit: usize) -> Vec<EnWordEntry> {
        if prefix_lower.is_empty() || self.words.cnt == 0 || limit == 0 {
            return Vec::new();
        }
        let start = self.lower_bound_word(prefix_lower);
        let mut out = Vec::with_capacity(limit.min(32));
        let max_scan = if prefix_lower.len() == 1 { 400 } else { 256 };
        let mut idx = start;
        while idx < self.words.cnt && (idx - start) < max_scan {
            let Some(e) = self.word_at(idx) else {
                break;
            };
            if e.word.len() < prefix_lower.len()
                || !e.word.as_bytes()[..prefix_lower.len()]
                    .eq_ignore_ascii_case(prefix_lower.as_bytes())
            {
                break;
            }
            out.push(e);
            idx += 1;
        }
        // Rank by frequency descending, favoring shorter completions for partial prefixes
        out.sort_unstable_by(|a, b| {
            let a_score = a.freq_q16 as i32 - ((a.word.len().saturating_sub(prefix_lower.len())) as i32 * 450);
            let b_score = b.freq_q16 as i32 - ((b.word.len().saturating_sub(prefix_lower.len())) as i32 * 450);
            b_score.cmp(&a_score).then_with(|| a.word.len().cmp(&b.word.len()))
        });
        out.truncate(limit);
        out
    }

    fn collect_symspell_hits(&self, del_key: &str, out: &mut Vec<u32>, seen: &mut HashSet<u32>) {
        if self.symspell_del.cnt == 0 || del_key.is_empty() {
            return;
        }
        let target = fnv1a_64(del_key.as_bytes());
        let mut lo = 0usize;
        let mut hi = self.symspell_del.cnt;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let h = read_u64(self.data, self.symspell_del.off + mid * 12);
            if h < target {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let mut idx = lo;
        while idx < self.symspell_del.cnt && (idx - lo) < 12 {
            let base = self.symspell_del.off + idx * 12;
            if read_u64(self.data, base) != target {
                break;
            }
            let widx = read_u32(self.data, base + 8);
            if seen.insert(widx) {
                out.push(widx);
            }
            idx += 1;
        }
    }

    pub fn lookup_bigrams(&self, prev_lower: &str, limit: usize) -> Vec<(&'static str, u16)> {
        if prev_lower.is_empty() || self.bigrams.cnt == 0 || limit == 0 {
            return Vec::new();
        }
        let target = fnv1a_64(prev_lower.as_bytes());
        let mut lo = 0usize;
        let mut hi = self.bigrams.cnt;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let h = read_u64(self.data, self.bigrams.off + mid * 14);
            if h < target {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let mut out = Vec::with_capacity(limit.min(10));
        let mut idx = lo;
        while idx < self.bigrams.cnt && out.len() < limit {
            let base = self.bigrams.off + idx * 14;
            if read_u64(self.data, base) != target {
                break;
            }
            let widx = read_u32(self.data, base + 8) as usize;
            let score = read_u16(self.data, base + 12);
            if let Some(e) = self.word_at(widx) {
                out.push((e.word, score));
            }
            idx += 1;
        }
        out
    }

    pub fn lookup_trigram(&self, prev2_lower: &str) -> Vec<&'static str> {
        if prev2_lower.is_empty() || self.trigrams.cnt == 0 {
            return Vec::new();
        }
        let target = fnv1a_64(prev2_lower.as_bytes());
        let mut lo = 0usize;
        let mut hi = self.trigrams.cnt;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let h = read_u64(self.data, self.trigrams.off + mid * 16);
            match h.cmp(&target) {
                Ordering::Less => lo = mid + 1,
                Ordering::Greater => hi = mid,
                Ordering::Equal => {
                    let off = read_u32(self.data, self.trigrams.off + mid * 16 + 8) as usize;
                    let len = read_u32(self.data, self.trigrams.off + mid * 16 + 12) as usize;
                    if let Some(s) = self.pool_str(off, len) {
                        return s.split('\t').filter(|x| !x.is_empty()).collect();
                    }
                    return Vec::new();
                }
            }
        }
        Vec::new()
    }

    /// Compute normalized `[f32; 26]` next-letter weights for English adaptive 26-key hitboxes (< 0.04 ms).
    pub fn next_key_weights(&self, prefix_lower: &str) -> [f32; 26] {
        let mut w = [0.0f32; 26];
        if self.words.cnt == 0 || prefix_lower.is_empty() || prefix_lower.len() > 24 {
            return w;
        }
        let start = self.lower_bound_word(prefix_lower);
        let plen = prefix_lower.len();
        let mut idx = start;
        let mut max_w = 0.0f32;
        while idx < self.words.cnt && (idx - start) < 256 {
            let Some(e) = self.word_at(idx) else {
                break;
            };
            let wb = e.word.as_bytes();
            if wb.len() < plen || !wb[..plen].eq_ignore_ascii_case(prefix_lower.as_bytes()) {
                break;
            }
            if wb.len() > plen {
                let nb = wb[plen].to_ascii_lowercase();
                if nb.is_ascii_lowercase() {
                    let slot = (nb - b'a') as usize;
                    let contrib = (e.freq_q16 as f32 / 65535.0).powi(2) + 0.05;
                    w[slot] += contrib;
                    if w[slot] > max_w {
                        max_w = w[slot];
                    }
                }
            }
            idx += 1;
        }
        if max_w > 0.0 {
            for v in &mut w {
                *v /= max_w;
            }
        }
        w
    }
}

/// Physical QWERTY key coordinates `(row, col)` for keyboard-proximity typo weighting.
#[inline]
fn qwerty_coord(b: u8) -> Option<(f32, f32)> {
    match b.to_ascii_lowercase() {
        b'q' => Some((0.0, 0.0)), b'w' => Some((0.0, 1.0)), b'e' => Some((0.0, 2.0)),
        b'r' => Some((0.0, 3.0)), b't' => Some((0.0, 4.0)), b'y' => Some((0.0, 5.0)),
        b'u' => Some((0.0, 6.0)), b'i' => Some((0.0, 7.0)), b'o' => Some((0.0, 8.0)),
        b'p' => Some((0.0, 9.0)),
        b'a' => Some((1.0, 0.25)), b's' => Some((1.0, 1.25)), b'd' => Some((1.0, 2.25)),
        b'f' => Some((1.0, 3.25)), b'g' => Some((1.0, 4.25)), b'h' => Some((1.0, 5.25)),
        b'j' => Some((1.0, 6.25)), b'k' => Some((1.0, 7.25)), b'l' => Some((1.0, 8.25)),
        b'z' => Some((2.0, 0.75)), b'x' => Some((2.0, 1.75)), b'c' => Some((2.0, 2.75)),
        b'v' => Some((2.0, 3.75)), b'b' => Some((2.0, 4.75)), b'n' => Some((2.0, 5.75)),
        b'm' => Some((2.0, 6.75)),
        _ => None,
    }
}

#[inline]
fn sub_cost(a: u8, b: u8) -> f32 {
    if a == b {
        return 0.0;
    }
    if let (Some((r1, c1)), Some((r2, c2))) = (qwerty_coord(a), qwerty_coord(b)) {
        let d2 = (r1 - r2) * (r1 - r2) + (c1 - c2) * (c1 - c2);
        if d2 <= 1.25 {
            return 0.45; // Direct adjacent key fat-finger (e.g. tge->the, hellp->hello)
        }
        if d2 <= 2.4 {
            return 0.75; // Diagonal neighbor
        }
    }
    1.05
}

/// Keyboard-proximity weighted Damerau-Levenshtein distance (stack-allocated for len <= 24).
pub fn qwerty_damerau_distance(a: &str, b: &str) -> f32 {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let m = ab.len();
    let n = bb.len();
    if m == 0 {
        return n as f32;
    }
    if n == 0 {
        return m as f32;
    }
    if m > 24 || n > 24 || m.abs_diff(n) > 2 {
        return 9.0;
    }
    let mut dp = [[0.0f32; 25]; 25];
    for i in 0..=m {
        dp[i][0] = i as f32;
    }
    for j in 0..=n {
        dp[0][j] = j as f32;
    }
    for i in 1..=m {
        let ca = ab[i - 1].to_ascii_lowercase();
        let del_cost = if i > 1 && ca == ab[i - 2].to_ascii_lowercase() {
            0.60 // Extra doubled letter typo (`theree`->`there`, `helllo`->`hello`, `sorrry`->`sorry`)
        } else {
            0.92
        };
        for j in 1..=n {
            let cb = bb[j - 1].to_ascii_lowercase();
            let ins_cost = if j > 1 && cb == bb[j - 2].to_ascii_lowercase() {
                0.60 // Missing doubled letter typo (`sory`->`sorry`, `cofee`->`coffee`, `busines`->`business`, `meting`->`meeting`)
            } else {
                0.92
            };
            let sc = sub_cost(ca, cb);
            let mut best = (dp[i - 1][j] + del_cost)
                .min(dp[i][j - 1] + ins_cost)
                .min(dp[i - 1][j - 1] + sc);
            if i > 1 && j > 1 {
                let pa = ab[i - 2].to_ascii_lowercase();
                let pb = bb[j - 2].to_ascii_lowercase();
                if ca == pb && pa == cb && ca != cb {
                    best = best.min(dp[i - 2][j - 2] + 0.45); // Adjacent transposition (teh->the, juts->just, freind->friend)
                }
            }
            dp[i][j] = best;
        }
    }
    dp[m][n]
}

/// Apply user's typed casing pattern (ALL CAPS, Title Case, or preserve dictionary proper casing like `iPhone`/`I'm`).
pub fn match_typed_casing(raw_typed: &str, dict_word: &str, dict_has_upper: bool) -> String {
    let letters: Vec<char> = raw_typed.chars().filter(|c| c.is_ascii_alphabetic()).collect();
    if letters.is_empty() {
        return dict_word.to_string();
    }
    let all_upper = letters.len() >= 2 && letters.iter().all(|c| c.is_ascii_uppercase());
    if all_upper {
        return dict_word.to_ascii_uppercase();
    }
    if dict_has_upper {
        // Preserve brand/proper casing (`iPhone`, `GitHub`, `I'm`, `Monday`) unless user capitalized first letter of lowercase word
        if letters[0].is_ascii_uppercase() && dict_word.starts_with(|c: char| c.is_ascii_lowercase()) && !dict_word.starts_with("iP") && !dict_word.starts_with("iO") && !dict_word.starts_with("mA") && !dict_word.starts_with("macOS") {
            let mut chars = dict_word.chars();
            if let Some(first) = chars.next() {
                return format!("{}{}", first.to_ascii_uppercase(), chars.as_str());
            }
        }
        return dict_word.to_string();
    }
    if letters[0].is_ascii_uppercase() {
        let mut chars = dict_word.chars();
        if let Some(first) = chars.next() {
            return format!("{}{}", first.to_ascii_uppercase(), chars.as_str());
        }
    }
    dict_word.to_string()
}

#[derive(Clone, Debug)]
pub struct EnSuggestionItem {
    pub text: String,
    pub kind: &'static str, // "en_literal" | "en_autocorrect" | "en_completion"
}

#[derive(Clone, Debug)]
pub struct EnSuggestionBar {
    pub items: Vec<EnSuggestionItem>,
    /// Index of the default Space/punct commit candidate (`1` when strong autocorrect is armed, else `0`).
    pub highlighted_index: usize,
    /// True iff pressing Space/punctuation will auto-replace raw_typed with a different autocorrected word!
    pub autocorrect_armed: bool,
}

/// Pure-ASCII English word validator for local user dictionary learning (strictly rejects digits/passwords/URLs).
pub fn is_learnable_en_word(w: &str) -> bool {
    let len = w.len();
    if !(2..=28).contains(&len) {
        return false;
    }
    if !w.bytes().all(|b| b.is_ascii_alphabetic() || b == b'\'') {
        return false;
    }
    let alpha_cnt = w.bytes().filter(|b| b.is_ascii_alphabetic()).count();
    alpha_cnt >= 2 && !w.starts_with('\'') && !w.ends_with('\'')
}

/// Build iOS-native 3-slot English suggestion bar (`[left_literal, center_primary, right_secondary]`, plus extras for expansion).
pub fn build_en_suggestions(
    raw_typed: &str,
    prev_word_lower: Option<&str>,
    user_en_freq: &HashMap<String, u32>,
) -> EnSuggestionBar {
    // EN09: Guard non-ASCII inputs (e.g. `é`, CJK) so byte-indexed SymSpell deletion slicing never panics on UTF-8!
    if raw_typed.is_empty() || !raw_typed.is_ascii() {
        return EnSuggestionBar {
            items: vec![EnSuggestionItem {
                text: raw_typed.to_string(),
                kind: "en_literal",
            }],
            highlighted_index: 0,
            autocorrect_armed: false,
        };
    }
    let Some(store) = EnStore::global() else {
        return EnSuggestionBar {
            items: vec![EnSuggestionItem {
                text: raw_typed.to_string(),
                kind: "en_literal",
            }],
            highlighted_index: 0,
            autocorrect_armed: false,
        };
    };

    let lower = raw_typed.to_ascii_lowercase();
    let user_learned_exact = user_en_freq.get(&lower).copied().unwrap_or(0) > 0;
    let exact_entry = store.lookup_exact(&lower);
    let shortcut_entry = if user_learned_exact {
        None
    } else {
        store.lookup_shortcut(&lower)
    };

    // Context bigram bonus map for previous English word (e.g. "thank" -> "you" gets boosted!)
    let mut prev_bg_map: HashMap<&'static str, u16> = HashMap::new();
    if let Some(prev) = prev_word_lower {
        if !prev.is_empty() {
            for (nw, sc) in store.lookup_bigrams(prev, 12) {
                prev_bg_map.insert(nw, sc);
            }
        }
    }

    // 1. Check strong shortcut autocorrect (e.g. `i` -> `I`, `im` -> `I'm`, `dont` -> `don't`, `teh` -> `the`)
    let mut autocorrect_cand: Option<String> = None;
    let is_ultra_rare_exact = exact_entry
        .map(|ex| !ex.is_common() && ex.freq_q16 < 25000 && !ex.has_upper() && !ex.is_contraction())
        .unwrap_or(false);
    if let Some(sc) = shortcut_entry {
        let formatted = match_typed_casing(raw_typed, sc.word, sc.has_upper());
        if formatted != raw_typed {
            autocorrect_cand = Some(formatted);
        }
    } else if (exact_entry.is_none() || is_ultra_rare_exact)
        && !user_learned_exact
        && lower.len() >= 2
        && lower.len() <= 20
    {
        // 2. SymSpell 1-delete + QWERTY-proximity Damerau-Levenshtein autocorrect!
        let clean_in: String = lower.chars().filter(|&c| c != '\'').collect();
        let has_apos = lower.contains('\'');
        let mut cand_ids: Vec<u32> = Vec::with_capacity(64);
        let mut seen_ids: HashSet<u32> = HashSet::with_capacity(64);
        store.collect_symspell_hits(&clean_in, &mut cand_ids, &mut seen_ids);
        let cb = clean_in.as_bytes();
        let mut tmp = String::with_capacity(clean_in.len());
        for pos in 0..cb.len() {
            tmp.clear();
            tmp.push_str(&clean_in[..pos]);
            tmp.push_str(&clean_in[pos + 1..]);
            // Exact match of 1-char deletion (handles extra letter like `helllo` -> `hello`)
            if let Some(e) = store.lookup_exact(&tmp) {
                let idx = store.lower_bound_word(&tmp);
                if store.word_at(idx).map(|x| x.word) == Some(e.word) && seen_ids.insert(idx as u32) {
                    cand_ids.push(idx as u32);
                }
            }
            if cand_ids.len() < 160 {
                store.collect_symspell_hits(&tmp, &mut cand_ids, &mut seen_ids);
            }
        }

        let mut best_fuzzy: Option<(f32, EnWordEntry)> = None;
        for widx in cand_ids {
            let Some(e) = store.word_at(widx as usize) else {
                continue;
            };
            if e.word.len() < 2 {
                continue;
            }
            // Don't introduce an unrequested apostrophe contraction (`theree` -> `there`, never `there's`!)
            if e.is_contraction() && !has_apos {
                continue;
            }
            let e_clean: String = e.word.to_ascii_lowercase().chars().filter(|&c| c != '\'').collect();
            if is_ultra_rare_exact && e_clean == clean_in {
                continue;
            }
            let dist = qwerty_damerau_distance(&clean_in, &e_clean);
            // For ultra-rare real words (`juts`, `meting`), ONLY override on a super-close (<=0.62) transposition/dup-letter
            // to a high-frequency everyday word (`just`, `meeting`), never corrupting valid tech/rare words!
            if let Some(ex) = exact_entry {
                if dist > 0.62 || !e.is_common() || e.freq_q16 < 38000 || e.freq_q16 < ex.freq_q16.saturating_add(20000) {
                    continue;
                }
            } else {
                let max_dist = if clean_in.len() <= 4 { 1.15 } else { 1.85 };
                if dist > max_dist {
                    continue;
                }
            }
            let freq_norm = e.freq_q16 as f32 / 65535.0;
            let bg_bonus = prev_bg_map
                .get(e.word)
                .map(|&s| (s as f32 / 65535.0) * 0.35)
                .unwrap_or(0.0);
            let first_match = if e_clean.as_bytes().first() == clean_in.as_bytes().first() {
                0.24
            } else {
                0.0
            };
            let missing_tail_bonus = if e_clean.len() == clean_in.len() + 1 && e_clean.starts_with(&clean_in) {
                0.18
            } else {
                0.0
            };
            let score = freq_norm * 2.15 + bg_bonus + first_match + missing_tail_bonus - dist * 1.12;
            if best_fuzzy.as_ref().map_or(true, |(bs, _)| score > *bs) {
                best_fuzzy = Some((score, e));
            }
        }
        // Only treat as non-destructive prefix when typing a short unfinished stem (e.g. `tomo`, `comp`)
        // that is NOT a 1-missing-letter near-complete word (`busines`->`business`, `dinne`->`dinner`, `hav`->`have`!).
        let prefix_hits = store.lookup_prefix(&lower, 4);
        let is_short_prefix = lower.len() >= 3
            && lower.len() <= 4
            && prefix_hits
                .first()
                .map_or(false, |p| p.is_common() && p.freq_q16 >= 38000 && p.word.len() >= lower.len() + 2);
        if let Some((score, best_e)) = best_fuzzy {
            let e_clean: String = best_e.word.to_ascii_lowercase().chars().filter(|&c| c != '\'').collect();
            let dist = qwerty_damerau_distance(&clean_in, &e_clean);
            let strong_typo = (dist <= 0.80 && score > 0.05)
                || (!is_short_prefix && dist <= 1.05 && best_e.is_common() && score > -0.25)
                || (!is_short_prefix && dist <= 1.80 && clean_in.len() >= 6 && best_e.is_common() && score > -0.45);
            if strong_typo {
                let formatted = match_typed_casing(raw_typed, best_e.word, best_e.has_upper());
                if formatted.to_ascii_lowercase() != lower || formatted != raw_typed {
                    autocorrect_cand = Some(formatted);
                }
            }
        }
    } else if let Some(ex) = exact_entry {
        // Auto-apply proper casing if user typed lowercase of a proper noun / pronoun (`i` -> `I`, `iphone` -> `iPhone`)
        if ex.has_upper() && !user_learned_exact {
            let formatted = match_typed_casing(raw_typed, ex.word, true);
            if formatted != raw_typed && (ex.word == "I" || ex.is_contraction() || ex.freq_q16 >= 48000) {
                autocorrect_cand = Some(formatted);
            }
        }
    }

    // 3. Gather ranked prefix completions & fuzzy completions
    let mut completions: Vec<(i32, String)> = Vec::new();
    let mut seen_lower: HashSet<String> = HashSet::new();
    seen_lower.insert(lower.clone());

    if let Some(ref ac) = autocorrect_cand {
        seen_lower.insert(ac.to_ascii_lowercase());
    }

    for p in store.lookup_prefix(&lower, 16) {
        let p_low = p.word.to_ascii_lowercase();
        if !seen_lower.insert(p_low) {
            continue;
        }
        let disp = match_typed_casing(raw_typed, p.word, p.has_upper());
        let bg = prev_bg_map.get(p.word).copied().unwrap_or(0) as i32;
        let uf = user_en_freq.get(&disp.to_ascii_lowercase()).copied().unwrap_or(0).min(50) as i32 * 500;
        let len_pen = (p.word.len().saturating_sub(lower.len()) as i32) * 350;
        let sc = p.freq_q16 as i32 + bg / 2 + uf - len_pen;
        completions.push((sc, disp));
    }
    completions.sort_unstable_by(|a, b| b.0.cmp(&a.0));

    // 4. Assemble iOS-native 3-slot layout:
    //    Slot 0 (Left):  literal typed string (`en_literal`) — tapping commits literal & learns it
    //    Slot 1 (Center): primary autocorrect (highlighted!) OR top prefix completion
    //    Slot 2 (Right): secondary completion
    let mut items: Vec<EnSuggestionItem> = Vec::with_capacity(8);
    let mut emitted: HashSet<String> = HashSet::new();

    items.push(EnSuggestionItem {
        text: raw_typed.to_string(),
        kind: "en_literal",
    });
    emitted.insert(raw_typed.to_string());

    let mut autocorrect_armed = false;
    let mut highlighted_index = 0usize;

    if let Some(ac) = autocorrect_cand {
        if emitted.insert(ac.clone()) {
            items.push(EnSuggestionItem {
                text: ac,
                kind: "en_autocorrect",
            });
            autocorrect_armed = true;
            highlighted_index = 1;
        }
    }

    for (_, comp) in completions {
        if emitted.insert(comp.clone()) {
            items.push(EnSuggestionItem {
                text: comp,
                kind: "en_completion",
            });
            if items.len() >= 9 {
                break;
            }
        }
    }

    // If user typed a valid exact word with proper casing (e.g. "hello" -> exact match) and there's no autocorrect,
    // keep Space committing `raw_typed` (highlighted_index = 0) while Slot 1 & 2 offer top continuations (`hello's`, `helpful`)!
    EnSuggestionBar {
        items,
        highlighted_index,
        autocorrect_armed,
    }
}

/// Predict next English words given `before_cursor` (e.g., `"How are "` -> `["you", "we", "they"]`).
pub fn predict_next_en_words(
    before_cursor: &str,
    user_en_bigrams: &HashMap<String, u32>,
    limit: usize,
) -> Vec<String> {
    let Some(store) = EnStore::global() else {
        return Vec::new();
    };
    if limit == 0 {
        return Vec::new();
    }
    // Extract trailing ASCII English tokens before cursor
    let trimmed = before_cursor.trim_end();
    if trimmed.is_empty() {
        return vec!["I".into(), "The".into(), "Hi".into()]
            .into_iter()
            .take(limit)
            .collect();
    }
    // If cursor follows sentence-ending punctuation (`.` `!` `?`), offer sentence starters!
    if matches!(trimmed.as_bytes().last(), Some(b'.' | b'!' | b'?')) {
        return vec!["I".into(), "The".into(), "It".into()]
            .into_iter()
            .take(limit)
            .collect();
    }

    let tokens: Vec<String> = trimmed
        .split_whitespace()
        .rev()
        .take(2)
        .map(|t| {
            t.trim_matches(|c: char| !c.is_ascii_alphabetic() && c != '\'')
                .to_ascii_lowercase()
        })
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return Vec::new();
    }
    let w1 = &tokens[0];
    let w2_opt = tokens.get(1);

    let mut out: Vec<String> = Vec::with_capacity(limit);
    let mut seen: HashSet<String> = HashSet::with_capacity(limit * 2);
    let mut push_w = |w: &str| {
        if out.len() >= limit || w.is_empty() {
            return;
        }
        let low = w.to_ascii_lowercase();
        if seen.insert(low) {
            out.push(w.to_string());
        }
    };

    // 1. Local personal English bigrams (`en\t<prev>\t<next>`)
    if !user_en_bigrams.is_empty() {
        let pfx = format!("en\t{w1}\t");
        let mut personal: Vec<(&str, u32)> = user_en_bigrams
            .iter()
            .filter_map(|(k, &v)| k.strip_prefix(&pfx).map(|n| (n, v)))
            .collect();
        personal.sort_unstable_by(|a, b| b.1.cmp(&a.1));
        for (w, _) in personal.into_iter().take(2) {
            push_w(w);
        }
    }

    // 2. 2-word English trigram context (`how are` -> `you`, `looking forward` -> `to`)
    if let Some(w2) = w2_opt {
        let ctx2 = format!("{w2} {w1}");
        for w in store.lookup_trigram(&ctx2) {
            push_w(w);
        }
    }

    // 3. 1-word English bigram table (72k+ real corpus bigrams + contraction bigrams)
    for (w, _) in store.lookup_bigrams(w1, 10) {
        push_w(w);
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xyen_loads_autocorrects_completes_and_predicts() {
        let store = EnStore::global().expect("xingyu_en.xyen should load cleanly");
        assert!(store.lookup_exact("tomorrow").is_some());
        assert!(store.lookup_exact("iphone").map(|e| e.word) == Some("iPhone"));

        let empty_u = HashMap::new();
        // Contraction autocorrects
        let r_dont = build_en_suggestions("dont", None, &empty_u);
        assert!(r_dont.autocorrect_armed && r_dont.items[1].text == "don't", "{r_dont:?}");
        let r_im = build_en_suggestions("im", None, &empty_u);
        assert!(r_im.autocorrect_armed && r_im.items[1].text == "I'm", "{r_im:?}");
        let r_i = build_en_suggestions("i", None, &empty_u);
        assert!(r_i.autocorrect_armed && r_i.items[1].text == "I", "{r_i:?}");

        // Typo autocorrects (transposition & adjacent QWERTY fat-finger & missing letter)
        let r_teh = build_en_suggestions("teh", None, &empty_u);
        assert!(r_teh.autocorrect_armed && r_teh.items[1].text == "the", "{r_teh:?}");
        let r_hellp = build_en_suggestions("hellp", None, &empty_u);
        assert!(r_hellp.autocorrect_armed && r_hellp.items[1].text == "hello", "{r_hellp:?}");
        let r_tomo = build_en_suggestions("tomorow", None, &empty_u);
        assert!(r_tomo.autocorrect_armed && r_tomo.items[1].text == "tomorrow", "{r_tomo:?}");

        // Prefix completion (non-destructive when clean prefix)
        let r_pref = build_en_suggestions("tomo", None, &empty_u);
        assert!(r_pref.items.iter().any(|x| x.text == "tomorrow"), "{r_pref:?}");

        // Case preservation
        let r_cap = build_en_suggestions("Dont", None, &empty_u);
        assert_eq!(r_cap.items[1].text, "Don't");

        // Contextual next-word predictions (trigrams + bigrams)
        let p_how = predict_next_en_words("How are ", &empty_u, 3);
        assert_eq!(p_how.first().map(|s| s.as_str()), Some("you"), "{p_how:?}");
        let p_fwd = predict_next_en_words("Looking forward ", &empty_u, 3);
        assert_eq!(p_fwd.first().map(|s| s.as_str()), Some("to"), "{p_fwd:?}");
        let p_thx = predict_next_en_words("Thank ", &empty_u, 3);
        assert_eq!(p_thx.first().map(|s| s.as_str()), Some("you"), "{p_thx:?}");

        // Adaptive English next-key weights
        let w = store.next_key_weights("tomorr");
        assert!(w[(b'o' - b'a') as usize] > 0.5, "expected high weight for 'o' after 'tomorr'");
    }
}
