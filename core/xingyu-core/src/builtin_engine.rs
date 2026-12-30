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
fn enqueue_async_user_freq_flush(path: PathBuf, bytes: Vec<u8>) -> u64 {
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
    seq
}

fn is_user_freq_path_flushed_at(path: &Path, seq: u64) -> bool {
    if seq == 0 {
        return false;
    }
    let flushed = user_freq_disk_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    flushed.get(path).copied().unwrap_or(0) >= seq
}

const LEXICON_TSV: &str = include_str!("../../../shared/dicts/xingyu_core_lexicon.tsv");
const S2TW_TSV: &str = include_str!("../../../shared/dicts/xingyu_s2tw.tsv");
const XIAOHE_AUX_TSV: &str = include_str!("../../../shared/dicts/xingyu_xiaohe_aux.tsv");
const MAX_USER_FREQ_ENTRIES: usize = 4000;
const MAX_USER_BIGRAM_ENTRIES: usize = 1500;

struct CompactLexicon {
    by_full_py: HashMap<&'static str, Vec<(&'static str, u32)>>,
    /// Lexicographically sorted (full_py, syllable_count, top_text, top_weight) for O(log N + K) prefix lookup
    by_full_py_top: Vec<(&'static str, u16, &'static str, u32)>,
    /// Top single CJK chars per strict initial (`"zh"|"ch"|"sh"` separated from `"z"|"c"|"s"`) for O(1) trailing-initial DP
    top_chars_by_strict_initial: HashMap<&'static str, Vec<(&'static str, u32)>>,
    by_joined: HashMap<String, Vec<(&'static str, u32)>>,
    by_initials: HashMap<String, Vec<(&'static str, u32)>>,
    valid_syllables: HashSet<&'static str>,
    /// Zero-copy 2..=4 char CJK dictionary words + max corpus weight for DP word-boundary S2TW disambiguation (TW01/TW02)
    known_word_weight: HashMap<&'static str, u32>,
    /// Zero-copy 2-char Chinese word completions indexed by first char for O(1) offline next-word prediction
    next_by_first_char: HashMap<char, Vec<(&'static str, u32)>>,
    /// Zero-copy 3..=4 char Chinese phrase completions indexed by 2-char prefix for O(1) contextual prediction
    next_by_prefix2: HashMap<&'static str, Vec<(&'static str, u32)>>,
    s2tw_phrases_by_first: HashMap<char, Vec<(&'static str, &'static str)>>,
    /// PR02: Phrase-level Traditional -> Simplified reverse lookup (e.g. 回覆->回复, 複製->复制)
    tw2s_phrases_by_first: HashMap<char, Vec<(&'static str, &'static str)>>,
    s2tw_chars: HashMap<char, char>,
    tw2s_chars: HashMap<char, char>,
    xiaohe_aux: HashMap<char, &'static str>,
}

/// Independent lazy T9 9-key Chinese index so desktop QWERTY users pay zero RAM or startup latency.
struct T9Index {
    syllables_by_digits: HashMap<String, Vec<(&'static str, u32)>>,
    words_by_digits: HashMap<String, Vec<(&'static str, &'static str, u32)>>,
    initials_by_digits: HashMap<String, Vec<(&'static str, u32)>>,
}

static LEXICON: OnceLock<CompactLexicon> = OnceLock::new();
static PINYIN_ANNOTATOR: OnceLock<PinyinAnnotator> = OnceLock::new();

struct PinyinAnnotator {
    phrase_py: HashMap<&'static str, (&'static str, u32)>,
    char_py: HashMap<char, (&'static str, u32)>,
}

fn is_cjk_unified_ideograph(c: char) -> bool {
    let u = c as u32;
    (0x4E00..=0x9FFF).contains(&u) || (0x3400..=0x4DBF).contains(&u)
}

fn pinyin_annotator() -> &'static PinyinAnnotator {
    PINYIN_ANNOTATOR.get_or_init(|| {
        let mut phrase_py: HashMap<&'static str, (&'static str, u32)> =
            HashMap::with_capacity(24_000);
        let mut char_py: HashMap<char, (&'static str, u32)> = HashMap::with_capacity(7_000);
        for line in LEXICON_TSV.lines() {
            let mut it = line.split('\t');
            let (Some(py), Some(text), Some(wt_s)) = (it.next(), it.next(), it.next()) else {
                continue;
            };
            let wt = wt_s.parse::<u32>().unwrap_or(10);
            let mut chars = text.chars();
            let Some(first) = chars.next() else {
                continue;
            };
            if chars.next().is_none() {
                if is_cjk_unified_ideograph(first) && !py.contains(' ') {
                    let replace = char_py.get(&first).map(|&(_, old)| wt > old).unwrap_or(true);
                    if replace {
                        char_py.insert(first, (py, wt));
                    }
                }
            } else {
                let cnt = text.chars().count();
                if (2..=6).contains(&cnt) && text.chars().all(is_cjk_unified_ideograph) {
                    let syl_cnt = py.split(' ').filter(|s| !s.is_empty()).count();
                    if syl_cnt == cnt {
                        let replace = phrase_py
                            .get(text)
                            .map(|&(_, old)| wt > old)
                            .unwrap_or(true);
                        if replace {
                            phrase_py.insert(text, (py, wt));
                        }
                    }
                }
            }
        }
        PinyinAnnotator { phrase_py, char_py }
    })
}

/// Annotates a pure-Chinese word with space-separated lowercase ASCII pinyin using greedy
/// longest-subphrase lookup in the built-in 22k-phrase lexicon (handling common polyphones like
/// `银行 -> yin hang`, `长度 -> chang du`) with highest-frequency single-char & TW->SC fallback.
pub fn annotate_chinese_word_pinyin(word: &str) -> Option<String> {
    let trimmed = word.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut offsets: Vec<usize> = Vec::with_capacity(trimmed.chars().count() + 1);
    let mut chars: Vec<char> = Vec::with_capacity(trimmed.chars().count());
    for (idx, ch) in trimmed.char_indices() {
        if !is_cjk_unified_ideograph(ch) {
            return None;
        }
        offsets.push(idx);
        chars.push(ch);
    }
    let n = chars.len();
    if n == 0 || n > 32 {
        return None;
    }
    offsets.push(trimmed.len());

    let ann = pinyin_annotator();
    let lex = lexicon();
    let mut out = String::with_capacity(n * 5);
    let mut i = 0usize;
    while i < n {
        let mut matched = false;
        let max_len = (n - i).min(6);
        for len in (2..=max_len).rev() {
            let slice = &trimmed[offsets[i]..offsets[i + len]];
            if let Some(&(py, _)) = ann.phrase_py.get(slice) {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(py);
                i += len;
                matched = true;
                break;
            }
        }
        if matched {
            continue;
        }
        let ch = chars[i];
        let py = ann
            .char_py
            .get(&ch)
            .or_else(|| lex.tw2s_chars.get(&ch).and_then(|s| ann.char_py.get(s)))
            .map(|&(p, _)| p)?;
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(py);
        i += 1;
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}
static T9_INDEX: OnceLock<T9Index> = OnceLock::new();
static BUILTIN_BIGRAMS_CN_MAP: OnceLock<HashMap<&'static str, &'static [&'static str]>> = OnceLock::new();
static BUILTIN_BIGRAMS_JA_MAP: OnceLock<HashMap<&'static str, &'static [&'static str]>> = OnceLock::new();

pub fn pinyin_to_t9_digits(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        let d = match b.to_ascii_lowercase() {
            b'a'..=b'c' => '2',
            b'd'..=b'f' => '3',
            b'g'..=b'i' => '4',
            b'j'..=b'l' => '5',
            b'm'..=b'o' => '6',
            b'p'..=b's' => '7',
            b't'..=b'v' => '8',
            b'w'..=b'z' => '9',
            _ => continue,
        };
        out.push(d);
    }
    out
}

fn t9_index() -> &'static T9Index {
    T9_INDEX.get_or_init(|| {
        let lex = lexicon();
        let mut syllables_by_digits: HashMap<String, Vec<(&'static str, u32)>> =
            HashMap::with_capacity(320);
        for &syl in &lex.valid_syllables {
            // T903: Only index syllables that have actual lexicon entries (so `lve`/`nve` appear, never orphan `lue`/`nue`).
            let Some(list) = lex.by_full_py.get(syl) else {
                continue;
            };
            let wt = list.first().map(|e| e.1).unwrap_or(100);
            syllables_by_digits
                .entry(pinyin_to_t9_digits(syl))
                .or_default()
                .push((syl, wt));
        }
        for list in syllables_by_digits.values_mut() {
            list.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        }

        let mut words_by_digits: HashMap<String, Vec<(&'static str, &'static str, u32)>> =
            HashMap::with_capacity(14000);
        for (&full_py, list) in &lex.by_full_py {
            let mut digits = String::with_capacity(full_py.len());
            let mut valid = true;
            for b in full_py.bytes() {
                if b == b' ' {
                    continue;
                }
                match b {
                    b'a'..=b'c' => digits.push('2'),
                    b'd'..=b'f' => digits.push('3'),
                    b'g'..=b'i' => digits.push('4'),
                    b'j'..=b'l' => digits.push('5'),
                    b'm'..=b'o' => digits.push('6'),
                    b'p'..=b's' => digits.push('7'),
                    b't'..=b'v' => digits.push('8'),
                    b'w'..=b'z' => digits.push('9'),
                    _ => {
                        valid = false;
                        break;
                    }
                }
            }
            if !valid || digits.is_empty() || digits.len() > 18 {
                continue;
            }
            let bucket = words_by_digits.entry(digits).or_default();
            for &(text, wt) in list.iter().take(4) {
                bucket.push((full_py, text, wt));
            }
        }
        for list in words_by_digits.values_mut() {
            list.sort_unstable_by(|a, b| b.2.cmp(&a.2));
            list.truncate(18);
        }

        let mut initials_by_digits: HashMap<String, Vec<(&'static str, u32)>> =
            HashMap::with_capacity(4096);
        for (init, list) in &lex.by_initials {
            if !(2..=6).contains(&init.len()) || !init.bytes().all(|b| b.is_ascii_lowercase()) {
                continue;
            }
            let digits = pinyin_to_t9_digits(init);
            let bucket = initials_by_digits.entry(digits).or_default();
            for &(text, wt) in list.iter().take(3) {
                bucket.push((text, wt));
            }
        }
        for list in initials_by_digits.values_mut() {
            list.sort_unstable_by(|a, b| b.1.cmp(&a.1));
            list.truncate(8);
        }

        T9Index {
            syllables_by_digits,
            words_by_digits,
            initials_by_digits,
        }
    })
}

/// PR01: Language-isolated high-frequency Chinese word-to-word transitions powering BOTH
/// offline Viterbi sentence disambiguation and mobile next-word prediction.
const BUILTIN_BIGRAMS_CN: &[(&str, &[&str])] = &[
    ("我", &["们", "的", "在", "想", "要", "是", "觉得", "也", "会", "先"]),
    ("你", &["好", "们", "的", "在", "看", "说", "觉得", "要", "能", "先"]),
    ("他", &["们", "的", "说", "在", "是", "也", "会", "已经"]),
    ("她", &["们", "的", "说", "在", "是", "也", "会", "已经"]),
    ("它", &["们", "的", "是", "在", "会", "可以"]),
    ("这", &["个", "样", "里", "些", "次", "种", "是", "边"]),
    ("那", &["个", "样", "里", "些", "边", "么", "就", "我"]),
    ("今", &["天", "年", "晚", "后"]),
    ("明", &["天", "年", "白", "确", "显"]),
    ("昨", &["天", "晚", "夜"]),
    ("今天", &["天气", "晚上", "下午", "上午", "怎么", "有", "去", "要"]),
    ("明天", &["见", "早上", "下午", "晚上", "有", "去", "天气", "再说"]),
    ("昨天", &["晚上", "下午", "已经", "刚", "去", "说"]),
    ("现在", &["可以", "就", "已经", "在", "还", "有点", "方便", "怎么样"]),
    ("我们", &["一起", "现在", "可以", "先", "去", "的", "这边", "再"]),
    ("你们", &["好", "现在", "那边", "可以", "先", "一起", "的"]),
    ("他们", &["的", "都", "已经", "现在", "说", "去"]),
    ("你好", &["请问", "呀", "吗", "我", "这边", "最近", "麻烦"]),
    ("谢谢", &["你", "大家", "了", "老板", "哈", "帮忙", "支持"]),
    ("感谢", &["你", "大家", "支持", "反馈", "理解", "配合"]),
    ("不好意思", &["打扰", "麻烦", "刚才", "来晚了", "我", "久等了"]),
    ("麻烦", &["你", "帮我", "看一下", "确认", "发一下", "了"]),
    ("请问", &["一下", "这个", "怎么", "现在", "可以", "还有"]),
    ("了解", &["一下", "了", "情况", "清楚", "到", "吗"]),
    ("确认", &["一下", "了", "无误", "收到", "好", "过"]),
    ("联系", &["我", "方式", "一下", "我们", "不上"]),
    ("可以", &["的", "吗", "先", "帮", "直接", "用", "看看", "啊"]),
    ("没有", &["问题", "关系", "办法", "时间", "人", "收到", "必要"]),
    ("没", &["问题", "关系", "事", "有", "办法", "想到", "看"]),
    ("怎么", &["样", "办", "回事", "说", "弄", "了", "会", "这么"]),
    ("什么", &["时候", "意思", "情况", "地方", "东西", "原因", "问题"]),
    ("为什么", &["会", "不", "要", "这样", "这么", "没有"]),
    ("如果", &["可以", "有", "你", "需要", "方便", "没问题", "不行"]),
    ("因为", &["我", "这个", "之前", "现在", "所以", "当时"]),
    ("所以", &["我", "我们", "还是", "先", "就", "直接", "干脆"]),
    ("但是", &["我", "现在", "这个", "还是", "没", "感觉", "有点"]),
    ("不过", &["我", "还是", "这个", "现在", "也", "挺好"]),
    ("虽然", &["但是", "有点", "现在", "已经", "不太"]),
    ("需要", &["我", "什么", "多久", "重新", "注意", "先", "确认"]),
    ("已经", &["好了", "完成", "发了", "收到", "开始", "到了", "解决", "处理"]),
    ("正在", &["处理", "路上", "开会", "看", "做", "写", "准备"]),
    ("刚刚", &["看到", "收到", "发了", "回来", "弄好", "试了"]),
    ("一下", &["吧", "哦", "看", "吗", "这个", "就行", "好吗"]),
    ("一起", &["去", "吃饭", "看", "做", "玩", "聊聊", "解决"]),
    ("问题", &["不大", "已经", "解决", "在哪", "是", "有点", "来了"]),
    ("时间", &["不够", "差不多", "可以", "安排", "到了", "挺长"]),
    ("工作", &["顺利", "辛苦", "安排", "内容", "进度", "量"]),
    ("天气", &["不错", "真好", "很冷", "很热", "预报", "怎么样"]),
    ("手机", &["号", "码", "壳", "屏幕", "电池", "系统", "上"]),
    ("电脑", &["上", "屏幕", "系统", "重启", "配置", "版"]),
    ("收到", &["了", "谢谢", "好的", "马上", "我", "这边"]),
    ("好的", &["没问题", "谢谢", "收到", "我", "那我", "马上"]),
    ("觉得", &["怎么样", "挺好", "可以", "有点", "不太", "应该", "这个"]),
    ("感觉", &["怎么样", "不错", "有点", "还行", "挺好", "不太"]),
    ("应该", &["可以", "没有", "是", "会", "没问题", "很快", "不会"]),
    ("可能", &["会", "有点", "需要", "不太", "已经", "要", "是"]),
    ("希望", &["能", "可以", "一切", "大家", "这次", "早点"]),
    ("准备", &["好了", "出发", "开始", "一下", "做", "去"]),
    ("直接", &["用", "发", "看", "去", "改", "点", "说", "搞"]),
    ("还是", &["算了", "先", "要", "可以", "比较", "有点", "觉得"]),
    ("或者", &["直接", "先", "等", "你", "我们", "换"]),
    ("而且", &["还", "也", "非常", "很", "更", "速度"]),
    ("其实", &["我", "这个", "也", "挺", "没", "还好"]),
    ("确实", &["不错", "有点", "是", "很", "可以", "如此"]),
    ("非常", &["感谢", "好", "棒", "不错", "方便", "快", "重要"]),
    ("特别", &["好", "方便", "快", "喜欢", "明显", "重要"]),
    ("比较", &["好", "方便", "快", "慢", "稳", "适合", "常见"]),
    ("大家", &["好", "一起", "都", "看看", "辛苦了", "注意"]),
    ("朋友", &["们", "圈", "聚会", "介绍", "帮忙"]),
    ("公司", &["这边", "同事", "项目", "内部", "安排"]),
    ("项目", &["进度", "已经", "计划", "方案", "文档", "发布"]),
    ("代码", &["已经", "写好了", "审查", "提交", "逻辑", "性能"]),
    ("系统", &["设置", "更新", "自带", "版本", "性能", "稳定"]),
    ("输入法", &["真好用", "候选", "词库", "切换", "皮肤", "设置"]),
    ("功能", &["已经", "齐全", "完善", "支持", "开关", "很实用"]),
    ("性能", &["优化", "稳定", "很好", "测试", "瓶颈"]),
    ("版本", &["更新", "发布", "已经", "号", "升级"]),
    ("下载", &["安装", "好了", "链接", "速度", "地址"]),
    ("安装", &["包", "完成", "好了", "失败", "步骤"]),
    ("星野", &["绘里香", "先生", "同学"]),
    ("好", &["的", "吗", "啊", "吧", "像", "吃", "看", "用"]),
    ("不", &["是", "会", "要", "能", "错", "知道", "行", "用"]),
    ("是", &["的", "不", "啊", "吗", "因为", "这个", "真"]),
    ("在", &["哪", "吗", "家", "这里", "路上", "忙", "看"]),
    ("有", &["点", "没有", "人", "时间", "问题", "空", "个"]),
    ("想", &["去", "要", "吃", "看", "问", "起", "法"]),
    ("要", &["不", "去", "是", "吗", "紧", "求", "看"]),
    ("去", &["哪", "看", "吃", "年", "掉", "做", "吧"]),
    ("来", &["了", "不及", "看", "自", "一", "吧"]),
    ("看", &["一下", "起来", "看", "到", "见", "法", "不"]),
    ("说", &["得", "的", "了", "一下", "明", "话", "吧"]),
    ("做", &["完", "好", "法", "事", "什么", "了", "到"]),
    ("写", &["完", "好", "了", "一个", "代码", "文章"]),
    ("发", &["给", "现", "布", "了", "消息", "一下", "送"]),
    ("用", &["起来", "户", "了", "于", "的", "吗"]),
];

/// PR01: Dedicated Japanese contextual continuations (never mixed into Chinese predictions).
const BUILTIN_BIGRAMS_JA: &[(&str, &[&str])] = &[
    ("お", &["疲れ様", "願いします", "はようございます", "世話になっております"]),
    ("よろしく", &["お願いします", "お願いいたします"]),
    ("ありがとう", &["ございます", "ございました"]),
    ("お疲れ様", &["です", "でした"]),
    ("申し訳", &["ございません", "ありません"]),
    ("承知", &["いたしました", "しました"]),
    ("了解", &["しました", "いたしました", "です"]),
    ("確認", &["お願いします", "しました", "いたします", "ください"]),
    ("連絡", &["ありがとうございます", "します", "いたします", "ください"]),
    ("今日", &["は", "も", "の", "から", "中に"]),
    ("明日", &["は", "も", "の", "会議", "から"]),
    ("私", &["は", "の", "も", "たち"]),
    ("日本語", &["入力", "で", "の", "を", "が"]),
    ("星野", &["絵里香", "えりか", "さん"]),
];

/// Curated high-frequency single-character Chinese continuations matching native iOS/mobile UX
/// (strictly single characters `字`, never multi-character phrases `词`).
const BUILTIN_NEXT_CHARS_CN: &[(&str, &[&str])] = &[
    ("我", &["的", "也", "在", "是", "们", "不", "想", "就", "要", "现", "会", "去", "很", "都", "没", "有"]),
    ("你", &["的", "们", "好", "在", "是", "也", "不", "说", "看", "要", "想", "去", "先", "能", "有", "现"]),
    ("他", &["们", "的", "说", "在", "是", "也", "会", "不", "就", "要", "都", "去", "有", "还"]),
    ("她", &["们", "的", "说", "在", "是", "也", "会", "不", "就", "要", "都", "去", "有", "还"]),
    ("它", &["们", "的", "是", "在", "会", "不", "就", "可", "能", "也", "有", "很"]),
    ("这", &["个", "样", "里", "些", "次", "种", "是", "边", "么", "儿", "就", "真"]),
    ("那", &["个", "样", "里", "些", "边", "么", "就", "我", "你", "是", "好", "太"]),
    ("的", &["话", "人", "事", "时", "候", "方", "地", "东", "感", "意", "问", "情"]),
    ("不", &["是", "会", "要", "能", "错", "知", "行", "用", "过", "想", "在", "太"]),
    ("是", &["的", "不", "啊", "吗", "吧", "因", "这", "真", "我", "你", "就", "个"]),
    ("在", &["哪", "吗", "家", "这", "路", "忙", "看", "线", "做", "一", "想", "说"]),
    ("有", &["点", "没", "人", "时", "问", "空", "个", "些", "一", "好", "多", "吗"]),
    ("好", &["的", "吗", "啊", "吧", "了", "像", "吃", "看", "用", "多", "久", "玩"]),
    ("想", &["去", "要", "吃", "看", "问", "起", "法", "说", "知", "不", "一", "着"]),
    ("要", &["不", "去", "是", "吗", "紧", "求", "看", "说", "做", "用", "发", "买"]),
    ("去", &["哪", "看", "吃", "年", "掉", "做", "吧", "了", "玩", "买", "找", "问"]),
    ("来", &["了", "不", "看", "自", "一", "吧", "得", "到", "说", "做", "过", "源"]),
    ("看", &["一", "起", "看", "到", "见", "法", "不", "了", "着", "完", "过", "来"]),
    ("说", &["得", "的", "了", "一", "明", "话", "吧", "完", "起", "过", "来", "实"]),
    ("做", &["完", "好", "法", "事", "什", "了", "到", "一", "得", "出", "过", "成"]),
    ("写", &["完", "好", "了", "一", "代", "文", "得", "出", "在", "着", "过", "法"]),
    ("发", &["给", "现", "布", "了", "消", "一", "送", "出", "过", "展", "生", "去"]),
    ("用", &["起", "户", "了", "于", "的", "吗", "一", "过", "到", "来", "法", "着"]),
    ("今", &["天", "年", "晚", "后", "日", "早", "晨", "冬", "夏", "春", "秋"]),
    ("明", &["天", "年", "白", "确", "显", "日", "早", "晚", "亮", "星", "细"]),
    ("昨", &["天", "晚", "夜", "日", "儿"]),
    ("现", &["在", "实", "场", "象", "金", "代", "有", "成", "已"]),
    ("小", &["时", "心", "朋", "孩", "明", "白", "米", "组", "说", "姐", "哥", "点"]),
    ("但", &["是", "我", "现", "这", "还", "没", "也", "不", "可", "总", "如", "凡"]),
    ("你好", &["吗", "呀", "啊", "请", "我", "这", "你", "哈", "在", "现", "今", "最"]),
    ("谢谢", &["你", "大", "了", "老", "哈", "帮", "支", "呀", "啊", "您", "啦"]),
    ("请问", &["一", "这", "怎", "现", "可", "还", "你", "有", "什", "哪", "能"]),
    ("了解", &["一", "了", "情", "清", "到", "吗", "过", "下", "的", "很"]),
    ("可以", &["的", "吗", "先", "帮", "直", "用", "看", "啊", "吧", "了", "不"]),
    ("没有", &["问", "关", "办", "时", "人", "收", "必", "了", "啊", "吗", "的"]),
    ("我们", &["一", "现", "可", "先", "去", "的", "这", "再", "都", "也", "要", "就"]),
    ("你们", &["好", "现", "那", "可", "先", "一", "的", "都", "也", "在", "有"]),
    ("今天", &["天", "晚", "下", "上", "怎", "有", "去", "要", "的", "也", "很", "是"]),
    ("明天", &["见", "早", "下", "晚", "有", "去", "天", "再", "的", "也", "要", "是"]),
    ("现在", &["可", "就", "已", "在", "还", "有", "方", "怎", "我", "你", "不", "是"]),
];

const GENERAL_NEXT_CHARS_CN: &[&str] = &[
    "的", "了", "是", "在", "不", "也", "就", "都", "有", "和", "要", "会", "我", "你", "这", "那",
];

static BUILTIN_NEXT_CHARS_CN_MAP: OnceLock<HashMap<&'static str, &'static [&'static str]>> =
    OnceLock::new();

fn builtin_next_chars_cn() -> &'static HashMap<&'static str, &'static [&'static str]> {
    BUILTIN_NEXT_CHARS_CN_MAP.get_or_init(|| {
        let mut m = HashMap::with_capacity(BUILTIN_NEXT_CHARS_CN.len() + 8);
        for &(k, vals) in BUILTIN_NEXT_CHARS_CN {
            m.insert(k, vals);
        }
        m
    })
}

fn builtin_bigrams_cn() -> &'static HashMap<&'static str, &'static [&'static str]> {
    BUILTIN_BIGRAMS_CN_MAP.get_or_init(|| {
        let mut m = HashMap::with_capacity(BUILTIN_BIGRAMS_CN.len() + 16);
        for &(k, vals) in BUILTIN_BIGRAMS_CN {
            m.insert(k, vals);
        }
        m
    })
}

fn builtin_bigrams_ja() -> &'static HashMap<&'static str, &'static [&'static str]> {
    BUILTIN_BIGRAMS_JA_MAP.get_or_init(|| {
        let mut m = HashMap::with_capacity(BUILTIN_BIGRAMS_JA.len() + 8);
        for &(k, vals) in BUILTIN_BIGRAMS_JA {
            m.insert(k, vals);
        }
        m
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
        let mut known_word_weight: HashMap<&'static str, u32> = HashMap::with_capacity(14000);
        let mut next_by_first_char: HashMap<char, Vec<(&'static str, u32)>> =
            HashMap::with_capacity(2048);
        let mut next_by_prefix2: HashMap<&'static str, Vec<(&'static str, u32)>> =
            HashMap::with_capacity(4096);

        for line in LEXICON_TSV.lines() {
            let mut it = line.split('\t');
            let (Some(py), Some(text), Some(wt_s)) = (it.next(), it.next(), it.next()) else {
                continue;
            };
            let wt = wt_s.parse::<u32>().unwrap_or(10);
            by_full_py.entry(py).or_default().push((text, wt));

            let char_cnt = text.chars().count();
            if (2..=4).contains(&char_cnt)
                && text.chars().all(|c| (0x4E00..=0x9FFF).contains(&(c as u32)))
            {
                let entry = known_word_weight.entry(text).or_insert(0);
                if wt > *entry {
                    *entry = wt;
                }
            }

            // Index 2..=4 char CJK words by 1-char & 2-char prefixes (zero-copy slices) for instant contextual prediction
            if wt >= 1500 && char_cnt == 2 {
                let mut ch_iter = text.chars();
                if let (Some(c0), Some(c1), None) = (ch_iter.next(), ch_iter.next(), ch_iter.next()) {
                    if (0x4E00..=0x9FFF).contains(&(c0 as u32))
                        && (0x4E00..=0x9FFF).contains(&(c1 as u32))
                    {
                        let rest = &text[c0.len_utf8()..];
                        next_by_first_char.entry(c0).or_default().push((rest, wt));
                    }
                }
            } else if wt >= 1000 && (char_cnt == 3 || char_cnt == 4)
                && text.chars().all(|c| (0x4E00..=0x9FFF).contains(&(c as u32)))
            {
                let mut ch_iter = text.chars();
                if let (Some(c0), Some(c1)) = (ch_iter.next(), ch_iter.next()) {
                    let p2_len = c0.len_utf8() + c1.len_utf8();
                    let p2 = &text[..p2_len];
                    let rest = &text[p2_len..];
                    next_by_prefix2.entry(p2).or_default().push((rest, wt));
                    if wt >= 4000 && char_cnt == 3 {
                        next_by_first_char.entry(c0).or_default().push((&text[c0.len_utf8()..], wt));
                    }
                }
            }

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

        // TW06: Common multi-character boundary words absent from the compact lexicon so 2-char S2TW
        // disambiguation phrases (`生发`, `一只`) NEVER straddle real word boundaries
        // (e.g. `女生|发消息 -> 女生發消息`, `星期一|只想|睡觉 -> 星期一只想睡覺`, `男生|发微信 -> 男生發微信`).
        for guard_word in [
            "女生", "男生", "医生", "先生", "高中生", "大学生", "小学生", "研究生", "毕业生",
            "星期一", "礼拜一", "周一", "初一", "十一", "高一", "大一",
            "发消息", "发微信", "发邮件", "发短信", "发语音", "发视频", "发图片", "发链接", "发红包", "发烧", "发炎",
        ] {
            known_word_weight.entry(guard_word).or_insert(100_000);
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
        let mut top_chars_by_strict_initial: HashMap<&'static str, Vec<(&'static str, u32)>> =
            HashMap::with_capacity(32);
        for (&k, list) in &by_full_py {
            if let Some(&(t, wt)) = list.first() {
                let syl_cnt = (k.as_bytes().iter().filter(|&&b| b == b' ').count() + 1)
                    .min(u16::MAX as usize) as u16;
                by_full_py_top.push((k, syl_cnt, t, wt));
                if syl_cnt == 1 && !k.is_empty() && k.as_bytes()[0].is_ascii_lowercase() {
                    let init_key: &'static str = if k.starts_with("zh") {
                        "zh"
                    } else if k.starts_with("ch") {
                        "ch"
                    } else if k.starts_with("sh") {
                        "sh"
                    } else {
                        &k[..1]
                    };
                    let bucket = top_chars_by_strict_initial.entry(init_key).or_default();
                    for &(ch_text, ch_wt) in list.iter().take(4) {
                        if ch_text.chars().count() == 1
                            && ch_text.chars().next().is_some_and(is_cjk_unified_ideograph)
                        {
                            bucket.push((ch_text, ch_wt));
                        }
                    }
                }
            }
        }
        by_full_py_top.sort_unstable_by_key(|e| e.0);
        for bucket in top_chars_by_strict_initial.values_mut() {
            bucket.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
            let mut dedup: Vec<(&'static str, u32)> = Vec::with_capacity(10);
            for (txt, wt) in bucket.drain(..) {
                if !dedup.iter().any(|(et, _)| *et == txt) {
                    dedup.push((txt, wt));
                    if dedup.len() >= 10 {
                        break;
                    }
                }
            }
            *bucket = dedup;
        }

        for list in by_joined.values_mut() {
            list.sort_by(|a, b| b.1.cmp(&a.1));
        }
        for list in by_initials.values_mut() {
            list.sort_by(|a, b| b.1.cmp(&a.1));
            list.truncate(12);
        }
        for list in next_by_first_char.values_mut() {
            list.sort_unstable_by(|a, b| b.1.cmp(&a.1));
            list.dedup_by(|a, b| a.0 == b.0);
            list.truncate(8);
        }
        for list in next_by_prefix2.values_mut() {
            list.sort_unstable_by(|a, b| b.1.cmp(&a.1));
            list.dedup_by(|a, b| a.0 == b.0);
            list.truncate(6);
        }

        let mut s2tw_phrases_by_first: HashMap<char, Vec<(&'static str, &'static str)>> =
            HashMap::with_capacity(256);
        let mut tw2s_phrases_by_first: HashMap<char, Vec<(&'static str, &'static str)>> =
            HashMap::with_capacity(256);
        let mut s2tw_chars = HashMap::with_capacity(1024);
        let mut tw2s_chars = HashMap::with_capacity(1024);
        for line in S2TW_TSV.lines() {
            let mut it = line.split('\t');
            let (Some(s), Some(t)) = (it.next(), it.next()) else {
                continue;
            };
            if s.chars().count() == 1 && t.chars().count() == 1 {
                if let (Some(sc), Some(tc)) = (s.chars().next(), t.chars().next()) {
                    s2tw_chars.insert(sc, tc);
                    tw2s_chars.entry(tc).or_insert(sc);
                }
            } else if !s.is_empty() && !t.is_empty() {
                if let Some(first_ch) = s.chars().next() {
                    s2tw_phrases_by_first.entry(first_ch).or_default().push((s, t));
                }
                if s != t {
                    if let Some(t_first) = t.chars().next() {
                        tw2s_phrases_by_first.entry(t_first).or_default().push((t, s));
                    }
                }
            }
        }
        // PR02: Ensure canonical 1-to-many Traditional -> Simplified reverse lookup for prediction keys.
        // Do NOT map '覆' -> '复' unconditionally (breaks Simplified '覆盖' -> '复盖'); rely on phrase rules ('回覆' -> '回复')!
        for (tc, sc) in [
            ('後', '后'), ('發', '发'), ('髮', '发'), ('裡', '里'), ('裏', '里'),
            ('麵', '面'), ('錶', '表'), ('乾', '干'), ('幹', '干'), ('隻', '只'),
            ('週', '周'), ('複', '复'), ('復', '复'), ('準', '准'), ('餘', '余'),
            ('範', '范'), ('曆', '历'), ('歷', '历'), ('臺', '台'), ('鬆', '松'),
            ('鍾', '钟'), ('鐘', '钟'), ('鬚', '须'), ('闆', '板'), ('帳', '账'),
            ('註', '注'), ('麼', '么'), ('為', '为'), ('這', '这'), ('們', '们'),
            ('請', '请'), ('問', '问'), ('氣', '气'), ('製', '制'),
        ] {
            tw2s_chars.insert(tc, sc);
        }
        for bucket in s2tw_phrases_by_first.values_mut() {
            bucket.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        }
        for bucket in tw2s_phrases_by_first.values_mut() {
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
            top_chars_by_strict_initial,
            by_joined,
            by_initials,
            valid_syllables,
            known_word_weight,
            next_by_first_char,
            next_by_prefix2,
            s2tw_phrases_by_first,
            tw2s_phrases_by_first,
            s2tw_chars,
            tw2s_chars,
            xiaohe_aux,
        }
    })
}

// TW06: Shared boundary guard for `"一只"` -> `"一隻"` (applied BOTH in DP segmentation AND inside multi-char spans!)
// Distinguishes unambiguous weekday/holiday/graduate boundaries (`星期一`, `礼拜一`, `周一`, `初一`, `五一`, `研一`, `博一`),
// verb-complement phrases (`举高一只手`, `养大一只松鼠`), and context-aware `大一`/`高一`/`十一` adverb vs classifier
// (`大一只花了一千元`, `高一只想学习`, `十一只休一天` vs `十一只蝴蝶`, `十一只猫`, `养大一只猫`)!
fn is_yizhi_adverb_multi_prefix(after: &str) -> bool {
    const ADVERB_PREFIXES: &[&str] = &[
        "花了", "花钱", "花费", "花掉", "花去", "花时间", "花在", "花过",
        "手洗", "上班", "上课", "工作", "休息", "学习", "运动", "旅行", "在家", "出门",
        "参加", "报名", "考试", "复习", "预习", "放假", "休假", "营业", "开放", "支持",
    ];
    ADVERB_PREFIXES.iter().any(|p| after.starts_with(p))
}

fn is_yizhi_adverb_single_char(after: &str) -> bool {
    let Some(ch) = after.chars().next() else {
        return true;
    };
    matches!(
        ch,
        '想' | '要' | '有' | '能' | '会' | '可' | '好' | '得' | '是' | '休' | '放' | '喝' | '吃'
            | '看' | '去' | '来' | '给' | '拿' | '买' | '卖' | '用' | '选' | '学' | '玩' | '住'
            | '坐' | '走' | '写' | '读' | '发' | '收' | '开' | '关' | '等' | '找' | '问' | '答'
            | '回' | '睡' | '打' | '穿' | '点' | '换' | '退' | '修' | '送' | '借' | '还' | '赚'
            | '存' | '取' | '算' | '记' | '认' | '信' | '爱' | '恨' | '求' | '愿' | '望' | '须'
            | '需' | '剩' | '待' | '留' | '够' | '顾' | '管' | '怕' | '见' | '听' | '说' | '做'
            | '因' | '为' | '向' | '对' | '把' | '被' | '让' | '叫' | '使' | '靠' | '凭' | '按'
            | '照' | '从' | '到' | '在' | '于' | '跟' | '和' | '与' | '同' | '比' | '像' | '如'
            | '当' | '作' | '差' | '少' | '多' | '占' | '含' | '具' | '属' | '限' | '供' | '适'
            | '允' | '准' | '许' | '禁'
    )
}

fn is_yizhi_classifier_multi_noun(after: &str) -> bool {
    const CLASSIFIER_NOUNS: &[&str] = &[
        "蝴蝶", "松鼠", "青蛙", "乌龟", "螃蟹", "龙虾", "蜻蜓", "蜜蜂", "蚂蚁", "蜘蛛", "蜗牛",
        "苍蝇", "蚊子", "蟑螂", "蚯蚓", "蟋蟀", "螳螂", "瓢虫", "甲虫", "萤火虫", "企鹅", "鹦鹉",
        "孔雀", "天鹅", "老鹰", "猫头鹰", "啄木鸟", "喜鹊", "乌鸦", "麻雀", "燕子", "海鸥", "鸽子",
        "仙鹤", "大雁", "火烈鸟", "鸵鸟", "鸳鸯", "白鹭", "熊猫", "大象", "长颈鹿", "斑马", "河马",
        "犀牛", "袋鼠", "考拉", "刺猬", "仓鼠", "豚鼠", "龙猫", "雪貂", "水獭", "海豹", "海狮",
        "海豚", "鲸鱼", "鲨鱼", "鳄鱼", "蜥蜴", "壁虎", "变色龙", "穿山甲", "浣熊", "狐狸", "野狼",
        "狮子", "老虎", "猎豹", "黑豹", "雪豹", "灰熊", "北极熊", "黑熊", "棕熊", "猩猩", "猴子",
        "狒狒", "梅花鹿", "驯鹿", "羚羊", "骆驼", "牦牛", "水牛", "黄牛", "野猪", "野兔", "白兔",
        "绵羊", "山羊", "奶牛", "公鸡", "母鸡", "猫咪", "狗狗", "柴犬", "柯基", "金毛", "橘猫",
        "蓝猫", "布偶", "耳朵", "眼睛", "手臂", "胳膊", "肩膀", "翅膀", "爪子", "尾巴", "鞋子",
        "袜子", "拖鞋", "皮鞋", "球鞋", "靴子", "手套", "耳环", "耳钉", "手镯", "手表", "怀表",
        "闹钟", "茶杯", "水杯", "酒杯", "咖啡杯", "饭碗", "汤碗", "花瓶", "酒瓶", "水瓶", "木桶",
        "水桶", "箱子", "皮箱", "木箱", "袋子", "盒子", "罐子", "花盆", "茶壶", "水壶", "碟子",
        "盘子", "小船", "木船", "渔船", "帆船", "游艇", "快艇", "气球", "足球", "篮球", "排球",
        "网球", "羽毛球", "乒乓球", "口红", "铅笔", "钢笔", "毛笔", "画笔", "蜡烛", "风筝", "灯笼",
        "铃铛", "笛子", "小猫", "小狗", "小鸟", "小鸡", "小鸭", "小羊", "小猪", "小兔", "小熊",
        "小虎", "小鹿", "小猴", "小狐", "小象", "小马", "小牛", "小鱼", "小虾", "小龟", "小蛙",
        "小虫", "花猫", "花狗", "白猫", "黑猫", "黑狗", "白狗", "黄狗", "野猫", "野狗",
    ];
    CLASSIFIER_NOUNS.iter().any(|n| after.starts_with(n))
}

fn is_yizhi_classifier_single_char(after: &str) -> bool {
    let Some(ch) = after.chars().next() else {
        return false;
    };
    matches!(
        ch,
        '猫' | '狗' | '鸡' | '鸭' | '鹅' | '鸟' | '猪' | '羊' | '牛' | '马' | '虎' | '熊' | '兔' | '鼠'
            | '蛇' | '虫' | '蝶' | '蜂' | '虾' | '蟹' | '鱼' | '龟' | '蛙' | '猴' | '鹿' | '狼' | '狐'
            | '狮' | '象' | '燕' | '鹰' | '鸽' | '鸦' | '鹤' | '鸥' | '雀' | '蝉' | '蚁' | '蚊' | '蝇'
            | '蛛' | '蜗' | '蚕' | '鲸' | '鲨' | '鳄' | '豹' | '猿' | '猩' | '狸' | '手' | '眼' | '脚'
            | '耳' | '臂' | '膀' | '翅' | '爪' | '蹄' | '角' | '尾' | '鞋' | '袜' | '碗' | '杯' | '瓶'
            | '桶' | '箱' | '袋' | '盒' | '罐' | '缸' | '盆' | '壶' | '碟' | '盘' | '钟' | '表' | '铃'
            | '笛' | '笔' | '船' | '舟' | '艇' | '舰' | '箭' | '枪' | '炮' | '球'
    )
}

fn should_block_yizhi_at(run: &str, offsets: &[usize], pos: usize) -> bool {
    let n = offsets.len().saturating_sub(1);
    if pos + 2 > n || &run[offsets[pos]..offsets[pos + 2]] != "一只" {
        return false;
    }
    let prev1 = if pos >= 1 { &run[offsets[pos - 1]..offsets[pos]] } else { "" };
    let prev2 = if pos >= 2 { &run[offsets[pos - 2]..offsets[pos]] } else { "" };
    // Unambiguous weekday / date / holiday / graduate-grade prefixes (`星期一`, `礼拜一`, `周一`, `初一`, `五一`, `研一`, `博一`)
    if matches!(prev2, "星期" | "礼拜") || matches!(prev1, "周" | "初" | "五" | "研" | "博") {
        return true;
    }
    // Ambiguous `大一`/`高一`/`十一`: prioritize explicit multi-char adverb phrases (`花了`) and explicit multi-char
    // classifier nouns (`穿山甲`, `蝴蝶`, `松鼠`) BEFORE single-char adverb fallback (so `十一只穿山甲` -> `隻` while
    // `十一只穿一件` -> `只`!), and allow verb complements (`举高`, `养大`, ...) when not followed by an adverb!
    if matches!(prev1, "大" | "高" | "十") {
        let after = if pos + 2 < n { &run[offsets[pos + 2]..] } else { "" };
        if is_yizhi_adverb_multi_prefix(after) {
            return true;
        }
        if is_yizhi_classifier_multi_noun(after) {
            return false;
        }
        if is_yizhi_adverb_single_char(after) {
            return true;
        }
        if matches!(
            prev2,
            "养大" | "长大" | "放大" | "变大" | "加大" | "举高" | "抬高" | "垫高" | "升高"
                | "拉高" | "拔高" | "架高" | "托高" | "捧高" | "挂高" | "飞高" | "跳高"
        ) {
            return false;
        }
        return !is_yizhi_classifier_single_char(after);
    }
    false
}

fn convert_s2tw_unit_at(run: &str, offsets: &[usize], s_idx: usize, e_idx: usize, lex: &CompactLexicon, out: &mut String) {
    let mut cur = s_idx;
    while cur < e_idx {
        let rest = &run[offsets[cur]..offsets[e_idx]];
        let ch = rest.chars().next().unwrap();
        let mut matched_phrase: Option<(&'static str, &'static str)> = None;
        if let Some(bucket) = lex.s2tw_phrases_by_first.get(&ch) {
            for &(src, dst) in bucket {
                if rest.starts_with(src) {
                    if src == "一只" && should_block_yizhi_at(run, offsets, cur) {
                        continue;
                    }
                    matched_phrase = Some((src, dst));
                    break;
                }
            }
        }
        if let Some((src, dst)) = matched_phrase {
            out.push_str(dst);
            cur += src.chars().count();
        } else {
            out.push(lex.s2tw_chars.get(&ch).copied().unwrap_or(ch));
            cur += 1;
        }
    }
}

fn convert_s2tw_cjk_run(run: &str, lex: &CompactLexicon, out: &mut String) {
    let mut offsets: Vec<usize> = run.char_indices().map(|(i, _)| i).collect();
    let n = offsets.len();
    offsets.push(run.len());
    if n == 0 {
        return;
    }
    if n == 1 {
        let ch = run.chars().next().unwrap();
        out.push(lex.s2tw_chars.get(&ch).copied().unwrap_or(ch));
        return;
    }

    // TW02: Exact full-run phrase match takes highest priority (e.g. 意大利面, 牛肉面, 葡萄干, 里程表, 仪表面板)
    let first_run_ch = run.chars().next().unwrap();
    if let Some(bucket) = lex.s2tw_phrases_by_first.get(&first_run_ch) {
        if let Some(&(_, dst)) = bucket.iter().find(|&&(src, _)| src == run) {
            out.push_str(dst);
            return;
        }
    }

    // TW02: Corpus-weight DP word-boundary segmentation over CJK runs so:
    // 1. 2-char disambiguation phrases (`生发`, `须发`, `一只`) NEVER straddle adjacent word boundaries
    //    (e.g. `女生|发言 -> 女生發言`, `星期一|只有 -> 星期一只有`, `学生|发言 -> 學生發言`, `一只|猫 -> 一隻貓`);
    // 2. 3+ char explicit orthography phrases (`意大利面`, `牛肉面`, `葡萄干`, `里程表`) ALWAYS beat shorter prefix + leftover char!
    let mut dp: Vec<i64> = vec![i64::MIN / 4; n + 1];
    let mut choice: Vec<(usize, Option<&'static str>)> = vec![(0, None); n + 1];
    dp[0] = 0;

    for i in 0..n {
        let base = dp[i];
        // Length 1 transition (single-char orthography fallback, score +0)
        if base > dp[i + 1] {
            dp[i + 1] = base;
            choice[i + 1] = (i, None);
        }
        let first_ch = run[offsets[i]..].chars().next().unwrap();
        let max_len = 6.min(n - i);
        for len in 2..=max_len {
            let sub = &run[offsets[i]..offsets[i + len]];
            // TW06: Prevent ANY span starting with `"一只"` (both `"一只"` and longer spans like `"一只手"`)
            // from straddling a weekday/holiday/grade `...一` boundary!
            if sub.starts_with("一只") && should_block_yizhi_at(run, &offsets, i) {
                continue;
            }
            let phrase_dst: Option<&'static str> = lex
                .s2tw_phrases_by_first
                .get(&first_ch)
                .and_then(|bucket| bucket.iter().find(|&&(src, _)| src == sub).map(|&(_, dst)| dst));
            let word_wt = lex.known_word_weight.get(sub).copied();
            if word_wt.is_none() && phrase_dst.is_none() {
                continue;
            }
            // TW02 + TW03: Balanced boundary-aware scoring so:
            // - 2-char explicit disambiguation phrases (`皇后` +160) beat generic 2-char corpus words (`后的`) at equal coverage
            //   ("皇后的故事" -> "皇后的故事") while NEVER straddling real word boundaries
            //   ("女生|发言" 1000+ > "女|生发|言" 660; "星期一|只有" 1250+ > "星期|一只|有" 1160);
            // - 3+ char explicit orthography phrases (`葡萄干` +420, `意大利面` +420, `牛肉面` +420) beat broken suffix pairs
            //   ("葡萄干|的|价格" 1670+ > "葡萄|干的|价格" 1530)!
            let seg_score = match (word_wt, phrase_dst) {
                (Some(wt), Some(_)) => {
                    let bonus = if len >= 3 { 420 } else { 160 };
                    250 * (len as i64) + ((wt as f64 + 1.0).ln() as i64) + bonus
                }
                (Some(wt), None) => 250 * (len as i64) + ((wt as f64 + 1.0).ln() as i64),
                (None, Some(_)) => {
                    if len >= 3 {
                        250 * (len as i64) + 420
                    } else {
                        // Non-dictionary 2-char phrases (`生发`, `须发`) beat single-char fallback (0)
                        // without straddling real corpus words (`女生` = 500+ > 480)!
                        240 * (len as i64)
                    }
                }
                (None, None) => unreachable!(),
            };
            let cand_score = base + seg_score;
            if cand_score > dp[i + len] {
                dp[i + len] = cand_score;
                choice[i + len] = (i, phrase_dst);
            }
        }
    }

    let mut spans: Vec<(usize, usize, Option<&'static str>)> = Vec::new();
    let mut cur = n;
    while cur > 0 {
        let (prev, phrase_dst) = choice[cur];
        spans.push((prev, cur, phrase_dst));
        cur = prev;
    }
    spans.reverse();
    for (s_idx, e_idx, phrase_dst) in spans {
        if let Some(dst) = phrase_dst {
            out.push_str(dst);
        } else {
            convert_s2tw_unit_at(run, &offsets, s_idx, e_idx, lex, out);
        }
    }
}

/// TW01 / TW02: Word-boundary-DP single-pass S2TW conversion so replaced phrases NEVER get double-converted
/// (e.g. "皇后" stays "皇后") AND 2-char disambiguation phrases NEVER straddle word boundaries
/// (e.g. "学生发言" -> "學生發言", "女生发言" -> "女生發言", "星期一只有" -> "星期一只有").
pub fn convert_s2tw(input: &str) -> String {
    let lex = lexicon();
    let mut out = String::with_capacity(input.len() + 8);
    let mut run_start: Option<usize> = None;
    for (idx, ch) in input.char_indices() {
        if (0x4E00..=0x9FFF).contains(&(ch as u32)) {
            if run_start.is_none() {
                run_start = Some(idx);
            }
        } else {
            if let Some(st) = run_start.take() {
                convert_s2tw_cjk_run(&input[st..idx], lex, &mut out);
            }
            out.push(lex.s2tw_chars.get(&ch).copied().unwrap_or(ch));
        }
    }
    if let Some(st) = run_start {
        convert_s2tw_cjk_run(&input[st..], lex, &mut out);
    }
    out
}

/// PR02: Convert Traditional Chinese commit text back to canonical Simplified lookup key for CN bigrams
/// using phrase-level reverse rules (`回覆->回复`, `複製->复制`) before single-char fallback.
pub fn to_simplified_lookup_key(input: &str) -> String {
    let lex = lexicon();
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(ch) = rest.chars().next() {
        let mut matched: Option<(&str, &str)> = None;
        if let Some(bucket) = lex.tw2s_phrases_by_first.get(&ch) {
            for &(src, dst) in bucket {
                if rest.starts_with(src) {
                    matched = Some((src, dst));
                    break;
                }
            }
        }
        if let Some((src, dst)) = matched {
            out.push_str(dst);
            rest = &rest[src.len()..];
        } else {
            out.push(lex.tw2s_chars.get(&ch).copied().unwrap_or(ch));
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
pub(crate) fn decode_shuangpin(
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
pub(crate) fn segment_quanpin(raw: &str) -> Vec<String> {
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
        let part_start_idx = out.len();
        while pos < n {
            let next = dp[pos].2;
            if next <= pos {
                break;
            }
            out.push(part[pos..next].to_string());
            pos = next;
        }
        // QP03: Disambiguate `ng|a/e/o` vs `n|g(a/e/o)` (e.g. `sange` -> `san ge` 三个, `yange` -> `yan ge` 严格,
        // `dange` -> `dan ge` 单个, `bange` -> `ban ge` 半个) while preserving genuine `ng|V` words like `ming e` 名额!
        if out.len() > part_start_idx + 1 {
            let lm = crate::lm_store::LmStore::global();
            let pair_freq = |a: &str, b: &str| -> u64 {
                let k = format!("{a} {b}");
                let mut best = lex
                    .by_full_py
                    .get(k.as_str())
                    .and_then(|l| l.first())
                    .map(|&(_, wt)| wt as u64)
                    .unwrap_or(0);
                if let Some(store) = lm {
                    if let Some((_, wt)) = store.lookup_py(k.as_str(), 2, 1).into_iter().next() {
                        if wt > best {
                            best = wt;
                        }
                    }
                }
                best
            };
            for idx in part_start_idx..(out.len() - 1) {
                if out[idx].ends_with("ng") && matches!(out[idx + 1].as_str(), "e" | "a" | "o") {
                    let left_n = &out[idx][..out[idx].len() - 1];
                    let right_gv = format!("g{}", out[idx + 1]);
                    if lex.valid_syllables.contains(left_n)
                        && lex.valid_syllables.contains(right_gv.as_str())
                    {
                        let w_ng = pair_freq(&out[idx], &out[idx + 1]);
                        let w_ngv = pair_freq(left_n, &right_gv);
                        if w_ngv >= w_ng {
                            out[idx] = left_n.to_string();
                            out[idx + 1] = right_gv;
                        }
                    }
                }
            }
        }
    }
    out
}

/// F03 / F04: Returns true iff `s` is a non-empty lowercase ASCII string that segments cleanly into
/// valid Mandarin Chinese pinyin syllables with ZERO invalid fallback initials (e.g. `you`, `wan`,
/// `name`, `mama`, `he`, `gengxin` -> true; `github`, `google`, `apple`, `user`, `rust`, `www` -> false).
pub(crate) fn is_pure_valid_quanpin(s: &str) -> bool {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    let lex = lexicon();
    if lex.valid_syllables.contains(s) {
        return true;
    }
    let syls = segment_quanpin(s);
    !syls.is_empty() && syls.iter().all(|tok| lex.valid_syllables.contains(tok.as_str()))
}

/// D04: True when `s` is pure lowercase ASCII that decodes cleanly in the active Shuangpin scheme
/// covering the entire string (so Shuangpin words like `dark`=打扰, `baby`=把柄, `main`=马超 still select with 1–9).
pub(crate) fn is_pure_valid_shuangpin(scheme: &str, s: &str) -> bool {
    if s.is_empty() || s.len() % 2 != 0 || !s.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    let (full, _, consumed) = decode_shuangpin(scheme, s, false);
    !full.is_empty() && consumed == s.len()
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

// Japanese Romaji/Kana/Kanji lexicon & conversion live in `crate::ja_dict`.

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

/// Compact interned arena store for optional specialty dictionaries (`shici`, `wuzhong`, `zhwiki`, etc.).
/// Stores every unique word ONCE in a contiguous UTF-8 byte arena (`words_arena` + `word_offsets`) and indexes
/// both `by_full_py` and `by_joined` with exact-sized boxed `(word_id, weight)` slices — slashing desktop heap
/// RSS by ~70–80% vs dual `HashMap<String, Vec<(String, u32)>>`!
#[derive(Default)]
pub struct ExtraDictStore {
    words_arena: String,
    word_offsets: Vec<u32>,
    by_full_py: HashMap<Box<str>, Box<[(u32, u32)]>>,
    by_joined: HashMap<Box<str>, Box<[(u32, u32)]>>,
}

impl ExtraDictStore {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.by_full_py.is_empty() && self.by_joined.is_empty()
    }

    #[inline]
    pub fn word(&self, id: u32) -> &str {
        let i = id as usize;
        let start = self.word_offsets[i] as usize;
        let end = self.word_offsets[i + 1] as usize;
        &self.words_arena[start..end]
    }

    #[inline]
    pub fn lookup_full_py<'a>(&'a self, key: &str) -> Option<impl Iterator<Item = (&'a str, u32)> + 'a> {
        self.by_full_py
            .get(key)
            .map(move |slice| slice.iter().map(move |&(id, wt)| (self.word(id), wt)))
    }

    #[inline]
    pub fn lookup_joined<'a>(&'a self, key: &str) -> Option<impl Iterator<Item = (&'a str, u32)> + 'a> {
        let slice = self.by_joined.get(key).or_else(|| self.by_full_py.get(key))?;
        Some(slice.iter().map(move |&(id, wt)| (self.word(id), wt)))
    }
}

#[derive(Clone)]
struct LastCommitTrace {
    full_py: String,
    word_simp: String,
    char_len: usize,
    at_ms: i64,
    backspaces_seen: usize,
}

pub(crate) struct UserFreqStateSnapshot {
    user_freq: HashMap<String, u32>,
    user_freq_updated_at_ms: i64,
    dirty_freq: bool,
    pending_freq_writes: u32,
    user_bigrams: HashMap<String, u32>,
    dirty_bigrams: bool,
    async_bigrams_pending: bool,
    async_bigrams_seq: u64,
    evolution: crate::evolution::UserEvolutionData,
    dirty_evolution: bool,
    async_evolution_pending: bool,
    async_evolution_seq: u64,
}

pub struct BuiltinEngine {
    raw_buffer: String,
    /// T905: Explicitly tracks whether the active `raw_buffer` was composed via T9 9-key input.
    raw_is_t9: bool,
    page_no: usize,
    highlighted_index: usize,
    is_ascii_mode: bool,
    is_ascii_punct: bool,
    is_full_shape: bool,
    is_traditional: bool,
    is_ja_mode: bool,
    chaifen_on: bool,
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
    user_bigrams: HashMap<String, u32>,
    user_bigrams_path: PathBuf,
    dirty_bigrams: bool,
    async_bigrams_pending: bool,
    async_bigrams_seq: u64,
    evolution: crate::evolution::UserEvolutionData,
    evolution_path: PathBuf,
    dirty_evolution: bool,
    async_evolution_pending: bool,
    async_evolution_seq: u64,
    active_app_key: String,
    /// Volatile in-memory state for multi-segment & sequential auto-phrase synthesis and backspace-retype learning.
    partial_syls: Vec<String>,
    partial_text: String,
    prev_commit_syls: Vec<String>,
    prev_commit_word: String,
    prev_commit_ms: i64,
    last_commit_trace: Option<LastCommitTrace>,
    pending_retype: Option<(String, String, i64)>,
    last_committed_word: String,
    /// Rolling committed clause context (up to 32 chars) from our own commits ONLY (eligible for opt-in AI context).
    recent_context: String,
    /// F10: Read-only mobile editor `textBeforeCursor` (up to 24 chars) used EXCLUSIVELY for local next-word
    /// predictions — NEVER persisted to learning and NEVER returned to AI endpoints!
    editor_context: String,
    /// BG07: Tracks whether `last_committed_word` was committed while learning was enabled so toggling
    /// learning back ON can NEVER retroactively learn a bigram starting with a non-learnable word.
    last_committed_learnable: bool,
    extra_dicts: ExtraDictStore,
    loaded_extra_stats: HashMap<String, (usize, bool)>,
    loaded_extra_sig: String,
    /// Mobile (Android/iOS) continuous candidate stream (up to 160 items, zero pagination) vs Desktop paginated (5..=9).
    continuous_candidates: bool,
}

impl BuiltinEngine {
    /// MIG12: Shared language-prefix validation & normalization used by both disk loader and migration commit!
    pub(crate) fn normalize_user_bigrams_map(raw_map: HashMap<String, u32>) -> HashMap<String, u32> {
        let mut map: HashMap<String, u32> = HashMap::with_capacity(raw_map.len());
        for (k, v) in raw_map {
            if k.is_empty() || k.len() > MAX_USER_FREQ_KEY_BYTES * 2 + 4 || v == 0 {
                continue;
            }
            let parts: Vec<&str> = k.split('\t').collect();
            let norm_key = match parts.as_slice() {
                [lang, prev, next]
                    if (*lang == "cn" || *lang == "ja")
                        && !prev.is_empty()
                        && !next.is_empty()
                        && prev.len() <= MAX_USER_FREQ_KEY_BYTES
                        && next.len() <= MAX_USER_FREQ_KEY_BYTES =>
                {
                    k
                }
                [prev, next]
                    if !prev.is_empty()
                        && !next.is_empty()
                        && prev.len() <= MAX_USER_FREQ_KEY_BYTES
                        && next.len() <= MAX_USER_FREQ_KEY_BYTES =>
                {
                    let is_ja = prev
                        .chars()
                        .chain(next.chars())
                        .any(|c| (0x3040..=0x30FF).contains(&(c as u32)));
                    format!("{}\t{prev}\t{next}", if is_ja { "ja" } else { "cn" })
                }
                _ => continue,
            };
            let entry = map.entry(norm_key).or_insert(0);
            if v > *entry {
                *entry = v;
            }
        }
        if map.len() > MAX_USER_BIGRAM_ENTRIES {
            let mut pairs: Vec<(String, u32)> = map.into_iter().collect();
            pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            pairs.truncate(MAX_USER_BIGRAM_ENTRIES);
            map = pairs.into_iter().collect();
        }
        map
    }

    fn load_user_bigrams_map(path: &Path) -> HashMap<String, u32> {
        let raw_map: HashMap<String, u32> = std::fs::metadata(path)
            .ok()
            .filter(|m| m.len() <= MAX_USER_FREQ_FILE_BYTES)
            .and_then(|_| std::fs::read_to_string(path).ok())
            .and_then(|s| serde_json::from_str::<HashMap<String, u32>>(&s).ok())
            .unwrap_or_default();
        Self::normalize_user_bigrams_map(raw_map)
    }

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
        let user_bigrams_path = profile_dir.join("builtin_user_bigrams.json");
        let user_bigrams = Self::load_user_bigrams_map(&user_bigrams_path);
        let evolution_path = profile_dir.join("builtin_user_evolution.json");
        let evolution = crate::evolution::UserEvolutionData::load_lenient(&evolution_path);
        Self {
            raw_buffer: String::new(),
            raw_is_t9: false,
            page_no: 0,
            highlighted_index: 0,
            is_ascii_mode: false,
            is_ascii_punct: false,
            is_full_shape: false,
            is_traditional: false,
            is_ja_mode: false,
            chaifen_on: false,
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
            user_bigrams,
            user_bigrams_path,
            dirty_bigrams: false,
            async_bigrams_pending: false,
            async_bigrams_seq: 0,
            evolution,
            evolution_path,
            dirty_evolution: false,
            async_evolution_pending: false,
            async_evolution_seq: 0,
            active_app_key: String::new(),
            partial_syls: Vec::new(),
            partial_text: String::new(),
            prev_commit_syls: Vec::new(),
            prev_commit_word: String::new(),
            prev_commit_ms: 0,
            last_commit_trace: None,
            pending_retype: None,
            last_committed_word: String::new(),
            recent_context: String::new(),
            editor_context: String::new(),
            last_committed_learnable: false,
            extra_dicts: ExtraDictStore::default(),
            loaded_extra_stats: HashMap::new(),
            loaded_extra_sig: String::new(),
            continuous_candidates: false,
        }
    }

    pub(crate) fn reset_volatile_evolution_session(&mut self) {
        self.partial_syls.clear();
        self.partial_text.clear();
        self.prev_commit_syls.clear();
        self.prev_commit_word.clear();
        self.prev_commit_ms = 0;
        self.last_commit_trace = None;
        self.pending_retype = None;
    }

    pub fn set_active_app(&mut self, app_id: &str) {
        self.active_app_key = crate::evolution::normalize_app_key(app_id).unwrap_or_default();
        self.reset_volatile_evolution_session();
    }

    pub fn evolution_path(&self) -> &Path {
        &self.evolution_path
    }

    pub fn export_user_evolution(&self) -> crate::evolution::UserEvolutionData {
        self.evolution.clone()
    }

    pub fn self_evolution_stats(&self) -> crate::evolution::SelfEvolutionStats {
        self.evolution.stats(&self.user_freq, &self.user_bigrams)
    }

    /// A21: Forget a single learned word across user_freq, user_bigrams, and self-evolution tables.
    pub fn forget_learned_word(&mut self, word: &str) -> std::io::Result<bool> {
        let trimmed = word.trim();
        if trimmed.is_empty() {
            return Ok(false);
        }
        let simp = to_simplified_lookup_key(trimmed);
        let mut changed = false;
        if self.user_freq.remove(trimmed).is_some() {
            changed = true;
            self.dirty_freq = true;
        }
        if simp != trimmed && self.user_freq.remove(&simp).is_some() {
            changed = true;
            self.dirty_freq = true;
        }
        let bg_before = self.user_bigrams.len();
        self.user_bigrams.retain(|k, _| {
            let mut sp = k.split('\t');
            let _lang = sp.next();
            let prev = sp.next().unwrap_or("");
            let next = sp.next().unwrap_or("");
            prev != trimmed && next != trimmed && prev != simp && next != simp
        });
        if self.user_bigrams.len() != bg_before {
            changed = true;
            self.dirty_bigrams = true;
            self.async_bigrams_pending = true;
            self.async_bigrams_seq = 0;
        }
        if self.evolution.forget_word(&simp) || (simp != trimmed && self.evolution.forget_word(trimmed)) {
            changed = true;
            self.dirty_evolution = true;
            self.async_evolution_pending = true;
            self.async_evolution_seq = 0;
        }
        if changed {
            self.flush_user_freq()?;
        }
        Ok(changed)
    }

    /// A21: Clear all local learned frequencies, bigrams, and self-evolution data for the active profile.
    pub fn clear_all_learned_data(&mut self) -> std::io::Result<()> {
        self.user_freq.clear();
        self.user_bigrams.clear();
        self.evolution = crate::evolution::UserEvolutionData::new();
        self.dirty_freq = true;
        self.dirty_bigrams = true;
        self.async_bigrams_pending = true;
        self.async_bigrams_seq = 0;
        self.dirty_evolution = true;
        self.async_evolution_pending = true;
        self.async_evolution_seq = 0;
        self.last_committed_word.clear();
        self.recent_context.clear();
        self.editor_context.clear();
        self.last_committed_learnable = false;
        self.reset_volatile_evolution_session();
        self.flush_user_freq()
    }

    /// Track idle Backspace presses right after a commit so erasing a mistyped commit and retyping
    /// the same pinyin automatically demotes the wrong homophone and promotes the corrected word!
    pub fn record_idle_backspace(&mut self) {
        if self.ephemeral_no_learn || !self.raw_buffer.is_empty() {
            return;
        }
        let now_ms = chrono::Utc::now().timestamp_millis();
        if let Some(ref mut trace) = self.last_commit_trace {
            if now_ms.saturating_sub(trace.at_ms) <= 15_000 {
                trace.backspaces_seen = trace.backspaces_seen.saturating_add(1);
                if trace.backspaces_seen >= trace.char_len {
                    self.pending_retype = Some((
                        trace.full_py.clone(),
                        trace.word_simp.clone(),
                        now_ms,
                    ));
                    self.last_commit_trace = None;
                }
            } else {
                self.last_commit_trace = None;
            }
        }
    }

    /// Record an explicit OOV phrase synthesized from Name Mode or accepted AI candidates for `raw_code`.
    pub fn record_evolved_phrase_for_raw(
        &mut self,
        raw_code: &str,
        word: &str,
        settings: &XingYuSettings,
    ) {
        if self.ephemeral_no_learn
            || self.is_ja_mode
            || !settings.input.learn_freq
            || !settings.input.learn_new_word
            || raw_code.is_empty()
        {
            return;
        }
        let simp = to_simplified_lookup_key(word.trim());
        if !crate::evolution::is_safe_cjk_phrase(&simp) {
            return;
        }
        let lower = raw_code.to_ascii_lowercase();
        let syls = if settings.input.input_mode == "shuangpin" {
            decode_shuangpin(&settings.input.shuangpin_scheme, &lower, false).0
        } else {
            segment_quanpin(&lower)
        };
        if syls.len() != simp.chars().count() {
            return;
        }
        let py_key = syls.join(" ");
        let day = crate::evolution::today_epoch_day();
        if self.evolution.record_phrase(&py_key, &simp, 2, day) {
            self.dirty_evolution = true;
            self.async_evolution_pending = true;
            self.async_evolution_seq = 0;
        }
    }

    /// MIG02 + D13: Strictly validate existing on-disk user_freq, user_bigrams, and user_evolution files before flushing
    /// so migration NEVER overwrites a corrupt source file with an empty fallback map!
    pub fn validate_current_user_files_strict(&self) -> std::io::Result<()> {
        for p in [&self.user_freq_path, &self.user_bigrams_path] {
            match std::fs::read_to_string(p) {
                Ok(raw) => {
                    serde_json::from_str::<HashMap<String, u32>>(&raw).map_err(|e| {
                        std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            format!("源词频/二元文件 {} 已损坏: {e}", p.display()),
                        )
                    })?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        let _ = crate::evolution::UserEvolutionData::load_strict(&self.evolution_path)?;
        Ok(())
    }

    /// MIG03 + MIG12 + D13: Commit strictly-validated profile maps directly using unified bigram & evolution normalization!
    pub fn commit_switched_profile_maps(
        &mut self,
        profile_dir: &Path,
        mut user_freq: HashMap<String, u32>,
        user_bigrams: HashMap<String, u32>,
        mut evolution: crate::evolution::UserEvolutionData,
    ) {
        let target = profile_dir.join("builtin_user_freq.json");
        let bg_target = profile_dir.join("builtin_user_bigrams.json");
        user_freq.retain(|k, v| !k.is_empty() && k.len() <= MAX_USER_FREQ_KEY_BYTES && *v > 0);
        if user_freq.len() > MAX_USER_FREQ_ENTRIES {
            let mut pairs: Vec<(String, u32)> = user_freq.into_iter().collect();
            pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            pairs.truncate(MAX_USER_FREQ_ENTRIES);
            user_freq = pairs.into_iter().collect();
        }
        let user_bigrams = Self::normalize_user_bigrams_map(user_bigrams);
        let updated_at_ms = std::fs::metadata(&target)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        self.user_freq = user_freq;
        self.user_freq_path = target;
        self.user_freq_updated_at_ms = updated_at_ms;
        self.dirty_freq = false;
        self.pending_freq_writes = 0;
        self.user_bigrams = user_bigrams;
        self.user_bigrams_path = bg_target;
        self.dirty_bigrams = false;
        self.async_bigrams_pending = false;
        self.async_bigrams_seq = 0;
        let evo_target = profile_dir.join("builtin_user_evolution.json");
        evolution.sanitize_and_bound();
        self.evolution = evolution;
        self.evolution_path = evo_target;
        self.dirty_evolution = false;
        self.async_evolution_pending = false;
        self.async_evolution_seq = 0;
        self.reset_volatile_evolution_session();
        self.last_committed_word.clear();
        self.recent_context.clear();
        self.editor_context.clear();
        self.last_committed_learnable = false;
    }

    /// PRIV01 / MIG02: Switch active personal word-frequency profile directory cleanly on login/logout/account switch.
    /// Propagates flush error BEFORE mutating in-memory maps or clearing dirty flags so unsaved learning is NEVER lost!
    pub fn switch_user_freq_dir(&mut self, profile_dir: &Path) -> std::io::Result<()> {
        let target = profile_dir.join("builtin_user_freq.json");
        if target == self.user_freq_path {
            return Ok(());
        }
        self.flush_user_freq()?;
        let (user_freq, updated_at_ms) = Self::load_user_freq_map(&target);
        let bg_target = profile_dir.join("builtin_user_bigrams.json");
        let user_bigrams = Self::load_user_bigrams_map(&bg_target);
        let evo_target = profile_dir.join("builtin_user_evolution.json");
        let evolution = crate::evolution::UserEvolutionData::load_lenient(&evo_target);
        self.user_freq = user_freq;
        self.user_freq_path = target;
        self.user_freq_updated_at_ms = updated_at_ms;
        self.dirty_freq = false;
        self.pending_freq_writes = 0;
        self.user_bigrams = user_bigrams;
        self.user_bigrams_path = bg_target;
        self.dirty_bigrams = false;
        self.async_bigrams_pending = false;
        self.async_bigrams_seq = 0;
        self.evolution = evolution;
        self.evolution_path = evo_target;
        self.dirty_evolution = false;
        self.async_evolution_pending = false;
        self.async_evolution_seq = 0;
        self.reset_volatile_evolution_session();
        self.last_committed_word.clear();
        self.recent_context.clear();
        self.editor_context.clear();
        self.last_committed_learnable = false;
        Ok(())
    }

    /// AP02 + IC07E: Replace in-memory `user_freq` cleanly from disk under `user_freq_disk_lock` while cancelling
    /// any stale queued async writes so older background snapshots can NEVER overwrite the replaced files!
    pub fn replace_user_freq_from_disk(&mut self) {
        let mut flushed = user_freq_disk_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let seq = USER_FREQ_FLUSH_GEN.fetch_add(1, Ordering::AcqRel) + 1;
        #[cfg(not(target_os = "ios"))]
        if let Some(q) = USER_FREQ_ASYNC_Q.get() {
            if let Ok(mut pending) = q.state.lock() {
                for p in [&self.user_freq_path, &self.user_bigrams_path, &self.evolution_path] {
                    if pending.get(p).map(|(g, _)| *g < seq).unwrap_or(false) {
                        pending.remove(p);
                    }
                }
            }
        }
        flushed.insert(self.user_freq_path.clone(), seq);
        flushed.insert(self.user_bigrams_path.clone(), seq);
        flushed.insert(self.evolution_path.clone(), seq);
        let (user_freq, updated_at_ms) = Self::load_user_freq_map(&self.user_freq_path);
        let user_bigrams = Self::load_user_bigrams_map(&self.user_bigrams_path);
        let evolution = crate::evolution::UserEvolutionData::load_lenient(&self.evolution_path);
        drop(flushed);
        self.user_freq = user_freq;
        self.user_freq_updated_at_ms = updated_at_ms;
        self.dirty_freq = false;
        self.pending_freq_writes = 0;
        self.user_bigrams = user_bigrams;
        self.dirty_bigrams = false;
        self.async_bigrams_pending = false;
        self.async_bigrams_seq = 0;
        self.evolution = evolution;
        self.dirty_evolution = false;
        self.async_evolution_pending = false;
        self.async_evolution_seq = 0;
        self.reset_volatile_evolution_session();
        self.last_committed_word.clear();
        self.recent_context.clear();
        self.editor_context.clear();
        self.last_committed_learnable = false;
    }

    /// IC07D + IC07E: Strictly replace in-memory `user_freq` and `user_bigrams` from disk under `user_freq_disk_lock`
    /// while cancelling previously queued async writes & advancing write generation (returning Err on unreadable,
    /// oversized, or corrupt JSON; treating missing files as empty) so same-profile rollback never leaves pulled
    /// entries in memory or gets clobbered by a queued background flush!
    pub fn replace_user_freq_from_disk_strict(&mut self) -> std::io::Result<()> {
        let mut flushed = user_freq_disk_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        // IC07E: Strictly read & validate BOTH files BEFORE advancing USER_FREQ_FLUSH_GEN or cancelling queued
        // async writes so a failed reload never silently discards in-flight local learning writes!
        let mut user_freq: HashMap<String, u32> = match std::fs::metadata(&self.user_freq_path) {
            Ok(meta) => {
                if meta.len() > MAX_USER_FREQ_FILE_BYTES {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "builtin_user_freq.json exceeds size limit",
                    ));
                }
                let raw = std::fs::read_to_string(&self.user_freq_path)?;
                serde_json::from_str(&raw).map_err(|e| {
                    std::io::Error::new(std::io::ErrorKind::InvalidData, format!("invalid user_freq JSON: {e}"))
                })?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
            Err(e) => return Err(e),
        };
        user_freq.retain(|k, v| !k.is_empty() && k.len() <= MAX_USER_FREQ_KEY_BYTES && *v > 0);
        if user_freq.len() > MAX_USER_FREQ_ENTRIES {
            let mut pairs: Vec<(String, u32)> = user_freq.into_iter().collect();
            pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            pairs.truncate(MAX_USER_FREQ_ENTRIES);
            user_freq = pairs.into_iter().collect();
        }

        let raw_bigrams: HashMap<String, u32> = match std::fs::metadata(&self.user_bigrams_path) {
            Ok(meta) => {
                if meta.len() > MAX_USER_FREQ_FILE_BYTES {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "builtin_user_bigrams.json exceeds size limit",
                    ));
                }
                let raw = std::fs::read_to_string(&self.user_bigrams_path)?;
                serde_json::from_str(&raw).map_err(|e| {
                    std::io::Error::new(std::io::ErrorKind::InvalidData, format!("invalid user_bigrams JSON: {e}"))
                })?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
            Err(e) => return Err(e),
        };
        let user_bigrams = Self::normalize_user_bigrams_map(raw_bigrams);
        let evolution = crate::evolution::UserEvolutionData::load_strict(&self.evolution_path)?;
        let updated_at_ms = std::fs::metadata(&self.user_freq_path)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);

        let seq = USER_FREQ_FLUSH_GEN.fetch_add(1, Ordering::AcqRel) + 1;
        #[cfg(not(target_os = "ios"))]
        if let Some(q) = USER_FREQ_ASYNC_Q.get() {
            if let Ok(mut pending) = q.state.lock() {
                for p in [&self.user_freq_path, &self.user_bigrams_path, &self.evolution_path] {
                    if pending.get(p).map(|(g, _)| *g < seq).unwrap_or(false) {
                        pending.remove(p);
                    }
                }
            }
        }
        flushed.insert(self.user_freq_path.clone(), seq);
        flushed.insert(self.user_bigrams_path.clone(), seq);
        flushed.insert(self.evolution_path.clone(), seq);
        drop(flushed);

        self.user_freq = user_freq;
        self.user_freq_updated_at_ms = updated_at_ms;
        self.dirty_freq = false;
        self.pending_freq_writes = 0;
        self.user_bigrams = user_bigrams;
        self.dirty_bigrams = false;
        self.async_bigrams_pending = false;
        self.async_bigrams_seq = 0;
        self.evolution = evolution;
        self.dirty_evolution = false;
        self.async_evolution_pending = false;
        self.async_evolution_seq = 0;
        self.reset_volatile_evolution_session();
        self.last_committed_word.clear();
        self.recent_context.clear();
        self.editor_context.clear();
        self.last_committed_learnable = false;
        Ok(())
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
                        // APL02: Include head content fingerprint (`# xingyu-rev:`) so same-size/same-ms overwrites invalidate!
                        let head_fp = crate::extra_dicts::file_head_fingerprint(&p);
                        sig.push_str(&format!("{id}:{}:{}:{:016x};", meta.len(), mtime, head_fp));
                    }
                }
            }
        }
        sig
    }

    /// Builds compact interned extra-dict lookup store off-lock so background installs/reloads never stall keystrokes!
    /// DICT03 + DICT04 + PERF03: Propagates real I/O read errors (never commits partial sig) and returns
    /// actual per-dict `(loaded_entries, truncated)` statistics.
    pub fn build_extra_dict_maps(
        data_dir: &Path,
        use_extended_dicts: bool,
        enabled_ids: &[String],
    ) -> std::io::Result<(
        String,
        ExtraDictStore,
        HashMap<String, (usize, bool)>,
    )> {
        let sig = Self::compute_extra_dicts_sig(data_dir, use_extended_dicts, enabled_ids);
        if !use_extended_dicts || enabled_ids.is_empty() {
            return Ok((sig, ExtraDictStore::default(), HashMap::new()));
        }
        // D04 + D04b: Intern unique words ONCE during streaming, and track exact final surviving entries
        // & cap-64 evictions independently per index!
        let mut words_arena = String::new();
        let mut word_offsets: Vec<u32> = vec![0];
        let mut word_intern: HashMap<String, u32> = HashMap::new();
        let mut by_full_py_tmp: HashMap<Box<str>, Vec<(u32, u32, usize)>> = HashMap::new();
        let mut by_joined_tmp: HashMap<Box<str>, Vec<(u32, u32, usize)>> = HashMap::new();
        let mut dict_idx_map: HashMap<String, usize> = HashMap::new();
        let mut dict_ids_order: Vec<String> = Vec::new();
        let mut entry_owners: Vec<usize> = Vec::new();
        let mut cap_evicted: Vec<bool> = Vec::new();

        fn insert_bounded_tracked(
            map: &mut HashMap<Box<str>, Vec<(u32, u32, usize)>>,
            key: String,
            wid: u32,
            wt: u32,
            eid: usize,
            cap_evicted: &mut [bool],
        ) {
            const PER_KEY_CAP: usize = 64;
            let list = if let Some(existing_list) = map.get_mut(key.as_str()) {
                existing_list
            } else {
                map.entry(key.into_boxed_str()).or_default()
            };
            if let Some(existing) = list.iter_mut().find(|(w, _, _)| *w == wid) {
                if wt > existing.1 {
                    existing.1 = wt;
                    existing.2 = eid;
                }
                return;
            }
            if list.len() < PER_KEY_CAP {
                list.push((wid, wt, eid));
            } else if let Some((min_idx, &(_, min_wt, min_eid))) = list
                .iter()
                .enumerate()
                .min_by_key(|&(_, &(_, w, _))| w)
            {
                if wt > min_wt {
                    cap_evicted[min_eid] = true;
                    list[min_idx] = (wid, wt, eid);
                } else {
                    cap_evicted[eid] = true;
                }
            } else {
                cap_evicted[eid] = true;
            }
        }

        let stream_meta = crate::extra_dicts::stream_enabled_extra_dict_entries_by_dict(
            data_dir,
            enabled_ids,
            |dict_id, py, word, wt| {
                let d_idx = if let Some(&idx) = dict_idx_map.get(dict_id) {
                    idx
                } else {
                    let idx = dict_ids_order.len();
                    dict_ids_order.push(dict_id.to_string());
                    dict_idx_map.insert(dict_id.to_string(), idx);
                    idx
                };
                let wid = if let Some(&existing_id) = word_intern.get(&word) {
                    existing_id
                } else {
                    let next_end = words_arena.len().saturating_add(word.len());
                    if next_end > u32::MAX as usize {
                        return;
                    }
                    let id = (word_offsets.len() - 1) as u32;
                    words_arena.push_str(&word);
                    word_offsets.push(words_arena.len() as u32);
                    word_intern.insert(word, id);
                    id
                };
                let eid = entry_owners.len();
                entry_owners.push(d_idx);
                cap_evicted.push(false);
                let has_space = py.contains(' ');
                let joined: String = if has_space {
                    py.split_whitespace().collect()
                } else {
                    String::new()
                };
                insert_bounded_tracked(
                    &mut by_full_py_tmp,
                    py,
                    wid,
                    wt,
                    eid,
                    &mut cap_evicted,
                );
                if has_space && !joined.is_empty() {
                    insert_bounded_tracked(
                        &mut by_joined_tmp,
                        joined,
                        wid,
                        wt,
                        eid,
                        &mut cap_evicted,
                    );
                }
            },
        )?;
        drop(word_intern);

        let word_at = |id: u32| -> &str {
            let i = id as usize;
            &words_arena[word_offsets[i] as usize..word_offsets[i + 1] as usize]
        };

        let mut survived = vec![false; entry_owners.len()];
        let mut by_full_py: HashMap<Box<str>, Box<[(u32, u32)]>> =
            HashMap::with_capacity(by_full_py_tmp.len());
        for (k, mut list) in by_full_py_tmp {
            list.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| word_at(a.0).cmp(word_at(b.0))));
            let mut stripped = Vec::with_capacity(list.len());
            for (wid, wt, eid) in list {
                survived[eid] = true;
                stripped.push((wid, wt));
            }
            by_full_py.insert(k, stripped.into_boxed_slice());
        }
        let mut by_joined: HashMap<Box<str>, Box<[(u32, u32)]>> =
            HashMap::with_capacity(by_joined_tmp.len());
        for (k, mut list) in by_joined_tmp {
            list.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| word_at(a.0).cmp(word_at(b.0))));
            let mut stripped = Vec::with_capacity(list.len());
            for (wid, wt, eid) in list {
                survived[eid] = true;
                stripped.push((wid, wt));
            }
            by_joined.insert(k, stripped.into_boxed_slice());
        }
        words_arena.shrink_to_fit();
        word_offsets.shrink_to_fit();
        by_full_py.shrink_to_fit();
        by_joined.shrink_to_fit();

        let mut retained_per_dict = vec![0usize; dict_ids_order.len()];
        let mut evicted_per_dict = vec![false; dict_ids_order.len()];
        for (eid, &owner) in entry_owners.iter().enumerate() {
            if survived[eid] {
                retained_per_dict[owner] += 1;
            }
            if cap_evicted[eid] {
                evicted_per_dict[owner] = true;
            }
        }
        let mut stats: HashMap<String, (usize, bool)> = HashMap::with_capacity(stream_meta.len());
        for (dict_id, (_tot, budget_trunc)) in stream_meta {
            let (ret, evict) = dict_idx_map
                .get(&dict_id)
                .map(|&idx| (retained_per_dict[idx], evicted_per_dict[idx]))
                .unwrap_or((0, false));
            stats.insert(dict_id, (ret, budget_trunc || evict));
        }
        Ok((
            sig,
            ExtraDictStore {
                words_arena,
                word_offsets,
                by_full_py,
                by_joined,
            },
            stats,
        ))
    }

    pub fn loaded_extra_stats(&self) -> &HashMap<String, (usize, bool)> {
        &self.loaded_extra_stats
    }

    /// LOCK01 + DICT03: Returns previous large ExtraDictStore via `mem::replace` so callers drop it OUTSIDE the core mutex!
    pub fn swap_extra_dict_maps(
        &mut self,
        sig: String,
        store: ExtraDictStore,
        stats: HashMap<String, (usize, bool)>,
    ) -> ExtraDictStore {
        self.loaded_extra_sig = sig;
        self.loaded_extra_stats = stats;
        std::mem::replace(&mut self.extra_dicts, store)
    }

    /// AP-01 + DICT02 + DICT03 + LOCK01: Releases loaded optional dictionary maps under OS memory pressure.
    /// Returns `None` when already empty (avoiding spurious revision bumps), or `Some(old_store)` to drop off-lock.
    pub fn clear_extra_dicts_memory(&mut self) -> Option<ExtraDictStore> {
        if self.extra_dicts.is_empty()
            && self.loaded_extra_stats.is_empty()
            && self.loaded_extra_sig.is_empty()
        {
            return None;
        }
        self.loaded_extra_sig.clear();
        self.loaded_extra_stats.clear();
        Some(std::mem::take(&mut self.extra_dicts))
    }

    /// EXTRA05 / DICT03 / DICT04: Loads user-enabled downloaded Wanxiang optional specialty dictionaries into
    /// BuiltinEngine overlay, skipping O(N) re-parse when `(use_extended_dicts, enabled_ids, file mtime/len)` is unchanged,
    /// and preserving previous store on I/O error!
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
        if let Ok((built_sig, store, stats)) =
            Self::build_extra_dict_maps(data_dir, use_extended_dicts, enabled_ids)
        {
            let _old = self.swap_extra_dict_maps(built_sig, store, stats);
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
        // BG02 / BG07 / D06: Never carry context or volatile evolution state across ephemeral/password-field boundaries.
        if no_learn || self.ephemeral_no_learn != no_learn {
            self.last_committed_word.clear();
            self.recent_context.clear();
            self.editor_context.clear();
            self.last_committed_learnable = false;
            self.reset_volatile_evolution_session();
        }
        self.ephemeral_no_learn = no_learn;
    }

    pub fn is_composing(&self) -> bool {
        self.accent_mode || !self.raw_buffer.is_empty()
    }

    pub fn reset_nav(&mut self) {
        self.page_no = 0;
        self.highlighted_index = 0;
    }

    pub fn toggle_chaifen(&mut self) -> bool {
        self.chaifen_on = !self.chaifen_on;
        self.chaifen_on
    }

    pub(crate) fn top_single_chars_for_syllable(&self, syl: &str, max_chars: usize) -> Vec<String> {
        let lex = lexicon();
        let mut out = Vec::new();
        if let Some(list) = lex.by_full_py.get(syl) {
            for (t, _) in list {
                if t.chars().count() == 1 {
                    let s = (*t).to_string();
                    if !out.contains(&s) {
                        out.push(s);
                        if out.len() >= max_chars {
                            break;
                        }
                    }
                }
            }
        }
        out
    }

    pub(crate) fn user_freq_for(&self, word: &str) -> u32 {
        self.user_freq.get(word).copied().unwrap_or(0)
    }

    pub(crate) fn export_user_freq_and_bigrams(
        &self,
    ) -> (std::collections::BTreeMap<String, u32>, std::collections::BTreeMap<String, u32>) {
        let freq = self
            .user_freq
            .iter()
            .map(|(k, &v)| (k.clone(), v))
            .collect();
        let bigrams = self
            .user_bigrams
            .iter()
            .map(|(k, &v)| (k.clone(), v))
            .collect();
        (freq, bigrams)
    }

    pub(crate) fn merge_user_freq_and_bigrams(
        &mut self,
        freq: &std::collections::BTreeMap<String, u32>,
        bigrams: &std::collections::BTreeMap<String, u32>,
    ) -> (usize, usize) {
        let mut freq_added = 0usize;
        for (k, &v) in freq {
            if k.is_empty() || k.len() > MAX_USER_FREQ_KEY_BYTES || v == 0 {
                continue;
            }
            let cur = self.user_freq.entry(k.clone()).or_insert(0);
            let next = (*cur).max(v).min(50_000);
            if next != *cur {
                *cur = next;
                freq_added += 1;
            }
        }
        if self.user_freq.len() > MAX_USER_FREQ_ENTRIES {
            let mut pairs: Vec<(String, u32)> = self.user_freq.drain().collect();
            pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            pairs.truncate(MAX_USER_FREQ_ENTRIES);
            self.user_freq = pairs.into_iter().collect();
        }
        if freq_added > 0 {
            self.dirty_freq = true;
            self.user_freq_updated_at_ms = self
                .user_freq_updated_at_ms
                .max(chrono::Utc::now().timestamp_millis());
        }
        let mut bg_added = 0usize;
        let incoming_bg = Self::normalize_user_bigrams_map(
            bigrams.iter().map(|(k, &v)| (k.clone(), v)).collect(),
        );
        for (k, v) in incoming_bg {
            let cur = self.user_bigrams.entry(k).or_insert(0);
            let next = (*cur).max(v).min(50_000);
            if next != *cur {
                *cur = next;
                bg_added += 1;
            }
        }
        if self.user_bigrams.len() > MAX_USER_BIGRAM_ENTRIES {
            let mut pairs: Vec<(String, u32)> = self.user_bigrams.drain().collect();
            pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            pairs.truncate(MAX_USER_BIGRAM_ENTRIES);
            self.user_bigrams = pairs.into_iter().collect();
        }
        if bg_added > 0 {
            self.dirty_bigrams = true;
            self.async_bigrams_pending = true;
            self.async_bigrams_seq = 0;
        }
        (freq_added, bg_added)
    }

    pub fn is_chaifen_on(&self) -> bool {
        self.chaifen_on
    }

    pub fn apply_settings(&mut self, settings: &XingYuSettings, preserved_ascii: Option<bool>) {
        let prev_ja = self.is_ja_mode;
        self.is_ascii_punct = settings.input.ascii_punct_default;
        self.is_full_shape = settings.input.full_shape_default;
        self.is_traditional = settings.input.schema_id == "wanxiang_pro_tw";
        self.is_ja_mode = settings.input.schema_id == "jaroomaji";
        self.chaifen_on = settings.input.chaifen_default_on;
        if self.is_ja_mode != prev_ja {
            self.last_committed_word.clear();
            self.recent_context.clear();
            self.editor_context.clear();
            self.last_committed_learnable = false;
            self.reset_volatile_evolution_session();
        }
        if !settings.input.learn_freq || !settings.input.learn_new_word {
            self.last_committed_learnable = false;
        }
        if let Some(a) = preserved_ascii {
            self.is_ascii_mode = a;
        } else {
            self.is_ascii_mode = !settings.input.initial_chinese;
        }
        if self.is_ascii_mode {
            self.clear();
        } else if !self.accent_mode
            && !self.raw_buffer.is_empty()
            && self.raw_is_t9 != self.is_t9_active(settings)
        {
            // T905 / T907: Only clear composition when actual layout/mode mismatches (not while accent picker pauses T9)
            self.clear();
        }
    }

    /// AND03/BAR02/KB05/KB09/PR01/T907/BG07/JA06: Delta-apply changed settings while preserving live runtime
    /// CN/EN/JA/TW/punct/shape state when unrelated settings are updated!
    pub fn apply_settings_delta(&mut self, prev: &XingYuSettings, next: &XingYuSettings) {
        if prev.input.ascii_punct_default != next.input.ascii_punct_default {
            self.is_ascii_punct = next.input.ascii_punct_default;
        }
        if prev.input.full_shape_default != next.input.full_shape_default {
            self.is_full_shape = next.input.full_shape_default;
        }
        if prev.input.chaifen_default_on != next.input.chaifen_default_on {
            self.chaifen_on = next.input.chaifen_default_on;
        }
        if prev.input.schema_id != next.input.schema_id {
            let prev_ja = self.is_ja_mode;
            self.is_traditional = next.input.schema_id == "wanxiang_pro_tw";
            self.is_ja_mode = next.input.schema_id == "jaroomaji";
            if self.is_ja_mode != prev_ja {
                self.last_committed_word.clear();
                self.recent_context.clear();
        self.editor_context.clear();
                self.last_committed_learnable = false;
            }
        }
        if prev.input.initial_chinese != next.input.initial_chinese {
            self.is_ascii_mode = !next.input.initial_chinese;
            if self.is_ascii_mode {
                self.clear();
            }
        }
        // BG07: If learning settings changed, revoke prior word's bigram learning eligibility immediately.
        if prev.input.learn_freq != next.input.learn_freq
            || prev.input.learn_new_word != next.input.learn_new_word
        {
            self.last_committed_learnable = false;
        }
        // T907: Distinguish actual mobile_layout change from temporary accent-picker pause (`accent_mode == true`).
        let layout_changed = (prev.input.mobile_layout == "t9") != (next.input.mobile_layout == "t9");
        if layout_changed {
            if !self.raw_buffer.is_empty() {
                self.clear();
            }
        } else if !self.accent_mode
            && !self.raw_buffer.is_empty()
            && self.raw_is_t9 != self.is_t9_active(next)
        {
            self.clear();
        }
    }

    pub fn is_t9_active(&self, settings: &XingYuSettings) -> bool {
        settings.input.mobile_layout == "t9"
            && !self.is_ascii_mode
            && !self.is_ja_mode
            && !self.accent_mode
    }

    pub fn reset_prediction_context(&mut self) -> bool {
        self.last_committed_learnable = false;
        self.reset_volatile_evolution_session();
        if self.last_committed_word.is_empty() && self.recent_context.is_empty() && self.editor_context.is_empty() {
            return false;
        }
        self.last_committed_word.clear();
        self.recent_context.clear();
        self.editor_context.clear();
        true
    }

    /// Read-only mobile editor context sync (`textBeforeCursor`) for contextual multi-word predictions
    /// (e.g. `三区11号楼二` -> `楼 / 单元 / 号 / 层 / 室 / 会议室`). NEVER writes to user_freq/user_bigrams!
    pub fn set_editor_context(&mut self, text_before: &str) -> bool {
        let mut next_ctx = String::new();
        if !self.ephemeral_no_learn && !self.is_ascii_mode && !self.accent_mode {
            let trimmed = text_before.trim_end_matches('\u{200B}');
            let has_secret_or_url = trimmed.contains("://")
                || trimmed.to_ascii_lowercase().contains("token=")
                || trimmed.to_ascii_lowercase().contains("password=");
            if !trimmed.is_empty()
                && !has_secret_or_url
                && !trimmed.chars().last().is_some_and(|c| {
                    c.is_whitespace()
                        || matches!(
                            c,
                            '。' | '！' | '？' | '.' | '!' | '?' | '；' | ';' | '，' | ',' | '：' | ':' | '\n' | '\r'
                        )
                })
            {
                let clause = trimmed
                    .rsplit(|c: char| {
                        matches!(
                            c,
                            '\n' | '\r' | '。' | '！' | '？' | '.' | '!' | '?' | '；' | ';' | '，' | ',' | '：' | ':' | '（' | '）' | '(' | ')' | '【' | '】' | '[' | ']' | '「' | '」' | '“' | '”' | '"'
                        )
                    })
                    .next()
                    .unwrap_or("")
                    .trim();
                let clause_lower = clause.to_ascii_lowercase();
                if !clause.is_empty()
                    && !crate::is_active_url_email_or_ident(&clause_lower, self.is_ja_mode)
                {
                    let total_chars = clause.chars().count();
                    next_ctx = if total_chars > 24 {
                        clause.chars().skip(total_chars - 24).collect()
                    } else {
                        clause.to_string()
                    };
                }
            }
        }
        if next_ctx == self.editor_context {
            return false;
        }
        // Only invalidate bigram learning chain if editor text diverged from our own committed suffix
        if next_ctx.is_empty() || !next_ctx.ends_with(self.last_committed_word.as_str()) {
            self.last_committed_word.clear();
            self.recent_context.clear();
        self.editor_context.clear();
            self.last_committed_learnable = false;
        }
        self.editor_context = next_ctx;
        true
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

    pub fn set_continuous_candidates(&mut self, enabled: bool) {
        self.continuous_candidates = enabled;
        if enabled {
            self.page_no = 0;
        }
    }

    pub fn continuous_candidates(&self) -> bool {
        self.continuous_candidates
    }

    pub fn has_prediction_context(&self) -> bool {
        !self.last_committed_word.is_empty() || !self.recent_context.is_empty() || !self.editor_context.is_empty()
    }

    pub fn select_schema(&mut self, schema_id: &str) {
        let prev_ja = self.is_ja_mode;
        // TW02 + PR01: Reset mutually exclusive language flags cleanly on schema change & drop cross-language context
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
        if self.is_ja_mode != prev_ja {
            self.last_committed_word.clear();
            self.recent_context.clear();
            self.editor_context.clear();
            self.last_committed_learnable = false;
            self.reset_volatile_evolution_session();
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
        self.raw_is_t9 = false;
        self.page_no = 0;
        self.highlighted_index = 0;
        self.partial_syls.clear();
        self.partial_text.clear();
        self.exit_accent_mode();
    }

    fn record_freq_delta(&mut self, word: &str, delta: u32, learn_freq: bool) {
        if !learn_freq || self.ephemeral_no_learn || word.is_empty() || word.len() > MAX_USER_FREQ_KEY_BYTES || delta == 0 {
            return;
        }
        // A10: Canonicalize Chinese keys via Simplified lookup so Taiwan Traditional commits learn and boost Viterbi DP!
        let key = if self.is_ja_mode {
            word.to_string()
        } else {
            to_simplified_lookup_key(word)
        };
        if key.is_empty() || key.len() > MAX_USER_FREQ_KEY_BYTES {
            return;
        }
        let count = self.user_freq.entry(key.clone()).or_insert(0);
        *count = count.saturating_add(delta).min(50_000);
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
        let day = crate::evolution::today_epoch_day();
        if crate::evolution::is_safe_cjk_word(&key) {
            self.evolution.record_word_day(&key, day);
            if !self.is_ja_mode && !self.active_app_key.is_empty() {
                let app = self.active_app_key.clone();
                let _ = self.evolution.record_app_word(&app, &key);
            }
            self.dirty_evolution = true;
            self.async_evolution_pending = true;
            self.async_evolution_seq = 0;
        }
        self.dirty_freq = true;
        self.user_freq_updated_at_ms = chrono::Utc::now().timestamp_millis();
        self.pending_freq_writes = self.pending_freq_writes.saturating_add(1);
    }

    fn record_freq(&mut self, word: &str, learn_freq: bool) {
        self.record_freq_delta(word, 1, learn_freq);
    }

    fn maybe_enqueue_async_flush(&mut self) {
        // DATA01 + AND-P0-02 + BG03 + BG06: Coalesced non-blocking background flush every 8 commits
        // AFTER user_freq, user_bigrams, and user_evolution for the current commit have been updated!
        #[cfg(not(target_os = "ios"))]
        if self.pending_freq_writes >= 8 {
            if let Ok(bytes) = serde_json::to_vec(&self.user_freq) {
                let _ = enqueue_async_user_freq_flush(self.user_freq_path.clone(), bytes);
                self.pending_freq_writes = 0;
            }
            if self.dirty_bigrams && self.async_bigrams_pending {
                if let Ok(bg_bytes) = serde_json::to_vec(&self.user_bigrams) {
                    let seq = enqueue_async_user_freq_flush(self.user_bigrams_path.clone(), bg_bytes);
                    self.async_bigrams_seq = seq;
                    self.async_bigrams_pending = false;
                }
            }
            if self.dirty_evolution && self.async_evolution_pending {
                if let Ok(evo_bytes) = self.evolution.to_bounded_json_vec() {
                    let seq = enqueue_async_user_freq_flush(self.evolution_path.clone(), evo_bytes);
                    self.async_evolution_seq = seq;
                    self.async_evolution_pending = false;
                }
            }
        }
    }

    fn record_bigram(&mut self, prev: &str, next: &str, learn_freq: bool, learn_new_word: bool) {
        if !learn_freq
            || !learn_new_word
            || self.ephemeral_no_learn
            || prev.is_empty()
            || next.is_empty()
            || prev.len() > MAX_USER_FREQ_KEY_BYTES
            || next.len() > MAX_USER_FREQ_KEY_BYTES
            || next.chars().all(|c| c.is_ascii_punctuation() || c.is_whitespace())
        {
            return;
        }
        let lang = if self.is_ja_mode { "ja" } else { "cn" };
        // PR02: Canonicalize Chinese bigrams to Simplified lookup keys so Traditional & Simplified share learning seamlessly.
        let key = if self.is_ja_mode {
            format!("{lang}\t{prev}\t{next}")
        } else {
            format!(
                "{lang}\t{}\t{}",
                to_simplified_lookup_key(prev),
                to_simplified_lookup_key(next)
            )
        };
        let count = self.user_bigrams.entry(key).or_insert(0);
        *count = count.saturating_add(1);
        while self.user_bigrams.len() > MAX_USER_BIGRAM_ENTRIES {
            if let Some(min_k) = self
                .user_bigrams
                .iter()
                .min_by_key(|(_, v)| *v)
                .map(|(k, _)| k.clone())
            {
                self.user_bigrams.remove(&min_k);
            } else {
                break;
            }
        }
        self.dirty_bigrams = true;
        self.async_bigrams_pending = true;
        self.async_bigrams_seq = 0;
    }

    /// Systemic Chinese numeral transition grammar: boosts valid descending Chinese number chains
    /// (e.g. `三百`+`二十`, `三百`+`七十`, `三百`+`九十`, `两千`+`五百`, `一千`+`零八十`, `二十`+`五`)
    /// so compound numbers beat homophones (`而是`/`其实`/`就是`/`以前`) inside Viterbi sentences while
    /// keeping standalone `而是`/`其实`/`就是`/`以前` completely untouched!
    fn chinese_numeral_bigram_bonus(prev: &str, next: &str) -> i64 {
        let is_num_char = |c: char| {
            matches!(
                c,
                '零' | '〇' | '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九'
                    | '十' | '百' | '千' | '万' | '亿'
            )
        };
        let is_digit = |c: char| {
            matches!(c, '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九')
        };
        // Fraction / ordinal / half-hour contextual grammar (`千分之五`, `百分之十`, `三点半`, `第一`)
        if (prev.ends_with("分之") || prev == "第") && next.chars().all(is_num_char) {
            return 640;
        }
        if next == "半" && prev.ends_with('点') {
            return 620;
        }
        if prev.chars().all(is_num_char) {
            // Numeral followed by common Chinese unit / classifier (`七十三公里`, `九十六个`, `两百五十兆`, `二单元`, `十一号楼`, `三区`, `八十六室`, `一万七千五百八十九份`)
            if matches!(
                next,
                "个" | "条" | "元" | "块" | "公里" | "米" | "斤" | "岁" | "年" | "月" | "日"
                    | "号" | "号楼" | "楼" | "单元" | "层" | "室" | "点" | "点半" | "分" | "秒"
                    | "倍" | "折" | "兆" | "名" | "位" | "台" | "次" | "步" | "页" | "行" | "字"
                    | "区" | "栋" | "座" | "期" | "版" | "级" | "种" | "套" | "份" | "组" | "轮"
                    | "项" | "周" | "天" | "小时" | "分钟" | "万" | "亿"
            ) {
                return 780;
            }
        }
        if !prev.chars().all(is_num_char) || !next.chars().all(is_num_char) {
            return 0;
        }
        let Some(p_last) = prev.chars().last() else {
            return 0;
        };
        let Some(n_first) = next.chars().next() else {
            return 0;
        };
        let n_has_scale = |s: char| next.chars().any(|c| c == s);
        let valid = match p_last {
            '亿' => n_has_scale('万') || n_has_scale('千') || n_has_scale('百') || n_has_scale('十') || n_first == '零' || is_digit(n_first),
            '万' => n_has_scale('千') || n_has_scale('百') || n_has_scale('十') || n_first == '零' || is_digit(n_first),
            '千' => n_has_scale('百') || n_has_scale('十') || n_first == '零' || is_digit(n_first),
            '百' => n_has_scale('十') || n_first == '零' || is_digit(n_first),
            '十' => is_digit(n_first) && next.chars().count() == 1,
            '零' => is_digit(n_first) || n_has_scale('十') || n_has_scale('百') || n_has_scale('千'),
            c if is_digit(c) => n_first == '零' && prev.chars().count() == 1,
            _ => false,
        };
        if valid { 860 } else { 0 }
    }

    /// Single-character unit classifiers injected ONLY when a DP predecessor ends with a Chinese numeral,
    /// ensuring `八十六室` / `一万五千兆` / `一万七千五百八十九份` beat `是` / `找` / `分` even when the
    /// unit char ranks outside top-6 standalone frequency!
    fn numeral_unit_candidate(syl: &str) -> Option<(&'static str, u32)> {
        match syl {
            "shi" => Some(("室", 280_000)),
            "zhao" => Some(("兆", 280_000)),
            "fen" => Some(("份", 480_000)),
            "miao" => Some(("秒", 240_000)),
            "ceng" => Some(("层", 180_000)),
            "dong" => Some(("栋", 160_000)),
            "hao" => Some(("号", 240_000)),
            "lou" => Some(("楼", 200_000)),
            "tai" => Some(("台", 200_000)),
            "zuo" => Some(("座", 160_000)),
            _ => None,
        }
    }

    /// Inject exact Chinese numeral 2-syllable words whose homophones (`而是`/`其实`/`就是`/`以前`)
    /// otherwise occupy top-3 in `lex.by_full_py`, so Viterbi DP always explores compound numeral paths!
    fn numeral_span_candidate(key: &str) -> Option<(&'static str, u32)> {
        match key {
            "er ling" => Some(("二零", 16000)),
            "yi ling" => Some(("一零", 12000)),
            "er shi" => Some(("二十", 52843)),
            "san shi" => Some(("三十", 18000)),
            "si shi" => Some(("四十", 16000)),
            "wu shi" => Some(("五十", 16023)),
            "liu shi" => Some(("六十", 16000)),
            "qi shi" => Some(("七十", 16000)),
            "ba shi" => Some(("八十", 16000)),
            "jiu shi" => Some(("九十", 16000)),
            "yi shi" => Some(("一十", 12000)),
            "yi bai" => Some(("一百", 18000)),
            "er bai" => Some(("二百", 16000)),
            "liang bai" => Some(("两百", 18000)),
            "san bai" => Some(("三百", 18000)),
            "si bai" => Some(("四百", 16000)),
            "wu bai" => Some(("五百", 16000)),
            "liu bai" => Some(("六百", 16000)),
            "qi bai" => Some(("七百", 14000)),
            "ba bai" => Some(("八百", 16000)),
            "jiu bai" => Some(("九百", 14000)),
            "yi qian" => Some(("一千", 18000)),
            "er qian" => Some(("二千", 14000)),
            "liang qian" => Some(("两千", 18000)),
            "san qian" => Some(("三千", 16000)),
            "si qian" => Some(("四千", 14000)),
            "wu qian" => Some(("五千", 16000)),
            "liu qian" => Some(("六千", 14000)),
            "qi qian" => Some(("七千", 14000)),
            "ba qian" => Some(("八千", 16000)),
            "jiu qian" => Some(("九千", 14000)),
            "yi wan" => Some(("一万", 18000)),
            "liang wan" => Some(("两万", 18000)),
            _ => None,
        }
    }

    /// Parse any syntactically valid multi-syllable Chinese compound numeral (`>= 3` syllables, e.g.
    /// `三百二十`, `三百七十五`, `一千零八十`, `两万五千三百`, `二十五`, `九十九`) directly from syllables.
    fn try_compose_chinese_numeral(syllables: &[String]) -> Option<String> {
        if syllables.len() < 3 || syllables.len() > 14 {
            return None;
        }
        let mut out = String::with_capacity(syllables.len() * 3);
        // Scale hierarchy inside a 4-digit section: 万/亿 reset section scale
        // scale rank: 千=3, 百=2, 十=1; None=initial
        let mut sec_scale: u8 = 4;
        let mut expect_digit = true;
        let mut has_scale = false;
        let mut prev_was_zero = false;
        let mut used_wan = false;
        let mut used_yi = false;

        for (idx, syl) in syllables.iter().enumerate() {
            let s = syl.as_str();
            if s == "yi" && !expect_digit && !used_yi && !prev_was_zero {
                out.push('亿');
                used_yi = true;
                used_wan = false;
                sec_scale = 4;
                expect_digit = true;
                has_scale = true;
                prev_was_zero = false;
                continue;
            }
            let digit_ch: Option<char> = match s {
                "yi" => Some('一'),
                "er" => Some('二'),
                "liang" => Some('两'),
                "san" => Some('三'),
                "si" => Some('四'),
                "wu" => Some('五'),
                "liu" => Some('六'),
                "qi" => Some('七'),
                "ba" => Some('八'),
                "jiu" => Some('九'),
                _ => None,
            };
            if let Some(d) = digit_ch {
                if !expect_digit {
                    return None;
                }
                // Disallow `两` at ones place (e.g. `二十两` is not standard; `两百`/`两千`/`两万` are!)
                if d == '两' && idx + 1 == syllables.len() {
                    return None;
                }
                out.push(d);
                expect_digit = false;
                prev_was_zero = false;
                continue;
            }
            if s == "ling" {
                if !has_scale || prev_was_zero || idx + 1 >= syllables.len() {
                    return None;
                }
                out.push('零');
                expect_digit = true;
                prev_was_zero = true;
                continue;
            }
            match s {
                "shi" => {
                    if sec_scale <= 1 || prev_was_zero {
                        return None;
                    }
                    // Allow leading `十` (`十五`) or `digit + 十` (`二十`, `三百二十`)
                    if expect_digit && idx > 0 {
                        return None;
                    }
                    out.push('十');
                    sec_scale = 1;
                    expect_digit = true;
                    has_scale = true;
                    prev_was_zero = false;
                }
                "bai" => {
                    if expect_digit || sec_scale <= 2 {
                        return None;
                    }
                    out.push('百');
                    sec_scale = 2;
                    expect_digit = true;
                    has_scale = true;
                    prev_was_zero = false;
                }
                "qian" => {
                    if expect_digit || sec_scale <= 3 {
                        return None;
                    }
                    out.push('千');
                    sec_scale = 3;
                    expect_digit = true;
                    has_scale = true;
                    prev_was_zero = false;
                }
                "wan" => {
                    if used_wan || (expect_digit && !has_scale) || prev_was_zero {
                        return None;
                    }
                    out.push('万');
                    used_wan = true;
                    sec_scale = 4;
                    expect_digit = true;
                    has_scale = true;
                    prev_was_zero = false;
                }
                _ => return None,
            }
        }
        if has_scale && !prev_was_zero {
            Some(out)
        } else {
            None
        }
    }

    fn bigram_bonus_with_ctx(&self, prev_ctx: &str, prev_last: &str, next: &str) -> i64 {
        if prev_last.is_empty() || next.is_empty() {
            return 0;
        }
        let mut bonus = Self::chinese_numeral_bigram_bonus(prev_last, next);
        if let Some(lm) = crate::lm_store::LmStore::global() {
            let oct_prev = if prev_ctx.len() > prev_last.len() { prev_ctx } else { prev_last };
            let oct = lm.octagram_transition_bonus(oct_prev, next);
            if oct > 0.0 {
                bonus += (oct * 100.0) as i64;
            }
        }
        if let Some(list) = builtin_bigrams_cn().get(prev_last) {
            if let Some(pos) = list.iter().position(|&w| w == next) {
                bonus += 260 - (pos as i64 * 12).min(100);
            }
        }
        if !self.user_bigrams.is_empty() {
            let mut key = String::with_capacity(3 + prev_last.len() + 1 + next.len());
            key.push_str("cn\t");
            key.push_str(prev_last);
            key.push('\t');
            key.push_str(next);
            let mut cnt = self.user_bigrams.get(&key).copied().unwrap_or(0);
            if cnt == 0 && self.is_traditional {
                let tw_key = format!("cn\t{}\t{}", convert_s2tw(prev_last), convert_s2tw(next));
                cnt = self.user_bigrams.get(&tw_key).copied().unwrap_or(0);
            }
            if cnt > 0 {
                bonus += 220 + (((cnt as f64 + 1.0).ln() * 85.0) as i64).min(380);
            }
        }
        bonus
    }

    pub fn recent_context_tail(&self, max_chars: usize) -> Option<String> {
        if self.ephemeral_no_learn {
            return None;
        }
        let src = if !self.recent_context.is_empty() {
            self.recent_context.as_str()
        } else {
            self.last_committed_word.as_str()
        };
        if src.is_empty() {
            return None;
        }
        let total = src.chars().count();
        let tail: String = if total > max_chars {
            src.chars().skip(total - max_chars).collect()
        } else {
            src.to_string()
        };
        Some(tail)
    }

    pub fn record_external_commit(&mut self, word: &str, learn_freq: bool, learn_new_word: bool) {
        self.record_external_commit_inner(word, learn_freq, learn_new_word, true);
    }

    fn record_external_commit_inner(
        &mut self,
        word: &str,
        learn_freq: bool,
        learn_new_word: bool,
        flush_now: bool,
    ) {
        // BG02 / BG07: Never record or retain commit context during ephemeral/password-field sessions,
        // and only allow bigram learning when BOTH previous and current words were committed with learning enabled!
        if self.ephemeral_no_learn
            || word.is_empty()
            || word.chars().all(|c| c.is_ascii_punctuation() || c.is_whitespace())
            || crate::is_active_url_email_or_ident(&word.to_ascii_lowercase(), self.is_ja_mode)
        {
            self.last_committed_word.clear();
            self.recent_context.clear();
            self.editor_context.clear();
            self.last_committed_learnable = false;
            self.reset_volatile_evolution_session();
            return;
        }
        let curr_learnable = learn_freq && learn_new_word && !self.ephemeral_no_learn;
        self.record_freq(word, learn_freq);
        if self.last_committed_learnable && !self.last_committed_word.is_empty() {
            let prev = self.last_committed_word.clone();
            self.record_bigram(&prev, word, learn_freq, learn_new_word);
        }
        if flush_now {
            self.maybe_enqueue_async_flush();
        }
        if word.len() <= MAX_USER_FREQ_KEY_BYTES {
            self.last_committed_word = word.to_string();
            self.last_committed_learnable = curr_learnable;
            self.editor_context.clear();
            self.recent_context.push_str(word);
            let total_chars = self.recent_context.chars().count();
            if total_chars > 32 {
                self.recent_context = self.recent_context.chars().skip(total_chars - 32).collect();
            }
        } else {
            self.last_committed_word.clear();
            self.recent_context.clear();
        self.editor_context.clear();
            self.last_committed_learnable = false;
        }
    }

    pub fn commit_predicted_word(&mut self, word: &str, learn_freq: bool, learn_new_word: bool) -> String {
        let trimmed = word.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        self.record_external_commit(trimmed, learn_freq, learn_new_word);
        trimmed.to_string()
    }

    #[inline]
    fn is_cjk_ideograph(c: char) -> bool {
        matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
    }

    #[inline]
    fn extract_trad_continuation_text(
        prev_t: &str,
        prev_t_len: usize,
        combined_t: &str,
        fallback: &str,
    ) -> String {
        if let Some(rest) = combined_t.strip_prefix(prev_t) {
            if !rest.is_empty() {
                return rest.to_string();
            }
        }
        let tail: String = combined_t.chars().skip(prev_t_len).collect();
        if !tail.is_empty() {
            tail
        } else {
            fallback.to_string()
        }
    }

    /// Context-aware structural Chinese phrase/word predictions inspecting the FULL preceding clause
    /// (e.g. `三区11号楼二` -> `楼 / 单元 / 号 / 层 / 室 / 会议室 / 栋 / 座`, `三区11` -> `号楼 / 栋 / 单元 / 号`,
    /// `明天下午三` -> `点 / 点半 / 时`, `星期三` -> `上午 / 下午 / 晚上 / 见`), matching native iOS UX!
    fn contextual_clause_predictions(ctx: &str) -> &'static [&'static str] {
        let Some(last_ch) = ctx.chars().last() else {
            return &[];
        };
        let is_cn_num = matches!(
            last_ch,
            '零' | '〇' | '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十'
        );
        let is_ascii_digit = last_ch.is_ascii_digit();
        if !is_cn_num && !is_ascii_digit {
            // Check high-value building/address/conversation multi-char anchors directly at end
            if ctx.ends_with("号楼") || ctx.ends_with("栋") || ctx.ends_with("座") {
                return &["一", "二", "三", "单元", "东", "西", "门", "会议室"];
            }
            if ctx.ends_with("单元") {
                return &["楼", "门", "一", "二", "三", "层", "室", "号"];
            }
            if ctx.ends_with("小区") || ctx.ends_with("区") {
                return &["里", "门", "东", "西", "南", "北", "一", "二", "三"];
            }
            if ctx.ends_with("会议") {
                return &["室", "时间", "纪要", "内容", "安排", "上", "中"];
            }
            return &[];
        }

        // Strip trailing numeral run to inspect the domain anchor immediately preceding the number
        let prefix = ctx.trim_end_matches(|c: char| {
            c.is_ascii_digit()
                || matches!(
                    c,
                    '零' | '〇' | '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十' | '百' | '千' | '万'
                )
        });

        // 1. Building / Address / Room context (`三区11号楼二` -> `楼 单元 号 层 室 会议室 栋 座`)
        if prefix.ends_with("号楼") || prefix.ends_with("栋") || prefix.ends_with("座") || prefix.ends_with("幢") {
            return &["楼", "单元", "号", "层", "室", "会议室", "栋", "座"];
        }
        if prefix.ends_with("单元") {
            return &["楼", "层", "室", "号", "户", "门"];
        }
        if prefix.ends_with("楼") || prefix.ends_with("层") {
            return &["楼", "单元", "号", "层", "会议室", "室", "门", "东", "西"];
        }
        if prefix.ends_with("区") || prefix.ends_with("小区") || prefix.ends_with("院") || prefix.ends_with("弄") || prefix.ends_with("巷") {
            return &["号楼", "栋", "单元", "号", "座", "楼", "层", "室"];
        }
        if prefix.contains("号楼") || prefix.contains("小区") || prefix.contains("单元") || prefix.contains("栋") || prefix.contains("楼") {
            return &["楼", "单元", "号", "层", "室", "会议室", "栋", "座"];
        }

        // 2. Date / Time context (`星期三`, `2026年12`, `明天下午3`)
        if prefix.ends_with("星期") || prefix.ends_with("周") || prefix.ends_with("礼拜") {
            return &["上午", "下午", "晚上", "见", "去", "有", "的", "一"];
        }
        if prefix.ends_with("年") {
            return &["月", "底", "初", "度", "前", "后"];
        }
        if prefix.ends_with("月") {
            return &["号", "日", "份", "底", "初", "见"];
        }
        if prefix.ends_with("点") {
            return &["分", "半", "钟", "左右", "多", "见"];
        }
        if prefix.contains("上午")
            || prefix.contains("下午")
            || prefix.contains("晚上")
            || prefix.contains("早上")
            || prefix.contains("明天")
            || prefix.contains("今天")
            || prefix.contains("昨天")
        {
            return &["点", "点半", "号", "月", "分", "天", "小时", "分钟"];
        }

        // 3. Money / Price / Quantity context
        if prefix.contains("块")
            || prefix.contains("元")
            || prefix.contains("买")
            || prefix.contains("花")
            || prefix.contains("价")
            || prefix.contains("费")
            || prefix.contains("预算")
            || prefix.contains('¥')
            || prefix.contains('￥')
        {
            return &["块", "元", "万", "千", "百", "多", "左右", "个"];
        }

        // 4. General numeral continuation (words & single chars)
        if is_ascii_digit {
            &["号", "楼", "个", "点", "月", "年", "天", "元", "块", "次", "层", "单元"]
        } else {
            &["个", "下", "次", "点", "天", "号", "楼", "层", "年", "月", "块", "种"]
        }
    }

    pub fn is_valid_starter_prediction(&self, settings: &XingYuSettings, word: &str) -> bool {
        if !settings.input.next_word_prediction
            || self.is_ascii_mode
            || self.accent_mode
            || !self.raw_buffer.is_empty()
        {
            return false;
        }
        if self.is_ja_mode {
            matches!(word, "私" | "今" | "は" | "い" | "あ" | "お" | "の" | "で")
        } else if self.is_traditional {
            matches!(
                word,
                "我" | "你" | "那" | "這" | "小" | "不" | "是" | "好" | "但" | "現" | "在" | "有" | "一" | "個" | "他" | "她"
            )
        } else {
            matches!(
                word,
                "我" | "你" | "那" | "这" | "小" | "不" | "是" | "好" | "但" | "现" | "在" | "有" | "一" | "个" | "他" | "她"
            )
        }
    }

    pub fn next_word_predictions(&self, settings: &XingYuSettings) -> Vec<String> {
        let active_ctx = if !self.editor_context.is_empty() {
            self.editor_context.as_str()
        } else if !self.recent_context.is_empty() {
            self.recent_context.as_str()
        } else {
            self.last_committed_word.as_str()
        };
        if !settings.input.next_word_prediction
            || self.ephemeral_no_learn
            || self.is_ascii_mode
            || self.accent_mode
            || !self.raw_buffer.is_empty()
            || active_ctx.is_empty()
        {
            return Vec::new();
        }
        let prev = if !self.last_committed_word.is_empty() {
            self.last_committed_word.as_str()
        } else {
            active_ctx
        };
        let is_trad = self.is_traditional && !self.is_ja_mode;
        let ctx_simp_owned = if is_trad {
            Some(to_simplified_lookup_key(active_ctx))
        } else {
            None
        };
        let lookup_ctx = ctx_simp_owned.as_deref().unwrap_or(active_ctx);
        let prev_simp_owned = if is_trad {
            Some(to_simplified_lookup_key(prev))
        } else {
            None
        };
        let lookup_prev = prev_simp_owned.as_deref().unwrap_or(prev);
        // Keep trailing 4-char window for accurate Traditional compound context conversion
        let ctx_tail_chars = lookup_ctx.chars().count();
        let ctx_tail: String = if ctx_tail_chars > 4 {
            lookup_ctx.chars().skip(ctx_tail_chars - 4).collect()
        } else {
            lookup_ctx.to_string()
        };
        let prev_t = if is_trad {
            convert_s2tw(&ctx_tail)
        } else {
            String::new()
        };
        let prev_t_len = prev_t.chars().count();
        let lang = if self.is_ja_mode { "ja" } else { "cn" };
        let max_preds: usize = if self.is_ja_mode { 8 } else { 12 };
        let mut out: Vec<String> = Vec::with_capacity(max_preds);
        let mut seen: HashSet<String> = HashSet::with_capacity(max_preds + 4);
        let is_ja = self.is_ja_mode;
        let push_pred = |out: &mut Vec<String>, seen: &mut HashSet<String>, raw: &str| -> bool {
            if raw.is_empty() || out.len() >= max_preds {
                return false;
            }
            if !is_ja {
                // Post-input contextual Chinese predictions allow BOTH single chars AND natural CJK phrases (1..=4 chars);
                // zero-input starter predictions remain strictly single characters on the client!
                let cnt = raw.chars().count();
                if cnt == 0 || cnt > 4 || !raw.chars().all(Self::is_cjk_ideograph) {
                    return false;
                }
                let text = if is_trad {
                    // PR02 + L01: Convert FULL `ctx_tail + raw` phrase before extracting continuation text
                    // so multi-char & single-char Traditional orthography (`所以+干脆 -> 乾脆`, `头+发 -> 髮`,
                    // `号楼二+单元 -> 單元`, `号楼二+会议室 -> 會議室`) stays 100% accurate!
                    let combined_s = format!("{ctx_tail}{raw}");
                    let combined_t = convert_s2tw(&combined_s);
                    let fallback = convert_s2tw(raw);
                    Self::extract_trad_continuation_text(
                        prev_t.as_str(),
                        prev_t_len,
                        combined_t.as_str(),
                        fallback.as_str(),
                    )
                } else {
                    raw.to_string()
                };
                if seen.insert(text.clone()) {
                    out.push(text);
                    return true;
                }
                return false;
            }
            let text = raw.to_string();
            if seen.insert(text.clone()) {
                out.push(text);
                return true;
            }
            false
        };

        // Collect suffix candidates from `lookup_ctx` (longest -> shortest: 4, 3, 2, 1 chars) + `lookup_prev`
        let ctx_chars: Vec<char> = lookup_ctx.chars().collect();
        let mut ctx_suffixes: Vec<String> = Vec::with_capacity(5);
        for len in (1..=4.min(ctx_chars.len())).rev() {
            let s: String = ctx_chars[ctx_chars.len() - len..].iter().collect();
            if !ctx_suffixes.contains(&s) {
                ctx_suffixes.push(s);
            }
        }
        if !lookup_prev.is_empty() && !ctx_suffixes.iter().any(|s| s == lookup_prev) {
            ctx_suffixes.push(lookup_prev.to_string());
        }

        // 1. Personal learned bigrams strictly isolated by language (PR01/PR02), allowing learned phrases & chars!
        if !self.user_bigrams.is_empty() {
            let mut learned: Vec<(&str, u32)> = Vec::new();
            let mut prefixes: Vec<String> = Vec::with_capacity(6);
            if !prev.is_empty() {
                prefixes.push(format!("{lang}\t{prev}\t"));
            }
            for sfx in &ctx_suffixes {
                let p = format!("{lang}\t{sfx}\t");
                if !prefixes.contains(&p) {
                    prefixes.push(p);
                }
            }
            for (k, &v) in &self.user_bigrams {
                for p in &prefixes {
                    if let Some(next) = k.strip_prefix(p.as_str()) {
                        learned.push((next, v));
                        break;
                    }
                }
            }
            learned.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
            let mut taken = 0usize;
            for (w, _) in learned {
                if taken >= 4 {
                    break;
                }
                if push_pred(&mut out, &mut seen, w) {
                    taken += 1;
                }
            }
        }

        // 2. Language-isolated curated built-in continuations (PR01/PR02)
        if self.is_ja_mode {
            for sfx in &ctx_suffixes {
                if let Some(list) = builtin_bigrams_ja().get(sfx.as_str()) {
                    for &w in *list {
                        let _ = push_pred(&mut out, &mut seen, w);
                    }
                }
            }
            return out;
        }

        // 2a. Full-clause contextual patterns (building/address/time/money/numeral, e.g. `三区11号楼二` -> `楼 单元 号 层 室 会议室`)
        for &w in Self::contextual_clause_predictions(lookup_ctx) {
            let _ = push_pred(&mut out, &mut seen, w);
        }

        // 2b. Multi-char & single-char suffix matches against curated phrase + single-char bigram tables
        for sfx in &ctx_suffixes {
            if out.len() >= max_preds {
                break;
            }
            if let Some(list) = builtin_bigrams_cn().get(sfx.as_str()) {
                for &w in *list {
                    let _ = push_pred(&mut out, &mut seen, w);
                }
            }
            if let Some(list) = builtin_next_chars_cn().get(sfx.as_str()) {
                for &ch in *list {
                    let _ = push_pred(&mut out, &mut seen, ch);
                }
            }
        }

        // 2c. Distilled CC-BY-4.0 statistical context continuations (15,000 1-char & 2-char triggers)
        if out.len() < max_preds {
            if let Some(lm) = crate::lm_store::LmStore::global() {
                for w in lm.lookup_context_preds(lookup_ctx) {
                    let _ = push_pred(&mut out, &mut seen, w);
                    if out.len() >= max_preds {
                        break;
                    }
                }
            }
        }

        // 3. Fast O(1) lexicon phrase completions on trailing 2-char prefix (`人工 -> 智能`, `会议 -> 室`) & 1-char prefix (`二 -> 哈/十/...`)
        let lex = lexicon();
        if out.len() < max_preds && ctx_chars.len() >= 2 {
            let p2: String = ctx_chars[ctx_chars.len() - 2..].iter().collect();
            if let Some(suffixes) = lex.next_by_prefix2.get(p2.as_str()) {
                for &(suf, _) in suffixes {
                    let _ = push_pred(&mut out, &mut seen, suf);
                }
            }
        }
        if out.len() < max_preds {
            if let Some(&last_ch) = ctx_chars.last() {
                if let Some(suffixes) = lex.next_by_first_char.get(&last_ch) {
                    for &(suf, _) in suffixes {
                        let _ = push_pred(&mut out, &mut seen, suf);
                    }
                }
            }
        }

        if out.len() < 8 {
            let last_s = ctx_chars.last().map(|c| c.to_string()).unwrap_or_default();
            for &ch in GENERAL_NEXT_CHARS_CN {
                if out.len() >= max_preds {
                    break;
                }
                if ch != last_s.as_str() {
                    let _ = push_pred(&mut out, &mut seen, ch);
                }
            }
        }
        out
    }

    pub fn pending_freq_writes(&self) -> u32 {
        self.pending_freq_writes
    }

    /// MEM03 / MEM03B / DATA01 / BG03: Synchronously flush unsaved user frequency & bigram updates cleanly and
    /// supersede any older queued background write; retry bigrams whenever background flush was not confirmed!
    pub fn flush_user_freq(&mut self) -> std::io::Result<()> {
        if self.dirty_freq {
            let bytes = serde_json::to_vec(&self.user_freq)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
            write_user_freq_atomic_serialized(&self.user_freq_path, &bytes)?;
            self.dirty_freq = false;
            self.pending_freq_writes = 0;
        }
        if self.dirty_bigrams {
            let already_flushed = !self.async_bigrams_pending
                && is_user_freq_path_flushed_at(&self.user_bigrams_path, self.async_bigrams_seq);
            if !already_flushed {
                let bg_bytes = serde_json::to_vec(&self.user_bigrams)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                write_user_freq_atomic_serialized(&self.user_bigrams_path, &bg_bytes)?;
            }
            self.dirty_bigrams = false;
            self.async_bigrams_pending = false;
            self.async_bigrams_seq = 0;
        }
        if self.dirty_evolution {
            let already_flushed = !self.async_evolution_pending
                && is_user_freq_path_flushed_at(&self.evolution_path, self.async_evolution_seq);
            if !already_flushed {
                let evo_bytes = self
                    .evolution
                    .to_bounded_json_vec()
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                write_user_freq_atomic_serialized(&self.evolution_path, &evo_bytes)?;
            }
            self.dirty_evolution = false;
            self.async_evolution_pending = false;
            self.async_evolution_seq = 0;
        }
        Ok(())
    }

    /// NEW-SYNC01: Reload and max-merge `builtin_user_freq.json`, `builtin_user_bigrams.json`, and
    /// `builtin_user_evolution.json` from disk (e.g. after iOS App Group exchange).
    pub fn reload_user_freq_from_disk(&mut self) {
        if let Ok(bg_meta) = std::fs::metadata(&self.user_bigrams_path) {
            if bg_meta.len() <= MAX_USER_FREQ_FILE_BYTES {
                if let Ok(raw) = std::fs::read(&self.user_bigrams_path) {
                    if let Ok(disk_bg) = serde_json::from_slice::<HashMap<String, u32>>(&raw) {
                        let norm = Self::normalize_user_bigrams_map(disk_bg);
                        for (k, v) in norm {
                            let cur = self.user_bigrams.entry(k).or_insert(0);
                            if v > *cur {
                                *cur = v;
                            }
                        }
                        if self.user_bigrams.len() > MAX_USER_BIGRAM_ENTRIES {
                            self.user_bigrams =
                                Self::normalize_user_bigrams_map(std::mem::take(&mut self.user_bigrams));
                        }
                    }
                }
            }
        }
        let disk_evo = crate::evolution::UserEvolutionData::load_lenient(&self.evolution_path);
        if !disk_evo.is_empty() {
            let _ = self.evolution.merge_from(&disk_evo);
        }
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

    pub fn user_bigrams_path(&self) -> &Path {
        &self.user_bigrams_path
    }

    pub(crate) fn snapshot_user_freq_state(&self) -> UserFreqStateSnapshot {
        UserFreqStateSnapshot {
            user_freq: self.user_freq.clone(),
            user_freq_updated_at_ms: self.user_freq_updated_at_ms,
            dirty_freq: self.dirty_freq,
            pending_freq_writes: self.pending_freq_writes,
            user_bigrams: self.user_bigrams.clone(),
            dirty_bigrams: self.dirty_bigrams,
            async_bigrams_pending: self.async_bigrams_pending,
            async_bigrams_seq: self.async_bigrams_seq,
            evolution: self.evolution.clone(),
            dirty_evolution: self.dirty_evolution,
            async_evolution_pending: self.async_evolution_pending,
            async_evolution_seq: self.async_evolution_seq,
        }
    }

    pub(crate) fn restore_user_freq_state(&mut self, snap: UserFreqStateSnapshot) {
        self.user_freq = snap.user_freq;
        self.user_freq_updated_at_ms = snap.user_freq_updated_at_ms;
        self.dirty_freq = snap.dirty_freq;
        self.pending_freq_writes = snap.pending_freq_writes;
        self.user_bigrams = snap.user_bigrams;
        self.dirty_bigrams = snap.dirty_bigrams;
        self.async_bigrams_pending = snap.async_bigrams_pending;
        self.async_bigrams_seq = snap.async_bigrams_seq;
        self.evolution = snap.evolution;
        self.dirty_evolution = snap.dirty_evolution;
        self.async_evolution_pending = snap.async_evolution_pending;
        self.async_evolution_seq = snap.async_evolution_seq;
    }

    /// Codex R3 B03b: Snapshot, strictly validate, merge, and flush `builtin_user_freq.json`,
    /// `builtin_user_bigrams.json`, and `builtin_user_evolution.json` under a single `user_freq_disk_lock` hold,
    /// rolling back ONLY files actually written by this transaction (plus in-memory state) on any error.
    pub(crate) fn merge_and_flush_user_freq_tx(
        &mut self,
        freq: &std::collections::BTreeMap<String, u32>,
        bigrams: &std::collections::BTreeMap<String, u32>,
        evolution: Option<&crate::evolution::UserEvolutionData>,
    ) -> Result<(usize, usize), String> {
        let mut flushed = user_freq_disk_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let read_opt = |p: &Path| -> Result<Option<Vec<u8>>, String> {
            match std::fs::read(p) {
                Ok(b) => Ok(Some(b)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(format!("读取 {} 失败，已中止导入: {e}", p.display())),
            }
        };
        let bak_freq = read_opt(&self.user_freq_path)?;
        let bak_bigrams = read_opt(&self.user_bigrams_path)?;
        let bak_evo = read_opt(&self.evolution_path)?;
        let disk_freq: std::collections::BTreeMap<String, u32> = match &bak_freq {
            Some(b) => serde_json::from_slice(b)
                .map_err(|e| format!("本地 builtin_user_freq.json 损坏，已中止导入: {e}"))?,
            None => std::collections::BTreeMap::new(),
        };
        let disk_bigrams: std::collections::BTreeMap<String, u32> = match &bak_bigrams {
            Some(b) => serde_json::from_slice(b)
                .map_err(|e| format!("本地 builtin_user_bigrams.json 损坏，已中止导入: {e}"))?,
            None => std::collections::BTreeMap::new(),
        };
        let disk_evo: crate::evolution::UserEvolutionData = match &bak_evo {
            Some(b) => serde_json::from_slice(b)
                .map_err(|e| format!("本地 builtin_user_evolution.json 损坏，已中止导入: {e}"))?,
            None => crate::evolution::UserEvolutionData::new(),
        };

        let prev_state = self.snapshot_user_freq_state();
        if !disk_freq.is_empty() || !disk_bigrams.is_empty() {
            let _ = self.merge_user_freq_and_bigrams(&disk_freq, &disk_bigrams);
        }
        let (f_cnt, b_cnt) = self.merge_user_freq_and_bigrams(freq, bigrams);
        if !disk_evo.is_empty() {
            let _ = self.evolution.merge_from(&disk_evo);
        }
        if let Some(inc_evo) = evolution {
            if !inc_evo.is_empty() && self.evolution.merge_from(inc_evo) > 0 {
                self.dirty_evolution = true;
            }
        }

        let clear_pending = |path: &Path, seq: u64| {
            #[cfg(not(target_os = "ios"))]
            if let Some(q) = USER_FREQ_ASYNC_Q.get() {
                if let Ok(mut pending) = q.state.lock() {
                    if pending.get(path).map(|(g, _)| *g < seq).unwrap_or(false) {
                        pending.remove(path);
                    }
                }
            }
            #[cfg(target_os = "ios")]
            let _ = (path, seq);
        };
        let write_locked = |flushed: &mut HashMap<PathBuf, u64>, path: &Path, bytes: &[u8]| -> std::io::Result<()> {
            let seq = USER_FREQ_FLUSH_GEN.fetch_add(1, Ordering::AcqRel) + 1;
            clear_pending(path, seq);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            crate::settings::atomic_write_bytes(path, bytes)?;
            flushed.insert(path.to_path_buf(), seq);
            Ok(())
        };
        let restore_locked =
            |flushed: &mut HashMap<PathBuf, u64>, path: &Path, bak: &Option<Vec<u8>>| -> std::io::Result<()> {
                match bak {
                    Some(bytes) => write_locked(flushed, path, bytes),
                    None => {
                        let seq = USER_FREQ_FLUSH_GEN.fetch_add(1, Ordering::AcqRel) + 1;
                        clear_pending(path, seq);
                        match std::fs::remove_file(path) {
                            Ok(()) => {}
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                            Err(e) => return Err(e),
                        }
                        flushed.insert(path.to_path_buf(), seq);
                        Ok(())
                    }
                }
            };

        let mut wrote_freq = false;
        if self.dirty_freq {
            let bytes = match serde_json::to_vec(&self.user_freq) {
                Ok(b) => b,
                Err(e) => {
                    self.restore_user_freq_state(prev_state);
                    return Err(format!("序列化个人词频失败: {e}"));
                }
            };
            if let Err(e) = write_locked(&mut flushed, &self.user_freq_path, &bytes) {
                self.restore_user_freq_state(prev_state);
                return Err(format!("保存个人词频失败: {e}"));
            }
            wrote_freq = true;
            self.dirty_freq = false;
            self.pending_freq_writes = 0;
        }
        let mut wrote_bg = false;
        if self.dirty_bigrams {
            let bg_bytes = match serde_json::to_vec(&self.user_bigrams) {
                Ok(b) => b,
                Err(e) => {
                    let rb_err = if wrote_freq {
                        restore_locked(&mut flushed, &self.user_freq_path, &bak_freq).err()
                    } else {
                        None
                    };
                    self.restore_user_freq_state(prev_state);
                    return Err(match rb_err {
                        Some(re) => format!("序列化二元联想失败: {e}（回滚词频失败: {re}）"),
                        None => format!("序列化二元联想失败: {e}"),
                    });
                }
            };
            if let Err(e) = write_locked(&mut flushed, &self.user_bigrams_path, &bg_bytes) {
                let rb_err = if wrote_freq {
                    restore_locked(&mut flushed, &self.user_freq_path, &bak_freq).err()
                } else {
                    None
                };
                self.restore_user_freq_state(prev_state);
                return Err(match rb_err {
                    Some(re) => format!("保存二元联想失败: {e}（回滚词频失败: {re}）"),
                    None => format!("保存二元联想失败: {e}"),
                });
            }
            wrote_bg = true;
            self.dirty_bigrams = false;
            self.async_bigrams_pending = false;
            self.async_bigrams_seq = 0;
        }
        if self.dirty_evolution {
            let evo_bytes = match self.evolution.to_bounded_json_vec() {
                Ok(b) => b,
                Err(e) => {
                    if wrote_freq {
                        let _ = restore_locked(&mut flushed, &self.user_freq_path, &bak_freq);
                    }
                    if wrote_bg {
                        let _ = restore_locked(&mut flushed, &self.user_bigrams_path, &bak_bigrams);
                    }
                    self.restore_user_freq_state(prev_state);
                    return Err(format!("序列化自进化词库失败: {e}"));
                }
            };
            if let Err(e) = write_locked(&mut flushed, &self.evolution_path, &evo_bytes) {
                if wrote_freq {
                    let _ = restore_locked(&mut flushed, &self.user_freq_path, &bak_freq);
                }
                if wrote_bg {
                    let _ = restore_locked(&mut flushed, &self.user_bigrams_path, &bak_bigrams);
                }
                self.restore_user_freq_state(prev_state);
                return Err(format!("保存自进化词库失败: {e}"));
            }
            self.dirty_evolution = false;
            self.async_evolution_pending = false;
            self.async_evolution_seq = 0;
        }
        Ok((f_cnt, b_cnt))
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

    /// Offline beam-4 Viterbi DP Chinese sentence decoder with unigram log-probability + bigram LM.
    /// LM01: Dedup intermediate states by `(text, last_word)` so bigram continuations like `好→吧` survive.
    /// LM02: Bounded DP up to 24 syllables with greedy longest-match fallback for 25+ syllable sentences.
    /// TW01: Returns already-word-boundary-converted Traditional text when `self.is_traditional` is active.
    fn decode_viterbi_sentences(
        &self,
        syllables: &[String],
        lex: &CompactLexicon,
    ) -> Vec<String> {
        self.decode_viterbi_sentences_ex(syllables, lex, false, false, false, Some(2))
            .0
    }

    /// Enhanced commercial-grade Viterbi DP decoder supporting:
    /// - Trailing-initial multi-word & single-char completion (`womkt` -> `我明天`, `womktmq` -> `我明天去`,
    ///   `woxlq` -> `我想去/我想起`, `womfyiqiq` -> `我们一起去`) while strictly honoring Shuangpin `z/c/s` vs `zh/ch/sh`
    /// - Quanpin multi-initial super-jianpin spans (`jintianws` / `jtws` -> `今天晚上`), never enabled in Shuangpin
    /// - Free longest-valid-prefix DP sentences (`dp[k]` for `k < n`) so partial words like `我明`/`我明天` never vanish
    fn decode_viterbi_sentences_ex(
        &self,
        syllables: &[String],
        lex: &CompactLexicon,
        allow_last_initial: bool,
        allow_multi_initial: bool,
        is_shuangpin: bool,
        max_full_override: Option<usize>,
    ) -> (Vec<String>, Vec<(usize, Vec<String>)>) {
        let n = syllables.len();
        if n < 2 {
            return (Vec::new(), Vec::new());
        }
        let convert_word = |w: &str| -> String {
            if self.is_traditional {
                convert_s2tw(w)
            } else {
                w.to_string()
            }
        };
        let last_syl = syllables[n - 1].as_str();
        let last_is_initial = allow_last_initial
            && ((last_syl.len() == 1 && last_syl.as_bytes()[0].is_ascii_lowercase())
                || matches!(last_syl, "zh" | "ch" | "sh"));

        // Full Viterbi DP up to 64 syllables (beam 12, span 1..=7, zero-copy CC-BY-4.0 LmStore + octagram N-gram)
        if n > 64 {
            let mut out = String::new();
            let mut pos = 0usize;
            while pos < n {
                let end = (pos + 24).min(n);
                let (chunk_s, _) = self.decode_viterbi_sentences_ex(
                    &syllables[pos..end],
                    lex,
                    allow_last_initial && end == n,
                    allow_multi_initial,
                    is_shuangpin,
                    Some(1),
                );
                if let Some(first) = chunk_s.into_iter().next() {
                    out.push_str(&first);
                }
                pos = end;
            }
            return if out.is_empty() {
                (Vec::new(), Vec::new())
            } else {
                (vec![out], Vec::new())
            };
        }

        let lm = crate::lm_store::LmStore::global();
        let now_day = crate::evolution::today_epoch_day();
        let seed_last = if self.is_traditional && !self.last_committed_word.is_empty() {
            to_simplified_lookup_key(&self.last_committed_word)
        } else {
            self.last_committed_word.clone()
        };
        let is_cn_num_char = |c: char| {
            matches!(
                c,
                '零' | '〇' | '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九'
                    | '十' | '百' | '千' | '万' | '亿'
            )
        };

        // dp[i] = top-12 paths (score_centinats, output_text, last_word_simplified)
        let mut dp: Vec<Vec<(i64, String, String)>> = vec![Vec::new(); n + 1];
        dp[0].push((0, String::new(), seed_last));

        for i in 0..n {
            if dp[i].is_empty() {
                continue;
            }
            let prev_states = dp[i].clone();
            let prev_has_numeral = prev_states.iter().any(|(_, _, lw)| {
                !lw.is_empty() && lw.chars().last().is_some_and(is_cn_num_char)
            });
            let max_span = (n - i).min(7);
            for span in 1..=max_span {
                let next_i = i + span;
                let key = syllables[i..next_i].join(" ");
                let mut span_words: Vec<(&str, u32, i64)> = Vec::with_capacity(14);
                let mut owned_num_word: Option<String> = None;
                let push_span = |list: &mut Vec<(&'static str, u32, i64)>, w: &'static str, wt: u32, pen: i64| {
                    // Never glue emoji/arrows/symbols into composed Chinese sentences!
                    if !w.chars().all(is_cjk_unified_ideograph) {
                        return;
                    }
                    if let Some(ex) = list.iter_mut().find(|(ew, _, _)| *ew == w) {
                        if wt > ex.1 || pen > ex.2 {
                            ex.1 = ex.1.max(wt);
                            ex.2 = ex.2.max(pen);
                        }
                    } else {
                        list.push((w, wt, pen));
                    }
                };
                let mut static_words: Vec<(&'static str, u32, i64)> = Vec::with_capacity(14);
                let per_span_take = if span == 1 { 6 } else if span <= 3 { 6 } else { 4 };
                if let Some(list) = lex.by_full_py.get(key.as_str()) {
                    let mut taken = 0usize;
                    for &(t, wt) in list {
                        if !t.chars().all(is_cjk_unified_ideograph) {
                            continue;
                        }
                        push_span(&mut static_words, t, wt, 0);
                        taken += 1;
                        if taken >= per_span_take {
                            break;
                        }
                    }
                }
                // Merge zero-copy CC-BY-4.0 LmStore (141,875 Chinese words, places, famous names, single chars)
                if let Some(store) = lm {
                    for (t, wt) in store.lookup_py(key.as_str(), span as u8, per_span_take) {
                        push_span(&mut static_words, t, wt.min(u32::MAX as u64) as u32, 0);
                    }
                }
                // Inject base Chinese numeral pairs (`二十`/`七十`/`九十`/`三百`/`一千` etc.)
                if span == 2 {
                    if let Some((num_w, num_wt)) = Self::numeral_span_candidate(key.as_str()) {
                        push_span(&mut static_words, num_w, num_wt, 0);
                    }
                }
                // Inject numeral-conditioned unit classifiers (`八十六室`, `一万五千兆`, `一万七千五百八十九份`)
                if span == 1 && prev_has_numeral {
                    if let Some((unit_w, unit_wt)) = Self::numeral_unit_candidate(key.as_str()) {
                        push_span(&mut static_words, unit_w, unit_wt, 0);
                    }
                }
                // Inject composed compound Chinese numeral sub-spans (`七十三`, `九十六`, `九十八`, `八十六`, `一万五千`)
                if span >= 3 {
                    if let Some(num_phrase) = Self::try_compose_chinese_numeral(&syllables[i..next_i]) {
                        owned_num_word = Some(num_phrase);
                    }
                }
                // Trailing-initial completion ONLY on the final syllable (`next_i == n`)!
                if next_i == n && last_is_initial {
                    if span >= 2 && span <= 4 {
                        let prefix_str = syllables[i..n - 1].join(" ");
                        let want_prefix = format!("{prefix_str} {last_syl}");
                        let want_syls = span as u16;
                        let start = lex
                            .by_full_py_top
                            .partition_point(|e| e.0 < want_prefix.as_str());
                        let mut p_hits: Vec<(&'static str, u32)> = Vec::new();
                        let strict_zcs = is_shuangpin && matches!(last_syl, "z" | "c" | "s");
                        for &(k, syl_cnt, t, wt) in &lex.by_full_py_top[start..] {
                            if !k.starts_with(want_prefix.as_str()) {
                                break;
                            }
                            if syl_cnt != want_syls {
                                continue;
                            }
                            if strict_zcs && k.as_bytes().get(want_prefix.len()) == Some(&b'h') {
                                continue;
                            }
                            p_hits.push((t, wt));
                        }
                        if let Some(store) = lm {
                            if !strict_zcs && last_syl.len() == 1 {
                                for (t, wt) in store.lookup_tail_init(&want_prefix, span as u8, 6) {
                                    p_hits.push((t, wt.min(u32::MAX as u64) as u32));
                                }
                            }
                        }
                        p_hits.sort_unstable_by(|a, b| b.1.cmp(&a.1));
                        let pen = if lex.valid_syllables.contains(last_syl) { -40 } else { 0 };
                        for (t, wt) in p_hits.into_iter().take(6) {
                            push_span(&mut static_words, t, wt, pen);
                        }
                    } else if span == 1 {
                        let mut c_hits: Vec<(&'static str, u32)> = Vec::new();
                        if let Some(list) = lex.top_chars_by_strict_initial.get(last_syl) {
                            c_hits.extend_from_slice(list);
                        }
                        if !is_shuangpin {
                            let h_pair = match last_syl {
                                "z" => Some("zh"),
                                "c" => Some("ch"),
                                "s" => Some("sh"),
                                _ => None,
                            };
                            if let Some(hk) = h_pair {
                                if let Some(list) = lex.top_chars_by_strict_initial.get(hk) {
                                    c_hits.extend_from_slice(list);
                                }
                            }
                        }
                        c_hits.sort_unstable_by(|a, b| b.1.cmp(&a.1));
                        for (t, wt) in c_hits.into_iter().take(7) {
                            push_span(&mut static_words, t, wt, -260);
                        }
                    }
                }
                // Quanpin multi-initial super-jianpin spans
                if allow_multi_initial
                    && span >= 2
                    && span <= 4
                    && syllables[i..next_i]
                        .iter()
                        .all(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_lowercase())
                {
                    let mut init_key = String::with_capacity(span);
                    for s in &syllables[i..next_i] {
                        init_key.push_str(s);
                    }
                    if let Some(list) = lex.by_initials.get(&init_key) {
                        let mut taken = 0usize;
                        for &(t, wt) in list {
                            if !t.chars().all(is_cjk_unified_ideograph) {
                                continue;
                            }
                            push_span(&mut static_words, t, wt, -320);
                            taken += 1;
                            if taken >= 4 {
                                break;
                            }
                        }
                    }
                    if let Some(store) = lm {
                        for (t, wt) in store.lookup_init(&init_key, 4) {
                            push_span(&mut static_words, t, wt.min(u32::MAX as u64) as u32, -320);
                        }
                    }
                }

                for (t, wt, pen) in static_words {
                    span_words.push((t, wt, pen));
                }
                if let Some(ref nw) = owned_num_word {
                    if !span_words.iter().any(|(ew, _, _)| *ew == nw.as_str()) {
                        span_words.push((nw.as_str(), 2_200_000, 120));
                    }
                }
                if let Some(list) = self.evolution.phrases.get(key.as_str()) {
                    for lp in list.iter().take(2) {
                        let eff = crate::evolution::decay_weight(lp.count, lp.last_day, now_day);
                        if eff >= 0.5 {
                            let evo_wt = (180_000.0 + eff * 120_000.0).min(4_000_000.0) as u32;
                            if let Some((_, existing_wt, existing_pen)) =
                                span_words.iter_mut().find(|(ew, _, _)| *ew == lp.word.as_str())
                            {
                                *existing_wt = (*existing_wt).max(evo_wt);
                                *existing_pen = (*existing_pen).max(80);
                            } else {
                                span_words.push((lp.word.as_str(), evo_wt, 80));
                            }
                        }
                    }
                }
                if let Some(iter) = self.extra_dicts.lookup_full_py(key.as_str()) {
                    for (t, wt) in iter.take(3) {
                        if !t.chars().all(is_cjk_unified_ideograph) {
                            continue;
                        }
                        if let Some((_, existing_wt, existing_pen)) =
                            span_words.iter_mut().find(|(ew, _, _)| *ew == t)
                        {
                            *existing_wt = (*existing_wt).max(wt);
                            *existing_pen = (*existing_pen).max(0);
                        } else {
                            span_words.push((t, wt, 0));
                        }
                    }
                }
                if span_words.is_empty() {
                    continue;
                }
                // Calibrated log-probability baseline (-1960 ≈ -ln(3.3e8)*100) + multi-span word cohesion bonus
                // so real 2-char words (`历史`, `提示`, `确认`, `正式`, `耗时`) aren't shredded into `里+是`/`体+是`/`好+是`!
                let multi_span_bonus: i64 = match span {
                    2 => 130,
                    3 => 240,
                    4 => 360,
                    5..=7 => 500,
                    _ => 0,
                };
                for (w, wt, pen) in span_words {
                    let uf_eff = self.evolution.decayed_user_freq(&self.user_freq, w, now_day);
                    let uf_bonus = if uf_eff > 0.05 {
                        (((uf_eff + 1.0).ln() * 130.0) as i64).min(460)
                    } else {
                        0
                    };
                    let app_cnt = self.evolution.app_word_count(&self.active_app_key, w);
                    let app_bonus = if app_cnt > 0 {
                        (((app_cnt as f64 + 1.0).ln() * 65.0) as i64).min(180)
                    } else {
                        0
                    };
                    let demo = self.evolution.demotion_penalty(key.as_str(), w, now_day);
                    let demo_pen = if demo > 0.1 {
                        -((demo * 180.0).min(680.0) as i64)
                    } else {
                        0
                    };
                    let unigram = (((wt.max(1) as f64).ln() * 100.0) as i64)
                        - 1960
                        + uf_bonus
                        + app_bonus
                        + demo_pen
                        + pen
                        + multi_span_bonus;
                    for (prev_score, prev_text, prev_last) in &prev_states {
                        // F12: Single zero-alloc octagram transition evaluation per DP edge!
                        let bg = self.bigram_bonus_with_ctx(prev_text.as_str(), prev_last.as_str(), w);
                        let score = prev_score + unigram + bg;
                        let mut next_text = String::with_capacity(prev_text.len() + w.len());
                        next_text.push_str(prev_text);
                        next_text.push_str(w);
                        let bucket = &mut dp[next_i];
                        if let Some(existing) =
                            bucket.iter_mut().find(|(_, t, lw)| *t == next_text && lw == w)
                        {
                            if score > existing.0 {
                                existing.0 = score;
                            }
                        } else {
                            bucket.push((score, next_text, w.to_string()));
                        }
                    }
                }
                let bucket = &mut dp[next_i];
                if bucket.len() > 12 {
                    bucket.sort_unstable_by(|a, b| b.0.cmp(&a.0));
                    bucket.truncate(12);
                }
            }
        }

        let mut finals = dp[n].clone();
        finals.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        let max_full = max_full_override.unwrap_or(match n {
            2 => 4,
            3 | 4 => 3,
            _ => 2,
        });
        let mut out = Vec::with_capacity(max_full);
        for (_, simp_text, _) in finals {
            if simp_text.is_empty() {
                continue;
            }
            let text = convert_word(&simp_text);
            if !text.is_empty() && !out.contains(&text) {
                out.push(text);
                if out.len() >= max_full {
                    break;
                }
            }
        }

        // Collect up to 2 longest non-empty prefix DP levels (k < n, k >= 2) so partial words
        // like `我明`/`我名`/`我命` on `womkt` or `我明天` on `womktmq` always stay selectable!
        let mut prefixes: Vec<(usize, Vec<String>)> = Vec::new();
        for k in (2..n).rev() {
            if dp[k].is_empty() {
                continue;
            }
            let mut p_states = dp[k].clone();
            p_states.sort_unstable_by(|a, b| b.0.cmp(&a.0));
            let mut p_out = Vec::with_capacity(3);
            for (_, simp_text, _) in p_states {
                if simp_text.is_empty() {
                    continue;
                }
                let text = convert_word(&simp_text);
                if !text.is_empty() && !p_out.contains(&text) {
                    p_out.push(text);
                    if p_out.len() >= 3 {
                        break;
                    }
                }
            }
            if !p_out.is_empty() {
                prefixes.push((k, p_out));
                if prefixes.len() >= 2 {
                    break;
                }
            }
        }
        (out, prefixes)
    }

    /// Split T9 raw_buffer into `(locked_lowercase_syllables, unlocked_tail, tail_byte_offset)`.
    /// Example: `"ni'426"` -> `(["ni"], "426", 3)`; `"64426"` -> `([], "64426", 0)`.
    fn split_t9_locked_and_tail(raw: &str) -> (Vec<&str>, &str, usize) {
        let mut locked: Vec<&str> = Vec::new();
        let mut pos = 0usize;
        while let Some(rel) = raw[pos..].find('\'') {
            let seg = &raw[pos..pos + rel];
            if !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_lowercase()) {
                locked.push(seg);
                pos += rel + 1;
            } else {
                break;
            }
        }
        (locked, &raw[pos..], pos)
    }

    fn t9_sidebar_syllables(tail: &str) -> Vec<&'static str> {
        let t9 = t9_index();
        let first_digit_grp: &str = tail
            .trim_start_matches('\'')
            .split('\'')
            .next()
            .unwrap_or("");
        let mut out: Vec<&'static str> = Vec::with_capacity(16);
        let mut seen: HashSet<&'static str> = HashSet::with_capacity(16);
        if !first_digit_grp.is_empty() && first_digit_grp.bytes().all(|b| (b'2'..=b'9').contains(&b)) {
            let max_l = first_digit_grp.len().min(6);
            for len in (1..=max_l).rev() {
                if let Some(list) = t9.syllables_by_digits.get(&first_digit_grp[..len]) {
                    for &(syl, _) in list {
                        if seen.insert(syl) {
                            out.push(syl);
                            if out.len() >= 16 {
                                return out;
                            }
                        }
                    }
                }
            }
        }
        out
    }

    /// Lock a Mandarin syllable chosen from the mobile T9 left syllable sidebar (e.g. `"ni"` on `"64426"` -> `"ni'426"`).
    /// T903: Strictly validates against current selectable sidebar syllables and normalizes `lue->lve` / `nue->nve`.
    pub fn pick_t9_syllable(&mut self, syllable: &str) -> bool {
        if !self.raw_is_t9 || self.raw_buffer.is_empty() {
            return false;
        }
        let raw_syl = syllable.trim().to_ascii_lowercase();
        let syl = match raw_syl.as_str() {
            "lue" => "lve",
            "nue" => "nve",
            other => other,
        };
        if syl.is_empty() || syl.len() > 6 || !syl.bytes().all(|b| b.is_ascii_lowercase()) {
            return false;
        }
        let (_, tail, tail_offset) = Self::split_t9_locked_and_tail(&self.raw_buffer);
        let valid_sidebar = Self::t9_sidebar_syllables(tail);
        if !valid_sidebar.iter().any(|&s| s == syl) {
            return false;
        }
        let syl_digits = pinyin_to_t9_digits(syl);
        if syl_digits.is_empty() {
            return false;
        }
        let leading_seps = tail.bytes().take_while(|&b| b == b'\'').count();
        let clean_tail = &tail[leading_seps..];
        if !clean_tail.starts_with(&syl_digits) {
            return false;
        }
        let after = &clean_tail[syl_digits.len()..];
        let after = after.strip_prefix('\'').unwrap_or(after);
        let mut next_buf = String::with_capacity(self.raw_buffer.len() + 4);
        next_buf.push_str(&self.raw_buffer[..tail_offset]);
        next_buf.push_str(syl);
        next_buf.push('\'');
        next_buf.push_str(after);
        self.raw_buffer = next_buf;
        self.page_no = 0;
        self.highlighted_index = 0;
        true
    }

    /// Commercial-grade 9-key Chinese T9 decoder:
    /// - Locked syllable prefix support (`ni'426`)
    /// - Left sidebar syllable disambiguation (`t9_syllables`)
    /// - Exact T9 dictionary match + Beam-6 T9-to-Pinyin DP + Viterbi Chinese sentence assembly
    /// - Partial 1–2 syllable prefix candidates with exact raw_buffer byte consumption
    fn build_t9_candidates(
        &self,
        settings: &XingYuSettings,
    ) -> (String, Vec<(CandidateItem, usize)>, Vec<String>, Option<usize>) {
        let lex = lexicon();
        let t9 = t9_index();
        let inp = &settings.input;
        let full_len = self.raw_buffer.len();
        let (locked_syls, tail, tail_offset) = Self::split_t9_locked_and_tail(&self.raw_buffer);

        // T902: Reject any non-T9 characters mixed into unlocked tail instead of silently stripping them.
        if !tail.bytes().all(|b| (b'2'..=b'9').contains(&b) || b == b'\'') {
            return (self.raw_buffer.clone(), Vec::new(), Vec::new(), None);
        }

        // 1. Build left sidebar syllable candidates from the first unlocked digit group
        let first_digit_grp: &str = tail
            .trim_start_matches('\'')
            .split('\'')
            .next()
            .unwrap_or("");
        let t9_syllables: Vec<String> = Self::t9_sidebar_syllables(tail)
            .into_iter()
            .map(|s| s.to_string())
            .collect();

        // 2. Collect all T9 digits (locked syllables converted back to digits + tail digits without separators)
        let mut all_digits = String::with_capacity(full_len);
        for &s in &locked_syls {
            all_digits.push_str(&pinyin_to_t9_digits(s));
        }
        for b in tail.bytes() {
            if (b'2'..=b'9').contains(&b) {
                all_digits.push(b as char);
            }
        }

        // D15: Merge T9 duplicates keeping the best (tier, total_score), matching Quanpin/Shuangpin ranking!
        let mut scored: Vec<(String, u8, u64, usize)> = Vec::new();
        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut push_cand = |raw_text: &str, tier: u8, base_score: u64, consumed: usize, preconverted: bool| {
            let text = if self.is_traditional && !preconverted {
                convert_s2tw(raw_text)
            } else {
                raw_text.to_string()
            };
            if !inp.emoji_enabled && text.chars().any(|c| (c as u32) >= 0x1F000) {
                return;
            }
            let user_boost = self.user_freq.get(&text).copied().unwrap_or(0) as u64 * 50_000;
            let total_score = base_score.saturating_add(user_boost);
            if let Some(&idx) = seen.get(&text) {
                let entry = &mut scored[idx];
                if (tier, total_score) > (entry.1, entry.2) {
                    entry.1 = tier;
                    entry.2 = total_score;
                    entry.3 = consumed;
                }
            } else {
                let idx = scored.len();
                seen.insert(text.clone(), idx);
                scored.push((text, tier, total_score, consumed));
            }
        };

        // Helper: check whether a space-separated pinyin string satisfies locked_syls prefix & manual '\'' boundaries
        let has_manual_sep = tail.contains('\'');
        let locked_prefix_str = if locked_syls.is_empty() {
            String::new()
        } else {
            locked_syls.join(" ")
        };

        // 3. Direct T9 word lookup (tier 6) when no conflicting manual separator in tail
        if !has_manual_sep && !all_digits.is_empty() {
            if let Some(entries) = t9.words_by_digits.get(&all_digits) {
                for &(full_py, text, wt) in entries {
                    let ok_locked = if locked_prefix_str.is_empty() {
                        true
                    } else {
                        full_py == locked_prefix_str
                            || (full_py.starts_with(&locked_prefix_str)
                                && full_py.as_bytes().get(locked_prefix_str.len()) == Some(&b' '))
                    };
                    if ok_locked {
                        push_cand(text, 6, wt as u64, full_len, false);
                    }
                }
            }
        }

        // 4. Beam-6 DP segmentation of unlocked digit tail into Mandarin syllable sequences
        let groups: Vec<&str> = tail.split('\'').filter(|g| !g.is_empty()).collect();
        // Start beam with locked syllables
        let mut beam: Vec<(Vec<String>, i64)> = vec![(
            locked_syls.iter().map(|s| (*s).to_string()).collect(),
            0,
        )];
        let mut fully_segmented = true;
        for grp in &groups {
            if grp.len() > 16 || !grp.bytes().all(|b| (b'2'..=b'9').contains(&b)) {
                fully_segmented = false;
                break;
            }
            let gn = grp.len();
            let mut dp: Vec<Vec<(Vec<String>, i64)>> = vec![Vec::new(); gn + 1];
            dp[0].push((Vec::new(), 0));
            for i in 0..gn {
                if dp[i].is_empty() {
                    continue;
                }
                let prevs = dp[i].clone();
                let max_l = (gn - i).min(6);
                for len in 1..=max_l {
                    if let Some(syls) = t9.syllables_by_digits.get(&grp[i..i + len]) {
                        for &(syl, wt) in syls.iter().take(3) {
                            let s_score = (((wt.max(1) as f64).ln() * 100.0) as i64)
                                + (len as i64) * 140
                                - 1800;
                            let next_i = i + len;
                            for (p_syls, p_score) in &prevs {
                                let mut next_v = p_syls.clone();
                                next_v.push(syl.to_string());
                                dp[next_i].push((next_v, p_score + s_score));
                            }
                        }
                        if dp[i + len].len() > 8 {
                            dp[i + len].sort_unstable_by(|a, b| b.1.cmp(&a.1));
                            dp[i + len].truncate(6);
                        }
                    }
                }
            }
            if dp[gn].is_empty() {
                fully_segmented = false;
                break;
            }
            dp[gn].sort_unstable_by(|a, b| b.1.cmp(&a.1));
            dp[gn].truncate(6);
            let mut next_beam: Vec<(Vec<String>, i64)> = Vec::new();
            for (b_syls, b_score) in &beam {
                for (g_syls, g_score) in &dp[gn] {
                    let mut combined = b_syls.clone();
                    combined.extend(g_syls.iter().cloned());
                    next_beam.push((combined, b_score + g_score));
                }
            }
            next_beam.sort_unstable_by(|a, b| b.1.cmp(&a.1));
            next_beam.truncate(6);
            beam = next_beam;
        }

        let mut best_preedit = String::new();
        if fully_segmented && !beam.is_empty() {
            best_preedit = beam[0].0.join("'");
            for (rank_i, (syls, _)) in beam.iter().enumerate() {
                if syls.is_empty() {
                    continue;
                }
                let key = syls.join(" ");
                let rank_decay = (rank_i as u64) * 20_000;
                if let Some(list) = self.evolution.phrases.get(key.as_str()) {
                    let now_day = crate::evolution::today_epoch_day();
                    for lp in list.iter().take(4) {
                        let eff = crate::evolution::decay_weight(lp.count, lp.last_day, now_day);
                        let sc = (400_000.0 + eff * 140_000.0) as u64;
                        push_cand(&lp.word, 6, sc.saturating_sub(rank_decay), full_len, false);
                    }
                }
                if let Some(iter) = self.extra_dicts.lookup_full_py(key.as_str()) {
                    for (t, wt) in iter.take(12) {
                        push_cand(t, 6, (wt as u64).saturating_add(500).saturating_sub(rank_decay), full_len, false);
                    }
                }
                if let Some(list) = lex.by_full_py.get(key.as_str()) {
                    let cap = if rank_i == 0 { 48 } else { 12 };
                    for (t, wt) in list.iter().take(cap) {
                        push_cand(t, 6, (*wt as u64).saturating_sub(rank_decay), full_len, false);
                    }
                }
                if syls.len() >= 2 && rank_i < 3 {
                    let viterbi_sents = self.decode_viterbi_sentences(syls, lex);
                    for (vi, sent) in viterbi_sents.into_iter().enumerate() {
                        push_cand(
                            &sent,
                            5,
                            1_500_000u64.saturating_sub(rank_decay).saturating_sub(vi as u64 * 150_000),
                            full_len,
                            true,
                        );
                    }
                }
            }
        }

        // 5. T9 initial-abbreviation fallback (e.g. 7955 -> rwkk -> 让我看看, tier 3)
        if locked_syls.is_empty() && !has_manual_sep && (2..=6).contains(&all_digits.len()) {
            if let Some(list) = t9.initials_by_digits.get(&all_digits) {
                for &(t, wt) in list {
                    push_cand(t, 3, wt as u64, full_len, false);
                }
            }
        }

        // 6. Partial prefix candidates (locked syllables or 1st digit-prefix syllable) for word-by-word T9 commit
        // T904: Emit 1st-syllable partial candidates even when tail is empty and locked_syls.len() >= 2!
        if !locked_syls.is_empty() && !tail.is_empty() {
            let locked_key = locked_syls.join(" ");
            if let Some(list) = lex.by_full_py.get(locked_key.as_str()) {
                for &(t, wt) in list.iter().take(10) {
                    push_cand(t, 2, wt as u64, tail_offset, false);
                }
            }
        }
        if locked_syls.len() >= 2 {
            if let Some(list) = lex.by_full_py.get(locked_syls[0]) {
                let c0 = (locked_syls[0].len() + 1).min(full_len);
                if c0 < full_len {
                    for &(t, wt) in list.iter().take(6) {
                        push_cand(t, 1, wt as u64, c0, false);
                    }
                }
            }
        } else if locked_syls.is_empty() && !first_digit_grp.is_empty() {
            let leading_seps = tail.bytes().take_while(|&b| b == b'\'').count();
            let raw_bytes = self.raw_buffer.as_bytes();
            for syl in t9_syllables.iter().take(4) {
                let mut consumed = (tail_offset + leading_seps + syl.len()).min(full_len);
                while consumed < full_len && raw_bytes[consumed] == b'\'' {
                    consumed += 1;
                }
                if consumed < full_len {
                    if let Some(list) = lex.by_full_py.get(syl.as_str()) {
                        for &(t, wt) in list.iter().take(4) {
                            push_cand(t, 1, wt as u64, consumed, false);
                        }
                    }
                }
            }
        }

        if best_preedit.is_empty() {
            if !locked_syls.is_empty() {
                best_preedit = format!("{}'{}", locked_syls.join("'"), tail);
            } else {
                best_preedit = self.raw_buffer.clone();
            }
        }

        scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)));
        let max_t9 = if self.continuous_candidates { 160 } else { 96 };
        let items: Vec<(CandidateItem, usize)> = scored
            .into_iter()
            .take(max_t9)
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
        (best_preedit, items, t9_syllables, None)
    }

    /// Unified Mixed-Script CN+EN Segmenter & Idle Uppercase EN-First Decoder:
    /// Handles pure English/Brand inputs (`Docker`, `TestFlight`, `README`, `VSCode`) AND seamless
    /// mid-sentence CN+EN mixing (`在Docker里删除日志`, `在DMG里修复插件`, `用UI来调试功能`,
    /// `TestFlight的工具有问题`, `更新iPad版本`, `用MacBook来同步插件`, `使用快捷键Control+c拆分显示`).
    fn build_mixed_en_cn_candidates(
        &self,
        settings: &XingYuSettings,
        lex: &CompactLexicon,
        lm: Option<&'static crate::lm_store::LmStore>,
    ) -> Option<(String, Vec<(CandidateItem, usize)>, Vec<String>, Option<usize>)> {
        let raw = self.raw_buffer.as_str();
        let full_len = raw.len();
        let inp = &settings.input;
        let is_shuangpin = inp.input_mode == "shuangpin";
        let bytes = raw.as_bytes();

        // Lower-start camel brands (`iPhone`, `iPadOS`, `iPad`, `iOS`, `iMac`, `iCloud`, `macOS`, `eSIM`, `gRPC`)
        const LOWER_CAMEL_BRANDS: &[&str] = &[
            "iPadOS", "iPhone", "iCloud", "iPad", "iMac", "iOS", "macOS", "eSIM", "gRPC",
        ];

        // Helper: lower-start camel brand (`iMac`, `iPad`, `iPhone`, `iOS`, `macOS`) may ONLY trigger
        // on a valid syllable boundary — never stealing the trailing `i` of a 2-letter Shuangpin syllable
        // (e.g. `tnuiMacBook` -> `tnui` + `MacBook`, NOT `tnu` + `iMacBook`!).
        let match_lower_camel_at = |pos: usize, run_start: Option<usize>| -> Option<&'static str> {
            let can_boundary = match run_start {
                None => true,
                Some(rs) => {
                    if is_shuangpin {
                        (pos - rs) % 2 == 0
                    } else {
                        pos == rs || is_pure_valid_quanpin(&raw[rs..pos].to_ascii_lowercase())
                    }
                }
            };
            if !can_boundary {
                return None;
            }
            for &br in LOWER_CAMEL_BRANDS {
                if raw[pos..].starts_with(br) {
                    // Guard `iMac` inside `...iMacBook` (if byte after `i` starts a longer uppercase brand like `MacBook`)
                    if br == "iMac" && raw[pos + 1..].starts_with("MacBook") {
                        continue;
                    }
                    // F04: In Quanpin, do not steal the trailing `i` of a valid diphthong syllable (e.g. `tai` in
                    // `mailetaiMac`) when the remainder after `i` is ALREADY a standalone brand (`Mac` / `OS`)!
                    if !is_shuangpin && matches!(br, "iMac" | "iOS") {
                        if let Some(rs) = run_start {
                            if pos > rs && is_pure_valid_quanpin(&raw[rs..pos + 1].to_ascii_lowercase()) {
                                continue;
                            }
                        }
                    }
                    return Some(br);
                }
            }
            None
        };

        // Segment `raw` into alternating (is_en: bool, text: &str) runs
        let mut segs: Vec<(bool, &str)> = Vec::new();
        let mut i = 0usize;
        while i < full_len {
            // 1. Check lower-start camel brands at clean segment start
            if let Some(brand) = match_lower_camel_at(i, None) {
                segs.push((true, &raw[i..i + brand.len()]));
                i += brand.len();
                continue;
            }
            let b = bytes[i];
            if b.is_ascii_uppercase() {
                // Scan consecutive uppercase run first
                let mut u_end = i;
                while u_end < full_len && bytes[u_end].is_ascii_uppercase() {
                    u_end += 1;
                }
                // Check if digits/symbols directly follow an uppercase acronym (e.g. `RTX5080`, `HTTP/2`, `UTF-8`, `SHA-256`, `C++`, `C#`, `K8s`)
                let mut sym_end = u_end;
                while sym_end < full_len
                    && (bytes[sym_end].is_ascii_digit()
                        || matches!(bytes[sym_end], b'+' | b'#' | b'-' | b'_'))
                {
                    sym_end += 1;
                }
                // Try longest dictionary/brand match starting at `i` (covers `TestFlight`, `Docker`, `MacBook`, `Mac`,
                // `GitHub`, `VSCode`, `PowerShell`, `TypeScript`, `Windows`, `Android`, `Control`, `README`, `AppStore`).
                // Pass 1 prioritizes exact curated brands (`is_brand == true`) so `MacheiPad` cleanly matches `Mac`
                // instead of greedily eating `h` from Chinese `he` to match non-brand `mach`!
                let mut dict_match_end: Option<usize> = None;
                if let Some(store) = lm {
                    let max_j = (i + 24).min(full_len);
                    let mut scan_lim = i;
                    while scan_lim < max_j
                        && (bytes[scan_lim].is_ascii_alphanumeric()
                            || matches!(bytes[scan_lim], b'+' | b'#' | b'-' | b'_'))
                    {
                        scan_lim += 1;
                    }
                    // Pass 1: curated brands first (never let an all-caps acronym like `PR` steal lowercase Chinese
                    // `d` from `PRde...` to match all-caps `"PRD"`, while allowing exact lowercase case-match like `IPv6`!)
                    for j in (i + 2..=scan_lim).rev() {
                        let cand_slice = &raw[i..j];
                        let cand_lower = cand_slice.to_ascii_lowercase();
                        if let Some((disp, true, _)) = store.lookup_en_exact(&cand_lower) {
                            if u_end - i >= 2 && j > u_end {
                                let next_is_expected_lower = disp
                                    .as_bytes()
                                    .get(u_end - i)
                                    .is_some_and(|&db| db.is_ascii_lowercase() || db.is_ascii_digit());
                                if !next_is_expected_lower {
                                    continue;
                                }
                            }
                            dict_match_end = Some(j);
                            break;
                        }
                    }
                    // Pass 2: general English words (never let an all-uppercase acronym eat trailing lowercase Chinese!)
                    if dict_match_end.is_none() {
                        for j in (i + 2..=scan_lim).rev() {
                            if u_end - i >= 2 && j > u_end {
                                continue;
                            }
                            let cand_lower = raw[i..j].to_ascii_lowercase();
                            if let Some((_, _, freq)) = store.lookup_en_exact(&cand_lower) {
                                if freq >= 100 || j == scan_lim {
                                    dict_match_end = Some(j);
                                    break;
                                }
                            }
                        }
                    }
                }
                let mut en_end = if let Some(dm) = dict_match_end {
                    // If an uppercase acronym + digits/symbols was longer (e.g. `RTX5080`, `UTF-8`, `SHA-256`, `C++`, `Control+c`), extend!
                    let mut e = dm.max(sym_end);
                    // Handle `Control+c` / `Ctrl+v` single-letter shortcut tail right after `+`
                    // (NEVER eat multi-letter Chinese pinyin like `Shift+uuzi` -> `Shift+数字`!)
                    if e < full_len
                        && bytes[e] == b'+'
                        && e + 1 < full_len
                        && bytes[e + 1].is_ascii_alphanumeric()
                        && (e + 2 == full_len || !bytes[e + 2].is_ascii_alphabetic())
                    {
                        e += 2;
                    }
                    e
                } else if u_end - i >= 2 {
                    // Multi-letter uppercase acronym (`DMG`, `UI`, `APK`, `PDF`, `AI`, `API`, `SDK`, `PR`, `CI`) + trailing digits (`MP4`, `RTX5080`)
                    sym_end
                } else if sym_end > u_end {
                    // Single uppercase + digits/symbols (`C++`, `C#`, `V2`, `K8s`)
                    sym_end
                } else {
                    // Single uppercase + lowercase letters not yet in dictionary (user mid-typing e.g. `Dock`, `TestFl`, `Hello`):
                    // consume consecutive ASCII letters/digits/symbols as an English token!
                    let mut j = i + 1;
                    while j < full_len
                        && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'+' | b'#' | b'-' | b'_'))
                    {
                        j += 1;
                    }
                    j
                };
                if en_end <= i {
                    en_end = (i + 1).min(full_len);
                }
                segs.push((true, &raw[i..en_end]));
                i = en_end;
            } else if b.is_ascii_digit() || matches!(b, b'+' | b'#' | b'-' | b'_') {
                // Attach standalone digits/symbols in mixed buffer directly as literal
                let mut j = i + 1;
                while j < full_len && (bytes[j].is_ascii_digit() || matches!(bytes[j], b'+' | b'#' | b'-' | b'_')) {
                    j += 1;
                }
                segs.push((true, &raw[i..j]));
                i = j;
            } else {
                // Lowercase Chinese pinyin span until next uppercase, digit, symbol, or boundary-aligned lower-camel brand
                let start = i;
                i += 1;
                while i < full_len {
                    if bytes[i].is_ascii_uppercase()
                        || bytes[i].is_ascii_digit()
                        || matches!(bytes[i], b'+' | b'#' | b'-' | b'_')
                        || match_lower_camel_at(i, Some(start)).is_some()
                    {
                        break;
                    }
                    i += 1;
                }
                segs.push((false, &raw[start..i]));
            }
        }

        let has_cn_seg = segs.iter().any(|(is_en, _)| !*is_en);
        if !has_cn_seg {
            // Pure English / Brand / Acronym input starting with uppercase (`Docker`, `TestFl`, `README`, `RTX5080`, `UI`)
            let mut items: Vec<(CandidateItem, usize)> = Vec::new();
            let mut push_en = |txt: String| {
                if !txt.is_empty() && !items.iter().any(|(c, _)| c.text == txt) {
                    items.push((
                        CandidateItem {
                            text: txt,
                            comment: String::new(),
                            kind: "native".into(),
                            is_pinned: false,
                        },
                        full_len,
                    ));
                }
            };
            let raw_low = raw.to_ascii_lowercase();
            // If exact brand exists with proper casing & user typed same case or brand_case_autocorrect enabled
            if let Some(store) = lm {
                if let Some((disp, is_brand, _)) = store.lookup_en_exact(&raw_low) {
                    if inp.brand_case_autocorrect && is_brand && disp.eq_ignore_ascii_case(raw) {
                        push_en(disp.to_string());
                    }
                }
            }
            push_en(raw.to_string());
            if let Some(store) = lm {
                for (disp, _, _) in store.lookup_en_prefix(&raw_low, 8) {
                    push_en(disp.to_string());
                }
            }
            return Some((raw.to_string(), items, Vec::new(), None));
        }

        // Decode each Chinese segment using our upgraded full Viterbi / single-syllable engine!
        // - When followed by an English product/brand token (`Mac`, `iPad`, `iPhone`, `RTX5080`, `Docker`),
        //   disambiguate trailing classifier homophones (`买了台Mac` > `买了太Mac`, `买了部iPhone` > `买了不iPhone`).
        // - When preceded by an English tech token (`Chrome`, `SQL`, `TSF`, `HTTP`, `Python`, `CPU`, `VSCode`),
        //   disambiguate tech-context homophones (`SQL接口` > `SQL借口`, `在Python里使用功能` > `实用功能`).
        let decode_cn_chunk = |chunk: &str, prev_is_en: bool, next_is_en: bool| -> (String, Option<String>) {
            let chunk_low = chunk.to_ascii_lowercase();
            let syls = if is_shuangpin {
                decode_shuangpin(&inp.shuangpin_scheme, &chunk_low, inp.last_initial_enabled).0
            } else {
                segment_quanpin(&chunk_low)
            };
            if syls.is_empty() {
                return (chunk.to_string(), None);
            }
            if syls.len() == 1 {
                let s0 = syls[0].as_str();
                if let Some(list) = lex.by_full_py.get(s0) {
                    if let Some((w, _)) = list.iter().find(|(t, _)| t.chars().all(is_cjk_unified_ideograph)) {
                        return (if self.is_traditional { convert_s2tw(w) } else { (*w).to_string() }, None);
                    }
                }
                if let Some(store) = lm {
                    if let Some((w, _)) = store.lookup_py(s0, 1, 1).into_iter().next() {
                        return (if self.is_traditional { convert_s2tw(w) } else { w.to_string() }, None);
                    }
                }
                return (chunk.to_string(), None);
            }
            let full_k = syls.join(" ");
            // Tech-context disambiguation right after an English tech token (e.g. `Chrome接口`, `SQL接口`, `HTTP接口`)
            if prev_is_en {
                let tech_exact: Option<&str> = match full_k.as_str() {
                    "jie kou" => Some("接口"),
                    "shi yong" => Some("使用"),
                    "qu dong" => Some("驱动"),
                    "pei zhi" => Some("配置"),
                    "cha jian" => Some("插件"),
                    "ban ben" => Some("版本"),
                    "jia gou" => Some("架构"),
                    _ => None,
                };
                if let Some(tw) = tech_exact {
                    return (
                        if self.is_traditional { convert_s2tw(tw) } else { tw.to_string() },
                        None,
                    );
                }
            }
            // Check exact multi-syllable dictionary hit first (prefer highest freq between core TSV and LmStore)
            let mut best_exact: Option<(&str, u64)> = None;
            if let Some(list) = lex.by_full_py.get(full_k.as_str()) {
                if let Some(&(w, wt)) = list.iter().find(|(t, _)| t.chars().all(is_cjk_unified_ideograph)) {
                    best_exact = Some((w, wt as u64));
                }
            }
            if let Some(store) = lm {
                if let Some((w, wt)) = store.lookup_py(full_k.as_str(), syls.len() as u8, 1).into_iter().next() {
                    if best_exact.map(|(_, bw)| wt > bw).unwrap_or(true) {
                        best_exact = Some((w, wt));
                    }
                }
            }
            if let Some((w, _)) = best_exact {
                return (if self.is_traditional { convert_s2tw(w) } else { w.to_string() }, None);
            }
            let allow_last_init = inp.last_initial_enabled || (!is_shuangpin && inp.super_jianpin);
            let want_n = if next_is_en || prev_is_en { 6 } else { 2 };
            let (mut sents, _) = self.decode_viterbi_sentences_ex(
                &syls,
                lex,
                allow_last_init,
                !is_shuangpin && inp.super_jianpin,
                is_shuangpin,
                Some(want_n),
            );
            if prev_is_en && !sents.is_empty() {
                // Disambiguate tech nouns inside multi-word spans after an English tech token (`CPU里调试接口`, `Python里使用功能`)
                if full_k.ends_with("jie kou") && sents[0].ends_with("借口") {
                    let fixed = format!("{}接口", sents[0].trim_end_matches("借口"));
                    let fixed = if self.is_traditional { convert_s2tw(&fixed) } else { fixed };
                    sents.insert(0, fixed);
                } else if full_k.contains("shi yong") && sents[0].contains("实用") && !sents[0].contains("使用") {
                    let fixed = sents[0].replacen("实用", "使用", 1);
                    let fixed = if self.is_traditional { convert_s2tw(&fixed) } else { fixed };
                    sents.insert(0, fixed);
                }
            }
            if next_is_en && !sents.is_empty() {
                let expected_cls: Option<char> = match syls.last().map(|s| s.as_str()).unwrap_or("") {
                    "tai" => Some('台'),
                    "bu" => Some('部'),
                    "kuan" => Some('款'),
                    "zhang" => Some('张'),
                    "kuai" => Some('块'),
                    "jian" => Some('件'),
                    "tao" => Some('套'),
                    "ben" => Some('本'),
                    "tiao" => Some('条'),
                    "zhi" => Some('支'),
                    "ban" => Some('版'),
                    "ge" => Some('个'),
                    "ba" => Some('把'),
                    "fen" => Some('份'),
                    "liang" => Some('辆'),
                    "jia" => Some('架'),
                    "ke" => Some('颗'),
                    _ => None,
                };
                if let Some(cls_ch) = expected_cls {
                    let top_chars: Vec<char> = sents[0].chars().collect();
                    let top_last = top_chars.last().copied();
                    let prev_char = top_chars.len().checked_sub(2).and_then(|idx| top_chars.get(idx).copied());
                    let prev_invites_cls = prev_char.is_some_and(|c| {
                        matches!(
                            c,
                            '了' | '一' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十'
                                | '几' | '每' | '这' | '那' | '哪' | '买' | '换' | '装' | '配' | '送'
                                | '借' | '拿' | '带' | '选' | '租' | '抢' | '收' | '订' | '用' | '开'
                                | '看' | '写' | '发' | '升' | '下' | '有'
                        )
                    });
                    if prev_invites_cls && top_last != Some(cls_ch) {
                        if let Some(pos) = sents.iter().position(|s| s.chars().last() == Some(cls_ch)) {
                            let promoted = sents.remove(pos);
                            sents.insert(0, promoted);
                        } else if top_chars.len() >= 2 {
                            let mut patched: String = top_chars[..top_chars.len() - 1].iter().collect();
                            patched.push(cls_ch);
                            if self.is_traditional {
                                patched = convert_s2tw(&patched);
                            }
                            sents.insert(0, patched);
                        }
                    }
                }
            }
            let first = sents.first().cloned().unwrap_or_else(|| chunk.to_string());
            let second = sents.get(1).cloned().filter(|s| s != &first);
            (first, second)
        };

        let mut combined = String::with_capacity(full_len * 2);
        let mut combined_alt = String::with_capacity(full_len * 2);
        let mut has_alt = false;
        for (idx, &(is_en, seg)) in segs.iter().enumerate() {
            if is_en {
                let tok = if inp.brand_case_autocorrect {
                    lm.and_then(|s| s.lookup_en_exact(&seg.to_ascii_lowercase()))
                        .and_then(|(disp, is_brand, _)| if is_brand { Some(disp) } else { None })
                        .unwrap_or(seg)
                } else {
                    seg
                };
                combined.push_str(tok);
                combined_alt.push_str(tok);
            } else {
                let prev_is_en = idx > 0 && segs[idx - 1].0;
                let next_is_en = segs.get(idx + 1).is_some_and(|(next_en, _)| *next_en);
                let (top1, top2) = decode_cn_chunk(seg, prev_is_en, next_is_en);
                combined.push_str(&top1);
                if let Some(alt) = top2 {
                    combined_alt.push_str(&alt);
                    has_alt = true;
                } else {
                    combined_alt.push_str(&top1);
                }
            }
        }

        let mut items: Vec<(CandidateItem, usize)> = Vec::new();
        let mut push_item = |txt: String, consumed: usize| {
            if !txt.is_empty() && !items.iter().any(|(c, _)| c.text == txt) {
                items.push((
                    CandidateItem {
                        text: txt,
                        comment: String::new(),
                        kind: "native".into(),
                        is_pinned: false,
                    },
                    consumed,
                ));
            }
        };
        push_item(combined, full_len);
        if has_alt {
            push_item(combined_alt, full_len);
        }

        // Also offer first segment prefix candidates so partial selection remains smooth (matching Sogou PC!)
        if let Some(&(false, first_cn)) = segs.first() {
            let low = first_cn.to_ascii_lowercase();
            let syls = if is_shuangpin {
                decode_shuangpin(&inp.shuangpin_scheme, &low, false).0
            } else {
                segment_quanpin(&low)
            };
            if let Some(s0) = syls.first() {
                let c_bytes = if is_shuangpin { 2.min(first_cn.len()) } else { s0.len().min(first_cn.len()) };
                if let Some(list) = lex.by_full_py.get(s0.as_str()) {
                    for (t, _) in list.iter().take(12) {
                        if t.chars().all(is_cjk_unified_ideograph) {
                            let txt = if self.is_traditional { convert_s2tw(t) } else { (*t).to_string() };
                            push_item(txt, c_bytes);
                        }
                    }
                }
            }
        }
        push_item(raw.to_string(), full_len);

        Some((raw.to_string(), items, Vec::new(), None))
    }

    fn build_all_candidates(
        &self,
        settings: &XingYuSettings,
    ) -> (String, Vec<(CandidateItem, usize)>, Vec<String>, Option<usize>) {
        if self.raw_buffer.is_empty() {
            return (String::new(), Vec::new(), Vec::new(), None);
        }
        let full_len = self.raw_buffer.len();
        let inp = &settings.input;

        if self.is_ja_mode {
            // PERF01: Delegate to independent lazy Japanese IME module (compound DP + predictive + frequency ranking)
            let (hira_preedit, out) =
                crate::ja_dict::build_ja_candidates(&self.raw_buffer, inp.emoji_enabled, &self.user_freq);
            let items = out
                .into_iter()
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
            return (hira_preedit, items, Vec::new(), None);
        }

        if self.raw_is_t9 && self.is_t9_active(settings) {
            return self.build_t9_candidates(settings);
        }

        // R09 + R09a + F05 + R02: Active URL/email or identifier bypasses Chinese decoding, EXCEPT mixed CN+EN
        // sentences carrying uppercase tech tokens (`woysC++xpddma`, `uiyskkjpjmControl+c`).
        let raw_lower = self.raw_buffer.to_ascii_lowercase();
        if inp.url_email_completion
            && !crate::is_mixed_tech_sentence(&self.raw_buffer)
            && crate::is_active_url_email_or_ident(&raw_lower, self.is_ja_mode)
        {
            let item = CandidateItem {
                text: self.raw_buffer.clone(),
                comment: String::new(),
                kind: "raw_url".into(),
                is_pinned: false,
            };
            return (
                self.raw_buffer.clone(),
                vec![(item, full_len)],
                Vec::new(),
                None,
            );
        }

        let lex = lexicon();
        let lm = crate::lm_store::LmStore::global();
        let is_shuangpin = inp.input_mode == "shuangpin";
        // AUX01 / AUX01B: In Xiaohe Shuangpin, support BOTH Shift-uppercase (`uiH`/`uiOR`)
        // AND `/` indirect aux (`ui/h`/`ui/or`) to actually filter candidates by Xiaohe shape code.
        // Never treat standalone/mixed-case English words or common 2-letter tech acronyms (`UI`/`AI`/`PR`/`CI`/`OS`) as Xiaohe aux!
        const KNOWN_UPPER_ACRONYMS: &[&str] = &[
            "UI", "UX", "AI", "CI", "CD", "PR", "OS", "IO", "IP", "ID", "HR", "PM", "PS",
            "MV", "GO", "JS", "TS", "TV", "PC", "VR", "AR", "IT", "DB", "ML", "DL", "QA",
        ];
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
                let tail_str = &self.raw_buffer[stem_len..];
                if (1..=2).contains(&upper_tail_len)
                    && stem_len >= 2
                    && stem_len % 2 == 0
                    && !KNOWN_UPPER_ACRONYMS.contains(&tail_str)
                    && self.raw_buffer[..stem_len]
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b == b'\'')
                {
                    xiaohe_aux_suffix = Some(tail_str.to_ascii_lowercase());
                    &self.raw_buffer[..stem_len]
                } else {
                    self.raw_buffer.as_str()
                }
            }
        } else {
            self.raw_buffer.as_str()
        };

        // Unified Mixed-Script CN+EN Segmenter & Idle Uppercase EN-first capture (`Docker`, `TestFlight`,
        // `在Docker里删除日志`, `在DMG里修复插件`, `用UI来调试功能`, `更新iPad版本`, `用MacBook来同步插件`):
        let has_mixed_upper = xiaohe_aux_suffix.is_none()
            && self.raw_buffer.bytes().any(|b| b.is_ascii_uppercase());
        if has_mixed_upper {
            if let Some(mixed_res) = self.build_mixed_en_cn_candidates(settings, lex, lm) {
                return mixed_res;
            }
        }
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
                while consumed < bytes.len() && !bytes[consumed].is_ascii_alphabetic() {
                    consumed += 1;
                }
                consumed = (consumed + tok.len()).min(bytes.len());
            }
            while consumed < bytes.len() && !bytes[consumed].is_ascii_alphabetic() {
                consumed += 1;
            }
            consumed
        };

        // QP01 + D15 + EVO01: Rank strictly by (tier, score) with time-decayed self-evolution boosts,
        // per-app domain affinity, implicit correction demotions, and symbol/emoji Top-1 protection!
        let full_key = if syllables.is_empty() {
            String::new()
        } else {
            syllables.join(" ")
        };
        let now_day = crate::evolution::today_epoch_day();
        let is_non_cjk_symbol = |s: &str| -> bool {
            !s.is_empty()
                && !s.is_ascii()
                && !s.chars().any(is_cjk_unified_ideograph)
                && !s.chars().any(|c| (0x3040..=0x30FF).contains(&(c as u32)))
        };
        let has_exact_cn_full = !full_key.is_empty()
            && (lex
                .by_full_py
                .get(full_key.as_str())
                .is_some_and(|l| l.iter().any(|(t, _)| !is_non_cjk_symbol(t)))
                || lm.is_some_and(|s| !s.lookup_py(full_key.as_str(), syllables.len() as u8, 1).is_empty()));

        let mut scored: Vec<(String, u8, u64, usize)> = Vec::new();
        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut push_cand = |raw_text: &str, mut tier: u8, mut base_score: u64, consumed: usize, preconverted: bool| {
            let text = if self.is_traditional && !preconverted {
                convert_s2tw(raw_text)
            } else {
                raw_text.to_string()
            };
            if !inp.emoji_enabled && text.chars().any(|c| (c as u32) >= 0x1F000) {
                return;
            }
            // SYM01: Non-CJK symbols/math/emojis (`©`, `∑`, `Δ`, `🇹🇼`) stay easily reachable (#2..#5)
            // but NEVER hijack Top-1 from a real CJK word when real Chinese candidates exist!
            if is_non_cjk_symbol(&text) && tier >= 5 {
                if has_exact_cn_full || (!is_shuangpin && tier == 5) {
                    tier = 4;
                    base_score = base_score.min(500_000);
                }
            }
            // A10 + EVO01: Lookup decayed user_freq using canonical Simplified key (with legacy raw fallback)
            let simp_key = if self.is_ja_mode {
                text.as_str()
            } else if self.is_traditional && preconverted {
                ""
            } else if !self.is_traditional {
                raw_text
            } else {
                raw_text
            };
            let simp_owned = if simp_key.is_empty() {
                Some(to_simplified_lookup_key(&text))
            } else {
                None
            };
            let lk = simp_owned.as_deref().unwrap_or(simp_key);
            let mut uf_eff = self.evolution.decayed_user_freq(&self.user_freq, lk, now_day);
            if uf_eff == 0.0 && lk != text.as_str() {
                uf_eff = self.evolution.decayed_user_freq(&self.user_freq, &text, now_day);
            }
            let user_boost = (uf_eff * 50_000.0).min(5_000_000.0) as u64;
            let app_cnt = self.evolution.app_word_count(&self.active_app_key, lk);
            let app_boost = if app_cnt > 0 {
                (((app_cnt as f64 + 1.0).ln() * 90_000.0) as u64).min(450_000)
            } else {
                0
            };
            let demo = if !full_key.is_empty() && consumed == match_consume {
                self.evolution.demotion_penalty(full_key.as_str(), lk, now_day)
            } else {
                0.0
            };
            let mut total_score = base_score.saturating_add(user_boost).saturating_add(app_boost);
            if demo > 0.1 {
                let demote_amt = (demo * 260_000.0).min(3_000_000.0) as u64;
                total_score = total_score.saturating_sub(demote_amt);
                if demo >= 2.0 && tier == 6 {
                    tier = 5;
                }
            }
            if let Some(&idx) = seen.get(&text) {
                let entry = &mut scored[idx];
                if (tier, total_score) > (entry.1, entry.2) {
                    entry.1 = tier;
                    entry.2 = total_score;
                    entry.3 = consumed;
                }
            } else {
                let idx = scored.len();
                seen.insert(text.clone(), idx);
                scored.push((text, tier, total_score, consumed));
            }
        };

        // 0. Local Self-Evolution synthesized OOV/personal phrases (`builtin_user_evolution.json`)
        if !full_key.is_empty() {
            if let Some(list) = self.evolution.phrases.get(full_key.as_str()) {
                for lp in list.iter().take(4) {
                    let eff = crate::evolution::decay_weight(lp.count, lp.last_day, now_day);
                    if eff > 0.05 {
                        // OOV phrases or repeated (>=2) personal phrases immediately earn Tier 6 Top-1 eligibility!
                        let evo_tier = if !has_exact_cn_full || lp.count >= 2 { 6 } else { 5 };
                        let evo_score = (600_000.0 + eff * 220_000.0).min(8_000_000.0) as u64;
                        push_cand(&lp.word, evo_tier, evo_score, match_consume, false);
                    }
                }
            }
        }

        // 1. Direct exact joined lookup (tier 6: builtin core + user-enabled Wanxiang specialty dicts)
        if let Some(list) = lex.by_joined.get(&lower) {
            for (t, wt) in list.iter().take(48) {
                if is_shuangpin && !t.chars().any(|c| c.is_ascii_alphabetic() || c == '@' || c == ':') {
                    continue;
                }
                // In Chinese mode, if an exact multi-syllable Chinese dictionary word matches all-lowercase input
                // (e.g. `bilibili` -> `哔哩哔哩`), rank Chinese #1 and keep ASCII brand (`Bilibili`) cleanly at tier 2!
                let is_pure_ascii_word = t.is_ascii();
                let tier = if is_pure_ascii_word && has_exact_cn_full { 2 } else { 6 };
                push_cand(t, tier, *wt as u64, full_len, false);
            }
        }
        if !is_shuangpin {
            if let Some(iter) = self.extra_dicts.lookup_joined(&lower) {
                for (t, wt) in iter.take(48) {
                    push_cand(t, 6, wt as u64, full_len, false);
                }
            }
        }
        if !full_key.is_empty() {
            if let Some(iter) = self.extra_dicts.lookup_full_py(full_key.as_str()) {
                for (t, wt) in iter.take(48) {
                    push_cand(t, 6, wt as u64, match_consume, false);
                }
            }
        }

        // 2. Exact full syllable sequence lookup (tier 6; merge core TSV + zero-copy CC-BY-4.0 LmStore!)
        if !full_key.is_empty() {
            if let Some(list) = lex.by_full_py.get(full_key.as_str()) {
                for (t, wt) in list.iter().take(96) {
                    push_cand(t, 6, *wt as u64, match_consume, false);
                }
            }
            if let Some(store) = lm {
                for (t, wt) in store.lookup_py(full_key.as_str(), syllables.len() as u8, 120) {
                    push_cand(t, 6, wt, match_consume, false);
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
                            push_cand(t, 5, *wt as u64, match_consume, false);
                        }
                    }
                }
            }

            // 3. Last-syllable initial match (tier 4; SP07: supports 1-char initials AND 2-char zh/ch/sh!)
            let allow_last_init = inp.last_initial_enabled || (!is_shuangpin && inp.super_jianpin);
            if syllables.len() >= 2 {
                let last = syllables.last().unwrap();
                let is_valid_initial = (last.len() == 1 && last.chars().all(|c| c.is_ascii_alphabetic()))
                    || matches!(last.as_str(), "zh" | "ch" | "sh");
                if is_valid_initial && allow_last_init {
                    let prefix_str = syllables[..syllables.len() - 1].join(" ");
                    let want_prefix = format!("{prefix_str} {last}");
                    let want_syls = syllables.len() as u16;
                    let strict_zcs = is_shuangpin && matches!(last.as_str(), "z" | "c" | "s");
                    let start = lex
                        .by_full_py_top
                        .partition_point(|e| e.0 < want_prefix.as_str());
                    let mut matches: Vec<(&'static str, u32)> = Vec::new();
                    for &(k, syl_cnt, t, wt) in &lex.by_full_py_top[start..] {
                        if !k.starts_with(want_prefix.as_str()) {
                            break;
                        }
                        if syl_cnt != want_syls {
                            continue;
                        }
                        if strict_zcs && k.as_bytes().get(want_prefix.len()) == Some(&b'h') {
                            continue;
                        }
                        matches.push((t, wt));
                    }
                    if let Some(store) = lm {
                        if !strict_zcs && last.len() == 1 && syllables.len() <= 4 {
                            for (t, wt) in store.lookup_tail_init(&want_prefix, syllables.len() as u8, 12) {
                                matches.push((t, wt.min(u32::MAX as u64) as u32));
                            }
                        }
                    }
                    matches.sort_unstable_by(|a, b| b.1.cmp(&a.1));
                    // Tier 5 so exact full-phrase trailing-initial words (e.g. `今天`/`明天`/`因为`/`双拼`/`中国人`)
                    // stay above composed single-char Viterbi phrases!
                    for (t, wt) in matches.into_iter().take(12) {
                        push_cand(t, 5, (wt as u64).saturating_add(2_000_000), match_consume, false);
                    }
                }
            }

            // 3b. Direct compound Chinese numeral composer (`三百二十`, `三百七十五`, `一千零八十`, `两万五千三百`, `九十八`, `九十九`)
            // Tier 6 for >=3-syllable exact compound numerals so `九十八` cleanly beats accidental `就是吧` while
            // 2-syllable homophones (`其实`/`就是`/`而是`) remain 100% untouched!
            if let Some(num_phrase) = Self::try_compose_chinese_numeral(&syllables) {
                push_cand(&num_phrase, 6, 2_200_000, match_consume, false);
            }

            // 4. Offline Viterbi DP multi-word sentence decoder with unigram log-prob + bigram LM (tier 5)
            // + trailing-initial completion (`womkt` -> `我明天`, `womktmq` -> `我明天去`) + prefix DP sentences!
            // TW01: decode_viterbi_sentences_ex already applies per-word S2TW; pass preconverted=true so
            // cross-word pairs (e.g. 選手|表現) are NEVER double-converted into 選手錶現!
            let (viterbi_sents, viterbi_prefixes) = if syllables.len() >= 2 {
                self.decode_viterbi_sentences_ex(
                    &syllables,
                    lex,
                    allow_last_init,
                    !is_shuangpin && inp.super_jianpin,
                    is_shuangpin,
                    None,
                )
            } else {
                (Vec::new(), Vec::new())
            };
            let last_syl_is_initial = allow_last_init
                && syllables.last().is_some_and(|s| {
                    (s.len() == 1 && s.as_bytes()[0].is_ascii_lowercase())
                        || matches!(s.as_str(), "zh" | "ch" | "sh")
                });
            let had_full_viterbi = !viterbi_sents.is_empty();
            // On long unattested >=4-syllable sequences (e.g. `bc'er'ke'ia'jb`), keep only the single
            // best full Viterbi sentence so near-identical gibberish chains never bury real prefix words & chars!
            let max_viterbi_emit = if syllables.len() >= 4 { 1 } else { viterbi_sents.len() };
            for (vi, sent) in viterbi_sents.into_iter().take(max_viterbi_emit).enumerate() {
                push_cand(
                    &sent,
                    5,
                    1_500_000u64.saturating_sub(vi as u64 * 200_000),
                    match_consume,
                    self.is_traditional,
                );
            }
            // Emit synthetic DP prefix sentences ONLY when tail is a trailing initial (`womkt` -> `我明/我命/我名`,
            // `womktmq` -> `我明天`) or when full DP failed (typo tail). Never emit fake multi-char gibberish
            // prefixes (`包而可查`, `包而可`, `报而可`) on complete multi-syllable input!
            if !had_full_viterbi || last_syl_is_initial {
                for (p_rank, (span, sents)) in viterbi_prefixes.into_iter().take(1).enumerate() {
                    let consumed = prefix_raw_bytes(span);
                    let p_tier = if !had_full_viterbi && p_rank == 0 {
                        4
                    } else {
                        3
                    };
                    for (si, sent) in sents.into_iter().take(3).enumerate() {
                        push_cand(
                            &sent,
                            p_tier,
                            900_000u64.saturating_sub(si as u64 * 120_000),
                            consumed,
                            self.is_traditional,
                        );
                    }
                }
            }
        }

        // 5. Quanpin Super-Jianpin (exact full-input initial phrase like `smsh -> 什么时候`, `bhys -> 不好意思`, `zgr -> 中国人`)
        // Ranks above composed multi-initial Viterbi (tier 5 + 1.6M when not a single complete syllable) while staying below exact full-syllable words (tier 6)!
        if !is_shuangpin && inp.super_jianpin && lower.len() >= 2 && lower.chars().all(|c| c.is_ascii_alphabetic()) {
            let is_pure_abbrev = !lex.valid_syllables.contains(lower.as_str())
                && !syllables.iter().all(|s| lex.valid_syllables.contains(s.as_str()));
            let (init_tier, init_base) = if is_pure_abbrev { (5u8, 1_600_000u64) } else { (3u8, 0u64) };
            if let Some(list) = lex.by_initials.get(&lower) {
                for (t, wt) in list.iter().take(12) {
                    push_cand(t, init_tier, (*wt as u64).saturating_add(init_base), full_len, false);
                }
            }
            if let Some(store) = lm {
                for (t, wt) in store.lookup_init(&lower, 12) {
                    push_cand(t, init_tier, wt.saturating_add(init_base), full_len, false);
                }
            }
        }

        // 5b. Clean English/brand dictionary candidates from zero-copy LmStore (`github -> GitHub`, `docker -> Docker`)
        if lower.len() >= 3 && lower.bytes().all(|b| b.is_ascii_lowercase()) {
            if let Some(store) = lm {
                if let Some((disp, is_brand, wt)) = store.lookup_en_exact(&lower) {
                    let all_valid_cn = !syllables.is_empty()
                        && match_consume == full_len
                        && syllables.iter().all(|s| lex.valid_syllables.contains(s.as_str()));
                    let en_tier = if !all_valid_cn {
                        6
                    } else if is_brand {
                        2
                    } else {
                        1
                    };
                    let out_disp = if inp.brand_case_autocorrect { disp } else { self.raw_buffer.as_str() };
                    push_cand(out_disp, en_tier, wt.max(50_000), full_len, true);
                }
            }
        }

        // 6. Real dictionary prefix words (span 2..3) & FULL single-character depth (span 1, up to 120 chars!)
        // so typing any long/unknown phrase (`bc'er'ke'ia'jb`) immediately surfaces real prefix words + ALL
        // single characters of syllable #1 (matching native iOS Chinese IME, never truncated at 6 chars!).
        if syllables.len() >= 2 {
            for span in (1..syllables.len().min(4)).rev() {
                let key = syllables[..span].join(" ");
                let consumed = prefix_raw_bytes(span);
                let take_lim = if span == 1 { 120 } else { 16 };
                let tier = if span >= 3 { 3 } else if span == 2 { 2 } else { 1 };
                if let Some(list) = self.evolution.phrases.get(key.as_str()) {
                    for lp in list.iter().take(4) {
                        push_cand(&lp.word, tier, (lp.count as u64).saturating_mul(25_000).saturating_add(50_000), consumed, false);
                    }
                }
                if let Some(iter) = self.extra_dicts.lookup_full_py(key.as_str()) {
                    for (t, wt) in iter.take(take_lim.min(24)) {
                        push_cand(t, tier, (wt as u64).saturating_add(500), consumed, false);
                    }
                }
                if let Some(list) = lex.by_full_py.get(key.as_str()) {
                    for (t, wt) in list.iter().take(take_lim) {
                        push_cand(t, tier, *wt as u64, consumed, false);
                    }
                }
                if let Some(store) = lm {
                    for (t, wt) in store.lookup_py(key.as_str(), span as u8, take_lim) {
                        push_cand(t, tier, wt, consumed, false);
                    }
                }
            }
        } else if syllables.len() == 1 {
            let s0 = &syllables[0];
            if s0.len() == 1 || (is_shuangpin && matches!(s0.as_str(), "zh" | "ch" | "sh")) {
                // R22: In Shuangpin mode, flat-tongue z/c/s are strictly distinct from retroflex zh/ch/sh (v/i/u)!
                let strict_sp_chars: Option<&[&str]> = if is_shuangpin {
                    match s0.as_str() {
                        "z" => Some(&["在", "自", "做", "总", "最", "再"]),
                        "c" => Some(&["从", "次", "此", "才", "错", "菜"]),
                        "s" => Some(&["四", "所", "三", "算", "送", "岁"]),
                        _ => None,
                    }
                } else {
                    None
                };
                if let Some(chars) = strict_sp_chars {
                    for (idx, c) in chars.iter().enumerate() {
                        push_cand(c, 4, 1_000_000 - (idx as u64 * 1000), match_consume, false);
                    }
                } else {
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
                        ("zh", &["这", "中", "只", "主", "知", "正"]),
                        ("ch", &["出", "成", "吃", "车", "长", "常"]),
                        ("sh", &["是", "上", "说", "时", "生", "事"]),
                    ];
                    for (k, chars) in common_initial {
                        if *k == s0.as_str() {
                            for (idx, c) in chars.iter().enumerate() {
                                push_cand(c, 4, 1_000_000 - (idx as u64 * 1000), match_consume, false);
                            }
                        }
                    }
                }
            }
        }

        drop(push_cand);
        // 6b. Passive Sogou-style Chinese Name assist (tier 2) ONLY when ALL 2-3 syllables are complete
        // valid syllables (never on trailing initials like `jbtmw` / `ufmeu`!), no exact full dictionary
        // phrase matched, and the leading 2 syllables aren't an everyday non-name phrase (like 今天/什么/你好/中国).
        let all_complete_syls = syllables
            .iter()
            .all(|s| lex.valid_syllables.contains(s.as_str()));
        let lead2_is_common_phrase = syllables.len() == 3 && {
            let lead2 = format!("{} {}", syllables[0], syllables[1]);
            lex.by_full_py
                .get(lead2.as_str())
                .and_then(|l| l.first())
                .map(|&(_, wt)| wt >= 15_000)
                .unwrap_or(false)
                && !crate::special_modes::is_compound_surname_pair(&syllables[0], &syllables[1])
        };
        if !self.is_ja_mode
            && (syllables.len() == 2 || syllables.len() == 3)
            && all_complete_syls
            && !lead2_is_common_phrase
            && crate::special_modes::is_common_surname_syllable(&syllables[0])
            && !scored.iter().any(|(_, tier, _, _)| *tier >= 6)
        {
            let passive_names = crate::special_modes::generate_ranked_names(
                &syllables,
                self,
                self.is_traditional,
                2,
            );
            for (ni, name) in passive_names.into_iter().enumerate() {
                if !seen.contains_key(&name) {
                    let boost = self.user_freq.get(&name).copied().unwrap_or(0) as u64 * 50_000;
                    seen.insert(name.clone(), scored.len());
                    scored.push((
                        name,
                        2,
                        80_000u64.saturating_sub(ni as u64 * 10_000).saturating_add(boost),
                        match_consume,
                    ));
                }
            }
        }

        // QP01/QP02/QP04: Sort strictly by (tier desc, score desc), inject clean emoji hint at #2 when enabled,
        // apply Xiaohe aux shape filtering (AUX01B), keep up to 160/96, and preserve raw ASCII fallback!
        scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)));
        if inp.emoji_enabled && xiaohe_aux_suffix.is_none() && !scored.is_empty() {
            if let Some(store) = lm {
                let top_text = scored[0].0.clone();
                let top_key = if self.is_traditional {
                    to_simplified_lookup_key(&top_text)
                } else {
                    top_text
                };
                if let Some(em) = store.lookup_emoji(&top_key) {
                    if !scored.iter().any(|(t, _, _, _)| t == em) {
                        let insert_pos = scored.len().min(1);
                        let (t0, s0, c0) = (scored[0].1, scored[0].2.saturating_sub(1), scored[0].3);
                        scored.insert(insert_pos, (em.to_string(), t0, s0, c0));
                    }
                }
            }
        }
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
        let has_exact_match = scored.iter().any(|(_, tier, _, _)| *tier >= 6);
        let show_chaifen = self.chaifen_on;
        let max_keep = if self.continuous_candidates { 160 } else { 96 };
        let mut items: Vec<(CandidateItem, usize)> = scored
            .into_iter()
            .take(max_keep)
            .map(|(text, _, _, consumed)| {
                let comment = if show_chaifen && text.chars().count() == 1 {
                    text.chars()
                        .next()
                        .and_then(|ch| lex.xiaohe_aux.get(&ch))
                        .map(|codes| codes.split(',').next().unwrap_or(codes).to_string())
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                (
                    CandidateItem {
                        text,
                        comment,
                        kind: "native".into(),
                        is_pinned: false,
                    },
                    consumed,
                )
            })
            .collect();
        // RAW01 + Never-Empty UX:
        // - When Xiaohe aux filtering is active (e.g. `woZZ`) and yields 0 matches, keep empty (RAW01/PUNC01).
        // - When normal typing yields real Chinese candidates, append `raw_buffer` at tail with `raw_fallback_idx`
        //   so prefs deleting all real words still strips the orphan tail (RAW01).
        // - When normal typing yields 0 Chinese matches (e.g. `qwerty`, `github`, `vscode`), offer `raw_buffer`
        //   directly (matching Sogou/iOS/Gboard/librime) so the candidate bar never goes awkwardly blank!
        let mut raw_fallback_idx = None;
        if !items.is_empty() && !items.iter().any(|(c, _)| c.text == self.raw_buffer) {
            let incomplete_non_tail = syllables
                .iter()
                .take(syllables.len().saturating_sub(1))
                .any(|s| !lex.valid_syllables.contains(s.as_str()));
            let only_multi_init_or_prefix = lower.len() >= 4
                && lower.bytes().all(|b| b.is_ascii_lowercase())
                && incomplete_non_tail
                && !lex.by_joined.contains_key(&lower)
                && !lex.by_initials.contains_key(&lower)
                && !has_exact_match;
            if only_multi_init_or_prefix {
                let pos = items.len().min(3);
                raw_fallback_idx = Some(pos);
                items.insert(
                    pos,
                    (
                        CandidateItem {
                            text: self.raw_buffer.clone(),
                            comment: String::new(),
                            kind: "native".into(),
                            is_pinned: false,
                        },
                        full_len,
                    ),
                );
            } else {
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
        } else if items.is_empty()
            && xiaohe_aux_suffix.is_none()
            && !self.raw_buffer.is_empty()
            && !crate::is_active_url_prefix(&lower)
            && !(is_shuangpin && !inp.last_initial_enabled && self.raw_buffer.len() == 1)
        {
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
        (preedit, items, Vec::new(), raw_fallback_idx)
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
        let _shift = (mask & (1 << 0)) != 0;
        let alt = (mask & (1 << 3)) != 0;

        if is_release {
            return (false, None);
        }

        // Accent picker hotkey is dispatched centrally by XingYuCore::process_key_mapped (settings.hotkeys.accent_picker)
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
                    // Backspace (in T9 mode, unlock a trailing locked syllable `ni'` back to its digits `64`!)
                    if self.raw_is_t9 && self.is_t9_active(settings) && self.raw_buffer.ends_with('\'') {
                        let without_sep = &self.raw_buffer[..self.raw_buffer.len() - 1];
                        let seg_start = without_sep.rfind('\'').map(|i| i + 1).unwrap_or(0);
                        let last_seg = &without_sep[seg_start..];
                        if !last_seg.is_empty() && last_seg.bytes().all(|b| b.is_ascii_lowercase()) {
                            let digits = pinyin_to_t9_digits(last_seg);
                            self.raw_buffer.truncate(seg_start);
                            self.raw_buffer.push_str(&digits);
                            self.page_no = 0;
                            self.highlighted_index = 0;
                            return (true, None);
                        }
                    }
                    self.raw_buffer.pop();
                    if self.raw_buffer.is_empty() {
                        self.raw_is_t9 = false;
                    }
                    self.page_no = 0;
                    self.highlighted_index = 0;
                    return (true, None);
                }
                0xFF0D => {
                    // Enter (default commit_raw; commit_first/clear handled in XingYuCore)
                    // PR04: Raw ASCII commit breaks previous Chinese/Japanese prediction & bigram chain!
                    let raw = self.raw_buffer.clone();
                    self.clear();
                    self.last_committed_word.clear();
                    self.recent_context.clear();
        self.editor_context.clear();
                    self.last_committed_learnable = false;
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

            let ch_opt = if (0x21..=0x7E).contains(&keycode) {
                Some((keycode as u8) as char)
            } else {
                None
            };
            let is_url_cont_paging_guard = ch_opt
                .map(|c| {
                    settings.input.url_email_completion
                        && crate::looks_like_url_or_email(&self.raw_buffer, c)
                })
                .unwrap_or(false);

            // JP04 + B06: In Japanese mode, '-' is 'ー'; in URL/email continuation, '-'/'='/'.' are literal!
            if !is_url_cont_paging_guard
                && settings.hotkeys.page_minus_equal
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
            if !is_url_cont_paging_guard
                && settings.hotkeys.page_comma_period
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
            if !is_url_cont_paging_guard
                && settings.hotkeys.page_brackets
                && !settings.input.partial_commit_brackets
                && (keycode == b'[' as i32 || keycode == b']' as i32)
            {
                if keycode == b'[' as i32 && self.page_no > 0 {
                    self.page_no -= 1;
                    self.highlighted_index = 0;
                } else if keycode == b']' as i32 {
                    let total = total_len();
                    if (self.page_no + 1) * page_size < total {
                        self.page_no += 1;
                        self.highlighted_index = 0;
                    }
                }
                return (true, None);
            }
        }

        // T9 9-key Chinese digit input ('2'..'9' build syllables, '1' inserts manual separator '\'' while composing)
        if self.is_t9_active(settings) {
            if (b'2' as i32..=b'9' as i32).contains(&keycode) {
                if !self.raw_buffer.is_empty() && !self.raw_is_t9 {
                    return (true, None);
                }
                if self.raw_buffer.len() >= 48 {
                    return (true, None);
                }
                self.raw_is_t9 = true;
                self.raw_buffer.push((keycode as u8) as char);
                self.page_no = 0;
                self.highlighted_index = 0;
                return (true, None);
            }
            if keycode == b'1' as i32 && self.raw_is_t9 && !self.raw_buffer.is_empty() {
                if !self.raw_buffer.ends_with('\'') && self.raw_buffer.len() < 48 {
                    self.raw_buffer.push('\'');
                    self.page_no = 0;
                    self.highlighted_index = 0;
                }
                return (true, None);
            }
            // T902: Never mix raw ASCII letters into an active T9 composition buffer
            if self.raw_is_t9 && (0x21..=0x7E).contains(&keycode) {
                return (true, None);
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
            let raw_lower = self.raw_buffer.to_ascii_lowercase();
            let valid_email_local_prefix = !raw_lower.is_empty()
                && !raw_lower.contains('@')
                && raw_lower
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'));
            // R09a: When '.' / '-' paging hotkeys are disabled, allow them in email local-part too!
            let is_nonpaging_email_sep = settings.input.url_email_completion
                && valid_email_local_prefix
                && ((ch == '.' && !settings.hotkeys.page_comma_period)
                    || (ch == '-' && !settings.hotkeys.page_minus_equal));
            let is_url_cont = settings.input.url_email_completion
                && !self.raw_buffer.is_empty()
                && (crate::looks_like_url_or_email(&self.raw_buffer, ch)
                    || is_nonpaging_email_sep
                    || (ch.is_ascii_digit()
                        && (crate::is_active_url_email_or_ident(&raw_lower, self.is_ja_mode)
                            || crate::is_email_digit_local_stem(
                                &self.raw_buffer,
                                &raw_lower,
                                &settings.input.input_mode,
                                &settings.input.shuangpin_scheme,
                            ))));
            let is_mixed_en_sym = !self.raw_buffer.is_empty()
                && (matches!(ch, '+' | '#' | '-')
                    || (ch.is_ascii_digit()
                        && self.raw_buffer.bytes().all(|b| {
                            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'+' | b'#' | b'/')
                        })))
                && self.raw_buffer.bytes().any(|b| b.is_ascii_uppercase());
            if ch.is_ascii_alphabetic()
                || is_sp_semi
                || is_xiaohe_slash_aux
                || is_url_cont
                || is_mixed_en_sym
                || (ch == '\'' && !self.raw_buffer.is_empty())
                || (self.is_ja_mode && ch == '-' && !self.raw_buffer.is_empty())
            {
                if !self.raw_buffer.is_empty() || ch.is_ascii_alphabetic() {
                    // RAW02 + R09c: Use 256-byte cap for active URLs/emails/idents (RFC 5321 max 254B) and 64-byte cap for pinyin!
                    let max_buf_len = if settings.input.url_email_completion
                        && (crate::is_active_url_email_or_ident(&raw_lower, self.is_ja_mode) || is_url_cont)
                    {
                        256
                    } else {
                        64
                    };
                    if self.raw_buffer.len() >= max_buf_len {
                        return (true, None);
                    }
                    self.raw_buffer.push(ch);
                    self.page_no = 0;
                    self.highlighted_index = 0;
                    return (true, None);
                }
            }

            // Chinese / Japanese punctuation when idle (PU01: separate single/double quotes; PU02: isolated JP punct; PR03 + D06: reset prediction & volatile evolution context)
            if self.raw_buffer.is_empty() && !self.is_ascii_punct {
                if self.is_ja_mode {
                    if let Some(p) = japanese_punctuation(ch) {
                        self.reset_prediction_context();
                        return (true, Some(p.to_string()));
                    }
                    if self.is_full_shape {
                        self.reset_prediction_context();
                        return (true, Some(to_full_width(ch).to_string()));
                    }
                    // PR04: Any idle printable ASCII pass-through (digits, uppercase, punct) breaks prediction & evolution chain!
                    self.reset_prediction_context();
                    return (false, None);
                }
                if ch == '"' {
                    self.double_quote_open = !self.double_quote_open;
                    self.reset_prediction_context();
                    return (true, Some(if self.double_quote_open { "“" } else { "”" }.into()));
                }
                if ch == '\'' {
                    self.single_quote_open = !self.single_quote_open;
                    self.reset_prediction_context();
                    return (true, Some(if self.single_quote_open { "‘" } else { "’" }.into()));
                }
                if let Some(p) = chinese_punctuation(ch) {
                    self.reset_prediction_context();
                    return (true, Some(p.to_string()));
                }
            }
            // PU03: Apply full-width conversion when idle + full_shape enabled
            if self.raw_buffer.is_empty() && self.is_full_shape {
                self.reset_prediction_context();
                return (true, Some(to_full_width(ch).to_string()));
            }
            // PR04 + D06: Any idle printable ASCII pass-through (digits, uppercase, half-width punct) resets prediction & evolution context!
            if self.raw_buffer.is_empty() {
                self.reset_prediction_context();
            }
        }
        if keycode == 0x20 && self.raw_buffer.is_empty() {
            self.reset_prediction_context();
            if self.is_full_shape {
                return (true, Some("\u{3000}".to_string()));
            }
        }

        (false, None)
    }

    /// Map a printable ASCII punctuation character to its active Chinese/Japanese/ASCII output string,
    /// maintaining paired quote toggles cleanly (used for smart punctuation auto-commit while composing).
    pub fn map_punctuation_for_commit(&mut self, ch: char) -> Option<String> {
        if self.is_ascii_punct {
            return if self.is_full_shape {
                Some(to_full_width(ch).to_string())
            } else {
                Some(ch.to_string())
            };
        }
        if self.is_ja_mode {
            if let Some(p) = japanese_punctuation(ch) {
                return Some(p.to_string());
            }
            return if self.is_full_shape {
                Some(to_full_width(ch).to_string())
            } else {
                Some(ch.to_string())
            };
        }
        if ch == '"' {
            self.double_quote_open = !self.double_quote_open;
            return Some(if self.double_quote_open { "“" } else { "”" }.into());
        }
        if ch == '\'' {
            self.single_quote_open = !self.single_quote_open;
            return Some(if self.single_quote_open { "‘" } else { "’" }.into());
        }
        if let Some(p) = chinese_punctuation(ch) {
            return Some(p.to_string());
        }
        if self.is_full_shape {
            return Some(to_full_width(ch).to_string());
        }
        Some(ch.to_string())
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
        let (_, all, _, _) = self.build_all_candidates(settings);
        if let Some((chosen, consumed)) = all.get(index) {
            let out = chosen.text.clone();
            let chosen_kind = chosen.kind.clone();
            let consumed = (*consumed).min(self.raw_buffer.len());
            let top1_info = all.first().map(|(c, cons)| (c.text.clone(), (*cons).min(self.raw_buffer.len())));
            let raw_before = self.raw_buffer.clone();
            let is_full_consume = consumed == 0 || consumed >= raw_before.len();
            let can_evolve = !self.ephemeral_no_learn
                && !self.is_ja_mode
                && chosen_kind != "raw_url"
                && settings.input.learn_freq
                && settings.input.learn_new_word;

            // Decode exact consumed syllable sequence for self-evolution (auto-phrase synthesis & implicit correction)
            let consumed_syls: Vec<String> = if can_evolve && !self.raw_is_t9 {
                let slice = if consumed > 0 && consumed <= raw_before.len() {
                    &raw_before[..consumed]
                } else {
                    raw_before.as_str()
                };
                let slice_low = slice.to_ascii_lowercase();
                if slice_low.bytes().all(|b| b.is_ascii_lowercase() || b == b'\'') {
                    if settings.input.input_mode == "shuangpin" {
                        decode_shuangpin(&settings.input.shuangpin_scheme, &slice_low, false).0
                    } else {
                        segment_quanpin(&slice_low)
                    }
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };

            let out_simp = if self.is_ja_mode {
                out.clone()
            } else {
                to_simplified_lookup_key(&out)
            };
            let now_ms = chrono::Utc::now().timestamp_millis();
            let now_day = crate::evolution::today_epoch_day();

            // EVO02: Implicit negative feedback (non-Top-1 pick on same full-code span) & Backspace-retype correction
            if can_evolve && !consumed_syls.is_empty() && consumed_syls.len() == out_simp.chars().count() {
                let py_key = consumed_syls.join(" ");
                // 1. Check Backspace-undo + immediate retype correction
                if let Some((ref pen_py, ref erased_word, pen_ms)) = self.pending_retype.clone() {
                    if now_ms.saturating_sub(pen_ms) <= 20_000 && pen_py == &py_key && erased_word != &out_simp {
                        if self.evolution.record_demotion(&py_key, erased_word, 3, now_day) {
                            self.dirty_evolution = true;
                            self.async_evolution_pending = true;
                            self.async_evolution_seq = 0;
                        }
                        self.record_freq_delta(&out, 3, settings.input.learn_freq);
                        if crate::evolution::is_safe_cjk_phrase(&out_simp) {
                            if self.evolution.record_phrase(&py_key, &out_simp, 2, now_day) {
                                self.dirty_evolution = true;
                                self.async_evolution_pending = true;
                                self.async_evolution_seq = 0;
                            }
                        }
                    }
                    self.pending_retype = None;
                }
                // 2. Non-Top-1 explicit selection over skipped Top-1 on the exact same span
                if index > 0 {
                    if let Some((ref top1_text, top1_cons)) = top1_info {
                        let top1_simp = to_simplified_lookup_key(top1_text);
                        if top1_cons == consumed
                            && top1_simp != out_simp
                            && crate::evolution::is_safe_cjk_word(&top1_simp)
                            && crate::evolution::is_safe_cjk_word(&out_simp)
                        {
                            if self.evolution.record_demotion(&py_key, &top1_simp, 1, now_day) {
                                self.dirty_evolution = true;
                                self.async_evolution_pending = true;
                                self.async_evolution_seq = 0;
                            }
                            if self.evolution.clear_demotion(&py_key, &out_simp) {
                                self.dirty_evolution = true;
                                self.async_evolution_pending = true;
                                self.async_evolution_seq = 0;
                            }
                            // Extra +1 boost so non-Top-1 choice climbs decisively
                            self.record_freq_delta(&out, 1, settings.input.learn_freq);
                        }
                    }
                } else if self.evolution.clear_demotion(&py_key, &out_simp) {
                    self.dirty_evolution = true;
                    self.async_evolution_pending = true;
                    self.async_evolution_seq = 0;
                }
            } else {
                self.pending_retype = None;
            }

            // RAW01: Never learn raw URL/email/identifier strings (which may carry auth tokens!)
            // into user_freq, user_bigrams, or next-word predictions; reset prediction chain!
            if chosen_kind == "raw_url" {
                self.last_committed_word.clear();
                self.recent_context.clear();
                self.editor_context.clear();
                self.last_committed_learnable = false;
                self.reset_volatile_evolution_session();
            } else {
                // D15: Defer async flush until AFTER EVO03 below so freq, bigrams, and evolution flush atomically together!
                self.record_external_commit_inner(&out, settings.input.learn_freq, settings.input.learn_new_word, false);
            }

            // EVO03: Auto-Phrase Synthesis from multi-segment partial commits AND rapid sequential commits (<=10s)
            if can_evolve
                && !consumed_syls.is_empty()
                && consumed_syls.len() == out_simp.chars().count()
                && crate::evolution::is_safe_cjk_word(&out_simp)
            {
                if !is_full_consume {
                    self.partial_syls.extend(consumed_syls.iter().cloned());
                    self.partial_text.push_str(&out_simp);
                    self.last_commit_trace = None;
                } else if !self.partial_text.is_empty() {
                    self.partial_syls.extend(consumed_syls.iter().cloned());
                    self.partial_text.push_str(&out_simp);
                    let synth_word = std::mem::take(&mut self.partial_text);
                    let synth_syls = std::mem::take(&mut self.partial_syls);
                    let synth_py = synth_syls.join(" ");
                    if crate::evolution::is_safe_cjk_phrase(&synth_word) {
                        if self.evolution.record_phrase(&synth_py, &synth_word, 2, now_day) {
                            self.dirty_evolution = true;
                            self.async_evolution_pending = true;
                            self.async_evolution_seq = 0;
                        }
                    }
                    self.prev_commit_syls = synth_syls;
                    self.prev_commit_word = synth_word.clone();
                    self.prev_commit_ms = now_ms;
                    self.last_commit_trace = Some(LastCommitTrace {
                        full_py: synth_py,
                        word_simp: synth_word.clone(),
                        char_len: synth_word.chars().count(),
                        at_ms: now_ms,
                        backspaces_seen: 0,
                    });
                } else {
                    // Check sequential commit synthesis within 10s (e.g. `保尔` + `柯察金` -> `保尔柯察金`, `星语` + `阁` -> `星语阁`)
                    if !self.prev_commit_word.is_empty()
                        && now_ms.saturating_sub(self.prev_commit_ms) <= 10_000
                    {
                        let combined_word = format!("{}{}", self.prev_commit_word, out_simp);
                        let combined_chars = combined_word.chars().count();
                        if (2..=8).contains(&combined_chars)
                            && crate::evolution::is_safe_cjk_phrase(&combined_word)
                            && self.prev_commit_syls.len() + consumed_syls.len() == combined_chars
                        {
                            let mut combined_syls = self.prev_commit_syls.clone();
                            combined_syls.extend(consumed_syls.iter().cloned());
                            let combined_py = combined_syls.join(" ");
                            if self.evolution.record_phrase(&combined_py, &combined_word, 1, now_day) {
                                self.dirty_evolution = true;
                                self.async_evolution_pending = true;
                                self.async_evolution_seq = 0;
                            }
                        }
                    }
                    let full_py = consumed_syls.join(" ");
                    self.prev_commit_syls = consumed_syls;
                    self.prev_commit_word = out_simp.clone();
                    self.prev_commit_ms = now_ms;
                    self.last_commit_trace = Some(LastCommitTrace {
                        full_py,
                        word_simp: out_simp.clone(),
                        char_len: out_simp.chars().count(),
                        at_ms: now_ms,
                        backspaces_seen: 0,
                    });
                }
            } else if is_full_consume {
                self.partial_syls.clear();
                self.partial_text.clear();
                self.prev_commit_syls.clear();
                self.prev_commit_word.clear();
                self.last_commit_trace = None;
            }

            if is_full_consume {
                self.maybe_enqueue_async_flush();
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
    ) -> (String, Vec<CandidateItem>, Vec<CandidateSource>, Vec<String>) {
        let schema_id = self.current_schema_id();
        let (preedit, all, t9_syllables, raw_fallback_idx) = self.build_all_candidates(settings);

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

        let max_merged = if self.continuous_candidates { 160 } else { 96 };
        let mut merged_cands: Vec<CandidateItem> = Vec::with_capacity(max_merged);
        let mut merged_sources: Vec<CandidateSource> = Vec::with_capacity(max_merged);
        let mut merged_seen: HashSet<String> = HashSet::with_capacity(ordered_non_ai.len().min(max_merged) + 8);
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
            if merged_cands.len() >= max_merged {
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
        (preedit, merged_cands, merged_sources, t9_syllables)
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
                    is_full_shape: self.is_full_shape,
                    is_traditional: self.is_traditional,
                    is_ja_mode: self.is_ja_mode,
                    chaifen_active: false,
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
                    t9_syllables: Vec::new(),
                    next_word_predictions: Vec::new(),
                    is_raw_passthrough: false,
                    digit_appends: false,
                },
                sources,
                "123456789".to_string(),
            );
        }

        let page_size = settings.input.page_size.clamp(5, 9) as usize;
        if self.raw_buffer.is_empty() {
            let next_word_predictions = self.next_word_predictions(settings);
            return (
                CompositionSnapshot {
                    schema_id,
                    mode_badge,
                    is_composing: false,
                    is_ascii_mode: self.is_ascii_mode,
                    is_ascii_punct: self.is_ascii_punct,
                    is_full_shape: self.is_full_shape,
                    is_traditional: self.is_traditional,
                    is_ja_mode: self.is_ja_mode,
                    chaifen_active: false,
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
                    t9_syllables: Vec::new(),
                    next_word_predictions,
                    is_raw_passthrough: false,
                    digit_appends: false,
                },
                Vec::new(),
                "123456789".to_string(),
            );
        }

        let (preedit, merged_cands, merged_sources, t9_syllables) =
            self.build_merged_candidates(settings, prefs, ai_candidates, custom_phrases);

        // Mobile continuous mode delivers ALL candidates (up to 160) in one stream for infinite vertical/horizontal scroll;
        // Desktop keeps clean pagination (`page_size = 5..=9`).
        let (eff_page_no, start, end, is_last_page) = if self.continuous_candidates {
            (0usize, 0usize, merged_cands.len(), true)
        } else {
            // UI01: Clamp page_no to valid last page whenever deletions shrink the candidate list!
            let max_page = merged_cands.len().saturating_sub(1) / page_size;
            let eff_page_no = self.page_no.min(max_page);
            let start = eff_page_no.saturating_mul(page_size);
            let end = start.saturating_add(page_size).min(merged_cands.len());
            let is_last_page = end >= merged_cands.len();
            (eff_page_no, start, end, is_last_page)
        };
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

        let final_preedit = if preedit.is_empty() {
            self.raw_buffer.clone()
        } else {
            preedit
        };
        let cursor_pos = final_preedit.len() as i32;

        let is_raw_passthrough = !self.raw_buffer.is_empty()
            && settings.input.url_email_completion
            && !crate::is_mixed_tech_sentence(&self.raw_buffer)
            && crate::is_active_url_email_or_ident(
                &self.raw_buffer.to_ascii_lowercase(),
                self.is_ja_mode,
            );

        (
            CompositionSnapshot {
                schema_id,
                mode_badge,
                is_composing: true,
                is_ascii_mode: self.is_ascii_mode,
                is_ascii_punct: self.is_ascii_punct,
                is_full_shape: self.is_full_shape,
                is_traditional: self.is_traditional,
                is_ja_mode: self.is_ja_mode,
                chaifen_active: self.chaifen_on,
                preedit: final_preedit,
                raw_input: self.raw_buffer.clone(),
                cursor_pos,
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
                t9_syllables,
                next_word_predictions: Vec::new(),
                is_raw_passthrough,
                digit_appends: is_raw_passthrough
                    || (settings.input.url_email_completion
                        && !self.is_ja_mode
                        && crate::is_email_digit_local_stem(
                            &self.raw_buffer,
                            &self.raw_buffer.to_ascii_lowercase(),
                            &settings.input.input_mode,
                            &settings.input.shuangpin_scheme,
                        )),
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
        assert_eq!(convert_s2tw("网络软件鼠标视频默认台湾输入法"), "網絡軟件鼠標視頻默認臺灣輸入法");
        assert_eq!(convert_s2tw("皇后皇太后后面以后"), "皇后皇太后後面以後");
        assert_eq!(convert_s2tw("代表发表理发发型见面面条手表干净干活家里公里"), "代表發表理髮髮型見面麵條手錶乾淨幹活家裡公里");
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

        // TW01 + TW05 + TW06: Complete S2TW conversion with boundary protection & >24-syllable greedy whole-sentence pass!
        assert_eq!(convert_s2tw("韩国阅读测试组织"), "韓國閱讀測試組織");
        assert_eq!(convert_s2tw("女生发消息"), "女生發消息");
        assert_eq!(convert_s2tw("男生发微信"), "男生發微信");
        assert_eq!(convert_s2tw("星期一只想睡觉"), "星期一只想睡覺");
        assert_eq!(convert_s2tw("星期一只喝水"), "星期一只喝水");
        assert_eq!(convert_s2tw("周一只喝水"), "周一只喝水");
        assert_eq!(convert_s2tw("周一只手洗衣服"), "周一只手洗衣服");
        assert_eq!(convert_s2tw("礼拜一只喝水"), "禮拜一只喝水");
        assert_eq!(convert_s2tw("五一只放一天假"), "五一只放一天假");
        assert_eq!(convert_s2tw("十一只休一天"), "十一只休一天");
        assert_eq!(convert_s2tw("大一只想睡觉"), "大一只想睡覺");
        assert_eq!(convert_s2tw("大一只花了一千元"), "大一只花了一千元");
        assert_eq!(convert_s2tw("高一只想学习"), "高一只想學習");
        assert_eq!(convert_s2tw("举高一只手"), "舉高一隻手");
        assert_eq!(convert_s2tw("养大一只猫"), "養大一隻貓");
        assert_eq!(convert_s2tw("养大一只松鼠"), "養大一隻松鼠");
        assert_eq!(convert_s2tw("十一只猫"), "十一隻貓");
        assert_eq!(convert_s2tw("十一只蝴蝶"), "十一隻蝴蝶");
        assert_eq!(convert_s2tw("伸出一只手"), "伸出一隻手");
        assert_eq!(convert_s2tw("星期一只有"), "星期一只有");
        assert_eq!(convert_s2tw("一只猫"), "一隻貓");
        assert_eq!(convert_s2tw("买了一只猫"), "買了一隻貓");
        assert_eq!(convert_s2tw("生发液"), "生髮液");
        assert_eq!(convert_s2tw("十一只穿山甲"), "十一隻穿山甲");
        assert_eq!(convert_s2tw("养大一只穿山甲"), "養大一隻穿山甲");
        assert_eq!(convert_s2tw("十一只穿一件衣服"), "十一只穿一件衣服");
        assert_eq!(convert_s2tw("皇后的故事"), "皇后的故事");
        assert_eq!(convert_s2tw("葡萄干的价格"), "葡萄乾的價格");
        assert_eq!(convert_s2tw("牛肉面的味道"), "牛肉麵的味道");
        {
            let mut tw_s = XingYuSettings::default();
            tw_s.input.schema_id = "wanxiang_pro_tw".into();
            eng.apply_settings(&tw_s, Some(false));
            // 27 syllables (>24 greedy path) ending with `niuroumian`
            let long_syls: Vec<String> = [
                "wo", "men", "jin", "tian", "zhong", "wu", "he", "peng", "you", "yi", "qi", "qu",
                "fan", "dian", "chi", "le", "yi", "wan", "re", "hu", "hu", "de", "da", "wan",
                "niu", "rou", "mian",
            ]
            .iter()
            .map(|x| (*x).to_string())
            .collect();
            let long_res = eng.decode_viterbi_sentences(&long_syls, lexicon());
            assert!(
                long_res.first().map(|x| x.ends_with("牛肉麵")).unwrap_or(false),
                "TW05 >24-syllable greedy path should convert 牛肉面 -> 牛肉麵: {:?}",
                long_res
            );
            eng.apply_settings(&s, Some(false));
        }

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

        // All 26 single letters `a..z` in Xiaohe Shuangpin with last_initial_enabled=true MUST show Chinese first!
        s.input.last_initial_enabled = true;
        for ch in 'a'..='z' {
            eng.clear();
            eng.process_key(ch as i32, 0, &s);
            let (snap, _, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
            let first = snap.candidates.first().map(|c| c.text.as_str()).unwrap_or("");
            assert!(
                first.chars().next().is_some_and(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)),
                "xiaohe single-letter `{ch}` must produce Chinese candidate first, got {:?}",
                snap.candidates.iter().take(4).map(|c| &c.text).collect::<Vec<_>>()
            );
        }

        // F2: Xiaohe `v` (zh) / `i` (ch) single-key lists must not contain wrong-initial chars (`在`/`从`)
        for (ch, bad) in [('v', "在"), ('i', "从")] {
            eng.clear();
            eng.process_key(ch as i32, 0, &s);
            let (snap, _, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
            assert!(
                !snap.candidates.iter().take(6).any(|c| c.text == bad),
                "xiaohe `{ch}` common_initial must not contain `{bad}`: {:?}",
                snap.candidates.iter().take(6).map(|c| &c.text).collect::<Vec<_>>()
            );
        }

        // F1: Quanpin `zh`/`ch`/`sh` must let super_jianpin 2-char words (tier 3) beat single-char fallback
        s.input.input_mode = "quanpin".into();
        s.input.super_jianpin = true;
        for code in ["zh", "ch", "sh"] {
            eng.clear();
            for ch in code.chars() {
                eng.process_key(ch as i32, 0, &s);
            }
            let (snap, _, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
            let first = snap.candidates.first().map(|c| c.text.as_str()).unwrap_or("");
            assert!(
                first.chars().count() >= 2,
                "quanpin `{code}` super_jianpin word must not be shadowed by common_initial, got {:?}",
                snap.candidates.iter().take(6).map(|c| &c.text).collect::<Vec<_>>()
            );
        }

        // L01 / T01: Variable-length prefix expansion & mutation fixtures (every fallback differs from
        // the expected output so removing strip_prefix or skip(prev_t_len) strictly fails the test!)
        let prev_orig = "内存";
        let prev_expanded = "記憶體";
        assert_ne!(prev_orig.chars().count(), prev_expanded.chars().count());
        assert_eq!(
            BuiltinEngine::extract_trad_continuation_text(
                prev_expanded,
                prev_expanded.chars().count(),
                "記憶體大",
                "错",
            ),
            "大"
        );
        // Compound-mutated prefix (`面` -> `麵` in `麵條`, strip_prefix misses) MUST use skip(prev_t_len), not fallback
        assert_eq!(
            BuiltinEngine::extract_trad_continuation_text("面", 1, "麵條", "错"),
            "條"
        );
        // Expanded AND mutated prefix (`記憶體` -> `記憶体` in `記憶体乾脆`) MUST index at prev_t_len=3 -> `乾脆`
        assert_eq!(
            BuiltinEngine::extract_trad_continuation_text(
                prev_expanded,
                prev_expanded.chars().count(),
                "記憶体乾脆",
                "干",
            ),
            "乾脆"
        );
        // Compound context (`所以` + `干脆` -> `所以乾脆`) extracts `乾脆` rather than fallback `干`
        assert_eq!(
            BuiltinEngine::extract_trad_continuation_text("所以", 2, "所以乾脆", "干"),
            "乾脆"
        );
    }
}
