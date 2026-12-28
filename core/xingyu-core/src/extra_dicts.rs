use crate::settings::atomic_write_bytes;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, UNIX_EPOCH};

pub const MAX_EXTRA_DICT_BYTES: usize = 32 * 1024 * 1024;
const WANXIANG_RAW_BASE: &str =
    "https://raw.githubusercontent.com/amzxyz/rime-wanxiang-data/wanxiang/dicts";

#[derive(Debug, Clone, Copy)]
pub struct ExtraDictSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub name_en: &'static str,
    pub description: &'static str,
    pub approx_size: &'static str,
}

/// All 7 official optional specialty dictionaries from amzxyz/rime-wanxiang-data (CC-BY-4.0).
pub const EXTRA_DICT_CATALOG: &[ExtraDictSpec] = &[
    ExtraDictSpec {
        id: "huaxue",
        name: "化学词库",
        name_en: "Chemistry",
        description: "有机/无机化合物、试剂、元素与化工专业术语（含亚甲二氧基等）",
        approx_size: "1.4 MB",
    },
    ExtraDictSpec {
        id: "yixue",
        name: "医学词库",
        name_en: "Medicine",
        description: "临床医学、解剖学、疾病诊断与医疗专业词汇",
        approx_size: "1.1 MB",
    },
    ExtraDictSpec {
        id: "yaopin",
        name: "药品词库",
        name_en: "Pharmaceuticals",
        description: "通用名药物、制剂、中药材与药理学名词",
        approx_size: "0.9 MB",
    },
    ExtraDictSpec {
        id: "wuzhong",
        name: "动植物物种词库",
        name_en: "Flora & Fauna",
        description: "动物、植物、昆虫、微生物与自然博物学名俗名",
        approx_size: "2.3 MB",
    },
    ExtraDictSpec {
        id: "shici",
        name: "诗词大全词库",
        name_en: "Classical Poetry",
        description: "唐诗宋词元曲名句、典故与古汉语常用表达",
        approx_size: "15.7 MB",
    },
    ExtraDictSpec {
        id: "fangyan",
        name: "国内方言词库",
        name_en: "Chinese Dialects",
        description: "粤语、吴语、川渝、东北等常见地方特色表达",
        approx_size: "9 KB",
    },
    ExtraDictSpec {
        id: "taifeng",
        name: "台风命名词库",
        name_en: "Typhoon Names",
        description: "西北太平洋气象台风官方命名与气象常用词",
        approx_size: "8 KB",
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
}

pub fn find_extra_dict(id: &str) -> Option<&'static ExtraDictSpec> {
    EXTRA_DICT_CATALOG.iter().find(|d| d.id == id)
}

pub fn extra_dicts_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("extra_dicts")
}

pub fn extra_dict_path(data_dir: &Path, id: &str) -> Option<PathBuf> {
    let spec = find_extra_dict(id)?;
    Some(extra_dicts_dir(data_dir).join(format!("{}.dict.yaml", spec.id)))
}

pub fn extra_dict_download_url(spec: &ExtraDictSpec) -> String {
    format!("{WANXIANG_RAW_BASE}/{}.dict.yaml", spec.id)
}

/// Strips tone diacritics and `;aux` codes from Wanxiang pinyin fields into pure ASCII lowercase pinyin.
pub fn strip_pinyin_tones(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for syllable in raw.split_whitespace() {
        let base = syllable.split(';').next().unwrap_or(syllable);
        if !out.is_empty() {
            out.push(' ');
        }
        for ch in base.chars() {
            let mapped = match ch {
                'ā' | 'á' | 'ǎ' | 'à' | 'Ā' | 'Á' | 'Ǎ' | 'À' => 'a',
                'ō' | 'ó' | 'ǒ' | 'ò' | 'Ō' | 'Ó' | 'Ǒ' | 'Ò' => 'o',
                'ē' | 'é' | 'ě' | 'è' | 'Ē' | 'É' | 'Ě' | 'È' => 'e',
                'ī' | 'í' | 'ǐ' | 'ì' | 'Ī' | 'Í' | 'Ǐ' | 'Ì' => 'i',
                'ū' | 'ú' | 'ǔ' | 'ù' | 'Ū' | 'Ú' | 'Ǔ' | 'Ù' => 'u',
                'ǖ' | 'ǘ' | 'ǚ' | 'ǜ' | 'ü' | 'Ǖ' | 'Ǘ' | 'Ǚ' | 'Ǜ' | 'Ü' => 'v',
                'ń' | 'ň' | 'ǹ' | 'Ń' | 'Ň' | 'Ǹ' => 'n',
                'ḿ' | 'Ḿ' => 'm',
                c if c.is_ascii_alphabetic() => c.to_ascii_lowercase(),
                _ => continue,
            };
            out.push(mapped);
        }
    }
    out.trim().to_string()
}

fn parse_dict_yaml_line(line: &str) -> Option<(String, String, u32)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let mut parts = line.split('\t');
    let word = parts.next().map(str::trim).filter(|w| !w.is_empty())?;
    let py_raw = parts.next().map(str::trim).filter(|p| !p.is_empty())?;
    let weight = parts
        .next()
        .and_then(|w| w.trim().parse::<u32>().ok())
        .unwrap_or(500)
        .max(1);
    let py = strip_pinyin_tones(py_raw);
    if py.is_empty() {
        return None;
    }
    Some((py, word.to_string(), weight))
}

fn line_has_valid_pinyin_chars(py_raw: &str) -> bool {
    for syllable in py_raw.split_whitespace() {
        let base = syllable.split(';').next().unwrap_or(syllable);
        for ch in base.chars() {
            if matches!(
                ch,
                'ā' | 'á' | 'ǎ' | 'à' | 'Ā' | 'Á' | 'Ǎ' | 'À'
                | 'ō' | 'ó' | 'ǒ' | 'ò' | 'Ō' | 'Ó' | 'Ǒ' | 'Ò'
                | 'ē' | 'é' | 'ě' | 'è' | 'Ē' | 'É' | 'Ě' | 'È'
                | 'ī' | 'í' | 'ǐ' | 'ì' | 'Ī' | 'Í' | 'Ǐ' | 'Ì'
                | 'ū' | 'ú' | 'ǔ' | 'ù' | 'Ū' | 'Ú' | 'Ǔ' | 'Ù'
                | 'ǖ' | 'ǘ' | 'ǚ' | 'ǜ' | 'ü' | 'Ǖ' | 'Ǘ' | 'Ǚ' | 'Ǜ' | 'Ü'
                | 'ń' | 'ň' | 'ǹ' | 'Ń' | 'Ň' | 'Ǹ'
                | 'ḿ' | 'Ḿ'
            ) || ch.is_ascii_alphabetic()
            {
                return true;
            }
        }
    }
    false
}

fn is_valid_dict_yaml_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return false;
    }
    let mut parts = line.split('\t');
    let Some(_word) = parts.next().map(str::trim).filter(|w| !w.is_empty()) else {
        return false;
    };
    let Some(py_raw) = parts.next().map(str::trim).filter(|p| !p.is_empty()) else {
        return false;
    };
    line_has_valid_pinyin_chars(py_raw)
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

static ENTRY_COUNT_CACHE: OnceLock<Mutex<HashMap<(PathBuf, u64, u128), usize>>> = OnceLock::new();

fn count_dict_entries_cached_res(
    path: &Path,
    size_bytes: u64,
    mtime_ms: u128,
) -> std::io::Result<usize> {
    let cache = ENTRY_COUNT_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (path.to_path_buf(), size_bytes, mtime_ms);
    if let Ok(map) = cache.lock() {
        if let Some(&cnt) = map.get(&key) {
            return Ok(cnt);
        }
    }
    // DICT04: Propagate real I/O errors and only cache complete, error-free scans!
    let scanned: std::io::Result<usize> = (|| {
        let f = fs::File::open(path)?;
        let mut reader = BufReader::with_capacity(64 * 1024, f);
        let mut buf = String::new();
        let mut in_body = false;
        let mut cnt = 0usize;
        loop {
            buf.clear();
            match reader.read_line(&mut buf) {
                Ok(0) => break,
                Ok(_) => {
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
                if map.len() > 64 {
                    map.clear();
                }
                map.insert(key, count);
            }
            Ok(count)
        }
        Err(e) => Err(e),
    }
}

#[cfg(not(target_os = "ios"))]
fn cache_entry_count(path: &Path, size_bytes: u64, mtime_ms: u128, count: usize) {
    let key = (path.to_path_buf(), size_bytes, mtime_ms);
    let cache = ENTRY_COUNT_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut map) = cache.lock() {
        if map.len() > 64 {
            map.clear();
        }
        map.insert(key, count);
    }
}

fn count_dict_entries_cached(path: &Path, size_bytes: u64, mtime_ms: u128) -> usize {
    count_dict_entries_cached_res(path, size_bytes, mtime_ms).unwrap_or(0)
}

#[cfg(target_os = "ios")]
const IOS_MAX_EXTRA_ENTRIES: usize = 25_000;

/// DICT03: Compute fair per-dict entry budgets when constrained by iOS Jetsam ceiling so one huge
/// dictionary (e.g. `wuzhong` = 66k entries) never starves smaller enabled dictionaries to 0 entries.
fn compute_ios_budgets<'a>(enabled_counts: &[(&'a str, usize)]) -> HashMap<&'a str, usize> {
    #[cfg(not(target_os = "ios"))]
    {
        return enabled_counts.iter().map(|&(id, c)| (id, c)).collect();
    }
    #[cfg(target_os = "ios")]
    {
        let mut result: HashMap<&str, usize> = HashMap::with_capacity(enabled_counts.len());
        let mut remaining = IOS_MAX_EXTRA_ENTRIES;
        let mut pending: Vec<(&str, usize)> = enabled_counts.to_vec();
        // Water-filling allocation: small dicts take what they need first, remainder splits evenly among large dicts.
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
}

pub fn list_extra_dicts(
    data_dir: &Path,
    use_extended_dicts: bool,
    enabled_ids: &[String],
) -> Vec<ExtraDictStatus> {
    list_extra_dicts_with_loaded(data_dir, use_extended_dicts, enabled_ids, None)
}

/// DICT03: When `actual_loaded` is supplied (from `BuiltinEngine::loaded_extra_stats()`), report
/// true in-memory loaded counts & truncation flags (zero after `drop_extra_dicts`, accurate on iOS).
pub fn list_extra_dicts_with_loaded(
    data_dir: &Path,
    use_extended_dicts: bool,
    enabled_ids: &[String],
    actual_loaded: Option<&HashMap<String, (usize, bool)>>,
) -> Vec<ExtraDictStatus> {
    let enabled_set: HashSet<&str> = enabled_ids.iter().map(|s| s.as_str()).collect();
    let mut rows: Vec<(ExtraDictSpec, bool, bool, u64, usize)> = Vec::with_capacity(EXTRA_DICT_CATALOG.len());
    for spec in EXTRA_DICT_CATALOG {
        let path = extra_dicts_dir(data_dir).join(format!("{}.dict.yaml", spec.id));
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
        rows.push((*spec, installed, enabled, size_bytes, entry_count));
    }
    let budgets = if actual_loaded.is_none() {
        let active_counts: Vec<(&str, usize)> = rows
            .iter()
            .filter(|(_, _, enabled, _, _)| *enabled)
            .map(|(spec, _, _, _, cnt)| (spec.id, *cnt))
            .collect();
        Some(compute_ios_budgets(&active_counts))
    } else {
        None
    };
    rows.into_iter()
        .map(|(spec, installed, enabled, size_bytes, entry_count)| {
            let (loaded_entries, truncated) = if let Some(actual) = actual_loaded {
                if enabled {
                    let (ld, tr) = actual.get(spec.id).copied().unwrap_or((0, false));
                    (ld, tr || (ld < entry_count && ld > 0))
                } else {
                    (0, false)
                }
            } else if enabled {
                let ld = budgets
                    .as_ref()
                    .and_then(|b| b.get(spec.id).copied())
                    .unwrap_or(0)
                    .min(entry_count);
                (ld, ld < entry_count)
            } else {
                (0, false)
            };
            ExtraDictStatus {
                id: spec.id.to_string(),
                name: spec.name.to_string(),
                name_en: spec.name_en.to_string(),
                description: spec.description.to_string(),
                approx_size: spec.approx_size.to_string(),
                download_url: extra_dict_download_url(&spec),
                installed,
                enabled,
                size_bytes,
                entry_count,
                loaded_entries,
                truncated,
            }
        })
        .collect()
}

/// EXTRA03: Downloads and validates a Wanxiang optional dictionary purely in memory
/// so callers can check handle closure & commit atomically under lock before writing disk.
pub async fn download_extra_dict_bytes(id: &str) -> Result<(ExtraDictSpec, String, Vec<u8>, usize), String> {
    let spec = find_extra_dict(id).ok_or_else(|| format!("不支持的扩展词库 ID: {id}"))?;
    let url = extra_dict_download_url(spec);
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(90))
        .build()
        .map_err(|e| format!("初始化下载客户端失败: {e}"))?;
    let mut resp = client
        .get(&url)
        .header(reqwest::header::USER_AGENT, "XingYuIME/1.0")
        .send()
        .await
        .map_err(|e| format!("下载词库 {} 失败: {e}", spec.name))?;
    if !resp.status().is_success() {
        return Err(format!("下载词库 {} 返回 HTTP {}", spec.name, resp.status().as_u16()));
    }
    if let Some(len) = resp.content_length() {
        if len as usize > MAX_EXTRA_DICT_BYTES {
            return Err(format!("词库文件超过 32 MiB 限制 ({len} bytes)"));
        }
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("读取词库 {} 数据流失败: {e}", spec.name))?
    {
        if bytes.len().saturating_add(chunk.len()) > MAX_EXTRA_DICT_BYTES {
            return Err("词库文件超过 32 MiB 限制".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    let text = String::from_utf8(bytes).map_err(|_| "词库文件不是有效的 UTF-8 文本".to_string())?;
    let entries = count_dict_entries(&text);
    if entries == 0 {
        return Err("词库格式校验失败：未检测到有效 Rime 词条".into());
    }
    Ok((*spec, url, text.into_bytes(), entries))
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
    })
}

pub async fn install_extra_dict(data_dir: &Path, id: &str) -> Result<ExtraDictStatus, String> {
    let (spec, url, bytes, entries) = download_extra_dict_bytes(id).await?;
    write_extra_dict_bytes(data_dir, spec, url, &bytes, entries)
}

pub fn remove_extra_dict(data_dir: &Path, id: &str) -> Result<(), String> {
    let target = extra_dict_path(data_dir, id).ok_or_else(|| format!("不支持的扩展词库 ID: {id}"))?;
    match fs::remove_file(&target) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("删除词库失败: {e}")),
    }
}

/// Parses enabled installed Wanxiang optional dicts into `(space_separated_ascii_pinyin, word, weight)`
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

/// DICT03 + DICT04 + PERF03:
/// - Propagates real I/O read errors instead of treating them as EOF (preserving previous valid maps!)
/// - Non-iOS performs a single streaming pass per file (parses + populates entry-count cache together)
/// - iOS runs fair water-filling budget pre-scan so no large dict starves smaller ones under Jetsam
pub fn load_enabled_extra_dict_entries_ex(
    data_dir: &Path,
    enabled_ids: &[String],
) -> std::io::Result<(Vec<(String, String, u32)>, HashMap<String, (usize, bool)>)> {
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
        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis())
            .unwrap_or(0);
        valid_files.push((id.as_str(), path, meta.len(), mtime_ms));
    }

    #[cfg(target_os = "ios")]
    let (budgets, total_counts): (HashMap<&str, usize>, HashMap<&str, usize>) = {
        let mut counts = Vec::with_capacity(valid_files.len());
        let mut total_map = HashMap::with_capacity(valid_files.len());
        for &(id, ref path, len, mtime_ms) in &valid_files {
            let cnt = count_dict_entries_cached_res(path, len, mtime_ms)?;
            counts.push((id, cnt));
            total_map.insert(id, cnt);
        }
        (compute_ios_budgets(&counts), total_map)
    };

    let mut all = Vec::new();
    let mut stats: HashMap<String, (usize, bool)> = HashMap::with_capacity(valid_files.len());
    for (id, path, _len, _mtime_ms) in valid_files {
        #[cfg(target_os = "ios")]
        let cap = budgets.get(id).copied().unwrap_or(0);
        #[cfg(not(target_os = "ios"))]
        let cap = usize::MAX;
        if cap == 0 {
            #[cfg(target_os = "ios")]
            {
                let tot = total_counts.get(id).copied().unwrap_or(0);
                stats.insert(id.to_string(), (0, tot > 0));
            }
            continue;
        }
        let file = match fs::File::open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let mut reader = BufReader::with_capacity(64 * 1024, file);
        let mut line = String::new();
        let mut in_body = false;
        let mut loaded_this = 0usize;
        let mut hit_cap = false;
        loop {
            if loaded_this >= cap {
                hit_cap = true;
                break;
            }
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Err(e) => return Err(e),
                Ok(_) => {
                    if !in_body {
                        if line.trim() == "..." {
                            in_body = true;
                        }
                    } else if let Some(entry) = parse_dict_yaml_line(&line) {
                        all.push(entry);
                        loaded_this += 1;
                    }
                }
            }
        }
        #[cfg(not(target_os = "ios"))]
        {
            if !hit_cap {
                cache_entry_count(&path, _len, _mtime_ms, loaded_this);
            }
            stats.insert(id.to_string(), (loaded_this, false));
        }
        #[cfg(target_os = "ios")]
        {
            let tot = total_counts.get(id).copied().unwrap_or(loaded_this);
            stats.insert(id.to_string(), (loaded_this, hit_cap && loaded_this < tot));
        }
    }
    Ok((all, stats))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_rejects_traversal_and_unknown_ids() {
        assert_eq!(EXTRA_DICT_CATALOG.len(), 7);
        assert!(find_extra_dict("huaxue").is_some());
        assert!(find_extra_dict("taifeng").is_some());
        assert!(find_extra_dict("../etc/passwd").is_none());
        assert!(find_extra_dict("sogou_user").is_none());
        assert!(extra_dict_path(Path::new("/tmp"), "../evil").is_none());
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
}
