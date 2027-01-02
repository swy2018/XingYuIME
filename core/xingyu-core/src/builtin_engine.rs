//! Pure-Rust ultra-lightweight cross-platform input engine (<4 MB RAM, zero C++ dependencies).
//! Powers iOS/iPadOS App Store Keyboard Extension (well under Apple's memory cap),
//! Android native IME, macOS Universal2, and Windows out-of-the-box fallback when librime
//! is not attached. Supports Quanpin (+ super-jianpin + 11 fuzzy pairs), all 8 Shuangpin
//! schemes, Japanese Romaji/Kana/common Kanji (`la`/`lla`/`xa` small kana), Taiwan Traditional
//! conversion, accented-letter picker, Chinese punctuation, and bounded user frequency learning.

use crate::prefs::{CandidateItem, CandidatePrefStore};
use crate::rime_engine::{CandidateSource, CompositionSnapshot};
use crate::settings::{FuzzyPinyinSettings, XingYuSettings};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(not(target_os = "ios"))]
use std::sync::Condvar;
use std::sync::{Mutex, OnceLock};

#[cfg(not(target_os = "ios"))]
struct AsyncProfileFlushBatch {
    owner_engine_id: u64,
    seq: u64,
    mem_cleared_at_ms: i64,
    expected_disk_fp: [u8; 32],
    expected_profile_marker: String,
    freq: Option<(PathBuf, Vec<u8>)>,
    bigrams: Option<(PathBuf, Vec<u8>)>,
    evolution: Option<(PathBuf, Vec<u8>)>,
}

#[cfg(not(target_os = "ios"))]
struct AsyncFreqFlushQueue {
    // R16-14 + R17-07 + R37-04: Keyed by `(profile_dir, owner_engine_id)` so distinct engines sharing
    // a profile dir NEVER overwrite each other's queued async flush batches!
    state: Mutex<HashMap<(PathBuf, u64), AsyncProfileFlushBatch>>,
    cv: Condvar,
}

/// R7-14 + R16-14 + R17-07: Track invalidation barriers, per-file persisted async batch seqs, and exact
/// post-async disk triplet fingerprint + owner engine ID so sequential in-flight batches Q1->Q2 from the
/// same engine chain cleanly while ANY external mutation invalidates CAS!
#[derive(Default)]
struct UserFreqDiskState {
    barrier_gen: HashMap<PathBuf, u64>,
    persisted_gen: HashMap<PathBuf, u64>,
    persisted_profile_fp: HashMap<PathBuf, (u64, u64, [u8; 32])>,
    // R36-04: Keyed by `(profile_dir, owner_engine_id) -> max_conflicted_seq` so concurrent engines
    // writing to the same profile directory NEVER overwrite each other's CAS conflict notices!
    cas_conflict_engine: HashMap<(PathBuf, u64), u64>,
}

fn record_cas_conflict(state: &mut UserFreqDiskState, pdir: PathBuf, owner_engine_id: u64, seq: u64) {
    let slot = state
        .cas_conflict_engine
        .entry((pdir, owner_engine_id))
        .or_insert(0);
    if seq > *slot {
        *slot = seq;
    }
}

fn drop_and_record_async_batches(
    state: &mut UserFreqDiskState,
    pdir: &Path,
    seq: u64,
    skip_self_engine: Option<u64>,
) {
    for (owner_id, dropped_seq) in drop_queued_async_profile_batches(pdir, seq) {
        if skip_self_engine != Some(owner_id) {
            record_cas_conflict(state, pdir.to_path_buf(), owner_id, dropped_seq);
        }
    }
}

static NEXT_ENGINE_ID: AtomicU64 = AtomicU64::new(1);
static USER_FREQ_FLUSH_GEN: AtomicU64 = AtomicU64::new(1);
static USER_FREQ_DISK_LOCK: OnceLock<Mutex<UserFreqDiskState>> = OnceLock::new();
#[cfg(not(target_os = "ios"))]
static USER_FREQ_ASYNC_Q: OnceLock<&'static AsyncFreqFlushQueue> = OnceLock::new();

fn user_freq_disk_lock() -> &'static Mutex<UserFreqDiskState> {
    USER_FREQ_DISK_LOCK.get_or_init(|| Mutex::new(UserFreqDiskState::default()))
}

fn profile_dir_for_userdb_path(path: &Path) -> PathBuf {
    path.parent().unwrap_or_else(|| Path::new(".")).to_path_buf()
}

/// R16-14: Compute a deterministic SHA-256 fingerprint over all 3 persisted userdb files in `profile_dir`
/// (enforcing the 512 KiB per-file ceiling; `NotFound` hashes an explicit missing sentinel).
pub fn compute_userdb_disk_fingerprint_for_dir(profile_dir: &Path) -> std::io::Result<[u8; 32]> {
    let mut hasher = ring::digest::Context::new(&ring::digest::SHA256);
    for fname in [
        "builtin_user_freq.json",
        "builtin_user_bigrams.json",
        "builtin_user_evolution.json",
    ] {
        let p = profile_dir.join(fname);
        hasher.update(fname.as_bytes());
        hasher.update(&[0u8]);
        match std::fs::metadata(&p) {
            Ok(meta) => {
                if meta.len() > MAX_USER_FREQ_FILE_BYTES {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("{fname} 超过 512 KiB 上限"),
                    ));
                }
                let raw = std::fs::read(&p)?;
                if (raw.len() as u64) > MAX_USER_FREQ_FILE_BYTES {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("{fname} 超过 512 KiB 上限"),
                    ));
                }
                hasher.update(&[1u8]);
                hasher.update(&(raw.len() as u64).to_le_bytes());
                hasher.update(&raw);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                hasher.update(&[0u8]);
            }
            Err(e) => return Err(e),
        }
    }
    let digest = hasher.finish();
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_ref());
    Ok(out)
}

#[cfg(not(target_os = "ios"))]
fn drop_queued_async_profile_batches(profile_dir: &Path, seq: u64) -> Vec<(u64, u64)> {
    let mut dropped = Vec::new();
    if let Some(q) = USER_FREQ_ASYNC_Q.get() {
        if let Ok(mut pending) = q.state.lock() {
            let keys: Vec<(PathBuf, u64)> = pending
                .iter()
                .filter(|((d, _), b)| d == profile_dir && b.seq < seq)
                .map(|(k, _)| k.clone())
                .collect();
            for k in keys {
                if let Some(removed) = pending.remove(&k) {
                    dropped.push((removed.owner_engine_id, removed.seq));
                }
            }
        }
    }
    dropped
}

#[cfg(target_os = "ios")]
fn drop_queued_async_profile_batches(_profile_dir: &Path, _seq: u64) -> Vec<(u64, u64)> {
    Vec::new()
}

fn journal_root_for_userdb_path(path: &Path) -> PathBuf {
    let prof = path.parent().unwrap_or_else(|| Path::new("."));
    if let Some(p1) = prof.parent() {
        if p1.file_name().and_then(|n| n.to_str()) == Some("profiles") {
            if let Some(root) = p1.parent() {
                return root.to_path_buf();
            }
        }
    }
    prof.to_path_buf()
}

fn has_profile_switch_journal_for_dir(j_dir: &Path) -> bool {
    j_dir.join("profile_switch.journal").exists()
}

/// R7-16 + R32-05: True whenever ANY `.xy_e2ee_tx.journal` exists for this userdb path's data_dir
/// (including `committed == true` journals awaiting receipt verification!), blocking background/direct
/// userdb writes until synchronous `recover_e2ee_tx_journal_in_lock` completes receipt verification & cleanup!
fn has_uncommitted_tx_journal_for_path(path: &Path) -> bool {
    journal_root_for_userdb_path(path)
        .join(".xy_e2ee_tx.journal")
        .exists()
}

/// R8-13 + R9-07 + R19-18: Strictly read live on-disk `cleared_at_ms` from sibling `builtin_user_evolution.json`
/// inside `settings.lock`, rejecting duplicate keys & non-object roots. ONLY `ErrorKind::NotFound` defaults to `0`;
/// any I/O error, corrupt JSON, duplicate keys, or invalid `cleared_at_ms` fails closed with `Err`!
fn read_disk_cleared_at_ms_for_path(path: &Path) -> Result<i64, String> {
    let evo_path = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("builtin_user_evolution.json");
    let raw = match std::fs::read(&evo_path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(format!("读取磁盘清空水位失败: {e}")),
    };
    let raw_str = std::str::from_utf8(&raw)
        .map_err(|e| format!("解析磁盘清空水位 UTF-8 失败: {e}"))?;
    crate::evolution::validate_json_root_object_no_dup_keys(raw_str)
        .map_err(|e| format!("磁盘自进化文件 JSON 结构异常或存在重复键: {e}"))?;
    let val: serde_json::Value =
        serde_json::from_str(raw_str).map_err(|e| format!("解析磁盘清空水位 JSON 失败: {e}"))?;
    let Some(obj) = val.as_object() else {
        return Err("磁盘自进化文件根节点不是 JSON 对象".into());
    };
    // R10-05 + R18-23: Reject explicit `null` or any out-of-range/non-integer value; ONLY missing field defaults to `0`!
    match obj.get("cleared_at_ms") {
        None => Ok(0),
        Some(v) => v
            .as_i64()
            .filter(|&n| (0..=crate::evolution::MAX_VALID_EPOCH_MS).contains(&n))
            .ok_or_else(|| "磁盘 cleared_at_ms 字段为 null 或超出有效时间戳范围".to_string()),
    }
}

fn rollback_userdb_batch(
    backups: &[(&PathBuf, Option<Vec<u8>>)],
    written_count: usize,
    journal_path: &Path,
    cause: std::io::Error,
) -> std::io::Error {
    let mut rb_errs: Vec<String> = Vec::new();
    for (bp, orig) in backups.iter().take(written_count).rev() {
        let res = match orig {
            Some(ob) => crate::settings::atomic_write_bytes(bp, ob),
            None => match std::fs::remove_file(bp) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            },
        };
        if let Err(e) = res {
            rb_errs.push(format!("恢复 {} 失败: {e}", bp.display()));
            continue;
        }
        match (orig, std::fs::read(bp)) {
            (Some(expected), Ok(actual)) if actual == *expected => {}
            (None, Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => rb_errs.push(format!("回读核验 {} 未通过", bp.display())),
        }
    }
    if rb_errs.is_empty() {
        if let Err(rm_err) = std::fs::remove_file(journal_path) {
            if rm_err.kind() != std::io::ErrorKind::NotFound {
                return std::io::Error::new(
                    cause.kind(),
                    format!("{cause}（已回滚但清理事务日志失败: {rm_err}）"),
                );
            }
        }
        return cause;
    }
    // R19-11: Retain uncommitted `.xy_e2ee_tx.journal` on rollback failure so next boot recovers!
    std::io::Error::new(
        cause.kind(),
        format!("{cause}（回滚未完全成功，已保留事务日志: {}）", rb_errs.join("；")),
    )
}

/// R18-13 + R19-11: Durable `.xy_e2ee_tx.journal`-backed multi-file transactional write (caller MUST
/// hold `with_settings_lock(j_dir)` AND `user_freq_disk_lock`!). Writes pre-image journal BEFORE touching
/// any live file, verifies every byte on rollback (retaining journal & propagating error if rollback fails!),
/// and marks `committed: true` before removing the journal so crash recovery is 100% atomic across files!
fn write_userdb_batch_journaled(j_dir: &Path, items: &[&(PathBuf, Vec<u8>)]) -> std::io::Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    if items.len() == 1 {
        let (p, b) = items[0];
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        return crate::settings::atomic_write_bytes(p, b);
    }
    let mut backups: Vec<(&PathBuf, Option<Vec<u8>>)> = Vec::with_capacity(items.len());
    let mut entries: Vec<crate::E2eeTxJournalEntry> = Vec::with_capacity(items.len());
    for (p, _) in items {
        let orig = match std::fs::read(p) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        entries.push(crate::E2eeTxJournalEntry {
            path: p.clone(),
            orig_bytes: orig.clone(),
            is_userdb: true,
        });
        backups.push((p, orig));
    }
    let tx_id = format!(
        "userdb-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
    );
    let journal = crate::E2eeTxJournal {
        tx_id: tx_id.clone(),
        committed: false,
        entries,
    };
    std::fs::create_dir_all(j_dir)?;
    let journal_path = j_dir.join(".xy_e2ee_tx.journal");
    let journal_bytes = serde_json::to_vec(&journal)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    crate::settings::atomic_write_bytes(&journal_path, &journal_bytes)?;

    for (idx, (p, b)) in items.iter().enumerate() {
        if let Some(parent) = p.parent() {
            if let Err(dir_err) = std::fs::create_dir_all(parent) {
                return Err(rollback_userdb_batch(&backups, idx, &journal_path, dir_err));
            }
        }
        if let Err(err) = crate::settings::atomic_write_bytes(p, b) {
            return Err(rollback_userdb_batch(&backups, idx, &journal_path, err));
        }
    }
    let committed_journal = crate::E2eeTxJournal {
        tx_id,
        committed: true,
        entries: Vec::new(),
    };
    let committed_bytes = serde_json::to_vec(&committed_journal)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    crate::settings::atomic_write_bytes(&journal_path, &committed_bytes)?;
    let _ = std::fs::remove_file(&journal_path);
    Ok(())
}

pub fn write_user_freq_atomic_serialized(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut state = user_freq_disk_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let seq = USER_FREQ_FLUSH_GEN.fetch_add(1, Ordering::AcqRel) + 1;
    let pdir = profile_dir_for_userdb_path(path);
    // R35-05 + R36-03 + R36-04 + R37-04: Drop ALL queued batches for `pdir` and record per-engine CAS
    // conflicts IMMEDIATELY BEFORE any fallible filesystem call!
    drop_and_record_async_batches(&mut state, &pdir, seq, None);
    if state.barrier_gen.get(path).copied().unwrap_or(0) >= seq {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::settings::atomic_write_bytes(path, bytes)?;
    state.barrier_gen.insert(path.to_path_buf(), seq);
    state.persisted_gen.remove(path);
    state.persisted_profile_fp.remove(&pdir);
    Ok(())
}

pub fn remove_user_freq_serialized(path: &Path) -> std::io::Result<()> {
    let mut state = user_freq_disk_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let seq = USER_FREQ_FLUSH_GEN.fetch_add(1, Ordering::AcqRel) + 1;
    let pdir = profile_dir_for_userdb_path(path);
    // R35-05 + R36-03 + R36-04 + R37-04: Drop ALL queued batches for `pdir` and record per-engine CAS
    // conflicts IMMEDIATELY BEFORE fallible file removal!
    drop_and_record_async_batches(&mut state, &pdir, seq, None);
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    state.barrier_gen.insert(path.to_path_buf(), seq);
    state.persisted_gen.remove(path);
    state.persisted_profile_fp.remove(&pdir);
    Ok(())
}

/// R4-10 + R8-13 + R16-14 + R37-04 + R37-05: Synchronously drain ALL queued background flushes across all
/// engines for the given paths under `USER_FREQ_DISK_LOCK` (caller MUST hold `with_settings_lock`!),
/// recording CAS conflicts for EVERY un-persisted popped batch on ANY error exit!
pub fn drain_async_user_freq_flushes_for_paths(paths: &[&Path]) -> std::io::Result<()> {
    #[cfg(not(target_os = "ios"))]
    {
        let mut unique_dirs: Vec<PathBuf> = Vec::new();
        for &p in paths {
            let d = profile_dir_for_userdb_path(p);
            if !unique_dirs.contains(&d) {
                unique_dirs.push(d);
            }
        }
        let mut state = user_freq_disk_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut to_write: Vec<(PathBuf, AsyncProfileFlushBatch)> = Vec::new();
        if let Some(q) = USER_FREQ_ASYNC_Q.get() {
            if let Ok(mut pending) = q.state.lock() {
                let matching_keys: Vec<(PathBuf, u64)> = pending
                    .keys()
                    .filter(|(d, _)| unique_dirs.contains(d))
                    .cloned()
                    .collect();
                for k in matching_keys {
                    if let Some(batch) = pending.remove(&k) {
                        to_write.push((k.0, batch));
                    }
                }
            }
        }
        to_write.sort_by_key(|(_, b)| b.seq);
        let mut iter = to_write.into_iter();
        let record_unpersisted =
            |state: &mut UserFreqDiskState,
             cur_pdir: PathBuf,
             cur_batch: &AsyncProfileFlushBatch,
             rest: std::vec::IntoIter<(PathBuf, AsyncProfileFlushBatch)>| {
                record_cas_conflict(state, cur_pdir, cur_batch.owner_engine_id, cur_batch.seq);
                for (rp, rb) in rest {
                    record_cas_conflict(state, rp, rb.owner_engine_id, rb.seq);
                }
            };
        while let Some((pdir, batch)) = iter.next() {
            let probe_path = pdir.join("builtin_user_freq.json");
            let j_dir = journal_root_for_userdb_path(&probe_path);
            if has_profile_switch_journal_for_dir(&j_dir)
                || crate::read_active_profile_marker(&j_dir).as_deref()
                    != Ok(batch.expected_profile_marker.as_str())
            {
                record_cas_conflict(&mut state, pdir, batch.owner_engine_id, batch.seq);
                continue;
            }
            if has_uncommitted_tx_journal_for_path(&probe_path) {
                record_unpersisted(&mut state, pdir, &batch, iter);
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    "存在未恢复的事务日志，已暂停排空异步词频写入",
                ));
            }
            let disk_clr = match read_disk_cleared_at_ms_for_path(&probe_path) {
                Ok(v) => v,
                Err(e) => {
                    record_unpersisted(&mut state, pdir, &batch, iter);
                    return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, e));
                }
            };
            if disk_clr > batch.mem_cleared_at_ms {
                record_cas_conflict(&mut state, pdir, batch.owner_engine_id, batch.seq);
                continue;
            }
            let live_fp = match compute_userdb_disk_fingerprint_for_dir(&pdir) {
                Ok(fp) => fp,
                Err(e) => {
                    record_unpersisted(&mut state, pdir, &batch, iter);
                    return Err(e);
                }
            };
            let own_chained_fp = matches!(
                state.persisted_profile_fp.get(&pdir),
                Some(&(owner, prev_seq, prev_fp))
                    if owner == batch.owner_engine_id
                        && prev_seq < batch.seq
                        && prev_fp == live_fp
            );
            if live_fp != batch.expected_disk_fp && !own_chained_fp {
                // R16-14 + R18-11: External process mutated disk — abort stale blind async overwrite and
                // record CAS conflict so owning engine reconciles cleanly!
                record_cas_conflict(&mut state, pdir, batch.owner_engine_id, batch.seq);
                continue;
            }
            let items: Vec<&(PathBuf, Vec<u8>)> = [
                batch.freq.as_ref(),
                batch.bigrams.as_ref(),
                batch.evolution.as_ref(),
            ]
            .into_iter()
            .flatten()
            .collect();
            if items.is_empty()
                || items
                    .iter()
                    .any(|(p, _)| state.barrier_gen.get(p).copied().unwrap_or(0) >= batch.seq)
            {
                continue;
            }
            if let Err(e) = std::fs::create_dir_all(&pdir) {
                record_unpersisted(&mut state, pdir, &batch, iter);
                return Err(e);
            }
            let j_dir = journal_root_for_userdb_path(&probe_path);
            if let Err(e) = write_userdb_batch_journaled(&j_dir, &items) {
                state.persisted_profile_fp.remove(&pdir);
                record_unpersisted(&mut state, pdir, &batch, iter);
                return Err(e);
            }
            for (p, _) in &items {
                state.barrier_gen.insert(p.clone(), batch.seq);
                state.persisted_gen.insert(p.clone(), batch.seq);
            }
            if let Ok(new_fp) = compute_userdb_disk_fingerprint_for_dir(&pdir) {
                state
                    .persisted_profile_fp
                    .insert(pdir, (batch.owner_engine_id, batch.seq, new_fp));
            }
        }
    }
    #[cfg(target_os = "ios")]
    {
        let _ = paths;
    }
    Ok(())
}

#[cfg(not(target_os = "ios"))]
fn enqueue_async_profile_flush(
    owner_engine_id: u64,
    profile_dir: PathBuf,
    mem_cleared_at_ms: i64,
    expected_disk_fp: [u8; 32],
    expected_profile_marker: String,
    freq: Option<(PathBuf, Vec<u8>)>,
    bigrams: Option<(PathBuf, Vec<u8>)>,
    evolution: Option<(PathBuf, Vec<u8>)>,
) -> u64 {
    let seq = USER_FREQ_FLUSH_GEN.fetch_add(1, Ordering::AcqRel) + 1;
    let q: &'static AsyncFreqFlushQueue = *USER_FREQ_ASYNC_Q.get_or_init(|| {
        let leaked: &'static AsyncFreqFlushQueue = Box::leak(Box::new(AsyncFreqFlushQueue {
            state: Mutex::new(HashMap::new()),
            cv: Condvar::new(),
        }));
        let _ = std::thread::Builder::new()
            .name("xingyu-freq-flush".into())
            .spawn(move || {
                // R34-03: Track per-directory bounded retry backoff (`50ms..2000ms`) so persistent
                // `with_settings_lock` failures NEVER hot-spin CPU/disk OR starve healthy directories!
                let mut dir_backoff: HashMap<PathBuf, (std::time::Instant, u64)> = HashMap::new();
                loop {
                    // R33-02: Peek queued profile dirs WITHOUT popping before acquiring `with_settings_lock`!
                    // Acquire `with_settings_lock -> user_freq_disk_lock -> leaked.state` (strictly matching
                    // `drain_async_user_freq_flushes_for_paths`) so no batch is EVER "in-flight invisible" to drain!
                    let pending_keys: Vec<(PathBuf, u64)> = {
                        let mut guard = leaked.state.lock().unwrap_or_else(|e| e.into_inner());
                        loop {
                            dir_backoff.retain(|d, _| guard.keys().any(|(kd, _)| kd == d));
                            if guard.is_empty() {
                                guard = leaked.cv.wait(guard).unwrap_or_else(|e| e.into_inner());
                                continue;
                            }
                            let now = std::time::Instant::now();
                            let mut ready: Vec<(PathBuf, u64)> = Vec::new();
                            let mut earliest_retry: Option<std::time::Instant> = None;
                            for (kd, eng_id) in guard.keys() {
                                if let Some(&(retry_at, _)) = dir_backoff.get(kd) {
                                    if retry_at > now {
                                        earliest_retry = Some(match earliest_retry {
                                            Some(cur) => cur.min(retry_at),
                                            None => retry_at,
                                        });
                                        continue;
                                    }
                                }
                                ready.push((kd.clone(), *eng_id));
                            }
                            if !ready.is_empty() {
                                break ready;
                            }
                            let wait_dur = earliest_retry
                                .map(|t| t.saturating_duration_since(now))
                                .unwrap_or_else(|| std::time::Duration::from_millis(50))
                                .max(std::time::Duration::from_millis(10));
                            guard = leaked
                                .cv
                                .wait_timeout(guard, wait_dur)
                                .unwrap_or_else(|e| e.into_inner())
                                .0;
                        }
                    };
                    for (pdir, eng_id) in pending_keys {
                        let probe_path = pdir.join("builtin_user_freq.json");
                        let j_dir = journal_root_for_userdb_path(&probe_path);
                        let lock_res =
                            crate::settings::with_settings_lock(&j_dir, || -> Result<(), String> {
                                let mut state = user_freq_disk_lock()
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                let batch = {
                                    let mut qguard =
                                        leaked.state.lock().unwrap_or_else(|e| e.into_inner());
                                    match qguard.remove(&(pdir.clone(), eng_id)) {
                                        Some(b) => b,
                                        None => return Ok(()),
                                    }
                                };
                                if has_profile_switch_journal_for_dir(&j_dir)
                                    || crate::read_active_profile_marker(&j_dir).as_deref()
                                        != Ok(batch.expected_profile_marker.as_str())
                                {
                                    record_cas_conflict(
                                        &mut state,
                                        pdir.clone(),
                                        batch.owner_engine_id,
                                        batch.seq,
                                    );
                                    return Ok(());
                                }
                                if has_uncommitted_tx_journal_for_path(&probe_path) {
                                    record_cas_conflict(
                                        &mut state,
                                        pdir.clone(),
                                        batch.owner_engine_id,
                                        batch.seq,
                                    );
                                    return Ok(());
                                }
                                let Ok(disk_clr) = read_disk_cleared_at_ms_for_path(&probe_path) else {
                                    record_cas_conflict(
                                        &mut state,
                                        pdir.clone(),
                                        batch.owner_engine_id,
                                        batch.seq,
                                    );
                                    return Ok(());
                                };
                                if disk_clr > batch.mem_cleared_at_ms {
                                    record_cas_conflict(
                                        &mut state,
                                        pdir.clone(),
                                        batch.owner_engine_id,
                                        batch.seq,
                                    );
                                    return Ok(());
                                }
                                let Ok(live_fp) = compute_userdb_disk_fingerprint_for_dir(&pdir) else {
                                    record_cas_conflict(
                                        &mut state,
                                        pdir.clone(),
                                        batch.owner_engine_id,
                                        batch.seq,
                                    );
                                    return Ok(());
                                };
                                let own_chained_fp = matches!(
                                    state.persisted_profile_fp.get(&pdir),
                                    Some(&(owner, prev_seq, prev_fp))
                                        if owner == batch.owner_engine_id
                                            && prev_seq < batch.seq
                                            && prev_fp == live_fp
                                );
                                if live_fp != batch.expected_disk_fp && !own_chained_fp {
                                    // R16-14 + R17-07: Disk changed externally — abort blind overwrite and record CAS
                                    // conflict so owning engine reconciles & refreshes its disk baseline next cycle!
                                    record_cas_conflict(
                                        &mut state,
                                        pdir.clone(),
                                        batch.owner_engine_id,
                                        batch.seq,
                                    );
                                    return Ok(());
                                }
                                let items: Vec<&(PathBuf, Vec<u8>)> = [
                                    batch.freq.as_ref(),
                                    batch.bigrams.as_ref(),
                                    batch.evolution.as_ref(),
                                ]
                                .into_iter()
                                .flatten()
                                .collect();
                                if items.is_empty()
                                    || items.iter().any(|(p, _)| {
                                        state.barrier_gen.get(p).copied().unwrap_or(0) >= batch.seq
                                    })
                                {
                                    return Ok(());
                                }
                                let _ = std::fs::create_dir_all(&pdir);
                                // R18-13 + R19-11: Durable journaled multi-file write with verified rollback!
                                if write_userdb_batch_journaled(&j_dir, &items).is_ok() {
                                    for (p, _) in &items {
                                        state.barrier_gen.insert(p.clone(), batch.seq);
                                        state.persisted_gen.insert(p.clone(), batch.seq);
                                    }
                                    if let Ok(new_fp) =
                                        compute_userdb_disk_fingerprint_for_dir(&pdir)
                                    {
                                        state.persisted_profile_fp.insert(
                                            pdir.clone(),
                                            (batch.owner_engine_id, batch.seq, new_fp),
                                        );
                                    }
                                } else {
                                    state.persisted_profile_fp.remove(&pdir);
                                    record_cas_conflict(
                                        &mut state,
                                        pdir.clone(),
                                        batch.owner_engine_id,
                                        batch.seq,
                                    );
                                }
                                Ok(())
                            });
                        if lock_res.is_ok() {
                            dir_backoff.remove(&pdir);
                        } else {
                            let next_ms = dir_backoff
                                .get(&pdir)
                                .map(|(_, ms)| (*ms).saturating_mul(2).min(2_000))
                                .unwrap_or(50);
                            dir_backoff.insert(
                                pdir,
                                (
                                    std::time::Instant::now()
                                        + std::time::Duration::from_millis(next_ms),
                                    next_ms,
                                ),
                            );
                        }
                    }
                }
            });
        leaked
    });
    if let Ok(mut pending) = q.state.lock() {
        let key = (profile_dir, owner_engine_id);
        let replace = pending.get(&key).map(|old| old.seq < seq).unwrap_or(true);
        if replace {
            let (merged_freq, merged_bg, merged_evo) = match pending.get(&key) {
                Some(old) => (
                    freq.or_else(|| old.freq.clone()),
                    bigrams.or_else(|| old.bigrams.clone()),
                    evolution.or_else(|| old.evolution.clone()),
                ),
                None => (freq, bigrams, evolution),
            };
            pending.insert(
                key,
                AsyncProfileFlushBatch {
                    owner_engine_id,
                    seq,
                    mem_cleared_at_ms,
                    expected_disk_fp,
                    expected_profile_marker,
                    freq: merged_freq,
                    bigrams: merged_bg,
                    evolution: merged_evo,
                },
            );
            q.cv.notify_one();
        }
    }
    seq
}

fn is_user_freq_path_flushed_at(path: &Path, seq: u64) -> bool {
    if seq == 0 {
        return false;
    }
    let state = user_freq_disk_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    // R8-14: Require exact persisted batch receipt equality (never `>=` from an unrelated rollback write!)
    state.persisted_gen.get(path).copied() == Some(seq)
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

        // MEM-OPT: Reclaim ~4–7 MiB of Vec/HashMap doubling slack permanently across iOS/Android/macOS/Windows!
        for list in by_full_py.values_mut() {
            list.shrink_to_fit();
        }
        by_full_py.shrink_to_fit();
        by_full_py_top.shrink_to_fit();
        for list in top_chars_by_strict_initial.values_mut() {
            list.shrink_to_fit();
        }
        top_chars_by_strict_initial.shrink_to_fit();
        for list in by_joined.values_mut() {
            list.shrink_to_fit();
        }
        by_joined.shrink_to_fit();
        for list in by_initials.values_mut() {
            list.shrink_to_fit();
        }
        by_initials.shrink_to_fit();
        valid_syllables.shrink_to_fit();
        known_word_weight.shrink_to_fit();
        for list in next_by_first_char.values_mut() {
            list.shrink_to_fit();
        }
        next_by_first_char.shrink_to_fit();
        for list in next_by_prefix2.values_mut() {
            list.shrink_to_fit();
        }
        next_by_prefix2.shrink_to_fit();
        for list in s2tw_phrases_by_first.values_mut() {
            list.shrink_to_fit();
        }
        s2tw_phrases_by_first.shrink_to_fit();
        for list in tw2s_phrases_by_first.values_mut() {
            list.shrink_to_fit();
        }
        tw2s_phrases_by_first.shrink_to_fit();
        s2tw_chars.shrink_to_fit();
        tw2s_chars.shrink_to_fit();
        xiaohe_aux.shrink_to_fit();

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

/// B11: Reverse Traditional -> Simplified converter reusing `lex.tw2s_phrases_by_first`
/// (`回覆->回复`, `老闆->老板`, `手錶->手表`, `複製->复制`, etc.) + `lex.tw2s_chars` from `xingyu_s2tw.tsv`,
/// with curated Traditional -> Simplified single-char fallbacks for polysemous forms.
pub fn convert_tw2s(input: &str) -> String {
    let base = to_simplified_lookup_key(input);
    static TW2S_FALLBACK: OnceLock<HashMap<char, char>> = OnceLock::new();
    let fallback = TW2S_FALLBACK.get_or_init(|| {
        let lex = lexicon();
        let mut rev = HashMap::with_capacity(lex.s2tw_chars.len());
        let mut pairs: Vec<(char, char)> = lex.s2tw_chars.iter().map(|(&s, &t)| (s, t)).collect();
        pairs.sort_unstable_by_key(|&(s, _)| s as u32);
        for (simp, trad) in pairs {
            if simp != trad {
                rev.entry(trad).or_insert(simp);
            }
        }
        for (trad, simp) in [
            ('臺', '台'), ('檯', '台'), ('颱', '台'),
            ('裏', '里'), ('裡', '里'),
            ('闆', '板'), ('錶', '表'),
            ('發', '发'), ('髮', '发'),
            ('復', '复'), ('複', '复'),
            ('雲', '云'), ('麵', '面'), ('幹', '干'), ('乾', '干'),
            ('後', '后'), ('歷', '历'), ('曆', '历'),
            ('隻', '只'), ('準', '准'), ('鐘', '钟'), ('鍾', '钟'),
            ('於', '于'), ('餘', '余'), ('與', '与'), ('為', '为'),
            ('這', '这'), ('個', '个'), ('來', '来'), ('時', '时'),
            ('會', '会'), ('說', '说'), ('對', '对'), ('開', '开'),
            ('關', '关'), ('點', '点'), ('電', '电'), ('網', '网'),
            ('機', '机'), ('體', '体'), ('軟', '软'), ('硬', '硬'),
            ('訊', '讯'), ('資', '资'), ('記', '记'), ('憶', '忆'),
            ('預', '预'), ('設', '设'), ('專', '专'), ('業', '业'),
            ('經', '经'), ('過', '过'), ('還', '还'), ('沒', '没'),
            ('麼', '么'), ('嗎', '吗'), ('們', '们'), ('讓', '让'),
            ('給', '给'), ('從', '从'), ('進', '进'), ('運', '运'),
            ('買', '买'), ('賣', '卖'), ('當', '当'), ('車', '车'),
            ('書', '书'), ('語', '语'), ('學', '学'), ('寫', '写'),
            ('聽', '听'), ('見', '见'), ('現', '现'), ('實', '实'),
            ('際', '际'), ('問', '问'), ('題', '题'), ('應', '应'),
            ('該', '该'), ('認', '认'), ('識', '识'), ('講', '讲'),
        ] {
            rev.insert(trad, simp);
        }
        rev
    });
    base.chars()
        .map(|ch| fallback.get(&ch).copied().unwrap_or(ch))
        .collect()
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

/// R23-01..R23-03: Resolve per-raw-bigram timestamp (for `bigram_updated_ms` or `bigram_prev_ts_ms`)
/// BEFORE collapsing 2-field/3-field aliases, supporting BOTH `cn\t` and `ja\t` legacy aliases!
fn lookup_raw_bg_ts_map(
    raw_b: &HashMap<String, u32>,
    raw_ts: &std::collections::BTreeMap<String, i64>,
    raw_k: &str,
) -> i64 {
    if let Some(&ts) = raw_ts.get(raw_k) {
        return ts;
    }
    let Some(norm_k) = crate::evolution::normalize_bigram_key(raw_k) else {
        return 0;
    };
    if norm_k != raw_k && !raw_b.contains_key(&norm_k) {
        if let Some(&ts) = raw_ts.get(&norm_k) {
            return ts;
        }
    }
    if let Some((_, rest)) = norm_k.split_once('\t') {
        if rest != raw_k
            && !raw_b.contains_key(rest)
            && crate::evolution::normalize_bigram_key(rest).as_deref() == Some(norm_k.as_str())
        {
            if let Some(&ts) = raw_ts.get(rest) {
                return ts;
            }
        }
    }
    0
}

#[derive(Clone, Debug)]
enum PendingLearnOpKind {
    Freq {
        key: String,
        delta: u32,
        day: u32,
        app: Option<String>,
    },
    Bigram {
        key: String,
        prev_ts_ms: i64,
    },
    Phrase {
        py_key: String,
        word: String,
        delta: u32,
        day: u32,
        origin_ts_ms: i64,
    },
    Demotion {
        py_key: String,
        word: String,
        delta: u32,
        day: u32,
    },
    ClearDemotion {
        py_key: String,
        word: String,
    },
}

#[derive(Clone, Debug)]
struct PendingLearnOp {
    id: u64,
    ts_ms: i64,
    kind: PendingLearnOpKind,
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
    /// R26-26: Unclamped wall-clock ms for the 15s interactive Backspace-undo window (immune to future `cleared_at_ms`!).
    at_wall_ms: i64,
    backspaces_seen: usize,
}

#[derive(Clone, PartialEq, Eq)]
struct CandCacheKey {
    raw_buffer: String,
    raw_is_t9: bool,
    is_ja_mode: bool,
    is_traditional: bool,
    is_ascii_mode: bool,
    chaifen_on: bool,
    continuous_candidates: bool,
    mobile_en_composing: bool,
    ephemeral_no_learn: bool,
    accent_mode: bool,
    emoji_suppressed_for_game: bool,
    active_app_key: String,
    last_committed_word: String,
    recent_context: String,
    editor_context: String,
    settings_fp: u64,
    day_epoch: u32,
    state_epoch: u64,
}

type BuildAllCandidatesResult = (String, Vec<(CandidateItem, usize)>, Vec<String>, Option<usize>);

struct CachedAllCandidates {
    key: CandCacheKey,
    result: BuildAllCandidatesResult,
}

fn fnv1a_update(h: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *h ^= b as u64;
        *h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    *h ^= 0xFF;
    *h = h.wrapping_mul(0x0000_0100_0000_01B3);
}

fn settings_decode_fingerprint(settings: &XingYuSettings) -> u64 {
    let inp = &settings.input;
    let fz = &inp.fuzzy;
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    fnv1a_update(&mut h, inp.input_mode.as_bytes());
    fnv1a_update(&mut h, inp.shuangpin_scheme.as_bytes());
    fnv1a_update(&mut h, inp.mobile_layout.as_bytes());
    let flags: [u8; 21] = [
        inp.xiaohe_aux_enabled as u8,
        inp.super_jianpin as u8,
        inp.last_initial_enabled as u8,
        inp.emoji_enabled as u8,
        inp.full_pinyin_preedit as u8,
        inp.pinyin_correction as u8,
        inp.url_email_completion as u8,
        inp.brand_case_autocorrect as u8,
        fz.enabled as u8,
        fz.z_zh as u8,
        fz.c_ch as u8,
        fz.s_sh as u8,
        fz.l_n as u8,
        fz.f_h as u8,
        fz.r_l as u8,
        fz.an_ang as u8,
        fz.en_eng as u8,
        fz.in_ing as u8,
        fz.ian_iang as u8,
        fz.uan_uang as u8,
        inp.page_size,
    ];
    fnv1a_update(&mut h, &flags);
    h
}

/// Pre-warms static `OnceLock` lexicon, `LmStore`, and `NeuralReranker` tables off the keystroke path
/// so the very first keystroke after startup never pays cold lazy-init latency.
pub fn warmup_static_models() {
    let _ = lexicon();
    let _ = crate::lm_store::LmStore::global();
    let _ = crate::neural_reranker::NeuralReranker::global();
}

#[derive(Debug, Clone)]
struct SelectedSegment {
    /// Display & commit text chosen by the user for this prefix segment.
    text: String,
    /// Exact raw slice drained from `raw_buffer` when this segment was selected (restored on Backspace).
    consumed_raw: String,
    /// Whether `raw_is_t9` was active when this segment was selected.
    was_t9: bool,
    /// Whether this segment may contribute to self-evolution learning on final commit.
    can_evolve: bool,
    /// D02: Whether this segment may record user_freq / user_bigrams / context on final commit
    /// (cleared to false on forget_word / clear_all_user_data / reset_volatile_evolution_session).
    can_learn_freq: bool,
    /// Decoded syllables for this segment (for multi-segment phrase synthesis & EVO02).
    consumed_syls: Vec<String>,
    /// Simplified lookup key of `text`.
    out_simp: String,
    /// Skipped Top-1 candidate (simplified) on the same span if user picked non-Top-1 (applied only on final commit).
    skipped_top1_simp: Option<String>,
    /// Whether this segment was picked at index > 0 (for deferred +1 boost on final commit).
    was_non_top1: bool,
    /// Count of raw characters typed AFTER this segment was selected (Backspace deletes those first, then pops segment).
    typed_after: usize,
    /// D05: Count of T9 sidebar syllable locks performed AFTER this segment was selected.
    t9_locks_after: usize,
    /// Clamped mutation timestamp captured when this segment was selected.
    origin_ms: i64,
}

pub struct BuiltinEngine {
    raw_buffer: String,
    /// T905: Explicitly tracks whether the active `raw_buffer` was composed via T9 9-key input.
    raw_is_t9: bool,
    /// Commercial partial-selection staging stack (Sogou / Rime / Apple Pinyin / Gboard parity):
    /// Selected prefixes stay in preedit until the final segment completes, allowing Backspace to undo & re-select!
    selected_segments: Vec<SelectedSegment>,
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
    emoji_suppressed_for_game: bool,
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
    /// R16-14 + R17-07 + R17-22: Unique engine instance ID, optional verified 3-file disk SHA-256 baseline
    /// (`None` when lenient load encountered a corrupt/oversized file so flushes NEVER blindly overwrite it!),
    /// and last async batch seq for CAS concurrency.
    engine_id: u64,
    last_disk_userdb_fp: Option<[u8; 32]>,
    async_batch_seq: u64,
    /// R18-10 + R19-08..R19-10 + R21-01..R21-04: Track baseline clear epoch, uncommitted `pending_ops`,
    /// and confirmed async batch watermarks (cross-process E2EE sync-window deltas live in durable
    /// `profile_dir/.xy_e2ee_window_ops.jsonl` instead of process-local RAM!).
    base_cleared_at_ms: i64,
    pending_ops: Vec<PendingLearnOp>,
    pending_ops_next_id: u64,
    async_op_watermarks: VecDeque<(u64, u64)>,
    active_app_key: String,
    /// Volatile in-memory state for multi-segment & sequential auto-phrase synthesis and backspace-retype learning.
    partial_syls: Vec<String>,
    partial_text: String,
    partial_origin_ms: i64,
    prev_commit_syls: Vec<String>,
    prev_commit_word: String,
    /// R26-26: Unclamped wall-clock ms for the 10s interactive sequential phrase synthesis window.
    prev_commit_wall_ms: i64,
    prev_commit_ms: i64,
    prev_commit_origin_ms: i64,
    last_commit_trace: Option<LastCommitTrace>,
    /// `(py_key, erased_word, wall_ms)` — uses unclamped wall clock for the 20s retype window (`R26-26`).
    pending_retype: Option<(String, String, i64)>,
    last_committed_word: String,
    /// R20-04: Exact epoch-ms timestamp of `last_committed_word` so cross-clear bigrams (`prev@pre -> next@post`)
    /// are strictly dropped when replaying post-clear operations!
    last_committed_ms: i64,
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
    /// Mobile-only English composing & iOS-native 3-slot autocorrect/prediction (strictly `false` on Desktop PC/macOS!).
    mobile_en_composing: bool,
    /// Immediate Backspace autocorrect undo state: `(raw_typed, corrected_word, trailing_sep)`.
    last_en_autocorrect: Option<(String, String, String)>,
    /// Desktop Japanese Bunsetsu (文節) clause conversion state (`Space` -> segment, `Shift+Left/Right` -> resize).
    ja_clauses: Vec<crate::ja_engine::JaClause>,
    ja_active_clause: Option<usize>,
    /// R29-08: Active profile marker bound when this engine's userdb was loaded so stale handles can
    /// NEVER flush old account words into a newly switched same-directory sandbox profile!
    profile_marker: String,
    /// PERF: Exact-keyed single-entry candidate cache eliminating redundant Viterbi + NeuralReranker
    /// recomputations on Space/digit commits, arrow navigation, paging, and snapshot_atomic()!
    cand_cache_epoch: u64,
    cand_cache: RefCell<Option<CachedAllCandidates>>,
}

impl BuiltinEngine {
    /// R16-07/08: Normalize user_freq keys & cap individual counts at 50_000 WITHOUT premature 4000-entry truncation!
    pub(crate) fn normalize_user_freq_unbounded(raw_map: HashMap<String, u32>) -> HashMap<String, u32> {
        let mut map: HashMap<String, u32> = HashMap::with_capacity(raw_map.len());
        for (k, v) in raw_map {
            if v > 0 && crate::evolution::is_safe_user_freq_key(&k) {
                let capped = v.min(50_000);
                let slot = map.entry(k).or_insert(0);
                if capped > *slot {
                    *slot = capped;
                }
            }
        }
        map
    }

    /// R16-08: Normalize 2-field/3-field bigram keys & strip sensitive/control keys WITHOUT premature 1500-entry truncation!
    pub(crate) fn normalize_user_bigrams_unbounded(raw_map: HashMap<String, u32>) -> HashMap<String, u32> {
        let mut map: HashMap<String, u32> = HashMap::with_capacity(raw_map.len());
        for (k, v) in raw_map {
            if v == 0 {
                continue;
            }
            let Some(norm_key) = crate::evolution::normalize_bigram_key(&k) else {
                continue;
            };
            let capped = v.min(50_000);
            let entry = map.entry(norm_key).or_insert(0);
            if capped > *entry {
                *entry = capped;
            }
        }
        map
    }

    /// MIG12: Shared language-prefix validation, normalization & 1500-entry cap (for post-filter bounding!).
    pub(crate) fn normalize_user_bigrams_map(raw_map: HashMap<String, u32>) -> HashMap<String, u32> {
        let mut map = Self::normalize_user_bigrams_unbounded(raw_map);
        if map.len() > MAX_USER_BIGRAM_ENTRIES {
            let mut pairs: Vec<(String, u32)> = map.into_iter().collect();
            pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            pairs.truncate(MAX_USER_BIGRAM_ENTRIES);
            map = pairs.into_iter().collect();
        }
        map
    }

    /// R17-22: Lenient raw u32-map reader distinguishing missing/valid (`ok == true`) from corrupt/oversized (`ok == false`).
    fn read_raw_u32_map_lenient_checked(path: &Path) -> (HashMap<String, u32>, i64, bool) {
        match std::fs::metadata(path) {
            Ok(meta) => {
                let updated_at_ms = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                if meta.len() > MAX_USER_FREQ_FILE_BYTES {
                    return (HashMap::new(), updated_at_ms, false);
                }
                let Ok(s) = std::fs::read_to_string(path) else {
                    return (HashMap::new(), updated_at_ms, false);
                };
                if crate::evolution::validate_json_root_object_no_dup_keys(&s).is_err() {
                    return (HashMap::new(), updated_at_ms, false);
                }
                match serde_json::from_str::<HashMap<String, u32>>(&s) {
                    Ok(m) => (m, updated_at_ms, true),
                    Err(_) => (HashMap::new(), updated_at_ms, false),
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (HashMap::new(), 0, true),
            Err(_) => (HashMap::new(), 0, false),
        }
    }

    /// R16-13 + R17-22 + R19-06: Unified lenient whole-triplet disk loader that returns `fp = None` whenever ANY
    /// existing file was corrupt/oversized/unreadable OR standalone sanitization fails (e.g. >512 KiB tombstones)!
    pub(crate) fn load_userdb_triplet_lenient(
        profile_dir: &Path,
    ) -> (
        HashMap<String, u32>,
        HashMap<String, u32>,
        crate::evolution::UserEvolutionData,
        i64,
        Option<[u8; 32]>,
    ) {
        let fp_res = compute_userdb_disk_fingerprint_for_dir(profile_dir).ok();
        let (raw_freq, updated_at_ms, ok_f) =
            Self::read_raw_u32_map_lenient_checked(&profile_dir.join("builtin_user_freq.json"));
        let (raw_bg, _, ok_b) =
            Self::read_raw_u32_map_lenient_checked(&profile_dir.join("builtin_user_bigrams.json"));
        let (raw_evo, ok_e) = crate::evolution::UserEvolutionData::load_lenient_unbounded_checked(
            &profile_dir.join("builtin_user_evolution.json"),
        );
        match Self::try_sanitize_standalone_disk_triplet(raw_freq, raw_bg, raw_evo) {
            Ok((clean_f, clean_b, clean_e)) => {
                let fp = if ok_f && ok_b && ok_e { fp_res } else { None };
                (clean_f, clean_b, clean_e, updated_at_ms, fp)
            }
            Err(_) => (
                HashMap::new(),
                HashMap::new(),
                crate::evolution::UserEvolutionData::new(),
                updated_at_ms,
                None,
            ),
        }
    }

    /// R17-11 + R19-18: Strict RAW unbounded disk triplet loader (enforces 512 KiB, object root, no duplicate
    /// keys & strict JSON WITHOUT premature 4000/1500 truncation or alias collapsing!).
    pub(crate) fn load_userdb_triplet_strict_raw(
        profile_dir: &Path,
    ) -> std::io::Result<(
        HashMap<String, u32>,
        HashMap<String, u32>,
        crate::evolution::UserEvolutionData,
        i64,
        [u8; 32],
    )> {
        let fp = compute_userdb_disk_fingerprint_for_dir(profile_dir)?;
        let read_map = |p: &Path, label: &str| -> std::io::Result<(HashMap<String, u32>, i64)> {
            match std::fs::metadata(p) {
                Ok(meta) => {
                    if meta.len() > MAX_USER_FREQ_FILE_BYTES {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            format!("{label} 超过 512 KiB 上限"),
                        ));
                    }
                    let mtime = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_millis() as i64)
                        .unwrap_or(0);
                    let raw = std::fs::read_to_string(p)?;
                    crate::evolution::validate_json_root_object_no_dup_keys(&raw)?;
                    let map = serde_json::from_str::<HashMap<String, u32>>(&raw)
                        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                    Ok((map, mtime))
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((HashMap::new(), 0)),
                Err(e) => Err(e),
            }
        };
        let (raw_freq, mtime) = read_map(
            &profile_dir.join("builtin_user_freq.json"),
            "builtin_user_freq.json",
        )?;
        let (raw_bg, _) = read_map(
            &profile_dir.join("builtin_user_bigrams.json"),
            "builtin_user_bigrams.json",
        )?;
        // R20-08: Load strictly validated UNSANITIZED evolution JSON so callers diffing final reconciled state
        // against raw disk (`final_e != raw_de`) detect and clean sensitive/invalid entries on disk!
        let raw_evo = crate::evolution::UserEvolutionData::load_strict_unsanitized(
            &profile_dir.join("builtin_user_evolution.json"),
        )?;
        Ok((raw_freq, raw_bg, raw_evo, mtime, fp))
    }

    /// R16-13 + R16-17 + R19-06: Strict standalone sanitized disk triplet loader propagating sanitization errors!
    pub(crate) fn load_userdb_triplet_strict(
        profile_dir: &Path,
    ) -> std::io::Result<(
        HashMap<String, u32>,
        HashMap<String, u32>,
        crate::evolution::UserEvolutionData,
        i64,
        [u8; 32],
    )> {
        let (raw_freq, raw_bg, raw_evo, mtime, fp) = Self::load_userdb_triplet_strict_raw(profile_dir)?;
        let (clean_f, clean_b, clean_e) =
            Self::try_sanitize_standalone_disk_triplet(raw_freq, raw_bg, raw_evo)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        Ok((clean_f, clean_b, clean_e, mtime, fp))
    }

    pub fn read_disk_cleared_at_ms_for_dir(profile_dir: &Path) -> Result<i64, String> {
        read_disk_cleared_at_ms_for_path(&profile_dir.join("builtin_user_freq.json"))
    }

    pub fn refresh_disk_userdb_fingerprint(&mut self) {
        let pdir = profile_dir_for_userdb_path(&self.user_freq_path);
        self.last_disk_userdb_fp = compute_userdb_disk_fingerprint_for_dir(&pdir).ok();
        self.async_batch_seq = 0;
    }

    /// R17-03: Atomically commit complete reconciled 3-table state AND exact in-lock disk fingerprint!
    pub fn commit_reconciled_userdb_with_fp(
        &mut self,
        freq: HashMap<String, u32>,
        bigrams: HashMap<String, u32>,
        evo: crate::evolution::UserEvolutionData,
        next_ts: i64,
        disk_fp: [u8; 32],
    ) {
        self.commit_e2ee_userdb_memory(freq, bigrams, evo);
        self.user_freq_updated_at_ms = self.user_freq_updated_at_ms.max(next_ts);
        self.last_disk_userdb_fp = Some(disk_fp);
        self.async_batch_seq = 0;
    }

    pub fn new(profile_dir: &Path) -> Self {
        let user_freq_path = profile_dir.join("builtin_user_freq.json");
        let user_bigrams_path = profile_dir.join("builtin_user_bigrams.json");
        let evolution_path = profile_dir.join("builtin_user_evolution.json");
        let (user_freq, user_bigrams, evolution, user_freq_updated_at_ms, last_disk_userdb_fp) =
            Self::load_userdb_triplet_lenient(profile_dir);
        let base_cleared_at_ms = evolution.cleared_at_ms;
        let j_dir = journal_root_for_userdb_path(&user_freq_path);
        let profile_marker = crate::read_active_profile_marker(&j_dir).unwrap_or_default();
        Self {
            raw_buffer: String::new(),
            raw_is_t9: false,
            selected_segments: Vec::new(),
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
            emoji_suppressed_for_game: false,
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
            engine_id: NEXT_ENGINE_ID.fetch_add(1, Ordering::Relaxed),
            last_disk_userdb_fp,
            async_batch_seq: 0,
            base_cleared_at_ms,
            pending_ops: Vec::new(),
            pending_ops_next_id: 0,
            async_op_watermarks: VecDeque::new(),
            active_app_key: String::new(),
            partial_syls: Vec::new(),
            partial_text: String::new(),
            partial_origin_ms: 0,
            prev_commit_syls: Vec::new(),
            prev_commit_word: String::new(),
            prev_commit_wall_ms: 0,
            prev_commit_ms: 0,
            prev_commit_origin_ms: 0,
            last_commit_trace: None,
            pending_retype: None,
            last_committed_word: String::new(),
            last_committed_ms: 0,
            recent_context: String::new(),
            editor_context: String::new(),
            last_committed_learnable: false,
            extra_dicts: ExtraDictStore::default(),
            loaded_extra_stats: HashMap::new(),
            loaded_extra_sig: String::new(),
            continuous_candidates: false,
            mobile_en_composing: false,
            last_en_autocorrect: None,
            ja_clauses: Vec::new(),
            ja_active_clause: None,
            profile_marker,
            cand_cache_epoch: 1,
            cand_cache: RefCell::new(None),
        }
    }

    #[inline]
    fn invalidate_cand_cache(&mut self) {
        self.cand_cache_epoch = self.cand_cache_epoch.wrapping_add(1);
        *self.cand_cache.get_mut() = None;
    }

    pub(crate) fn set_profile_marker(&mut self, marker: String) {
        self.profile_marker = marker;
    }

    pub(crate) fn reset_volatile_evolution_session(&mut self) {
        self.partial_syls.clear();
        self.partial_text.clear();
        self.partial_origin_ms = 0;
        for seg in &mut self.selected_segments {
            seg.can_evolve = false;
            seg.can_learn_freq = false;
        }
        self.prev_commit_syls.clear();
        self.prev_commit_word.clear();
        self.prev_commit_wall_ms = 0;
        self.prev_commit_ms = 0;
        self.prev_commit_origin_ms = 0;
        self.last_commit_trace = None;
        self.pending_retype = None;
    }

    pub fn sync_emoji_state(&mut self, suppressed_for_game: bool, effective_emoji: bool, page_size: usize) {
        self.emoji_suppressed_for_game = suppressed_for_game;
        if !self.ja_clauses.is_empty() {
            let ps = page_size.clamp(5, 9);
            for clause in &mut self.ja_clauses {
                let prev_text = clause.candidates.get(clause.selected).cloned();
                let mut rebuilt = crate::ja_engine::candidates_for_clause_reading_ex(
                    &clause.reading,
                    &self.user_freq,
                    36,
                    effective_emoji,
                );
                if rebuilt.is_empty() {
                    rebuilt.push(clause.reading.clone());
                }
                clause.selected = prev_text
                    .and_then(|t| rebuilt.iter().position(|c| c == &t))
                    .unwrap_or(0)
                    .min(rebuilt.len() - 1);
                clause.candidates = rebuilt;
            }
            if let Some(active) = self.ja_active_clause {
                let idx = active.min(self.ja_clauses.len().saturating_sub(1));
                let sel = self.ja_clauses[idx].selected;
                self.page_no = sel / ps;
                self.highlighted_index = sel % ps;
            }
        }
    }

    pub fn set_active_app(&mut self, app_id: &str) {
        self.active_app_key = crate::evolution::normalize_app_key(app_id).unwrap_or_default();
        self.reset_volatile_evolution_session();
    }

    pub fn evolution_path(&self) -> &Path {
        &self.evolution_path
    }

    pub fn export_user_evolution(&self) -> crate::evolution::UserEvolutionData {
        let mut ev = self.evolution.clone();
        ev.sanitize_and_bound();
        ev
    }

    pub fn self_evolution_stats(&self) -> crate::evolution::SelfEvolutionStats {
        self.evolution.stats(&self.user_freq, &self.user_bigrams)
    }

    fn journal_data_dir(&self) -> PathBuf {
        let prof = self
            .user_freq_path
            .parent()
            .unwrap_or_else(|| Path::new("."));
        if let Some(p1) = prof.parent() {
            if p1.file_name().and_then(|n| n.to_str()) == Some("profiles") {
                if let Some(root) = p1.parent() {
                    return root.to_path_buf();
                }
            }
        }
        prof.to_path_buf()
    }

    /// R19-08..R19-10: Append a timestamped operation into `pending_ops`.
    fn push_pending_op(&mut self, ts_ms: i64, kind: PendingLearnOpKind) {
        self.pending_ops_next_id = self.pending_ops_next_id.saturating_add(1);
        self.pending_ops.push(PendingLearnOp {
            id: self.pending_ops_next_id,
            ts_ms,
            kind,
        });
    }

    /// R19-10: Drain `pending_ops` confirmed persisted by async batch `done_seq`.
    fn drain_confirmed_async_ops(&mut self, done_seq: u64) {
        let mut max_committed_id = 0u64;
        while let Some(&(bseq, op_id)) = self.async_op_watermarks.front() {
            if bseq <= done_seq {
                self.async_op_watermarks.pop_front();
                if op_id > max_committed_id {
                    max_committed_id = op_id;
                }
            } else {
                break;
            }
        }
        if max_committed_id > 0 {
            self.pending_ops.retain(|op| op.id > max_committed_id);
        }
    }

    fn clear_pending_ops_clean(&mut self) {
        self.pending_ops.clear();
        self.async_op_watermarks.clear();
    }

    pub(crate) fn has_external_disk_change(&self, pdir: &Path) -> std::io::Result<bool> {
        let live_fp = compute_userdb_disk_fingerprint_for_dir(pdir)?;
        if self.last_disk_userdb_fp == Some(live_fp) {
            return Ok(false);
        }
        let state = user_freq_disk_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let own_async = matches!(
            state.persisted_profile_fp.get(pdir),
            Some(&(owner, done_seq, done_fp))
                if owner == self.engine_id
                    && done_seq <= self.async_batch_seq
                    && done_fp == live_fp
        );
        Ok(!own_async)
    }

    fn record_learned_phrase_with_origin(
        &mut self,
        py_key: &str,
        word_simp: &str,
        delta: u32,
        day: u32,
        origin_ts_ms: i64,
    ) -> bool {
        // R26-23 + R27-11 + R27-19 + R29-18: Advance the 2nd-segment mutation ts strictly past
        // clear/forget tombstones (aborting cleanly if forget watermark is already MAX_VALID_EPOCH_MS!),
        // while preserving the true 1st-segment `origin_ts_ms`.
        let Some(now_ms) = self.evolution.try_next_mutation_ts_for_words(&[word_simp]) else {
            return false;
        };
        let eff_origin_ms = if origin_ts_ms > 0 {
            origin_ts_ms.min(now_ms)
        } else {
            now_ms
        };
        let eff_day = day
            .min(crate::evolution::MAX_VALID_EPOCH_DAY)
            .max(crate::evolution::epoch_day_from_ms(now_ms))
            .max(1);
        if self
            .evolution
            .record_phrase_at_with_origin(py_key, word_simp, delta, eff_day, now_ms, eff_origin_ms)
        {
            self.push_pending_op(
                now_ms,
                PendingLearnOpKind::Phrase {
                    py_key: py_key.to_string(),
                    word: word_simp.to_string(),
                    delta,
                    day: eff_day,
                    origin_ts_ms: eff_origin_ms,
                },
            );
            self.dirty_evolution = true;
            self.async_evolution_pending = true;
            self.async_evolution_seq = 0;
            self.invalidate_cand_cache();
            true
        } else {
            false
        }
    }

    fn record_learned_phrase(&mut self, py_key: &str, word_simp: &str, delta: u32, day: u32) -> bool {
        let Some(now_ms) = self.evolution.try_next_mutation_ts_for_words(&[word_simp]) else {
            return false;
        };
        self.record_learned_phrase_with_origin(py_key, word_simp, delta, day, now_ms)
    }

    fn record_learned_demotion(&mut self, py_key: &str, word_simp: &str, delta: u32, day: u32) -> bool {
        let Some(now_ms) = self.evolution.try_next_mutation_ts_for_words(&[word_simp]) else {
            return false;
        };
        let eff_day = day
            .min(crate::evolution::MAX_VALID_EPOCH_DAY)
            .max(crate::evolution::epoch_day_from_ms(now_ms))
            .max(1);
        // R27-17: Record exact effective timestamp returned by `record_demotion_at_ts` into `pending_ops`!
        if let Some(actual_ts) = self
            .evolution
            .record_demotion_at_ts(py_key, word_simp, delta, eff_day, now_ms)
        {
            let actual_day = eff_day.max(crate::evolution::epoch_day_from_ms(actual_ts)).max(1);
            self.push_pending_op(
                actual_ts,
                PendingLearnOpKind::Demotion {
                    py_key: py_key.to_string(),
                    word: word_simp.to_string(),
                    delta,
                    day: actual_day,
                },
            );
            self.dirty_evolution = true;
            self.async_evolution_pending = true;
            self.async_evolution_seq = 0;
            self.invalidate_cand_cache();
            true
        } else {
            false
        }
    }

    fn clear_learned_demotion(&mut self, py_key: &str, word_simp: &str) -> bool {
        let Some(now_ms) = self.evolution.try_next_mutation_ts_for_words(&[word_simp]) else {
            return false;
        };
        // R27-17: Record exact effective tombstone timestamp returned by `clear_demotion_at_ts` into `pending_ops`!
        if let Some(actual_ts) = self.evolution.clear_demotion_at_ts(py_key, word_simp, now_ms) {
            self.push_pending_op(
                actual_ts,
                PendingLearnOpKind::ClearDemotion {
                    py_key: py_key.to_string(),
                    word: word_simp.to_string(),
                },
            );
            self.dirty_evolution = true;
            self.async_evolution_pending = true;
            self.async_evolution_seq = 0;
            self.invalidate_cand_cache();
            true
        } else {
            false
        }
    }

    /// R19-08 + R19-09 + R20-04 + R24-08 + R25-12 + R26-21: Replay strictly post-clear local `pending_ops`
    /// using each op's original timestamp FIRST, and merge `self.evolution.demotion_cleared_ms` AFTER replay
    /// R19-08 + R19-09 + R20-04 + R24-08 + R25-12 + R26-21 + R26-24: Replay strictly post-clear AND
    /// post-unobserved-tombstone local `pending_ops` into a clean current-epoch side triplet.
    /// When `only_unobserved_words` is `Some(set)`, replays ONLY ops touching words in `set` (used
    /// when `eff_clear <= base_cleared_at_ms` so unrelated words remain untouched on the live-memory side!).
    fn replay_pending_ops_filtered(
        &self,
        eff_clear: i64,
        ext_fg: &std::collections::BTreeMap<String, u32>,
        ext_fg_ms: &std::collections::BTreeMap<String, i64>,
        ext_dclr: &std::collections::BTreeMap<String, std::collections::BTreeMap<String, i64>>,
        only_unobserved_words: Option<&HashSet<String>>,
        only_unobserved_dclr: Option<&HashSet<(String, String)>>,
    ) -> (HashMap<String, u32>, HashMap<String, u32>, crate::evolution::UserEvolutionData) {
        let mut f: HashMap<String, u32> = HashMap::new();
        let mut b: HashMap<String, u32> = HashMap::new();
        let mut e = crate::evolution::UserEvolutionData::new();
        e.cleared_at_ms = eff_clear.max(self.evolution.cleared_at_ms);
        let mut fg_merged = ext_fg.clone();
        let mut fg_ms_merged = ext_fg_ms.clone();
        for (w, &d) in &self.evolution.forgotten_words {
            let ms_opt = self.evolution.forgotten_at_ms.get(w).copied();
            crate::evolution::merge_tombstone_entry(&mut fg_merged, &mut fg_ms_merged, w, d, ms_opt);
        }
        let mut dclr_merged = ext_dclr.clone();
        for (py, words) in &self.evolution.demotion_cleared_ms {
            let dst = dclr_merged.entry(py.clone()).or_default();
            for (w, &ts) in words {
                let slot = dst.entry(w.clone()).or_insert(0);
                if ts > *slot {
                    *slot = ts;
                }
            }
        }
        let fg_for = |w: &str| -> (u32, i64) {
            let Some(&d) = fg_merged.get(w) else {
                return (0, 0);
            };
            let ms = fg_ms_merged
                .get(w)
                .copied()
                .filter(|&ts| ts > 0 && ((ts / 86_400_000) as u32) >= d)
                .unwrap_or(0);
            (d, ms)
        };
        let dclr_for = |py: &str, w: &str| -> i64 {
            dclr_merged
                .get(py)
                .and_then(|m| m.get(w))
                .copied()
                .unwrap_or(0)
        };
        let partial_mode = only_unobserved_words.is_some() || only_unobserved_dclr.is_some();
        if !partial_mode {
            // R27-18: Evaluate ALL local tombstones (including legacy day-only tombstones with no ms!)
            // via unified `tombstone_order_key` + `survives_clear_order` so valid day-only tombstones
            // are NEVER dropped across same-day clears!
            for (w, &d) in &self.evolution.forgotten_words {
                let ms = self
                    .evolution
                    .forgotten_at_ms
                    .get(w)
                    .copied()
                    .filter(|&ts| ts > 0 && ((ts / 86_400_000) as u32) >= d)
                    .unwrap_or(0);
                if crate::evolution::survives_clear_order(
                    crate::evolution::tombstone_order_key(d, ms),
                    eff_clear,
                ) {
                    e.forgotten_words.insert(w.clone(), d);
                    if ms > 0 {
                        e.forgotten_at_ms.insert(w.clone(), ms);
                    }
                }
            }
        }
        let mut touched_unobs: HashSet<String> = HashSet::new();
        let mut touched_unobs_dclr: HashSet<(String, String)> = HashSet::new();
        let word_survives_ext_fg = |w: &str, ord: (i64, u8)| -> bool {
            let (fd, fms) = fg_for(w);
            crate::evolution::survives_tombstone_order(ord, fd, fms)
        };
        for op in &self.pending_ops {
            if op.ts_ms < eff_clear {
                continue;
            }
            match &op.kind {
                PendingLearnOpKind::Freq {
                    key,
                    delta,
                    day,
                    app,
                } => {
                    if partial_mode {
                        if !only_unobserved_words.is_some_and(|s| s.contains(key)) {
                            continue;
                        }
                    }
                    let ord = crate::evolution::record_order_key(op.ts_ms, *day);
                    if !word_survives_ext_fg(key, ord) {
                        continue;
                    }
                    if fg_merged.contains_key(key) {
                        touched_unobs.insert(key.clone());
                    }
                    let slot = f.entry(key.clone()).or_insert(0);
                    *slot = slot.saturating_add(*delta).min(50_000);
                    e.record_word_updated_ms(key, op.ts_ms);
                    if crate::evolution::is_safe_cjk_word(key) {
                        e.record_word_day(key, *day);
                        if let Some(a) = app {
                            let _ = e.record_app_word_at(a, key, op.ts_ms);
                        }
                    }
                }
                PendingLearnOpKind::Bigram { key, prev_ts_ms } => {
                    if *prev_ts_ms < eff_clear {
                        continue;
                    }
                    let mut sp = key.split('\t');
                    let (w1, w2) = match (sp.next(), sp.next(), sp.next()) {
                        (Some(_ns), Some(p), Some(n)) => (p, n),
                        (Some(p), Some(n), None) => (p, n),
                        _ => ("", ""),
                    };
                    if partial_mode {
                        if !only_unobserved_words
                            .is_some_and(|s| s.contains(w1) || s.contains(w2))
                        {
                            continue;
                        }
                    }
                    let ord = crate::evolution::effective_record_order_key(op.ts_ms, 0, *prev_ts_ms);
                    if !word_survives_ext_fg(w1, ord) || !word_survives_ext_fg(w2, ord) {
                        continue;
                    }
                    if fg_merged.contains_key(w1) {
                        touched_unobs.insert(w1.to_string());
                    }
                    if fg_merged.contains_key(w2) {
                        touched_unobs.insert(w2.to_string());
                    }
                    let slot = b.entry(key.clone()).or_insert(0);
                    *slot = slot.saturating_add(1).min(50_000);
                    e.record_bigram_updated_ms(key, op.ts_ms);
                    e.record_bigram_prev_ts_ms(key, *prev_ts_ms);
                }
                PendingLearnOpKind::Phrase {
                    py_key,
                    word,
                    delta,
                    day,
                    origin_ts_ms,
                } => {
                    if *origin_ts_ms > 0 && *origin_ts_ms < eff_clear {
                        continue;
                    }
                    if partial_mode {
                        if !only_unobserved_words.is_some_and(|s| s.contains(word)) {
                            continue;
                        }
                    }
                    let ord = crate::evolution::effective_record_order_key(
                        op.ts_ms,
                        *day,
                        *origin_ts_ms,
                    );
                    if !word_survives_ext_fg(word, ord) {
                        continue;
                    }
                    if fg_merged.contains_key(word) {
                        touched_unobs.insert(word.clone());
                    }
                    let _ = e.record_phrase_at_with_origin(
                        py_key,
                        word,
                        *delta,
                        *day,
                        op.ts_ms,
                        *origin_ts_ms,
                    );
                }
                PendingLearnOpKind::Demotion {
                    py_key,
                    word,
                    delta,
                    day,
                } => {
                    if partial_mode {
                        let hit_w = only_unobserved_words.is_some_and(|s| s.contains(word));
                        let hit_d = only_unobserved_dclr
                            .is_some_and(|s| s.contains(&(py_key.clone(), word.clone())));
                        if !hit_w && !hit_d {
                            continue;
                        }
                    }
                    let ord = crate::evolution::entry_order_key(op.ts_ms, *day);
                    if !word_survives_ext_fg(word, ord) {
                        continue;
                    }
                    // R27-16 + R28-16 + R29-17: Ignore dead pre-clear or forget-dominated `dclr` so
                    // old clear watermarks are NEVER lifted to `eff_clear` during replay!
                    let raw_d_clr = dclr_for(py_key, word);
                    let d_clr = if raw_d_clr >= eff_clear
                        && word_survives_ext_fg(word, (raw_d_clr, 1u8))
                    {
                        raw_d_clr
                    } else {
                        0
                    };
                    if d_clr > 0 && ord <= (d_clr, 1u8) {
                        continue;
                    }
                    if fg_merged.contains_key(word) {
                        touched_unobs.insert(word.clone());
                    }
                    if d_clr > 0 {
                        touched_unobs_dclr.insert((py_key.clone(), word.clone()));
                    }
                    let _ = e.record_demotion_at(py_key, word, *delta, *day, op.ts_ms);
                }
                PendingLearnOpKind::ClearDemotion { py_key, word } => {
                    if partial_mode {
                        let hit_w = only_unobserved_words.is_some_and(|s| s.contains(word));
                        let hit_d = only_unobserved_dclr
                            .is_some_and(|s| s.contains(&(py_key.clone(), word.clone())));
                        if !hit_w && !hit_d {
                            continue;
                        }
                    }
                    let _ = e.clear_demotion_at(py_key, word, op.ts_ms);
                    e.record_demotion_cleared_ms(py_key, word, op.ts_ms);
                }
            }
        }
        for w in touched_unobs {
            let (fd, fms) = fg_for(&w);
            if fd > 0 {
                let ms_opt = if fms > 0 { Some(fms) } else { None };
                crate::evolution::merge_tombstone_entry(
                    &mut e.forgotten_words,
                    &mut e.forgotten_at_ms,
                    &w,
                    fd,
                    ms_opt,
                );
            }
        }
        for (py, w) in touched_unobs_dclr {
            let ts = dclr_for(&py, &w);
            if ts >= eff_clear && word_survives_ext_fg(&w, (ts, 1u8)) {
                e.record_demotion_cleared_ms(&py, &w, ts);
            }
        }
        // R26-21 + R29-17: Merge persisted `demotion_cleared_ms` AFTER replaying chronological `pending_ops`,
        // pruning any entry already superseded by `eff_clear` or `fg_merged`!
        if !partial_mode {
            for (py, words) in &self.evolution.demotion_cleared_ms {
                for (w, &ms) in words {
                    if ms >= eff_clear && word_survives_ext_fg(w, (ms, 1u8)) {
                        e.record_demotion_cleared_ms(py, w, ms);
                    }
                }
            }
        }
        (f, b, e)
    }

    fn unobserved_external_fg_words(
        &self,
        ext_fg: &std::collections::BTreeMap<String, u32>,
        ext_fg_ms: &std::collections::BTreeMap<String, i64>,
    ) -> HashSet<String> {
        let mut out = HashSet::new();
        for (w, &d) in ext_fg {
            let fms = ext_fg_ms
                .get(w)
                .copied()
                .filter(|&ts| ts > 0 && ((ts / 86_400_000) as u32) >= d)
                .unwrap_or(0);
            let ext_ord = crate::evolution::tombstone_order_key(d, fms);
            let own_d = self.evolution.forgotten_words.get(w).copied().unwrap_or(0);
            let own_ms = if own_d > 0 {
                self.evolution
                    .forgotten_at_ms
                    .get(w)
                    .copied()
                    .filter(|&ts| ts > 0 && ((ts / 86_400_000) as u32) >= own_d)
                    .unwrap_or(0)
            } else {
                0
            };
            if ext_ord > crate::evolution::tombstone_order_key(own_d, own_ms) {
                out.insert(w.clone());
            }
        }
        out
    }

    fn unobserved_external_dclr_pairs(
        &self,
        ext_dclr: &std::collections::BTreeMap<String, std::collections::BTreeMap<String, i64>>,
    ) -> HashSet<(String, String)> {
        let mut out = HashSet::new();
        for (py, words) in ext_dclr {
            for (w, &ext_ts) in words {
                if ext_ts <= 0 {
                    continue;
                }
                let own_ts = self
                    .evolution
                    .demotion_cleared_ms
                    .get(py)
                    .and_then(|m| m.get(w))
                    .copied()
                    .unwrap_or(0);
                if ext_ts > own_ts {
                    out.insert((py.clone(), w.clone()));
                }
            }
        }
        out
    }

    pub(crate) fn collect_mem_reconcile_sides(
        &self,
        eff_clear: i64,
        ext_fg: &std::collections::BTreeMap<String, u32>,
        ext_fg_ms: &std::collections::BTreeMap<String, i64>,
        ext_dclr: &std::collections::BTreeMap<String, std::collections::BTreeMap<String, i64>>,
        out: &mut Vec<(
            HashMap<String, u32>,
            HashMap<String, u32>,
            crate::evolution::UserEvolutionData,
        )>,
    ) {
        if eff_clear > self.base_cleared_at_ms {
            out.push(self.replay_pending_ops_filtered(
                eff_clear, ext_fg, ext_fg_ms, ext_dclr, None, None,
            ));
            return;
        }
        out.push((
            self.user_freq.clone(),
            self.user_bigrams.clone(),
            self.evolution.clone(),
        ));
        if !self.pending_ops.is_empty() && (!ext_fg.is_empty() || !ext_dclr.is_empty()) {
            let unobs_w = self.unobserved_external_fg_words(ext_fg, ext_fg_ms);
            let unobs_d = self.unobserved_external_dclr_pairs(ext_dclr);
            if !unobs_w.is_empty() || !unobs_d.is_empty() {
                let replayed = self.replay_pending_ops_filtered(
                    eff_clear,
                    ext_fg,
                    ext_fg_ms,
                    ext_dclr,
                    Some(&unobs_w),
                    Some(&unobs_d),
                );
                if !replayed.0.is_empty()
                    || !replayed.1.is_empty()
                    || !replayed.2.phrases.is_empty()
                    || !replayed.2.demotions.is_empty()
                    || !replayed.2.app_words.is_empty()
                {
                    out.push(replayed);
                }
            }
        }
    }

    pub(crate) fn collect_phase3_mem_sides(
        &self,
        eff_clear: i64,
        ext_fg: &std::collections::BTreeMap<String, u32>,
        ext_fg_ms: &std::collections::BTreeMap<String, i64>,
        ext_dclr: &std::collections::BTreeMap<String, std::collections::BTreeMap<String, i64>>,
        out: &mut Vec<(
            HashMap<String, u32>,
            HashMap<String, u32>,
            crate::evolution::UserEvolutionData,
        )>,
    ) {
        out.push((
            self.user_freq.clone(),
            self.user_bigrams.clone(),
            self.evolution.clone(),
        ));
        if self.pending_ops.is_empty() {
            return;
        }
        if eff_clear > self.base_cleared_at_ms {
            out.push(self.replay_pending_ops_filtered(
                eff_clear, ext_fg, ext_fg_ms, ext_dclr, None, None,
            ));
        } else if !ext_fg.is_empty() || !ext_dclr.is_empty() {
            let unobs_w = self.unobserved_external_fg_words(ext_fg, ext_fg_ms);
            let unobs_d = self.unobserved_external_dclr_pairs(ext_dclr);
            if !unobs_w.is_empty() || !unobs_d.is_empty() {
                let replayed = self.replay_pending_ops_filtered(
                    eff_clear,
                    ext_fg,
                    ext_fg_ms,
                    ext_dclr,
                    Some(&unobs_w),
                    Some(&unobs_d),
                );
                if !replayed.0.is_empty()
                    || !replayed.1.is_empty()
                    || !replayed.2.phrases.is_empty()
                    || !replayed.2.demotions.is_empty()
                    || !replayed.2.app_words.is_empty()
                {
                    out.push(replayed);
                }
            }
        }
    }

    /// R28-07: Public `forget_learned_word` ALWAYS acquires `settings.lock` so it never runs
    /// journal recovery while another process holds an uncommitted transaction!
    pub fn forget_learned_word(&mut self, word: &str) -> std::io::Result<bool> {
        let j_dir = self.journal_data_dir();
        crate::settings::with_settings_lock(&j_dir, || {
            self.forget_learned_word_in_lock(word)
                .map_err(|e| e.to_string())
        })
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
    }

    pub(crate) fn forget_learned_word_in_lock(&mut self, word: &str) -> std::io::Result<bool> {
        let j_dir = self.journal_data_dir();
        if has_profile_switch_journal_for_dir(&j_dir) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "检测到未完成的账号配置切换事务，已中止旧词库遗忘操作",
            ));
        }
        let live_marker = crate::read_active_profile_marker(&j_dir)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        if live_marker != self.profile_marker {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "磁盘账号配置标记已切换，已中止旧词库遗忘操作",
            ));
        }
        let trimmed = word.trim();
        if trimmed.is_empty() {
            return Ok(false);
        }
        // R32-04: Recover any pending `.xy_e2ee_tx.journal` BEFORE draining or reading disk so
        // forget never computes against uncommitted/torn files!
        crate::recover_e2ee_tx_journal_in_lock(&j_dir)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        // R31-14: Drain any queued async flushes BEFORE verifying/reading disk so queued batches merge in!
        drain_async_user_freq_flushes_for_paths(&[
            self.user_freq_path.as_path(),
            self.user_bigrams_path.as_path(),
            self.evolution_path.as_path(),
        ])?;
        // R6-15: Never overwrite corrupt/oversized disk files with leniently-empty startup memory!
        self.verify_userdb_files_strict()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

        // R9-08 + R10-07 + R14-06 + R15-03 + R16-14 + R17-11 + R18-09 + R18-10 + R19-06: Strictly read RAW unbounded
        // disk triplet BEFORE building forget candidates, propagating standalone sanitization errors!
        let (raw_df, raw_db, raw_de, disk_fp) = self.read_userdb_triplet_strict_raw_in_lock()?;
        let (disk_freq, disk_bg, disk_evo) =
            Self::try_sanitize_standalone_disk_triplet(raw_df.clone(), raw_db.clone(), raw_de.clone())
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let has_local_dirty = self.dirty_freq || self.dirty_bigrams || self.dirty_evolution;
        let (mut next_freq, mut next_bg, mut next_evo) =
            if !has_local_dirty
                && (disk_evo.cleared_at_ms > self.evolution.cleared_at_ms
                    || self.last_disk_userdb_fp != Some(disk_fp))
            {
                (disk_freq.clone(), disk_bg.clone(), disk_evo.clone())
            } else {
                let mut sides = Vec::with_capacity(3);
                self.collect_mem_reconcile_sides(
                    raw_de.cleared_at_ms,
                    &raw_de.forgotten_words,
                    &raw_de.forgotten_at_ms,
                    &raw_de.demotion_cleared_ms,
                    &mut sides,
                );
                sides.push((raw_df.clone(), raw_db.clone(), raw_de.clone()));
                let (mf, mb, me, _, _, _) =
                    Self::reconcile_and_prepare_userdb_triplets_many(sides, None)
                        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                (mf, mb, me)
            };

        let simp = to_simplified_lookup_key(trimmed);
        let self_had_word = self.user_freq.contains_key(trimmed)
            || (simp != trimmed && self.user_freq.contains_key(&simp))
            || self.user_bigrams.keys().any(|k| {
                let mut sp = k.split('\t');
                let _lang = sp.next();
                let prev = sp.next().unwrap_or("");
                let next = sp.next().unwrap_or("");
                prev == trimmed || next == trimmed || prev == simp || next == simp
            });
        let mut changed = false;

        if next_freq.remove(trimmed).is_some() {
            changed = true;
        }
        if simp != trimmed && next_freq.remove(&simp).is_some() {
            changed = true;
        }
        let bg_before = next_bg.len();
        next_bg.retain(|k, _| {
            let mut sp = k.split('\t');
            let _lang = sp.next();
            let prev = sp.next().unwrap_or("");
            let next = sp.next().unwrap_or("");
            prev != trimmed && next != trimmed && prev != simp && next != simp
        });
        if next_bg.len() != bg_before {
            changed = true;
        }
        let f_simp = next_evo.forget_word(&simp);
        let f_orig = simp != trimmed && next_evo.forget_word(trimmed);
        if f_simp || f_orig {
            // R18-08: Do NOT call standalone `to_bounded_json_vec()` (which drops timestamps separately from counts!);
            // `apply_e2ee_merged_user_data` runs unified joint 512 KiB budget validation on cloned tables FIRST!
            changed = true;
        }

        let prev_simp = to_simplified_lookup_key(&self.last_committed_word);
        let prev_cw_simp = to_simplified_lookup_key(&self.prev_commit_word);
        let touches_ctx = self.last_committed_word == trimmed
            || self.last_committed_word == simp
            || prev_simp == simp
            || self.prev_commit_word == trimmed
            || self.prev_commit_word == simp
            || prev_cw_simp == simp
            || self.recent_context.contains(trimmed)
            || self.recent_context.contains(&simp)
            || self.editor_context.contains(trimmed)
            || self.editor_context.contains(&simp)
            || self.partial_text.contains(trimmed)
            || self.partial_text.contains(&simp)
            || self.selected_segments.iter().any(|s| {
                s.text.contains(trimmed)
                    || s.text.contains(&simp)
                    || s.out_simp.contains(trimmed)
                    || s.out_simp.contains(&simp)
            })
            || self.last_commit_trace.as_ref().is_some_and(|t| {
                t.word_simp == trimmed || t.word_simp == simp
            })
            || self.pending_retype.as_ref().is_some_and(|(_, w, _)| {
                w == trimmed || w == &simp
            });

        if changed {
            self.apply_e2ee_merged_user_data_in_lock(next_freq, next_bg, next_evo)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        } else {
            // R13-02 + R14-07 + R17-08: Validate & jointly bound ALL 3 merged tables (preserving 100% of
            // surviving counts' timestamps within 512 KiB!) STRICTLY BEFORE modifying async queue or memory!
            let (bf, bb, be, _, _, _) =
                Self::prepare_e2ee_userdb_commit(next_freq, next_bg, next_evo)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
            next_freq = bf;
            next_bg = bb;
            next_evo = be;
            // R10-07 + R11-05 + R12-02 + R16-14: Invalidate stale queued async batch + advance `barrier_gen`
            // for all 3 paths BEFORE updating live memory & reconciling dirty flags, and re-enqueue only genuine diffs!
            {
                let mut state = user_freq_disk_lock()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let seq = USER_FREQ_FLUSH_GEN.fetch_add(1, Ordering::AcqRel) + 1;
                let pdir = profile_dir_for_userdb_path(&self.user_freq_path);
                drop_and_record_async_batches(&mut state, &pdir, seq, Some(self.engine_id));
                state.barrier_gen.insert(self.user_freq_path.clone(), seq);
                state.barrier_gen.insert(self.user_bigrams_path.clone(), seq);
                state.barrier_gen.insert(self.evolution_path.clone(), seq);
                state.persisted_gen.remove(&self.user_freq_path);
                state.persisted_gen.remove(&self.user_bigrams_path);
                state.persisted_gen.remove(&self.evolution_path);
                state.persisted_profile_fp.remove(&pdir);
                state.cas_conflict_engine.remove(&(pdir, self.engine_id));
            }
            let keep_dirty_freq = next_freq != raw_df;
            let keep_dirty_bg = next_bg != raw_db;
            let keep_dirty_evo = next_evo != raw_de;
            let eff_clr = next_evo.cleared_at_ms;
            let saved_ops = if keep_dirty_freq || keep_dirty_bg || keep_dirty_evo {
                std::mem::take(&mut self.pending_ops)
            } else {
                Vec::new()
            };
            if next_freq != self.user_freq
                || next_bg != self.user_bigrams
                || next_evo != self.evolution
            {
                self.commit_e2ee_userdb_memory(next_freq, next_bg, next_evo);
            }
            if keep_dirty_freq || keep_dirty_bg || keep_dirty_evo {
                self.pending_ops = saved_ops
                    .into_iter()
                    .filter(|op| op.ts_ms >= eff_clr)
                    .collect();
            }
            self.last_disk_userdb_fp = Some(disk_fp);
            self.async_batch_seq = 0;
            self.async_op_watermarks.clear();
            self.dirty_freq = keep_dirty_freq;
            if !keep_dirty_freq {
                self.pending_freq_writes = 0;
            }
            self.dirty_bigrams = keep_dirty_bg;
            self.async_bigrams_pending = keep_dirty_bg;
            self.async_bigrams_seq = 0;
            self.dirty_evolution = keep_dirty_evo;
            self.async_evolution_pending = keep_dirty_evo;
            self.async_evolution_seq = 0;
            if keep_dirty_freq || keep_dirty_bg || keep_dirty_evo {
                self.enqueue_async_flush_now(true);
            }
        }
        let effective_removed = changed || self_had_word;
        if effective_removed || touches_ctx {
            self.last_committed_word.clear();
            self.last_committed_ms = 0;
            self.recent_context.clear();
            self.editor_context.clear();
            self.last_committed_learnable = false;
            self.reset_volatile_evolution_session();
        }
        Ok(effective_removed)
    }

    /// A21 + R6-13 + R6-14 + R9-07/08 + R16-15 + R17-14: Clear all local learned frequencies, bigrams,
    /// and self-evolution data via durable journaled 3-file tx, advancing strictly past BOTH live memory
    /// AND on-disk watermarks/timestamps (including `phrases` & `demotions` `updated_at_ms`) and failing
    /// closed if timestamps are at `i64::MAX` and cannot strictly increment!
    /// R28-07 + R29-09: Public `clear_all_learned_data` ALWAYS acquires Level-1 `settings.lock`
    /// followed by Level-2a `e2ee_upload.lock` so local clear linearizes atomically with both
    /// in-flight transaction journals AND Phase 2 E2EE uploads!
    pub fn clear_all_learned_data(&mut self) -> std::io::Result<()> {
        let j_dir = self.journal_data_dir();
        crate::settings::with_settings_lock(&j_dir, || {
            let _upload_guard = crate::settings::acquire_e2ee_upload_lock(&j_dir)?;
            self.clear_all_learned_data_in_lock()
                .map_err(|e| e.to_string())
        })
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
    }

    pub(crate) fn clear_all_learned_data_in_lock(&mut self) -> std::io::Result<()> {
        let j_dir = self.journal_data_dir();
        if has_profile_switch_journal_for_dir(&j_dir) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "检测到未完成的账号配置切换事务，已中止旧词库清空操作",
            ));
        }
        let live_marker = crate::read_active_profile_marker(&j_dir)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        if live_marker != self.profile_marker {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "磁盘账号配置标记已切换，已中止旧词库清空操作",
            ));
        }
        // R32-04: Recover any pending `.xy_e2ee_tx.journal` BEFORE draining or collecting max timestamps!
        crate::recover_e2ee_tx_journal_in_lock(&j_dir)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        // R31-14: Drain any queued async flushes BEFORE collecting max timestamps from disk!
        drain_async_user_freq_flushes_for_paths(&[
            self.user_freq_path.as_path(),
            self.user_bigrams_path.as_path(),
            self.evolution_path.as_path(),
        ])?;
        let collect_max = |evo: &crate::evolution::UserEvolutionData, acc: &mut i64| {
            *acc = (*acc).max(evo.cleared_at_ms);
            for &v in evo
                .word_updated_ms
                .values()
                .chain(evo.bigram_updated_ms.values())
                .chain(evo.bigram_prev_ts_ms.values())
                .chain(evo.forgotten_at_ms.values())
                .chain(evo.app_word_updated_ms.values().flat_map(|m| m.values()))
                .chain(evo.demotion_cleared_ms.values().flat_map(|m| m.values()))
            {
                if v > *acc {
                    *acc = v;
                }
            }
            for &d in evo.word_days.values() {
                let d_ms = crate::evolution::record_order_key(0, d).0;
                if d_ms > *acc {
                    *acc = d_ms;
                }
            }
            for (w, &d) in &evo.forgotten_words {
                let fg_ms = evo
                    .forgotten_at_ms
                    .get(w)
                    .copied()
                    .filter(|&ts| ts > 0 && ((ts / 86_400_000) as u32) >= d)
                    .unwrap_or(0);
                let t_ms = crate::evolution::tombstone_order_key(d, fg_ms).0;
                if t_ms > *acc {
                    *acc = t_ms;
                }
            }
            for e in evo.phrases.values().flatten() {
                let p_ms = crate::evolution::entry_order_key(e.updated_at_ms, e.last_day).0;
                if p_ms > *acc {
                    *acc = p_ms;
                }
            }
            for e in evo.demotions.values().flatten() {
                let d_ms = crate::evolution::entry_order_key(e.updated_at_ms, e.last_day).0;
                if d_ms > *acc {
                    *acc = d_ms;
                }
            }
        };
        let mut max_ts = 0i64;
        collect_max(&self.evolution, &mut max_ts);
        // R33-03: Propagate disk clear-watermark & evolution parse errors strictly (only `NotFound`
        // defaults to empty!) so corrupt fields can NEVER hide newer timestamps and write a lower watermark!
        let disk_clear = read_disk_cleared_at_ms_for_path(&self.user_freq_path)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        if disk_clear > max_ts {
            max_ts = disk_clear;
        }
        let disk_evo = match crate::evolution::UserEvolutionData::load_strict_unbounded(&self.evolution_path) {
            Ok(evo) => evo,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => crate::evolution::UserEvolutionData::new(),
            Err(e) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("读取磁盘自进化文件失败，已中止清空以防遗漏较新水位: {e}"),
                ));
            }
        };
        collect_max(&disk_evo, &mut max_ts);
        let min_next = max_ts
            .checked_add(1)
            .filter(|&v| v <= crate::evolution::MAX_VALID_EPOCH_MS)
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "清空水位时间戳已达上限，无法严格递增",
                )
            })?;
        let mut fresh_evo = crate::evolution::UserEvolutionData::new();
        fresh_evo.cleared_at_ms = chrono::Utc::now().timestamp_millis().max(min_next).max(1);
        self.apply_e2ee_merged_user_data_in_lock(HashMap::new(), HashMap::new(), fresh_evo)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        Ok(())
    }

    /// R17-11: Strictly read RAW unbounded 3-file disk triplet under `user_freq_disk_lock` (NO premature bounding!).
    fn read_userdb_triplet_strict_raw_in_lock(
        &self,
    ) -> std::io::Result<(
        HashMap<String, u32>,
        HashMap<String, u32>,
        crate::evolution::UserEvolutionData,
        [u8; 32],
    )> {
        let _guard = user_freq_disk_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let pdir = profile_dir_for_userdb_path(&self.user_freq_path);
        let (raw_f, raw_b, raw_e, _, fp) = Self::load_userdb_triplet_strict_raw(&pdir)?;
        Ok((raw_f, raw_b, raw_e, fp))
    }

    /// R15-03 + R16-13 + R19-06: Fallible standalone disk triplet sanitization returning `Err` whenever
    /// timestamps are out-of-range or tombstones exceed the 512 KiB budget (NEVER silently returning empty maps!).
    pub fn try_sanitize_standalone_disk_triplet(
        freq: HashMap<String, u32>,
        bg: HashMap<String, u32>,
        evo: crate::evolution::UserEvolutionData,
    ) -> Result<
        (
            HashMap<String, u32>,
            HashMap<String, u32>,
            crate::evolution::UserEvolutionData,
        ),
        String,
    > {
        let (f, b, e, _, _, _) =
            Self::reconcile_and_prepare_userdb_triplets_many(vec![(freq, bg, evo)], None)?;
        Ok((f, b, e))
    }

    pub fn sanitize_standalone_disk_triplet(
        freq: HashMap<String, u32>,
        bg: HashMap<String, u32>,
        evo: crate::evolution::UserEvolutionData,
    ) -> (HashMap<String, u32>, HashMap<String, u32>, crate::evolution::UserEvolutionData) {
        Self::try_sanitize_standalone_disk_triplet(freq, bg, evo)
            .unwrap_or_else(|_| (HashMap::new(), HashMap::new(), crate::evolution::UserEvolutionData::new()))
    }

    /// R16-05..R16-16 + R17-08..R17-20 + R18-01..R18-09 + R19-01..R19-07 + R19-17:
    /// Single authoritative N-way 3-table `(user_freq, user_bigrams, user_evolution)` CRDT reconciler
    /// with strict timestamp validation, un-deduped phrase provenance, local-first manual restore filtering,
    /// full `word_days` tombstone-shield protection, monotonic budget convergence, and fixed-point idempotency!
    pub fn reconcile_and_prepare_userdb_triplets_many(
        raw_sides: Vec<(
            HashMap<String, u32>,
            HashMap<String, u32>,
            crate::evolution::UserEvolutionData,
        )>,
        manual_restore_from_idx: Option<usize>,
    ) -> Result<
        (
            HashMap<String, u32>,
            HashMap<String, u32>,
            crate::evolution::UserEvolutionData,
            Vec<u8>,
            Vec<u8>,
            Vec<u8>,
        ),
        String,
    > {
        if raw_sides.is_empty() {
            let empty_e = crate::evolution::UserEvolutionData::new();
            let eb = serde_json::to_vec(&empty_e).map_err(|e| format!("序列化自进化空表失败: {e}"))?;
            return Ok((
                HashMap::new(),
                HashMap::new(),
                empty_e,
                b"{}".to_vec(),
                b"{}".to_vec(),
                eb,
            ));
        }

        // R17-12 + R18-02 + R19-01 + R23-02/03: Shared per-raw-key bigram timestamp lookup BEFORE alias collapse.
        let lookup_raw_bg_ts = lookup_raw_bg_ts_map;

        // Step 1: Strict timestamp validation (`R19-17`, `R26-27`), raw unbounded sanitize, single-pass
        // immutable raw bigram `(count, ts, prev_ts)` binding (`R26-18`), parent-word clamping on
        // `app_word_updated_ms` (`R26-17`), and per-side orphan pruning (`R18-03`, `R19-02`)!
        struct SideState {
            own_clear: i64,
            freq: HashMap<String, u32>,
            /// R26-18: Bound ONCE per raw bigram key `(count, bg_ts, bg_prev_ts)` BEFORE any filtering;
            /// aliases NEVER re-borrow each other's timestamps after Step 2/3 filtering!
            raw_bg: HashMap<String, (u32, i64, i64)>,
            evo: crate::evolution::UserEvolutionData,
        }
        let mut sides: Vec<SideState> = Vec::with_capacity(raw_sides.len());
        let mut eff_clear: i64 = 0;
        for (rf, rb, mut re) in raw_sides {
            re.validate_timestamps()
                .map_err(|e| format!("词库自进化数据包含超出合法范围的时间戳: {e}"))?;
            let own_clear = re.cleared_at_ms;
            if own_clear > eff_clear {
                eff_clear = own_clear;
            }
            re.sanitize_raw_entries_no_dedup();
            let freq = Self::normalize_user_freq_unbounded(rf);
            let mut raw_bg_counts: HashMap<String, u32> = HashMap::with_capacity(rb.len());
            for (k, v) in rb {
                if v > 0 && crate::evolution::normalize_bigram_key(&k).is_some() {
                    raw_bg_counts.insert(k, v.min(50_000));
                }
            }
            // R26-18: Bind each raw bigram key's `(count, ts, prev_ts)` ONCE against the initial raw key set!
            let mut raw_bg: HashMap<String, (u32, i64, i64)> =
                HashMap::with_capacity(raw_bg_counts.len());
            for (k, &v) in &raw_bg_counts {
                let ts = lookup_raw_bg_ts(&raw_bg_counts, &re.bigram_updated_ms, k).max(0);
                let prev_ts = lookup_raw_bg_ts(&raw_bg_counts, &re.bigram_prev_ts_ms, k).max(0);
                raw_bg.insert(k.clone(), (v, ts, prev_ts));
            }
            re.bigram_updated_ms.clear();
            re.bigram_prev_ts_ms.clear();

            // R18-03 + R19-02 + R20-19 + R21-11 + R24-04 + R26-17: Prune orphan word/app metadata AND
            // clamp each side's `app_word_updated_ms[app][w]` to `<= parent_word_order(w)`!
            re.word_updated_ms.retain(|k, _| freq.contains_key(k));
            re.word_days.retain(|w, _| freq.contains_key(w));
            re.app_words.retain(|_, ws| {
                ws.retain(|w, _| freq.contains_key(w));
                !ws.is_empty()
            });
            let apps_ref = &re.app_words;
            let w_ms_ref = &re.word_updated_ms;
            let w_day_ref = &re.word_days;
            re.app_word_updated_ms.retain(|app, ws| {
                let Some(live_ws) = apps_ref.get(app) else {
                    return false;
                };
                ws.retain(|w, ts| {
                    if !live_ws.contains_key(w) || *ts <= 0 {
                        return false;
                    }
                    // R26-17 + R27-13: Clamp child `app_word_updated_ms` strictly to FULL parent order
                    // `record_order_key(p_ms, p_day)`:
                    // - Untimestamped parent `(0, 0)`: drop child timestamp so child never outlives parent!
                    // - Day-only parent `(D * 86_400_000, 0)`: clamp child ms to `D * 86_400_000 - 1` so
                    //   exact midnight clears `D * 86_400_000` drop BOTH parent and child identically!
                    // - Millisecond parent `(p_ms, 1)`: clamp child ms to `<= p_ms`!
                    let p_ms = w_ms_ref.get(w).copied().unwrap_or(0);
                    let p_day = w_day_ref.get(w).copied().unwrap_or(0);
                    let parent_ord = crate::evolution::record_order_key(p_ms, p_day);
                    if parent_ord == (0, 0) {
                        return false;
                    }
                    let max_child_ms = if parent_ord.1 == 0 {
                        parent_ord.0.saturating_sub(1)
                    } else {
                        parent_ord.0
                    };
                    if *ts > max_child_ms {
                        *ts = max_child_ms;
                    }
                    *ts > 0
                });
                !ws.is_empty()
            });
            sides.push(SideState {
                own_clear,
                freq,
                raw_bg,
                evo: re,
            });
        }

        // Step 2 (R24/R25/R26 Unified Total-Order Epoch-Reset CRDT): N-side clear-watermark filtering on RAW
        // entries BEFORE alias collapse, app-key normalization, or phrase/demotion dedup!
        if eff_clear > 0 {
            for s in &mut sides {
                let crossed_epoch = s.own_clear < eff_clear;
                let w_ms_ref = &s.evo.word_updated_ms;
                let w_day_ref = &s.evo.word_days;
                s.freq.retain(|w, _| {
                    let w_ms = w_ms_ref.get(w).copied().unwrap_or(0);
                    let w_day = w_day_ref.get(w).copied().unwrap_or(0);
                    crate::evolution::survives_clear_order(
                        crate::evolution::record_order_key(w_ms, w_day),
                        eff_clear,
                    )
                });
                s.raw_bg.retain(|_, &mut (_, bg_ts, prev_ts)| {
                    crate::evolution::survives_clear_order(
                        crate::evolution::effective_record_order_key(bg_ts, 0, prev_ts),
                        eff_clear,
                    )
                });
                s.evo
                    .word_updated_ms
                    .retain(|k, ts| *ts >= eff_clear && s.freq.contains_key(k));
                s.evo.word_days.retain(|w, _| s.freq.contains_key(w));
                s.evo.phrases.retain(|_, list| {
                    list.retain(|it| {
                        crate::evolution::survives_clear_order(
                            crate::evolution::effective_record_order_key(
                                it.updated_at_ms,
                                it.last_day,
                                it.origin_ts_ms,
                            ),
                            eff_clear,
                        )
                    });
                    !list.is_empty()
                });
                s.evo.demotions.retain(|_, list| {
                    list.retain(|it| {
                        crate::evolution::survives_clear_order(
                            crate::evolution::entry_order_key(it.updated_at_ms, it.last_day),
                            eff_clear,
                        )
                    });
                    !list.is_empty()
                });
                s.evo.demotion_cleared_ms.retain(|_, words| {
                    words.retain(|_, ts| *ts >= eff_clear);
                    !words.is_empty()
                });
                // R24-02 + R24-04 + R25-07: Evaluate RAW `app_words` keys using exact RAW `app_word_updated_ms`
                // BEFORE normalization so orphan case-alias timestamps can NEVER shield stale entries!
                let freq_ref = &s.freq;
                let app_ts_ref = &s.evo.app_word_updated_ms;
                s.evo.app_words.retain(|raw_app, words| {
                    words.retain(|w, _| {
                        if !freq_ref.contains_key(w) {
                            return false;
                        }
                        let a_ts = app_ts_ref
                            .get(raw_app)
                            .and_then(|m| m.get(w))
                            .copied()
                            .unwrap_or(0);
                        if crossed_epoch {
                            a_ts >= eff_clear
                        } else {
                            a_ts == 0 || a_ts >= eff_clear
                        }
                    });
                    !words.is_empty()
                });
                let apps_ref = &s.evo.app_words;
                s.evo.app_word_updated_ms.retain(|raw_app, words| {
                    let Some(live_ws) = apps_ref.get(raw_app) else {
                        return false;
                    };
                    words.retain(|w, ts| *ts >= eff_clear && live_ws.contains_key(w));
                    !words.is_empty()
                });
                if crossed_epoch {
                    for v in s.freq.values_mut() {
                        *v = 1;
                    }
                    for (c, _, _) in s.raw_bg.values_mut() {
                        *c = 1;
                    }
                    for ws in s.evo.app_words.values_mut() {
                        for v in ws.values_mut() {
                            *v = 1;
                        }
                    }
                    for list in s.evo.phrases.values_mut() {
                        for it in list.iter_mut() {
                            it.count = 1;
                        }
                    }
                    for list in s.evo.demotions.values_mut() {
                        for it in list.iter_mut() {
                            it.penalty = 1;
                        }
                    }
                }
                // R16-15 + R25-05: Epoch-isolated tombstones evaluated on the EXACT SAME total order!
                let fg_ms_ref = &s.evo.forgotten_at_ms;
                s.evo.forgotten_words.retain(|w, &mut d| {
                    let fg_ms = fg_ms_ref
                        .get(w)
                        .copied()
                        .filter(|&ts| ts > 0 && ((ts / 86_400_000) as u32) >= d)
                        .unwrap_or(0);
                    crate::evolution::survives_clear_order(
                        crate::evolution::tombstone_order_key(d, fg_ms),
                        eff_clear,
                    )
                });
                let fg_ref = &s.evo.forgotten_words;
                s.evo.forgotten_at_ms.retain(|w, _| fg_ref.contains_key(w));
                s.evo.cleared_at_ms = eff_clear;
            }
        }

        // Helper: apply `(fg, fg_ms, demotion_clr)` tombstones to ONE side's RAW tables using bound timestamps (`R26-18`)!
        let apply_fg_to_raw_side = |s: &mut SideState,
                                    fg: &std::collections::BTreeMap<String, u32>,
                                    fg_ms: &std::collections::BTreeMap<String, i64>,
                                    dclr: &std::collections::BTreeMap<
                                        String,
                                        std::collections::BTreeMap<String, i64>,
                                    >| {
            if fg.is_empty() && dclr.is_empty() {
                return;
            }
            let fg_for = |w: &str| -> (u32, i64) {
                let Some(&d) = fg.get(w) else {
                    return (0, 0);
                };
                let ms = fg_ms
                    .get(w)
                    .copied()
                    .filter(|&ts| ts > 0 && ((ts / 86_400_000) as u32) >= d)
                    .unwrap_or(0);
                (d, ms)
            };
            if !fg.is_empty() {
                s.raw_bg.retain(|k, &mut (_, ts, prev_ts)| {
                    let ord = crate::evolution::effective_record_order_key(ts, 0, prev_ts);
                    let mut it = k.split('\t');
                    match (it.next(), it.next(), it.next()) {
                        (Some(_ns), Some(prev), Some(next)) => {
                            let (pd, pm) = fg_for(prev);
                            let (nd, nm) = fg_for(next);
                            crate::evolution::survives_tombstone_order(ord, pd, pm)
                                && crate::evolution::survives_tombstone_order(ord, nd, nm)
                        }
                        (Some(prev), Some(next), None) => {
                            let (pd, pm) = fg_for(prev);
                            let (nd, nm) = fg_for(next);
                            crate::evolution::survives_tombstone_order(ord, pd, pm)
                                && crate::evolution::survives_tombstone_order(ord, nd, nm)
                        }
                        _ => true,
                    }
                });
            }
            s.evo
                .apply_external_tombstones_to_side_without_bigrams_full(fg, fg_ms, dclr, &mut s.freq);
        };

        let collect_merged_dclr = |sides_slice: &[SideState]| -> std::collections::BTreeMap<
            String,
            std::collections::BTreeMap<String, i64>,
        > {
            let mut out: std::collections::BTreeMap<
                String,
                std::collections::BTreeMap<String, i64>,
            > = std::collections::BTreeMap::new();
            for s in sides_slice {
                for (py, words) in &s.evo.demotion_cleared_ms {
                    let dst = out.entry(py.clone()).or_default();
                    for (w, &ts) in words {
                        let slot = dst.entry(w.clone()).or_insert(0);
                        if ts > *slot {
                            *slot = ts;
                        }
                    }
                }
            }
            out
        };

        // Helper (`R26-24` + `R27-16`): Per-Word & Per-Demotion Epoch-Reset — if side `s` had NOT observed
        // a newer forget tombstone (`own_fg < eff_fg`) OR demotion-clear tombstone (`own_dclr < eff_dclr`),
        // reset `s`'s surviving counts/penalties to `1` so pre-tombstone cumulative values NEVER leak!
        let reset_unobserved_fg_counts = |s: &mut SideState,
                                          fg: &std::collections::BTreeMap<String, u32>,
                                          fg_ms: &std::collections::BTreeMap<String, i64>,
                                          dclr: &std::collections::BTreeMap<
            String,
            std::collections::BTreeMap<String, i64>,
        >| {
            if !fg.is_empty() {
                let mut crossed_words: HashSet<&str> = HashSet::new();
                for (w, &d) in fg {
                    let fms = fg_ms
                        .get(w)
                        .copied()
                        .filter(|&ts| ts > 0 && ((ts / 86_400_000) as u32) >= d)
                        .unwrap_or(0);
                    let eff_ord = crate::evolution::tombstone_order_key(d, fms);
                    let own_d = s.evo.forgotten_words.get(w).copied().unwrap_or(0);
                    let own_ms = if own_d > 0 {
                        s.evo
                            .forgotten_at_ms
                            .get(w)
                            .copied()
                            .filter(|&ts| ts > 0 && ((ts / 86_400_000) as u32) >= own_d)
                            .unwrap_or(0)
                    } else {
                        0
                    };
                    if crate::evolution::tombstone_order_key(own_d, own_ms) < eff_ord {
                        crossed_words.insert(w.as_str());
                    }
                }
                if !crossed_words.is_empty() {
                    for &w in &crossed_words {
                        if let Some(v) = s.freq.get_mut(w) {
                            *v = 1;
                        }
                        for ws in s.evo.app_words.values_mut() {
                            if let Some(v) = ws.get_mut(w) {
                                *v = 1;
                            }
                        }
                    }
                    for list in s.evo.phrases.values_mut() {
                        for it in list.iter_mut() {
                            if crossed_words.contains(it.word.as_str()) {
                                it.count = 1;
                            }
                        }
                    }
                    for list in s.evo.demotions.values_mut() {
                        for it in list.iter_mut() {
                            if crossed_words.contains(it.word.as_str()) {
                                it.penalty = 1;
                            }
                        }
                    }
                    for (k, (c, _, _)) in s.raw_bg.iter_mut() {
                        let mut it = k.split('\t');
                        let touches = match (it.next(), it.next(), it.next()) {
                            (Some(_ns), Some(prev), Some(next)) => {
                                crossed_words.contains(prev) || crossed_words.contains(next)
                            }
                            (Some(prev), Some(next), None) => {
                                crossed_words.contains(prev) || crossed_words.contains(next)
                            }
                            _ => false,
                        };
                        if touches {
                            *c = 1;
                        }
                    }
                }
            }
            if !dclr.is_empty() {
                for (py, list) in s.evo.demotions.iter_mut() {
                    let Some(eff_words) = dclr.get(py) else {
                        continue;
                    };
                    let own_words = s.evo.demotion_cleared_ms.get(py);
                    for it in list.iter_mut() {
                        let eff_ts = eff_words.get(&it.word).copied().unwrap_or(0);
                        if eff_ts <= 0 {
                            continue;
                        }
                        let own_ts = own_words
                            .and_then(|m| m.get(&it.word))
                            .copied()
                            .unwrap_or(0);
                        if own_ts < eff_ts {
                            it.penalty = 1;
                        }
                    }
                }
            }
        };

        // Step 3: Per-side tombstone application BEFORE collapsing/deduping/merging counts
        let mut manual_bumped_words: HashSet<String> = HashSet::new();
        if let Some(inc_idx) = manual_restore_from_idx.filter(|&i| i < sides.len() && sides.len() > 1) {
            let mut local_fg: std::collections::BTreeMap<String, u32> =
                std::collections::BTreeMap::new();
            let mut local_fg_ms: std::collections::BTreeMap<String, i64> =
                std::collections::BTreeMap::new();
            let mut local_dclr: std::collections::BTreeMap<
                String,
                std::collections::BTreeMap<String, i64>,
            > = std::collections::BTreeMap::new();
            for (idx, s) in sides.iter().enumerate() {
                if idx == inc_idx {
                    continue;
                }
                for (w, &d) in &s.evo.forgotten_words {
                    let ms_opt = s.evo.forgotten_at_ms.get(w).copied();
                    crate::evolution::merge_tombstone_entry(
                        &mut local_fg,
                        &mut local_fg_ms,
                        w,
                        d,
                        ms_opt,
                    );
                }
                for (py, words) in &s.evo.demotion_cleared_ms {
                    let dst = local_dclr.entry(py.clone()).or_default();
                    for (w, &ts) in words {
                        let slot = dst.entry(w.clone()).or_insert(0);
                        if ts > *slot {
                            *slot = ts;
                        }
                    }
                }
            }
            // R19-07: Apply `local_fg` to ALL local sides (`idx != inc_idx`) FIRST so stale forgotten local
            // counts/bigrams are purged BEFORE restoring backup records!
            if !local_fg.is_empty() || !local_dclr.is_empty() {
                for (idx, s) in sides.iter_mut().enumerate() {
                    if idx != inc_idx {
                        apply_fg_to_raw_side(s, &local_fg, &local_fg_ms, &local_dclr);
                    }
                }
            }
            let inc_fg = sides[inc_idx].evo.forgotten_words.clone();
            let inc_fg_ms = sides[inc_idx].evo.forgotten_at_ms.clone();
            let inc_dclr = sides[inc_idx].evo.demotion_cleared_ms.clone();
            if !inc_fg.is_empty() || !inc_dclr.is_empty() {
                for s in &mut sides {
                    apply_fg_to_raw_side(s, &inc_fg, &inc_fg_ms, &inc_dclr);
                }
            }
            let restored_words: HashSet<String> = sides[inc_idx]
                .freq
                .keys()
                .cloned()
                .chain(
                    sides[inc_idx]
                        .evo
                        .phrases
                        .values()
                        .flatten()
                        .map(|it| it.word.clone()),
                )
                .collect();
            // R27-12: BEFORE advancing restored words' bigram timestamps, filter `inc.raw_bg` against
            // `local_fg` for ANY endpoint NOT explicitly present in `restored_words` using the bigram's
            // ORIGINAL effective order, so restoring `甲` can NEVER revive a forgotten `乙` in `甲->乙`!
            if !local_fg.is_empty() {
                sides[inc_idx].raw_bg.retain(|bk, &mut (_, ts, prev_ts)| {
                    let ord = crate::evolution::effective_record_order_key(ts, 0, prev_ts);
                    let mut it = bk.split('\t');
                    let (w1, w2) = match (it.next(), it.next(), it.next()) {
                        (Some(_ns), Some(p), Some(n)) => (p, n),
                        (Some(p), Some(n), None) => (p, n),
                        _ => return true,
                    };
                    for ep in [w1, w2] {
                        if !restored_words.contains(ep) {
                            if let Some(&fd) = local_fg.get(ep) {
                                let fms = local_fg_ms
                                    .get(ep)
                                    .copied()
                                    .filter(|&t| t > 0 && ((t / 86_400_000) as u32) >= fd)
                                    .unwrap_or(0);
                                if !crate::evolution::survives_tombstone_order(ord, fd, fms) {
                                    return false;
                                }
                            }
                        }
                    }
                    true
                });
            }
            // R26-14: KEEP `local_fg` tombstones intact (so stale pre-forget copies on offline peers stay
            // blocked forever!) while advancing every explicitly restored backup record strictly past
            // `local_fg` AND recording `local_fg` as observed on `inc_idx` so restored counts stay intact!
            for w in &restored_words {
                if let Some(&fd) = local_fg.get(w) {
                    let fms = local_fg_ms
                        .get(w)
                        .copied()
                        .filter(|&ts| ts > 0 && ((ts / 86_400_000) as u32) >= fd)
                        .unwrap_or(0);
                    let min_ts = crate::evolution::tombstone_order_key(fd, fms)
                        .0
                        .checked_add(1)
                        .filter(|&v| v <= crate::evolution::MAX_VALID_EPOCH_MS)
                        .ok_or_else(|| {
                            "手动恢复词库时间戳已达上限，无法推进至原遗忘墓碑之后".to_string()
                        })?;
                    let min_day = ((min_ts / 86_400_000) as u32)
                        .max(1)
                        .min(crate::evolution::MAX_VALID_EPOCH_DAY);
                    manual_bumped_words.insert(w.clone());
                    let inc = &mut sides[inc_idx];
                    crate::evolution::merge_tombstone_entry(
                        &mut inc.evo.forgotten_words,
                        &mut inc.evo.forgotten_at_ms,
                        w,
                        fd,
                        if fms > 0 { Some(fms) } else { None },
                    );
                    if inc.freq.contains_key(w) {
                        let slot = inc.evo.word_updated_ms.entry(w.clone()).or_insert(0);
                        if min_ts > *slot {
                            *slot = min_ts;
                        }
                        if crate::evolution::is_safe_cjk_word(w) {
                            let dslot = inc.evo.word_days.entry(w.clone()).or_insert(0);
                            if min_day > *dslot {
                                *dslot = min_day;
                            }
                        }
                    }
                    for (app, ws) in &inc.evo.app_words {
                        if ws.contains_key(w) {
                            let slot = inc
                                .evo
                                .app_word_updated_ms
                                .entry(app.clone())
                                .or_default()
                                .entry(w.clone())
                                .or_insert(0);
                            if min_ts > *slot {
                                *slot = min_ts;
                            }
                        }
                    }
                    for list in inc.evo.phrases.values_mut() {
                        for it in list.iter_mut() {
                            if it.word == *w {
                                if min_ts > it.updated_at_ms {
                                    it.updated_at_ms = min_ts;
                                }
                                if min_day > it.last_day {
                                    it.last_day = min_day;
                                }
                                if it.origin_ts_ms > 0 && min_ts > it.origin_ts_ms {
                                    it.origin_ts_ms = min_ts;
                                }
                            }
                        }
                    }
                    for list in inc.evo.demotions.values_mut() {
                        for it in list.iter_mut() {
                            if it.word == *w {
                                if min_ts > it.updated_at_ms {
                                    it.updated_at_ms = min_ts;
                                }
                                if min_day > it.last_day {
                                    it.last_day = min_day;
                                }
                            }
                        }
                    }
                    for (bk, (_, ts, prev_ts)) in inc.raw_bg.iter_mut() {
                        let mut it = bk.split('\t');
                        let touches = match (it.next(), it.next(), it.next()) {
                            (Some(_ns), Some(prev), Some(next)) => prev == w || next == w,
                            (Some(prev), Some(next), None) => prev == w || next == w,
                            _ => false,
                        };
                        if touches {
                            if min_ts > *ts {
                                *ts = min_ts;
                            }
                            if *prev_ts > 0 && min_ts > *prev_ts {
                                *prev_ts = min_ts;
                            }
                        }
                    }
                }
            }
            let mut rem_fg: std::collections::BTreeMap<String, u32> =
                std::collections::BTreeMap::new();
            let mut rem_fg_ms: std::collections::BTreeMap<String, i64> =
                std::collections::BTreeMap::new();
            for s in &sides {
                for (w, &d) in &s.evo.forgotten_words {
                    let ms_opt = s.evo.forgotten_at_ms.get(w).copied();
                    crate::evolution::merge_tombstone_entry(
                        &mut rem_fg,
                        &mut rem_fg_ms,
                        w,
                        d,
                        ms_opt,
                    );
                }
            }
            let mut merged_dclr = collect_merged_dclr(&sides);
            // R28-15: Prune `merged_dclr` against final `rem_fg` BEFORE `reset_unobserved_fg_counts`
            // so a dead demotion-clear killed by a newer forget tombstone NEVER triggers penalty reset!
            if !rem_fg.is_empty() && !merged_dclr.is_empty() {
                merged_dclr.retain(|_, words| {
                    words.retain(|w, &mut ts| {
                        let Some(&fd) = rem_fg.get(w) else {
                            return true;
                        };
                        let fms = rem_fg_ms
                            .get(w)
                            .copied()
                            .filter(|&t| t > 0 && ((t / 86_400_000) as u32) >= fd)
                            .unwrap_or(0);
                        crate::evolution::survives_tombstone_order((ts, 1u8), fd, fms)
                    });
                    !words.is_empty()
                });
            }
            if !rem_fg.is_empty() || !merged_dclr.is_empty() {
                for s in &mut sides {
                    apply_fg_to_raw_side(s, &rem_fg, &rem_fg_ms, &merged_dclr);
                    reset_unobserved_fg_counts(s, &rem_fg, &rem_fg_ms, &merged_dclr);
                }
            }
        } else {
            let mut merged_fg: std::collections::BTreeMap<String, u32> =
                std::collections::BTreeMap::new();
            let mut merged_fg_ms: std::collections::BTreeMap<String, i64> =
                std::collections::BTreeMap::new();
            for s in &sides {
                for (w, &d) in &s.evo.forgotten_words {
                    let ms_opt = s.evo.forgotten_at_ms.get(w).copied();
                    crate::evolution::merge_tombstone_entry(
                        &mut merged_fg,
                        &mut merged_fg_ms,
                        w,
                        d,
                        ms_opt,
                    );
                }
            }
            let mut merged_dclr = collect_merged_dclr(&sides);
            // R28-15: Prune `merged_dclr` against final `merged_fg` BEFORE `reset_unobserved_fg_counts`!
            if !merged_fg.is_empty() && !merged_dclr.is_empty() {
                merged_dclr.retain(|_, words| {
                    words.retain(|w, &mut ts| {
                        let Some(&fd) = merged_fg.get(w) else {
                            return true;
                        };
                        let fms = merged_fg_ms
                            .get(w)
                            .copied()
                            .filter(|&t| t > 0 && ((t / 86_400_000) as u32) >= fd)
                            .unwrap_or(0);
                        crate::evolution::survives_tombstone_order((ts, 1u8), fd, fms)
                    });
                    !words.is_empty()
                });
            }
            if !merged_fg.is_empty() || !merged_dclr.is_empty() {
                for s in &mut sides {
                    apply_fg_to_raw_side(s, &merged_fg, &merged_fg_ms, &merged_dclr);
                    reset_unobserved_fg_counts(s, &merged_fg, &merged_fg_ms, &merged_dclr);
                }
            }
        }

        // Step 3b (R25-04/07/08/09 + R26-16/18): Epoch-reset-invariant Whole-Record LWW merge across ALL surviving sides!
        // Always compare timestamp/order/origin fields BEFORE `count` so Epoch-Reset NEVER flips winners!
        let mut out_f_rec: HashMap<String, (u32, i64, u32)> = HashMap::new();
        let mut out_b_rec: HashMap<String, (u32, i64, i64)> = HashMap::new();
        let mut out_e = crate::evolution::UserEvolutionData::new();
        out_e.cleared_at_ms = eff_clear;
        let mut raw_surviving_phrases: Vec<(String, crate::evolution::LearnedPhrase)> = Vec::new();

        for mut s in sides {
            for (py, list) in std::mem::take(&mut s.evo.phrases) {
                for it in list {
                    raw_surviving_phrases.push((py.clone(), it));
                }
            }
            // Collapse surviving raw bigram aliases within side `s` using bound `(c, ts, prev_ts)` (`R26-18`)!
            let mut side_bg_rec: HashMap<String, (u32, i64, i64)> = HashMap::new();
            for (raw_k, &(raw_v, ts, prev_ts)) in &s.raw_bg {
                if raw_v == 0 {
                    continue;
                }
                if let Some(nk) = crate::evolution::normalize_bigram_key(raw_k) {
                    let c = raw_v.min(50_000);
                    let cand_key = (
                        crate::evolution::effective_record_order_key(ts, 0, prev_ts),
                        ts,
                        crate::evolution::rank_origin_ts(prev_ts),
                        c,
                    );
                    match side_bg_rec.get_mut(&nk) {
                        Some(cur) => {
                            let cur_key = (
                                crate::evolution::effective_record_order_key(cur.1, 0, cur.2),
                                cur.1,
                                crate::evolution::rank_origin_ts(cur.2),
                                cur.0,
                            );
                            if cand_key > cur_key {
                                *cur = (c, ts, prev_ts);
                            }
                        }
                        None => {
                            side_bg_rec.insert(nk, (c, ts, prev_ts));
                        }
                    }
                }
            }
            for (nk, (c, ts, prev_ts)) in side_bg_rec {
                let cand_key = (
                    crate::evolution::effective_record_order_key(ts, 0, prev_ts),
                    ts,
                    crate::evolution::rank_origin_ts(prev_ts),
                    c,
                );
                match out_b_rec.get_mut(&nk) {
                    Some(cur) => {
                        let cur_key = (
                            crate::evolution::effective_record_order_key(cur.1, 0, cur.2),
                            cur.1,
                            crate::evolution::rank_origin_ts(cur.2),
                            cur.0,
                        );
                        if cand_key > cur_key {
                            *cur = (c, ts, prev_ts);
                        }
                    }
                    None => {
                        out_b_rec.insert(nk, (c, ts, prev_ts));
                    }
                }
            }
            for (k, v) in &s.freq {
                if *v == 0 || !crate::evolution::is_safe_user_freq_key(k) {
                    continue;
                }
                let c = (*v).min(50_000);
                let ts = s.evo.word_updated_ms.get(k).copied().unwrap_or(0).max(0);
                let day = s.evo.word_days.get(k).copied().unwrap_or(0);
                let cand_key = (crate::evolution::record_order_key(ts, day), ts, day, c);
                match out_f_rec.get_mut(k) {
                    Some(cur) => {
                        let cur_key = (
                            crate::evolution::record_order_key(cur.1, cur.2),
                            cur.1,
                            cur.2,
                            cur.0,
                        );
                        if cand_key > cur_key {
                            *cur = (c, ts, day);
                        }
                    }
                    None => {
                        out_f_rec.insert(k.clone(), (c, ts, day));
                    }
                }
            }
            // Clear word/bigram timestamp maps before merging remaining evolution tables
            // (`demotions`, `demotion_cleared_ms`, `app_words`+`app_word_updated_ms`, `forgotten_*`)
            // so `out_f_rec` & `out_b_rec` remain the sole Whole-Record LWW authority for words/bigrams!
            s.evo.word_updated_ms.clear();
            s.evo.word_days.clear();
            s.evo.bigram_updated_ms.clear();
            s.evo.bigram_prev_ts_ms.clear();
            s.evo.dedup_and_normalize_keys_unbounded();
            let _ = out_e.merge_from_unbounded(&s.evo);
        }

        let mut out_f: HashMap<String, u32> = HashMap::with_capacity(out_f_rec.len());
        for (k, (c, ts, day)) in out_f_rec {
            out_f.insert(k.clone(), c);
            if ts > 0 {
                out_e.word_updated_ms.insert(k.clone(), ts);
            }
            if day > 0 && crate::evolution::is_safe_cjk_word(&k) {
                out_e.word_days.insert(k, day);
            }
        }
        let mut out_b: HashMap<String, u32> = HashMap::with_capacity(out_b_rec.len());
        for (nk, (c, ts, prev_ts)) in out_b_rec {
            out_b.insert(nk.clone(), c);
            if ts > 0 {
                out_e.bigram_updated_ms.insert(nk.clone(), ts);
            }
            if prev_ts > 0 {
                out_e.bigram_prev_ts_ms.insert(nk, prev_ts);
            }
        }

        // Step 4 (`R18-04..R18-09` + `R19-03..R19-05` + `R24-06/08` + `R25-05/08/09` + `R26-19`): Fixed-point convergence loop!
        let rebuild_phrases_from_raw = |raw: &[(String, crate::evolution::LearnedPhrase)],
                                        e: &mut crate::evolution::UserEvolutionData| {
            let mut grouped: std::collections::BTreeMap<
                String,
                std::collections::BTreeMap<String, crate::evolution::LearnedPhrase>,
            > = std::collections::BTreeMap::new();
            for (py, it) in raw {
                let ord = crate::evolution::effective_record_order_key(
                    it.updated_at_ms,
                    it.last_day,
                    it.origin_ts_ms,
                );
                if eff_clear > 0 && !crate::evolution::survives_clear_order(ord, eff_clear) {
                    continue;
                }
                if let Some(&fd) = e.forgotten_words.get(&it.word) {
                    let fms = e
                        .forgotten_at_ms
                        .get(&it.word)
                        .copied()
                        .filter(|&ts| ts > 0 && ((ts / 86_400_000) as u32) >= fd)
                        .unwrap_or(0);
                    if !crate::evolution::survives_tombstone_order(ord, fd, fms) {
                        continue;
                    }
                }
                let mut cand = it.clone();
                cand.count = cand.count.min(50_000);
                cand.updated_at_ms = cand.updated_at_ms.max(0);
                cand.origin_ts_ms = cand.origin_ts_ms.max(0);
                let by_word = grouped.entry(py.clone()).or_default();
                match by_word.get_mut(&cand.word) {
                    Some(cur) => {
                        if crate::evolution::phrase_lww_key(&cand)
                            > crate::evolution::phrase_lww_key(cur)
                        {
                            *cur = cand;
                        }
                    }
                    None => {
                        by_word.insert(cand.word.clone(), cand);
                    }
                }
            }
            e.phrases.clear();
            for (py, by_word) in grouped {
                let mut list: Vec<crate::evolution::LearnedPhrase> =
                    by_word.into_values().collect();
                list.sort_by(|a, b| {
                    b.count
                        .cmp(&a.count)
                        .then_with(|| b.last_day.cmp(&a.last_day))
                        .then_with(|| a.word.cmp(&b.word))
                });
                // R26-19: Keep all surviving candidates in CRDT state (Top-4 applied at candidate query!)
                if !list.is_empty() {
                    e.phrases.insert(py, list);
                }
            }
        };

        let prune_dependents = |e: &mut crate::evolution::UserEvolutionData,
                                f: &HashMap<String, u32>,
                                b: &HashMap<String, u32>| {
            e.word_updated_ms.retain(|k, _| f.contains_key(k));
            e.bigram_updated_ms.retain(|k, _| b.contains_key(k));
            e.bigram_prev_ts_ms.retain(|k, _| b.contains_key(k));
            // R20-06 + R21-11 + R24-04 + R25-09: Prune orphan `word_days`, `app_words`, and
            // `app_word_updated_ms` strictly against surviving `f` (preserving legacy day-only `word_days`!).
            e.word_days.retain(|w, _| f.contains_key(w));
            e.app_words.retain(|_, ws| {
                ws.retain(|w, _| f.contains_key(w));
                !ws.is_empty()
            });
            let apps_ref = &e.app_words;
            e.app_word_updated_ms.retain(|app, ws| {
                let Some(live_ws) = apps_ref.get(app) else {
                    return false;
                };
                ws.retain(|w, _| live_ws.contains_key(w));
                !ws.is_empty()
            });
            rebuild_phrases_from_raw(&raw_surviving_phrases, e);
        };

        let build_protected_wd = |f: &HashMap<String, u32>,
                                  e: &crate::evolution::UserEvolutionData|
         -> HashSet<String> {
            // R19-04: Protect EVERY surviving word's `word_days` whenever `word_days[w]` is strictly newer
            // than `word_updated_ms[w] / 86_400_000` (whether `word_updated_ms` is 0 or an older day!), so
            // 512 KiB trimming can NEVER strip a tombstone-shielding `word_days` entry and break idempotency!
            f.keys()
                .filter(|w| {
                    let ms_day = (e.word_updated_ms.get(*w).copied().unwrap_or(0).max(0)
                        / 86_400_000) as u32;
                    e.word_days.get(*w).copied().is_some_and(|wd| wd > ms_day)
                })
                .cloned()
                .collect()
        };

        for _fp_iter in 0..16 {
            let _ = Self::bound_user_freq_and_bigrams(&mut out_f, &mut out_b)
                .map_err(|e| format!("裁剪同步词频/二元组数据失败: {e}"))?;
            out_e.cleared_at_ms = eff_clear;
            out_e.apply_tombstones_to_maps(&mut out_f, &mut out_b);
            prune_dependents(&mut out_e, &out_f, &out_b);
            out_e.bound_limits();

            let mut protected_wd = build_protected_wd(&out_f, &out_e);
            let mut evo_bytes_opt = out_e
                .try_bound_json_preserving_timestamps_ex(&protected_wd)
                .map_err(|e| format!("裁剪自进化数据失败: {e}"))?;
            // R19-05: Monotonic shrink until 512 KiB budget fits OR both maps reach 0 (always <= 32 steps!).
            while evo_bytes_opt.is_none() && (!out_f.is_empty() || !out_b.is_empty()) {
                if !out_f.is_empty() {
                    let target = ((out_f.len() * 3) / 4).min(out_f.len().saturating_sub(1));
                    let mut pairs: Vec<(String, u32)> = out_f.drain().collect();
                    pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                    pairs.truncate(target);
                    out_f = pairs.into_iter().collect();
                }
                if !out_b.is_empty() {
                    let target = ((out_b.len() * 3) / 4).min(out_b.len().saturating_sub(1));
                    let mut pairs: Vec<(String, u32)> = out_b.drain().collect();
                    pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                    pairs.truncate(target);
                    out_b = pairs.into_iter().collect();
                }
                out_e.word_days.retain(|w, _| out_f.contains_key(w));
                prune_dependents(&mut out_e, &out_f, &out_b);
                protected_wd = build_protected_wd(&out_f, &out_e);
                evo_bytes_opt = out_e
                    .try_bound_json_preserving_timestamps_ex(&protected_wd)
                    .map_err(|e| format!("裁剪自进化数据失败: {e}"))?;
            }
            let Some(eb) = evo_bytes_opt else {
                return Err(format!(
                    "自进化遗忘墓碑（forgotten_words={}）超过 512 KiB 上限，已中止提交以防丢弃墓碑",
                    out_e.forgotten_words.len()
                ));
            };
            // R20-05 + R26-14: If a backup-restored word whose timestamp was artificially bumped past
            // `local_fg` was evicted by capacity/512 KiB caps, purge its artificially bumped dependent
            // records (`out_b`, `app_words`, `demotions`) so an un-restored forgotten word leaves no orphan!
            if !manual_bumped_words.is_empty() {
                let mut evicted_bumped: HashSet<String> = HashSet::new();
                for w in &manual_bumped_words {
                    let survived_in_freq = out_f.contains_key(w);
                    let survived_in_phrases = out_e
                        .phrases
                        .values()
                        .any(|list| list.iter().any(|p| p.word == *w));
                    if !survived_in_freq && !survived_in_phrases {
                        evicted_bumped.insert(w.clone());
                    }
                }
                if !evicted_bumped.is_empty() {
                    for w in &evicted_bumped {
                        manual_bumped_words.remove(w);
                    }
                    let mut dropped_any = false;
                    let b_before = out_b.len();
                    out_b.retain(|k, _| {
                        let mut it = k.split('\t');
                        let touches = match (it.next(), it.next(), it.next()) {
                            (Some(_ns), Some(prev), Some(next)) => {
                                evicted_bumped.contains(prev) || evicted_bumped.contains(next)
                            }
                            (Some(prev), Some(next), None) => {
                                evicted_bumped.contains(prev) || evicted_bumped.contains(next)
                            }
                            _ => false,
                        };
                        !touches
                    });
                    if out_b.len() != b_before {
                        out_e.bigram_updated_ms.retain(|k, _| out_b.contains_key(k));
                        out_e.bigram_prev_ts_ms.retain(|k, _| out_b.contains_key(k));
                        dropped_any = true;
                    }
                    for ws in out_e.app_words.values_mut() {
                        let before = ws.len();
                        ws.retain(|w, _| !evicted_bumped.contains(w));
                        if ws.len() != before {
                            dropped_any = true;
                        }
                    }
                    out_e.app_words.retain(|_, ws| !ws.is_empty());
                    let apps_ref = &out_e.app_words;
                    out_e.app_word_updated_ms.retain(|app, ws| {
                        let Some(live_ws) = apps_ref.get(app) else {
                            return false;
                        };
                        ws.retain(|w, _| live_ws.contains_key(w));
                        !ws.is_empty()
                    });
                    for list in out_e.demotions.values_mut() {
                        let before = list.len();
                        list.retain(|d| !evicted_bumped.contains(&d.word));
                        if list.len() != before {
                            dropped_any = true;
                        }
                    }
                    out_e.demotions.retain(|_, list| !list.is_empty());
                    if dropped_any {
                        continue;
                    }
                }
            }
            // R19-04: Verify post-trim tombstone idempotency before returning!
            if !out_e.forgotten_words.is_empty() {
                let mut check_f = out_f.clone();
                let mut check_b = out_b.clone();
                let mut check_e = out_e.clone();
                check_e.apply_tombstones_to_maps(&mut check_f, &mut check_b);
                if check_f != out_f || check_b != out_b || check_e != out_e {
                    out_f = check_f;
                    out_b = check_b;
                    out_e = check_e;
                    continue;
                }
            }
            // R20-05: ALWAYS serialize final `(fb, bb)` AFTER tombstone filtering & budget shrink so returned
            // bytes NEVER contain tombstoned words or bigrams!
            let (fb, bb) = Self::bound_user_freq_and_bigrams(&mut out_f, &mut out_b)
                .map_err(|e| format!("序列化最终词频/二元组失败: {e}"))?;
            return Ok((out_f, out_b, out_e, fb, bb, eb));
        }

        Err("三表联合裁剪与墓碑固定点收敛超限，已中止提交".into())
    }

    pub fn reconcile_userdb_triplets_many(
        raw_sides: Vec<(
            HashMap<String, u32>,
            HashMap<String, u32>,
            crate::evolution::UserEvolutionData,
        )>,
        manual_restore_from_idx: Option<usize>,
    ) -> (HashMap<String, u32>, HashMap<String, u32>, crate::evolution::UserEvolutionData) {
        match Self::reconcile_and_prepare_userdb_triplets_many(raw_sides, manual_restore_from_idx) {
            Ok((f, b, e, _, _, _)) => (f, b, e),
            Err(_) => (HashMap::new(), HashMap::new(), crate::evolution::UserEvolutionData::new()),
        }
    }

    pub fn reconcile_userdb_triplets(
        af_raw: HashMap<String, u32>,
        ab_raw: HashMap<String, u32>,
        ae: crate::evolution::UserEvolutionData,
        bf_raw: HashMap<String, u32>,
        bb_raw: HashMap<String, u32>,
        be: crate::evolution::UserEvolutionData,
        is_manual_restore: bool,
    ) -> (HashMap<String, u32>, HashMap<String, u32>, crate::evolution::UserEvolutionData) {
        Self::reconcile_userdb_triplets_many(
            vec![(af_raw, ab_raw, ae), (bf_raw, bb_raw, be)],
            if is_manual_restore { Some(1) } else { None },
        )
    }

    /// R16-19 + R17-02..05 + R18-15: Reconcile legacy server-sync `user_freq` snapshot strictly INSIDE
    /// `with_settings_lock`, pruning dependent `evolution` timestamps/metadata on capacity eviction and returning
    /// ALL 3 reconciled tables + serialized bytes + per-file change flags for transactional persistence!
    pub fn reconcile_legacy_sync_user_freq_in_lock(
        &mut self,
        data_dir: &Path,
        profile_dir: &Path,
        preflight_cleared_ms: i64,
        remote_b64: &str,
        remote_ts_ms: i64,
    ) -> Result<
        (
            HashMap<String, u32>,
            HashMap<String, u32>,
            crate::evolution::UserEvolutionData,
            i64,
            Vec<u8>,
            Vec<u8>,
            Vec<u8>,
            bool,
            bool,
            bool,
        ),
        String,
    > {
        crate::recover_e2ee_tx_journal_in_lock(data_dir)?;
        self.drain_and_flush_userdb_for_tx()
            .map_err(|e| format!("提交前同步本地增量词库失败: {e}"))?;

        let (raw_df, raw_db, raw_de, disk_mtime, _disk_fp) =
            Self::load_userdb_triplet_strict_raw(profile_dir)
                .map_err(|e| format!("读取本地最新词库失败: {e}"))?;
        let (_, _, disk_evo) =
            Self::try_sanitize_standalone_disk_triplet(raw_df.clone(), raw_db.clone(), raw_de.clone())?;
        if disk_evo.cleared_at_ms > preflight_cleared_ms {
            return Err("CANCELLED:同步期间本地词库已被清空，已取消旧词频提交".into());
        }

        use base64::Engine as _;
        let raw = base64::engine::general_purpose::STANDARD
            .decode(remote_b64.trim())
            .map_err(|e| format!("解码同步词频失败: {e}"))?;
        if raw.len() as u64 > MAX_USER_FREQ_FILE_BYTES {
            return Err("同步词频体积超过 512 KiB 上限".into());
        }
        let raw_str = std::str::from_utf8(&raw)
            .map_err(|e| format!("解析同步词频 UTF-8 失败: {e}"))?;
        crate::evolution::validate_json_root_object_no_dup_keys(raw_str)
            .map_err(|e| format!("同步词频 JSON 结构非法或存在重复键: {e}"))?;
        let remote: HashMap<String, u32> =
            serde_json::from_str(raw_str).map_err(|e| format!("解析同步词频 JSON 失败: {e}"))?;

        // R20-07: Pass remote legacy `user_freq` as an INDEPENDENT untimestamped second side into
        // `reconcile_and_prepare_userdb_triplets_many` so remote words NEVER borrow local orphan timestamps
        // or `word_days` across `cleared_at_ms` or `forgotten_words`!
        let allow_remote_merge = disk_evo.cleared_at_ms <= 0;
        let sides = if allow_remote_merge {
            vec![
                (raw_df.clone(), raw_db.clone(), raw_de.clone()),
                (remote, HashMap::new(), crate::evolution::UserEvolutionData::new()),
            ]
        } else {
            vec![(raw_df.clone(), raw_db.clone(), raw_de.clone())]
        };
        let (final_f, final_b, final_e, f_bytes, b_bytes, e_bytes) =
            Self::reconcile_and_prepare_userdb_triplets_many(sides, None)?;
        // R19-12: Compare final reconciled tables against RAW on-disk files so cleaning any
        // on-disk orphan timestamp or unnormalized entry marks `*_changed = true` and persists!
        let f_changed = final_f != raw_df;
        let b_changed = final_b != raw_db;
        let e_changed = final_e != raw_de;
        let next_ts = disk_mtime.max(final_e.cleared_at_ms).max(if allow_remote_merge {
            remote_ts_ms.clamp(0, crate::evolution::MAX_VALID_EPOCH_MS)
        } else {
            0
        });
        Ok((
            final_f, final_b, final_e, next_ts, f_bytes, b_bytes, e_bytes, f_changed, b_changed,
            e_changed,
        ))
    }

    /// R2-21: Strictly verify that all 3 persisted userdb JSON files are either NotFound or valid <= 512 KiB JSON
    /// so E2EE sync NEVER overwrites a corrupted file on disk using lenient empty in-memory maps!
    pub fn verify_userdb_files_strict(&self) -> Result<(), String> {
        let check_map = |path: &Path, label: &str| -> Result<(), String> {
            match std::fs::metadata(path) {
                Ok(meta) => {
                    if meta.len() > MAX_USER_FREQ_FILE_BYTES {
                        return Err(format!("{label} 超过 512 KiB 上限，已中止同步以保护原文件"));
                    }
                    let raw = std::fs::read_to_string(path)
                        .map_err(|e| format!("读取 {label} 失败: {e}"))?;
                    crate::evolution::validate_json_root_object_no_dup_keys(&raw)
                        .map_err(|e| format!("{label} 格式异常或存在重复键，已中止同步以保护原文件: {e}"))?;
                    let _: HashMap<String, u32> = serde_json::from_str(&raw)
                        .map_err(|e| format!("{label} 格式损坏，已中止同步以保护原文件: {e}"))?;
                    Ok(())
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(format!("访问 {label} 失败: {e}")),
            }
        };
        check_map(&self.user_freq_path, "builtin_user_freq.json")?;
        check_map(&self.user_bigrams_path, "builtin_user_bigrams.json")?;
        crate::evolution::UserEvolutionData::load_strict(&self.evolution_path)
            .map_err(|e| format!("builtin_user_evolution.json 校验失败，已中止同步以保护原文件: {e}"))?;
        Ok(())
    }

    /// PERF01: Enforce entry caps (4000 freq / 1500 bigrams) AND 512 KiB serialized JSON byte cap
    /// deterministically before encrypting or writing to disk so persisted files NEVER exceed loader limits.
    pub fn bound_user_freq_and_bigrams(
        user_freq: &mut HashMap<String, u32>,
        user_bigrams: &mut HashMap<String, u32>,
    ) -> std::io::Result<(Vec<u8>, Vec<u8>)> {
        let to_io = |e: serde_json::Error| std::io::Error::new(std::io::ErrorKind::InvalidData, e);
        // R13-04: Enforce `is_valid_learnable_key` (rejecting ALL control characters including `\u{0001}`!)
        // alongside `!is_sensitive_forget_input` across every user_freq sanitization & bounding entry point!
        user_freq.retain(|k, v| {
            crate::evolution::is_valid_learnable_key(k)
                && *v > 0
                && !crate::evolution::is_sensitive_forget_input(k)
        });
        for v in user_freq.values_mut() {
            if *v > 50_000 {
                *v = 50_000;
            }
        }
        if user_freq.len() > MAX_USER_FREQ_ENTRIES {
            let mut pairs: Vec<(String, u32)> = user_freq.drain().collect();
            pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            pairs.truncate(MAX_USER_FREQ_ENTRIES);
            *user_freq = pairs.into_iter().collect();
        }

        *user_bigrams = Self::normalize_user_bigrams_map(std::mem::take(user_bigrams));
        for v in user_bigrams.values_mut() {
            if *v > 50_000 {
                *v = 50_000;
            }
        }
        if user_bigrams.len() > MAX_USER_BIGRAM_ENTRIES {
            let mut pairs: Vec<(String, u32)> = user_bigrams.drain().collect();
            pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            pairs.truncate(MAX_USER_BIGRAM_ENTRIES);
            *user_bigrams = pairs.into_iter().collect();
        }

        // R11-11: Always serialize via sorted `BTreeMap` so identical userdb maps produce 100% deterministic
        // byte sequences across invocations (preventing false byte-diff writes in Swift/iOS sync!).
        let to_deterministic_json = |map: &HashMap<String, u32>| -> std::io::Result<Vec<u8>> {
            let ordered: std::collections::BTreeMap<&str, u32> =
                map.iter().map(|(k, &v)| (k.as_str(), v)).collect();
            serde_json::to_vec(&ordered).map_err(to_io)
        };

        let limit = MAX_USER_FREQ_FILE_BYTES as usize;
        let mut freq_bytes = to_deterministic_json(user_freq)?;
        for _ in 0..16 {
            if freq_bytes.len() <= limit || user_freq.is_empty() {
                break;
            }
            let target = ((user_freq.len() * 3) / 4).min(user_freq.len().saturating_sub(1));
            let mut pairs: Vec<(String, u32)> = user_freq.drain().collect();
            pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            pairs.truncate(target);
            *user_freq = pairs.into_iter().collect();
            freq_bytes = to_deterministic_json(user_freq)?;
        }
        if freq_bytes.len() > limit {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("user_freq JSON ({} B) exceeds {} B limit", freq_bytes.len(), limit),
            ));
        }

        let mut bg_bytes = to_deterministic_json(user_bigrams)?;
        for _ in 0..16 {
            if bg_bytes.len() <= limit || user_bigrams.is_empty() {
                break;
            }
            let target = ((user_bigrams.len() * 3) / 4).min(user_bigrams.len().saturating_sub(1));
            let mut pairs: Vec<(String, u32)> = user_bigrams.drain().collect();
            pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            pairs.truncate(target);
            *user_bigrams = pairs.into_iter().collect();
            bg_bytes = to_deterministic_json(user_bigrams)?;
        }
        if bg_bytes.len() > limit {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("user_bigrams JSON ({} B) exceeds {} B limit", bg_bytes.len(), limit),
            ));
        }
        Ok((freq_bytes, bg_bytes))
    }

    /// SYNC05 + PERF01 + R17-08: Prepare sanitized, jointly-bounded 3-table userdb maps and serialized
    /// payloads WITHOUT mutating `self` — NEVER dropping timestamps of surviving `freq`/`bigrams` entries!
    /// If `evolution` still exceeds 512 KiB after clearing non-timestamp tables, jointly shrinks lowest-count
    /// `freq`/`bigrams` alongside their timestamps so 100% of serialized counts retain their timestamps on reload!
    pub fn prepare_e2ee_userdb_commit(
        freq: HashMap<String, u32>,
        bigrams: HashMap<String, u32>,
        evo: crate::evolution::UserEvolutionData,
    ) -> Result<
        (
            HashMap<String, u32>,
            HashMap<String, u32>,
            crate::evolution::UserEvolutionData,
            Vec<u8>,
            Vec<u8>,
            Vec<u8>,
        ),
        String,
    > {
        Self::reconcile_and_prepare_userdb_triplets_many(vec![(freq, bigrams, evo)], None)
    }

    /// SYNC05 + R3-10: Commit already-persisted userdb state into in-memory engine tables.
    /// When remote clear watermark advances, ALSO reset volatile learning/context session state so
    /// pre-clear committed words cannot form new post-clear bigrams!
    /// R5-12 + R6-18: If any newly received tombstone forgets `last_committed_word`, `prev_commit_word`,
    /// `partial_text`, `last_commit_trace`, `pending_retype`, or a word appearing in `recent_context` /
    /// `editor_context`, clear ALL active learning context & volatile evolution state so the next commit
    /// can NEVER synthesize a phrase or bigram containing a remotely forgotten word!
    /// R5-12 + R6-18 + R26-25: Compare full `(forgotten_words, forgotten_at_ms)` via `tombstone_order_key`
    /// so a same-day second forget with a newer `forgotten_at_ms` ALWAYS resets volatile context!
    fn clear_learning_context_if_forgotten(
        &mut self,
        prev_forgotten: &std::collections::BTreeMap<String, u32>,
        prev_forgotten_ms: &std::collections::BTreeMap<String, i64>,
    ) {
        let mut new_or_updated = false;
        let last_simp = to_simplified_lookup_key(&self.last_committed_word);
        let prev_cw_simp = to_simplified_lookup_key(&self.prev_commit_word);
        let partial_simp = to_simplified_lookup_key(&self.partial_text);
        let recent_simp = to_simplified_lookup_key(&self.recent_context);
        let editor_simp = to_simplified_lookup_key(&self.editor_context);
        for (w, &day) in &self.evolution.forgotten_words {
            let new_ms = self
                .evolution
                .forgotten_at_ms
                .get(w)
                .copied()
                .filter(|&ts| ts > 0 && ((ts / 86_400_000) as u32) >= day)
                .unwrap_or(0);
            let old_day = prev_forgotten.get(w).copied().unwrap_or(0);
            let old_ms = if old_day > 0 {
                prev_forgotten_ms
                    .get(w)
                    .copied()
                    .filter(|&ts| ts > 0 && ((ts / 86_400_000) as u32) >= old_day)
                    .unwrap_or(0)
            } else {
                0
            };
            if crate::evolution::tombstone_order_key(day, new_ms)
                <= crate::evolution::tombstone_order_key(old_day, old_ms)
            {
                continue;
            }
            let ws = w.as_str();
            if (!self.last_committed_word.is_empty()
                && (self.last_committed_word == ws || last_simp == ws))
                || (!self.prev_commit_word.is_empty()
                    && (self.prev_commit_word == ws || prev_cw_simp == ws))
                || (!self.partial_text.is_empty()
                    && (self.partial_text.contains(ws) || partial_simp.contains(ws)))
                || self.selected_segments.iter().any(|s| {
                    s.text.contains(ws) || s.out_simp.contains(ws)
                })
                || (!self.recent_context.is_empty()
                    && (self.recent_context.contains(ws) || recent_simp.contains(ws)))
                || (!self.editor_context.is_empty()
                    && (self.editor_context.contains(ws) || editor_simp.contains(ws)))
                || self.last_commit_trace.as_ref().is_some_and(|t| {
                    t.word_simp == ws || to_simplified_lookup_key(&t.word_simp) == ws
                })
                || self.pending_retype.as_ref().is_some_and(|(_, pw, _)| {
                    pw == ws || to_simplified_lookup_key(pw) == ws
                })
            {
                new_or_updated = true;
                break;
            }
        }
        if new_or_updated {
            self.last_committed_word.clear();
            self.last_committed_ms = 0;
            self.recent_context.clear();
            self.editor_context.clear();
            self.last_committed_learnable = false;
            self.reset_volatile_evolution_session();
        }
    }

    fn reset_clean_userdb_tracking(&mut self) {
        self.base_cleared_at_ms = self.evolution.cleared_at_ms;
        self.clear_pending_ops_clean();
        self.dirty_freq = false;
        self.pending_freq_writes = 0;
        self.dirty_bigrams = false;
        self.async_bigrams_pending = false;
        self.async_bigrams_seq = 0;
        self.dirty_evolution = false;
        self.async_evolution_pending = false;
        self.async_evolution_seq = 0;
    }

    pub fn commit_e2ee_userdb_memory(
        &mut self,
        freq: HashMap<String, u32>,
        bigrams: HashMap<String, u32>,
        evo: crate::evolution::UserEvolutionData,
    ) {
        let clear_advanced = evo.cleared_at_ms > self.evolution.cleared_at_ms;
        let prev_forgotten = self.evolution.forgotten_words.clone();
        let prev_forgotten_ms = self.evolution.forgotten_at_ms.clone();
        self.user_freq = freq;
        self.user_bigrams = bigrams;
        self.evolution = evo;
        self.invalidate_cand_cache();
        self.reset_clean_userdb_tracking();
        if clear_advanced {
            self.last_committed_word.clear();
            self.last_committed_ms = 0;
            self.recent_context.clear();
            self.editor_context.clear();
            self.last_committed_learnable = false;
            self.reset_volatile_evolution_session();
        } else {
            self.clear_learning_context_if_forgotten(&prev_forgotten, &prev_forgotten_ms);
        }
    }

    pub(crate) fn drain_async_userdb_flushes_in_lock(&self) -> Result<(), String> {
        drain_async_user_freq_flushes_for_paths(&[
            self.user_freq_path.as_path(),
            self.user_bigrams_path.as_path(),
            self.evolution_path.as_path(),
        ])
        .map_err(|e| format!("排空异步词频刷盘队列失败: {e}"))
    }

    pub(crate) fn refresh_disk_userdb_fp_in_lock(&mut self) {
        let pdir = profile_dir_for_userdb_path(&self.user_freq_path);
        let fp = compute_userdb_disk_fingerprint_for_dir(&pdir).ok();
        let mut state = user_freq_disk_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let seq = USER_FREQ_FLUSH_GEN.fetch_add(1, Ordering::AcqRel) + 1;
        drop_and_record_async_batches(&mut state, &pdir, seq, Some(self.engine_id));
        state.barrier_gen.insert(self.user_freq_path.clone(), seq);
        state.barrier_gen.insert(self.user_bigrams_path.clone(), seq);
        state.barrier_gen.insert(self.evolution_path.clone(), seq);
        state.persisted_gen.remove(&self.user_freq_path);
        state.persisted_gen.remove(&self.user_bigrams_path);
        state.persisted_gen.remove(&self.evolution_path);
        state.persisted_profile_fp.remove(&pdir);
        state.cas_conflict_engine.remove(&(pdir, self.engine_id));
        drop(state);
        self.last_disk_userdb_fp = fp;
        self.async_batch_seq = 0;
    }

    /// SYNC05 + R6-13 + R6-14 + R28-07 + R29-08 + R29-10 + R30-09 + R30-10: Public `apply_e2ee_merged_user_data`
    /// acquires `settings.lock`, verifies live `profile_marker` & absence of `profile_switch.journal`,
    /// recovers any journal, drains queued async flushes FIRST, reads live raw disk userdb, folds ANY
    /// un-flushed local dirty memory (with tombstone/clear-filtered pending_ops replay!) together with
    /// `(live_disk, incoming)`, and commits journaled!
    pub fn apply_e2ee_merged_user_data(
        &mut self,
        freq: HashMap<String, u32>,
        bigrams: HashMap<String, u32>,
        evo: crate::evolution::UserEvolutionData,
    ) -> Result<(usize, usize), String> {
        let j_dir = self.journal_data_dir();
        crate::settings::with_settings_lock(&j_dir, || {
            if has_profile_switch_journal_for_dir(&j_dir) {
                return Err("检测到未完成的账号配置切换事务，已中止旧词库同步写入".into());
            }
            let live_marker = crate::read_active_profile_marker(&j_dir)?;
            if live_marker != self.profile_marker {
                return Err("磁盘账号配置标记已切换，已中止旧词库同步写入".into());
            }
            crate::recover_e2ee_tx_journal_in_lock(&j_dir)?;
            let pdir = profile_dir_for_userdb_path(&self.user_freq_path);
            // R30-10 + R31-14: Drain queued async batches BEFORE reading disk, reconcile `(live_disk,
            // incoming, local_dirty)`, then re-drain & verify disk fingerprint BEFORE journaled commit
            // (re-merging cleanly if another in-process engine landed a batch during reconciliation!).
            for _attempt in 0..8 {
                drain_async_user_freq_flushes_for_paths(&[
                    self.user_freq_path.as_path(),
                    self.user_bigrams_path.as_path(),
                    self.evolution_path.as_path(),
                ])
                .map_err(|e| format!("合并前排空异步词频刷盘队列失败: {e}"))?;
                let (raw_df, raw_db, raw_de, fp_before) = self
                    .read_userdb_triplet_strict_raw_in_lock()
                    .map_err(|e| format!("合并前读取最新磁盘词库失败: {e}"))?;
                let mut sides = vec![
                    (raw_df.clone(), raw_db.clone(), raw_de.clone()),
                    (freq.clone(), bigrams.clone(), evo.clone()),
                ];
                if self.dirty_freq
                    || self.dirty_bigrams
                    || self.dirty_evolution
                    || !self.pending_ops.is_empty()
                {
                    let eff_clear = raw_de
                        .cleared_at_ms
                        .max(evo.cleared_at_ms)
                        .max(self.evolution.cleared_at_ms);
                    let mut ext_fg: std::collections::BTreeMap<String, u32> =
                        std::collections::BTreeMap::new();
                    let mut ext_fg_ms: std::collections::BTreeMap<String, i64> =
                        std::collections::BTreeMap::new();
                    let mut ext_dclr: std::collections::BTreeMap<
                        String,
                        std::collections::BTreeMap<String, i64>,
                    > = std::collections::BTreeMap::new();
                    for ext_e in [&raw_de, &evo] {
                        for (w, &d) in &ext_e.forgotten_words {
                            let ms_opt = ext_e.forgotten_at_ms.get(w).copied();
                            crate::evolution::merge_tombstone_entry(
                                &mut ext_fg,
                                &mut ext_fg_ms,
                                w,
                                d,
                                ms_opt,
                            );
                        }
                        for (py, words) in &ext_e.demotion_cleared_ms {
                            let dst = ext_dclr.entry(py.clone()).or_default();
                            for (w, &ts) in words {
                                let slot = dst.entry(w.clone()).or_insert(0);
                                if ts > *slot {
                                    *slot = ts;
                                }
                            }
                        }
                    }
                    self.collect_mem_reconcile_sides(
                        eff_clear,
                        &ext_fg,
                        &ext_fg_ms,
                        &ext_dclr,
                        &mut sides,
                    );
                }
                let (mf, mb, me, freq_bytes, bg_bytes, evo_bytes) =
                    Self::reconcile_and_prepare_userdb_triplets_many(sides, None)?;
                drain_async_user_freq_flushes_for_paths(&[
                    self.user_freq_path.as_path(),
                    self.user_bigrams_path.as_path(),
                    self.evolution_path.as_path(),
                ])
                .map_err(|e| format!("提交前复检排空异步词频刷盘队列失败: {e}"))?;
                let fp_after = compute_userdb_disk_fingerprint_for_dir(&pdir)
                    .map_err(|e| format!("提交前校验磁盘词库指纹失败: {e}"))?;
                if fp_after != fp_before {
                    continue;
                }
                return self.commit_prepared_userdb_journaled_in_lock(
                    mf, mb, me, freq_bytes, bg_bytes, evo_bytes,
                );
            }
            Err("并发异步刷盘持续修改磁盘词库，多次重合仍未收敛，请稍后重试".into())
        })
    }

    pub(crate) fn apply_e2ee_merged_user_data_in_lock(
        &mut self,
        freq: HashMap<String, u32>,
        bigrams: HashMap<String, u32>,
        evo: crate::evolution::UserEvolutionData,
    ) -> Result<(usize, usize), String> {
        let j_dir = self.journal_data_dir();
        crate::recover_e2ee_tx_journal_in_lock(&j_dir)?;
        let (next_freq, next_bg, next_evo, freq_bytes, bg_bytes, evo_bytes) =
            Self::prepare_e2ee_userdb_commit(freq, bigrams, evo)?;
        self.commit_prepared_userdb_journaled_in_lock(
            next_freq, next_bg, next_evo, freq_bytes, bg_bytes, evo_bytes,
        )
    }

    fn commit_prepared_userdb_journaled_in_lock(
        &mut self,
        next_freq: HashMap<String, u32>,
        next_bg: HashMap<String, u32>,
        next_evo: crate::evolution::UserEvolutionData,
        freq_bytes: Vec<u8>,
        bg_bytes: Vec<u8>,
        evo_bytes: Vec<u8>,
    ) -> Result<(usize, usize), String> {
        let j_dir = self.journal_data_dir();
        let read_opt = |p: &Path| -> Result<Option<Vec<u8>>, String> {
            match std::fs::read(p) {
                Ok(b) => Ok(Some(b)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(format!("备份读取 {} 失败: {e}", p.display())),
            }
        };

        let bak_freq = read_opt(&self.user_freq_path)?;
        let bak_bg = read_opt(&self.user_bigrams_path)?;
        let bak_evo = read_opt(&self.evolution_path)?;

        let tx_id = format!(
            "userdb-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        );
        let journal = crate::E2eeTxJournal {
            tx_id: tx_id.clone(),
            committed: false,
            entries: vec![
                crate::E2eeTxJournalEntry {
                    path: self.user_freq_path.clone(),
                    orig_bytes: bak_freq,
                    is_userdb: true,
                },
                crate::E2eeTxJournalEntry {
                    path: self.user_bigrams_path.clone(),
                    orig_bytes: bak_bg,
                    is_userdb: true,
                },
                crate::E2eeTxJournalEntry {
                    path: self.evolution_path.clone(),
                    orig_bytes: bak_evo,
                    is_userdb: true,
                },
            ],
        };
        let journal_path = j_dir.join(".xy_e2ee_tx.journal");
        let journal_bytes = serde_json::to_vec(&journal)
            .map_err(|e| format!("序列化词库事务日志失败: {e}"))?;
        crate::settings::atomic_write_bytes(&journal_path, &journal_bytes)
            .map_err(|e| format!("写入词库事务日志失败: {e}"))?;

        let write_res: Result<(), String> = (|| {
            write_user_freq_atomic_serialized(&self.user_freq_path, &freq_bytes)
                .map_err(|e| format!("写入词频文件失败: {e}"))?;
            write_user_freq_atomic_serialized(&self.user_bigrams_path, &bg_bytes)
                .map_err(|e| format!("写入二元组文件失败: {e}"))?;
            write_user_freq_atomic_serialized(&self.evolution_path, &evo_bytes)
                .map_err(|e| format!("写入自进化文件失败: {e}"))?;
            let committed_journal = crate::E2eeTxJournal {
                tx_id,
                committed: true,
                entries: Vec::new(),
            };
            let committed_bytes = serde_json::to_vec(&committed_journal)
                .map_err(|e| format!("序列化词库提交标记失败: {e}"))?;
            crate::settings::atomic_write_bytes(&journal_path, &committed_bytes)
                .map_err(|e| format!("写入词库提交标记失败: {e}"))?;
            Ok(())
        })();

        if let Err(err) = write_res {
            let rb = crate::recover_e2ee_tx_journal_in_lock(&j_dir);
            // R7-15: Rollback writes advance disk sequence numbers; always invalidate cached async
            // flush seqs and re-enqueue dirty live memory so final `flush_user_freq()` never skips it!
            self.mark_userdb_dirty_after_rollback();
            if rb.is_ok() && (self.dirty_freq || self.dirty_bigrams || self.dirty_evolution) {
                self.enqueue_async_flush_now(true);
            }
            return match rb {
                Ok(()) => Err(format!("事务写入同步词频/进化数据失败: {err}（已完整回滚并校验恢复）")),
                Err(rb_err) => Err(format!("事务写入同步词频/进化数据失败: {err}；且{rb_err}")),
            };
        }

        let _ = std::fs::remove_file(&journal_path);
        let res = (next_freq.len(), next_bg.len());
        self.commit_e2ee_userdb_memory(next_freq, next_bg, next_evo);
        self.refresh_disk_userdb_fingerprint();
        Ok(res)
    }

    /// Track idle Backspace presses right after a commit so erasing a mistyped commit and retyping
    /// the same pinyin automatically demotes the wrong homophone and promotes the corrected word!
    pub fn record_idle_backspace(&mut self) {
        if self.ephemeral_no_learn || !self.raw_buffer.is_empty() {
            return;
        }
        // R26-26: Interactive 15s undo window uses unclamped wall clock (immune to future `cleared_at_ms`!).
        let wall_ms = chrono::Utc::now().timestamp_millis();
        if let Some(ref mut trace) = self.last_commit_trace {
            if wall_ms.saturating_sub(trace.at_wall_ms) <= 15_000 {
                trace.backspaces_seen = trace.backspaces_seen.saturating_add(1);
                if trace.backspaces_seen >= trace.char_len {
                    self.pending_retype = Some((
                        trace.full_py.clone(),
                        trace.word_simp.clone(),
                        wall_ms,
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
        let _ = self.record_learned_phrase(&py_key, &simp, 2, day);
    }

    /// MIG02 + D13 + R19-18: Strictly validate existing on-disk user_freq, user_bigrams, and user_evolution files before flushing
    /// so migration NEVER overwrites a corrupt source file with an empty fallback map!
    pub fn validate_current_user_files_strict(&self) -> std::io::Result<()> {
        for p in [&self.user_freq_path, &self.user_bigrams_path] {
            match std::fs::read_to_string(p) {
                Ok(raw) => {
                    crate::evolution::validate_json_root_object_no_dup_keys(&raw)?;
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

    /// MIG03 + MIG12 + D13 + R16-13 + R19-06: Commit strictly-validated profile maps directly using unified
    /// standalone triplet watermark/tombstone sanitization!
    pub fn commit_switched_profile_maps(
        &mut self,
        profile_dir: &Path,
        user_freq: HashMap<String, u32>,
        user_bigrams: HashMap<String, u32>,
        evolution: crate::evolution::UserEvolutionData,
    ) {
        let updated_at_ms = std::fs::metadata(profile_dir.join("builtin_user_freq.json"))
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let (clean_f, clean_b, clean_e, fp) =
            match Self::try_sanitize_standalone_disk_triplet(user_freq, user_bigrams, evolution) {
                Ok((f, b, e)) => (f, b, e, compute_userdb_disk_fingerprint_for_dir(profile_dir).ok()),
                Err(_) => (
                    HashMap::new(),
                    HashMap::new(),
                    crate::evolution::UserEvolutionData::new(),
                    None,
                ),
            };
        self.install_loaded_profile_dir(profile_dir, clean_f, clean_b, clean_e, updated_at_ms, fp);
    }

    /// PRIV01 / MIG02 + R8-12: Switch active personal word-frequency profile directory cleanly on login/logout/account switch.
    pub fn switch_user_freq_dir(&mut self, profile_dir: &Path) -> std::io::Result<()> {
        let target = profile_dir.join("builtin_user_freq.json");
        if target == self.user_freq_path {
            return Ok(());
        }
        self.flush_user_freq()?;
        self.switch_user_freq_dir_after_flush(profile_dir)
    }

    /// R8-12: Variant for callers ALREADY holding `with_settings_lock`!
    pub fn switch_user_freq_dir_in_lock(&mut self, profile_dir: &Path) -> std::io::Result<()> {
        let target = profile_dir.join("builtin_user_freq.json");
        if target == self.user_freq_path {
            return Ok(());
        }
        self.flush_user_freq_in_lock()?;
        self.switch_user_freq_dir_after_flush(profile_dir)
    }

    /// R18-19: Install an already-loaded (inside `with_settings_lock`) profile triplet + exact disk fingerprint!
    pub(crate) fn install_loaded_profile_dir(
        &mut self,
        profile_dir: &Path,
        user_freq: HashMap<String, u32>,
        user_bigrams: HashMap<String, u32>,
        evolution: crate::evolution::UserEvolutionData,
        updated_at_ms: i64,
        fp: Option<[u8; 32]>,
    ) {
        self.user_freq = user_freq;
        self.user_freq_path = profile_dir.join("builtin_user_freq.json");
        self.user_freq_updated_at_ms = updated_at_ms;
        self.user_bigrams = user_bigrams;
        self.user_bigrams_path = profile_dir.join("builtin_user_bigrams.json");
        self.evolution = evolution;
        self.evolution_path = profile_dir.join("builtin_user_evolution.json");
        self.invalidate_cand_cache();
        let j_dir = self.journal_data_dir();
        self.profile_marker = crate::read_active_profile_marker(&j_dir).unwrap_or_default();
        self.reset_clean_userdb_tracking();
        self.last_disk_userdb_fp = fp;
        self.async_batch_seq = 0;
        self.reset_volatile_evolution_session();
        self.last_committed_word.clear();
        self.last_committed_ms = 0;
        self.recent_context.clear();
        self.editor_context.clear();
        self.last_committed_learnable = false;
    }

    pub(crate) fn switch_user_freq_dir_after_flush(&mut self, profile_dir: &Path) -> std::io::Result<()> {
        let (user_freq, user_bigrams, evolution, updated_at_ms, fp) =
            Self::load_userdb_triplet_lenient(profile_dir);
        self.install_loaded_profile_dir(profile_dir, user_freq, user_bigrams, evolution, updated_at_ms, fp);
        Ok(())
    }

    /// Pillar 3: Fast (< 0.05ms) schema-aware next-key probability vector `[f32; 26]` for `a`..`z`,
    /// normalized into `[0.05, 1.0]` so mobile keyboards can invisibly adapt touch Voronoi hitboxes
    /// without shifting visual keycaps or blocking explicit centered taps on any key.
    pub fn next_key_weights(&self, settings: &XingYuSettings) -> [f32; 26] {
        let mut weights = [0.05f32; 26];
        let lex = lexicon();
        let lm = crate::lm_store::LmStore::global();
        let inp = &settings.input;

        // 1. ASCII / English mode (or active English/URL/email buffer)
        let raw = self.raw_buffer.as_str();
        let raw_low = raw.to_ascii_lowercase();
        // IME03: Raw URLs, emails, paths, and ASCII identifiers MUST keep strictly neutral 0.5 weights!
        if !raw.is_empty()
            && (crate::is_active_url_email_or_ident(&raw_low, self.is_ja_mode)
                || raw.contains('@')
                || raw.contains("://")
                || raw.contains('.')
                || raw.contains('/'))
        {
            return [0.5f32; 26];
        }
        if self.is_ascii_mode
            || (!raw.is_empty() && raw.bytes().next().is_some_and(|b| b.is_ascii_uppercase()))
        {
            if raw_low.is_empty() {
                // D12: Returning neutral weights when empty avoids biasing word-initial taps.
                return [0.5f32; 26];
            }
            // Extract trailing alpha stem
            let stem = raw_low
                .rsplit(|c: char| !c.is_ascii_alphabetic())
                .next()
                .unwrap_or("");
            if !stem.is_empty() {
                if self.is_ascii_mode && self.mobile_en_composing {
                    if let Some(en_store) = crate::en_engine::EnStore::global() {
                        return en_store.next_key_weights(stem);
                    }
                }
                if let Some(store) = lm {
                    let hits = store.lookup_en_prefix(stem, 32);
                    for (disp, _, freq) in hits {
                        if let Some(&next_b) = disp.as_bytes().get(stem.len()) {
                            let lb = next_b.to_ascii_lowercase();
                            if lb.is_ascii_lowercase() {
                                let idx = (lb - b'a') as usize;
                                weights[idx] += ((freq.max(1) as f32).ln() + 1.0).max(0.5);
                            }
                        }
                    }
                }
            }
            return Self::normalize_key_weights(weights);
        }

        // 2. Japanese Romaji mode
        if self.is_ja_mode {
            const JA_INIT: [f32; 26] = [
                0.90, 0.40, 0.35, 0.55, 0.60, 0.25, 0.45, 0.70, 0.85, 0.30, 1.00, 0.10, 0.72,
                0.78, 0.82, 0.28, 0.05, 0.58, 0.92, 0.88, 0.70, 0.08, 0.50, 0.12, 0.52, 0.32,
            ];
            let last_b = raw_low.as_bytes().last().copied();
            match last_b {
                None | Some(b'a' | b'e' | b'i' | b'o' | b'u') => return JA_INIT,
                Some(b'n') => {
                    for &c in b"aiueoyn" {
                        weights[(c - b'a') as usize] = 0.95;
                    }
                    for i in 0..26 {
                        weights[i] = weights[i].max(JA_INIT[i] * 0.55);
                    }
                    return Self::normalize_key_weights(weights);
                }
                Some(b'c') => {
                    weights[(b'h' - b'a') as usize] = 1.0;
                    weights[(b'c' - b'a') as usize] = 0.25;
                    return Self::normalize_key_weights(weights);
                }
                Some(b's' | b't') => {
                    for &c in b"aiueohsy" {
                        weights[(c - b'a') as usize] = 0.90;
                    }
                    if let Some(lb) = last_b {
                        weights[(lb - b'a') as usize] = 0.65; // geminate sokuon
                    }
                    return Self::normalize_key_weights(weights);
                }
                Some(b) if b.is_ascii_lowercase() => {
                    for &c in b"aiueoy" {
                        weights[(c - b'a') as usize] = 1.0;
                    }
                    weights[(b - b'a') as usize] = 0.50;
                    return Self::normalize_key_weights(weights);
                }
                _ => return JA_INIT,
            }
        }

        // 3. Chinese Shuangpin (all 8 schemes: xiaohe, ziranma, sogou, ms, abc, ziguang, pyjj, gb)
        if inp.input_mode == "shuangpin" {
            let scheme = inp.shuangpin_scheme.as_str();
            // IME02: Preserve legal `;` final key when supported by the active scheme (e.g. MS/Sogou/Ziguang/PYJJ `ing`),
            // and mirror `decode_shuangpin`'s exact pair-stepping slot rule so `j;` is recognized as a complete syllable!
            let allow_semi = !shuangpin_finals(scheme, ';').is_empty();
            let sp_tail: Vec<char> = raw_low
                .rsplit('\'')
                .next()
                .unwrap_or("")
                .chars()
                .filter(|&c| c.is_ascii_lowercase() || (allow_semi && c == ';'))
                .collect();
            let mut prev_syls: Vec<String> = Vec::new();
            let mut idx = 0usize;
            while idx + 1 < sp_tail.len() {
                let c1 = sp_tail[idx];
                let c2 = sp_tail[idx + 1];
                if let Some(syl) = decode_shuangpin_pair(scheme, c1, c2) {
                    prev_syls.push(syl);
                    idx += 2;
                } else {
                    prev_syls.push(c1.to_string());
                    idx += 1;
                }
            }
            let pending_initial = if idx < sp_tail.len() {
                let last = sp_tail[idx];
                if last.is_ascii_lowercase() {
                    Some(last)
                } else {
                    None
                }
            } else {
                None
            };

            if let Some(k0) = pending_initial {
                // ODD slot: user just typed initial key `k0` -> ONLY valid final keys `k1` are legal!
                let prev_prefix = if !prev_syls.is_empty() && prev_syls.len() <= 3 {
                    Some(prev_syls.join(" "))
                } else {
                    None
                };
                for k1_b in b'a'..=b'z' {
                    let k1 = k1_b as char;
                    if let Some(syl) = decode_shuangpin_pair(scheme, k0, k1) {
                        if lex.valid_syllables.contains(syl.as_str()) {
                            let idx = (k1_b - b'a') as usize;
                            // Base weight from single-syllable frequency
                            let base_f = lex
                                .by_full_py
                                .get(syl.as_str())
                                .and_then(|v| v.first())
                                .map(|&(_, wt)| ((wt.max(1) as f32).ln()).max(1.0))
                                .unwrap_or(1.5);
                            let mut score = base_f;
                            // Phrase-continuation boost if `prev_prefix + syl` forms a real dictionary word!
                            if let Some(ref pp) = prev_prefix {
                                let cand_py = format!("{pp} {syl}");
                                if lex.by_full_py.contains_key(cand_py.as_str())
                                    || lm.is_some_and(|s| {
                                        !s.lookup_py(cand_py.as_str(), (prev_syls.len() + 1) as u8, 1)
                                            .is_empty()
                                    })
                                {
                                    score += 6.5;
                                }
                            }
                            weights[idx] = weights[idx].max(score);
                        }
                    }
                }
                return Self::normalize_key_weights(weights);
            } else {
                // EVEN slot: starting a new Shuangpin syllable -> weight by Mandarin initial frequencies
                // + phrase-continuation next-initial lookup!
                const SP_INIT: [f32; 26] = [
                    0.35, 0.78, 0.50, 0.92, 0.30, 0.58, 0.72, 0.80, 0.88, 0.95, 0.62, 0.84, 0.68,
                    0.65, 0.28, 0.45, 0.70, 0.42, 0.62, 0.76, 0.96, 0.86, 0.82, 0.85, 0.94, 0.74,
                ];
                weights = SP_INIT;
                if !prev_syls.is_empty() && prev_syls.len() <= 3 {
                    let pp = prev_syls.join(" ");
                    if let Some(store) = lm {
                        for init_b in b'a'..=b'z' {
                            let probe = format!("{pp} {}", init_b as char);
                            if !store
                                .lookup_tail_init(&probe, (prev_syls.len() + 1) as u8, 1)
                                .is_empty()
                            {
                                weights[(init_b - b'a') as usize] += 0.55;
                            }
                        }
                    }
                }
                return Self::normalize_key_weights(weights);
            }
        }

        // Extract active pure-lowercase tail after any apostrophe separator for Quanpin
        let clean_tail: String = raw_low
            .rsplit('\'')
            .next()
            .unwrap_or("")
            .chars()
            .filter(|c| c.is_ascii_lowercase())
            .collect();

        // 4. Chinese Quanpin mode: valid syllable continuation + new-syllable initial probability
        const QP_INIT: [f32; 26] = [
            0.30, 0.78, 0.25, 0.92, 0.22, 0.58, 0.74, 0.82, 0.05, 0.95, 0.60, 0.84, 0.68, 0.64,
            0.18, 0.46, 0.70, 0.44, 0.94, 0.76, 0.05, 0.05, 0.82, 0.85, 0.94, 0.96,
        ];
        if clean_tail.is_empty() {
            return QP_INIT;
        }
        let syls = segment_quanpin(&clean_tail);
        let tail = syls.last().map(|s| s.as_str()).unwrap_or("");
        let tail_is_complete = lex.valid_syllables.contains(tail);
        let mut any_cont = false;
        if !tail.is_empty() && tail.len() < 6 {
            let mut probe = String::with_capacity(tail.len() + 1);
            probe.push_str(tail);
            for next_b in b'a'..=b'z' {
                probe.truncate(tail.len());
                probe.push(next_b as char);
                let mut cont_score = 0.0f32;
                for &vs in &lex.valid_syllables {
                    if vs == probe.as_str() {
                        cont_score += 4.5;
                    } else if vs.starts_with(probe.as_str()) {
                        cont_score += 1.2;
                    }
                }
                if cont_score > 0.0 {
                    any_cont = true;
                    weights[(next_b - b'a') as usize] += cont_score.min(12.0);
                }
            }
        }
        // If `tail` is already a complete syllable (e.g. "ni", "wo") or no continuation exists,
        // also allow starting a new syllable!
        if tail_is_complete || !any_cont {
            let init_scale = if any_cont { 3.2 } else { 6.0 };
            for i in 0..26 {
                weights[i] += QP_INIT[i] * init_scale;
            }
        }
        Self::normalize_key_weights(weights)
    }

    #[inline]
    fn normalize_key_weights(mut w: [f32; 26]) -> [f32; 26] {
        let mut max_v = 0.0f32;
        for &v in &w {
            if v > max_v {
                max_v = v;
            }
        }
        if max_v <= 1e-6 {
            return [0.5; 26];
        }
        for v in &mut w {
            *v = (*v / max_v).clamp(0.05, 1.0);
        }
        w
    }

    /// AP02 + IC07E + R16-13 + R31-09: Crate-internal disk triplet replacement (external callers MUST go
    /// through `XingYuCore::builtin_replace_user_freq_from_disk` which locks, verifies identity, and preserves marker!).
    pub(crate) fn replace_user_freq_from_disk(&mut self) {
        let mut flushed = user_freq_disk_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let seq = USER_FREQ_FLUSH_GEN.fetch_add(1, Ordering::AcqRel) + 1;
        let pdir = profile_dir_for_userdb_path(&self.user_freq_path);
        drop_and_record_async_batches(&mut flushed, &pdir, seq, Some(self.engine_id));
        flushed.barrier_gen.insert(self.user_freq_path.clone(), seq);
        flushed.barrier_gen.insert(self.user_bigrams_path.clone(), seq);
        flushed.barrier_gen.insert(self.evolution_path.clone(), seq);
        flushed.persisted_gen.remove(&self.user_freq_path);
        flushed.persisted_gen.remove(&self.user_bigrams_path);
        flushed.persisted_gen.remove(&self.evolution_path);
        flushed.persisted_profile_fp.remove(&pdir);
        flushed.cas_conflict_engine.remove(&(pdir.clone(), self.engine_id));
        let (user_freq, user_bigrams, evolution, updated_at_ms, fp) =
            Self::load_userdb_triplet_lenient(&pdir);
        drop(flushed);
        self.install_loaded_profile_dir(&pdir, user_freq, user_bigrams, evolution, updated_at_ms, fp);
    }

    /// IC07D + IC07E + R16-13 + R30-08: Strictly replace in-memory triplet from disk while preserving
    /// `self.profile_marker` (never silently rebinding a stale handle to another account's marker!).
    pub(crate) fn replace_user_freq_from_disk_strict_preserving_marker(&mut self) -> std::io::Result<()> {
        let keep_marker = self.profile_marker.clone();
        let res = self.replace_user_freq_from_disk_strict();
        self.profile_marker = keep_marker;
        res
    }

    /// IC07D + IC07E + R16-13 + R31-09: Crate-internal strict disk triplet replacement (external callers MUST
    /// go through `XingYuCore::builtin_replace_user_freq_from_disk` so stale handles can never rebind `profile_marker`!).
    pub(crate) fn replace_user_freq_from_disk_strict(&mut self) -> std::io::Result<()> {
        let mut flushed = user_freq_disk_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let pdir = profile_dir_for_userdb_path(&self.user_freq_path);
        let (user_freq, user_bigrams, evolution, updated_at_ms, fp) =
            Self::load_userdb_triplet_strict(&pdir)?;

        let seq = USER_FREQ_FLUSH_GEN.fetch_add(1, Ordering::AcqRel) + 1;
        drop_and_record_async_batches(&mut flushed, &pdir, seq, Some(self.engine_id));
        flushed.barrier_gen.insert(self.user_freq_path.clone(), seq);
        flushed.barrier_gen.insert(self.user_bigrams_path.clone(), seq);
        flushed.barrier_gen.insert(self.evolution_path.clone(), seq);
        flushed.persisted_gen.remove(&self.user_freq_path);
        flushed.persisted_gen.remove(&self.user_bigrams_path);
        flushed.persisted_gen.remove(&self.evolution_path);
        flushed.persisted_profile_fp.remove(&pdir);
        flushed.cas_conflict_engine.remove(&(pdir.clone(), self.engine_id));
        drop(flushed);

        self.install_loaded_profile_dir(&pdir, user_freq, user_bigrams, evolution, updated_at_ms, Some(fp));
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
        let by_full_py = {
            let mut map: HashMap<Box<str>, Box<[(u32, u32)]>> =
                HashMap::with_capacity(by_full_py_tmp.len());
            for (k, mut list) in by_full_py_tmp {
                list.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| word_at(a.0).cmp(word_at(b.0))));
                let mut stripped = Vec::with_capacity(list.len());
                for (wid, wt, eid) in list {
                    survived[eid] = true;
                    stripped.push((wid, wt));
                }
                map.insert(k, stripped.into_boxed_slice());
            }
            map.shrink_to_fit();
            map
        };
        let by_joined = {
            let mut map: HashMap<Box<str>, Box<[(u32, u32)]>> =
                HashMap::with_capacity(by_joined_tmp.len());
            for (k, mut list) in by_joined_tmp {
                list.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| word_at(a.0).cmp(word_at(b.0))));
                let mut stripped = Vec::with_capacity(list.len());
                for (wid, wt, eid) in list {
                    survived[eid] = true;
                    stripped.push((wid, wt));
                }
                map.insert(k, stripped.into_boxed_slice());
            }
            map.shrink_to_fit();
            map
        };
        words_arena.shrink_to_fit();
        word_offsets.shrink_to_fit();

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
        drop(entry_owners);
        drop(cap_evicted);
        drop(survived);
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
        self.invalidate_cand_cache();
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
        self.invalidate_cand_cache();
        Some(std::mem::take(&mut self.extra_dicts))
    }

    /// PERF-MEM: Releases heavy in-memory extra-dict HashMaps when librime is attached and serving Chinese
    /// (preventing ~180 MB of duplicate RAM and page-fault thrashing under high system load), while preserving
    /// `loaded_extra_stats` metadata for UI display and clearing `loaded_extra_sig` so fallback to Builtin reloads cleanly.
    pub fn clear_extra_dicts_maps_keep_stats(&mut self) -> Option<ExtraDictStore> {
        if self.extra_dicts.is_empty() {
            return None;
        }
        self.loaded_extra_sig.clear();
        self.invalidate_cand_cache();
        Some(std::mem::take(&mut self.extra_dicts))
    }

    /// R2-03: Updates extra-dict UI stats while keeping heavy in-memory Builtin HashMaps empty when librime is active.
    pub fn set_extra_dict_stats_only(
        &mut self,
        stats: HashMap<String, (usize, bool)>,
    ) -> Option<ExtraDictStore> {
        self.loaded_extra_stats = stats;
        self.loaded_extra_sig.clear();
        if self.extra_dicts.is_empty() {
            None
        } else {
            self.invalidate_cand_cache();
            Some(std::mem::take(&mut self.extra_dicts))
        }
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
            self.last_committed_ms = 0;
            self.recent_context.clear();
            self.editor_context.clear();
            self.last_committed_learnable = false;
            self.reset_volatile_evolution_session();
        }
        self.ephemeral_no_learn = no_learn;
    }

    pub fn is_composing(&self) -> bool {
        self.accent_mode || !self.raw_buffer.is_empty() || !self.selected_segments.is_empty()
    }

    pub fn selected_prefix_text(&self) -> String {
        if self.selected_segments.is_empty() {
            return String::new();
        }
        let mut out = String::new();
        for seg in &self.selected_segments {
            out.push_str(&seg.text);
        }
        out
    }

    pub fn has_selected_segments(&self) -> bool {
        !self.selected_segments.is_empty()
    }

    pub fn staged_segments_all_learnable(&self) -> bool {
        self.selected_segments.iter().all(|s| s.can_learn_freq)
    }

    fn total_raw_len(&self) -> usize {
        self.selected_segments
            .iter()
            .map(|s| s.consumed_raw.len())
            .sum::<usize>()
            + self.raw_buffer.len()
    }

    fn effective_last_word(&self) -> &str {
        self.selected_segments
            .last()
            .map(|s| s.text.as_str())
            .unwrap_or(self.last_committed_word.as_str())
    }

    #[inline]
    fn bump_typed_after_select(&mut self) {
        if let Some(last) = self.selected_segments.last_mut() {
            last.typed_after = last.typed_after.saturating_add(1);
        }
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
        // R8-18 + R14-01: Strictly enforce single-source-of-truth `is_safe_user_freq_key` & `normalize_bigram_key`!
        let freq = self
            .user_freq
            .iter()
            .filter(|(k, v)| **v > 0 && crate::evolution::is_safe_user_freq_key(k))
            .map(|(k, &v)| (k.clone(), v.min(50_000)))
            .collect();
        let mut bigrams = std::collections::BTreeMap::new();
        for (k, &v) in &self.user_bigrams {
            if v > 0 {
                if let Some(norm) = crate::evolution::normalize_bigram_key(k) {
                    let slot = bigrams.entry(norm).or_insert(0);
                    *slot = (*slot).max(v.min(50_000));
                }
            }
        }
        (freq, bigrams)
    }

    #[cfg(test)]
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
        if freq_added > 0 || bg_added > 0 {
            self.invalidate_cand_cache();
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
            self.last_committed_ms = 0;
            self.recent_context.clear();
            self.editor_context.clear();
            self.last_committed_learnable = false;
            self.reset_volatile_evolution_session();
        }
        if !settings.input.learn_freq || !settings.input.learn_new_word {
            self.last_committed_learnable = false;
            for seg in &mut self.selected_segments {
                seg.can_evolve = false;
                if !settings.input.learn_freq {
                    seg.can_learn_freq = false;
                }
            }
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
                self.last_committed_ms = 0;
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
        // BG07 + B4: If learning settings changed, revoke prior word's bigram learning & staged evolution eligibility immediately.
        if prev.input.learn_freq != next.input.learn_freq
            || prev.input.learn_new_word != next.input.learn_new_word
        {
            self.last_committed_learnable = false;
            if !next.input.learn_freq || !next.input.learn_new_word {
                for seg in &mut self.selected_segments {
                    seg.can_evolve = false;
                    if !next.input.learn_freq {
                        seg.can_learn_freq = false;
                    }
                }
            }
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
        self.last_committed_ms = 0;
        self.recent_context.clear();
        self.editor_context.clear();
        true
    }

    /// Read-only mobile editor context sync (`textBeforeCursor`) for contextual multi-word predictions
    /// (e.g. `三区11号楼二` -> `楼 / 单元 / 号 / 层 / 室 / 会议室`, English `How are ` -> `you / we / they`).
    /// NEVER writes to user_freq/user_bigrams!
    pub fn set_editor_context(&mut self, text_before: &str) -> bool {
        let mut next_ctx = String::new();
        if !self.ephemeral_no_learn && !self.accent_mode && self.is_ascii_mode && self.mobile_en_composing {
            let clean = text_before.trim_end_matches('\u{200B}');
            let low = clean.to_ascii_lowercase();
            let has_secret_or_url = low.contains("://")
                || low.contains("www.")
                || low.contains('@')
                || low.contains("token=")
                || low.contains("password=")
                || low.contains("secret=");
            if !clean.is_empty() && !has_secret_or_url {
                let line = clean.rsplit(['\n', '\r']).next().unwrap_or("");
                let total_chars = line.chars().count();
                next_ctx = if total_chars > 64 {
                    line.chars().skip(total_chars - 64).collect()
                } else {
                    line.to_string()
                };
            }
        } else if !self.ephemeral_no_learn && !self.is_ascii_mode && !self.accent_mode {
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
            self.last_committed_ms = 0;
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

    pub fn set_mobile_en_composing(&mut self, enabled: bool) {
        if self.mobile_en_composing == enabled {
            return;
        }
        self.mobile_en_composing = enabled;
        if !enabled && self.is_ascii_mode {
            self.raw_buffer.clear();
            self.last_en_autocorrect = None;
            self.page_no = 0;
            self.highlighted_index = 0;
        }
    }

    pub fn mobile_en_composing(&self) -> bool {
        self.mobile_en_composing
    }

    #[inline]
    pub fn is_en_composing_active(&self) -> bool {
        self.is_ascii_mode && self.mobile_en_composing && !self.ephemeral_no_learn && !self.accent_mode
    }

    #[inline]
    pub fn is_ja_clause_mode(&self) -> bool {
        self.is_ja_mode && !self.ja_clauses.is_empty()
    }

    #[inline]
    pub fn ja_active_clause_index(&self) -> Option<usize> {
        if self.is_ja_mode && !self.ja_clauses.is_empty() {
            Some(self.ja_active_clause.unwrap_or(0).min(self.ja_clauses.len() - 1))
        } else {
            None
        }
    }

    pub fn ja_active_clause_reading(&self) -> Option<String> {
        if !self.is_ja_mode || self.ja_clauses.is_empty() {
            return None;
        }
        let idx = self.ja_active_clause.unwrap_or(0).min(self.ja_clauses.len() - 1);
        Some(self.ja_clauses[idx].reading.clone())
    }

    pub fn enter_ja_clause_mode(&mut self, settings: &XingYuSettings) -> bool {
        if !self.is_ja_mode || self.is_ascii_mode || self.raw_buffer.is_empty() {
            return false;
        }
        let hira = crate::ja_engine::romaji_to_hiragana_ex(&self.raw_buffer, true);
        if hira.is_empty() {
            return false;
        }
        let emoji_allowed = settings.input.emoji_enabled && !self.emoji_suppressed_for_game;
        let clauses = crate::ja_engine::segment_into_bunsetsu_with_raw(
            &self.raw_buffer,
            &hira,
            &self.user_freq,
            emoji_allowed,
        );
        if clauses.is_empty() {
            return false;
        }
        self.ja_clauses = clauses;
        self.ja_active_clause = Some(0);
        self.page_no = 0;
        self.highlighted_index = 0;
        true
    }

    pub fn exit_ja_clause_mode(&mut self) {
        self.ja_clauses.clear();
        self.ja_active_clause = None;
    }

    /// Apply F6–F10 script conversion directly to the active Bunsetsu clause (Desktop Japanese mode).
    /// JA02: F9/F10 recovers the exact original Romaji slice for the active clause (`kyou` -> `ｋｙｏｕ` / `kyou`)!
    /// JA03: Syncs `page_no` & `highlighted_index` with actual `clause.selected` so UI & Enter commit match 1:1!
    pub fn ja_apply_fkey_to_active_clause(&mut self, keycode: i32, cycle: u8, page_size: usize) -> bool {
        if !self.is_ja_mode || self.ja_clauses.is_empty() {
            return false;
        }
        let page_size = page_size.clamp(5, 9);
        let active = self.ja_active_clause.unwrap_or(0).min(self.ja_clauses.len() - 1);
        let start_ch: usize = self.ja_clauses[..active]
            .iter()
            .map(|c| c.reading.chars().count())
            .sum();
        let clause_len = self.ja_clauses[active].reading.chars().count();
        let fkey_input = if keycode == 0xFFC6 || keycode == 0xFFC7 {
            let rom = crate::ja_engine::romaji_slice_for_hira_range(
                &self.raw_buffer,
                start_ch,
                start_ch + clause_len,
            );
            if !rom.is_empty() {
                rom.to_string()
            } else {
                self.ja_clauses[active].reading.clone()
            }
        } else {
            self.ja_clauses[active].reading.clone()
        };
        let Some((converted, _)) = crate::ja_engine::apply_ja_fkey_convert(&fkey_input, keycode, cycle) else {
            return false;
        };
        let clause = &mut self.ja_clauses[active];
        if let Some(pos) = clause.candidates.iter().position(|c| c == &converted) {
            clause.selected = pos;
        } else {
            clause.candidates.insert(0, converted);
            clause.selected = 0;
        }
        self.page_no = clause.selected / page_size;
        self.highlighted_index = clause.selected % page_size;
        true
    }

    /// Direct Hiragana input for mobile 12-key Kana Flick (`12キー・フリック入力`).
    /// JA06: Returns `false` when buffer is at 64-char capacity so mobile can safely commit & continue without dropping kana!
    pub fn ja_input_kana(&mut self, kana: &str) -> bool {
        if !self.is_ja_mode || self.is_ascii_mode || self.accent_mode || kana.is_empty() {
            return false;
        }
        if !self.ja_clauses.is_empty() {
            self.ja_clauses.clear();
            self.ja_active_clause = None;
        }
        if self.raw_buffer.chars().count() + kana.chars().count() > 64 {
            return false;
        }
        self.raw_buffer.push_str(kana);
        self.page_no = 0;
        self.highlighted_index = 0;
        true
    }

    /// Cycle dakuten / handakuten / small kana (`゛゜小`) on the last Hiragana character of the active buffer.
    pub fn ja_toggle_dakuten(&mut self) -> bool {
        if !self.is_ja_mode || self.is_ascii_mode || self.accent_mode || self.raw_buffer.is_empty() {
            return false;
        }
        if !self.ja_clauses.is_empty() {
            self.ja_clauses.clear();
            self.ja_active_clause = None;
        }
        let hira = crate::ja_engine::romaji_to_hiragana_ex(&self.raw_buffer, false);
        let mut chars: Vec<char> = hira.chars().collect();
        let Some(&last) = chars.last() else {
            return false;
        };
        let Some(next_ch) = crate::ja_engine::toggle_kana_dakuten_small(last) else {
            return false;
        };
        *chars.last_mut().unwrap() = next_ch;
        self.raw_buffer = chars.into_iter().collect();
        self.page_no = 0;
        self.highlighted_index = 0;
        true
    }

    /// Immediate Backspace undo after mobile English Space/punct autocorrect: returns `(chars_to_delete, restored_raw)`
    /// and learns the user's intentional literal so it won't be auto-corrected again!
    pub fn en_undo_autocorrect(&mut self, learn_freq: bool) -> Option<(usize, String)> {
        if !self.is_en_composing_active() || !self.raw_buffer.is_empty() {
            return None;
        }
        let (raw_typed, corrected, sep) = self.last_en_autocorrect.take()?;
        let del_chars = corrected.chars().count() + sep.chars().count();
        if learn_freq && crate::en_engine::is_learnable_en_word(&raw_typed) {
            let _ = self.record_freq_delta(&raw_typed, 2, true);
            self.maybe_enqueue_async_flush();
        }
        Some((del_chars, raw_typed))
    }

    fn extract_en_word_from(src: &str) -> Option<String> {
        let trimmed = src.trim_end();
        if trimmed.is_empty() || matches!(trimmed.as_bytes().last(), Some(b'.' | b'!' | b'?')) {
            return None;
        }
        let tok = trimmed
            .split_whitespace()
            .next_back()?
            .trim_matches(|c: char| !c.is_ascii_alphabetic() && c != '\'');
        if tok.is_empty() {
            None
        } else {
            Some(tok.to_ascii_lowercase())
        }
    }

    /// Read-only context word for predictions (allowed to inspect `editor_context` without learning from it).
    fn extract_prev_en_word(&self) -> Option<String> {
        let src = if !self.editor_context.is_empty() {
            self.editor_context.as_str()
        } else {
            self.last_committed_word.as_str()
        };
        Self::extract_en_word_from(src)
    }

    fn record_en_word_commit(&mut self, word: &str, learn_freq: bool, learn_new_word: bool, freq_delta: u32) {
        if self.ephemeral_no_learn || word.is_empty() {
            return;
        }
        // PR01: NEVER learn personal bigrams from read-only `editor_context`! Use ONLY a confirmed learnable prior commit!
        let prev_en = if self.last_committed_learnable {
            Self::extract_en_word_from(&self.last_committed_word)
        } else {
            None
        };
        let prev_ms = self.last_committed_ms;
        let learnable = crate::en_engine::is_learnable_en_word(word);
        let curr_ms = if learnable && learn_freq {
            self.record_freq_delta(word, freq_delta, true).unwrap_or_else(|| {
                chrono::Utc::now()
                    .timestamp_millis()
                    .max(self.evolution.cleared_at_ms)
                    .clamp(1, crate::evolution::MAX_VALID_EPOCH_MS)
            })
        } else {
            chrono::Utc::now()
                .timestamp_millis()
                .max(self.evolution.cleared_at_ms)
                .clamp(1, crate::evolution::MAX_VALID_EPOCH_MS)
        };
        if learnable && learn_freq && learn_new_word {
            if let Some(prev) = prev_en {
                if crate::en_engine::is_learnable_en_word(&prev) {
                    self.record_bigram(&prev, word, true, true, prev_ms, curr_ms);
                }
            }
        }
        self.last_committed_word = word.to_string();
        self.last_committed_ms = curr_ms;
        self.last_committed_learnable = learnable && learn_freq && learn_new_word;
        self.editor_context.clear();
        if !self.recent_context.is_empty() && !self.recent_context.ends_with(' ') {
            self.recent_context.push(' ');
        }
        self.recent_context.push_str(word);
        self.recent_context.push(' ');
        let total = self.recent_context.chars().count();
        if total > 48 {
            self.recent_context = self.recent_context.chars().skip(total - 48).collect();
        }
        self.maybe_enqueue_async_flush();
    }

    fn commit_ja_clauses(&mut self, settings: &XingYuSettings) -> String {
        let clauses = std::mem::take(&mut self.ja_clauses);
        self.ja_active_clause = None;
        let full: String = clauses.iter().map(|c| c.current_text()).collect();
        for c in &clauses {
            let surf = c.current_text();
            if !surf.is_empty() {
                self.record_external_commit_inner(
                    surf,
                    settings.input.learn_freq,
                    settings.input.learn_new_word,
                    false,
                );
            }
        }
        if clauses.len() > 1 && !full.is_empty() && full.len() <= MAX_USER_FREQ_KEY_BYTES {
            let _ = self.record_freq(&full, settings.input.learn_freq);
        }
        self.maybe_enqueue_async_flush();
        self.raw_buffer.clear();
        self.page_no = 0;
        self.highlighted_index = 0;
        full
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
            self.last_committed_ms = 0;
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
        let had_staged = !self.selected_segments.is_empty();
        self.raw_buffer.clear();
        self.raw_is_t9 = false;
        self.selected_segments.clear();
        if had_staged {
            self.invalidate_cand_cache();
        }
        self.page_no = 0;
        self.highlighted_index = 0;
        self.partial_syls.clear();
        self.partial_text.clear();
        self.ja_clauses.clear();
        self.ja_active_clause = None;
        self.last_en_autocorrect = None;
        self.exit_accent_mode();
    }

    fn record_freq_delta(&mut self, word: &str, delta: u32, learn_freq: bool) -> Option<i64> {
        if !learn_freq || self.ephemeral_no_learn || word.is_empty() || word.len() > MAX_USER_FREQ_KEY_BYTES || delta == 0 {
            return None;
        }
        // A10 + R14-04: Canonicalize Chinese keys via Simplified lookup and strictly verify
        // `is_safe_user_freq_key` (rejecting control chars like `\u{0001}` & sensitive inputs) BEFORE
        // inserting or triggering LRU/min-count eviction!
        let key = if self.is_ja_mode {
            word.to_string()
        } else if self.is_ascii_mode {
            word.to_ascii_lowercase()
        } else {
            to_simplified_lookup_key(word)
        };
        if !crate::evolution::is_safe_user_freq_key(&key) {
            return None;
        }
        // R26-23 + R29-18: Advance strictly past both `cleared_at_ms` AND any existing forget tombstone
        // on `key`, aborting cleanly BEFORE mutating maps if the tombstone is already at `MAX_VALID_EPOCH_MS`!
        let now_ms = self.evolution.try_next_mutation_ts_for_words(&[&key])?;
        let count = self.user_freq.entry(key.clone()).or_insert(0);
        *count = count.saturating_add(delta).min(50_000);
        while self.user_freq.len() > MAX_USER_FREQ_ENTRIES {
            // R17-09 + R19-10: Bounded eviction ALSO cleans up evicted key's timestamps/metadata & pending ops!
            if let Some(min_k) = self
                .user_freq
                .iter()
                .min_by_key(|(_, v)| *v)
                .map(|(k, _)| k.clone())
            {
                self.user_freq.remove(&min_k);
                self.evolution.word_updated_ms.remove(&min_k);
                self.evolution.word_days.remove(&min_k);
                self.evolution.app_words.retain(|_, ws| {
                    ws.remove(&min_k);
                    !ws.is_empty()
                });
                self.evolution.app_word_updated_ms.retain(|_, ws| {
                    ws.remove(&min_k);
                    !ws.is_empty()
                });
                self.pending_ops
                    .retain(|op| !matches!(&op.kind, PendingLearnOpKind::Freq { key: k, .. } if k == &min_k));
            } else {
                break;
            }
        }
        let day = crate::evolution::epoch_day_from_ms(now_ms).max(1);
        // R17-09 + R19-08 + R19-10: Only record metadata & pending op if `key` actually survived eviction!
        if self.user_freq.contains_key(&key) {
            self.evolution.record_word_updated_ms(&key, now_ms);
            let mut app_rec: Option<String> = None;
            if crate::evolution::is_safe_cjk_word(&key) {
                self.evolution.record_word_day(&key, day);
                if !self.is_ja_mode && !self.active_app_key.is_empty() {
                    let app = self.active_app_key.clone();
                    if self.evolution.record_app_word_at(&app, &key, now_ms) {
                        app_rec = Some(app);
                    }
                }
            }
            self.push_pending_op(
                now_ms,
                PendingLearnOpKind::Freq {
                    key: key.clone(),
                    delta,
                    day,
                    app: app_rec,
                },
            );
        }
        self.dirty_evolution = true;
        self.async_evolution_pending = true;
        self.async_evolution_seq = 0;
        self.dirty_freq = true;
        self.user_freq_updated_at_ms = now_ms;
        self.pending_freq_writes = self.pending_freq_writes.saturating_add(1);
        self.invalidate_cand_cache();
        Some(now_ms)
    }

    fn record_freq(&mut self, word: &str, learn_freq: bool) -> Option<i64> {
        self.record_freq_delta(word, 1, learn_freq)
    }

    fn maybe_enqueue_async_flush(&mut self) {
        if self.pending_ops.len() >= 4096 {
            let _ = self.flush_user_freq();
            return;
        }
        self.enqueue_async_flush_now(false);
    }

    /// R6-16 + R17-07 + R17-09 + R17-22 + R19-10: When `force == true`, bypass the 8-commit batch threshold.
    /// Drains confirmed `pending_ops` whenever an async batch receipt completes, refuses blind async writes
    /// when `last_disk_userdb_fp` is `None`, and reconciles synchronously on external CAS conflict!
    fn enqueue_async_flush_now(&mut self, force: bool) {
        #[cfg(not(target_os = "ios"))]
        if force || self.pending_freq_writes >= 8 {
            let pdir = profile_dir_for_userdb_path(&self.user_freq_path);
            let mut needs_sync_reconcile = false;
            let mut confirmed_done_seq: Option<u64> = None;
            if self.async_batch_seq != 0 {
                let mut state = user_freq_disk_lock()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let conflict_key = (pdir.clone(), self.engine_id);
                if let Some(&conflict_seq) = state.cas_conflict_engine.get(&conflict_key) {
                    if conflict_seq <= self.async_batch_seq {
                        state.cas_conflict_engine.remove(&conflict_key);
                        needs_sync_reconcile = true;
                    }
                }
                if !needs_sync_reconcile {
                    if let Some(&(owner, done_seq, new_fp)) = state.persisted_profile_fp.get(&pdir) {
                        if owner == self.engine_id && done_seq <= self.async_batch_seq {
                            self.last_disk_userdb_fp = Some(new_fp);
                            confirmed_done_seq = Some(done_seq);
                        }
                    }
                }
            }
            if let Some(done_seq) = confirmed_done_seq {
                self.drain_confirmed_async_ops(done_seq);
            }
            if needs_sync_reconcile {
                self.async_op_watermarks.clear();
                // R17-07: Prior async batch hit external CAS conflict — reconcile cleanly under settings lock
                // now so subsequent typing batches receive a fresh disk baseline and never stall!
                let _ = self.flush_user_freq();
                return;
            }
            let Some(expected_fp) = self.last_disk_userdb_fp else {
                // R17-22: Corrupt/unverified disk baseline -> NEVER enqueue blind async overwrite!
                return;
            };
            let clr = self.evolution.cleared_at_ms;
            let want_freq = self.dirty_freq || self.pending_freq_writes > 0;
            let want_bg = self.dirty_bigrams && (force || self.async_bigrams_pending);
            let want_evo = self.dirty_evolution && (force || self.async_evolution_pending);
            if !(want_freq || want_bg || want_evo) {
                return;
            }
            // R18-12: ALWAYS route async serialization through unified `prepare_e2ee_userdb_commit` so tombstones
            // (including same-day forgotten words), orphan pruning, and joint 512 KiB budget are strictly enforced!
            let Ok((bf, bb, be, freq_bytes, bg_bytes, evo_bytes)) = Self::prepare_e2ee_userdb_commit(
                self.user_freq.clone(),
                self.user_bigrams.clone(),
                self.evolution.clone(),
            ) else {
                return;
            };
            self.user_freq = bf;
            self.user_bigrams = bb;
            self.evolution = be;
            self.invalidate_cand_cache();
            self.pending_freq_writes = 0;
            let freq_item = Some((self.user_freq_path.clone(), freq_bytes));
            let bg_item = Some((self.user_bigrams_path.clone(), bg_bytes));
            let evo_item = Some((self.evolution_path.clone(), evo_bytes));
            let seq = enqueue_async_profile_flush(
                self.engine_id,
                pdir,
                clr,
                expected_fp,
                self.profile_marker.clone(),
                freq_item,
                bg_item,
                evo_item,
            );
            self.async_op_watermarks
                .push_back((seq, self.pending_ops_next_id));
            if self.async_op_watermarks.len() > 64 {
                self.async_op_watermarks.pop_front();
            }
            self.async_batch_seq = seq;
            self.async_bigrams_seq = seq;
            self.async_bigrams_pending = false;
            self.async_evolution_seq = seq;
            self.async_evolution_pending = false;
        }
        #[cfg(target_os = "ios")]
        {
            let _ = force;
        }
    }

    fn record_bigram(
        &mut self,
        prev: &str,
        next: &str,
        learn_freq: bool,
        learn_new_word: bool,
        prev_ts_ms: i64,
        curr_ts_ms: i64,
    ) {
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
        let lang = if self.is_ja_mode {
            "ja"
        } else if self.is_ascii_mode {
            "en"
        } else {
            "cn"
        };
        let prev_key = if self.is_ja_mode {
            prev.to_string()
        } else if self.is_ascii_mode {
            prev.to_ascii_lowercase()
        } else {
            to_simplified_lookup_key(prev)
        };
        let next_key = if self.is_ja_mode {
            next.to_string()
        } else if self.is_ascii_mode {
            next.to_ascii_lowercase()
        } else {
            to_simplified_lookup_key(next)
        };
        // R29-14 + R29-18: Refuse if either word's forget tombstone is already at MAX_VALID_EPOCH_MS,
        // and bind the bigram's causal origin strictly to the EARLIEST of `(prev_ts_ms, curr_ts_ms)`
        // so a future-dated forget on word 1 can NEVER keep a bigram alive past a clear that kills word 2!
        let Some(bg_now_ms) = self
            .evolution
            .try_next_mutation_ts_for_words(&[&prev_key, &next_key])
        else {
            return;
        };
        let eff_origin_ts = match (prev_ts_ms > 0, curr_ts_ms > 0) {
            (true, true) => prev_ts_ms.min(curr_ts_ms),
            (true, false) => prev_ts_ms,
            (false, true) => curr_ts_ms,
            (false, false) => 0,
        };
        // R30-12: Before incrementing `user_bigrams`, verify `eff_origin_ts` survives BOTH
        // `cleared_at_ms` AND BOTH constituent words' forget tombstones so dead pre-forget/pre-clear
        // bigrams never inflate counts when followed by a valid post-tombstone repetition!
        if eff_origin_ts > 0 {
            if eff_origin_ts < self.evolution.cleared_at_ms {
                return;
            }
            for w in [&prev_key, &next_key] {
                if let Some(&fd) = self.evolution.forgotten_words.get(w.as_str()) {
                    let fms = self
                        .evolution
                        .forgotten_at_ms
                        .get(w.as_str())
                        .copied()
                        .filter(|&ts| ts > 0 && ((ts / 86_400_000) as u32) >= fd)
                        .unwrap_or(0);
                    if !crate::evolution::survives_tombstone_order((eff_origin_ts, 1u8), fd, fms) {
                        return;
                    }
                }
            }
        }
        // PR02: Canonicalize Chinese bigrams to Simplified lookup keys so Traditional & Simplified share learning seamlessly.
        let key = format!("{lang}\t{prev_key}\t{next_key}");
        let count = self.user_bigrams.entry(key.clone()).or_insert(0);
        *count = count.saturating_add(1);
        while self.user_bigrams.len() > MAX_USER_BIGRAM_ENTRIES {
            if let Some(min_k) = self
                .user_bigrams
                .iter()
                .min_by_key(|(_, v)| *v)
                .map(|(k, _)| k.clone())
            {
                self.user_bigrams.remove(&min_k);
                self.evolution.bigram_updated_ms.remove(&min_k);
                self.evolution.bigram_prev_ts_ms.remove(&min_k);
                self.pending_ops
                    .retain(|op| !matches!(&op.kind, PendingLearnOpKind::Bigram { key: k, .. } if k == &min_k));
            } else {
                break;
            }
        }
        if self.user_bigrams.contains_key(&key) {
            self.evolution.record_bigram_updated_ms(&key, bg_now_ms);
            self.evolution.record_bigram_prev_ts_ms(&key, eff_origin_ts);
            self.push_pending_op(
                bg_now_ms,
                PendingLearnOpKind::Bigram {
                    key,
                    prev_ts_ms: eff_origin_ts,
                },
            );
        }
        self.dirty_evolution = true;
        self.async_evolution_pending = true;
        self.async_evolution_seq = 0;
        self.dirty_bigrams = true;
        self.async_bigrams_pending = true;
        self.async_bigrams_seq = 0;
        self.invalidate_cand_cache();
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
        // BG02 / BG07 / R4-07: Never learn or retain commit context for ephemeral/password sessions,
        // punctuation, URLs/emails/identifiers, pure digit/phone/card strings, or ASCII credential tokens!
        let is_sensitive_or_non_learnable = |s: &str| -> bool {
            let t = s.trim();
            if t.is_empty()
                || t.chars().all(|c| c.is_ascii_punctuation() || c.is_whitespace())
                || t.chars().all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | ' ' | '(' | ')' | '.'))
            {
                return true;
            }
            // Reject embedded phone/ID/bank-card digit runs (>= 7 consecutive ASCII digits)
            let mut digit_run = 0usize;
            for ch in t.chars() {
                if ch.is_ascii_digit() {
                    digit_run += 1;
                    if digit_run >= 7 {
                        return true;
                    }
                } else {
                    digit_run = 0;
                }
            }
            // R5-14: Reuse unified `ai_client::contains_sensitive_secret` to block credential assignments
            // (`password=...`, `token=...`, `secret=...`, `api_key=...`, JWTs, PEM blocks, etc.) too!
            if crate::ai_client::contains_sensitive_secret(t) {
                return true;
            }
            // Reject email / URL / token markers anywhere inside committed string
            let low = t.to_ascii_lowercase();
            if low.contains('@')
                || low.contains("://")
                || low.starts_with("www.")
                || low.starts_with("sk-")
                || low.starts_with("ghp_")
                || low.starts_with("bearer ")
                || crate::is_active_url_email_or_ident(&low, self.is_ja_mode)
            {
                return true;
            }
            false
        };
        if self.ephemeral_no_learn || is_sensitive_or_non_learnable(word) {
            self.last_committed_word.clear();
            self.last_committed_ms = 0;
            self.recent_context.clear();
            self.editor_context.clear();
            self.last_committed_learnable = false;
            self.reset_volatile_evolution_session();
            return;
        }
        let curr_learnable = learn_freq && learn_new_word && !self.ephemeral_no_learn;
        let prev_ms = self.last_committed_ms;
        // R28-13: Use the exact timestamp recorded by `record_freq` for `last_committed_ms`
        // (NEVER calling `Utc::now()` a second time after `record_freq`, which could push a
        // pre-clear commit's `prev_ts` across a concurrent clear watermark!).
        let curr_ms = self.record_freq(word, learn_freq).unwrap_or_else(|| {
            chrono::Utc::now()
                .timestamp_millis()
                .max(self.evolution.cleared_at_ms)
                .clamp(1, crate::evolution::MAX_VALID_EPOCH_MS)
        });
        if self.last_committed_learnable && !self.last_committed_word.is_empty() {
            let prev = self.last_committed_word.clone();
            self.record_bigram(&prev, word, learn_freq, learn_new_word, prev_ms, curr_ms);
        }
        // R29-15: Update rolling commit context BEFORE `maybe_enqueue_async_flush` so if a CAS
        // conflict triggers a synchronous reconcile that discovers a newer disk clear watermark and
        // clears context, the cleared context is NEVER overwritten right after by stale `word`!
        if word.len() <= MAX_USER_FREQ_KEY_BYTES {
            self.last_committed_word = word.to_string();
            self.last_committed_ms = curr_ms;
            self.last_committed_learnable = curr_learnable;
            self.editor_context.clear();
            self.recent_context.push_str(word);
            let total_chars = self.recent_context.chars().count();
            if total_chars > 32 {
                self.recent_context = self.recent_context.chars().skip(total_chars - 32).collect();
            }
        } else {
            self.last_committed_word.clear();
            self.last_committed_ms = 0;
            self.recent_context.clear();
            self.editor_context.clear();
            self.last_committed_learnable = false;
        }
        if flush_now {
            self.maybe_enqueue_async_flush();
        }
    }

    pub fn commit_predicted_word(&mut self, word: &str, learn_freq: bool, learn_new_word: bool) -> String {
        let trimmed = word.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        if self.is_ascii_mode && self.mobile_en_composing {
            self.record_en_word_commit(trimmed, learn_freq, learn_new_word, 1);
            return trimmed.to_string();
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
            || self.accent_mode
            || !self.raw_buffer.is_empty()
        {
            return Vec::new();
        }
        if self.is_ascii_mode {
            if !self.mobile_en_composing {
                return Vec::new();
            }
            return crate::en_engine::predict_next_en_words(active_ctx, &self.user_bigrams, 3);
        }
        if active_ctx.is_empty() {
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

        // 2. Language-isolated curated & Mozc built-in continuations (PR01/PR02)
        if self.is_ja_mode {
            for sfx in &ctx_suffixes {
                if let Some(list) = builtin_bigrams_ja().get(sfx.as_str()) {
                    for &w in *list {
                        let _ = push_pred(&mut out, &mut seen, w);
                    }
                }
            }
            if out.len() < max_preds {
                for w in crate::ja_engine::lookup_ja_context_preds(active_ctx) {
                    let _ = push_pred(&mut out, &mut seen, &w);
                    if out.len() >= max_preds {
                        break;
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

    /// MEM03 / MEM03B / DATA01 / BG03 + R8-12/13/14 + R12-01: Acquire cross-process `settings.lock`,
    /// ALWAYS check for interrupted journals & newer cross-process disk clear watermarks (even when this engine
    /// has zero dirty flags!), and synchronously persist all dirty userdb files!
    pub fn flush_user_freq(&mut self) -> std::io::Result<()> {
        let j_dir = self.journal_data_dir();
        crate::settings::with_settings_lock(&j_dir, || {
            self.flush_user_freq_in_lock().map_err(|e| e.to_string())
        })
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
    }

    /// R8-12 + R8-13 + R8-14 + R12-01 + R16-14: Variant for callers ALREADY holding `with_settings_lock(&data_dir)`.
    /// Checks journal, live on-disk `cleared_at_ms`, AND exact 3-file disk fingerprint CAS BEFORE returning early
    /// or writing so ANY concurrent clear, external forget tombstone, or external learn is strictly reconciled!
    pub fn flush_user_freq_in_lock(&mut self) -> std::io::Result<()> {
        let j_dir = self.journal_data_dir();
        // R29-08 + R30-09: Verify absence of `profile_switch.journal` AND live active profile marker
        // inside `settings.lock` BEFORE reading or merging so stale handles NEVER flush into profile B!
        if has_profile_switch_journal_for_dir(&j_dir) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "检测到未完成的账号配置切换事务，已中止旧句柄词库刷盘",
            ));
        }
        let live_marker = crate::read_active_profile_marker(&j_dir)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        if live_marker != self.profile_marker {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "磁盘账号配置标记已切换，已中止旧句柄词库刷盘",
            ));
        }
        if has_uncommitted_tx_journal_for_path(&self.user_freq_path) {
            crate::recover_e2ee_tx_journal_in_lock(&j_dir)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
            // R8-14: After recovering a journal, invalidate cached async receipts so all dirty memory is written!
            self.async_bigrams_seq = 0;
            self.async_evolution_seq = 0;
            self.async_batch_seq = 0;
        }
        // R8-13 + R9-07 + R10-06 + R12-01 + R16-14 + R17-07 + R17-11 + R17-22: Strictly verify live disk
        // watermark AND 3-file fingerprint! (`last_disk_userdb_fp == None` ALWAYS triggers strict check!)
        let disk_clear = read_disk_cleared_at_ms_for_path(&self.user_freq_path)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let pdir = profile_dir_for_userdb_path(&self.user_freq_path);
        let live_fp = compute_userdb_disk_fingerprint_for_dir(&pdir)?;
        if self.async_batch_seq != 0 && self.last_disk_userdb_fp != Some(live_fp) {
            let done_seq_opt = {
                let state = user_freq_disk_lock()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                match state.persisted_profile_fp.get(&pdir) {
                    Some(&(owner, done_seq, done_fp))
                        if owner == self.engine_id
                            && done_seq <= self.async_batch_seq
                            && done_fp == live_fp =>
                    {
                        Some(done_seq)
                    }
                    _ => None,
                }
            };
            if let Some(done_seq) = done_seq_opt {
                self.last_disk_userdb_fp = Some(live_fp);
                self.drain_confirmed_async_ops(done_seq);
            }
        }
        if disk_clear > self.evolution.cleared_at_ms || self.last_disk_userdb_fp != Some(live_fp) {
            let (raw_df, raw_db, raw_de, disk_fp) =
                self.read_userdb_triplet_strict_raw_in_lock()?;
            let (disk_freq, disk_bg, disk_evo) =
                Self::try_sanitize_standalone_disk_triplet(raw_df.clone(), raw_db.clone(), raw_de.clone())
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
            let has_local_dirty = self.dirty_freq || self.dirty_bigrams || self.dirty_evolution;
            {
                let mut state = user_freq_disk_lock()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let seq = USER_FREQ_FLUSH_GEN.fetch_add(1, Ordering::AcqRel) + 1;
                drop_and_record_async_batches(&mut state, &pdir, seq, Some(self.engine_id));
                state.barrier_gen.insert(self.user_freq_path.clone(), seq);
                state.barrier_gen.insert(self.user_bigrams_path.clone(), seq);
                state.barrier_gen.insert(self.evolution_path.clone(), seq);
                state.persisted_gen.remove(&self.user_freq_path);
                state.persisted_gen.remove(&self.user_bigrams_path);
                state.persisted_gen.remove(&self.evolution_path);
                state.persisted_profile_fp.remove(&pdir);
                state.cas_conflict_engine.remove(&(pdir.clone(), self.engine_id));
            }
            if !has_local_dirty {
                // R13-01 + R16-14: Clean Engine B has ZERO unsaved local mutations — adopt sanitized disk
                // triplet directly via `commit_e2ee_userdb_memory` WITHOUT consulting stale memory tombstones!
                self.commit_e2ee_userdb_memory(disk_freq, disk_bg, disk_evo);
                self.last_disk_userdb_fp = Some(disk_fp);
                self.async_batch_seq = 0;
                return Ok(());
            }
            // R18-09 + R18-10 + R19-11 + R19-12: Reconcile & validate 512 KiB budget on CLONED tables FIRST
            // BEFORE mutating live memory, compare against RAW disk files, and commit via durable journal!
            let mut sides = Vec::with_capacity(3);
            self.collect_mem_reconcile_sides(
                raw_de.cleared_at_ms,
                &raw_de.forgotten_words,
                &raw_de.forgotten_at_ms,
                &raw_de.demotion_cleared_ms,
                &mut sides,
            );
            sides.push((raw_df.clone(), raw_db.clone(), raw_de.clone()));
            let (merged_f, merged_b, merged_e, freq_bytes, bg_bytes, evo_bytes) =
                Self::reconcile_and_prepare_userdb_triplets_many(sides, None)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
            let need_f = merged_f != raw_df;
            let need_b = merged_b != raw_db;
            let need_e = merged_e != raw_de;
            let mut items_owned: Vec<(PathBuf, Vec<u8>)> = Vec::new();
            if need_f {
                items_owned.push((self.user_freq_path.clone(), freq_bytes));
            }
            if need_b {
                items_owned.push((self.user_bigrams_path.clone(), bg_bytes));
            }
            if need_e {
                items_owned.push((self.evolution_path.clone(), evo_bytes));
            }
            if !items_owned.is_empty() {
                let refs: Vec<&(PathBuf, Vec<u8>)> = items_owned.iter().collect();
                let mut state = user_freq_disk_lock()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let seq = USER_FREQ_FLUSH_GEN.fetch_add(1, Ordering::AcqRel) + 1;
                drop_and_record_async_batches(&mut state, &pdir, seq, Some(self.engine_id));
                let wr = write_userdb_batch_journaled(&j_dir, &refs);
                for (p, _) in &items_owned {
                    state.barrier_gen.insert(p.clone(), seq);
                    state.persisted_gen.remove(p);
                }
                state.persisted_profile_fp.remove(&pdir);
                state.cas_conflict_engine.remove(&(pdir.clone(), self.engine_id));
                wr?;
            }
            self.commit_e2ee_userdb_memory(merged_f, merged_b, merged_e);
            self.last_disk_userdb_fp = Some(compute_userdb_disk_fingerprint_for_dir(&pdir)?);
            self.async_batch_seq = 0;
            return Ok(());
        }
        if !(self.dirty_freq || self.dirty_bigrams || self.dirty_evolution) {
            return Ok(());
        }
        // R18-09 + R18-12 + R18-13 + R19-11: Validate joint 512 KiB budget & tombstones on CLONED tables FIRST,
        // write all needed files via durable journal, and commit live memory ONLY after disk write succeeds!
        let (bf, bb, be, freq_bytes, bg_bytes, evo_bytes) = Self::prepare_e2ee_userdb_commit(
            self.user_freq.clone(),
            self.user_bigrams.clone(),
            self.evolution.clone(),
        )
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let shrunk_f = bf != self.user_freq;
        let shrunk_b = bb != self.user_bigrams;
        let shrunk_e = be != self.evolution;
        let need_f = self.dirty_freq || shrunk_f;
        let need_b = shrunk_b
            || (self.dirty_bigrams
                && (self.async_bigrams_pending
                    || !is_user_freq_path_flushed_at(&self.user_bigrams_path, self.async_bigrams_seq)));
        let need_e = shrunk_e
            || (self.dirty_evolution
                && (self.async_evolution_pending
                    || !is_user_freq_path_flushed_at(&self.evolution_path, self.async_evolution_seq)));
        let mut items_owned: Vec<(PathBuf, Vec<u8>)> = Vec::new();
        if need_f {
            items_owned.push((self.user_freq_path.clone(), freq_bytes));
        }
        if need_b {
            items_owned.push((self.user_bigrams_path.clone(), bg_bytes));
        }
        if need_e {
            items_owned.push((self.evolution_path.clone(), evo_bytes));
        }
        if !items_owned.is_empty() {
            let refs: Vec<&(PathBuf, Vec<u8>)> = items_owned.iter().collect();
            let mut state = user_freq_disk_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let seq = USER_FREQ_FLUSH_GEN.fetch_add(1, Ordering::AcqRel) + 1;
            drop_and_record_async_batches(&mut state, &pdir, seq, Some(self.engine_id));
            let wr = write_userdb_batch_journaled(&j_dir, &refs);
            for (p, _) in &items_owned {
                state.barrier_gen.insert(p.clone(), seq);
                state.persisted_gen.remove(p);
            }
            state.persisted_profile_fp.remove(&pdir);
            state.cas_conflict_engine.remove(&(pdir.clone(), self.engine_id));
            wr?;
        }
        self.commit_e2ee_userdb_memory(bf, bb, be);
        self.last_disk_userdb_fp = Some(compute_userdb_disk_fingerprint_for_dir(&pdir)?);
        self.async_batch_seq = 0;
        Ok(())
    }

    /// R4-10 + R8-12: Drain queued async userdb flushes and persist any dirty in-memory userdb changes BEFORE
    /// taking pre-commit backups (caller MUST already hold `with_settings_lock`!).
    pub fn drain_and_flush_userdb_for_tx(&mut self) -> std::io::Result<()> {
        drain_async_user_freq_flushes_for_paths(&[
            &self.user_freq_path,
            &self.user_bigrams_path,
            &self.evolution_path,
        ])?;
        self.flush_user_freq_in_lock()
    }

    /// R4-10: After a failed E2EE commit rolls back disk userdb files using a newer sequence number,
    /// invalidate cached async flush sequence numbers and mark in-memory maps dirty so subsequent
    /// `flush_user_freq()` never falsely skips persisting live in-memory learning!
    pub fn mark_userdb_dirty_after_rollback(&mut self) {
        self.async_bigrams_seq = 0;
        self.async_evolution_seq = 0;
        self.async_batch_seq = 0;
        self.async_op_watermarks.clear();
        self.async_bigrams_pending = true;
        self.async_evolution_pending = true;
        if !self.user_freq.is_empty() {
            self.dirty_freq = true;
        }
        if !self.user_bigrams.is_empty() {
            self.dirty_bigrams = true;
        }
        if !self.evolution.is_empty() {
            self.dirty_evolution = true;
        }
    }

    /// NEW-SYNC01 + R4-20 + R6-16 + R6-17 + R16-14/15 + R17-11 + R17-22 + R19-06: Reload and CRDT-merge all 3 userdb
    /// files under `USER_FREQ_DISK_LOCK` using RAW unbounded disk inputs BEFORE reconciliation, setting
    /// `last_disk_userdb_fp = None` whenever any disk file was corrupt/oversized OR standalone sanitization fails!
    pub fn reload_user_freq_from_disk(&mut self) {
        let pdir = profile_dir_for_userdb_path(&self.user_freq_path);
        let (raw_disk_freq, raw_disk_bg, raw_disk_evo, disk_mtime, live_fp) = {
            let mut state = user_freq_disk_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let seq = USER_FREQ_FLUSH_GEN.fetch_add(1, Ordering::AcqRel) + 1;
            // R37-03: Preserve CAS conflicts for any OTHER engine's queued batch dropped during reload!
            drop_and_record_async_batches(&mut state, &pdir, seq, Some(self.engine_id));
            let fp_res = compute_userdb_disk_fingerprint_for_dir(&pdir).ok();
            let (rf, mtime, ok_f) = Self::read_raw_u32_map_lenient_checked(&self.user_freq_path);
            let (rb, _, ok_b) = Self::read_raw_u32_map_lenient_checked(&self.user_bigrams_path);
            let (re, ok_e) =
                crate::evolution::UserEvolutionData::load_lenient_unbounded_checked(&self.evolution_path);
            let fp = if ok_f && ok_b && ok_e { fp_res } else { None };
            state.barrier_gen.insert(self.user_freq_path.clone(), seq);
            state.barrier_gen.insert(self.user_bigrams_path.clone(), seq);
            state.barrier_gen.insert(self.evolution_path.clone(), seq);
            state.persisted_gen.remove(&self.user_freq_path);
            state.persisted_gen.remove(&self.user_bigrams_path);
            state.persisted_gen.remove(&self.evolution_path);
            state.persisted_profile_fp.remove(&pdir);
            state.cas_conflict_engine.remove(&(pdir.clone(), self.engine_id));
            (rf, rb, re, mtime, fp)
        };

        let Ok((clean_df, clean_db, clean_de)) = Self::try_sanitize_standalone_disk_triplet(
            raw_disk_freq.clone(),
            raw_disk_bg.clone(),
            raw_disk_evo.clone(),
        ) else {
            // R19-06: Disk standalone sanitization failed (e.g. >512 KiB tombstones) -> mark baseline unverified!
            self.last_disk_userdb_fp = None;
            self.async_batch_seq = 0;
            self.async_op_watermarks.clear();
            return;
        };
        let has_local_dirty = self.dirty_freq || self.dirty_bigrams || self.dirty_evolution;
        if !has_local_dirty {
            // R14-05 + R15-03 + R16-14: Clean engine adopts sanitized disk triplet directly WITHOUT
            // consulting stale memory tombstones!
            let next_ts = self
                .user_freq_updated_at_ms
                .max(disk_mtime)
                .max(clean_de.cleared_at_ms);
            self.commit_e2ee_userdb_memory(clean_df, clean_db, clean_de);
            self.last_disk_userdb_fp = live_fp;
            self.async_batch_seq = 0;
            self.user_freq_updated_at_ms = next_ts;
            return;
        }

        let old_mem_clear = self.evolution.cleared_at_ms;
        let prev_forgotten = self.evolution.forgotten_words.clone();
        let prev_forgotten_ms = self.evolution.forgotten_at_ms.clone();
        // R17-11 + R18-09 + R18-10: Build memory side (replaying post-clear ops only across clear), reconcile &
        // verify 512 KiB budget BEFORE overwriting live memory!
        let mut sides = Vec::with_capacity(3);
        self.collect_mem_reconcile_sides(
            raw_disk_evo.cleared_at_ms,
            &raw_disk_evo.forgotten_words,
            &raw_disk_evo.forgotten_at_ms,
            &raw_disk_evo.demotion_cleared_ms,
            &mut sides,
        );
        sides.push((
            raw_disk_freq.clone(),
            raw_disk_bg.clone(),
            raw_disk_evo.clone(),
        ));
        let Ok((merged_f, merged_b, merged_e, _, _, _)) =
            Self::reconcile_and_prepare_userdb_triplets_many(sides, None)
        else {
            self.last_disk_userdb_fp = None;
            return;
        };
        let effective_clear = merged_e.cleared_at_ms;
        let freq_differs = merged_f != raw_disk_freq;
        let bg_differs = merged_b != raw_disk_bg;
        let evo_differs = merged_e != raw_disk_evo;

        self.user_freq = merged_f;
        self.user_bigrams = merged_b;
        self.evolution = merged_e;
        self.invalidate_cand_cache();
        self.base_cleared_at_ms = effective_clear;
        if !(freq_differs || bg_differs || evo_differs) {
            self.clear_pending_ops_clean();
        } else {
            self.pending_ops.retain(|op| op.ts_ms >= effective_clear);
            self.async_op_watermarks.clear();
        }
        self.last_disk_userdb_fp = live_fp;
        self.async_batch_seq = 0;
        self.dirty_freq = freq_differs;
        self.dirty_bigrams = bg_differs;
        self.dirty_evolution = evo_differs;
        self.async_bigrams_pending = bg_differs;
        self.async_evolution_pending = evo_differs;
        self.async_bigrams_seq = 0;
        self.async_evolution_seq = 0;
        self.pending_freq_writes = if freq_differs { 1 } else { 0 };

        if effective_clear > old_mem_clear {
            self.last_committed_word.clear();
            self.last_committed_ms = 0;
            self.recent_context.clear();
            self.editor_context.clear();
            self.last_committed_learnable = false;
            self.reset_volatile_evolution_session();
        } else {
            self.clear_learning_context_if_forgotten(&prev_forgotten, &prev_forgotten_ms);
        }
        if freq_differs || bg_differs || evo_differs {
            self.enqueue_async_flush_now(true);
        }
        self.user_freq_updated_at_ms = self
            .user_freq_updated_at_ms
            .max(disk_mtime)
            .max(effective_clear);
    }

    /// SYNC04 + R14-04: Export bounded, sanitized local learned frequency table as deterministic base64 JSON.
    pub fn export_user_freq_b64(&self) -> (Option<String>, i64) {
        let mut clean_f = self.user_freq.clone();
        let mut empty_b = HashMap::new();
        let Ok((bytes, _)) = Self::bound_user_freq_and_bigrams(&mut clean_f, &mut empty_b) else {
            return (None, self.user_freq_updated_at_ms);
        };
        if clean_f.is_empty() {
            return (None, self.user_freq_updated_at_ms);
        }
        use base64::Engine as _;
        if (bytes.len() as u64) <= MAX_USER_FREQ_FILE_BYTES {
            (
                Some(base64::engine::general_purpose::STANDARD.encode(bytes)),
                self.user_freq_updated_at_ms.max(1),
            )
        } else {
            (None, self.user_freq_updated_at_ms)
        }
    }

    pub fn user_freq_path(&self) -> &Path {
        &self.user_freq_path
    }

    pub fn user_bigrams_path(&self) -> &Path {
        &self.user_bigrams_path
    }

    /// Codex R3 B03b + R7-18 + R16-17 + R17-11 + R18-10 + R18-14: Single-pass N-way CRDT reconciliation of
    /// `(raw_memory, raw_disk, raw_backup)` strictly enforcing 512 KiB budget BEFORE truncation!
    /// R27-21: Pure preparation stage for backup import — reads raw disk userdb, reconciles with
    /// memory + backup, and enforces 512 KiB budget WITHOUT writing any file yet so the caller can
    /// commit ALL imported files (prefs + phrases + settings + userdb) under ONE single durable journal!
    pub(crate) fn prepare_merge_user_freq_tx(
        &self,
        freq: &std::collections::BTreeMap<String, u32>,
        bigrams: &std::collections::BTreeMap<String, u32>,
        evolution: Option<&crate::evolution::UserEvolutionData>,
    ) -> Result<
        (
            HashMap<String, u32>,
            HashMap<String, u32>,
            crate::evolution::UserEvolutionData,
            Vec<u8>,
            Vec<u8>,
            Vec<u8>,
        ),
        String,
    > {
        let (raw_df, raw_db, raw_de, disk_fp) = self
            .read_userdb_triplet_strict_raw_in_lock()
            .map_err(|e| format!("读取本地词库失败，已中止导入: {e}"))?;

        let inc_f: HashMap<String, u32> = freq.iter().map(|(k, &v)| (k.clone(), v)).collect();
        let inc_b: HashMap<String, u32> = bigrams.iter().map(|(k, &v)| (k.clone(), v)).collect();
        let inc_e = evolution.cloned().unwrap_or_default();

        let has_local_dirty = self.dirty_freq || self.dirty_bigrams || self.dirty_evolution;
        let mut sides: Vec<(
            HashMap<String, u32>,
            HashMap<String, u32>,
            crate::evolution::UserEvolutionData,
        )> = Vec::with_capacity(4);
        let backup_idx = if !has_local_dirty
            && (raw_de.cleared_at_ms > self.evolution.cleared_at_ms
                || self.last_disk_userdb_fp != Some(disk_fp))
        {
            sides.push((raw_df, raw_db, raw_de));
            sides.push((inc_f, inc_b, inc_e));
            1usize
        } else {
            let mut ext_fg = raw_de.forgotten_words.clone();
            let mut ext_fg_ms = raw_de.forgotten_at_ms.clone();
            let mut ext_dclr = raw_de.demotion_cleared_ms.clone();
            for (w, &d) in &inc_e.forgotten_words {
                crate::evolution::merge_tombstone_entry(
                    &mut ext_fg,
                    &mut ext_fg_ms,
                    w,
                    d,
                    inc_e.forgotten_at_ms.get(w).copied(),
                );
            }
            for (py, words) in &inc_e.demotion_cleared_ms {
                let dst = ext_dclr.entry(py.clone()).or_default();
                for (w, &ts) in words {
                    let slot = dst.entry(w.clone()).or_insert(0);
                    if ts > *slot {
                        *slot = ts;
                    }
                }
            }
            self.collect_mem_reconcile_sides(
                raw_de.cleared_at_ms.max(inc_e.cleared_at_ms),
                &ext_fg,
                &ext_fg_ms,
                &ext_dclr,
                &mut sides,
            );
            sides.push((raw_df, raw_db, raw_de));
            sides.push((inc_f, inc_b, inc_e));
            sides.len() - 1
        };
        Self::reconcile_and_prepare_userdb_triplets_many(sides, Some(backup_idx))
    }

    #[cfg(test)]
    pub(crate) fn merge_and_flush_user_freq_tx(
        &mut self,
        freq: &std::collections::BTreeMap<String, u32>,
        bigrams: &std::collections::BTreeMap<String, u32>,
        evolution: Option<&crate::evolution::UserEvolutionData>,
    ) -> Result<(usize, usize), String> {
        let (final_f, final_b, final_e, _, _, _) =
            self.prepare_merge_user_freq_tx(freq, bigrams, evolution)?;
        self.apply_e2ee_merged_user_data_in_lock(final_f, final_b, final_e)
    }

    /// SYNC04 + DATA01 + R17-21 + R18-15 + R18-16: Merge remote base64 JSON frequency snapshot strictly under
    /// cross-process `settings.lock` via unified `reconcile_legacy_sync_user_freq_in_lock`, writing ALL changed
    /// userdb files transactionally so capacity-evicted words never leave orphan evolution timestamps!
    pub fn import_user_freq_b64(&mut self, b64: &str, updated_at_ms: i64) -> std::io::Result<bool> {
        let j_dir = self.journal_data_dir();
        let pdir = profile_dir_for_userdb_path(&self.user_freq_path);
        let preflight_clear = self.evolution.cleared_at_ms;
        crate::settings::with_settings_lock(&j_dir, || -> Result<bool, String> {
            let (next_f, next_b, next_e, next_ts, f_bytes, b_bytes, e_bytes, f_ch, b_ch, e_ch) =
                self.reconcile_legacy_sync_user_freq_in_lock(
                    &j_dir,
                    &pdir,
                    preflight_clear,
                    b64,
                    updated_at_ms,
                )?;
            let mut items: Vec<(PathBuf, Vec<u8>)> = Vec::new();
            if f_ch {
                items.push((self.user_freq_path.clone(), f_bytes));
            }
            if b_ch {
                items.push((self.user_bigrams_path.clone(), b_bytes));
            }
            if e_ch {
                items.push((self.evolution_path.clone(), e_bytes));
            }
            if !items.is_empty() {
                let refs: Vec<&(PathBuf, Vec<u8>)> = items.iter().collect();
                let mut state = user_freq_disk_lock()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let seq = USER_FREQ_FLUSH_GEN.fetch_add(1, Ordering::AcqRel) + 1;
                drop_and_record_async_batches(&mut state, &pdir, seq, Some(self.engine_id));
                let wr = write_userdb_batch_journaled(&j_dir, &refs)
                    .map_err(|e| format!("保存导入词库失败: {e}"));
                for (p, _) in &items {
                    state.barrier_gen.insert(p.clone(), seq);
                    state.persisted_gen.remove(p);
                }
                state.persisted_profile_fp.remove(&pdir);
                state.cas_conflict_engine.remove(&(pdir.clone(), self.engine_id));
                wr?;
            }
            let final_fp = compute_userdb_disk_fingerprint_for_dir(&pdir)
                .map_err(|e| format!("计算词库指纹失败: {e}"))?;
            self.commit_reconciled_userdb_with_fp(next_f, next_b, next_e, next_ts, final_fp);
            Ok(f_ch || b_ch || e_ch)
        })
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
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
        let eff_last = self.effective_last_word();
        let seed_last = if self.is_traditional && !eff_last.is_empty() {
            to_simplified_lookup_key(eff_last)
        } else {
            eff_last.to_string()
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
        dp[0].push((0, String::new(), seed_last.clone()));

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
                let bucket = &mut dp[next_i];
                let beam_lim = if n >= 3 { 16 } else { 12 };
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
                    let w_len = w.len();
                    for (prev_score, prev_text, prev_last) in &prev_states {
                        // F12: Single zero-alloc octagram transition evaluation per DP edge!
                        let bg = self.bigram_bonus_with_ctx(prev_text.as_str(), prev_last.as_str(), w);
                        let score = prev_score + unigram + bg;
                        let target_len = prev_text.len() + w_len;
                        // PERF: Compare slice-by-slice BEFORE heap-allocating `next_text` & `w.to_string()`!
                        if let Some(existing) = bucket.iter_mut().find(|(_, t, lw)| {
                            lw.as_str() == w
                                && t.len() == target_len
                                && t.starts_with(prev_text.as_str())
                                && t.ends_with(w)
                        }) {
                            if score > existing.0 {
                                existing.0 = score;
                            }
                        } else {
                            let mut next_text = String::with_capacity(target_len);
                            next_text.push_str(prev_text);
                            next_text.push_str(w);
                            bucket.push((score, next_text, w.to_string()));
                        }
                    }
                }
                if bucket.len() > beam_lim {
                    bucket.sort_unstable_by(|a, b| b.0.cmp(&a.0));
                    bucket.truncate(beam_lim);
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

        // Deduplicate diverse K-best full-sentence hypotheses (up to 10) BEFORE neural reranking
        let mut pool: Vec<(i64, String, bool)> = Vec::with_capacity(12);
        for (sc, simp_text, _) in finals {
            if simp_text.is_empty() {
                continue;
            }
            if !pool.iter().any(|(_, t, _)| *t == simp_text) {
                pool.push((sc, simp_text, false));
                if pool.len() >= 10 {
                    break;
                }
            }
        }

        let full_key = if n <= 4 { syllables.join(" ") } else { String::new() };
        let has_exact_word = n <= 4
            && !last_is_initial
            && (lex.by_full_py.contains_key(full_key.as_str())
                || lm.is_some_and(|s| !s.lookup_py(full_key.as_str(), n as u8, 1).is_empty())
                || self.extra_dicts.lookup_full_py(full_key.as_str()).is_some()
                || self.evolution.phrases.contains_key(full_key.as_str()));

        // Inject top passive Chinese name hypotheses into the rerank pool ONLY when 2..=4 complete
        // syllables have no exact dictionary hit and Viterbi produced a low-cohesion or single-char-lead
        // combination (e.g. `等湿寒` vs `邓诗涵`, `样文博` vs `杨文博`, `上官民` vs `上官敏`, `慕容加号` vs `慕容嘉豪`).
        if !self.is_ja_mode
            && !last_is_initial
            && !has_exact_word
            && (2..=4).contains(&n)
            && !pool.is_empty()
            && syllables.iter().all(|s| lex.valid_syllables.contains(s.as_str()))
        {
            let is_comp_sur = crate::special_modes::is_compound_surname_pair(&syllables[0], &syllables[1]);
            let is_single_sur = n <= 3 && crate::special_modes::is_common_surname_syllable(&syllables[0]);
            let lead2_common = n == 3 && !is_comp_sur && {
                let lead2 = format!("{} {}", syllables[0], syllables[1]);
                lex.by_full_py
                    .get(lead2.as_str())
                    .and_then(|l| l.first())
                    .map(|&(_, wt)| wt >= 15_000)
                    .unwrap_or(false)
            };
            let top_per_syl = pool[0].0 / (n as i64);
            // Trigger on unattested 3-char/4-char name patterns unless Viterbi already has ultra-high cohesion
            let name_plausible = is_comp_sur || (is_single_sur && !lead2_common && top_per_syl < -340);
            if name_plausible {
                let base_prior = pool[0].0 - if is_comp_sur { 25 } else { 55 };
                let passive = crate::special_modes::generate_ranked_names(syllables, self, false, 3);
                for (ni, name_simp) in passive.into_iter().enumerate() {
                    if !name_simp.is_empty() && !pool.iter().any(|(_, t, _)| *t == name_simp) {
                        pool.push((base_prior - (ni as i64) * 30, name_simp, true));
                    }
                }
            }
        }

        // Pure-Rust INT8 Bidirectional Neural LM Reranking over competitive K-best pool (<= 6 candidates within 480 centinats).
        // Skip entirely when a Tier-6 exact word already exists for n<=3 (keeps common words at ~0.2ms!).
        if pool.len() >= 2 && !last_is_initial && !(has_exact_word && n <= 3) {
            if let Some(reranker) = crate::neural_reranker::NeuralReranker::global() {
                let top_v = pool[0].0;
                // Keep top competitive Viterbi candidates (within 480 centinats of #1, up to 5)
                // PLUS ALL injected passive Chinese name hypotheses (so names at pool tail are never truncated!).
                let mut active_indices: Vec<usize> = Vec::with_capacity(8);
                let mut viterbi_added = 0usize;
                for (idx, (v_sc, _, is_name)) in pool.iter().enumerate() {
                    if *is_name {
                        active_indices.push(idx);
                    } else if idx == 0 || (viterbi_added < 5 && top_v - *v_sc <= 480) {
                        active_indices.push(idx);
                        viterbi_added += 1;
                    }
                }
                if active_indices.len() >= 2 {
                    let refs: Vec<&str> = active_indices
                        .iter()
                        .map(|&idx| pool[idx].1.as_str())
                        .collect();
                    let nn_nats = reranker.score_candidates(&refs, &seed_last);
                    // Calibrated fusion: Viterbi centinats + scaled Bidirectional Neural PLL.
                    // General sentences use NN_ALPHA = 20.0 so Viterbi word-frequency priors & neural
                    // bidirectional fluency work in balance; unattested 2..=4-syllable surname patterns
                    // use NN_ALPHA = 42.0 so real Chinese names decisively beat char-by-char gibberish!
                    let has_injected_name = active_indices.iter().any(|&idx| pool[idx].2);
                    let nn_alpha: f32 = if has_injected_name { 42.0 } else { 20.0 };
                    let mut fused: Vec<(f32, usize)> = active_indices
                        .iter()
                        .enumerate()
                        .map(|(k, &idx)| {
                            let (v_sc, _, is_name) = &pool[idx];
                            let name_bonus = if *is_name { 85.0 } else { 0.0 };
                            ((*v_sc as f32) + nn_alpha * nn_nats[k] + name_bonus, idx)
                        })
                        .collect();
                    fused.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
                    let mut reordered: Vec<(i64, String, bool)> = Vec::with_capacity(pool.len());
                    for (_, idx) in fused {
                        reordered.push(pool[idx].clone());
                    }
                    for (idx, item) in pool.into_iter().enumerate() {
                        if !active_indices.contains(&idx) {
                            reordered.push(item);
                        }
                    }
                    pool = reordered;
                }
            }
        }

        let mut out = Vec::with_capacity(max_full);
        for (_, simp_text, _) in pool {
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
        let after_raw = &clean_tail[syl_digits.len()..];
        let after_sep_pos = tail_offset + leading_seps + syl_digits.len();
        let stripped_after_sep = after_raw.starts_with('\'');
        let after = after_raw.strip_prefix('\'').unwrap_or(after_raw);
        // D05: Adjust `typed_after` if any absorbed separator belonged to characters typed after the latest staged segment.
        if let Some(last) = self.selected_segments.last_mut() {
            let suffix_start = self.raw_buffer.len().saturating_sub(last.typed_after);
            let mut absorbed_in_typed = 0usize;
            for i in tail_offset..(tail_offset + leading_seps) {
                if i >= suffix_start {
                    absorbed_in_typed += 1;
                }
            }
            if stripped_after_sep && after_sep_pos >= suffix_start {
                absorbed_in_typed += 1;
            }
            last.typed_after = last.typed_after.saturating_sub(absorbed_in_typed);
            last.t9_locks_after = last.t9_locks_after.saturating_add(1);
        }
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
            let emoji_allowed = inp.emoji_enabled && !self.emoji_suppressed_for_game;
            if !emoji_allowed && crate::contains_emoji(&text) {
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
                // Check if digits/symbols directly follow an uppercase acronym (e.g. `RTX5080`, `HTTP/2`, `UTF-8`,
                // `SHA-256`, `C++`, `C#`, `K8s`, `A-A`, `B-2`). Also allow hyphenated uppercase tokens like `A-A`
                // while stopping right before any lowercase Chinese pinyin (`A-A` + `vjxm` -> `A-A战线`)!
                let mut sym_end = u_end;
                while sym_end < full_len {
                    let sb = bytes[sym_end];
                    if sb.is_ascii_digit() || matches!(sb, b'+' | b'#' | b'-' | b'_') {
                        sym_end += 1;
                    } else if sb.is_ascii_uppercase()
                        && sym_end > u_end
                        && matches!(bytes[sym_end - 1], b'-' | b'_' | b'+')
                    {
                        sym_end += 1;
                    } else {
                        break;
                    }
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
                    // Handle `Control+c` / `Ctrl+v` / `Control+akdqi` (`Control+a` + `开启`) single-letter shortcut tail right after `+`
                    // (NEVER eat multi-letter Chinese pinyin like `Shift+uuzi` -> `Shift+数字`!)
                    if e < full_len
                        && bytes[e] == b'+'
                        && e + 1 < full_len
                        && bytes[e + 1].is_ascii_alphanumeric()
                    {
                        let end_or_nonalpha =
                            e + 2 == full_len || !bytes[e + 2].is_ascii_alphabetic();
                        let mod_key = matches!(
                            raw[i..e].to_ascii_lowercase().as_str(),
                            "control" | "ctrl" | "alt" | "shift" | "cmd" | "command" | "win" | "meta" | "super"
                        );
                        let tail_is_cn_after_key = mod_key && e + 2 < full_len && {
                            let mut t_end = e + 2;
                            while t_end < full_len && bytes[t_end].is_ascii_lowercase() {
                                t_end += 1;
                            }
                            let tail_after = &raw[e + 2..t_end];
                            let tail_with = &raw[e + 1..t_end];
                            if is_shuangpin {
                                // In Shuangpin, `Control+a` + `kdqi...` has odd tail_with and even valid tail_after!
                                tail_after.len() >= 2
                                    && tail_after.len() % 2 == 0
                                    && tail_with.len() % 2 == 1
                                    && decode_shuangpin(&inp.shuangpin_scheme, tail_after, false)
                                        .0
                                        .iter()
                                        .all(|s| lex.valid_syllables.contains(s.as_str()))
                            } else {
                                tail_after.len() >= 2
                                    && is_pure_valid_quanpin(tail_after)
                                    && !is_pure_valid_quanpin(tail_with)
                            }
                        };
                        if end_or_nonalpha || tail_is_cn_after_key {
                            e += 2;
                        }
                    }
                    e
                } else if u_end - i >= 2 {
                    // Multi-letter uppercase acronym (`DMG`, `UI`, `APK`, `PDF`, `AI`, `API`, `SDK`, `PR`, `CI`) + trailing digits (`MP4`, `RTX5080`)
                    sym_end
                } else if sym_end > u_end {
                    // Single uppercase + digits/symbols/hyphenated-uppercase (`C++`, `C#`, `V2`, `K8s`, `A-A`)
                    sym_end
                } else {
                    // Single uppercase + lowercase letters not in dictionary (e.g. `Dock`, `TestFl`, or unknown brand
                    // followed by Chinese pinyin like `anzhuangCodexbanben` -> `安装Codex版本`!):
                    let mut j = i + 1;
                    while j < full_len
                        && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'+' | b'#' | b'-' | b'_'))
                    {
                        j += 1;
                    }
                    let mut split_at = j;
                    if j - i >= 7 && bytes[i + 1..j].iter().all(|b| b.is_ascii_lowercase()) {
                        for cand_split in (i + 3)..=(j.saturating_sub(4)) {
                            let tail = &raw[cand_split..j];
                            let prev_ch = bytes[cand_split - 1];
                            let likely_en_end = matches!(
                                prev_ch,
                                b'x' | b'v' | b'k' | b'd' | b't' | b'p' | b'b' | b'm' | b's'
                                    | b'l' | b'r' | b'f' | b'c' | b'w' | b'y' | b'h' | b'n' | b'z'
                            );
                            if !likely_en_end {
                                continue;
                            }
                            let tail_syls = if is_shuangpin {
                                if tail.len() % 2 != 0 {
                                    continue;
                                }
                                decode_shuangpin(&inp.shuangpin_scheme, tail, false).0
                            } else {
                                if !is_pure_valid_quanpin(tail) {
                                    continue;
                                }
                                segment_quanpin(tail)
                            };
                            if tail_syls.len() >= 2
                                && tail_syls.iter().all(|s| lex.valid_syllables.contains(s.as_str()))
                            {
                                let k2 = tail_syls[..2].join(" ");
                                let kf = tail_syls.join(" ");
                                let has_cn_word = lex.by_full_py.contains_key(kf.as_str())
                                    || lex.by_full_py.contains_key(k2.as_str())
                                    || lm.is_some_and(|s| {
                                        !s.lookup_py(kf.as_str(), tail_syls.len() as u8, 1).is_empty()
                                            || !s.lookup_py(k2.as_str(), 2, 1).is_empty()
                                    });
                                if has_cn_word {
                                    split_at = cand_split;
                                    break;
                                }
                            }
                        }
                    }
                    split_at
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
    ) -> BuildAllCandidatesResult {
        if self.raw_buffer.is_empty() {
            return (String::new(), Vec::new(), Vec::new(), None);
        }
        // Skip caching in Japanese Bunsetsu clause mode (already an O(1) vec copy).
        if self.is_ja_mode && !self.ja_clauses.is_empty() {
            return self.build_all_candidates_uncached(settings);
        }
        let settings_fp = settings_decode_fingerprint(settings);
        let day_epoch = crate::evolution::today_epoch_day();
        {
            let cache = self.cand_cache.borrow();
            if let Some(entry) = cache.as_ref() {
                let k = &entry.key;
                if k.state_epoch == self.cand_cache_epoch
                    && k.settings_fp == settings_fp
                    && k.day_epoch == day_epoch
                    && k.raw_is_t9 == self.raw_is_t9
                    && k.is_ja_mode == self.is_ja_mode
                    && k.is_traditional == self.is_traditional
                    && k.is_ascii_mode == self.is_ascii_mode
                    && k.chaifen_on == self.chaifen_on
                    && k.continuous_candidates == self.continuous_candidates
                    && k.mobile_en_composing == self.mobile_en_composing
                    && k.ephemeral_no_learn == self.ephemeral_no_learn
                    && k.accent_mode == self.accent_mode
                    && k.emoji_suppressed_for_game == self.emoji_suppressed_for_game
                    && k.raw_buffer == self.raw_buffer
                    && k.active_app_key == self.active_app_key
                    && k.last_committed_word == self.effective_last_word()
                    && k.recent_context == self.recent_context
                    && k.editor_context == self.editor_context
                {
                    return entry.result.clone();
                }
            }
        }
        let result = self.build_all_candidates_uncached(settings);
        *self.cand_cache.borrow_mut() = Some(CachedAllCandidates {
            key: CandCacheKey {
                raw_buffer: self.raw_buffer.clone(),
                raw_is_t9: self.raw_is_t9,
                is_ja_mode: self.is_ja_mode,
                is_traditional: self.is_traditional,
                is_ascii_mode: self.is_ascii_mode,
                chaifen_on: self.chaifen_on,
                continuous_candidates: self.continuous_candidates,
                mobile_en_composing: self.mobile_en_composing,
                ephemeral_no_learn: self.ephemeral_no_learn,
                accent_mode: self.accent_mode,
                emoji_suppressed_for_game: self.emoji_suppressed_for_game,
                active_app_key: self.active_app_key.clone(),
                last_committed_word: self.effective_last_word().to_string(),
                recent_context: self.recent_context.clone(),
                editor_context: self.editor_context.clone(),
                settings_fp,
                day_epoch,
                state_epoch: self.cand_cache_epoch,
            },
            result: result.clone(),
        });
        result
    }

    fn build_all_candidates_uncached(
        &self,
        settings: &XingYuSettings,
    ) -> BuildAllCandidatesResult {
        let full_len = self.raw_buffer.len();
        let inp = &settings.input;

        if self.is_en_composing_active() {
            let prev_en = self.extract_prev_en_word();
            let bar = crate::en_engine::build_en_suggestions(
                &self.raw_buffer,
                prev_en.as_deref(),
                &self.user_freq,
            );
            let items = bar
                .items
                .into_iter()
                .map(|it| {
                    (
                        CandidateItem {
                            text: it.text,
                            comment: String::new(),
                            kind: it.kind.to_string(),
                            is_pinned: false,
                        },
                        full_len,
                    )
                })
                .collect();
            return (self.raw_buffer.clone(), items, Vec::new(), None);
        }

        if self.is_ja_mode {
            if !self.ja_clauses.is_empty() {
                let active = self.ja_active_clause.unwrap_or(0).min(self.ja_clauses.len() - 1);
                let preedit: String = self.ja_clauses.iter().map(|c| c.current_text()).collect();
                let items = self.ja_clauses[active]
                    .candidates
                    .iter()
                    .map(|text| {
                        (
                            CandidateItem {
                                text: text.clone(),
                                comment: String::new(),
                                kind: "native".into(),
                                is_pinned: false,
                            },
                            full_len,
                        )
                    })
                    .collect();
                return (preedit, items, Vec::new(), None);
            }
            // PERF01: Delegate to independent lazy Japanese IME module (655k Mozc Viterbi + predictive + frequency ranking)
            let emoji_allowed = inp.emoji_enabled && !self.emoji_suppressed_for_game;
            let (hira_preedit, out) =
                crate::ja_dict::build_ja_candidates(&self.raw_buffer, emoji_allowed, &self.user_freq);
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

        // R09 + R09a + F05 + R02 + NUMPAD01: Active URL/email or identifier bypasses Chinese decoding,
        // EXCEPT mixed CN+EN sentences carrying uppercase tech tokens (`woysC++xpddma`, `RTX5080xkka`),
        // and emits rich offline URL/email domain completions (all tagged `raw_url` so zero PII is learned!).
        let raw_lower = self.raw_buffer.to_ascii_lowercase();
        if inp.url_email_completion
            && !crate::is_mixed_tech_sentence(&self.raw_buffer)
            && crate::is_active_url_email_or_ident(&raw_lower, self.is_ja_mode)
        {
            let items = Self::build_url_email_candidates(&self.raw_buffer, &raw_lower, full_len);
            return (self.raw_buffer.clone(), items, Vec::new(), None);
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
            let emoji_allowed = inp.emoji_enabled && !self.emoji_suppressed_for_game;
            if !emoji_allowed && crate::contains_emoji(&text) {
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
            && (syllables.len() == 2
                || syllables.len() == 3
                || (syllables.len() == 4
                    && crate::special_modes::is_compound_surname_pair(&syllables[0], &syllables[1])))
            && all_complete_syls
            && !lead2_is_common_phrase
            && (crate::special_modes::is_common_surname_syllable(&syllables[0])
                || (syllables.len() >= 3
                    && crate::special_modes::is_compound_surname_pair(&syllables[0], &syllables[1])))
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
        let emoji_allowed = inp.emoji_enabled && !self.emoji_suppressed_for_game;
        if emoji_allowed && xiaohe_aux_suffix.is_none() && !scored.is_empty() {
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
        let shift = (mask & (1 << 0)) != 0;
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

        // Mobile-only English composing & iOS-native 3-slot autocorrect (Desktop stays direct passthrough!)
        if self.is_en_composing_active() {
            if ctrl || alt {
                return (false, None);
            }
            match keycode {
                0xFF1B => {
                    if !self.raw_buffer.is_empty() {
                        self.raw_buffer.clear();
                        self.page_no = 0;
                        self.highlighted_index = 0;
                        return (true, None);
                    }
                    self.last_en_autocorrect = None;
                    return (false, None);
                }
                0xFF08 => {
                    if !self.raw_buffer.is_empty() {
                        self.raw_buffer.pop();
                        self.page_no = 0;
                        self.highlighted_index = 0;
                        return (true, None);
                    }
                    return (false, None);
                }
                0x20 | 0xFF0D => {
                    if self.raw_buffer.is_empty() {
                        self.last_en_autocorrect = None;
                        return (false, None);
                    }
                    let raw = std::mem::take(&mut self.raw_buffer);
                    let prev_en = self.extract_prev_en_word();
                    let bar = crate::en_engine::build_en_suggestions(
                        &raw,
                        prev_en.as_deref(),
                        &self.user_freq,
                    );
                    let chosen = if bar.autocorrect_armed {
                        bar.items
                            .get(bar.highlighted_index)
                            .map(|it| it.text.clone())
                            .unwrap_or_else(|| raw.clone())
                    } else {
                        raw.clone()
                    };
                    let sep = if keycode == 0x20 { " " } else { "" };
                    self.record_en_word_commit(
                        &chosen,
                        settings.input.learn_freq,
                        settings.input.learn_new_word,
                        1,
                    );
                    if chosen != raw {
                        self.last_en_autocorrect = Some((raw, chosen.clone(), sep.to_string()));
                    } else {
                        self.last_en_autocorrect = None;
                    }
                    self.page_no = 0;
                    self.highlighted_index = 0;
                    return (true, Some(format!("{chosen}{sep}")));
                }
                _ => {}
            }
            if (0x21..=0x7E).contains(&keycode) {
                let ch = (keycode as u8) as char;
                if ch.is_ascii_alphabetic() || (ch == '\'' && !self.raw_buffer.is_empty()) {
                    // EN06: At 48-byte composing cap, auto-commit literal prefix and start fresh with `ch` (zero dropped letters!)
                    if self.raw_buffer.len() >= 48 {
                        let committed = std::mem::take(&mut self.raw_buffer);
                        self.last_en_autocorrect = None;
                        self.reset_prediction_context();
                        self.raw_buffer.push(ch);
                        self.page_no = 0;
                        self.highlighted_index = 0;
                        return (true, Some(committed));
                    }
                    self.raw_buffer.push(ch);
                    self.last_en_autocorrect = None;
                    self.page_no = 0;
                    self.highlighted_index = 0;
                    return (true, None);
                }
                if !self.raw_buffer.is_empty() {
                    let raw = std::mem::take(&mut self.raw_buffer);
                    let is_autocorrect_punct = matches!(ch, '.' | ',' | '!' | '?' | ':' | ';' | ')' | ']' | '"');
                    let chosen = if is_autocorrect_punct {
                        let prev_en = self.extract_prev_en_word();
                        let bar = crate::en_engine::build_en_suggestions(
                            &raw,
                            prev_en.as_deref(),
                            &self.user_freq,
                        );
                        if bar.autocorrect_armed {
                            bar.items
                                .get(bar.highlighted_index)
                                .map(|it| it.text.clone())
                                .unwrap_or_else(|| raw.clone())
                        } else {
                            raw.clone()
                        }
                    } else {
                        raw.clone()
                    };
                    if is_autocorrect_punct {
                        self.record_en_word_commit(
                            &chosen,
                            settings.input.learn_freq,
                            settings.input.learn_new_word,
                            1,
                        );
                        if chosen != raw {
                            self.last_en_autocorrect = Some((raw, chosen.clone(), ch.to_string()));
                        } else {
                            self.last_en_autocorrect = None;
                        }
                        if matches!(ch, '.' | '!' | '?') {
                            self.recent_context.push(ch);
                        }
                    } else {
                        self.last_en_autocorrect = None;
                        self.reset_prediction_context();
                    }
                    self.page_no = 0;
                    self.highlighted_index = 0;
                    return (true, Some(format!("{chosen}{ch}")));
                }
                self.last_en_autocorrect = None;
            }
            return (false, None);
        }

        if self.is_ascii_mode || ctrl || alt {
            return (false, None);
        }

        let page_size = settings.input.page_size.clamp(5, 9) as usize;

        // Desktop Japanese Bunsetsu (文節) Clause Conversion Mode (`Space` -> cycle, `Left/Right` -> clause,
        // `Shift+Left/Right` -> resize boundary, `Enter` -> commit all, `Esc` -> back to Hiragana!)
        if self.is_ja_mode && !self.ja_clauses.is_empty() {
            // JA04: Reuse `keypad_keycode_to_ascii` (incl. macOS 0xFFBD `=`) + handle keypad Enter (0xFF8D)!
            let eff_kc = if keycode == 0xFF8D {
                0xFF0D
            } else if let Some(ch) = crate::keypad_keycode_to_ascii(keycode) {
                ch as i32
            } else {
                keycode
            };
            let active = self.ja_active_clause.unwrap_or(0).min(self.ja_clauses.len() - 1);
            match eff_kc {
                0xFF1B => {
                    // Escape returns to Hiragana live editing (2nd Escape clears buffer)
                    self.ja_clauses.clear();
                    self.ja_active_clause = None;
                    self.page_no = 0;
                    self.highlighted_index = 0;
                    return (true, None);
                }
                0xFF08 => {
                    // Backspace exits clause mode and removes 1 char
                    self.ja_clauses.clear();
                    self.ja_active_clause = None;
                    self.raw_buffer.pop();
                    self.page_no = 0;
                    self.highlighted_index = 0;
                    return (true, None);
                }
                0xFF0D => {
                    let committed = self.commit_ja_clauses(settings);
                    return (true, Some(committed));
                }
                0xFF51 => {
                    // Left or Shift+Left
                    if shift {
                        let emoji_allowed = settings.input.emoji_enabled && !self.emoji_suppressed_for_game;
                        if crate::ja_engine::resize_bunsetsu_clause_with_raw(
                            &self.raw_buffer,
                            &mut self.ja_clauses,
                            active,
                            -1,
                            &self.user_freq,
                            emoji_allowed,
                        ) {
                            self.page_no = 0;
                            self.highlighted_index = 0;
                        }
                    } else if active > 0 {
                        let next_a = active - 1;
                        self.ja_active_clause = Some(next_a);
                        let sel = self.ja_clauses[next_a].selected;
                        self.page_no = sel / page_size;
                        self.highlighted_index = sel % page_size;
                    }
                    return (true, None);
                }
                0xFF53 => {
                    // Right or Shift+Right
                    if shift {
                        let emoji_allowed = settings.input.emoji_enabled && !self.emoji_suppressed_for_game;
                        if crate::ja_engine::resize_bunsetsu_clause_with_raw(
                            &self.raw_buffer,
                            &mut self.ja_clauses,
                            active,
                            1,
                            &self.user_freq,
                            emoji_allowed,
                        ) {
                            self.page_no = 0;
                            self.highlighted_index = 0;
                        }
                    } else if active + 1 < self.ja_clauses.len() {
                        let next_a = active + 1;
                        self.ja_active_clause = Some(next_a);
                        let sel = self.ja_clauses[next_a].selected;
                        self.page_no = sel / page_size;
                        self.highlighted_index = sel % page_size;
                    }
                    return (true, None);
                }
                0x20 | 0xFF54 => {
                    // Space / Down: cycle next candidate for active clause
                    let c = &mut self.ja_clauses[active];
                    if !c.candidates.is_empty() {
                        c.selected = (c.selected + 1) % c.candidates.len();
                        self.page_no = c.selected / page_size;
                        self.highlighted_index = c.selected % page_size;
                    }
                    return (true, None);
                }
                0xFF52 => {
                    // Up: cycle previous candidate for active clause
                    let c = &mut self.ja_clauses[active];
                    if !c.candidates.is_empty() {
                        c.selected = if c.selected == 0 {
                            c.candidates.len() - 1
                        } else {
                            c.selected - 1
                        };
                        self.page_no = c.selected / page_size;
                        self.highlighted_index = c.selected % page_size;
                    }
                    return (true, None);
                }
                0xFF55 => {
                    // PageUp
                    if self.page_no > 0 {
                        self.page_no -= 1;
                        self.highlighted_index = 0;
                        let sel = self.page_no * page_size;
                        let c = &mut self.ja_clauses[active];
                        if sel < c.candidates.len() {
                            c.selected = sel;
                        }
                    }
                    return (true, None);
                }
                0xFF56 => {
                    // PageDown
                    let c = &mut self.ja_clauses[active];
                    if (self.page_no + 1) * page_size < c.candidates.len() {
                        self.page_no += 1;
                        self.highlighted_index = 0;
                        c.selected = self.page_no * page_size;
                    }
                    return (true, None);
                }
                _ => {
                    // Typing a new letter in clause mode auto-commits current converted sentence & starts new reading;
                    // JA04: Printable ASCII punctuation/digits (including normalized keypad digits/operators!) auto-commit + append!
                    if (0x21..=0x7E).contains(&eff_kc) {
                        let ch = (eff_kc as u8) as char;
                        if ch.is_ascii_alphabetic() {
                            let committed = self.commit_ja_clauses(settings);
                            self.raw_buffer.push(ch);
                            return (true, Some(committed));
                        }
                        let mut committed = self.commit_ja_clauses(settings);
                        let tail = self
                            .map_punctuation_for_commit(ch)
                            .unwrap_or_else(|| ch.to_string());
                        committed.push_str(&tail);
                        self.reset_prediction_context();
                        return (true, Some(committed));
                    }
                    return (true, None);
                }
            }
        }

        if !self.raw_buffer.is_empty() || !self.selected_segments.is_empty() {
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
                    // D05 + R2-01: Unlock the last locked T9 syllable via `split_t9_locked_and_tail` (never `rfind('\'')`,
                    // so manual T9 `'1'` separators after digits like `"hao'84'"` never mis-parse or corrupt `raw_buffer`!):
                    // (a) `force_post_stage_t9_unlock` (`typed_after == 0 && t9_locks_after > 0`): unlock locked syllable ahead of `selected_segments.pop()`
                    // (b) `allow_trailing_t9_unlock && tail.is_empty()`: unlock trailing locked syllable when no digits follow it.
                    let (allow_trailing_t9_unlock, force_post_stage_t9_unlock) = self
                        .selected_segments
                        .last()
                        .map(|last| {
                            (
                                last.t9_locks_after > 0 || last.typed_after > 0,
                                last.typed_after == 0 && last.t9_locks_after > 0,
                            )
                        })
                        .unwrap_or((true, false));
                    if self.raw_is_t9 && self.is_t9_active(settings) {
                        let (locked_syls, tail, tail_offset) =
                            Self::split_t9_locked_and_tail(&self.raw_buffer);
                        let should_unlock = force_post_stage_t9_unlock
                            || (allow_trailing_t9_unlock && tail.is_empty());
                        if should_unlock {
                            if let Some(&last_syl) = locked_syls.last() {
                                let seg_start = tail_offset - last_syl.len() - 1;
                                let digits = pinyin_to_t9_digits(last_syl);
                                let mut restored =
                                    String::with_capacity(self.raw_buffer.len() + digits.len());
                                restored.push_str(&self.raw_buffer[..seg_start]);
                                restored.push_str(&digits);
                                restored.push_str(tail);
                                self.raw_buffer = restored;
                                if let Some(last) = self.selected_segments.last_mut() {
                                    last.t9_locks_after = last.t9_locks_after.saturating_sub(1);
                                }
                                self.page_no = 0;
                                self.highlighted_index = 0;
                                self.invalidate_cand_cache();
                                return (true, None);
                            } else if force_post_stage_t9_unlock {
                                if let Some(last) = self.selected_segments.last_mut() {
                                    last.t9_locks_after = 0;
                                }
                            }
                        }
                    }
                    // Partial-selection Backspace undo: if no new chars were typed after locking the latest
                    // prefix segment, pop that segment back into `raw_buffer` for immediate re-selection!
                    if let Some(last) = self.selected_segments.last_mut() {
                        if last.typed_after == 0 {
                            let seg = self.selected_segments.pop().unwrap();
                            self.raw_buffer.insert_str(0, &seg.consumed_raw);
                            if seg.was_t9 {
                                self.raw_is_t9 = true;
                            }
                            self.page_no = 0;
                            self.highlighted_index = 0;
                            self.invalidate_cand_cache();
                            return (true, None);
                        }
                        last.typed_after -= 1;
                    }
                    self.raw_buffer.pop();
                    if self.raw_buffer.is_empty() {
                        if let Some(seg) = self.selected_segments.pop() {
                            self.raw_buffer.insert_str(0, &seg.consumed_raw);
                            if seg.was_t9 {
                                self.raw_is_t9 = true;
                            }
                            self.invalidate_cand_cache();
                        } else {
                            self.raw_is_t9 = false;
                        }
                    }
                    self.page_no = 0;
                    self.highlighted_index = 0;
                    return (true, None);
                }
                0xFF0D => {
                    // Enter (default commit_raw; commit_first/clear handled in XingYuCore)
                    // Preserve any already-selected Chinese prefix followed by remaining raw ASCII (`我的iphone`).
                    // PR04: Raw ASCII commit breaks previous Chinese/Japanese prediction & bigram chain!
                    let mut raw = self.selected_prefix_text();
                    raw.push_str(&self.raw_buffer);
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
                if self.raw_buffer.len() >= 48 || self.total_raw_len() >= 64 {
                    return (true, None);
                }
                self.raw_is_t9 = true;
                self.raw_buffer.push((keycode as u8) as char);
                self.bump_typed_after_select();
                self.page_no = 0;
                self.highlighted_index = 0;
                return (true, None);
            }
            if keycode == b'1' as i32 && self.raw_is_t9 && !self.raw_buffer.is_empty() {
                if !self.raw_buffer.ends_with('\'') && self.raw_buffer.len() < 48 && self.total_raw_len() < 64 {
                    self.raw_buffer.push('\'');
                    self.bump_typed_after_select();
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

        // NUMPAD01: Numpad digits & operators (`XK_KP_0..9`, `.`, `+`, `-`, `*`, `/`, `=`) enter active
        // composition directly (never selecting candidates 1..9 or paging!) and pass through natively when idle!
        if let Some(kp_ch) = crate::keypad_keycode_to_ascii(keycode) {
            if !self.raw_buffer.is_empty() {
                if self.raw_is_t9 {
                    return (true, None);
                }
                if self.raw_buffer.len() < 256 && self.total_raw_len() < 256 {
                    self.raw_buffer.push(kp_ch);
                    self.bump_typed_after_select();
                    self.page_no = 0;
                    self.highlighted_index = 0;
                }
                return (true, None);
            }
            self.reset_prediction_context();
            if self.is_full_shape {
                return (true, Some(to_full_width(kp_ch).to_string()));
            }
            return (false, None);
        }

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
                    if self.raw_buffer.len() >= max_buf_len || self.total_raw_len() >= 256 {
                        return (true, None);
                    }
                    self.raw_buffer.push(ch);
                    self.bump_typed_after_select();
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
        if self.is_en_composing_active() {
            let (_, all, _, _) = self.build_all_candidates(settings);
            if let Some((chosen, _)) = all.get(index) {
                let out = chosen.text.clone();
                let delta = if index == 0 { 2 } else { 1 };
                self.record_en_word_commit(
                    &out,
                    settings.input.learn_freq,
                    settings.input.learn_new_word,
                    delta,
                );
                self.raw_buffer.clear();
                self.last_en_autocorrect = None;
                self.page_no = 0;
                self.highlighted_index = 0;
                return Some(out);
            }
            return None;
        }
        if self.is_ja_mode && !self.ja_clauses.is_empty() {
            let active = self.ja_active_clause.unwrap_or(0).min(self.ja_clauses.len() - 1);
            let page_size = settings.input.page_size.clamp(5, 9) as usize;
            if index < self.ja_clauses[active].candidates.len() {
                self.ja_clauses[active].selected = index;
                if active + 1 < self.ja_clauses.len() {
                    let next_a = active + 1;
                    self.ja_active_clause = Some(next_a);
                    let sel = self.ja_clauses[next_a].selected;
                    self.page_no = sel / page_size;
                    self.highlighted_index = sel % page_size;
                    return None;
                }
                let committed = self.commit_ja_clauses(settings);
                return Some(committed);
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
            // R26-26: Separate unclamped wall clock (for 10s/15s/20s interactive windows) from clamped
            // persistence clock (`now_ms`, monotonically >= `cleared_at_ms` and any tombstone on `out_simp`)!
            let wall_ms = chrono::Utc::now().timestamp_millis();
            let now_ms = self
                .evolution
                .try_next_mutation_ts_for_words(&[&out_simp])
                .unwrap_or(crate::evolution::MAX_VALID_EPOCH_MS);
            let now_day = crate::evolution::epoch_day_from_ms(now_ms).max(1);

            // Commercial partial-selection staging: hold partial prefix in preedit (do NOT commit or learn yet)
            // so pressing Backspace cleanly restores the consumed pinyin for re-selection!
            if !is_full_consume && chosen_kind != "raw_url" {
                let skipped_top1_simp = if index > 0 {
                    top1_info.as_ref().and_then(|(top1_text, top1_cons)| {
                        let top1_simp = to_simplified_lookup_key(top1_text);
                        if *top1_cons == consumed
                            && top1_simp != out_simp
                            && crate::evolution::is_safe_cjk_word(&top1_simp)
                            && crate::evolution::is_safe_cjk_word(&out_simp)
                        {
                            Some(top1_simp)
                        } else {
                            None
                        }
                    })
                } else {
                    None
                };
                self.selected_segments.push(SelectedSegment {
                    text: out,
                    consumed_raw: raw_before[..consumed].to_string(),
                    was_t9: self.raw_is_t9,
                    can_evolve,
                    can_learn_freq: !self.ephemeral_no_learn && settings.input.learn_freq,
                    consumed_syls,
                    out_simp,
                    skipped_top1_simp,
                    was_non_top1: index > 0,
                    typed_after: 0,
                    t9_locks_after: 0,
                    origin_ms: now_ms,
                });
                self.raw_buffer.drain(..consumed);
                self.page_no = 0;
                self.highlighted_index = 0;
                self.invalidate_cand_cache();
                return None;
            }

            // Full consumption (final segment or single-step commit): flush any staged prefix segments
            // together with the final selection in ONE atomic commit & unified learning update!
            let staged = std::mem::take(&mut self.selected_segments);
            if !staged.is_empty() {
                // D06: Explicitly invalidate candidate cache even when ephemeral/raw_url skips learning!
                self.invalidate_cand_cache();
            }
            let mut full_out = String::new();
            let mut staged_all_evolve = !staged.is_empty();
            let mut staged_syls: Vec<String> = Vec::new();
            let mut staged_text_simp = String::new();
            let mut staged_origin_ms: i64 = 0;
            if !staged.is_empty() {
                self.pending_retype = None;
                for seg in &staged {
                    full_out.push_str(&seg.text);
                    if !seg.can_learn_freq {
                        // D02: A staged segment marked non-learnable by forget/clear/ephemeral MUST NOT
                        // resurrect into user_freq or form a post-tombstone bigram chain!
                        staged_all_evolve = false;
                        self.last_committed_word.clear();
                        self.last_committed_ms = 0;
                        self.recent_context.clear();
                        self.editor_context.clear();
                        self.last_committed_learnable = false;
                        continue;
                    }
                    if seg.can_evolve
                        && !self.ephemeral_no_learn
                        && settings.input.learn_freq
                        && settings.input.learn_new_word
                        && !seg.consumed_syls.is_empty()
                        && seg.consumed_syls.len() == seg.out_simp.chars().count()
                    {
                        let seg_py = seg.consumed_syls.join(" ");
                        if seg.was_non_top1 {
                            if let Some(ref top1_simp) = seg.skipped_top1_simp {
                                let _ = self.record_learned_demotion(&seg_py, top1_simp, 1, now_day);
                                let _ = self.clear_learned_demotion(&seg_py, &seg.out_simp);
                                self.record_freq_delta(&seg.text, 1, settings.input.learn_freq);
                            }
                        } else {
                            let _ = self.clear_learned_demotion(&seg_py, &seg.out_simp);
                        }
                        if crate::evolution::is_safe_cjk_word(&seg.out_simp) {
                            if staged_origin_ms == 0 {
                                staged_origin_ms = seg.origin_ms;
                            }
                            staged_syls.extend(seg.consumed_syls.iter().cloned());
                            staged_text_simp.push_str(&seg.out_simp);
                        } else {
                            staged_all_evolve = false;
                        }
                    } else {
                        staged_all_evolve = false;
                    }
                    self.record_external_commit_inner(
                        &seg.text,
                        settings.input.learn_freq,
                        settings.input.learn_new_word,
                        false,
                    );
                }
            }
            full_out.push_str(&out);

            // EVO02: Implicit negative feedback (non-Top-1 pick on same full-code span) & Backspace-retype correction
            if can_evolve && !consumed_syls.is_empty() && consumed_syls.len() == out_simp.chars().count() {
                let py_key = consumed_syls.join(" ");
                // 1. Check Backspace-undo + immediate retype correction (only for clean single-step commits)
                if staged.is_empty() {
                    if let Some((ref pen_py, ref erased_word, pen_wall_ms)) = self.pending_retype.clone() {
                        if wall_ms.saturating_sub(pen_wall_ms) <= 20_000 && pen_py == &py_key && erased_word != &out_simp {
                            let _ = self.record_learned_demotion(&py_key, erased_word, 3, now_day);
                            self.record_freq_delta(&out, 3, settings.input.learn_freq);
                            if crate::evolution::is_safe_cjk_phrase(&out_simp) {
                                let _ = self.record_learned_phrase(&py_key, &out_simp, 2, now_day);
                            }
                        }
                        self.pending_retype = None;
                    }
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
                            let _ = self.record_learned_demotion(&py_key, &top1_simp, 1, now_day);
                            let _ = self.clear_learned_demotion(&py_key, &out_simp);
                            // Extra +1 boost so non-Top-1 choice climbs decisively
                            self.record_freq_delta(&out, 1, settings.input.learn_freq);
                        }
                    }
                } else {
                    let _ = self.clear_learned_demotion(&py_key, &out_simp);
                }
            } else {
                self.pending_retype = None;
            }

            // RAW01: Never learn raw URL/email/identifier strings (which may carry auth tokens!)
            // into user_freq, user_bigrams, or next-word predictions; reset prediction chain!
            if chosen_kind == "raw_url" {
                self.last_committed_word.clear();
                self.last_committed_ms = 0;
                self.recent_context.clear();
                self.editor_context.clear();
                self.last_committed_learnable = false;
                self.reset_volatile_evolution_session();
            } else {
                // D15: Defer async flush until AFTER EVO03 below so freq, bigrams, and evolution flush atomically together!
                self.record_external_commit_inner(&out, settings.input.learn_freq, settings.input.learn_new_word, false);
            }

            // EVO03 + R24-08: Auto-Phrase Synthesis from multi-segment staged commits AND rapid sequential commits (<=10s),
            // stamping each synthesized phrase with the earliest contributing segment's commit timestamp (`origin_ts_ms`)!
            if can_evolve
                && !consumed_syls.is_empty()
                && consumed_syls.len() == out_simp.chars().count()
                && crate::evolution::is_safe_cjk_word(&out_simp)
            {
                if staged_all_evolve && !staged_text_simp.is_empty() {
                    staged_syls.extend(consumed_syls.iter().cloned());
                    staged_text_simp.push_str(&out_simp);
                    let synth_word = staged_text_simp;
                    let synth_syls = staged_syls;
                    let origin_ts = if staged_origin_ms > 0 {
                        staged_origin_ms
                    } else {
                        now_ms
                    };
                    let synth_py = synth_syls.join(" ");
                    if crate::evolution::is_safe_cjk_phrase(&synth_word) {
                        let _ = self.record_learned_phrase_with_origin(
                            &synth_py,
                            &synth_word,
                            2,
                            now_day,
                            origin_ts,
                        );
                    }
                    self.prev_commit_syls = synth_syls;
                    self.prev_commit_word = synth_word.clone();
                    self.prev_commit_wall_ms = wall_ms;
                    self.prev_commit_ms = now_ms;
                    self.prev_commit_origin_ms = origin_ts;
                    self.last_commit_trace = Some(LastCommitTrace {
                        full_py: synth_py,
                        word_simp: synth_word.clone(),
                        char_len: synth_word.chars().count(),
                        at_wall_ms: wall_ms,
                        backspaces_seen: 0,
                    });
                } else if staged.is_empty() {
                    // Check sequential commit synthesis within 10s (unclamped wall clock — `R26-26`!)
                    if !self.prev_commit_word.is_empty()
                        && wall_ms.saturating_sub(self.prev_commit_wall_ms) <= 10_000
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
                            let origin_ts = if self.prev_commit_origin_ms > 0 {
                                self.prev_commit_origin_ms
                            } else {
                                self.prev_commit_ms
                            };
                            let _ = self.record_learned_phrase_with_origin(
                                &combined_py,
                                &combined_word,
                                1,
                                now_day,
                                origin_ts,
                            );
                        }
                    }
                    let full_py = consumed_syls.join(" ");
                    self.prev_commit_syls = consumed_syls;
                    self.prev_commit_word = out_simp.clone();
                    self.prev_commit_wall_ms = wall_ms;
                    self.prev_commit_ms = now_ms;
                    self.prev_commit_origin_ms = now_ms;
                    self.last_commit_trace = Some(LastCommitTrace {
                        full_py,
                        word_simp: out_simp.clone(),
                        char_len: out_simp.chars().count(),
                        at_wall_ms: wall_ms,
                        backspaces_seen: 0,
                    });
                } else {
                    self.prev_commit_syls.clear();
                    self.prev_commit_word.clear();
                    self.prev_commit_ms = 0;
                    self.prev_commit_origin_ms = 0;
                    self.last_commit_trace = None;
                }
            } else {
                self.partial_syls.clear();
                self.partial_text.clear();
                self.partial_origin_ms = 0;
                self.prev_commit_syls.clear();
                self.prev_commit_word.clear();
                self.prev_commit_ms = 0;
                self.prev_commit_origin_ms = 0;
                self.last_commit_trace = None;
            }

            self.maybe_enqueue_async_flush();
            self.clear();
            return Some(full_out);
        }
        None
    }

    /// NUMPAD01: Build candidate #1 (exact raw input) followed by relevant offline email/URL completions.
    /// Every candidate carries `kind: "raw_url"` so zero email/URL/account strings ever enter learning tables.
    pub(crate) fn build_url_email_candidates(
        raw: &str,
        raw_lower: &str,
        full_len: usize,
    ) -> Vec<(CandidateItem, usize)> {
        const EMAIL_DOMAINS: &[&str] = &[
            "qq.com",
            "icloud.com",
            "gmail.com",
            "163.com",
            "outlook.com",
            "foxmail.com",
            "126.com",
            "sina.com",
            "hotmail.com",
            "yahoo.com",
            "live.com",
            "me.com",
            "yeah.net",
            "139.com",
            "189.cn",
        ];
        const URL_TLDS: &[&str] = &[
            "com", "cn", "org", "net", "io", "dev", "com.cn", "edu.cn", "gov.cn", "app", "ai", "me",
            "co", "jp", "tw", "hk",
        ];
        const KNOWN_FINAL_EXTS: &[&str] = &[
            "com", "cn", "org", "net", "io", "dev", "edu", "gov", "app", "ai", "me", "co", "jp",
            "tw", "hk", "md", "rs", "ts", "tsx", "js", "jsx", "py", "json", "yaml", "yml", "toml",
            "txt", "html", "css", "swift", "kt", "cpp", "c", "h", "hpp", "plist", "xml", "sql",
            "sh", "ps1", "exe", "dll", "dmg", "apk", "ipa", "zip", "tar", "gz", "pdf", "png",
            "jpg", "jpeg", "webp", "svg",
        ];

        let mut suggestions: Vec<String> = Vec::new();
        let mut push_sug = |s: String| {
            if s != raw && !suggestions.iter().any(|x| x == &s) && suggestions.len() < 8 {
                suggestions.push(s);
            }
        };

        if let Some((local, dom_prefix)) = raw.split_once('@') {
            if !local.is_empty() && !dom_prefix.contains('/') && !dom_prefix.contains('@') {
                let dp_low = dom_prefix.to_ascii_lowercase();
                for &dom in EMAIL_DOMAINS {
                    if dom.starts_with(&dp_low) {
                        push_sug(format!("{local}@{dom}"));
                    }
                }
            }
        } else if let Some(host_after_scheme) = raw_lower
            .strip_prefix("https://")
            .or_else(|| raw_lower.strip_prefix("http://"))
            .or_else(|| raw_lower.strip_prefix("www."))
        {
            if host_after_scheme.len() >= 2
                && !host_after_scheme.contains('/')
                && !host_after_scheme.contains(':')
                && host_after_scheme.bytes().any(|b| b.is_ascii_alphabetic())
            {
                if raw.ends_with('.') {
                    for &tld in &URL_TLDS[..6] {
                        push_sug(format!("{raw}{tld}"));
                    }
                } else if let Some((_before_dot, after_dot)) = host_after_scheme.rsplit_once('.') {
                    if !KNOWN_FINAL_EXTS.contains(&after_dot) {
                        let base_end = raw.len().saturating_sub(after_dot.len());
                        let base = &raw[..base_end];
                        for &tld in URL_TLDS {
                            if tld.starts_with(after_dot) {
                                push_sug(format!("{base}{tld}"));
                            }
                        }
                    }
                } else {
                    for &tld in &URL_TLDS[..6] {
                        push_sug(format!("{raw}.{tld}"));
                    }
                }
            }
        } else if raw.ends_with('.')
            && raw.len() >= 2
            && !raw.contains('/')
            && !raw.contains(':')
            && !raw.bytes().any(|b| b.is_ascii_uppercase())
            && raw[..raw.len() - 1]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        {
            for &tld in &URL_TLDS[..6] {
                push_sug(format!("{raw}{tld}"));
            }
        } else if (3..=48).contains(&raw.len())
            && raw.as_bytes()[0].is_ascii_alphanumeric()
            && !raw.bytes().any(|b| b.is_ascii_uppercase())
            && raw
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
            && raw.bytes().any(|b| b.is_ascii_alphabetic())
        {
            let already_has_known_ext = raw_lower
                .rsplit_once('.')
                .is_some_and(|(_, ext)| KNOWN_FINAL_EXTS.contains(&ext));
            if !already_has_known_ext {
                for &dom in &EMAIL_DOMAINS[..6] {
                    push_sug(format!("{raw}@{dom}"));
                }
                if !raw.contains('.') && !raw.contains('_') && !raw.contains('+') {
                    push_sug(format!("{raw}.com"));
                }
            }
        }

        let badge = if !suggestions.is_empty() || raw.contains('@') || raw_lower.contains("://") || raw_lower.starts_with("www.") {
            "网址/邮箱"
        } else {
            ""
        };
        let mut out = Vec::with_capacity(1 + suggestions.len());
        out.push((
            CandidateItem {
                text: raw.to_string(),
                comment: badge.to_string(),
                kind: "raw_url".into(),
                is_pinned: false,
            },
            full_len,
        ));
        for s in suggestions {
            out.push((
                CandidateItem {
                    text: s,
                    comment: String::new(),
                    kind: "raw_url".into(),
                    is_pinned: false,
                },
                full_len,
            ));
        }
        out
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

        // Mobile English 3-slot bar & Japanese Bunsetsu clause mode (JA03) preserve exact native candidate indices
        // without whole-buffer pin/delete/custom-phrase shuffling so `clause.selected` == UI highlight == Enter commit 1:1!
        if self.is_en_composing_active() || (self.is_ja_mode && !self.ja_clauses.is_empty()) {
            let mut cands = Vec::with_capacity(all.len());
            let mut srcs = Vec::with_capacity(all.len());
            for (idx, (item, _)) in all.into_iter().enumerate() {
                cands.push(item);
                srcs.push(CandidateSource::Rime(idx));
            }
            return (preedit, cands, srcs, Vec::new());
        }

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
        let eff_emoji = settings.input.emoji_enabled && !self.emoji_suppressed_for_game;
        for (rank, phrase_item) in custom_phrases.iter().take(8) {
            if phrase_item.text.len() > MAX_CANDIDATE_TEXT_BYTES {
                continue;
            }
            if !eff_emoji && crate::contains_emoji(&phrase_item.text) {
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
            if !eff_emoji && crate::contains_emoji(&ai.text) {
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
                    is_en_composing: false,
                    en_autocorrect_armed: false,
                    ja_clauses: Vec::new(),
                    ja_active_clause: -1,
                    chaifen_active: false,
                    preedit: format!("变音字母{filter_hint}  (输字母筛选 / 1-9选字 / Esc取消)"),
                    raw_input: "/ac".into(),
                    selected_prefix: String::new(),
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
                    rime_active: false,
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
                    is_en_composing: false,
                    en_autocorrect_armed: false,
                    ja_clauses: Vec::new(),
                    ja_active_clause: -1,
                    chaifen_active: false,
                    preedit: String::new(),
                    raw_input: String::new(),
                    selected_prefix: String::new(),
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
                    rime_active: false,
                },
                Vec::new(),
                "123456789".to_string(),
            );
        }

        let (preedit, merged_cands, merged_sources, t9_syllables) =
            self.build_merged_candidates(settings, prefs, ai_candidates, custom_phrases);

        // Mobile continuous mode delivers ALL candidates (up to 160) in one stream for infinite vertical/horizontal scroll;
        // Desktop keeps clean pagination (`page_size = 5..=9`).
        // JA03: In Bunsetsu clause mode, derive page_no & highlighted_index directly from active clause's `selected`
        // so live page_size changes (e.g. 5 -> 9) ALWAYS keep UI highlight and Enter commit 100% synchronized!
        let ja_clause_selected = if self.is_ja_mode && !self.ja_clauses.is_empty() && !merged_cands.is_empty() {
            let act = self.ja_active_clause.unwrap_or(0).min(self.ja_clauses.len() - 1);
            Some(self.ja_clauses[act].selected.min(merged_cands.len() - 1))
        } else {
            None
        };
        let (eff_page_no, start, end, is_last_page) = if self.continuous_candidates {
            (0usize, 0usize, merged_cands.len(), true)
        } else {
            // UI01: Clamp page_no to valid last page whenever deletions shrink the candidate list!
            let max_page = merged_cands.len().saturating_sub(1) / page_size;
            let eff_page_no = ja_clause_selected
                .map(|sel| sel / page_size)
                .unwrap_or(self.page_no)
                .min(max_page);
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

        let is_en_composing = self.is_en_composing_active() && !self.raw_buffer.is_empty();
        let en_autocorrect_armed = is_en_composing
            && candidates
                .get(1)
                .is_some_and(|c| c.kind == "en_autocorrect");
        let hi = if is_en_composing {
            if en_autocorrect_armed { 1 } else { 0 }
        } else if let Some(sel) = ja_clause_selected {
            let local_sel = sel.saturating_sub(start);
            local_sel.min(candidates.len().saturating_sub(1))
        } else {
            self.highlighted_index
                .min(candidates.len().saturating_sub(1))
        };
        let (ja_clauses, ja_active_clause) = if self.is_ja_mode && !self.ja_clauses.is_empty() {
            let act = self.ja_active_clause.unwrap_or(0).min(self.ja_clauses.len() - 1) as i32;
            (
                self.ja_clauses
                    .iter()
                    .map(|c| c.current_text().to_string())
                    .collect(),
                act,
            )
        } else {
            (Vec::new(), -1)
        };

        let tail_preedit = if preedit.is_empty() {
            self.raw_buffer.clone()
        } else {
            preedit
        };
        let locked_prefix = self.selected_prefix_text();
        let final_preedit = if locked_prefix.is_empty() {
            tail_preedit
        } else {
            format!("{locked_prefix}{tail_preedit}")
        };
        let cursor_pos = final_preedit.len() as i32;

        let is_raw_passthrough = !is_en_composing
            && !self.raw_buffer.is_empty()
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
                is_en_composing,
                en_autocorrect_armed,
                ja_clauses,
                ja_active_clause,
                chaifen_active: self.chaifen_on,
                preedit: final_preedit,
                raw_input: self.raw_buffer.clone(),
                selected_prefix: locked_prefix,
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
                rime_active: false,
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

        // TEST01: Commercial partial-selection staging ("womingtian" -> select "我" stages in preedit, leaves "mingtian",
        // Backspace cleanly restores "womingtian" for re-selection, and finishing "明天" commits "我明天" atomically!)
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
        assert_eq!(committed, None, "partial selection must stage in preedit instead of committing immediately");
        assert_eq!(eng.raw_input(), "mingtian");
        let (staged_snap, _, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        assert!(
            staged_snap.preedit.starts_with('我'),
            "staged preedit must show locked '我' prefix, got {:?}",
            staged_snap.preedit
        );
        // Backspace immediately pops '我' back into raw_input ("womingtian")
        let (bs_handled, bs_commit) = eng.process_key(0xFF08, 0, &s);
        assert!(bs_handled && bs_commit.is_none());
        assert_eq!(eng.raw_input(), "womingtian");
        assert!(!eng.has_selected_segments());
        // Re-select '我' then finish '明天' -> atomic commit "我明天"
        let (re_snap, re_src, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        let re_idx = re_snap.candidates.iter().position(|c| c.text == "我").unwrap();
        let CandidateSource::Rime(re_abs) = re_src[re_idx] else { panic!() };
        assert_eq!(eng.select_candidate_on_page(re_abs, &s), None);
        let (tail_snap, tail_src, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        let mt_idx = tail_snap
            .candidates
            .iter()
            .position(|c| c.text == "明天")
            .expect("tail 'mingtian' must contain '明天'");
        let CandidateSource::Rime(mt_abs) = tail_src[mt_idx] else { panic!() };
        assert_eq!(eng.select_candidate_on_page(mt_abs, &s).as_deref(), Some("我明天"));
        assert!(eng.raw_input().is_empty());
        assert!(!eng.has_selected_segments());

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

    #[test]
    fn cand_cache_hits_and_invalidates_cleanly_on_mutations() {
        let dir = std::env::temp_dir().join(format!("xy_cand_cache_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut eng = BuiltinEngine::new(&dir);
        let mut s = XingYuSettings::default();
        s.input.input_mode = "quanpin".into();
        s.input.emoji_enabled = true;

        for ch in "kaixin".chars() {
            let _ = eng.process_key(ch as i32, 0, &s);
        }
        let first = eng.build_all_candidates(&s);
        assert!(eng.cand_cache.borrow().is_some(), "cache must populate on first decode");
        let second = eng.build_all_candidates(&s);
        assert_eq!(first.0, second.0);
        assert_eq!(first.1.len(), second.1.len());
        assert_eq!(first.1[0].0.text, second.1[0].0.text);

        // Mutating settings (emoji toggle) MUST miss stale cache immediately
        s.input.emoji_enabled = false;
        let no_emoji = eng.build_all_candidates(&s);
        assert!(
            no_emoji.1.iter().all(|(c, _)| !crate::contains_emoji(&c.text)),
            "disabling emoji must bypass/refresh candidate cache immediately"
        );

        // Mutating traditional flag MUST miss stale cache immediately
        eng.set_option("s2tw", true);
        let trad = eng.build_all_candidates(&s);
        assert_eq!(trad.1[0].0.text, "開心");
        eng.set_option("s2tw", false);

        // Mutating user_freq MUST invalidate cache so a boosted candidate overtakes #1 immediately
        let alt_word = first
            .1
            .iter()
            .skip(1)
            .find(|(c, _)| c.text != "开心" && c.text.chars().count() == 2 && c.text.chars().all(is_cjk_unified_ideograph))
            .map(|(c, _)| c.text.clone())
            .expect("expected a second 2-char CJK candidate for kaixin");
        let _ = eng.record_freq_delta(&alt_word, 200, true);
        assert!(eng.cand_cache.borrow().is_none(), "record_freq_delta must invalidate candidate cache");
        let after_learn = eng.build_all_candidates(&s);
        assert_eq!(after_learn.1[0].0.text, alt_word);

        // Mutating learned OOV phrases MUST invalidate cache immediately too
        let today = crate::evolution::today_epoch_day().max(1);
        assert!(eng.record_learned_phrase("kai xin", "开鑫", 10, today));
        assert!(eng.cand_cache.borrow().is_none(), "record_learned_phrase must invalidate candidate cache");
        let after_oov = eng.build_all_candidates(&s);
        assert!(after_oov.1.iter().any(|(c, _)| c.text == "开鑫"));

        // Toggling ephemeral_no_learn / last_committed_word MUST bypass stale cache key cleanly
        eng.set_option("ascii_mode", true);
        eng.set_mobile_en_composing(true);
        eng.raw_buffer = "hell".into();
        let en_normal = eng.build_all_candidates(&s);
        assert!(en_normal.1.iter().any(|(c, _)| c.text == "hello"));
        eng.set_ephemeral_no_learn(true);
        let en_ephem = eng.build_all_candidates(&s);
        assert_ne!(en_normal.1.len(), en_ephem.1.len());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn partial_selection_staging_backspace_reselect_and_edge_cases() {
        let mut eng = test_engine();
        let s = XingYuSettings::default();
        let prefs = CandidatePrefStore::default();

        // 1. Multi-segment selection ("jintiantianqizhenhao" -> "今天" -> "天气" -> Backspace x2 -> undo cleanly!)
        for ch in "jintiantianqizhenhao".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        let (snap1, src1, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        let jt_idx = snap1
            .candidates
            .iter()
            .position(|c| c.text == "今天")
            .expect("expected partial '今天'");
        let CandidateSource::Rime(jt_abs) = src1[jt_idx] else { panic!() };
        assert_eq!(eng.select_candidate_on_page(jt_abs, &s), None);
        assert_eq!(eng.raw_input(), "tianqizhenhao");
        let (snap2, src2, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        assert!(snap2.preedit.starts_with("今天"), "preedit={:?}", snap2.preedit);
        let tq_idx = snap2
            .candidates
            .iter()
            .position(|c| c.text == "天气")
            .expect("expected partial '天气'");
        let CandidateSource::Rime(tq_abs) = src2[tq_idx] else { panic!() };
        assert_eq!(eng.select_candidate_on_page(tq_abs, &s), None);
        assert_eq!(eng.raw_input(), "zhenhao");
        let (snap3, _, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        assert!(snap3.preedit.starts_with("今天天气"), "preedit={:?}", snap3.preedit);

        // Backspace #1 pops "天气" -> restores "tianqizhenhao" while keeping "今天"
        assert_eq!(eng.process_key(0xFF08, 0, &s), (true, None));
        assert_eq!(eng.raw_input(), "tianqizhenhao");
        assert_eq!(eng.selected_prefix_text(), "今天");
        // Backspace #2 pops "今天" -> restores full "jintiantianqizhenhao"
        assert_eq!(eng.process_key(0xFF08, 0, &s), (true, None));
        assert_eq!(eng.raw_input(), "jintiantianqizhenhao");
        assert!(!eng.has_selected_segments());
        // Undone selections MUST NOT have leaked into user_freq!
        assert_eq!(eng.user_freq.get("今天").copied().unwrap_or(0), 0);
        assert_eq!(eng.user_freq.get("天气").copied().unwrap_or(0), 0);
        // Backspace #3 now deletes trailing 'o' normally
        assert_eq!(eng.process_key(0xFF08, 0, &s), (true, None));
        assert_eq!(eng.raw_input(), "jintiantianqizhenha");

        // 2. Typing extra characters AFTER locking a prefix: Backspace deletes newly typed chars FIRST, then pops segment!
        eng.clear();
        for ch in "jintianma".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        let (sp, sr, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        let j_i = sp.candidates.iter().position(|c| c.text == "今天").unwrap();
        let CandidateSource::Rime(j_abs) = sr[j_i] else { panic!() };
        assert_eq!(eng.select_candidate_on_page(j_abs, &s), None);
        assert_eq!(eng.raw_input(), "ma");
        eng.process_key(b'n' as i32, 0, &s);
        eng.process_key(b'e' as i32, 0, &s);
        assert_eq!(eng.raw_input(), "mane");
        assert_eq!(eng.process_key(0xFF08, 0, &s), (true, None));
        assert_eq!(eng.raw_input(), "man");
        assert_eq!(eng.selected_prefix_text(), "今天");
        assert_eq!(eng.process_key(0xFF08, 0, &s), (true, None));
        assert_eq!(eng.raw_input(), "ma");
        assert_eq!(eng.selected_prefix_text(), "今天");
        assert_eq!(eng.process_key(0xFF08, 0, &s), (true, None));
        assert_eq!(eng.raw_input(), "jintianma");
        assert!(!eng.has_selected_segments());

        // 3. Enter (commit_raw) preserves locked Chinese prefix + raw ASCII tail ("我的tianqi")
        eng.clear();
        for ch in "wodetianqi".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        let (sp_w, sr_w, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        let wd_i = sp_w.candidates.iter().position(|c| c.text == "我的").unwrap();
        let CandidateSource::Rime(wd_abs) = sr_w[wd_i] else { panic!() };
        assert_eq!(eng.select_candidate_on_page(wd_abs, &s), None);
        assert_eq!(eng.raw_input(), "tianqi");
        let (ent_ok, ent_out) = eng.process_key(0xFF0D, 0, &s);
        assert!(ent_ok);
        assert_eq!(ent_out.as_deref(), Some("我的tianqi"));
        assert!(!eng.is_composing());

        // 4. Escape clears BOTH locked prefix and remaining raw buffer with zero commit!
        eng.clear();
        for ch in "womingtian".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        let (sp_e, sr_e, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        let wo_i = sp_e.candidates.iter().position(|c| c.text == "我").unwrap();
        let CandidateSource::Rime(wo_abs) = sr_e[wo_i] else { panic!() };
        assert_eq!(eng.select_candidate_on_page(wo_abs, &s), None);
        assert_eq!(eng.process_key(0xFF1B, 0, &s), (true, None));
        assert!(!eng.is_composing());
        assert!(!eng.has_selected_segments());
        assert!(eng.raw_input().is_empty());
    }

    #[test]
    fn partial_selection_blind_review_regressions_d02_d05_d06() {
        let mut eng = test_engine();
        let mut s = XingYuSettings::default();
        let prefs = CandidatePrefStore::default();

        // D02 + D06: Ephemeral staged prefix invalidates cand_cache, updates effective_last_word,
        // and NEVER leaks into user_freq or last_committed_word even if ephemeral turns off before final commit!
        eng.set_ephemeral_no_learn(true);
        for ch in "wodetianqi".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        let _ = eng.build_all_candidates(&s);
        assert!(eng.cand_cache.borrow().is_some());
        let (sp1, sr1, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        let wd_idx = sp1.candidates.iter().position(|c| c.text == "我的").unwrap();
        let CandidateSource::Rime(wd_abs) = sr1[wd_idx] else { panic!() };
        assert_eq!(eng.select_candidate_on_page(wd_abs, &s), None);
        assert!(eng.cand_cache.borrow().is_none(), "D06: staging prefix must invalidate cand_cache");
        assert_eq!(eng.effective_last_word(), "我的");
        assert!(eng.last_committed_word.is_empty());
        // Disable ephemeral mode mid-sentence (simulating focus/profile transition), then finish "天气"
        eng.set_ephemeral_no_learn(false);
        let (sp2, sr2, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        assert_eq!(sp2.selected_prefix, "我的");
        let tq_idx = sp2.candidates.iter().position(|c| c.text == "天气").unwrap();
        let CandidateSource::Rime(tq_abs) = sr2[tq_idx] else { panic!() };
        assert_eq!(eng.select_candidate_on_page(tq_abs, &s).as_deref(), Some("我的天气"));
        assert_eq!(
            eng.user_freq.get("我的").copied().unwrap_or(0),
            0,
            "D02: ephemeral staged prefix must NEVER learn on final commit"
        );
        assert!(
            eng.user_bigrams.get("我的").is_none(),
            "D02: non-learnable staged prefix must NOT form a bigram with following segment"
        );
        assert!(
            !eng.evolution
                .phrases
                .get("wo de tian qi")
                .map(|list| list.iter().any(|p| p.word == "我的天气"))
                .unwrap_or(false),
            "D02: non-learnable staged prefix must NOT synthesize an OOV phrase"
        );
        assert_eq!(eng.last_committed_word, "天气");

        // D02b: Clearing volatile evolution session (clear/forget barrier) revokes learnability of staged segments
        eng.clear();
        for ch in "jintiantianqi".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        let (sp_c, sr_c, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        let jt_i = sp_c.candidates.iter().position(|c| c.text == "今天").unwrap();
        let CandidateSource::Rime(jt_abs) = sr_c[jt_i] else { panic!() };
        assert_eq!(eng.select_candidate_on_page(jt_abs, &s), None);
        eng.reset_volatile_evolution_session();
        let (sp_c2, sr_c2, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        let tq2_i = sp_c2.candidates.iter().position(|c| c.text == "天气").unwrap();
        let CandidateSource::Rime(tq2_abs) = sr_c2[tq2_i] else { panic!() };
        assert_eq!(eng.select_candidate_on_page(tq2_abs, &s).as_deref(), Some("今天天气"));
        assert_eq!(
            eng.user_freq.get("今天").copied().unwrap_or(0),
            0,
            "D02: reset_volatile_evolution_session must revoke staged segment learnability"
        );

        // D05: T9 partial stage + post-stage syllable lock (`"tian'74"`) + Backspace ordering!
        eng.clear();
        eng.set_continuous_candidates(true);
        s.input.mobile_layout = "t9".into();
        for ch in "64426842674".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        assert!(eng.raw_is_t9);
        let (sp_t9, sr_t9, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        let t9_ni = sp_t9
            .candidates
            .iter()
            .position(|c| c.text == "你")
            .unwrap_or_else(|| {
                panic!(
                    "T9 64426842674 must offer partial '你', got {:?}",
                    sp_t9.candidates.iter().take(12).map(|c| &c.text).collect::<Vec<_>>()
                )
            });
        let CandidateSource::Rime(t9_ni_abs) = sr_t9[t9_ni] else { panic!() };
        assert_eq!(eng.select_candidate_on_page(t9_ni_abs, &s), None);
        assert_eq!(eng.selected_prefix_text(), "你");
        assert_eq!(eng.raw_input(), "426842674");
        // Lock "hao" on remaining T9 digits -> "hao'842674"
        assert!(eng.pick_t9_syllable("hao"));
        assert_eq!(eng.raw_input(), "hao'842674");
        // Backspace #1 MUST unlock "hao'" -> "426842674" while keeping "你" staged (NEVER "64hao'842674"!)
        assert_eq!(eng.process_key(0xFF08, 0, &s), (true, None));
        assert_eq!(eng.raw_input(), "426842674");
        assert_eq!(eng.selected_prefix_text(), "你");
        // Backspace #2 now pops "你" -> restores full T9 digits "64426842674" cleanly!
        assert_eq!(eng.process_key(0xFF08, 0, &s), (true, None));
        assert_eq!(eng.raw_input(), "64426842674");
        assert!(!eng.has_selected_segments());

        // R2-01: T9 manual `'1'` separator AFTER post-stage syllable lock (`"hao'84'"`) MUST NOT zero t9_locks_after or corrupt raw_buffer!
        eng.clear();
        for ch in "6442684".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        let (sp_r2, sr_r2, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        let r2_ni = sp_r2.candidates.iter().position(|c| c.text == "你").unwrap();
        let CandidateSource::Rime(r2_ni_abs) = sr_r2[r2_ni] else { panic!() };
        assert_eq!(eng.select_candidate_on_page(r2_ni_abs, &s), None);
        assert!(eng.pick_t9_syllable("hao"));
        assert_eq!(eng.raw_input(), "hao'84");
        assert_eq!(eng.process_key(b'1' as i32, 0, &s), (true, None));
        assert_eq!(eng.raw_input(), "hao'84'");
        // BS #1 deletes typed trailing '\'' while keeping "hao'" locked and "你" staged
        assert_eq!(eng.process_key(0xFF08, 0, &s), (true, None));
        assert_eq!(eng.raw_input(), "hao'84");
        assert_eq!(eng.selected_prefix_text(), "你");
        // BS #2 unlocks "hao'" -> "42684" (NEVER pops "你" into corrupt "64hao'84"!)
        assert_eq!(eng.process_key(0xFF08, 0, &s), (true, None));
        assert_eq!(eng.raw_input(), "42684");
        assert_eq!(eng.selected_prefix_text(), "你");
        // BS #3 pops "你" -> "6442684"
        assert_eq!(eng.process_key(0xFF08, 0, &s), (true, None));
        assert_eq!(eng.raw_input(), "6442684");
        assert!(!eng.has_selected_segments());

        // R2-01 case 2: Trailing '\'' already present BEFORE staging ("6442684'") -> stage "你" -> lock "hao" ("hao'84'")
        eng.clear();
        for ch in "64426841".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        assert_eq!(eng.raw_input(), "6442684'");
        let (sp_r2b, sr_r2b, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        let r2b_ni = sp_r2b.candidates.iter().position(|c| c.text == "你").unwrap();
        let CandidateSource::Rime(r2b_ni_abs) = sr_r2b[r2b_ni] else { panic!() };
        assert_eq!(eng.select_candidate_on_page(r2b_ni_abs, &s), None);
        assert!(eng.pick_t9_syllable("hao"));
        assert_eq!(eng.raw_input(), "hao'84'");
        // BS #1 unlocks "hao'" preserving trailing '\'' -> "42684'" (NEVER corrupt "64hao'84'"!)
        assert_eq!(eng.process_key(0xFF08, 0, &s), (true, None));
        assert_eq!(eng.raw_input(), "42684'");
        assert_eq!(eng.selected_prefix_text(), "你");
        // BS #2 pops "你" -> "6442684'"
        assert_eq!(eng.process_key(0xFF08, 0, &s), (true, None));
        assert_eq!(eng.raw_input(), "6442684'");
        assert!(!eng.has_selected_segments());

        // B4: Disabling learn_new_word mid-composition MUST prevent staged non-top1 demotion persistence!
        eng.clear();
        eng.set_continuous_candidates(false);
        s.input.mobile_layout = "qwerty".into();
        let prev_s = s.clone();
        for ch in "wodetianqi".chars() {
            eng.process_key(ch as i32, 0, &s);
        }
        let (sp_b4, sr_b4, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        let b4_idx = sp_b4
            .candidates
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, c)| c.text == "我的")
            .map(|(i, _)| i)
            .unwrap_or(1);
        let CandidateSource::Rime(b4_abs) = sr_b4[b4_idx] else { panic!() };
        assert_eq!(eng.select_candidate_on_page(b4_abs, &s), None);
        s.input.learn_new_word = false;
        eng.apply_settings_delta(&prev_s, &s);
        let demotions_before = eng.evolution.demotions.len();
        let (sp_b4_end, sr_b4_end, _) = eng.snapshot_with_sources(&s, &prefs, &[], &[], false, "");
        let CandidateSource::Rime(end_abs) = sr_b4_end[0] else { panic!() };
        assert!(eng.select_candidate_on_page(end_abs, &s).is_some());
        assert_eq!(
            eng.evolution.demotions.len(),
            demotions_before,
            "B4: disabling learn_new_word mid-composition must not record staged demotions"
        );
        let _ = sp_b4_end;
    }
}
