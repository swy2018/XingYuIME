use crate::settings::atomic_write_bytes;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, UNIX_EPOCH};

static DICT_TX_REV_SEQ: AtomicU64 = AtomicU64::new(1);

pub const MAX_EXTRA_DICT_BYTES: usize = 80 * 1024 * 1024;
pub const CUSTOM_DICT_PREFIX: &str = "custom_";
const CUSTOM_TITLE_HEADER: &str = "# xingyu-title: ";
const DICT_REV_HEADER: &str = "# xingyu-rev: ";
#[cfg(target_os = "ios")]
const MAX_TOTAL_EXTRA_ENTRIES: usize = 16_000;
#[cfg(target_os = "android")]
const MAX_TOTAL_EXTRA_ENTRIES: usize = 200_000;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
const MAX_TOTAL_EXTRA_ENTRIES: usize = 1_200_000;

const WANXIANG_RAW_BASE: &str =
    "https://raw.githubusercontent.com/amzxyz/rime-wanxiang-data/wanxiang/dicts";
const ZHWIKI_RELEASE_BASE: &str =
    "https://github.com/felixonmars/fcitx5-pinyin-zhwiki/releases/download/0.3.1";
const THUOCL_RAW_BASE: &str =
    "https://raw.githubusercontent.com/thunlp/THUOCL/master/data";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DictDownloadFormat {
    /// Standard Wanxiang Rime `.dict.yaml` (tone-marked pinyin + optional `;aux`).
    WanxiangYaml,
    /// Upstream Rime `.dict.yaml` (e.g. zhwiki / zhwiktionary / web-slang) normalized to CJK entries.
    RimeYamlCjkFiltered { default_weight: u32 },
    /// Plain `word\tfreq` text list (e.g. THUOCL), auto-annotated with pinyin via built-in lexicon.
    WordFreqText { default_weight: u32 },
}

#[derive(Debug, Clone, Copy)]
pub struct ExtraDictSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub name_en: &'static str,
    pub description: &'static str,
    pub approx_size: &'static str,
    pub source: &'static str,
    pub license: &'static str,
    pub url_path: &'static str,
    pub format: DictDownloadFormat,
}

/// Curated commercial-safe optional specialty dictionaries:
/// - 7 Wanxiang official specialty dicts (CC-BY-4.0)
/// - 3 Wikipedia / Wiktionary / Web-Slang dicts from fcitx5-pinyin-zhwiki (Unlicense)
/// - 8 Tsinghua Open Chinese Lexicon (THUOCL) domain packs (MIT)
pub const EXTRA_DICT_CATALOG: &[ExtraDictSpec] = &[
    // --- Wanxiang (CC-BY-4.0) ---
    ExtraDictSpec {
        id: "huaxue",
        name: "化学词库",
        name_en: "Chemistry",
        description: "有机与无机化合物、化学试剂、元素及化工专业术语",
        approx_size: "1.4 MB",
        source: "wanxiang",
        license: "CC-BY-4.0",
        url_path: "huaxue.dict.yaml",
        format: DictDownloadFormat::WanxiangYaml,
    },
    ExtraDictSpec {
        id: "yixue",
        name: "医学词库",
        name_en: "Medicine",
        description: "临床医学、解剖学、疾病诊断与医疗专业词汇",
        approx_size: "1.1 MB",
        source: "wanxiang",
        license: "CC-BY-4.0",
        url_path: "yixue.dict.yaml",
        format: DictDownloadFormat::WanxiangYaml,
    },
    ExtraDictSpec {
        id: "yaopin",
        name: "药品词库",
        name_en: "Pharmaceuticals",
        description: "通用名药物、制剂、中药材与药理学名词",
        approx_size: "0.9 MB",
        source: "wanxiang",
        license: "CC-BY-4.0",
        url_path: "yaopin.dict.yaml",
        format: DictDownloadFormat::WanxiangYaml,
    },
    ExtraDictSpec {
        id: "wuzhong",
        name: "动植物物种词库",
        name_en: "Flora & Fauna",
        description: "动物、植物、昆虫、微生物与自然博物学名俗名",
        approx_size: "2.3 MB",
        source: "wanxiang",
        license: "CC-BY-4.0",
        url_path: "wuzhong.dict.yaml",
        format: DictDownloadFormat::WanxiangYaml,
    },
    ExtraDictSpec {
        id: "shici",
        name: "诗词大全词库",
        name_en: "Classical Poetry",
        description: "唐诗宋词元曲名句、典故与古汉语常用表达",
        approx_size: "15.7 MB",
        source: "wanxiang",
        license: "CC-BY-4.0",
        url_path: "shici.dict.yaml",
        format: DictDownloadFormat::WanxiangYaml,
    },
    ExtraDictSpec {
        id: "fangyan",
        name: "国内方言词库",
        name_en: "Chinese Dialects",
        description: "粤语、吴语、川渝、东北等常见地方特色表达",
        approx_size: "9 KB",
        source: "wanxiang",
        license: "CC-BY-4.0",
        url_path: "fangyan.dict.yaml",
        format: DictDownloadFormat::WanxiangYaml,
    },
    ExtraDictSpec {
        id: "taifeng",
        name: "台风命名词库",
        name_en: "Typhoon Names",
        description: "西北太平洋气象台风官方命名与气象常用词",
        approx_size: "8 KB",
        source: "wanxiang",
        license: "CC-BY-4.0",
        url_path: "taifeng.dict.yaml",
        format: DictDownloadFormat::WanxiangYaml,
    },
    ExtraDictSpec {
        id: "mingren",
        name: "中外名人与人物全库",
        name_en: "Famous People & Entities",
        description: "中外历史人物、科学家、作家与当代人物专名",
        approx_size: "656 KB",
        source: "wanxiang",
        license: "CC-BY-4.0",
        url_path: "mingren.dict.yaml",
        format: DictDownloadFormat::WanxiangYaml,
    },
    ExtraDictSpec {
        id: "yiren",
        name: "文娱演艺与流行人物热词",
        name_en: "Pop Culture & Entertainment",
        description: "影视演员、歌手、创作者、流行文化与当代文娱热词增量包",
        approx_size: "414 KB",
        source: "wanxiang",
        license: "CC-BY-4.0",
        url_path: "yiren.dict.yaml",
        format: DictDownloadFormat::WanxiangYaml,
    },
    ExtraDictSpec {
        id: "diming",
        name: "全量地名与行政区划词库",
        name_en: "Full Geographic Places",
        description: "全国省市县乡镇、街道地标与全球知名地理专名全量扩展包",
        approx_size: "3.2 MB",
        source: "wanxiang",
        license: "CC-BY-4.0",
        url_path: "diming.dict.yaml",
        format: DictDownloadFormat::WanxiangYaml,
    },
    // --- Wikipedia / Wiktionary / Web-Slang (Unlicense) ---
    ExtraDictSpec {
        id: "zhwiki",
        name: "维基百科专有名词",
        name_en: "Chinese Wikipedia",
        description: "涵盖科技、文史、地理、影视与游戏等领域的中文百科专名词条",
        approx_size: "约 55 MB",
        source: "zhwiki",
        license: "Unlicense",
        url_path: "zhwiki-20261018.dict.yaml",
        format: DictDownloadFormat::RimeYamlCjkFiltered { default_weight: 200 },
    },
    ExtraDictSpec {
        id: "zhwiktionary",
        name: "维基词典中文词库",
        name_en: "Chinese Wiktionary",
        description: "涵盖规范词条、成语典故、文史与地区常用词汇（约 28.5 万词）",
        approx_size: "约 5.8 MB",
        source: "zhwiki",
        license: "Unlicense",
        url_path: "zhwiktionary-20261018.dict.yaml",
        format: DictDownloadFormat::RimeYamlCjkFiltered { default_weight: 300 },
    },
    ExtraDictSpec {
        id: "web_slang",
        name: "中文网络流行语",
        name_en: "Chinese Web Slang",
        description: "常见互联网热词、二次元与当代流行表达",
        approx_size: "9 KB",
        source: "zhwiki",
        license: "Unlicense",
        url_path: "web-slang-20261018.dict.yaml",
        format: DictDownloadFormat::RimeYamlCjkFiltered { default_weight: 350 },
    },
    // --- Tsinghua THUOCL (MIT) ---
    ExtraDictSpec {
        id: "thuocl_it",
        name: "清华 IT / 计算机词库",
        name_en: "THUOCL IT",
        description: "清华大学开放词库：软件开发、系统架构、算法与硬件计算机术语",
        approx_size: "308 KB",
        source: "thuocl",
        license: "MIT",
        url_path: "THUOCL_IT.txt",
        format: DictDownloadFormat::WordFreqText { default_weight: 400 },
    },
    ExtraDictSpec {
        id: "thuocl_caijing",
        name: "清华财经金融词库",
        name_en: "THUOCL Finance",
        description: "清华大学开放词库：证券、会计、金融衍生品与经济分析术语",
        approx_size: "62 KB",
        source: "thuocl",
        license: "MIT",
        url_path: "THUOCL_caijing.txt",
        format: DictDownloadFormat::WordFreqText { default_weight: 400 },
    },
    ExtraDictSpec {
        id: "thuocl_law",
        name: "清华法律词库",
        name_en: "THUOCL Law",
        description: "清华大学开放词库：民商刑法、诉讼程序与司法实务专业术语",
        approx_size: "278 KB",
        source: "thuocl",
        license: "MIT",
        url_path: "THUOCL_law.txt",
        format: DictDownloadFormat::WordFreqText { default_weight: 400 },
    },
    ExtraDictSpec {
        id: "thuocl_chengyu",
        name: "清华成语俗语词库",
        name_en: "THUOCL Idioms",
        description: "清华大学开放词库：经典四字成语、俗语与典故",
        approx_size: "167 KB",
        source: "thuocl",
        license: "MIT",
        url_path: "THUOCL_chengyu.txt",
        format: DictDownloadFormat::WordFreqText { default_weight: 450 },
    },
    ExtraDictSpec {
        id: "thuocl_lishi",
        name: "清华历史名人词库",
        name_en: "THUOCL Historical Figures",
        description: "清华大学开放词库：历代人物、文人将相与历史典籍人名",
        approx_size: "163 KB",
        source: "thuocl",
        license: "MIT",
        url_path: "THUOCL_lishimingren.txt",
        format: DictDownloadFormat::WordFreqText { default_weight: 350 },
    },
    ExtraDictSpec {
        id: "thuocl_diming",
        name: "清华中国地名词库",
        name_en: "THUOCL Geography",
        description: "清华大学开放词库：省市县乡镇、街道与自然山川地名",
        approx_size: "641 KB",
        source: "thuocl",
        license: "MIT",
        url_path: "THUOCL_diming.txt",
        format: DictDownloadFormat::WordFreqText { default_weight: 350 },
    },
    ExtraDictSpec {
        id: "thuocl_food",
        name: "清华饮食美食词库",
        name_en: "THUOCL Food",
        description: "清华大学开放词库：中华菜系、食材、地方小吃与饮品名称",
        approx_size: "145 KB",
        source: "thuocl",
        license: "MIT",
        url_path: "THUOCL_food.txt",
        format: DictDownloadFormat::WordFreqText { default_weight: 350 },
    },
    ExtraDictSpec {
        id: "thuocl_car",
        name: "清华汽车交通词库",
        name_en: "THUOCL Automotive",
        description: "清华大学开放词库：汽车品牌、车型、零配件与交通术语",
        approx_size: "32 KB",
        source: "thuocl",
        license: "MIT",
        url_path: "THUOCL_car.txt",
        format: DictDownloadFormat::WordFreqText { default_weight: 350 },
    },
    ExtraDictSpec {
        id: "thuocl_animal",
        name: "清华动物博物词库",
        name_en: "THUOCL Animals",
        description: "清华大学开放词库：野生动物、宠物、昆虫与鸟类专名",
        approx_size: "313 KB",
        source: "thuocl",
        license: "MIT",
        url_path: "THUOCL_animal.txt",
        format: DictDownloadFormat::WordFreqText { default_weight: 350 },
    },
    ExtraDictSpec {
        id: "thuocl_medical",
        name: "清华医学健康词库",
        name_en: "THUOCL Medical",
        description: "清华大学开放词库：临床症状、药物、诊疗与生物医学专名",
        approx_size: "302 KB",
        source: "thuocl",
        license: "MIT",
        url_path: "THUOCL_medical.txt",
        format: DictDownloadFormat::WordFreqText { default_weight: 380 },
    },
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtraDictStatus {
    pub id: String,
    pub name: String,
    pub name_en: String,
    pub description: String,
    pub approx_size: String,
    pub download_url: String,
    pub installed: bool,
    pub enabled: bool,
    pub size_bytes: u64,
    pub entry_count: usize,
    #[serde(default)]
    pub loaded_entries: usize,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub is_custom: bool,
}

pub fn find_extra_dict(id: &str) -> Option<&'static ExtraDictSpec> {
    EXTRA_DICT_CATALOG.iter().find(|d| d.id == id)
}

/// Validates a user-imported custom dictionary ID (`custom_<slug>` where `<slug>` is 1..=48 of `[a-z0-9_]`).
pub fn is_valid_custom_dict_id(id: &str) -> bool {
    let Some(suffix) = id.strip_prefix(CUSTOM_DICT_PREFIX) else {
        return false;
    };
    if suffix.is_empty() || suffix.len() > 48 {
        return false;
    }
    suffix
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Returns true for either an allowlisted official dictionary ID or a validated `custom_<slug>` ID.
pub fn is_valid_extra_dict_id(id: &str) -> bool {
    find_extra_dict(id).is_some() || is_valid_custom_dict_id(id)
}

pub fn extra_dicts_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("extra_dicts")
}

pub fn extra_dict_path(data_dir: &Path, id: &str) -> Option<PathBuf> {
    if !is_valid_extra_dict_id(id) {
        return None;
    }
    Some(extra_dicts_dir(data_dir).join(format!("{id}.dict.yaml")))
}

pub fn extra_dict_download_url(spec: &ExtraDictSpec) -> String {
    match spec.source {
        "zhwiki" => format!("{ZHWIKI_RELEASE_BASE}/{}", spec.url_path),
        "thuocl" => format!("{THUOCL_RAW_BASE}/{}", spec.url_path),
        _ => format!("{WANXIANG_RAW_BASE}/{}", spec.url_path),
    }
}

fn is_cjk_han(c: char) -> bool {
    let u = c as u32;
    (0x4E00..=0x9FFF).contains(&u) || (0x3400..=0x4DBF).contains(&u)
}

fn format_human_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", (bytes as f64) / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} KB", (bytes + 512) / 1024)
    } else {
        format!("{bytes} B")
    }
}

fn map_pinyin_char(ch: char) -> Option<char> {
    match ch {
        'ā' | 'á' | 'ǎ' | 'à' | 'Ā' | 'Á' | 'Ǎ' | 'À' => Some('a'),
        'ō' | 'ó' | 'ǒ' | 'ò' | 'Ō' | 'Ó' | 'Ǒ' | 'Ò' => Some('o'),
        'ē' | 'é' | 'ě' | 'è' | 'Ē' | 'É' | 'Ě' | 'È' => Some('e'),
        'ī' | 'í' | 'ǐ' | 'ì' | 'Ī' | 'Í' | 'Ǐ' | 'Ì' => Some('i'),
        'ū' | 'ú' | 'ǔ' | 'ù' | 'Ū' | 'Ú' | 'Ǔ' | 'Ù' => Some('u'),
        'ǖ' | 'ǘ' | 'ǚ' | 'ǜ' | 'ü' | 'Ǖ' | 'Ǘ' | 'Ǚ' | 'Ǜ' | 'Ü' => Some('v'),
        'ń' | 'ň' | 'ǹ' | 'Ń' | 'Ň' | 'Ǹ' => Some('n'),
        'ḿ' | 'Ḿ' => Some('m'),
        c if c.is_ascii_alphabetic() => Some(c.to_ascii_lowercase()),
        _ => None,
    }
}

/// Strips tone diacritics and `;aux` codes from Wanxiang pinyin fields into pure ASCII lowercase pinyin.
pub fn strip_pinyin_tones(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for syllable in raw.split_whitespace() {
        let base = syllable.split(';').next().unwrap_or(syllable);
        let mut syl = String::with_capacity(base.len());
        for ch in base.chars() {
            let Some(mapped) = map_pinyin_char(ch) else {
                continue;
            };
            syl.push(mapped);
        }
        if !syl.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&syl);
        }
    }
    out
}

fn sanitize_word_token(raw: &str) -> Option<&str> {
    let w = raw.trim();
    if w.is_empty() || w.chars().count() > 32 {
        return None;
    }
    if w.chars().any(|c| c.is_control() || c == '\t') {
        return None;
    }
    Some(w)
}

fn is_valid_normalized_pinyin(py: &str) -> bool {
    if py.is_empty() || py.len() > 128 {
        return false;
    }
    let mut count = 0usize;
    for tok in py.split(' ') {
        if tok.is_empty() || tok.len() > 8 || !tok.bytes().all(|b| b.is_ascii_lowercase()) {
            return false;
        }
        count += 1;
    }
    count > 0 && count <= 32
}

fn parse_dict_yaml_line(line: &str) -> Option<(String, String, u32)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let mut parts = line.split('\t');
    let word = sanitize_word_token(parts.next()?)?;
    let py_raw = parts.next().map(str::trim).filter(|p| !p.is_empty())?;
    let weight = parts
        .next()
        .and_then(|w| w.trim().parse::<u32>().ok())
        .unwrap_or(500)
        .clamp(1, 500_000);
    let py = strip_pinyin_tones(py_raw);
    if !is_valid_normalized_pinyin(&py) {
        return None;
    }
    Some((py, word.to_string(), weight))
}

/// D04c: Zero-allocation pinyin validator matching `strip_pinyin_tones` + `is_valid_normalized_pinyin` bit-for-bit!
fn is_valid_raw_pinyin_for_dict(py_raw: &str) -> bool {
    let mut syl_count = 0usize;
    let mut total_len = 0usize;
    for syllable in py_raw.split_whitespace() {
        let base = syllable.split(';').next().unwrap_or(syllable);
        let mut syl_len = 0usize;
        for ch in base.chars() {
            if map_pinyin_char(ch).is_some() {
                syl_len += 1;
                if syl_len > 8 {
                    return false;
                }
            }
        }
        if syl_len > 0 {
            if syl_count > 0 {
                total_len += 1;
            }
            total_len += syl_len;
            syl_count += 1;
            if syl_count > 32 || total_len > 128 {
                return false;
            }
        }
    }
    syl_count > 0
}

fn is_valid_dict_yaml_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return false;
    }
    let mut parts = line.split('\t');
    let Some(_word) = parts.next().and_then(sanitize_word_token) else {
        return false;
    };
    let Some(py_raw) = parts.next().map(str::trim).filter(|p| !p.is_empty()) else {
        return false;
    };
    is_valid_raw_pinyin_for_dict(py_raw)
}

fn count_dict_entries(content: &str) -> usize {
    // EXTRA04: Zero-allocation exact parser validation (avoids allocating 400k+ Strings just to count!)
    let mut count = 0usize;
    let mut in_body = false;
    for line in content.lines() {
        if !in_body {
            if line.trim() == "..." {
                in_body = true;
            }
            continue;
        }
        if is_valid_dict_yaml_line(line) {
            count += 1;
        }
    }
    count
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// MAC03 + D04: Opens a regular file WITHOUT following symlinks or blocking on FIFOs (`libc::O_NOFOLLOW | libc::O_NONBLOCK`
/// on Unix; `symlink_metadata` symlink guard on Windows) and validates `is_file()` + `len <= max_bytes` on the exact FD.
pub(crate) fn open_regular_file_bounded_io(
    path: &Path,
    max_bytes: usize,
) -> std::io::Result<(fs::File, u64)> {
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?
    };
    #[cfg(not(unix))]
    let file = {
        let sm = fs::symlink_metadata(path)?;
        if sm.file_type().is_symlink() || !sm.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "所选路径不是普通文件（拒绝符号链接或特殊文件）",
            ));
        }
        fs::File::open(path)?
    };
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "所选路径不是普通文件",
        ));
    }
    if meta.len() as usize > max_bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "文件超过 {} 限制 ({})",
                format_human_size(max_bytes as u64),
                format_human_size(meta.len())
            ),
        ));
    }
    Ok((file, meta.len()))
}

/// D03 / MAC03: Single-FD bounded read rejecting symlinks, FIFOs, non-regular files, and files exceeding `max_bytes`
/// even if the file grows concurrently after `metadata()` (zero TOCTOU / zero unbounded `fs::read`).
pub fn read_file_bounded(path: &Path, max_bytes: usize) -> Result<Vec<u8>, String> {
    let (file, len) = open_regular_file_bounded_io(path, max_bytes)
        .map_err(|e| format!("无法安全读取文件: {e}"))?;
    let mut buf = Vec::with_capacity((len as usize).min(max_bytes).min(4 * 1024 * 1024));
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| format!("读取文件失败: {e}"))?;
    if buf.len() > max_bytes {
        return Err(format!(
            "文件在读取过程中超过 {} 限制",
            format_human_size(max_bytes as u64)
        ));
    }
    Ok(buf)
}

/// D08 / D09: Bounded backup reader distinguishing genuine `NotFound` (`Ok(None)`) from real I/O or size errors.
pub fn read_existing_file_bounded_distinguishing_missing(
    path: &Path,
    max_bytes: usize,
) -> Result<Option<Vec<u8>>, String> {
    let (file, len) = match open_regular_file_bounded_io(path, max_bytes) {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("备份现有文件失败: {e}")),
    };
    let mut buf = Vec::with_capacity((len as usize).min(max_bytes).min(4 * 1024 * 1024));
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| format!("备份现有文件读取失败: {e}"))?;
    if buf.len() > max_bytes {
        return Err(format!(
            "现有文件超过 {} 备份上限，已中止覆盖",
            format_human_size(max_bytes as u64)
        ));
    }
    Ok(Some(buf))
}

/// APL02: Fast head-content hash (first 512 bytes, covering `# xingyu-rev:` header & YAML preamble)
/// so same-size, same-second overwrites ALWAYS invalidate caches & trigger reload.
pub fn file_head_fingerprint(path: &Path) -> u64 {
    let Ok((f, _)) = open_regular_file_bounded_io(path, MAX_EXTRA_DICT_BYTES) else {
        return 0;
    };
    let mut head = [0u8; 512];
    let mut take = f.take(512);
    let mut filled = 0usize;
    while filled < head.len() {
        match take.read(&mut head[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(_) => return 0,
        }
    }
    fnv1a_64(&head[..filled])
}

/// Restores a backed-up file (or removes it if absent prior to commit) and verifies the exact bytes on disk.
pub fn restore_file_backup_verified(
    path: &Path,
    prev_bytes: Option<&[u8]>,
) -> Result<(), String> {
    if let Some(prev) = prev_bytes {
        atomic_write_bytes(path, prev).map_err(|e| format!("回滚恢复文件失败: {e}"))?;
        let check = read_file_bounded(path, prev.len().max(1))
            .map_err(|e| format!("回滚校验文件失败: {e}"))?;
        if check != prev {
            return Err("回滚恢复后字节校验不一致".into());
        }
    } else {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("回滚清理新文件失败: {e}")),
        }
        if path.exists() {
            return Err("回滚后新文件仍残留在磁盘".into());
        }
    }
    Ok(())
}

/// D04: Bounded line reader (rejecting/truncating pathological mega-long single lines > `max_bytes`).
fn read_line_bounded<R: BufRead>(
    reader: &mut R,
    out: &mut String,
    max_bytes: usize,
) -> std::io::Result<usize> {
    out.clear();
    let mut total = 0usize;
    let mut buf = Vec::new();
    loop {
        let avail = reader.fill_buf()?;
        if avail.is_empty() {
            break;
        }
        if let Some(pos) = avail.iter().position(|&b| b == b'\n') {
            let chunk = &avail[..=pos];
            let take = chunk.len().min(max_bytes.saturating_sub(buf.len()));
            buf.extend_from_slice(&chunk[..take]);
            let consumed = chunk.len();
            reader.consume(consumed);
            total = total.saturating_add(consumed);
            break;
        } else {
            let take = avail.len().min(max_bytes.saturating_sub(buf.len()));
            buf.extend_from_slice(&avail[..take]);
            let consumed = avail.len();
            reader.consume(consumed);
            total = total.saturating_add(consumed);
            if total > max_bytes.saturating_mul(16) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "词库单行长度超过安全上限",
                ));
            }
        }
    }
    if total == 0 {
        return Ok(0);
    }
    if buf.len() >= max_bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "词库单行超过 4 KiB 限制",
        ));
    }
    match String::from_utf8(buf) {
        Ok(s) => {
            *out = s;
            Ok(total)
        }
        Err(_) => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "词库包含非 UTF-8 字节",
        )),
    }
}

/// D10d: Stamps a globally unique `# xingyu-rev:` header line onto every committed dict payload
/// (preserving `# xingyu-title:` on line 1 for custom dicts) so even identical-content re-installs
/// produce distinct on-disk bytes and an earlier failed tx NEVER rolls back a later succeeded tx!
fn stamp_unique_tx_rev(raw_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let now_ns = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = DICT_TX_REV_SEQ.fetch_add(1, Ordering::Relaxed);
    let rev_line = format!("{DICT_REV_HEADER}{}-{now_ns}-{seq}\n", std::process::id());
    let text = std::str::from_utf8(raw_bytes)
        .map_err(|_| "词库字节必须是有效 UTF-8".to_string())?;
    let mut out = String::with_capacity(text.len() + rev_line.len() + 8);
    let mut rest = text;
    if rest.starts_with(CUSTOM_TITLE_HEADER) {
        if let Some(nl) = rest.find('\n') {
            out.push_str(&rest[..=nl]);
            rest = &rest[nl + 1..];
        } else {
            out.push_str(rest);
            out.push('\n');
            rest = "";
        }
    }
    if rest.starts_with(DICT_REV_HEADER) {
        if let Some(nl) = rest.find('\n') {
            rest = &rest[nl + 1..];
        } else {
            rest = "";
        }
    }
    out.push_str(&rev_line);
    out.push_str(rest);
    if out.len() > MAX_EXTRA_DICT_BYTES {
        return Err("词库写入版本头后超过 80 MiB 限制".into());
    }
    Ok(out.into_bytes())
}

/// R33-09 + R33-11: Mandatory profile identity bound to every production extra-dict disk transaction
/// (install, import, remove, and conditional rollback) so stale handles can NEVER modify or roll back
/// another profile's dictionary files or `settings.json`!
#[derive(Debug, Clone)]
pub struct DictTxIdentity {
    pub profile_marker: String,
    pub session: Option<crate::sync_client::AuthSession>,
}

/// D08 / D09 / D10 / D10c / D10d / D10e / D11 / N01 / R34-11: Unified pure-disk transactional commit
/// & conditional rollback executed strictly inside `with_settings_lock()` (ZERO core mutex acquisition
/// inside settings lock!). Immutable original `data_dir`, paths, and required `identity` are private
/// so callers can NEVER tamper with or bypass the original directory's identity barrier during rollback!
pub struct CommittedDictTx {
    data_dir: PathBuf,
    dict_id: String,
    dict_path: PathBuf,
    prev_dict_bytes: Option<Vec<u8>>,
    committed_dict_bytes: Vec<u8>,
    settings_path: PathBuf,
    prev_settings_bytes: Option<Vec<u8>>,
    committed_settings_bytes: Vec<u8>,
    prev_use_extended: bool,
    ensure_master_enabled: bool,
    was_previously_enabled: bool,
    prev_enabled_ids: Vec<String>,
    pub updated_use_extended: bool,
    pub updated_enabled_ids: Vec<String>,
    identity: DictTxIdentity,
}

/// R32-12 + R33-09 + R33-11: Verify absence of Apple `profile_switch.journal`, recover any pending
/// `.xy_e2ee_tx.journal`, and verify live `(active_profile_key.txt, full same_auth_session)` inside `with_settings_lock`!
fn guard_dict_tx_in_lock(
    data_dir: &Path,
    expected_identity: Option<&DictTxIdentity>,
) -> Result<(), String> {
    crate::recover_e2ee_tx_journal_in_lock(data_dir)?;
    if data_dir.join("profile_switch.journal").exists() {
        return Err("检测到未完成的账号配置切换事务 (profile_switch.journal)，已中止词库配置写入".into());
    }
    if let Some(ident) = expected_identity {
        let live_marker = crate::read_active_profile_marker(data_dir)?;
        if live_marker != ident.profile_marker {
            return Err("当前账号配置标记已切换，已中止词库配置写入".into());
        }
        let auth_path = data_dir.join("auth_session.json");
        let disk_sess: Option<crate::sync_client::AuthSession> = match fs::read_to_string(&auth_path) {
            Ok(raw) => Some(
                serde_json::from_str(&raw)
                    .map_err(|e| format!("核验磁盘账号会话失败，已中止词库配置写入: {e}"))?,
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("读取磁盘账号会话失败，已中止词库配置写入: {e}")),
        };
        let sess_matches = match (ident.session.as_ref(), disk_sess.as_ref()) {
            (Some(a), Some(b)) => crate::same_auth_session(a, b),
            (None, None) => true,
            _ => false,
        };
        if !sess_matches {
            return Err("磁盘账号会话已切换或重新登录，已中止词库配置写入".into());
        }
    }
    Ok(())
}

#[cfg(test)]
pub fn commit_dict_tx_on_disk(
    data_dir: &Path,
    dict_id: &str,
    new_dict_bytes: &[u8],
    ensure_master_enabled: bool,
    fallback_settings: &crate::settings::XingYuSettings,
) -> Result<CommittedDictTx, String> {
    let profile_marker =
        crate::read_active_profile_marker(data_dir).unwrap_or_else(|_| "local".to_string());
    let session = fs::read_to_string(data_dir.join("auth_session.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<crate::sync_client::AuthSession>(&raw).ok());
    let identity = DictTxIdentity {
        profile_marker,
        session,
    };
    commit_dict_tx_on_disk_for_identity(
        data_dir,
        dict_id,
        new_dict_bytes,
        ensure_master_enabled,
        fallback_settings,
        &identity,
    )
}

pub fn commit_dict_tx_on_disk_for_identity(
    data_dir: &Path,
    dict_id: &str,
    new_dict_bytes: &[u8],
    ensure_master_enabled: bool,
    fallback_settings: &crate::settings::XingYuSettings,
    expected_identity: &DictTxIdentity,
) -> Result<CommittedDictTx, String> {
    let dict_path = extra_dict_path(data_dir, dict_id)
        .ok_or_else(|| format!("不支持的扩展词库 ID: {dict_id}"))?;
    let settings_path = data_dir.join("settings.json");
    let auth_session_path = data_dir.join("auth_session.json");
    let stamped_dict_bytes = stamp_unique_tx_rev(new_dict_bytes)?;

    crate::settings::with_settings_lock(data_dir, || -> Result<CommittedDictTx, String> {
        guard_dict_tx_in_lock(data_dir, Some(expected_identity))?;
        let prev_dict_bytes =
            read_existing_file_bounded_distinguishing_missing(&dict_path, MAX_EXTRA_DICT_BYTES)?;
        let prev_settings_bytes =
            read_existing_file_bounded_distinguishing_missing(&settings_path, 4 * 1024 * 1024)?;

        // D10 + D11: Parse existing `settings.json` BEFORE mutating `dict_path`; refuse missing settings
        // when signed in (`auth_session.json` exists) so account private phrases / defaults NEVER leak!
        let mut disk_s = if let Some(ref raw_b) = prev_settings_bytes {
            let raw = std::str::from_utf8(raw_b)
                .map_err(|e| format!("设置文件编码异常: {e}"))?;
            crate::settings::parse_settings_json_strict_preserve_consent(raw)
                .map_err(|e| format!("解析设置文件失败: {e}"))?
        } else {
            if auth_session_path.exists() {
                return Err(
                    "已登录状态下 settings.json 缺失，为防覆盖或泄露账号配置已中止词库提交".into(),
                );
            }
            // R22-24: When `settings.json` was deleted while logged out, NEVER resurrect stale in-memory
            // sync consents, E2EE passphrases, WebDAV credentials, or AI tokens!
            let mut safe = crate::settings::XingYuSettings::default_without_cloud_sync_consent();
            safe.dict.use_extended_dicts = fallback_settings.dict.use_extended_dicts;
            safe.dict.enabled_extra_dicts = fallback_settings.dict.enabled_extra_dicts.clone();
            safe
        };

        let prev_use_extended = disk_s.dict.use_extended_dicts;
        let prev_enabled_ids = disk_s.dict.enabled_extra_dicts.clone();
        let was_previously_enabled = prev_enabled_ids.iter().any(|x| x == dict_id);
        if ensure_master_enabled {
            disk_s.dict.use_extended_dicts = true;
        }
        if !was_previously_enabled {
            disk_s.dict.enabled_extra_dicts.push(dict_id.to_string());
        }
        disk_s.updated_at_ms =
            crate::evolution::next_monotonic_epoch_ms_after(&[disk_s.updated_at_ms])?;

        let committed_settings_bytes = serde_json::to_vec_pretty(&disk_s)
            .map_err(|e| format!("序列化词库设置失败: {e}"))?;
        // D10c: Enforce the same 4 MiB ceiling on serialized output BEFORE writing dict or settings!
        if committed_settings_bytes.len() > 4 * 1024 * 1024 {
            return Err("序列化后的设置文件超过 4 MiB 安全上限，已中止词库提交".into());
        }

        if let Some(parent) = dict_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建词库目录失败: {e}"))?;
        }
        atomic_write_bytes(&dict_path, &stamped_dict_bytes)
            .map_err(|e| format!("写入词库文件失败: {e}"))?;

        if let Err(e) = atomic_write_bytes(&settings_path, &committed_settings_bytes) {
            let rb_note = match restore_file_backup_verified(&dict_path, prev_dict_bytes.as_deref())
            {
                Ok(()) => String::new(),
                Err(rb) => format!("（回滚异常: {rb}）"),
            };
            return Err(format!("保存词库设置失败: {e}{rb_note}"));
        }

        Ok(CommittedDictTx {
            data_dir: data_dir.to_path_buf(),
            dict_id: dict_id.to_string(),
            dict_path,
            prev_dict_bytes,
            committed_dict_bytes: stamped_dict_bytes,
            settings_path,
            prev_settings_bytes,
            committed_settings_bytes,
            prev_use_extended,
            ensure_master_enabled,
            was_previously_enabled,
            prev_enabled_ids,
            updated_use_extended: disk_s.dict.use_extended_dicts,
            updated_enabled_ids: disk_s.dict.enabled_extra_dicts,
            identity: expected_identity.clone(),
        })
    })
}

impl CommittedDictTx {
    /// R35-12: Immutable read-only accessor for the transaction's original dictionary ID.
    pub fn dict_id(&self) -> &str {
        &self.dict_id
    }

    /// R36-10: Exact byte length of the committed dictionary file (including stamped `# xingyu-rev:` header),
    /// matching `list_extra_dicts()` on-disk `size_bytes` across Core, FFI, and Studio!
    pub fn committed_dict_len(&self) -> u64 {
        self.committed_dict_bytes.len() as u64
    }

    /// R35-11 + R37-09: Verify inside caller's `with_settings_lock` that BOTH the transaction's original
    /// profile identity (`active_profile_key.txt`, full `same_auth_session`, absence of `profile_switch.journal`)
    /// AND the committed dictionary file's exact revision bytes are STILL live on disk!
    pub fn matches_live_bytes_in_lock(&self) -> Result<bool, String> {
        guard_dict_tx_in_lock(&self.data_dir, Some(&self.identity))?;
        match read_existing_file_bounded_distinguishing_missing(
            &self.dict_path,
            MAX_EXTRA_DICT_BYTES,
        )? {
            Some(cur) => Ok(cur == self.committed_dict_bytes),
            None => Ok(false),
        }
    }

    /// D10c + D10d + D10e + D11b + R33-11 + R34-11 + R35-12: Conditional byte-exact revision-verified rollback
    /// locked strictly on the transaction's immutable private `self.data_dir`, `self.dict_id` & `self.identity`!
    pub fn rollback_conditional_on_disk(&self) -> Result<(bool, Vec<String>), String> {
        crate::settings::with_settings_lock(&self.data_dir, || -> Result<(bool, Vec<String>), String> {
            guard_dict_tx_in_lock(&self.data_dir, Some(&self.identity))?;
            let mut errs: Vec<String> = Vec::new();
            let cur_dict = read_existing_file_bounded_distinguishing_missing(
                &self.dict_path,
                MAX_EXTRA_DICT_BYTES,
            );
            let mut dict_still_ours = false;
            match cur_dict {
                Ok(Some(cur_b)) if cur_b == self.committed_dict_bytes => {
                    dict_still_ours = true;
                    if let Err(e) = restore_file_backup_verified(
                        &self.dict_path,
                        self.prev_dict_bytes.as_deref(),
                    ) {
                        errs.push(e);
                    }
                }
                Ok(_) => {}
                Err(e) => errs.push(format!("核验词库版本失败: {e}")),
            }

            let cur_settings = read_existing_file_bounded_distinguishing_missing(
                &self.settings_path,
                4 * 1024 * 1024,
            );
            let mut final_dict_state: Option<(bool, Vec<String>)> = None;
            match cur_settings {
                Ok(Some(cur_sb)) => {
                    if cur_sb == self.committed_settings_bytes {
                        // D10c: Byte-exact match with our committed settings -> safe to restore verbatim backup!
                        if let Err(e) = restore_file_backup_verified(
                            &self.settings_path,
                            self.prev_settings_bytes.as_deref(),
                        ) {
                            errs.push(e);
                        } else if let Some(ref prev_sb) = self.prev_settings_bytes {
                            if let Ok(prev_s) = std::str::from_utf8(prev_sb)
                                .ok()
                                .and_then(|s| {
                                    crate::settings::parse_settings_json_strict_preserve_consent(s).ok()
                                })
                                .ok_or(())
                            {
                                final_dict_state = Some((
                                    prev_s.dict.use_extended_dicts,
                                    prev_s.dict.enabled_extra_dicts,
                                ));
                            }
                        } else {
                            final_dict_state = Some((true, Vec::new()));
                        }
                    } else if let Ok(raw) = std::str::from_utf8(&cur_sb) {
                        if let Ok(mut parsed) =
                            crate::settings::parse_settings_json_strict_preserve_consent(raw)
                        {
                            // D10e: Another writer modified settings concurrently; preserve their unrelated edits,
                            // while reverting BOTH newly-enabled dict_id AND master switch if we still own the dict tx!
                            if dict_still_ours {
                                let mut mutated = false;
                                if !self.was_previously_enabled
                                    && parsed.dict.enabled_extra_dicts.iter().any(|x| x == &self.dict_id)
                                {
                                    parsed.dict.enabled_extra_dicts.retain(|x| x != &self.dict_id);
                                    mutated = true;
                                }
                                if self.ensure_master_enabled
                                    && !self.prev_use_extended
                                    && parsed.dict.use_extended_dicts
                                    && parsed
                                        .dict
                                        .enabled_extra_dicts
                                        .iter()
                                        .all(|x| self.prev_enabled_ids.contains(x))
                                {
                                    parsed.dict.use_extended_dicts = false;
                                    mutated = true;
                                }
                                if mutated {
                                    match crate::evolution::next_monotonic_epoch_ms_after(&[
                                        parsed.updated_at_ms,
                                    ]) {
                                        Ok(ts) => {
                                            parsed.updated_at_ms = ts;
                                            if let Err(e) = parsed.save_atomic(&self.settings_path) {
                                                errs.push(format!("合并回滚设置失败: {e}"));
                                            }
                                        }
                                        Err(e) => errs.push(format!("合并回滚设置时间戳异常: {e}")),
                                    }
                                }
                            }
                            final_dict_state = Some((
                                parsed.dict.use_extended_dicts,
                                parsed.dict.enabled_extra_dicts,
                            ));
                        } else {
                            errs.push("回滚时设置文件 JSON 损坏".into());
                        }
                    } else {
                        errs.push("回滚时设置文件编码损坏".into());
                    }
                }
                Ok(None) => {
                    final_dict_state = Some((true, Vec::new()));
                }
                Err(e) => errs.push(format!("读取当前设置文件失败: {e}")),
            }

            if !errs.is_empty() {
                return Err(errs.join("; "));
            }
            Ok(final_dict_state.unwrap_or((true, Vec::new())))
        })
    }
}

/// N01 + D11 + R33-09: Removes a dictionary file AND its `enabled_extra_dicts` entry inside ONE
/// cross-process `with_settings_lock` while enforcing full live profile identity & journal barrier!
pub fn remove_dict_tx_on_disk_for_identity(
    data_dir: &Path,
    dict_id: &str,
    fallback_settings: &crate::settings::XingYuSettings,
    expected_identity: &DictTxIdentity,
) -> Result<(bool, Vec<String>), String> {
    remove_dict_tx_on_disk_inner(data_dir, dict_id, fallback_settings, Some(expected_identity))
}

#[cfg(test)]
pub fn remove_dict_tx_on_disk(
    data_dir: &Path,
    dict_id: &str,
    fallback_settings: &crate::settings::XingYuSettings,
) -> Result<(bool, Vec<String>), String> {
    remove_dict_tx_on_disk_inner(data_dir, dict_id, fallback_settings, None)
}

fn remove_dict_tx_on_disk_inner(
    data_dir: &Path,
    dict_id: &str,
    fallback_settings: &crate::settings::XingYuSettings,
    expected_identity: Option<&DictTxIdentity>,
) -> Result<(bool, Vec<String>), String> {
    let _ = extra_dict_path(data_dir, dict_id)
        .ok_or_else(|| format!("不支持的扩展词库 ID: {dict_id}"))?;
    let settings_path = data_dir.join("settings.json");
    let auth_session_path = data_dir.join("auth_session.json");

    crate::settings::with_settings_lock(data_dir, || -> Result<(bool, Vec<String>), String> {
        guard_dict_tx_in_lock(data_dir, expected_identity)?;
        let prev_settings_bytes =
            read_existing_file_bounded_distinguishing_missing(&settings_path, 4 * 1024 * 1024)?;
        let mut disk_s = if let Some(ref raw_b) = prev_settings_bytes {
            let raw = std::str::from_utf8(raw_b)
                .map_err(|e| format!("设置文件编码异常: {e}"))?;
            crate::settings::parse_settings_json_strict_preserve_consent(raw)
                .map_err(|e| format!("解析设置文件失败: {e}"))?
        } else {
            if auth_session_path.exists() {
                return Err(
                    "已登录状态下 settings.json 缺失，为防覆盖或泄露账号配置已中止词库删除".into(),
                );
            }
            // R22-24: Build a clean no-consent/no-credential baseline when `settings.json` is absent!
            let mut safe = crate::settings::XingYuSettings::default_without_cloud_sync_consent();
            safe.dict.use_extended_dicts = fallback_settings.dict.use_extended_dicts;
            safe.dict.enabled_extra_dicts = fallback_settings.dict.enabled_extra_dicts.clone();
            safe
        };
        disk_s.dict.enabled_extra_dicts.retain(|x| x != dict_id);
        disk_s.updated_at_ms =
            crate::evolution::next_monotonic_epoch_ms_after(&[disk_s.updated_at_ms])?;
        let rm_settings_bytes = serde_json::to_vec_pretty(&disk_s)
            .map_err(|e| format!("序列化词库设置失败: {e}"))?;
        if rm_settings_bytes.len() > 4 * 1024 * 1024 {
            return Err("序列化后的设置文件超过 4 MiB 安全上限，已中止词库删除".into());
        }
        atomic_write_bytes(&settings_path, &rm_settings_bytes)
            .map_err(|e| format!("保存扩展词库配置失败: {e}"))?;

        if let Err(e) = remove_extra_dict(data_dir, dict_id) {
            let rb_note = match restore_file_backup_verified(
                &settings_path,
                prev_settings_bytes.as_deref(),
            ) {
                Ok(()) => String::new(),
                Err(rb) => format!("（回滚异常: {rb}）"),
            };
            return Err(format!("{e}{rb_note}"));
        }
        Ok((disk_s.dict.use_extended_dicts, disk_s.dict.enabled_extra_dicts))
    })
}

/// Normalizes an upstream zhwiki / zhwiktionary / web-slang `.dict.yaml` into clean, compact
/// CJK-focused Rime `.dict.yaml`, dropping pure-ASCII prefixes (`-ability\tA B I L I T Y`, `--\t`).
pub fn normalize_cjk_rime_yaml(
    dict_name: &str,
    raw_text: &str,
    default_weight: u32,
) -> Result<(Vec<u8>, usize), String> {
    let text = raw_text.strip_prefix('\u{FEFF}').unwrap_or(raw_text);
    let mut body = String::with_capacity((text.len() / 2).max(256));
    let mut in_body = false;
    let mut count = 0usize;
    for line in text.lines() {
        if !in_body {
            if line.trim() == "..." {
                in_body = true;
            }
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = line.split('\t');
        let Some(word) = parts.next().and_then(sanitize_word_token) else {
            continue;
        };
        if word.starts_with('-') || word.ends_with('-') || word.contains("--") {
            continue;
        }
        let han_count = word.chars().filter(|&c| is_cjk_han(c)).count();
        if han_count == 0 || word.chars().count() > 24 {
            continue;
        }
        let Some(py_raw) = parts.next().map(str::trim).filter(|p| !p.is_empty()) else {
            continue;
        };
        let py = strip_pinyin_tones(py_raw);
        if !is_valid_normalized_pinyin(&py) {
            continue;
        }
        let syl_count = py.split(' ').count();
        if syl_count < han_count {
            continue;
        }
        // N02: Honor configured per-source `default_weight` (200/300/350) when upstream omits explicit weight!
        let weight = parts
            .next()
            .and_then(|w| w.trim().parse::<u32>().ok())
            .unwrap_or(default_weight)
            .clamp(1, 50_000);
        body.push_str(word);
        body.push('\t');
        body.push_str(&py);
        body.push('\t');
        body.push_str(&weight.to_string());
        body.push('\n');
        count += 1;
        if body.len() > MAX_EXTRA_DICT_BYTES.saturating_sub(256) {
            return Err("清洗后的词库文件超过 80 MiB 限制".into());
        }
    }
    if count == 0 {
        return Err("词库格式校验失败：未检测到有效中文词条".into());
    }
    let rev = format!("{:016x}", fnv1a_64(body.as_bytes()));
    let mut out = String::with_capacity(body.len() + 128);
    out.push_str(DICT_REV_HEADER);
    out.push_str(&rev);
    out.push('\n');
    out.push_str(&format!(
        "---\nname: {dict_name}\nversion: \"1.0\"\nsort: by_weight\n...\n"
    ));
    out.push_str(&body);
    if out.len() > MAX_EXTRA_DICT_BYTES {
        return Err("清洗后的词库文件超过 80 MiB 限制".into());
    }
    Ok((out.into_bytes(), count))
}

/// Normalizes a THUOCL-style `word\tfreq` text list into standard Rime `.dict.yaml` using the
/// built-in lexicon's greedy longest-subphrase + single-char pinyin annotator.
pub fn normalize_word_freq_text(
    dict_name: &str,
    raw_text: &str,
    default_weight: u32,
) -> Result<(Vec<u8>, usize), String> {
    let text = raw_text.strip_prefix('\u{FEFF}').unwrap_or(raw_text);
    let mut body = String::with_capacity(text.len().saturating_mul(2).max(256));
    let mut count = 0usize;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split('\t');
        let Some(word) = parts.next().and_then(sanitize_word_token) else {
            continue;
        };
        let Some(py) = crate::builtin_engine::annotate_chinese_word_pinyin(word) else {
            continue;
        };
        // D16: Validate annotated pinyin with the exact same loader rule before counting & writing!
        if !is_valid_normalized_pinyin(&py) {
            continue;
        }
        let weight = parts
            .next()
            .and_then(|w| w.trim().parse::<u64>().ok())
            .map(|f| ((f / 10).max(10)).min(50_000) as u32)
            .unwrap_or(default_weight)
            .clamp(1, 50_000);
        body.push_str(word);
        body.push('\t');
        body.push_str(&py);
        body.push('\t');
        body.push_str(&weight.to_string());
        body.push('\n');
        count += 1;
        if body.len() > MAX_EXTRA_DICT_BYTES.saturating_sub(256) {
            return Err("生成后的词库文件超过 80 MiB 限制".into());
        }
    }
    if count == 0 {
        return Err("词库格式校验失败：未检测到可注音的有效中文词条".into());
    }
    let rev = format!("{:016x}", fnv1a_64(body.as_bytes()));
    let mut out = String::with_capacity(body.len() + 128);
    out.push_str(DICT_REV_HEADER);
    out.push_str(&rev);
    out.push('\n');
    out.push_str(&format!(
        "---\nname: {dict_name}\nversion: \"1.0\"\nsort: by_weight\n...\n"
    ));
    out.push_str(&body);
    if out.len() > MAX_EXTRA_DICT_BYTES {
        return Err("生成后的词库文件超过 80 MiB 限制".into());
    }
    Ok((out.into_bytes(), count))
}

/// D01: Extract raw untrimmed stem (strip ONLY path separators & known extensions) for collision-free hashing,
/// so `a.txt` vs `a .txt` and `a-b.txt` vs `a_b.txt` ALWAYS produce distinct IDs!
fn extract_raw_untrimmed_stem(display_name: &str) -> &str {
    let base = display_name
        .rsplit(|c| c == '/' || c == '\\')
        .next()
        .unwrap_or(display_name);
    base.strip_suffix(".dict.yaml")
        .or_else(|| base.strip_suffix(".dict.yml"))
        .or_else(|| base.strip_suffix(".yaml"))
        .or_else(|| base.strip_suffix(".yml"))
        .or_else(|| base.strip_suffix(".tsv"))
        .or_else(|| base.strip_suffix(".txt"))
        .unwrap_or(base)
}

fn sanitize_custom_title(raw_stem: &str) -> String {
    let cleaned: String = raw_stem
        .chars()
        .filter(|c| !c.is_control() && *c != '\t')
        .take(48)
        .collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() {
        "自定义词库".to_string()
    } else {
        cleaned
    }
}

/// D01: Hash the exact raw untrimmed stem directly (never substituting fallback display name before hashing)
/// so `.txt` (`""`) and `自定义词库.txt` (`"自定义词库"`) NEVER collide!
fn derive_custom_dict_id(raw_untrimmed_stem: &str) -> String {
    let mut ascii_slug = String::new();
    let mut prev_us = false;
    for ch in raw_untrimmed_stem.chars() {
        if ch.is_ascii_alphanumeric() {
            ascii_slug.push(ch.to_ascii_lowercase());
            prev_us = false;
        } else if !ascii_slug.is_empty() && !prev_us {
            ascii_slug.push('_');
            prev_us = true;
        }
    }
    let trimmed_slug = ascii_slug.trim_matches('_');
    let hash12 = format!(
        "{:012x}",
        fnv1a_64(raw_untrimmed_stem.as_bytes()) & 0x0000_ffff_ffff_ffff
    );
    let prefix: String = trimmed_slug.chars().take(32).collect();
    let prefix = prefix.trim_end_matches('_');
    let suffix = if prefix.is_empty() {
        format!("u_{hash12}")
    } else {
        format!("{prefix}_{hash12}")
    };
    format!("{CUSTOM_DICT_PREFIX}{suffix}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CustomColumnSpec {
    text_idx: usize,
    code_idx: Option<usize>,
    weight_idx: Option<usize>,
}

fn is_ascii_pinyin_like(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty()
        && t.bytes()
            .all(|b| b.is_ascii_lowercase() || b == b' ')
        && t.bytes().any(|b| b.is_ascii_lowercase())
}

fn strip_yaml_inline_comment(s: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    for (i, ch) in s.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' if !in_single && !in_double => return s[..i].trim_end(),
            _ => {}
        }
    }
    s.trim_end()
}

/// Validates and normalizes a user-supplied custom dictionary (Rime `.dict.yaml` including
/// Wanxiang / Rime-Ice / Rime-Frost / `columns: [text, weight]`, `word\tpinyin[\tweight]` TSV,
/// `pinyin\tword[\tweight]` TSV, or plain Chinese `word[\tfreq]` word list) into a clean
/// managed Rime `.dict.yaml` stored at `extra_dicts/custom_<slug>.dict.yaml`.
pub fn normalize_custom_dict_bytes(
    display_name: &str,
    raw_bytes: &[u8],
) -> Result<(String, String, Vec<u8>, usize), String> {
    if raw_bytes.is_empty() {
        return Err("词库文件为空".into());
    }
    if raw_bytes.len() > MAX_EXTRA_DICT_BYTES {
        return Err(format!(
            "词库文件超过 80 MiB 限制 ({} bytes)",
            raw_bytes.len()
        ));
    }
    let raw_text = std::str::from_utf8(raw_bytes)
        .map_err(|_| "词库文件必须是 UTF-8 编码的文本（.dict.yaml / .txt / .tsv）".to_string())?;
    let text = raw_text.strip_prefix('\u{FEFF}').unwrap_or(raw_text);

    let raw_stem = extract_raw_untrimmed_stem(display_name);
    let title = sanitize_custom_title(raw_stem);
    let dict_id = derive_custom_dict_id(raw_stem);
    if !is_valid_custom_dict_id(&dict_id) {
        return Err("无法生成合法的自定义词库标识".into());
    }

    // D02 + D02b: Strictly bound YAML header scan by exact raw bytes INCLUDING BOM (<= 64 KiB, CRLF-accurate),
    // ignore truncated trailing segment when window did not reach EOF, reject > 600 lines, and reject > 8 columns!
    const MAX_YAML_HEADER_BYTES: usize = 64 * 1024;
    let bom_len = raw_text.len().saturating_sub(text.len());
    let mut header_end_byte = text.len().min(MAX_YAML_HEADER_BYTES.saturating_sub(bom_len));
    while header_end_byte > 0 && !text.is_char_boundary(header_end_byte) {
        header_end_byte -= 1;
    }
    let window_reached_eof = header_end_byte == text.len();
    let header_window = &text[..header_end_byte];
    let mut saw_yaml_start = false;
    let mut body_start_byte = 0usize;
    let mut col_spec: Option<CustomColumnSpec> = None;
    let mut parsed_cols: Vec<String> = Vec::with_capacity(4);
    let mut in_columns_block = false;
    let mut offset = 0usize;
    let mut line_idx = 0usize;
    for seg in header_window.split_inclusive('\n') {
        if !window_reached_eof && !seg.ends_with('\n') {
            break;
        }
        if line_idx >= 600 {
            if saw_yaml_start {
                return Err("Rime .dict.yaml 头部超过 600 行限制".into());
            }
            break;
        }
        line_idx += 1;
        let next_offset = offset + seg.len();
        let line_no_nl = seg.trim_end_matches(&['\r', '\n'][..]);
        let t = line_no_nl.trim();
        if t == "---" && !saw_yaml_start {
            saw_yaml_start = true;
            offset = next_offset;
            continue;
        }
        if saw_yaml_start {
            if t == "..." {
                body_start_byte = next_offset;
                break;
            }
            // D02b-1 + D02b-2: Allow optional whitespace before colon (`columns :`) and strip inline `#` YAML comments outside quotes!
            let t_clean = strip_yaml_inline_comment(t);
            if let Some((k, v)) = t_clean.split_once(':') {
                if k.trim() == "columns" {
                    let inline = v.trim();
                    if inline.is_empty() {
                        in_columns_block = true;
                    } else if let Some(inner) =
                        inline.strip_prefix('[').and_then(|s| s.strip_suffix(']'))
                    {
                        in_columns_block = false;
                        parsed_cols.clear();
                        if !inner.trim().is_empty() {
                            for item in inner.split(',') {
                                if parsed_cols.len() >= 8 {
                                    return Err("Rime .dict.yaml 头部 columns 超过 8 列限制".into());
                                }
                                let col = item.trim().trim_matches(&['"', '\''][..]).trim();
                                if col.is_empty() {
                                    return Err("Rime .dict.yaml 头部 columns 包含空列定义".into());
                                }
                                parsed_cols.push(
                                    col.chars()
                                        .take(32)
                                        .collect::<String>()
                                        .to_ascii_lowercase(),
                                );
                            }
                        }
                    } else {
                        return Err("Rime .dict.yaml 头部 columns 格式无效".into());
                    }
                    offset = next_offset;
                    continue;
                }
            }
            if in_columns_block {
                if let Some(rest) = t_clean.strip_prefix('-') {
                    if parsed_cols.len() >= 8 {
                        return Err("Rime .dict.yaml 头部 columns 超过 8 列限制".into());
                    }
                    let col = rest.trim().trim_matches(&['"', '\''][..]).trim();
                    if col.is_empty() {
                        return Err("Rime .dict.yaml 头部 columns 包含空列定义".into());
                    }
                    parsed_cols.push(
                        col.chars()
                            .take(32)
                            .collect::<String>()
                            .to_ascii_lowercase(),
                    );
                    offset = next_offset;
                    continue;
                } else if !t_clean.is_empty() {
                    in_columns_block = false;
                }
            }
        }
        offset = next_offset;
    }
    if saw_yaml_start && body_start_byte == 0 {
        return Err("Rime .dict.yaml 头部超过 64 KiB / 600 行或缺少头部分隔线 `...`".into());
    }
    // D02b-2: Resolve exact column positions for `text`, `code`, and `weight` across ANY permutation!
    if !parsed_cols.is_empty() {
        if let Some(text_idx) = parsed_cols.iter().position(|c| c == "text") {
            col_spec = Some(CustomColumnSpec {
                text_idx,
                code_idx: parsed_cols.iter().position(|c| c == "code"),
                weight_idx: parsed_cols.iter().position(|c| c == "weight"),
            });
        }
    }

    let mut body = String::with_capacity(text.len().min(MAX_EXTRA_DICT_BYTES).max(512));
    let mut count = 0usize;
    let default_weight = 400u32;
    for line in text[body_start_byte..].lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parsed: Option<(&str, String, u32)> = (|| {
            if let Some(spec) = col_spec {
                let cols: Vec<&str> = line.split('\t').take(8).map(str::trim).collect();
                let word_raw = *cols.get(spec.text_idx)?;
                if word_raw.is_empty() {
                    return None;
                }
                let word = sanitize_word_token(word_raw)?;
                let code_cell = spec
                    .code_idx
                    .and_then(|idx| cols.get(idx).copied())
                    .filter(|s| !s.is_empty());
                let weight_cell = spec
                    .weight_idx
                    .and_then(|idx| cols.get(idx).copied())
                    .filter(|s| !s.is_empty());
                // Support standard Rime `[text, code, weight]` rows where code is omitted and weight sits in col 1 (e.g. `词\t500`)
                let (py, wt) = if let Some(py_raw) = code_cell {
                    if weight_cell.is_none()
                        && spec.text_idx == 0
                        && spec.code_idx == Some(1)
                        && py_raw.bytes().all(|b| b.is_ascii_digit())
                    {
                        let py = crate::builtin_engine::annotate_chinese_word_pinyin(word)?;
                        let wt = py_raw.parse::<u32>().unwrap_or(default_weight).clamp(1, 500_000);
                        (py, wt)
                    } else {
                        let py = strip_pinyin_tones(py_raw);
                        let wt = weight_cell
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(default_weight)
                            .clamp(1, 500_000);
                        (py, wt)
                    }
                } else {
                    let py = crate::builtin_engine::annotate_chinese_word_pinyin(word)?;
                    let wt = weight_cell
                        .and_then(|s| s.parse::<u32>().ok())
                        .unwrap_or(default_weight)
                        .clamp(1, 500_000);
                    (py, wt)
                };
                Some((word, py, wt))
            } else {
                let mut parts = line.split('\t');
                let c0 = parts.next().map(str::trim).filter(|s| !s.is_empty())?;
                let c1 = parts.next().map(str::trim).filter(|s| !s.is_empty());
                let c2 = parts.next().map(str::trim).filter(|s| !s.is_empty());
                if let Some(col1) = c1 {
                    if c2.is_none() && col1.bytes().all(|b| b.is_ascii_digit()) {
                        let word = sanitize_word_token(c0)?;
                        let py = crate::builtin_engine::annotate_chinese_word_pinyin(word)?;
                        let wt = col1
                            .parse::<u64>()
                            .map(|f| f.clamp(1, 500_000) as u32)
                            .unwrap_or(default_weight);
                        Some((word, py, wt))
                    } else if is_ascii_pinyin_like(c0) && col1.chars().any(is_cjk_han) {
                        let word = sanitize_word_token(col1)?;
                        let py = strip_pinyin_tones(c0);
                        let wt = c2
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(default_weight)
                            .clamp(1, 500_000);
                        Some((word, py, wt))
                    } else {
                        let word = sanitize_word_token(c0)?;
                        let py = strip_pinyin_tones(col1);
                        let wt = c2
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(default_weight)
                            .clamp(1, 500_000);
                        Some((word, py, wt))
                    }
                } else {
                    let word = sanitize_word_token(c0)?;
                    let py = crate::builtin_engine::annotate_chinese_word_pinyin(word)?;
                    Some((word, py, default_weight))
                }
            }
        })();

        if let Some((word, py, wt)) = parsed {
            // D16: Enforce identical pinyin validity check across ALL paths (manual + auto-annotated)!
            if !is_valid_normalized_pinyin(&py) {
                continue;
            }
            body.push_str(word);
            body.push('\t');
            body.push_str(&py);
            body.push('\t');
            body.push_str(&wt.to_string());
            body.push('\n');
            count += 1;
            if body.len() > MAX_EXTRA_DICT_BYTES.saturating_sub(512) {
                return Err("整理后的词库文件超过 80 MiB 限制".into());
            }
        }
    }

    if count == 0 {
        return Err(
            "未检测到有效词条（支持 Rime .dict.yaml、词+拼音 TSV 或纯中文词表 .txt）".into(),
        );
    }
    let rev = format!("{:016x}", fnv1a_64(body.as_bytes()));
    let mut out = String::with_capacity(body.len() + 256);
    out.push_str(CUSTOM_TITLE_HEADER);
    out.push_str(&title);
    out.push('\n');
    out.push_str(DICT_REV_HEADER);
    out.push_str(&rev);
    out.push('\n');
    out.push_str("# xingyu-source: custom\n");
    out.push_str(&format!(
        "---\nname: {dict_id}\nversion: \"1.0\"\nsort: by_weight\n...\n"
    ));
    out.push_str(&body);
    if out.len() > MAX_EXTRA_DICT_BYTES {
        return Err("整理后的词库文件超过 80 MiB 限制".into());
    }
    Ok((dict_id, title, out.into_bytes(), count))
}

pub fn normalize_custom_dict_from_file(
    display_name: &str,
    src_path: &Path,
) -> Result<(String, String, Vec<u8>, usize), String> {
    // D03 / MAC03: Single-FD bounded read (no TOCTOU / no unbounded fs::read).
    let raw = read_file_bounded(src_path, MAX_EXTRA_DICT_BYTES)?;
    if raw.is_empty() {
        return Err("词库文件为空".into());
    }
    let fallback_name = src_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("自定义词库");
    let effective_name = if display_name.trim().is_empty() {
        fallback_name
    } else {
        display_name
    };
    normalize_custom_dict_bytes(effective_name, &raw)
}

fn read_custom_dict_title(path: &Path, fallback_id: &str) -> String {
    let Ok(f) = fs::File::open(path) else {
        return fallback_id.to_string();
    };
    let mut reader = BufReader::new(f);
    let mut first_line = String::new();
    // D04: Bounded first-line read (max 512 bytes) so a crafted mega-line file never spikes memory!
    if read_line_bounded(&mut reader, &mut first_line, 512).is_ok() {
        if let Some(rest) = first_line.trim().strip_prefix(CUSTOM_TITLE_HEADER) {
            let t = rest.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
    }
    fallback_id
        .strip_prefix(CUSTOM_DICT_PREFIX)
        .unwrap_or(fallback_id)
        .to_string()
}

static ENTRY_COUNT_CACHE: OnceLock<Mutex<HashMap<(PathBuf, u64, u128, u64), usize>>> =
    OnceLock::new();

fn count_dict_entries_cached_res(
    path: &Path,
    size_bytes: u64,
    mtime_ms: u128,
) -> std::io::Result<usize> {
    if size_bytes as usize > MAX_EXTRA_DICT_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "词库文件超过 80 MiB 限制",
        ));
    }
    let head_fp = file_head_fingerprint(path);
    let cache = ENTRY_COUNT_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (path.to_path_buf(), size_bytes, mtime_ms, head_fp);
    if let Ok(map) = cache.lock() {
        if let Some(&cnt) = map.get(&key) {
            return Ok(cnt);
        }
    }
    // DICT04 + D04: Validate metadata on the exact opened FD, bound line length & cumulative bytes!
    let scanned: std::io::Result<usize> = (|| {
        let (f, _) = open_regular_file_bounded_io(path, MAX_EXTRA_DICT_BYTES)?;
        let mut reader = BufReader::with_capacity(
            64 * 1024,
            f.take((MAX_EXTRA_DICT_BYTES as u64).saturating_add(1)),
        );
        let mut buf = String::new();
        let mut in_body = false;
        let mut cnt = 0usize;
        let mut total_read = 0u64;
        loop {
            match read_line_bounded(&mut reader, &mut buf, 4096) {
                Ok(0) => break,
                Ok(n) => {
                    total_read = total_read.saturating_add(n as u64);
                    if total_read > MAX_EXTRA_DICT_BYTES as u64 {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "词库文件在扫描过程中超过 80 MiB 限制",
                        ));
                    }
                    if !in_body {
                        if buf.trim() == "..." {
                            in_body = true;
                        }
                    } else if is_valid_dict_yaml_line(&buf) {
                        cnt += 1;
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Ok(cnt)
    })();
    match scanned {
        Ok(count) => {
            if let Ok(mut map) = cache.lock() {
                if map.len() > 128 {
                    map.clear();
                }
                map.insert(key, count);
            }
            Ok(count)
        }
        Err(e) => Err(e),
    }
}

fn count_dict_entries_cached(path: &Path, size_bytes: u64, mtime_ms: u128) -> usize {
    count_dict_entries_cached_res(path, size_bytes, mtime_ms).unwrap_or(0)
}

/// DICT03 + D04: Fair water-filling entry budget across ALL platforms (25k on iOS Jetsam ceiling,
/// 1.2M on desktop/Android so adversarial 80 MiB short-line files can NEVER OOM!).
fn compute_entry_budgets<'a>(enabled_counts: &[(&'a str, usize)]) -> HashMap<&'a str, usize> {
    let mut result: HashMap<&str, usize> = HashMap::with_capacity(enabled_counts.len());
    let mut remaining = MAX_TOTAL_EXTRA_ENTRIES;
    let mut pending: Vec<(&str, usize)> = enabled_counts.to_vec();
    while !pending.is_empty() && remaining > 0 {
        let share = (remaining / pending.len()).max(1);
        let mut next_pending = Vec::new();
        let mut any_satisfied = false;
        for (id, need) in pending {
            if need <= share {
                let take = need.min(remaining);
                result.insert(id, take);
                remaining = remaining.saturating_sub(take);
                any_satisfied = true;
            } else {
                next_pending.push((id, need));
            }
        }
        if !any_satisfied {
            let n = next_pending.len();
            let base = remaining / n;
            let extra = remaining % n;
            for (i, (id, _)) in next_pending.into_iter().enumerate() {
                result.insert(id, base + if i < extra { 1 } else { 0 });
            }
            break;
        }
        pending = next_pending;
    }
    result
}

pub fn list_extra_dicts(
    data_dir: &Path,
    use_extended_dicts: bool,
    enabled_ids: &[String],
) -> Vec<ExtraDictStatus> {
    list_extra_dicts_with_loaded(data_dir, use_extended_dicts, enabled_ids, None)
}

struct DictListRow {
    id: String,
    name: String,
    name_en: String,
    description: String,
    approx_size: String,
    download_url: String,
    source: String,
    license: String,
    is_custom: bool,
    installed: bool,
    enabled: bool,
    size_bytes: u64,
    entry_count: usize,
}

/// DICT03: When `actual_loaded` is supplied (from `BuiltinEngine::loaded_extra_stats()`), report
/// true in-memory loaded counts & truncation flags (zero after `drop_extra_dicts`, accurate on iOS).
/// Lists all curated official dicts followed by any locally imported `custom_*.dict.yaml` files.
pub fn list_extra_dicts_with_loaded(
    data_dir: &Path,
    use_extended_dicts: bool,
    enabled_ids: &[String],
    actual_loaded: Option<&HashMap<String, (usize, bool)>>,
) -> Vec<ExtraDictStatus> {
    let enabled_set: HashSet<&str> = enabled_ids.iter().map(|s| s.as_str()).collect();
    let dir = extra_dicts_dir(data_dir);
    let mut rows: Vec<DictListRow> = Vec::with_capacity(EXTRA_DICT_CATALOG.len() + 4);

    for spec in EXTRA_DICT_CATALOG {
        let path = dir.join(format!("{}.dict.yaml", spec.id));
        let meta = fs::metadata(&path).ok();
        let installed = meta.as_ref().map(|m| m.is_file()).unwrap_or(false);
        let size_bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let mtime_ms = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let entry_count = if installed {
            count_dict_entries_cached(&path, size_bytes, mtime_ms)
        } else {
            0
        };
        let enabled = use_extended_dicts && installed && enabled_set.contains(spec.id);
        rows.push(DictListRow {
            id: spec.id.to_string(),
            name: spec.name.to_string(),
            name_en: spec.name_en.to_string(),
            description: spec.description.to_string(),
            approx_size: spec.approx_size.to_string(),
            download_url: extra_dict_download_url(spec),
            source: spec.source.to_string(),
            license: spec.license.to_string(),
            is_custom: false,
            installed,
            enabled,
            size_bytes,
            entry_count,
        });
    }

    // Discover locally imported `custom_*.dict.yaml` files.
    let mut custom_files: Vec<(String, PathBuf, u64, u128)> = Vec::new();
    if let Ok(rd) = fs::read_dir(&dir) {
        for entry in rd.flatten() {
            let fname = entry.file_name();
            let Some(name_str) = fname.to_str() else {
                continue;
            };
            let Some(stem) = name_str.strip_suffix(".dict.yaml") else {
                continue;
            };
            if !is_valid_custom_dict_id(stem) {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis())
                .unwrap_or(0);
            custom_files.push((stem.to_string(), path, meta.len(), mtime_ms));
        }
    }
    custom_files.sort_by(|a, b| a.0.cmp(&b.0));

    for (id, path, size_bytes, mtime_ms) in custom_files {
        let title = read_custom_dict_title(&path, &id);
        let entry_count = count_dict_entries_cached(&path, size_bytes, mtime_ms);
        let enabled = use_extended_dicts && enabled_set.contains(id.as_str());
        rows.push(DictListRow {
            id,
            name: title.clone(),
            name_en: title,
            description: "本机导入的自定义词库（100% 离线本地保存，支持 Rime .dict.yaml 与中文词表）"
                .to_string(),
            approx_size: format_human_size(size_bytes),
            download_url: String::new(),
            source: "custom".to_string(),
            license: "本地导入".to_string(),
            is_custom: true,
            installed: true,
            enabled,
            size_bytes,
            entry_count,
        });
    }

    let budgets = if actual_loaded.is_none() {
        let active_counts: Vec<(&str, usize)> = rows
            .iter()
            .filter(|r| r.enabled)
            .map(|r| (r.id.as_str(), r.entry_count))
            .collect();
        Some(
            compute_entry_budgets(&active_counts)
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect::<HashMap<String, usize>>(),
        )
    } else {
        None
    };

    rows.into_iter()
        .map(|row| {
            let (loaded_entries, truncated) = if let Some(actual) = actual_loaded {
                if row.enabled {
                    // D04b-1: Trust the engine's exact truncation flag directly (so duplicate-word dedup is NOT misreported as truncated!)
                    actual.get(&row.id).copied().unwrap_or((0, false))
                } else {
                    (0, false)
                }
            } else if row.enabled {
                let ld = budgets
                    .as_ref()
                    .and_then(|b| b.get(&row.id).copied())
                    .unwrap_or(0)
                    .min(row.entry_count);
                (ld, ld < row.entry_count)
            } else {
                (0, false)
            };
            ExtraDictStatus {
                id: row.id,
                name: row.name,
                name_en: row.name_en,
                description: row.description,
                approx_size: row.approx_size,
                download_url: row.download_url,
                installed: row.installed,
                enabled: row.enabled,
                size_bytes: row.size_bytes,
                entry_count: row.entry_count,
                loaded_entries,
                truncated,
                source: row.source,
                license: row.license,
                is_custom: row.is_custom,
            }
        })
        .collect()
}

pub enum ConditionalDictDownload {
    NotModified {
        etag: Option<String>,
    },
    Updated {
        spec: ExtraDictSpec,
        url: String,
        bytes: Vec<u8>,
        entries: usize,
        etag: Option<String>,
    },
}

fn is_retryable_dict_http_status(status: reqwest::StatusCode) -> bool {
    matches!(
        status.as_u16(),
        408 | 429 | 500 | 502 | 503 | 504
    )
}

/// Conditional download supporting HTTP `If-None-Match` ETag validation (304 Not Modified -> 0 bytes transferred)
/// with automatic retry + HTTP/1.1 fallback on transient network/TLS resets, while enforcing the exact same
/// 80 MiB cap, UTF-8 check, and dictionary normalizers.
pub async fn download_extra_dict_bytes_conditional(
    id: &str,
    if_none_match: Option<&str>,
) -> Result<ConditionalDictDownload, String> {
    const MAX_ATTEMPTS: usize = 4;
    const BACKOFF_MS: [u64; 3] = [600, 1500, 3000];

    let spec = find_extra_dict(id).ok_or_else(|| format!("不支持的扩展词库 ID: {id}"))?;
    let url = extra_dict_download_url(spec);
    let clean_etag = if_none_match
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut last_err = String::new();
    let mut final_bytes_opt: Option<(Vec<u8>, Option<String>)> = None;

    for attempt in 0..MAX_ATTEMPTS {
        if attempt > 0 {
            let delay_ms = BACKOFF_MS[(attempt - 1).min(BACKOFF_MS.len() - 1)];
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        }
        let mut builder = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(180))
            .pool_max_idle_per_host(0);
        // Retry on fresh HTTP/1.1 connections to bypass transient HTTP/2 stream resets on raw.githubusercontent.com.
        if attempt >= 1 {
            builder = builder.http1_only();
        }
        let client = builder
            .build()
            .map_err(|e| format!("初始化下载客户端失败: {e}"))?;

        let mut req = client.get(&url).header(
            reqwest::header::USER_AGENT,
            format!("XingYuIME/{}", env!("CARGO_PKG_VERSION")),
        );
        if let Some(ref etag) = clean_etag {
            req = req.header(reqwest::header::IF_NONE_MATCH, etag.as_str());
        }

        let mut resp = match req.send().await {
            Ok(r) => r,
            Err(e) => {
                last_err = format!("下载词库 {} 失败（网络波动）: {e}", spec.name);
                continue;
            }
        };
        let resp_etag = resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
            return Ok(ConditionalDictDownload::NotModified { etag: resp_etag });
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let err_msg = format!("下载词库 {} 返回 HTTP {}", spec.name, status.as_u16());
            if is_retryable_dict_http_status(status) && attempt + 1 < MAX_ATTEMPTS {
                last_err = err_msg;
                continue;
            }
            return Err(err_msg);
        }
        if let Some(len) = resp.content_length() {
            if len as usize > MAX_EXTRA_DICT_BYTES {
                return Err(format!("词库文件超过 80 MiB 限制 ({len} bytes)"));
            }
        }
        let mut bytes = Vec::new();
        let mut stream_err: Option<String> = None;
        loop {
            match resp.chunk().await {
                Ok(Some(chunk)) => {
                    if bytes.len().saturating_add(chunk.len()) > MAX_EXTRA_DICT_BYTES {
                        return Err("词库文件超过 80 MiB 限制".into());
                    }
                    bytes.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Err(e) => {
                    stream_err = Some(format!("读取词库 {} 数据流失败: {e}", spec.name));
                    break;
                }
            }
        }
        if let Some(e) = stream_err {
            last_err = e;
            continue;
        }
        final_bytes_opt = Some((bytes, resp_etag));
        break;
    }

    let (bytes, resp_etag) = match final_bytes_opt {
        Some(v) => v,
        None => {
            return Err(format!(
                "{last_err}（已自动重试 {MAX_ATTEMPTS} 次）"
            ));
        }
    };
    let text = String::from_utf8(bytes).map_err(|_| "词库文件不是有效的 UTF-8 文本".to_string())?;
    let (final_bytes, entries) = match spec.format {
        DictDownloadFormat::WanxiangYaml => {
            let entries = count_dict_entries(&text);
            if entries == 0 {
                return Err("词库格式校验失败：未检测到有效 Rime 词条".into());
            }
            (text.into_bytes(), entries)
        }
        DictDownloadFormat::RimeYamlCjkFiltered { default_weight } => {
            normalize_cjk_rime_yaml(spec.id, &text, default_weight)?
        }
        DictDownloadFormat::WordFreqText { default_weight } => {
            normalize_word_freq_text(spec.id, &text, default_weight)?
        }
    };
    Ok(ConditionalDictDownload::Updated {
        spec: *spec,
        url,
        bytes: final_bytes,
        entries,
        etag: resp_etag,
    })
}

/// EXTRA03: Downloads and validates/normalizes an official optional dictionary purely in memory
/// so callers can check handle closure & commit atomically under lock before writing disk.
pub async fn download_extra_dict_bytes(
    id: &str,
) -> Result<(ExtraDictSpec, String, Vec<u8>, usize), String> {
    match download_extra_dict_bytes_conditional(id, None).await? {
        ConditionalDictDownload::Updated {
            spec,
            url,
            bytes,
            entries,
            ..
        } => Ok((spec, url, bytes, entries)),
        ConditionalDictDownload::NotModified { .. } => {
            Err("词库下载意外返回 304 状态".to_string())
        }
    }
}

pub fn write_extra_dict_bytes(
    data_dir: &Path,
    spec: ExtraDictSpec,
    url: String,
    bytes: &[u8],
    entries: usize,
) -> Result<ExtraDictStatus, String> {
    let target = extra_dict_path(data_dir, spec.id).ok_or("无效词库路径")?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建词库目录失败: {e}"))?;
    }
    atomic_write_bytes(&target, bytes).map_err(|e| format!("写入词库文件失败: {e}"))?;
    Ok(ExtraDictStatus {
        id: spec.id.to_string(),
        name: spec.name.to_string(),
        name_en: spec.name_en.to_string(),
        description: spec.description.to_string(),
        approx_size: spec.approx_size.to_string(),
        download_url: url,
        installed: true,
        enabled: true,
        size_bytes: bytes.len() as u64,
        entry_count: entries,
        loaded_entries: entries,
        truncated: false,
        source: spec.source.to_string(),
        license: spec.license.to_string(),
        is_custom: false,
    })
}

pub fn write_custom_dict_bytes(
    data_dir: &Path,
    dict_id: &str,
    title: &str,
    bytes: &[u8],
    entries: usize,
) -> Result<ExtraDictStatus, String> {
    if !is_valid_custom_dict_id(dict_id) {
        return Err(format!("无效的自定义词库 ID: {dict_id}"));
    }
    let target = extra_dict_path(data_dir, dict_id).ok_or("无效词库路径")?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建词库目录失败: {e}"))?;
    }
    atomic_write_bytes(&target, bytes).map_err(|e| format!("写入自定义词库失败: {e}"))?;
    let size_bytes = bytes.len() as u64;
    Ok(ExtraDictStatus {
        id: dict_id.to_string(),
        name: title.to_string(),
        name_en: title.to_string(),
        description: "本机导入的自定义词库（100% 离线本地保存，支持 Rime .dict.yaml 与中文词表）"
            .to_string(),
        approx_size: format_human_size(size_bytes),
        download_url: String::new(),
        installed: true,
        enabled: true,
        size_bytes,
        entry_count: entries,
        loaded_entries: entries,
        truncated: false,
        source: "custom".to_string(),
        license: "本地导入".to_string(),
        is_custom: true,
    })
}

/// R34-07: Write downloaded official extra dict bytes strictly inside `with_settings_lock` after
/// verifying journal recovery, absence of `profile_switch.journal`, and original `DictTxIdentity`!
pub fn write_extra_dict_bytes_for_identity(
    data_dir: &Path,
    spec: ExtraDictSpec,
    url: String,
    bytes: &[u8],
    entries: usize,
    expected_identity: &DictTxIdentity,
) -> Result<(ExtraDictStatus, bool), String> {
    crate::settings::with_settings_lock(data_dir, || -> Result<(ExtraDictStatus, bool), String> {
        guard_dict_tx_in_lock(data_dir, Some(expected_identity))?;
        let existed_before = extra_dict_path(data_dir, spec.id)
            .map(|p| p.exists())
            .unwrap_or(false);
        let status = write_extra_dict_bytes(data_dir, spec, url, bytes, entries)?;
        Ok((status, existed_before))
    })
}

pub async fn install_extra_dict(data_dir: &Path, id: &str) -> Result<ExtraDictStatus, String> {
    let (spec, url, bytes, entries) = download_extra_dict_bytes(id).await?;
    write_extra_dict_bytes(data_dir, spec, url, &bytes, entries)
}

pub fn remove_extra_dict(data_dir: &Path, id: &str) -> Result<(), String> {
    let target =
        extra_dict_path(data_dir, id).ok_or_else(|| format!("不支持的扩展词库 ID: {id}"))?;
    match fs::remove_file(&target) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("删除词库失败: {e}")),
    }
}

/// Parses enabled installed optional/custom dicts into `(space_separated_ascii_pinyin, word, weight)`
/// for pure-Rust `BuiltinEngine` lookup across Windows/macOS/Android/iOS/iPadOS.
pub fn parse_dict_yaml_entries(content: &str) -> Vec<(String, String, u32)> {
    let mut out = Vec::new();
    let mut in_body = false;
    for line in content.lines() {
        if !in_body {
            if line.trim() == "..." {
                in_body = true;
            }
            continue;
        }
        if let Some(entry) = parse_dict_yaml_line(line) {
            out.push(entry);
        }
    }
    out
}

pub fn load_enabled_extra_dict_entries(
    data_dir: &Path,
    enabled_ids: &[String],
) -> Vec<(String, String, u32)> {
    load_enabled_extra_dict_entries_ex(data_dir, enabled_ids)
        .map(|(entries, _)| entries)
        .unwrap_or_default()
}

pub fn load_enabled_extra_dict_entries_ex(
    data_dir: &Path,
    enabled_ids: &[String],
) -> std::io::Result<(Vec<(String, String, u32)>, HashMap<String, (usize, bool)>)> {
    let mut all = Vec::new();
    let stats = stream_enabled_extra_dict_entries_ex(data_dir, enabled_ids, |py, word, wt| {
        all.push((py, word, wt));
        (true, false)
    })?;
    Ok((all, stats))
}

/// DICT03 + DICT04 + D04 + D04b:
/// Streams enabled dicts with exact opened-FD validation, cumulative 80 MiB read-overrun rejection,
/// fair water-filling entry budgets, and per-dict `(total_entries, budget_truncated)` metadata so callers
/// (e.g. `BuiltinEngine::build_extra_dict_maps`) can compute exact final post-eviction union statistics!
pub fn stream_enabled_extra_dict_entries_by_dict<F>(
    data_dir: &Path,
    enabled_ids: &[String],
    mut on_entry: F,
) -> std::io::Result<HashMap<String, (usize, bool)>>
where
    F: FnMut(&str, String, String, u32),
{
    let mut valid_files: Vec<(&str, PathBuf, u64, u128)> = Vec::new();
    let mut seen_ids = HashSet::new();
    for id in enabled_ids {
        if !seen_ids.insert(id.as_str()) {
            continue;
        }
        let Some(path) = extra_dict_path(data_dir, id) else {
            continue;
        };
        let meta = match fs::metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if !meta.is_file() {
            continue;
        }
        if meta.len() as usize > MAX_EXTRA_DICT_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("扩展词库 {id} 超过 80 MiB 限制"),
            ));
        }
        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis())
            .unwrap_or(0);
        valid_files.push((id.as_str(), path, meta.len(), mtime_ms));
    }

    let mut counts = Vec::with_capacity(valid_files.len());
    let mut total_map: HashMap<&str, usize> = HashMap::with_capacity(valid_files.len());
    for &(id, ref path, len, mtime_ms) in &valid_files {
        let cnt = count_dict_entries_cached_res(path, len, mtime_ms)?;
        counts.push((id, cnt));
        total_map.insert(id, cnt);
    }
    let budgets = compute_entry_budgets(&counts);

    let mut meta_out: HashMap<String, (usize, bool)> = HashMap::with_capacity(valid_files.len());
    for (id, path, _len, _mtime_ms) in valid_files {
        let cap = budgets.get(id).copied().unwrap_or(0);
        let tot = total_map.get(id).copied().unwrap_or(0);
        if cap == 0 {
            meta_out.insert(id.to_string(), (tot, tot > 0));
            continue;
        }
        let (file, _) = match open_regular_file_bounded_io(&path, MAX_EXTRA_DICT_BYTES) {
            Ok(v) => v,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let mut reader = BufReader::with_capacity(
            64 * 1024,
            file.take((MAX_EXTRA_DICT_BYTES as u64).saturating_add(1)),
        );
        let mut line = String::new();
        let mut in_body = false;
        let mut processed_this = 0usize;
        let mut hit_cap = false;
        let mut total_read = 0u64;
        loop {
            if processed_this >= cap {
                hit_cap = true;
                break;
            }
            match read_line_bounded(&mut reader, &mut line, 4096) {
                Ok(0) => break,
                Err(e) => return Err(e),
                Ok(n) => {
                    total_read = total_read.saturating_add(n as u64);
                    if total_read > MAX_EXTRA_DICT_BYTES as u64 {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            format!("扩展词库 {id} 在加载过程中超过 80 MiB 限制"),
                        ));
                    }
                    if !in_body {
                        if line.trim() == "..." {
                            in_body = true;
                        }
                    } else if let Some((py, word, wt)) = parse_dict_yaml_line(&line) {
                        processed_this += 1;
                        on_entry(id, py, word, wt);
                    }
                }
            }
        }
        meta_out.insert(id.to_string(), (tot, hit_cap && processed_this < tot));
    }
    Ok(meta_out)
}

pub fn stream_enabled_extra_dict_entries_ex<F>(
    data_dir: &Path,
    enabled_ids: &[String],
    mut on_entry: F,
) -> std::io::Result<HashMap<String, (usize, bool)>>
where
    F: FnMut(String, String, u32) -> (bool, bool),
{
    let mut per_dict: HashMap<String, (usize, bool)> = HashMap::new();
    let meta = stream_enabled_extra_dict_entries_by_dict(
        data_dir,
        enabled_ids,
        |id, py, word, wt| {
            let (ret, trunc) = on_entry(py, word, wt);
            let e = per_dict.entry(id.to_string()).or_insert((0, false));
            if ret {
                e.0 += 1;
            }
            if trunc {
                e.1 = true;
            }
        },
    )?;
    let mut stats = HashMap::with_capacity(meta.len());
    for (id, (tot, budget_trunc)) in meta {
        let (ret, cap_trunc) = per_dict.get(&id).copied().unwrap_or((0, false));
        stats.insert(id, (ret, budget_trunc || cap_trunc || ret < tot));
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_rejects_traversal_and_unknown_ids() {
        assert_eq!(EXTRA_DICT_CATALOG.len(), 23);
        assert!(find_extra_dict("huaxue").is_some());
        assert!(find_extra_dict("mingren").is_some());
        assert!(find_extra_dict("yiren").is_some());
        assert!(find_extra_dict("diming").is_some());
        assert!(find_extra_dict("zhwiki").is_some());
        assert!(find_extra_dict("zhwiktionary").is_some());
        assert!(find_extra_dict("web_slang").is_some());
        assert!(find_extra_dict("thuocl_it").is_some());
        assert!(find_extra_dict("thuocl_car").is_some());
        assert!(find_extra_dict("thuocl_animal").is_some());
        assert!(find_extra_dict("thuocl_medical").is_some());
        assert!(find_extra_dict("../etc/passwd").is_none());
        assert!(find_extra_dict("sogou_user").is_none());
        assert!(extra_dict_path(Path::new("/tmp"), "../evil").is_none());
        assert!(extra_dict_path(Path::new("/tmp"), "custom_../evil").is_none());
        assert!(extra_dict_path(Path::new("/tmp"), "custom_").is_none());
        assert!(extra_dict_path(Path::new("/tmp"), "custom_Upper").is_none());
        assert!(extra_dict_path(Path::new("/tmp"), "custom_rime_frost_2026").is_some());
    }

    #[test]
    fn strip_tones_and_parse_wanxiang_dict() {
        assert_eq!(
            strip_pinyin_tones("yà jiǎ èr yǎng jī"),
            "ya jia er yang ji"
        );
        assert_eq!(strip_pinyin_tones("lǜ;sj nǚ;np"), "lv nv");
        let sample = "---\nname: huaxue\n...\n亚甲二氧基\tyà jiǎ èr yǎng jī\t1200\n苯丙胺\tběn bǐng àn\n";
        let entries = parse_dict_yaml_entries(sample);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0], ("ya jia er yang ji".into(), "亚甲二氧基".into(), 1200));
        assert_eq!(entries[1], ("ben bing an".into(), "苯丙胺".into(), 500));
    }

    #[test]
    fn zhwiki_filter_drops_ascii_prefixes_and_keeps_cjk() {
        let sample = "\
---
name: zhwiki
version: \"0.1\"
sort: by_weight
...
--\t
-ability\tA B I L I T Y
A-DNA\tA D N A
B站\tB zhan
富春山居图\tfu chun shan ju tu\t999
富春江—新安江风景名胜区\tfu chun jiang xin an jiang feng jing ming sheng qu
";
        // N02: Verify all three catalog default weights (200/300/350) AND explicit weight precedence!
        for (dict_id, expected_default) in [
            ("zhwiki", 200u32),
            ("zhwiktionary", 300u32),
            ("web_slang", 350u32),
        ] {
            let spec = find_extra_dict(dict_id).expect("catalog spec");
            assert_eq!(
                spec.format,
                DictDownloadFormat::RimeYamlCjkFiltered {
                    default_weight: expected_default
                }
            );
            let (bytes, cnt) = normalize_cjk_rime_yaml(dict_id, sample, expected_default).unwrap();
            assert_eq!(cnt, 3);
            let parsed = parse_dict_yaml_entries(std::str::from_utf8(&bytes).unwrap());
            assert_eq!(parsed.len(), 3);
            assert_eq!(parsed[0], ("b zhan".into(), "B站".into(), expected_default));
            assert_eq!(parsed[1], ("fu chun shan ju tu".into(), "富春山居图".into(), 999));
            assert_eq!(
                parsed[2],
                (
                    "fu chun jiang xin an jiang feng jing ming sheng qu".into(),
                    "富春江—新安江风景名胜区".into(),
                    expected_default
                )
            );
        }
        // D01: Empty stem `.txt` must NOT collide with `自定义词库.txt`!
        let id_empty = derive_custom_dict_id(extract_raw_untrimmed_stem(".txt"));
        let id_fallback = derive_custom_dict_id(extract_raw_untrimmed_stem("自定义词库.txt"));
        assert_ne!(id_empty, id_fallback);
    }

    #[test]
    fn thuocl_annotates_polyphones_and_scales_weights() {
        let sample = "\u{FEFF}字符串\t395499\r\n操作系统\t120000\r\n银行\t80000\r\nASCIIOnly\t999\r\n";
        let (bytes, cnt) = normalize_word_freq_text("thuocl_it", sample, 400).unwrap();
        assert_eq!(cnt, 3);
        let parsed = parse_dict_yaml_entries(std::str::from_utf8(&bytes).unwrap());
        assert_eq!(parsed[0], ("zi fu chuan".into(), "字符串".into(), 39549));
        assert_eq!(parsed[1], ("cao zuo xi tong".into(), "操作系统".into(), 12000));
        assert_eq!(parsed[2], ("yin hang".into(), "银行".into(), 8000));
    }

    #[test]
    fn custom_import_handles_rime_frost_tencent_and_chinese_filenames() {
        // 1. Rime-Ice/Frost tencent.dict.yaml style (`columns: [text, weight]`)
        let tencent = "\
# comment
---
name: tencent
version: \"2026-12-12\"
sort: by_weight
columns:
  - text
  - weight
...
人工智能\t9999
量子计算\t5000
";
        let (id1, title1, bytes1, cnt1) =
            normalize_custom_dict_bytes("白霜腾讯扩展.dict.yaml", tencent.as_bytes()).unwrap();
        assert!(is_valid_custom_dict_id(&id1));
        assert_eq!(title1, "白霜腾讯扩展");
        assert_eq!(cnt1, 2);
        let parsed1 = parse_dict_yaml_entries(std::str::from_utf8(&bytes1).unwrap());
        assert_eq!(parsed1[0], ("ren gong zhi neng".into(), "人工智能".into(), 9999));
        assert_eq!(parsed1[1], ("liang zi ji suan".into(), "量子计算".into(), 5000));

        // 2. Round-trip disk write + list + remove
        let tmp = std::env::temp_dir().join(format!(
            "xy_custom_dict_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        let st = write_custom_dict_bytes(&tmp, &id1, &title1, &bytes1, cnt1).unwrap();
        assert!(st.is_custom);
        assert_eq!(st.source, "custom");
        let listed = list_extra_dicts(&tmp, true, &[id1.clone()]);
        let found = listed.iter().find(|d| d.id == id1).expect("custom dict listed");
        assert_eq!(found.name, "白霜腾讯扩展");
        assert_eq!(found.entry_count, 2);
        assert!(found.enabled);
        assert!(found.is_custom);

        remove_extra_dict(&tmp, &id1).unwrap();
        let listed_after = list_extra_dicts(&tmp, true, &[]);
        assert!(listed_after.iter().all(|d| d.id != id1));
        let _ = fs::remove_dir_all(&tmp);

        // 3. Headerless `pinyin\tword\tweight`, plain word list, D01 non-collision (`a-b` vs `a_b`), and D16 >128B pinyin guard
        let mixed = "xing ye hui li xiang\t星野绘里香\t12000\n编译器\n双双双双双双双双双双双双双双双双双双双双\n";
        let (id2, _, bytes2, cnt2) =
            normalize_custom_dict_bytes("my_words.tsv", mixed.as_bytes()).unwrap();
        assert!(id2.starts_with("custom_my_words_"));
        assert_eq!(cnt2, 2); // 20x "双" = 139-byte pinyin rejected consistently by D16!
        let parsed2 = parse_dict_yaml_entries(std::str::from_utf8(&bytes2).unwrap());
        assert_eq!(parsed2.len(), cnt2);
        assert_eq!(parsed2[0], ("xing ye hui li xiang".into(), "星野绘里香".into(), 12000));
        assert_eq!(parsed2[1], ("bian yi qi".into(), "编译器".into(), 400));

        // D01: `a-b.txt` vs `a_b.txt` AND `a.txt` vs `a .txt` MUST produce distinct IDs!
        let (id_dash, _, _, _) = normalize_custom_dict_bytes("a-b.txt", "测试\n".as_bytes()).unwrap();
        let (id_under, _, _, _) = normalize_custom_dict_bytes("a_b.txt", "测试\n".as_bytes()).unwrap();
        assert_ne!(id_dash, id_under);
        let (id_plain, _, _, _) = normalize_custom_dict_bytes("a.txt", "测试\n".as_bytes()).unwrap();
        let (id_space, _, _, _) = normalize_custom_dict_bytes("a .txt", "测试\n".as_bytes()).unwrap();
        assert_ne!(id_plain, id_space);

        // D02b-1 & D02b-2: 9th column (including empty string `""`) rejected; arbitrary `[text, weight, code]` column order respected!
        let bad_cols = "---\ncolumns:\n  - a\n  - b\n  - c\n  - d\n  - e\n  - f\n  - g\n  - h\n  - i\n...\n测试\tce shi\n";
        assert!(normalize_custom_dict_bytes("badcols.dict.yaml", bad_cols.as_bytes()).is_err());
        let bad_inline_cols = "---\ncolumns: [text, code, weight, a, b, c, d, e, f]\n...\n测试\tce shi\n";
        assert!(normalize_custom_dict_bytes("badinline.dict.yaml", bad_inline_cols.as_bytes()).is_err());
        let bad_inline_empty = "---\ncolumns: [text, code, weight, a, b, c, d, e, \"\"]\n...\n测试\tce shi\n";
        assert!(normalize_custom_dict_bytes("badempty.dict.yaml", bad_inline_empty.as_bytes()).is_err());
        let good_inline_cols = "---\ncolumns: [code, text, weight]\n...\nce shi\t测试\t888\n";
        let (_, _, inline_bytes, inline_cnt) =
            normalize_custom_dict_bytes("goodinline.dict.yaml", good_inline_cols.as_bytes()).unwrap();
        assert_eq!(inline_cnt, 1);
        assert_eq!(
            parse_dict_yaml_entries(std::str::from_utf8(&inline_bytes).unwrap())[0],
            ("ce shi".into(), "测试".into(), 888)
        );
        let twc_cols = "---\ncolumns: [text, weight, code]\n...\n行\t777\thang\n";
        let (_, _, twc_bytes, twc_cnt) =
            normalize_custom_dict_bytes("twc.dict.yaml", twc_cols.as_bytes()).unwrap();
        assert_eq!(twc_cnt, 1);
        assert_eq!(
            parse_dict_yaml_entries(std::str::from_utf8(&twc_bytes).unwrap())[0],
            ("hang".into(), "行".into(), 777)
        );

        // D04b + D10c/d/e: 65-word eviction exact count == 64 & truncated == true + unique tx rev & merge rollback!
        let tx_dir = std::env::temp_dir().join(format!("xy_r4_tx_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tx_dir);
        fs::create_dir_all(&tx_dir).unwrap();
        let mut s0 = crate::settings::XingYuSettings::default();
        s0.dict.use_extended_dicts = false;
        s0.save_atomic(&tx_dir.join("settings.json")).unwrap();

        let mut payload_65 = String::from("---\nname: test65\n...\n");
        for i in 1..=65u32 {
            payload_65.push_str(&format!("词{i}\tci\t{i}\n"));
        }
        let tx1 = commit_dict_tx_on_disk(&tx_dir, "web_slang", payload_65.as_bytes(), true, &s0).unwrap();
        // D04b: BuiltinEngine exact union count must be 64 (NOT 65!) and truncated == true!
        let (_, _, stats65) = crate::builtin_engine::BuiltinEngine::build_extra_dict_maps(
            &tx_dir,
            true,
            &["web_slang".to_string()],
        )
        .unwrap();
        assert_eq!(stats65.get("web_slang"), Some(&(64, true)));

        // D10e: Concurrent unrelated edit while tx1 is in flight -> rollback must revert BOTH dict_id AND use_extended_dicts while preserving theme edit!
        let mut s_conc: crate::settings::XingYuSettings =
            serde_json::from_str(&fs::read_to_string(tx_dir.join("settings.json")).unwrap()).unwrap();
        s_conc.appearance.theme = "obsidian_dark".into();
        s_conc.save_atomic(&tx_dir.join("settings.json")).unwrap();
        let (u_after, en_after) = tx1.rollback_conditional_on_disk().unwrap();
        assert!(!u_after, "D10e: master switch must revert to false");
        assert!(en_after.is_empty(), "D10e: dict id must be removed");
        let s_after: crate::settings::XingYuSettings =
            serde_json::from_str(&fs::read_to_string(tx_dir.join("settings.json")).unwrap()).unwrap();
        assert_eq!(s_after.appearance.theme, "obsidian_dark", "D10e: concurrent edit must be preserved");

        // D10d: Two identical-content commits get distinct `# xingyu-rev:` so rolling back tx_a NEVER deletes tx_b!
        let tx_a = commit_dict_tx_on_disk(&tx_dir, "web_slang", payload_65.as_bytes(), true, &s_after).unwrap();
        let tx_b = commit_dict_tx_on_disk(&tx_dir, "web_slang", payload_65.as_bytes(), true, &s_after).unwrap();
        assert_ne!(tx_a.committed_dict_bytes, tx_b.committed_dict_bytes);
        let _ = tx_a.rollback_conditional_on_disk().unwrap();
        assert_eq!(
            fs::read(extra_dict_path(&tx_dir, "web_slang").unwrap()).unwrap(),
            tx_b.committed_dict_bytes,
            "D10d: earlier failed tx_a must NOT clobber later succeeded tx_b"
        );
        // R34-11: Rollback always locks & guards against immutable original `tx_b.data_dir` + `tx_b.identity`,
        // failing closed if active profile switched after commit!
        fs::write(tx_dir.join("active_profile_key.txt"), b"acct_switched_profile").unwrap();
        assert!(
            tx_b.rollback_conditional_on_disk().is_err(),
            "R34-11: rollback must fail closed when active profile marker changed"
        );
        let _ = fs::remove_dir_all(&tx_dir);
    }

    #[test]
    #[ignore = "requires live internet access to GitHub"]
    fn live_verify_zhwiki_and_thuocl_downloads() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        for id in ["web_slang", "zhwiktionary", "thuocl_it", "thuocl_chengyu"] {
            let t0 = std::time::Instant::now();
            let (spec, _url, bytes, entries) = rt.block_on(download_extra_dict_bytes(id)).unwrap();
            eprintln!(
                "LIVE_DICT_OK | id={} | source={} | license={} | bytes={} | entries={} | ms={}",
                spec.id,
                spec.source,
                spec.license,
                bytes.len(),
                entries,
                t0.elapsed().as_millis()
            );
            assert!(entries >= 100, "unexpectedly low entries for {id}: {entries}");
        }
    }
}
