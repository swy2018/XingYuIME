//! Zero-copy read-only binary language pack (`shared/dicts/xingyu_lm.xybin`, format `XYLM` v1).
//!
//! Embedded in `__DATA_CONST` via `include_bytes!` so mobile extensions (iOS/Android) pay zero
//! dirty heap RAM and <1ms cold startup while getting ~140k Chinese words, ~360k statistical
//! N-gram collocations, ~28k English/brand words, ~1.5k universal emojis, and ~15k context triggers.

use std::cmp::Ordering;
use std::sync::OnceLock;

static XYLM_BYTES: &[u8] = include_bytes!("../../../shared/dicts/xingyu_lm.xybin");
static LM_STORE: OnceLock<Option<LmStore>> = OnceLock::new();

#[inline]
pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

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

#[inline]
fn dequantize_freq(q16: u16) -> u64 {
    if q16 == 0 {
        return 1;
    }
    let ln_f = (q16 as f64) * (19.0 / 65535.0);
    (ln_f.exp() - 1.0).max(1.0) as u64
}

#[derive(Clone, Copy)]
struct Sec {
    off: usize,
    cnt: usize,
}

pub struct LmStore {
    data: &'static [u8],
    str_pool: &'static [u8],
    cn_entries: Sec,  // 8B: word_off(u32), word_len(u8), syl_cnt(u8), freq_q16(u16)
    py_index: Sec,    // 12B: py_hash(u64), entry_idx(u32)
    init_index: Sec,  // 12B: init_hash(u64), entry_idx(u32)
    tail_index: Sec,  // 12B: tail_hash(u64), entry_idx(u32)
    ngram_table: Sec, // 10B: key_hash(u64), score_q16(u16)
    en_entries: Sec,  // 8B: word_off(u32), word_len(u8), flags(u8), freq_q16(u16)
    emoji_index: Sec, // 12B: kw_hash(u64), off24_len8(u32)
    pred_index: Sec,  // 12B: ctx_hash(u64), off24_len8(u32)
}

impl LmStore {
    pub fn global() -> Option<&'static LmStore> {
        LM_STORE.get_or_init(|| Self::parse(XYLM_BYTES)).as_ref()
    }

    fn parse(data: &'static [u8]) -> Option<Self> {
        if data.len() < 96 || &data[0..4] != b"XYLM" {
            return None;
        }
        let version = read_u32(data, 4);
        if version != 1 {
            return None;
        }
        let read_sec = |idx: usize, elem_size: usize| -> Option<Sec> {
            let base = 16 + idx * 8;
            let off = read_u32(data, base) as usize;
            let cnt = read_u32(data, base + 4) as usize;
            if cnt == 0 {
                return Some(Sec { off: 0, cnt: 0 });
            }
            let bytes = cnt.checked_mul(elem_size)?;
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
            cn_entries: read_sec(1, 8)?,
            py_index: read_sec(2, 12)?,
            init_index: read_sec(3, 12)?,
            tail_index: read_sec(4, 12)?,
            ngram_table: read_sec(5, 10)?,
            en_entries: read_sec(6, 8)?,
            emoji_index: read_sec(7, 12)?,
            pred_index: read_sec(8, 12)?,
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
    fn cn_entry(&self, idx: usize) -> Option<(&'static str, u8, u64)> {
        if idx >= self.cn_entries.cnt {
            return None;
        }
        let base = self.cn_entries.off + idx * 8;
        let woff = read_u32(self.data, base) as usize;
        let wlen = self.data[base + 4] as usize;
        let syl_cnt = self.data[base + 5];
        let freq_q16 = read_u16(self.data, base + 6);
        let word = self.pool_str(woff, wlen)?;
        Some((word, syl_cnt, dequantize_freq(freq_q16)))
    }

    fn lower_bound_u64_12(&self, sec: Sec, target: u64) -> usize {
        let mut lo = 0usize;
        let mut hi = sec.cnt;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let h = read_u64(self.data, sec.off + mid * 12);
            if h < target {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    fn lookup_cn_hash(
        &self,
        sec: Sec,
        key: &str,
        expected_syls: Option<u8>,
        limit: usize,
    ) -> Vec<(&'static str, u64)> {
        if sec.cnt == 0 || limit == 0 {
            return Vec::new();
        }
        let target = fnv1a_64(key.as_bytes());
        let mut idx = self.lower_bound_u64_12(sec, target);
        let mut out = Vec::new();
        while idx < sec.cnt && out.len() < limit {
            let base = sec.off + idx * 12;
            if read_u64(self.data, base) != target {
                break;
            }
            let entry_idx = read_u32(self.data, base + 8) as usize;
            if let Some((word, syl_cnt, freq)) = self.cn_entry(entry_idx) {
                if expected_syls.map_or(true, |es| syl_cnt == es) {
                    out.push((word, freq));
                }
            }
            idx += 1;
        }
        out
    }

    /// Lookup exact space-separated full pinyin (e.g. `"san bai er shi"`), sorted descending by freq.
    pub fn lookup_py(&self, full_py: &str, expected_syls: u8, limit: usize) -> Vec<(&'static str, u64)> {
        self.lookup_cn_hash(self.py_index, full_py, Some(expected_syls), limit)
    }

    /// Lookup concatenated initials (e.g. `"wmt"` / `"zgm"`), sorted descending by freq.
    pub fn lookup_init(&self, inits: &str, limit: usize) -> Vec<(&'static str, u64)> {
        self.lookup_cn_hash(self.init_index, inits, None, limit)
    }

    /// Lookup prefix full-pinyin + last initial (e.g. `"wo ming t"`), sorted descending by freq.
    pub fn lookup_tail_init(
        &self,
        prefix_py_plus_init: &str,
        expected_syls: u8,
        limit: usize,
    ) -> Vec<(&'static str, u64)> {
        self.lookup_cn_hash(self.tail_index, prefix_py_plus_init, Some(expected_syls), limit)
    }

    /// Lookup exact 2..4 char statistical N-gram score (octagram `scale_value` in ~9.5..22.0).
    #[inline]
    pub fn ngram_score(&self, phrase: &str) -> Option<f64> {
        let sec = self.ngram_table;
        if sec.cnt == 0 {
            return None;
        }
        let target = fnv1a_64(phrase.as_bytes());
        let mut lo = 0usize;
        let mut hi = sec.cnt;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let base = sec.off + mid * 10;
            let h = read_u64(self.data, base);
            match h.cmp(&target) {
                Ordering::Less => lo = mid + 1,
                Ordering::Greater => hi = mid,
                Ordering::Equal => {
                    let q16 = read_u16(self.data, base + 8);
                    return Some((q16 as f64 * 4.0) / 10000.0);
                }
            }
        }
        None
    }

    /// Zero-allocation octagram-style transition bonus between `prev` word and `cur` word using 2..4 char overlaps.
    pub fn octagram_transition_bonus(&self, prev: &str, cur: &str) -> f64 {
        if prev.is_empty() || cur.is_empty() || self.ngram_table.cnt == 0 {
            return 0.0;
        }
        // Extract up to 3 trailing chars of `prev` and up to 3 leading chars of `cur` on stack (zero heap allocs!).
        let mut prev_tail = ['\0'; 3];
        let mut p_tail_len = 0usize;
        let mut p_total = 0usize;
        for c in prev.chars().rev() {
            if p_tail_len < 3 {
                prev_tail[p_tail_len] = c;
                p_tail_len += 1;
            }
            p_total += 1;
            if p_total >= 4 {
                break;
            }
        }
        // Reverse `prev_tail[..p_tail_len]` into chronological order
        prev_tail[..p_tail_len].reverse();

        let mut cur_head = ['\0'; 3];
        let mut c_head_len = 0usize;
        let mut c_total = 0usize;
        for c in cur.chars() {
            if c_head_len < 3 {
                cur_head[c_head_len] = c;
                c_head_len += 1;
            }
            c_total += 1;
            if c_total >= 4 {
                break;
            }
        }
        if p_tail_len == 0 || c_head_len == 0 {
            return 0.0;
        }

        let mut best: f64 = 0.0;
        let mut utf8_buf = [0u8; 16]; // max 4 UTF-8 chars * 4 bytes = 16 bytes on stack

        for pt in 1..=p_tail_len {
            for ch in 1..=c_head_len {
                let total = pt + ch;
                if total > 4 {
                    continue;
                }
                let mut pos = 0usize;
                for &c in &prev_tail[p_tail_len - pt..p_tail_len] {
                    let enc = c.encode_utf8(&mut utf8_buf[pos..]);
                    pos += enc.len();
                }
                for &c in &cur_head[..ch] {
                    let enc = c.encode_utf8(&mut utf8_buf[pos..]);
                    pos += enc.len();
                }
                if let Ok(phrase) = std::str::from_utf8(&utf8_buf[..pos]) {
                    if let Some(raw) = self.ngram_score(phrase) {
                        // Weight full-word collocations strongly; attenuate partial-morpheme boundary crossings
                        // (e.g. `不要` + first char `管` of `管壁` matching `不要管` must NEVER overwhelm `关闭`!).
                        let base = match total {
                            4 => (raw - 9.8).max(0.5) * 0.74,
                            3 => (raw - 9.8).max(0.4) * 0.56,
                            _ => (raw - 9.8).max(0.2) * 0.32,
                        };
                        let cur_factor = if ch < c_total { 0.32 } else { 1.0 };
                        let prev_factor = if pt < p_total && total == 2 { 0.75 } else { 1.0 };
                        let weighted = base * cur_factor * prev_factor;
                        if weighted > best {
                            best = weighted;
                        }
                    }
                }
            }
        }
        best
    }

    #[inline]
    fn en_entry(&self, idx: usize) -> Option<(&'static str, bool, u64)> {
        if idx >= self.en_entries.cnt {
            return None;
        }
        let base = self.en_entries.off + idx * 8;
        let woff = read_u32(self.data, base) as usize;
        let wlen = self.data[base + 4] as usize;
        let flags = self.data[base + 5];
        let freq_q16 = read_u16(self.data, base + 6);
        let word = self.pool_str(woff, wlen)?;
        Some((word, (flags & 1) != 0, dequantize_freq(freq_q16)))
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

    /// Exact English / brand lookup (case-insensitive input -> returns properly cased display string).
    pub fn lookup_en_exact(&self, word_lower: &str) -> Option<(&'static str, bool, u64)> {
        let sec = self.en_entries;
        if sec.cnt == 0 || word_lower.is_empty() {
            return None;
        }
        let mut lo = 0usize;
        let mut hi = sec.cnt;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let (w, is_brand, freq) = self.en_entry(mid)?;
            match Self::cmp_ascii_lower(w, word_lower) {
                Ordering::Less => lo = mid + 1,
                Ordering::Greater => hi = mid,
                Ordering::Equal => return Some((w, is_brand, freq)),
            }
        }
        None
    }

    /// Prefix lookup on sorted English/brand dictionary (returns up to `limit` top-frequency matches).
    pub fn lookup_en_prefix(&self, prefix_lower: &str, limit: usize) -> Vec<(&'static str, bool, u64)> {
        let sec = self.en_entries;
        if sec.cnt == 0 || prefix_lower.len() < 2 || limit == 0 {
            return Vec::new();
        }
        let mut lo = 0usize;
        let mut hi = sec.cnt;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let Some((w, _, _)) = self.en_entry(mid) else {
                break;
            };
            if Self::cmp_ascii_lower(w, prefix_lower) == Ordering::Less {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let mut cands = Vec::new();
        let mut idx = lo;
        // Scan up to 96 matching prefix entries and rank by frequency
        while idx < sec.cnt && (idx - lo) < 96 {
            let Some((w, is_brand, freq)) = self.en_entry(idx) else {
                break;
            };
            if w.len() < prefix_lower.len()
                || !w.as_bytes()[..prefix_lower.len()].eq_ignore_ascii_case(prefix_lower.as_bytes())
            {
                break;
            }
            cands.push((w, is_brand, freq));
            idx += 1;
        }
        cands.sort_by(|a, b| b.2.cmp(&a.2));
        cands.truncate(limit);
        cands
    }

    /// Universal non-political emoji hint for a Chinese keyword.
    pub fn lookup_emoji(&self, kw: &str) -> Option<&'static str> {
        let sec = self.emoji_index;
        if sec.cnt == 0 || kw.is_empty() {
            return None;
        }
        let target = fnv1a_64(kw.as_bytes());
        let idx = self.lower_bound_u64_12(sec, target);
        if idx >= sec.cnt {
            return None;
        }
        let base = sec.off + idx * 12;
        if read_u64(self.data, base) != target {
            return None;
        }
        let packed = read_u32(self.data, base + 8) as usize;
        self.pool_str(packed >> 8, packed & 0xFF)
    }

    /// Statistical next-word/char predictions for 1-char or 2-char Chinese preceding context.
    pub fn lookup_context_preds(&self, ctx: &str) -> Vec<&'static str> {
        let sec = self.pred_index;
        if sec.cnt == 0 || ctx.is_empty() {
            return Vec::new();
        }
        let chars: Vec<char> = ctx.chars().collect();
        let mut out = Vec::new();
        let mut query_key = |k: &str| {
            let target = fnv1a_64(k.as_bytes());
            let idx = self.lower_bound_u64_12(sec, target);
            if idx < sec.cnt {
                let base = sec.off + idx * 12;
                if read_u64(self.data, base) == target {
                    let packed = read_u32(self.data, base + 8) as usize;
                    if let Some(s) = self.pool_str(packed >> 8, packed & 0xFF) {
                        for item in s.split('\t') {
                            if !item.is_empty() && !out.contains(&item) {
                                out.push(item);
                            }
                        }
                    }
                }
            }
        };
        if chars.len() >= 2 {
            let k2: String = chars[chars.len() - 2..].iter().collect();
            query_key(&k2);
        }
        if let Some(&last) = chars.last() {
            let mut k1 = [0u8; 4];
            query_key(last.encode_utf8(&mut k1));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xybin_loads_and_resolves_core_queries() {
        let lm = LmStore::global().expect("xingyu_lm.xybin should parse cleanly");
        let baoer = lm.lookup_py("bao er ke cha jin", 5, 5);
        assert!(
            baoer.iter().any(|(w, _)| *w == "保尔柯察金"),
            "missing 保尔柯察金: {baoer:?}"
        );
        let s320 = lm.lookup_py("san bai", 2, 8);
        assert!(s320.iter().any(|(w, _)| *w == "三百"), "missing 三百: {s320:?}");
        let en = lm.lookup_en_exact("testflight");
        assert_eq!(en.map(|x| x.0), Some("TestFlight"));
        let docker = lm.lookup_en_exact("docker");
        assert_eq!(docker.map(|x| x.0), Some("Docker"));
        assert!(
            lm.octagram_transition_bonus("我们", "一起") > 0.0
                && lm.octagram_transition_bonus("已经", "完成") > 0.0,
            "expected positive octagram bonuses for 我们+一起 and 已经+完成"
        );
        assert_eq!(lm.lookup_emoji("你好"), Some("👋"));
    }
}
