//! Pure-Rust ultra-lightweight cross-platform input engine (<4 MB RAM, zero C++ dependencies).
//! Powers iOS/iPadOS App Store Keyboard Extension (well under Apple's memory cap),
//! Android native IME, macOS Universal2, and Windows out-of-the-box fallback when librime
//! is not attached. Supports Quanpin (+ super-jianpin + 11 fuzzy pairs), all 8 Shuangpin
//! schemes, Japanese Romaji/Kana/common Kanji (`la`/`lla`/`xa` small kana), Taiwan Traditional
//! conversion, accented-letter picker, Chinese punctuation, and bounded user frequency learning.

use crate::prefs::{CandidateItem, CandidatePrefStore};
use crate::rime_engine::{CandidateSource, CompositionSnapshot};
use crate::settings::{FuzzyPinyinSettings, XingYuSettings};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(not(target_os = "ios"))]
use std::sync::Condvar;
use std::sync::{Mutex, OnceLock};

#[cfg(not(target_os = "ios"))]
struct AsyncFreqFlushQueue {
    state: Mutex<HashMap<PathBuf, (u64, Vec<u8>)>>,
    cv: Condvar,
}

static USER_FREQ_FLUSH_GEN: AtomicU64 = AtomicU64::new(1);
static USER_FREQ_DISK_LOCK: OnceLock<Mutex<HashMap<PathBuf, u64>>> = OnceLock::new();
#[cfg(not(target_os = "ios"))]
static USER_FREQ_ASYNC_Q: OnceLock<&'static AsyncFreqFlushQueue> = OnceLock::new();

fn user_freq_disk_lock() -> &'static Mutex<HashMap<PathBuf, u64>> {
    USER_FREQ_DISK_LOCK.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn write_user_freq_atomic_serialized(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut flushed = user_freq_disk_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let seq = USER_FREQ_FLUSH_GEN.fetch_add(1, Ordering::AcqRel) + 1;
    #[cfg(not(target_os = "ios"))]
    if let Some(q) = USER_FREQ_ASYNC_Q.get() {
        if let Ok(mut pending) = q.state.lock() {
            if pending.get(path).map(|(g, _)| *g < seq).unwrap_or(false) {
                pending.remove(path);
            }
        }
    }
    if flushed.get(path).copied().unwrap_or(0) >= seq {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::settings::atomic_write_bytes(path, bytes)?;
    flushed.insert(path.to_path_buf(), seq);
    Ok(())
}

pub fn remove_user_freq_serialized(path: &Path) -> std::io::Result<()> {
    let mut flushed = user_freq_disk_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let seq = USER_FREQ_FLUSH_GEN.fetch_add(1, Ordering::AcqRel) + 1;
    #[cfg(not(target_os = "ios"))]
    if let Some(q) = USER_FREQ_ASYNC_Q.get() {
        if let Ok(mut pending) = q.state.lock() {
            if pending.get(path).map(|(g, _)| *g < seq).unwrap_or(false) {
                pending.remove(path);
            }
        }
    }
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    flushed.insert(path.to_path_buf(), seq);
    Ok(())
}

#[cfg(not(target_os = "ios"))]
fn enqueue_async_user_freq_flush(path: PathBuf, bytes: Vec<u8>) {
    let seq = USER_FREQ_FLUSH_GEN.fetch_add(1, Ordering::AcqRel) + 1;
    let q: &'static AsyncFreqFlushQueue = *USER_FREQ_ASYNC_Q.get_or_init(|| {
        let leaked: &'static AsyncFreqFlushQueue = Box::leak(Box::new(AsyncFreqFlushQueue {
            state: Mutex::new(HashMap::new()),
            cv: Condvar::new(),
        }));
        let _ = std::thread::Builder::new()
            .name("xingyu-freq-flush".into())
            .spawn(move || loop {
                let batch: Vec<(PathBuf, u64, Vec<u8>)> = {
                    let mut guard = leaked.state.lock().unwrap_or_else(|e| e.into_inner());
                    while guard.is_empty() {
                        guard = leaked.cv.wait(guard).unwrap_or_else(|e| e.into_inner());
                    }
                    guard.drain().map(|(p, (g, b))| (p, g, b)).collect()
                };
                for (p, g, b) in batch {
                    let mut flushed = user_freq_disk_lock()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if flushed.get(&p).copied().unwrap_or(0) >= g {
                        continue;
                    }
                    if let Some(parent) = p.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    if crate::settings::atomic_write_bytes(&p, &b).is_ok() {
                        flushed.insert(p, g);
                    }
                }
            });
        leaked
    });
    if let Ok(mut pending) = q.state.lock() {
        let replace = pending.get(&path).map(|(old_g, _)| *old_g < seq).unwrap_or(true);
        if replace {
            pending.insert(path, (seq, bytes));
            q.cv.notify_one();
        }
    }
}

const LEXICON_TSV: &str = include_str!("../../../shared/dicts/xingyu_core_lexicon.tsv");
const S2TW_TSV: &str = include_str!("../../../shared/dicts/xingyu_s2tw.tsv");
const XIAOHE_AUX_TSV: &str = include_str!("../../../shared/dicts/xingyu_xiaohe_aux.tsv");
const MAX_USER_FREQ_ENTRIES: usize = 4000;

struct CompactLexicon {
    by_full_py: HashMap<&'static str, Vec<(&'static str, u32)>>,
    /// Lexicographically sorted (full_py, syllable_count, top_text, top_weight) for O(log N + K) prefix lookup
    by_full_py_top: Vec<(&'static str, u16, &'static str, u32)>,
    by_joined: HashMap<String, Vec<(&'static str, u32)>>,
    by_initials: HashMap<String, Vec<(&'static str, u32)>>,
    valid_syllables: HashSet<&'static str>,
    s2tw_phrases_by_first: HashMap<char, Vec<(&'static str, &'static str)>>,
    s2tw_chars: HashMap<char, char>,
    xiaohe_aux: HashMap<char, &'static str>,
}

static LEXICON: OnceLock<CompactLexicon> = OnceLock::new();
/// PERF01: Independent lazy Japanese romaji lexicon so Japanese first-keystroke NEVER parses Chinese lexicon!
static JA_LEXICON: OnceLock<Vec<(&'static str, &'static [&'static str])>> = OnceLock::new();

fn ja_lexicon() -> &'static [(&'static str, &'static [&'static str])] {
    JA_LEXICON.get_or_init(|| {
        let mut by_ja_word: Vec<(&'static str, &'static [&'static str])> = JA_COMMON_WORDS.to_vec();
        by_ja_word.sort_unstable_by_key(|e| e.0);
        by_ja_word
    })
}

fn lexicon() -> &'static CompactLexicon {
    LEXICON.get_or_init(|| {
        let mut by_full_py: HashMap<&'static str, Vec<(&'static str, u32)>> =
            HashMap::with_capacity(14000);
        let mut by_joined: HashMap<String, Vec<(&'static str, u32)>> =
            HashMap::with_capacity(16000);
        let mut by_initials: HashMap<String, Vec<(&'static str, u32)>> =
            HashMap::with_capacity(8000);
        let mut valid_syllables: HashSet<&'static str> = HashSet::with_capacity(512);

        for line in LEXICON_TSV.lines() {
            let mut it = line.split('\t');
            let (Some(py), Some(text), Some(wt_s)) = (it.next(), it.next(), it.next()) else {
                continue;
            };
            let wt = wt_s.parse::<u32>().unwrap_or(10);
            by_full_py.entry(py).or_default().push((text, wt));

            let mut joined = String::with_capacity(py.len());
            let mut initials = String::with_capacity(6);
            let mut syl_count = 0usize;
            for syl in py.split(' ') {
                if syl.is_empty() {
                    continue;
                }
                syl_count += 1;
                joined.push_str(syl);
                if let Some(first) = syl.chars().next() {
                    initials.push(first);
                }
                if syl_count == 1 && !py.contains(' ') && text.chars().count() == 1 {
                    valid_syllables.insert(syl);
                }
            }
            if !joined.is_empty() {
                by_joined.entry(joined).or_default().push((text, wt));
            }
            if syl_count >= 2 && initials.len() >= 2 {
                // QP03: Collect all entries first, then sort by weight BEFORE truncating to top 12
                by_initials.entry(initials).or_default().push((text, wt));
            }
        }

        // Ensure standard Mandarin syllables are always recognized by segmenter
        for syl in [
            "a", "ai", "an", "ang", "ao", "ba", "bai", "ban", "bang", "bao", "bei", "ben", "beng",
            "bi", "bian", "biao", "bie", "bin", "bing", "bo", "bu", "ca", "cai", "can", "cang",
            "cao", "ce", "cen", "ceng", "cha", "chai", "chan", "chang", "chao", "che", "chen",
            "cheng", "chi", "chong", "chou", "chu", "chua", "chuai", "chuan", "chuang", "chui",
            "chun", "chuo", "ci", "cong", "cou", "cu", "cuan", "cui", "cun", "cuo", "da", "dai",
            "dan", "dang", "dao", "de", "dei", "den", "deng", "di", "dia", "dian", "diao", "die",
            "ding", "diu", "dong", "dou", "du", "duan", "dui", "dun", "duo", "e", "ei", "en",
            "eng", "er", "fa", "fan", "fang", "fei", "fen", "feng", "fo", "fou", "fu", "ga", "gai",
            "gan", "gang", "gao", "ge", "gei", "gen", "geng", "gong", "gou", "gu", "gua", "guai",
            "guan", "guang", "gui", "gun", "guo", "ha", "hai", "han", "hang", "hao", "he", "hei",
            "hen", "heng", "hong", "hou", "hu", "hua", "huai", "huan", "huang", "hui", "hun",
            "huo", "ji", "jia", "jian", "jiang", "jiao", "jie", "jin", "jing", "jiong", "jiu",
            "ju", "juan", "jue", "jun", "ka", "kai", "kan", "kang", "kao", "ke", "kei", "ken",
            "keng", "kong", "kou", "ku", "kua", "kuai", "kuan", "kuang", "kui", "kun", "kuo", "la",
            "lai", "lan", "lang", "lao", "le", "lei", "leng", "li", "lia", "lian", "liang", "liao",
            "lie", "lin", "ling", "liu", "lo", "long", "lou", "lu", "luan", "lue", "lun", "luo",
            "lv", "lve", "ma", "mai", "man", "mang", "mao", "me", "mei", "men", "meng", "mi",
            "mian", "miao", "mie", "min", "ming", "miu", "mo", "mou", "mu", "na", "nai", "nan",
            "nang", "nao", "ne", "nei", "nen", "neng", "ni", "nian", "niang", "niao", "nie", "nin",
            "ning", "niu", "nong", "nou", "nu", "nuan", "nue", "nun", "nuo", "nv", "nve", "o",
            "ou", "pa", "pai", "pan", "pang", "pao", "pei", "pen", "peng", "pi", "pian", "piao",
            "pie", "pin", "ping", "po", "pou", "pu", "qi", "qia", "qian", "qiang", "qiao", "qie",
            "qin", "qing", "qiong", "qiu", "qu", "quan", "que", "qun", "ran", "rang", "rao", "re",
            "ren", "reng", "ri", "rong", "rou", "ru", "rua", "ruan", "rui", "run", "ruo", "sa",
            "sai", "san", "sang", "sao", "se", "sen", "seng", "sha", "shai", "shan", "shang",
            "shao", "she", "shei", "shen", "sheng", "shi", "shou", "shu", "shua", "shuai", "shuan",
            "shuang", "shui", "shun", "shuo", "si", "song", "sou", "su", "suan", "sui", "sun",
            "suo", "ta", "tai", "tan", "tang", "tao", "te", "teng", "ti", "tian", "tiao", "tie",
            "ting", "tong", "tou", "tu", "tuan", "tui", "tun", "tuo", "wa", "wai", "wan", "wang",
            "wei", "wen", "weng", "wo", "wu", "xi", "xia", "xian", "xiang", "xiao", "xie", "xin",
            "xing", "xiong", "xiu", "xu", "xuan", "xue", "xun", "ya", "yan", "yang", "yao", "ye",
            "yi", "yin", "ying", "yo", "yong", "you", "yu", "yuan", "yue", "yun", "za", "zai",
            "zan", "zang", "zao", "ze", "zei", "zen", "zeng", "zha", "zhai", "zhan", "zhang",
            "zhao", "zhe", "zhei", "zhen", "zheng", "zhi", "zhong", "zhou", "zhu", "zhua", "zhuai",
            "zhuan", "zhuang", "zhui", "zhun", "zhuo", "zi", "zong", "zou", "zu", "zuan", "zui",
            "zun", "zuo",
        ] {
            valid_syllables.insert(syl);
        }

        for list in by_full_py.values_mut() {
            list.sort_by(|a, b| b.1.cmp(&a.1));
        }
        let mut by_full_py_top: Vec<(&'static str, u16, &'static str, u32)> =
            Vec::with_capacity(by_full_py.len());
        for (&k, list) in &by_full_py {
            if let Some(&(t, wt)) = list.first() {
                let syl_cnt = (k.as_bytes().iter().filter(|&&b| b == b' ').count() + 1)
                    .min(u16::MAX as usize) as u16;
                by_full_py_top.push((k, syl_cnt, t, wt));
            }
        }
        by_full_py_top.sort_unstable_by_key(|e| e.0);

        for list in by_joined.values_mut() {
            list.sort_by(|a, b| b.1.cmp(&a.1));
        }
        for list in by_initials.values_mut() {
            list.sort_by(|a, b| b.1.cmp(&a.1));
            list.truncate(12);
        }

        let mut s2tw_phrases_by_first: HashMap<char, Vec<(&'static str, &'static str)>> =
            HashMap::with_capacity(256);
        let mut s2tw_chars = HashMap::with_capacity(1024);
        for line in S2TW_TSV.lines() {
            let mut it = line.split('\t');
            let (Some(s), Some(t)) = (it.next(), it.next()) else {
                continue;
            };
            if s.chars().count() == 1 && t.chars().count() == 1 {
                if let (Some(sc), Some(tc)) = (s.chars().next(), t.chars().next()) {
                    s2tw_chars.insert(sc, tc);
                }
            } else if !s.is_empty() && !t.is_empty() {
                if let Some(first_ch) = s.chars().next() {
                    s2tw_phrases_by_first.entry(first_ch).or_default().push((s, t));
                }
            }
        }
        for bucket in s2tw_phrases_by_first.values_mut() {
            bucket.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        }

        let mut xiaohe_aux: HashMap<char, &'static str> = HashMap::with_capacity(21000);
        for line in XIAOHE_AUX_TSV.lines() {
            let mut it = line.split('\t');
            let (Some(ch_s), Some(codes)) = (it.next(), it.next()) else {
                continue;
            };
            if let Some(ch) = ch_s.chars().next() {
                if !codes.is_empty() {
                    xiaohe_aux.insert(ch, codes);
                }
            }
        }

        CompactLexicon {
            by_full_py,
            by_full_py_top,
            by_joined,
            by_initials,
            valid_syllables,
            s2tw_phrases_by_first,
            s2tw_chars,
            xiaohe_aux,
        }
    })
}

/// TW01: Single-pass left-to-right longest-match S2TW conversion so replaced phrases
/// NEVER get double-converted (e.g. "皇后" stays "皇后", never becomes "皇後").
pub fn convert_s2tw(input: &str) -> String {
    let lex = lexicon();
    let mut out = String::with_capacity(input.len() + 8);
    let mut rest = input;
    while let Some(ch) = rest.chars().next() {
        let mut matched_phrase = None;
        if let Some(bucket) = lex.s2tw_phrases_by_first.get(&ch) {
            for &(src, dst) in bucket {
                if rest.starts_with(src) {
                    matched_phrase = Some((src, dst));
                    break;
                }
            }
        }
        if let Some((src, dst)) = matched_phrase {
            out.push_str(dst);
            rest = &rest[src.len()..];
        } else {
            out.push(lex.s2tw_chars.get(&ch).copied().unwrap_or(ch));
            rest = &rest[ch.len_utf8()..];
        }
    }
    out
}

// ---------- All 8 Mainstream Shuangpin Decoders ----------

fn shuangpin_initial(scheme: &str, ch: char) -> Option<&'static str> {
    match scheme {
        "xiaohe" | "ziranma" | "sogou" | "ms" => match ch {
            'v' => Some("zh"),
            'i' => Some("ch"),
            'u' => Some("sh"),
            _ => None,
        },
        "abc" => match ch {
            'a' => Some("zh"),
            'e' => Some("ch"),
            'v' => Some("sh"),
            _ => None,
        },
        "ziguang" => match ch {
            'u' => Some("zh"),
            'a' => Some("ch"),
            'i' => Some("sh"),
            _ => None,
        },
        "pyjj" => match ch {
            'v' => Some("zh"),
            'u' => Some("ch"),
            'i' => Some("sh"),
            _ => None,
        },
        "gb" => match ch {
            'v' => Some("zh"),
            'i' => Some("ch"),
            'u' => Some("sh"),
            _ => None,
        },
        _ => None,
    }
}

fn shuangpin_finals(scheme: &str, ch: char) -> &'static [&'static str] {
    match scheme {
        "xiaohe" => match ch {
            'q' => &["iu"],
            'w' => &["ei"],
            'e' => &["e"],
            'r' => &["uan"],
            't' => &["ue", "ve"],
            'y' => &["un"],
            'u' => &["u"],
            'i' => &["i"],
            'o' => &["uo", "o"],
            'p' => &["ie"],
            'a' => &["a"],
            's' => &["ong", "iong"],
            'd' => &["ai"],
            'f' => &["en"],
            'g' => &["eng"],
            'h' => &["ang"],
            'j' => &["an"],
            'k' => &["uai", "ing"],
            'l' => &["uang", "iang"],
            'z' => &["ou"],
            'x' => &["ua", "ia"],
            'c' => &["ao"],
            'v' => &["ui", "v"],
            'b' => &["in"],
            'n' => &["iao"],
            'm' => &["ian"],
            _ => &[],
        },
        "ziranma" => match ch {
            'q' => &["iu"],
            'w' => &["ia", "ua"],
            'e' => &["e"],
            'r' => &["uan", "er"],
            't' => &["ue", "ve"],
            'y' => &["uai", "ing"],
            'u' => &["u"],
            'i' => &["i"],
            'o' => &["uo", "o"],
            'p' => &["un"],
            'a' => &["a"],
            's' => &["ong", "iong"],
            'd' => &["uang", "iang"],
            'f' => &["en"],
            'g' => &["eng"],
            'h' => &["ang"],
            'j' => &["an"],
            'k' => &["ao"],
            'l' => &["ai"],
            'z' => &["ei"],
            'x' => &["ie"],
            'c' => &["iao"],
            'v' => &["ui", "v"],
            'b' => &["ou"],
            'n' => &["in"],
            'm' => &["ian"],
            _ => &[],
        },
        // SP03: Dedicated Sogou table (`v` includes `v` so `lv`/`nv` -> 绿/女!)
        "sogou" => match ch {
            'q' => &["iu"],
            'w' => &["ia", "ua"],
            'e' => &["e"],
            'r' => &["uan", "er"],
            't' => &["ue", "ve"],
            'y' => &["uai", "v"],
            'u' => &["u"],
            'i' => &["i"],
            'o' => &["uo", "o"],
            'p' => &["un"],
            'a' => &["a"],
            's' => &["ong", "iong"],
            'd' => &["uang", "iang"],
            'f' => &["en"],
            'g' => &["eng"],
            'h' => &["ang"],
            'j' => &["an"],
            'k' => &["ao"],
            'l' => &["ai"],
            ';' => &["ing"],
            'z' => &["ei"],
            'x' => &["ie"],
            'c' => &["iao"],
            'v' => &["ui", "v"],
            'b' => &["ou"],
            'n' => &["in"],
            'm' => &["ian"],
            _ => &[],
        },
        // SP03: Dedicated Microsoft Shuangpin table (`v` -> ui/ue/ve, `y` -> uai/v)
        "ms" => match ch {
            'q' => &["iu"],
            'w' => &["ia", "ua"],
            'e' => &["e"],
            'r' => &["uan", "er"],
            't' => &["ue", "ve"],
            'y' => &["uai", "v"],
            'u' => &["u"],
            'i' => &["i"],
            'o' => &["uo", "o"],
            'p' => &["un"],
            'a' => &["a"],
            's' => &["ong", "iong"],
            'd' => &["uang", "iang"],
            'f' => &["en"],
            'g' => &["eng"],
            'h' => &["ang"],
            'j' => &["an"],
            'k' => &["ao"],
            'l' => &["ai"],
            ';' => &["ing"],
            'z' => &["ei"],
            'x' => &["ie"],
            'c' => &["iao"],
            'v' => &["ui", "ue", "ve"],
            'b' => &["ou"],
            'n' => &["in"],
            'm' => &["ian"],
            _ => &[],
        },
        "abc" => match ch {
            'q' => &["ei"],
            'w' => &["ian"],
            'e' => &["e"],
            'r' => &["iu", "er"],
            't' => &["uang", "iang"],
            'y' => &["ing"],
            'u' => &["u"],
            'i' => &["i"],
            'o' => &["uo", "o"],
            'p' => &["uan"],
            'a' => &["a"],
            's' => &["ong", "iong"],
            'd' => &["ia", "ua"],
            'f' => &["en"],
            'g' => &["eng"],
            'h' => &["ang"],
            'j' => &["an"],
            'k' => &["ao"],
            'l' => &["ai"],
            'z' => &["iao"],
            'x' => &["ie"],
            'c' => &["in", "uai"],
            'v' => &["v", "ue", "ve"],
            'b' => &["ou"],
            'n' => &["un"],
            'm' => &["ui", "ue"],
            _ => &[],
        },
        "ziguang" => match ch {
            'q' => &["ao"],
            'w' => &["en"],
            'e' => &["e"],
            'r' => &["an"],
            't' => &["eng"],
            'y' => &["in", "uai"],
            'u' => &["u"],
            'i' => &["i"],
            'o' => &["uo", "o"],
            'p' => &["ai"],
            'a' => &["a"],
            's' => &["ang"],
            'd' => &["ie"],
            'f' => &["ian"],
            'g' => &["uang", "iang"],
            'h' => &["ong", "iong"],
            'j' => &["iu", "er"],
            'k' => &["ei"],
            'l' => &["uan"],
            ';' => &["ing"],
            'z' => &["ou"],
            'x' => &["ia", "ua"],
            'c' => &["v", "ue"],
            'v' => &["v", "ui"],
            'b' => &["iao"],
            'n' => &["ue", "ve", "ui"],
            'm' => &["un"],
            _ => &[],
        },
        "pyjj" => match ch {
            'q' => &["er", "ing"],
            'w' => &["ei"],
            'e' => &["e"],
            'r' => &["en"],
            't' => &["eng"],
            'y' => &["ong", "iong"],
            'u' => &["u"],
            'i' => &["i"],
            'o' => &["uo", "o"],
            'p' => &["ou"],
            'a' => &["a"],
            's' => &["ai"],
            'd' => &["ao"],
            'f' => &["an"],
            'g' => &["ang"],
            'h' => &["uang", "iang"],
            'j' => &["ian"],
            'k' => &["iao"],
            'l' => &["in"],
            'z' => &["un"],
            'x' => &["ue", "ve", "uai"],
            'c' => &["uan"],
            'v' => &["ui", "v"],
            'b' => &["ia", "ua"],
            'n' => &["iu"],
            'm' => &["ie"],
            _ => &[],
        },
        // SP01: Official GuoBiao (国标双拼) table matching wanxiang_algebra.yaml 1:1
        "gb" => match ch {
            'q' => &["ia", "ua"],
            'w' => &["uan"],
            'e' => &["e"],
            'r' => &["en"],
            't' => &["ie"],
            'y' => &["iu", "uai"],
            'u' => &["u"],
            'i' => &["i"],
            'o' => &["uo", "o"],
            'p' => &["ou"],
            'a' => &["a"],
            's' => &["ong", "iong"],
            'd' => &["ian"],
            'f' => &["an"],
            'g' => &["ang"],
            'h' => &["eng"],
            'j' => &["ing", "uai"],
            'k' => &["ai"],
            'l' => &["in", "er"],
            'z' => &["un"],
            'x' => &["ue", "ve"],
            'c' => &["ao"],
            'v' => &["ui", "v"],
            'b' => &["ei"],
            'n' => &["uang", "iang"],
            'm' => &["iao"],
            _ => &[],
        },
        _ => shuangpin_finals("xiaohe", ch),
    }
}

#[inline]
fn join_ascii_stack<'a>(buf: &'a mut [u8; 16], a: &str, b: &str) -> Option<&'a str> {
    let total = a.len().checked_add(b.len())?;
    if total > buf.len() {
        return None;
    }
    buf[..a.len()].copy_from_slice(a.as_bytes());
    buf[a.len()..total].copy_from_slice(b.as_bytes());
    std::str::from_utf8(&buf[..total]).ok()
}

fn decode_shuangpin_pair(scheme: &str, c1: char, c2: char) -> Option<String> {
    let lex = lexicon();
    let mut c1_buf = [0u8; 4];
    let c1_str = c1.encode_utf8(&mut c1_buf);
    let mut c2_buf = [0u8; 4];
    let c2_str = c2.encode_utf8(&mut c2_buf);
    let mut stack = [0u8; 16];

    // Zero-initial rules (aa->a, an->an, ai->ai, ao->ao, ah->ang, ee->e, eg->eng, er->er, oo->o, ou->ou, etc.)
    if matches!(c1, 'a' | 'e' | 'o') && shuangpin_initial(scheme, c1).is_none() {
        if c1 == c2 && lex.valid_syllables.contains(c1_str) {
            return Some(c1_str.to_string());
        }
        if let Some(direct) = join_ascii_stack(&mut stack, c1_str, c2_str) {
            if lex.valid_syllables.contains(direct) {
                return Some(direct.to_string());
            }
        }
        for fin in shuangpin_finals(scheme, c2) {
            if fin.starts_with(c1) && lex.valid_syllables.contains(*fin) {
                return Some((*fin).to_string());
            }
        }
        if c1 == 'o' {
            for fin in shuangpin_finals(scheme, c2) {
                if lex.valid_syllables.contains(*fin) {
                    return Some((*fin).to_string());
                }
            }
        }
    }

    let init = shuangpin_initial(scheme, c1).unwrap_or(c1_str);

    for fin in shuangpin_finals(scheme, c2) {
        // SP01: Prefer lve/nve when lexicon stores üe as `ve` (so Xiaohe `lt`/`nt` match 略/掠/虐/疟!)
        if matches!(init, "l" | "n") && *fin == "ue" {
            if let Some(v_cand) = join_ascii_stack(&mut stack, init, "ve") {
                if lex.by_full_py.contains_key(v_cand) {
                    return Some(v_cand.to_string());
                }
            }
        }
        if let Some(cand) = join_ascii_stack(&mut stack, init, fin) {
            if lex.by_full_py.contains_key(cand) || lex.valid_syllables.contains(cand) {
                return Some(cand.to_string());
            }
        }
        // Normalize j/q/x + v -> u
        if matches!(init, "j" | "q" | "x") && fin.starts_with('v') {
            let mut norm_buf = [0u8; 16];
            let rest = &fin[1..];
            let total = init.len() + 1 + rest.len();
            if total <= norm_buf.len() {
                norm_buf[..init.len()].copy_from_slice(init.as_bytes());
                norm_buf[init.len()] = b'u';
                norm_buf[init.len() + 1..total].copy_from_slice(rest.as_bytes());
                if let Ok(norm) = std::str::from_utf8(&norm_buf[..total]) {
                    if lex.valid_syllables.contains(norm) {
                        return Some(norm.to_string());
                    }
                }
            }
        }
    }
    None
}

/// SP05/SP06: Segment Shuangpin respecting explicit `'` separators and tracking exact decoded byte spans.
fn decode_shuangpin(
    scheme: &str,
    raw: &str,
    last_initial_enabled: bool,
) -> (Vec<String>, Vec<String>, usize) {
    let mut full = Vec::new();
    let mut raw_pairs = Vec::new();
    let mut decoded_bytes = 0usize;
    let parts: Vec<&str> = raw.split('\'').collect();
    for (pidx, seg) in parts.iter().enumerate() {
        if pidx > 0 {
            decoded_bytes += 1; // separator '\''
        }
        let chars: Vec<char> = seg.chars().collect();
        let mut i = 0usize;
        while i + 1 < chars.len() {
            let c1 = chars[i];
            let c2 = chars[i + 1];
            if let Some(syl) = decode_shuangpin_pair(scheme, c1, c2) {
                full.push(syl);
                raw_pairs.push(format!("{c1}{c2}"));
                decoded_bytes += c1.len_utf8() + c2.len_utf8();
                i += 2;
            } else {
                full.push(c1.to_string());
                raw_pairs.push(c1.to_string());
                decoded_bytes += c1.len_utf8();
                i += 1;
            }
        }
        if i < chars.len() {
            let last = chars[i];
            let is_last_seg = pidx + 1 == parts.len();
            let is_standalone_vowel =
                matches!(last, 'a' | 'e' | 'o') && shuangpin_initial(scheme, last).is_none();
            if !is_last_seg || last_initial_enabled || is_standalone_vowel {
                raw_pairs.push(last.to_string());
                let init = shuangpin_initial(scheme, last)
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| last.to_string());
                full.push(init);
                decoded_bytes += last.len_utf8();
            }
        }
    }
    (full, raw_pairs, decoded_bytes.min(raw.len()))
}

/// QP01: Dynamic-programming optimal Quanpin syllable segmenter.
/// Guarantees complete valid syllable paths win over greedy traps (e.g. `yinguo` -> `yin guo`, never `ying u o`).
fn segment_quanpin(raw: &str) -> Vec<String> {
    let lex = lexicon();
    let clean: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphabetic() || *c == '\'')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let mut out = Vec::new();
    for part in clean.split('\'') {
        if part.is_empty() {
            continue;
        }
        let n = part.len();
        // dp[i] = (invalid_count, syllable_count, next_idx) from i..n; stack-allocated for <=64-byte inputs
        let mut stack_dp = [(usize::MAX / 4, usize::MAX / 4, n); 65];
        let mut heap_dp: Vec<(usize, usize, usize)> = Vec::new();
        let dp: &mut [(usize, usize, usize)] = if n <= 64 {
            &mut stack_dp[..=n]
        } else {
            heap_dp.resize(n + 1, (usize::MAX / 4, usize::MAX / 4, n));
            heap_dp.as_mut_slice()
        };
        dp[n] = (0, 0, n);
        for i in (0..n).rev() {
            let max_len = (n - i).min(6);
            // Try valid full syllables first (preferring longer valid syllables on tie)
            for len in (1..=max_len).rev() {
                let slice = &part[i..i + len];
                if lex.valid_syllables.contains(slice) {
                    let (ni, ns, _) = dp[i + len];
                    let cand = (ni, ns + 1, i + len);
                    if cand.0 < dp[i].0 || (cand.0 == dp[i].0 && cand.1 < dp[i].1) {
                        dp[i] = cand;
                    }
                }
            }
            // Fallback initial-only token (supports super-jianpin / last-initial like `bir` -> `bi r`, `zhg`)
            let step = if i + 2 <= n && matches!(&part[i..i + 2], "zh" | "ch" | "sh") {
                2
            } else {
                1
            };
            let (ni, ns, _) = dp[i + step];
            let fb = (ni + 1, ns + 1, i + step);
            if fb.0 < dp[i].0 || (fb.0 == dp[i].0 && fb.1 < dp[i].1) {
                dp[i] = fb;
            }
        }
        let mut pos = 0usize;
        while pos < n {
            let next = dp[pos].2;
            if next <= pos {
                break;
            }
            out.push(part[pos..next].to_string());
            pos = next;
        }
    }
    out
}

fn expand_fuzzy_syllable(syl: &str, f: &FuzzyPinyinSettings) -> Vec<String> {
    let mut res = vec![syl.to_string()];
    if !f.enabled {
        return res;
    }
    let add = |list: &mut Vec<String>, cand: String| {
        if lexicon().valid_syllables.contains(cand.as_str()) && !list.contains(&cand) {
            list.push(cand);
        }
    };
    if f.z_zh {
        if let Some(rest) = syl.strip_prefix("zh") {
            add(&mut res, format!("z{rest}"));
        } else if let Some(rest) = syl.strip_prefix('z') {
            add(&mut res, format!("zh{rest}"));
        }
    }
    if f.c_ch {
        if let Some(rest) = syl.strip_prefix("ch") {
            add(&mut res, format!("c{rest}"));
        } else if let Some(rest) = syl.strip_prefix('c') {
            add(&mut res, format!("ch{rest}"));
        }
    }
    if f.s_sh {
        if let Some(rest) = syl.strip_prefix("sh") {
            add(&mut res, format!("s{rest}"));
        } else if let Some(rest) = syl.strip_prefix('s') {
            add(&mut res, format!("sh{rest}"));
        }
    }
    if f.l_n {
        if let Some(rest) = syl.strip_prefix('l') {
            add(&mut res, format!("n{rest}"));
        } else if let Some(rest) = syl.strip_prefix('n') {
            add(&mut res, format!("l{rest}"));
        }
    }
    if f.f_h {
        if let Some(rest) = syl.strip_prefix('f') {
            add(&mut res, format!("h{rest}"));
        } else if let Some(rest) = syl.strip_prefix('h') {
            add(&mut res, format!("f{rest}"));
        }
    }
    if f.r_l {
        if let Some(rest) = syl.strip_prefix('r') {
            add(&mut res, format!("l{rest}"));
        } else if let Some(rest) = syl.strip_prefix('l') {
            add(&mut res, format!("r{rest}"));
        }
    }
    let snapshot = res.clone();
    for s in snapshot {
        // QP02: Classify exact final so an_ang NEVER accidentally mutates ian/uan!
        if let Some(stem) = s.strip_suffix("iang") {
            if f.ian_iang {
                add(&mut res, format!("{stem}ian"));
            }
        } else if let Some(stem) = s.strip_suffix("ian") {
            if f.ian_iang {
                add(&mut res, format!("{stem}iang"));
            }
        } else if let Some(stem) = s.strip_suffix("uang") {
            if f.uan_uang {
                add(&mut res, format!("{stem}uan"));
            }
        } else if let Some(stem) = s.strip_suffix("uan") {
            if f.uan_uang {
                add(&mut res, format!("{stem}uang"));
            }
        } else if let Some(stem) = s.strip_suffix("ang") {
            if f.an_ang {
                add(&mut res, format!("{stem}an"));
            }
        } else if let Some(stem) = s.strip_suffix("an") {
            if f.an_ang {
                add(&mut res, format!("{stem}ang"));
            }
        }
        if f.en_eng {
            if let Some(stem) = s.strip_suffix("eng") {
                add(&mut res, format!("{stem}en"));
            } else if let Some(stem) = s.strip_suffix("en") {
                add(&mut res, format!("{stem}eng"));
            }
        }
        if f.in_ing {
            if let Some(stem) = s.strip_suffix("ing") {
                add(&mut res, format!("{stem}in"));
            } else if let Some(stem) = s.strip_suffix("in") {
                add(&mut res, format!("{stem}ing"));
            }
        }
    }
    res
}

// ---------- Japanese Romaji -> Hiragana / Katakana + Common Kanji ----------

const JA_ROMAJI_TABLE: &[(&str, &str)] = &[
    // Small kana (x-, l-, ll- matching Microsoft/Apple/Sogou!)
    ("lla", "ぁ"), ("lli", "ぃ"), ("llu", "ぅ"), ("lle", "ぇ"), ("llo", "ぉ"),
    ("llya", "ゃ"), ("llyu", "ゅ"), ("llyo", "ょ"), ("lltu", "っ"), ("lltsu", "っ"), ("llwa", "ゎ"),
    ("la", "ぁ"), ("li", "ぃ"), ("lu", "ぅ"), ("le", "ぇ"), ("lo", "ぉ"),
    ("lya", "ゃ"), ("lyu", "ゅ"), ("lyo", "ょ"), ("ltu", "っ"), ("ltsu", "っ"), ("lwa", "ゎ"),
    ("xa", "ぁ"), ("xi", "ぃ"), ("xu", "ぅ"), ("xe", "ぇ"), ("xo", "ぉ"),
    ("xya", "ゃ"), ("xyu", "ゅ"), ("xyo", "ょ"), ("xtu", "っ"), ("xtsu", "っ"), ("xwa", "ゎ"),
    // 3-char yoon & special
    ("kya", "きゃ"), ("kyu", "きゅ"), ("kyo", "きょ"),
    ("gya", "ぎゃ"), ("gyu", "ぎゅ"), ("gyo", "ぎょ"),
    ("sha", "しゃ"), ("shi", "し"), ("shu", "しゅ"), ("she", "しぇ"), ("sho", "しょ"),
    ("sya", "しゃ"), ("syu", "しゅ"), ("syo", "しょ"),
    ("ja", "じゃ"), ("ji", "じ"), ("ju", "じゅ"), ("je", "じぇ"), ("jo", "じょ"),
    ("jya", "じゃ"), ("jyu", "じゅ"), ("jyo", "じょ"),
    ("zya", "じゃ"), ("zyu", "じゅ"), ("zyo", "じょ"),
    ("cha", "ちゃ"), ("chi", "ち"), ("chu", "ちゅ"), ("che", "ちぇ"), ("cho", "ちょ"),
    ("tya", "ちゃ"), ("tyu", "ちゅ"), ("tyo", "ちょ"), ("tsu", "つ"),
    ("nya", "にゃ"), ("nyu", "にゅ"), ("nyo", "にょ"),
    ("hya", "ひゃ"), ("hyu", "ひゅ"), ("hyo", "ひょ"),
    ("bya", "びゃ"), ("byu", "びゅ"), ("byo", "びょ"),
    ("pya", "ぴゃ"), ("pyu", "ぴゅ"), ("pyo", "ぴょ"),
    ("mya", "みゃ"), ("myu", "みゅ"), ("myo", "みょ"),
    ("rya", "りゃ"), ("ryu", "りゅ"), ("ryo", "りょ"),
    ("fa", "ふぁ"), ("fi", "ふぃ"), ("fu", "ふ"), ("fe", "ふぇ"), ("fo", "ふぉ"),
    ("va", "ゔぁ"), ("vi", "ゔぃ"), ("vu", "ゔ"), ("ve", "ゔぇ"), ("vo", "ゔぉ"),
    ("wi", "うぃ"), ("we", "うぇ"), ("wo", "を"),
    // 2-char gojuon
    ("ka", "か"), ("ki", "き"), ("ku", "く"), ("ke", "け"), ("ko", "こ"),
    ("ga", "が"), ("gi", "ぎ"), ("gu", "ぐ"), ("ge", "げ"), ("go", "ご"),
    ("sa", "さ"), ("si", "し"), ("su", "す"), ("se", "せ"), ("so", "そ"),
    ("za", "ざ"), ("zi", "じ"), ("zu", "ず"), ("ze", "ぜ"), ("zo", "ぞ"),
    ("ta", "た"), ("ti", "ち"), ("tu", "つ"), ("te", "て"), ("to", "と"),
    ("da", "だ"), ("di", "ぢ"), ("du", "づ"), ("de", "で"), ("do", "ど"),
    ("na", "な"), ("ni", "に"), ("nu", "ぬ"), ("ne", "ね"), ("no", "の"),
    ("ha", "は"), ("hi", "ひ"), ("hu", "ふ"), ("he", "へ"), ("ho", "ほ"),
    ("ba", "ば"), ("bi", "び"), ("bu", "ぶ"), ("be", "べ"), ("bo", "ぼ"),
    ("pa", "ぱ"), ("pi", "ぴ"), ("pu", "ぷ"), ("pe", "ぺ"), ("po", "ぽ"),
    ("ma", "ま"), ("mi", "み"), ("mu", "む"), ("me", "め"), ("mo", "も"),
    ("ya", "や"), ("yu", "ゆ"), ("yo", "よ"),
    ("ra", "ら"), ("ri", "り"), ("ru", "る"), ("re", "れ"), ("ro", "ろ"),
    ("wa", "わ"), ("nn", "ん"), ("n'", "ん"),
    // 1-char vowels & long mark
    ("a", "あ"), ("i", "い"), ("u", "う"), ("e", "え"), ("o", "お"), ("-", "ー"),
];

const JA_COMMON_WORDS: &[(&str, &[&str])] = &[
    // Academia, Seminar & Research
    ("zemi", &["ゼミ", "ぜみ"]),
    ("kenkyuu", &["研究", "けんきゅう"]),
    ("kenkyuushitsu", &["研究室", "けんきゅうしつ"]),
    ("ronbun", &["論文", "ろんぶん"]),
    ("happyou", &["発表", "はっぴょう"]),
    ("happyo", &["発表", "はっぴょう"]),
    ("purezen", &["プレゼン", "プレゼンテーション"]),
    ("shiryou", &["資料", "しりょう"]),
    ("gakkai", &["学会", "がっかい"]),
    ("jugyou", &["授業", "じゅぎょう"]),
    ("kougi", &["講義", "こうぎ"]),
    ("kadai", &["課題", "かだい"]),
    ("repooto", &["レポート"]),
    ("shiken", &["試験", "しけん"]),
    ("sotsugyou", &["卒業", "そつぎょう"]),
    ("nyuugaku", &["入学", "にゅうがく"]),
    ("ryuugaku", &["留学", "りゅうがく"]),
    ("daigaku", &["大学", "だいがく"]),
    ("daigakuin", &["大学院", "だいがくいん"]),
    ("kyouju", &["教授", "きょうじゅ"]),
    ("sensei", &["先生", "せんせい"]),
    ("gakusei", &["学生", "がくせい"]),
    ("senpai", &["先輩", "せんぱい"]),
    ("kouhai", &["後輩", "こうはい"]),
    ("benkyou", &["勉強", "べんきょう"]),
    ("toshokan", &["図書館", "としょかん"]),
    ("jikken", &["実験", "じっけん"]),
    ("bunseki", &["分析", "ぶんせき"]),
    ("kekka", &["結果", "けっか"]),
    ("ketsuron", &["結論", "けつろん"]),
    // Business, Engineering & Tech
    ("kaigi", &["会議", "かいぎ"]),
    ("miitingu", &["ミーティング"]),
    ("shigoto", &["仕事", "しごと"]),
    ("kaisha", &["会社", "かいしゃ"]),
    ("gyoumu", &["業務", "ぎょうむ"]),
    ("renraku", &["連絡", "れんらく"]),
    ("kakunin", &["確認", "かくにん"]),
    ("shitsumon", &["質問", "しつもん"]),
    ("setsumei", &["説明", "せつめい"]),
    ("houkoku", &["報告", "ほうこく"]),
    ("soudan", &["相談", "そうだん"]),
    ("teian", &["提案", "ていあん"]),
    ("yotei", &["予定", "よてい"]),
    ("sukejuuru", &["スケジュール"]),
    ("shimekiri", &["締切", "締め切り", "しめきり"]),
    ("junbi", &["準備", "じゅんび"]),
    ("taiou", &["対応", "たいおう"]),
    ("kaiketsu", &["解決", "かいけつ"]),
    ("mondai", &["問題", "もんだい"]),
    ("riyuu", &["理由", "りゆう"]),
    ("hitsuyou", &["必要", "ひつよう"]),
    ("juuyou", &["重要", "じゅうよう"]),
    ("kanou", &["可能", "かのう"]),
    ("purojekuto", &["プロジェクト"]),
    ("enjinia", &["エンジニア"]),
    ("kaihatsu", &["開発", "かいはつ"]),
    ("sekkei", &["設計", "せっけい"]),
    ("jissou", &["実装", "じっそう"]),
    ("tesuto", &["テスト"]),
    ("shisutemu", &["システム"]),
    ("deeta", &["データ"]),
    ("saabaa", &["サーバー"]),
    ("kuraudo", &["クラウド"]),
    ("apuri", &["アプリ", "アプリケーション"]),
    ("sofuto", &["ソフト", "ソフトウェア"]),
    ("dezain", &["デザイン"]),
    ("rebyuu", &["レビュー"]),
    ("ririisu", &["リリース"]),
    ("bagu", &["バグ"]),
    ("shuusei", &["修正", "しゅうせい"]),
    ("koushin", &["更新", "こうしん"]),
    ("settei", &["設定", "せってい"]),
    ("hozon", &["保存", "ほぞん"]),
    ("sakujo", &["削除", "さくじょ"]),
    ("meeru", &["メール"]),
    ("chatto", &["チャット"]),
    ("pasokon", &["パソコン"]),
    ("sumaho", &["スマホ"]),
    // Keigo & Professional Greetings
    ("otsukaresama", &["お疲れ様", "お疲れ様です", "おつかれさま"]),
    ("osewa", &["お世話", "お世話になっております", "おせわ"]),
    ("shouchi", &["承知", "承知いたしました", "しょうち"]),
    ("kashikomarimashita", &["かしこまりました", "畏まりました"]),
    ("moushiwake", &["申し訳", "申し訳ございません", "もうしわけ"]),
    ("kyoushuku", &["恐縮", "きょうしゅく"]),
    ("gokakunin", &["ご確認", "ごかくにん"]),
    ("gorenraku", &["ご連絡", "ごれんらく"]),
    ("onegaishimasu", &["お願いします", "お願いいたします", "おねがいします"]),
    ("onegai", &["お願い", "おねがい"]),
    ("yoroshiku", &["よろしく", "よろしくお願いします", "宜しく"]),
    ("arigatou", &["ありがとう", "ありがとうございます", "有難う"]),
    ("sumimasen", &["すみません", "済みません"]),
    ("shitsurei", &["失礼", "失礼します", "しつれい"]),
    ("ohayou", &["おはよう", "おはようございます", "お早う"]),
    ("konnichiwa", &["こんにちは", "今日は"]),
    ("konbanwa", &["こんばんは", "今晩は"]),
    ("oyasumi", &["おやすみ", "お休みなさい"]),
    ("sayounara", &["さようなら"]),
    ("wakarimashita", &["分かりました", "わかりました"]),
    ("daijoubu", &["大丈夫", "だいじょうぶ"]),
    ("gomen", &["ごめん", "ごめんなさい", "御免"]),
    // Geography, Languages & Daily High-Frequency
    ("nihongo", &["日本語", "にほんご"]),
    ("chuugokugo", &["中国語", "ちゅうごくご"]),
    ("eigo", &["英語", "えいご"]),
    ("nihon", &["日本", "にほん", "🇯🇵"]),
    ("chuugoku", &["中国", "ちゅうごく", "🇨🇳"]),
    ("taiwan", &["台湾", "たいわん", "🇹🇼"]),
    ("tokyo", &["東京", "とうきょう"]),
    ("toukyou", &["東京", "とうきょう"]),
    ("osaka", &["大阪", "おおさか"]),
    ("oosaka", &["大阪", "おおさか"]),
    ("kyoto", &["京都", "きょうと"]),
    ("kyouto", &["京都", "きょうと"]),
    ("yokohama", &["横浜", "よこはま"]),
    ("shibuya", &["渋谷", "しぶや"]),
    ("shinjuku", &["新宿", "しんじゅく"]),
    ("akihabara", &["秋葉原", "あきはばら"]),
    ("ashita", &["明日", "あした"]),
    ("kyou", &["今日", "きょう"]),
    ("kinou", &["昨日", "きのう"]),
    ("raishuu", &["来週", "らいしゅう"]),
    ("konshuu", &["今週", "こんしゅう"]),
    ("senshuu", &["先週", "せんしゅう"]),
    ("raigetsu", &["来月", "らいげつ"]),
    ("kongetsu", &["今月", "こんげつ"]),
    ("kotoshi", &["今年", "ことし"]),
    ("rainen", &["来年", "らいねん"]),
    ("mainichi", &["毎日", "まいにち"]),
    ("jikan", &["時間", "じかん"]),
    ("basho", &["場所", "ばしょ"]),
    ("yasashii", &["優しい", "やさしい", "易しい"]),
    ("kawaii", &["可愛い", "かわいい", "カワイイ"]),
    ("oishii", &["美味しい", "おいしい"]),
    ("tanoshii", &["楽しい", "たのしい"]),
    ("ureshii", &["嬉しい", "うれしい"]),
    ("kanashii", &["悲しい", "かなしい"]),
    ("isogashii", &["忙しい", "いそがしい"]),
    ("muzukashii", &["難しい", "むずかしい"]),
    ("atarashii", &["新しい", "あたらしい"]),
    ("subarashii", &["素晴らしい", "すばらしい"]),
    ("omoshiroi", &["面白い", "おもしろい"]),
    ("sugoi", &["凄い", "すごい", "スゴイ"]),
    ("hontou", &["本当", "ほんとう"]),
    ("chotto", &["ちょっと"]),
    ("motto", &["もっと"]),
    ("tabun", &["多分", "たぶん"]),
    ("zettai", &["絶対", "ぜったい"]),
    ("watashi", &["私", "わたし"]),
    ("boku", &["僕", "ぼく"]),
    ("anata", &["あなた", "貴方"]),
    ("minna", &["みんな", "皆"]),
    ("tomodachi", &["友達", "ともだち"]),
    ("kazoku", &["家族", "かぞく"]),
    ("denwa", &["電話", "でんわ"]),
    ("densha", &["電車", "でんしゃ"]),
    ("shashin", &["写真", "しゃしん"]),
    ("ongaku", &["音楽", "おんがく"]),
    ("eiga", &["映画", "えいが"]),
    ("anime", &["アニメ", "あにめ"]),
    ("manga", &["漫画", "マンガ", "まんが"]),
    ("geemu", &["ゲーム", "げーむ"]),
    ("koohii", &["コーヒー"]),
    ("raamen", &["ラーメン"]),
    ("sushi", &["寿司", "すし"]),
    ("ryokou", &["旅行", "りょこう"]),
    ("tenki", &["天気", "てんき"]),
    ("genki", &["元気", "げんき"]),
];

/// JP01/JP02/JP03/JP05: Accurate Japanese Romaji -> Hiragana conversion.
/// - Handles `nn` + vowel/y (`onnanoko` -> `おんなのこ`, `minna` -> `みんな`)
/// - Handles `tch` geminate (`matcha` -> `まっちゃ`)
/// - Converts trailing `n` -> `ん` when `finalize_trailing_n == true` (`kaban` -> `かばん`)
/// - Advances safely by `ch.len_utf8()` on non-ASCII inputs.
fn romaji_to_hiragana_ex(input: &str, finalize_trailing_n: bool) -> String {
    let lower = input.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let n = bytes.len();
    let mut out = String::with_capacity(n * 3);
    let mut i = 0usize;
    while i < n {
        // JP03: `tch` -> `っ` + `ch` (e.g. matcha -> まっちゃ)
        if lower[i..].starts_with("tch") {
            out.push('っ');
            i += 1;
            continue;
        }
        // Geminate double consonant -> っ (except vowels, 'n', 'l', 'x')
        if i + 1 < n
            && bytes[i] == bytes[i + 1]
            && bytes[i].is_ascii_alphabetic()
            && !matches!(bytes[i], b'a' | b'i' | b'u' | b'e' | b'o' | b'n' | b'l' | b'x')
        {
            out.push('っ');
            i += 1;
            continue;
        }
        // JP01: `nn` before vowel or 'y' -> emit `ん` for ONLY the first 'n' so second 'n' forms `na/ni/nu/ne/no/ny`!
        if i + 2 < n
            && bytes[i] == b'n'
            && bytes[i + 1] == b'n'
            && matches!(bytes[i + 2], b'a' | b'i' | b'u' | b'e' | b'o' | b'y')
        {
            out.push('ん');
            i += 1;
            continue;
        }
        let mut matched = false;
        for (rom, hira) in JA_ROMAJI_TABLE {
            if lower[i..].starts_with(rom) {
                out.push_str(hira);
                i += rom.len();
                matched = true;
                break;
            }
        }
        if matched {
            continue;
        }
        // Standalone 'n' before non-vowel/non-y consonant, OR trailing 'n' when finalizing
        if bytes[i] == b'n' {
            if i + 1 < n
                && !matches!(
                    bytes[i + 1],
                    b'a' | b'i' | b'u' | b'e' | b'o' | b'y' | b'n' | b'\''
                )
            {
                out.push('ん');
                i += 1;
                continue;
            }
            if finalize_trailing_n && i + 1 == n {
                out.push('ん');
                i += 1;
                continue;
            }
        }
        // JP05: Advance by full UTF-8 scalar length on unknown/non-ASCII chars
        if let Some(ch) = lower[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn hiragana_to_katakana(hira: &str) -> String {
    hira.chars()
        .map(|c| {
            let u = c as u32;
            if (0x3041..=0x3096).contains(&u) {
                char::from_u32(u + 0x60).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

fn japanese_punctuation(ch: char) -> Option<&'static str> {
    match ch {
        ',' => Some("、"),
        '.' => Some("。"),
        '[' => Some("「"),
        ']' => Some("」"),
        '-' => Some("ー"),
        '/' => Some("・"),
        '?' => Some("？"),
        '!' => Some("！"),
        '(' => Some("（"),
        ')' => Some("）"),
        '~' => Some("〜"),
        _ => None,
    }
}

fn chinese_punctuation(ch: char) -> Option<&'static str> {
    match ch {
        ',' => Some("，"),
        '.' => Some("。"),
        '?' => Some("？"),
        '!' => Some("！"),
        ':' => Some("："),
        ';' => Some("；"),
        '(' => Some("（"),
        ')' => Some("）"),
        '<' => Some("《"),
        '>' => Some("》"),
        '[' => Some("【"),
        ']' => Some("】"),
        '\\' => Some("、"),
        '~' => Some("～"),
        '$' => Some("￥"),
        '^' => Some("……"),
        '_' => Some("——"),
        _ => None,
    }
}

fn accent_candidates(filter: Option<char>) -> Vec<CandidateItem> {
    let items: &[&str] = match filter {
        Some('a') => &["á", "à", "â", "ä", "ã", "å", "ā", "æ", "ă"],
        Some('A') => &["Á", "À", "Â", "Ä", "Ã", "Å", "Ā", "Æ", "Ă"],
        Some('e') => &["é", "è", "ê", "ë", "ē", "ė", "ę", "ě"],
        Some('E') => &["É", "È", "Ê", "Ë", "Ē", "Ė", "Ę", "Ě"],
        Some('i') => &["í", "ì", "î", "ï", "ī", "į", "ı"],
        Some('I') => &["Í", "Ì", "Î", "Ï", "Ī", "Į", "İ"],
        Some('o') => &["ó", "ò", "ô", "ö", "õ", "ø", "ō", "œ"],
        Some('O') => &["Ó", "Ò", "Ô", "Ö", "Õ", "Ø", "Ō", "Œ"],
        Some('u') => &["ú", "ù", "û", "ü", "ū", "ů", "ű"],
        Some('U') => &["Ú", "Ù", "Û", "Ü", "Ū", "Ů", "Ű"],
        Some('c') => &["ç", "ć", "č"],
        Some('C') => &["Ç", "Ć", "Č"],
        Some('n') => &["ñ", "ń", "ň"],
        Some('N') => &["Ñ", "Ń", "Ň"],
        Some('s') => &["ß", "ś", "š", "ş"],
        Some('S') => &["Ś", "Š", "Ş"],
        _ => &["é", "è", "ê", "à", "ç", "ü", "ñ", "ö", "ä"],
    };
    items
        .iter()
        .map(|s| CandidateItem {
            text: (*s).to_string(),
            comment: String::new(),
            kind: "accent".into(),
            is_pinned: false,
        })
        .collect()
}

fn has_accent_group(ch: char) -> bool {
    matches!(
        ch,
        'a' | 'A' | 'e' | 'E' | 'i' | 'I' | 'o' | 'O' | 'u' | 'U' | 'c' | 'C' | 'n' | 'N' | 's' | 'S'
    )
}

const MAX_USER_FREQ_FILE_BYTES: u64 = 512 * 1024;
const MAX_USER_FREQ_KEY_BYTES: usize = 64;
const MAX_CANDIDATE_TEXT_BYTES: usize = 256;

fn to_full_width(ch: char) -> char {
    match ch {
        ' ' => '\u{3000}',
        '!'..='~' => char::from_u32((ch as u32) + 0xFEE0).unwrap_or(ch),
        _ => ch,
    }
}

pub struct BuiltinEngine {
    raw_buffer: String,
    page_no: usize,
    highlighted_index: usize,
    is_ascii_mode: bool,
    is_ascii_punct: bool,
    is_full_shape: bool,
    is_traditional: bool,
    is_ja_mode: bool,
    accent_mode: bool,
    accent_filter: Option<char>,
    accent_restore_ascii: bool,
    double_quote_open: bool,
    single_quote_open: bool,
    ephemeral_no_learn: bool,
    user_freq: HashMap<String, u32>,
    user_freq_path: PathBuf,
    user_freq_updated_at_ms: i64,
    dirty_freq: bool,
    pending_freq_writes: u32,
    extra_by_full_py: HashMap<String, Vec<(String, u32)>>,
    extra_by_joined: HashMap<String, Vec<(String, u32)>>,
    loaded_extra_stats: HashMap<String, (usize, bool)>,
    loaded_extra_sig: String,
}

impl BuiltinEngine {
    fn load_user_freq_map(path: &Path) -> (HashMap<String, u32>, i64) {
        let updated_at_ms = std::fs::metadata(path)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let mut user_freq: HashMap<String, u32> = std::fs::metadata(path)
            .ok()
            .filter(|m| m.len() <= MAX_USER_FREQ_FILE_BYTES)
            .and_then(|_| std::fs::read_to_string(path).ok())
            .and_then(|s| serde_json::from_str::<HashMap<String, u32>>(&s).ok())
            .unwrap_or_default();
        user_freq.retain(|k, v| !k.is_empty() && k.len() <= MAX_USER_FREQ_KEY_BYTES && *v > 0);
        if user_freq.len() > MAX_USER_FREQ_ENTRIES {
            let mut pairs: Vec<(String, u32)> = user_freq.into_iter().collect();
            pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            pairs.truncate(MAX_USER_FREQ_ENTRIES);
            user_freq = pairs.into_iter().collect();
        }
        (user_freq, updated_at_ms)
    }

    pub fn new(profile_dir: &Path) -> Self {
        let user_freq_path = profile_dir.join("builtin_user_freq.json");
        let (user_freq, user_freq_updated_at_ms) = Self::load_user_freq_map(&user_freq_path);
        Self {
            raw_buffer: String::new(),
            page_no: 0,
            highlighted_index: 0,
            is_ascii_mode: false,
            is_ascii_punct: false,
            is_full_shape: false,
            is_traditional: false,
            is_ja_mode: false,
            accent_mode: false,
            accent_filter: None,
            accent_restore_ascii: false,
            double_quote_open: false,
            single_quote_open: false,
            ephemeral_no_learn: false,
            user_freq,
            user_freq_path,
            user_freq_updated_at_ms,
            dirty_freq: false,
            pending_freq_writes: 0,
            extra_by_full_py: HashMap::new(),
            extra_by_joined: HashMap::new(),
            loaded_extra_stats: HashMap::new(),
            loaded_extra_sig: String::new(),
        }
    }

    /// PRIV01: Switch active personal word-frequency profile directory cleanly on login/logout/account switch.
    pub fn switch_user_freq_dir(&mut self, profile_dir: &Path) {
        let target = profile_dir.join("builtin_user_freq.json");
        if target == self.user_freq_path {
            return;
        }
        let _ = self.flush_user_freq();
        let (user_freq, updated_at_ms) = Self::load_user_freq_map(&target);
        self.user_freq = user_freq;
        self.user_freq_path = target;
        self.user_freq_updated_at_ms = updated_at_ms;
        self.dirty_freq = false;
        self.pending_freq_writes = 0;
    }

    /// AP02: Replace in-memory `user_freq` cleanly from disk when active account profile switches
    /// on the same sandbox directory (e.g., iOS Keyboard Extension), preventing Account A -> B bleed!
    pub fn replace_user_freq_from_disk(&mut self) {
        let (user_freq, updated_at_ms) = Self::load_user_freq_map(&self.user_freq_path);
        self.user_freq = user_freq;
        self.user_freq_updated_at_ms = updated_at_ms;
        self.dirty_freq = false;
        self.pending_freq_writes = 0;
    }

    /// B14: After `symbol_pair_completion` emits a complete `“”`, reset open-quote toggle so next `"` opens again.
    pub fn reset_quote_open_after_pair(&mut self) {
        self.double_quote_open = false;
    }

    pub fn loaded_extra_sig(&self) -> &str {
        &self.loaded_extra_sig
    }

    pub fn compute_extra_dicts_sig(
        data_dir: &Path,
        use_extended_dicts: bool,
        enabled_ids: &[String],
    ) -> String {
        let mut sig = String::new();
        if use_extended_dicts && !enabled_ids.is_empty() {
            let mut sorted: Vec<&str> = enabled_ids.iter().map(|s| s.as_str()).collect();
            sorted.sort_unstable();
            sorted.dedup();
            for id in sorted {
                if let Some(p) = crate::extra_dicts::extra_dict_path(data_dir, id) {
                    if let Ok(meta) = std::fs::metadata(&p) {
                        let mtime = meta
                            .modified()
                            .ok()
                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|d| d.as_millis())
                            .unwrap_or(0);
                        sig.push_str(&format!("{id}:{}:{};", meta.len(), mtime));
                    }
                }
            }
        }
        sig
    }

    /// Builds extra-dict lookup maps off-lock so background installs/reloads never stall keystrokes!
    /// DICT03 + DICT04 + PERF03: Propagates real I/O read errors (never commits partial sig) and returns
    /// actual per-dict `(loaded_entries, truncated)` statistics.
    pub fn build_extra_dict_maps(
        data_dir: &Path,
        use_extended_dicts: bool,
        enabled_ids: &[String],
    ) -> std::io::Result<(
        String,
        HashMap<String, Vec<(String, u32)>>,
        HashMap<String, Vec<(String, u32)>>,
        HashMap<String, (usize, bool)>,
    )> {
        let sig = Self::compute_extra_dicts_sig(data_dir, use_extended_dicts, enabled_ids);
        let mut by_full_py: HashMap<String, Vec<(String, u32)>> = HashMap::new();
        let mut by_joined: HashMap<String, Vec<(String, u32)>> = HashMap::new();
        if !use_extended_dicts || enabled_ids.is_empty() {
            return Ok((sig, by_full_py, by_joined, HashMap::new()));
        }
        let (entries, stats) =
            crate::extra_dicts::load_enabled_extra_dict_entries_ex(data_dir, enabled_ids)?;
        for (py, word, wt) in entries {
            let joined: String = py.split_whitespace().collect();
            by_full_py.entry(py).or_default().push((word.clone(), wt));
            if !joined.is_empty() {
                by_joined.entry(joined).or_default().push((word, wt));
            }
        }
        for list in by_full_py.values_mut() {
            list.sort_unstable_by(|a, b| b.1.cmp(&a.1));
        }
        for list in by_joined.values_mut() {
            list.sort_unstable_by(|a, b| b.1.cmp(&a.1));
        }
        Ok((sig, by_full_py, by_joined, stats))
    }

    pub fn loaded_extra_stats(&self) -> &HashMap<String, (usize, bool)> {
        &self.loaded_extra_stats
    }

    /// LOCK01 + DICT03: Returns previous large HashMaps via `mem::replace` so callers drop them OUTSIDE the core mutex!
    pub fn swap_extra_dict_maps(
        &mut self,
        sig: String,
        by_full_py: HashMap<String, Vec<(String, u32)>>,
        by_joined: HashMap<String, Vec<(String, u32)>>,
        stats: HashMap<String, (usize, bool)>,
    ) -> (
        HashMap<String, Vec<(String, u32)>>,
        HashMap<String, Vec<(String, u32)>>,
    ) {
        self.loaded_extra_sig = sig;
        self.loaded_extra_stats = stats;
        let old_py = std::mem::replace(&mut self.extra_by_full_py, by_full_py);
        let old_joined = std::mem::replace(&mut self.extra_by_joined, by_joined);
        (old_py, old_joined)
    }

    /// AP-01 + DICT02 + DICT03 + LOCK01: Releases loaded optional dictionary maps under OS memory pressure.
    /// Returns `None` when already empty (avoiding spurious revision bumps), or `Some(old_maps)` to drop off-lock.
    pub fn clear_extra_dicts_memory(
        &mut self,
    ) -> Option<(
        HashMap<String, Vec<(String, u32)>>,
        HashMap<String, Vec<(String, u32)>>,
    )> {
        if self.extra_by_full_py.is_empty()
            && self.extra_by_joined.is_empty()
            && self.loaded_extra_stats.is_empty()
            && self.loaded_extra_sig.is_empty()
        {
            return None;
        }
        self.loaded_extra_sig.clear();
        self.loaded_extra_stats.clear();
        let old_py = std::mem::take(&mut self.extra_by_full_py);
        let old_joined = std::mem::take(&mut self.extra_by_joined);
        Some((old_py, old_joined))
    }

    /// EXTRA05 / DICT03 / DICT04: Loads user-enabled downloaded Wanxiang optional specialty dictionaries into
    /// BuiltinEngine overlay, skipping O(N) re-parse when `(use_extended_dicts, enabled_ids, file mtime/len)` is unchanged,
    /// and preserving previous maps on I/O error!
    pub fn reload_extra_dicts(
        &mut self,
        data_dir: &Path,
        use_extended_dicts: bool,
        enabled_ids: &[String],
    ) {
        let sig = Self::compute_extra_dicts_sig(data_dir, use_extended_dicts, enabled_ids);
        if sig == self.loaded_extra_sig {
            return;
        }
        if let Ok((built_sig, by_full_py, by_joined, stats)) =
            Self::build_extra_dict_maps(data_dir, use_extended_dicts, enabled_ids)
        {
            let _old = self.swap_extra_dict_maps(built_sig, by_full_py, by_joined, stats);
        }
    }

    pub fn clamp_page(&mut self, page_size: usize, merged_total: usize) {
        let ps = page_size.max(1);
        let max_page = merged_total.saturating_sub(1) / ps;
        if self.page_no > max_page {
            self.page_no = max_page;
        }
        let start = self.page_no.saturating_mul(ps);
        let page_len = merged_total.saturating_sub(start).min(ps);
        if page_len == 0 {
            self.highlighted_index = 0;
        } else if self.highlighted_index >= page_len {
            self.highlighted_index = page_len - 1;
        }
    }

    pub fn set_ephemeral_no_learn(&mut self, no_learn: bool) {
        self.ephemeral_no_learn = no_learn;
    }

    pub fn apply_settings(&mut self, settings: &XingYuSettings, preserved_ascii: Option<bool>) {
        self.is_ascii_punct = settings.input.ascii_punct_default;
        self.is_full_shape = settings.input.full_shape_default;
        self.is_traditional = settings.input.schema_id == "wanxiang_pro_tw";
        self.is_ja_mode = settings.input.schema_id == "jaroomaji";
        if let Some(a) = preserved_ascii {
            self.is_ascii_mode = a;
        } else {
            self.is_ascii_mode = !settings.input.initial_chinese;
        }
    }

    pub fn current_schema_id(&self) -> String {
        if self.is_ja_mode {
            "jaroomaji".into()
        } else if self.is_traditional {
            "wanxiang_pro_tw".into()
        } else {
            "wanxiang_pro".into()
        }
    }

    pub fn get_option(&self, name: &str) -> bool {
        match name {
            "ascii_mode" => self.is_ascii_mode,
            "ascii_punct" => self.is_ascii_punct,
            "full_shape" => self.is_full_shape,
            "s2tw" => self.is_traditional,
            _ => false,
        }
    }

    pub fn set_option(&mut self, name: &str, value: bool) {
        match name {
            "ascii_mode" => self.is_ascii_mode = value,
            "ascii_punct" => self.is_ascii_punct = value,
            "full_shape" => self.is_full_shape = value,
            "s2tw" => self.is_traditional = value,
            _ => {}
        }
    }

    pub fn select_schema(&mut self, schema_id: &str) {
        // TW02: Reset mutually exclusive language flags cleanly on schema change
        if schema_id == "jaroomaji" {
            self.is_ja_mode = true;
            self.is_traditional = false;
        } else if schema_id == "wanxiang_pro_tw" {
            self.is_ja_mode = false;
            self.is_traditional = true;
        } else {
            self.is_ja_mode = false;
            self.is_traditional = false;
        }
    }

    pub fn raw_input(&self) -> String {
        self.raw_buffer.clone()
    }

    pub fn is_accent_mode(&self) -> bool {
        self.accent_mode
    }

    pub fn enter_accent_mode(&mut self) {
        // AC01: Preserve original ascii state if re-entering accent mode twice
        if !self.accent_mode {
            self.accent_restore_ascii = self.is_ascii_mode;
        }
        self.is_ascii_mode = false;
        self.accent_mode = true;
        self.accent_filter = None;
    }

    pub fn exit_accent_mode(&mut self) {
        if self.accent_mode {
            self.accent_mode = false;
            self.accent_filter = None;
            if self.accent_restore_ascii {
                self.accent_restore_ascii = false;
                self.is_ascii_mode = true;
            }
        }
    }

    pub fn clear(&mut self) {
        self.raw_buffer.clear();
        self.page_no = 0;
        self.highlighted_index = 0;
        self.exit_accent_mode();
    }

    fn record_freq(&mut self, word: &str, learn_freq: bool) {
        if !learn_freq || self.ephemeral_no_learn || word.is_empty() || word.len() > MAX_USER_FREQ_KEY_BYTES {
            return;
        }
        let count = self.user_freq.entry(word.to_string()).or_insert(0);
        *count = count.saturating_add(1);
        while self.user_freq.len() > MAX_USER_FREQ_ENTRIES {
            // Bounded eviction keeps mobile memory flat (<200KB)
            if let Some(min_k) = self
                .user_freq
                .iter()
                .min_by_key(|(_, v)| *v)
                .map(|(k, _)| k.clone())
            {
                self.user_freq.remove(&min_k);
            } else {
                break;
            }
        }
        self.dirty_freq = true;
        self.user_freq_updated_at_ms = chrono::Utc::now().timestamp_millis();
        self.pending_freq_writes = self.pending_freq_writes.saturating_add(1);
        // DATA01 + AND-P0-02: Coalesced non-blocking background flush every 8 commits (off keystroke hot path!)
        // so Windows Server / desktop sessions never lose learned words or expose stale data to Studio sync.
        #[cfg(not(target_os = "ios"))]
        if self.pending_freq_writes >= 8 {
            if let Ok(bytes) = serde_json::to_vec(&self.user_freq) {
                enqueue_async_user_freq_flush(self.user_freq_path.clone(), bytes);
                self.pending_freq_writes = 0;
            }
        }
    }

    pub fn pending_freq_writes(&self) -> u32 {
        self.pending_freq_writes
    }

    /// MEM03 / MEM03B / DATA01: Synchronously flush unsaved user frequency updates cleanly and
    /// supersede any older queued background write for the same path.
    pub fn flush_user_freq(&mut self) -> std::io::Result<()> {
        if !self.dirty_freq {
            return Ok(());
        }
        let bytes = serde_json::to_vec(&self.user_freq)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        write_user_freq_atomic_serialized(&self.user_freq_path, &bytes)?;
        self.dirty_freq = false;
        self.pending_freq_writes = 0;
        Ok(())
    }

    /// NEW-SYNC01: Reload and max-merge `builtin_user_freq.json` from disk (e.g. after iOS App Group exchange).
    pub fn reload_user_freq_from_disk(&mut self) {
        let Ok(meta) = std::fs::metadata(&self.user_freq_path) else {
            return;
        };
        if meta.len() > MAX_USER_FREQ_FILE_BYTES {
            return;
        }
        let Ok(raw) = std::fs::read(&self.user_freq_path) else {
            return;
        };
        let Ok(disk_map) = serde_json::from_slice::<HashMap<String, u32>>(&raw) else {
            return;
        };
        let mut changed = false;
        for (k, v) in disk_map {
            if k.is_empty() || k.len() > MAX_USER_FREQ_KEY_BYTES || v == 0 {
                continue;
            }
            let entry = self.user_freq.entry(k).or_insert(0);
            if v > *entry {
                *entry = v;
                changed = true;
            }
        }
        if self.user_freq.len() > MAX_USER_FREQ_ENTRIES {
            let mut pairs: Vec<(String, u32)> = self.user_freq.drain().collect();
            pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            pairs.truncate(MAX_USER_FREQ_ENTRIES);
            self.user_freq = pairs.into_iter().collect();
        }
        let disk_mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        if changed || disk_mtime > self.user_freq_updated_at_ms {
            self.user_freq_updated_at_ms = self
                .user_freq_updated_at_ms
                .max(disk_mtime)
                .max(if changed { chrono::Utc::now().timestamp_millis() } else { 0 });
        }
    }

    /// SYNC04: Export bounded local learned frequency table as base64 JSON for cloud sync.
    pub fn export_user_freq_b64(&self) -> (Option<String>, i64) {
        if self.user_freq.is_empty() {
            return (None, self.user_freq_updated_at_ms);
        }
        use base64::Engine as _;
        match serde_json::to_vec(&self.user_freq) {
            Ok(bytes) if (bytes.len() as u64) <= MAX_USER_FREQ_FILE_BYTES => (
                Some(base64::engine::general_purpose::STANDARD.encode(bytes)),
                self.user_freq_updated_at_ms.max(1),
            ),
            _ => (None, self.user_freq_updated_at_ms),
        }
    }

    /// A13 / A14: Pre-validates and merges remote user frequency snapshot into a staged copy
    /// WITHOUT touching in-memory state or disk yet, returning `(merged_map, new_ts, json_bytes, changed)`.
    pub fn stage_user_freq_import(
        &self,
        b64: &str,
        updated_at_ms: i64,
    ) -> std::io::Result<(HashMap<String, u32>, i64, Vec<u8>, bool)> {
        use base64::Engine as _;
        let raw = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        if raw.len() as u64 > MAX_USER_FREQ_FILE_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "userdb snapshot exceeds size cap",
            ));
        }
        let remote: HashMap<String, u32> = serde_json::from_slice(&raw)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let mut next = self.user_freq.clone();
        let mut changed = false;
        for (k, v) in remote {
            if k.is_empty() || k.len() > MAX_USER_FREQ_KEY_BYTES || v == 0 {
                continue;
            }
            let entry = next.entry(k).or_insert(0);
            if v > *entry {
                *entry = v;
                changed = true;
            }
        }
        if next.len() > MAX_USER_FREQ_ENTRIES {
            let mut pairs: Vec<(String, u32)> = next.into_iter().collect();
            pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            pairs.truncate(MAX_USER_FREQ_ENTRIES);
            next = pairs.into_iter().collect();
        }
        let next_ts = self.user_freq_updated_at_ms.max(updated_at_ms);
        let bytes = serde_json::to_vec(&next)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        Ok((next, next_ts, bytes, changed))
    }

    pub fn user_freq_path(&self) -> &Path {
        &self.user_freq_path
    }

    pub fn commit_staged_user_freq(&mut self, next: HashMap<String, u32>, next_ts: i64) {
        self.user_freq = next;
        self.user_freq_updated_at_ms = self.user_freq_updated_at_ms.max(next_ts);
        self.dirty_freq = false;
        self.pending_freq_writes = 0;
    }

    /// SYNC04 + DATA01: Merge remote base64 JSON frequency snapshot non-destructively (max count per word)
    /// and persist via unified serialized writer so queued async flushes can never overwrite it.
    pub fn import_user_freq_b64(&mut self, b64: &str, updated_at_ms: i64) -> std::io::Result<bool> {
        let (next, next_ts, bytes, changed) = self.stage_user_freq_import(b64, updated_at_ms)?;
        if changed || updated_at_ms > self.user_freq_updated_at_ms {
            write_user_freq_atomic_serialized(&self.user_freq_path, &bytes)?;
            self.commit_staged_user_freq(next, next_ts);
        }
        Ok(changed)
    }

    fn build_all_candidates(&self, settings: &XingYuSettings) -> (String, Vec<(CandidateItem, usize)>, Option<usize>) {
        if self.raw_buffer.is_empty() {
            return (String::new(), Vec::new(), None);
        }
        let full_len = self.raw_buffer.len();
        let inp = &settings.input;

        if self.is_ja_mode {
            // PERF01: Use independent lazy Japanese romaji index (0.05ms, <4KB) without touching Chinese lexicon!
            let by_ja_word = ja_lexicon();
            let lower = self.raw_buffer.to_ascii_lowercase();
            let mut out: Vec<String> = Vec::with_capacity(16);
            let mut seen_ja: HashSet<String> = HashSet::with_capacity(16);
            let mut push_uniq = |s: String| {
                if s.is_empty() {
                    return;
                }
                // JP07: Apply emoji_enabled filter uniformly to Japanese candidates (e.g. 🇯🇵/🇹🇼)
                if !inp.emoji_enabled && s.chars().any(|c| (c as u32) >= 0x1F000) {
                    return;
                }
                if seen_ja.insert(s.clone()) {
                    out.push(s);
                }
            };
            let start = by_ja_word.partition_point(|e| e.0 < lower.as_str());
            for &(k, vals) in &by_ja_word[start..] {
                if k != lower.as_str() {
                    break;
                }
                for &v in vals {
                    push_uniq(v.to_string());
                }
            }
            // JP02: Preedit keeps pending trailing 'n' visually live, while candidates finalize trailing 'n' -> 'ん'
            let hira_preedit = romaji_to_hiragana_ex(&lower, false);
            let hira_final = romaji_to_hiragana_ex(&lower, true);
            let kata_final = hiragana_to_katakana(&hira_final);
            push_uniq(hira_final);
            push_uniq(kata_final);
            if lower.len() >= 2 {
                for &(k, vals) in &by_ja_word[start..] {
                    if !k.starts_with(lower.as_str()) {
                        break;
                    }
                    if k != lower.as_str() {
                        for &v in vals {
                            push_uniq(v.to_string());
                        }
                    }
                }
            }
            push_uniq(self.raw_buffer.clone());
            let items = out
                .into_iter()
                .take(45)
                .map(|text| {
                    (
                        CandidateItem {
                            text,
                            comment: String::new(),
                            kind: "native".into(),
                            is_pinned: false,
                        },
                        full_len,
                    )
                })
                .collect();
            return (hira_preedit, items, None);
        }

        let lex = lexicon();
        let is_shuangpin = inp.input_mode == "shuangpin";
        // AUX01 / AUX01B: In Xiaohe Shuangpin, support BOTH Shift-uppercase (`uiH`/`uiOR`)
        // AND `/` indirect aux (`ui/h`/`ui/or`) to actually filter candidates by Xiaohe shape code!
        let mut xiaohe_aux_suffix: Option<String> = None;
        let pinyin_raw = if is_shuangpin
            && inp.shuangpin_scheme == "xiaohe"
            && inp.xiaohe_aux_enabled
        {
            if let Some((stem, aux)) = self.raw_buffer.split_once('/') {
                if !stem.is_empty()
                    && (1..=2).contains(&aux.len())
                    && aux.bytes().all(|b| b.is_ascii_alphabetic())
                    && stem.bytes().all(|b| b.is_ascii_lowercase() || b == b'\'')
                {
                    xiaohe_aux_suffix = Some(aux.to_ascii_lowercase());
                    stem
                } else {
                    self.raw_buffer.as_str()
                }
            } else {
                let upper_tail_len = self
                    .raw_buffer
                    .bytes()
                    .rev()
                    .take_while(|b| b.is_ascii_uppercase())
                    .count();
                let stem_len = self.raw_buffer.len().saturating_sub(upper_tail_len);
                if (1..=2).contains(&upper_tail_len)
                    && stem_len >= 2
                    && stem_len % 2 == 0
                    && self.raw_buffer[..stem_len]
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b == b'\'')
                {
                    xiaohe_aux_suffix = Some(self.raw_buffer[stem_len..].to_ascii_lowercase());
                    &self.raw_buffer[..stem_len]
                } else {
                    self.raw_buffer.as_str()
                }
            }
        } else {
            self.raw_buffer.as_str()
        };
        let lower = pinyin_raw.to_ascii_lowercase();

        let (syllables, raw_tokens, decoded_span, preedit) = if is_shuangpin {
            let (full, raw_pairs, dec_bytes) =
                decode_shuangpin(&inp.shuangpin_scheme, &lower, inp.last_initial_enabled);
            let aux_label = xiaohe_aux_suffix
                .as_deref()
                .map(|a| format!("·{}", a.to_ascii_uppercase()))
                .unwrap_or_default();
            let pre = if inp.full_pinyin_preedit && !full.is_empty() {
                format!("{}{}  [{}]", raw_pairs.join("'"), aux_label, full.join("'"))
            } else {
                format!("{}{}", raw_pairs.join("'"), aux_label)
            };
            let span = if xiaohe_aux_suffix.is_some() && dec_bytes == lower.len() {
                full_len
            } else {
                dec_bytes
            };
            (full, raw_pairs, span, pre)
        } else {
            let syls = segment_quanpin(&lower);
            let pre = syls.join(" ");
            (syls.clone(), syls, full_len, pre)
        };
        let match_consume = if is_shuangpin { decoded_span } else { full_len };

        let prefix_raw_bytes = |span: usize| -> usize {
            let mut consumed = 0usize;
            let bytes = self.raw_buffer.as_bytes();
            for tok in raw_tokens.iter().take(span) {
                while consumed < bytes.len() && bytes[consumed] == b'\'' {
                    consumed += 1;
                }
                consumed = (consumed + tok.len()).min(bytes.len());
            }
            while consumed < bytes.len() && bytes[consumed] == b'\'' {
                consumed += 1;
            }
            consumed
        };

        // QP01: Rank strictly by (tier, score) so high-weight single-char prefixes (e.g. "的" = 53M)
        // NEVER outrank full-word matches (e.g. "德国" = 11M)!
        let mut scored: Vec<(String, u8, u64, usize)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut push_cand = |raw_text: &str, tier: u8, base_score: u64, consumed: usize| {
            let text = if self.is_traditional {
                convert_s2tw(raw_text)
            } else {
                raw_text.to_string()
            };
            if !inp.emoji_enabled && text.chars().any(|c| (c as u32) >= 0x1F000) {
                return;
            }
            if seen.insert(text.clone()) {
                let user_boost = self.user_freq.get(&text).copied().unwrap_or(0) as u64 * 50_000;
                scored.push((text, tier, base_score.saturating_add(user_boost), consumed));
            }
        };

        // 1. Direct exact joined lookup (tier 6: builtin core + user-enabled Wanxiang specialty dicts)
        if let Some(list) = lex.by_joined.get(&lower) {
            for (t, wt) in list.iter().take(48) {
                if is_shuangpin && !t.chars().any(|c| c.is_ascii_alphabetic() || c == '@' || c == ':') {
                    continue;
                }
                push_cand(t, 6, *wt as u64, full_len);
            }
        }
        if !is_shuangpin {
            if let Some(list) = self.extra_by_joined.get(&lower) {
                for (t, wt) in list.iter().take(48) {
                    push_cand(t, 6, (*wt as u64).saturating_add(500), full_len);
                }
            }
        }
        let full_key = if syllables.is_empty() {
            String::new()
        } else {
            syllables.join(" ")
        };
        if !full_key.is_empty() {
            if let Some(list) = self.extra_by_full_py.get(full_key.as_str()) {
                for (t, wt) in list.iter().take(48) {
                    push_cand(t, 6, (*wt as u64).saturating_add(500), match_consume);
                }
            }
        }

        // 2. Exact full syllable sequence lookup (tier 6; QP02: keep up to 96 so ALL 67 `shi` chars are reachable!)
        if !full_key.is_empty() {
            if let Some(list) = lex.by_full_py.get(full_key.as_str()) {
                for (t, wt) in list.iter().take(96) {
                    push_cand(t, 6, *wt as u64, match_consume);
                }
            }
            if !is_shuangpin && inp.fuzzy.enabled && syllables.len() <= 3 {
                let mut variants = vec![String::new()];
                for syl in &syllables {
                    let alts = expand_fuzzy_syllable(syl, &inp.fuzzy);
                    let mut next = Vec::new();
                    for prefix in &variants {
                        for alt in &alts {
                            let combined = if prefix.is_empty() {
                                alt.clone()
                            } else {
                                format!("{prefix} {alt}")
                            };
                            next.push(combined);
                            if next.len() >= 12 {
                                break;
                            }
                        }
                        if next.len() >= 12 {
                            break;
                        }
                    }
                    variants = next;
                }
                for v in variants {
                    if v == full_key {
                        continue;
                    }
                    if let Some(list) = lex.by_full_py.get(v.as_str()) {
                        for (t, wt) in list.iter().take(12) {
                            push_cand(t, 5, *wt as u64, match_consume);
                        }
                    }
                }
            }

            // 3. Last-syllable initial match (tier 4; SP07: supports 1-char initials AND 2-char zh/ch/sh!)
            if syllables.len() >= 2 {
                let last = syllables.last().unwrap();
                let is_valid_initial = (last.len() == 1 && last.chars().all(|c| c.is_ascii_alphabetic()))
                    || matches!(last.as_str(), "zh" | "ch" | "sh");
                if is_valid_initial && (inp.last_initial_enabled || (!is_shuangpin && inp.super_jianpin)) {
                    let prefix_str = syllables[..syllables.len() - 1].join(" ");
                    let want_prefix = format!("{prefix_str} {last}");
                    let want_syls = syllables.len() as u16;
                    let start = lex
                        .by_full_py_top
                        .partition_point(|e| e.0 < want_prefix.as_str());
                    let mut matches: Vec<(&'static str, u32)> = Vec::new();
                    for &(k, syl_cnt, t, wt) in &lex.by_full_py_top[start..] {
                        if !k.starts_with(want_prefix.as_str()) {
                            break;
                        }
                        if syl_cnt == want_syls {
                            matches.push((t, wt));
                        }
                    }
                    matches.sort_unstable_by(|a, b| b.1.cmp(&a.1));
                    for (t, wt) in matches.into_iter().take(12) {
                        push_cand(t, 4, wt as u64, match_consume);
                    }
                }
            }

            // 4. Greedy multi-word sentence composition for longer inputs (tier 5)
            if syllables.len() >= 2 {
                let mut sentence = String::new();
                let mut pos = 0usize;
                let mut ok_all = true;
                while pos < syllables.len() {
                    let mut picked = None;
                    let max_span = (syllables.len() - pos).min(4);
                    for span in (1..=max_span).rev() {
                        let key = syllables[pos..pos + span].join(" ");
                        if let Some(list) = lex.by_full_py.get(key.as_str()) {
                            if let Some((t, _)) = list.first() {
                                picked = Some((*t, span));
                                break;
                            }
                        }
                    }
                    if let Some((t, span)) = picked {
                        sentence.push_str(t);
                        pos += span;
                    } else {
                        ok_all = false;
                        break;
                    }
                }
                if ok_all && !sentence.is_empty() {
                    push_cand(&sentence, 5, 1_000_000, match_consume);
                }
            }
        }

        // 5. Quanpin Super-Jianpin (tier 3)
        if !is_shuangpin && inp.super_jianpin && lower.len() >= 2 && lower.chars().all(|c| c.is_ascii_alphabetic()) {
            if let Some(list) = lex.by_initials.get(&lower) {
                for (t, wt) in list.iter().take(12) {
                    push_cand(t, 3, *wt as u64, full_len);
                }
            }
        }

        // 6. Prefix single/two-syllable candidates so user can commit word-by-word (tier 1-2)
        if syllables.len() >= 2 {
            for span in (1..syllables.len().min(4)).rev() {
                let key = syllables[..span].join(" ");
                let consumed = prefix_raw_bytes(span);
                if let Some(list) = lex.by_full_py.get(key.as_str()) {
                    for (t, wt) in list.iter().take(6) {
                        push_cand(t, (span as u8).min(2), *wt as u64, consumed);
                    }
                }
            }
        } else if syllables.len() == 1 {
            let s0 = &syllables[0];
            if s0.len() == 1 {
                let common_initial: &[(&str, &[&str])] = &[
                    ("d", &["的", "到", "对", "大", "都", "但"]),
                    ("w", &["我", "为", "无", "网", "问", "外"]),
                    ("b", &["不", "把", "被", "本", "比", "并"]),
                    ("n", &["你", "能", "那", "年", "内", "南"]),
                    ("t", &["他", "她", "它", "天", "同", "太"]),
                    ("z", &["在", "中", "这", "自", "之", "做"]),
                    ("y", &["一", "有", "也", "要", "以", "用"]),
                    ("s", &["是", "上", "说", "时", "生", "事"]),
                    ("g", &["个", "国", "过", "高", "给", "更"]),
                    ("h", &["和", "好", "会", "很", "后", "还"]),
                    ("j", &["就", "家", "经", "进", "将", "见"]),
                    ("l", &["了", "来", "里", "老", "力", "两"]),
                    ("m", &["们", "没", "美", "明", "面", "每"]),
                    ("q", &["去", "起", "前", "全", "请", "情"]),
                    ("r", &["人", "日", "如", "然", "让", "认"]),
                    ("x", &["小", "想", "下", "新", "学", "星"]),
                    ("c", &["从", "出", "成", "长", "次", "此"]),
                    ("k", &["可", "看", "开", "空", "快", "口"]),
                    ("f", &["发", "分", "方", "法", "风", "放"]),
                    ("p", &["平", "品", "片", "排", "朋", "旁"]),
                ];
                for (k, chars) in common_initial {
                    if *k == s0.as_str() {
                        for (idx, c) in chars.iter().enumerate() {
                            push_cand(c, 4, 1_000_000 - (idx as u64 * 1000), match_consume);
                        }
                    }
                }
            }
        }

        // QP01/QP02/QP04: Sort strictly by (tier desc, score desc), apply Xiaohe aux shape filtering (AUX01B)
        // when trailing uppercase or `/` aux letters are supplied, keep up to 96, and preserve raw ASCII fallback!
        scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)));
        if let Some(ref aux) = xiaohe_aux_suffix {
            let matches_aux = |text: &str| -> bool {
                let mut chars = text.chars();
                let Some(first_ch) = chars.next() else {
                    return false;
                };
                if let Some(codes) = lex.xiaohe_aux.get(&first_ch) {
                    if codes.split(',').any(|c| c.starts_with(aux.as_str())) {
                        return true;
                    }
                }
                if aux.len() == 2 && text.chars().count() >= 2 {
                    if let Some(last_ch) = text.chars().last() {
                        if let (Some(c1), Some(c2)) = (lex.xiaohe_aux.get(&first_ch), lex.xiaohe_aux.get(&last_ch)) {
                            let b0 = aux.as_bytes()[0] as char;
                            let b1 = aux.as_bytes()[1] as char;
                            if c1.split(',').any(|c| c.starts_with(b0))
                                && c2.split(',').any(|c| c.starts_with(b1))
                            {
                                return true;
                            }
                        }
                    }
                }
                false
            };
            let filtered: Vec<(String, u8, u64, usize)> = scored
                .iter()
                .filter(|(t, _, _, _)| matches_aux(t))
                .cloned()
                .collect();
            scored = filtered;
        }
        let mut items: Vec<(CandidateItem, usize)> = scored
            .into_iter()
            .take(96)
            .map(|(text, _, _, consumed)| {
                (
                    CandidateItem {
                        text,
                        comment: String::new(),
                        kind: "native".into(),
                        is_pinned: false,
                    },
                    consumed,
                )
            })
            .collect();
        // RAW01: Only keep raw ASCII tail option when real candidates already exist,
        // and track its exact index so build_merged_candidates can strip it if prefs delete all real words.
        let mut raw_fallback_idx = None;
        if !items.is_empty() && !items.iter().any(|(c, _)| c.text == self.raw_buffer) {
            raw_fallback_idx = Some(items.len());
            items.push((
                CandidateItem {
                    text: self.raw_buffer.clone(),
                    comment: String::new(),
                    kind: "native".into(),
                    is_pinned: false,
                },
                full_len,
            ));
        }
        (preedit, items, raw_fallback_idx)
    }

    pub fn process_key(
        &mut self,
        keycode: i32,
        mask: i32,
        settings: &XingYuSettings,
    ) -> (bool, Option<String>) {
        self.process_key_with_total(keycode, mask, settings, None)
    }

    /// UI01: Uses merged candidate total length (including AI, custom phrases, and deleted prefs)
    /// when navigating arrows and pages so injected candidates on page boundaries are always reachable.
    pub fn process_key_with_total(
        &mut self,
        keycode: i32,
        mask: i32,
        settings: &XingYuSettings,
        merged_total_override: Option<usize>,
    ) -> (bool, Option<String>) {
        let is_release = (mask & (1 << 30)) != 0;
        let ctrl = (mask & (1 << 2)) != 0;
        let shift = (mask & (1 << 0)) != 0;
        let alt = (mask & (1 << 3)) != 0;

        if is_release {
            return (false, None);
        }

        // Ctrl+Shift+' -> accented letter picker
        if ctrl && shift && !alt && (keycode == 0x27 || keycode == 0x22) {
            self.enter_accent_mode();
            return (true, None);
        }

        if self.accent_mode {
            // AC02: Never swallow Ctrl/Alt shortcuts (Ctrl+C, Ctrl+V, etc.)
            if ctrl || alt {
                return (false, None);
            }
            if keycode == 0xFF1B {
                self.exit_accent_mode();
                return (true, None);
            }
            if keycode == 0xFF08 {
                if self.accent_filter.is_some() {
                    self.accent_filter = None;
                } else {
                    self.exit_accent_mode();
                }
                return (true, None);
            }
            if (0x31..=0x39).contains(&keycode) {
                let idx = (keycode - 0x31) as usize;
                let list = accent_candidates(self.accent_filter);
                if let Some(chosen) = list.get(idx) {
                    let out = chosen.text.clone();
                    self.exit_accent_mode();
                    return (true, Some(out));
                }
                return (true, None);
            }
            if (0x21..=0x7E).contains(&keycode) {
                let ch = (keycode as u8) as char;
                if has_accent_group(ch) {
                    self.accent_filter = Some(ch);
                    return (true, None);
                }
            }
            // ACC01: Consume unmatched ordinary keys (e.g. 'B') while accent picker is open
            // so letters never leak straight into the host app (Ctrl/Alt shortcuts passed above).
            return (true, None);
        }

        if self.is_ascii_mode || ctrl || alt {
            return (false, None);
        }

        let page_size = settings.input.page_size.clamp(5, 9) as usize;

        if !self.raw_buffer.is_empty() {
            let total_len = || -> usize {
                merged_total_override.unwrap_or_else(|| self.build_all_candidates(settings).1.len())
            };
            match keycode {
                0xFF1B => {
                    // Escape
                    self.clear();
                    return (true, None);
                }
                0xFF08 => {
                    // Backspace
                    self.raw_buffer.pop();
                    self.page_no = 0;
                    self.highlighted_index = 0;
                    return (true, None);
                }
                0xFF0D => {
                    // Enter (default commit_raw; commit_first/clear handled in XingYuCore)
                    let raw = self.raw_buffer.clone();
                    self.clear();
                    return (true, Some(raw));
                }
                0xFF51 | 0xFF52 => {
                    // Left / Up
                    if self.highlighted_index > 0 {
                        self.highlighted_index -= 1;
                    } else if self.page_no > 0 {
                        self.page_no -= 1;
                        self.highlighted_index = page_size.saturating_sub(1);
                    }
                    return (true, None);
                }
                0xFF53 | 0xFF54 => {
                    // Right / Down
                    let total = total_len();
                    let start = self.page_no * page_size;
                    let page_len = total.saturating_sub(start).min(page_size);
                    if self.highlighted_index + 1 < page_len {
                        self.highlighted_index += 1;
                    } else if start + page_size < total {
                        self.page_no += 1;
                        self.highlighted_index = 0;
                    }
                    return (true, None);
                }
                0xFF55 => {
                    // PageUp
                    if self.page_no > 0 {
                        self.page_no -= 1;
                        self.highlighted_index = 0;
                    }
                    return (true, None);
                }
                0xFF56 => {
                    // PageDown
                    let total = total_len();
                    if (self.page_no + 1) * page_size < total {
                        self.page_no += 1;
                        self.highlighted_index = 0;
                    }
                    return (true, None);
                }
                _ => {}
            }

            // JP04: In Japanese mode, '-' is the katakana long-vowel mark 'ー' (ko-hi- -> コーヒー), NOT Page_Up!
            if settings.hotkeys.page_minus_equal
                && ((keycode == b'-' as i32 && !self.is_ja_mode) || keycode == b'=' as i32)
            {
                if keycode == b'-' as i32 && self.page_no > 0 {
                    self.page_no -= 1;
                    self.highlighted_index = 0;
                } else if keycode == b'=' as i32 {
                    let total = total_len();
                    if (self.page_no + 1) * page_size < total {
                        self.page_no += 1;
                        self.highlighted_index = 0;
                    }
                }
                return (true, None);
            }
            if settings.hotkeys.page_comma_period
                && (keycode == b',' as i32 || keycode == b'.' as i32)
            {
                if keycode == b',' as i32 && self.page_no > 0 {
                    self.page_no -= 1;
                    self.highlighted_index = 0;
                    return (true, None);
                } else if keycode == b'.' as i32 {
                    let total = total_len();
                    if (self.page_no + 1) * page_size < total {
                        self.page_no += 1;
                        self.highlighted_index = 0;
                        return (true, None);
                    }
                }
            }
        }

        // SP08/JP08: Semicolon allowed ONLY in CN Shuangpin schemes that bind ';' (ms/sogou/ziguang)
        // AND ONLY when the trailing segment has an odd length whose last initial legally pairs with ';' (ing)!
        let is_sp_semi = !self.is_ja_mode
            && settings.input.input_mode == "shuangpin"
            && matches!(settings.input.shuangpin_scheme.as_str(), "ms" | "sogou" | "ziguang")
            && keycode == b';' as i32
            && !self.raw_buffer.is_empty()
            && {
                let tail = self.raw_buffer.rsplit('\'').next().unwrap_or("");
                tail.len() % 2 == 1
                    && tail
                        .chars()
                        .last()
                        .and_then(|c| decode_shuangpin_pair(&settings.input.shuangpin_scheme, c.to_ascii_lowercase(), ';'))
                        .is_some()
            };

        let is_xiaohe_slash_aux = !self.is_ja_mode
            && settings.input.input_mode == "shuangpin"
            && settings.input.shuangpin_scheme == "xiaohe"
            && settings.input.xiaohe_aux_enabled
            && keycode == b'/' as i32
            && !self.raw_buffer.is_empty()
            && !self.raw_buffer.contains('/');

        if (0x21..=0x7E).contains(&keycode) {
            let ch = (keycode as u8) as char;
            if ch.is_ascii_alphabetic()
                || is_sp_semi
                || is_xiaohe_slash_aux
                || (ch == '\'' && !self.raw_buffer.is_empty())
                || (self.is_ja_mode && ch == '-' && !self.raw_buffer.is_empty())
            {
                if !self.raw_buffer.is_empty() || ch.is_ascii_lowercase() {
                    // RAW02: Consume extra letters at 64-byte buffer cap so TSF never leaks raw Latin behind open bar
                    if self.raw_buffer.len() >= 64 {
                        return (true, None);
                    }
                    self.raw_buffer.push(ch);
                    self.page_no = 0;
                    self.highlighted_index = 0;
                    return (true, None);
                }
            }

            // Chinese / Japanese punctuation when idle (PU01: separate single/double quotes; PU02: isolated JP punct)
            if self.raw_buffer.is_empty() && !self.is_ascii_punct {
                if self.is_ja_mode {
                    if let Some(p) = japanese_punctuation(ch) {
                        return (true, Some(p.to_string()));
                    }
                    if self.is_full_shape {
                        return (true, Some(to_full_width(ch).to_string()));
                    }
                    return (false, None);
                }
                if ch == '"' {
                    self.double_quote_open = !self.double_quote_open;
                    return (true, Some(if self.double_quote_open { "“" } else { "”" }.into()));
                }
                if ch == '\'' {
                    self.single_quote_open = !self.single_quote_open;
                    return (true, Some(if self.single_quote_open { "‘" } else { "’" }.into()));
                }
                if let Some(p) = chinese_punctuation(ch) {
                    return (true, Some(p.to_string()));
                }
            }
            // PU03: Apply full-width conversion when idle + full_shape enabled
            if self.raw_buffer.is_empty() && self.is_full_shape {
                return (true, Some(to_full_width(ch).to_string()));
            }
        }

        (false, None)
    }

    pub fn select_candidate_on_page(
        &mut self,
        index: usize,
        settings: &XingYuSettings,
    ) -> Option<String> {
        if self.accent_mode {
            let list = accent_candidates(self.accent_filter);
            if let Some(chosen) = list.get(index) {
                let out = chosen.text.clone();
                self.exit_accent_mode();
                return Some(out);
            }
            return None;
        }
        // UI02: Direct validated absolute index from unified snapshot source mapping
        let (_, all, _) = self.build_all_candidates(settings);
        if let Some((chosen, consumed)) = all.get(index) {
            let out = chosen.text.clone();
            let consumed = (*consumed).min(self.raw_buffer.len());
            self.record_freq(&out, settings.input.learn_freq);
            if consumed == 0 || consumed >= self.raw_buffer.len() {
                self.clear();
            } else {
                self.raw_buffer.drain(..consumed);
                self.page_no = 0;
                self.highlighted_index = 0;
            }
            return Some(out);
        }
        None
    }

    pub fn merged_total_len(
        &self,
        settings: &XingYuSettings,
        prefs: &CandidatePrefStore,
        ai_candidates: &[CandidateItem],
        custom_phrases: &[(usize, CandidateItem)],
    ) -> usize {
        if self.raw_buffer.is_empty() || self.accent_mode {
            return 0;
        }
        self.build_merged_candidates(settings, prefs, ai_candidates, custom_phrases)
            .1
            .len()
    }

    fn build_merged_candidates(
        &self,
        settings: &XingYuSettings,
        prefs: &CandidatePrefStore,
        ai_candidates: &[CandidateItem],
        custom_phrases: &[(usize, CandidateItem)],
    ) -> (String, Vec<CandidateItem>, Vec<CandidateSource>) {
        let schema_id = self.current_schema_id();
        let (preedit, all, raw_fallback_idx) = self.build_all_candidates(settings);

        // UI02 / UI02B: Combine native candidates + custom phrases FIRST (binding custom phrases
        // to `CandidateSource::CustomPhrase` full-code consumption), THEN apply user pin/delete/reorder
        // prefs uniformly across the combined list so pinning `对` on `dui` ranks #1 ahead of `✅`!
        let cap = all.len().min(96) + 8;
        let mut non_ai_items: Vec<CandidateItem> = Vec::with_capacity(cap);
        let mut non_ai_sources: Vec<CandidateSource> = Vec::with_capacity(cap);
        let mut non_ai_seen: HashSet<String> = HashSet::with_capacity(cap);
        for (abs_native_idx, (item, _)) in all.into_iter().enumerate() {
            if non_ai_items.len() >= 96 {
                break;
            }
            if !non_ai_seen.insert(item.text.clone()) {
                continue;
            }
            non_ai_items.push(item);
            non_ai_sources.push(CandidateSource::Rime(abs_native_idx));
        }
        for (rank, phrase_item) in custom_phrases.iter().take(8) {
            if phrase_item.text.len() > MAX_CANDIDATE_TEXT_BYTES {
                continue;
            }
            if !non_ai_seen.insert(phrase_item.text.clone()) {
                if let Some(existing_pos) = non_ai_items.iter().position(|c| c.text == phrase_item.text) {
                    non_ai_items.remove(existing_pos);
                    non_ai_sources.remove(existing_pos);
                }
            }
            let pos = rank.saturating_sub(1).min(non_ai_items.len());
            non_ai_items.insert(pos, phrase_item.clone());
            non_ai_sources.insert(pos, CandidateSource::CustomPhrase(phrase_item.text.clone()));
        }

        let ordered_non_ai = prefs.apply_to_candidates_mapped(&schema_id, &self.raw_buffer, non_ai_items);

        let mut merged_cands: Vec<CandidateItem> = Vec::with_capacity(96);
        let mut merged_sources: Vec<CandidateSource> = Vec::with_capacity(96);
        let mut merged_seen: HashSet<String> = HashSet::with_capacity(ordered_non_ai.len().min(96) + 8);
        for ai in ai_candidates.iter().take(5) {
            if ai.text.len() > MAX_CANDIDATE_TEXT_BYTES {
                continue;
            }
            if merged_seen.insert(ai.text.clone()) {
                merged_sources.push(CandidateSource::Ai(ai.text.clone()));
                merged_cands.push(ai.clone());
            }
        }
        for (item, orig_idx) in ordered_non_ai {
            if merged_cands.len() >= 96 {
                break;
            }
            if !merged_seen.insert(item.text.clone()) {
                continue;
            }
            merged_sources.push(non_ai_sources[orig_idx].clone());
            merged_cands.push(item);
        }
        // RAW01: If user preferences deleted every real candidate leaving ONLY the synthetic raw-buffer
        // tail fallback, drop that orphan fallback too (keeping merged_cands & merged_sources in lockstep)
        // so Space/Shift+Space never dump raw pinyin (explicit Enter still commits raw_buffer).
        if merged_cands.len() == 1 {
            if let Some(fb_idx) = raw_fallback_idx {
                if merged_sources.first() == Some(&CandidateSource::Rime(fb_idx)) {
                    merged_cands.clear();
                    merged_sources.clear();
                }
            }
        }
        (preedit, merged_cands, merged_sources)
    }

    pub fn snapshot_with_sources(
        &self,
        settings: &XingYuSettings,
        prefs: &CandidatePrefStore,
        ai_candidates: &[CandidateItem],
        custom_phrases: &[(usize, CandidateItem)],
        ai_loading: bool,
        ai_status: &str,
    ) -> (CompositionSnapshot, Vec<CandidateSource>, String) {
        let schema_id = self.current_schema_id();
        let mode_badge = if self.is_ascii_mode {
            "英"
        } else if self.is_ja_mode {
            "あ"
        } else if self.is_traditional {
            "繁"
        } else {
            "中"
        }
        .to_string();

        if self.accent_mode {
            let filter_hint = self
                .accent_filter
                .map(|c| format!(" [{}]", c))
                .unwrap_or_default();
            let cands = accent_candidates(self.accent_filter);
            let sources = cands
                .iter()
                .map(|c| CandidateSource::Accent(c.text.clone()))
                .collect();
            return (
                CompositionSnapshot {
                    schema_id,
                    mode_badge,
                    is_composing: true,
                    is_ascii_mode: false,
                    is_ascii_punct: self.is_ascii_punct,
                    is_traditional: self.is_traditional,
                    is_ja_mode: self.is_ja_mode,
                    preedit: format!("变音字母{filter_hint}  (输字母筛选 / 1-9选字 / Esc取消)"),
                    raw_input: "/ac".into(),
                    cursor_pos: 0,
                    page_size: 9,
                    page_no: 0,
                    is_last_page: true,
                    highlighted_index: 0,
                    candidates: cands,
                    commit_text: None,
                    ai_loading: false,
                    ai_status: String::new(),
                    candidate_native_ranks: Vec::new(),
                    candidate_prev_words: Vec::new(),
                    candidate_next_words: Vec::new(),
                },
                sources,
                "123456789".to_string(),
            );
        }

        let page_size = settings.input.page_size.clamp(5, 9) as usize;
        if self.raw_buffer.is_empty() {
            return (
                CompositionSnapshot {
                    schema_id,
                    mode_badge,
                    is_composing: false,
                    is_ascii_mode: self.is_ascii_mode,
                    is_ascii_punct: self.is_ascii_punct,
                    is_traditional: self.is_traditional,
                    is_ja_mode: self.is_ja_mode,
                    preedit: String::new(),
                    raw_input: String::new(),
                    cursor_pos: 0,
                    page_size: page_size as i32,
                    page_no: 0,
                    is_last_page: true,
                    highlighted_index: 0,
                    candidates: Vec::new(),
                    commit_text: None,
                    ai_loading,
                    ai_status: ai_status.to_string(),
                    candidate_native_ranks: Vec::new(),
                    candidate_prev_words: Vec::new(),
                    candidate_next_words: Vec::new(),
                },
                Vec::new(),
                "123456789".to_string(),
            );
        }

        let (preedit, merged_cands, merged_sources) =
            self.build_merged_candidates(settings, prefs, ai_candidates, custom_phrases);

        // UI01: Clamp page_no to valid last page whenever deletions shrink the candidate list!
        let max_page = merged_cands.len().saturating_sub(1) / page_size;
        let eff_page_no = self.page_no.min(max_page);
        let start = eff_page_no.saturating_mul(page_size);
        let end = start.saturating_add(page_size).min(merged_cands.len());
        let is_last_page = end >= merged_cands.len();
        let candidates = if start < merged_cands.len() {
            merged_cands[start..end].to_vec()
        } else {
            Vec::new()
        };
        let sources = if start < merged_sources.len() {
            merged_sources[start..end].to_vec()
        } else {
            Vec::new()
        };

        // B09C / AND03: Compute exact 1-based global native rank and cross-page neighbors on full merged list!
        let mut all_native_ranks: Vec<u32> = Vec::with_capacity(merged_sources.len());
        let mut native_seq = 0u32;
        for src in &merged_sources {
            match src {
                CandidateSource::Rime(_) | CandidateSource::CustomPhrase(_) => {
                    native_seq += 1;
                    all_native_ranks.push(native_seq);
                }
                _ => all_native_ranks.push(0),
            }
        }
        let mut candidate_native_ranks = Vec::with_capacity(candidates.len());
        let mut candidate_prev_words = Vec::with_capacity(candidates.len());
        let mut candidate_next_words = Vec::with_capacity(candidates.len());
        for abs_i in start..end {
            candidate_native_ranks.push(all_native_ranks[abs_i]);
            candidate_prev_words.push(if abs_i > 0 {
                Some(merged_cands[abs_i - 1].text.clone())
            } else {
                None
            });
            candidate_next_words.push(merged_cands.get(abs_i + 1).map(|c| c.text.clone()));
        }

        let hi = self
            .highlighted_index
            .min(candidates.len().saturating_sub(1));

        (
            CompositionSnapshot {
                schema_id,
                mode_badge,
                is_composing: true,
                is_ascii_mode: self.is_ascii_mode,
                is_ascii_punct: self.is_ascii_punct,
                is_traditional: self.is_traditional,
                is_ja_mode: self.is_ja_mode,
                preedit: if preedit.is_empty() {
                    self.raw_buffer.clone()
                } else {
                    preedit
                },
                raw_input: self.raw_buffer.clone(),
                cursor_pos: self.raw_buffer.len() as i32,
                page_size: page_size as i32,
                page_no: eff_page_no as i32,
                is_last_page,
                highlighted_index: hi as i32,
                candidates,
                commit_text: None,
                ai_loading,
                ai_status: ai_status.to_string(),
                candidate_native_ranks,
                candidate_prev_words,
                candidate_next_words,
            },
            sources,
            "123456789".to_string(),
        )
    }
}

impl Drop for BuiltinEngine {
    fn drop(&mut self) {
        let _ = self.flush_user_freq();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_engine() -> BuiltinEngine {
        let dir = std::env::temp_dir().join(format!("xingyu_builtin_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        BuiltinEngine::new(&dir)
    }

    #[test]
    fn quanpin_super_jianpin_and_brands_work() {
        let mut eng = test_engine();
        let s = XingYuSettings::default();
        let prefs = CandidatePrefStore::default();
        for (code, expected) in [
            ("rwkk", "让我看看"),
            ("zg", "中国"),
            ("taiwan", "🇹🇼"),
            ("nihao", "你好"),
            ("women", "我们"),
            ("bir", "比如"),
            ("aerfa", "α"),
            ("qiuhe", "∑"),
            ("sanjiaoxing", "△"),
            ("macbookpro", "MacBook Pro"),
        ] {
            eng.clear();
            for ch in code.chars() {
                eng.process_key(ch as i32, 0, &s);
            }
            let (snap, _, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
            let texts: Vec<&str> = snap.candidates.iter().map(|c| c.text.as_str()).collect();
            assert!(
                texts.contains(&expected),
                "quanpin {code} expected {expected}, got {texts:?}"
            );
        }

        // TEST01: Non-vacuous assertion for word-by-word partial commit ("womingtian" -> select "我" leaves "mingtian")
        eng.clear();
        for ch in "womingtian".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        let (snap, sources, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        let idx = snap
            .candidates
            .iter()
            .position(|c| c.text == "我")
            .expect("prefix candidate '我' must appear for 'womingtian'");
        let CandidateSource::Rime(abs_idx) = sources[idx] else {
            panic!("expected native source for '我'");
        };
        let committed = eng.select_candidate_on_page(abs_idx, &s);
        assert_eq!(committed.as_deref(), Some("我"));
        assert_eq!(eng.raw_input(), "mingtian");

        // QP01: Optimal DP segmentation ("yinguo" -> yin + guo, NOT ying + u + o)
        assert_eq!(segment_quanpin("yinguo"), vec!["yin", "guo"]);
    }

    #[test]
    fn all_8_shuangpin_schemes_decode_cleanly() {
        let mut eng = test_engine();
        let prefs = CandidatePrefStore::default();
        // TEST02: Verify unique scheme-specific keys for ALL 8 Shuangpin schemes + SP01/02/03/04!
        let cases: &[(&str, &str, &str)] = &[
            ("xiaohe", "woui", "我是"),
            ("xiaohe", "lo", "落"),
            ("ziranma", "vsgo", "中国"),
            ("sogou", "lv", "绿"),
            ("ms", "q;", "请"),
            ("abc", "aj", "战"),
            ("ziguang", "io", "说"),
            ("pyjj", "vf", "站"),
            ("gb", "df", "单"),
        ];
        for (scheme, code, expected) in cases {
            let mut s = XingYuSettings::default();
            s.input.input_mode = "shuangpin".into();
            s.input.shuangpin_scheme = (*scheme).into();
            eng.clear();
            for ch in code.chars() {
                eng.process_key(ch as i32, 0, &s);
            }
            let (snap, _, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
            let texts: Vec<&str> = snap.candidates.iter().map(|c| c.text.as_str()).collect();
            assert!(
                texts.iter().any(|t| t.contains(expected)),
                "shuangpin {scheme} '{code}' expected '{expected}', preedit='{}', got {texts:?}",
                snap.preedit
            );
        }
        // SP04: Xiaohe `xian` must decode as `xi'an` (西安), NOT Quanpin `xian` (先)
        let mut s = XingYuSettings::default();
        s.input.input_mode = "shuangpin".into();
        s.input.shuangpin_scheme = "xiaohe".into();
        eng.clear();
        for ch in "xian".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        let (snap, _, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        assert!(snap.preedit.contains("[xi'an]"), "preedit={}", snap.preedit);
        assert!(snap.candidates.iter().any(|c| c.text == "西安"), "got {:?}", snap.candidates);
    }

    #[test]
    fn japanese_small_kana_and_s2tw_work() {
        let mut eng = test_engine();
        let s = XingYuSettings::default();
        let prefs = CandidatePrefStore::default();

        // JP01/02/03/04: lla -> ぁ/ァ, minna -> みんな, matcha -> まっちゃ, kaban -> かばん, ko-hi- -> コーヒー/こーひー
        eng.select_schema("jaroomaji");
        for (code, expected) in [
            ("lla", "ぁ"),
            ("lla", "ァ"),
            ("zemi", "ゼミ"),
            ("minna", "みんな"),
            ("matcha", "まっちゃ"),
            ("kaban", "かばん"),
            ("ko-hi-", "こーひー"),
        ] {
            eng.clear();
            for ch in code.chars() {
                eng.process_key(ch as i32, 0, &s);
            }
            let (snap, _, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
            let texts: Vec<&str> = snap.candidates.iter().map(|c| c.text.as_str()).collect();
            assert!(
                texts.contains(&expected),
                "jp {code} expected {expected}, got {texts:?}"
            );
        }

        // TW01: Single-pass S2TW never double-converts phrase outputs and handles ambiguous defaults cleanly
        assert_eq!(convert_s2tw("软件网络台湾输入法"), "軟體網路臺灣輸入法");
        assert_eq!(convert_s2tw("皇后"), "皇后");
        assert_eq!(convert_s2tw("代表发表理发发型见面"), "代表發表理髮髮型見面");
    }

    #[test]
    fn pass2_regressions_qp_sp_ui_aux() {
        let mut eng = test_engine();
        let prefs = CandidatePrefStore::default();
        let mut s = XingYuSettings::default();

        // QP01: Full match "德国" must outrank single-char prefix "的"
        eng.clear();
        for ch in "deguo".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        let (snap, _, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        assert_eq!(snap.candidates.first().map(|c| c.text.as_str()), Some("德国"));

        // QP02: All 67 `shi` exact chars stay reachable beyond the old 24 cap
        eng.clear();
        for ch in "shi".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        let total_shi = eng.merged_total_len(&s, &prefs, &[], &[]);
        assert!(total_shi >= 50, "expected >=50 exact shi candidates, got {total_shi}");

        // SP01: Xiaohe lt -> lve (略), nt -> nve (虐)
        s.input.input_mode = "shuangpin".into();
        s.input.shuangpin_scheme = "xiaohe".into();
        for (code, expected) in [("lt", "略"), ("nt", "虐")] {
            eng.clear();
            for ch in code.chars() {
                eng.process_key(ch as i32, 0, &s);
            }
            let (sp_snap, _, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
            assert!(
                sp_snap.candidates.iter().any(|c| c.text == expected),
                "xiaohe {code} expected {expected}, got {:?}",
                sp_snap.candidates
            );
        }

        // AUX01: Xiaohe uppercase aux `uiH` keeps `shi` decoding instead of `shi+h`
        s.input.xiaohe_aux_enabled = true;
        eng.clear();
        for ch in "uiH".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        let (aux_snap, _, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        assert!(aux_snap.preedit.contains("[shi]"), "preedit={}", aux_snap.preedit);

        // UI01: Navigation honors merged candidate count with custom phrases across page boundary
        s.input.input_mode = "quanpin".into();
        s.input.page_size = 5;
        eng.clear();
        for ch in "lve".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        let custom = vec![(
            1usize,
            CandidateItem {
                text: "自定义略词".into(),
                comment: "短语".into(),
                kind: "custom_phrase".into(),
                is_pinned: false,
            },
        )];
        let merged_total = eng.merged_total_len(&s, &prefs, &[], &custom);
        if merged_total > 5 {
            eng.process_key_with_total(b'=' as i32, 0, &s, Some(merged_total));
            let (p2, _, _) = eng.snapshot_with_sources(&s, &prefs, &[], &custom, false, "");
            assert_eq!(p2.page_no, 1);
            assert!(!p2.candidates.is_empty());
        }

        // Pass-3 regressions: SP01 Ziguang lv/nv -> 绿/女
        s.input.input_mode = "shuangpin".into();
        s.input.shuangpin_scheme = "ziguang".into();
        for (code, expected) in [("lv", "绿"), ("nv", "女")] {
            eng.clear();
            for ch in code.chars() {
                eng.process_key(ch as i32, 0, &s);
            }
            let (zg, _, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
            assert!(zg.candidates.iter().any(|c| c.text == expected), "ziguang {code} missing {expected}");
        }

        // AUX01B: Xiaohe `uiO` / `ui/o` filters to `是`/`时` while `uiH` / `ui/h` filters to `h`-aux chars (e.g. `炻`)
        s.input.shuangpin_scheme = "xiaohe".into();
        s.input.xiaohe_aux_enabled = true;
        eng.clear();
        for ch in "uiO".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        let (o_snap, _, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        assert!(o_snap.candidates.iter().any(|c| c.text == "是"), "uiO missing 是: {:?}", o_snap.candidates);
        assert!(!o_snap.candidates.iter().any(|c| c.text == "事"), "uiO should exclude 事(al)");
        eng.clear();
        for ch in "ui/o".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        let (slash_snap, _, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        assert!(slash_snap.candidates.iter().any(|c| c.text == "是"), "ui/o missing 是");

        // TW01: Complete S2TW conversion for 韩国/阅读/测试/组织
        assert_eq!(convert_s2tw("韩国阅读测试组织"), "韓國閱讀測試組織");

        // UI02B: Pinning `对` for `dui` ranks #1 ahead of custom phrase `✅`
        s.input.input_mode = "quanpin".into();
        let mut prefs2 = CandidatePrefStore::default();
        prefs2.pin_top("wanxiang_pro", "dui", "对", 2, "dev1");
        eng.clear();
        for ch in "dui".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        let dui_custom = vec![(
            1usize,
            CandidateItem {
                text: "✅".into(),
                comment: "短语".into(),
                kind: "custom_phrase".into(),
                is_pinned: false,
            },
        )];
        let (dui_snap, _, _) = eng.snapshot_with_sources(&s, &prefs2, &[], &dui_custom, false, "");
        assert_eq!(dui_snap.candidates.first().map(|c| c.text.as_str()), Some("对"));

        // UI02: Custom phrase colliding with native prefix consumes full code via CustomPhrase source
        eng.clear();
        for ch in "nihao".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        let ni_custom = vec![(
            1usize,
            CandidateItem {
                text: "你".into(),
                comment: "短语".into(),
                kind: "custom_phrase".into(),
                is_pinned: false,
            },
        )];
        let (_, ni_srcs, _) = eng.snapshot_with_sources(&s, &prefs, &[], &ni_custom, false, "");
        assert_eq!(ni_srcs.first(), Some(&CandidateSource::CustomPhrase("你".into())));

        // Extra specialty dictionary overlay lookup (`huaxue` -> 亚甲二氧基)
        let extra_dir = std::env::temp_dir().join(format!("xingyu_extra_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(extra_dir.join("extra_dicts")).unwrap();
        std::fs::write(
            extra_dir.join("extra_dicts").join("huaxue.dict.yaml"),
            "---\nname: huaxue\n...\n亚甲二氧基\tyà jiǎ èr yǎng jī\t2000\n",
        )
        .unwrap();
        eng.reload_extra_dicts(&extra_dir, true, &["huaxue".to_string()]);
        eng.clear();
        for ch in "yajiaeryangji".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        let (chem_snap, _, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        assert_eq!(chem_snap.candidates.first().map(|c| c.text.as_str()), Some("亚甲二氧基"));
        let _ = std::fs::remove_dir_all(&extra_dir);

        // Zero-initial single-key `a`/`e`/`o` in Xiaohe Shuangpin works even with last_initial_enabled=false
        s.input.input_mode = "shuangpin".into();
        s.input.shuangpin_scheme = "xiaohe".into();
        s.input.last_initial_enabled = false;
        for (code, expected) in [("a", "啊"), ("o", "哦"), ("e", "呃"), ("aa", "啊"), ("oo", "哦"), ("ai", "爱")] {
            eng.clear();
            for ch in code.chars() {
                eng.process_key(ch as i32, 0, &s);
            }
            let (snap, _, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
            assert!(
                snap.candidates.iter().any(|c| c.text == expected),
                "xiaohe `{code}` missing `{expected}`: {:?}",
                snap.candidates.iter().take(6).map(|c| &c.text).collect::<Vec<_>>()
            );
        }
    }
}
