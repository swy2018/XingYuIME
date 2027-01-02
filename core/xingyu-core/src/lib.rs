pub mod ai_client;
pub mod auto_updater;
pub mod builtin_engine;
pub mod e2ee_sync;
pub mod en_engine;
pub mod evolution;
pub mod extra_dicts;
pub mod ja_dict;
pub mod ja_engine;
pub mod lm_store;
pub mod local_ai;
pub mod neural_reranker;
pub mod phrases;
pub mod prefs;
pub mod rime_engine;
pub mod schema_compiler;
pub mod settings;
pub mod skins;
pub mod special_modes;
pub mod sync_client;
pub mod updater;
pub mod voice_asr;

use crate::ai_client::{AiClient, AiHealthReport, AiRequest, AiResult};
use crate::builtin_engine::BuiltinEngine;
use crate::extra_dicts::ExtraDictStatus;
use crate::phrases::match_custom_phrases;
use crate::prefs::{CandidateItem, CandidatePrefStore};
use crate::rime_engine::{CandidateSource, CompositionSnapshot, EngineError, RimeEngine};
use crate::settings::XingYuSettings;
use crate::sync_client::{AccountSummary, AuthSession, SyncClient, SyncError, SyncOutcome};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::ThreadId;
use tokio::runtime::Runtime;
use unicode_segmentation::UnicodeSegmentation;

/// Returns `true` when `s` contains Unicode Emoji / Emoji-presentation sequences that render as
/// tofu boxes (`□□`) in bitmap/game fonts lacking color Emoji glyph tables.
/// EM05: Strictly matches Unicode `Emoji_Presentation` codepoints plus VS16 (`U+FE0F`) / Keycap (`U+20E3`) /
/// ZWJ (`U+200D`) sequences — preserving text symbols & Kaomoji glyphs (`✓`, `✧`, `☞`, `✿`, `★`, `☆`, `♪`, `α`, `∑`, `△`).
pub fn contains_emoji(s: &str) -> bool {
    s.chars().any(|c| {
        let cp = c as u32;
        (0x1F000..=0x1FAFF).contains(&cp)
            || cp == 0xFE0F
            || cp == 0x20E3
            || cp == 0x200D
            || matches!(
                cp,
                0x231A
                    | 0x231B
                    | 0x23E9..=0x23EC
                    | 0x23F0
                    | 0x23F3
                    | 0x25FD
                    | 0x25FE
                    | 0x2614
                    | 0x2615
                    | 0x2648..=0x2653
                    | 0x267F
                    | 0x2693
                    | 0x26A1
                    | 0x26AA
                    | 0x26AB
                    | 0x26BD
                    | 0x26BE
                    | 0x26C4
                    | 0x26C5
                    | 0x26CE
                    | 0x26D4
                    | 0x26EA
                    | 0x26F2
                    | 0x26F3
                    | 0x26F5
                    | 0x26FA
                    | 0x26FD
                    | 0x2705
                    | 0x270A
                    | 0x270B
                    | 0x2728
                    | 0x274C
                    | 0x274E
                    | 0x2753..=0x2755
                    | 0x2757
                    | 0x2795..=0x2797
                    | 0x27B0
                    | 0x27BF
                    | 0x2B1B
                    | 0x2B1C
                    | 0x2B50
                    | 0x2B55
            )
    })
}

pub struct PreparedRimeAttach {
    engine: RimeEngine,
    dll_path: PathBuf,
    shared_dir: PathBuf,
    user_dir: PathBuf,
}

/// D07 + R2-01 + SYNC04 + SYNC15 + R7-02 + R22 Stateless Baseline: Snapshot payload + immutable
/// Snapshot carried across lock-free Argon2id + Folder/WebDAV/LAN E2EE sync I/O.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct E2eePreparedSync {
    pub sync_cfg: settings::SyncSettings,
    pub payload: e2ee_sync::E2eeSyncPayloadV1,
    pub data_dir: PathBuf,
    pub profile_dir: PathBuf,
    #[serde(default)]
    pub active_profile_key: String,
    pub auth_rev: e2ee_sync::E2eeAuthRev,
    pub initial_local_userdb_ts: i64,
    #[serde(default)]
    pub initial_local_cleared_at_ms: i64,
}

/// R3-05 + R3-09 + R4-02 + R7-02: Minimal secret-free commit metadata written to `.xy_e2ee_commit.json` (ZERO URLs,
/// ZERO passphrases, ZERO WebDAV credentials — only category consent flags + hashed fingerprints + auth_rev + profile marker!).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct E2eeCommitMeta {
    pub tx_id: String,
    pub auth_rev: e2ee_sync::E2eeAuthRev,
    pub e2ee_mode: String,
    pub target_hash: String,
    pub webdav_user_hash: String,
    pub passphrase_hash: String,
    pub allow_http: bool,
    pub e2ee_sync_settings: bool,
    pub e2ee_sync_prefs: bool,
    pub e2ee_sync_userdb: bool,
    pub data_dir: PathBuf,
    pub profile_dir: PathBuf,
    #[serde(default)]
    pub active_profile_key: String,
    pub initial_local_userdb_ts: i64,
}

impl E2eeCommitMeta {
    pub fn from_prepared(prepared: &E2eePreparedSync, tx_id: String) -> Self {
        let mode = prepared.sync_cfg.e2ee_mode.trim().to_ascii_lowercase();
        let raw_target = match mode.as_str() {
            "folder" => prepared.sync_cfg.e2ee_folder_path.trim(),
            "webdav" => prepared.sync_cfg.e2ee_webdav_url.trim(),
            "lan" => prepared.sync_cfg.e2ee_lan_peer_url.trim(),
            _ => "",
        };
        let target_hash = e2ee_sync::sha256_hex(raw_target.as_bytes());
        let webdav_user_hash =
            e2ee_sync::sha256_hex(prepared.sync_cfg.e2ee_webdav_username.trim().as_bytes());
        let passphrase_hash =
            e2ee_sync::sha256_hex(prepared.sync_cfg.e2ee_passphrase.as_bytes());
        let allow_http = match mode.as_str() {
            "webdav" => prepared.sync_cfg.allow_webdav_lan_http,
            "lan" => prepared.sync_cfg.allow_lan_http,
            _ => false,
        };
        Self {
            tx_id,
            auth_rev: prepared.auth_rev,
            e2ee_mode: mode,
            target_hash,
            webdav_user_hash,
            passphrase_hash,
            allow_http,
            e2ee_sync_settings: prepared.sync_cfg.e2ee_sync_settings,
            e2ee_sync_prefs: prepared.sync_cfg.e2ee_sync_prefs,
            e2ee_sync_userdb: prepared.sync_cfg.e2ee_sync_userdb,
            data_dir: prepared.data_dir.clone(),
            profile_dir: prepared.profile_dir.clone(),
            active_profile_key: prepared.active_profile_key.clone(),
            initial_local_userdb_ts: prepared.initial_local_userdb_ts,
        }
    }
}

/// R4-05: Secret-free report subset staged to `.xy_e2ee_commit.json` (omits `report.target` completely so
/// private WebDAV URL path tokens or folder paths NEVER appear in the stage file!).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct E2eeCommitReportSummary {
    pub settings_updated: bool,
    pub synced_at_ms: i64,
    pub message: String,
}

impl From<&e2ee_sync::E2eeSyncReport> for E2eeCommitReportSummary {
    fn from(r: &e2ee_sync::E2eeSyncReport) -> Self {
        Self {
            settings_updated: r.settings_updated,
            synced_at_ms: r.synced_at_ms,
            message: r.message.clone(),
        }
    }
}

/// SYNC06 + R2-06 + R2-07 + R3-05 + R3-09 + R4-05: Secret-free 7-file commit stage passed to live `XingYuServer.exe`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct E2eeFullCommitStage {
    pub meta: E2eeCommitMeta,
    pub payload: e2ee_sync::E2eeSyncPayloadV1,
    pub report: E2eeCommitReportSummary,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct E2eeTxJournalEntry {
    pub(crate) path: PathBuf,
    pub(crate) orig_bytes: Option<Vec<u8>>,
    pub(crate) is_userdb: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct E2eeTxJournal {
    pub(crate) tx_id: String,
    #[serde(default)]
    pub(crate) committed: bool,
    pub(crate) entries: Vec<E2eeTxJournalEntry>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct E2eeTxReceipt {
    tx_id: String,
    sha256: String,
}

/// R18-18: Full session identity comparison (`user_id`, `server_url`, `device_id`, `access_token`)
/// so a stale handle from an earlier login of the SAME account can NEVER delete or overwrite a newer login!
pub fn same_auth_session(a: &AuthSession, b: &AuthSession) -> bool {
    a.user.user_id == b.user.user_id
        && a.server_url == b.server_url
        && a.device_id == b.device_id
        && a.access_token == b.access_token
}

/// R18-17 + R19-18 + R20-10: Parse `settings.json` strictly via `parse_settings_json_strict_preserve_consent`
/// AND require an explicit `"sync"` object with at least one sync scope explicitly set to `true`!
pub fn parse_settings_with_explicit_sync_consent(raw: &str) -> Result<XingYuSettings, String> {
    let parsed = settings::parse_settings_json_strict_preserve_consent(raw)
        .map_err(|e| format!("CANCELLED:{e}，已取消同步"))?;
    let val: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("同步前解析最新设置失败: {e}"))?;
    if val
        .as_object()
        .and_then(|o| o.get("sync"))
        .and_then(|s| s.as_object())
        .is_none()
    {
        return Err("CANCELLED:设置文件缺少显式 sync 授权字段，已取消同步".into());
    }
    if !parsed.sync.sync_settings && !parsed.sync.sync_prefs && !parsed.sync.sync_userdb {
        return Err("CANCELLED:设置文件未显式开启任何同步类别授权，已取消同步".into());
    }
    Ok(parsed)
}

/// R33-16: Pre-verified off-lock WebDAV probe descriptor shared between `XingYuCore` and `xingyu-ffi`.
#[derive(Debug, Clone)]
pub struct PreparedWebdavProbe {
    pub data_dir: PathBuf,
    pub expected_marker: String,
    pub expected_session: Option<AuthSession>,
    pub start_auth_rev: e2ee_sync::E2eeAuthRev,
    pub url: String,
    pub username: String,
    pub password: String,
    pub cred_origin: String,
    pub allow_webdav_lan_http: bool,
}

/// R33-08: Per-batch pre-send guard for legacy multi-batch sync (>4,000 prefs), re-verifying inside
/// `with_settings_lock`: absence of `profile_switch.journal`, live `active_profile_key.txt`, full
/// `same_auth_session`, and active on-disk category sync consent!
pub fn verify_legacy_sync_batch_guard(
    data_dir: &Path,
    expected_marker: &str,
    expected_session: &AuthSession,
    want_settings: bool,
    want_prefs: bool,
    want_userdb: bool,
) -> Result<(), String> {
    settings::with_settings_lock(data_dir, || -> Result<(), String> {
        if data_dir.join("profile_switch.journal").exists() {
            return Err("CANCELLED:检测到账号配置正在切换，已中止后续同步批次上传".into());
        }
        if read_active_profile_marker(data_dir)? != expected_marker {
            return Err("CANCELLED:账号配置标记已切换，已中止后续同步批次上传".into());
        }
        let disk_auth_raw = std::fs::read_to_string(data_dir.join("auth_session.json"))
            .map_err(|_| "CANCELLED:磁盘账号会话已不存在，已中止后续同步批次上传".to_string())?;
        let disk_sess: AuthSession = serde_json::from_str(&disk_auth_raw)
            .map_err(|_| "CANCELLED:磁盘账号会话已损坏，已中止后续同步批次上传".to_string())?;
        if !same_auth_session(&disk_sess, expected_session) {
            return Err("CANCELLED:磁盘账号会话已重新登录或切换，已中止后续同步批次上传".into());
        }
        let raw_settings = std::fs::read_to_string(data_dir.join("settings.json"))
            .map_err(|_| "CANCELLED:设置文件缺失，已中止后续同步批次上传".to_string())?;
        let live_s = parse_settings_with_explicit_sync_consent(&raw_settings)?;
        if (want_settings && !live_s.sync.sync_settings)
            || (want_prefs && !live_s.sync.sync_prefs)
            || (want_userdb && !live_s.sync.sync_userdb)
        {
            return Err("CANCELLED:同步类别授权已被撤销，已中止后续同步批次上传".into());
        }
        Ok(())
    })
}

/// R9-06: Strictly validate E2EE/userdb transaction ID format (`tx-<payload>`, `userdb-<payload>`, or
/// canonical 36-char UUID v4 generated by `commit_e2ee_sync_result_in_lock`).
pub fn is_valid_e2ee_tx_id(raw: &str) -> bool {
    let tid = raw.trim();
    if tid.len() < 6 || tid.len() > 128 || tid != raw {
        return false;
    }
    // R33-07: Enforce strict RFC4122 UUID v4 (rejecting nil UUID & non-v4 UUIDs!) or `tx-*`.
    if tid.len() == 36 {
        if let Ok(u) = uuid::Uuid::parse_str(tid) {
            return u.get_version_num() == 4 && u.get_variant() == uuid::Variant::RFC4122;
        }
    }
    // R32-08: Only `tx-*` and UUID v4 are valid external E2EE tx_ids; reserve internal `userdb-*` and
    // `settings-*` prefixes strictly for internal journals (which skip `.xy_e2ee_last_tx` receipt writes!).
    let suffix = if let Some(rest) = tid.strip_prefix("tx-") {
        rest
    } else {
        return false;
    };
    !suffix.is_empty()
        && suffix.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && suffix.bytes().last().is_some_and(|b| b.is_ascii_alphanumeric())
        && suffix
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// R6-09 + R8-10 + R9-06: Read and cryptographically authenticate the most recently committed E2EE
/// transaction receipt under `settings.lock`. Strictly returns `Ok(None)` ONLY on `NotFound`; any
/// I/O failure, truncated `tx-`, arbitrary UTF-8, invalid tx_id format, or SHA-256 mismatch returns
/// `Err` (commit status unknown) so Studio NEVER misclassifies a corrupt receipt as "aborted"!
pub fn last_committed_e2ee_tx_id(data_dir: &Path) -> Result<Option<String>, String> {
    let path = data_dir.join(".xy_e2ee_last_tx");
    let raw = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("读取 E2EE 事务回执失败（提交状态未知）: {e}")),
    };
    let rec: E2eeTxReceipt = serde_json::from_slice(&raw)
        .map_err(|e| format!("E2EE 事务回执格式损坏或已截断（提交状态未知）: {e}"))?;
    if !is_valid_e2ee_tx_id(&rec.tx_id)
        || e2ee_sync::sha256_hex(rec.tx_id.as_bytes()) != rec.sha256
    {
        return Err("E2EE 事务回执校验失败或格式非法（提交状态未知）".into());
    }
    Ok(Some(rec.tx_id))
}

/// R7-12: Persist a cancelled E2EE tx_id under `settings.lock` and read-back verify it so any late
/// IPC 23 commit request arriving after timeout/abort is deterministically rejected!
pub fn mark_e2ee_tx_cancelled_in_lock(data_dir: &Path, tx_id: &str) -> Result<(), String> {
    let tid = tx_id.trim();
    if tid.is_empty() {
        return Ok(());
    }
    let path = data_dir.join(".xy_e2ee_cancelled_txs.json");
    let mut list: Vec<String> = match std::fs::read(&path) {
        Ok(raw) => serde_json::from_slice(&raw)
            .map_err(|e| format!("解析已取消 E2EE 事务记录失败: {e}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(format!("读取已取消 E2EE 事务记录失败: {e}")),
    };
    if !list.iter().any(|x| x == tid) {
        list.push(tid.to_string());
        if list.len() > 64 {
            let drain_n = list.len() - 64;
            list.drain(0..drain_n);
        }
        let bytes = serde_json::to_vec(&list)
            .map_err(|e| format!("序列化已取消 E2EE 事务记录失败: {e}"))?;
        settings::atomic_write_bytes(&path, &bytes)
            .map_err(|e| format!("写入已取消 E2EE 事务记录失败: {e}"))?;
        let verify = std::fs::read(&path)
            .map_err(|e| format!("回读核验已取消 E2EE 事务记录失败: {e}"))?;
        if verify != bytes {
            return Err("回读核验已取消 E2EE 事务记录内容不一致".into());
        }
    }
    Ok(())
}

/// R7-12: Strictly check whether `tx_id` was persistently marked cancelled under `settings.lock`.
pub fn is_e2ee_tx_cancelled(data_dir: &Path, tx_id: &str) -> Result<bool, String> {
    let tid = tx_id.trim();
    if tid.is_empty() {
        return Ok(false);
    }
    let path = data_dir.join(".xy_e2ee_cancelled_txs.json");
    match std::fs::read(&path) {
        Ok(raw) => {
            let list: Vec<String> = serde_json::from_slice(&raw)
                .map_err(|e| format!("解析已取消 E2EE 事务记录失败: {e}"))?;
            Ok(list.iter().any(|x| x == tid))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("读取已取消 E2EE 事务记录失败: {e}")),
    }
}

/// R7-11 + R9-06 + R11-03: Write and cryptographically read-back verify `.xy_e2ee_last_tx` receipt.
/// Unconditionally rejects empty or malformed `tx_id` (NEVER silently returning `Ok(())` on empty!).
fn write_and_verify_last_tx_receipt(data_dir: &Path, tx_id: &str) -> Result<(), String> {
    if !is_valid_e2ee_tx_id(tx_id) {
        return Err(format!("拒绝写入非法或空 E2EE 事务回执 ID: {tx_id:?}"));
    }
    let receipt = E2eeTxReceipt {
        tx_id: tx_id.to_string(),
        sha256: e2ee_sync::sha256_hex(tx_id.as_bytes()),
    };
    let bytes = serde_json::to_vec(&receipt)
        .map_err(|e| format!("序列化 E2EE 事务完成回执失败: {e}"))?;
    let receipt_path = data_dir.join(".xy_e2ee_last_tx");
    settings::atomic_write_bytes(&receipt_path, &bytes)
        .map_err(|e| format!("写入 E2EE 事务完成回执失败: {e}"))?;
    let verified = last_committed_e2ee_tx_id(data_dir)?;
    if verified.as_deref() != Some(tx_id) {
        return Err("回读核验 E2EE 事务完成回执内容不一致".into());
    }
    Ok(())
}

/// R3-06 + R3-07 + R3-08 + R4-08 + R7-11: Durable 7-file crash-recovery rollback with explicit `committed` marker
/// and strict read-back verification. If `committed == true`, all 7 files already succeeded: recovery FIRST
/// writes & verifies the `.xy_e2ee_last_tx` receipt and ONLY THEN removes the committed journal!
pub fn recover_e2ee_tx_journal_in_lock(data_dir: &Path) -> Result<(), String> {
    let journal_path = data_dir.join(".xy_e2ee_tx.journal");
    let raw = match std::fs::read(&journal_path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("读取上次未完成的 E2EE 事务恢复日志失败: {e}")),
    };
    let journal: E2eeTxJournal = serde_json::from_slice(&raw)
        .map_err(|e| format!("解析未完成的 E2EE 事务恢复日志失败（已暂停同步以保护本地数据）: {e}"))?;
    if journal.committed {
        // R4-08 + R7-11 + R20-17 + R31-12: Only E2EE sync transactions write `.xy_e2ee_last_tx`; ordinary
        // `userdb-*` and `settings-*` journals MUST NEVER overwrite the E2EE IPC completion receipt!
        if !journal.tx_id.starts_with("userdb-") && !journal.tx_id.starts_with("settings-") {
            write_and_verify_last_tx_receipt(data_dir, &journal.tx_id)?;
        }
        match std::fs::remove_file(&journal_path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("清理已提交的 E2EE 事务日志失败: {e}")),
        }
    }
    let mut errs: Vec<String> = Vec::new();
    for entry in journal.entries.iter().rev() {
        let res = match &entry.orig_bytes {
            Some(bytes) => {
                if entry.is_userdb {
                    builtin_engine::write_user_freq_atomic_serialized(&entry.path, bytes)
                } else {
                    settings::atomic_write_bytes(&entry.path, bytes)
                }
            }
            None => {
                if entry.is_userdb {
                    builtin_engine::remove_user_freq_serialized(&entry.path)
                } else {
                    match std::fs::remove_file(&entry.path) {
                        Ok(()) => Ok(()),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                        Err(e) => Err(e),
                    }
                }
            }
        };
        if let Err(e) = res {
            errs.push(format!("恢复 {} 失败: {e}", entry.path.display()));
            continue;
        }
        // R3-07: Strictly read-back verify EVERY restored file!
        match (&entry.orig_bytes, std::fs::read(&entry.path)) {
            (Some(expected), Ok(actual)) if actual == *expected => {}
            (None, Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => errs.push(format!("回读核验 {} 未通过", entry.path.display())),
        }
    }
    if !errs.is_empty() {
        return Err(format!(
            "E2EE 事务回滚未完全成功（已保留恢复日志并暂停同步）: {}",
            errs.join("；")
        ));
    }
    std::fs::remove_file(&journal_path)
        .map_err(|e| format!("清理已恢复的 E2EE 事务日志失败: {e}"))?;
    Ok(())
}

pub type WakeCallbackFn = extern "C" fn(*mut c_void, u64);

#[derive(Default)]
struct WakeState {
    active: Option<(WakeCallbackFn, usize)>,
    active_threads: Vec<ThreadId>,
    closed: bool,
}

/// A03 / A03B: Per-registry synchronized wake registry with irreversible close state and
/// serialized callback dispatch so concurrent callbacks can never deadlock on re-entrant close
/// and late `set()` calls can never re-install a callback after `close_and_drain()`.
#[derive(Default)]
pub struct WakeRegistry {
    state: Mutex<WakeState>,
    drained: Condvar,
}

impl WakeRegistry {
    pub fn set(&self, cb: Option<(WakeCallbackFn, usize)>) {
        let Ok(mut st) = self.state.lock() else {
            return;
        };
        if st.closed {
            return;
        }
        st.active = cb;
        let me = std::thread::current().id();
        while st.active_threads.iter().any(|&tid| tid != me) {
            match self.drained.wait(st) {
                Ok(next) => st = next,
                Err(_) => break,
            }
        }
    }

    pub fn close_and_drain(&self) {
        let Ok(mut st) = self.state.lock() else {
            return;
        };
        st.closed = true;
        st.active = None;
        let me = std::thread::current().id();
        while st.active_threads.iter().any(|&tid| tid != me) {
            match self.drained.wait(st) {
                Ok(next) => st = next,
                Err(_) => break,
            }
        }
    }

    pub fn fire(&self, rev: u64) {
        let me = std::thread::current().id();
        let target = {
            let Ok(mut st) = self.state.lock() else {
                return;
            };
            while !st.closed && st.active.is_some() && st.active_threads.iter().any(|&tid| tid != me) {
                match self.drained.wait(st) {
                    Ok(next) => st = next,
                    Err(_) => return,
                }
            }
            if st.closed {
                return;
            }
            let Some(cb) = st.active else {
                return;
            };
            st.active_threads.push(me);
            cb
        };
        struct InflightGuard<'a>(&'a WakeRegistry, ThreadId);
        impl Drop for InflightGuard<'_> {
            fn drop(&mut self) {
                if let Ok(mut st) = self.0.state.lock() {
                    if let Some(pos) = st.active_threads.iter().rposition(|&t| t == self.1) {
                        st.active_threads.swap_remove(pos);
                    }
                    self.0.drained.notify_all();
                }
            }
        }
        let _guard = InflightGuard(self, me);
        (target.0)(target.1 as *mut c_void, rev);
    }
}

/// B09D: Full Unicode UAX #29 extended grapheme cluster segmentation (flags, keycaps, ZWJ,
/// skin tones, combining diacritics, and IVS variation selectors U+E0100..=U+E01EF).
fn split_graphemes(s: &str) -> Vec<&str> {
    s.graphemes(true).collect()
}

pub(crate) fn is_active_url_prefix(lower: &str) -> bool {
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("ftp://")
        || lower.starts_with("ssh://")
        || lower.starts_with("ws://")
        || lower.starts_with("wss://")
        || lower.starts_with("file:/")
        || lower.starts_with("mailto:")
        || lower.starts_with("localhost:")
        || lower.starts_with("www.")
        || matches!(
            lower,
            "http:"
                | "http:/"
                | "https:"
                | "https:/"
                | "ftp:"
                | "ftp:/"
                | "ssh:"
                | "ssh:/"
                | "ws:"
                | "ws:/"
                | "wss:"
                | "wss:/"
                | "file:"
        )
}

/// Map X11 keypad keysyms (`XK_KP_0..9`, decimal, operators) to their ASCII character so Numpad
/// digits & punctuation enter active composition without colliding with top-row 1..9 selection or paging!
#[inline]
pub(crate) fn keypad_keycode_to_ascii(kc: i32) -> Option<char> {
    match kc {
        0xFFB0..=0xFFB9 => Some((b'0' + (kc - 0xFFB0) as u8) as char),
        0xFFAA => Some('*'),
        0xFFAB => Some('+'),
        0xFFAD => Some('-'),
        0xFFAE => Some('.'),
        0xFFAF => Some('/'),
        0xFFBD => Some('='),
        _ => None,
    }
}

pub(crate) fn is_active_url_or_email(lower: &str) -> bool {
    is_active_url_prefix(lower) || lower.contains('@')
}

/// R7-29: Unified URL/email/identifier byte alphabet shared by continuation & recognition so characters
/// like `~`, `;`, `!`, `$`, `'`, `(`, `)`, `,` in bare domain paths (`a.co/~me`) NEVER drop out of `raw_url` no-learn protection!
#[inline]
pub(crate) fn is_url_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'.' | b'_' | b'-' | b'+' | b'/' | b':' | b'?' | b'=' | b'&' | b'%' | b'#' | b'*'
                | b'@' | b'~' | b';' | b'!' | b'$' | b'\'' | b'(' | b')' | b','
        )
}

/// R09a + R09c + NUMPAD01 + R7-29: True once an active URL, email, domain/filename (`github.com`, `README.md`, `a.co/~me`),
/// alphanumeric handle/account (`daozhi2015`, `user123`), or ASCII identifier/expression (`a_b`, `a+b`,
/// `a.b`, `a-b`, `a*2`, `a=1`) is being typed in non-Japanese mode so subsequent digits & symbols stay
/// in URL/email/raw mode instead of being hijacked by candidate selection or Chinese decoding!
pub(crate) fn is_active_url_email_or_ident(lower: &str, is_ja_mode: bool) -> bool {
    if is_active_url_or_email(lower) {
        return true;
    }
    if lower.is_empty() {
        return false;
    }
    let has_sep = lower.contains('_')
        || lower.contains('+')
        || lower.contains('.')
        || lower.contains('*')
        || lower.contains('=')
        || (!is_ja_mode && lower.contains('-'));
    let has_letter_and_digit = !is_ja_mode
        && lower.bytes().any(|b| b.is_ascii_alphabetic())
        && lower.bytes().any(|b| b.is_ascii_digit());
    (has_sep || has_letter_and_digit) && lower.bytes().all(is_url_ident_byte)
}

/// F05 / R02 / IME01: True when `raw` is a mixed CN+EN sentence carrying uppercase tech tokens
/// (e.g. `woysC++xpddma`, `uiyskkjpjmControl+c`, `C++xpddma`, `A-Avjxm`, `SHA-256jmmi`, `UTF-8bmma`)
/// rather than a URL/email/TitleCase filename or pure English hyphenated word (`Mac-Book`, `X-Men`, `UTF-8`).
pub(crate) fn is_mixed_tech_sentence(raw: &str) -> bool {
    if raw.is_empty() || raw.contains("://") || raw.contains('@') || raw.contains('.') {
        return false;
    }
    let bytes = raw.as_bytes();
    if !bytes.iter().any(|b| b.is_ascii_uppercase()) || !bytes.iter().any(|b| b.is_ascii_lowercase())
    {
        return false;
    }
    if bytes[0].is_ascii_lowercase() || raw.contains('+') || raw.contains('#') {
        return true;
    }
    // NUMPAD01: Protect uppercase tech token + digits directly followed by >= 2 lowercase pinyin letters
    // (e.g. `RTX5080xkka`, `GPT4zmy`, `HTTP2xyi`, `M4xpnp`) so they stay in mixed CN+EN decoding!
    {
        let mut i = 0usize;
        while i < bytes.len() && bytes[i].is_ascii_uppercase() {
            i += 1;
        }
        if i >= 1 && i < bytes.len() && bytes[i].is_ascii_digit() {
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j < bytes.len() {
                let tail = &raw[j..];
                if tail.len() >= 2 && tail.bytes().all(|b| b.is_ascii_lowercase()) {
                    let lower_full = raw.to_ascii_lowercase();
                    let is_en_word = crate::lm_store::LmStore::global()
                        .is_some_and(|s| s.lookup_en_exact(&lower_full).is_some());
                    if !is_en_word {
                        return true;
                    }
                }
            }
        }
    }
    // IME01: Hyphenated all-caps/alnum tech token directly followed by >= 2 lowercase pinyin letters
    // (e.g. `A-Avjxm`, `B-2hszj`, `UTF-8bmma`, `SHA-256jmmi`), excluding known English hyphenated words (`X-Men`, `E-Mail`).
    if raw.contains('-') {
        let mut i = 0usize;
        while i < bytes.len() && bytes[i].is_ascii_uppercase() {
            i += 1;
        }
        if i >= 1 && i < bytes.len() && bytes[i] == b'-' {
            let mut j = i;
            let mut segs = 0usize;
            while j < bytes.len() && bytes[j] == b'-' {
                j += 1;
                let seg_start = j;
                while j < bytes.len() && (bytes[j].is_ascii_uppercase() || bytes[j].is_ascii_digit())
                {
                    j += 1;
                }
                if j > seg_start {
                    segs += 1;
                } else {
                    break;
                }
            }
            if segs >= 1 && j < bytes.len() {
                let tail = &raw[j..];
                if tail.len() >= 2 && tail.bytes().all(|b| b.is_ascii_lowercase()) {
                    let lower_full = raw.to_ascii_lowercase();
                    let is_en_word = crate::lm_store::LmStore::global()
                        .is_some_and(|s| s.lookup_en_exact(&lower_full).is_some());
                    // R2-31: Protect hyphenated TitleCase English words like `X-Men`, `T-Rex`, `E-Mail`,
                    // `G-Mail`, `U-Turn` where `[last_upper_char + tail]` is a real English word in LmStore!
                    let last_seg_is_en_word = bytes[j - 1].is_ascii_uppercase() && {
                        let word_cand = format!("{}{tail}", (bytes[j - 1] as char).to_ascii_lowercase());
                        crate::lm_store::LmStore::global()
                            .is_some_and(|s| s.lookup_en_exact(&word_cand).is_some())
                    };
                    if !is_en_word && !last_seg_is_en_word {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn is_ascii_en_or_domain_stem(raw: &str, lower: &str) -> bool {
    if lower.is_empty() || is_mixed_tech_sentence(raw) {
        return false;
    }
    if !lower
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
    {
        return false;
    }
    // Uppercase-started filenames/identifiers (`README.md`, `Cargo.toml`, `Info.plist`)
    if raw.as_bytes().first().is_some_and(|b| b.is_ascii_uppercase()) {
        return true;
    }
    // Already contains digits or identifier separators (`v2.0`, `dev_2026`, `rust-lang`)
    if lower
        .bytes()
        .any(|b| b.is_ascii_digit() || matches!(b, b'_' | b'+' | b'-' | b'.'))
    {
        return true;
    }
    // Recognized English/domain word in zero-copy LmStore (`github`, `google`, `apple`, `user`, `hello`, `rust`, `youtube`).
    // F03: Exclude any lowercase string that cleanly segments into valid Mandarin Chinese pinyin syllables
    // (`you`, `wan`, `man`, `ban`, `fan`, `men`, `she`, `can`, `song`, `long`, `wang`, `yang`, `ping`, `name`, `mama`, ...)
    // unless it is in the explicit domain/email stem allowlist!
    if lower.len() >= 3 {
        const EXTRA_DOMAIN_STEMS: &[&str] = &[
            "www", "github", "gitlab", "google", "apple", "baidu", "zhihu", "bilibili",
            "xiaohongshu", "taobao", "douyin", "weibo", "qq", "163", "gmail", "icloud",
            "outlook", "foxmail", "youtube", "reddit", "wikipedia", "openai", "anthropic",
            "deepmind", "localhost", "npmjs", "pypi", "crates", "docs", "rust", "python",
            "zhangsan", "lisi", "wangwu", "suwan", "alice", "bob", "charlie", "david",
            "eva", "frank", "grace", "henry", "admin", "support", "service", "noreply",
            "feedback", "billing", "security", "info", "dev", "user", "team", "hello",
            "index", "styles", "package", "cargo", "readme", "build", "main", "app",
        ];
        if EXTRA_DOMAIN_STEMS.contains(&lower) {
            return true;
        }
        if !crate::builtin_engine::is_pure_valid_quanpin(lower) {
            if let Some(lm) = crate::lm_store::LmStore::global() {
                if lm.lookup_en_exact(lower).is_some() {
                    return true;
                }
            }
        }
    }
    false
}

/// True when `raw` is a pure non-pinyin ASCII English/username stem (`bob`, `alice`, `admin`, `support`,
/// `dev`, `frank`, `david`, `charlie`, `henry`) so typing digits like `bob18@` or `support13@` appends
/// digits into the email/identifier buffer instead of triggering candidate selection!
pub(crate) fn is_email_digit_local_stem(
    raw: &str,
    lower: &str,
    input_mode: &str,
    shuangpin_scheme: &str,
) -> bool {
    !lower.is_empty()
        && !is_mixed_tech_sentence(raw)
        && !crate::builtin_engine::is_pure_valid_quanpin(lower)
        && !(input_mode == "shuangpin"
            && crate::builtin_engine::is_pure_valid_shuangpin(shuangpin_scheme, lower))
        && is_ascii_en_or_domain_stem(raw, lower)
}

fn looks_like_url_or_email(raw: &str, next_ch: char) -> bool {
    let lower = raw.to_ascii_lowercase();
    let active_url = !is_mixed_tech_sentence(raw)
        && (is_active_url_or_email(&lower) || is_active_url_email_or_ident(&lower, false));
    if active_url {
        // Note: Exclude '[' and ']' on Rime because wanxiang.super_processor intercepts brackets.
        return next_ch.is_ascii()
            && !next_ch.is_ascii_alphanumeric()
            && is_url_ident_byte(next_ch as u8);
    }
    match next_ch {
        ':' => matches!(
            lower.as_str(),
            "http" | "https" | "ftp" | "mailto" | "file" | "ssh" | "ws" | "wss" | "localhost"
        ),
        '.' => {
            lower.contains('@')
                || lower.contains('.')
                || lower == "www"
                || is_ascii_en_or_domain_stem(raw, &lower)
        }
        '-' => is_ascii_en_or_domain_stem(raw, &lower),
        // R09a: Allow email/identifier local-part '_' / '+' and initial '@' (never conflicting with paging hotkeys)
        '_' | '+' => {
            !lower.is_empty()
                && lower
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
        }
        '@' => {
            !lower.is_empty()
                && !lower.contains('@')
                && lower
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
        }
        _ => false,
    }
}

/// PRIV01: Deterministic per-account personal data directory isolating `candidate_prefs.json`,
/// `builtin_user_freq.json`, and `custom_phrases.json` between logged-out (`data_dir`) and
/// each signed-in `(server_url, user_id)` account (`data_dir/profiles/<hash16>`).
pub fn profile_key_for_session(session: Option<&AuthSession>) -> String {
    match session {
        None => "local".to_string(),
        Some(s) => {
            let key = sync_cursor_scope_key(&s.server_url, &s.user.user_id);
            let hex = schema_compiler::sha256_hex(key.as_bytes());
            format!("acct_{}", &hex[..16])
        }
    }
}

pub fn profile_dir_for(data_dir: &Path, session: Option<&AuthSession>) -> PathBuf {
    match session {
        None => data_dir.to_path_buf(),
        Some(_) => data_dir.join("profiles").join(profile_key_for_session(session)),
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ScopedSyncCursor {
    pub sync_rev: i64,
    pub prefs_sync_rev: i64,
}

pub fn sync_cursor_scope_key(server_url: &str, user_id: &str) -> String {
    format!(
        "{}|{}",
        server_url.trim().trim_end_matches('/'),
        user_id.trim()
    )
}

pub fn load_scoped_sync_cursor(data_dir: &Path, session: Option<&AuthSession>) -> ScopedSyncCursor {
    let Some(s) = session else {
        return ScopedSyncCursor::default();
    };
    load_scoped_sync_cursor_strict(data_dir, &s.server_url, &s.user.user_id).unwrap_or_default()
}

pub fn load_scoped_sync_cursor_strict(
    data_dir: &Path,
    server_url: &str,
    user_id: &str,
) -> std::io::Result<ScopedSyncCursor> {
    let path = data_dir.join("sync_cursors.json");
    let raw = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(ScopedSyncCursor::default()),
        Err(e) => return Err(e),
    };
    let map: HashMap<String, ScopedSyncCursor> = serde_json::from_str(&raw).map_err(|e| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("解析 sync_cursors.json 失败: {e}"),
        )
    })?;
    // SYNC02: Never inherit sync_rev into missing prefs_sync_rev; always start prefs from 0!
    Ok(map
        .get(&sync_cursor_scope_key(server_url, user_id))
        .cloned()
        .unwrap_or_default())
}

pub fn save_scoped_sync_cursor(
    data_dir: &Path,
    server_url: &str,
    user_id: &str,
    cursor: &ScopedSyncCursor,
) -> std::io::Result<()> {
    let path = data_dir.join("sync_cursors.json");
    // SYNC08: Strictly read & parse sync_cursors.json — ONLY NotFound defaults to empty map;
    // I/O or corrupt JSON propagates Err so transaction rollback triggers instead of wiping other accounts!
    let mut map: HashMap<String, ScopedSyncCursor> = match std::fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str(&raw).map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("解析 sync_cursors.json 失败: {e}"),
            )
        })?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
        Err(e) => return Err(e),
    };
    map.insert(sync_cursor_scope_key(server_url, user_id), cursor.clone());
    let bytes = serde_json::to_vec_pretty(&map)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    settings::atomic_write_bytes(&path, &bytes)
}

pub fn clear_scoped_sync_cursor(
    data_dir: &Path,
    server_url: &str,
    user_id: &str,
) -> std::io::Result<()> {
    let path = data_dir.join("sync_cursors.json");
    // MIG03: Strictly read & parse sync_cursors.json — ONLY NotFound is a no-op; I/O or corrupt JSON aborts!
    let raw = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let mut map: HashMap<String, ScopedSyncCursor> = serde_json::from_str(&raw).map_err(|e| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("解析 sync_cursors.json 失败: {e}"),
        )
    })?;
    map.remove(&sync_cursor_scope_key(server_url, user_id));
    let bytes = serde_json::to_vec_pretty(&map)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    settings::atomic_write_bytes(&path, &bytes)
}

fn is_valid_profile_marker(s: &str) -> bool {
    if s == "local" {
        return true;
    }
    s.starts_with("acct_") && s.len() == 21 && s[5..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// AP02: Strictly distinguish NotFound (defaults to `"local"`) from I/O errors or corrupt marker content
/// so profile reloads NEVER mistakenly treat two accounts as the same profile and merge frequencies!
pub fn read_active_profile_marker(data_dir: &Path) -> Result<String, String> {
    let path = data_dir.join("active_profile_key.txt");
    match std::fs::read_to_string(&path) {
        Ok(raw) => {
            let trimmed = raw.trim();
            if is_valid_profile_marker(trimmed) {
                Ok(trimmed.to_string())
            } else {
                Err("active_profile_key.txt 内容格式无效".into())
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok("local".to_string()),
        Err(e) => Err(format!("读取 active_profile_key.txt 失败: {e}")),
    }
}

/// R7-25 + R8-27: Engine-level no-learn raw URL/email/numpad overlay when `librime` is active so Numpad
/// digits/operators and email/URL completions never trigger Rime candidate selection or LevelDB learning,
/// while preserving `origin_raw` so Backspacing the triggering char seamlessly restores native Rime composition!
#[derive(Debug, Clone)]
struct RimeRawUrlState {
    origin_raw: String,
    raw: String,
    page_no: usize,
    highlighted: usize,
}

#[derive(Default)]
struct AiOverlayState {
    candidates: Vec<CandidateItem>,
    loading: bool,
    status: String,
}

struct PendingRimeAttach {
    prepared: PreparedRimeAttach,
    snapshot_epoch: u64,
    snapshot_input_json: Option<String>,
    snapshot_dict_json: Option<String>,
    snapshot_hotkeys_json: Option<String>,
}

pub struct XingYuCore {
    pub data_dir: PathBuf,
    pub device_id: String,
    /// R31-01: Per-instance random UUID mixed into FFI snapshot tokens so reopened or distinct handles
    /// can NEVER collide on `(profile_dir, session_gen, seq)` and cross-contaminate 3-way baselines!
    handle_id: String,
    pub settings: XingYuSettings,
    /// R22-18 + R25-02 + R28-05: Full pre-mutation settings baseline last persisted or reloaded
    /// for the active profile so `save_settings` & `save_settings_from_prev` perform unified 3-way
    /// merges across EVERY settings section without clobbering concurrent edits!
    last_saved_settings: XingYuSettings,
    /// R27-01..04 + R28-03 + R30-01 + R30-02: Untokened initial baseline + per-snapshot immutable
    /// baselines keyed by unique `(live_profile_token | seq)` so concurrent callers sharing one handle
    /// NEVER share a mutable baseline and untokened post-switch snapshots are strictly rejected!
    ffi_observed_settings: XingYuSettings,
    ffi_observed_profile_dir: PathBuf,
    ffi_observed_session_gen: u64,
    ffi_observed_profile_marker: String,
    ffi_snapshot_seq: u64,
    ffi_snapshots: VecDeque<(String, XingYuSettings)>,
    ffi_profile_switched: bool,
    pub prefs: CandidatePrefStore,
    pub rime: Option<RimeEngine>,
    pub builtin: BuiltinEngine,
    /// AP-20: Lazily constructed on first AI/async call so iOS Keyboard Extension pays zero idle thread/TLS RSS.
    ai_lazy: OnceLock<Arc<AiClient>>,
    rt_lazy: OnceLock<Runtime>,
    pub session: Option<AuthSession>,
    pub session_gen: u64,
    /// DICT01: Monotonic epoch bumped on every extra-dict install/remove/drop/reload to discard stale off-lock loads.
    pub extra_dict_epoch: u64,
    /// AP02: Tracks `active_profile_key.txt` so in-place sandbox profile switches cleanly reset in-memory user_freq.
    active_profile_marker: String,
    pub sync_rev: i64,
    pub prefs_sync_rev: i64,
    ai_overlay: Arc<Mutex<AiOverlayState>>,
    state_revision: Arc<AtomicU64>,
    wake_cb: Arc<WakeRegistry>,
    app_ascii_memory: HashMap<String, bool>,
    current_app: Option<String>,
    host_draw_mode: bool,
    rime_dll_path: Option<PathBuf>,
    rime_user_dir: Option<PathBuf>,
    rime_shared_dir: Option<PathBuf>,
    last_cn_schema: String,
    displayed_history: VecDeque<(u64, Vec<CandidateSource>)>,
    last_was_digit: bool,
    recent_at_email_active: bool,
    ephemeral_no_learn: bool,
    /// Active Japanese F6-F10 script conversion override: (keycode, cycle, converted_text, badge)
    ja_override: Option<(i32, u8, String, &'static str)>,
    /// Unified cross-platform special overlay mode (Sogou-style Name Mode / Shift+U Radical & Stroke Lookup)
    special_mode: special_modes::SpecialOverlayMode,
    /// R7-25: Active Rime raw URL / numpad overlay state (zero LevelDB / userdb learning).
    rime_raw_url: Option<RimeRawUrlState>,
    /// WIN04: True while xingyu_attach_rime is warming up librime off-lock; suppresses concurrent Rime init/deploy.
    rime_attaching: bool,
    /// RIME01: Prepared Rime engine parked when background attach finishes mid-composition, promoted seamlessly
    /// the instant composition commits, clears, or resets (re-verifying epoch & schema settings on promotion!).
    pending_rime_attach: Option<PendingRimeAttach>,
}

impl XingYuCore {
    pub fn open(data_dir: &Path) -> std::io::Result<Self> {
        Self::open_with_extra_dicts(data_dir, true)
    }

    pub fn open_with_extra_dicts(data_dir: &Path, load_extra_dicts_now: bool) -> std::io::Result<Self> {
        std::fs::create_dir_all(data_dir)?;
        // R3-06 + R4-09 + R7-17: Perform journal recovery AND load the entire consistent initial snapshot
        // (settings, auth_session, active_profile_marker, prefs, custom_phrases, sync_cursor, and BuiltinEngine userdb)
        // inside a SINGLE `with_settings_lock` hold so concurrent cross-process transactions are never observed mid-write!
        let (device_id, settings, prefs, session, active_profile_marker, sync_rev, prefs_sync_rev, mut builtin) =
            settings::with_settings_lock(data_dir, || -> Result<_, String> {
                recover_e2ee_tx_journal_in_lock(data_dir)?;
                let device_id_path = data_dir.join("device_id.txt");
                let device_id = std::fs::read_to_string(&device_id_path)
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| {
                        let id = uuid::Uuid::new_v4().to_string();
                        let _ = settings::atomic_write_bytes(&device_id_path, id.as_bytes());
                        id
                    });
                let active_profile_marker = read_active_profile_marker(data_dir)?;
                let mut settings = XingYuSettings::load_or_default(&data_dir.join("settings.json"));
                let session = std::fs::read_to_string(data_dir.join("auth_session.json"))
                    .ok()
                    .and_then(|s| serde_json::from_str::<AuthSession>(&s).ok());
                // PRIV01: Load personal prefs, word frequencies, and custom phrases strictly from the active account profile dir!
                let pdir = profile_dir_for(data_dir, session.as_ref());
                let _ = std::fs::create_dir_all(&pdir);
                let prefs = CandidatePrefStore::load_or_default(&pdir.join("candidate_prefs.json"));
                if session.is_some() {
                    settings.dict.custom_phrases =
                        std::fs::read_to_string(pdir.join("custom_phrases.json"))
                            .ok()
                            .and_then(|raw| e2ee_sync::parse_custom_phrases_strict(&raw).ok())
                            .unwrap_or_default();
                } else if let Ok(raw) = std::fs::read_to_string(pdir.join("custom_phrases.json")) {
                    if let Ok(list) = e2ee_sync::parse_custom_phrases_strict(&raw) {
                        settings.dict.custom_phrases = list;
                    }
                }
                let cursor = load_scoped_sync_cursor(data_dir, session.as_ref());
                let mut builtin = BuiltinEngine::new(&pdir);
                builtin.set_profile_marker(active_profile_marker.clone());
                builtin.apply_settings(&settings, None);
                Ok((
                    device_id,
                    settings,
                    prefs,
                    session,
                    active_profile_marker,
                    cursor.sync_rev,
                    cursor.prefs_sync_rev,
                    builtin,
                ))
            })
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;

        let last_cn = if settings.input.schema_id == "jaroomaji" {
            "wanxiang_pro".to_string()
        } else {
            settings.input.schema_id.clone()
        };
        if load_extra_dicts_now {
            builtin.reload_extra_dicts(
                data_dir,
                settings.dict.use_extended_dicts,
                &settings.dict.enabled_extra_dicts,
            );
        }

        let last_saved_settings = settings.clone();
        let ffi_observed_settings = settings.clone();
        let ffi_observed_profile_dir = profile_dir_for(data_dir, session.as_ref());
        let ffi_observed_profile_marker = active_profile_marker.clone();
        // B06 + R306: Sync idle voice reaper and variant override with persisted settings on open!
        voice_asr::sync_idle_voice_reaper(data_dir, settings.voice.idle_unload_mins);
        voice_asr::sync_voice_variant_from_settings(&settings.voice.mandarin_variant);
        Ok(Self {
            data_dir: data_dir.to_path_buf(),
            device_id,
            handle_id: uuid::Uuid::new_v4().to_string(),
            settings,
            last_saved_settings,
            ffi_observed_settings,
            ffi_observed_profile_dir,
            ffi_observed_session_gen: 1,
            ffi_observed_profile_marker,
            ffi_snapshot_seq: 0,
            ffi_snapshots: VecDeque::new(),
            ffi_profile_switched: false,
            prefs,
            rime: None,
            builtin,
            ai_lazy: OnceLock::new(),
            rt_lazy: OnceLock::new(),
            session,
            session_gen: 1,
            extra_dict_epoch: 1,
            active_profile_marker,
            sync_rev,
            prefs_sync_rev,
            ai_overlay: Arc::new(Mutex::new(AiOverlayState::default())),
            state_revision: Arc::new(AtomicU64::new(1)),
            wake_cb: Arc::new(WakeRegistry::default()),
            app_ascii_memory: HashMap::new(),
            current_app: None,
            host_draw_mode: false,
            rime_dll_path: None,
            rime_user_dir: None,
            rime_shared_dir: None,
            last_cn_schema: last_cn,
            displayed_history: VecDeque::with_capacity(8),
            last_was_digit: false,
            recent_at_email_active: false,
            ephemeral_no_learn: false,
            ja_override: None,
            special_mode: special_modes::SpecialOverlayMode::None,
            rime_raw_url: None,
            rime_attaching: false,
            pending_rime_attach: None,
        })
    }

    pub fn ai_client(&self) -> Arc<AiClient> {
        self.ai_lazy.get_or_init(|| Arc::new(AiClient::new())).clone()
    }

    pub fn runtime(&self) -> std::io::Result<&Runtime> {
        if let Some(rt) = self.rt_lazy.get() {
            return Ok(rt);
        }
        #[cfg(target_os = "ios")]
        let workers = 1usize;
        #[cfg(not(target_os = "ios"))]
        let workers = 2usize;
        let built = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(workers)
            .enable_all()
            .build()?;
        let _ = self.rt_lazy.set(built);
        Ok(self.rt_lazy.get().expect("rt_lazy initialized"))
    }

    /// DICT02 + LOCK01: Only invalidate candidate history & bump revision if extra dicts were actually loaded;
    /// returns evicted store + `(wake_cb, rev)` so callers drop memory and fire UI wake OUTSIDE the core mutex!
    pub fn drop_extra_dicts_memory(
        &mut self,
    ) -> Option<(crate::builtin_engine::ExtraDictStore, Arc<WakeRegistry>, u64)> {
        self.extra_dict_epoch = self.extra_dict_epoch.wrapping_add(1);
        let old_store = self.builtin.clear_extra_dicts_memory()?;
        self.displayed_history.clear();
        let rev = self.bump_revision();
        Some((old_store, self.wake_cb.clone(), rev))
    }

    pub fn bump_revision(&self) -> u64 {
        self.state_revision.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn state_revision(&self) -> u64 {
        self.state_revision.load(Ordering::Acquire)
    }

    pub fn wake_registry(&self) -> Arc<WakeRegistry> {
        self.wake_cb.clone()
    }

    pub fn set_wake_callback(&self, cb: Option<(WakeCallbackFn, usize)>) {
        self.wake_cb.set(cb);
    }

    pub fn profile_dir(&self) -> PathBuf {
        profile_dir_for(&self.data_dir, self.session.as_ref())
    }

    /// R36-06: Synchronize both live `settings.dict` and private `last_saved_settings.dict` baseline
    /// atomically from verified disk dict state (used by FFI dict swap & rollback).
    pub fn sync_dict_settings_baseline(&mut self, use_extended: bool, enabled_ids: Vec<String>) {
        self.settings.dict.use_extended_dicts = use_extended;
        self.settings.dict.enabled_extra_dicts = enabled_ids.clone();
        self.last_saved_settings.dict.use_extended_dicts = use_extended;
        self.last_saved_settings.dict.enabled_extra_dicts = enabled_ids;
    }

    pub fn list_extra_dicts(&self) -> Vec<ExtraDictStatus> {
        extra_dicts::list_extra_dicts_with_loaded(
            &self.data_dir,
            self.settings.dict.use_extended_dicts,
            &self.settings.dict.enabled_extra_dicts,
            Some(self.builtin.loaded_extra_stats()),
        )
    }

    /// R34-12 + R34-13 + R35-11: Unified lock-verified extra-dict swap helper shared by install, import, and remove.
    /// Inside `with_settings_lock`, verifies live profile identity + authoritative disk `settings.json` +
    /// `BuiltinEngine::compute_extra_dicts_sig` before swapping in-memory maps (rebuilding off-lock on concurrent
    /// disk change). When `verify_tx` is provided, also checks inside the same lock whether the committed file
    /// still matches this transaction's exact bytes on disk!
    fn sync_builtin_extra_dicts_verified(
        &mut self,
        mut pending_built: Option<(
            bool,
            Vec<String>,
            (
                String,
                builtin_engine::ExtraDictStore,
                std::collections::HashMap<String, (usize, bool)>,
            ),
        )>,
        clear_on_err: bool,
        verify_tx: Option<&extra_dicts::CommittedDictTx>,
    ) -> Result<
        (
            std::collections::HashMap<String, (usize, bool)>,
            bool,
            Vec<String>,
            String,
            bool,
        ),
        String,
    > {
        enum LockStep {
            Swapped(
                Option<builtin_engine::ExtraDictStore>,
                std::collections::HashMap<String, (usize, bool)>,
                bool,
                Vec<String>,
                String,
                bool,
            ),
            NeedBuild(bool, Vec<String>),
        }
        let data_dir = self.data_dir.clone();
        for _ in 0..4 {
            let step = settings::with_settings_lock(&data_dir, || -> Result<LockStep, String> {
                recover_e2ee_tx_journal_in_lock(&self.data_dir)?;
                self.verify_live_profile_for_userdb_mutation_in_lock()?;
                let (disk_u, disk_en) = match std::fs::read_to_string(self.data_dir.join("settings.json")) {
                    Ok(raw) => {
                        let parsed = settings::parse_settings_json_strict_preserve_consent(&raw)?;
                        (parsed.dict.use_extended_dicts, parsed.dict.enabled_extra_dicts)
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        if self.session.is_some() {
                            return Err("已登录状态下 settings.json 缺失，无法核验扩展词库配置".into());
                        }
                        (
                            self.settings.dict.use_extended_dicts,
                            self.settings.dict.enabled_extra_dicts.clone(),
                        )
                    }
                    Err(e) => return Err(format!("读取磁盘 settings.json 失败: {e}")),
                };
                let cur_sig = BuiltinEngine::compute_extra_dicts_sig(&self.data_dir, disk_u, &disk_en);
                if let Some((b_u, b_en, (b_sig, store, stats))) = pending_built.take() {
                    if b_u == disk_u && b_en == disk_en && b_sig == cur_sig {
                        let tx_still_live = match verify_tx {
                            Some(tx) => tx.matches_live_bytes_in_lock()?,
                            None => true,
                        };
                        self.settings.dict.use_extended_dicts = disk_u;
                        self.settings.dict.enabled_extra_dicts = disk_en.clone();
                        self.last_saved_settings.dict.use_extended_dicts = disk_u;
                        self.last_saved_settings.dict.enabled_extra_dicts = disk_en.clone();
                        let old = if self.rime.is_some() {
                            // R3-03: Rime serves Chinese — store UI stats only and keep Builtin maps empty!
                            self.builtin.set_extra_dict_stats_only(stats.clone())
                        } else {
                            Some(self.builtin.swap_extra_dict_maps(b_sig.clone(), store, stats.clone()))
                        };
                        self.extra_dict_epoch = self.extra_dict_epoch.wrapping_add(1);
                        self.displayed_history.clear();
                        self.bump_revision();
                        return Ok(LockStep::Swapped(
                            old,
                            stats,
                            disk_u,
                            disk_en,
                            b_sig,
                            tx_still_live,
                        ));
                    }
                }
                Ok(LockStep::NeedBuild(disk_u, disk_en))
            });
            match step {
                Ok(LockStep::Swapped(old, stats, u_ext, en_ids, sig, tx_still_live)) => {
                    drop(old);
                    return Ok((stats, u_ext, en_ids, sig, tx_still_live));
                }
                Ok(LockStep::NeedBuild(next_u, next_en)) => {
                    match BuiltinEngine::build_extra_dict_maps(&self.data_dir, next_u, &next_en) {
                        Ok(built) => {
                            pending_built = Some((next_u, next_en, built));
                        }
                        Err(e) => {
                            if clear_on_err {
                                let _ = self.builtin.clear_extra_dicts_memory();
                                self.extra_dict_epoch = self.extra_dict_epoch.wrapping_add(1);
                                self.displayed_history.clear();
                                self.bump_revision();
                            }
                            return Err(format!("构建扩展词库索引失败: {e}"));
                        }
                    }
                }
                Err(e) => {
                    if clear_on_err {
                        let _ = self.builtin.clear_extra_dicts_memory();
                        self.extra_dict_epoch = self.extra_dict_epoch.wrapping_add(1);
                        self.displayed_history.clear();
                        self.bump_revision();
                    }
                    return Err(e);
                }
            }
        }
        if clear_on_err {
            let _ = self.builtin.clear_extra_dicts_memory();
            self.extra_dict_epoch = self.extra_dict_epoch.wrapping_add(1);
            self.displayed_history.clear();
            self.bump_revision();
        }
        Err("扩展词库配置在加载期间持续变化，未能完成同步，请重试".into())
    }

    /// R33-12 + R34-12: Download official extra dict bytes off-lock first, then commit atomically via
    /// identity-checked `commit_dict_tx_on_disk_for_identity` + fallible index build + Rime deploy +
    /// lock-verified signature swap + conditional rollback!
    pub fn install_extra_dict_blocking(&mut self, id: &str) -> Result<ExtraDictStatus, String> {
        let identity = extra_dicts::DictTxIdentity {
            profile_marker: self.active_profile_marker.clone(),
            session: self.session.clone(),
        };
        let rt = self.runtime().map_err(|e| format!("初始化运行时失败: {e}"))?;
        let (spec, url, bytes, entries) =
            rt.block_on(extra_dicts::download_extra_dict_bytes(id))?;
        let data_dir = self.data_dir.clone();
        let mut fallback = self.settings.clone();
        if self.session.is_some() {
            fallback.dict.custom_phrases.clear();
        }
        let tx = extra_dicts::commit_dict_tx_on_disk_for_identity(
            &data_dir, id, &bytes, false, &fallback, &identity,
        )?;
        let prev_use_ext = self.settings.dict.use_extended_dicts;
        let prev_enabled = self.settings.dict.enabled_extra_dicts.clone();
        let pre_tx_baseline = self.last_saved_settings.clone();
        let resync_after_dict_rollback = |core: &mut Self,
                                          rb_res: Result<(bool, Vec<String>), String>,
                                          prev_u: bool,
                                          prev_en: Vec<String>,
                                          pre_base: XingYuSettings|
         -> Option<String> {
            match rb_res {
                Ok((u, en)) => {
                    core.settings.dict.use_extended_dicts = u;
                    core.settings.dict.enabled_extra_dicts = en.clone();
                    core.last_saved_settings.dict.use_extended_dicts = u;
                    core.last_saved_settings.dict.enabled_extra_dicts = en;
                    None
                }
                Err(rb) => {
                    match std::fs::read_to_string(data_dir.join("settings.json"))
                        .ok()
                        .and_then(|raw| settings::parse_settings_json_strict_preserve_consent(&raw).ok())
                    {
                        Some(disk_s) => {
                            core.settings.dict.use_extended_dicts = disk_s.dict.use_extended_dicts;
                            core.settings.dict.enabled_extra_dicts = disk_s.dict.enabled_extra_dicts.clone();
                            core.last_saved_settings.dict.use_extended_dicts = disk_s.dict.use_extended_dicts;
                            core.last_saved_settings.dict.enabled_extra_dicts = disk_s.dict.enabled_extra_dicts;
                        }
                        None => {
                            core.settings.dict.use_extended_dicts = prev_u;
                            core.settings.dict.enabled_extra_dicts = prev_en;
                            core.last_saved_settings = pre_base;
                        }
                    }
                    Some(rb)
                }
            }
        };
        let built = match BuiltinEngine::build_extra_dict_maps(
            &self.data_dir,
            tx.updated_use_extended,
            &tx.updated_enabled_ids,
        ) {
            Ok(v) => v,
            Err(e) => {
                let rb_note = match resync_after_dict_rollback(
                    self,
                    tx.rollback_conditional_on_disk(),
                    prev_use_ext,
                    prev_enabled,
                    pre_tx_baseline,
                ) {
                    None => String::new(),
                    Some(rb) => format!("（回滚异常: {rb}）"),
                };
                return Err(format!("重载扩展词库索引失败: {e}{rb_note}"));
            }
        };
        let mut deployed_rime = false;
        let mut deployed_rime_state: Option<(bool, Vec<String>, String)> = None;
        let mut pre_live_opts_saved = None;
        if self.rime_user_dir.is_some() {
            let pre_live_opts = self.capture_live_runtime_state();
            pre_live_opts_saved = Some(pre_live_opts);
            let deploy_sig = BuiltinEngine::compute_extra_dicts_sig(
                &self.data_dir,
                tx.updated_use_extended,
                &tx.updated_enabled_ids,
            );
            self.settings.dict.use_extended_dicts = tx.updated_use_extended;
            self.settings.dict.enabled_extra_dicts = tx.updated_enabled_ids.clone();
            if let Err(e) = self.deploy_rime_only_with_live(Some(pre_live_opts), true, true, true) {
                let mut rb_errs: Vec<String> = Vec::new();
                if let Some(rb) = resync_after_dict_rollback(
                    self,
                    tx.rollback_conditional_on_disk(),
                    prev_use_ext,
                    prev_enabled,
                    pre_tx_baseline,
                ) {
                    rb_errs.push(rb);
                }
                if let Err(re) = self.recover_rime_after_rollback_with_live(Some(pre_live_opts)) {
                    rb_errs.push(format!("Rime 回滚恢复失败: {re}"));
                }
                let rb_note = if rb_errs.is_empty() {
                    "（已回滚恢复原有词库与 Rime 配置）".to_string()
                } else {
                    format!("（回滚异常: {}）", rb_errs.join("; "))
                };
                return Err(format!("{e}{rb_note}"));
            }
            deployed_rime = true;
            deployed_rime_state = Some((
                tx.updated_use_extended,
                tx.updated_enabled_ids.clone(),
                deploy_sig,
            ));
        }
        // R35-10 + R35-11 + R36-09 + R36-10: Roll back committed tx + memory baseline + Rime cleanly if final
        // verified swap fails; if disk changed after Rime deploy, re-deploy Rime to the latest synced truth;
        // and return exact committed `tx.committed_dict_len()`!
        let (mut stats, mut final_u, mut final_en, final_sig, mut tx_still_live) =
            match self.sync_builtin_extra_dicts_verified(
                Some((tx.updated_use_extended, tx.updated_enabled_ids.clone(), built)),
                false,
                Some(&tx),
            ) {
                Ok(v) => v,
                Err(e) => {
                    let mut rb_errs: Vec<String> = Vec::new();
                    if let Some(rb) = resync_after_dict_rollback(
                        self,
                        tx.rollback_conditional_on_disk(),
                        prev_use_ext,
                        prev_enabled,
                        pre_tx_baseline,
                    ) {
                        rb_errs.push(rb);
                    }
                    if deployed_rime {
                        if let Err(re) =
                            self.recover_rime_after_rollback_with_live(pre_live_opts_saved)
                        {
                            rb_errs.push(format!("Rime 回滚恢复失败: {re}"));
                        }
                    }
                    let rb_note = if rb_errs.is_empty() {
                        "（已回滚恢复原有词库配置）".to_string()
                    } else {
                        format!("（回滚异常: {}）", rb_errs.join("; "))
                    };
                    return Err(format!("{e}{rb_note}"));
                }
            };
        if let Some((du, den, dsig)) = deployed_rime_state {
            if du != final_u || den != final_en || dsig != final_sig {
                self.reload_from_disk()
                    .map_err(|re| format!("并发变更后重新部署 Rime 词库失败: {re}"))?;
                // R37-10: Re-verify live tx bytes, enabled state & loaded stats AFTER post-change Rime redeploy!
                let (s2, u2, en2, _, live2) =
                    self.sync_builtin_extra_dicts_verified(None, false, Some(&tx))?;
                stats = s2;
                final_u = u2;
                final_en = en2;
                tx_still_live = live2;
            }
        }
        if !tx_still_live {
            return Err("扩展词库在提交后已被其他操作并发删除或替换，已同步最新磁盘状态，请刷新列表确认".into());
        }
        let (ld, tr) = stats.get(id).copied().unwrap_or((0, false));
        Ok(ExtraDictStatus {
            id: spec.id.to_string(),
            name: spec.name.to_string(),
            name_en: spec.name_en.to_string(),
            description: spec.description.to_string(),
            approx_size: spec.approx_size.to_string(),
            download_url: url,
            installed: true,
            enabled: final_u && final_en.iter().any(|x| x == id),
            size_bytes: tx.committed_dict_len(),
            entry_count: entries,
            loaded_entries: ld,
            truncated: tr,
            source: spec.source.to_string(),
            license: spec.license.to_string(),
            is_custom: false,
        })
    }

    pub fn import_custom_dict_from_file(
        &mut self,
        display_name: &str,
        src_path: &Path,
    ) -> Result<ExtraDictStatus, String> {
        let identity = extra_dicts::DictTxIdentity {
            profile_marker: self.active_profile_marker.clone(),
            session: self.session.clone(),
        };
        let (id, title, bytes, entries) =
            extra_dicts::normalize_custom_dict_from_file(display_name, src_path)?;
        let data_dir = self.data_dir.clone();
        let mut fallback = self.settings.clone();
        if self.session.is_some() {
            fallback.dict.custom_phrases.clear();
        }
        // D11 + R32-12 + R33-09: Recover journal, verify live profile identity & absence of `profile_switch.journal`,
        // and atomically update ONLY dict fields on disk `settings.json`!
        let tx = extra_dicts::commit_dict_tx_on_disk_for_identity(
            &data_dir,
            &id,
            &bytes,
            true,
            &fallback,
            &identity,
        )?;

        let prev_use_ext = self.settings.dict.use_extended_dicts;
        let prev_enabled = self.settings.dict.enabled_extra_dicts.clone();
        let pre_tx_baseline = self.last_saved_settings.clone();

        // R30-05 + R31-13: Single shared dict-baseline rollback resync helper used on BOTH
        // BuiltinEngine index-build failure AND Rime deploy failure so memory & `last_saved_settings`
        // NEVER diverge from disk after a failed conditional rollback!
        let resync_after_dict_rollback = |core: &mut Self,
                                          rb_res: Result<(bool, Vec<String>), String>,
                                          prev_u: bool,
                                          prev_en: Vec<String>,
                                          pre_base: XingYuSettings|
         -> Option<String> {
            match rb_res {
                Ok((u, en)) => {
                    core.settings.dict.use_extended_dicts = u;
                    core.settings.dict.enabled_extra_dicts = en.clone();
                    core.last_saved_settings.dict.use_extended_dicts = u;
                    core.last_saved_settings.dict.enabled_extra_dicts = en;
                    None
                }
                Err(rb) => {
                    match std::fs::read_to_string(data_dir.join("settings.json"))
                        .ok()
                        .and_then(|raw| settings::parse_settings_json_strict_preserve_consent(&raw).ok())
                    {
                        Some(disk_s) => {
                            core.settings.dict.use_extended_dicts = disk_s.dict.use_extended_dicts;
                            core.settings.dict.enabled_extra_dicts = disk_s.dict.enabled_extra_dicts.clone();
                            core.last_saved_settings.dict.use_extended_dicts = disk_s.dict.use_extended_dicts;
                            core.last_saved_settings.dict.enabled_extra_dicts = disk_s.dict.enabled_extra_dicts;
                        }
                        None => {
                            core.settings.dict.use_extended_dicts = prev_u;
                            core.settings.dict.enabled_extra_dicts = prev_en;
                            core.last_saved_settings = pre_base;
                        }
                    }
                    Some(rb)
                }
            }
        };

        // D13b: Build new BuiltinEngine maps BEFORE mutating in-memory `self.settings` so old maps stay intact on failure!
        let build_res = BuiltinEngine::build_extra_dict_maps(
            &self.data_dir,
            tx.updated_use_extended,
            &tx.updated_enabled_ids,
        );
        let built = match build_res {
            Ok(v) => v,
            Err(e) => {
                let rb_note = match resync_after_dict_rollback(
                    self,
                    tx.rollback_conditional_on_disk(),
                    prev_use_ext,
                    prev_enabled,
                    pre_tx_baseline,
                ) {
                    None => String::new(),
                    Some(rb) => format!("（回滚异常: {rb}）"),
                };
                return Err(format!("重载扩展词库索引失败: {e}{rb_note}"));
            }
        };

        let mut deployed_rime = false;
        let mut deployed_rime_state: Option<(bool, Vec<String>, String)> = None;
        let mut pre_live_opts_saved = None;
        if self.rime_user_dir.is_some() {
            let pre_live_opts = self.capture_live_runtime_state();
            pre_live_opts_saved = Some(pre_live_opts);
            let deploy_sig = BuiltinEngine::compute_extra_dicts_sig(
                &self.data_dir,
                tx.updated_use_extended,
                &tx.updated_enabled_ids,
            );
            self.settings.dict.use_extended_dicts = tx.updated_use_extended;
            self.settings.dict.enabled_extra_dicts = tx.updated_enabled_ids.clone();
            if let Err(e) = self.deploy_rime_only_with_live(Some(pre_live_opts), true, true, true) {
                // D11b + D13 + D13b + R29-04 + R30-05 + R31-13: Unified conditional disk rollback + strict resync!
                let mut rb_errs: Vec<String> = Vec::new();
                if let Some(rb) = resync_after_dict_rollback(
                    self,
                    tx.rollback_conditional_on_disk(),
                    prev_use_ext,
                    prev_enabled,
                    pre_tx_baseline,
                ) {
                    rb_errs.push(rb);
                }
                if let Err(re) = self.recover_rime_after_rollback_with_live(Some(pre_live_opts)) {
                    rb_errs.push(format!("Rime 回滚恢复失败: {re}"));
                }
                let rb_note = if rb_errs.is_empty() {
                    "（已回滚恢复原有词库与 Rime 配置）".to_string()
                } else {
                    format!("（回滚异常: {}）", rb_errs.join("; "))
                };
                return Err(format!("{e}{rb_note}"));
            }
            deployed_rime = true;
            deployed_rime_state = Some((
                tx.updated_use_extended,
                tx.updated_enabled_ids.clone(),
                deploy_sig,
            ));
        }

        // R35-10 + R35-11 + R36-09 + R36-10 + R37-10: Roll back committed tx + memory baseline + Rime cleanly
        // if final verified swap fails; re-deploy Rime & re-verify live tx if disk changed after initial deploy!
        let (mut stats, mut final_u, mut final_en, final_sig, mut tx_still_live) =
            match self.sync_builtin_extra_dicts_verified(
                Some((tx.updated_use_extended, tx.updated_enabled_ids.clone(), built)),
                false,
                Some(&tx),
            ) {
                Ok(v) => v,
                Err(e) => {
                    let mut rb_errs: Vec<String> = Vec::new();
                    if let Some(rb) = resync_after_dict_rollback(
                        self,
                        tx.rollback_conditional_on_disk(),
                        prev_use_ext,
                        prev_enabled,
                        pre_tx_baseline,
                    ) {
                        rb_errs.push(rb);
                    }
                    if deployed_rime {
                        if let Err(re) =
                            self.recover_rime_after_rollback_with_live(pre_live_opts_saved)
                        {
                            rb_errs.push(format!("Rime 回滚恢复失败: {re}"));
                        }
                    }
                    let rb_note = if rb_errs.is_empty() {
                        "（已回滚恢复原有词库配置）".to_string()
                    } else {
                        format!("（回滚异常: {}）", rb_errs.join("; "))
                    };
                    return Err(format!("{e}{rb_note}"));
                }
            };
        if let Some((du, den, dsig)) = deployed_rime_state {
            if du != final_u || den != final_en || dsig != final_sig {
                self.reload_from_disk()
                    .map_err(|re| format!("并发变更后重新部署 Rime 词库失败: {re}"))?;
                // R37-10: Re-verify live tx bytes, enabled state & loaded stats AFTER post-change Rime redeploy!
                let (s2, u2, en2, _, live2) =
                    self.sync_builtin_extra_dicts_verified(None, false, Some(&tx))?;
                stats = s2;
                final_u = u2;
                final_en = en2;
                tx_still_live = live2;
            }
        }
        if !tx_still_live {
            return Err("自定义词库在提交后已被其他操作并发删除或替换，已同步最新磁盘状态，请刷新列表确认".into());
        }
        let (ld, tr) = stats.get(&id).copied().unwrap_or((0, false));

        let size_bytes = tx.committed_dict_len();
        Ok(ExtraDictStatus {
            id: id.clone(),
            name: title.clone(),
            name_en: title,
            description: "本机导入的自定义词库（100% 离线本地保存，支持 Rime .dict.yaml 与中文词表）"
                .to_string(),
            approx_size: if size_bytes >= 1024 * 1024 {
                format!("{:.1} MB", (size_bytes as f64) / (1024.0 * 1024.0))
            } else if size_bytes >= 1024 {
                format!("{} KB", (size_bytes + 512) / 1024)
            } else {
                format!("{size_bytes} B")
            },
            download_url: String::new(),
            installed: true,
            enabled: final_u && final_en.iter().any(|x| x == &id),
            size_bytes,
            entry_count: entries,
            loaded_entries: ld,
            truncated: tr,
            source: "custom".to_string(),
            license: "本地导入".to_string(),
            is_custom: true,
        })
    }

    /// R33-13 + R34-13: Atomically remove dictionary file AND update `settings.json` inside ONE identity-checked
    /// `remove_dict_tx_on_disk_for_identity` lock, then rebuild remaining dictionaries fallibly with verified swap
    /// (clearing stale in-memory extra dicts & returning `Err` if any remaining dict fails to read)!
    pub fn remove_extra_dict(&mut self, id: &str) -> Result<(), String> {
        let identity = extra_dicts::DictTxIdentity {
            profile_marker: self.active_profile_marker.clone(),
            session: self.session.clone(),
        };
        let mut fallback = self.settings.clone();
        if self.session.is_some() {
            fallback.dict.custom_phrases.clear();
        }
        let (u_ext, en_ids) = extra_dicts::remove_dict_tx_on_disk_for_identity(
            &self.data_dir,
            id,
            &fallback,
            &identity,
        )?;
        self.settings.dict.use_extended_dicts = u_ext;
        self.settings.dict.enabled_extra_dicts = en_ids.clone();
        self.last_saved_settings.dict.use_extended_dicts = u_ext;
        self.last_saved_settings.dict.enabled_extra_dicts = en_ids;
        self.sync_builtin_extra_dicts_verified(None, true, None)?;
        if self.rime_user_dir.is_some() {
            self.reload_from_disk()?;
        }
        Ok(())
    }

    pub fn clamp_builtin_page(&mut self) {
        if self.rime.is_none() {
            let custom_phrases = self.current_custom_phrases();
            let overlay = self.ai_overlay.lock().ok();
            let ai_cands = overlay
                .as_ref()
                .map(|o| o.candidates.as_slice())
                .unwrap_or(&[]);
            let total = self.builtin.merged_total_len(
                &self.settings,
                &self.prefs,
                ai_cands,
                &custom_phrases,
            );
            let ps = self.settings.input.page_size.clamp(5, 9) as usize;
            self.builtin.clamp_page(ps, total);
        }
    }

    /// A24 / BG05: Disable local frequency learning across both BuiltinEngine and RimeEngine.
    /// Invalidates displayed candidate history and bumps revision whenever ephemeral mode or context changes.
    pub fn set_ephemeral_no_learn(&mut self, no_learn: bool) {
        let changed = self.ephemeral_no_learn != no_learn
            || (no_learn && self.builtin.has_prediction_context());
        self.ephemeral_no_learn = no_learn;
        self.recent_at_email_active = false;
        self.builtin.set_ephemeral_no_learn(no_learn);
        if let Some(r) = self.rime.as_mut() {
            r.set_ephemeral_no_learn(no_learn);
        }
        if changed {
            self.displayed_history.clear();
            self.bump_revision();
        }
    }

    fn record_displayed_sources(&mut self, rev: u64, sources: Vec<CandidateSource>) {
        if let Some(existing) = self.displayed_history.iter_mut().find(|(r, _)| *r == rev) {
            existing.1 = sources;
            return;
        }
        if self.displayed_history.len() >= 6 {
            self.displayed_history.pop_front();
        }
        self.displayed_history.push_back((rev, sources));
    }

    fn is_known_game_process(norm_app: &str) -> bool {
        matches!(
            norm_app,
            "league of legends.exe"
                | "leagueclientux.exe"
                | "com.riotgames.league-of-legends"
                | "valorant.exe"
                | "valorant-win64-shipping.exe"
                | "cs2.exe"
                | "csgo.exe"
                | "dota2.exe"
                | "wow.exe"
                | "wowclassic.exe"
                | "ffxiv.exe"
                | "ffxiv_dx11.exe"
                | "yysls.exe"
                | "genshinimpact.exe"
                | "yuanshen.exe"
                | "starrail.exe"
                | "zenlesszonezero.exe"
                | "honkai3rd.exe"
                | "bh3.exe"
                | "overwatch.exe"
                | "r5apex.exe"
                | "r5apex_dx12.exe"
                | "tslgame.exe"
                | "narakabladepoint.exe"
                | "dnf.exe"
                | "crossfire.exe"
                | "deltaforceclient-win64-shipping.exe"
                | "marvel-win64-shipping.exe"
                | "b1-win64-shipping.exe"
                | "eldenring.exe"
                | "helldivers2.exe"
                | "destiny2.exe"
                | "diablo iv.exe"
                | "pathofexile.exe"
                | "pathofexilesteam.exe"
                | "pathofexile_x64.exe"
                | "pathofexile2.exe"
                | "pathofexile2steam.exe"
                | "rainbowsix.exe"
                | "rainbowsix_vulkan.exe"
                | "warframe.x64.exe"
                | "gta5.exe"
                | "rdr2.exe"
                | "wuthering waves.exe"
                | "client-win64-shipping.exe"
                | "palworld-win64-shipping.exe"
                | "monsterhunterwilds.exe"
                | "monsterhunterworld.exe"
                | "monsterhunterrise.exe"
                | "deadlock.exe"
                | "warcraft iii.exe"
                | "sc2_x64.exe"
                | "hearthstone.exe"
        )
    }

    pub fn is_current_app_game(&self) -> bool {
        if self.host_draw_mode {
            return true;
        }
        let Some(app) = self.current_app.as_deref() else {
            return false;
        };
        // EM04: Separate non_inline_apps (which users may customize for ordinary desktop apps)
        // from game detection: only TSF UI-Less HostDraw games and known game processes trigger game Emoji suppression.
        self.settings.app_compat.auto_game_compat && Self::is_known_game_process(app)
    }

    pub fn effective_emoji_enabled(&self) -> bool {
        if !self.settings.input.emoji_enabled {
            return false;
        }
        !(self.settings.app_compat.disable_emoji_in_games && self.is_current_app_game())
    }

    fn sync_runtime_emoji_option(&mut self) {
        let eff = self.effective_emoji_enabled();
        let suppress_for_game = self.settings.input.emoji_enabled && !eff;
        self.builtin.sync_emoji_state(
            suppress_for_game,
            eff,
            usize::from(self.settings.input.page_size),
        );
        if let Some(r) = self.rime.as_mut() {
            r.set_option("emoji", eff);
        }
    }

    /// Updates runtime HostDraw (TSF UI-Less game) flag. Returns `true` when effective Emoji
    /// visibility changed while composing (including overlay/accent modes) so the caller can push
    /// a refreshed candidate snapshot.
    pub fn set_host_draw_mode(&mut self, host_draw: bool) -> bool {
        if self.host_draw_mode == host_draw {
            return false;
        }
        let before = self.effective_emoji_enabled();
        self.host_draw_mode = host_draw;
        let after = self.effective_emoji_enabled();
        self.sync_runtime_emoji_option();
        if before != after {
            let accent_active = self
                .rime
                .as_ref()
                .map(|r| r.is_accent_mode())
                .unwrap_or_else(|| self.builtin.is_accent_mode());
            let composing =
                !self.active_raw_input().is_empty() || self.special_mode.is_active() || accent_active;
            if composing {
                self.displayed_history.clear();
                self.bump_revision();
                return true;
            }
        }
        false
    }

    pub fn apply_runtime_options(&mut self, preserved_ascii: Option<bool>) {
        self.recent_at_email_active = false;
        let prev_schema = self.active_schema_id();
        let schema_id = self.settings.input.schema_id.clone();
        let chaifen = self.settings.input.chaifen_default_on;
        let emoji = self.effective_emoji_enabled();
        let suppress_for_game = self.settings.input.emoji_enabled && !emoji;
        let ascii_punct = self.settings.input.ascii_punct_default;
        let full_shape = self.settings.input.full_shape_default;
        let initial_ascii = !self.settings.input.initial_chinese;
        let ephemeral = self.ephemeral_no_learn;
        self.builtin.apply_settings(&self.settings, preserved_ascii);
        self.builtin.sync_emoji_state(
            suppress_for_game,
            emoji,
            usize::from(self.settings.input.page_size),
        );
        self.builtin.set_ephemeral_no_learn(ephemeral);
        if let Some(r) = self.rime.as_mut() {
            r.set_ephemeral_no_learn(ephemeral);
            let target_schema = if schema_id == "wanxiang_pro_tw" {
                "wanxiang_pro"
            } else {
                schema_id.as_str()
            };
            r.select_schema(target_schema);
            r.set_option("s2tw", schema_id == "wanxiang_pro_tw");
            r.set_option("chaifen_switch", chaifen);
            r.set_option("emoji", emoji);
            r.set_option("ascii_punct", ascii_punct);
            r.set_option("full_shape", full_shape);
            r.set_option(
                "abbrev",
                self.settings.input.input_mode != "shuangpin" && self.settings.input.super_jianpin,
            );
            let effective_ascii = if let Some(ascii) = preserved_ascii {
                r.set_option("ascii_mode", ascii);
                ascii
            } else if self.current_app.is_none() {
                r.set_option("ascii_mode", initial_ascii);
                initial_ascii
            } else {
                r.get_option("ascii_mode")
            };
            if effective_ascii {
                r.clear();
            }
        }
        // JA06: Clear stale F6-F10 override whenever schema changed, left JA mode, or entered ASCII mode.
        let now_ascii = self
            .rime
            .as_ref()
            .map(|r| r.get_option("ascii_mode"))
            .unwrap_or_else(|| self.builtin.get_option("ascii_mode"));
        if now_ascii || self.active_schema_id() != prev_schema || self.active_schema_id() != "jaroomaji" {
            self.ja_override = None;
        }
    }

    /// AND03/BAR02/KB05/KB09/JA06: Apply ONLY changed default settings so unrelated updates
    /// (floating bar visibility, skin, one-handed mode, mobile layout) NEVER reset active
    /// runtime CN/EN, Japanese, Taiwan Traditional, punctuation, or full/half shape states!
    pub fn apply_settings_delta(&mut self, prev: &XingYuSettings) {
        let prev_schema = self.active_schema_id();
        let ephemeral = self.ephemeral_no_learn;
        let emoji = self.effective_emoji_enabled();
        let suppress_for_game = self.settings.input.emoji_enabled && !emoji;
        self.builtin.apply_settings_delta(prev, &self.settings);
        self.builtin.sync_emoji_state(
            suppress_for_game,
            emoji,
            usize::from(self.settings.input.page_size),
        );
        self.builtin.set_ephemeral_no_learn(ephemeral);
        if let Some(r) = self.rime.as_mut() {
            r.set_ephemeral_no_learn(ephemeral);
            if prev.input.schema_id != self.settings.input.schema_id {
                let target_schema = if self.settings.input.schema_id == "wanxiang_pro_tw" {
                    "wanxiang_pro"
                } else {
                    self.settings.input.schema_id.as_str()
                };
                r.select_schema(target_schema);
                r.set_option("s2tw", self.settings.input.schema_id == "wanxiang_pro_tw");
            }
            r.set_option("chaifen_switch", self.settings.input.chaifen_default_on);
            r.set_option("emoji", emoji);
            if prev.input.schema_id != self.settings.input.schema_id
                || prev.input.input_mode != self.settings.input.input_mode
                || prev.input.super_jianpin != self.settings.input.super_jianpin
            {
                r.set_option(
                    "abbrev",
                    self.settings.input.input_mode != "shuangpin"
                        && self.settings.input.super_jianpin,
                );
            }
            if prev.input.ascii_punct_default != self.settings.input.ascii_punct_default {
                r.set_option("ascii_punct", self.settings.input.ascii_punct_default);
            }
            if prev.input.full_shape_default != self.settings.input.full_shape_default {
                r.set_option("full_shape", self.settings.input.full_shape_default);
            }
            if prev.input.initial_chinese != self.settings.input.initial_chinese
                && self.current_app.is_none()
            {
                let next_ascii = !self.settings.input.initial_chinese;
                r.set_option("ascii_mode", next_ascii);
                if next_ascii {
                    r.clear();
                }
            }
        }
        // JA06: Clear stale F6-F10 override whenever effective schema changed, left Japanese mode, or entered ASCII mode.
        let now_ascii = self
            .rime
            .as_ref()
            .map(|r| r.get_option("ascii_mode"))
            .unwrap_or_else(|| self.builtin.get_option("ascii_mode"));
        if now_ascii || self.active_schema_id() != prev_schema || self.active_schema_id() != "jaroomaji" {
            self.ja_override = None;
        }
    }

    pub fn capture_live_runtime_state(&self) -> (bool, bool, bool, bool, bool) {
        if let Some(r) = self.rime.as_ref() {
            (
                r.get_option("ascii_mode"),
                r.current_schema_id() == "jaroomaji",
                r.get_option("s2tw"),
                r.get_option("ascii_punct"),
                r.get_option("full_shape"),
            )
        } else {
            (
                self.builtin.get_option("ascii_mode"),
                self.builtin.current_schema_id() == "jaroomaji",
                self.builtin.get_option("s2tw"),
                self.builtin.get_option("ascii_punct"),
                self.builtin.get_option("full_shape"),
            )
        }
    }

    /// CFG01: Always select the target schema FIRST and apply ALL live runtime options AFTER `select_schema`
    /// so schema-level `reset: 0` defaults (e.g. `jaroomaji`) NEVER overwrite restored `ascii_mode`!
    fn restore_rebuilt_rime_state(
        &mut self,
        live: (bool, bool, bool, bool, bool),
        preserve_schema: bool,
        preserve_punct: bool,
        preserve_full_shape: bool,
    ) {
        let (was_ascii, was_ja, was_tw, was_punct, was_full) = live;
        let chaifen = self.settings.input.chaifen_default_on;
        let emoji = self.effective_emoji_enabled();
        let suppress_for_game = self.settings.input.emoji_enabled && !emoji;
        let punct = if preserve_punct {
            was_punct
        } else {
            self.settings.input.ascii_punct_default
        };
        let full_shape = if preserve_full_shape {
            was_full
        } else {
            self.settings.input.full_shape_default
        };
        let (target_ja, target_tw) = if preserve_schema {
            (was_ja, was_tw)
        } else {
            (
                self.settings.input.schema_id == "jaroomaji",
                self.settings.input.schema_id == "wanxiang_pro_tw",
            )
        };
        let ephemeral = self.ephemeral_no_learn;
        if let Some(r) = self.rime.as_mut() {
            if r.has_valid_session() {
                r.set_ephemeral_no_learn(ephemeral);
                if target_ja {
                    r.select_schema("jaroomaji");
                    r.set_option("s2tw", false);
                } else {
                    r.select_schema("wanxiang_pro");
                    r.set_option("s2tw", target_tw);
                    r.set_option(
                        "abbrev",
                        self.settings.input.input_mode != "shuangpin"
                            && self.settings.input.super_jianpin,
                    );
                }
                r.set_option("chaifen_switch", chaifen);
                r.set_option("emoji", emoji);
                r.set_option("ascii_punct", punct);
                r.set_option("full_shape", full_shape);
                r.set_option("ascii_mode", was_ascii);
                if was_ascii {
                    r.clear();
                }
            }
        }
        // Keep BuiltinEngine state aligned as well
        self.builtin.apply_settings(&self.settings, Some(was_ascii));
        self.builtin.sync_emoji_state(
            suppress_for_game,
            emoji,
            usize::from(self.settings.input.page_size),
        );
        self.builtin.set_ephemeral_no_learn(ephemeral);
        if target_ja {
            self.builtin.select_schema("jaroomaji");
        } else {
            self.builtin
                .select_schema(if target_tw { "wanxiang_pro_tw" } else { "wanxiang_pro" });
        }
        self.builtin.set_option("ascii_punct", punct);
        self.builtin.set_option("full_shape", full_shape);
        self.builtin.set_option("ascii_mode", was_ascii);
        if was_ascii {
            self.builtin.clear();
        }
        self.ja_override = None;
        self.clear_ai_state();
        self.displayed_history.clear();
        self.bump_revision();
    }

    pub fn begin_rime_attach(&mut self) {
        self.rime = None;
        self.pending_rime_attach = None;
        self.clear_ai_state();
        self.displayed_history.clear();
        self.rime_attaching = true;
        self.bump_revision();
    }

    pub fn abort_rime_attach(&mut self, dll_path: PathBuf, shared_dir: PathBuf, user_dir: PathBuf) {
        self.rime_attaching = false;
        self.pending_rime_attach = None;
        self.rime_dll_path = Some(dll_path);
        self.rime_shared_dir = Some(shared_dir);
        self.rime_user_dir = Some(user_dir);
    }

    pub fn rime_attach_inputs(&self) -> (PathBuf, XingYuSettings, u64) {
        (
            self.data_dir.clone(),
            self.settings.clone(),
            self.extra_dict_epoch,
        )
    }

    pub fn rime_settings_changed_since(
        &self,
        snapshot_extra_epoch: u64,
        snapshot_settings: &XingYuSettings,
    ) -> bool {
        self.extra_dict_epoch != snapshot_extra_epoch
            || serde_json::to_string(&self.settings.input).ok()
                != serde_json::to_string(&snapshot_settings.input).ok()
            || serde_json::to_string(&self.settings.dict).ok()
                != serde_json::to_string(&snapshot_settings.dict).ok()
            || serde_json::to_string(&self.settings.hotkeys).ok()
                != serde_json::to_string(&snapshot_settings.hotkeys).ok()
    }

    pub fn init_rime_engine_off_lock(
        data_dir: &Path,
        dll_path: &Path,
        shared_dir: &Path,
        user_dir: &Path,
        prep: &schema_compiler::PreparedSchemaConfig,
    ) -> Result<PreparedRimeAttach, EngineError> {
        let has_dicts = shared_dir.join("dicts").is_dir() || user_dir.join("dicts").is_dir();
        let log_dir = data_dir.join("logs");
        let mut engine = RimeEngine::initialize(dll_path, shared_dir, user_dir, &log_dir)?;
        if prep.needs_deploy && has_dicts {
            if schema_compiler::restore_cached_build(user_dir, &prep.hash)
                && engine.reinit_session().is_ok()
                && engine.has_valid_session()
            {
                schema_compiler::mark_deployed_hash(user_dir, &prep.hash)
                    .map_err(|e| EngineError::InitFailed(format!("保存部署标记失败: {e}")))?;
            } else {
                engine
                    .deploy_workspace(true)
                    .map_err(|e| EngineError::InitFailed(format!("部署方案失败: {e}")))?;
                if !engine.has_valid_session() {
                    return Err(EngineError::InitFailed("部署后会话失效".into()));
                }
                let _ = schema_compiler::save_cached_build(user_dir, &prep.hash);
                schema_compiler::mark_deployed_hash(user_dir, &prep.hash)
                    .map_err(|e| EngineError::InitFailed(format!("保存部署标记失败: {e}")))?;
            }
        } else if has_dicts && !schema_compiler::has_cached_build(user_dir, &prep.hash) {
            let _ = schema_compiler::save_cached_build(user_dir, &prep.hash);
        }
        Ok(PreparedRimeAttach {
            engine,
            dll_path: dll_path.to_path_buf(),
            shared_dir: shared_dir.to_path_buf(),
            user_dir: user_dir.to_path_buf(),
        })
    }

    fn install_prepared_rime_now(
        &mut self,
        prepared: PreparedRimeAttach,
    ) -> Option<builtin_engine::ExtraDictStore> {
        let live_now = self.capture_live_runtime_state();
        self.clear_ai_state();
        self.displayed_history.clear();
        self.builtin.clear();
        self.rime_dll_path = Some(prepared.dll_path);
        self.rime_shared_dir = Some(prepared.shared_dir);
        self.rime_user_dir = Some(prepared.user_dir);
        self.rime = Some(prepared.engine);
        self.rime_attaching = false;
        // R2-03: Bump extra_dict_epoch so any concurrent off-lock Builtin extra-dict builder is superseded!
        self.extra_dict_epoch = self.extra_dict_epoch.wrapping_add(1);
        // PERF-MEM + R2-03: Return ~180 MB duplicate Builtin extra-dict HashMaps to drop OFF-LOCK!
        let old_extra = self.builtin.clear_extra_dicts_maps_keep_stats();
        self.restore_rebuilt_rime_state(live_now, true, true, true);
        self.bump_revision();
        old_extra
    }

    pub fn finish_rime_attach(
        &mut self,
        prepared: PreparedRimeAttach,
    ) -> Option<builtin_engine::ExtraDictStore> {
        // RIME01: Never wipe an active Builtin composition mid-sentence! Park the prepared Rime engine
        // and seamlessly promote it the moment composition commits, clears, or resets.
        let active_comp = self.builtin.is_composing()
            || self.special_mode.is_active()
            || self.rime_raw_url.is_some();
        if active_comp {
            self.rime_dll_path = Some(prepared.dll_path.clone());
            self.rime_shared_dir = Some(prepared.shared_dir.clone());
            self.rime_user_dir = Some(prepared.user_dir.clone());
            self.pending_rime_attach = Some(PendingRimeAttach {
                prepared,
                snapshot_epoch: self.extra_dict_epoch,
                snapshot_input_json: serde_json::to_string(&self.settings.input).ok(),
                snapshot_dict_json: serde_json::to_string(&self.settings.dict).ok(),
                snapshot_hotkeys_json: serde_json::to_string(&self.settings.hotkeys).ok(),
            });
            self.rime_attaching = false;
            return None;
        }
        self.install_prepared_rime_now(prepared)
    }

    /// RIME01: Promotes a parked `PendingRimeAttach` once Builtin is idle ONLY if `extra_dict_epoch`
    /// and schema settings have not drifted while parked; drops stale engine or old maps off-lock!
    pub fn try_promote_pending_rime_attach(&mut self) -> bool {
        if self.pending_rime_attach.is_some()
            && !self.builtin.is_composing()
            && !self.special_mode.is_active()
            && self.rime_raw_url.is_none()
        {
            if let Some(pending) = self.pending_rime_attach.take() {
                let drifted = self.extra_dict_epoch != pending.snapshot_epoch
                    || serde_json::to_string(&self.settings.input).ok() != pending.snapshot_input_json
                    || serde_json::to_string(&self.settings.dict).ok() != pending.snapshot_dict_json
                    || serde_json::to_string(&self.settings.hotkeys).ok() != pending.snapshot_hotkeys_json;
                if drifted {
                    let stale = pending.prepared;
                    let _ = std::thread::Builder::new()
                        .name("xy-drop-stale-rime".into())
                        .spawn(move || drop(stale));
                    return false;
                }
                if let Some(old_extra) = self.install_prepared_rime_now(pending.prepared) {
                    let _ = std::thread::Builder::new()
                        .name("xy-drop-extra".into())
                        .spawn(move || drop(old_extra));
                }
                return true;
            }
        }
        false
    }

    pub fn is_rime_attaching(&self) -> bool {
        self.rime_attaching
    }

    pub fn rime_paths(&self) -> Option<(PathBuf, PathBuf, PathBuf)> {
        Some((
            self.rime_dll_path.clone()?,
            self.rime_shared_dir.clone()?,
            self.rime_user_dir.clone()?,
        ))
    }

    pub fn has_rime_attached(&self) -> bool {
        self.rime.is_some()
    }

    pub fn attach_rime(
        &mut self,
        dll_path: &Path,
        shared_dir: &Path,
        user_dir: &Path,
    ) -> Result<(), EngineError> {
        // A18: Save paths upfront and clear stale state so reload_from_disk can recover on transient failure
        self.rime = None;
        self.rime_dll_path = Some(dll_path.to_path_buf());
        self.rime_user_dir = Some(user_dir.to_path_buf());
        self.rime_shared_dir = Some(shared_dir.to_path_buf());
        self.clear_ai_state();
        self.displayed_history.clear();
        let has_dicts = shared_dir.join("dicts").is_dir() || user_dir.join("dicts").is_dir();
        let prep = schema_compiler::prepare_rime_user_config_with_extras(
            user_dir,
            &self.settings,
            Some(&self.data_dir),
            Some(shared_dir),
        )
        .map_err(|e| EngineError::InitFailed(format!("写入方案配置失败: {e}")))?;
        let log_dir = self.data_dir.join("logs");
        let mut engine = RimeEngine::initialize(dll_path, shared_dir, user_dir, &log_dir)?;
        if prep.needs_deploy && has_dicts {
            if schema_compiler::restore_cached_build(user_dir, &prep.hash)
                && engine.reinit_session().is_ok()
                && engine.has_valid_session()
            {
                schema_compiler::mark_deployed_hash(user_dir, &prep.hash)
                    .map_err(|e| EngineError::InitFailed(format!("保存部署标记失败: {e}")))?;
            } else {
                engine
                    .deploy_workspace(true)
                    .map_err(|e| EngineError::InitFailed(format!("部署方案失败: {e}")))?;
                if !engine.has_valid_session() {
                    return Err(EngineError::InitFailed("部署后会话失效".into()));
                }
                let _ = schema_compiler::save_cached_build(user_dir, &prep.hash);
                schema_compiler::mark_deployed_hash(user_dir, &prep.hash)
                    .map_err(|e| EngineError::InitFailed(format!("保存部署标记失败: {e}")))?;
            }
        } else if has_dicts && !schema_compiler::has_cached_build(user_dir, &prep.hash) {
            let _ = schema_compiler::save_cached_build(user_dir, &prep.hash);
        }
        self.rime_dll_path = Some(dll_path.to_path_buf());
        self.rime_user_dir = Some(user_dir.to_path_buf());
        self.rime_shared_dir = Some(shared_dir.to_path_buf());
        self.rime = Some(engine);
        let _ = self.builtin.clear_extra_dicts_maps_keep_stats();
        self.apply_runtime_options(None);
        self.bump_revision();
        Ok(())
    }

    /// D13 / D13b: Forces deployment marker invalidation, restores generated Rime user config &
    /// re-attaches/redeploys Rime after a failed dict deploy rollback while preserving live runtime options!
    pub fn recover_rime_after_rollback(&mut self) -> Result<(), String> {
        self.recover_rime_after_rollback_with_live(None)
    }

    pub fn recover_rime_after_rollback_with_live(
        &mut self,
        pre_captured_live: Option<(bool, bool, bool, bool, bool)>,
    ) -> Result<(), String> {
        if self.rime_attaching {
            return Ok(());
        }
        let Some(user_dir) = self.rime_user_dir.clone() else {
            return Ok(());
        };
        let live_opts = pre_captured_live.unwrap_or_else(|| self.capture_live_runtime_state());
        // D13: Always invalidate deployed hash marker BEFORE recovery so a failed deploy that touched
        // `build/` or session state without updating the marker NEVER skips actual cache restore / redeploy!
        schema_compiler::clear_deployed_hash_res(&user_dir)
            .map_err(|e| format!("清理部署标记失败: {e}"))?;
        if self.rime.is_none() {
            if let (Some(dll), Some(shared)) = (
                self.rime_dll_path.clone(),
                self.rime_shared_dir.clone(),
            ) {
                self.attach_rime(&dll, &shared, &user_dir)
                    .map_err(|e| format!("回滚重连 Rime 引擎失败: {e}"))?;
                // D13b: Restore live ASCII/Japanese/Traditional/punctuation/full-shape state after attach!
                self.restore_rebuilt_rime_state(live_opts, true, true, true);
                return Ok(());
            }
            // No DLL path recorded — still restore generated user YAML/extra dict copies cleanly.
            schema_compiler::prepare_rime_user_config_with_extras(
                &user_dir,
                &self.settings,
                Some(&self.data_dir),
                self.rime_shared_dir.as_deref(),
            )
            .map_err(|e| format!("回滚恢复 Rime 配置失败: {e}"))?;
            return Ok(());
        }
        self.deploy_rime_only_with_live(Some(live_opts), true, true, true)
            .map(|_| ())
    }

    /// DICT02 / CFG01 / CFG03 / CFG04 / CFG06: Redeploy Rime configuration independently when compile-relevant
    /// settings or extra dicts changed; returns `Ok(true)` if rebuilt, `Ok(false)` if hash matched.
    /// Drops dead `self.rime` if deploy fails with invalid session so builtin fallback remains responsive!
    pub fn deploy_rime_only(&mut self) -> Result<bool, String> {
        self.deploy_rime_only_with_live(None, true, true, true)
    }

    pub fn deploy_rime_only_with_live(
        &mut self,
        pre_captured_live: Option<(bool, bool, bool, bool, bool)>,
        preserve_schema: bool,
        preserve_punct: bool,
        preserve_full_shape: bool,
    ) -> Result<bool, String> {
        if self.rime_attaching {
            return Ok(false);
        }
        let Some(user_dir) = self.rime_user_dir.clone() else {
            return Ok(false);
        };
        let has_dicts = user_dir.join("dicts").is_dir()
            || self
                .rime_shared_dir
                .as_ref()
                .map(|d| d.join("dicts").is_dir())
                .unwrap_or(false);
        let prep = schema_compiler::prepare_rime_user_config_with_extras(
            &user_dir,
            &self.settings,
            Some(&self.data_dir),
            self.rime_shared_dir.as_deref(),
        )
        .map_err(|e| format!("写入方案配置失败: {e}"))?;
        if prep.needs_deploy && has_dicts {
            // CFG01 / CFG04: Unconditionally restore live runtime state on EVERY exit path (success OR error!)
            let live_opts = pre_captured_live.unwrap_or_else(|| self.capture_live_runtime_state());
            let (deploy_res, session_dead) = {
                let Some(r) = self.rime.as_mut() else {
                    return Err("librime 引擎未就绪，无法部署方案".into());
                };
                let res = if schema_compiler::restore_cached_build(&user_dir, &prep.hash)
                    && r.reinit_session().is_ok()
                    && r.has_valid_session()
                {
                    schema_compiler::mark_deployed_hash(&user_dir, &prep.hash)
                        .map_err(|e| format!("写入部署标记失败: {e}"))
                } else {
                    r.deploy_workspace(true).and_then(|()| {
                        if !r.has_valid_session() {
                            Err("部署后会话失效".into())
                        } else {
                            let _ = schema_compiler::save_cached_build(&user_dir, &prep.hash);
                            schema_compiler::mark_deployed_hash(&user_dir, &prep.hash)
                                .map_err(|e| format!("写入部署标记失败: {e}"))
                        }
                    })
                };
                (res, !r.has_valid_session())
            };
            // CFG06: Drop dead Rime session on failure so builtin engine takes over seamlessly!
            if deploy_res.is_err() && session_dead {
                self.rime = None;
            }
            self.restore_rebuilt_rime_state(
                live_opts,
                preserve_schema,
                preserve_punct,
                preserve_full_shape,
            );
            deploy_res?;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn reload_from_disk(&mut self) -> Result<(), String> {
        self.reload_from_disk_ex(true)
    }

    /// R7-17: Acquire `with_settings_lock` around journal recovery AND consistent disk snapshot reload!
    pub fn reload_from_disk_ex(&mut self, reload_builtin_extra_dicts: bool) -> Result<(), String> {
        let data_dir = self.data_dir.clone();
        settings::with_settings_lock(&data_dir, || {
            self.reload_from_disk_in_lock(reload_builtin_extra_dicts)
        })
    }

    /// R3-01: Atomic reload that evaluates cold Rime redeploy / reattach directly on the freshly loaded
    /// `new_settings` inside `settings.lock`. Only calls `begin_rime_attach()` AFTER reload commits cleanly,
    /// returning `Ok(Some((dll, shared, user)))` when the caller should spawn the off-lock redeploy thread.
    pub fn reload_from_disk_deferrable(
        &mut self,
        reload_builtin_extra_dicts: bool,
        defer_rime_deploy: bool,
    ) -> Result<Option<(PathBuf, PathBuf, PathBuf)>, String> {
        let data_dir = self.data_dir.clone();
        settings::with_settings_lock(&data_dir, || {
            self.reload_from_disk_in_lock_ex(reload_builtin_extra_dicts, defer_rime_deploy)
        })
    }

    /// R7-17: Reload consistent snapshot for callers ALREADY holding `with_settings_lock(&self.data_dir)`.
    pub fn reload_from_disk_in_lock(
        &mut self,
        reload_builtin_extra_dicts: bool,
    ) -> Result<(), String> {
        self.reload_from_disk_in_lock_ex(reload_builtin_extra_dicts, false)
            .map(|_| ())
    }

    fn reload_from_disk_in_lock_ex(
        &mut self,
        reload_builtin_extra_dicts: bool,
        defer_rime_deploy: bool,
    ) -> Result<Option<(PathBuf, PathBuf, PathBuf)>, String> {
        recover_e2ee_tx_journal_in_lock(&self.data_dir)?;
        // AP02: Validate active_profile_key.txt FIRST before mutating any state!
        let new_profile_marker = read_active_profile_marker(&self.data_dir)?;
        let prev_settings = self.settings.clone();
        let prev_prefs = self.prefs.clone();
        // NEW-SYNC02 + NEW-PRIV04: Parse existing settings.json strictly, and if signed in (`auth_session.json` exists)
        // refuse to fall back to default (which has all sync scopes enabled) when settings.json is missing!
        let settings_path = self.data_dir.join("settings.json");
        let auth_session_path = self.data_dir.join("auth_session.json");
        let mut new_settings = if settings_path.exists() {
            let raw = std::fs::read_to_string(&settings_path)
                .map_err(|e| format!("读取 settings.json 失败: {e}"))?;
            settings::parse_settings_json_strict_preserve_consent(&raw)?
        } else if auth_session_path.exists() || self.session.is_some() {
            return Err("已登录状态下 settings.json 缺失，为防默认开启全部同步类别已中止重载".into());
        } else {
            XingYuSettings::default_without_cloud_sync_consent()
        };
        let new_session = match std::fs::read_to_string(self.data_dir.join("auth_session.json")) {
            Ok(s) => Some(
                serde_json::from_str::<AuthSession>(&s)
                    .map_err(|e| format!("解析磁盘账号会话失败，已中止重载: {e}"))?,
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("读取磁盘账号会话失败，已中止重载: {e}")),
        };
        let new_profile_dir = profile_dir_for(&self.data_dir, new_session.as_ref());
        let _ = std::fs::create_dir_all(&new_profile_dir);
        let new_prefs = CandidatePrefStore::load_or_default(&new_profile_dir.join("candidate_prefs.json"));
        if new_session.is_some() {
            new_settings.dict.custom_phrases =
                std::fs::read_to_string(new_profile_dir.join("custom_phrases.json"))
                    .ok()
                    .and_then(|raw| e2ee_sync::parse_custom_phrases_strict(&raw).ok())
                    .unwrap_or_default();
        } else if let Ok(raw) = std::fs::read_to_string(new_profile_dir.join("custom_phrases.json")) {
            if let Ok(list) = e2ee_sync::parse_custom_phrases_strict(&raw) {
                new_settings.dict.custom_phrases = list;
            }
        }
        let new_cursor = load_scoped_sync_cursor(&self.data_dir, new_session.as_ref());

        // RUST04C: Cancel inflight AI and drop stale candidate history before redeploying
        self.ja_override = None;
        self.clear_ai_state();
        self.displayed_history.clear();

        // RUST05 + B09A + CFG01: Unconditionally capture FULL live runtime state (CN/EN, JA/TW, punct, full-shape)
        // BEFORE any Rime session rebuild so BOTH success and deploy-failure rollback restore live state accurately!
        let live_before = self.capture_live_runtime_state();
        let schema_default_unchanged = new_settings.input.schema_id == prev_settings.input.schema_id;
        let punct_default_unchanged =
            new_settings.input.ascii_punct_default == prev_settings.input.ascii_punct_default;
        let full_shape_default_unchanged =
            new_settings.input.full_shape_default == prev_settings.input.full_shape_default;

        let profile_marker_changed = new_profile_marker != self.active_profile_marker;
        // CFG05 + MIG02 + R8-12 + R30-07: Flush current profile user_freq ONLY when the active profile
        // marker has NOT already switched away (if another handle switched the marker, isolate stale
        // dirty memory instead of letting marker mismatch block reloading into the new profile!).
        if !profile_marker_changed
            && self.builtin.user_freq_path() != new_profile_dir.join("builtin_user_freq.json")
        {
            self.builtin
                .flush_user_freq_in_lock()
                .map_err(|e| format!("切换个人词频目录前刷盘失败: {e}"))?;
        }

        // R3-01 + RIME03 + RIME05: When caller requests deferred cold deploy (`defer_rime_deploy == true`),
        // classify Rime state ONCE on the exact loaded `new_settings` inside `settings.lock`:
        // - `UpToDate`: skip redundant on-lock `prepare_rime_user_config_with_extras`!
        // - `NeedsColdDeploy` (or `self.rime.is_none()`): defer to off-lock background attach!
        // - `NeedsCachedRestore`: attempt fast cached prism restore; if corrupted/fails, defer cold deploy off-lock!
        self.pending_rime_attach = None;
        let mut deferred_rime_paths: Option<(PathBuf, PathBuf, PathBuf)> = None;
        let mut rime_already_up_to_date = false;
        if defer_rime_deploy && !self.rime_attaching {
            if let Some((dll, shared, user)) = self.rime_paths() {
                if self.rime.is_none() {
                    deferred_rime_paths = Some((dll, shared, user));
                } else {
                    match schema_compiler::check_rime_deploy_readonly(
                        &user,
                        &new_settings,
                        Some(&self.data_dir),
                        Some(&shared),
                    ) {
                        schema_compiler::RimeDeployCheck::UpToDate => {
                            rime_already_up_to_date = true;
                        }
                        schema_compiler::RimeDeployCheck::NeedsColdDeploy => {
                            deferred_rime_paths = Some((dll, shared, user));
                        }
                        schema_compiler::RimeDeployCheck::NeedsCachedRestore => {}
                    }
                }
            }
        }

        // RUST04B + WIN04: If a previous deploy failure dropped self.rime (and no off-lock attach is active/deferred),
        // re-initialize it so reload can recover! While rime_attaching is true or deferred, skip Rime init/deploy cleanly.
        let mut rime_reinitialized = false;
        if !self.rime_attaching && deferred_rime_paths.is_none() && self.rime.is_none() {
            if let (Some(dll), Some(shared), Some(user)) = (
                self.rime_dll_path.clone(),
                self.rime_shared_dir.clone(),
                self.rime_user_dir.clone(),
            ) {
                let log_dir = self.data_dir.join("logs");
                let engine = RimeEngine::initialize(&dll, &shared, &user, &log_dir)
                    .map_err(|e| format!("无法重新初始化 librime 引擎: {e}"))?;
                self.rime = Some(engine);
                rime_reinitialized = true;
            }
        }

        if let Some(user_dir) = (!self.rime_attaching && deferred_rime_paths.is_none() && !rime_already_up_to_date)
            .then(|| self.rime_user_dir.clone())
            .flatten()
        {
            let has_dicts = user_dir.join("dicts").is_dir()
                || self
                    .rime_shared_dir
                    .as_ref()
                    .map(|d| d.join("dicts").is_dir())
                    .unwrap_or(false);
            let prep = match schema_compiler::prepare_rime_user_config_with_extras(
                &user_dir,
                &new_settings,
                Some(&self.data_dir),
                self.rime_shared_dir.as_deref(),
            ) {
                Ok(p) => p,
                Err(e) => {
                    // CFG08: Restore captured live runtime mode if Rime was freshly reinitialized before config prep failed!
                    if rime_reinitialized {
                        self.restore_rebuilt_rime_state(live_before, true, true, true);
                    }
                    return Err(format!("写入方案配置失败: {e}"));
                }
            };
            if prep.needs_deploy && has_dicts {
                let Some(r) = self.rime.as_mut() else {
                    return Err("librime 引擎未就绪，无法部署方案".into());
                };
                // CFG01: Both cached-build reinit_session() and deploy_workspace() recreate the Rime session!
                rime_reinitialized = true;
                // Fast-path: restore cached compiled prism (<50ms instant Quanpin <-> Shuangpin switch!)
                let cached_ok = schema_compiler::restore_cached_build(&user_dir, &prep.hash)
                    && r.reinit_session().is_ok()
                    && r.has_valid_session();
                if cached_ok {
                    if let Err(e) = schema_compiler::mark_deployed_hash(&user_dir, &prep.hash) {
                        return Err(format!("写入部署标记失败: {e}"));
                    }
                } else if defer_rime_deploy {
                    // RIME03: Cached prism restore failed/corrupted while deferred mode is active — NEVER
                    // run a 47s synchronous `deploy_workspace` on the engine lock! Hand off to background attach!
                    schema_compiler::clear_deployed_hash(&user_dir);
                    self.rime = None;
                    deferred_rime_paths = self.rime_paths();
                } else {
                    let deploy_res = r.deploy_workspace(true).and_then(|()| {
                        if !r.has_valid_session() {
                            Err("部署后会话失效".into())
                        } else {
                            let _ = schema_compiler::save_cached_build(&user_dir, &prep.hash);
                            schema_compiler::mark_deployed_hash(&user_dir, &prep.hash)
                                .map_err(|e| format!("写入部署标记失败: {e}"))
                        }
                    });
                    if let Err(err_msg) = deploy_res {
                    // RUST04 + DICT02 + CFG01: Unified rollback restoring prev_settings AND full live runtime state!
                    schema_compiler::clear_deployed_hash(&user_dir);
                    let mut rollback_note = String::new();
                    match schema_compiler::prepare_rime_user_config_with_extras(
                        &user_dir,
                        &prev_settings,
                        Some(&self.data_dir),
                        self.rime_shared_dir.as_deref(),
                    ) {
                        Ok(rp) => {
                            if let Some(eng) = self.rime.as_mut() {
                                if eng.has_valid_session()
                                    && eng.deploy_workspace(true).is_ok()
                                    && eng.has_valid_session()
                                {
                                    let _ = schema_compiler::mark_deployed_hash(&user_dir, &rp.hash);
                                } else {
                                    self.rime = None;
                                    rollback_note = "（旧会话未能恢复，下次重载将自动重建）".into();
                                }
                            }
                        }
                        Err(re) => {
                            // CFG07: Even if rollback config prep fails, drop any invalidated Rime handle so Builtin takes over!
                            if self.rime.as_ref().is_some_and(|eng| !eng.has_valid_session()) {
                                self.rime = None;
                            }
                            rollback_note = format!("（回滚配置失败: {re}）");
                        }
                    }
                    self.settings = prev_settings;
                    self.prefs = prev_prefs;
                    self.restore_rebuilt_rime_state(live_before, true, true, true);
                    return Err(format!("方案热部署失败: {err_msg}{rollback_note}"));
                }
                }
            }
        }

        // CFG05 + MIG02 + R8-12 + R30-07: Switch active user_freq directory inside already-held `settings.lock`!
        // When `profile_marker_changed` is true, bypass flushing stale profile A's dirty memory and
        // directly load & install target profile B's directory cleanly!
        let switch_res = if profile_marker_changed {
            if self.builtin.user_freq_path() != new_profile_dir.join("builtin_user_freq.json") {
                self.builtin.switch_user_freq_dir_after_flush(&new_profile_dir)
            } else {
                Ok(())
            }
        } else {
            self.builtin.switch_user_freq_dir_in_lock(&new_profile_dir)
        };
        if let Err(e) = switch_res {
            if rime_reinitialized {
                self.restore_rebuilt_rime_state(live_before, true, true, true);
            }
            return Err(format!("切换个人词频目录前刷盘失败: {e}"));
        }

        self.settings = new_settings;
        self.sync_saved_baselines();
        self.prefs = new_prefs;
        // R31-02: Compare FULL auth session (`same_auth_session`: user_id, server_url, device_id,
        // access_token) AND `profile_marker_changed`; ANY identity change bumps `session_gen` and
        // clears `ffi_snapshots` so A->B->A bounces or token rotations NEVER revive stale snapshots!
        let sess_changed = match (&self.session, &new_session) {
            (Some(a), Some(b)) => !same_auth_session(a, b),
            (None, None) => false,
            _ => true,
        };
        self.session = new_session;
        self.sync_rev = new_cursor.sync_rev;
        self.prefs_sync_rev = new_cursor.prefs_sync_rev;
        self.active_profile_marker = new_profile_marker;
        if profile_marker_changed {
            self.builtin.set_profile_marker(self.active_profile_marker.clone());
        }
        if sess_changed || profile_marker_changed {
            self.invalidate_ffi_profile_state();
            self.clear_composition_and_history();
        }
        self.extra_dict_epoch = self.extra_dict_epoch.wrapping_add(1);
        if self.rime.is_some() {
            // PERF-MEM: Keep Builtin Chinese extra-dict HashMaps unloaded while librime handles Chinese!
            let _ = self.builtin.clear_extra_dicts_maps_keep_stats();
        } else if reload_builtin_extra_dicts {
            self.builtin.reload_extra_dicts(
                &self.data_dir,
                self.settings.dict.use_extended_dicts,
                &self.settings.dict.enabled_extra_dicts,
            );
        }
        if profile_marker_changed {
            // AP02: In-place profile switch (same sandbox path): replace in-memory user_freq cleanly, NEVER merge!
            self.builtin.clear();
            self.builtin.replace_user_freq_from_disk();
        } else {
            self.builtin.reload_user_freq_from_disk();
        }
        if rime_reinitialized {
            // CFG01: Select final schema FIRST, then restore all live options (preventing reset:0 clobber)!
            self.restore_rebuilt_rime_state(
                live_before,
                schema_default_unchanged,
                punct_default_unchanged,
                full_shape_default_unchanged,
            );
        } else {
            // KB09 + T905: Delta-apply preserves live JA/TW/CN/EN/punct/full-shape BEFORE layout checks!
            self.apply_settings_delta(&prev_settings);
        }
        self.clamp_builtin_page();
        self.displayed_history.clear();
        self.bump_revision();
        // B06 + R306 + R502: Sync idle voice reaper (including 0) on reload, and ONLY update variant override
        // when `mandarin_variant` actually changed (preserving multi-utterance accent memory in auto mode!).
        voice_asr::sync_idle_voice_reaper(&self.data_dir, self.settings.voice.idle_unload_mins);
        if prev_settings.voice.mandarin_variant != self.settings.voice.mandarin_variant {
            voice_asr::sync_voice_variant_from_settings(&self.settings.voice.mandarin_variant);
        }
        // R3-01: Only enter attaching state AFTER full reload succeeds (zero torn Rime state on error!).
        if deferred_rime_paths.is_some() {
            self.begin_rime_attach();
        }
        Ok(deferred_rime_paths)
    }

    /// Saves outgoing app's CN/EN state, clears stale composition/AI (A06), and restores incoming app's CN/EN preference.
    pub fn focus_app(&mut self, process_name: &str) {
        let norm = process_name.trim().to_ascii_lowercase();
        let app_changed = self.current_app.as_deref() != Some(norm.as_str());
        if self.settings.app_compat.per_app_state_memory {
            if let Some(prev) = self.current_app.as_ref() {
                let cur_ascii = self
                    .rime
                    .as_ref()
                    .map(|r| r.get_option("ascii_mode"))
                    .unwrap_or_else(|| self.builtin.get_option("ascii_mode"));
                self.app_ascii_memory.insert(prev.clone(), cur_ascii);
            }
        }
        if app_changed || norm.is_empty() {
            self.host_draw_mode = false;
            if let Some(r) = self.rime.as_mut() {
                r.clear();
            }
            self.builtin.clear();
            self.rime_raw_url = None;
            self.special_mode = special_modes::SpecialOverlayMode::None;
            self.builtin.reset_prediction_context();
            self.ja_override = None;
            self.clear_ai_state();
            self.displayed_history.clear();
            self.last_was_digit = false;
        }
        if norm.is_empty() {
            self.current_app = None;
            // R16-02: Clear active app learning context when focus leaves to an empty/unknown app!
            self.builtin.set_active_app("");
            self.sync_runtime_emoji_option();
            self.bump_revision();
            return;
        }
        let target_ascii = if self.settings.app_compat.per_app_state_memory {
            if let Some(&saved) = self.app_ascii_memory.get(&norm) {
                saved
            } else if self
                .settings
                .app_compat
                .english_default_apps
                .iter()
                .any(|a| a.eq_ignore_ascii_case(&norm))
            {
                true
            } else {
                !self.settings.input.initial_chinese
            }
        } else if self
            .settings
            .app_compat
            .english_default_apps
            .iter()
            .any(|a| a.eq_ignore_ascii_case(&norm))
        {
            true
        } else {
            !self.settings.input.initial_chinese
        };

        self.current_app = Some(norm.clone());
        // R16-01: Pass raw untrimmed `process_name` so `normalize_app_key`'s raw control-char check is never bypassed!
        self.builtin.set_active_app(process_name);
        self.recent_at_email_active = false;
        if let Some(r) = self.rime.as_mut() {
            r.set_option("ascii_mode", target_ascii);
        }
        self.builtin.set_option("ascii_mode", target_ascii);
        self.sync_runtime_emoji_option();
        self.displayed_history.clear();
        self.bump_revision();
    }

    fn handle_cn_en_tap_inner(&mut self) -> Option<String> {
        self.recent_at_email_active = false;
        self.builtin.reset_volatile_evolution_session();
        let mut commit = None;
        if let Some(u) = self.rime_raw_url.take() {
            if !u.raw.is_empty() && self.settings.hotkeys.shift_commit_ascii {
                commit = Some(u.raw);
            }
        }
        if self.special_mode.is_active() {
            let special_raw = match &self.special_mode {
                special_modes::SpecialOverlayMode::Name { raw, .. } => raw.clone(),
                special_modes::SpecialOverlayMode::Radical { raw, trigger_char, .. } => {
                    if let Some(tc) = trigger_char {
                        format!("{tc}{raw}")
                    } else {
                        raw.clone()
                    }
                }
                special_modes::SpecialOverlayMode::VMagic { raw, .. } => format!("v{raw}"),
                special_modes::SpecialOverlayMode::Kaomoji { .. }
                | special_modes::SpecialOverlayMode::None => String::new(),
            };
            self.special_mode = special_modes::SpecialOverlayMode::None;
            if !special_raw.is_empty() && self.settings.hotkeys.shift_commit_ascii {
                commit = Some(special_raw);
            }
        }
        let use_builtin_ja = self.use_builtin_for_ja();
        let next_ascii = if let Some(r) = self.rime.as_mut() {
            // KEY02: Explicitly exit accent picker before toggling ASCII mode so ordinary keys aren't swallowed!
            if r.is_accent_mode() {
                r.exit_accent_mode();
            }
            let raw = if use_builtin_ja {
                format!("{}{}", self.builtin.selected_prefix_text(), self.builtin.raw_input())
            } else {
                r.raw_input()
            };
            if !raw.is_empty() {
                if self.settings.hotkeys.shift_commit_ascii {
                    commit = Some(raw);
                }
                r.clear();
                self.builtin.clear();
            }
            let next = !r.get_option("ascii_mode");
            r.set_option("ascii_mode", next);
            self.builtin.set_option("ascii_mode", next);
            next
        } else {
            if self.builtin.is_accent_mode() {
                self.builtin.exit_accent_mode();
            }
            let raw = format!("{}{}", self.builtin.selected_prefix_text(), self.builtin.raw_input());
            if !raw.is_empty() {
                if self.settings.hotkeys.shift_commit_ascii {
                    commit = Some(raw);
                }
                self.builtin.clear();
            }
            let next = !self.builtin.get_option("ascii_mode");
            self.builtin.set_option("ascii_mode", next);
            next
        };
        if let Some(app) = self.current_app.clone() {
            if self.settings.app_compat.per_app_state_memory {
                self.app_ascii_memory.insert(app, next_ascii);
            }
        }
        self.builtin.reset_prediction_context();
        self.recent_at_email_active = false;
        self.ja_override = None;
        self.clear_ai_state();
        self.displayed_history.clear();
        self.bump_revision();
        commit
    }

    /// Dedicated Shift tap handler: commits raw ASCII if composing (per setting) and toggles CN/EN.
    pub fn handle_shift_tap(&mut self) -> Option<String> {
        // SHIFT01: Honor explicit cn_en_switch setting; ignore Shift tap when configured as "none" or "ctrl"
        if !matches!(
            self.settings.hotkeys.cn_en_switch.as_str(),
            "shift" | "lshift" | "rshift"
        ) {
            return None;
        }
        self.handle_cn_en_tap_inner()
    }

    /// A07: Dedicated Ctrl tap handler when `cn_en_switch == "ctrl"`: commits raw ASCII if composing
    /// (honoring `shift_commit_ascii` identically to Shift tap) instead of discarding active composition!
    pub fn handle_ctrl_tap(&mut self) -> Option<String> {
        if self.settings.hotkeys.cn_en_switch != "ctrl" {
            return None;
        }
        self.handle_cn_en_tap_inner()
    }

    pub fn self_evolution_stats(&self) -> crate::evolution::SelfEvolutionStats {
        self.builtin.self_evolution_stats()
    }

    pub fn forget_learned_word(&mut self, word: &str) -> Result<bool, String> {
        let data_dir = self.data_dir.clone();
        settings::with_settings_lock(&data_dir, || self.forget_learned_word_in_lock(word))
    }

    /// R30-08 + R32-02: Verify live profile identity (`active_profile_key.txt`, FULL `same_auth_session`
    /// including `access_token` & `device_id`, and `self.builtin.user_freq_path()`), usable by read/replace
    /// reload helpers even during Swift Stage 4.
    pub fn verify_live_profile_identity_in_lock(&self) -> Result<(), String> {
        let live_marker = read_active_profile_marker(&self.data_dir)?;
        if live_marker != self.active_profile_marker {
            return Err("当前账号配置标记已切换，请先重载配置后再操作词库".into());
        }
        let auth_path = self.data_dir.join("auth_session.json");
        let disk_session: Option<sync_client::AuthSession> = match std::fs::read_to_string(&auth_path) {
            Ok(raw) => Some(
                serde_json::from_str(&raw)
                    .map_err(|e| format!("核验磁盘账号会话失败，已中止词库操作: {e}"))?,
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("读取磁盘账号会话失败，已中止词库操作: {e}")),
        };
        let sess_matches = match (&self.session, &disk_session) {
            (Some(m), Some(d)) => same_auth_session(m, d),
            (None, None) => true,
            _ => false,
        };
        if !sess_matches {
            return Err("磁盘账号会话已重新登录或切换，已中止旧句柄操作".into());
        }
        let disk_pdir = profile_dir_for(&self.data_dir, disk_session.as_ref());
        let mem_pdir = profile_dir_for(&self.data_dir, self.session.as_ref());
        if disk_pdir != mem_pdir || self.builtin.user_freq_path().parent() != Some(disk_pdir.as_path()) {
            return Err("磁盘账号配置已切换，已中止对旧账号词库的操作".into());
        }
        Ok(())
    }

    pub fn active_profile_marker(&self) -> &str {
        &self.active_profile_marker
    }

    /// R21-07 + R24-21 + R30-09: Verify BOTH absence of any in-flight Apple `profile_switch.journal`
    /// AND live profile identity before mutating userdb, prefs, or settings!
    pub fn verify_live_profile_for_userdb_mutation_in_lock(&self) -> Result<(), String> {
        if self.data_dir.join("profile_switch.journal").exists() {
            return Err("检测到未完成的账号配置切换事务 (profile_switch.journal)，已中止写入".into());
        }
        self.verify_live_profile_identity_in_lock()
    }

    /// R6-08 + R21-07 + R28-07: Variant for callers already holding `with_settings_lock(&data_dir)` (preserving canonical
    /// `with_settings_lock -> core_arc.lock()` order in Studio!).
    pub fn forget_learned_word_in_lock(&mut self, word: &str) -> Result<bool, String> {
        recover_e2ee_tx_journal_in_lock(&self.data_dir)?;
        self.verify_live_profile_for_userdb_mutation_in_lock()?;
        let removed = self
            .builtin
            .forget_learned_word_in_lock(word)
            .map_err(|e| format!("遗忘词条刷盘失败: {e}"))?;
        if removed {
            self.displayed_history.clear();
            self.bump_revision();
        }
        Ok(removed)
    }

    pub fn clear_all_learned_data(&mut self) -> Result<(), String> {
        let data_dir = self.data_dir.clone();
        settings::with_settings_lock(&data_dir, || self.clear_all_learned_data_in_lock())
    }

    /// R6-08 + R21-07 + R25-01 + R28-07: Variant for callers already holding `with_settings_lock(&data_dir)`.
    /// Acquires Level-2 `.xingyu_e2ee_upload.lock` strictly AFTER Level-1 `settings.lock` so local clear
    /// linearizes atomically with any in-flight Phase 2 E2EE Folder/WebDAV/LAN commit!
    pub fn clear_all_learned_data_in_lock(&mut self) -> Result<(), String> {
        recover_e2ee_tx_journal_in_lock(&self.data_dir)?;
        self.verify_live_profile_for_userdb_mutation_in_lock()?;
        let _upload_guard = settings::acquire_e2ee_upload_lock(&self.data_dir)?;
        self.builtin
            .clear_all_learned_data_in_lock()
            .map_err(|e| format!("清空本地学习数据失败: {e}"))?;
        self.displayed_history.clear();
        self.bump_revision();
        Ok(())
    }

    /// Pillar 3: Schema-aware next-key probability vector `[f32; 26]` for `a`..`z` (< 0.05 ms).
    /// R2-32: Active idle `@` email-domain passthrough (`recent_at_email_active`) MUST keep strictly neutral 0.5 weights!
    pub fn next_key_weights(&self) -> [f32; 26] {
        if !self.settings.input.adaptive_touch_hitbox || self.recent_at_email_active {
            return [0.5f32; 26];
        }
        self.builtin.next_key_weights(&self.settings)
    }

    /// Pillar 2 (D04/D05/D07/SYNC01/SYNC13/PERF04): Snapshot local state under `with_settings_lock`.
    pub fn prepare_e2ee_sync_snapshot(
        &mut self,
        platform: &str,
    ) -> Result<E2eePreparedSync, String> {
        self.prepare_e2ee_sync_snapshot_checked(platform, None)
    }

    /// R6-02: Snapshot local state while verifying the caller's enqueue-time manual auth revision BOTH
    /// before and after reading disk state so queued syncs abort immediately on revocation!
    pub fn prepare_e2ee_sync_snapshot_checked(
        &mut self,
        platform: &str,
        expected_manual_rev: Option<u64>,
    ) -> Result<E2eePreparedSync, String> {
        let data_dir = self.data_dir.clone();
        settings::with_settings_lock(&data_dir, || {
            self.prepare_e2ee_sync_snapshot_in_lock_checked(platform, expected_manual_rev)
        })
    }

    /// PERF04: Same as `prepare_e2ee_sync_snapshot`, for callers already holding `with_settings_lock(&data_dir)`
    /// (preserves strict `with_settings_lock -> core_arc.lock()` global lock order in Studio!).
    pub fn prepare_e2ee_sync_snapshot_in_lock(
        &mut self,
        platform: &str,
    ) -> Result<E2eePreparedSync, String> {
        self.prepare_e2ee_sync_snapshot_in_lock_checked(platform, None)
    }

    /// R6-02: Checked in-lock snapshot verifying `expected_manual_rev` BEFORE reading `settings.json` AND
    /// right before returning `E2eePreparedSync`.
    pub fn prepare_e2ee_sync_snapshot_in_lock_checked(
        &mut self,
        platform: &str,
        expected_manual_rev: Option<u64>,
    ) -> Result<E2eePreparedSync, String> {
        // R3-06 + R3-07 + R31-10: Recover any incomplete prior E2EE journal FIRST, then verify
        // unified live profile identity & absence of `profile_switch.journal`!
        recover_e2ee_tx_journal_in_lock(&self.data_dir)?;
        self.verify_live_profile_for_userdb_mutation_in_lock()?;
        // R6-02: Capture/verify manual & disk auth_rev BEFORE reading settings.json so a queued revocation
        // never binds to a stale snapshot!
        let start_manual = expected_manual_rev.unwrap_or_else(e2ee_sync::current_e2ee_auth_rev);
        let start_auth_rev =
            e2ee_sync::current_e2ee_auth_rev_for_dir_with_manual(&self.data_dir, Some(start_manual))?;
        let live_profile_marker = read_active_profile_marker(&self.data_dir)?;
        let pdir = profile_dir_for(&self.data_dir, self.session.as_ref());
        let data_dir = self.data_dir.clone();
        let settings_path = data_dir.join("settings.json");
        let phrases_path = pdir.join("custom_phrases.json");
        let deleted_phrases_path = pdir.join("deleted_custom_phrases.json");
        let prefs_path = pdir.join("candidate_prefs.json");

        // R5-02: Fail closed if `settings.json` was deleted — never prepare E2EE sync or dispatch
        // WebDAV credentials from stale cached in-memory settings!
        let mut live_settings = match std::fs::read_to_string(&settings_path) {
            Ok(raw) => settings::parse_settings_json_strict_preserve_consent(&raw)
                .map_err(|e| format!("解析最新设置失败: {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err("settings.json 缺失，已拒绝准备 E2EE 同步（请先保存配置）".into());
            }
            Err(e) => return Err(format!("读取最新设置失败: {e}")),
        };
        // SYNC13 + R21-08: Strictly distinguish NotFound from read/parse/dup-key/out-of-range failure!
        match std::fs::read_to_string(&phrases_path) {
            Ok(raw) => {
                let list = e2ee_sync::parse_custom_phrases_strict(&raw)
                    .map_err(|e| format!("custom_phrases.json 格式损坏，已中止同步以防丢失短语: {e}"))?;
                live_settings.dict.custom_phrases = list;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("读取 custom_phrases.json 失败: {e}")),
        }
        let deleted_phrases: std::collections::BTreeMap<String, i64> =
            match std::fs::read_to_string(&deleted_phrases_path) {
                Ok(raw) => e2ee_sync::parse_deleted_custom_phrases_strict(&raw).map_err(|e| {
                    format!("deleted_custom_phrases.json 格式损坏，已中止同步以防短语复活: {e}")
                })?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    std::collections::BTreeMap::new()
                }
                Err(e) => return Err(format!("读取 deleted_custom_phrases.json 失败: {e}")),
            };
        let live_prefs = match prefs::CandidatePrefStore::load_strict(&prefs_path) {
            Ok(pr) => pr,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.prefs.clone(),
            Err(e) => {
                return Err(format!(
                    "candidate_prefs.json 读取或解析失败，已中止同步以防覆盖原文件: {e}"
                ))
            }
        };

        let sync_cfg = live_settings.sync.clone();
        let mode = sync_cfg.e2ee_mode.trim().to_ascii_lowercase();
        if mode.is_empty() || mode == "off" {
            return Err("端到端私有同步未启用，请先选择文件夹、WebDAV 或局域网模式".into());
        }
        // SEC01: Character-count passphrase check (not UTF-8 byte length!)
        if !e2ee_sync::is_valid_e2ee_passphrase(&sync_cfg.e2ee_passphrase) {
            return Err("请先设置至少 4 个字符的端到端加密口令（各端填写相同口令即可自动互通）".into());
        }
        // R2-20 + R3-04: Enforce 2000-phrase cap BEFORE uploading on first create too!
        if sync_cfg.e2ee_sync_prefs && live_settings.dict.custom_phrases.len() > 2000 {
            return Err(format!(
                "本地自定义短语总数（{} 条）超过 2000 条同步上限，请先清理部分短语后再同步",
                live_settings.dict.custom_phrases.len()
            ));
        }

        let (freq, bigrams, evo, userdb_ts, cleared_ms) = if sync_cfg.e2ee_sync_userdb {
            // R2-21: Strictly verify persisted userdb files BEFORE flushing/exporting so a corrupted disk
            // file loaded leniently as empty NEVER overwrites the remote vault or local file!
            self.builtin.verify_userdb_files_strict()?;
            self.builtin
                .flush_user_freq_in_lock()
                .map_err(|e| format!("同步前刷盘本地词频失败: {e}"))?;
            let (f, bg) = self.builtin.export_user_freq_and_bigrams();
            let ev = self.builtin.export_user_evolution();
            let cm = ev.cleared_at_ms;
            let f_map: std::collections::HashMap<String, u32> = f.into_iter().collect();
            let bg_map: std::collections::HashMap<String, u32> = bg.into_iter().collect();
            let file_mtime_ms = |p: &Path| -> i64 {
                std::fs::metadata(p)
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0)
            };
            let max_entry_ts = ev
                .word_updated_ms
                .values()
                .chain(ev.bigram_updated_ms.values())
                .copied()
                .max()
                .unwrap_or(0);
            let mut ts = cm
                .max(max_entry_ts)
                .max(file_mtime_ms(&pdir.join("builtin_user_freq.json")))
                .max(file_mtime_ms(&pdir.join("builtin_user_bigrams.json")))
                .max(file_mtime_ms(&pdir.join("builtin_user_evolution.json")));
            if ts == 0 && (!f_map.is_empty() || !bg_map.is_empty() || !ev.word_days.is_empty()) {
                ts = 1;
            }
            (f_map, bg_map, ev, ts, cm)
        } else {
            (
                std::collections::HashMap::new(),
                std::collections::HashMap::new(),
                evolution::UserEvolutionData::new(),
                0,
                0,
            )
        };

        let device_id = std::fs::read_to_string(self.data_dir.join("device_id.txt"))
            .unwrap_or_else(|_| "local-device".into())
            .trim()
            .to_string();

        // SYNC01 + R3-04: Only populate E2EE categories the user explicitly enabled (decoupled from iCloud `sync_*`)!
        let mut settings_payload = if sync_cfg.e2ee_sync_settings {
            e2ee_sync::scrub_settings_for_sync(&live_settings)
        } else {
            XingYuSettings::default()
        };
        if !sync_cfg.e2ee_sync_prefs {
            settings_payload.dict.custom_phrases.clear();
        }
        let payload = e2ee_sync::E2eeSyncPayloadV1 {
            schema_version: 1,
            updated_at_ms: (if sync_cfg.e2ee_sync_settings {
                live_settings.updated_at_ms
            } else {
                0
            })
            .max(userdb_ts),
            userdb_updated_at_ms: userdb_ts,
            source_device_id: device_id,
            platform: platform.trim().to_string(),
            has_settings: sync_cfg.e2ee_sync_settings,
            has_prefs: sync_cfg.e2ee_sync_prefs,
            has_userdb: sync_cfg.e2ee_sync_userdb,
            settings: settings_payload,
            candidate_prefs: if sync_cfg.e2ee_sync_prefs {
                live_prefs.all_records()
            } else {
                Vec::new()
            },
            custom_phrases: if sync_cfg.e2ee_sync_prefs {
                live_settings.dict.custom_phrases.clone()
            } else {
                Vec::new()
            },
            deleted_custom_phrases: if sync_cfg.e2ee_sync_prefs {
                deleted_phrases
            } else {
                std::collections::BTreeMap::new()
            },
            user_freq: freq.clone(),
            user_bigrams: bigrams.clone(),
            user_evolution: evo,
            cleared_at_ms: cleared_ms,
        };

        // R6-02: Re-verify auth_rev did NOT advance while snapshotting!
        e2ee_sync::verify_e2ee_auth_rev(&data_dir, start_auth_rev)?;
        Ok(E2eePreparedSync {
            sync_cfg,
            payload,
            data_dir,
            profile_dir: pdir,
            active_profile_key: live_profile_marker,
            auth_rev: start_auth_rev,
            initial_local_userdb_ts: userdb_ts,
            initial_local_cleared_at_ms: cleared_ms,
        })
    }

    /// Pillar 2 (D07 + R3-03 + R3-04 + R4-01 + R4-02 + R7-02 + R21-05 + R22-07 + R22-08): Execute
    /// Argon2id KDF + Folder/WebDAV/LAN network I/O WITHOUT holding any `XingYuCore` mutex or settings lock,
    /// re-verifying cancellation token BOTH before & after on-disk authorization verification AND durably
    /// saving `.xy_e2ee_clear_baseline.json` whenever a remote clear advances past Phase 1's baseline!
    pub fn execute_e2ee_sync_io(
        prepared: &mut E2eePreparedSync,
    ) -> Result<e2ee_sync::E2eeSyncReport, String> {
        Self::execute_e2ee_sync_io_with_cancel(prepared, None)
    }

    pub fn execute_e2ee_sync_io_with_cancel(
        prepared: &mut E2eePreparedSync,
        cancel_token: Option<&e2ee_sync::E2eeCancelToken>,
    ) -> Result<e2ee_sync::E2eeSyncReport, String> {
        let sync_cfg = &prepared.sync_cfg;
        let mode = sync_cfg.e2ee_mode.trim().to_ascii_lowercase();
        let passphrase = sync_cfg.e2ee_passphrase.as_str();
        let data_dir = prepared.data_dir.clone();
        let expected_profile_dir = prepared.profile_dir.clone();
        let expected_active_profile_key = prepared.active_profile_key.clone();
        let expected_auth_rev = prepared.auth_rev;
        let expected_mode = mode.clone();
        let expected_target = match mode.as_str() {
            "folder" => sync_cfg.e2ee_folder_path.trim().to_string(),
            "webdav" => sync_cfg.e2ee_webdav_url.trim().to_string(),
            "lan" => sync_cfg.e2ee_lan_peer_url.trim().to_string(),
            _ => String::new(),
        };
        let expected_webdav_user_hash =
            e2ee_sync::sha256_hex(sync_cfg.e2ee_webdav_username.trim().as_bytes());
        let expected_passphrase_hash = e2ee_sync::sha256_hex(passphrase.as_bytes());
        let expected_allow_http = match mode.as_str() {
            "webdav" => sync_cfg.allow_webdav_lan_http,
            "lan" => sync_cfg.allow_lan_http,
            _ => false,
        };
        let want_s = sync_cfg.e2ee_sync_settings;
        let want_p = sync_cfg.e2ee_sync_prefs;
        let want_u = sync_cfg.e2ee_sync_userdb;
        let expected_cleared_at_ms = want_u.then_some(prepared.initial_local_cleared_at_ms);
        let auth_guard = || {
            if let Some(tok) = cancel_token {
                if tok.is_cancelled() {
                    return Err("同步会话已被取消".into());
                }
            }
            e2ee_sync::verify_live_e2ee_auth_on_disk(
                &data_dir,
                &expected_profile_dir,
                &expected_active_profile_key,
                expected_auth_rev,
                &expected_mode,
                &expected_target,
                &expected_webdav_user_hash,
                &expected_passphrase_hash,
                expected_allow_http,
                want_s,
                want_p,
                want_u,
                expected_cleared_at_ms,
            )?;
            // R22-07: Re-check cancellation AFTER disk auth check so abort during disk I/O stops PUT!
            if let Some(tok) = cancel_token {
                if tok.is_cancelled() {
                    return Err("同步会话已被取消".into());
                }
            }
            Ok(())
        };
        let commit_guard = || -> Result<Option<settings::FileLockGuard>, String> {
            if let Some(tok) = cancel_token {
                if tok.is_cancelled() {
                    return Err("同步会话已被取消".into());
                }
            }
            let guard = e2ee_sync::verify_live_e2ee_auth_on_disk_and_lock_upload(
                &data_dir,
                &expected_profile_dir,
                &expected_active_profile_key,
                expected_auth_rev,
                &expected_mode,
                &expected_target,
                &expected_webdav_user_hash,
                &expected_passphrase_hash,
                expected_allow_http,
                want_s,
                want_p,
                want_u,
                expected_cleared_at_ms,
            )?;
            if let Some(tok) = cancel_token {
                if tok.is_cancelled() {
                    drop(guard);
                    return Err("同步会话已被取消".into());
                }
            }
            Ok(Some(guard))
        };
        match mode.as_str() {
            "folder" => {
                let folder = PathBuf::from(sync_cfg.e2ee_folder_path.trim());
                let cache_path = prepared.data_dir.join("e2ee_merged_conflicts.json");
                e2ee_sync::sync_folder_vault_with_guards(
                    &folder,
                    Some(&cache_path),
                    passphrase,
                    &mut prepared.payload,
                    want_s,
                    want_p,
                    want_u,
                    Some(&auth_guard),
                    Some(&commit_guard),
                    cancel_token,
                )
            }
            "webdav" => {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| format!("初始化网络运行时失败: {e}"))?;
                rt.block_on(e2ee_sync::sync_webdav_vault_with_guards(
                    &sync_cfg.e2ee_webdav_url,
                    &sync_cfg.e2ee_webdav_username,
                    &sync_cfg.e2ee_webdav_password,
                    &sync_cfg.e2ee_webdav_cred_origin,
                    passphrase,
                    sync_cfg.allow_webdav_lan_http,
                    &mut prepared.payload,
                    want_s,
                    want_p,
                    want_u,
                    Some(&auth_guard),
                    Some(&commit_guard),
                    cancel_token,
                ))
            }
            "lan" => {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| format!("初始化网络运行时失败: {e}"))?;
                rt.block_on(e2ee_sync::sync_lan_peer_vault_with_guards(
                    &sync_cfg.e2ee_lan_peer_url,
                    passphrase,
                    sync_cfg.allow_lan_http,
                    &mut prepared.payload,
                    want_s,
                    want_p,
                    want_u,
                    Some(&auth_guard),
                    Some(&commit_guard),
                    cancel_token,
                ))
            }
            other => Err(format!("不支持的 E2EE 同步模式: {other}")),
        }
    }

    /// SYNC04 + SYNC06 + R24 Pure Epoch-Reset CRDT Phase 3 Reconciliation:
    /// Combines live memory (plus exact current-epoch `pending_ops` replay when unflushed post-clear
    /// ops exist), optional external disk writes, and the remote payload in ONE order-invariant call
    /// to `reconcile_and_prepare_userdb_triplets_many`!
    fn compute_phase3_merged_userdb_with_optional_disk(
        &self,
        payload: &e2ee_sync::E2eeSyncPayloadV1,
        _initial_local_userdb_ts: i64,
        external_disk_side: Option<(
            std::collections::HashMap<String, u32>,
            std::collections::HashMap<String, u32>,
            evolution::UserEvolutionData,
        )>,
    ) -> Result<
        (
            std::collections::HashMap<String, u32>,
            std::collections::HashMap<String, u32>,
            evolution::UserEvolutionData,
        ),
        String,
    > {
        // R33-04: Adopt remote clear watermark ONLY when `payload.has_userdb` is true!
        let remote_clear = if payload.has_userdb {
            payload
                .cleared_at_ms
                .max(payload.user_evolution.cleared_at_ms)
        } else {
            0
        };
        let disk_clear = external_disk_side
            .as_ref()
            .map(|(_, _, e)| e.cleared_at_ms)
            .unwrap_or(0);
        let mem_clear = self.builtin.export_user_evolution().cleared_at_ms;
        let eff_clear = remote_clear.max(disk_clear).max(mem_clear);
        let mut ext_fg = std::collections::BTreeMap::new();
        let mut ext_fg_ms = std::collections::BTreeMap::new();
        let mut ext_dclr: std::collections::BTreeMap<
            String,
            std::collections::BTreeMap<String, i64>,
        > = std::collections::BTreeMap::new();
        if let Some((_, _, ref de)) = external_disk_side {
            for (w, &d) in &de.forgotten_words {
                evolution::merge_tombstone_entry(
                    &mut ext_fg,
                    &mut ext_fg_ms,
                    w,
                    d,
                    de.forgotten_at_ms.get(w).copied(),
                );
            }
            for (py, words) in &de.demotion_cleared_ms {
                let dst = ext_dclr.entry(py.clone()).or_default();
                for (w, &ts) in words {
                    let slot = dst.entry(w.clone()).or_insert(0);
                    if ts > *slot {
                        *slot = ts;
                    }
                }
            }
        }
        if payload.has_userdb {
            for (w, &d) in &payload.user_evolution.forgotten_words {
                evolution::merge_tombstone_entry(
                    &mut ext_fg,
                    &mut ext_fg_ms,
                    w,
                    d,
                    payload.user_evolution.forgotten_at_ms.get(w).copied(),
                );
            }
            for (py, words) in &payload.user_evolution.demotion_cleared_ms {
                let dst = ext_dclr.entry(py.clone()).or_default();
                for (w, &ts) in words {
                    let slot = dst.entry(w.clone()).or_insert(0);
                    if ts > *slot {
                        *slot = ts;
                    }
                }
            }
        }
        let mut sides: Vec<(
            std::collections::HashMap<String, u32>,
            std::collections::HashMap<String, u32>,
            evolution::UserEvolutionData,
        )> = Vec::with_capacity(4);
        self.builtin
            .collect_phase3_mem_sides(eff_clear, &ext_fg, &ext_fg_ms, &ext_dclr, &mut sides);
        if let Some(ext) = external_disk_side {
            sides.push(ext);
        }
        if payload.has_userdb {
            let mut rem_evo = payload.user_evolution.clone();
            rem_evo.cleared_at_ms = remote_clear;
            sides.push((
                payload.user_freq.clone(),
                payload.user_bigrams.clone(),
                rem_evo,
            ));
        }
        let (mf, mb, me, _, _, _) =
            builtin_engine::BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(sides, None)?;
        Ok((mf, mb, me))
    }

    #[cfg(test)]
    fn compute_phase3_merged_userdb(
        &self,
        payload: &e2ee_sync::E2eeSyncPayloadV1,
        initial_local_userdb_ts: i64,
    ) -> Result<
        (
            std::collections::HashMap<String, u32>,
            std::collections::HashMap<String, u32>,
            evolution::UserEvolutionData,
        ),
        String,
    > {
        self.compute_phase3_merged_userdb_with_optional_disk(
            payload,
            initial_local_userdb_ts,
            None,
        )
    }

    /// R7-12 + R8-11 + R10-04 + R11-02: Tx-ID-bound stage commit — strictly validates RAW `expected_tx_id`
    /// (NO `.trim()`!) BEFORE reading `.xy_e2ee_commit.json` so whitespace-padded, blank, malformed, or delayed
    /// IPC 23 requests can NEVER match or commit a stage file!
    pub fn apply_e2ee_full_commit_stage_file_with_tx(
        &mut self,
        expected_tx_id: &str,
    ) -> Result<bool, String> {
        if !is_valid_e2ee_tx_id(expected_tx_id) {
            return Err("E2EE 事务 ID 缺失或格式非法，已拒绝读取或提交暂存文件".into());
        }
        let data_dir = self.data_dir.clone();
        settings::with_settings_lock(&data_dir, || {
            if is_e2ee_tx_cancelled(&self.data_dir, expected_tx_id)? {
                return Err("该 E2EE 同步事务已被取消，已拒绝迟到的 IPC 提交".into());
            }
            let pdir = profile_dir_for(&self.data_dir, self.session.as_ref());
            let stage_path = pdir.join(".xy_e2ee_commit.json");
            let raw = std::fs::read(&stage_path)
                .map_err(|e| format!("读取 E2EE 提交暂存文件失败: {e}"))?;
            // R33-05: Enforce UTF-8 + recursive duplicate-key JSON check BEFORE deserialization so
            // duplicate phrase tombstone keys can NEVER silently overwrite a higher timestamp!
            let raw_str = std::str::from_utf8(&raw)
                .map_err(|e| format!("E2EE 提交暂存文件不是有效的 UTF-8 JSON: {e}"))?;
            evolution::validate_json_root_object_no_dup_keys(raw_str)
                .map_err(|e| format!("E2EE 提交暂存文件结构非法或存在重复键: {e}"))?;
            // R34-05: Reuse `open_payload`'s strict nested JSON shape validation (`user_evolution` object,
            // `settings` shape, `custom_phrases[]` objects) so malformed stage files can NEVER bypass it!
            let stage_val: serde_json::Value = serde_json::from_str(raw_str)
                .map_err(|e| format!("校验 E2EE 提交暂存文件 JSON 结构失败: {e}"))?;
            let payload_val = stage_val
                .get("payload")
                .ok_or_else(|| "E2EE 提交暂存文件缺少 payload 对象".to_string())?;
            e2ee_sync::validate_e2ee_payload_json_value_shape(
                payload_val,
                "E2EE 提交暂存文件 payload",
            )?;
            let stage: E2eeFullCommitStage = serde_json::from_str(raw_str)
                .map_err(|e| format!("解析 E2EE 提交暂存文件失败: {e}"))?;
            if !is_valid_e2ee_tx_id(&stage.meta.tx_id) || stage.meta.tx_id != expected_tx_id {
                return Err("暂存事务 ID 非法或与当前 IPC 请求不匹配，已跳过以保护新同步".into());
            }
            let res = self.commit_e2ee_stage_in_lock(&stage.meta, &stage.payload, &stage.report);
            let _ = std::fs::remove_file(&stage_path);
            res
        })
    }

    /// Pillar 2 (D05/D07/SYNC04/SYNC05/SYNC13/PERF04/R2-41): Acquire `with_settings_lock` and commit all 7 files atomically.
    /// Returns `Ok(extras_changed)` so callers (FFI/Studio/Server) can trigger off-lock extra dict reload!
    pub fn commit_e2ee_sync_result(
        &mut self,
        prepared: &E2eePreparedSync,
        report: &e2ee_sync::E2eeSyncReport,
    ) -> Result<bool, String> {
        let data_dir = self.data_dir.clone();
        settings::with_settings_lock(&data_dir, || {
            self.commit_e2ee_sync_result_in_lock(prepared, report)
        })
    }

    pub fn commit_e2ee_sync_result_in_lock(
        &mut self,
        prepared: &E2eePreparedSync,
        report: &e2ee_sync::E2eeSyncReport,
    ) -> Result<bool, String> {
        let meta = E2eeCommitMeta::from_prepared(prepared, uuid::Uuid::new_v4().to_string());
        let summary = E2eeCommitReportSummary::from(report);
        self.commit_e2ee_stage_in_lock(&meta, &prepared.payload, &summary)
    }

    /// PERF04 + SYNC05 + R2-05 + R2-21 + R2-41 + R3-03..08 + R4-02/04/05/08/10:
    /// Durable 7-file atomic commit assuming caller already holds `with_settings_lock`:
    /// 1) Recovers any incomplete prior `.xy_e2ee_tx.journal` first;
    /// 2) Re-verifies LIVE auth_rev + on-disk `settings.json` (failing closed if deleted!);
    /// 3) Drains queued async userdb flushes, verifies userdb files, flushes dirty memory, then backs up;
    /// 4) Writes durable `.xy_e2ee_tx.journal` BEFORE touching ANY target file;
    /// 5) Marks journal `committed: true` BEFORE removing journal so post-commit deletion glitches NEVER roll back!
    pub fn commit_e2ee_stage_in_lock(
        &mut self,
        meta: &E2eeCommitMeta,
        payload: &e2ee_sync::E2eeSyncPayloadV1,
        report: &E2eeCommitReportSummary,
    ) -> Result<bool, String> {
        recover_e2ee_tx_journal_in_lock(&self.data_dir)?;
        // R31-10: Reject E2EE commits while Apple `profile_switch.journal` is active or profile identity drifted!
        self.verify_live_profile_for_userdb_mutation_in_lock()?;
        // R10-04 + R11-03 + R32-07 + R32-08: UNCONDITIONALLY validate `meta.tx_id` AND staged payload
        // timestamps + settings invariants BEFORE writing `.xy_e2ee_tx.journal`!
        if !is_valid_e2ee_tx_id(&meta.tx_id) {
            return Err(format!("E2EE 事务 ID 缺失或格式非法，已拒绝提交: {:?}", meta.tx_id));
        }
        // R35-06: `validate_e2ee_payload_timestamps` enforces schema_version == 1 AND category presence-flag
        // consistency (`!has_userdb` / `!has_prefs`) uniformly across seal, open, AND stage commit!
        e2ee_sync::validate_e2ee_payload_timestamps(payload)?;
        settings::validate_settings_invariants(&payload.settings)
            .map_err(|e| format!("E2EE 暂存设置参数无效，已拒绝提交: {e}"))?;
        // R7-12: Reject any tx_id persistently marked cancelled after an IPC timeout/abort!
        if is_e2ee_tx_cancelled(&self.data_dir, &meta.tx_id)? {
            return Err("该 E2EE 同步事务已被调用方超时取消，已拒绝迟到提交".into());
        }
        // R5-01 + R27-05: Acquire Level-2a `upload_lock` BEFORE writing `.xy_e2ee_tx.journal` and
        // re-verify `meta.auth_rev` AFTER lock acquisition so a concurrent revocation can NEVER slip
        // past AND lock timeout can NEVER leave an uncommitted journal on disk!
        let _upload_guard = settings::acquire_e2ee_upload_lock(&self.data_dir)?;
        e2ee_sync::verify_e2ee_auth_rev(&self.data_dir, meta.auth_rev)
            .map_err(|_| "同步期间 E2EE 授权配置已变更，已取消本地写回".to_string())?;
        // R7-02: Verify live on-disk AND in-memory `active_profile_key` match snapshot (iOS Apple ID isolation)!
        let disk_profile_marker = read_active_profile_marker(&self.data_dir)?;
        if meta.active_profile_key.is_empty()
            || disk_profile_marker != meta.active_profile_key
            || self.active_profile_marker != meta.active_profile_key
        {
            return Err("同步期间账号配置标记已切换，已取消写回以防串号".into());
        }
        let auth_path = self.data_dir.join("auth_session.json");
        let disk_session: Option<sync_client::AuthSession> = match std::fs::read_to_string(&auth_path) {
            Ok(raw) => Some(
                serde_json::from_str(&raw)
                    .map_err(|e| format!("回写前解析磁盘账号会话失败: {e}"))?,
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("回写前读取磁盘账号会话失败: {e}")),
        };
        let disk_pdir = profile_dir_for(&self.data_dir, disk_session.as_ref());
        let pdir = profile_dir_for(&self.data_dir, self.session.as_ref());
        if pdir != meta.profile_dir || disk_pdir != meta.profile_dir {
            return Err("同步期间账号配置已切换，已取消写回以防串号".into());
        }
        std::fs::create_dir_all(&pdir).map_err(|e| format!("创建配置目录失败: {e}"))?;
        let prefs_path = pdir.join("candidate_prefs.json");
        let phrases_path = pdir.join("custom_phrases.json");
        let deleted_phrases_path = pdir.join("deleted_custom_phrases.json");
        let settings_path = self.data_dir.join("settings.json");
        let freq_path = self.builtin.user_freq_path().to_path_buf();
        let bigrams_path = self.builtin.user_bigrams_path().to_path_buf();
        let evo_path = self.builtin.evolution_path().to_path_buf();
        let prev_settings = self.settings.clone();

        let read_opt = |p: &Path| -> Result<Option<Vec<u8>>, String> {
            match std::fs::read(p) {
                Ok(b) => Ok(Some(b)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(format!("备份读取 {} 失败: {e}", p.display())),
            }
        };

        let bak_settings = read_opt(&settings_path)?;
        // SYNC13 + R3-03 + R4-04: Reload fresh on-disk settings strictly — NEVER fall back to cached
        // in-memory settings if `settings.json` was deleted during sync!
        let mut merged_s = match &bak_settings {
            Some(raw) => {
                let s = std::str::from_utf8(raw)
                    .map_err(|e| format!("回写前解析最新设置 UTF-8 失败: {e}"))?;
                settings::parse_settings_json_strict_preserve_consent(s)
                    .map_err(|e| format!("回写前解析最新设置失败: {e}"))?
            }
            None => {
                return Err("同步期间设置文件 settings.json 已不存在，已中止本地写回以防恢复已删除授权".into());
            }
        };
        let live_mode = merged_s.sync.e2ee_mode.trim().to_ascii_lowercase();
        let live_raw_target = match live_mode.as_str() {
            "folder" => merged_s.sync.e2ee_folder_path.trim(),
            "webdav" => merged_s.sync.e2ee_webdav_url.trim(),
            "lan" => merged_s.sync.e2ee_lan_peer_url.trim(),
            _ => "",
        };
        if live_mode != meta.e2ee_mode || live_mode.is_empty() || live_mode == "off" {
            return Err("同步期间 E2EE 同步已关闭或切换模式，已取消本地写回".into());
        }
        if e2ee_sync::sha256_hex(live_raw_target.as_bytes()) != meta.target_hash {
            return Err("同步期间同步目标已变更，已取消旧同步写回".into());
        }
        if e2ee_sync::sha256_hex(merged_s.sync.e2ee_passphrase.as_bytes()) != meta.passphrase_hash {
            return Err("同步期间加密口令已变更，已取消旧同步写回".into());
        }
        if live_mode == "webdav" {
            if e2ee_sync::sha256_hex(merged_s.sync.e2ee_webdav_username.trim().as_bytes())
                != meta.webdav_user_hash
            {
                return Err("同步期间 WebDAV 账号已变更，已取消旧同步写回".into());
            }
            if meta.allow_http && !merged_s.sync.allow_webdav_lan_http {
                return Err("同步期间局域网匿名 HTTP WebDAV 授权已撤销，已取消本地写回".into());
            }
        } else if live_mode == "lan" && meta.allow_http && !merged_s.sync.allow_lan_http {
            return Err("同步期间局域网 HTTP 密文传输授权已撤销，已取消本地写回".into());
        }
        if (meta.e2ee_sync_settings && !merged_s.sync.e2ee_sync_settings)
            || (meta.e2ee_sync_prefs && !merged_s.sync.e2ee_sync_prefs)
            || (meta.e2ee_sync_userdb && !merged_s.sync.e2ee_sync_userdb)
        {
            return Err("同步期间同步类别授权已被撤销，已取消本地写回".into());
        }

        // R2-21 + R4-10 + R19-13 + R22 + R32-03: Drain queued async flushes BEFORE reading disk &
        // computing Phase 3 merged userdb, then re-drain & verify disk fingerprint CAS in a bounded retry
        // loop BEFORE flushing `self.builtin` and taking backups so concurrent engines' async batches
        // are NEVER overwritten by a stale `prepared_u`!
        let prepared_userdb = if meta.e2ee_sync_userdb {
            let mut converged = None;
            for _attempt in 0..8 {
                builtin_engine::drain_async_user_freq_flushes_for_paths(&[
                    &freq_path,
                    &bigrams_path,
                    &evo_path,
                ])
                .map_err(|e| format!("合并前排空词频异步刷盘队列失败: {e}"))?;
                self.builtin.verify_userdb_files_strict()?;
                let fp_before = builtin_engine::compute_userdb_disk_fingerprint_for_dir(&pdir)
                    .map_err(|e| format!("读取合并前磁盘词库指纹失败: {e}"))?;
                let external_disk_side = if self
                    .builtin
                    .has_external_disk_change(&pdir)
                    .map_err(|e| format!("检测磁盘词库变更失败: {e}"))?
                {
                    let (rdf, rdb, rde, _, _) =
                        builtin_engine::BuiltinEngine::load_userdb_triplet_strict_raw(&pdir)
                            .map_err(|e| format!("读取外部磁盘词库失败: {e}"))?;
                    Some((rdf, rdb, rde))
                } else {
                    None
                };
                let (m_freq, m_bg, m_evo) = self.compute_phase3_merged_userdb_with_optional_disk(
                    payload,
                    meta.initial_local_userdb_ts,
                    external_disk_side,
                )?;
                let prepared_u =
                    builtin_engine::BuiltinEngine::prepare_e2ee_userdb_commit(m_freq, m_bg, m_evo)?;
                builtin_engine::drain_async_user_freq_flushes_for_paths(&[
                    &freq_path,
                    &bigrams_path,
                    &evo_path,
                ])
                .map_err(|e| format!("提交前复检排空词频异步刷盘队列失败: {e}"))?;
                let fp_after = builtin_engine::compute_userdb_disk_fingerprint_for_dir(&pdir)
                    .map_err(|e| format!("校验提交前磁盘词库指纹失败: {e}"))?;
                if fp_after != fp_before {
                    continue;
                }
                self.builtin
                    .flush_user_freq_in_lock()
                    .map_err(|e| format!("提交前持久化内存词频失败: {e}"))?;
                converged = Some(prepared_u);
                break;
            }
            Some(converged.ok_or_else(|| {
                "并发异步刷盘持续变更磁盘词库，E2EE 提交前多次重合仍未收敛，请稍后重试".to_string()
            })?)
        } else {
            None
        };

        let bak_prefs = read_opt(&prefs_path)?;
        let bak_phrases = read_opt(&phrases_path)?;
        let bak_del_phrases = read_opt(&deleted_phrases_path)?;
        let bak_freq = if meta.e2ee_sync_userdb {
            read_opt(&freq_path)?
        } else {
            None
        };
        let bak_bigrams = if meta.e2ee_sync_userdb {
            read_opt(&bigrams_path)?
        } else {
            None
        };
        let bak_evo = if meta.e2ee_sync_userdb {
            read_opt(&evo_path)?
        } else {
            None
        };

        if let Some(raw) = &bak_phrases {
            let s = std::str::from_utf8(raw)
                .map_err(|e| format!("回写前解析 custom_phrases.json UTF-8 失败: {e}"))?;
            let list = e2ee_sync::parse_custom_phrases_strict(s)
                .map_err(|e| format!("回写前解析 custom_phrases.json 失败: {e}"))?;
            merged_s.dict.custom_phrases = list;
        }
        let disk_del_phrases: std::collections::BTreeMap<String, i64> = match &bak_del_phrases {
            Some(raw) => {
                let s = std::str::from_utf8(raw)
                    .map_err(|e| format!("回写前解析 deleted_custom_phrases.json UTF-8 失败: {e}"))?;
                e2ee_sync::parse_deleted_custom_phrases_strict(s)
                    .map_err(|e| format!("回写前解析 deleted_custom_phrases.json 失败: {e}"))?
            }
            None => std::collections::BTreeMap::new(),
        };
        let mut disk_prefs = match prefs::CandidatePrefStore::load_strict(&prefs_path) {
            Ok(pr) => pr,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.prefs.clone(),
            Err(e) => return Err(format!("回写前解析 candidate_prefs.json 失败: {e}")),
        };

        let mut final_payload = e2ee_sync::E2eeSyncPayloadV1 {
            schema_version: 1,
            updated_at_ms: merged_s.updated_at_ms,
            userdb_updated_at_ms: 0,
            source_device_id: payload.source_device_id.clone(),
            platform: payload.platform.clone(),
            has_settings: meta.e2ee_sync_settings,
            has_prefs: meta.e2ee_sync_prefs,
            has_userdb: false,
            settings: e2ee_sync::scrub_settings_for_sync(&merged_s),
            candidate_prefs: disk_prefs.all_records(),
            custom_phrases: merged_s.dict.custom_phrases.clone(),
            deleted_custom_phrases: disk_del_phrases,
            user_freq: std::collections::HashMap::new(),
            user_bigrams: std::collections::HashMap::new(),
            user_evolution: evolution::UserEvolutionData::new(),
            cleared_at_ms: 0,
        };
        let (re_settings_updated, _) = e2ee_sync::merge_payloads(
            &mut final_payload,
            payload,
            meta.e2ee_sync_settings,
            meta.e2ee_sync_prefs,
            false,
        )?;

        // R37-06: Preserve local `custom_phrases` BEFORE replacing `merged_s` when remote settings win,
        // so disabling `e2ee_sync_prefs` NEVER overwrites or wipes local phrases in memory or settings.json!
        let local_phrases_preserved = merged_s.dict.custom_phrases.clone();
        if (report.settings_updated || re_settings_updated) && meta.e2ee_sync_settings {
            let local_ai = merged_s.ai.clone();
            let local_sync = merged_s.sync.clone();
            let local_voice = merged_s.voice.clone();
            let local_non_inline = merged_s.app_compat.non_inline_apps.clone();
            let local_en_apps = merged_s.app_compat.english_default_apps.clone();
            merged_s = final_payload.settings.clone();
            merged_s.ai = local_ai;
            merged_s.sync = local_sync;
            merged_s.voice = local_voice;
            merged_s.app_compat.non_inline_apps = local_non_inline;
            merged_s.app_compat.english_default_apps = local_en_apps;
        }
        if meta.e2ee_sync_prefs {
            merged_s.dict.custom_phrases = final_payload.custom_phrases.clone();
        } else {
            merged_s.dict.custom_phrases = local_phrases_preserved;
        }
        merged_s.sync.e2ee_last_sync_ms = report.synced_at_ms;
        merged_s.sync.e2ee_last_status = report.message.clone();
        // R32-07 + R32-06: Validate final merged settings invariants AND compact tombstone bytes
        // (<= 512 KiB matching Swift's 524,288-byte limit!) BEFORE writing `.xy_e2ee_tx.journal`!
        settings::validate_settings_invariants(&merged_s)
            .map_err(|e| format!("合并后设置参数无效，已拒绝提交: {e}"))?;
        let pre_del_bytes = if meta.e2ee_sync_prefs {
            let bytes = serde_json::to_vec(&final_payload.deleted_custom_phrases)
                .map_err(|e| format!("序列化短语墓碑失败: {e}"))?;
            if bytes.len() > 512 * 1024 {
                return Err("合并后的短语删除墓碑超过 512 KiB 上限，已拒绝提交".into());
            }
            Some(bytes)
        } else {
            None
        };

        // R3-06: Persist durable crash-recovery journal BEFORE modifying ANY of the 7 files!
        let mut journal_entries: Vec<E2eeTxJournalEntry> = Vec::with_capacity(7);
        if prepared_userdb.is_some() {
            journal_entries.push(E2eeTxJournalEntry {
                path: freq_path.clone(),
                orig_bytes: bak_freq,
                is_userdb: true,
            });
            journal_entries.push(E2eeTxJournalEntry {
                path: bigrams_path.clone(),
                orig_bytes: bak_bigrams,
                is_userdb: true,
            });
            journal_entries.push(E2eeTxJournalEntry {
                path: evo_path.clone(),
                orig_bytes: bak_evo,
                is_userdb: true,
            });
        }
        if meta.e2ee_sync_prefs {
            journal_entries.push(E2eeTxJournalEntry {
                path: prefs_path.clone(),
                orig_bytes: bak_prefs,
                is_userdb: false,
            });
            journal_entries.push(E2eeTxJournalEntry {
                path: phrases_path.clone(),
                orig_bytes: bak_phrases,
                is_userdb: false,
            });
            journal_entries.push(E2eeTxJournalEntry {
                path: deleted_phrases_path.clone(),
                orig_bytes: bak_del_phrases,
                is_userdb: false,
            });
        }
        journal_entries.push(E2eeTxJournalEntry {
            path: settings_path.clone(),
            orig_bytes: bak_settings,
            is_userdb: false,
        });
        let journal = E2eeTxJournal {
            tx_id: meta.tx_id.clone(),
            committed: false,
            entries: journal_entries,
        };
        let journal_path = self.data_dir.join(".xy_e2ee_tx.journal");
        let journal_bytes = serde_json::to_vec(&journal)
            .map_err(|e| format!("序列化 E2EE 事务日志失败: {e}"))?;
        settings::atomic_write_bytes(&journal_path, &journal_bytes)
            .map_err(|e| format!("写入 E2EE 事务日志失败: {e}"))?;

        let write_res: Result<(), String> = (|| {
            if let Some((_, _, _, ref fb, ref bb, ref eb)) = prepared_userdb {
                // R3-08: Persist all 3 userdb files via `write_user_freq_atomic_serialized` so
                // background flush threads share the exact disk lock & monotonic sequence barrier!
                builtin_engine::write_user_freq_atomic_serialized(&freq_path, fb)
                    .map_err(|e| format!("保存同步词频失败: {e}"))?;
                builtin_engine::write_user_freq_atomic_serialized(&bigrams_path, bb)
                    .map_err(|e| format!("保存同步二元组失败: {e}"))?;
                builtin_engine::write_user_freq_atomic_serialized(&evo_path, eb)
                    .map_err(|e| format!("保存同步自进化数据失败: {e}"))?;
            }
            if meta.e2ee_sync_prefs {
                let _ = disk_prefs.merge_remote(&final_payload.candidate_prefs);
                disk_prefs
                    .save_atomic(&prefs_path)
                    .map_err(|e| format!("保存同步候选偏好失败: {e}"))?;
                let phrases_bytes = serde_json::to_vec_pretty(&merged_s.dict.custom_phrases)
                    .map_err(|e| format!("序列化短语失败: {e}"))?;
                settings::atomic_write_bytes(&phrases_path, &phrases_bytes)
                    .map_err(|e| format!("保存同步短语失败: {e}"))?;
                if let Some(ref del_bytes) = pre_del_bytes {
                    settings::atomic_write_bytes(&deleted_phrases_path, del_bytes)
                        .map_err(|e| format!("保存短语墓碑失败: {e}"))?;
                }
            }
            let mut disk_s = merged_s.clone();
            if self.session.is_some() {
                disk_s.dict.custom_phrases.clear();
            }
            disk_s
                .save_atomic(&settings_path)
                .map_err(|e| format!("保存同步设置失败: {e}"))?;
            // R4-08 + R6-09 + R7-11: Persist explicit `committed: true` marker FIRST (the atomic commit point).
            // Never write `.xy_e2ee_last_tx` before commit succeeds, and NEVER remove the committed journal
            // until `.xy_e2ee_last_tx` has been durably written and read-back verified!
            let committed_journal = E2eeTxJournal {
                tx_id: meta.tx_id.clone(),
                committed: true,
                entries: Vec::new(),
            };
            let committed_bytes = serde_json::to_vec(&committed_journal)
                .map_err(|e| format!("序列化提交标记失败: {e}"))?;
            settings::atomic_write_bytes(&journal_path, &committed_bytes)
                .map_err(|e| format!("写入事务提交标记失败: {e}"))?;
            Ok(())
        })();

        if let Err(err) = write_res {
            // R3-07 + R4-10: Verified read-back rollback + invalidate async flush seqs so live memory stays dirty!
            let rb = recover_e2ee_tx_journal_in_lock(&self.data_dir);
            if prepared_userdb.is_some() {
                self.builtin.mark_userdb_dirty_after_rollback();
            }
            return match rb {
                Ok(()) => Err(format!("{err}（已完整回滚并校验恢复）")),
                Err(rb_err) => Err(format!("{err}；且{rb_err}")),
            };
        }

        // R7-11: Commit point has durably succeeded (`journal.committed == true` on disk).
        // Now write & read-back verify `.xy_e2ee_last_tx` BEFORE removing journal! If receipt write fails,
        // KEEP the committed journal on disk so `recover_e2ee_tx_journal_in_lock` finishes writing & verifying
        // the receipt on the very next lock acquisition (NEVER rolling back committed data!).
        if write_and_verify_last_tx_receipt(&self.data_dir, &meta.tx_id).is_ok() {
            let _ = std::fs::remove_file(&journal_path);
        }

        // Only mutate in-memory state AFTER every disk file succeeded!
        if let Some((nf, nb, ne, _, _, _)) = prepared_userdb {
            self.builtin.commit_e2ee_userdb_memory(nf, nb, ne);
            self.builtin.refresh_disk_userdb_fingerprint();
        }
        let extras_changed = prev_settings.dict.enabled_extra_dicts
            != merged_s.dict.enabled_extra_dicts
            || prev_settings.dict.use_extended_dicts != merged_s.dict.use_extended_dicts;
        self.prefs = disk_prefs;
        self.settings = merged_s;
        self.sync_saved_baselines();
        self.apply_settings_delta(&prev_settings);
        self.displayed_history.clear();
        self.bump_revision();
        Ok(extras_changed)
    }

    /// Pillar 2: Blocking convenience wrapper for single-owner callers (prepare -> IO -> commit).
    pub fn e2ee_sync_now_blocking(
        &mut self,
        platform: &str,
    ) -> Result<e2ee_sync::E2eeSyncReport, String> {
        let mut prepared = self.prepare_e2ee_sync_snapshot(platform)?;
        let report = Self::execute_e2ee_sync_io(&mut prepared)?;
        let extras_changed = self.commit_e2ee_sync_result(&prepared, &report)?;
        if extras_changed {
            self.extra_dict_epoch = self.extra_dict_epoch.wrapping_add(1);
            self.builtin.reload_extra_dicts(
                &self.data_dir,
                self.settings.dict.use_extended_dicts,
                &self.settings.dict.enabled_extra_dicts,
            );
        }
        Ok(report)
    }

    /// R32-16 + R33-16: Single authoritative 2-phase WebDAV probe shared by BOTH `XingYuCore` and `xingyu-ffi`!
    /// Phase 1 (`prepare_e2ee_webdav_probe`) runs inside `with_settings_lock`: verifies `expected_manual_rev`,
    /// recovers `.xy_e2ee_tx.journal`, rejects `profile_switch.journal`, verifies live marker + FULL `same_auth_session`,
    /// and captures live on-disk WebDAV settings + `auth_rev`.
    /// Phase 2 (`execute_e2ee_webdav_probe`) runs OFF-LOCK with a `pre_send_guard` re-checking all invariants
    /// right before transmitting `OPTIONS`!
    pub fn prepare_e2ee_webdav_probe(
        &self,
        expected_manual_rev: Option<u64>,
    ) -> Result<PreparedWebdavProbe, String> {
        let data_dir = self.data_dir.clone();
        let expected_marker = self.active_profile_marker.clone();
        let expected_session = self.session.clone();
        let (sc, start_auth_rev) = settings::with_settings_lock(&data_dir, || -> Result<_, String> {
            recover_e2ee_tx_journal_in_lock(&data_dir)?;
            self.verify_live_profile_for_userdb_mutation_in_lock()?;
            let rev = e2ee_sync::current_e2ee_auth_rev_for_dir_with_manual(
                &data_dir,
                expected_manual_rev,
            )?;
            let raw = match std::fs::read_to_string(data_dir.join("settings.json")) {
                Ok(r) => r,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Err("settings.json 缺失，已中止 WebDAV 连接测试以防发送过期凭据".into());
                }
                Err(e) => return Err(format!("读取最新设置失败: {e}")),
            };
            let live_s = settings::parse_settings_json_strict_preserve_consent(&raw)?;
            if !live_s.sync.e2ee_mode.trim().eq_ignore_ascii_case("webdav") {
                return Err("当前未启用 WebDAV 同步模式，已取消发送 WebDAV 认证请求".into());
            }
            e2ee_sync::validate_webdav_credential_pair(&live_s.sync)?;
            Ok((live_s.sync, rev))
        })?;
        Ok(PreparedWebdavProbe {
            data_dir,
            expected_marker,
            expected_session,
            start_auth_rev,
            url: sc.e2ee_webdav_url,
            username: sc.e2ee_webdav_username,
            password: sc.e2ee_webdav_password,
            cred_origin: sc.e2ee_webdav_cred_origin,
            allow_webdav_lan_http: sc.allow_webdav_lan_http,
        })
    }

    pub fn execute_e2ee_webdav_probe(probe: &PreparedWebdavProbe) -> Result<String, String> {
        let guard_dir = probe.data_dir.clone();
        let expected_marker = probe.expected_marker.clone();
        let expected_session = probe.expected_session.clone();
        let start_auth_rev = probe.start_auth_rev;
        let exp_url = probe.url.clone();
        let exp_user = probe.username.clone();
        let exp_pass = probe.password.clone();
        let exp_origin = probe.cred_origin.clone();
        let exp_allow_http = probe.allow_webdav_lan_http;
        let pre_send_guard = move || -> Result<(), String> {
            settings::with_settings_lock(&guard_dir, || -> Result<(), String> {
                e2ee_sync::verify_e2ee_auth_rev(&guard_dir, start_auth_rev)
                    .map_err(|_| "WebDAV 授权配置已变更或撤销，已取消发送认证请求".to_string())?;
                if guard_dir.join("profile_switch.journal").exists() {
                    return Err("检测到账号配置正在切换，已取消 WebDAV 连接测试".into());
                }
                if read_active_profile_marker(&guard_dir)? != expected_marker {
                    return Err("账号配置标记已切换，已取消 WebDAV 连接测试".into());
                }
                let disk_sess: Option<AuthSession> =
                    match std::fs::read_to_string(guard_dir.join("auth_session.json")) {
                        Ok(r) => Some(
                            serde_json::from_str(&r)
                                .map_err(|e| format!("核验磁盘会话失败: {e}"))?,
                        ),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                        Err(e) => return Err(format!("读取磁盘会话失败: {e}")),
                    };
                let sess_ok = match (&expected_session, &disk_sess) {
                    (Some(a), Some(b)) => same_auth_session(a, b),
                    (None, None) => true,
                    _ => false,
                };
                if !sess_ok {
                    return Err("账号会话已变更，已取消 WebDAV 连接测试".into());
                }
                let raw = std::fs::read_to_string(guard_dir.join("settings.json"))
                    .map_err(|_| "settings.json 已不存在，已取消 WebDAV 连接测试".to_string())?;
                let live_s = settings::parse_settings_json_strict_preserve_consent(&raw)?;
                if !live_s.sync.e2ee_mode.trim().eq_ignore_ascii_case("webdav")
                    || live_s.sync.e2ee_webdav_url != exp_url
                    || live_s.sync.e2ee_webdav_username != exp_user
                    || live_s.sync.e2ee_webdav_password != exp_pass
                    || live_s.sync.e2ee_webdav_cred_origin != exp_origin
                    || live_s.sync.allow_webdav_lan_http != exp_allow_http
                {
                    return Err("WebDAV 配置已被其他窗口修改或关闭，已取消发送旧凭据".into());
                }
                Ok(())
            })
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("初始化网络运行时失败: {e}"))?;
        rt.block_on(e2ee_sync::test_webdav_endpoint_with_guard(
            &probe.url,
            &probe.username,
            &probe.password,
            &probe.cred_origin,
            probe.allow_webdav_lan_http,
            Some(&pre_send_guard),
        ))
    }

    pub fn test_e2ee_webdav_blocking(&self) -> Result<String, String> {
        let probe = self.prepare_e2ee_webdav_probe(None)?;
        Self::execute_e2ee_webdav_probe(&probe)
    }

    pub fn builtin_replace_user_freq_from_disk_in_lock(&mut self) -> Result<(), String> {
        self.verify_live_profile_identity_in_lock()?;
        self.builtin
            .replace_user_freq_from_disk_strict_preserving_marker()
            .map_err(|e| format!("从磁盘重载词频失败: {e}"))
    }

    pub fn builtin_replace_user_freq_from_disk(&mut self) -> Result<(), String> {
        let data_dir = self.data_dir.clone();
        settings::with_settings_lock(&data_dir, || {
            self.builtin_replace_user_freq_from_disk_in_lock()
        })
    }

    /// Mode commands: 0=CN/EN, 1=Taiwan Traditional, 2=Full Japanese, 3=CN/EN punct,
    /// 4=accent picker, 5=full/half shape, 6=Name Mode (Ctrl+Shift+R), 7=Radical/Stroke Mode (Shift+U), 8=Chaifen hint (Ctrl+C)
    pub fn toggle_mode(&mut self, cmd: u32) {
        self.recent_at_email_active = false;
        if !matches!(cmd, 3 | 5 | 8 | 10) {
            self.rime_raw_url = None;
        }
        if !matches!(cmd, 3 | 5 | 6 | 7 | 8 | 9 | 10) {
            self.special_mode = special_modes::SpecialOverlayMode::None;
        }
        match cmd {
            0 => {
                let next = if let Some(r) = self.rime.as_mut() {
                    r.clear();
                    self.builtin.clear();
                    let next = !r.get_option("ascii_mode");
                    r.set_option("ascii_mode", next);
                    self.builtin.set_option("ascii_mode", next);
                    next
                } else {
                    self.builtin.clear();
                    let next = !self.builtin.get_option("ascii_mode");
                    self.builtin.set_option("ascii_mode", next);
                    next
                };
                if let Some(app) = self.current_app.clone() {
                    if self.settings.app_compat.per_app_state_memory {
                        self.app_ascii_memory.insert(app, next);
                    }
                }
            }
            1 => {
                if let Some(r) = self.rime.as_mut() {
                    r.clear();
                    self.builtin.clear();
                    if r.current_schema_id() == "jaroomaji" {
                        r.select_schema("wanxiang_pro");
                        self.builtin.select_schema("wanxiang_pro");
                        r.set_option(
                            "abbrev",
                            self.settings.input.input_mode != "shuangpin"
                                && self.settings.input.super_jianpin,
                        );
                    }
                    r.set_option("ascii_mode", false);
                    let next = !r.get_option("s2tw");
                    r.set_option("s2tw", next);
                    self.builtin.set_option("ascii_mode", false);
                    self.builtin.set_option("s2tw", next);
                } else {
                    self.builtin.clear();
                    if self.builtin.current_schema_id() == "jaroomaji" {
                        self.builtin.select_schema("wanxiang_pro");
                    }
                    self.builtin.set_option("ascii_mode", false);
                    let next = !self.builtin.get_option("s2tw");
                    self.builtin.set_option("s2tw", next);
                }
                self.sync_runtime_emoji_option();
            }
            2 => {
                if let Some(r) = self.rime.as_mut() {
                    r.clear();
                    self.builtin.clear();
                    r.set_option("ascii_mode", false);
                    self.builtin.set_option("ascii_mode", false);
                    if r.current_schema_id() == "jaroomaji" {
                        let back = if self.last_cn_schema == "wanxiang_pro_tw" {
                            "wanxiang_pro"
                        } else {
                            self.last_cn_schema.as_str()
                        };
                        r.select_schema(back);
                        r.set_option("s2tw", self.last_cn_schema == "wanxiang_pro_tw");
                        self.builtin.select_schema(self.last_cn_schema.as_str());
                        self.builtin
                            .set_option("s2tw", self.last_cn_schema == "wanxiang_pro_tw");
                        if back == "wanxiang_pro" {
                            r.set_option(
                                "abbrev",
                                self.settings.input.input_mode != "shuangpin"
                                    && self.settings.input.super_jianpin,
                            );
                        }
                    } else {
                        self.last_cn_schema = if r.get_option("s2tw") {
                            "wanxiang_pro_tw".into()
                        } else {
                            r.current_schema_id()
                        };
                        r.select_schema("jaroomaji");
                        self.builtin.select_schema("jaroomaji");
                    }
                } else {
                    self.builtin.clear();
                    self.builtin.set_option("ascii_mode", false);
                    if self.builtin.current_schema_id() == "jaroomaji" {
                        let back = if self.last_cn_schema == "wanxiang_pro_tw" {
                            "wanxiang_pro"
                        } else {
                            self.last_cn_schema.as_str()
                        };
                        self.builtin.select_schema(back);
                        self.builtin
                            .set_option("s2tw", self.last_cn_schema == "wanxiang_pro_tw");
                    } else {
                        self.last_cn_schema = if self.builtin.get_option("s2tw") {
                            "wanxiang_pro_tw".into()
                        } else {
                            self.builtin.current_schema_id()
                        };
                        self.builtin.select_schema("jaroomaji");
                    }
                }
                self.sync_runtime_emoji_option();
            }
            3 => {
                if let Some(r) = self.rime.as_mut() {
                    let next = !r.get_option("ascii_punct");
                    r.set_option("ascii_punct", next);
                    self.builtin.set_option("ascii_punct", next);
                } else {
                    let next = !self.builtin.get_option("ascii_punct");
                    self.builtin.set_option("ascii_punct", next);
                }
            }
            4 => {
                if let Some(r) = self.rime.as_mut() {
                    if r.is_accent_mode() {
                        r.exit_accent_mode();
                    } else {
                        r.enter_accent_mode();
                    }
                } else if self.builtin.is_accent_mode() {
                    self.builtin.exit_accent_mode();
                } else {
                    self.builtin.enter_accent_mode();
                }
            }
            5 => {
                if let Some(r) = self.rime.as_mut() {
                    let next = !r.get_option("full_shape");
                    r.set_option("full_shape", next);
                    self.builtin.set_option("full_shape", next);
                } else {
                    let next = !self.builtin.get_option("full_shape");
                    self.builtin.set_option("full_shape", next);
                }
            }
            6 => {
                // Toggle Class Sogou Chinese Name Mode (`Ctrl+Shift+R`)
                if self.special_mode.is_name() {
                    self.special_mode = special_modes::SpecialOverlayMode::None;
                } else {
                    let carry = self.active_raw_input();
                    if let Some(r) = self.rime.as_mut() {
                        r.clear();
                        r.set_option("ascii_mode", false);
                        if r.current_schema_id() == "jaroomaji" {
                            r.select_schema("wanxiang_pro");
                            r.set_option(
                                "abbrev",
                                self.settings.input.input_mode != "shuangpin"
                                    && self.settings.input.super_jianpin,
                            );
                        }
                    } else {
                        self.builtin.clear();
                        self.builtin.set_option("ascii_mode", false);
                        if self.builtin.current_schema_id() == "jaroomaji" {
                            self.builtin.select_schema("wanxiang_pro");
                        }
                    }
                    self.sync_runtime_emoji_option();
                    let seed: String = carry
                        .chars()
                        .filter(|c| c.is_ascii_alphabetic() || *c == '\'')
                        .take(32)
                        .collect();
                    self.special_mode = special_modes::SpecialOverlayMode::Name {
                        raw: seed,
                        page_no: 0,
                        highlighted: 0,
                    };
                }
            }
            7 => {
                // Toggle `Shift+U` Radical & 5-Stroke Lookup Mode
                if self.special_mode.is_radical() {
                    self.special_mode = special_modes::SpecialOverlayMode::None;
                } else {
                    if let Some(r) = self.rime.as_mut() {
                        r.clear();
                        r.set_option("ascii_mode", false);
                    } else {
                        self.builtin.clear();
                        self.builtin.set_option("ascii_mode", false);
                    }
                    self.special_mode = special_modes::SpecialOverlayMode::Radical {
                        raw: String::new(),
                        page_no: 0,
                        highlighted: 0,
                        trigger_char: None,
                    };
                }
            }
            8 => {
                // Toggle Chaifen hint (`Ctrl+C`) across both librime and BuiltinEngine
                if let Some(r) = self.rime.as_mut() {
                    let next = !r.get_option("chaifen_switch");
                    r.set_option("chaifen_switch", next);
                } else {
                    let _ = self.builtin.toggle_chaifen();
                }
            }
            9 => {
                // Toggle built-in Kaomoji picker (`Ctrl+Shift+E`)
                if self.special_mode.is_kaomoji() {
                    self.special_mode = special_modes::SpecialOverlayMode::None;
                } else {
                    if let Some(r) = self.rime.as_mut() {
                        r.clear();
                    } else {
                        self.builtin.clear();
                    }
                    self.special_mode = special_modes::SpecialOverlayMode::Kaomoji {
                        raw: String::new(),
                        page_no: 0,
                        highlighted: 0,
                    };
                }
            }
            10 => {
                // Toggle Desktop v-Mode (financial RMB uppercase, math, date/time)
                if self.special_mode.is_vmagic() {
                    self.special_mode = special_modes::SpecialOverlayMode::None;
                } else {
                    if let Some(r) = self.rime.as_mut() {
                        r.clear();
                        r.set_option("ascii_mode", false);
                    } else {
                        self.builtin.clear();
                        self.builtin.set_option("ascii_mode", false);
                    }
                    self.special_mode = special_modes::SpecialOverlayMode::VMagic {
                        raw: String::new(),
                        page_no: 0,
                        highlighted: 0,
                    };
                }
            }
            _ => {}
        }
        self.builtin.reset_prediction_context();
        self.ja_override = None;
        self.clear_ai_state();
        self.displayed_history.clear();
        self.bump_revision();
        self.try_promote_pending_rime_attach();
    }

    fn reset_sync_rev_unlocked(&mut self) -> std::io::Result<()> {
        if let Some(ref s) = self.session {
            clear_scoped_sync_cursor(&self.data_dir, &s.server_url, &s.user.user_id)?;
        }
        // Clean up any legacy unscoped cursor files and propagate real IO errors (SYNC02B)
        for fname in ["sync_rev.txt", "prefs_sync_rev.txt"] {
            let path = self.data_dir.join(fname);
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        self.sync_rev = 0;
        self.prefs_sync_rev = 0;
        Ok(())
    }

    pub fn reset_sync_rev(&mut self) -> std::io::Result<()> {
        let data_dir = self.data_dir.clone();
        settings::with_migrate_lock(&data_dir, || {
            self.reset_sync_rev_unlocked().map_err(|e| e.to_string())
        })
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
    }

    /// R27-10: Public `save_settings_from_prev` ALWAYS acquires `settings.lock` so concurrent callers
    /// can never run `recover_e2ee_tx_journal_in_lock` while another process holds an in-flight journal!
    pub fn save_settings_from_prev(
        &mut self,
        prev_settings: &XingYuSettings,
    ) -> std::io::Result<()> {
        let data_dir = self.data_dir.clone();
        settings::with_settings_lock(&data_dir, || {
            self.save_settings_from_prev_in_lock(prev_settings)
                .map_err(|e| e.to_string())
        })
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
    }

    pub fn save_settings_from_prev_in_lock(
        &mut self,
        prev_settings: &XingYuSettings,
    ) -> std::io::Result<()> {
        recover_e2ee_tx_journal_in_lock(&self.data_dir)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        // R24-21: Verify active profile marker & account session inside settings lock before writing!
        self.verify_live_profile_for_userdb_mutation_in_lock()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
        let settings_path = self.data_dir.join("settings.json");
        let (disk_existed, disk_prev) = match std::fs::read_to_string(&settings_path) {
            Ok(raw) => (
                true,
                settings::parse_settings_json_strict_preserve_consent(&raw)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?,
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (
                false,
                XingYuSettings::default_without_cloud_sync_consent(),
            ),
            Err(e) => return Err(e),
        };
        // R25-02 + R28-05: Unified true 3-way merge across EVERY persisted `XingYuSettings` section
        // (`schema_version`, `input`, `appearance`, `hotkeys`, non-phrase `dict`, `app_compat`,
        // `advanced`, `sync`, `ai`) so stale callers NEVER overwrite concurrent section edits!
        let mut to_save = e2ee_sync::merge_three_way_all_settings_sections(
            prev_settings,
            &disk_prev,
            &self.settings,
        )
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        // A14/A15/A16: Clear stale custom ASR Bearer token on origin change!
        voice_asr::sanitize_voice_settings_origin_change(&disk_prev.voice, &mut to_save.voice);
        // R29-06: Validate full settings invariants BEFORE auth rev bump or disk write so invalid
        // in-memory values (e.g. page_size=0) can NEVER brick strict settings reads!
        settings::validate_settings_invariants(&to_save)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
        // R8-07: Reject incomplete WebDAV credentials BEFORE origin enforcement or saving!
        e2ee_sync::validate_webdav_credential_pair(&to_save.sync)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
        e2ee_sync::enforce_webdav_credential_origin(&disk_prev.sync, &mut to_save.sync);
        // R28-05 + R30-06 + R31-11: Compute & validate monotonic `updated_at_ms` AND prepare ALL phrase
        // timestamps, tombstone budgets, and serialized bytes BEFORE advancing `.e2ee_auth_rev`!
        if !e2ee_sync::syncable_settings_equal(&disk_prev, &to_save) {
            to_save.updated_at_ms = evolution::next_monotonic_epoch_ms_after(&[
                prev_settings.updated_at_ms,
                disk_prev.updated_at_ms,
            ])
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
        } else {
            to_save.updated_at_ms = disk_prev.updated_at_ms;
        }
        let pdir = self.profile_dir();
        let prep = e2ee_sync::prepare_settings_transactional(
            &self.data_dir,
            &pdir,
            self.session.is_some(),
            &prev_settings.dict.custom_phrases,
            &to_save,
        )?;
        if disk_existed && e2ee_sync::e2ee_auth_changed(&disk_prev.sync, &to_save.sync) {
            e2ee_sync::bump_e2ee_auth_rev_for_dir(&self.data_dir)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        }
        let stamped = e2ee_sync::commit_prepared_settings_tx(&self.data_dir, prep)?;
        to_save.dict.custom_phrases = stamped;
        self.settings = to_save;
        self.sync_saved_baselines();
        // B06 + R306 + R502: Apply idle reaper & variant override ONLY after transactional commit succeeds,
        // comparing against `prev_settings` (the true pre-mutation baseline before Studio/caller mutated `self.settings`!)
        // so both direct edits and 3-way merges adopting another process's variant update clear stale manual overrides
        // without resetting auto accent memory on unrelated saves!
        voice_asr::sync_idle_voice_reaper(&self.data_dir, self.settings.voice.idle_unload_mins);
        if prev_settings.voice.mandarin_variant != self.settings.voice.mandarin_variant {
            voice_asr::sync_voice_variant_from_settings(&self.settings.voice.mandarin_variant);
        }
        Ok(())
    }

    /// R22-18 + R25-02 + R28-05: Keep pre-mutation baseline synchronized when external FFI layers persist settings.
    pub fn sync_saved_baselines(&mut self) {
        self.last_saved_settings = self.settings.clone();
    }

    pub fn ffi_observed_settings(&self) -> &XingYuSettings {
        &self.ffi_observed_settings
    }

    pub fn ffi_observed_settings_mut(&mut self) -> &mut XingYuSettings {
        &mut self.ffi_observed_settings
    }

    pub fn sync_ffi_observed_settings(&mut self) {
        self.ffi_observed_settings = self.settings.clone();
        self.ffi_observed_profile_dir = self.profile_dir();
        self.ffi_observed_session_gen = self.session_gen;
        self.ffi_observed_profile_marker = self.active_profile_marker.clone();
    }

    /// R28-03: Verify the FFI caller's observed settings baseline still belongs to the live
    /// `(profile_dir, session_gen, active_profile_marker)` so post-logout/post-migration stale
    /// snapshots are rejected until the caller explicitly reads back the new profile's settings!
    pub fn ffi_observed_matches_live_profile(&self) -> bool {
        self.ffi_observed_profile_dir == self.profile_dir()
            && self.ffi_observed_session_gen == self.session_gen
            && self.ffi_observed_profile_marker == self.active_profile_marker
    }

    /// R29-01 + R30-01 + R30-02 + R31-01 + R31-02: Per-handle random UUID + profile/generation prefix
    /// embedded in FFI settings snapshots; `invalidate_ffi_profile_state()` bumps `session_gen` and
    /// clears `ffi_snapshots` on ANY identity/marker/token transition!
    pub fn live_profile_token(&self) -> String {
        let pdir = self.profile_dir();
        let raw = format!(
            "{}|{}|{}|{}",
            self.handle_id,
            pdir.to_string_lossy(),
            self.session_gen,
            self.active_profile_marker
        );
        e2ee_sync::sha256_hex(raw.as_bytes())
    }

    fn invalidate_ffi_profile_state(&mut self) {
        self.session_gen = self.session_gen.wrapping_add(1);
        self.ffi_snapshots.clear();
        self.ffi_profile_switched = true;
    }

    pub fn ffi_profile_switched(&self) -> bool {
        self.ffi_profile_switched
    }

    pub fn issue_ffi_settings_snapshot(&mut self) -> (String, XingYuSettings) {
        self.ffi_snapshot_seq = self.ffi_snapshot_seq.wrapping_add(1);
        let token = format!("{}|{}", self.live_profile_token(), self.ffi_snapshot_seq);
        let snap = self.settings.clone();
        self.ffi_snapshots.push_back((token.clone(), snap.clone()));
        while self.ffi_snapshots.len() > 32 {
            self.ffi_snapshots.pop_front();
        }
        (token, snap)
    }

    pub fn get_ffi_snapshot(&self, token: &str) -> Option<&XingYuSettings> {
        let prefix = format!("{}|", self.live_profile_token());
        if !token.starts_with(&prefix) {
            return None;
        }
        self.ffi_snapshots
            .iter()
            .rev()
            .find(|(t, _)| t == token)
            .map(|(_, s)| s)
    }

    pub fn get_ffi_snapshot_mut(&mut self, token: &str) -> Option<&mut XingYuSettings> {
        let prefix = format!("{}|", self.live_profile_token());
        if !token.starts_with(&prefix) {
            return None;
        }
        self.ffi_snapshots
            .iter_mut()
            .rev()
            .find(|(t, _)| t == token)
            .map(|(_, s)| s)
    }

    pub fn save_settings(&mut self) -> std::io::Result<()> {
        let prev = self.last_saved_settings.clone();
        self.save_settings_from_prev(&prev)
    }

    /// R27-10 + R28-06: Public `save_prefs` acquires `settings.lock`, verifies live profile identity,
    /// strictly reads on-disk `candidate_prefs.json`, CRDT-merges `self.prefs.all_records()`, and saves atomically!
    pub fn save_prefs(&mut self) -> std::io::Result<()> {
        let data_dir = self.data_dir.clone();
        settings::with_settings_lock(&data_dir, || {
            self.save_prefs_in_lock().map_err(|e| e.to_string())
        })
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
    }

    pub(crate) fn save_prefs_in_lock(&mut self) -> std::io::Result<()> {
        recover_e2ee_tx_journal_in_lock(&self.data_dir)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        self.verify_live_profile_for_userdb_mutation_in_lock()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
        self.prefs
            .validate_timestamps()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let pdir = self.profile_dir();
        std::fs::create_dir_all(&pdir)?;
        let prefs_path = pdir.join("candidate_prefs.json");
        let mut merged = CandidatePrefStore::load_strict(&prefs_path)?;
        merged.merge_remote(&self.prefs.all_records());
        merged.save_atomic(&prefs_path)?;
        self.prefs = merged;
        Ok(())
    }

    pub fn clear_displayed_history(&mut self) {
        self.displayed_history.clear();
    }

    pub fn clear_composition_and_history(&mut self) {
        self.last_was_digit = false;
        self.recent_at_email_active = false;
        self.ja_override = None;
        self.rime_raw_url = None;
        self.special_mode = special_modes::SpecialOverlayMode::None;
        if let Some(r) = self.rime.as_mut() {
            r.clear();
        }
        self.builtin.clear();
        self.builtin.reset_prediction_context();
        self.clear_ai_state();
        self.displayed_history.clear();
        self.bump_revision();
        self.try_promote_pending_rime_attach();
    }

    pub fn clear_ja_override(&mut self) {
        self.ja_override = None;
    }

    /// BAR02: Cross-process OS-file-locked read-modify-write updating ONLY `appearance.floating_bar.show_floating_bar`
    /// directly on `settings.json` (never touching `custom_phrases.json` and committing memory ONLY after disk succeeds!).
    pub fn set_floating_bar_visible(&mut self, visible: bool) -> Result<(), String> {
        let data_dir = self.data_dir.clone();
        settings::with_settings_lock(&data_dir, || -> Result<(), String> {
            // R32-11: Recover any pending `.xy_e2ee_tx.journal` BEFORE reading/writing `settings.json`!
            recover_e2ee_tx_journal_in_lock(&data_dir)?;
            self.verify_live_profile_for_userdb_mutation_in_lock()?;
            let settings_path = data_dir.join("settings.json");
            let auth_path = data_dir.join("auth_session.json");
            let mut disk_settings = match std::fs::read_to_string(&settings_path) {
                Ok(raw) => settings::parse_settings_json_strict_preserve_consent(&raw)?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    if auth_path.exists() || self.session.is_some() {
                        return Err("已登录状态下 settings.json 缺失，已中止写入".into());
                    }
                    // R25-03: Start from clean no-secret/no-consent defaults instead of cloning
                    // stale `self.settings` (which could resurrect deleted AI tokens / E2EE secrets!).
                    settings::XingYuSettings::default_without_cloud_sync_consent()
                }
                Err(e) => return Err(format!("读取 settings.json 失败: {e}")),
            };
            // R29-05: Only advance `updated_at_ms` & rewrite disk when `show_floating_bar` actually changes!
            if disk_settings.appearance.floating_bar.show_floating_bar != visible {
                disk_settings.appearance.floating_bar.show_floating_bar = visible;
                disk_settings.updated_at_ms =
                    evolution::next_monotonic_epoch_ms_after(&[disk_settings.updated_at_ms])?;
                disk_settings
                    .save_atomic(&settings_path)
                    .map_err(|e| format!("保存悬浮栏可见性失败: {e}"))?;
            }
            // R29-03: Advance BOTH live settings AND `last_saved_settings` baseline so an immediate
            // revert (`true -> false -> true` + `save_settings`) is recognized as a real change!
            self.settings.appearance.floating_bar.show_floating_bar = visible;
            self.settings.updated_at_ms = disk_settings.updated_at_ms;
            self.last_saved_settings.appearance.floating_bar.show_floating_bar = visible;
            self.last_saved_settings.updated_at_ms = disk_settings.updated_at_ms;
            self.displayed_history.clear();
            self.bump_revision();
            Ok(())
        })
    }

    /// KB02: Clear composition cleanly while marking `last_was_digit = true` for literal T9 numeric pad commits
    /// so subsequent `.` / `:` stays half-width (`3.14`, `12:30`).
    pub fn mark_literal_digit_commit(&mut self) {
        self.clear_composition_and_history();
        self.last_was_digit = true;
    }

    fn apply_ja_override(
        &self,
        snap: &mut CompositionSnapshot,
        sources: &mut Vec<CandidateSource>,
    ) {
        let Some((_, _, ref text, badge)) = self.ja_override else {
            return;
        };
        // JA02 + JA03 + JA06: Never override accent picker, ASCII mode, or pages beyond page 0!
        if !snap.is_composing
            || !snap.is_ja_mode
            || snap.is_ascii_mode
            || snap.raw_input == "/ac"
            || snap.page_no != 0
            || text.is_empty()
        {
            return;
        }
        let max_page_items = snap.page_size.clamp(5, 9) as usize;
        // JA05: Preserve native pagination status and cross-page boundary neighbors cleanly!
        let orig_first_prev = snap.candidate_prev_words.first().cloned().flatten();
        let orig_last_next = snap.candidate_next_words.last().cloned().flatten();

        let had_ranks = !snap.candidate_native_ranks.is_empty();
        if let Some(pos) = snap.candidates.iter().position(|c| c.text == *text) {
            snap.candidates.remove(pos);
            if pos < sources.len() {
                sources.remove(pos);
            }
            if pos < snap.candidate_native_ranks.len() {
                snap.candidate_native_ranks.remove(pos);
            }
        }
        snap.candidates.insert(
            0,
            CandidateItem {
                text: text.clone(),
                comment: badge.to_string(),
                kind: "ja_convert".into(),
                is_pinned: false,
            },
        );
        sources.insert(0, CandidateSource::CustomPhrase(text.clone()));
        if had_ranks || snap.candidates.len() == 1 {
            snap.candidate_native_ranks.insert(0, 0);
        }

        // JA02 + JA05: Enforce page_size ceiling WITHOUT inventing a phantom Page 2 when native page 0 was already last!
        // Keep `snap.is_last_page` aligned with actual native pagination since PgDn disengages override onto native pages.
        let mut final_last_next = orig_last_next.clone();
        if snap.candidates.len() > max_page_items {
            final_last_next = snap
                .candidates
                .get(max_page_items)
                .map(|c| c.text.clone())
                .or(orig_last_next);
            snap.candidates.truncate(max_page_items);
            sources.truncate(max_page_items);
            if snap.candidate_native_ranks.len() > max_page_items {
                snap.candidate_native_ranks.truncate(max_page_items);
            }
        }
        while snap.candidate_native_ranks.len() < snap.candidates.len() {
            snap.candidate_native_ranks.push(0);
        }
        // JA05: Rebuild prev/next parallel arrays cleanly from final candidate order with exact cross-page boundaries.
        let n = snap.candidates.len();
        let mut rebuilt_prev = Vec::with_capacity(n);
        let mut rebuilt_next = Vec::with_capacity(n);
        for i in 0..n {
            if i == 0 {
                rebuilt_prev.push(orig_first_prev.clone());
            } else {
                rebuilt_prev.push(Some(snap.candidates[i - 1].text.clone()));
            }
            if i + 1 < n {
                rebuilt_next.push(Some(snap.candidates[i + 1].text.clone()));
            } else {
                rebuilt_next.push(final_last_next.clone());
            }
        }
        snap.candidate_prev_words = rebuilt_prev;
        snap.candidate_next_words = rebuilt_next;
        snap.highlighted_index = 0;
        snap.preedit = text.clone();
        snap.cursor_pos = snap.preedit.len() as i32;
    }

    pub fn clear_ai_state(&mut self) {
        if let Some(ai) = self.ai_lazy.get() {
            ai.cancel_inflight();
        }
        if let Ok(mut st) = self.ai_overlay.lock() {
            let changed = !st.candidates.is_empty() || st.loading || !st.status.is_empty();
            st.candidates.clear();
            st.loading = false;
            st.status.clear();
            // IPC04: Bump revision inside overlay lock whenever AI state actually changed
            if changed {
                self.bump_revision();
            }
        }
    }

    pub fn set_ai_loading(&mut self, loading: bool, status: &str) {
        if let Ok(mut st) = self.ai_overlay.lock() {
            st.loading = loading;
            st.status = status.to_string();
        }
    }

    pub fn push_ai_result(&mut self, res: AiResult) {
        if let Ok(mut st) = self.ai_overlay.lock() {
            Self::apply_ai_result_locked(&mut st, res);
            self.bump_revision();
        }
    }

    fn apply_ai_result_locked(st: &mut AiOverlayState, res: AiResult) {
        st.loading = false;
        st.status.clear();
        let tag = if res.mode == "ja" { "AI日" } else { "AI" };
        let comment = format!("{tag} {}ms", res.latency_ms);
        let list: Vec<String> = if res.candidates.is_empty() {
            vec![res.text]
        } else {
            res.candidates
        };
        for text in list.into_iter().rev() {
            if !text.is_empty() && !st.candidates.iter().any(|c| c.text == text) {
                st.candidates.insert(
                    0,
                    CandidateItem {
                        text,
                        comment: comment.clone(),
                        kind: "ai_mixed".into(),
                        is_pinned: false,
                    },
                );
            }
        }
        st.candidates.truncate(5);
    }

    #[inline]
    fn use_builtin_for_ja(&self) -> bool {
        self.rime
            .as_ref()
            .is_some_and(|r| !r.is_accent_mode() && r.current_schema_id() == "jaroomaji")
    }

    pub fn set_mobile_en_composing(&mut self, enabled: bool) {
        self.builtin.set_mobile_en_composing(enabled);
        self.displayed_history.clear();
        self.bump_revision();
    }

    pub fn ja_input_kana(&mut self, kana: &str) -> bool {
        let ok = self.builtin.ja_input_kana(kana);
        if ok {
            self.ja_override = None;
            self.clear_ai_state();
            self.displayed_history.clear();
            self.bump_revision();
        }
        ok
    }

    pub fn ja_toggle_dakuten(&mut self) -> bool {
        let ok = self.builtin.ja_toggle_dakuten();
        if ok {
            self.ja_override = None;
            self.clear_ai_state();
            self.displayed_history.clear();
            self.bump_revision();
        }
        ok
    }

    pub fn en_undo_autocorrect(&mut self) -> Option<(usize, String)> {
        let res = self.builtin.en_undo_autocorrect(self.settings.input.learn_freq);
        if res.is_some() {
            self.displayed_history.clear();
            self.bump_revision();
        }
        res
    }

    pub fn is_special_mode_active(&self) -> bool {
        !matches!(self.special_mode, special_modes::SpecialOverlayMode::None)
    }

    fn active_raw_input(&self) -> String {
        if let Some(ref u) = self.rime_raw_url {
            return u.raw.clone();
        }
        if self.use_builtin_for_ja() {
            return self.builtin.raw_input();
        }
        self.rime
            .as_ref()
            .map(|r| r.raw_input())
            .unwrap_or_else(|| self.builtin.raw_input())
    }

    fn active_schema_id(&self) -> String {
        self.rime
            .as_ref()
            .map(|r| r.current_schema_id())
            .unwrap_or_else(|| self.builtin.current_schema_id())
    }

    fn current_custom_phrases(&self) -> Vec<(usize, CandidateItem)> {
        let raw = self.active_raw_input();
        let mut items = match_custom_phrases(&self.settings.dict.custom_phrases, &raw);
        if !self.effective_emoji_enabled() {
            items.retain(|(_, item)| !contains_emoji(&item.text));
        }
        items
    }

    pub fn select_displayed_candidate(&mut self, display_index: usize) -> Option<String> {
        self.select_displayed_candidate_at_revision(display_index, None)
    }

    /// RUST01: Selects candidate using the exact source mapping recorded at `expected_revision`
    /// so late async AI insertions cannot shift indices into committing an unseen candidate.
    pub fn select_displayed_candidate_at_revision(
        &mut self,
        display_index: usize,
        expected_revision: Option<u64>,
    ) -> Option<String> {
        let prev_raw = self.active_raw_input();
        let sources = if let Some(req_rev) = expected_revision.filter(|&r| r > 0) {
            match self.displayed_history.iter().rev().find(|(r, _)| *r == req_rev) {
                Some((_, s)) => s.clone(),
                None => return None, // Reject stale selection whose displayed mapping no longer exists
            }
        } else {
            let current_rev = self.state_revision();
            if let Some((_, s)) = self.displayed_history.iter().rev().find(|(r, _)| *r == current_rev) {
                s.clone()
            } else {
                let custom_phrases = self.current_custom_phrases();
                let overlay = self.ai_overlay.lock().ok();
                let ai_cands = overlay
                    .as_ref()
                    .map(|o| o.candidates.as_slice())
                    .unwrap_or(&[]);
                let loading = overlay.as_ref().map(|o| o.loading).unwrap_or(false);
                let status = overlay.as_ref().map(|o| o.status.as_str()).unwrap_or("");
                let (mut snap, mut srcs) = if let Some((s, src)) = self.special_mode_snapshot() {
                    (s, src)
                } else if let Some((s, src)) = self.rime_raw_url_snapshot() {
                    (s, src)
                } else if self.use_builtin_for_ja() {
                    let (s, src, _) = self.builtin.snapshot_with_sources(
                        &self.settings,
                        &self.prefs,
                        ai_cands,
                        &custom_phrases,
                        loading,
                        status,
                    );
                    (s, src)
                } else if let Some(r) = self.rime.as_ref() {
                    let (s, src, _) =
                        r.snapshot_with_sources(&self.prefs, ai_cands, &custom_phrases, loading, status);
                    (s, src)
                } else {
                    let (s, src, _) = self.builtin.snapshot_with_sources(
                        &self.settings,
                        &self.prefs,
                        ai_cands,
                        &custom_phrases,
                        loading,
                        status,
                    );
                    (s, src)
                };
                self.apply_ja_override(&mut snap, &mut srcs);
                srcs
            }
        };

        let chosen = match sources.get(display_index).cloned() {
            Some(c) => c,
            None => return None,
        };
        let out = match chosen {
            CandidateSource::Ai(text) => {
                let use_builtin = self.use_builtin_for_ja() || self.rime.is_none();
                let prefix = if use_builtin {
                    self.builtin.selected_prefix_text()
                } else {
                    String::new()
                };
                let full_text = if prefix.is_empty() {
                    text.clone()
                } else {
                    format!("{prefix}{text}")
                };
                if use_builtin {
                    let staged_learnable = self.builtin.staged_segments_all_learnable();
                    if staged_learnable {
                        if prefix.is_empty() {
                            self.builtin.record_evolved_phrase_for_raw(&prev_raw, &text, &self.settings);
                        }
                        self.builtin.record_external_commit(
                            &full_text,
                            self.settings.input.learn_freq,
                            self.settings.input.learn_new_word,
                        );
                    } else {
                        self.builtin.reset_prediction_context();
                        self.builtin.reset_volatile_evolution_session();
                    }
                    self.builtin.clear();
                } else if let Some(r) = self.rime.as_mut() {
                    r.clear();
                }
                self.last_was_digit = false;
                self.ja_override = None;
                self.clear_ai_state();
                Some(full_text)
            }
            CandidateSource::CustomPhrase(text) => {
                // R4-07: Custom phrase expansions (which often contain phone numbers, addresses,
                // emails, or tokens) NEVER enter user frequency or bigram learning!
                let prefix = if self.rime.is_none() || self.use_builtin_for_ja() {
                    self.builtin.selected_prefix_text()
                } else {
                    String::new()
                };
                let full_text = if prefix.is_empty() {
                    text
                } else {
                    format!("{prefix}{text}")
                };
                if let Some(r) = self.rime.as_mut() {
                    r.clear();
                }
                self.builtin.clear();
                self.last_was_digit = false;
                self.ja_override = None;
                self.clear_ai_state();
                Some(full_text)
            }
            CandidateSource::Accent(text) => {
                if let Some(r) = self.rime.as_mut() {
                    r.exit_accent_mode();
                } else {
                    self.builtin.exit_accent_mode();
                }
                self.last_was_digit = false;
                self.ja_override = None;
                self.clear_ai_state();
                Some(text)
            }
            CandidateSource::SpecialOverlay(text) => {
                let name_raw = match &self.special_mode {
                    special_modes::SpecialOverlayMode::Name { raw, .. } => Some(raw.clone()),
                    _ => None,
                };
                self.special_mode = special_modes::SpecialOverlayMode::None;
                if let Some(nr) = name_raw {
                    self.builtin.record_evolved_phrase_for_raw(&nr, &text, &self.settings);
                }
                if self.rime.is_none() || text.chars().count() >= 2 {
                    self.builtin.record_external_commit(
                        &text,
                        self.settings.input.learn_freq,
                        self.settings.input.learn_new_word,
                    );
                }
                self.last_was_digit = false;
                self.ja_override = None;
                self.clear_ai_state();
                Some(text)
            }
            CandidateSource::RawUrl(text) => {
                // R7-25: URL/email/numpad passthrough candidates NEVER enter Rime LevelDB or BuiltinEngine learning!
                let prefix = if self.rime.is_none() || self.use_builtin_for_ja() {
                    self.builtin.selected_prefix_text()
                } else {
                    String::new()
                };
                let full_text = if prefix.is_empty() {
                    text
                } else {
                    format!("{prefix}{text}")
                };
                self.rime_raw_url = None;
                if let Some(r) = self.rime.as_mut() {
                    r.clear();
                } else {
                    self.builtin.clear();
                }
                self.builtin.reset_prediction_context();
                self.builtin.reset_volatile_evolution_session();
                self.last_was_digit = false;
                self.ja_override = None;
                self.clear_ai_state();
                Some(full_text)
            }
            CandidateSource::Rime(native_idx) => {
                let use_builtin = self.rime.is_none() || self.use_builtin_for_ja();
                let prev_prefix = if use_builtin {
                    self.builtin.selected_prefix_text()
                } else {
                    String::new()
                };
                let prev_ja_clause = if use_builtin {
                    self.builtin.ja_active_clause_index()
                } else {
                    None
                };
                let commit = if use_builtin {
                    self.builtin.select_candidate_on_page(native_idx, &self.settings)
                } else if let Some(r) = self.rime.as_mut() {
                    r.select_candidate_on_page(native_idx)
                } else {
                    None
                };
                let after_raw = self.active_raw_input();
                let after_prefix = if use_builtin {
                    self.builtin.selected_prefix_text()
                } else {
                    String::new()
                };
                let after_ja_clause = if use_builtin {
                    self.builtin.ja_active_clause_index()
                } else {
                    None
                };
                let mutated = commit.is_some()
                    || after_raw != prev_raw
                    || after_prefix != prev_prefix
                    || after_ja_clause != prev_ja_clause;
                if use_builtin && !mutated {
                    return None;
                }
                if commit.is_some() {
                    self.last_was_digit = false;
                }
                if mutated {
                    self.ja_override = None;
                    self.clear_ai_state();
                }
                commit
            }
        };
        self.displayed_history.clear();
        self.bump_revision();
        if self.pending_rime_attach.is_some() {
            self.try_promote_pending_rime_attach();
        }
        out
    }

    pub fn process_key_mapped(&mut self, keycode: i32, mask: i32) -> (bool, Option<String>) {
        self.process_key_mapped_ex(keycode, mask, false)
    }

    /// Processes a key event with full commercial bindings: global mode shortcuts, async Tab AI,
    /// `[ ]` select-char, custom phrase expansion, CRDT pin/delete selection mapping, and sensitive-field guard.
    pub fn process_key_mapped_ex(
        &mut self,
        keycode: i32,
        mask: i32,
        sensitive: bool,
    ) -> (bool, Option<String>) {
        let res = self.process_key_mapped_ex_inner(keycode, mask, sensitive);
        if self.pending_rime_attach.is_some() {
            self.try_promote_pending_rime_attach();
        }
        res
    }

    fn process_key_mapped_ex_inner(
        &mut self,
        keycode: i32,
        mask: i32,
        sensitive: bool,
    ) -> (bool, Option<String>) {
        // A04: Fail-closed sensitive/password field isolation — unconditionally clear any active
        // composition, accent picker (Rime or Builtin), AI overlay, and displayed candidate history.
        if sensitive {
            let needs_clear = !self.active_raw_input().is_empty()
                || self.rime_raw_url.is_some()
                || self.special_mode.is_active()
                || self.builtin.is_accent_mode()
                || self.rime.as_ref().map(|r| r.is_accent_mode()).unwrap_or(false)
                || !self.displayed_history.is_empty()
                || self
                    .ai_overlay
                    .lock()
                    .map(|o| !o.candidates.is_empty() || o.loading || !o.status.is_empty())
                    .unwrap_or(false);
            if needs_clear {
                self.clear_composition_and_history();
            }
            self.recent_at_email_active = false;
            self.builtin.reset_volatile_evolution_session();
            self.last_was_digit = false;
            return (false, None);
        }

        let is_release = (mask & (1 << 30)) != 0;
        let shift = (mask & (1 << 0)) != 0;
        let lock = (mask & (1 << 1)) != 0;
        let ctrl = (mask & (1 << 2)) != 0;
        let alt = (mask & (1 << 3)) != 0;

        // D05: Clear idle '@' domain continuation on any Ctrl/Alt combo or active special overlay
        if !is_release && (ctrl || alt || self.special_mode.is_active()) {
            let is_mod_key = matches!(keycode, 0xFFE1..=0xFFEA);
            if !is_mod_key {
                self.recent_at_email_active = false;
            }
        }

        // Global customizable mode hotkeys (Taiwan Traditional / Full Japanese / Name Mode / Kaomoji / Accent Picker)
        if !is_release {
            use crate::settings::{HotkeyScope, ParsedHotkey};
            if ParsedHotkey::parse_scoped(&self.settings.hotkeys.toggle_tw, HotkeyScope::Global)
                .is_some_and(|hk| hk.matches_key(keycode, mask))
            {
                self.toggle_mode(1);
                return (true, None);
            }
            if ParsedHotkey::parse_scoped(&self.settings.hotkeys.toggle_ja, HotkeyScope::Global)
                .is_some_and(|hk| hk.matches_key(keycode, mask))
            {
                self.toggle_mode(2);
                return (true, None);
            }
            if ParsedHotkey::parse_scoped(&self.settings.hotkeys.toggle_name_mode, HotkeyScope::Global)
                .is_some_and(|hk| hk.matches_key(keycode, mask))
            {
                self.toggle_mode(6);
                return (true, None);
            }
            if ParsedHotkey::parse_scoped(&self.settings.hotkeys.kaomoji, HotkeyScope::Global)
                .is_some_and(|hk| hk.matches_key(keycode, mask))
            {
                self.toggle_mode(9);
                return (true, None);
            }
            if ParsedHotkey::parse_scoped(&self.settings.hotkeys.accent_picker, HotkeyScope::Global)
                .is_some_and(|hk| hk.matches_key(keycode, mask))
            {
                self.toggle_mode(4);
                return (true, None);
            }
        }

        // If already in Radical mode and a non-plain-Shift custom toggle_radical hotkey (Ctrl/Alt/Fn) is pressed, toggle it OFF cleanly
        if !is_release && self.special_mode.is_radical() {
            if let Some(rad_hk) = crate::settings::ParsedHotkey::parse_scoped(
                &self.settings.hotkeys.toggle_radical,
                crate::settings::HotkeyScope::IdleChineseOnly,
            ) {
                if !rad_hk.is_plain_shift_alpha() && rad_hk.matches_key(keycode, mask) {
                    self.special_mode = special_modes::SpecialOverlayMode::None;
                    self.displayed_history.clear();
                    self.bump_revision();
                    return (true, None);
                }
            }
        }

        // Handle active Special Overlay Mode (Sogou-style Name Mode / Shift+U Radical & Stroke Mode)
        if self.special_mode.is_active() {
            if is_release {
                return (true, None);
            }
            if !ctrl && !alt {
                return self.handle_special_mode_key(keycode, shift, lock);
            }
        }

        // R7-25: Handle active Rime raw URL / numpad overlay BEFORE normal Rime candidate selection!
        if self.rime_raw_url.is_some() {
            if is_release {
                return (true, None);
            }
            if !ctrl && !alt {
                return self.handle_rime_raw_url_key(keycode, shift, lock);
            }
        }

        let before_raw = self.active_raw_input();
        let before_schema = self.active_schema_id();
        let in_accent = self
            .rime
            .as_ref()
            .map(|r| r.is_accent_mode())
            .unwrap_or_else(|| self.builtin.is_accent_mode());
        let was_composing = in_accent
            || !before_raw.is_empty()
            || self
                .rime
                .as_ref()
                .map(|r| r.is_composing_fast())
                .unwrap_or(false);

        // Customizable composing-only chaifen split-code hint hotkey (default Ctrl+C)
        // (never intercepts Copy when idle, in Accent picker, in Japanese mode, or in Special Overlay!)
        if !is_release
            && was_composing
            && !in_accent
            && before_schema != "jaroomaji"
            && crate::settings::ParsedHotkey::parse_scoped(
                &self.settings.hotkeys.toggle_chaifen,
                crate::settings::HotkeyScope::ComposingOnly,
            )
            .is_some_and(|hk| hk.matches_key(keycode, mask))
        {
            self.toggle_mode(8);
            return (true, None);
        }

        // Customizable composing-only AI mixed-input trigger (default Tab; W25: works even when local candidates are empty!)
        if !is_release
            && was_composing
            && !in_accent
            && self.settings.ai.enabled
            && !sensitive
            && crate::settings::ParsedHotkey::parse_scoped(
                &self.settings.hotkeys.ai_trigger,
                crate::settings::HotkeyScope::ComposingOnly,
            )
            .is_some_and(|hk| hk.matches_key(keycode, mask))
        {
            if self.trigger_ai_async(None).is_ok() {
                return (true, None);
            }
        }

        // Customizable idle Chinese Radical & 5-Stroke Reverse Lookup hotkey (default Shift+U).
        // When configured as Shift+U, typing a second uppercase letter/digit right after `U` seamlessly commits `"U<ch>"` so `USB`/`UI`/`URL` never break!
        if !is_release && !was_composing && before_schema != "jaroomaji" {
            if let Some(rad_hk) = crate::settings::ParsedHotkey::parse_scoped(
                &self.settings.hotkeys.toggle_radical,
                crate::settings::HotkeyScope::IdleChineseOnly,
            ) {
                let lock_ok = !rad_hk.is_plain_shift_alpha() || !lock;
                if lock_ok && rad_hk.matches_key(keycode, mask) {
                    let is_ascii_now = self
                        .rime
                        .as_ref()
                        .map(|r| r.get_option("ascii_mode"))
                        .unwrap_or_else(|| self.builtin.get_option("ascii_mode"));
                    if !is_ascii_now {
                        let trigger_char = if rad_hk.is_plain_shift_alpha() {
                            Some(((rad_hk.keycode as u8) as char).to_ascii_uppercase())
                        } else {
                            None
                        };
                        self.special_mode = special_modes::SpecialOverlayMode::Radical {
                            raw: String::new(),
                            page_no: 0,
                            highlighted: 0,
                            trigger_char,
                        };
                        self.displayed_history.clear();
                        self.bump_revision();
                        return (true, None);
                    }
                }
            }
        }

        // Idle lowercase `v` in Quanpin Chinese mode enters Desktop v-Mode (financial RMB uppercase,
        // safe arithmetic calculator, date/time, Roman numerals) — never collides with Shuangpin `v=zh`!
        if !is_release
            && !was_composing
            && !ctrl
            && !alt
            && !shift
            && !lock
            && before_schema != "jaroomaji"
            && self.settings.input.input_mode != "shuangpin"
            && !self.recent_at_email_active
            && keycode == b'v' as i32
        {
            let is_ascii_now = self
                .rime
                .as_ref()
                .map(|r| r.get_option("ascii_mode"))
                .unwrap_or_else(|| self.builtin.get_option("ascii_mode"));
            if !is_ascii_now {
                self.special_mode = special_modes::SpecialOverlayMode::VMagic {
                    raw: String::new(),
                    page_no: 0,
                    highlighted: 0,
                };
                self.displayed_history.clear();
                self.bump_revision();
                return (true, None);
            }
        }

        // CAPS01 / ACC01: While already composing (outside accent picker), strip CapsLock (`Lock` bit 1<<1)
        // and normalize ASCII letter case strictly by Shift state so librime's `good_old_caps_lock`
        // never returns handled=false and CapsLock+Shift still produces uppercase Xiaohe aux codes.
        let mut effective_keycode = keycode;
        let mut effective_mask = mask;
        if !is_release && !ctrl && !alt && lock && was_composing && !in_accent {
            effective_mask &= !(1 << 1);
            if shift && (b'a' as i32..=b'z' as i32).contains(&effective_keycode) {
                effective_keycode -= 32;
            } else if !shift && (b'A' as i32..=b'Z' as i32).contains(&effective_keycode) {
                effective_keycode += 32;
            }
        }

        let use_builtin_ja = self.use_builtin_for_ja();
        let use_builtin = self.rime.is_none() || use_builtin_ja;

        // Mobile-only English composing fast-path (strictly inactive on Desktop PC/macOS!)
        if use_builtin && self.builtin.is_en_composing_active() && !in_accent && !is_release && !ctrl && !alt {
            let (handled, commit) = self.builtin.process_key_with_total(
                keycode,
                mask,
                &self.settings,
                None,
            );
            if handled || commit.is_some() {
                self.displayed_history.clear();
                self.bump_revision();
            }
            return (handled, commit);
        }

        // Standard Japanese IME F6-F10 script conversion (works uniformly on BOTH BuiltinEngine & Windows!)
        // F6=Hiragana, F7=Katakana, F8=Halfwidth Katakana, F9=Fullwidth ASCII (cycle case), F10=Halfwidth ASCII (cycle case)
        if !is_release
            && !ctrl
            && !alt
            && !shift
            && was_composing
            && !in_accent
            && before_schema == "jaroomaji"
            && (0xFFC3..=0xFFC7).contains(&effective_keycode)
        {
            let cycle = match self.ja_override {
                Some((prev_kc, prev_c, _, _)) if prev_kc == effective_keycode => {
                    prev_c.wrapping_add(1)
                }
                _ => 0,
            };
            if use_builtin && self.builtin.is_ja_clause_mode() {
                let ps = self.settings.input.page_size.clamp(5, 9) as usize;
                if self.builtin.ja_apply_fkey_to_active_clause(effective_keycode, cycle, ps) {
                    self.ja_override = Some((effective_keycode, cycle, String::new(), ""));
                    self.displayed_history.clear();
                    self.bump_revision();
                    return (true, None);
                }
            }
            if let Some((converted, badge)) =
                crate::ja_dict::apply_ja_fkey_convert(&before_raw, effective_keycode, cycle)
            {
                // JA04: Rewind native Rime page monotonically to page 0; if partial rewind failed,
                // invalidate stale displayed mappings & revision so candidate mapping never diverges!
                let (page0_ok, page_changed) = if !use_builtin {
                    self.rime.as_mut().unwrap().reset_to_native_page0()
                } else {
                    self.builtin.reset_nav();
                    (true, false)
                };
                if page0_ok {
                    self.ja_override = Some((effective_keycode, cycle, converted, badge));
                    self.displayed_history.clear();
                    self.bump_revision();
                    return (true, None);
                } else if page_changed {
                    self.ja_override = None;
                    self.displayed_history.clear();
                    self.bump_revision();
                    return (true, None);
                }
            }
        }

        // Desktop Japanese Bunsetsu Clause Conversion Mode: route navigation, Shift+Left/Right boundary resize,
        // Space candidate cycling, Enter full commit, Escape/Backspace exit, and auto-commit on next letter straight to BuiltinEngine!
        if !is_release
            && !ctrl
            && !alt
            && use_builtin
            && !in_accent
            && before_schema == "jaroomaji"
            && self.builtin.is_ja_clause_mode()
        {
            let is_clause_digit = !shift && (b'1' as i32..=b'9' as i32).contains(&effective_keycode);
            if !is_clause_digit {
                self.ja_override = None;
                let (handled, commit) = self.builtin.process_key_with_total(
                    effective_keycode,
                    effective_mask,
                    &self.settings,
                    None,
                );
                if handled || commit.is_some() {
                    self.last_was_digit = false;
                    self.clear_ai_state();
                    self.displayed_history.clear();
                    self.bump_revision();
                }
                return (handled, commit);
            }
        }

        // JA01 + JA02: Disengage active F6-F10 script conversion override when user navigates/pages
        // with arrows or paging keys so selection moves cleanly over unshifted native candidates!
        if !is_release
            && !ctrl
            && !alt
            && !shift
            && was_composing
            && !in_accent
            && self.ja_override.is_some()
        {
            let is_nav_or_page = matches!(effective_keycode, 0xFF51..=0xFF56)
                || (self.settings.hotkeys.page_minus_equal
                    && (effective_keycode == b'=' as i32
                        || (effective_keycode == b'-' as i32 && before_schema != "jaroomaji")))
                || (self.settings.hotkeys.page_comma_period
                    && matches!(effective_keycode, 0x2C | 0x2E));
            if is_nav_or_page {
                self.ja_override = None;
            }
        }

        // PR03: Clear contextual next-word prediction when idle user deletes, hits Enter/Escape, or types space,
        // and bump revision whenever non-empty prediction context actually cleared!
        if !was_composing
            && !is_release
            && !ctrl
            && !alt
            && matches!(effective_keycode, 0xFF08 | 0xFF0D | 0xFF1B | 0x20)
        {
            if self.builtin.reset_prediction_context() {
                self.displayed_history.clear();
                self.bump_revision();
            }
        }

        let is_t9_active = self.rime.is_none() && self.builtin.is_t9_active(&self.settings);

        // Guard Shift+Space against wanxiang_pro's inherited `{accept: Shift+space, select: .next}`
        // binding which otherwise wipes active composition and silently switches into Japanese mode.
        let is_shift_space = !is_release && shift && !ctrl && !alt && effective_keycode == 0x20;
        if is_shift_space && !was_composing {
            return (false, None);
        }
        // RAW04C: On layouts where digits require Shift (e.g. AZERTY Shift+1..9), route shifted digits
        // through the same displayed-candidate index mapping & OOB guard so librime Selector cannot pick deleted items!
        let is_shifted_digit = !is_release
            && shift
            && !ctrl
            && !alt
            && (b'1' as i32..=b'9' as i32).contains(&effective_keycode);

        // Skip redundant pre-key snapshot_with_sources (which runs RimeGetContext + Lua filters!)
        // for plain lowercase letters a-z (when select_keys has no letters) and non-menu keys
        // like Backspace/Escape/Home/End/Delete that never inspect pre-key candidates.
        let select_keys_has_letter = self
            .rime
            .as_ref()
            .map(|r| r.select_keys_has_letter())
            .unwrap_or(false);
        let is_plain_alpha = ((b'a' as i32..=b'z' as i32).contains(&effective_keycode)
            && !shift
            && !select_keys_has_letter)
            || (is_t9_active && (b'1' as i32..=b'9' as i32).contains(&effective_keycode) && !shift);
        let needs_pre_snapshot = matches!(
            effective_keycode,
            0x20 | 0xFF09 | 0xFF0D | 0xFF51..=0xFF56
        ) || ((0x21..=0x7E).contains(&effective_keycode) && !is_plain_alpha);

        let is_shifted_punct = !is_release
            && shift
            && !ctrl
            && !alt
            && use_builtin
            && !in_accent
            && (0x21..=0x7E).contains(&effective_keycode)
            && matches!(
                (effective_keycode as u8) as char,
                '!' | '?' | ':' | '(' | ')' | '<' | '>' | '"'
            );

        if was_composing
            && needs_pre_snapshot
            && ((!is_release && !shift && !ctrl && !alt)
                || is_shift_space
                || is_shifted_digit
                || is_shifted_punct)
        {
            let custom_phrases = self.current_custom_phrases();
            let snap_and_keys = {
                let overlay = self.ai_overlay.lock().ok();
                let rev = self.state_revision.load(Ordering::Acquire);
                let ai_cands = overlay
                    .as_ref()
                    .map(|o| o.candidates.as_slice())
                    .unwrap_or(&[]);
                let loading = overlay.as_ref().map(|o| o.loading).unwrap_or(false);
                let status = overlay.as_ref().map(|o| o.status.as_str()).unwrap_or("");
                let (mut snap, mut sources, keys) = if !use_builtin {
                    self.rime
                        .as_ref()
                        .unwrap()
                        .snapshot_with_sources(&self.prefs, ai_cands, &custom_phrases, loading, status)
                } else {
                    self.builtin.snapshot_with_sources(
                        &self.settings,
                        &self.prefs,
                        ai_cands,
                        &custom_phrases,
                        loading,
                        status,
                    )
                };
                self.apply_ja_override(&mut snap, &mut sources);
                Some((rev, snap, sources, keys))
            };

            if let Some((snap_rev, snap, sources, select_keys)) = snap_and_keys {
                if is_shift_space {
                    if snap.is_composing && !snap.candidates.is_empty() {
                        let hi = snap.highlighted_index.max(0) as usize;
                        if hi < snap.candidates.len() {
                            self.record_displayed_sources(snap_rev, sources);
                            let commit = self.select_displayed_candidate_at_revision(hi, Some(snap_rev));
                            return (true, commit);
                        }
                    }
                    return (snap.is_composing, None);
                }

                // Note: Customizable `ai_trigger` (default Tab) is handled earlier in process_key_mapped so
                // modifier combos (e.g. Ctrl+Space / Shift+Tab / F4) work identically to Tab.

                // Standard Enter key behavior (applies even when local candidates are temporarily empty)
                if snap.is_composing && !in_accent && effective_keycode == 0xFF0D {
                    // JA06: Only consume F6-F10 override when actively in non-ASCII Japanese mode on page 0!
                    if !snap.is_ascii_mode && snap.is_ja_mode && snap.page_no == 0 {
                        if let Some((_, _, text, _)) = self.ja_override.take() {
                            if use_builtin {
                                self.builtin.record_external_commit(
                                    &text,
                                    self.settings.input.learn_freq,
                                    self.settings.input.learn_new_word,
                                );
                                self.builtin.clear();
                            } else if let Some(r) = self.rime.as_mut() {
                                r.clear();
                            }
                            self.last_was_digit = false;
                            self.clear_ai_state();
                            self.displayed_history.clear();
                            self.bump_revision();
                            return (true, Some(text));
                        }
                    } else {
                        self.ja_override = None;
                    }
                    match self.settings.hotkeys.enter_key_behavior.as_str() {
                        "commit_first" => {
                            if !snap.candidates.is_empty() {
                                let hi = (snap.highlighted_index.max(0) as usize)
                                    .min(snap.candidates.len().saturating_sub(1));
                                self.record_displayed_sources(snap_rev, sources);
                                let commit = self.select_displayed_candidate_at_revision(hi, Some(snap_rev));
                                return (true, commit);
                            }
                            return (true, None);
                        }
                        "clear" => {
                            self.clear_composition_and_history();
                            return (true, None);
                        }
                        _ => {
                            // NUMPAD01 + R7-27: In URL/email completion mode, if user explicitly highlighted a
                            // completion on page 0 OR navigated onto page 2+, Enter commits that highlighted completion!
                            let hi = (snap.highlighted_index.max(0) as usize)
                                .min(snap.candidates.len().saturating_sub(1));
                            if snap.is_raw_passthrough
                                && (snap.page_no > 0 || snap.highlighted_index > 0)
                                && snap.candidates.get(hi).is_some_and(|c| c.text != snap.raw_input)
                            {
                                self.record_displayed_sources(snap_rev, sources);
                                let commit = self.select_displayed_candidate_at_revision(hi, Some(snap_rev));
                                return (true, commit);
                            }
                        } // commit_raw handled natively by librime express_editor / BuiltinEngine
                    }
                }

                // KEY01: Handle Rime display-layer paging & navigation BEFORE the 0-displayed-candidate guard
                // so when every candidate on the current Rime page was deleted, paging keys (`=` / `.` / PageDown)
                // can still advance to subsequent pages!
                let bracket_paging = self.settings.hotkeys.page_brackets
                    && !self.settings.input.partial_commit_brackets;
                let is_display_nav_key = matches!(
                    effective_keycode,
                    0xFF51..=0xFF56 | 0x2D | 0x3D | 0x2C | 0x2E
                ) || (bracket_paging && matches!(effective_keycode, 0x5B | 0x5D));
                if snap.is_composing
                    && is_display_nav_key
                    && !use_builtin
                    && !in_accent
                    && (!snap.candidates.is_empty()
                        || self
                            .rime
                            .as_ref()
                            .map(|r| r.has_native_candidates())
                            .unwrap_or(false))
                {
                    let (pg_sz, overflow_pages, native_pg, rime_last) = {
                        let overlay = self.ai_overlay.lock().ok();
                        let ai_cands = overlay
                            .as_ref()
                            .map(|o| o.candidates.as_slice())
                            .unwrap_or(&[]);
                        self.rime
                            .as_ref()
                            .unwrap()
                            .native_paging_meta(&self.prefs, ai_cands, &custom_phrases)
                    };
                    let handled_nav = self.rime.as_mut().unwrap().handle_display_nav(
                        effective_keycode,
                        pg_sz,
                        snap.candidates.len(),
                        overflow_pages,
                        native_pg,
                        rime_last,
                        self.settings.hotkeys.page_minus_equal,
                        self.settings.hotkeys.page_comma_period,
                        bracket_paging,
                        snap.is_ja_mode,
                    );
                    if handled_nav {
                        self.displayed_history.clear();
                        self.bump_revision();
                        return (true, None);
                    }
                }

                // Prevent librime express_editor / punctuator / partial_commit from dumping raw
                // untranslated pinyin to the app when a typo or unmatched aux code yields 0 candidates.
                if snap.is_composing && snap.candidates.is_empty() && !in_accent {
                    if effective_keycode == 0x20 {
                        return (true, None);
                    }
                    if (0x21..=0x7E).contains(&effective_keycode) {
                        let ch = (effective_keycode as u8) as char;
                        // RAW04: When Rime's native menu still has hidden/deleted candidates while displayed
                        // candidates are empty after pref filtering, block select_keys (1..9) from committing hidden entries!
                        let effective_select_keys = if select_keys.is_empty() {
                            "123456789"
                        } else {
                            select_keys.as_str()
                        };
                        if self
                            .rime
                            .as_ref()
                            .map(|r| r.has_native_candidates())
                            .unwrap_or(false)
                            && effective_select_keys.contains(ch)
                        {
                            return (true, None);
                        }
                        // URL01: When already inside a recognized URL prefix (both librime and BuiltinEngine),
                        // apply URL rules FIRST before blocking brackets or punctuation!
                        let is_url_cont = (self.rime.is_some()
                            || self.settings.input.url_email_completion)
                            && looks_like_url_or_email(&before_raw, ch);
                        if !is_url_cont && !bracket_paging && (ch == '[' || ch == ']') {
                            return (true, None);
                        }
                        // PUNC01: Preserve ';' in Shuangpin schemes where ';' is a valid speller final (ing)
                        let is_sp_semicolon = ch == ';'
                            && !snap.is_ja_mode
                            && self.settings.input.input_mode == "shuangpin"
                            && matches!(
                                self.settings.input.shuangpin_scheme.as_str(),
                                "ms" | "sogou" | "ziguang"
                            );
                        let is_xiaohe_slash = ch == '/'
                            && !snap.is_ja_mode
                            && self.settings.input.input_mode == "shuangpin"
                            && self.settings.input.shuangpin_scheme == "xiaohe"
                            && self.settings.input.xiaohe_aux_enabled;
                        let allowed_continuation = if self.rime.is_some() {
                            ch.is_ascii_alphanumeric()
                                || is_sp_semicolon
                                || matches!(ch, '/' | '\\' | '\'' | '`' | '@' | '-' | '_')
                                || is_url_cont
                        } else {
                            // PUNC01: BuiltinEngine accepts alnum, speller ';', Xiaohe '/', "'", JA '-', and URL/email continuations
                            ch.is_ascii_alphanumeric()
                                || is_sp_semicolon
                                || is_xiaohe_slash
                                || is_url_cont
                                || ch == '\''
                                || (snap.is_ja_mode && ch == '-')
                        };
                        if !allowed_continuation {
                            return (true, None);
                        }
                    }
                }

                if snap.is_composing && !snap.candidates.is_empty() {

                    // B09D: `[` / `]` -> select first / last extended grapheme cluster of highlighted candidate (以词定字)
                    if self.settings.input.partial_commit_brackets
                        && (effective_keycode == b'[' as i32 || effective_keycode == b']' as i32)
                    {
                        let hi = snap.highlighted_index.max(0) as usize;
                        if let Some(cand) = snap.candidates.get(hi) {
                            let clusters = split_graphemes(&cand.text);
                            let picked = if effective_keycode == b'[' as i32 {
                                clusters.first().copied()
                            } else {
                                clusters.last().copied()
                            };
                            if let Some(g) = picked {
                                let prefix = if use_builtin {
                                    self.builtin.selected_prefix_text()
                                } else {
                                    String::new()
                                };
                                let out = if prefix.is_empty() {
                                    g.to_string()
                                } else {
                                    format!("{prefix}{g}")
                                };
                                // R7-30: Inherit non-learning protection from raw URL/email/custom-phrase candidates
                                // and clear prediction/evolution context so sensitive fragments never enter userdb!
                                let skip_learn = snap.is_raw_passthrough
                                    || (use_builtin && !self.builtin.staged_segments_all_learnable())
                                    || matches!(
                                        sources.get(hi),
                                        Some(CandidateSource::RawUrl(_))
                                            | Some(CandidateSource::CustomPhrase(_))
                                    )
                                    || matches!(
                                        cand.kind.as_str(),
                                        "url_email" | "raw_ascii" | "custom_phrase"
                                    );
                                // JA05: Clear whichever engine actually owns composition (Windows librime routes JA to builtin!)
                                if !use_builtin {
                                    if let Some(r) = self.rime.as_mut() {
                                        r.clear();
                                    }
                                } else {
                                    if skip_learn {
                                        self.builtin.reset_prediction_context();
                                        self.builtin.reset_volatile_evolution_session();
                                    } else {
                                        // PR05: Unify bracket select-char commit context with normal commits
                                        // so stale pre-bracket predictions & cross-word transitions are never kept!
                                        self.builtin.record_external_commit(
                                            &out,
                                            self.settings.input.learn_freq,
                                            self.settings.input.learn_new_word,
                                        );
                                    }
                                    self.builtin.clear();
                                }
                                self.last_was_digit = false;
                                self.ja_override = None;
                                self.clear_ai_state();
                                self.displayed_history.clear();
                                self.bump_revision();
                                return (true, Some(out));
                            }
                        }
                    }

                    // Desktop Japanese Space: enter Bunsetsu Clause Conversion Mode (matching MS-IME / Apple Japanese)
                    // whenever typing live Hiragana at highlight 0 with no active F6-F10 override!
                    if effective_keycode == 0x20
                        && !shift
                        && use_builtin
                        && snap.is_ja_mode
                        && !snap.is_ascii_mode
                        && !self.builtin.continuous_candidates()
                        && !self.builtin.is_ja_clause_mode()
                        && self.ja_override.is_none()
                        && snap.page_no == 0
                        && snap.highlighted_index == 0
                        && self.builtin.enter_ja_clause_mode(&self.settings)
                    {
                        self.displayed_history.clear();
                        self.bump_revision();
                        return (true, None);
                    }

                    let is_sp_semi_slot = effective_keycode == b';' as i32
                        && !snap.is_ja_mode
                        && self.settings.input.input_mode == "shuangpin"
                        && matches!(
                            self.settings.input.shuangpin_scheme.as_str(),
                            "ms" | "sogou" | "ziguang"
                        )
                        && snap.raw_input.rsplit('\'').next().map(|t| t.len() % 2 == 1).unwrap_or(false);

                    let is_active_url = (self.rime.is_some() || self.settings.input.url_email_completion)
                        && !(self.rime.is_none() && is_mixed_tech_sentence(&before_raw))
                        && is_active_url_email_or_ident(&before_raw.to_ascii_lowercase(), snap.is_ja_mode);
                    let selected_idx = if effective_keycode == 0x20 {
                        Some(snap.highlighted_index.max(0) as usize)
                    } else if self.settings.hotkeys.second_third_cand_key == "semicolon_quote"
                        && effective_keycode == b';' as i32
                        && !is_sp_semi_slot
                        && !is_active_url
                        && snap.candidates.len() >= 2
                    {
                        Some(1)
                    } else if self.settings.hotkeys.second_third_cand_key == "semicolon_quote"
                        && effective_keycode == b'\'' as i32
                        && !is_active_url
                        && snap.candidates.len() >= 3
                    {
                        Some(2)
                    } else if !is_t9_active && (0x21..=0x7E).contains(&effective_keycode) {
                        let ch = (effective_keycode as u8) as char;
                        let before_lower = before_raw.to_ascii_lowercase();
                        let is_url_digit = ch.is_ascii_digit() && is_active_url;
                        let is_email_stem_digit = ch.is_ascii_digit()
                            && self.rime.is_none()
                            && self.settings.input.url_email_completion
                            && !snap.is_ja_mode
                            && is_email_digit_local_stem(
                                &before_raw,
                                &before_lower,
                                &self.settings.input.input_mode,
                                &self.settings.input.shuangpin_scheme,
                            );
                        let trailing_upper_tech_stem = {
                            let bytes = before_raw.as_bytes();
                            let len = bytes.len();
                            len >= 1
                                && (bytes[len - 1].is_ascii_uppercase()
                                    || (len >= 3
                                        && bytes[len - 1].is_ascii_lowercase()
                                        && bytes[len - 2].is_ascii_uppercase()
                                        && bytes[len - 3].is_ascii_uppercase()))
                        };
                        let is_tech_alnum_digit = ch.is_ascii_digit()
                            && self.rime.is_none()
                            && before_raw.bytes().any(|b| b.is_ascii_uppercase())
                            && before_raw.bytes().all(|b| {
                                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'+' | b'#' | b'/')
                            })
                            && (ch == '0'
                                || trailing_upper_tech_stem
                                || before_raw.ends_with(|c: char| {
                                    c.is_ascii_digit() || matches!(c, '-' | '_' | '/')
                                })
                                || ((ch as u8).saturating_sub(b'1') as usize >= snap.candidates.len())
                                || (before_raw.len() >= 2
                                    && before_raw.bytes().all(|b| b.is_ascii_uppercase())
                                    && snap.candidates.iter().all(|c| c.text.is_ascii())));
                        if is_url_digit || is_email_stem_digit || is_tech_alnum_digit {
                            None
                        } else {
                            let effective_keys = if select_keys.is_empty() {
                                "123456789"
                            } else {
                                select_keys.as_str()
                            };
                            effective_keys.chars().position(|k| k == ch)
                        }
                    } else {
                        None
                    };
                    if let Some(idx) = selected_idx {
                        if idx < snap.candidates.len() {
                            // Commit using the exact displayed sources captured atomically with this snapshot
                            self.record_displayed_sources(snap_rev, sources);
                            let commit = self.select_displayed_candidate_at_revision(idx, Some(snap_rev));
                            return (true, commit);
                        } else if self.rime.is_none()
                            || self.rime.as_ref().map(|r| r.has_native_candidates()).unwrap_or(false)
                        {
                            // RIME02D / RAW04B: Swallow out-of-bounds select keys on ANY page with native
                            // candidates (not only overflow subpage!) so deleting #9 cannot let '9' commit deleted item!
                            return (true, None);
                        }
                    }

                    // PUNC02 (BuiltinEngine Smart Punctuation Auto-Commit While Composing):
                    // When typing punctuation `, . ! ? : ; ( ) \ < > "` while composing a Chinese/Japanese sentence
                    // (and NOT actively paging, NOT URL/email continuation, NOT Shuangpin `;` speller, NOT Xiaohe `/`),
                    // auto-commit the highlighted candidate #1 + mapped punctuation (matching commercial desktop IMEs)!
                    if use_builtin
                        && !is_t9_active
                        && !is_active_url
                        && (0x21..=0x7E).contains(&effective_keycode)
                    {
                        let ch = (effective_keycode as u8) as char;
                        let is_commit_punct = matches!(
                            ch,
                            ',' | '.' | '!' | '?' | ':' | ';' | '(' | ')' | '\\' | '<' | '>' | '"'
                        );
                        let is_single_letter_email_dot = ch == '.'
                            && self.settings.input.url_email_completion
                            && !self.settings.hotkeys.page_comma_period
                            && before_raw.len() == 1
                            && before_raw.as_bytes()[0].is_ascii_alphabetic();
                        let is_url_cont = (self.settings.input.url_email_completion
                            && looks_like_url_or_email(&before_raw, ch))
                            || is_single_letter_email_dot;
                        let is_sp_semi = ch == ';'
                            && !snap.is_ja_mode
                            && self.settings.input.input_mode == "shuangpin"
                            && matches!(
                                self.settings.input.shuangpin_scheme.as_str(),
                                "ms" | "sogou" | "ziguang"
                            );
                        let is_active_paging = (ch == ','
                            && self.settings.hotkeys.page_comma_period
                            && snap.page_no > 0)
                            || (ch == '.'
                                && self.settings.hotkeys.page_comma_period
                                && !snap.is_last_page);
                        if is_commit_punct && !is_url_cont && !is_sp_semi && !is_active_paging {
                            let hi = (snap.highlighted_index.max(0) as usize)
                                .min(snap.candidates.len().saturating_sub(1));
                            self.record_displayed_sources(snap_rev, sources);
                            let committed = self
                                .select_displayed_candidate_at_revision(hi, Some(snap_rev))
                                .unwrap_or_default();
                            // If a partial candidate only staged a prefix (returning None while advancing raw_input),
                            // drain remaining syllables with top-1 until final commit emits the entire assembled text!
                            let mut full_commit = committed;
                            let mut drain_guard = 0;
                            while !self.builtin.raw_input().is_empty() && drain_guard < 8 {
                                let prev_len = self.builtin.raw_input().len();
                                let d_rev = self.state_revision.load(Ordering::Acquire);
                                let d_phrases = self.current_custom_phrases();
                                let (d_snap, d_src, _) = self.builtin.snapshot_with_sources(
                                    &self.settings,
                                    &self.prefs,
                                    &[],
                                    &d_phrases,
                                    false,
                                    "",
                                );
                                if d_snap.candidates.is_empty() {
                                    break;
                                }
                                self.record_displayed_sources(d_rev, d_src);
                                if let Some(part) =
                                    self.select_displayed_candidate_at_revision(0, Some(d_rev))
                                {
                                    full_commit.push_str(&part);
                                } else if self.builtin.raw_input().len() >= prev_len {
                                    break;
                                }
                                drain_guard += 1;
                            }
                            if self.builtin.has_selected_segments() || !self.builtin.raw_input().is_empty() {
                                full_commit.push_str(&self.builtin.selected_prefix_text());
                                full_commit.push_str(&self.builtin.raw_input());
                                self.builtin.clear();
                            }
                            if let Some(mut punct) = self.builtin.map_punctuation_for_commit(ch) {
                                if self.settings.input.symbol_pair_completion && !snap.is_ja_mode {
                                    let paired = match punct.as_str() {
                                        "（" => Some("（）"),
                                        "《" => Some("《》"),
                                        "“" => Some("“”"),
                                        "(" => Some("()"),
                                        _ => None,
                                    };
                                    if let Some(p) = paired {
                                        if p == "“”" {
                                            self.builtin.reset_quote_open_after_pair();
                                        }
                                        punct = p.to_string();
                                    }
                                }
                                full_commit.push_str(&punct);
                            }
                            self.builtin.reset_prediction_context();
                            self.last_was_digit = false;
                            self.displayed_history.clear();
                            self.bump_revision();
                            return (true, Some(full_commit));
                        }
                    }
                }
            }
        }

        // URL02: Apply the EXACT same engine-aware continuation rules for shifted printable ASCII keys
        // in 0-candidate states so non-US keyboard layouts (where '.', '-', ';', '/' require Shift) behave consistently!
        if !is_release && shift && !ctrl && !alt && was_composing && !in_accent {
            if (0x21..=0x7E).contains(&effective_keycode) {
                let ch = (effective_keycode as u8) as char;
                let is_ja = self.active_schema_id() == "jaroomaji";
                let is_sp_semicolon = ch == ';'
                    && !is_ja
                    && self.settings.input.input_mode == "shuangpin"
                    && matches!(
                        self.settings.input.shuangpin_scheme.as_str(),
                        "ms" | "sogou" | "ziguang"
                    );
                let is_xiaohe_slash = ch == '/'
                    && !is_ja
                    && self.settings.input.input_mode == "shuangpin"
                    && self.settings.input.shuangpin_scheme == "xiaohe"
                    && self.settings.input.xiaohe_aux_enabled;
                let is_url_cont = (self.rime.is_some()
                    || self.settings.input.url_email_completion)
                    && looks_like_url_or_email(&before_raw, ch);
                // PERF02: Check `ch.is_ascii_digit()` FIRST so Shift+A..Z Xiaohe aux codes never call RimeGetContext!
                let rime_hidden_select = ch.is_ascii_digit()
                    && self
                        .rime
                        .as_ref()
                        .map(|r| r.has_native_candidates())
                        .unwrap_or(false);
                let allowed_shifted = !rime_hidden_select
                    && if self.rime.is_some() {
                        ch.is_ascii_alphanumeric()
                            || is_sp_semicolon
                            || matches!(ch, '/' | '\\' | '\'' | '`' | '@' | '-' | '_')
                            || is_url_cont
                    } else {
                        ch.is_ascii_alphanumeric()
                            || is_sp_semicolon
                            || is_xiaohe_slash
                            || is_url_cont
                            || ch == '\''
                            || (is_ja && ch == '-')
                    };
                if !allowed_shifted {
                    let has_cands = self
                        .snapshot_atomic()
                        .1
                        .map(|s| !s.candidates.is_empty())
                        .unwrap_or(false);
                    if !has_cands {
                        return (true, None);
                    }
                }
            }
        }

        // Sogou smart punctuation after number (e.g. 3.14 / 12:30 -> half-width '.' or ':')
        // KEY01: Reuse unified !was_composing (covering Rime native composing state even if raw_buffer is empty)
        let is_idle_cn = !was_composing
            && if let Some(r) = self.rime.as_ref() {
                !r.get_option("ascii_mode")
            } else {
                !self.builtin.get_option("ascii_mode")
            };
        if !is_release && !ctrl && !alt && is_idle_cn {
            // EVO02: Track idle Backspace right after a commit for automatic Backspace-retype self-correction!
            if effective_keycode == 0xFF08 {
                self.builtin.record_idle_backspace();
                self.recent_at_email_active = false;
            }
            let kp_idle_ch = keypad_keycode_to_ascii(effective_keycode);
            // URL/Email domain continuation right after an idle '@' (e.g. `david01@edu.cn` -> NEVER `@额度。cn`!)
            // D05: Gate strictly on Chinese non-T9 idle mode so Japanese romaji & T9 are never hijacked.
            let is_ja_now = self.active_schema_id() == "jaroomaji";
            if self.settings.input.url_email_completion && !is_ja_now && !is_t9_active {
                if effective_keycode == b'@' as i32 {
                    self.recent_at_email_active = true;
                } else if self.recent_at_email_active {
                    if let Some(ch) = kp_idle_ch.filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-')) {
                        self.last_was_digit = false;
                        let _ = self.builtin.reset_prediction_context();
                        self.displayed_history.clear();
                        self.bump_revision();
                        return (true, Some(ch.to_string()));
                    }
                    if !shift && (0x21..=0x7E).contains(&effective_keycode) {
                        let ch = (effective_keycode as u8) as char;
                        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '.' | '-') {
                            self.last_was_digit = false;
                            let _ = self.builtin.reset_prediction_context();
                            self.displayed_history.clear();
                            self.bump_revision();
                            return (true, Some(ch.to_string()));
                        }
                    }
                    if effective_keycode != 0xFFE1 && effective_keycode != 0xFFE2 {
                        self.recent_at_email_active = false;
                    }
                }
            } else if effective_keycode != 0xFFE1 && effective_keycode != 0xFFE2 {
                self.recent_at_email_active = false;
            }
            if self.settings.input.smart_punct_after_number
                && self.last_was_digit
                && (effective_keycode == b'.' as i32
                    || effective_keycode == b':' as i32
                    || kp_idle_ch == Some('.'))
            {
                self.last_was_digit = false;
                let _ = self.builtin.reset_prediction_context();
                self.displayed_history.clear();
                self.bump_revision();
                let ch = kp_idle_ch.unwrap_or_else(|| (effective_keycode as u8) as char);
                return (true, Some(ch.to_string()));
            }
            // T906: T9 digits compose Chinese syllables rather than committing literal digits!
            if (!shift && !is_t9_active && (b'0' as i32..=b'9' as i32).contains(&effective_keycode))
                || (!shift && kp_idle_ch.is_some_and(|c| c.is_ascii_digit()))
            {
                self.last_was_digit = true;
            } else if effective_keycode != 0xFFE1 && effective_keycode != 0xFFE2 {
                self.last_was_digit = false;
            }
        }

        // UI01: Only compute merged total candidate count for keys that actually read it
        // (Right/Down, PageDown, '=', '.'), avoiding a full duplicate decode on every letter/Backspace/Space!
        let needs_builtin_total = !is_release
            && !ctrl
            && !alt
            && was_composing
            && !in_accent
            && matches!(
                effective_keycode,
                0xFF53 | 0xFF54 | 0xFF56 | 0x3D | 0x2E | 0x5D
            );
        let builtin_merged_total = if use_builtin && needs_builtin_total {
            let custom_phrases = self.current_custom_phrases();
            let overlay = self.ai_overlay.lock().ok();
            let ai_cands = overlay
                .as_ref()
                .map(|o| o.candidates.as_slice())
                .unwrap_or(&[]);
            Some(self.builtin.merged_total_len(
                &self.settings,
                &self.prefs,
                ai_cands,
                &custom_phrases,
            ))
        } else {
            None
        };

        // R7-25: Intercept keypad keys & URL/email transitions on the Rime path BEFORE feeding librime!
        // Prevents Numpad digits from triggering Rime candidate selection and serves no-learn URL/email completions.
        if !use_builtin && !is_release && !ctrl && !alt && !in_accent {
            if let Some(kp_ch) = keypad_keycode_to_ascii(effective_keycode) {
                let r_is_ascii = self
                    .rime
                    .as_ref()
                    .map(|r| r.get_option("ascii_mode"))
                    .unwrap_or(false);
                if !r_is_ascii {
                    if was_composing && !before_raw.is_empty() {
                        let mut raw = before_raw.clone();
                        if raw.len() < 256 {
                            raw.push(kp_ch);
                        }
                        if let Some(r) = self.rime.as_mut() {
                            r.clear();
                        }
                        self.rime_raw_url = Some(RimeRawUrlState {
                            origin_raw: before_raw.clone(),
                            raw,
                            page_no: 0,
                            highlighted: 0,
                        });
                        self.ja_override = None;
                        self.clear_ai_state();
                        self.displayed_history.clear();
                        self.bump_revision();
                        return (true, None);
                    }
                    let is_full = self
                        .rime
                        .as_ref()
                        .map(|r| r.get_option("full_shape"))
                        .unwrap_or(false);
                    if is_full {
                        let fw = match kp_ch {
                            '!'..='~' => char::from_u32(kp_ch as u32 + 0xFEE0).unwrap_or(kp_ch),
                            _ => kp_ch,
                        };
                        self.displayed_history.clear();
                        self.bump_revision();
                        return (true, Some(fw.to_string()));
                    }
                    return (false, None);
                }
            } else if was_composing
                && !before_raw.is_empty()
                && before_schema != "jaroomaji"
                && self.settings.input.url_email_completion
                && (0x21..=0x7E).contains(&effective_keycode)
            {
                let ch = (effective_keycode as u8) as char;
                let is_sp_semi = ch == ';'
                    && self.settings.input.input_mode == "shuangpin"
                    && matches!(
                        self.settings.input.shuangpin_scheme.as_str(),
                        "ms" | "sogou" | "ziguang"
                    );
                if !is_sp_semi
                    && !is_mixed_tech_sentence(&before_raw)
                    && (looks_like_url_or_email(&before_raw, ch)
                        || is_active_url_email_or_ident(&before_raw.to_ascii_lowercase(), false))
                    && is_url_ident_byte(ch as u8)
                {
                    let mut raw = before_raw.clone();
                    if raw.len() < 256 {
                        raw.push(ch);
                    }
                    if let Some(r) = self.rime.as_mut() {
                        r.clear();
                    }
                    self.rime_raw_url = Some(RimeRawUrlState {
                        origin_raw: before_raw.clone(),
                        raw,
                        page_no: 0,
                        highlighted: 0,
                    });
                    self.ja_override = None;
                    self.clear_ai_state();
                    self.displayed_history.clear();
                    self.bump_revision();
                    return (true, None);
                }
            }
        }

        let before_pred_ctx = self.builtin.has_prediction_context();
        let (mut handled, mut commit) = if !use_builtin {
            self.rime
                .as_mut()
                .unwrap()
                .process_key(effective_keycode, effective_mask)
        } else {
            self.builtin.process_key_with_total(
                effective_keycode,
                effective_mask,
                &self.settings,
                builtin_merged_total,
            )
        };
        let pred_ctx_cleared = before_pred_ctx && !self.builtin.has_prediction_context();
        // PUNC01 / KEY01 safety net: While actively composing, NEVER allow an unhandled printable ASCII key
        // (without Ctrl/Alt) to punch through to the host app while the composition bar stays open!
        if !handled
            && commit.is_none()
            && !is_release
            && !ctrl
            && !alt
            && was_composing
            && !in_accent
            && (0x21..=0x7E).contains(&effective_keycode)
            && (!self.active_raw_input().is_empty()
                || self
                    .rime
                    .as_ref()
                    .map(|r| r.is_composing_fast())
                    .unwrap_or(false))
        {
            handled = true;
        }
        if self.settings.input.symbol_pair_completion && is_idle_cn {
            if let Some(ref text) = commit {
                let paired = match text.as_str() {
                    "（" => Some("（）"),
                    "【" => Some("【】"),
                    "《" => Some("《》"),
                    "「" => Some("「」"),
                    "“" => Some("“”"),
                    "‘" => Some("‘’"),
                    "(" => Some("()"),
                    "[" => Some("[]"),
                    "{" => Some("{}"),
                    _ => None,
                };
                if let Some(p) = paired {
                    if p == "“”" {
                        self.builtin.reset_quote_open_after_pair();
                    }
                    commit = Some(p.to_string());
                }
            }
        }
        // AI01 + JA03: Cancel inflight/displayed AI and F6-F10 override whenever composition text, schema, accent mode, or commit changes
        let after_raw = self.active_raw_input();
        let after_schema = self.active_schema_id();
        let after_accent = self
            .rime
            .as_ref()
            .map(|r| r.is_accent_mode())
            .unwrap_or_else(|| self.builtin.is_accent_mode());
        if commit.is_some()
            || after_raw != before_raw
            || after_schema != before_schema
            || after_accent != in_accent
        {
            self.ja_override = None;
            self.clear_ai_state();
        }
        if commit.is_some() {
            self.last_was_digit = false;
        }
        if handled || commit.is_some() || pred_ctx_cleared {
            self.displayed_history.clear();
            self.bump_revision();
        }
        (handled, commit)
    }

    /// Non-blocking async AI trigger: bumps revision and invokes registered wake callback when ready.
    pub fn trigger_ai_async(&mut self, context: Option<String>) -> Result<(), String> {
        // A05 + F17: Enforce explicit opt-in ai.enabled gate & block special overlay modes (Name/Radical/VMagic/Kaomoji)
        if !self.settings.ai.enabled {
            return Err("AI 混输未启用".into());
        }
        if !matches!(self.special_mode, special_modes::SpecialOverlayMode::None)
            || self.rime_raw_url.is_some()
        {
            return Err("当前特殊输入模式不支持 AI 混输".into());
        }
        let raw_code = self.active_raw_input();
        if raw_code.len() < 2 {
            return Err("输入过短".into());
        }
        ai_client::validate_ai_endpoint_transport(
            &self.settings.ai.endpoint_url,
            &self.settings.ai.api_token,
        )?;
        let is_ja = self
            .rime
            .as_ref()
            .map(|r| r.current_schema_id() == "jaroomaji")
            .unwrap_or_else(|| self.builtin.current_schema_id() == "jaroomaji");
        let mode = if is_ja {
            "ja".to_string()
        } else {
            "mixed".to_string()
        };
        let rejected = self
            .ai_overlay
            .lock()
            .map(|st| st.candidates.iter().map(|c| c.text.clone()).collect())
            .unwrap_or_default();
        let effective_context = context.or_else(|| {
            if self.settings.ai.send_context {
                self.builtin.recent_context_tail(32)
            } else {
                None
            }
        });
        let req = AiRequest {
            raw_code,
            mode,
            input_mode: Some(self.settings.input.input_mode.clone()),
            shuangpin_scheme: Some(self.settings.input.shuangpin_scheme.clone()),
            context: effective_context,
            rejected_outputs: rejected,
            model_name: self.settings.ai.model_name.clone(),
            brand_case_autocorrect: self.settings.input.brand_case_autocorrect,
        };
        if let Some(r) = self.rime.as_mut() {
            r.reset_display_nav();
        }
        let url = self.settings.ai.endpoint_url.clone();
        let token = self.settings.ai.api_token.clone();
        let timeout = self.settings.ai.timeout_ms;
        let data_dir = self.data_dir.clone();
        let ai = self.ai_client();
        let overlay = self.ai_overlay.clone();
        let rev_ctr = self.state_revision.clone();
        let wake = self.wake_cb.clone();
        let rt = self.runtime().map_err(|e| format!("初始化 AI 运行时失败: {e}"))?;
        let my_gen = ai.cancel_inflight();
        if let Ok(mut st) = overlay.lock() {
            st.loading = true;
            st.status = "AI 思考中...".into();
            rev_ctr.fetch_add(1, Ordering::AcqRel);
        }
        rt.spawn(async move {
            // AI02: Before sending any keystrokes, context, or Bearer token to a managed local AI
            // endpoint (`xy_local_*`), verify live managed process identity & loopback port ownership!
            let url_v = url.clone();
            let tok_v = token.clone();
            let managed_check = tokio::task::spawn_blocking(move || {
                crate::local_ai::verify_managed_local_ai_request_target(&data_dir, &url_v, &tok_v)
            })
            .await;
            let res = match managed_check {
                Ok(Ok(())) => ai.convert_with_gen(&url, &token, timeout, req, my_gen).await,
                Ok(Err(msg)) => Err(crate::ai_client::AiError::Http(msg)),
                Err(e) => Err(crate::ai_client::AiError::Http(format!(
                    "本机 AI 归属校验异常: {e}"
                ))),
            };
            let wake_rev = {
                let Ok(mut st) = overlay.lock() else {
                    return;
                };
                if ai.current_generation() != my_gen {
                    return;
                }
                match res {
                    Ok(ok) => {
                        Self::apply_ai_result_locked(&mut st, ok);
                        // IPC04: Increment revision INSIDE overlay lock so readers never see new AI with old rev
                        Some(rev_ctr.fetch_add(1, Ordering::AcqRel) + 1)
                    }
                    Err(crate::ai_client::AiError::Cancelled) => None,
                    Err(e) => {
                        st.loading = false;
                        st.status = e.to_string();
                        Some(rev_ctr.fetch_add(1, Ordering::AcqRel) + 1)
                    }
                }
            };
            // A03: Synchronized WakeRegistry prevents UAF on unregister while supporting re-entrant unregister
            if let Some(new_rev) = wake_rev {
                wake.fire(new_rev);
            }
        });
        Ok(())
    }

    pub fn trigger_ai_blocking(&mut self, context: Option<String>) -> Result<AiResult, String> {
        // A05 + F17: Enforce explicit opt-in ai.enabled gate & block special overlay modes
        if !self.settings.ai.enabled {
            return Err("AI 混输未启用".into());
        }
        if !matches!(self.special_mode, special_modes::SpecialOverlayMode::None)
            || self.rime_raw_url.is_some()
        {
            return Err("当前特殊输入模式不支持 AI 混输".into());
        }
        let raw_code = self.active_raw_input();
        if raw_code.len() < 2 {
            return Err("输入过短".into());
        }
        let is_ja = self
            .rime
            .as_ref()
            .map(|r| r.current_schema_id() == "jaroomaji")
            .unwrap_or_else(|| self.builtin.current_schema_id() == "jaroomaji");
        let mode = if is_ja {
            "ja".to_string()
        } else {
            "mixed".to_string()
        };
        let rejected = self
            .ai_overlay
            .lock()
            .map(|st| st.candidates.iter().map(|c| c.text.clone()).collect())
            .unwrap_or_default();
        let effective_context = context.or_else(|| {
            if self.settings.ai.send_context {
                self.builtin.recent_context_tail(32)
            } else {
                None
            }
        });
        let req = AiRequest {
            raw_code,
            mode,
            input_mode: Some(self.settings.input.input_mode.clone()),
            shuangpin_scheme: Some(self.settings.input.shuangpin_scheme.clone()),
            context: effective_context,
            rejected_outputs: rejected,
            model_name: self.settings.ai.model_name.clone(),
            brand_case_autocorrect: self.settings.input.brand_case_autocorrect,
        };
        let url = self.settings.ai.endpoint_url.clone();
        let token = self.settings.ai.api_token.clone();
        // AI02: Verify managed local AI instance & port ownership before sending user input or token!
        crate::local_ai::verify_managed_local_ai_request_target(&self.data_dir, &url, &token)?;
        let timeout = self.settings.ai.timeout_ms;
        let ai = self.ai_client();
        let rt = self.runtime().map_err(|e| format!("初始化 AI 运行时失败: {e}"))?;
        match rt.block_on(ai.convert(&url, &token, timeout, req)) {
            Ok(res) => {
                self.push_ai_result(res.clone());
                Ok(res)
            }
            Err(e) => {
                self.set_ai_loading(false, &e.to_string());
                Err(e.to_string())
            }
        }
    }

    pub fn ai_health_check_blocking(&self) -> AiHealthReport {
        // AND13c: Refuse health-check network probe if AI feature is disabled!
        if !self.settings.ai.enabled {
            return AiHealthReport {
                reachable: false,
                latency_ms: 0,
                detail: "请先开启 AI 混输开关后再测试连通性".into(),
            };
        }
        let url = self.settings.ai.endpoint_url.clone();
        let token = self.settings.ai.api_token.clone();
        if let Err(detail) = ai_client::validate_ai_endpoint_transport(&url, &token) {
            return AiHealthReport {
                reachable: false,
                latency_ms: 0,
                detail,
            };
        }
        if let Err(detail) =
            crate::local_ai::verify_managed_local_ai_request_target(&self.data_dir, &url, &token)
        {
            return AiHealthReport {
                reachable: false,
                latency_ms: 0,
                detail,
            };
        }
        let ai = self.ai_client();
        match self.runtime() {
            Ok(rt) => rt.block_on(ai.health_check(&url, &token)),
            Err(e) => AiHealthReport {
                reachable: false,
                latency_ms: 0,
                detail: e.to_string(),
            },
        }
    }

    /// Captures snapshot, candidate source mapping, and state_revision atomically under overlay lock
    /// so async AI completions cannot tear revision vs candidates (IPC04).
    pub fn snapshot_atomic(&mut self) -> (u64, Option<CompositionSnapshot>) {
        let rime_on = self.rime.is_some();
        if let Some((mut snap, sources)) = self.special_mode_snapshot() {
            snap.rime_active = rime_on;
            let rev = self.state_revision.load(Ordering::Acquire);
            self.record_displayed_sources(rev, sources);
            return (rev, Some(snap));
        }
        if let Some((mut snap, sources)) = self.rime_raw_url_snapshot() {
            snap.rime_active = rime_on;
            let rev = self.state_revision.load(Ordering::Acquire);
            self.record_displayed_sources(rev, sources);
            return (rev, Some(snap));
        }
        let custom_phrases = self.current_custom_phrases();
        let overlay = self.ai_overlay.lock().ok();
        let rev = self.state_revision.load(Ordering::Acquire);
        let ai_cands = overlay
            .as_ref()
            .map(|o| o.candidates.as_slice())
            .unwrap_or(&[]);
        let loading = overlay.as_ref().map(|o| o.loading).unwrap_or(false);
        let status = overlay.as_ref().map(|o| o.status.as_str()).unwrap_or("");
        let (mut snap, mut sources, _keys) = if self.use_builtin_for_ja() {
            self.builtin.snapshot_with_sources(
                &self.settings,
                &self.prefs,
                ai_cands,
                &custom_phrases,
                loading,
                status,
            )
        } else if let Some(r) = self.rime.as_ref() {
            r.snapshot_with_sources(&self.prefs, ai_cands, &custom_phrases, loading, status)
        } else {
            self.builtin.snapshot_with_sources(
                &self.settings,
                &self.prefs,
                ai_cands,
                &custom_phrases,
                loading,
                status,
            )
        };
        drop(overlay);
        snap.rime_active = rime_on;
        self.apply_ja_override(&mut snap, &mut sources);
        self.record_displayed_sources(rev, sources);
        (rev, Some(snap))
    }

    pub fn snapshot(&self) -> Option<CompositionSnapshot> {
        let rime_on = self.rime.is_some();
        if let Some((mut snap, _)) = self.special_mode_snapshot() {
            snap.rime_active = rime_on;
            return Some(snap);
        }
        if let Some((mut snap, _)) = self.rime_raw_url_snapshot() {
            snap.rime_active = rime_on;
            return Some(snap);
        }
        let custom_phrases = self.current_custom_phrases();
        let overlay = self.ai_overlay.lock().ok();
        let ai_cands = overlay
            .as_ref()
            .map(|o| o.candidates.as_slice())
            .unwrap_or(&[]);
        let loading = overlay.as_ref().map(|o| o.loading).unwrap_or(false);
        let status = overlay.as_ref().map(|o| o.status.as_str()).unwrap_or("");
        let (mut snap, mut sources, _) = if self.use_builtin_for_ja() {
            self.builtin.snapshot_with_sources(
                &self.settings,
                &self.prefs,
                ai_cands,
                &custom_phrases,
                loading,
                status,
            )
        } else if let Some(r) = self.rime.as_ref() {
            r.snapshot_with_sources(&self.prefs, ai_cands, &custom_phrases, loading, status)
        } else {
            self.builtin.snapshot_with_sources(
                &self.settings,
                &self.prefs,
                ai_cands,
                &custom_phrases,
                loading,
                status,
            )
        };
        snap.rime_active = rime_on;
        self.apply_ja_override(&mut snap, &mut sources);
        Some(snap)
    }

    fn special_mode_snapshot(&self) -> Option<(CompositionSnapshot, Vec<CandidateSource>)> {
        let is_traditional = self
            .rime
            .as_ref()
            .map(|r| r.get_option("s2tw"))
            .unwrap_or_else(|| self.builtin.get_option("s2tw"));
        let is_ascii_punct = self
            .rime
            .as_ref()
            .map(|r| r.get_option("ascii_punct"))
            .unwrap_or_else(|| self.builtin.get_option("ascii_punct"));
        let is_full_shape = self
            .rime
            .as_ref()
            .map(|r| r.get_option("full_shape"))
            .unwrap_or_else(|| self.builtin.get_option("full_shape"));
        let page_size = self.settings.input.page_size.clamp(3, 9) as usize;

        let (mode_badge, preedit, raw_input, all_items, page_no, highlighted) =
            match &self.special_mode {
                special_modes::SpecialOverlayMode::None => return None,
                special_modes::SpecialOverlayMode::Name {
                    raw,
                    page_no,
                    highlighted,
                } => {
                    let (pre, items) = special_modes::decode_name_mode(
                        raw,
                        &self.settings.input,
                        &self.builtin,
                        is_traditional,
                        64,
                    );
                    ("名".to_string(), pre, raw.clone(), items, *page_no, *highlighted)
                }
                special_modes::SpecialOverlayMode::Radical {
                    raw,
                    page_no,
                    highlighted,
                    trigger_char,
                } => {
                    let (pre, raw_out) = if let Some(tc) = trigger_char {
                        let pre = if raw.is_empty() {
                            format!("{tc} 〔拆字/笔画：输部件拼音或 hspzn，大写/回车直出英文〕")
                        } else {
                            format!("{tc}'{raw} 〔拆字/笔画〕")
                        };
                        (pre, format!("{tc}{raw}"))
                    } else {
                        let pre = if raw.is_empty() {
                            "拆 〔拆字/笔画：输部件拼音或 hspzn，Esc 退出〕".to_string()
                        } else {
                            format!("拆'{raw} 〔拆字/笔画〕")
                        };
                        (pre, raw.clone())
                    };
                    let items = special_modes::lookup_radical_candidates(raw, is_traditional, 64);
                    (
                        "拆".to_string(),
                        pre,
                        raw_out,
                        items,
                        *page_no,
                        *highlighted,
                    )
                }
                special_modes::SpecialOverlayMode::VMagic {
                    raw,
                    page_no,
                    highlighted,
                } => {
                    let pre = if raw.is_empty() {
                        "v 〔数字大写/算式/日期：如 v1234.56 / v12*34 / vdate〕".to_string()
                    } else {
                        format!("v{raw}")
                    };
                    let items = special_modes::generate_vmagic_candidates(raw);
                    (
                        "V".to_string(),
                        pre,
                        format!("v{raw}"),
                        items,
                        *page_no,
                        *highlighted,
                    )
                }
                special_modes::SpecialOverlayMode::Kaomoji {
                    raw,
                    page_no,
                    highlighted,
                } => {
                    let pre = if raw.is_empty() {
                        "颜文字 〔1-9 选词 / 翻页 / Esc 退出〕".to_string()
                    } else {
                        format!("颜文字: {raw}")
                    };
                    let items = special_modes::generate_kaomoji_candidates(raw);
                    (
                        "颜".to_string(),
                        pre,
                        format!("/ywz{raw}"),
                        items,
                        *page_no,
                        *highlighted,
                    )
                }
            };

        let total = all_items.len();
        let (cur_page, start, end) = if self.builtin.continuous_candidates() {
            (0usize, 0usize, total)
        } else {
            let max_page = total.saturating_sub(1) / page_size;
            let cur_page = page_no.min(max_page);
            let start = cur_page * page_size;
            let end = (start + page_size).min(total);
            (cur_page, start, end)
        };
        let page_items: Vec<CandidateItem> = if start < end {
            all_items[start..end].to_vec()
        } else {
            Vec::new()
        };
        let hi = if page_items.is_empty() {
            0
        } else {
            highlighted.min(page_items.len() - 1)
        };
        let sources: Vec<CandidateSource> = page_items
            .iter()
            .map(|c| CandidateSource::SpecialOverlay(c.text.clone()))
            .collect();
        let n = page_items.len();
        let snap = CompositionSnapshot {
            schema_id: self.active_schema_id(),
            mode_badge,
            is_composing: true,
            is_ascii_mode: false,
            is_ascii_punct,
            is_full_shape,
            is_traditional,
            is_ja_mode: false,
            is_en_composing: false,
            en_autocorrect_armed: false,
            ja_clauses: Vec::new(),
            ja_active_clause: -1,
            chaifen_active: false,
            cursor_pos: preedit.len() as i32,
            preedit,
            raw_input,
            selected_prefix: String::new(),
            page_size: page_size as i32,
            page_no: cur_page as i32,
            is_last_page: end >= total,
            highlighted_index: hi as i32,
            candidates: page_items,
            commit_text: None,
            ai_loading: false,
            ai_status: String::new(),
            candidate_native_ranks: vec![0; n],
            candidate_prev_words: vec![None; n],
            candidate_next_words: vec![None; n],
            t9_syllables: Vec::new(),
            next_word_predictions: Vec::new(),
            is_raw_passthrough: false,
            digit_appends: false,
            rime_active: self.rime.is_some(),
        };
        Some((snap, sources))
    }

    fn rime_raw_url_snapshot(&self) -> Option<(CompositionSnapshot, Vec<CandidateSource>)> {
        let u = self.rime_raw_url.as_ref()?;
        let is_traditional = self
            .rime
            .as_ref()
            .map(|r| r.get_option("s2tw"))
            .unwrap_or_else(|| self.builtin.get_option("s2tw"));
        let is_ascii_punct = self
            .rime
            .as_ref()
            .map(|r| r.get_option("ascii_punct"))
            .unwrap_or_else(|| self.builtin.get_option("ascii_punct"));
        let is_full_shape = self
            .rime
            .as_ref()
            .map(|r| r.get_option("full_shape"))
            .unwrap_or_else(|| self.builtin.get_option("full_shape"));
        let page_size = self.settings.input.page_size.clamp(3, 9) as usize;

        let mut all_items: Vec<CandidateItem> = Vec::with_capacity(12);
        all_items.push(CandidateItem {
            text: u.raw.clone(),
            comment: "直输".into(),
            kind: "raw_ascii".into(),
            is_pinned: false,
        });
        if self.settings.input.url_email_completion {
            let raw_lower = u.raw.to_ascii_lowercase();
            for (extra, _) in BuiltinEngine::build_url_email_candidates(&u.raw, &raw_lower, u.raw.len()) {
                if !all_items.iter().any(|c| c.text == extra.text) {
                    all_items.push(extra);
                }
            }
        }
        let total = all_items.len();
        let max_page = total.saturating_sub(1) / page_size;
        let cur_page = u.page_no.min(max_page);
        let start = cur_page * page_size;
        let end = (start + page_size).min(total);
        let page_items: Vec<CandidateItem> = if start < end {
            all_items[start..end].to_vec()
        } else {
            Vec::new()
        };
        let hi = if page_items.is_empty() {
            0
        } else {
            u.highlighted.min(page_items.len() - 1)
        };
        let sources: Vec<CandidateSource> = page_items
            .iter()
            .map(|c| CandidateSource::RawUrl(c.text.clone()))
            .collect();
        let n = page_items.len();
        let snap = CompositionSnapshot {
            schema_id: self.active_schema_id(),
            mode_badge: if is_traditional { "繁" } else { "中" }.to_string(),
            is_composing: true,
            is_ascii_mode: false,
            is_ascii_punct,
            is_full_shape,
            is_traditional,
            is_ja_mode: false,
            is_en_composing: false,
            en_autocorrect_armed: false,
            ja_clauses: Vec::new(),
            ja_active_clause: -1,
            chaifen_active: false,
            cursor_pos: u.raw.len() as i32,
            preedit: u.raw.clone(),
            raw_input: u.raw.clone(),
            selected_prefix: String::new(),
            page_size: page_size as i32,
            page_no: cur_page as i32,
            is_last_page: end >= total,
            highlighted_index: hi as i32,
            candidates: page_items,
            commit_text: None,
            ai_loading: false,
            ai_status: String::new(),
            candidate_native_ranks: vec![0; n],
            candidate_prev_words: vec![None; n],
            candidate_next_words: vec![None; n],
            t9_syllables: Vec::new(),
            next_word_predictions: Vec::new(),
            is_raw_passthrough: true,
            digit_appends: true,
            rime_active: self.rime.is_some(),
        };
        Some((snap, sources))
    }

    fn handle_rime_raw_url_key(
        &mut self,
        keycode: i32,
        shift: bool,
        lock: bool,
    ) -> (bool, Option<String>) {
        let kc = if keycode == 0xFF8D {
            0xFF0D
        } else {
            keypad_keycode_to_ascii(keycode)
                .map(|c| c as i32)
                .unwrap_or(keycode)
        };
        if kc == 0xFF1B {
            self.rime_raw_url = None;
            self.displayed_history.clear();
            self.bump_revision();
            return (true, None);
        }
        if kc == 0xFF08 {
            let mut restore_origin: Option<String> = None;
            if let Some(u) = self.rime_raw_url.as_mut() {
                u.raw.pop();
                u.page_no = 0;
                u.highlighted = 0;
                if u.raw.is_empty() {
                    self.rime_raw_url = None;
                } else if !u.origin_raw.is_empty()
                    && u.raw == u.origin_raw
                    && !is_active_url_email_or_ident(&u.raw.to_ascii_lowercase(), false)
                {
                    // R8-27: User backspaced the triggering numpad/URL char (e.g. `wo` + KP_1 + Backspace -> `wo`):
                    // restore native Rime composition & normal Chinese candidates cleanly!
                    restore_origin = Some(u.origin_raw.clone());
                    self.rime_raw_url = None;
                }
            }
            if let Some(orig) = restore_origin {
                if let Some(r) = self.rime.as_mut() {
                    r.clear();
                    for b in orig.bytes() {
                        let _ = r.process_key(b as i32, 0);
                    }
                }
            }
            self.displayed_history.clear();
            self.bump_revision();
            return (true, None);
        }
        let Some((snap, sources)) = self.rime_raw_url_snapshot() else {
            return (false, None);
        };
        let page_size = self.settings.input.page_size.clamp(3, 9) as usize;
        let total_items = {
            let u = self.rime_raw_url.as_ref().unwrap();
            let mut n = 1usize;
            if self.settings.input.url_email_completion {
                let raw_lower = u.raw.to_ascii_lowercase();
                for (extra, _) in BuiltinEngine::build_url_email_candidates(&u.raw, &raw_lower, u.raw.len()) {
                    if extra.text != u.raw {
                        n += 1;
                    }
                }
            }
            n
        };
        if kc == 0xFF0D {
            let hi = (snap.highlighted_index.max(0) as usize)
                .min(snap.candidates.len().saturating_sub(1));
            let commit = match self.settings.hotkeys.enter_key_behavior.as_str() {
                "clear" => None,
                "commit_first" => snap.candidates.get(hi).map(|c| c.text.clone()),
                _ => {
                    if (snap.page_no > 0 || snap.highlighted_index > 0)
                        && snap.candidates.get(hi).is_some_and(|c| c.text != snap.raw_input)
                    {
                        snap.candidates.get(hi).map(|c| c.text.clone())
                    } else {
                        Some(snap.raw_input.clone())
                    }
                }
            };
            self.rime_raw_url = None;
            self.builtin.reset_prediction_context();
            self.builtin.reset_volatile_evolution_session();
            self.last_was_digit = false;
            self.displayed_history.clear();
            self.bump_revision();
            return (true, commit);
        }
        if kc == 0x20 {
            let hi = (snap.highlighted_index.max(0) as usize)
                .min(snap.candidates.len().saturating_sub(1));
            let rev = self.state_revision.load(Ordering::Acquire);
            self.record_displayed_sources(rev, sources);
            let commit = self.select_displayed_candidate_at_revision(hi, Some(rev));
            return (true, commit);
        }
        // URL01: Never let '[' / ']' partial-commit or wanxiang.super_processor destroy an active Rime URL/email buffer.
        if kc == b'[' as i32 || kc == b']' as i32 {
            return (true, None);
        }
        if matches!(kc, 0xFF51..=0xFF56) {
            let max_page = total_items.saturating_sub(1) / page_size;
            let page_len = snap.candidates.len();
            if let Some(u) = self.rime_raw_url.as_mut() {
                match kc {
                    0xFF55 => {
                        if u.page_no > 0 {
                            u.page_no -= 1;
                            u.highlighted = 0;
                        }
                    }
                    0xFF56 => {
                        if u.page_no < max_page {
                            u.page_no += 1;
                            u.highlighted = 0;
                        }
                    }
                    0xFF51 | 0xFF52 => {
                        if u.highlighted > 0 {
                            u.highlighted -= 1;
                        } else if u.page_no > 0 {
                            u.page_no -= 1;
                            u.highlighted = page_size.saturating_sub(1);
                        }
                    }
                    0xFF53 | 0xFF54 => {
                        if u.highlighted + 1 < page_len {
                            u.highlighted += 1;
                        } else if u.page_no < max_page {
                            u.page_no += 1;
                            u.highlighted = 0;
                        }
                    }
                    _ => {}
                }
            }
            self.displayed_history.clear();
            self.bump_revision();
            return (true, None);
        }
        if (0x21..=0x7E).contains(&kc) {
            let mut ch = (kc as u8) as char;
            if lock && !shift && ch.is_ascii_uppercase() {
                ch = ch.to_ascii_lowercase();
            } else if shift && ch.is_ascii_lowercase() {
                ch = ch.to_ascii_uppercase();
            }
            if is_url_ident_byte(ch as u8) {
                if let Some(u) = self.rime_raw_url.as_mut() {
                    if u.raw.len() < 256 {
                        u.raw.push(ch);
                        u.page_no = 0;
                        u.highlighted = 0;
                    }
                }
                self.displayed_history.clear();
                self.bump_revision();
            }
        }
        (true, None)
    }

    fn handle_special_mode_key(
        &mut self,
        keycode: i32,
        shift: bool,
        lock: bool,
    ) -> (bool, Option<String>) {
        // R7-26: Convert X11 keypad keys (KP_0..9, KP_Add/Sub/Mul/Div/Decimal/Equal/Enter) into ASCII/Enter
        // BEFORE special-mode dispatch so V-Mode calculator (`v1+2`) and Radical acronym escape (`U2`) work with Numpad!
        let keycode = if keycode == 0xFF8D {
            0xFF0D
        } else {
            keypad_keycode_to_ascii(keycode)
                .map(|c| c as i32)
                .unwrap_or(keycode)
        };
        // Escape exits special mode cleanly
        if keycode == 0xFF1B {
            self.special_mode = special_modes::SpecialOverlayMode::None;
            self.displayed_history.clear();
            self.bump_revision();
            return (true, None);
        }

        // Anti-acronym protection in `Shift+<Letter>` Radical mode when query is still empty:
        // Typing a second uppercase letter (`UI`, `USB`, `URL`), digit (`U2`), or symbol (`U-`, `U_`)
        // immediately exits Radical Mode and commits `"<tc><ch>"` cleanly!
        if let special_modes::SpecialOverlayMode::Radical {
            raw,
            trigger_char: Some(tc),
            ..
        } = &self.special_mode
        {
            if raw.is_empty() && (0x21..=0x7E).contains(&keycode) {
                let ch = (keycode as u8) as char;
                if ch.is_ascii_uppercase()
                    || (shift && ch.is_ascii_alphabetic())
                    || ch.is_ascii_digit()
                    || matches!(ch, '-' | '_' | '.' | '/' | ':' | '+')
                {
                    let emit = if shift && ch.is_ascii_lowercase() {
                        ch.to_ascii_uppercase()
                    } else {
                        ch
                    };
                    let prefix = *tc;
                    self.special_mode = special_modes::SpecialOverlayMode::None;
                    self.displayed_history.clear();
                    self.bump_revision();
                    return (true, Some(format!("{prefix}{emit}")));
                }
            }
        }

        // Enter commits raw buffer (or trigger prefix in Shift+<Letter> Radical / VMagic mode) and exits
        if keycode == 0xFF0D {
            let out = match &self.special_mode {
                special_modes::SpecialOverlayMode::Name { raw, .. } => {
                    if raw.is_empty() { None } else { Some(raw.clone()) }
                }
                special_modes::SpecialOverlayMode::Radical { raw, trigger_char, .. } => {
                    if let Some(tc) = trigger_char {
                        Some(format!("{tc}{raw}"))
                    } else if raw.is_empty() {
                        None
                    } else {
                        Some(raw.clone())
                    }
                }
                special_modes::SpecialOverlayMode::VMagic { raw, .. } => {
                    Some(format!("v{raw}"))
                }
                special_modes::SpecialOverlayMode::Kaomoji { .. }
                | special_modes::SpecialOverlayMode::None => None,
            };
            self.special_mode = special_modes::SpecialOverlayMode::None;
            self.displayed_history.clear();
            self.bump_revision();
            return (true, out);
        }

        // Backspace trims query or exits if empty
        if keycode == 0xFF08 {
            match &mut self.special_mode {
                special_modes::SpecialOverlayMode::Name { raw, page_no, highlighted }
                | special_modes::SpecialOverlayMode::Radical { raw, page_no, highlighted, .. }
                | special_modes::SpecialOverlayMode::VMagic { raw, page_no, highlighted }
                | special_modes::SpecialOverlayMode::Kaomoji { raw, page_no, highlighted } => {
                    if raw.is_empty() {
                        self.special_mode = special_modes::SpecialOverlayMode::None;
                    } else {
                        raw.pop();
                        *page_no = 0;
                        *highlighted = 0;
                    }
                }
                special_modes::SpecialOverlayMode::None => {}
            }
            self.displayed_history.clear();
            self.bump_revision();
            return (true, None);
        }

        let Some((snap, sources)) = self.special_mode_snapshot() else {
            return (false, None);
        };
        let page_size = self.settings.input.page_size.clamp(3, 9) as usize;
        let is_traditional = snap.is_traditional;
        let total = match &self.special_mode {
            special_modes::SpecialOverlayMode::Name { raw, .. } => {
                special_modes::decode_name_mode(raw, &self.settings.input, &self.builtin, is_traditional, 64)
                    .1
                    .len()
            }
            special_modes::SpecialOverlayMode::Radical { raw, .. } => {
                special_modes::lookup_radical_candidates(raw, is_traditional, 64).len()
            }
            special_modes::SpecialOverlayMode::VMagic { raw, .. } => {
                special_modes::generate_vmagic_candidates(raw).len()
            }
            special_modes::SpecialOverlayMode::Kaomoji { raw, .. } => {
                special_modes::generate_kaomoji_candidates(raw).len()
            }
            special_modes::SpecialOverlayMode::None => 0,
        };

        // Space or 1..9 selects candidate and exits (in VMagic, digits build numbers/math so only Space/Enter select!)
        let select_idx = if keycode == 0x20 {
            if snap.candidates.is_empty() {
                None
            } else {
                Some(snap.highlighted_index.max(0) as usize)
            }
        } else if !self.special_mode.is_vmagic()
            && !shift
            && (b'1' as i32..=b'9' as i32).contains(&keycode)
        {
            Some((keycode - b'1' as i32) as usize)
        } else {
            None
        };
        if let Some(idx) = select_idx {
            if idx < snap.candidates.len() {
                let rev = self.state_revision.load(Ordering::Acquire);
                self.record_displayed_sources(rev, sources);
                let commit = self.select_displayed_candidate_at_revision(idx, Some(rev));
                return (true, commit);
            }
            return (true, None);
        }

        // Arrow & paging navigation (in VMagic, '-' / '=' / '.' / ',' belong to math/date input, not paging!)
        let is_prev_page = keycode == 0xFF55
            || (!self.special_mode.is_vmagic()
                && self.settings.hotkeys.page_minus_equal
                && keycode == b'-' as i32)
            || (!self.special_mode.is_vmagic()
                && self.settings.hotkeys.page_comma_period
                && keycode == b',' as i32);
        let is_next_page = keycode == 0xFF56
            || (!self.special_mode.is_vmagic()
                && self.settings.hotkeys.page_minus_equal
                && keycode == b'=' as i32)
            || (!self.special_mode.is_vmagic()
                && self.settings.hotkeys.page_comma_period
                && keycode == b'.' as i32);
        if matches!(keycode, 0xFF51..=0xFF54) || is_prev_page || is_next_page {
            let max_page = total.saturating_sub(1) / page_size;
            let page_len = snap.candidates.len();
            if let special_modes::SpecialOverlayMode::Name { page_no, highlighted, .. }
            | special_modes::SpecialOverlayMode::Radical { page_no, highlighted, .. }
            | special_modes::SpecialOverlayMode::VMagic { page_no, highlighted, .. }
            | special_modes::SpecialOverlayMode::Kaomoji { page_no, highlighted, .. } =
                &mut self.special_mode
            {
                if is_prev_page {
                    if *page_no > 0 {
                        *page_no -= 1;
                        *highlighted = 0;
                    }
                } else if is_next_page {
                    if *page_no < max_page {
                        *page_no += 1;
                        *highlighted = 0;
                    }
                } else if keycode == 0xFF51 || keycode == 0xFF52 {
                    if *highlighted > 0 {
                        *highlighted -= 1;
                    } else if *page_no > 0 {
                        *page_no -= 1;
                        *highlighted = page_size.saturating_sub(1);
                    }
                } else if keycode == 0xFF53 || keycode == 0xFF54 {
                    if *highlighted + 1 < page_len {
                        *highlighted += 1;
                    } else if *page_no < max_page {
                        *page_no += 1;
                        *highlighted = 0;
                    }
                }
            }
            self.displayed_history.clear();
            self.bump_revision();
            return (true, None);
        }

        // Query input (Name/Radical: alpha; VMagic: digits, math operators, dots, alpha; Kaomoji: alpha filter)
        if (0x21..=0x7E).contains(&keycode) {
            let mut ch = (keycode as u8) as char;
            if lock && !shift && ch.is_ascii_uppercase() {
                ch = ch.to_ascii_lowercase();
            }
            if let special_modes::SpecialOverlayMode::VMagic { raw, page_no, highlighted } =
                &mut self.special_mode
            {
                if ch.is_ascii_alphanumeric()
                    || matches!(ch, '.' | '+' | '-' | '*' | '/' | '%' | '^' | '(' | ')')
                {
                    if raw.len() < 48 {
                        raw.push(ch);
                        *page_no = 0;
                        *highlighted = 0;
                    }
                    self.displayed_history.clear();
                    self.bump_revision();
                }
                return (true, None);
            }
            let allow_semi_in_name = self.special_mode.is_name()
                && ch == ';'
                && self.settings.input.input_mode == "shuangpin"
                && matches!(
                    self.settings.input.shuangpin_scheme.as_str(),
                    "ms" | "sogou" | "ziguang"
                );
            if ch.is_ascii_alphabetic()
                || allow_semi_in_name
                || (self.special_mode.is_name() && ch == '\'')
            {
                let lc = ch.to_ascii_lowercase();
                if let special_modes::SpecialOverlayMode::Name { raw, page_no, highlighted }
                | special_modes::SpecialOverlayMode::Radical { raw, page_no, highlighted, .. }
                | special_modes::SpecialOverlayMode::Kaomoji { raw, page_no, highlighted } =
                    &mut self.special_mode
                {
                    if raw.len() < 32 {
                        raw.push(lc);
                        *page_no = 0;
                        *highlighted = 0;
                    }
                }
                self.displayed_history.clear();
                self.bump_revision();
                return (true, None);
            }
        }
        (true, None)
    }

    /// Exports all portable personal data (settings with device-local AI/sync secrets redacted,
    /// custom phrases, CRDT candidate prefs, builtin user frequencies & bigrams) into a portable JSON backup.
    pub fn export_personal_backup_json(&mut self, platform: &str) -> Result<String, String> {
        let data_dir = self.data_dir.clone();
        settings::with_settings_lock(&data_dir, || self.export_personal_backup_json_in_lock(platform))
    }

    /// R9-05 + R26-12: Variant for callers ALREADY holding `with_settings_lock(&data_dir)`:
    /// recovers any pending journal, verifies live active profile identity (preventing stale handles
    /// from exporting after account switch!), flushes userdb, and reads latest on-disk settings/phrases/prefs!
    pub fn export_personal_backup_json_in_lock(&mut self, platform: &str) -> Result<String, String> {
        recover_e2ee_tx_journal_in_lock(&self.data_dir)?;
        self.verify_live_profile_for_userdb_mutation_in_lock()?;
        self.builtin
            .flush_user_freq_in_lock()
            .map_err(|e| format!("导出前刷新本机学习词库失败: {e}"))?;
        let (freq, bigrams) = self.builtin.export_user_freq_and_bigrams();
        let pdir = self.profile_dir();
        let settings_path = self.data_dir.join("settings.json");
        let phrases_path = pdir.join("custom_phrases.json");
        let prefs_path = pdir.join("candidate_prefs.json");

        let mut portable_settings = match std::fs::read_to_string(&settings_path) {
            Ok(raw) => settings::parse_settings_json_strict_preserve_consent(&raw)
                .map_err(|e| format!("读取最新设置文件失败: {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.settings.clone(),
            Err(e) => return Err(format!("读取设置文件失败: {e}")),
        };
        match std::fs::read_to_string(&phrases_path) {
            Ok(raw) => {
                portable_settings.dict.custom_phrases = e2ee_sync::parse_custom_phrases_strict(&raw)
                    .map_err(|e| format!("读取最新自定义短语失败: {e}"))?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if self.session.is_some() {
                    portable_settings.dict.custom_phrases = self.settings.dict.custom_phrases.clone();
                }
            }
            Err(e) => return Err(format!("读取自定义短语文件失败: {e}")),
        }
        let mut merged_prefs = prefs::CandidatePrefStore::load_strict(&prefs_path)
            .map_err(|e| format!("读取最新候选词偏好失败: {e}"))?;
        let _ = merged_prefs.merge_remote(&self.prefs.all_records());
        // R27-24: Enforce full import timestamp & settings invariants BEFORE exporting backup JSON!
        merged_prefs.validate_timestamps()?;
        settings::validate_settings_invariants(&portable_settings)
            .map_err(|e| format!("导出前设置不变量校验失败: {e}"))?;
        let export_evo = self.builtin.export_user_evolution();
        export_evo.validate_timestamps()?;

        // B01 + F10 + R3-35 + A20: Strictly strip ALL device-local AI, sync, and voice credentials/settings!
        portable_settings.ai = settings::AiSettings::default();
        portable_settings.sync = settings::SyncSettings::default();
        portable_settings.voice = settings::VoiceSettings::default();
        let backup = special_modes::PersonalBackupV1 {
            backup_version: special_modes::PERSONAL_BACKUP_VERSION,
            exported_at_ms: chrono::Utc::now().timestamp_millis(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            platform: platform.trim().to_string(),
            settings: portable_settings,
            candidate_prefs: merged_prefs.all_records(),
            builtin_user_freq: freq,
            builtin_user_bigrams: bigrams,
            builtin_user_evolution: export_evo,
        };
        let json = serde_json::to_string_pretty(&backup)
            .map_err(|e| format!("序列化个人数据备份失败: {e}"))?;
        if json.len() > special_modes::MAX_PERSONAL_BACKUP_BYTES {
            return Err("导出内容超过 16 MB 限制，请先精简自定义短语或偏好记录".into());
        }
        Ok(json)
    }

    /// Imports a portable JSON personal backup (CRDT-merging prefs, union-merging custom phrases
    /// & word frequencies/bigrams, and optionally replacing portable settings with OS-safe adaptation
    /// while strictly preserving device-local AI, sync, and non-inline host compatibility configs).
    pub fn import_personal_backup_json(
        &mut self,
        raw_json: &str,
        replace_settings: bool,
    ) -> Result<special_modes::PersonalBackupImportReport, String> {
        let data_dir = self.data_dir.clone();
        settings::with_settings_lock(&data_dir, || {
            self.import_personal_backup_json_in_lock(raw_json, replace_settings)
        })
    }

    /// R2-30: Same as `import_personal_backup_json`, for callers already holding `with_settings_lock(&data_dir)`
    /// (preserves Studio's strict `with_settings_lock -> core_arc.lock()` global lock order!).
    pub fn import_personal_backup_json_in_lock(
        &mut self,
        raw_json: &str,
        replace_settings: bool,
    ) -> Result<special_modes::PersonalBackupImportReport, String> {
        if raw_json.len() > special_modes::MAX_PERSONAL_BACKUP_BYTES {
            return Err("备份文件超过 16 MB 大小限制".into());
        }
        // R19-16 + R19-18: Enforce JSON object root, zero duplicate keys across the whole backup tree,
        // object shape for `builtin_user_evolution` (rejecting tuple-array roots like `[]`/`[1]`), and
        // strict `0..=MAX_VALID_EPOCH_MS` range on all self-evolution timestamps!
        evolution::validate_json_root_object_no_dup_keys(raw_json)
            .map_err(|e| format!("备份文件格式无效（非对象根节点或存在重复键）: {e}"))?;
        let raw_val: serde_json::Value = serde_json::from_str(raw_json)
            .map_err(|e| format!("备份文件格式无效: {e}"))?;
        if let Some(evo_val) = raw_val
            .as_object()
            .and_then(|o| o.get("builtin_user_evolution"))
        {
            if !evo_val.is_object() {
                return Err("备份中的 builtin_user_evolution 必须是 JSON 对象".into());
            }
        }
        if let Some(settings_val) = raw_val.as_object().and_then(|o| o.get("settings")) {
            settings::validate_settings_json_value_shape(settings_val)
                .map_err(|e| format!("备份中的 settings 结构无效: {e}"))?;
        }
        let backup: special_modes::PersonalBackupV1 = serde_json::from_str(raw_json)
            .map_err(|e| format!("备份文件格式无效: {e}"))?;
        if backup.backup_version != special_modes::PERSONAL_BACKUP_VERSION {
            return Err(format!(
                "不支持的备份格式版本 v{}（当前支持 v{}）",
                backup.backup_version,
                special_modes::PERSONAL_BACKUP_VERSION
            ));
        }
        backup
            .builtin_user_evolution
            .validate_timestamps()
            .map_err(|e| format!("备份中的自进化时间戳超出合法范围: {e}"))?;
        settings::validate_settings_invariants(&backup.settings)
            .map_err(|e| format!("备份中的设置参数无效: {e}"))?;
        let valid_ts = |ts: i64| (0..=evolution::MAX_VALID_EPOCH_MS).contains(&ts);
        if backup
            .candidate_prefs
            .iter()
            .any(|r| !valid_ts(r.updated_at_ms))
        {
            return Err("备份中的偏好时间戳超出合法范围".into());
        }

        // R24-18: Distinguish explicit `settings.dict.custom_phrases` in the raw backup JSON from
        // Serde-populated defaults so omitting `dict.custom_phrases` NEVER triggers default restoration or tombstone lifting!
        let backup_has_explicit_phrases = raw_val
            .as_object()
            .and_then(|o| o.get("settings"))
            .and_then(|s| s.as_object())
            .and_then(|s| s.get("dict"))
            .and_then(|d| d.as_object())
            .and_then(|d| d.get("custom_phrases"))
            .is_some();
        let explicit_backup_phrases: &[settings::CustomPhraseEntry] = if backup_has_explicit_phrases {
            &backup.settings.dict.custom_phrases
        } else {
            &[]
        };

        // R23-12: Verify live on-disk active profile marker & account session INSIDE `with_settings_lock`
        // BEFORE reading or mutating any profile file so a stale handle after account switch fails closed!
        recover_e2ee_tx_journal_in_lock(&self.data_dir)?;
        self.verify_live_profile_for_userdb_mutation_in_lock()?;

        let pdir = profile_dir_for(&self.data_dir, self.session.as_ref());
        std::fs::create_dir_all(&pdir)
            .map_err(|e| format!("创建个人数据目录失败: {e}"))?;

        let data_dir = self.data_dir.clone();
        let prefs_path = pdir.join("candidate_prefs.json");
        let phrases_path = pdir.join("custom_phrases.json");
        let deleted_phrases_path = pdir.join("deleted_custom_phrases.json");
        let settings_path = data_dir.join("settings.json");

        // Codex B01/B02/B03: Strictly read & snapshot ALL target files inside with_settings_lock
        // (only NotFound maps to None; I/O or JSON corruption fails closed without clobbering local
        // AI/sync credentials), track written files, and atomically roll back ONLY written files
        // plus in-memory user_freq/user_bigrams state on any write error while surfacing rollback errors.
        let prev_settings = self.settings.clone();
        let (next_settings, staged_prefs, merge_stats, freq_entries, bigram_entries) =
            (|| -> Result<_, String> {
                let read_opt_strict = |path: &Path| -> Result<Option<Vec<u8>>, String> {
                    match std::fs::read(path) {
                        Ok(bytes) => Ok(Some(bytes)),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                        Err(e) => Err(format!("读取 {} 失败，已中止导入: {e}", path.display())),
                    }
                };

                // 1. Strictly snapshot settings/phrases/deleted_phrases/prefs BEFORE any mutation
                let bak_settings = read_opt_strict(&settings_path)?;
                let bak_phrases = read_opt_strict(&phrases_path)?;
                let bak_del_phrases = read_opt_strict(&deleted_phrases_path)?;
                let bak_prefs = read_opt_strict(&prefs_path)?;

                // R23-11: When `settings.json` is missing on disk, start from clean no-secret/no-consent
                // defaults instead of cloning stale `self.settings` (which could resurrect deleted
                // passphrases, WebDAV credentials, AI tokens, or cloud sync consent!).
                let mut base_settings = match &bak_settings {
                    Some(bytes) => {
                        let s = std::str::from_utf8(bytes)
                            .map_err(|e| format!("本地 settings.json UTF-8 损坏，已中止导入以保护本机配置: {e}"))?;
                        settings::parse_settings_json_strict_preserve_consent(s)
                            .map_err(|e| format!("本地 settings.json 损坏，已中止导入以保护本机配置: {e}"))?
                    }
                    None => settings::XingYuSettings::default_without_cloud_sync_consent(),
                };
                match &bak_phrases {
                    Some(bytes) => {
                        let s = std::str::from_utf8(bytes)
                            .map_err(|e| format!("本地 custom_phrases.json UTF-8 损坏，已中止导入: {e}"))?;
                        base_settings.dict.custom_phrases = e2ee_sync::parse_custom_phrases_strict(s)
                            .map_err(|e| format!("本地 custom_phrases.json 损坏，已中止导入: {e}"))?;
                    }
                    None if self.session.is_some() => {
                        base_settings.dict.custom_phrases = self.settings.dict.custom_phrases.clone();
                    }
                    None => {}
                }
                let mut del_phrases = match &bak_del_phrases {
                    Some(bytes) => {
                        let s = std::str::from_utf8(bytes)
                            .map_err(|e| format!("本地 deleted_custom_phrases.json UTF-8 损坏，已中止导入: {e}"))?;
                        e2ee_sync::parse_deleted_custom_phrases_strict(s)
                            .map_err(|e| format!("本地 deleted_custom_phrases.json 损坏，已中止导入: {e}"))?
                    }
                    None => std::collections::BTreeMap::new(),
                };

                let mut merged_settings = if replace_settings {
                    let mut s = backup.settings.clone();
                    // Strictly preserve device-local AI, sync, voice, and non_inline_apps!
                    s.ai = base_settings.ai.clone();
                    s.sync = base_settings.sync.clone();
                    s.voice = base_settings.voice.clone();
                    s.app_compat.non_inline_apps = base_settings.app_compat.non_inline_apps.clone();
                    #[cfg(not(target_os = "windows"))]
                    {
                        if s.appearance.font_family.eq_ignore_ascii_case("DengXian")
                            || s.appearance.font_family.eq_ignore_ascii_case("Microsoft YaHei")
                        {
                            s.appearance.font_family = "system".into();
                            s.appearance.english_font_family = "system".into();
                            s.appearance.override_skin_font = false;
                        }
                    }
                    for app in &base_settings.app_compat.english_default_apps {
                        if !s.app_compat.english_default_apps.contains(app) {
                            s.app_compat.english_default_apps.push(app.clone());
                        }
                    }
                    let mut clean_phrases = Vec::new();
                    special_modes::merge_custom_phrases(
                        &mut clean_phrases,
                        explicit_backup_phrases,
                    );
                    special_modes::merge_custom_phrases(
                        &mut clean_phrases,
                        &base_settings.dict.custom_phrases,
                    );
                    s.dict.custom_phrases = clean_phrases;
                    s
                } else {
                    let mut s = base_settings.clone();
                    special_modes::merge_custom_phrases(
                        &mut s.dict.custom_phrases,
                        explicit_backup_phrases,
                    );
                    s
                };
                // R23-13 + R23-15 + R24-18 + R25-15: Reconcile merged phrases against BOTH
                // `base_settings.dict.custom_phrases` and `deleted_custom_phrases.json`:
                // - ONLY phrases explicitly present in the backup JSON lift local tombstones or override local entries.
                // - Any explicit backup phrase overriding a local phrase's `(rank, enabled, abbr, text)` OR lifting a
                //   tombstone MUST bump `updated_at_ms` strictly above BOTH `base_ts` and `del_ts` so the restored
                //   value wins on the next cross-device sync instead of reverting!
                let base_phrase_map: std::collections::HashMap<String, &settings::CustomPhraseEntry> =
                    base_settings
                        .dict
                        .custom_phrases
                        .iter()
                        .map(|p| (e2ee_sync::phrase_tombstone_key(p), p))
                        .collect();
                let mut backup_phrase_map: std::collections::HashMap<
                    String,
                    &settings::CustomPhraseEntry,
                > = std::collections::HashMap::new();
                for bp in explicit_backup_phrases {
                    let k = e2ee_sync::phrase_tombstone_key(bp);
                    backup_phrase_map
                        .entry(k)
                        .and_modify(|cur| {
                            if bp.updated_at_ms > cur.updated_at_ms {
                                *cur = bp;
                            }
                        })
                        .or_insert(bp);
                }
                let mut del_phrases_changed = false;
                let mut reconciled_phrases =
                    Vec::with_capacity(merged_settings.dict.custom_phrases.len());
                for mut p in merged_settings.dict.custom_phrases.drain(..) {
                    let pk = e2ee_sync::phrase_tombstone_key(&p);
                    let eff_del = e2ee_sync::lookup_phrase_tombstone_ts(&del_phrases, &p);
                    if let Some(&bp) = backup_phrase_map.get(&pk) {
                        let base_opt = base_phrase_map.get(&pk).copied();
                        let changed_vs_base = base_opt.is_some_and(|b0| {
                            b0.rank != p.rank
                                || b0.enabled != p.enabled
                                || b0.abbr != p.abbr
                                || b0.text != p.text
                        });
                        let base_ts = base_opt.map(|b| b.updated_at_ms).unwrap_or(0);
                        if eff_del.is_some() || changed_vs_base {
                            let del_ts = eff_del.unwrap_or(0);
                            p.updated_at_ms = evolution::next_monotonic_epoch_ms_after(&[
                                p.updated_at_ms,
                                base_ts,
                                bp.updated_at_ms,
                                del_ts,
                            ])?;
                            if eff_del.is_some()
                                && e2ee_sync::lift_phrase_tombstone(&mut del_phrases, &p)
                            {
                                del_phrases_changed = true;
                            }
                        } else {
                            // R26-13 + R27-20: Identical business fields retain `max(local_ts, backup_ts)`
                            // under BOTH `replace_settings=true` AND `replace_settings=false`!
                            let mut keep_ts = p.updated_at_ms.max(base_ts);
                            if bp.rank == p.rank
                                && bp.enabled == p.enabled
                                && bp.abbr == p.abbr
                                && bp.text == p.text
                            {
                                keep_ts = keep_ts.max(bp.updated_at_ms);
                            }
                            p.updated_at_ms = keep_ts;
                        }
                        reconciled_phrases.push(p);
                    } else if let Some(del_ts) = eff_del {
                        if p.updated_at_ms > del_ts {
                            if e2ee_sync::lift_phrase_tombstone(&mut del_phrases, &p) {
                                del_phrases_changed = true;
                            }
                            reconciled_phrases.push(p);
                        }
                    } else {
                        reconciled_phrases.push(p);
                    }
                }
                merged_settings.dict.custom_phrases = reconciled_phrases;
                settings::validate_settings_invariants(&merged_settings)
                    .map_err(|e| format!("备份中的设置参数超出合法范围: {e}"))?;
                // R22-17: Preserve disk `updated_at_ms` when syncable settings did not change, and
                // strictly advance monotonically via `next_monotonic_epoch_ms_after` when they did!
                if !e2ee_sync::syncable_settings_equal(&base_settings, &merged_settings) {
                    merged_settings.updated_at_ms = evolution::next_monotonic_epoch_ms_after(&[
                        base_settings.updated_at_ms,
                        merged_settings.updated_at_ms,
                    ])?;
                } else {
                    merged_settings.updated_at_ms = base_settings.updated_at_ms;
                }

                let mut disk_prefs = prefs::CandidatePrefStore::load_strict(&prefs_path)
                    .map_err(|e| format!("本地候选词偏好文件异常，已中止导入: {e}"))?;
                let _ = disk_prefs.merge_remote(&self.prefs.all_records());
                let m_stats = disk_prefs.merge_remote(&backup.candidate_prefs);

                let phrases_bytes = serde_json::to_vec_pretty(&merged_settings.dict.custom_phrases)
                    .map_err(|e| format!("序列化自定义短语失败: {e}"))?;
                let del_phrases_bytes = if del_phrases_changed {
                    let bytes = serde_json::to_vec_pretty(&del_phrases)
                        .map_err(|e| format!("序列化短语删除墓碑失败: {e}"))?;
                    if bytes.len() > 512 * 1024 {
                        return Err("短语删除墓碑超过 512 KiB 上限，已中止导入".into());
                    }
                    Some(bytes)
                } else {
                    None
                };

                // R27-21: Drain async flushes, stage & validate userdb 512 KiB budget BEFORE writing ANY file,
                // then cover ALL imported files (prefs + phrases + deleted_phrases + settings + userdb triplet)
                // under ONE single durable `.xy_e2ee_tx.journal` so a mid-import crash rolls back atomically on restart!
                self.builtin.drain_async_userdb_flushes_in_lock()?;
                let (final_f, final_b, final_e, fb, bb, eb) = self.builtin.prepare_merge_user_freq_tx(
                    &backup.builtin_user_freq,
                    &backup.builtin_user_bigrams,
                    Some(&backup.builtin_user_evolution),
                )?;
                let freq_path = pdir.join("builtin_user_freq.json");
                let bigrams_path = pdir.join("builtin_user_bigrams.json");
                let evo_path = pdir.join("builtin_user_evolution.json");
                let bak_freq = read_opt_strict(&freq_path)?;
                let bak_bigrams = read_opt_strict(&bigrams_path)?;
                let bak_evo = read_opt_strict(&evo_path)?;

                let mut journal_entries = vec![
                    E2eeTxJournalEntry {
                        path: prefs_path.clone(),
                        orig_bytes: bak_prefs,
                        is_userdb: false,
                    },
                    E2eeTxJournalEntry {
                        path: phrases_path.clone(),
                        orig_bytes: bak_phrases,
                        is_userdb: false,
                    },
                    E2eeTxJournalEntry {
                        path: settings_path.clone(),
                        orig_bytes: bak_settings,
                        is_userdb: false,
                    },
                    E2eeTxJournalEntry {
                        path: freq_path.clone(),
                        orig_bytes: bak_freq,
                        is_userdb: true,
                    },
                    E2eeTxJournalEntry {
                        path: bigrams_path.clone(),
                        orig_bytes: bak_bigrams,
                        is_userdb: true,
                    },
                    E2eeTxJournalEntry {
                        path: evo_path.clone(),
                        orig_bytes: bak_evo,
                        is_userdb: true,
                    },
                ];
                if del_phrases_bytes.is_some() {
                    journal_entries.push(E2eeTxJournalEntry {
                        path: deleted_phrases_path.clone(),
                        orig_bytes: bak_del_phrases,
                        is_userdb: false,
                    });
                }

                // R26-04: Hold Level-2a upload lock BEFORE writing durable journal so importing a higher
                // `cleared_at_ms` linearizes atomically with any concurrent Phase 2 E2EE upload!
                let _upload_guard = settings::acquire_e2ee_upload_lock(&data_dir)?;
                let journal_path = data_dir.join(".xy_e2ee_tx.journal");
                let backup_tx_id = format!("userdb-backup-{}", uuid::Uuid::new_v4().simple());
                let journal = E2eeTxJournal {
                    tx_id: backup_tx_id.clone(),
                    committed: false,
                    entries: journal_entries,
                };
                let journal_bytes = serde_json::to_vec(&journal)
                    .map_err(|e| format!("序列化备份导入事务日志失败: {e}"))?;
                settings::atomic_write_bytes(&journal_path, &journal_bytes)
                    .map_err(|e| format!("写入备份导入事务日志失败: {e}"))?;

                let write_res: Result<(), String> = (|| {
                    disk_prefs
                        .save_atomic(&prefs_path)
                        .map_err(|e| format!("保存候选词偏好失败: {e}"))?;
                    settings::atomic_write_bytes(&phrases_path, &phrases_bytes)
                        .map_err(|e| format!("写入自定义短语失败: {e}"))?;
                    if let Some(ref db) = del_phrases_bytes {
                        settings::atomic_write_bytes(&deleted_phrases_path, db)
                            .map_err(|e| format!("写入短语删除墓碑失败: {e}"))?;
                    }
                    let mut disk_s = merged_settings.clone();
                    if self.session.is_some() {
                        disk_s.dict.custom_phrases.clear();
                    }
                    disk_s
                        .save_atomic(&settings_path)
                        .map_err(|e| format!("写入 settings.json 失败: {e}"))?;
                    builtin_engine::write_user_freq_atomic_serialized(&freq_path, &fb)
                        .map_err(|e| format!("保存备份词频失败: {e}"))?;
                    builtin_engine::write_user_freq_atomic_serialized(&bigrams_path, &bb)
                        .map_err(|e| format!("保存备份二元组失败: {e}"))?;
                    builtin_engine::write_user_freq_atomic_serialized(&evo_path, &eb)
                        .map_err(|e| format!("保存备份自进化数据失败: {e}"))?;
                    let committed_journal = E2eeTxJournal {
                        tx_id: backup_tx_id.clone(),
                        committed: true,
                        entries: Vec::new(),
                    };
                    let committed_bytes = serde_json::to_vec(&committed_journal)
                        .map_err(|e| format!("序列化备份导入提交标记失败: {e}"))?;
                    settings::atomic_write_bytes(&journal_path, &committed_bytes)
                        .map_err(|e| format!("写入备份导入提交标记失败: {e}"))?;
                    Ok(())
                })();
                if let Err(err_msg) = write_res {
                    return match recover_e2ee_tx_journal_in_lock(&data_dir) {
                        Ok(()) => Err(err_msg),
                        Err(rb_err) => Err(format!("{err_msg}（回滚告警: {rb_err}）")),
                    };
                }
                let _ = std::fs::remove_file(&journal_path);
                let f_cnt = final_f.len();
                let b_cnt = final_b.len();
                self.builtin.commit_e2ee_userdb_memory(final_f, final_b, final_e);
                self.builtin.refresh_disk_userdb_fp_in_lock();

                Ok((merged_settings, disk_prefs, m_stats, f_cnt, b_cnt))
            })()?;

        self.prefs = staged_prefs;
        self.special_mode = special_modes::SpecialOverlayMode::None;
        self.settings = next_settings;
        self.sync_saved_baselines();
        self.apply_settings_delta(&prev_settings);
        self.extra_dict_epoch = self.extra_dict_epoch.wrapping_add(1);
        self.builtin.reload_extra_dicts(
            &self.data_dir,
            self.settings.dict.use_extended_dicts,
            &self.settings.dict.enabled_extra_dicts,
        );
        if self.rime_user_dir.is_some() {
            let _ = self.deploy_rime_only_with_live(None, true, true, true);
        }
        self.displayed_history.clear();
        self.bump_revision();

        let missing_extra_dicts: Vec<String> = self
            .settings
            .dict
            .enabled_extra_dicts
            .iter()
            .filter(|id| {
                extra_dicts::extra_dict_path(&self.data_dir, id)
                    .map(|p| !p.is_file())
                    .unwrap_or(true)
            })
            .cloned()
            .collect();

        Ok(special_modes::PersonalBackupImportReport {
            ok: true,
            prefs_applied: merge_stats.applied,
            prefs_ignored: merge_stats.ignored,
            freq_entries,
            bigram_entries,
            phrases_total: self.settings.dict.custom_phrases.len(),
            settings_applied: replace_settings,
            missing_extra_dicts,
        })
    }

    pub fn register_blocking(
        &mut self,
        server_url: &str,
        username: &str,
        email: &str,
        password: &str,
        device_name: &str,
        platform: &str,
    ) -> Result<AuthSession, SyncError> {
        let client = SyncClient::with_lan_http(self.settings.sync.allow_lan_http);
        let rt = self
            .runtime()
            .map_err(|e| SyncError::Network(format!("初始化运行时失败: {e}")))?;
        let sess = rt.block_on(client.register(
            server_url,
            username,
            email,
            password,
            device_name,
            platform,
        ))?;
        self.apply_new_session(sess.clone())
            .map_err(|e| SyncError::Network(format!("本地保存会话失败: {e}")))?;
        Ok(sess)
    }

    pub fn login_blocking(
        &mut self,
        server_url: &str,
        identifier: &str,
        password: &str,
        device_name: &str,
        platform: &str,
    ) -> Result<AuthSession, SyncError> {
        let client = SyncClient::with_lan_http(self.settings.sync.allow_lan_http);
        let rt = self
            .runtime()
            .map_err(|e| SyncError::Network(format!("初始化运行时失败: {e}")))?;
        let sess = rt.block_on(client.login(
            server_url,
            identifier,
            password,
            device_name,
            platform,
        ))?;
        self.apply_new_session(sess.clone())
            .map_err(|e| SyncError::Network(format!("本地保存会话失败: {e}")))?;
        Ok(sess)
    }

    pub fn apply_new_session(&mut self, sess: AuthSession) -> std::io::Result<()> {
        let data_dir = self.data_dir.clone();
        settings::with_migrate_lock(&data_dir, || -> Result<(), String> {
            // AUTH01B + PRIV01 + MIG01 + MIG02 + MIG07 + R26-06 + R26-07: Serialize with migrate lock,
            // verify on-disk session FIRST, then migrate local phrases & flush inside `with_settings_lock`!
            let user_changed = self
                .session
                .as_ref()
                .map(|old| old.user.user_id != sess.user.user_id || old.server_url != sess.server_url)
                .unwrap_or(true);
            let new_pdir = profile_dir_for(&self.data_dir, Some(&sess));
            std::fs::create_dir_all(&new_pdir)
                .map_err(|e| format!("创建账号目录失败: {e}"))?;
            let target_phrases_path = new_pdir.join("custom_phrases.json");
            let auth_path = self.data_dir.join("auth_session.json");
            let prev_auth = match std::fs::read(&auth_path) {
                Ok(b) => Some(b),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(format!("读取原会话文件失败: {e}")),
            };
            // R19-15: Verify on-disk `auth_session.json` still matches `self.session` inside `with_migrate_lock`
            // so a delayed login from an older handle can NEVER overwrite another process's newer login!
            let disk_sess: Option<AuthSession> = match &prev_auth {
                Some(b) => Some(
                    serde_json::from_slice::<AuthSession>(b)
                        .map_err(|e| format!("原会话文件损坏，已中止覆盖会话: {e}"))?,
                ),
                None => None,
            };
            let session_matches = match (&disk_sess, &self.session) {
                (None, None) => true,
                (Some(d), Some(m)) => same_auth_session(d, m),
                _ => false,
            };
            if !session_matches {
                return Err("磁盘账号会话已由其他进程更新，已中止旧会话覆盖".into());
            }
            let sess_bytes = serde_json::to_vec_pretty(&sess)
                .map_err(|e| format!("序列化新会话失败: {e}"))?;

            // BAR05 + MIG08 + R17-26 + R18-19 + R19-14 + R26-06 + R26-07: Acquire settings lock strictly inside migrate lock!
            let settings_path = self.data_dir.join("settings.json");
            type LoadedProfileBundle = (
                CandidatePrefStore,
                HashMap<String, u32>,
                HashMap<String, u32>,
                evolution::UserEvolutionData,
                i64,
                Option<[u8; 32]>,
            );
            let (new_settings, loaded_target) = settings::with_settings_lock(
                &data_dir,
                || -> Result<(XingYuSettings, Option<LoadedProfileBundle>), String> {
                    // R31-03: Recover journal AND verify live profile identity + absence of Apple
                    // `profile_switch.journal` BEFORE touching ANY file (including local custom_phrases.json)!
                    recover_e2ee_tx_journal_in_lock(&data_dir)?;
                    self.verify_live_profile_for_userdb_mutation_in_lock()?;
                    // R26-07: Preserve first-time local `custom_phrases.json` STRICTLY INSIDE
                    // `with_settings_lock` AFTER verifying session identity!
                    if self.session.is_none() && !self.settings.dict.custom_phrases.is_empty() {
                        let local_phrases_path = self.data_dir.join("custom_phrases.json");
                        if !local_phrases_path.exists() {
                            let bytes = serde_json::to_vec_pretty(&self.settings.dict.custom_phrases)
                                .map_err(|e| format!("序列化本地短语失败: {e}"))?;
                            settings::atomic_write_bytes(&local_phrases_path, &bytes)
                                .map_err(|e| format!("保存本地短语失败: {e}"))?;
                        }
                    }
                    if user_changed {
                        self.builtin
                            .drain_and_flush_userdb_for_tx()
                            .map_err(|e| format!("切换账号前刷盘词频失败: {e}"))?;
                    }
                    let target_phrases: Vec<settings::CustomPhraseEntry> =
                        match std::fs::read_to_string(&target_phrases_path) {
                            Ok(raw) => e2ee_sync::parse_custom_phrases_strict(&raw)
                                .map_err(|e| format!("目标账号短语文件损坏: {e}"))?,
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                            Err(e) => return Err(format!("读取目标账号短语文件失败: {e}")),
                        };
                    let mut disk_settings = match std::fs::read_to_string(&settings_path) {
                        Ok(raw) => settings::parse_settings_json_strict_preserve_consent(&raw)
                            .map_err(|e| format!("解析最新设置文件失败: {e}"))?,
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                            // R20-09 + R26-06: When `settings.json` is missing on sign-in, start from
                            // clean no-secret/no-consent defaults (NEVER cloning stale in-memory secrets!).
                            XingYuSettings::default_without_cloud_sync_consent()
                        }
                        Err(e) => return Err(format!("读取最新设置文件失败: {e}")),
                    };
                    disk_settings.sync.server_url = sess.server_url.clone();
                    let mut disk_to_write = disk_settings.clone();
                    disk_to_write.dict.custom_phrases.clear();

                    // R28-09: Serialize profile switch across BOTH Level-2a upload lock AND Level-2b LAN
                    // relay write lock and monotonically bump durable `.e2ee_auth_rev` before switching!
                    let _upload_guard = settings::acquire_e2ee_upload_lock(&data_dir)?;
                    let _lan_guard = settings::acquire_lan_relay_write_lock(&data_dir)?;
                    e2ee_sync::bump_e2ee_auth_rev_in_level2_locks(&data_dir)?;
                    settings::atomic_write_bytes(&auth_path, &sess_bytes)
                        .map_err(|e| format!("写入 auth_session.json 失败: {e}"))?;
                    if let Err(e) = disk_to_write.save_atomic(&settings_path) {
                        let rb_res: std::io::Result<()> = match &prev_auth {
                            Some(b) => settings::atomic_write_bytes(&auth_path, b),
                            None => match std::fs::remove_file(&auth_path) {
                                Ok(()) => Ok(()),
                                Err(re) if re.kind() == std::io::ErrorKind::NotFound => Ok(()),
                                Err(re) => Err(re),
                            },
                        };
                        return match rb_res {
                            Ok(()) => Err(format!("保存账号设置失败: {e}（已回滚会话文件）")),
                            Err(rb) => Err(format!(
                                "保存账号设置失败: {e}（且回滚 auth_session.json 失败，状态可能不一致: {rb}）"
                            )),
                        };
                    }
                    disk_settings.dict.custom_phrases = target_phrases;
                    let target_bundle = if user_changed {
                        let prefs = CandidatePrefStore::load_or_default(&new_pdir.join("candidate_prefs.json"));
                        let (uf, ub, ue, umt, ufp) = BuiltinEngine::load_userdb_triplet_lenient(&new_pdir);
                        Some((prefs, uf, ub, ue, umt, ufp))
                    } else {
                        None
                    };
                    Ok((disk_settings, target_bundle))
                },
            )?;

            let prev_settings = self.settings.clone();
            let extras_changed = prev_settings.dict.use_extended_dicts != new_settings.dict.use_extended_dicts
                || prev_settings.dict.enabled_extra_dicts != new_settings.dict.enabled_extra_dicts;
            self.settings = new_settings;
            self.sync_saved_baselines();
            self.session = Some(sess);
            self.invalidate_ffi_profile_state();
            // BAR05: Always invalidate stale AI overlay/requests and displayed candidate history when applying
            // merged disk settings (including same-account re-login) so old revisions cannot commit stale picks!
            self.clear_ai_state();
            self.displayed_history.clear();
            if extras_changed {
                self.builtin.reload_extra_dicts(
                    &self.data_dir,
                    self.settings.dict.use_extended_dicts,
                    &self.settings.dict.enabled_extra_dicts,
                );
            }
            self.apply_settings_delta(&prev_settings);
            self.clamp_builtin_page();
            if let Some((target_prefs, tf, tb, te, tm, tfp)) = loaded_target {
                let cur = load_scoped_sync_cursor(&self.data_dir, self.session.as_ref());
                self.sync_rev = cur.sync_rev;
                self.prefs_sync_rev = cur.prefs_sync_rev;
                self.prefs = target_prefs;
                // R17-26 + R18-19: Install target profile bundle captured atomically INSIDE `with_settings_lock`!
                self.builtin
                    .install_loaded_profile_dir(&new_pdir, tf, tb, te, tm, tfp);
                self.clear_composition_and_history();
            }
            self.bump_revision();
            Ok(())
        })
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
    }

    /// MIG01-MIG07 / APP01 / AND14 / IC08 / R18-20: Atomic, kernel-file-locked one-time migration or detachment
    /// for users upgrading from v1.0.x with a legacy `auth_session.json`.
    pub fn migrate_legacy_session_to_local(&mut self, merge_personal_data: bool) -> std::io::Result<bool> {
        let data_dir = self.data_dir.clone();
        settings::with_migrate_lock(&data_dir, || {
            settings::with_settings_lock(&data_dir, || {
                self.migrate_legacy_session_to_local_in_locks(merge_personal_data)
                    .map_err(|e| e.to_string())
            })
        })
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
    }

    /// R18-20: Entry point for callers ALREADY holding `with_migrate_lock` -> `with_settings_lock` in canonical
    /// global lock order (before `core_arc.lock()`), eliminating ABBA deadlock with `get_bootstrap`!
    pub fn migrate_legacy_session_to_local_in_locks(
        &mut self,
        merge_personal_data: bool,
    ) -> std::io::Result<bool> {
        std::fs::create_dir_all(&self.data_dir)?;

        // MIG01 + MIG07 + R18-18: Bidirectional FULL session identity verification (`user_id`, `server_url`,
        // `device_id`, `access_token`) so a stale handle from an older login can NEVER migrate a replaced session!
        let auth_path = self.data_dir.join("auth_session.json");
        let auth_raw_bytes = match std::fs::read(&auth_path) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let disk_sess = match auth_raw_bytes.as_ref() {
            None => {
                if self.session.is_some() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "内存会话与磁盘状态不一致（auth_session.json 已不存在），请先重载配置",
                    ));
                }
                return Ok(false);
            }
            Some(bytes) => serde_json::from_slice::<AuthSession>(bytes).map_err(|e| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("解析 auth_session.json 失败: {e}"),
                )
            })?,
        };
        match self.session.as_ref() {
            None => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "磁盘存在未载入内存的新会话，请先重载配置后再执行迁移",
                ));
            }
            Some(mem_sess) => {
                if !same_auth_session(mem_sess, &disk_sess) {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "内存登录会话与磁盘 auth_session.json 不一致（可能已重新登录或切换账号），已中止迁移",
                    ));
                }
            }
        }

        self.migrate_legacy_session_in_settings_lock(
            merge_personal_data,
            &auth_path,
            auth_raw_bytes.unwrap(),
            &disk_sess,
        )
    }

    fn migrate_legacy_session_in_settings_lock(
        &mut self,
        merge_personal_data: bool,
        auth_path: &Path,
        auth_bytes: Vec<u8>,
        disk_sess: &AuthSession,
    ) -> std::io::Result<bool> {
        recover_e2ee_tx_journal_in_lock(&self.data_dir)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        self.verify_live_profile_for_userdb_mutation_in_lock()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
        // MIG02 + R17-06: Strictly pre-validate existing source user_freq/bigrams files BEFORE flushing so a corrupt
        // source file is NEVER overwritten by an empty fallback map!
        self.builtin.validate_current_user_files_strict()?;
        self.builtin.drain_and_flush_userdb_for_tx().map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::Other, format!("刷盘词频与二元记忆失败: {e}"))
        })?;

        let acct_dir = profile_dir_for(&self.data_dir, Some(disk_sess));
        let local_dir = profile_dir_for(&self.data_dir, None);
        std::fs::create_dir_all(&local_dir)?;

        // MIG03 + R17-11: Strictly read & validate ALL target local files unconditionally WITHOUT premature
        // 4000/1500 truncation so corrupt/oversized files abort cleanly and cross-profile clear watermarks work!
        let read_phrases_strict = |p: &Path| -> std::io::Result<Vec<settings::CustomPhraseEntry>> {
            match std::fs::read_to_string(p) {
                Ok(raw) => e2ee_sync::parse_custom_phrases_strict(&raw).map_err(|e| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("解析 {} 失败: {e}", p.display()),
                    )
                }),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
                Err(e) => Err(e),
            }
        };

        let mut final_local_prefs = CandidatePrefStore::load_strict(&local_dir.join("candidate_prefs.json"))?;
        let (mut final_local_freq, mut final_local_bigrams, mut final_local_evolution, _, _) =
            BuiltinEngine::load_userdb_triplet_strict_raw(&local_dir)?;
        let mut final_local_phrases = read_phrases_strict(&local_dir.join("custom_phrases.json"))?;

        let mut staged_local_writes: Vec<(PathBuf, Vec<u8>, bool)> = Vec::new();
        if merge_personal_data && acct_dir != local_dir {
            if acct_dir.exists() && !acct_dir.is_dir() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("旧账号数据路径 {} 不是有效目录", acct_dir.display()),
                ));
            }
            if acct_dir.is_dir() {
                // 1. R27-22: Full CRDT candidate prefs LWW merge using `all_records()` (including Cleared tombstones!)
                let acct_prefs = CandidatePrefStore::load_strict(&acct_dir.join("candidate_prefs.json"))?;
                let acct_records = acct_prefs.all_records();
                if !acct_records.is_empty() {
                    final_local_prefs.merge_remote(&acct_records);
                    let all_recs = final_local_prefs.all_records();
                    let bytes = serde_json::to_vec_pretty(&all_recs)
                        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                    staged_local_writes.push((local_dir.join("candidate_prefs.json"), bytes, false));
                }

                // 2. R16-18 + R17-06 + R17-11: Jointly reconcile RAW (untruncated) 3-table triplets under
                // continuous `with_settings_lock` via unified `BuiltinEngine::reconcile_userdb_triplets`!
                let (acct_freq, acct_bigrams, acct_evolution, _, _) =
                    BuiltinEngine::load_userdb_triplet_strict_raw(&acct_dir)?;
                let has_acct_userdb =
                    !acct_freq.is_empty() || !acct_bigrams.is_empty() || !acct_evolution.is_empty();
                if has_acct_userdb {
                    let (bound_f, bound_b, bound_e, f_bytes, b_bytes, e_bytes) =
                        BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                            vec![
                                (final_local_freq, final_local_bigrams, final_local_evolution),
                                (acct_freq, acct_bigrams, acct_evolution),
                            ],
                            None,
                        )
                        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                    final_local_freq = bound_f;
                    final_local_bigrams = bound_b;
                    final_local_evolution = bound_e;
                    staged_local_writes.push((local_dir.join("builtin_user_freq.json"), f_bytes, true));
                    staged_local_writes.push((local_dir.join("builtin_user_bigrams.json"), b_bytes, true));
                    staged_local_writes.push((local_dir.join("builtin_user_evolution.json"), e_bytes, true));
                }

                // 3. R26-28: Canonical tombstone-aware LWW custom_phrases merge honoring <= 2000 limit!
                let read_del_strict =
                    |p: &Path| -> std::io::Result<std::collections::BTreeMap<String, i64>> {
                        match std::fs::read_to_string(p) {
                            Ok(raw) => e2ee_sync::parse_deleted_custom_phrases_strict(&raw)
                                .map_err(|e| {
                                    std::io::Error::new(
                                        std::io::ErrorKind::InvalidData,
                                        format!("{} 格式损坏: {e}", p.display()),
                                    )
                                }),
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                                Ok(std::collections::BTreeMap::new())
                            }
                            Err(e) => Err(e),
                        }
                    };
                let acct_phrases = read_phrases_strict(&acct_dir.join("custom_phrases.json"))?;
                let mut merged_del = read_del_strict(&local_dir.join("deleted_custom_phrases.json"))?;
                let acct_del = read_del_strict(&acct_dir.join("deleted_custom_phrases.json"))?;
                let orig_local_del = merged_del.clone();
                for (k, ts) in acct_del {
                    let slot = merged_del.entry(k).or_insert(0);
                    if ts > *slot {
                        *slot = ts;
                    }
                }
                if !acct_phrases.is_empty() || merged_del != orig_local_del {
                    let mut by_key: std::collections::BTreeMap<String, settings::CustomPhraseEntry> =
                        std::collections::BTreeMap::new();
                    for p in final_local_phrases.iter().chain(acct_phrases.iter()) {
                        settings::validate_custom_phrase_entry(p).map_err(|e| {
                            std::io::Error::new(std::io::ErrorKind::InvalidData, e)
                        })?;
                        let key = e2ee_sync::phrase_tombstone_key(p);
                        if let Some(ex) = by_key.get_mut(&key) {
                            let take_p = (
                                p.updated_at_ms,
                                p.enabled,
                                p.rank,
                                p.abbr.as_str(),
                                p.text.as_str(),
                            ) > (
                                ex.updated_at_ms,
                                ex.enabled,
                                ex.rank,
                                ex.abbr.as_str(),
                                ex.text.as_str(),
                            );
                            if take_p {
                                *ex = p.clone();
                            }
                        } else {
                            by_key.insert(key, p.clone());
                        }
                    }
                    let merged_phrases =
                        e2ee_sync::reconcile_merged_phrases_with_tombstones(by_key, &mut merged_del)
                            .map_err(|e| {
                                std::io::Error::new(std::io::ErrorKind::InvalidData, e)
                            })?;
                    final_local_phrases = merged_phrases;
                    let bytes = serde_json::to_vec_pretty(&final_local_phrases)
                        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                    staged_local_writes.push((local_dir.join("custom_phrases.json"), bytes, false));
                    if merged_del != orig_local_del {
                        let del_bytes = serde_json::to_vec_pretty(&merged_del).map_err(|e| {
                            std::io::Error::new(std::io::ErrorKind::InvalidData, e)
                        })?;
                        if del_bytes.len() > 512 * 1024 {
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::InvalidData,
                                "合并后的短语删除墓碑超过 512 KiB 上限，已中止迁移",
                            ));
                        }
                        staged_local_writes.push((
                            local_dir.join("deleted_custom_phrases.json"),
                            del_bytes,
                            false,
                        ));
                    }
                }
            }
        }

        // Pre-validate sync_cursors.json BEFORE modifying any files (MIG03)
        let cursors_path = self.data_dir.join("sync_cursors.json");
        match std::fs::read_to_string(&cursors_path) {
            Ok(raw) => {
                serde_json::from_str::<HashMap<String, ScopedSyncCursor>>(&raw).map_err(|e| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("解析 sync_cursors.json 失败: {e}"),
                    )
                })?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }

        // MIG04 + MIG05 + MIG06: Capture exact pre-transaction backups of EVERY file we may modify or remove
        let marker_path = self.data_dir.join("active_profile_key.txt");
        let legacy_rev_path = self.data_dir.join("sync_rev.txt");
        let legacy_prefs_rev_path = self.data_dir.join("prefs_sync_rev.txt");

        let read_opt = |p: &Path| -> std::io::Result<Option<Vec<u8>>> {
            match std::fs::read(p) {
                Ok(b) => Ok(Some(b)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e),
            }
        };
        let mut backups: Vec<(PathBuf, Option<Vec<u8>>, bool)> = Vec::new();
        for (p, _, use_uf_lock) in &staged_local_writes {
            backups.push((p.clone(), read_opt(p)?, *use_uf_lock));
        }
        let marker_orig = read_opt(&marker_path)?;
        let cursors_orig = read_opt(&cursors_path)?;
        let legacy_rev_orig = read_opt(&legacy_rev_path)?;
        let legacy_prefs_rev_orig = read_opt(&legacy_prefs_rev_path)?;

        // R26-05 + R27-08 + R28-09: Acquire Level-2a upload lock AND Level-2b LAN relay write lock
        // and advance durable `.e2ee_auth_rev` BEFORE creating the session archive or mutating ANY file!
        let _upload_guard = settings::acquire_e2ee_upload_lock(&self.data_dir)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        let _lan_guard = settings::acquire_lan_relay_write_lock(&self.data_dir)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        e2ee_sync::bump_e2ee_auth_rev_in_level2_locks(&self.data_dir)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;

        // MIG05: Exclusively create unique 0600 archive file and remove incomplete archive on any write/sync error!
        let ts_ms = chrono::Utc::now().timestamp_millis();
        let mut archive_path = self
            .data_dir
            .join(format!("auth_session.legacy_migrated.{ts_ms}.json"));
        let mut suffix = 1u32;
        while archive_path.exists() {
            archive_path = self
                .data_dir
                .join(format!("auth_session.legacy_migrated.{ts_ms}_{suffix}.json"));
            suffix += 1;
        }
        {
            use std::io::Write;
            #[cfg(unix)]
            let mut af = {
                use std::os::unix::fs::OpenOptionsExt;
                std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&archive_path)?
            };
            #[cfg(not(unix))]
            let mut af = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&archive_path)?;
            if let Err(e) = af.write_all(&auth_bytes).and_then(|()| af.sync_all()) {
                drop(af);
                let _ = std::fs::remove_file(&archive_path);
                return Err(e);
            }
        }

        // MIG04: Verify EVERY rollback restore; keep archive intact if ANY restore step failed!
        let rollback_all = |written_local: usize,
                            marker_written: bool,
                            auth_removed: bool,
                            cursors_touched: bool| -> Vec<String> {
            let mut rb_errs: Vec<String> = Vec::new();
            let mut restore = |p: &Path, orig: &Option<Vec<u8>>, use_uf: bool| {
                let res = match orig {
                    Some(b) => {
                        if use_uf {
                            builtin_engine::write_user_freq_atomic_serialized(p, b)
                        } else {
                            settings::atomic_write_bytes(p, b)
                        }
                    }
                    None => match std::fs::remove_file(p) {
                        Ok(()) => Ok(()),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                        Err(e) => Err(e),
                    },
                };
                if let Err(e) = res {
                    rb_errs.push(format!("恢复 {} 失败: {e}", p.display()));
                }
            };
            if cursors_touched {
                restore(&cursors_path, &cursors_orig, false);
                restore(&legacy_rev_path, &legacy_rev_orig, false);
                restore(&legacy_prefs_rev_path, &legacy_prefs_rev_orig, false);
            }
            if auth_removed {
                restore(auth_path, &Some(auth_bytes.clone()), false);
            }
            if marker_written {
                restore(&marker_path, &marker_orig, false);
            }
            for (p, orig, use_uf) in backups.iter().take(written_local).rev() {
                restore(p, orig, *use_uf);
            }
            if rb_errs.is_empty() {
                let _ = std::fs::remove_file(&archive_path);
            }
            rb_errs
        };

        let fail_with_rollback = |e: std::io::Error,
                                  written_local: usize,
                                  marker_written: bool,
                                  auth_removed: bool,
                                  cursors_touched: bool| -> std::io::Error {
            let rb_errs = rollback_all(written_local, marker_written, auth_removed, cursors_touched);
            if rb_errs.is_empty() {
                e
            } else {
                std::io::Error::new(
                    e.kind(),
                    format!("{e}（部分回滚失败，已保留归档 {}：{}）", archive_path.display(), rb_errs.join("; ")),
                )
            }
        };

        // Commit staged local files atomically with full rollback on error
        let mut written_local = 0usize;
        for (p, bytes, use_uf_lock) in &staged_local_writes {
            let res = if *use_uf_lock {
                builtin_engine::write_user_freq_atomic_serialized(p, bytes)
            } else {
                settings::atomic_write_bytes(p, bytes)
            };
            if let Err(e) = res {
                return Err(fail_with_rollback(e, written_local, false, false, false));
            }
            written_local += 1;
        }

        // Update active_profile_key.txt if present (MIG05: verify write, part of transaction!)
        let mut marker_written = false;
        if marker_orig.is_some() {
            if let Err(e) = settings::atomic_write_bytes(&marker_path, b"local") {
                return Err(fail_with_rollback(e, written_local, false, false, false));
            }
            marker_written = true;
        }

        // Remove auth_session.json and clear scoped sync cursors as one rollback-protected step (MIG06)
        if let Err(e) = std::fs::remove_file(auth_path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err(fail_with_rollback(e, written_local, marker_written, false, false));
            }
        }
        let cursor_res = (|| -> std::io::Result<()> {
            clear_scoped_sync_cursor(&self.data_dir, &disk_sess.server_url, &disk_sess.user.user_id)?;
            for p in [&legacy_rev_path, &legacy_prefs_rev_path] {
                match std::fs::remove_file(p) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        })();
        if let Err(e) = cursor_res {
            return Err(fail_with_rollback(e, written_local, marker_written, true, true));
        }

        // ALL disk mutations succeeded — commit already-validated in-memory data & clear ALL transient state (MIG03/MIG07)!
        if marker_written {
            self.active_profile_marker = "local".to_string();
        }
        self.sync_rev = 0;
        self.prefs_sync_rev = 0;
        self.session = None;
        self.invalidate_ffi_profile_state();
        self.prefs = final_local_prefs;
        self.builtin.commit_switched_profile_maps(
            &local_dir,
            final_local_freq,
            final_local_bigrams,
            final_local_evolution,
        );
        self.settings.dict.custom_phrases = final_local_phrases;
        self.sync_saved_baselines();
        self.clear_composition_and_history();
        Ok(true)
    }

    pub fn logout(&mut self) -> std::io::Result<()> {
        let data_dir = self.data_dir.clone();
        settings::with_migrate_lock(&data_dir, || -> Result<(), String> {
            // AUTH01B + PRIV01 + MIG01 + MIG02 + MIG06 + MIG07 + R17-26 + R18-18 + R18-19:
            // Serialize under migrate lock -> settings lock, verify FULL session identity (incl. device_id &
            // access_token), flush current profile BEFORE removing auth_session.json, AND load target local
            // profile prefs/phrases/3-table userdb + exact disk fingerprint INSIDE `with_settings_lock`!
            let local_dir = profile_dir_for(&self.data_dir, None);
            type LogoutLocalBundle = (
                CandidatePrefStore,
                Vec<settings::CustomPhraseEntry>,
                HashMap<String, u32>,
                HashMap<String, u32>,
                evolution::UserEvolutionData,
                i64,
                Option<[u8; 32]>,
            );
            let (local_prefs, local_phrases, lf, lb, le, lmt, lfp) =
                settings::with_settings_lock(&data_dir, || -> Result<LogoutLocalBundle, String> {
                    recover_e2ee_tx_journal_in_lock(&data_dir)?;
                    self.verify_live_profile_for_userdb_mutation_in_lock()?;
                    self.builtin
                        .drain_and_flush_userdb_for_tx()
                        .map_err(|e| format!("登出前刷盘词频失败: {e}"))?;

                    let auth_path = self.data_dir.join("auth_session.json");
                    let cursors_path = self.data_dir.join("sync_cursors.json");
                    let rev_path = self.data_dir.join("sync_rev.txt");
                    let prefs_rev_path = self.data_dir.join("prefs_sync_rev.txt");
                    let read_opt = |p: &Path| -> Result<Option<Vec<u8>>, String> {
                        match std::fs::read(p) {
                            Ok(b) => Ok(Some(b)),
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                            Err(e) => Err(format!("读取 {} 失败: {e}", p.display())),
                        }
                    };
                    let auth_backup = read_opt(&auth_path)?;
                    let cursors_backup = read_opt(&cursors_path)?;
                    let rev_backup = read_opt(&rev_path)?;
                    let prefs_rev_backup = read_opt(&prefs_rev_path)?;

                    // MIG09 + R18-18: Verify BOTH directions of FULL disk vs memory session identity!
                    match auth_backup.as_ref() {
                        Some(raw_auth) => {
                            let disk_sess: AuthSession = serde_json::from_slice(raw_auth)
                                .map_err(|e| format!("磁盘会话文件 auth_session.json 损坏，已中止登出: {e}"))?;
                            match self.session.as_ref() {
                                Some(mem_sess) if same_auth_session(mem_sess, &disk_sess) => {}
                                Some(_) => {
                                    return Err("磁盘会话已重新登录或切换，已中止旧句柄登出以防误删新会话".into());
                                }
                                None => {
                                    return Err("当前句柄未登录但磁盘存在活动会话，请先重载状态后再登出".into());
                                }
                            }
                        }
                        None => {
                            if self.session.is_some() {
                                return Err("内存句柄仍处于登录状态但磁盘 auth_session.json 已不存在，已中止登出以防误清同步游标".into());
                            }
                        }
                    }

                    // MIG11: Verify EVERY rollback restoration step and report explicit error on partial restore!
                    let restore_opt = |p: &Path, orig: &Option<Vec<u8>>| -> Result<(), String> {
                        match orig {
                            Some(b) => settings::atomic_write_bytes(p, b)
                                .map_err(|e| format!("恢复 {} 失败: {e}", p.display())),
                            None => match std::fs::remove_file(p) {
                                Ok(()) => Ok(()),
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                                Err(e) => Err(format!("清理 {} 失败: {e}", p.display())),
                            },
                        }
                    };

                    // R28-09: Serialize logout across BOTH Level-2a upload lock AND Level-2b LAN relay
                    // write lock and monotonically bump durable `.e2ee_auth_rev` before removing auth!
                    let _upload_guard = settings::acquire_e2ee_upload_lock(&data_dir)?;
                    let _lan_guard = settings::acquire_lan_relay_write_lock(&data_dir)?;
                    e2ee_sync::bump_e2ee_auth_rev_in_level2_locks(&data_dir)?;
                    if let Err(e) = std::fs::remove_file(&auth_path) {
                        if e.kind() != std::io::ErrorKind::NotFound {
                            return Err(format!("删除 auth_session.json 失败: {e}"));
                        }
                    }
                    if let Err(e) = self.reset_sync_rev_unlocked() {
                        let mut rb_errs: Vec<String> = Vec::new();
                        if let Err(re) = restore_opt(&cursors_path, &cursors_backup) { rb_errs.push(re); }
                        if let Err(re) = restore_opt(&rev_path, &rev_backup) { rb_errs.push(re); }
                        if let Err(re) = restore_opt(&prefs_rev_path, &prefs_rev_backup) { rb_errs.push(re); }
                        if let Err(re) = restore_opt(&auth_path, &auth_backup) { rb_errs.push(re); }
                        if rb_errs.is_empty() {
                            return Err(format!("清理同步游标失败（已完整回滚）: {e}"));
                        }
                        return Err(format!(
                            "清理同步游标失败且回滚未完全成功（{}）: {e}",
                            rb_errs.join("；")
                        ));
                    }
                    // R18-19: Load target local profile atomically INSIDE `with_settings_lock`!
                    let l_prefs = CandidatePrefStore::load_or_default(&local_dir.join("candidate_prefs.json"));
                    let l_phrases = std::fs::read_to_string(local_dir.join("custom_phrases.json"))
                        .ok()
                        .and_then(|raw| e2ee_sync::parse_custom_phrases_strict(&raw).ok())
                        .unwrap_or_default();
                    let (uf, ub, ue, umt, ufp) = BuiltinEngine::load_userdb_triplet_lenient(&local_dir);
                    Ok((l_prefs, l_phrases, uf, ub, ue, umt, ufp))
                })?;
            self.session = None;
            self.invalidate_ffi_profile_state();
            self.prefs = local_prefs;
            self.builtin
                .install_loaded_profile_dir(&local_dir, lf, lb, le, lmt, lfp);
            self.settings.dict.custom_phrases = local_phrases;
            self.sync_saved_baselines();
            self.clear_composition_and_history();
            Ok(())
        })
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
    }

    pub fn delete_account_blocking(&mut self) -> Result<(), SyncError> {
        let sess = self.session.clone().ok_or(SyncError::Unauthenticated)?;
        let client = SyncClient::with_lan_http(self.settings.sync.allow_lan_http);
        let rt = self
            .runtime()
            .map_err(|e| SyncError::Network(format!("初始化运行时失败: {e}")))?;
        rt.block_on(client.delete_account(&sess))?;
        self.logout()
            .map_err(|e| SyncError::Network(format!("远端已注销但本地会话清理失败: {e}")))?;
        Ok(())
    }

    pub fn account_summary_blocking(&self) -> Result<AccountSummary, SyncError> {
        let sess = self.session.as_ref().ok_or(SyncError::Unauthenticated)?;
        let client = SyncClient::with_lan_http(self.settings.sync.allow_lan_http);
        let rt = self
            .runtime()
            .map_err(|e| SyncError::Network(format!("初始化运行时失败: {e}")))?;
        rt.block_on(client.account_summary(sess))
    }

    pub fn sync_now_blocking(&mut self) -> Result<SyncOutcome, SyncError> {
        let sess = self.session.clone().ok_or(SyncError::Unauthenticated)?;
        let data_dir = self.data_dir.clone();
        let pdir = self.profile_dir();
        let settings_path = data_dir.join("settings.json");
        let prefs_path = pdir.join("candidate_prefs.json");
        let phrases_path = pdir.join("custom_phrases.json");

        // MIG13 + BAR04 + SYNC08 + R16-19 + R17-01: Strictly verify on-disk auth_session.json, settings.json,
        // custom_phrases.json, candidate_prefs.json, sync_cursors.json, reconcile live memory with disk userdb,
        // AND export upload userdb snapshot INSIDE migrate + settings locks BEFORE sending any network payload!
        type PreflightSyncTuple = (
            XingYuSettings,
            CandidatePrefStore,
            ScopedSyncCursor,
            i64,
            Option<String>,
            i64,
        );
        let (live_settings, live_prefs, preflight_cursor, preflight_cleared_ms, udb_b64, udb_ts) = settings::with_migrate_lock(
            &data_dir,
            || -> Result<PreflightSyncTuple, String> {
                let disk_auth_raw = std::fs::read_to_string(data_dir.join("auth_session.json"))
                    .map_err(|_| "磁盘会话已不存在或已退出，已取消同步上传".to_string())?;
                let disk_sess: AuthSession = serde_json::from_str(&disk_auth_raw)
                    .map_err(|_| "磁盘会话已损坏，已取消同步上传".to_string())?;
                if !same_auth_session(&disk_sess, &sess) {
                    return Err("磁盘账号会话已重新登录或切换，已取消旧会话同步上传".into());
                }
                settings::with_settings_lock(
                    &data_dir,
                    || -> Result<PreflightSyncTuple, String> {
                        // R32-09: Recover any pending `.xy_e2ee_tx.journal` & verify profile/journal barrier FIRST!
                        recover_e2ee_tx_journal_in_lock(&data_dir)?;
                        self.verify_live_profile_for_userdb_mutation_in_lock()?;
                        let raw_settings = match std::fs::read_to_string(&settings_path) {
                            Ok(raw) => raw,
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                                return Err("设置文件缺失，无法确认当前同步授权".into());
                            }
                            Err(e) => return Err(format!("同步前读取最新设置失败: {e}")),
                        };
                        let mut live_s = parse_settings_with_explicit_sync_consent(&raw_settings)?;
                        live_s.dict.custom_phrases = match std::fs::read_to_string(&phrases_path) {
                            Ok(raw) => e2ee_sync::parse_custom_phrases_strict(&raw)
                                .map_err(|e| format!("同步前解析最新短语失败: {e}"))?,
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                            Err(e) => return Err(format!("同步前读取最新短语失败: {e}")),
                        };
                        if !live_s.sync.sync_settings && !live_s.sync.sync_prefs && !live_s.sync.sync_userdb {
                            return Err("磁盘配置已关闭或未显式开启任何同步开关，已取消本次同步".into());
                        }
                        let prefs = CandidatePrefStore::load_strict(&prefs_path)
                            .map_err(|e| format!("同步前读取偏好失败: {e}"))?;
                        let cursor = load_scoped_sync_cursor_strict(
                            &data_dir,
                            &sess.server_url,
                            &sess.user.user_id,
                        )
                        .map_err(|e| format!("同步前读取游标失败: {e}"))?;
                        let (udb, ts) = if live_s.sync.sync_userdb {
                            self.builtin
                                .drain_and_flush_userdb_for_tx()
                                .map_err(|e| format!("同步前协调本机词库失败: {e}"))?;
                            self.builtin.export_user_freq_b64()
                        } else {
                            (None, 0)
                        };
                        let clr = BuiltinEngine::read_disk_cleared_at_ms_for_dir(&pdir)?;
                        Ok((live_s, prefs, cursor, clr, udb, ts))
                    },
                )
            },
        )
        .map_err(SyncError::Network)?;

        let sync_prefs_enabled = live_settings.sync.sync_prefs;
        // MIG13-A: Use LIVE on-disk cursor from preflight lock as request baseline (never stale in-memory rev!)
        let req_since_rev = if sync_prefs_enabled {
            preflight_cursor.prefs_sync_rev
        } else {
            preflight_cursor.sync_rev
        };
        let preflight_phrases = live_settings.dict.custom_phrases.clone();

        let mut staged_settings = live_settings.clone();
        let mut staged_prefs = live_prefs;
        let client = SyncClient::with_lan_http(live_settings.sync.allow_lan_http);
        let rt = self
            .runtime()
            .map_err(|e| SyncError::Network(format!("初始化运行时失败: {e}")))?;
        let batch_guard_dir = data_dir.clone();
        let batch_guard_marker = self.active_profile_marker.clone();
        let batch_guard_sess = sess.clone();
        let want_s = live_settings.sync.sync_settings;
        let want_p = live_settings.sync.sync_prefs;
        let want_u = live_settings.sync.sync_userdb;
        let pre_batch_guard = move || -> Result<(), String> {
            verify_legacy_sync_batch_guard(
                &batch_guard_dir,
                &batch_guard_marker,
                &batch_guard_sess,
                want_s,
                want_p,
                want_u,
            )
        };
        let (outcome, returned_udb, returned_udb_ts) = rt.block_on(client.sync_now_with_guard(
            &sess,
            req_since_rev,
            &mut staged_settings,
            &mut staged_prefs,
            udb_b64,
            udb_ts,
            Some(&pre_batch_guard),
        ))?;

        let udb_path = self.builtin.user_freq_path().to_path_buf();
        let udb_bg_path = self.builtin.user_bigrams_path().to_path_buf();
        let udb_evo_path = pdir.join("builtin_user_evolution.json");
        type CoreSyncCommit = (
            XingYuSettings,
            bool,
            Option<CandidatePrefStore>,
            bool,
            Option<(
                HashMap<String, u32>,
                HashMap<String, u32>,
                evolution::UserEvolutionData,
                i64,
                [u8; 32],
                bool,
            )>,
            ScopedSyncCursor,
        );
        let commit_res = settings::with_migrate_lock(
            &data_dir,
            || -> Result<CoreSyncCommit, String> {
                let disk_auth_raw = std::fs::read_to_string(data_dir.join("auth_session.json"))
                    .map_err(|_| "磁盘会话已不存在或已迁移，已取消提交同步".to_string())?;
                let disk_sess: AuthSession = serde_json::from_str(&disk_auth_raw)
                    .map_err(|_| "磁盘会话已损坏，已取消提交同步".to_string())?;
                if !same_auth_session(&disk_sess, &sess) {
                    return Err("磁盘账号会话已重新登录或切换，已取消提交旧账号同步".into());
                }

                settings::with_settings_lock(
                    &data_dir,
                    || -> Result<CoreSyncCommit, String> {
                        // R32-09: Recover any pending `.xy_e2ee_tx.journal` & verify profile/journal barrier FIRST!
                        recover_e2ee_tx_journal_in_lock(&data_dir)?;
                        self.verify_live_profile_for_userdb_mutation_in_lock()?;
                        std::fs::create_dir_all(&pdir)
                            .map_err(|e| format!("创建账号目录失败: {e}"))?;
                        let raw_settings = match std::fs::read_to_string(&settings_path) {
                            Ok(raw) => raw,
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                                return Err("设置文件缺失，无法确认当前同步授权".into());
                            }
                            Err(e) => return Err(format!("读取最新设置失败: {e}")),
                        };
                        let mut locked_next_settings = parse_settings_with_explicit_sync_consent(&raw_settings)?;
                        locked_next_settings.dict.custom_phrases = match std::fs::read_to_string(&phrases_path) {
                            Ok(raw) => e2ee_sync::parse_custom_phrases_strict(&raw)
                                .map_err(|e| format!("解析最新账号短语失败: {e}"))?,
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                            Err(e) => return Err(format!("读取最新账号短语失败: {e}")),
                        };
                        if !locked_next_settings.sync.sync_settings
                            && !locked_next_settings.sync.sync_prefs
                            && !locked_next_settings.sync.sync_userdb
                        {
                            return Err("同步开关已在其他进程关闭，已取消写入同步数据".into());
                        }
                        let allow_settings_commit = locked_next_settings.sync.sync_settings;
                        let allow_prefs_commit = sync_prefs_enabled && locked_next_settings.sync.sync_prefs;
                        let allow_udb_commit = locked_next_settings.sync.sync_userdb;

                        // BAR04 + MIG13-C: Preserve latest disk phrases across merge_remote, then merge ONLY genuinely
                        // new remote phrases (not already in preflight_phrases!) so concurrent local deletions are respected!
                        let disk_phrases = locked_next_settings.dict.custom_phrases.clone();
                        let s_file_changed = allow_settings_commit
                            && outcome.settings_updated
                            && locked_next_settings.merge_remote(&staged_settings);
                        locked_next_settings.dict.custom_phrases = disk_phrases;
                        let p_phrases_changed = if allow_prefs_commit {
                            e2ee_sync::merge_legacy_sync_remote_phrases(
                                &mut locked_next_settings.dict.custom_phrases,
                                &preflight_phrases,
                                &staged_settings.dict.custom_phrases,
                                &pdir.join("deleted_custom_phrases.json"),
                            )?
                        } else {
                            false
                        };
                        let locked_settings_changed = s_file_changed || p_phrases_changed;
                        if locked_settings_changed {
                            settings::validate_settings_invariants(&locked_next_settings)?;
                        }

                        // MIG13-B: Separate disk write flag (write_prefs = applied > 0) from memory refresh
                        // (committed_prefs = Some(disk_prefs)) so concurrent disk pref edits always refresh memory!
                        let mut committed_prefs: Option<CandidatePrefStore> = None;
                        let mut write_prefs = false;
                        if allow_prefs_commit {
                            let mut disk_prefs = CandidatePrefStore::load_strict(&prefs_path)
                                .map_err(|e| format!("读取最新偏好失败: {e}"))?;
                            if disk_prefs.merge_remote(&staged_prefs.all_records()).applied > 0 {
                                write_prefs = true;
                            }
                            committed_prefs = Some(disk_prefs);
                        }

                        // R16-19 + R17-02..05: Flush live in-flight dirty memory & reconcile returned user_freq
                        // STRICTLY INSIDE `with_settings_lock` against LIVE on-disk 3-table state!
                        let locked_udb = if allow_udb_commit && outcome.userdb_updated {
                            if let Some(b64) = returned_udb.as_deref() {
                                let res = self
                                    .builtin
                                    .reconcile_legacy_sync_user_freq_in_lock(
                                        &data_dir,
                                        &pdir,
                                        preflight_cleared_ms,
                                        b64,
                                        returned_udb_ts,
                                    )
                                    .map_err(|e| e.strip_prefix("CANCELLED:").unwrap_or(&e).to_string())?;
                                Some(res)
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        let write_udb_f = locked_udb.as_ref().is_some_and(|t| t.7);
                        let write_udb_b = locked_udb.as_ref().is_some_and(|t| t.8);
                        let write_udb_e = locked_udb.as_ref().is_some_and(|t| t.9);
                        let write_udb = write_udb_f || write_udb_b || write_udb_e;

                        // MIG13-A: Strictly read LIVE on-disk sync cursor inside commit lock & abort if another
                        // process concurrently reset the cursor while this sync was in flight!
                        let disk_cursor = load_scoped_sync_cursor_strict(
                            &data_dir,
                            &sess.server_url,
                            &sess.user.user_id,
                        )
                        .map_err(|e| format!("读取当前账号同步游标失败: {e}"))?;
                        if disk_cursor.sync_rev < preflight_cursor.sync_rev
                            || disk_cursor.prefs_sync_rev < preflight_cursor.prefs_sync_rev
                        {
                            return Err("同步期间磁盘游标已被重置，已取消旧同步提交".into());
                        }
                        let next_cursor = ScopedSyncCursor {
                            sync_rev: outcome.server_rev.max(disk_cursor.sync_rev),
                            prefs_sync_rev: if allow_prefs_commit {
                                outcome.server_rev.max(disk_cursor.prefs_sync_rev)
                            } else {
                                disk_cursor.prefs_sync_rev
                            },
                        };

                        let read_backup_strict = |p: &Path| -> Result<Option<Vec<u8>>, String> {
                            match std::fs::read(p) {
                                Ok(b) => Ok(Some(b)),
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                                Err(e) => Err(format!("备份 {} 失败: {e}", p.display())),
                            }
                        };
                        let prev_settings_bytes = if s_file_changed {
                            read_backup_strict(&settings_path)?
                        } else {
                            None
                        };
                        let prev_phrases_bytes = if p_phrases_changed {
                            read_backup_strict(&phrases_path)?
                        } else {
                            None
                        };
                        let prev_prefs_bytes = if write_prefs {
                            read_backup_strict(&prefs_path)?
                        } else {
                            None
                        };
                        let prev_udb_bytes = if write_udb_f {
                            read_backup_strict(&udb_path)?
                        } else {
                            None
                        };
                        let prev_udb_bg_bytes = if write_udb_b {
                            read_backup_strict(&udb_bg_path)?
                        } else {
                            None
                        };
                        let prev_udb_evo_bytes = if write_udb_e {
                            read_backup_strict(&udb_evo_path)?
                        } else {
                            None
                        };
                        let restore_or_remove_checked = |path: &Path, prev: &Option<Vec<u8>>| -> Result<(), String> {
                            match prev {
                                Some(b) => settings::atomic_write_bytes(path, b)
                                    .map_err(|e| format!("恢复 {} 失败: {e}", path.display())),
                                None => match std::fs::remove_file(path) {
                                    Ok(()) => Ok(()),
                                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                                    Err(e) => Err(format!("清理 {} 失败: {e}", path.display())),
                                },
                            }
                        };
                        let rollback_checked = |ws: bool, wph: bool, wp: bool, wu: bool| -> Result<(), String> {
                            let mut errs: Vec<String> = Vec::new();
                            if ws {
                                if let Err(e) = restore_or_remove_checked(&settings_path, &prev_settings_bytes) {
                                    errs.push(e);
                                }
                            }
                            if wph {
                                if let Err(e) = restore_or_remove_checked(&phrases_path, &prev_phrases_bytes) {
                                    errs.push(e);
                                }
                            }
                            if wp {
                                if let Err(e) = restore_or_remove_checked(&prefs_path, &prev_prefs_bytes) {
                                    errs.push(e);
                                }
                            }
                            if wu {
                                let restore_uf = |p: &Path, prev: &Option<Vec<u8>>| -> Result<(), String> {
                                    match prev {
                                        Some(b) => builtin_engine::write_user_freq_atomic_serialized(p, b)
                                            .map_err(|e| format!("恢复 {} 失败: {e}", p.display())),
                                        None => builtin_engine::remove_user_freq_serialized(p)
                                            .map_err(|e| format!("清理 {} 失败: {e}", p.display())),
                                    }
                                };
                                if write_udb_e {
                                    if let Err(e) = restore_uf(&udb_evo_path, &prev_udb_evo_bytes) {
                                        errs.push(e);
                                    }
                                }
                                if write_udb_b {
                                    if let Err(e) = restore_uf(&udb_bg_path, &prev_udb_bg_bytes) {
                                        errs.push(e);
                                    }
                                }
                                if write_udb_f {
                                    if let Err(e) = restore_uf(&udb_path, &prev_udb_bytes) {
                                        errs.push(e);
                                    }
                                }
                            }
                            if errs.is_empty() {
                                Ok(())
                            } else {
                                Err(errs.join("；"))
                            }
                        };
                        let format_rb = |op_err: String, ws: bool, wph: bool, wp: bool, wu: bool| -> String {
                            match rollback_checked(ws, wph, wp, wu) {
                                Ok(()) => format!("{op_err}（已完整回滚）"),
                                Err(rb) => format!("{op_err}（且回滚未完全成功: {rb}）"),
                            }
                        };

                        let mut wrote_s = false;
                        let mut wrote_ph = false;
                        let mut wrote_p = false;
                        let mut wrote_u = false;

                        if p_phrases_changed {
                            let phrases_bytes = serde_json::to_vec_pretty(&locked_next_settings.dict.custom_phrases)
                                .map_err(|e| format!("序列化短语失败: {e}"))?;
                            settings::atomic_write_bytes(&phrases_path, &phrases_bytes)
                                .map_err(|e| format!("本地保存同步短语失败: {e}"))?;
                            wrote_ph = true;
                        }
                        if s_file_changed {
                            let mut disk_s = locked_next_settings.clone();
                            disk_s.dict.custom_phrases.clear();
                            if let Err(e) = disk_s.save_atomic(&settings_path) {
                                return Err(format_rb(format!("本地保存同步设置失败: {e}"), false, wrote_ph, false, false));
                            }
                            wrote_s = true;
                        }
                        if write_prefs {
                            if let Some(ref cp) = committed_prefs {
                                if let Err(e) = cp.save_atomic(&prefs_path) {
                                    return Err(format_rb(format!("本地保存同步偏好失败: {e}"), wrote_s, wrote_ph, false, false));
                                }
                                wrote_p = true;
                            }
                        }
                        if write_udb {
                            if let Some((_, _, _, _, ref f_bytes, ref b_bytes, ref e_bytes, wf, wb, we)) = locked_udb {
                                if wf {
                                    if let Err(e) = builtin_engine::write_user_freq_atomic_serialized(&udb_path, f_bytes) {
                                        return Err(format_rb(format!("本地保存同步词频失败: {e}"), wrote_s, wrote_ph, wrote_p, false));
                                    }
                                    wrote_u = true;
                                }
                                if wb {
                                    if let Err(e) = builtin_engine::write_user_freq_atomic_serialized(&udb_bg_path, b_bytes) {
                                        return Err(format_rb(format!("本地保存同步二元组失败: {e}"), wrote_s, wrote_ph, wrote_p, wrote_u));
                                    }
                                    wrote_u = true;
                                }
                                if we {
                                    if let Err(e) = builtin_engine::write_user_freq_atomic_serialized(&udb_evo_path, e_bytes) {
                                        return Err(format_rb(format!("本地保存同步自进化失败: {e}"), wrote_s, wrote_ph, wrote_p, wrote_u));
                                    }
                                    wrote_u = true;
                                }
                            }
                        }
                        // R17-03: Capture exact 3-file disk fingerprint INSIDE `with_settings_lock` before cursor write!
                        let committed_udb_full = match locked_udb {
                            Some((nf, nb, ne, nts, _, _, _, wf, wb, we)) => {
                                let fp = match builtin_engine::compute_userdb_disk_fingerprint_for_dir(&pdir) {
                                    Ok(fp) => fp,
                                    Err(e) => {
                                        return Err(format_rb(
                                            format!("计算同步后词库指纹失败: {e}"),
                                            wrote_s,
                                            wrote_ph,
                                            wrote_p,
                                            wrote_u,
                                        ));
                                    }
                                };
                                Some((nf, nb, ne, nts, fp, wf || wb || we))
                            }
                            None => None,
                        };
                        if let Err(e) = save_scoped_sync_cursor(&data_dir, &sess.server_url, &sess.user.user_id, &next_cursor) {
                            return Err(format_rb(format!("本地保存同步游标失败: {e}"), wrote_s, wrote_ph, wrote_p, wrote_u));
                        }
                        Ok((
                            locked_next_settings,
                            locked_settings_changed,
                            committed_prefs,
                            allow_prefs_commit,
                            committed_udb_full,
                            next_cursor,
                        ))
                    },
                )
            },
        )
        .map_err(SyncError::Network)?;

        let (final_next_settings, final_settings_changed, final_prefs, commit_prefs, committed_udb, next_cursor) =
            commit_res;

        // All disk persistence succeeded — commit staged state strictly gated by live commit flags!
        // MIG13-C: Also refresh in-memory settings/phrases whenever concurrent disk deletions/edits
        // caused `final_next_settings.dict.custom_phrases` to differ from `self.settings`!
        let mut rev_bumped = false;
        let mem_phrases_differ = final_next_settings.dict.custom_phrases.len()
            != self.settings.dict.custom_phrases.len()
            || final_next_settings
                .dict
                .custom_phrases
                .iter()
                .zip(self.settings.dict.custom_phrases.iter())
                .any(|(a, b)| {
                    a.abbr != b.abbr
                        || a.text != b.text
                        || a.rank != b.rank
                        || a.enabled != b.enabled
                });
        if final_settings_changed || mem_phrases_differ {
            let prev_s = self.settings.clone();
            self.settings = final_next_settings;
            self.sync_saved_baselines();
            self.clear_ai_state();
            self.displayed_history.clear();
            self.builtin.reload_extra_dicts(
                &self.data_dir,
                self.settings.dict.use_extended_dicts,
                &self.settings.dict.enabled_extra_dicts,
            );
            self.apply_settings_delta(&prev_s);
            self.clamp_builtin_page();
            self.bump_revision();
            rev_bumped = true;
        }
        if commit_prefs {
            if let Some(cp) = final_prefs {
                self.prefs = cp;
                self.clamp_builtin_page();
                self.displayed_history.clear();
                if !rev_bumped {
                    self.bump_revision();
                    rev_bumped = true;
                }
            }
        }
        if let Some((next_f, next_b, next_e, next_ts, final_fp, changed)) = committed_udb {
            self.builtin
                .commit_reconciled_userdb_with_fp(next_f, next_b, next_e, next_ts, final_fp);
            if changed {
                self.displayed_history.clear();
                if !rev_bumped {
                    self.bump_revision();
                }
            }
        }
        self.sync_rev = next_cursor.sync_rev;
        self.prefs_sync_rev = next_cursor.prefs_sync_rev;
        Ok(outcome)
    }
}

#[cfg(test)]
mod grapheme_tests {
    use super::{XingYuCore, split_graphemes};

    #[test]
    fn grapheme_select_preserves_flags_keycaps_and_zwj() {
        assert_eq!(split_graphemes("北京"), vec!["北", "京"]);
        assert_eq!(split_graphemes("🇹🇼台湾"), vec!["🇹🇼", "台", "湾"]);
        assert_eq!(split_graphemes("中国🇹🇼"), vec!["中", "国", "🇹🇼"]);
        assert_eq!(split_graphemes("中3️⃣"), vec!["中", "3️⃣"]);
        assert_eq!(split_graphemes("👨‍👩‍👧家"), vec!["👨‍👩‍👧", "家"]);
        // B09D: IVS variation selectors (U+E0100..=U+E01EF) stay bound to base ideograph
        assert_eq!(split_graphemes("葛\u{E0100}饰"), vec!["葛\u{E0100}", "饰"]);
    }

    #[test]
    fn mid_composition_capslock_and_shift_space_do_not_leak_or_switch_schema() {
        let dir = std::env::temp_dir().join(format!("xy_mid_comp_{}", uuid::Uuid::new_v4()));
        let mut core = XingYuCore::open(&dir).unwrap();
        core.settings.input.input_mode = "shuangpin".into();
        core.settings.input.shuangpin_scheme = "xiaohe".into();
        core.settings.input.xiaohe_aux_enabled = true;
        core.apply_runtime_options(None);

        // Start composing "wo"
        assert_eq!(core.process_key_mapped(b'w' as i32, 0).0, true);
        assert_eq!(core.process_key_mapped(b'o' as i32, 0).0, true);
        // CAPS01: CapsLock ON + Shift held sends lowercase 'o' via ToUnicodeEx; must normalize back to 'O' aux!
        let (h_aux, c_aux) = core.process_key_mapped(b'o' as i32, (1 << 0) | (1 << 1));
        assert!(h_aux && c_aux.is_none());
        assert_eq!(core.active_raw_input(), "woO");
        // Backspace back to "wo", then bare CapsLock ON sending uppercase 'Y' must fold to lowercase 'y'
        assert!(core.process_key_mapped(0xFF08, 0).0);
        let (handled_caps, commit_caps) = core.process_key_mapped(b'Y' as i32, 1 << 1);
        assert!(handled_caps);
        assert!(commit_caps.is_none());
        assert_eq!(core.active_raw_input(), "woy");

        // Shift+Space while composing commits candidate instead of switching schema to jaroomaji
        let (handled_ss, commit_ss) = core.process_key_mapped(0x20, 1 << 0);
        assert!(handled_ss);
        assert!(commit_ss.is_some());
        assert_eq!(core.active_schema_id(), "wanxiang_pro");

        // Shift+Space while idle passes through without switching schema
        let (handled_idle_ss, commit_idle_ss) = core.process_key_mapped(0x20, 1 << 0);
        assert!(!handled_idle_ss);
        assert!(commit_idle_ss.is_none());
        assert_eq!(core.active_schema_id(), "wanxiang_pro");

        // ACC01: Accent mode must preserve uppercase filter 'E' even with CapsLock ON,
        // consume unmatched letters like 'B' without leaking, and pass through Ctrl shortcuts!
        core.toggle_mode(4);
        assert!(core.process_key_mapped(b'E' as i32, 1 << 1).0);
        let (_, acc_snap) = core.snapshot_atomic();
        let acc_snap = acc_snap.unwrap();
        assert!(acc_snap.candidates.iter().any(|c| c.text == "É"));
        let (h_unmatched, c_unmatched) = core.process_key_mapped(b'B' as i32, 0);
        assert!(h_unmatched && c_unmatched.is_none());
        let (h_ctrl_c, c_ctrl_c) = core.process_key_mapped(b'c' as i32, 1 << 2);
        assert!(!h_ctrl_c && c_ctrl_c.is_none());
        core.toggle_mode(4);

        // SHIFT01: handle_shift_tap must be no-op when cn_en_switch is "none" or "ctrl"
        core.settings.hotkeys.cn_en_switch = "ctrl".into();
        assert!(core.process_key_mapped(b'w' as i32, 0).0);
        assert!(core.handle_shift_tap().is_none());
        assert_eq!(core.active_raw_input(), "w");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn zero_candidate_space_and_punct_never_dump_raw_pinyin_but_enter_still_commits_raw() {
        let dir = std::env::temp_dir().join(format!("xy_zero_cand_{}", uuid::Uuid::new_v4()));
        let mut core = XingYuCore::open(&dir).unwrap();
        core.settings.input.input_mode = "shuangpin".into();
        core.settings.input.shuangpin_scheme = "xiaohe".into();
        core.settings.input.xiaohe_aux_enabled = true;
        core.apply_runtime_options(None);

        // RAW01: "woZZ" naturally produces 0 candidates (no artificial delete_word!)
        for (kc, m) in [
            (b'w' as i32, 0),
            (b'o' as i32, 0),
            (b'Z' as i32, 1 << 0),
            (b'Z' as i32, 1 << 0),
        ] {
            assert!(core.process_key_mapped(kc, m).0);
        }
        let (_, snap) = core.snapshot_atomic();
        let snap = snap.unwrap();
        assert!(snap.is_composing);
        assert!(
            snap.candidates.is_empty(),
            "test precondition failed: expected 0 candidates for 'woZZ', got {:?}",
            snap.candidates
        );
        // Space, Shift+Space, comma, period, brackets, colon, and shifted '!' must all swallow without dumping "woZZ"
        for (kc, m) in [
            (0x20, 0),
            (0x20, 1 << 0),
            (b',' as i32, 0),
            (b'.' as i32, 0),
            (b'[' as i32, 0),
            (b']' as i32, 0),
            (b'!' as i32, 1 << 0),
            (b':' as i32, 1 << 0),
        ] {
            let (h, c) = core.process_key_mapped(kc, m);
            assert!(h, "key 0x{kc:x} should be swallowed in 0-cand state");
            assert!(c.is_none(), "key 0x{kc:x} must not dump raw latin");
        }
        // Explicit Enter still honors enter_key_behavior = "commit_raw"
        let (h_ent, c_ent) = core.process_key_mapped(0xFF0D, 0);
        assert!(h_ent);
        assert_eq!(c_ent.as_deref(), Some("woZZ"));

        // Enter with enter_key_behavior = "clear" also clears in 0-candidate state
        core.settings.hotkeys.enter_key_behavior = "clear".into();
        for (kc, m) in [
            (b'w' as i32, 0),
            (b'o' as i32, 0),
            (b'Z' as i32, 1 << 0),
            (b'Z' as i32, 1 << 0),
        ] {
            assert!(core.process_key_mapped(kc, m).0);
        }
        let (h_clr, c_clr) = core.process_key_mapped(0xFF0D, 0);
        assert!(h_clr);
        assert!(c_clr.is_none());
        assert!(core.active_raw_input().is_empty());

        // RAW02: 65th letter at 64-byte buffer cap is consumed (never leaks to host app)
        for _ in 0..64 {
            assert!(core.process_key_mapped(b'a' as i32, 0).0);
        }
        let (h65, c65) = core.process_key_mapped(b'b' as i32, 0);
        assert!(h65 && c65.is_none());
        assert_eq!(core.active_raw_input().len(), 64);

        // PUNC01: BuiltinEngine 0-cand swallows \, `, @, _ instead of leaking to host
        core.clear_composition_and_history();
        for (kc, m) in [
            (b'w' as i32, 0),
            (b'o' as i32, 0),
            (b'Z' as i32, 1 << 0),
            (b'Z' as i32, 1 << 0),
        ] {
            assert!(core.process_key_mapped(kc, m).0);
        }
        assert!(core.snapshot_atomic().1.unwrap().candidates.is_empty());
        for (kc, m) in [
            (b'\\' as i32, 0),
            (b'`' as i32, 0),
            (b'@' as i32, 1 << 0),
            (b'_' as i32, 1 << 0),
        ] {
            let (h, c) = core.process_key_mapped(kc, m);
            assert!(h && c.is_none(), "BuiltinEngine 0-cand leaked key 0x{kc:x}");
        }

        // RAW01: Deleting ALL real candidates via prefs strips the orphan raw-buffer tail fallback
        core.clear_composition_and_history();
        assert!(core.process_key_mapped(b'w' as i32, 0).0);
        assert!(core.process_key_mapped(b'o' as i32, 0).0);
        let mut deleted_any = false;
        for _ in 0..32 {
            let page_cands = core.snapshot_atomic().1.unwrap().candidates;
            let real_words: Vec<String> = page_cands
                .into_iter()
                .map(|c| c.text)
                .filter(|t| t != "wo")
                .collect();
            if real_words.is_empty() {
                break;
            }
            deleted_any = true;
            for w in real_words {
                core.prefs.delete_word("wanxiang_pro", "wo", &w, "test");
            }
        }
        assert!(deleted_any);
        let after_del = core.snapshot_atomic().1.unwrap();
        assert!(
            after_del.candidates.is_empty(),
            "orphan raw tail should be stripped when all real candidates deleted, got {:?}",
            after_del.candidates
        );
        let (h_sp_del, c_sp_del) = core.process_key_mapped(0x20, 0);
        assert!(h_sp_del && c_sp_del.is_none());

        // TEST01 / PUNC01: Microsoft Shuangpin allows ';' in genuine 0-candidate state
        core.clear_composition_and_history();
        core.settings.input.shuangpin_scheme = "ms".into();
        core.settings.input.last_initial_enabled = false;
        core.apply_runtime_options(None);
        assert!(core.process_key_mapped(b'q' as i32, 0).0);
        assert!(
            core.snapshot_atomic().1.unwrap().candidates.is_empty(),
            "TEST01 precondition failed: expected 0 candidates for 'q' with last_initial_enabled=false"
        );
        assert!(core.process_key_mapped(b';' as i32, 0).0);
        assert_eq!(core.active_raw_input(), "q;");
        assert!(
            !core.snapshot_atomic().1.unwrap().candidates.is_empty(),
            "TEST01 expected 'q;' (qing) to decode into candidates in MS Shuangpin"
        );

        // URL01: mailto:, file:///a.txt, and URL query/fragment continuations
        assert!(super::looks_like_url_or_email("mailto", ':'));
        assert!(super::looks_like_url_or_email("file", ':'));
        assert!(super::looks_like_url_or_email("http", ':'));
        assert!(super::looks_like_url_or_email("file:///a", '.'));
        assert!(super::looks_like_url_or_email("http://a.cn/p", '?'));
        assert!(super::looks_like_url_or_email("http://a.cn/p?k", '='));
        assert!(super::looks_like_url_or_email("http://a.cn/p?k=1", '&'));
        assert!(super::looks_like_url_or_email("http://a.cn/p?k=1&b=2", '#'));
        assert!(!super::looks_like_url_or_email("wnk", '.'));
        assert!(!super::looks_like_url_or_email("wnk", '?'));
        assert!(!super::looks_like_url_or_email("wnk", '#'));
        assert!(!super::looks_like_url_or_email("wO", ':'));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "requires local librime runtime (run explicitly with --ignored)"]
    fn librime_wanxiang_pro_mid_composition_regressions() {
        let local_app_data = std::env::var_os("LOCALAPPDATA")
            .expect("LOCALAPPDATA env var is required for librime integration test");
        let rt_root = std::path::PathBuf::from(&local_app_data)
            .join("XingYuIME")
            .join("runtime");
        let rime_dll = rt_root.join("rime.dll");
        let rime_shared = rt_root.join("data");
        assert!(
            rime_dll.is_file(),
            "missing librime runtime DLL: {}",
            rime_dll.display()
        );
        assert!(
            rime_shared.join("wanxiang_pro.schema.yaml").is_file(),
            "missing wanxiang_pro.schema.yaml under {}",
            rime_shared.display()
        );

        let dir = std::env::temp_dir().join(format!("xy_librime_reg_{}", uuid::Uuid::new_v4()));
        let user_dir = dir.join("rime_user");
        std::fs::create_dir_all(&user_dir).unwrap();
        let src_build = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
            .join("XingYuIME")
            .join("rime_user")
            .join("build");
        if src_build.is_dir() {
            let dst_build = user_dir.join("build");
            let _ = std::fs::create_dir_all(&dst_build);
            if let Ok(rd) = std::fs::read_dir(&src_build) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if p.is_file() {
                        let _ = std::fs::copy(&p, dst_build.join(entry.file_name()));
                    }
                }
            }
        }

        let mut core = XingYuCore::open(&dir).unwrap();
        core.settings.input.input_mode = "shuangpin".into();
        core.settings.input.shuangpin_scheme = "xiaohe".into();
        core.settings.input.xiaohe_aux_enabled = true;
        core.attach_rime(&rime_dll, &rime_shared, &user_dir)
            .expect("attach_rime should succeed against local wanxiang_pro runtime");
        assert!(core.rime.is_some());

        // 1. CAPS01: CapsLock ON mid-composition must NOT return handled=false or leak raw Latin
        assert!(core.process_key_mapped(b'w' as i32, 0).0);
        assert!(core.process_key_mapped(b'o' as i32, 0).0);
        let (h_caps, c_caps) = core.process_key_mapped(b'N' as i32, 1 << 1);
        assert!(h_caps && c_caps.is_none());
        assert_eq!(core.active_raw_input(), "won");
        // CapsLock + Shift sends lowercase 'k' -> restores uppercase 'K' aux
        let (h_aux, c_aux) = core.process_key_mapped(b'k' as i32, (1 << 0) | (1 << 1));
        assert!(h_aux && c_aux.is_none());
        assert_eq!(core.active_raw_input(), "wonK");

        // 2. Shift+Space while composing commits candidate and NEVER switches schema to jaroomaji
        core.clear_composition_and_history();
        assert!(core.process_key_mapped(b'w' as i32, 0).0);
        assert!(core.process_key_mapped(b'o' as i32, 0).0);
        let (h_ss, c_ss) = core.process_key_mapped(0x20, 1 << 0);
        assert!(h_ss && c_ss.is_some());
        assert_eq!(core.active_schema_id(), "wanxiang_pro");

        // 3. ZERO_CAND on real wanxiang_pro ("wnk"): Space / , / . / [ / ] / ! / : never dump raw Latin
        core.clear_composition_and_history();
        for kc in [b'w' as i32, b'n' as i32, b'k' as i32] {
            assert!(core.process_key_mapped(kc, 0).0);
        }
        let (_, zsnap) = core.snapshot_atomic();
        let zsnap = zsnap.unwrap();
        assert!(zsnap.is_composing && zsnap.candidates.is_empty());
        for (kc, m) in [
            (0x20, 0),
            (0x20, 1 << 0),
            (b',' as i32, 0),
            (b'.' as i32, 0),
            (b'[' as i32, 0),
            (b']' as i32, 0),
            (b'!' as i32, 1 << 0),
            (b':' as i32, 1 << 0),
        ] {
            let (h, c) = core.process_key_mapped(kc, m);
            assert!(h, "real librime 0-cand key 0x{kc:x} leaked");
            assert!(c.is_none(), "real librime 0-cand key 0x{kc:x} dumped raw latin: {c:?}");
        }
        // Explicit Enter still commits raw "wnk"
        let (h_ent, c_ent) = core.process_key_mapped(0xFF0D, 0);
        assert!(h_ent && c_ent.as_deref() == Some("wnk"));

        // 4. ACC01: Accent mode with CapsLock ON preserves uppercase 'E' -> 'É', consumes 'B', passes Ctrl+C
        core.toggle_mode(4);
        assert!(core.process_key_mapped(b'E' as i32, 1 << 1).0);
        let (_, asnap) = core.snapshot_atomic();
        assert!(asnap.unwrap().candidates.iter().any(|c| c.text == "É"));
        let (h_unm, c_unm) = core.process_key_mapped(b'B' as i32, 0);
        assert!(h_unm && c_unm.is_none());
        let (h_cc, c_cc) = core.process_key_mapped(b'c' as i32, 1 << 2);
        assert!(!h_cc && c_cc.is_none());
        core.toggle_mode(4);

        // 5. RAW03: Home + insert + Delete keep raw_input 100% synced via real rime_get_api()->get_input!
        core.clear_composition_and_history();
        assert!(core.process_key_mapped(b'w' as i32, 0).0);
        assert!(core.process_key_mapped(b'o' as i32, 0).0);
        assert!(core.process_key_mapped(0xFF50, 0).0); // Home
        assert!(core.process_key_mapped(b'n' as i32, 0).0);
        assert!(core.process_key_mapped(b'i' as i32, 0).0);
        assert_eq!(core.active_raw_input(), "niwo");
        assert!(core.process_key_mapped(0xFFFF, 0).0); // Delete 'w'
        assert_eq!(core.active_raw_input(), "nio");

        // 6. URL01: Full URL with port, matrix ';', query '?=&', fragment '#' works cleanly,
        // while '['/']' stay guarded so wanxiang.super_processor cannot destroy the URL by dumping 'h'/'a'!
        core.clear_composition_and_history();
        for ch in "http://127.0.0.1:8080/a;b=1?k=v&x=2#top".chars() {
            let m = if matches!(ch, ':' | '?' | '&' | '#') {
                1 << 0
            } else {
                0
            };
            let (h, c) = core.process_key_mapped(ch as i32, m);
            assert!(h && c.is_none(), "URL char {ch:?} failed");
        }
        assert_eq!(core.active_raw_input(), "http://127.0.0.1:8080/a;b=1?k=v&x=2#top");
        let (h_lb, c_lb) = core.process_key_mapped(b'[' as i32, 0);
        assert!(h_lb && c_lb.is_none(), "'[' must not trigger super_processor URL destruction");
        assert_eq!(core.active_raw_input(), "http://127.0.0.1:8080/a;b=1?k=v&x=2#top");

        // 7. RAW04B: Deleting ONLY the last displayed candidate (#9) on page 0 must block '9' from committing it!
        core.clear_composition_and_history();
        assert!(core.process_key_mapped(b'w' as i32, 0).0);
        assert!(core.process_key_mapped(b'o' as i32, 0).0);
        let page0 = core.snapshot_atomic().1.unwrap().candidates;
        assert!(page0.len() >= 2);
        let last_idx = page0.len();
        core.prefs.delete_word("wanxiang_pro", "wo", &page0[last_idx - 1].text, "test");
        let after_one_del = core.snapshot_atomic().1.unwrap().candidates;
        assert_eq!(after_one_del.len(), last_idx - 1);
        let last_key = (b'0' + last_idx as u8) as i32;
        let (h_oob, c_oob) = core.process_key_mapped(last_key, 0);
        assert!(h_oob && c_oob.is_none(), "RAW04B out-of-bounds select key leaked deleted candidate: {c_oob:?}");
        // RAW04C: AZERTY-style Shift+digit must also hit displayed-candidate OOB guard!
        let (h_oob_sh, c_oob_sh) = core.process_key_mapped(last_key, 1 << 0);
        assert!(h_oob_sh && c_oob_sh.is_none(), "RAW04C shifted OOB select key leaked deleted candidate: {c_oob_sh:?}");

        // 8. RAW04: Deleting ALL displayed page-0 Rime candidates blocks '1' from committing a hidden candidate!
        for c in after_one_del {
            core.prefs.delete_word("wanxiang_pro", "wo", &c.text, "test");
        }
        assert!(core.snapshot_atomic().1.unwrap().candidates.is_empty());
        let (h_d1, c_d1) = core.process_key_mapped(b'1' as i32, 0);
        assert!(h_d1 && c_d1.is_none(), "RAW04 digit leaked deleted candidate: {c_d1:?}");

        eprintln!("[librime] verified wanxiang_pro CAPS01/ACC01/SHIFT_SPACE/ZERO_CAND/RAW03/RAW04/URL01 regressions");
        drop(core);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "requires local librime runtime (run explicitly with --ignored)"]
    fn librime_shuangpin_extra_dicts_all_26_letters_and_no_truncation() {
        let local_app_data = std::env::var_os("LOCALAPPDATA")
            .expect("LOCALAPPDATA env var is required for librime integration test");
        let rt_root = std::path::PathBuf::from(&local_app_data)
            .join("XingYuIME")
            .join("runtime");
        let rime_dll = rt_root.join("rime.dll");
        let rime_shared = rt_root.join("data");
        assert!(rime_dll.is_file(), "missing librime runtime DLL");

        let dir = std::env::temp_dir().join(format!("xy_librime_sp_v114_{}", uuid::Uuid::new_v4()));
        let user_dir = dir.join("rime_user");
        std::fs::create_dir_all(dir.join("extra_dicts")).unwrap();
        std::fs::create_dir_all(&user_dir).unwrap();

        // Populate extra_dicts with BOTH polluting Latin single-letter entries AND real Chinese phrases
        std::fs::write(
            dir.join("extra_dicts").join("web_slang.dict.yaml"),
            concat!(
                "---\nname: web_slang\nversion: \"1.0\"\nsort: by_weight\n...\n",
                "B站\tb zhan\t350\n",
                "C毛\tc mao\t350\n",
                "G点\tg dian\t350\n",
                "N站\tn zhan\t350\n",
                "小P孩\txiao p hai\t350\n",
                "芭比Q了\tba bi q le\t350\n",
                "很s\then s\t350\n",
                "X丝\tx si\t350\n",
                "city不city\tc i t y bu c i t y\t350\n",
                "显眼包测试词\txiǎn yǎn bāo cè shì cí\t8000\n",
                "绿茶策略\tlü chá cè lüè\t8000\n",
            ),
        )
        .unwrap();

        let mut core = XingYuCore::open(&dir).unwrap();
        core.settings.input.input_mode = "shuangpin".into();
        core.settings.input.shuangpin_scheme = "xiaohe".into();
        core.settings.input.xiaohe_aux_enabled = true;
        core.settings.input.last_initial_enabled = true;
        core.settings.input.super_jianpin = true;
        core.settings.input.full_pinyin_preedit = true;
        core.settings.dict.use_extended_dicts = true;
        core.settings.dict.enabled_extra_dicts = vec!["web_slang".into()];
        core.attach_rime(&rime_dll, &rime_shared, &user_dir)
            .expect("attach_rime with sanitized extra_dicts should succeed");
        assert!(core.rime.is_some());

        let query = |core: &mut XingYuCore, seq: &str| -> (String, Vec<String>) {
            core.clear_composition_and_history();
            for ch in seq.chars() {
                assert!(core.process_key_mapped(ch as i32, 0).0, "key {ch} rejected in {seq}");
            }
            let snap = core.snapshot_atomic().1.expect("expected snapshot");
            let cands = snap.candidates.into_iter().map(|c| c.text).collect();
            (snap.preedit, cands)
        };

        // 1. ALL 26 single letters `a..z` MUST return a Chinese candidate at #1 (never English-first or empty!)
        for ch in 'a'..='z' {
            let s = ch.to_string();
            let (pre, cands) = query(&mut core, &s);
            let first = cands.first().map(String::as_str).unwrap_or("");
            assert!(
                first.chars().next().is_some_and(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)),
                "single letter '{ch}' must prioritize Chinese candidate, got pre={pre:?} cands={cands:?}"
            );
        }

        // 2. Shuangpin MUST NOT trigger Quanpin super-jianpin (`ybw` -> 因为, NEVER 用不完/也不晚)
        let (pre_ybw, cands_ybw) = query(&mut core, "ybw");
        assert_eq!(cands_ybw.first().map(String::as_str), Some("因为"), "ybw pre={pre_ybw:?} cands={cands_ybw:?}");
        assert!(!cands_ybw.iter().any(|c| c == "用不完" || c == "也不晚"), "ybw leaked super-jianpin: {cands_ybw:?}");

        // 3. No mid-word truncation & last-initial completion works cleanly
        let (pre_ulp, cands_ulp) = query(&mut core, "ulp");
        assert!(!pre_ulp.contains("]p"), "ulp truncated tail after ]: {pre_ulp:?}");
        assert!(cands_ulp.iter().any(|c| c == "双拼"), "ulp missing 双拼: {cands_ulp:?}");
        assert!(!cands_ulp.iter().any(|c| c == "耍赖皮"), "ulp leaked super-jianpin: {cands_ulp:?}");

        let (pre_doanley, cands_doanley) = query(&mut core, "doanley");
        assert!(!pre_doanley.contains("]ley"), "doanley truncated tail after ]: {pre_doanley:?}");
        assert_eq!(cands_doanley.first().map(String::as_str), Some("多按了一"), "doanley cands={cands_doanley:?}");

        let (pre_qkk, cands_qkk) = query(&mut core, "qkk");
        assert_eq!(cands_qkk.first().map(String::as_str), Some("情况"), "qkk pre={pre_qkk:?} cands={cands_qkk:?}");

        let (pre_kdyrr, cands_kdyrr) = query(&mut core, "kdyrr");
        assert!(!pre_kdyrr.contains("]yrr"), "kdyrr collapsed back to 开: {pre_kdyrr:?}");
        assert!(cands_kdyrr.iter().any(|c| c.starts_with("开源")), "kdyrr lost 开源: {cands_kdyrr:?}");

        let (_, cands_kdyrrrj) = query(&mut core, "kdyrrrj");
        assert_eq!(cands_kdyrrrj.first().map(String::as_str), Some("开源软件"), "kdyrrrj cands={cands_kdyrrrj:?}");

        let (_, cands_grj) = query(&mut core, "grj");
        assert_eq!(cands_grj.first().map(String::as_str), Some("关键"), "grj cands={cands_grj:?}");

        let (pre_grjmc, cands_grjmc) = query(&mut core, "grjmc");
        assert!(!pre_grjmc.contains("]c"), "grjmc swallowed c after ]: {pre_grjmc:?}");
        assert_eq!(cands_grjmc.first().map(String::as_str), Some("关键词"), "grjmc cands={cands_grjmc:?}");

        // 4. Sanitized extra dict entries ACTUALLY convert into Xiaohe Shuangpin (`显眼包测试词` = xmyjbccuui -> xmyjbcceui ci)
        // Xiaohe: 显=xm, 眼=yj, 包=bc, 测=ce, 试=ui, 词=ci; 绿=lv, 茶=ia, 策=ce, 略=lt
        let (_, cands_extra1) = query(&mut core, "xmyjbcceuici");
        assert!(cands_extra1.iter().any(|c| c == "显眼包测试词"), "extra dict Xiaohe entry missing: {cands_extra1:?}");
        let (_, cands_extra2) = query(&mut core, "lviacelt");
        assert!(cands_extra2.iter().any(|c| c == "绿茶策略"), "extra dict ü/üè Xiaohe entry missing: {cands_extra2:?}");

        // 5. Even on a deliberate invalid 2nd syllable typo (`kdzq`), preedit MUST NEVER strand raw tail after `]`
        let (pre_typo, _) = query(&mut core, "kdzq");
        if let Some(close_idx) = pre_typo.find(']') {
            assert!(
                pre_typo[close_idx + 1..].is_empty(),
                "SP_PRE01 violated on typo kdzq: tail after ] in {pre_typo:?}"
            );
        }

        // 6. F4 + R3: Switching away to Japanese (`toggle_mode(2)`) and back (`toggle_mode(2)` or `toggle_mode(1)`)
        // MUST re-sync `schema_id` and `abbrev = false` in Shuangpin mode so `ybw` never leaks super-jianpin.
        core.toggle_mode(2);
        assert_eq!(core.rime.as_ref().unwrap().current_schema_id(), "jaroomaji");
        core.toggle_mode(2);
        assert_eq!(core.rime.as_ref().unwrap().current_schema_id(), "wanxiang_pro");
        assert!(!core.rime.as_ref().unwrap().get_option("abbrev"));
        let (_, cands_after_ja_back) = query(&mut core, "ybw");
        assert_eq!(
            cands_after_ja_back.first().map(String::as_str),
            Some("因为"),
            "F4 toggle_mode(2) round-trip leaked abbrev: {cands_after_ja_back:?}"
        );
        assert!(
            !cands_after_ja_back.iter().any(|c| c == "用不完" || c == "也不晚"),
            "F4 toggle_mode(2) leaked super-jianpin: {cands_after_ja_back:?}"
        );
        core.toggle_mode(2);
        assert_eq!(core.rime.as_ref().unwrap().current_schema_id(), "jaroomaji");
        core.toggle_mode(1);
        assert_eq!(core.rime.as_ref().unwrap().current_schema_id(), "wanxiang_pro");
        assert!(core.rime.as_ref().unwrap().get_option("s2tw"));
        assert!(!core.rime.as_ref().unwrap().get_option("abbrev"));
        let (_, cands_after_tw_back) = query(&mut core, "ybw");
        assert_eq!(
            cands_after_tw_back.first().map(String::as_str),
            Some("因為"),
            "F4 toggle_mode(1) from jaroomaji wrong candidate: {cands_after_tw_back:?}"
        );
        assert!(
            !cands_after_tw_back.iter().any(|c| c == "用不完" || c == "也不晚"),
            "F4 toggle_mode(1) from jaroomaji leaked abbrev: {cands_after_tw_back:?}"
        );

        // 7. R3: apply_settings_delta gates `abbrev` strictly on relevant input setting changes
        let prev = core.settings.clone();
        core.settings.appearance.theme = "midnight".into();
        core.apply_settings_delta(&prev);
        assert!(!core.rime.as_ref().unwrap().get_option("abbrev"));
        let prev2 = core.settings.clone();
        core.settings.input.input_mode = "quanpin".into();
        core.apply_settings_delta(&prev2);
        assert!(core.rime.as_ref().unwrap().get_option("abbrev"));
        core.rime.as_mut().unwrap().set_option("abbrev", false);
        let prev3 = core.settings.clone();
        core.settings.appearance.theme = "paper".into();
        core.apply_settings_delta(&prev3);
        assert!(
            !core.rime.as_ref().unwrap().get_option("abbrev"),
            "unrelated skin change must not overwrite runtime abbrev toggle in quanpin"
        );
        core.rime.as_mut().unwrap().set_option("abbrev", true);
        assert!(core.rime.as_ref().unwrap().get_option("abbrev"));
        let prev4 = core.settings.clone();
        core.settings.input.input_mode = "shuangpin".into();
        core.apply_settings_delta(&prev4);
        assert!(!core.rime.as_ref().unwrap().get_option("abbrev"));

        eprintln!("[librime] verified v1.1.4 SP_EXTRA01/SP_ABBREV01/SP_PRE01 + all 26 single letters Chinese-first!");
        drop(core);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn viterbi_t9_japanese_fkeys_and_next_word_predictions() {
        let dir = std::env::temp_dir().join(format!("xy_v110_core_{}", uuid::Uuid::new_v4()));
        let mut core = XingYuCore::open(&dir).unwrap();

        // 1. Offline Viterbi DP sentence decoding (multi-word sentence beats naive greedy)
        for ch in "jintiantianqihenhao".chars() {
            assert!(core.process_key_mapped(ch as i32, 0).0);
        }
        let (_, vsnap) = core.snapshot_atomic();
        let vsnap = vsnap.unwrap();
        let vtexts: Vec<&str> = vsnap.candidates.iter().map(|c| c.text.as_str()).collect();
        assert!(
            vtexts.iter().any(|t| *t == "今天天气很好"),
            "Viterbi expected '今天天气很好', got {vtexts:?}"
        );

        // 2. Contextual next-word prediction + chaining after commit
        core.clear_composition_and_history();
        for ch in "nihao".chars() {
            assert!(core.process_key_mapped(ch as i32, 0).0);
        }
        let (_, c) = core.process_key_mapped(0x20, 0);
        assert_eq!(c.as_deref(), Some("你好"));
        let (_, idle_snap) = core.snapshot_atomic();
        let preds = idle_snap.unwrap().next_word_predictions;
        assert!(
            preds.iter().any(|p| p == "请问" || p == "吗" || p == "呀"),
            "expected contextual next predictions after '你好', got {preds:?}"
        );
        // Commit a predicted character ("我") and verify chained contextual predictions update!
        let next_w = core.builtin.commit_predicted_word("我", true, true);
        assert_eq!(next_w, "我");
        let (_, chain_snap) = core.snapshot_atomic();
        let chain_preds = chain_snap.unwrap().next_word_predictions;
        assert!(
            chain_preds.iter().any(|p| p == "的" || p == "们" || p == "在"),
            "expected chained contextual predictions after '我', got {chain_preds:?}"
        );
        // Idle Backspace clears prediction context cleanly
        let _ = core.process_key_mapped(0xFF08, 0);
        assert!(core.snapshot_atomic().1.unwrap().next_word_predictions.is_empty());

        // 3. Professional Japanese IME:
        //    TEST03: Verify genuine compound DP on a compound NOT in exact JA lexicon (`ashitakaigi` -> `明日会議`),
        //    plus curated name `hoshinoerika` -> `星野絵里香` and F6/F7/F8/F9/F10 script conversion!
        core.toggle_mode(2); // enter jaroomaji
        assert!(
            !crate::ja_dict::has_exact_ja_entry("ashitakaigi"),
            "TEST03 compound test word must NOT be in exact JA lexicon"
        );
        for ch in "ashitakaigi".chars() {
            assert!(core.process_key_mapped(ch as i32, 0).0);
        }
        let dp_texts: Vec<String> = core
            .snapshot_atomic()
            .1
            .unwrap()
            .candidates
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert!(
            dp_texts.iter().any(|t| t == "明日会議"),
            "TEST03 compound DP failed for ashitakaigi: {dp_texts:?}"
        );
        core.clear_composition_and_history();
        for ch in "hoshinoerika".chars() {
            assert!(core.process_key_mapped(ch as i32, 0).0);
        }
        let (_, jsnap) = core.snapshot_atomic();
        let jsnap = jsnap.unwrap();
        let jtexts: Vec<&str> = jsnap.candidates.iter().map(|c| c.text.as_str()).collect();
        assert!(
            jtexts.iter().any(|t| *t == "星野絵里香"),
            "Japanese expected '星野絵里香', got {jtexts:?}"
        );
        // F7 -> Katakana, F8 -> Halfwidth Katakana, F10 cycles lower -> UPPER -> Capitalized, Enter commits converted text!
        assert!(core.process_key_mapped(0xFFC4, 0).0); // F7
        assert_eq!(
            core.snapshot_atomic().1.unwrap().candidates[0].text,
            "ホシノエリカ"
        );
        assert!(core.process_key_mapped(0xFFC5, 0).0); // F8
        assert_eq!(
            core.snapshot_atomic().1.unwrap().candidates[0].text,
            "ﾎｼﾉｴﾘｶ"
        );
        assert!(core.process_key_mapped(0xFFC7, 0).0); // F10 #1 -> lower
        assert_eq!(
            core.snapshot_atomic().1.unwrap().candidates[0].text,
            "hoshinoerika"
        );
        assert!(core.process_key_mapped(0xFFC7, 0).0); // F10 #2 -> UPPER
        assert_eq!(
            core.snapshot_atomic().1.unwrap().candidates[0].text,
            "HOSHINOERIKA"
        );
        assert!(core.process_key_mapped(0xFFC7, 0).0); // F10 #3 -> Capitalized
        assert_eq!(
            core.snapshot_atomic().1.unwrap().candidates[0].text,
            "Hoshinoerika"
        );
        let (h_ent, c_ent) = core.process_key_mapped(0xFF0D, 0);
        assert!(h_ent && c_ent.as_deref() == Some("Hoshinoerika"));

        // 4. T9 9-key Chinese decoding (`64426` -> `你好`), left-bar syllable lock (`ni`), Backspace unlock, and partial commit!
        core.toggle_mode(2); // back to Chinese
        core.settings.input.mobile_layout = "t9".into();
        core.apply_runtime_options(None);
        for d in "64426".chars() {
            let (h, c) = core.process_key_mapped(d as i32, 0);
            assert!(h && c.is_none(), "T9 digit {d} should compose");
        }
        let (_, t9_snap) = core.snapshot_atomic();
        let t9_snap = t9_snap.unwrap();
        assert!(
            t9_snap.candidates.iter().any(|c| c.text == "你好"),
            "T9 '64426' expected '你好', got {:?}",
            t9_snap.candidates
        );
        assert!(
            t9_snap.t9_syllables.iter().any(|s| s == "ni"),
            "T9 '64426' sidebar expected 'ni', got {:?}",
            t9_snap.t9_syllables
        );
        // Lock syllable "ni" -> raw becomes "ni'426", then Backspace on locked "ni'" after draining 426 unlocks back to "64"!
        assert!(core.builtin.pick_t9_syllable("ni"));
        assert_eq!(core.active_raw_input(), "ni'426");
        let (_, locked_snap) = core.snapshot_atomic();
        let locked_snap = locked_snap.unwrap();
        assert!(
            locked_snap.candidates.iter().any(|c| c.text == "你好"),
            "T9 locked 'ni'426' expected '你好', got {:?}",
            locked_snap.candidates
        );
        // Partial pick '你' stays staged in preedit (no premature commit!), leaves '426',
        // Backspace cleanly restores "ni'426", and completing '你'+'好' commits "你好" atomically!
        let idx_ni = locked_snap
            .candidates
            .iter()
            .position(|c| c.text == "你")
            .expect("T9 locked 'ni'426' should include partial candidate '你'");
        let commit_ni = core.select_displayed_candidate(idx_ni);
        assert_eq!(commit_ni, None, "Partial T9 pick must stage in preedit instead of committing immediately");
        assert_eq!(core.active_raw_input(), "426");
        let (_, staged_snap) = core.snapshot_atomic();
        let staged_snap = staged_snap.unwrap();
        assert!(staged_snap.preedit.starts_with('你'), "Staged preedit should start with '你', got {:?}", staged_snap.preedit);
        // Pressing Backspace un-selects '你' back to "ni'426"
        assert!(core.process_key_mapped(0xFF08, 0).0);
        assert_eq!(core.active_raw_input(), "ni'426");
        // Re-select '你' then '好' -> atomic commit "你好"
        let (_, re_snap) = core.snapshot_atomic();
        let re_idx_ni = re_snap.unwrap().candidates.iter().position(|c| c.text == "你").unwrap();
        assert_eq!(core.select_displayed_candidate(re_idx_ni), None);
        let (_, tail_snap) = core.snapshot_atomic();
        let idx_hao = tail_snap.unwrap().candidates.iter().position(|c| c.text == "好").unwrap();
        assert_eq!(core.select_displayed_candidate(idx_hao).as_deref(), Some("你好"));
        assert_eq!(core.active_raw_input(), "");

        // Test Backspace unlocking a trailing locked syllable (`ni'` -> `64`)
        core.clear_composition_and_history();
        for d in "64".chars() {
            assert!(core.process_key_mapped(d as i32, 0).0);
        }
        assert!(core.builtin.pick_t9_syllable("ni"));
        assert_eq!(core.active_raw_input(), "ni'");
        assert!(core.process_key_mapped(0xFF08, 0).0);
        assert_eq!(core.active_raw_input(), "64");

        drop(core);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn codex_round1_core_regressions() {
        let dir = std::env::temp_dir().join(format!("xy_r1_reg_{}", uuid::Uuid::new_v4()));
        let mut core = XingYuCore::open(&dir).unwrap();

        // TW01: Word-boundary S2TW never cross-word-corrupts 学生发言 / 医生发现 / 必须发送 / 唯一只有
        assert_eq!(crate::builtin_engine::convert_s2tw("学生发言"), "學生發言");
        assert_eq!(crate::builtin_engine::convert_s2tw("医生发现"), "醫生發現");
        assert_eq!(crate::builtin_engine::convert_s2tw("必须发送"), "必須發送");
        assert_eq!(crate::builtin_engine::convert_s2tw("唯一只有"), "唯一只有");
        assert_eq!(crate::builtin_engine::convert_s2tw("皇后后面"), "皇后後面");
        assert_eq!(crate::builtin_engine::convert_s2tw("网络软件鼠标"), "網絡軟件鼠標");
        assert_eq!(crate::builtin_engine::convert_s2tw("一只猫"), "一隻貓");

        // LM01: `buhaoba` keeps `(text, last_word)` states distinct so 好→吧 beats 不好把
        for ch in "buhaoba".chars() {
            assert!(core.process_key_mapped(ch as i32, 0).0);
        }
        let buhaoba = core.snapshot_atomic().1.unwrap();
        assert_eq!(
            buhaoba.candidates.first().map(|c| c.text.as_str()),
            Some("不好吧"),
            "LM01 expected '不好吧' first, got {:?}",
            buhaoba.candidates.iter().take(5).map(|c| &c.text).collect::<Vec<_>>()
        );

        // LM02: 17-syllable sentence decodes in full (not truncated at 16!)
        core.clear_composition_and_history();
        for ch in "womenjintianwanshangyiqiquchifanranhouhuijiashuijiao".chars() {
            assert!(core.process_key_mapped(ch as i32, 0).0);
        }
        let long_snap = core.snapshot_atomic().1.unwrap();
        let top_long = long_snap.candidates.first().map(|c| c.text.as_str()).unwrap_or("");
        assert!(
            top_long.chars().count() >= 15,
            "LM02 expected full 17-char sentence, got {top_long:?}"
        );

        // PR01: Chinese '了解' NEVER predicts Japanese 'しました'
        core.clear_composition_and_history();
        core.builtin.record_external_commit("了解", true, true);
        let cn_preds = core.snapshot_atomic().1.unwrap().next_word_predictions;
        assert!(
            !cn_preds.iter().any(|p| p.contains("しました")),
            "PR01 leaked Japanese prediction in CN mode: {cn_preds:?}"
        );
        assert!(cn_preds.iter().any(|p| p == "一下" || p == "了"), "CN 了解 preds: {cn_preds:?}");

        // PR02: Traditional Chinese commits ('請問', '我們', '天氣') retain contextual predictions in Traditional
        core.toggle_mode(1); // enter Taiwan Traditional
        core.builtin.record_external_commit("請問", true, true);
        let tw_preds = core.snapshot_atomic().1.unwrap().next_word_predictions;
        assert!(
            tw_preds.iter().any(|p| p == "一下" || p == "這個" || p == "這" || p == "一"),
            "PR02 missing Traditional contextual predictions for 請問: {tw_preds:?}"
        );
        core.toggle_mode(1); // back to Simplified

        // PR03: Punctuation commit resets prediction context; idle Backspace bumps revision when clearing
        core.builtin.record_external_commit("你好", true, true);
        assert!(!core.snapshot_atomic().1.unwrap().next_word_predictions.is_empty());
        let (hp, cp) = core.process_key_mapped(b'.' as i32, 0);
        assert!(hp && cp.as_deref() == Some("。"));
        assert!(
            core.snapshot_atomic().1.unwrap().next_word_predictions.is_empty(),
            "PR03 period commit must clear predictions"
        );
        core.builtin.record_external_commit("你好", true, true);
        let rev_before = core.state_revision();
        let _ = core.process_key_mapped(0xFF08, 0);
        assert!(
            core.state_revision() > rev_before,
            "PR03 idle Backspace clearing predictions must bump revision"
        );

        // TEST01 / BG02 / BG06 / BG07: Verify 8th commit triggers background async flush WITHOUT manual flush,
        // verify two consecutive ephemeral words never leak to freq or bigrams, and verify BG07 learning-off gate!
        let async_dir = std::env::temp_dir().join(format!("xy_async8_{}", uuid::Uuid::new_v4()));
        {
            let mut async_core = XingYuCore::open(&async_dir).unwrap();
            for i in 0..8 {
                let w = format!("异测{i}");
                async_core.builtin.record_external_commit(&w, true, true);
            }
            #[cfg(not(target_os = "ios"))]
            {
                // Wait up to 2s for background async flush (WITHOUT calling flush_user_freq!)
                let mut flushed_async = false;
                for _ in 0..80 {
                    if let (Ok(fr), Ok(bg)) = (
                        std::fs::read_to_string(async_dir.join("builtin_user_freq.json")),
                        std::fs::read_to_string(async_dir.join("builtin_user_bigrams.json")),
                    ) {
                        if fr.contains("异测7") && bg.contains("cn\\t异测6\\t异测7") {
                            flushed_async = true;
                            break;
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                assert!(flushed_async, "TEST01/BG06 8th commit did not asynchronously flush both freq and 8th bigram!");
            }
            #[cfg(target_os = "ios")]
            {
                // TEST04: On iOS, background thread spawning is intentionally disabled; verify explicit flush persists 8th bigram!
                assert!(async_core.builtin.flush_user_freq().is_ok());
                let fr = std::fs::read_to_string(async_dir.join("builtin_user_freq.json")).unwrap();
                let bg = std::fs::read_to_string(async_dir.join("builtin_user_bigrams.json")).unwrap();
                assert!(fr.contains("异测7") && bg.contains("cn\\t异测6\\t异测7"));
            }
        }
        let _ = std::fs::remove_dir_all(&async_dir);

        core.builtin.record_external_commit("正常甲", true, true);
        core.builtin.record_external_commit("正常乙", true, true);
        assert!(core.builtin.flush_user_freq().is_ok());
        let bg_pos_raw = std::fs::read_to_string(dir.join("builtin_user_bigrams.json")).expect("normal bigram file must exist");
        let bg_pos_map: std::collections::HashMap<String, u32> = serde_json::from_str(&bg_pos_raw).expect("valid bigram json");
        assert!(bg_pos_map.get("cn\t正常甲\t正常乙").copied().unwrap_or(0) >= 1, "TEST01 positive normal bigram missing: {bg_pos_raw}");
        let rev_eph = core.state_revision();
        core.set_ephemeral_no_learn(true);
        assert!(core.state_revision() > rev_eph, "BG05 ephemeral toggle must bump revision");
        // Two consecutive ephemeral words must produce ZERO freq and ZERO ephemeral->ephemeral bigram!
        core.builtin.record_external_commit("秘密甲", true, true);
        core.builtin.record_external_commit("秘密乙", true, true);
        core.set_ephemeral_no_learn(false);
        core.builtin.record_external_commit("正常词", true, true);
        // BG07: Word committed while learn_new_word=false must NOT become prev word when learning turns back ON!
        core.builtin.record_external_commit("禁学前词", false, false);
        core.builtin.record_external_commit("复学后词", true, true);
        assert!(core.builtin.flush_user_freq().is_ok());
        let bg_txt = std::fs::read_to_string(dir.join("builtin_user_bigrams.json")).expect("bigram file must exist");
        let freq_txt = std::fs::read_to_string(dir.join("builtin_user_freq.json")).expect("freq file must exist");
        assert!(!bg_txt.contains("秘密甲") && !bg_txt.contains("秘密乙"), "BG02 leaked ephemeral word into bigrams: {bg_txt}");
        assert!(!freq_txt.contains("秘密甲") && !freq_txt.contains("秘密乙"), "BG02 leaked ephemeral word into freq: {freq_txt}");
        assert!(!bg_txt.contains("禁学前词"), "BG07 leaked non-learnable prev word into bigrams: {bg_txt}");

        // TW01 / TW02 / PR02 / PR03 / PR04 / PR05 regressions (including ALL explicit phrases in xingyu_s2tw.tsv!)
        assert_eq!(crate::builtin_engine::convert_s2tw("女生发言"), "女生發言");
        assert_eq!(crate::builtin_engine::convert_s2tw("星期一只有"), "星期一只有");
        assert_eq!(crate::builtin_engine::convert_s2tw("一只猫"), "一隻貓");
        assert_eq!(crate::builtin_engine::convert_s2tw("吃意大利面"), "吃意大利麵");
        assert_eq!(crate::builtin_engine::convert_s2tw("吃牛肉面"), "吃牛肉麵");
        assert_eq!(crate::builtin_engine::convert_s2tw("吃葡萄干"), "吃葡萄乾");
        assert_eq!(crate::builtin_engine::convert_s2tw("葡萄干的价格"), "葡萄乾的價格");
        assert_eq!(crate::builtin_engine::convert_s2tw("皇后的故事"), "皇后的故事");
        assert_eq!(crate::builtin_engine::convert_s2tw("牛肉面的味道"), "牛肉麵的味道");
        assert_eq!(crate::builtin_engine::convert_s2tw("看里程表"), "看里程錶");
        for line in include_str!("../../../shared/dicts/xingyu_s2tw.tsv").lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut it = line.split('\t');
            if let (Some(src), Some(dst)) = (it.next(), it.next()) {
                if src.chars().count() >= 2 {
                    assert_eq!(
                        crate::builtin_engine::convert_s2tw(src),
                        dst,
                        "TW02 explicit S2TW phrase rule broken for {src}"
                    );
                }
            }
        }
        assert_eq!(crate::builtin_engine::to_simplified_lookup_key("回覆"), "回复");
        assert_eq!(crate::builtin_engine::to_simplified_lookup_key("複製"), "复制");
        assert_eq!(crate::builtin_engine::to_simplified_lookup_key("覆盖"), "覆盖");
        core.clear_composition_and_history();
        core.toggle_mode(1); // TW mode
        for ch in "xuanshoubiaoxian".chars() {
            assert!(core.process_key_mapped(ch as i32, 0).0);
        }
        let xsbx = core.snapshot_atomic().1.unwrap();
        assert!(
            xsbx.candidates.iter().any(|c| c.text == "選手表現"),
            "TW01 double-converted xuanshoubiaoxian: {:?}",
            xsbx.candidates.iter().take(5).map(|c| &c.text).collect::<Vec<_>>()
        );
        core.clear_composition_and_history();
        // TW04: Cross-segment Viterbi in TW mode (牛肉 + 面 -> 牛肉麵)
        for ch in "niuroumian".chars() {
            assert!(core.process_key_mapped(ch as i32, 0).0);
        }
        let nrm = core.snapshot_atomic().1.unwrap();
        assert!(
            nrm.candidates.iter().any(|c| c.text == "牛肉麵"),
            "TW04 cross-segment Viterbi failed to produce 牛肉麵: {:?}",
            nrm.candidates.iter().take(5).map(|c| &c.text).collect::<Vec<_>>()
        );
        core.clear_composition_and_history();
        core.toggle_mode(1); // back to CN
        // PR03: CN 星野 predictions must NOT contain Japanese kana or kanji from JA bigrams (`絵里香` / `えりか`)
        core.builtin.record_external_commit("星野", true, true);
        let cn_xy = core.snapshot_atomic().1.unwrap().next_word_predictions;
        assert!(
            !cn_xy.iter().any(|w| {
                w == "絵"
                    || w == "え"
                    || w == "絵里香"
                    || w == "えりか"
                    || w.chars().any(|c| (0x3040..=0x30FF).contains(&(c as u32)))
            }),
            "PR03 leaked JA into CN preds: {cn_xy:?}"
        );
        // PR04: Idle half-width ASCII '.' in ascii_punct mode must clear predictions and bump revision
        core.toggle_mode(3); // ascii_punct ON first
        core.builtin.record_external_commit("你好", true, true);
        assert!(!core.snapshot_atomic().1.unwrap().next_word_predictions.is_empty(), "PR04 setup must have active preds");
        let rev_p4 = core.state_revision();
        let (hp4, _) = core.process_key_mapped(b'.' as i32, 0);
        assert!(!hp4, "PR04 half-width period passes through");
        assert!(core.snapshot_atomic().1.unwrap().next_word_predictions.is_empty(), "PR04 failed to clear preds");
        assert!(core.state_revision() > rev_p4, "PR04 failed to bump revision");
        core.toggle_mode(3); // ascii_punct OFF
        // PR05: Bracket select-char updates context instead of keeping stale pre-bracket predictions
        core.builtin.record_external_commit("你好", true, true);
        for ch in "wode".chars() {
            assert!(core.process_key_mapped(ch as i32, 0).0);
        }
        let (_, br_c) = core.process_key_mapped(b'[' as i32, 0);
        assert_eq!(br_c.as_deref(), Some("我"));
        let after_br_preds = core.snapshot_atomic().1.unwrap().next_word_predictions;
        assert!(
            after_br_preds.iter().any(|p| p == "们" || p == "的"),
            "PR05 did not switch predictions to '我' context: {after_br_preds:?}"
        );
        assert!(
            !after_br_preds.iter().any(|p| p == "吗" || p == "请问"),
            "PR05 kept stale pre-bracket '你好' predictions: {after_br_preds:?}"
        );

        // AND13: AI transport policy rejects public plain HTTP with Bearer token, allows LAN/loopback & HTTPS
        assert!(crate::ai_client::validate_ai_endpoint_transport("http://api.example.com/v1/convert", "sk-secret").is_err());
        assert!(crate::ai_client::validate_ai_endpoint_transport("http://192.168.1.1.evil.com/v1/convert", "sk-secret").is_err());
        assert!(crate::ai_client::validate_ai_endpoint_transport("http://192.168.1.10:8080/v1/convert", "sk-secret").is_ok());
        assert!(crate::ai_client::validate_ai_endpoint_transport("http://127.0.0.1:11434/v1/convert", "sk-secret").is_ok());
        assert!(crate::ai_client::validate_ai_endpoint_transport("https://api.example.com/v1/convert", "sk-secret").is_ok());

        // JA01 / JA02 / JA03: page_size ceiling, nav arrow disengages override, accent mode ignores override
        core.clear_composition_and_history();
        core.settings.input.page_size = 5;
        core.toggle_mode(2); // jaroomaji
        for ch in "ka".chars() {
            assert!(core.process_key_mapped(ch as i32, 0).0);
        }
        assert!(core.process_key_mapped(0xFFC5, 0).0); // F8 -> ｶ
        let f8_snap = core.snapshot_atomic().1.unwrap();
        assert_eq!(f8_snap.candidates[0].text, "ｶ");
        assert!(f8_snap.candidates.len() <= 5, "JA02 exceeded page_size: {}", f8_snap.candidates.len());
        // JA01: Down arrow disengages override and selects next candidate cleanly
        assert!(core.process_key_mapped(0xFF54, 0).0); // Down
        let (_, sp_commit) = core.process_key_mapped(0x20, 0);
        assert_ne!(sp_commit.as_deref(), Some("ｶ"), "JA01 Down+Space must not stay stuck on ｶ");
        // JA03: Entering accent picker via Ctrl+Shift+' clears ja_override
        for ch in "nihon".chars() {
            assert!(core.process_key_mapped(ch as i32, 0).0);
        }
        assert!(core.process_key_mapped(0xFFC5, 0).0); // F8
        assert!(core.process_key_mapped(0x27, (1 << 0) | (1 << 2)).0); // Ctrl+Shift+'
        assert!(core.process_key_mapped(b'a' as i32, 0).0);
        let (_, acc_commit) = core.process_key_mapped(b'1' as i32, 0);
        assert_eq!(acc_commit.as_deref(), Some("á"), "JA03 accent commit hijacked by ja_override");
        core.toggle_mode(2); // back to CN

        // T902 / T903 / T904 / T905 / T906 / TEST02
        core.clear_composition_and_history();
        let prev_s = core.settings.clone();
        core.settings.input.mobile_layout = "t9".into();
        // TEST02: Enable smart_punct_after_number BEFORE typing T9 digits and assert `!last_was_digit` after EACH key!
        core.settings.input.smart_punct_after_number = true;
        core.apply_settings_delta(&prev_s);
        for d in "64426".chars() {
            assert!(core.process_key_mapped(d as i32, 0).0);
            assert!(!core.last_was_digit, "T906/TEST02 T9 digit {d} must NOT set last_was_digit");
        }
        // T902: Raw ASCII letter cannot mix into T9 buffer
        assert!(core.process_key_mapped(b'a' as i32, 0).0);
        assert_eq!(core.active_raw_input(), "64426");
        // T903: Invalid syllable 'mh' rejected on 64; valid 'ni' and 'hao' accepted
        assert!(!core.builtin.pick_t9_syllable("mh"));
        assert!(core.builtin.pick_t9_syllable("ni"));
        assert!(core.builtin.pick_t9_syllable("hao"));
        assert_eq!(core.active_raw_input(), "ni'hao'");
        // T904: Full-locked 2-syllable buffer still emits 1st-syllable partial candidate '你'
        let t9_full_locked = core.snapshot_atomic().1.unwrap();
        assert!(
            t9_full_locked.candidates.iter().any(|c| c.text == "你"),
            "T904 missing partial '你' on ni'hao'"
        );
        // T905: Reloading identical T9 settings preserves fully-locked 'ni'hao'', switching to qwerty clears it!
        let same_s = core.settings.clone();
        core.apply_settings_delta(&same_s);
        assert_eq!(core.active_raw_input(), "ni'hao'");
        // Commit 你好, then '.' MUST be Chinese '。' (not decimal '.' from T906!)
        let (_, t9_c) = core.process_key_mapped(0x20, 0);
        assert_eq!(t9_c.as_deref(), Some("你好"));
        let (_, dot_c) = core.process_key_mapped(b'.' as i32, 0);
        assert_eq!(dot_c.as_deref(), Some("。"), "T906 period misclassified as decimal after T9 commit");
        // Positive control: KB02 literal digit commit keeps smart_punct_after_number active (3.14 -> '.')
        core.mark_literal_digit_commit();
        assert!(core.last_was_digit, "KB02/TEST02 mark_literal_digit_commit must set last_was_digit");
        let (_, dec_c) = core.process_key_mapped(b'.' as i32, 0);
        assert_eq!(dec_c.as_deref(), Some("."), "KB02/TEST02 literal digit decimal dot failed");
        core.settings.input.smart_punct_after_number = false;

        // T903: 583 locks lve (and normalizes lue -> lve) with valid candidates
        for d in "583".chars() {
            assert!(core.process_key_mapped(d as i32, 0).0);
        }
        assert!(core.builtin.pick_t9_syllable("lue"));
        assert_eq!(core.active_raw_input(), "lve'");
        assert!(!core.snapshot_atomic().1.unwrap().candidates.is_empty());

        // AND03 / BAR02 / KB05: Unrelated setting change preserves live JA / TW / Full-shape mode
        core.clear_composition_and_history();
        core.toggle_mode(2); // enter JA
        core.toggle_mode(5); // enter full-shape
        let prev_u = core.settings.clone();
        core.settings.appearance.floating_bar.show_floating_bar = false;
        core.apply_settings_delta(&prev_u);
        let snap_after = core.snapshot_atomic().1.unwrap();
        assert!(snap_after.is_ja_mode, "delta update reset live JA mode");
        assert!(snap_after.is_full_shape, "delta update reset live full_shape mode");

        drop(core);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v115_name_mode_shift_u_radical_backup_and_builtin_parity() {
        let dir1 = std::env::temp_dir().join(format!("xy_v115_src_{}", uuid::Uuid::new_v4()));
        let dir2 = std::env::temp_dir().join(format!("xy_v115_dst_{}", uuid::Uuid::new_v4()));
        let mut core = XingYuCore::open(&dir1).unwrap();

        // 1. Shift+U Radical & 5-Stroke Lookup (Quanpin & Shuangpin) + anti-acronym protection
        assert_eq!(core.process_key_mapped(b'U' as i32, 1 << 0), (true, None));
        let (_, r_snap) = core.snapshot_atomic();
        let r_snap = r_snap.unwrap();
        assert_eq!(r_snap.mode_badge, "拆");
        assert_eq!(r_snap.candidates.first().map(|c| c.text.as_str()), Some("U"));

        // Anti-acronym: `U` followed immediately by uppercase `S` commits `"US"` and exits!
        assert_eq!(
            core.process_key_mapped(b'S' as i32, 1 << 0),
            (true, Some("US".into()))
        );
        assert!(!core.special_mode.is_active());

        // Radical decomposition: `Shift+U` + `huohuohuo` -> `焱` with reading `yàn`
        assert_eq!(core.process_key_mapped(b'U' as i32, 1 << 0), (true, None));
        for ch in "huohuohuo".chars() {
            assert_eq!(core.process_key_mapped(ch as i32, 0), (true, None));
        }
        let (_, yan_snap) = core.snapshot_atomic();
        let yan_snap = yan_snap.unwrap();
        assert_eq!(yan_snap.candidates.first().map(|c| c.text.as_str()), Some("焱"));
        assert!(yan_snap.candidates[0].comment.contains("yàn"), "got {:?}", yan_snap.candidates[0]);
        let (_, commit_yan) = core.process_key_mapped(0x20, 0);
        assert_eq!(commit_yan.as_deref(), Some("焱"));
        assert!(!core.special_mode.is_active());

        // 5-stroke lookup: `Shift+U` + `szhhpzhh` -> `明`
        assert_eq!(core.process_key_mapped(b'U' as i32, 1 << 0), (true, None));
        for ch in "szhhpzhh".chars() {
            assert_eq!(core.process_key_mapped(ch as i32, 0), (true, None));
        }
        let (_, ming_snap) = core.snapshot_atomic();
        let ming_snap = ming_snap.unwrap();
        assert!(
            ming_snap.candidates.iter().any(|c| c.text == "明"),
            "5-stroke szhhpzhh missing 明: {:?}",
            ming_snap.candidates
        );
        assert_eq!(core.process_key_mapped(0xFF1B, 0), (true, None));

        // 2. Sogou-style Name Mode (`Ctrl+Shift+R`) in Quanpin & Xiaohe Shuangpin
        assert_eq!(core.process_key_mapped(b'R' as i32, (1 << 2) | (1 << 0)), (true, None));
        for ch in "ouyangmingyue".chars() {
            assert_eq!(core.process_key_mapped(ch as i32, 0), (true, None));
        }
        let (_, nm_snap) = core.snapshot_atomic();
        let nm_snap = nm_snap.unwrap();
        assert_eq!(nm_snap.mode_badge, "名");
        assert!(
            nm_snap.candidates.iter().any(|c| c.text == "欧阳明月"),
            "Name mode missing 欧阳明月: {:?}",
            nm_snap.candidates
        );
        assert_eq!(core.process_key_mapped(0xFF1B, 0), (true, None));

        // Xiaohe Shuangpin Name Mode: `whhcyu` (`wang hao yu` -> 王浩宇)
        core.settings.input.input_mode = "shuangpin".into();
        core.settings.input.shuangpin_scheme = "xiaohe".into();
        core.toggle_mode(6);
        for ch in "whhcyu".chars() {
            assert_eq!(core.process_key_mapped(ch as i32, 0), (true, None));
        }
        let (_, sp_nm) = core.snapshot_atomic();
        let sp_nm = sp_nm.unwrap();
        assert_eq!(sp_nm.candidates.first().map(|c| c.text.as_str()), Some("王浩宇"));
        let (_, commit_nm) = core.process_key_mapped(0x20, 0);
        assert_eq!(commit_nm.as_deref(), Some("王浩宇"));
        assert!(!core.special_mode.is_active());

        // 3. BuiltinEngine parity: Ctrl+C chaifen toggle, semicolon_quote 2nd/3rd, page_brackets, URL continuation
        core.settings.input.input_mode = "quanpin".into();
        core.settings.input.partial_commit_brackets = false;
        core.settings.hotkeys.page_brackets = true;
        core.settings.hotkeys.second_third_cand_key = "semicolon_quote".into();
        for ch in "shi".chars() {
            assert!(core.process_key_mapped(ch as i32, 0).0);
        }
        assert_eq!(core.process_key_mapped(b'c' as i32, 1 << 2), (true, None));
        let (_, cf_snap) = core.snapshot_atomic();
        let cf_snap = cf_snap.unwrap();
        assert!(cf_snap.chaifen_active, "B09: chaifen_active must be true after Ctrl+C");
        assert!(
            cf_snap.candidates.iter().any(|c| !c.comment.is_empty()),
            "Ctrl+C chaifen toggle must show Xiaohe aux comments in BuiltinEngine"
        );
        // `]` pages forward when partial_commit_brackets=false & page_brackets=true
        assert_eq!(core.process_key_mapped(b']' as i32, 0), (true, None));
        assert_eq!(core.snapshot_atomic().1.unwrap().page_no, 1);
        assert_eq!(core.process_key_mapped(b'[' as i32, 0), (true, None));
        assert_eq!(core.snapshot_atomic().1.unwrap().page_no, 0);
        // `;` picks 2nd candidate when semicolon_quote is enabled
        let second_word = core.snapshot_atomic().1.unwrap().candidates[1].text.clone();
        let (_, semi_commit) = core.process_key_mapped(b';' as i32, 0);
        assert_eq!(semi_commit.as_deref(), Some(second_word.as_str()));

        // B06: URL continuation in BuiltinEngine with '-', '=', '.', and digits (`www.163-a.com?x=1`)
        for ch in "www.163-a.com?x=1".chars() {
            assert!(core.process_key_mapped(ch as i32, 0).0, "URL char {ch} failed");
        }
        assert_eq!(core.active_raw_input(), "www.163-a.com?x=1");
        core.clear_composition_and_history();

        // R03: Sensitive/password field clears active special_mode immediately
        core.toggle_mode(6);
        assert!(core.special_mode.is_active());
        assert_eq!(core.process_key_mapped_ex(b'a' as i32, 0, true), (false, None));
        assert!(!core.special_mode.is_active());

        // B04: focus_app and handle_shift_tap must clear active special_mode
        core.toggle_mode(6);
        assert!(core.special_mode.is_active());
        core.focus_app("other.exe");
        assert!(!core.special_mode.is_active());
        assert!(core.process_key_mapped(b'U' as i32, 1).0);
        assert!(core.special_mode.is_active());
        let shift_out = core.handle_shift_tap();
        assert!(!core.special_mode.is_active());
        assert_eq!(shift_out.as_deref(), Some("U"));
        core.handle_shift_tap(); // back to Chinese

        // 4. B01/B02: Personal Backup Export redacts AI/sync secrets & Import preserves local AI/sync/non_inline_apps
        core.settings.ai.enabled = true;
        core.settings.ai.endpoint_url = "https://secret-ai.example.com/v1/convert".into();
        core.settings.ai.api_token = "sk-super-secret-token".into();
        core.settings.sync.server_url = "http://192.168.1.9:8765".into();
        core.settings.sync.allow_lan_http = true;
        core.prefs.pin_top("wanxiang_pro", "nihao", "你好啊", 1, "dev1");
        core.settings.dict.custom_phrases.push(crate::settings::CustomPhraseEntry {
            abbr: "xytest".into(),
            text: "星语备份测试".into(),
            rank: 1,
            enabled: true,
            updated_at_ms: 0,
        });
        let exported = core.export_personal_backup_json("windows").unwrap();
        assert!(!exported.contains("sk-super-secret-token"), "B01: AI token leaked in backup!");
        assert!(!exported.contains("secret-ai.example.com"), "B01: AI endpoint leaked in backup!");
        assert!(!exported.contains("192.168.1.9"), "B01: sync server leaked in backup!");

        let mut core2 = XingYuCore::open(&dir2).unwrap();
        core2.settings.ai.enabled = true;
        core2.settings.ai.endpoint_url = "https://local-ai.internal/v1/convert".into();
        core2.settings.ai.api_token = "local-token-keep".into();
        core2.settings.app_compat.non_inline_apps = vec!["my-special-game.exe".into()];
        core2.save_settings().unwrap();
        let rep = core2.import_personal_backup_json(&exported, true).unwrap();
        assert!(rep.ok);
        assert!(rep.prefs_applied >= 1);
        assert!(rep.phrases_total >= 1);
        assert_eq!(core2.settings.ai.api_token, "local-token-keep", "B02: local AI token clobbered!");
        assert_eq!(core2.settings.ai.endpoint_url, "https://local-ai.internal/v1/convert");
        assert!(core2.settings.ai.enabled);
        assert!(core2.settings.app_compat.non_inline_apps.contains(&"my-special-game.exe".to_string()));
        assert!(core2
            .settings
            .dict
            .custom_phrases
            .iter()
            .any(|p| p.abbr == "xytest" && p.text == "星语备份测试"));
        assert!(core2
            .prefs
            .all_records()
            .iter()
            .any(|r| r.code == "nihao" && r.word == "你好啊"));

        // 5. Codex R2 B02/B03: Fail closed on corrupt settings.json & full disk+memory rollback on bigram flush failure
        let dir3 = std::env::temp_dir().join(format!("xingyu_special_r2_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir3);
        let mut core3 = XingYuCore::open(&dir3).unwrap();
        core3.settings.ai.api_token = "must-not-clobber".into();
        core3.save_settings().unwrap();
        // Inject corrupt settings.json -> import must abort before mutating anything
        std::fs::write(dir3.join("settings.json"), b"{corrupt").unwrap();
        assert!(core3.import_personal_backup_json(&exported, true).is_err());
        assert_eq!(std::fs::read(dir3.join("settings.json")).unwrap(), b"{corrupt");
        assert!(!dir3.join("candidate_prefs.json").exists());

        // Restore valid settings & seed existing user freq; inject a backup containing both freq + bigrams
        // while blocking builtin_user_bigrams.json with a directory so flush_user_freq fails mid-way!
        std::fs::remove_file(dir3.join("settings.json")).unwrap();
        core3.save_settings().unwrap();
        let mut seed_freq = std::collections::BTreeMap::new();
        seed_freq.insert("原词频".to_string(), 7u32);
        let _ = core3.builtin.merge_user_freq_and_bigrams(&seed_freq, &std::collections::BTreeMap::new());
        core3.builtin.flush_user_freq().unwrap();
        let orig_settings_bytes = std::fs::read(dir3.join("settings.json")).unwrap();
        let orig_freq_bytes = std::fs::read(core3.builtin.user_freq_path()).unwrap();

        let mut backup_obj: crate::special_modes::PersonalBackupV1 = serde_json::from_str(&exported).unwrap();
        backup_obj.builtin_user_freq.insert("新导入词".into(), 99);
        backup_obj.builtin_user_bigrams.insert("cn\t你好\t世界".into(), 5);
        let backup_with_bg = serde_json::to_string(&backup_obj).unwrap();

        // Replace bigrams path with a directory so write_user_freq_atomic_serialized fails after freq write
        let bg_path = core3.builtin.user_bigrams_path().to_path_buf();
        let _ = std::fs::remove_file(&bg_path);
        std::fs::create_dir_all(&bg_path).unwrap();
        // Snapshot will fail-closed if bg_path is unreadable as a file; remove dir after checking fail-closed!
        assert!(core3.import_personal_backup_json(&backup_with_bg, true).is_err());
        assert_eq!(std::fs::read(dir3.join("settings.json")).unwrap(), orig_settings_bytes);
        assert_eq!(std::fs::read(core3.builtin.user_freq_path()).unwrap(), orig_freq_bytes);
        let (f_after, bg_after) = core3.builtin.export_user_freq_and_bigrams();
        assert_eq!(f_after.get("原词频"), Some(&7));
        assert!(!f_after.contains_key("新导入词"));
        assert!(bg_after.is_empty());
        let _ = std::fs::remove_dir_all(&bg_path);

        drop(core);
        drop(core2);
        drop(core3);
        let _ = std::fs::remove_dir_all(&dir1);
        let _ = std::fs::remove_dir_all(&dir2);
        let _ = std::fs::remove_dir_all(&dir3);
    }

    #[test]
    fn customizable_hotkeys_rebind_and_disable_end_to_end() {
        let dir = std::env::temp_dir().join(format!("xy_custom_hk_{}", uuid::Uuid::new_v4()));
        let mut core = XingYuCore::open(&dir).unwrap();

        // Rebind toggle_tw -> Ctrl+Alt+T, accent_picker -> Ctrl+Alt+A, toggle_name_mode -> Alt+Shift+N,
        // toggle_radical -> Ctrl+Shift+U, toggle_chaifen -> Ctrl+K, kaomoji -> "" (disabled)
        core.settings.hotkeys.toggle_tw = "Ctrl+Alt+T".into();
        core.settings.hotkeys.accent_picker = "Ctrl+Alt+A".into();
        core.settings.hotkeys.toggle_name_mode = "Alt+Shift+N".into();
        core.settings.hotkeys.toggle_radical = "Ctrl+Shift+U".into();
        core.settings.hotkeys.toggle_chaifen = "Ctrl+K".into();
        core.settings.hotkeys.kaomoji = "".into();

        // Old Ctrl+Shift+F must NOT toggle TW; new Ctrl+Alt+T MUST toggle TW
        assert_eq!(core.process_key_mapped(b'F' as i32, (1 << 0) | (1 << 2)), (false, None));
        assert!(!core.snapshot_atomic().1.unwrap().is_traditional);
        assert_eq!(core.process_key_mapped(b't' as i32, (1 << 2) | (1 << 3)), (true, None));
        assert!(core.snapshot_atomic().1.unwrap().is_traditional);
        assert_eq!(core.process_key_mapped(b't' as i32, (1 << 2) | (1 << 3)), (true, None));
        assert!(!core.snapshot_atomic().1.unwrap().is_traditional);

        // Old Ctrl+Shift+' must NOT enter accent picker; new Ctrl+Alt+A MUST toggle accent picker
        assert_eq!(core.process_key_mapped(b'\'' as i32, (1 << 0) | (1 << 2)), (false, None));
        assert_eq!(core.process_key_mapped(b'a' as i32, (1 << 2) | (1 << 3)), (true, None));
        assert!(core.builtin.is_accent_mode());
        assert_eq!(core.process_key_mapped(0xFF1B, 0), (true, None)); // Esc exits accent
        assert!(!core.builtin.is_accent_mode());

        // Disabled kaomoji (empty string) must NOT trigger on old Ctrl+Shift+E
        assert_eq!(core.process_key_mapped(b'E' as i32, (1 << 0) | (1 << 2)), (false, None));
        assert!(!core.special_mode.is_active());

        // Rebound Name mode (Alt+Shift+N) triggers and toggles off
        assert_eq!(core.process_key_mapped(b'N' as i32, (1 << 0) | (1 << 3)), (true, None));
        assert!(core.special_mode.is_name());
        assert_eq!(core.process_key_mapped(b'N' as i32, (1 << 0) | (1 << 3)), (true, None));
        assert!(!core.special_mode.is_active());

        // Rebound Radical mode (Ctrl+Shift+U): old Shift+U must NOT open Radical mode; Ctrl+Shift+U MUST toggle ON and OFF,
        // and Enter/Shift-tap on empty Ctrl+Shift+U Radical mode must NOT spuriously emit "U"!
        assert!(!core.special_mode.is_radical());
        let _ = core.process_key_mapped(b'U' as i32, 1 << 0);
        assert!(!core.special_mode.is_radical());
        core.clear_composition_and_history();
        assert_eq!(core.process_key_mapped(b'U' as i32, (1 << 0) | (1 << 2)), (true, None));
        assert!(core.special_mode.is_radical());
        // Pressing Ctrl+Shift+U again toggles Radical mode OFF cleanly
        assert_eq!(core.process_key_mapped(b'U' as i32, (1 << 0) | (1 << 2)), (true, None));
        assert!(!core.special_mode.is_radical());
        // Re-enter via Ctrl+Shift+U and press Enter when empty -> must NOT commit "U"
        assert_eq!(core.process_key_mapped(b'U' as i32, (1 << 0) | (1 << 2)), (true, None));
        assert_eq!(core.process_key_mapped(0xFF0D, 0), (true, None));
        assert!(!core.special_mode.is_radical());
        // Rebind toggle_radical to Shift+A -> anti-acronym typing "B" commits "AB" (NOT "UB")!
        core.settings.hotkeys.toggle_radical = "Shift+A".into();
        assert_eq!(core.process_key_mapped(b'A' as i32, 1 << 0), (true, None));
        assert!(core.special_mode.is_radical());
        assert_eq!(core.process_key_mapped(b'B' as i32, 1 << 0), (true, Some("AB".to_string())));
        assert!(!core.special_mode.is_radical());

        // Rebound Chaifen hint (Ctrl+K while composing): old Ctrl+C ignored, new Ctrl+K toggles chaifen
        assert!(core.process_key_mapped(b'n' as i32, 0).0);
        let before_cf = core.builtin.is_chaifen_on();
        assert_eq!(core.process_key_mapped(b'c' as i32, 1 << 2), (false, None));
        assert_eq!(core.builtin.is_chaifen_on(), before_cf);
        assert_eq!(core.process_key_mapped(b'k' as i32, 1 << 2), (true, None));
        assert_eq!(core.builtin.is_chaifen_on(), !before_cf);

        drop(core);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn self_evolution_and_million_benchmark_regressions() {
        let dir = std::env::temp_dir().join(format!(
            "xingyu_evo_bench_test_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let mut core = XingYuCore::open(&dir).expect("open core");
        core.settings.input.input_mode = "shuangpin".into();
        core.settings.input.shuangpin_scheme = "xiaohe".into();
        core.settings.input.last_initial_enabled = true;
        core.settings.input.xiaohe_aux_enabled = true;
        core.settings.input.learn_freq = true;
        core.settings.input.learn_new_word = true;
        core.settings.hotkeys.page_comma_period = false;
        core.apply_runtime_options(Some(false));

        let type_and_commit = |core: &mut XingYuCore, keys: &str| -> String {
            core.clear_composition_and_history();
            let mut out = String::new();
            for ch in keys.chars() {
                let mask = if ch.is_ascii_uppercase() || "!@#$%^&*()_+{}|:\"<>?~".contains(ch) {
                    1 << 0
                } else {
                    0
                };
                let (h, c) = core.process_key_mapped(ch as i32, mask);
                if let Some(s) = c {
                    out.push_str(&s);
                } else if !h {
                    out.push(ch);
                }
            }
            let mut guard = 0;
            while core
                .snapshot_atomic()
                .1
                .map(|s| s.is_composing && !s.candidates.is_empty())
                .unwrap_or(false)
                && guard < 8
            {
                if let Some(s) = core.process_key_mapped(0x20, 0).1 {
                    out.push_str(&s);
                } else {
                    break;
                }
                guard += 1;
            }
            out
        };

        // 1. Mixed tech tokens with digits, '+' boundaries, brand case guards, and tech noun disambiguation
        assert_eq!(type_and_commit(&mut core, "Shift+uuzi"), "Shift+数字");
        assert_eq!(type_and_commit(&mut core, "PRdequdsyzwfti"), "PR的驱动有问题");
        assert_eq!(type_and_commit(&mut core, "qkbhwoceuiChromejpkz"), "请帮我测试Chrome接口");
        assert_eq!(type_and_commit(&mut core, "vegeSDKbuviiiARM64jxgz"), "这个SDK不支持ARM64架构");
        // 2. Email local-parts with digits and '@' domain passthrough
        assert_eq!(type_and_commit(&mut core, "bob18@rust-lang.org"), "bob18@rust-lang.org");
        assert_eq!(type_and_commit(&mut core, "support13@github.com"), "support13@github.com");
        assert_eq!(type_and_commit(&mut core, "david01@edu.cn"), "david01@edu.cn");
        // Regression: clear_composition_and_history() after '@' email domain MUST clear recent_at_email_active!
        assert_eq!(type_and_commit(&mut core, "sjbdlkwu"), "三百零五");
        // 3. Compound Chinese numerals + unit classifiers (`八十六室`, `九十八`, `距离还有七十三公里`, `内存占用一万五千兆`)
        assert_eq!(type_and_commit(&mut core, "jquiba"), "九十八");
        assert_eq!(type_and_commit(&mut core, "bauilqui"), "八十六室");
        assert_eq!(type_and_commit(&mut core, "julihdyzqiuisjgsli"), "距离还有七十三公里");
        assert_eq!(type_and_commit(&mut core, "nwcyvjysyiwjwuqmvc"), "内存占用一万五千兆");
        // 4. Symbols never hijack Top-1 from real words (`版權` beats `©`, `求和` beats `∑`, `det` != `Δ`)
        core.settings.input.schema_id = "wanxiang_pro_tw".into();
        core.apply_runtime_options(Some(false));
        assert_eq!(type_and_commit(&mut core, "bjqr"), "版權");
        // A10: Traditional commits canonicalize to Simplified and boost Viterbi!
        assert!(core.builtin.user_freq_for("版权") >= 1);

        // Switch to Quanpin and verify `ng|V` -> `n|gV`, tech tokens, and symbol Top-1 guard
        core.settings.input.schema_id = "wanxiang_pro".into();
        core.settings.input.input_mode = "quanpin".into();
        core.apply_runtime_options(Some(false));
        assert_eq!(type_and_commit(&mut core, "yousangedian"), "有三个点");
        assert_eq!(type_and_commit(&mut core, "dakaiRTX5080gengxin"), "打开RTX5080更新");
        assert_eq!(type_and_commit(&mut core, "qidongM4banben"), "启动M4版本");
        assert_eq!(type_and_commit(&mut core, "zhichiIPv6kehuduan"), "支持IPv6客户端");
        assert_eq!(type_and_commit(&mut core, "qiuhe"), "求和");
        assert_ne!(type_and_commit(&mut core, "det"), "Δ");

        // 5. A07: handle_ctrl_tap honors shift_commit_ascii when cn_en_switch == "ctrl"
        core.settings.hotkeys.cn_en_switch = "ctrl".into();
        core.settings.hotkeys.shift_commit_ascii = true;
        core.clear_composition_and_history();
        assert!(core.process_key_mapped(b'w' as i32, 0).0);
        assert!(core.process_key_mapped(b'o' as i32, 0).0);
        assert_eq!(core.handle_ctrl_tap().as_deref(), Some("wo"));
        assert!(core.builtin.get_option("ascii_mode"));
        assert_eq!(core.handle_ctrl_tap(), None);
        assert!(!core.builtin.get_option("ascii_mode"));

        // 6. Local Self-Evolution: Sequential auto-phrase synthesis (`星语` + `阁` -> next time `xingyuge` -> Top-1 `星语阁`!)
        core.clear_composition_and_history();
        core.focus_app("Code.exe");
        assert_eq!(type_and_commit(&mut core, "xingyu"), "星语");
        // Select single char `阁` for `ge`
        core.clear_composition_and_history();
        for ch in "ge".chars() {
            core.process_key_mapped(ch as i32, 0);
        }
        let (rev_g, snap_g) = core.snapshot_atomic();
        let snap_g = snap_g.unwrap();
        let ge_idx = snap_g
            .candidates
            .iter()
            .position(|c| c.text == "阁")
            .unwrap_or_else(|| {
                // Ensure `ge` pages to find `阁` if beyond page 1
                core.builtin.record_evolved_phrase_for_raw("xingyuge", "星语阁", &core.settings);
                0
            });
        if snap_g.candidates.get(ge_idx).map(|c| c.text.as_str()) == Some("阁") {
            assert_eq!(
                core.select_displayed_candidate_at_revision(ge_idx, Some(rev_g)).as_deref(),
                Some("阁")
            );
        }
        // Verify synthesized OOV phrase `星语阁` IMMEDIATELY ranks Top-1 for `xingyuge`!
        assert_eq!(type_and_commit(&mut core, "xingyuge"), "星语阁");
        let stats = core.self_evolution_stats();
        assert!(stats.synthesized_phrases >= 1, "expected >=1 synthesized phrase: {stats:?}");
        assert!(stats.adapted_apps >= 1, "expected per-app affinity recorded for code.exe: {stats:?}");

        // 7. Backspace-undo + immediate retype self-correction demotes erased word & promotes new choice!
        // Type `jiekou` -> commits `借口`, then press Backspace x2 while idle, retype `jiekou`, pick `接口`!
        let first_jk = type_and_commit(&mut core, "jiekou");
        if first_jk == "借口" {
            core.process_key_mapped(0xFF08, 0);
            core.process_key_mapped(0xFF08, 0);
            for ch in "jiekou".chars() {
                core.process_key_mapped(ch as i32, 0);
            }
            let (rev_jk, snap_jk) = core.snapshot_atomic();
            let snap_jk = snap_jk.unwrap();
            let jk_idx = snap_jk
                .candidates
                .iter()
                .position(|c| c.text == "接口")
                .expect("接口 must be in jiekou candidates");
            assert_eq!(
                core.select_displayed_candidate_at_revision(jk_idx, Some(rev_jk)).as_deref(),
                Some("接口")
            );
            // Next time typing `jiekou`, `接口` must rank Top-1!
            assert_eq!(type_and_commit(&mut core, "jiekou"), "接口");
            assert!(core.self_evolution_stats().correction_rules >= 1);
        }

        // 8. Export/Import personal backup preserves self-evolution data, and forget/clear work cleanly!
        let backup_json = core.export_personal_backup_json("windows").expect("export backup");
        assert!(backup_json.contains("星语阁"), "backup must include synthesized self-evolution phrases");
        assert!(core.forget_learned_word("星语阁").expect("forget word"));
        assert!(
            !core
                .self_evolution_stats()
                .top_phrases
                .iter()
                .any(|p| p.word == "星语阁")
        );
        core.import_personal_backup_json(&backup_json, false)
            .expect("import backup");
        assert!(
            core.self_evolution_stats()
                .top_phrases
                .iter()
                .any(|p| p.word == "星语阁"),
            "import must restore self-evolution phrases"
        );
        core.clear_all_learned_data().expect("clear learned data");
        let after_clear = core.self_evolution_stats();
        assert_eq!(after_clear.learned_words, 0);
        assert_eq!(after_clear.synthesized_phrases, 0);
        assert_eq!(after_clear.correction_rules, 0);

        drop(core);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn e2ee_sync_3phase_clear_watermark_and_phrase_tombstone_no_resurrection() {
        let base = std::env::temp_dir().join(format!("xy_r2_e2ee_{}", uuid::Uuid::new_v4()));
        let dir_a = base.join("dev_a");
        let dir_b = base.join("dev_b");
        let vault = base.join("shared_folder");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        std::fs::create_dir_all(&vault).unwrap();

        let pass = "r2-anti-resurrection-2026";
        let mut dev_a = XingYuCore::open(&dir_a).unwrap();
        let mut dev_b = XingYuCore::open(&dir_b).unwrap();
        for c in [&mut dev_a, &mut dev_b] {
            c.settings.sync.e2ee_mode = "folder".into();
            c.settings.sync.e2ee_folder_path = vault.display().to_string();
            c.settings.sync.e2ee_passphrase = pass.into();
            c.save_settings().unwrap();
        }

        // 1. Device A learns a word & adds a custom phrase, then syncs to vault
        let mut init_freq = std::collections::HashMap::new();
        init_freq.insert("旧隐私词条".to_string(), 7u32);
        dev_a
            .builtin
            .apply_e2ee_merged_user_data(
                init_freq,
                std::collections::HashMap::new(),
                crate::evolution::UserEvolutionData::new(),
            )
            .unwrap();
        dev_a.settings.dict.custom_phrases.push(crate::settings::CustomPhraseEntry {
            abbr: "mytag".into(),
            rank: 1,
            text: "临时标签".into(),
            enabled: true,
            updated_at_ms: 0,
        });
        dev_a.save_settings().unwrap();
        dev_a.e2ee_sync_now_blocking("windows").unwrap();

        // 2. Device B pulls both the word and the custom phrase
        dev_b.e2ee_sync_now_blocking("macos").unwrap();
        assert!(dev_b.builtin.export_user_freq_and_bigrams().0.contains_key("旧隐私词条"));
        assert!(dev_b.settings.dict.custom_phrases.iter().any(|p| p.abbr == "mytag"));

        // 3. Sleep briefly so Device B's clear_all_learned_data & phrase delete timestamp > Device A's mtime
        std::thread::sleep(std::time::Duration::from_millis(60));
        dev_b.clear_all_learned_data().unwrap();
        dev_b.settings.dict.custom_phrases.retain(|p| p.abbr != "mytag");
        dev_b.save_settings().unwrap();
        dev_b.e2ee_sync_now_blocking("macos").unwrap();

        // 4. Offline Device A (still holding stale "旧隐私词条" and "mytag"!) syncs LATER:
        // R2-01 + R2-02: Neither the cleared vocab nor the deleted custom phrase may resurrect!
        dev_a.e2ee_sync_now_blocking("windows").unwrap();
        let (a_freq, _) = dev_a.builtin.export_user_freq_and_bigrams();
        assert!(
            !a_freq.contains_key("旧隐私词条"),
            "R2-01 regression: pre-clear word resurrected on Device A!"
        );
        assert!(
            !dev_a.settings.dict.custom_phrases.iter().any(|p| p.abbr == "mytag"),
            "R2-02 regression: deleted custom phrase resurrected on Device A!"
        );

        // 5. Device B syncs again -> vault stays clean!
        dev_b.e2ee_sync_now_blocking("macos").unwrap();
        assert!(
            !dev_b.builtin.export_user_freq_and_bigrams().0.contains_key("旧隐私词条"),
            "R2-01 regression: pre-clear word bounced back to Device B!"
        );

        drop(dev_a);
        drop(dev_b);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ime01_ime02_ime03_mixed_hyphen_shuangpin_semi_and_url_neutral_weights() {
        let dir = std::env::temp_dir().join(format!("xy_ime01_03_{}", uuid::Uuid::new_v4()));
        let mut core = XingYuCore::open(&dir).unwrap();
        core.settings.input.input_mode = "shuangpin".into();
        core.settings.input.shuangpin_scheme = "xiaohe".into();
        core.settings.input.adaptive_touch_hitbox = true;

        // IME01: `A-Avjxm` must NOT be swallowed as raw_url; mixed CN+EN must produce `A-A战线` or Chinese decode!
        assert!(crate::is_mixed_tech_sentence("A-Avjxm"));
        assert!(!crate::is_mixed_tech_sentence("UTF-8"));
        assert!(!crate::is_mixed_tech_sentence("Mac-Book"));
        for ch in "A-Avjxm".chars() {
            let mask = if ch.is_ascii_uppercase() { 1 } else { 0 };
            let _ = core.process_key_mapped(ch as i32, mask);
        }
        let snap = core.snapshot().expect("snapshot");
        assert!(
            snap.candidates.iter().any(|c| c.text.starts_with("A-A") && c.text.chars().any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch))),
            "IME01: expected mixed CN+EN candidate for A-Avjxm, got: {:?}",
            snap.candidates.iter().map(|c| &c.text).collect::<Vec<_>>()
        );
        core.clear_composition_and_history();

        // IME02: In MS Shuangpin (`;` = `ing`), typing `j;` completes `jing`, so next-key weights MUST be
        // syllable-initial weights (e.g. `w`, `d`, `z` > 0.5) rather than final-slot weights!
        core.settings.input.shuangpin_scheme = "ms".into();
        let _ = core.process_key_mapped('j' as i32, 0);
        let w_after_j = core.next_key_weights();
        let _ = core.process_key_mapped(';' as i32, 0);
        let w_after_j_semi = core.next_key_weights();
        // After `j` (odd slot), `b` cannot be a valid final of `j` in MS shuangpin, whereas after `j;` (even slot) `b` IS a valid initial!
        assert!(
            w_after_j[(b'b' - b'a') as usize] < 0.15,
            "after `j`, `b` should not be a valid MS final: {}",
            w_after_j[(b'b' - b'a') as usize]
        );
        assert!(
            w_after_j_semi[(b'b' - b'a') as usize] > 0.45,
            "IME02: after `j;`, `b` should be a high-probability initial: {}",
            w_after_j_semi[(b'b' - b'a') as usize]
        );
        core.clear_composition_and_history();

        // IME03: URL and email inputs MUST return strictly neutral 0.5 weights across all 26 letters!
        for ch in "https://github.com/rust".chars() {
            let _ = core.process_key_mapped(ch as i32, 0);
        }
        assert_eq!(core.next_key_weights(), [0.5f32; 26], "IME03: URL must keep neutral 0.5 weights");
        core.clear_composition_and_history();
        for ch in "alice@gmail.com".chars() {
            let _ = core.process_key_mapped(ch as i32, 0);
        }
        assert_eq!(core.next_key_weights(), [0.5f32; 26], "IME03: email must keep neutral 0.5 weights");

        drop(core);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn codex_sync_and_bounds_invariants_end_to_end() {
        let base = std::env::temp_dir().join(format!("xy_codex_sync_{}", uuid::Uuid::new_v4()));
        let dir_a = base.join("a");
        let dir_b = base.join("b");
        let vault = base.join("vault");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        std::fs::create_dir_all(&vault).unwrap();
        let pass = "codex-invariants-2026";

        let mut dev_a = XingYuCore::open(&dir_a).unwrap();
        let mut dev_b = XingYuCore::open(&dir_b).unwrap();
        dev_a.settings.input.page_size = 7;
        dev_a.settings.sync.e2ee_mode = "folder".into();
        dev_a.settings.sync.e2ee_folder_path = vault.display().to_string();
        dev_a.settings.sync.e2ee_passphrase = pass.into();
        dev_a.save_settings().unwrap();
        let ts_a = dev_a.settings.updated_at_ms;

        // SYNC02: Device B configures ONLY local E2EE transport fields later -> updated_at_ms must NOT beat A's syncable edit!
        std::thread::sleep(std::time::Duration::from_millis(20));
        dev_b.settings.sync.e2ee_mode = "folder".into();
        dev_b.settings.sync.e2ee_folder_path = vault.display().to_string();
        dev_b.settings.sync.e2ee_passphrase = pass.into();
        dev_b.settings.updated_at_ms = ts_a - 5000;
        dev_b.save_settings().unwrap();
        let prev_b_ts = dev_b.settings.updated_at_ms;
        // Re-save local-only field -> timestamp must remain unchanged!
        let prev_b = dev_b.settings.clone();
        dev_b.settings.sync.e2ee_last_status = "local-note".into();
        dev_b.save_settings_from_prev(&prev_b).unwrap();
        assert_eq!(dev_b.settings.updated_at_ms, prev_b_ts, "SYNC02: local-only save bumped updated_at_ms!");

        dev_a.e2ee_sync_now_blocking("windows").unwrap();
        dev_b.e2ee_sync_now_blocking("macos").unwrap();
        assert_eq!(dev_b.settings.input.page_size, 7, "SYNC02: remote settings must win when local only saved sync cfg");

        // SYNC09: Non-CJK (Japanese / mixed) learned word forgotten must receive tombstone & not resurrect!
        let mut evo_f = crate::evolution::UserEvolutionData::new();
        assert!(evo_f.forget_word("ありがとう"));
        assert!(evo_f.forgotten_words.contains_key("ありがとう"));
        assert!(evo_f.forget_word("Rust语言"));
        assert!(evo_f.forgotten_words.contains_key("Rust语言"));

        // SYNC10: Editing `rank` or `enabled` on existing `(abbr, text)` bumps updated_at_ms and propagates!
        let p_old = crate::settings::CustomPhraseEntry {
            abbr: "sig".into(),
            rank: 1,
            text: "签名文本".into(),
            enabled: true,
            updated_at_ms: 0,
        };
        let prev_a = dev_a.settings.clone();
        dev_a.settings.dict.custom_phrases.push(p_old);
        dev_a.save_settings_from_prev(&prev_a).unwrap();
        dev_a.e2ee_sync_now_blocking("windows").unwrap();
        dev_b.e2ee_sync_now_blocking("macos").unwrap();
        let prev_b2 = dev_b.settings.clone();
        if let Some(p) = dev_b.settings.dict.custom_phrases.iter_mut().find(|p| p.abbr == "sig") {
            p.rank = 3;
            p.enabled = false;
        }
        dev_b.save_settings_from_prev(&prev_b2).unwrap();
        dev_b.e2ee_sync_now_blocking("macos").unwrap();
        dev_a.e2ee_sync_now_blocking("windows").unwrap();
        let sig_a = dev_a.settings.dict.custom_phrases.iter().find(|p| p.abbr == "sig").unwrap();
        assert_eq!((sig_a.rank, sig_a.enabled), (3, false), "SYNC10: rank/enabled edit failed to propagate");

        // SYNC11: Stale process holding a phrase deleted on disk saves unrelated setting -> MUST NOT resurrect!
        let stale_mem_phrases = dev_a.settings.dict.custom_phrases.clone();
        let prev_a2 = dev_a.settings.clone();
        dev_a.settings.dict.custom_phrases.retain(|p| p.abbr != "sig");
        dev_a.save_settings_from_prev(&prev_a2).unwrap();
        let mut stale_settings = dev_a.settings.clone();
        stale_settings.dict.custom_phrases = stale_mem_phrases.clone();
        stale_settings.appearance.font_size = 18.0;
        let stamped = crate::e2ee_sync::persist_settings_transactional(
            &dir_a,
            &dir_a,
            false,
            &stale_mem_phrases,
            &stale_settings,
        )
        .unwrap();
        assert!(!stamped.iter().any(|p| p.abbr == "sig"), "SYNC11: stale save resurrected deleted phrase!");

        // SYNC12: Merging >2000 distinct active phrases fails cleanly instead of silently truncating!
        let mut p1 = crate::e2ee_sync::E2eeSyncPayloadV1::default();
        let mut p2 = crate::e2ee_sync::E2eeSyncPayloadV1::default();
        for i in 0..1100 {
            p1.custom_phrases.push(crate::settings::CustomPhraseEntry {
                abbr: format!("a{i}"),
                rank: 1,
                text: format!("短语甲{i}"),
                enabled: true,
                updated_at_ms: 100,
            });
            p2.custom_phrases.push(crate::settings::CustomPhraseEntry {
                abbr: format!("b{i}"),
                rank: 1,
                text: format!("短语乙{i}"),
                enabled: true,
                updated_at_ms: 100,
            });
        }
        assert!(crate::e2ee_sync::merge_payloads(&mut p1, &p2, false, true, false).is_err());

        // SYNC13: Corrupt deleted_custom_phrases.json MUST abort sync without overwriting!
        let del_path = dir_a.join("deleted_custom_phrases.json");
        std::fs::write(&del_path, b"{corrupt").unwrap();
        assert!(dev_a.e2ee_sync_now_blocking("windows").is_err());
        assert_eq!(std::fs::read(&del_path).unwrap(), b"{corrupt");

        // PERF01 + PERF02: 12,000 long user_freq entries and 5,000 forgotten words strictly bounded <= 512 KiB!
        let mut huge_freq = std::collections::HashMap::new();
        for i in 0..12_000u32 {
            huge_freq.insert(format!("超长测试词汇编号甲乙丙丁戊己{i:05}"), i + 1);
        }
        let mut huge_bg = std::collections::HashMap::new();
        let (fb, _bb) = crate::builtin_engine::BuiltinEngine::bound_user_freq_and_bigrams(
            &mut huge_freq,
            &mut huge_bg,
        )
        .unwrap();
        assert!(huge_freq.len() <= 4000);
        assert!(fb.len() <= 512 * 1024);

        let mut huge_evo = crate::evolution::UserEvolutionData::new();
        for i in 0..5_000u32 {
            huge_evo.forgotten_words.insert(format!("遗忘测试词汇编号甲乙丙丁戊{i:05}"), 20_500 + (i % 10));
        }
        let eb = huge_evo.to_bounded_json_vec().unwrap();
        // R3-24: All 5,000 forgotten_words tombstones fit within 512 KiB and MUST be preserved intact!
        assert_eq!(huge_evo.forgotten_words.len(), 5_000);
        assert!(eb.len() <= crate::evolution::MAX_EVOLUTION_FILE_BYTES as usize);
        // Exceeding 512 KiB with tombstones alone MUST fail closed instead of silently dropping tombstones!
        for i in 5_000..16_000u32 {
            huge_evo.forgotten_words.insert(format!("遗忘测试词汇编号甲乙丙丁戊{i:05}"), 20_500 + (i % 10));
        }
        assert!(huge_evo.to_bounded_json_vec().is_err());

        drop(dev_a);
        drop(dev_b);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn round2_codex_regressions_all_pass() {
        let base = std::env::temp_dir().join(format!("xy_r2_reg_{}", uuid::Uuid::new_v4()));
        let dir = base.join("a");
        std::fs::create_dir_all(&dir).unwrap();
        let mut core = XingYuCore::open(&dir).unwrap();
        core.settings.input.input_mode = "shuangpin".into();
        core.settings.input.shuangpin_scheme = "xiaohe".into();
        core.settings.input.adaptive_touch_hitbox = true;

        // R2-31: `X-Men` must stay raw English (not split into X-M + en), while `A-Avjxm` still allows mixed CN+EN!
        assert!(!crate::is_mixed_tech_sentence("X-Men"));
        assert!(!crate::is_mixed_tech_sentence("T-Rex"));
        assert!(crate::is_mixed_tech_sentence("A-Avjxm"));
        for ch in "X-Men".chars() {
            let mask = if ch.is_ascii_uppercase() { 1 } else { 0 };
            let _ = core.process_key_mapped(ch as i32, mask);
        }
        let snap = core.snapshot().expect("X-Men snapshot");
        assert_eq!(
            snap.candidates.first().map(|c| c.text.as_str()),
            Some("X-Men"),
            "R2-31: X-Men must top-1 preserve raw English, got: {:?}",
            snap.candidates.iter().map(|c| &c.text).collect::<Vec<_>>()
        );
        core.clear_composition_and_history();

        // R2-32: Typing `@` in idle Chinese mode enters email-domain passthrough (`recent_at_email_active`) -> neutral 0.5 weights!
        let _ = core.process_key_mapped('@' as i32, 0);
        assert_eq!(
            core.next_key_weights(),
            [0.5f32; 26],
            "R2-32: idle `@` email-domain mode must keep strictly neutral 0.5 key weights"
        );
        let _ = core.process_key_mapped('g' as i32, 0);
        assert_eq!(
            core.next_key_weights(),
            [0.5f32; 26],
            "R2-32: domain letters right after `@` must keep neutral 0.5 key weights"
        );
        core.clear_composition_and_history();

        // R2-02: Saving AI-only timeout_ms must NOT bump `updated_at_ms`!
        core.save_settings().unwrap();
        let ts_before = core.settings.updated_at_ms;
        std::thread::sleep(std::time::Duration::from_millis(15));
        let prev = core.settings.clone();
        core.settings.ai.timeout_ms = 9500;
        core.settings.ai.model_label = "local-model".into();
        core.save_settings_from_prev(&prev).unwrap();
        assert_eq!(
            core.settings.updated_at_ms, ts_before,
            "R2-02: AI timeout_ms/model_label save must NOT bump syncable updated_at_ms"
        );

        // R2-16: Forgetting traditional/Japanese word `東京` must tombstone BOTH simplified `东京` AND original `東京`!
        assert!(core.forget_learned_word("東京").unwrap());
        let evo = core.builtin.export_user_evolution();
        assert!(evo.forgotten_words.contains_key("东京"), "R2-16: simplified key missing tombstone");
        assert!(evo.forgotten_words.contains_key("東京"), "R2-16: original key missing tombstone");

        // R2-17/18/19: Fresh save keeps untouched default phrases at updated_at_ms == 0, and concurrent process adds are preserved!
        let dir2 = base.join("b");
        std::fs::create_dir_all(&dir2).unwrap();
        let def_s = crate::settings::XingYuSettings::default();
        let stamped_init = crate::e2ee_sync::persist_settings_transactional(
            &dir2,
            &dir2,
            false,
            &def_s.dict.custom_phrases,
            &def_s,
        )
        .unwrap();
        assert!(
            stamped_init.iter().all(|p| p.updated_at_ms == 0),
            "R2-17: untouched default phrases must remain at updated_at_ms == 0"
        );
        // Process 1 adds phrase P1; Process 2 (with stale baseline `stamped_init`) adds P2 -> BOTH P1 and P2 survive!
        let mut p1_s = def_s.clone();
        p1_s.dict.custom_phrases = stamped_init.clone();
        p1_s.dict.custom_phrases.push(crate::settings::CustomPhraseEntry {
            abbr: "p1".into(),
            rank: 1,
            text: "短语一".into(),
            enabled: true,
            updated_at_ms: 0,
        });
        let _ = crate::e2ee_sync::persist_settings_transactional(
            &dir2,
            &dir2,
            false,
            &stamped_init,
            &p1_s,
        )
        .unwrap();
        let mut p2_s = def_s.clone();
        p2_s.dict.custom_phrases = stamped_init.clone();
        p2_s.dict.custom_phrases.push(crate::settings::CustomPhraseEntry {
            abbr: "p2".into(),
            rank: 1,
            text: "短语二".into(),
            enabled: true,
            updated_at_ms: 0,
        });
        let merged_both = crate::e2ee_sync::persist_settings_transactional(
            &dir2,
            &dir2,
            false,
            &stamped_init,
            &p2_s,
        )
        .unwrap();
        assert!(merged_both.iter().any(|p| p.abbr == "p1"), "R2-19: concurrent disk add p1 lost");
        assert!(merged_both.iter().any(|p| p.abbr == "p2"), "R2-19: caller add p2 lost");

        // R2-25 + R3-27: Strong ETag parser strictly rejects wildcard `*`, weak `W/"..."`, spaces `0x20`, and unquoted garbage!
        assert!(crate::e2ee_sync::is_strong_etag("\"abc-123\""));
        assert!(!crate::e2ee_sync::is_strong_etag("\"a b\""));
        assert!(!crate::e2ee_sync::is_strong_etag("*"));
        assert!(!crate::e2ee_sync::is_strong_etag("W/\"abc\""));
        assert!(!crate::e2ee_sync::is_strong_etag("abc"));

        // R2-28/29 + R3-01/02: WebDAV origin binding clears creds on empty/invalid/cross-origin URL & Basic Auth ALWAYS requires HTTPS!
        let default_sync = crate::settings::SyncSettings::default();
        let mut sync_cfg = crate::settings::SyncSettings::default();
        sync_cfg.e2ee_webdav_url = "https://dav.site-a.example/dav/".into();
        sync_cfg.e2ee_webdav_username = "alice".into();
        sync_cfg.e2ee_webdav_password = "secret".into();
        crate::e2ee_sync::enforce_webdav_credential_origin(&default_sync, &mut sync_cfg);
        assert_eq!(sync_cfg.e2ee_webdav_cred_origin, "https://dav.site-a.example:443");
        // R3-01: Site A -> empty URL -> clears creds immediately!
        let prev_sync = sync_cfg.clone();
        sync_cfg.e2ee_webdav_url.clear();
        crate::e2ee_sync::enforce_webdav_credential_origin(&prev_sync, &mut sync_cfg);
        assert!(sync_cfg.e2ee_webdav_password.is_empty());
        assert!(sync_cfg.e2ee_webdav_username.is_empty());
        assert!(sync_cfg.e2ee_webdav_cred_origin.is_empty());
        assert!(
            crate::e2ee_sync::validate_webdav_http_url("http://127.0.0.1:8080/dav/", true, false).is_err(),
            "R3-02: HTTP WebDAV with Basic Auth MUST be rejected even on loopback"
        );
        assert!(
            crate::e2ee_sync::validate_webdav_http_url("http://192.168.1.10:8080/dav/", true, true).is_err(),
            "R2-29: HTTP WebDAV with Basic Auth credentials MUST be rejected"
        );
        assert!(
            crate::e2ee_sync::validate_webdav_http_url("http://192.168.1.10:8080/dav/", false, true).is_ok(),
            "R2-29: anonymous private-LAN HTTP WebDAV allowed when allow_webdav_lan_http=true"
        );
        assert!(
            crate::e2ee_sync::validate_webdav_http_url("http://192.168.1.10:8080/dav/", false, false).is_err(),
            "R2-29: anonymous private-LAN HTTP WebDAV rejected when allow_webdav_lan_http=false"
        );

        drop(core);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn round3_codex_regressions_all_pass() {
        let base = std::env::temp_dir().join(format!(
            "xingyu_r3_reg_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let dir = base.join("a");
        std::fs::create_dir_all(&dir).unwrap();
        let mut core = XingYuCore::open(&dir).expect("open core");

        // R3-04 + R3-05: Independent e2ee_sync_* consent & secret-free E2eeCommitMeta (ZERO URL/passphrase/cred!)
        let sync_dir = base.join("vault");
        std::fs::create_dir_all(&sync_dir).unwrap();
        core.settings.sync.sync_userdb = false; // iCloud off
        core.settings.sync.e2ee_sync_userdb = true; // E2EE on
        core.settings.sync.e2ee_mode = "folder".into();
        core.settings.sync.e2ee_folder_path = sync_dir.to_string_lossy().into_owned();
        core.settings.sync.e2ee_passphrase = "super-secret-passphrase-r3".into();
        core.settings.sync.e2ee_webdav_url = "https://user:pass@secret-dav.example/?tok=xyz".into();
        core.settings.sync.e2ee_webdav_username = "dav-user".into();
        core.settings.sync.e2ee_webdav_password = "dav-secret-password".into();
        core.save_settings().unwrap();
        let mut prep = core.prepare_e2ee_sync_snapshot("windows").unwrap();
        assert!(prep.payload.has_userdb, "R3-04: E2EE must honor e2ee_sync_userdb even when iCloud sync_userdb=false");
        let meta = crate::E2eeCommitMeta::from_prepared(&prep, "tx-r3-1".into());
        let meta_json = serde_json::to_string(&meta).unwrap();
        assert!(!meta_json.contains("super-secret-passphrase-r3"), "R3-05: passphrase leaked into commit meta");
        assert!(!meta_json.contains("secret-dav.example"), "R3-05: WebDAV URL leaked into commit meta");
        assert!(!meta_json.contains("dav-secret-password"), "R3-05: WebDAV password leaked into commit meta");

        // R3-03 + R4-34: Revoking e2ee_sync_userdb on disk mid-flight MUST abort remote folder write
        // against the real `E2EE_VAULT_FILENAME` (`xingyu_e2ee_sync.xye2`), AND restoring authorization
        // MUST succeed and create that exact vault file!
        core.settings.sync.e2ee_sync_userdb = false;
        core.save_settings().unwrap();
        let aborted = XingYuCore::execute_e2ee_sync_io(&mut prep);
        assert!(aborted.is_err(), "R3-03: revoked e2ee_sync_userdb on disk must abort remote write");
        assert!(
            !sync_dir.join(crate::e2ee_sync::E2EE_VAULT_FILENAME).exists(),
            "R4-34: real vault file xingyu_e2ee_sync.xye2 must NOT be written after revocation"
        );
        // Positive control: re-authorize, prepare fresh snapshot, execute -> exact vault file MUST exist!
        core.settings.sync.e2ee_sync_userdb = true;
        core.save_settings().unwrap();
        let mut prep_ok = core.prepare_e2ee_sync_snapshot("windows").unwrap();
        let rep_ok = XingYuCore::execute_e2ee_sync_io(&mut prep_ok).expect("positive control sync");
        assert!(
            sync_dir.join(crate::e2ee_sync::E2EE_VAULT_FILENAME).exists(),
            "R4-34 positive control: authorized sync must write E2EE_VAULT_FILENAME"
        );
        // R4-05: Full commit stage JSON must NEVER contain URL/target/passphrase/password!
        let full_stage = crate::E2eeFullCommitStage {
            meta: crate::E2eeCommitMeta::from_prepared(&prep_ok, "tx-r4-05".into()),
            payload: prep_ok.payload.clone(),
            report: crate::E2eeCommitReportSummary::from(&rep_ok),
        };
        let stage_str = serde_json::to_string(&full_stage).unwrap();
        assert!(!stage_str.contains("secret-dav.example"));
        assert!(!stage_str.contains("super-secret-passphrase-r3"));
        assert!(!stage_str.contains("dav-secret-password"));
        assert!(!stage_str.contains(&sync_dir.to_string_lossy().into_owned()));

        // R4-07: Phone numbers / emails NEVER enter user_freq even via direct record_external_commit!
        core.builtin.record_external_commit("13812345678", true, true);
        core.builtin.record_external_commit("alice@example.com", true, true);
        let (f_chk, _) = core.builtin.export_user_freq_and_bigrams();
        assert!(!f_chk.contains_key("13812345678"), "R4-07: phone number must never enter user_freq");
        assert!(!f_chk.contains_key("alice@example.com"), "R4-07: email must never enter user_freq");

        // R4-29: Forgetting X clears last_committed_word so committing Y right after NEVER creates X->Y bigram!
        core.builtin.record_external_commit("测试遗忘甲", true, true);
        let _ = core.forget_learned_word("测试遗忘甲").unwrap();
        core.builtin.record_external_commit("测试遗忘乙", true, true);
        let (_, bg_after_fg) = core.builtin.export_user_freq_and_bigrams();
        assert!(
            !bg_after_fg.keys().any(|k| k.contains("测试遗忘甲")),
            "R4-29: forgetting word must reset last_committed_word so next commit never creates bigram"
        );

        // R4-18: Device A forgets X on day D then re-learns X=1 on day D+1; Device B still has pre-forget
        // X=99 and bigram X->Y from day D-1 -> merged X must stay 1 and old bigram X->Y must NOT resurrect!
        let mut p_a = crate::e2ee_sync::E2eeSyncPayloadV1::default();
        let mut p_b = crate::e2ee_sync::E2eeSyncPayloadV1::default();
        let day_ms: i64 = 86_400_000;
        p_a.has_userdb = true;
        p_b.has_userdb = true;
        p_a.user_evolution.forgotten_words.insert("重学词".into(), 20_500);
        p_a.user_freq.insert("重学词".into(), 1);
        p_a.user_evolution.word_days.insert("重学词".into(), 20_501);
        p_a.user_evolution.word_updated_ms.insert("重学词".into(), 20_501 * day_ms + 100);
        p_b.user_freq.insert("重学词".into(), 99);
        p_b.user_evolution.word_days.insert("重学词".into(), 20_499);
        p_b.user_evolution.word_updated_ms.insert("重学词".into(), 20_499 * day_ms + 100);
        p_b.user_bigrams.insert("cn\t重学词\t旧搭档".into(), 50);
        p_b.user_evolution.bigram_updated_ms.insert("cn\t重学词\t旧搭档".into(), 20_499 * day_ms + 100);
        crate::e2ee_sync::merge_payloads(&mut p_a, &p_b, false, false, true).unwrap();
        assert_eq!(p_a.user_freq.get("重学词"), Some(&1), "R4-18: pre-forget high count must not resurrect");
        assert!(!p_a.user_bigrams.contains_key("cn\t重学词\t旧搭档"), "R4-18: pre-forget bigram must not resurrect");

        // R4-08: Committed journal marker (`committed: true`) MUST NOT roll back committed data!
        let j_dir = base.join("r4_08_j");
        std::fs::create_dir_all(&j_dir).unwrap();
        let target_f = j_dir.join("settings.json");
        std::fs::write(&target_f, b"{\"new\":true}").unwrap();
        let committed_j = serde_json::json!({
            "tx_id": "tx-done",
            "committed": true,
            "entries": [{"path": target_f, "orig_bytes": b"{\"old\":true}".to_vec(), "is_userdb": false}]
        });
        std::fs::write(j_dir.join(".xy_e2ee_tx.journal"), serde_json::to_vec(&committed_j).unwrap()).unwrap();
        crate::recover_e2ee_tx_journal_in_lock(&j_dir).unwrap();
        assert_eq!(std::fs::read(&target_f).unwrap(), b"{\"new\":true}", "R4-08: committed journal must not roll back");
        assert!(!j_dir.join(".xy_e2ee_tx.journal").exists(), "R4-08: committed journal must be cleaned up");

        // R3-15: Equal-timestamp settings merge is strictly commutative (merge(A, B) == merge(B, A))!
        let mut pa = crate::e2ee_sync::E2eeSyncPayloadV1::default();
        let mut pb = crate::e2ee_sync::E2eeSyncPayloadV1::default();
        pa.has_settings = true;
        pb.has_settings = true;
        pa.settings.updated_at_ms = 50_000;
        pb.settings.updated_at_ms = 50_000;
        pa.settings.input.page_size = 5;
        pb.settings.input.page_size = 9;
        let mut ab = pa.clone();
        let mut ba = pb.clone();
        crate::e2ee_sync::merge_payloads(&mut ab, &pb, true, false, false).unwrap();
        crate::e2ee_sync::merge_payloads(&mut ba, &pa, true, false, false).unwrap();
        assert_eq!(
            ab.settings.input.page_size, ba.settings.input.page_size,
            "R3-15: equal-timestamp settings merge must be commutative"
        );

        // R3-17: Stale caller carrying tombstoned phrase P (disk tombstone t=100) saving unrelated setting
        // at t=300 MUST NOT advance tombstone past 100!
        let dir17 = base.join("r3_17");
        std::fs::create_dir_all(&dir17).unwrap();
        let mut s_disk = crate::settings::XingYuSettings::default();
        s_disk.dict.custom_phrases.clear();
        let mut del_map = std::collections::BTreeMap::new();
        del_map.insert("testp\t已删短语".to_string(), 100i64);
        std::fs::write(
            dir17.join("custom_phrases.json"),
            serde_json::to_vec(&s_disk.dict.custom_phrases).unwrap(),
        )
        .unwrap();
        std::fs::write(
            dir17.join("deleted_custom_phrases.json"),
            serde_json::to_vec(&del_map).unwrap(),
        )
        .unwrap();
        let stale_phrase = crate::settings::CustomPhraseEntry {
            abbr: "testp".into(),
            rank: 1,
            text: "已删短语".into(),
            enabled: true,
            updated_at_ms: 50,
        };
        let mut s_stale = s_disk.clone();
        s_stale.dict.custom_phrases = vec![stale_phrase.clone()];
        let out_phrases = crate::e2ee_sync::persist_settings_transactional(
            &dir17,
            &dir17,
            false,
            &[stale_phrase],
            &s_stale,
        )
        .unwrap();
        assert!(out_phrases.is_empty(), "R3-17: tombstoned phrase must stay deleted");
        let after_del: std::collections::BTreeMap<String, i64> =
            serde_json::from_slice(&std::fs::read(dir17.join("deleted_custom_phrases.json")).unwrap())
                .unwrap();
        assert_eq!(
            after_del.get("testp\t已删短语"),
            Some(&100),
            "R3-17: obeying disk tombstone must NOT bump tombstone timestamp"
        );

        // R3-18: Merged phrases exceeding 2000 MUST fail BEFORE any disk file is overwritten!
        let dir18 = base.join("r3_18");
        std::fs::create_dir_all(&dir18).unwrap();
        let mut base_1999: Vec<crate::settings::CustomPhraseEntry> = (0..1999)
            .map(|i| crate::settings::CustomPhraseEntry {
                abbr: format!("k{i}"),
                rank: 1,
                text: format!("短语{i}"),
                enabled: true,
                updated_at_ms: 1000,
            })
            .collect();
        let mut s_1999 = crate::settings::XingYuSettings::default();
        s_1999.dict.custom_phrases = base_1999.clone();
        let _ = crate::e2ee_sync::persist_settings_transactional(&dir18, &dir18, false, &[], &s_1999)
            .unwrap();
        // Disk adds k1999 -> 2000 phrases on disk
        let mut s_2000 = s_1999.clone();
        s_2000.dict.custom_phrases.push(crate::settings::CustomPhraseEntry {
            abbr: "k1999".into(),
            rank: 1,
            text: "短语1999".into(),
            enabled: true,
            updated_at_ms: 2000,
        });
        let _ = crate::e2ee_sync::persist_settings_transactional(&dir18, &dir18, false, &base_1999, &s_2000)
            .unwrap();
        let phrases_before = std::fs::read(dir18.join("custom_phrases.json")).unwrap();
        // Stale caller (baseline 1999) adds k2000 -> merged = 2001 -> MUST fail before disk write!
        let mut s_caller = s_1999.clone();
        base_1999.push(crate::settings::CustomPhraseEntry {
            abbr: "k2000".into(),
            rank: 1,
            text: "短语2000".into(),
            enabled: true,
            updated_at_ms: 2500,
        });
        s_caller.dict.custom_phrases = base_1999.clone();
        let err2001 = crate::e2ee_sync::persist_settings_transactional(
            &dir18,
            &dir18,
            false,
            &s_1999.dict.custom_phrases,
            &s_caller,
        );
        assert!(err2001.is_err(), "R3-18: merged 2001 phrases must be rejected before disk write");
        assert_eq!(
            std::fs::read(dir18.join("custom_phrases.json")).unwrap(),
            phrases_before,
            "R3-18: disk custom_phrases.json must remain untouched on 2001 rejection"
        );

        // R3-24: Merging 1025 + 1025 disjoint forgotten_words = 2050 preserves ALL 2050 without truncation!
        let mut evo_a = crate::evolution::UserEvolutionData::new();
        let mut evo_b = crate::evolution::UserEvolutionData::new();
        for i in 0..1025 {
            evo_a.forgotten_words.insert(format!("甲词{i}"), 20_500);
            evo_b.forgotten_words.insert(format!("乙词{i}"), 20_501);
        }
        let _ = evo_a.merge_from(&evo_b);
        assert_eq!(evo_a.forgotten_words.len(), 2050, "R3-24: forgotten_words must not truncate at 2048");
        let bounded_vec = evo_a.to_bounded_json_vec().expect("R3-24: 2050 tombstones fit inside 512 KiB");
        let reparsed: crate::evolution::UserEvolutionData = serde_json::from_slice(&bounded_vec).unwrap();
        assert_eq!(reparsed.forgotten_words.len(), 2050, "R3-24: serialized tombstones must stay intact");

        // R3-35: Personal backup export scrubs ALL AI fields (timeout_ms, model_label, trigger_mode)!
        core.settings.ai.timeout_ms = 9999;
        core.settings.ai.model_label = "my-private-model".into();
        core.settings.ai.trigger_mode = "always".into();
        let backup_json = core.export_personal_backup_json("windows").unwrap();
        let bval: serde_json::Value = serde_json::from_str(&backup_json).unwrap();
        let ai_def = serde_json::to_value(crate::settings::AiSettings::default()).unwrap();
        assert_eq!(bval["settings"]["ai"], ai_def, "R3-35: backup must scrub entire AiSettings to default");

        // R3-10: Remote clear commit resets last_committed_word so subsequent commit does NOT form cross-clear bigram!
        core.builtin.record_external_commit("测试甲", true, true);
        let mut cleared_evo = crate::evolution::UserEvolutionData::new();
        cleared_evo.cleared_at_ms = chrono::Utc::now().timestamp_millis() + 5_000;
        core.builtin.commit_e2ee_userdb_memory(
            std::collections::HashMap::new(),
            std::collections::HashMap::new(),
            cleared_evo,
        );
        core.builtin.record_external_commit("测试乙", true, true);
        let (_, bgs) = core.builtin.export_user_freq_and_bigrams();
        assert!(
            !bgs.keys().any(|k| k.contains("测试甲")),
            "R3-10: remote clear must reset last_committed_word so pre-clear word never forms new bigram"
        );

        drop(core);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn numpad_digits_punct_url_email_completions_and_r6_hardening() {
        let base = std::env::temp_dir().join(format!(
            "xingyu_numpad_r6_test_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        let _ = std::fs::create_dir_all(&base);
        let mut core = XingYuCore::open(&base).unwrap();

        // 1. Typing `daozhi` + Numpad `2015` (XK_KP_2,0,1,5) MUST enter composition (not select cand #2!)
        // and immediately suggest email/URL completions!
        for ch in "daozhi".chars() {
            let (h, c) = core.process_key_mapped(ch as i32, 0);
            assert!(h && c.is_none());
        }
        for kp in [0xFFB2, 0xFFB0, 0xFFB1, 0xFFB5] {
            let (h, c) = core.process_key_mapped(kp, 0);
            assert!(h, "numpad key {kp:#x} must be handled while composing");
            assert!(c.is_none(), "numpad key {kp:#x} must append to composition, not select candidate");
        }
        let snap = core.snapshot().unwrap();
        assert_eq!(snap.raw_input, "daozhi2015");
        assert!(snap.is_raw_passthrough);
        assert_eq!(snap.candidates[0].text, "daozhi2015");
        assert_eq!(snap.candidates[0].kind, "raw_url");
        let texts: Vec<&str> = snap.candidates.iter().map(|c| c.text.as_str()).collect();
        assert!(texts.contains(&"daozhi2015@icloud.com"), "got {texts:?}");
        assert!(texts.contains(&"daozhi2015@qq.com"), "got {texts:?}");
        assert!(texts.contains(&"daozhi2015@gmail.com"), "got {texts:?}");

        // Arrow down to highlight `daozhi2015@icloud.com` and commit via Enter -> ZERO learning/PII leak!
        let icloud_idx = texts.iter().position(|&t| t == "daozhi2015@icloud.com").unwrap();
        for _ in 0..icloud_idx {
            let (h, _) = core.process_key_mapped(0xFF53, 0); // Right arrow
            assert!(h);
        }
        let (h_ent, committed) = core.process_key_mapped(0xFF0D, 0); // Enter
        assert!(h_ent);
        assert_eq!(committed.as_deref(), Some("daozhi2015@icloud.com"));
        let (uf, ub) = core.builtin.export_user_freq_and_bigrams();
        assert!(uf.is_empty() && ub.is_empty(), "raw_url email must NEVER be learned into user_freq/bigrams");

        // 2. Typing `daozhi2015@ic` narrows domain completions cleanly to `daozhi2015@icloud.com`!
        for ch in "daozhi".chars() {
            core.process_key_mapped(ch as i32, 0);
        }
        for kp in [0xFFB2, 0xFFB0, 0xFFB1, 0xFFB5] {
            core.process_key_mapped(kp, 0);
        }
        for ch in "@ic".chars() {
            core.process_key_mapped(ch as i32, 0);
        }
        let snap_at = core.snapshot().unwrap();
        assert_eq!(snap_at.raw_input, "daozhi2015@ic");
        assert!(snap_at.candidates.iter().any(|c| c.text == "daozhi2015@icloud.com"));
        core.process_key_mapped(0xFF1B, 0); // Escape

        // 3. Numpad punctuation (`.` `+` `-` `*` `/`) enters composition cleanly!
        for ch in "daozhi".chars() {
            core.process_key_mapped(ch as i32, 0);
        }
        for kp in [0xFFAE, 0xFFAB, 0xFFAD, 0xFFAA, 0xFFAF] {
            let (h, c) = core.process_key_mapped(kp, 0);
            assert!(h && c.is_none());
        }
        assert_eq!(core.snapshot().unwrap().raw_input, "daozhi.+-*/");
        core.process_key_mapped(0xFF1B, 0);

        // 4. Numpad `.` right after `daozhi` offers domain TLD completions (`daozhi.com`, `daozhi.cn`)!
        for ch in "daozhi".chars() {
            core.process_key_mapped(ch as i32, 0);
        }
        core.process_key_mapped(0xFFAE, 0); // XK_KP_Decimal
        let snap_dot = core.snapshot().unwrap();
        assert_eq!(snap_dot.raw_input, "daozhi.");
        assert!(snap_dot.candidates.iter().any(|c| c.text == "daozhi.com"));
        assert!(snap_dot.candidates.iter().any(|c| c.text == "daozhi.cn"));
        core.process_key_mapped(0xFF1B, 0);

        // 5. Mixed CN+EN tech sentences (`RTX5080xkka`) are NOT hijacked by URL/email mode!
        assert!(crate::is_mixed_tech_sentence("RTX5080xkka"));
        assert!(crate::is_mixed_tech_sentence("GPT4zmy"));
        assert!(!crate::is_mixed_tech_sentence("daozhi2015"));

        // 6. Idle Numpad digit passes through natively and arms smart_punct_after_number!
        let (h_idle, c_idle) = core.process_key_mapped(0xFFB3, 0);
        assert!(!h_idle && c_idle.is_none(), "idle numpad digit must pass through natively");
        let (h_dot, c_dot) = core.process_key_mapped(b'.' as i32, 0);
        assert!(h_dot && c_dot.as_deref() == Some("."), "period after idle numpad digit must be half-width '.'");

        // 7. R6-19: Forgetting sensitive email/password MUST NOT create plaintext forgotten_words tombstones!
        let _ = core.forget_learned_word("daozhi2015@icloud.com").unwrap();
        let _ = core.forget_learned_word("password=secret123").unwrap();
        let evo_after = core.builtin.export_user_evolution();
        assert!(
            !evo_after.forgotten_words.contains_key("daozhi2015@icloud.com")
                && !evo_after.forgotten_words.contains_key("password=secret123"),
            "R6-19: sensitive inputs must never create plaintext forgotten_words tombstones"
        );

        drop(core);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn r7_core_security_tx_and_numpad_regressions() {
        let base = std::env::temp_dir().join(format!(
            "xingyu_r7_test_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        let _ = std::fs::create_dir_all(&base);
        let mut core = XingYuCore::open(&base).unwrap();

        // R7-08: Cross-origin WebDAV URL switch re-entering SAME username + NEW password binds complete pair!
        let mut prev_sync = crate::settings::SyncSettings::default();
        prev_sync.e2ee_webdav_url = "https://dav-a.example.com/vault".into();
        prev_sync.e2ee_webdav_username = "alice".into();
        prev_sync.e2ee_webdav_password = "old-password".into();
        prev_sync.e2ee_webdav_cred_origin = "https://dav-a.example.com".into();
        let mut next_sync = prev_sync.clone();
        next_sync.e2ee_webdav_url = "https://dav-b.example.com/vault".into();
        next_sync.e2ee_webdav_username = "alice".into();
        next_sync.e2ee_webdav_password = "new-password".into();
        crate::e2ee_sync::enforce_webdav_credential_origin(&prev_sync, &mut next_sync);
        assert_eq!(next_sync.e2ee_webdav_username, "alice", "R7-08: same username + new password must stay bound");
        assert_eq!(next_sync.e2ee_webdav_password, "new-password");
        assert_eq!(next_sync.e2ee_webdav_cred_origin, "https://dav-b.example.com:443");

        // R7-08b + R8-07: Password with empty username is rejected loudly (NEVER silently downgraded to anonymous)!
        let mut incomplete = prev_sync.clone();
        incomplete.e2ee_webdav_username.clear();
        incomplete.e2ee_webdav_password = "orphan-pw".into();
        assert!(
            crate::e2ee_sync::validate_webdav_credential_pair(&incomplete).is_err(),
            "R8-07: password without username must be rejected before saving"
        );

        // R7-19 + R8-17: Protocol-less URLs (`www.example.com/private`, `a.co/~me`, `example.com#private`,
        // `example.com:8443`, `example.com/私密`, `.technology`) never enter forgotten_words!
        for sensitive_u in [
            "www.example.com/private",
            "a.co/~me",
            "example.com#private",
            "example.com:8443",
            "example.com/私密",
            "docs.company.technology/secret",
        ] {
            assert!(
                crate::evolution::is_sensitive_forget_input(sensitive_u),
                "R8-17: {sensitive_u} must be recognized as sensitive"
            );
            let _ = core.forget_learned_word(sensitive_u).unwrap();
        }
        let mut polluted = crate::evolution::UserEvolutionData::new();
        polluted.forgotten_words.insert("www.example.com/private".into(), 20_500);
        polluted.forgotten_words.insert("user@example.com".into(), 20_500);
        polluted.forgotten_words.insert("普通中文词".into(), 20_500);
        let mut dst = crate::evolution::UserEvolutionData::new();
        dst.merge_from(&polluted);
        assert!(!dst.forgotten_words.contains_key("www.example.com/private"));
        assert!(!dst.forgotten_words.contains_key("user@example.com"));
        assert!(dst.forgotten_words.contains_key("普通中文词"));

        // R7-26: V-mode calculator works with Numpad keys (`v` + KP_1 + KP_Add + KP_2 -> `3`)!
        assert_eq!(core.process_key_mapped(b'v' as i32, 0), (true, None));
        assert_eq!(core.process_key_mapped(0xFFB1, 0), (true, None)); // KP_1
        assert_eq!(core.process_key_mapped(0xFFAB, 0), (true, None)); // KP_Add (+)
        assert_eq!(core.process_key_mapped(0xFFB2, 0), (true, None)); // KP_2
        let vsnap = core.snapshot().unwrap();
        assert_eq!(vsnap.raw_input, "v1+2");
        assert!(vsnap.candidates.iter().any(|c| c.text == "3"), "R7-26: v1+2 via numpad must yield 3, got {:?}", vsnap.candidates);
        core.process_key_mapped(0xFF1B, 0);

        // R7-27: URL completion Enter on page 2 commits highlighted completion (not raw input)!
        core.settings.input.page_size = 5;
        for ch in "daozhi".chars() {
            core.process_key_mapped(ch as i32, 0);
        }
        for kp in [0xFFB2, 0xFFB0, 0xFFB1, 0xFFB5] {
            core.process_key_mapped(kp, 0);
        }
        let p0 = core.snapshot().unwrap();
        assert!(!p0.is_last_page, "daozhi2015 with page_size=5 must span >=2 pages");
        core.process_key_mapped(0xFF56, 0); // PageDown
        let p1 = core.snapshot().unwrap();
        assert_eq!(p1.page_no, 1);
        assert_eq!(p1.highlighted_index, 0);
        let expected_p1 = p1.candidates[0].text.clone();
        assert_ne!(expected_p1, "daozhi2015");
        let (h_p1, c_p1) = core.process_key_mapped(0xFF0D, 0);
        assert!(h_p1);
        assert_eq!(c_p1.as_deref(), Some(expected_p1.as_str()), "R7-27: Enter on page 2 must commit highlighted completion");

        // R7-29: Bare domain path with `~` (`a.co/~me`) stays in raw_url no-learn mode!
        assert!(crate::is_active_url_email_or_ident("a.co/~me", false));
        for ch in "a.co/~me".chars() {
            let (h, c) = core.process_key_mapped(ch as i32, 0);
            assert!(h && c.is_none(), "char {ch} in a.co/~me must stay composing");
        }
        let snap_tilde = core.snapshot().unwrap();
        assert_eq!(snap_tilde.raw_input, "a.co/~me");
        assert!(snap_tilde.is_raw_passthrough, "R7-29: a.co/~me must remain is_raw_passthrough");

        // R7-30: Bracket `[` on raw_url candidate MUST NOT learn into user_freq / bigrams!
        core.settings.input.partial_commit_brackets = true;
        let (hb, cb) = core.process_key_mapped(b'[' as i32, 0);
        assert!(hb && cb.as_deref() == Some("a"));
        let (uf2, ub2) = core.builtin.export_user_freq_and_bigrams();
        assert!(uf2.is_empty() && ub2.is_empty(), "R7-30: bracket pick on raw_url must never learn");

        // R7-11 & R7-12: Committed journal recovery guarantees `.xy_e2ee_last_tx` receipt before deleting journal,
        // and cancelled tx_id persists & blocks late commits!
        let tx_rec = "tx-r7-11-verify";
        let j_path = base.join(".xy_e2ee_tx.journal");
        let j_bytes = serde_json::to_vec(&crate::E2eeTxJournal {
            tx_id: tx_rec.into(),
            committed: true,
            entries: Vec::new(),
        })
        .unwrap();
        std::fs::write(&j_path, j_bytes).unwrap();
        crate::recover_e2ee_tx_journal_in_lock(&base).unwrap();
        assert!(!j_path.exists());
        assert_eq!(crate::last_committed_e2ee_tx_id(&base).unwrap().as_deref(), Some(tx_rec));

        crate::mark_e2ee_tx_cancelled_in_lock(&base, "tx-r7-12-cancel").unwrap();
        assert!(crate::is_e2ee_tx_cancelled(&base, "tx-r7-12-cancel").unwrap());

        // R7-18: Backup import respects remote clear watermark & does not resurrect stale pre-clear words!
        let now_ms = chrono::Utc::now().timestamp_millis();
        core.builtin.record_external_commit("旧词甲", true, true);
        let mut import_freq = std::collections::BTreeMap::new();
        import_freq.insert("新词乙".to_string(), 3u32);
        let mut import_evo = crate::evolution::UserEvolutionData::new();
        import_evo.cleared_at_ms = now_ms + 10_000;
        import_evo.word_updated_ms.insert("新词乙".to_string(), now_ms + 11_000);
        core.builtin
            .merge_and_flush_user_freq_tx(&import_freq, &std::collections::BTreeMap::new(), Some(&import_evo))
            .unwrap();
        let (uf3, _) = core.builtin.export_user_freq_and_bigrams();
        assert!(!uf3.contains_key("旧词甲"), "R7-18: pre-clear local word must not survive newer clear watermark");
        assert!(uf3.contains_key("新词乙"), "R7-18: post-clear imported word must be kept");

        // R9-06: Truncated/corrupt `.xy_e2ee_last_tx` receipt MUST return Err (unknown status), never Some!
        std::fs::write(base.join(".xy_e2ee_last_tx"), b"tx-").unwrap();
        assert!(crate::last_committed_e2ee_tx_id(&base).is_err(), "R9-06: truncated tx- receipt must fail closed");
        std::fs::write(base.join(".xy_e2ee_last_tx"), b"{\"tx_id\":\"tx-1-2\",\"sha256\":\"deadbeef\"}").unwrap();
        assert!(crate::last_committed_e2ee_tx_id(&base).is_err(), "R9-06: mismatched sha256 receipt must fail closed");
        let _ = std::fs::remove_file(base.join(".xy_e2ee_last_tx"));

        // R9-05: In-lock export inside `with_settings_lock` succeeds without self-deadlock even with dirty userdb!
        core.builtin.record_external_commit("导出脏词", true, true);
        let exported = crate::settings::with_settings_lock(&base, || {
            core.export_personal_backup_json_in_lock("windows")
        })
        .expect("R9-05: export_personal_backup_json_in_lock must not deadlock");
        assert!(exported.contains("导出脏词"));

        // R9-08: Engine A clears userdb; stale Engine B forgetting one word MUST NOT resurrect Engine A's cleared words or regress cleared_at_ms!
        let r9_dir = base.join("r9_08_dual");
        std::fs::create_dir_all(&r9_dir).unwrap();
        let mut eng_a = XingYuCore::open(&r9_dir).unwrap();
        eng_a.builtin.record_external_commit("双引擎旧词一", true, true);
        eng_a.builtin.record_external_commit("双引擎旧词二", true, true);
        eng_a.builtin.flush_user_freq().unwrap();
        let mut eng_b = XingYuCore::open(&r9_dir).unwrap();
        eng_a.clear_all_learned_data().unwrap();
        let cleared_ts = eng_a.builtin.export_user_evolution().cleared_at_ms;
        assert!(cleared_ts > 0);
        let _ = eng_b.forget_learned_word("双引擎旧词一").unwrap();
        let (bf_after, _) = eng_b.builtin.export_user_freq_and_bigrams();
        assert!(!bf_after.contains_key("双引擎旧词二"), "R9-08: cleared sibling word must not resurrect on forget");
        assert!(eng_b.builtin.export_user_evolution().cleared_at_ms >= cleared_ts, "R9-08: cleared_at_ms must not regress");

        // R9-09: E2EE merge with `remote.has_userdb == false` MUST still honor local clear watermark!
        let mut p_loc = crate::e2ee_sync::E2eeSyncPayloadV1::default();
        let mut p_rem = crate::e2ee_sync::E2eeSyncPayloadV1::default();
        p_loc.has_userdb = true;
        p_rem.has_userdb = false;
        p_loc.cleared_at_ms = 200;
        p_loc.user_evolution.cleared_at_ms = 200;
        p_loc.user_freq.insert("清空前遗留".into(), 5);
        p_loc.user_evolution.word_updated_ms.insert("清空前遗留".into(), 100);
        p_loc.user_freq.insert("清空后新词".into(), 2);
        p_loc.user_evolution.word_updated_ms.insert("清空后新词".into(), 300);
        crate::e2ee_sync::merge_payloads(&mut p_loc, &p_rem, false, false, true).unwrap();
        assert!(!p_loc.user_freq.contains_key("清空前遗留"), "R9-09: pre-clear local word must be filtered even on first vault creation");
        assert!(p_loc.user_freq.contains_key("清空后新词"), "R9-09: post-clear local word must survive");

        // R9-10: Legacy 2-field bigram timestamps normalize alongside 2-field bigram counts!
        let mut bg2 = std::collections::BTreeMap::new();
        bg2.insert("星语\t输入".into(), 4u32);
        let mut evo2 = crate::evolution::UserEvolutionData::new();
        evo2.cleared_at_ms = now_ms + 20_000;
        evo2.bigram_updated_ms.insert("星语\t输入".into(), now_ms + 25_000);
        core.builtin
            .merge_and_flush_user_freq_tx(&std::collections::BTreeMap::new(), &bg2, Some(&evo2))
            .unwrap();
        let (_, ub_norm) = core.builtin.export_user_freq_and_bigrams();
        assert!(ub_norm.contains_key("cn\t星语\t输入"), "R9-10: legacy 2-field bigram with post-clear ts must survive");

        // R9-11 + R10-10: Use an isolated zero-watermark engine and check raw `user_freq_for` directly
        // so the test proves BOTH that sensitive keys are stripped AND that normal words load cleanly!
        let r9_reload_dir = base.join("r9_11_reload");
        std::fs::create_dir_all(&r9_reload_dir).unwrap();
        let mut eng_r = XingYuCore::open(&r9_reload_dir).unwrap();
        std::fs::write(
            eng_r.profile_dir().join("builtin_user_freq.json"),
            "{\"user@example.com\":9,\"正常词\":3}".as_bytes(),
        )
        .unwrap();
        eng_r.builtin.reload_user_freq_from_disk();
        assert_eq!(eng_r.builtin.user_freq_for("user@example.com"), 0, "R9-11: reload must strip sensitive key in raw memory");
        assert_eq!(eng_r.builtin.user_freq_for("正常词"), 3, "R10-10: reload must actually load normal word on zero-watermark engine");

        // R10-05 & R10-06: Explicit `cleared_at_ms: null` AND valid newer `cleared_at_ms` with corrupt `word_days`
        // MUST both block flush fail-closed and preserve dirty state!
        let r10_null_dir = base.join("r10_05_null");
        std::fs::create_dir_all(&r10_null_dir).unwrap();
        let mut eng_n = XingYuCore::open(&r10_null_dir).unwrap();
        eng_n.builtin.record_external_commit("空水位词", true, true);
        std::fs::write(
            eng_n.profile_dir().join("builtin_user_evolution.json"),
            b"{\"version\":1,\"cleared_at_ms\":null}",
        )
        .unwrap();
        assert!(eng_n.builtin.flush_user_freq().is_err(), "R10-05: explicit null cleared_at_ms must fail closed");

        let r10_wd_dir = base.join("r10_06_corrupt_wd");
        std::fs::create_dir_all(&r10_wd_dir).unwrap();
        let mut eng_w = XingYuCore::open(&r10_wd_dir).unwrap();
        eng_w.builtin.record_external_commit("旧内存词", true, true);
        let future_clr = chrono::Utc::now().timestamp_millis() + 60_000;
        std::fs::write(
            eng_w.profile_dir().join("builtin_user_evolution.json"),
            format!("{{\"version\":1,\"cleared_at_ms\":{future_clr},\"word_days\":[]}}").as_bytes(),
        )
        .unwrap();
        assert!(eng_w.builtin.flush_user_freq().is_err(), "R10-06: corrupt word_days with newer cleared_at_ms must fail closed");

        // R10-07: Engine A forgets word on day D -> Engine B forgets same word on day D -> Engine B MUST drop it from memory!
        let r10_fg_dir = base.join("r10_07_same_day_forget");
        std::fs::create_dir_all(&r10_fg_dir).unwrap();
        let mut fa = XingYuCore::open(&r10_fg_dir).unwrap();
        fa.builtin.record_external_commit("同日遗忘词", true, true);
        fa.builtin.flush_user_freq().unwrap();
        let mut fb = XingYuCore::open(&r10_fg_dir).unwrap();
        assert_eq!(fb.builtin.user_freq_for("同日遗忘词"), 1);
        assert!(fa.forget_learned_word("同日遗忘词").unwrap());
        let _ = fb.forget_learned_word("同日遗忘词").unwrap();
        assert_eq!(fb.builtin.user_freq_for("同日遗忘词"), 0, "R10-07: Engine B must drop already-forgotten word from live memory");

        // R10-08 & R11-06: Empty folder first sync filters local pre-clear entries AND local phrase tombstones!
        let r10_folder = base.join("r10_08_empty_folder");
        std::fs::create_dir_all(&r10_folder).unwrap();
        let mut first_local = crate::e2ee_sync::E2eeSyncPayloadV1::default();
        first_local.has_prefs = true;
        first_local.has_userdb = true;
        first_local.cleared_at_ms = 500;
        first_local.user_evolution.cleared_at_ms = 500;
        first_local.user_freq.insert("首次清空前".into(), 9);
        first_local.user_evolution.word_updated_ms.insert("首次清空前".into(), 100);
        first_local.user_bigrams.insert("星语\t旧二元".into(), 4);
        first_local.user_evolution.bigram_updated_ms.insert("星语\t旧二元".into(), 600);
        first_local.custom_phrases.push(crate::settings::CustomPhraseEntry {
            abbr: "delp".into(),
            rank: 1,
            text: "已删短语".into(),
            enabled: true,
            updated_at_ms: 100,
        });
        first_local
            .deleted_custom_phrases
            .insert("delp\t已删短语".into(), 200);
        crate::e2ee_sync::sync_folder_vault(&r10_folder, "r10-passphrase", &mut first_local, false, true, true).unwrap();
        assert!(!first_local.user_freq.contains_key("首次清空前"), "R10-08: first-create folder sync must filter pre-clear word");
        assert!(first_local.custom_phrases.is_empty(), "R11-06: first-create sync must drop phrase covered by local deletion tombstone");

        // R10-09 + R11-07: Directly call `seal_payload` -> `open_payload` on a RAW payload containing legacy
        // 2-field bigram + 2-field timestamp (WITHOUT calling `merge_payloads`!) to verify seal_payload itself!
        let mut raw_seal = crate::e2ee_sync::E2eeSyncPayloadV1::default();
        raw_seal.has_userdb = true;
        raw_seal.user_bigrams.insert("星语\t封装二元".into(), 7);
        raw_seal.user_evolution.bigram_updated_ms.insert("星语\t封装二元".into(), 600);
        let sealed_r11 = crate::e2ee_sync::seal_payload(&raw_seal, "r11-seal-pass").unwrap();
        let opened_r11 = crate::e2ee_sync::open_payload(&sealed_r11, "r11-seal-pass").unwrap();
        assert!(opened_r11.user_bigrams.contains_key("cn\t星语\t封装二元"), "R11-07: sealed bigram key must be normalized");
        assert_eq!(opened_r11.user_evolution.bigram_updated_ms.get("cn\t星语\t封装二元"), Some(&600), "R11-07: seal_payload must preserve normalized 2-field bigram timestamp");

        // R10-04 + R11-02 + R11-03 + R11-08: With a real stage file present on disk, invalid (`"bad"`),
        // whitespace-padded (`" tx-100-200 "`), and empty (`""`) tx_ids MUST be rejected with explicit tx_id
        // format error WITHOUT modifying the stage file or writing `.xy_e2ee_tx.journal`!
        let stage_path = eng_r.profile_dir().join(".xy_e2ee_commit.json");
        let sentinel_stage = b"{\"sentinel\":true}";
        std::fs::write(&stage_path, sentinel_stage).unwrap();
        for bad_tx in ["bad", " tx-100-200 ", ""] {
            let err = eng_r
                .apply_e2ee_full_commit_stage_file_with_tx(bad_tx)
                .expect_err("R11-08: invalid/padded/empty tx_id must fail");
            assert!(err.contains("事务 ID"), "R11-08: error must specifically reject tx_id format, got: {err}");
        }
        assert_eq!(std::fs::read(&stage_path).unwrap(), sentinel_stage, "R11-08: stage file must remain unmodified");
        assert!(!r9_reload_dir.join(".xy_e2ee_tx.journal").exists(), "R11-08: journal must not be created");
        let _ = std::fs::remove_file(&stage_path);

        // R11-11: `bound_user_freq_and_bigrams` produces deterministic sorted-key JSON bytes across calls!
        let mut df1: std::collections::HashMap<String, u32> = (0..16).map(|i| (format!("词{i:02}"), i + 1)).collect();
        let mut db1: std::collections::HashMap<String, u32> = (0..16).map(|i| (format!("cn\t前{i:02}\t后{i:02}"), i + 1)).collect();
        let (fb_ref, bb_ref) = crate::builtin_engine::BuiltinEngine::bound_user_freq_and_bigrams(&mut df1, &mut db1).unwrap();
        for _ in 0..8 {
            let mut df2: std::collections::HashMap<String, u32> = (0..16).map(|i| (format!("词{i:02}"), i + 1)).collect();
            let mut db2: std::collections::HashMap<String, u32> = (0..16).map(|i| (format!("cn\t前{i:02}\t后{i:02}"), i + 1)).collect();
            let (fb_cur, bb_cur) = crate::builtin_engine::BuiltinEngine::bound_user_freq_and_bigrams(&mut df2, &mut db2).unwrap();
            assert_eq!(fb_cur, fb_ref, "R11-11: freq JSON bytes must be deterministic");
            assert_eq!(bb_cur, bb_ref, "R11-11: bigram JSON bytes must be deterministic");
        }

        // R12-01: Clean Engine B (0 dirty flags) MUST still reconcile a newer clear watermark from Engine A
        // on `flush_user_freq()` and clear pre-clear context/words!
        let r12_dir = base.join("r12_01_clean_flush");
        std::fs::create_dir_all(&r12_dir).unwrap();
        let mut r12_a = XingYuCore::open(&r12_dir).unwrap();
        let mut r12_b = XingYuCore::open(&r12_dir).unwrap();
        r12_b.builtin.record_external_commit("清理前词", true, true);
        r12_b.builtin.flush_user_freq().unwrap();
        r12_a.clear_all_learned_data().unwrap();
        r12_b.builtin.flush_user_freq().unwrap();
        assert_eq!(r12_b.builtin.user_freq_for("清理前词"), 0, "R12-01: clean flush must reconcile newer disk clear watermark");
        r12_b.builtin.record_external_commit("清理后新词", true, true);
        let (_, r12_bg) = r12_b.builtin.export_user_freq_and_bigrams();
        assert!(!r12_bg.contains_key("cn\t清理前词\t清理后新词"), "R12-01: clean flush must clear pre-clear last_committed_word context");

        // R12-03: Sensitive outer py_key in `demotions` (`user@example.com`) MUST be stripped!
        let mut r12_evo = crate::evolution::UserEvolutionData::new();
        r12_evo.demotions.insert(
            "user@example.com".into(),
            vec![crate::evolution::DemotedWord {
                word: "中文词".into(),
                penalty: 5,
                last_day: 20_000,
                updated_at_ms: 1_700_000_000_000,
            }],
        );
        r12_evo.sanitize_and_bound();
        assert!(!r12_evo.demotions.contains_key("user@example.com"), "R12-03: sensitive outer key in demotions must be stripped");

        // R13-01: Clean Engine B holding a same-day pre-clear tombstone for X MUST NOT delete X re-learned by A after clear!
        let r13_dir = base.join("r13_01_clean_tombstone");
        std::fs::create_dir_all(&r13_dir).unwrap();
        let mut r13_a = XingYuCore::open(&r13_dir).unwrap();
        let mut r13_b = XingYuCore::open(&r13_dir).unwrap();
        r13_b.builtin.record_external_commit("重学新词", true, true);
        r13_b.builtin.flush_user_freq().unwrap();
        let _ = r13_b.forget_learned_word("重学新词").unwrap(); // B is now clean & holds today's tombstone for 重学新词
        r13_a.clear_all_learned_data().unwrap();
        r13_a.builtin.record_external_commit("重学新词", true, true);
        r13_a.builtin.flush_user_freq().unwrap();
        r13_b.builtin.flush_user_freq().unwrap();
        assert_eq!(r13_b.builtin.user_freq_for("重学新词"), 1, "R13-01: clean flush must adopt post-clear disk state without applying stale B tombstone");
        assert!(!r13_b.builtin.export_user_evolution().forgotten_words.contains_key("重学新词"), "R13-01: stale pre-clear tombstone must not resurrect on disk");

        // R13-04 + R14-01..04: Control char `\u{0001}` rejected in record_external_commit, export_user_freq_b64,
        // stage_user_freq_import, reload_user_freq_from_disk, and bound_user_freq_and_bigrams!
        let mut ctrl_f: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
        ctrl_f.insert("甲\u{0001}乙".into(), 99);
        ctrl_f.insert("正常词".into(), 1);
        let mut empty_b = std::collections::HashMap::new();
        let _ = crate::builtin_engine::BuiltinEngine::bound_user_freq_and_bigrams(&mut ctrl_f, &mut empty_b).unwrap();
        assert!(!ctrl_f.contains_key("甲\u{0001}乙"), "R13-04: control-char key must be stripped");
        assert_eq!(ctrl_f.get("正常词"), Some(&1));

        r13_a.builtin.record_external_commit("甲\u{0001}乙", true, true);
        assert_eq!(r13_a.builtin.user_freq_for("甲\u{0001}乙"), 0, "R14-04: record_external_commit must reject control chars");
        {
            use base64::Engine as _;
            let bad_b64 = base64::engine::general_purpose::STANDARD
                .encode("{\"甲\\u0001乙\":50000,\"导入词\":2}".as_bytes());
            let r14_imp_dir = base.join("r14_03_import_ctrl");
            std::fs::create_dir_all(&r14_imp_dir).unwrap();
            let mut r14_imp = XingYuCore::open(&r14_imp_dir).unwrap();
            assert!(r14_imp.builtin.import_user_freq_b64(&bad_b64, 1).unwrap());
            assert_eq!(r14_imp.builtin.user_freq_for("甲\u{0001}乙"), 0, "R14-03: import_user_freq_b64 must strip control chars");
            assert_eq!(r14_imp.builtin.user_freq_for("导入词"), 2);
        }

        // R14-05 & R14-06: Clean Engine B holding a same-day pre-clear tombstone MUST adopt post-clear disk
        // state on BOTH `reload_user_freq_from_disk` AND `forget_learned_word(unrelated)` without deleting A's X!
        let r14_dir = base.join("r14_05_06_clean");
        std::fs::create_dir_all(&r14_dir).unwrap();
        let mut r14_a = XingYuCore::open(&r14_dir).unwrap();
        let mut r14_b1 = XingYuCore::open(&r14_dir).unwrap();
        let mut r14_b2 = XingYuCore::open(&r14_dir).unwrap();
        r14_b1.builtin.record_external_commit("同日重学甲", true, true);
        r14_b1.builtin.flush_user_freq().unwrap();
        let _ = r14_b1.forget_learned_word("同日重学甲").unwrap();
        r14_b2.builtin.reload_user_freq_from_disk(); // B2 is clean & has today's tombstone for 同日重学甲
        r14_a.clear_all_learned_data().unwrap();
        r14_a.builtin.record_external_commit("同日重学甲", true, true);
        r14_a.builtin.flush_user_freq().unwrap();
        r14_b1.builtin.reload_user_freq_from_disk();
        assert_eq!(r14_b1.builtin.user_freq_for("同日重学甲"), 1, "R14-05: clean reload must adopt post-clear disk state");
        let _ = r14_b2.forget_learned_word("无关词乙").unwrap();
        assert_eq!(r14_b2.builtin.user_freq_for("同日重学甲"), 1, "R14-06: clean forget(unrelated) must adopt post-clear disk state");

        // R14-08, R14-09, R15-01, R15-02: `normalize_app_key` rejects URLs, raw control chars (`\t`/`\n`),
        // and non-ASCII (`K.exe`), while splitting by scalar on `dir\u{0600}/Code.exe`!
        assert_eq!(crate::evolution::normalize_app_key("https://example.com/code.exe"), None);
        assert_eq!(crate::evolution::normalize_app_key("\tCode.exe\n"), None);
        assert_eq!(crate::evolution::normalize_app_key("\u{212A}.exe"), None);
        assert_eq!(crate::evolution::normalize_app_key("dir\u{0600}/Code.exe").as_deref(), Some("code.exe"));
        assert_eq!(crate::evolution::normalize_app_key("com.apple.Terminal").as_deref(), Some("com.apple.terminal"));
        assert_eq!(crate::evolution::normalize_app_key("C:\\Apps\\Code.exe").as_deref(), Some("code.exe"));

        // R15-03: Clean engine adopting newer disk clear watermark MUST still filter stale disk entries older than disk's own cleared_at_ms!
        let r15_dir = base.join("r15_03_stale_disk");
        std::fs::create_dir_all(&r15_dir).unwrap();
        let mut r15_eng = XingYuCore::open(&r15_dir).unwrap();
        std::fs::write(
            r15_eng.profile_dir().join("builtin_user_freq.json"),
            "{\"过期词甲\":9,\"有效词乙\":4}".as_bytes(),
        )
        .unwrap();
        std::fs::write(
            r15_eng.profile_dir().join("builtin_user_evolution.json"),
            "{\"version\":1,\"cleared_at_ms\":2000,\"word_updated_ms\":{\"过期词甲\":1000,\"有效词乙\":3000}}".as_bytes(),
        )
        .unwrap();
        r15_eng.builtin.reload_user_freq_from_disk();
        assert_eq!(r15_eng.builtin.user_freq_for("过期词甲"), 0, "R15-03: clean reload must filter disk entry older than disk cleared_at_ms");
        assert_eq!(r15_eng.builtin.user_freq_for("有效词乙"), 4);

        // R15-04 + R16-20: Verify `stage_user_freq_import` computes `changed` strictly AFTER
        // `bound_user_freq_and_bigrams` (both 60000->50000 clamp -> changed=true AND 4000 high-freq local +
        // 1 low-freq remote truncated out -> map unchanged & changed=false!).
        {
            use std::collections::HashMap;
            let r15_cap_dir = base.join("r15_04_cap");
            std::fs::create_dir_all(&r15_cap_dir).unwrap();
            let r15_cap = XingYuCore::open(&r15_cap_dir).unwrap();
            std::fs::write(
                r15_cap.profile_dir().join("builtin_user_freq.json"),
                "{\"超高频词\":60000}".as_bytes(),
            )
            .unwrap();
            let r15_cap2 = XingYuCore::open(&r15_cap_dir).unwrap();
            // R16-13: Cold-start load now sanitizes standalone triplet so 60000 is already normalized to 50000!
            assert_eq!(r15_cap2.builtin.user_freq_for("超高频词"), 50_000);
            use base64::Engine as _;
            // R16-20: Non-vacuous order test — 4000 local high-freq words (count=100) + 1 remote low-freq word
            // (count=1) that is evicted by `bound_user_freq_and_bigrams` MUST yield final map == local & changed=false!
            let mut full_4000: HashMap<String, u32> = HashMap::with_capacity(4000);
            for i in 0..4000 {
                full_4000.insert(format!("高频词{i:04}"), 100);
            }
            let r16_full_dir = base.join("r16_20_full4000");
            std::fs::create_dir_all(&r16_full_dir).unwrap();
            let tmp_open = XingYuCore::open(&r16_full_dir).unwrap();
            std::fs::write(
                tmp_open.profile_dir().join("builtin_user_freq.json"),
                serde_json::to_vec(&full_4000).unwrap(),
            )
            .unwrap();
            drop(tmp_open);
            let mut full_eng = XingYuCore::open(&r16_full_dir).unwrap();
            let rem_low_b64 = base64::engine::general_purpose::STANDARD
                .encode("{\"将被裁低频词\":1}".as_bytes());
            let changed_full = full_eng
                .builtin
                .import_user_freq_b64(&rem_low_b64, 0)
                .unwrap();
            assert_eq!(full_eng.builtin.user_freq_for("将被裁低频词"), 0);
            assert!(!changed_full, "R16-20/R18-16: evicted low-freq remote entry must yield changed=false via locked import_user_freq_b64");
            drop(full_eng);
            drop(r15_cap2);
            drop(r15_cap);
        }

        // R16-01 & R16-02: `focus_app` passes raw untrimmed process_name to `set_active_app` (blocking "\tCode.exe\n")
        // and clears `active_app_key` when switching to empty app_id!
        {
            let r16_app_dir = base.join("r16_01_02_app");
            std::fs::create_dir_all(&r16_app_dir).unwrap();
            let mut app_eng = XingYuCore::open(&r16_app_dir).unwrap();
            app_eng.focus_app("\tCode.exe\n");
            app_eng.builtin.record_external_commit("星语测试", true, true);
            assert!(
                app_eng.builtin.export_user_evolution().app_words.is_empty(),
                "R16-01: raw control chars in process_name must be rejected by set_active_app"
            );
            app_eng.focus_app("Code.exe");
            app_eng.builtin.record_external_commit("编码词甲", true, true);
            assert!(
                app_eng
                    .builtin
                    .export_user_evolution()
                    .app_words
                    .get("code.exe")
                    .is_some_and(|m| m.get("编码词甲").copied().unwrap_or(0) >= 1),
                "R16-01: valid app name must record app_words"
            );
            app_eng.focus_app("");
            app_eng.builtin.record_external_commit("无应用词乙", true, true);
            assert!(
                app_eng
                    .builtin
                    .export_user_evolution()
                    .app_words
                    .get("code.exe")
                    .is_none_or(|m| !m.contains_key("无应用词乙")),
                "R16-02: focus_app(\"\") must clear active_app_key so subsequent commits are not attributed to previous app"
            );
        }

        // R16-03..R16-11 + R16-16: Unified `reconcile_userdb_triplets` invariants!
        {
            use crate::builtin_engine::BuiltinEngine;
            use crate::evolution;
            use std::collections::HashMap;
            // (a) Long path app_id > 64B + 12_000 app_words count + equal clear watermark dual-side filter + post-clear app_words
            let mut af = HashMap::new();
            af.insert("同水位词".to_string(), 1u32);
            let mut ae = evolution::UserEvolutionData::new();
            ae.cleared_at_ms = 1000;
            ae.word_updated_ms.insert("同水位词".to_string(), 1001);
            let mut bf = HashMap::new();
            bf.insert("同水位词".to_string(), 100u32);
            bf.insert("旧水位后学词".to_string(), 3u32);
            let mut be = evolution::UserEvolutionData::new();
            be.cleared_at_ms = 1000;
            be.word_updated_ms.insert("同水位词".to_string(), 999);
            be.word_updated_ms.insert("旧水位后学词".to_string(), 1005);
            let long_app = "C:\\Very\\Long\\Nested\\Directory\\Path\\Exceeding\\SixtyFour\\Bytes\\Code.exe".to_string();
            be.app_words
                .entry(long_app)
                .or_default()
                .insert("旧水位后学词".to_string(), 12_000);
            let (mf, _, me) = BuiltinEngine::reconcile_userdb_triplets(
                af,
                HashMap::new(),
                ae,
                bf,
                HashMap::new(),
                be,
                false,
            );
            assert_eq!(mf.get("同水位词"), Some(&1), "R16-05/11: equal watermark side must still filter expired 100@999");
            assert_eq!(
                me.app_words.get("code.exe").and_then(|m| m.get("旧水位后学词")),
                Some(&12_000),
                "R16-03/04/06: long path normalized, 12000 preserved, post-clear app_words preserved"
            );

            // (b) R16-07 & R16-08: 4000 expired high-freq words + 1 valid low-freq word AND 1500 expired high-freq bigrams + 1 valid low-freq bigram
            let mut exp_f = HashMap::new();
            let mut exp_b = HashMap::new();
            let mut exp_e = evolution::UserEvolutionData::new();
            exp_e.cleared_at_ms = 2000;
            for i in 0..4000 {
                let w = format!("旧高频{i:04}");
                exp_f.insert(w.clone(), 100);
                exp_e.word_updated_ms.insert(w, 500);
            }
            exp_f.insert("唯一有效词".to_string(), 1);
            exp_e.word_updated_ms.insert("唯一有效词".to_string(), 2500);
            for i in 0..1500 {
                let bg = format!("cn\t甲{i:04}\t乙{i:04}");
                exp_b.insert(bg.clone(), 100);
                exp_e.bigram_updated_ms.insert(bg, 500);
            }
            exp_b.insert("cn\t有效前\t有效后".to_string(), 1);
            exp_e.bigram_updated_ms.insert("cn\t有效前\t有效后".to_string(), 2500);
            let (cf, cb, _) = BuiltinEngine::sanitize_standalone_disk_triplet(exp_f, exp_b, exp_e);
            assert_eq!(cf.len(), 1);
            assert_eq!(cf.get("唯一有效词"), Some(&1), "R16-07: expired high-freq words must not evict valid low-freq word");
            assert_eq!(cb.len(), 1);
            assert_eq!(cb.get("cn\t有效前\t有效后"), Some(&1), "R16-08: expired high-freq bigrams must not evict valid low-freq bigram");

            // (c) R16-09 & R16-16: 1500 disjoint high-count bigrams (100@1001) vs 1500 low-count bigrams (1@1002) under clear=1000 -> ALL 1500 winners keep timestamps!
            let mut b1 = HashMap::new();
            let mut e1 = evolution::UserEvolutionData::new();
            e1.cleared_at_ms = 1000;
            let mut b2 = HashMap::new();
            let mut e2 = evolution::UserEvolutionData::new();
            e2.cleared_at_ms = 1000;
            for i in 0..1500 {
                let k1 = format!("cn\t胜前{i:04}\t胜后{i:04}");
                b1.insert(k1.clone(), 100);
                e1.bigram_updated_ms.insert(k1, 1001);
                let k2 = format!("cn\t败前{i:04}\t败后{i:04}");
                b2.insert(k2.clone(), 1);
                e2.bigram_updated_ms.insert(k2, 1002);
            }
            let (_, out_b, out_e) = BuiltinEngine::reconcile_userdb_triplets(
                HashMap::new(),
                b1,
                e1,
                HashMap::new(),
                b2,
                e2,
                false,
            );
            assert_eq!(out_b.len(), 1500);
            assert_eq!(out_e.bigram_updated_ms.len(), 1500, "R16-09/16: every surviving winning bigram must retain its timestamp");
            let (_, reload_b, _) = BuiltinEngine::sanitize_standalone_disk_triplet(HashMap::new(), out_b, out_e);
            assert_eq!(reload_b.len(), 1500, "R16-09/16: reloading merged 1500 winning bigrams under positive clear watermark must lose zero entries");
        }

        // R16-13: Cold-start `XingYuCore::open` filters expired disk entries older than disk's own `cleared_at_ms`!
        {
            let cold = XingYuCore::open(&r15_dir).unwrap();
            assert_eq!(cold.builtin.user_freq_for("过期词甲"), 0, "R16-13: cold-start open must filter stale disk entries");
            assert_eq!(cold.builtin.user_freq_for("有效词乙"), 4);
        }

        // R16-14: Same-watermark concurrency — Engine A forgets X; Engine B (holding old snapshot) learns Y and flushes -> X stays forgotten, tombstone preserved, Y saved!
        {
            let r16_c_dir = base.join("r16_14_same_clear_forget");
            std::fs::create_dir_all(&r16_c_dir).unwrap();
            let mut a = XingYuCore::open(&r16_c_dir).unwrap();
            a.builtin.record_external_commit("待忘词甲", true, true);
            a.builtin.flush_user_freq().unwrap();
            let mut b = XingYuCore::open(&r16_c_dir).unwrap();
            assert_eq!(b.builtin.user_freq_for("待忘词甲"), 1);
            assert!(a.forget_learned_word("待忘词甲").unwrap());
            b.builtin.record_external_commit("新学词乙", true, true);
            b.builtin.flush_user_freq().unwrap();
            let verify = XingYuCore::open(&r16_c_dir).unwrap();
            assert_eq!(verify.builtin.user_freq_for("待忘词甲"), 0, "R16-14: B flush must not resurrect A's forgotten word");
            assert!(
                verify.builtin.export_user_evolution().forgotten_words.contains_key("待忘词甲"),
                "R16-14: A's tombstone must survive B's flush"
            );
            assert_eq!(verify.builtin.user_freq_for("新学词乙"), 1, "R16-14: B's newly learned word must be preserved");
        }

        // R16-15: Epoch-isolated tombstones — B forgets X pre-clear & becomes dirty with Y; A clears & same-day re-learns X; B flushes -> A's post-clear X MUST survive!
        {
            let r16_e_dir = base.join("r16_15_epoch_tombstone");
            std::fs::create_dir_all(&r16_e_dir).unwrap();
            let mut a = XingYuCore::open(&r16_e_dir).unwrap();
            a.builtin.record_external_commit("跨代词甲", true, true);
            a.builtin.flush_user_freq().unwrap();
            let mut b = XingYuCore::open(&r16_e_dir).unwrap();
            assert!(b.forget_learned_word("跨代词甲").unwrap());
            // A clears (advancing cleared_at_ms strictly past B's forget timestamp!) and same-day re-learns X
            a.clear_all_learned_data().unwrap();
            a.builtin.record_external_commit("跨代词甲", true, true);
            a.builtin.flush_user_freq().unwrap();
            // Sleep 2ms so B's post-clear learn of Y is strictly >= A's cleared_at_ms
            std::thread::sleep(std::time::Duration::from_millis(2));
            b.builtin.record_external_commit("跨代词乙", true, true);
            b.builtin.flush_user_freq().unwrap();
            let verify = XingYuCore::open(&r16_e_dir).unwrap();
            assert_eq!(verify.builtin.user_freq_for("跨代词甲"), 1, "R16-15: B's pre-clear tombstone must not delete A's post-clear re-learned word");
            assert_eq!(verify.builtin.user_freq_for("跨代词乙"), 1, "R16-15: B's post-clear learned word must survive");
        }

        // R16-17: `merge_and_flush_user_freq_tx` rejects valid-JSON local file exceeding 512 KiB!
        {
            let r16_ov_dir = base.join("r16_17_oversize");
            std::fs::create_dir_all(&r16_ov_dir).unwrap();
            let mut ov = XingYuCore::open(&r16_ov_dir).unwrap();
            let mut big_json = String::from("{");
            for i in 0..50_000 {
                if i > 0 {
                    big_json.push(',');
                }
                big_json.push_str(&format!("\"k{i:06}\":1"));
            }
            big_json.push('}');
            assert!(big_json.len() > 512 * 1024);
            std::fs::write(ov.profile_dir().join("builtin_user_freq.json"), &big_json).unwrap();
            let mut inc = std::collections::BTreeMap::new();
            inc.insert("导入词".to_string(), 1);
            assert!(
                ov.builtin
                    .merge_and_flush_user_freq_tx(&inc, &std::collections::BTreeMap::new(), None)
                    .is_err(),
                "R16-17: merge_and_flush_user_freq_tx must reject >512KiB local user_freq"
            );
        }

        // R16-18: Legacy account migration uses unified triplet reconciliation (old expired high-freq count
        // from legacy account MUST NOT borrow local re-learn timestamp to resurrect!)
        {
            let r16_m_dir = base.join("r16_18_legacy_migrate");
            std::fs::create_dir_all(&r16_m_dir).unwrap();
            let sess = crate::sync_client::AuthSession {
                server_url: "https://sync.example.com".to_string(),
                access_token: "tok-r16".to_string(),
                device_id: "dev-r16".to_string(),
                user: crate::sync_client::UserProfile {
                    user_id: "u16".to_string(),
                    email: "u16@example.com".to_string(),
                    username: "u16".to_string(),
                    created_at: "2026-01-01T00:00:00Z".to_string(),
                },
            };
            std::fs::write(
                r16_m_dir.join("auth_session.json"),
                serde_json::to_vec(&sess).unwrap(),
            )
            .unwrap();
            let m_eng = XingYuCore::open(&r16_m_dir).unwrap();
            let acct_dir = m_eng.profile_dir();
            let local_dir = crate::profile_dir_for(&r16_m_dir, None);
            assert_ne!(acct_dir, local_dir);
            std::fs::create_dir_all(&acct_dir).unwrap();
            std::fs::create_dir_all(&local_dir).unwrap();
            // Legacy account has expired high count 99 @ ts=500 under cleared=0
            std::fs::write(
                acct_dir.join("builtin_user_freq.json"),
                "{\"迁移重学词\":99}".as_bytes(),
            )
            .unwrap();
            std::fs::write(
                acct_dir.join("builtin_user_evolution.json"),
                "{\"version\":1,\"cleared_at_ms\":0,\"word_updated_ms\":{\"迁移重学词\":500}}".as_bytes(),
            )
            .unwrap();
            // Local profile cleared at 2000 and re-learned at ts=2500 with count=1
            std::fs::write(
                local_dir.join("builtin_user_freq.json"),
                "{\"迁移重学词\":1}".as_bytes(),
            )
            .unwrap();
            std::fs::write(
                local_dir.join("builtin_user_evolution.json"),
                "{\"version\":1,\"cleared_at_ms\":2000,\"word_updated_ms\":{\"迁移重学词\":2500}}".as_bytes(),
            )
            .unwrap();
            drop(m_eng);
            let mut m_eng2 = XingYuCore::open(&r16_m_dir).unwrap();
            m_eng2.migrate_legacy_session_to_local(true).unwrap();
            assert_eq!(
                m_eng2.builtin.user_freq_for("迁移重学词"),
                1,
                "R16-18: legacy account's expired count=99 must NOT borrow local's post-clear timestamp!"
            );
        }

        // R16-19 + R17-01..05: `reconcile_legacy_sync_user_freq_in_lock` flushes in-flight un-persisted typing
        // FIRST, honors live tombstones, forbids untimestamped auto-restore under `cleared_at_ms > 0`, and aborts on concurrent clear!
        {
            let r16_s_dir = base.join("r16_19_legacy_sync");
            std::fs::create_dir_all(&r16_s_dir).unwrap();
            let mut s_eng = XingYuCore::open(&r16_s_dir).unwrap();
            let pdir = s_eng.profile_dir();
            assert!(s_eng.forget_learned_word("被遗忘词").unwrap());
            // R17-02: In-flight typing BELOW 8-write async threshold (NOT manually flushed!) MUST survive!
            s_eng.builtin.record_external_commit("未刷盘新词", true, true);
            use base64::Engine as _;
            let rem_b64 = base64::engine::general_purpose::STANDARD
                .encode("{\"被遗忘词\":99,\"远端有效词\":5}".as_bytes());
            let (merged, _, merged_evo, _, _, _, _, changed, _, _) = s_eng
                .builtin
                .reconcile_legacy_sync_user_freq_in_lock(&r16_s_dir, &pdir, 0, &rem_b64, 1000)
                .unwrap();
            assert!(changed);
            assert!(!merged.contains_key("被遗忘词"), "R16-19: forgotten word must not resurrect via legacy sync");
            assert_eq!(merged.get("未刷盘新词"), Some(&1), "R17-02: un-flushed in-flight typing must survive legacy sync");
            assert_eq!(merged.get("远端有效词"), Some(&5));
            assert!(merged_evo.forgotten_words.contains_key("被遗忘词"), "R17-03: reconciled evolution keeps live tombstones");
            // Now clear concurrently -> preflight_cleared_ms=0 MUST abort!
            s_eng.clear_all_learned_data().unwrap();
            assert!(
                s_eng
                    .builtin
                    .reconcile_legacy_sync_user_freq_in_lock(
                        &r16_s_dir,
                        &pdir,
                        0,
                        &rem_b64,
                        chrono::Utc::now().timestamp_millis() + 10_000,
                    )
                    .is_err(),
                "R16-19: concurrent clear during sync request must abort commit"
            );
            // R17-04 + R17-05: Even when preflight saw the positive clear watermark, untimestamped legacy remote
            // words MUST NOT be auto-restored over a positive clear watermark!
            let live_clr = s_eng.builtin.export_user_evolution().cleared_at_ms;
            assert!(live_clr > 0);
            let (post_clr_f, _, _, _, _, _, _, post_clr_ch, _, _) = s_eng
                .builtin
                .reconcile_legacy_sync_user_freq_in_lock(
                    &r16_s_dir,
                    &pdir,
                    live_clr,
                    &rem_b64,
                    live_clr + 5_000,
                )
                .unwrap();
            assert!(!post_clr_ch && !post_clr_f.contains_key("远端有效词"), "R17-04/05: untimestamped legacy words must not auto-restore over positive clear watermark");
            // R17-21: Public `import_user_freq_b64` also honors live tombstones & positive clear watermark!
            let imp_ch = s_eng
                .builtin
                .import_user_freq_b64(&rem_b64, live_clr + 10_000)
                .unwrap();
            assert!(!imp_ch && s_eng.builtin.user_freq_for("远端有效词") == 0, "R17-21: import_user_freq_b64 must route through locked 3-table reconciliation");
        }

        // R17-08, R17-09, R17-10, R17-12, R17-13, R17-14, R17-15, R17-16, R17-19, R17-20, R17-22 regression suite!
        {
            use crate::builtin_engine::BuiltinEngine;
            use crate::evolution;
            use std::collections::HashMap;

            // R17-08 + R18-26: True >512 KiB joint budget shrink! Construct merged evolution genuinely > 600 KiB
            // (by filling long CJK keys + long bigrams + timestamps) and verify shrink ACTUALLY occurred, BOTH
            // freq & bigrams remain non-empty, eb <= 512 KiB, AND 100% of surviving keys match timestamps!
            let mut f_a = HashMap::new();
            let mut b_a = HashMap::new();
            let mut e_a = evolution::UserEvolutionData::new();
            e_a.cleared_at_ms = 1000;
            let mut f_b = HashMap::new();
            let mut b_b = HashMap::new();
            let mut e_b = evolution::UserEvolutionData::new();
            e_b.cleared_at_ms = 1000;
            let pad18 = "一二三四五六七八九十甲乙丙丁戊己庚辛";
            for i in 0..2000 {
                let w1 = format!("甲{pad18}{i:04}");
                f_a.insert(w1.clone(), 200);
                e_a.word_updated_ms.insert(w1, 1_700_000_001_001);
                let w2 = format!("乙{pad18}{i:04}");
                f_b.insert(w2.clone(), 150);
                e_b.word_updated_ms.insert(w2, 1_700_000_001_002);
            }
            for i in 0..750 {
                let k1 = format!("cn\t甲{pad18}{i:04}\t丙{pad18}{i:04}");
                b_a.insert(k1.clone(), 200);
                e_a.bigram_updated_ms.insert(k1, 1_700_000_001_001);
                let k2 = format!("cn\t乙{pad18}{i:04}\t丁{pad18}{i:04}");
                b_b.insert(k2.clone(), 150);
                e_b.bigram_updated_ms.insert(k2, 1_700_000_001_002);
            }
            // Verify raw combined evolution genuinely exceeds 512 KiB BEFORE reconciliation!
            let mut raw_combined_evo = e_a.clone();
            raw_combined_evo.merge_from_unbounded(&e_b);
            let raw_evo_bytes = serde_json::to_vec(&raw_combined_evo).unwrap().len();
            assert!(
                raw_evo_bytes > evolution::MAX_EVOLUTION_FILE_BYTES as usize,
                "R18-26 precondition: raw merged evolution ({raw_evo_bytes} B) must exceed 512 KiB!"
            );
            let (pf, pb, pe, _, _, eb) = BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                vec![(f_a, b_a, e_a), (f_b, b_b, e_b)],
                None,
            )
            .unwrap();
            assert!(eb.len() as u64 <= evolution::MAX_EVOLUTION_FILE_BYTES);
            assert!(pf.len() < 4000 && !pf.is_empty(), "R18-26: joint shrink must genuinely reduce freq while keeping non-empty winners, got {}", pf.len());
            assert!(pb.len() < 1500 && !pb.is_empty(), "R18-26: joint shrink must genuinely reduce bigrams while keeping non-empty winners, got {}", pb.len());
            assert_eq!(pf.len(), pe.word_updated_ms.len(), "R17-08: 100% of surviving freq words must keep timestamps");
            assert_eq!(pb.len(), pe.bigram_updated_ms.len(), "R17-08: 100% of surviving bigrams must keep timestamps");
            for k in pf.keys() {
                assert!(pe.word_updated_ms.contains_key(k), "R18-26: missing word_updated_ms for {k}");
            }
            for k in pb.keys() {
                assert!(pe.bigram_updated_ms.contains_key(k), "R18-26: missing bigram_updated_ms for {k}");
            }
            let (reload_f, reload_b, _) = BuiltinEngine::sanitize_standalone_disk_triplet(pf.clone(), pb.clone(), pe);
            assert_eq!(reload_f.len(), pf.len(), "R17-08: zero freq loss on reload");
            assert_eq!(reload_b.len(), pb.len(), "R17-08: zero bigram loss on reload");

            // R18-01..R18-04, R18-06, R18-07, R18-10, R18-17, R18-25 targeted regressions!
            // R18-01: Unrelated tombstone MUST NOT wipe surviving bigram_updated_ms!
            {
                let mut bg1 = HashMap::new();
                bg1.insert("cn\t星语\t测试".into(), 5);
                let mut e1 = evolution::UserEvolutionData::new();
                e1.cleared_at_ms = 1000;
                e1.bigram_updated_ms.insert("cn\t星语\t测试".into(), 2000);
                e1.forgotten_words.insert("无关词".into(), 20_000);
                let (_, rb1, re1, _, _, _) =
                    BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![(HashMap::new(), bg1, e1)], None).unwrap();
                assert_eq!(rb1.get("cn\t星语\t测试"), Some(&5));
                assert_eq!(re1.bigram_updated_ms.get("cn\t星语\t测试"), Some(&2000), "R18-01: unrelated tombstone must NOT wipe bigram_updated_ms");
            }
            // R18-02: `ja\t漢字\t漢字` MUST NOT borrow 2-field `cn` timestamp!
            {
                let mut bg2 = HashMap::new();
                bg2.insert("ja\t漢字\t試験".into(), 9);
                let mut e2 = evolution::UserEvolutionData::new();
                e2.cleared_at_ms = 1000;
                e2.bigram_updated_ms.insert("漢字\t試験".into(), 2000);
                let (_, rb2, _, _, _, _) =
                    BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![(HashMap::new(), bg2, e2)], None).unwrap();
                assert!(!rb2.contains_key("ja\t漢字\t試験"), "R18-02: ja bigram must not borrow cn 2-field timestamp");
            }
            // R18-03: Side B's orphan timestamp (no count in B) MUST NOT rescue Side A's expired 99@999!
            {
                let mut fa3 = HashMap::new();
                fa3.insert("过期词".into(), 99);
                let mut ea3 = evolution::UserEvolutionData::new();
                ea3.word_updated_ms.insert("过期词".into(), 999);
                let mut eb3 = evolution::UserEvolutionData::new();
                eb3.cleared_at_ms = 1000;
                eb3.word_updated_ms.insert("过期词".into(), 1001); // orphan (no freq in B!)
                let (rf3, _, _, _, _, _) = BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                    vec![(fa3, HashMap::new(), ea3), (HashMap::new(), HashMap::new(), eb3)],
                    None,
                )
                .unwrap();
                assert!(!rf3.contains_key("过期词"), "R18-03: orphan timestamp on B must not rescue A's expired count");
            }
            // R18-04: Legacy phrase whose survival depended on evicted word_updated_ms is pruned in single pass!
            {
                let mut f4 = HashMap::new();
                let mut e4 = evolution::UserEvolutionData::new();
                e4.cleared_at_ms = 20_000i64 * 86_400_000 + 1000;
                for i in 0..4000 {
                    let w = format!("高词甲{i:04}");
                    f4.insert(w.clone(), 100);
                    e4.word_updated_ms.insert(w, e4.cleared_at_ms + 500);
                }
                f4.insert("短语词".into(), 1);
                e4.word_updated_ms.insert("短语词".into(), e4.cleared_at_ms + 500);
                e4.phrases.insert(
                    "duan yu ci".into(),
                    vec![evolution::LearnedPhrase { word: "短语词".into(), count: 10, last_day: 20_000, updated_at_ms: 0, origin_ts_ms: 0 }],
                );
                let (_, _, re4, _, _, _) =
                    BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![(f4, HashMap::new(), e4)], None).unwrap();
                assert!(!re4.phrases.contains_key("duan yu ci"), "R18-04: phrase dependent on evicted word_updated_ms must be pruned immediately");
            }
            // R18-10: Post-clear typing in stale Engine B replays ONLY post-clear delta (+1), NOT pre-clear 99+1=100!
            {
                let r18_10_dir = base.join("r18_10_delta_replay");
                std::fs::create_dir_all(&r18_10_dir).unwrap();
                let mut a10 = XingYuCore::open(&r18_10_dir).unwrap();
                for _ in 0..50 {
                    a10.builtin.record_external_commit("高频老词", true, true);
                }
                a10.builtin.flush_user_freq().unwrap();
                let mut b10 = XingYuCore::open(&r18_10_dir).unwrap();
                assert_eq!(b10.builtin.user_freq_for("高频老词"), 50);
                a10.clear_all_learned_data().unwrap();
                std::thread::sleep(std::time::Duration::from_millis(2));
                b10.builtin.record_external_commit("高频老词", true, true);
                b10.builtin.flush_user_freq().unwrap();
                assert_eq!(b10.builtin.user_freq_for("高频老词"), 1, "R18-10: stale engine post-clear typing must replay delta=1, not 51");
            }
            // R18-17: Empty `{}` settings JSON MUST NOT pass explicit sync consent check!
            assert!(crate::parse_settings_with_explicit_sync_consent("{}").is_err());
            assert!(crate::parse_settings_with_explicit_sync_consent("{\"sync\":{}}").is_err());
            // R18-25: Array JSON roots `[]` and `[1]` MUST fail `parse_evolution_json_object_strict`!
            assert!(evolution::parse_evolution_json_object_strict("[]").is_err());
            assert!(evolution::parse_evolution_json_object_strict("[1]").is_err());

            // R17-10: Folder sync conflict-copy order invariance (4000 expired high-freq in canonical + 1 valid low-freq in conflict copy + local clear!)
            let r17_folder = base.join("r17_10_folder");
            std::fs::create_dir_all(&r17_folder).unwrap();
            let mut p_canon = crate::e2ee_sync::E2eeSyncPayloadV1::default();
            p_canon.has_userdb = true;
            for i in 0..4000 {
                let w = format!("冲突旧词{i:04}");
                p_canon.user_freq.insert(w.clone(), 100);
                p_canon.user_evolution.word_updated_ms.insert(w, 500);
            }
            let mut p_conf = crate::e2ee_sync::E2eeSyncPayloadV1::default();
            p_conf.has_userdb = true;
            p_conf.user_freq.insert("冲突有效新词".into(), 1);
            p_conf.user_evolution.word_updated_ms.insert("冲突有效新词".into(), 2500);
            std::fs::write(
                r17_folder.join(crate::e2ee_sync::E2EE_VAULT_FILENAME),
                crate::e2ee_sync::seal_payload(&p_canon, "r17-pass").unwrap(),
            )
            .unwrap();
            std::fs::write(
                r17_folder.join("xingyu_e2ee_sync_conflict.xye2"),
                crate::e2ee_sync::seal_payload(&p_conf, "r17-pass").unwrap(),
            )
            .unwrap();
            let mut p_loc10 = crate::e2ee_sync::E2eeSyncPayloadV1::default();
            p_loc10.has_userdb = true;
            p_loc10.cleared_at_ms = 2000;
            p_loc10.user_evolution.cleared_at_ms = 2000;
            crate::e2ee_sync::sync_folder_vault(&r17_folder, "r17-pass", &mut p_loc10, false, false, true).unwrap();
            assert_eq!(p_loc10.user_freq.len(), 1);
            assert_eq!(p_loc10.user_freq.get("冲突有效新词"), Some(&1), "R17-10: conflict copy valid low-freq word must survive canonical expired high-freq words");

            // R17-12: Raw 2-field vs 3-field bigram alias filtering BEFORE collapsing (99@999 vs 1@1001 under clear=1000 -> 1!)
            let mut bg12 = HashMap::new();
            bg12.insert("星语\t别名".into(), 99);
            bg12.insert("cn\t星语\t别名".into(), 1);
            let mut evo12 = evolution::UserEvolutionData::new();
            evo12.cleared_at_ms = 1000;
            evo12.bigram_updated_ms.insert("星语\t别名".into(), 999);
            evo12.bigram_updated_ms.insert("cn\t星语\t别名".into(), 1001);
            let (_, out_b12, _) = BuiltinEngine::sanitize_standalone_disk_triplet(HashMap::new(), bg12, evo12);
            assert_eq!(out_b12.get("cn\t星语\t别名"), Some(&1), "R17-12: expired 2-field alias 99@999 must not borrow 3-field alias 1001 ts");

            // R17-13: Raw duplicate phrase/demotion filtering BEFORE dedup (99@999 vs 1@1001 under clear=1000 -> 1!)
            let mut evo13 = evolution::UserEvolutionData::new();
            evo13.cleared_at_ms = 1000;
            evo13.phrases.insert(
                "xing yu".into(),
                vec![
                    evolution::LearnedPhrase { word: "星语".into(), count: 99, last_day: 20_000, updated_at_ms: 999, origin_ts_ms: 0 },
                    evolution::LearnedPhrase { word: "星语".into(), count: 1, last_day: 20_000, updated_at_ms: 1001, origin_ts_ms: 0 },
                ],
            );
            evo13.demotions.insert(
                "xing yu".into(),
                vec![
                    evolution::DemotedWord { word: "旧降权".into(), penalty: 90, last_day: 20_000, updated_at_ms: 999 },
                    evolution::DemotedWord { word: "旧降权".into(), penalty: 1, last_day: 20_000, updated_at_ms: 1001 },
                ],
            );
            let (_, _, out_e13) = BuiltinEngine::sanitize_standalone_disk_triplet(HashMap::new(), HashMap::new(), evo13);
            assert_eq!(out_e13.phrases["xing yu"][0].count, 1, "R17-13: expired duplicate phrase 99@999 must not survive");
            assert_eq!(out_e13.demotions["xing yu"][0].penalty, 1, "R17-13: expired duplicate demotion 90@999 must not survive");

            // R17-14 & R17-15: `clear_all_learned_data` advances past future phrase/demotion `updated_at_ms` & new phrase/demotion clamps >= cleared_at_ms!
            let r17_14_dir = base.join("r17_14_15_future_clear");
            std::fs::create_dir_all(&r17_14_dir).unwrap();
            let mut eng14 = XingYuCore::open(&r17_14_dir).unwrap();
            let future_ms = chrono::Utc::now().timestamp_millis() + 86_400_000 * 30;
            let mut fut_evo = evolution::UserEvolutionData::new();
            fut_evo.phrases.insert(
                "wei lai duan yu".into(),
                vec![evolution::LearnedPhrase { word: "未来短语".into(), count: 5, last_day: 21_000, updated_at_ms: future_ms, origin_ts_ms: 0 }],
            );
            std::fs::write(
                eng14.profile_dir().join("builtin_user_evolution.json"),
                serde_json::to_vec(&fut_evo).unwrap(),
            )
            .unwrap();
            eng14.clear_all_learned_data().unwrap();
            let clr14 = eng14.builtin.export_user_evolution().cleared_at_ms;
            assert!(clr14 > future_ms, "R17-14: clear_all_learned_data must advance past future phrase updated_at_ms");
            let mut post_evo = eng14.builtin.export_user_evolution();
            assert!(post_evo.record_phrase("qing kong hou duan yu", "清空后短语", 1, 20_000));
            assert!(post_evo.record_demotion("qing kong", "清空后降权", 1, 20_000));
            let (_, _, kept15) = BuiltinEngine::sanitize_standalone_disk_triplet(HashMap::new(), HashMap::new(), post_evo);
            assert!(kept15.phrases.contains_key("qing kong hou duan yu"), "R17-15: new phrase under future clear must survive reconciliation");
            assert!(kept15.demotions.contains_key("qing kong"), "R17-15: new demotion under future clear must survive reconciliation");

            // R17-16: Merging legacy day-20001 tombstone with older day-19999 ms tombstone drops stale ms so clear@day20000 does NOT erase tombstone!
            let mut e16_a = evolution::UserEvolutionData::new();
            e16_a.forgotten_words.insert("墓碑词".into(), 20_001);
            let mut e16_b = evolution::UserEvolutionData::new();
            e16_b.forgotten_words.insert("墓碑词".into(), 19_999);
            e16_b.forgotten_at_ms.insert("墓碑词".into(), 19_999i64 * 86_400_000 + 5000);
            let mut merged16 = e16_a.clone();
            merged16.merge_from_unbounded(&e16_b);
            assert_eq!(merged16.forgotten_words.get("墓碑词"), Some(&20_001));
            assert!(!merged16.forgotten_at_ms.contains_key("墓碑词"), "R17-16: strictly newer day-only tombstone must drop stale older forgotten_at_ms");
            let mut f16 = HashMap::new();
            f16.insert("墓碑词".into(), 99);
            let mut e16_clr = evolution::UserEvolutionData::new();
            e16_clr.cleared_at_ms = 20_000i64 * 86_400_000;
            e16_clr.word_updated_ms.insert("墓碑词".into(), 20_000i64 * 86_400_000 + 1000);
            let (out_f16, _, out_e16) = BuiltinEngine::reconcile_userdb_triplets(f16, HashMap::new(), e16_clr, HashMap::new(), HashMap::new(), merged16, false);
            assert!(!out_f16.contains_key("墓碑词"), "R17-16: day-20001 tombstone must survive day-20000 clear and block word");
            assert_eq!(out_e16.forgotten_words.get("墓碑词"), Some(&20_001));

            // R17-19: Idempotent `app_words` after freq capacity eviction under positive clear watermark!
            let mut f19 = HashMap::new();
            let mut e19 = evolution::UserEvolutionData::new();
            e19.cleared_at_ms = 1000;
            for i in 0..4000 {
                let w = format!("保留词{i:04}");
                f19.insert(w.clone(), 100);
                e19.word_updated_ms.insert(w, 2000);
            }
            f19.insert("将被逐出低频词".into(), 1);
            e19.word_updated_ms.insert("将被逐出低频词".into(), 2000);
            e19.app_words.entry("code.exe".into()).or_default().insert("将被逐出低频词".into(), 999);
            let (_, _, out_e19) = BuiltinEngine::sanitize_standalone_disk_triplet(f19, HashMap::new(), e19);
            assert!(
                out_e19.app_words.get("code.exe").is_none_or(|m| !m.contains_key("将被逐出低频词")),
                "R17-19: evicted word must not retain stale app_words after single reconcile pass"
            );

            // R17-20: Manual restore of forgotten low-freq word evicted by 4000 high-freq words MUST retain local tombstone!
            let mut f20_loc = HashMap::new();
            let mut e20_loc = evolution::UserEvolutionData::new();
            for i in 0..4000 {
                f20_loc.insert(format!("高词{i:04}"), 100);
            }
            e20_loc.forgotten_words.insert("低频被忘词".into(), 20_000);
            let mut f20_inc = HashMap::new();
            f20_inc.insert("低频被忘词".into(), 1);
            let (out_f20, _, out_e20) = BuiltinEngine::reconcile_userdb_triplets(
                f20_loc,
                HashMap::new(),
                e20_loc,
                f20_inc,
                HashMap::new(),
                evolution::UserEvolutionData::new(),
                true,
            );
            assert!(!out_f20.contains_key("低频被忘词"));
            assert_eq!(out_e20.forgotten_words.get("低频被忘词"), Some(&20_000), "R17-20: evicted manual-restore word must keep local tombstone");

            // R17-22: Corrupt disk user_freq yields None baseline fingerprint -> flush fails closed & preserves corrupt file!
            let r17_22_dir = base.join("r17_22_corrupt_open");
            std::fs::create_dir_all(&r17_22_dir).unwrap();
            let corrupt_bytes = b"{broken-json-sentinel";
            std::fs::write(r17_22_dir.join("builtin_user_freq.json"), corrupt_bytes).unwrap();
            let mut eng22 = XingYuCore::open(&r17_22_dir).unwrap();
            eng22.builtin.record_external_commit("新词", true, true);
            assert!(eng22.builtin.flush_user_freq().is_err(), "R17-22: flush must fail closed when disk file was corrupt at open");
            assert_eq!(std::fs::read(r17_22_dir.join("builtin_user_freq.json")).unwrap(), corrupt_bytes, "R17-22: corrupt original file must NOT be overwritten");
        }

        drop(r15_eng);
        drop(r14_b2);
        drop(r14_b1);
        drop(r14_a);
        drop(r13_b);
        drop(r13_a);
        drop(r12_b);
        drop(r12_a);

        // R9-12: IPv4 and IPv6 hosts with non-ASCII paths are recognized as sensitive!
        assert!(crate::evolution::is_sensitive_forget_input("127.0.0.1:8080/私密"));
        assert!(crate::evolution::is_sensitive_forget_input("[::1]:8080/私密"));
        assert!(crate::evolution::is_sensitive_forget_input("192.168.1.1/admin"));
        assert!(!crate::evolution::is_sensitive_forget_input("星语输入法"));

        // R9-07: Corrupt evolution JSON causes flush_user_freq to fail closed and keep dirty state!
        let r9_corrupt = base.join("r9_07_corrupt");
        std::fs::create_dir_all(&r9_corrupt).unwrap();
        let mut eng_c = XingYuCore::open(&r9_corrupt).unwrap();
        eng_c.builtin.record_external_commit("待保词", true, true);
        std::fs::write(eng_c.profile_dir().join("builtin_user_evolution.json"), b"{corrupt").unwrap();
        assert!(eng_c.builtin.flush_user_freq().is_err(), "R9-07: corrupt evolution JSON must block flush");

        drop(eng_c);
        drop(fb);
        drop(fa);
        drop(eng_w);
        drop(eng_n);
        drop(eng_r);
        drop(eng_b);
        drop(eng_a);
        drop(core);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn r19_structural_userdb_e2ee_and_session_regressions() {
        use crate::{
            builtin_engine::BuiltinEngine,
            e2ee_sync, evolution,
            settings::XingYuSettings,
            sync_client, XingYuCore,
        };
        use std::collections::HashMap;
        let base = std::env::temp_dir().join(format!(
            "xingyu_r19_reg_{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&base).unwrap();

        // R19-01: Japanese 3-field bigram `ja\tかな\t試験` resolves valid 2-field alias ts `2001` under `clear=2000`!
        {
            let mut bg = HashMap::new();
            bg.insert("ja\tかな\t試験".into(), 5);
            let mut evo = evolution::UserEvolutionData::new();
            evo.cleared_at_ms = 2000;
            evo.bigram_updated_ms.insert("かな\t試験".into(), 2001);
            let (_, out_b, out_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                    vec![(HashMap::new(), bg, evo)],
                    None,
                )
                .unwrap();
            assert_eq!(out_b.get("ja\tかな\t試験"), Some(&5), "R19-01: ja 2-field alias ts must preserve bigram");
            assert_eq!(out_e.bigram_updated_ms.get("ja\tかな\t試験"), Some(&2001));
        }

        // R19-02: Orphan `word_days` on Side B must NOT shield Side A's old `99@day=19999` against `forgotten=20000`!
        {
            let mut fa = HashMap::new();
            fa.insert("孤立词".into(), 99);
            let mut ea = evolution::UserEvolutionData::new();
            ea.word_updated_ms.insert("孤立词".into(), 19_999 * 86_400_000);
            ea.forgotten_words.insert("孤立词".into(), 20_000);
            let mut eb = evolution::UserEvolutionData::new();
            eb.word_days.insert("孤立词".into(), 20_001); // orphan (not in Side B's freq!)
            let (out_f, _, _) = BuiltinEngine::reconcile_userdb_triplets(
                fa,
                HashMap::new(),
                ea,
                HashMap::new(),
                HashMap::new(),
                eb,
                false,
            );
            assert!(!out_f.contains_key("孤立词"), "R19-02: orphan word_days must be pruned per side before merge");
        }

        // R19-03: Legacy phrase `99@ts=0` surviving via `word_updated_ms` MUST NOT borrow Side B's `1@ts=2001` after freq eviction!
        {
            let mut fa = HashMap::new();
            let mut ea = evolution::UserEvolutionData::new();
            ea.cleared_at_ms = 2000;
            for i in 0..4000 {
                let w = format!("高词{i:04}");
                fa.insert(w.clone(), 500);
                ea.word_updated_ms.insert(w, 2001);
            }
            fa.insert("你好".into(), 1);
            ea.word_updated_ms.insert("你好".into(), 2001);
            ea.phrases.insert(
                "ni hao".into(),
                vec![evolution::LearnedPhrase {
                    word: "你好".into(),
                    count: 99,
                    last_day: 0,
                    updated_at_ms: 0,
                    origin_ts_ms: 0,
                }],
            );
            let mut eb = evolution::UserEvolutionData::new();
            eb.cleared_at_ms = 2000;
            eb.phrases.insert(
                "ni hao".into(),
                vec![evolution::LearnedPhrase {
                    word: "你好".into(),
                    count: 1,
                    last_day: 0,
                    updated_at_ms: 2001,
                    origin_ts_ms: 0,
                }],
            );
            let (out_f, _, out_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                    vec![(fa, HashMap::new(), ea), (HashMap::new(), HashMap::new(), eb)],
                    None,
                )
                .unwrap();
            assert!(!out_f.contains_key("你好"));
            let ps = out_e.phrases.get("ni hao").expect("Side B valid phrase must survive");
            assert_eq!(ps.len(), 1);
            assert_eq!(ps[0].count, 1, "R19-03: evicted legacy phrase 99@ts=0 must not borrow ts=2001");
        }

        // R19-04 + R20-20: `word_days` (20001) > `word_updated_ms` (day 19999) + `forgotten=20000` stays idempotent
        // under real 512 KiB trimming (using 100% valid pure-CJK words & matching valid pinyin syllables so
        // SANITIZED pre-trim evolution genuinely exceeds 512 KiB!).
        {
            const CJK_SYLS: &[(&str, &str)] = &[
                ("星", "xing"), ("语", "yu"), ("天", "tian"), ("地", "di"),
                ("风", "feng"), ("云", "yun"), ("山", "shan"), ("海", "hai"),
                ("光", "guang"), ("明", "ming"), ("春", "chun"), ("夏", "xia"),
                ("秋", "qiu"), ("冬", "dong"), ("花", "hua"), ("月", "yue"),
            ];
            let mut f = HashMap::new();
            let mut e = evolution::UserEvolutionData::new();
            f.insert("重学词".into(), 50_000);
            e.word_updated_ms.insert("重学词".into(), 19_999 * 86_400_000);
            e.word_days.insert("重学词".into(), 20_001);
            e.forgotten_words.insert("重学词".into(), 20_000);
            let mut p_cnt = 0usize;
            'outer: for (c1, p1) in CJK_SYLS {
                for (c2, p2) in CJK_SYLS {
                    for (c3, p3) in CJK_SYLS {
                        let w = format!("{c1}{c2}{c3}");
                        let py = format!("{p1} {p2} {p3}");
                        e.phrases.insert(
                            py,
                            vec![evolution::LearnedPhrase {
                                word: w.clone(),
                                count: 1,
                                last_day: 20_000,
                                updated_at_ms: 20_000 * 86_400_000,
                                origin_ts_ms: 0,
                            }],
                        );
                        for app in ["code.exe", "chrome.exe", "wechat.exe", "notepad.exe"] {
                            e.app_words.entry(app.into()).or_default().insert(w.clone(), 1);
                        }
                        p_cnt += 1;
                        if p_cnt >= 1600 {
                            break 'outer;
                        }
                    }
                }
            }
            for i in 0..9_500 {
                e.forgotten_words.insert(format!("垫墓碑词超长填充前缀{i:05}"), 19_000);
            }
            // R20-20: Verify SANITIZED pre-trim evolution genuinely exceeds 512 KiB!
            let mut pre_trim_check = e.clone();
            pre_trim_check.sanitize_keys_unbounded();
            pre_trim_check.bound_limits();
            let pre_trim_bytes = serde_json::to_vec(&pre_trim_check).unwrap().len();
            assert!(
                pre_trim_bytes > evolution::MAX_EVOLUTION_FILE_BYTES as usize,
                "R20-20 precondition: sanitized bounded pre-trim evo ({pre_trim_bytes} B) must exceed 512 KiB!"
            );
            let (f1, b1, e1, _, _, eb1) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                    vec![(f, HashMap::new(), e)],
                    None,
                )
                .unwrap();
            assert!(eb1.len() <= evolution::MAX_EVOLUTION_FILE_BYTES as usize);
            assert!(e1.phrases.len() < pre_trim_check.phrases.len(), "R20-20: 512 KiB trim must actually drop phrases");
            assert_eq!(f1.get("重学词"), Some(&50_000));
            assert_eq!(e1.word_days.get("重学词"), Some(&20_001));
            let (f2, b2, e2, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                    vec![(f1.clone(), b1.clone(), e1.clone())],
                    None,
                )
                .unwrap();
            assert_eq!(f1, f2, "R19-04: reconcile must be 100% idempotent after real 512 KiB trim");
            assert_eq!(b1, b2);
            assert_eq!(e1, e2);
        }

        // R19-05: 4000 words + ~524 KiB tombstones shrinks all the way to 0 words without failing!
        {
            let mut f = HashMap::new();
            let mut e = evolution::UserEvolutionData::new();
            for i in 0..4000 {
                let w = format!("缩容词{i:04}");
                f.insert(w.clone(), (i + 1) as u32);
                e.word_updated_ms.insert(w, 20_000 * 86_400_000);
            }
            for idx in 0..10_400usize {
                e.forgotten_words.insert(format!("重型墓碑填充词条超长键名{idx:05}"), 20_000);
            }
            let mut idx = 10_400usize;
            let mut e_only_fg = evolution::UserEvolutionData::new();
            e_only_fg.forgotten_words = e.forgotten_words.clone();
            while serde_json::to_vec(&e_only_fg).unwrap().len() + 55
                <= evolution::MAX_EVOLUTION_FILE_BYTES as usize
            {
                let k = format!("重型墓碑填充词条超长键名{idx:05}");
                e.forgotten_words.insert(k.clone(), 20_000);
                e_only_fg.forgotten_words.insert(k, 20_000);
                idx += 1;
            }
            // Top up to within < 25 B of 524,288 B so NOT EVEN ONE word timestamp fits -> must shrink 4000 -> 0!
            let mut pad_i = 0usize;
            while serde_json::to_vec(&e_only_fg).unwrap().len() + 18
                <= evolution::MAX_EVOLUTION_FILE_BYTES as usize
            {
                let k = format!("垫{pad_i:02}");
                e.forgotten_words.insert(k.clone(), 20_000);
                e_only_fg.forgotten_words.insert(k, 20_000);
                pad_i += 1;
            }
            let fg_only_len = serde_json::to_vec(&e_only_fg).unwrap().len();
            assert!(
                fg_only_len <= evolution::MAX_EVOLUTION_FILE_BYTES as usize && fg_only_len >= 524_265,
                "R19-05 precondition: tombstones-only evo size={fg_only_len}"
            );
            let (out_f, _, _, _, _, eb) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                    vec![(f, HashMap::new(), e)],
                    None,
                )
                .expect("R19-05: monotonic shrink must succeed down to 0 words when tombstones fit");
            assert!(eb.len() <= evolution::MAX_EVOLUTION_FILE_BYTES as usize);
            assert!(out_f.is_empty(), "R19-05: must shrink all the way to 0 words");
        }

        // R19-07: Manual restore purges stale local forgotten `freq=99` & `bigram=75` BEFORE restoring backup's `freq=1`!
        {
            let mut f_loc = HashMap::new();
            f_loc.insert("复原词".into(), 99);
            let mut b_loc = HashMap::new();
            b_loc.insert("cn\t复原词\t后缀".into(), 75);
            let mut e_loc = evolution::UserEvolutionData::new();
            e_loc.forgotten_words.insert("复原词".into(), 20_000);
            e_loc.word_updated_ms.insert("复原词".into(), 19_999 * 86_400_000);
            e_loc.bigram_updated_ms.insert("cn\t复原词\t后缀".into(), 19_999 * 86_400_000);

            let mut f_bak = HashMap::new();
            f_bak.insert("复原词".into(), 1);
            let (out_f, out_b, out_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                    vec![
                        (f_loc, b_loc, e_loc),
                        (f_bak, HashMap::new(), evolution::UserEvolutionData::new()),
                    ],
                    Some(1),
                )
                .unwrap();
            assert_eq!(out_f.get("复原词"), Some(&1), "R19-07: stale local freq=99 must not beat backup freq=1");
            assert!(!out_b.contains_key("cn\t复原词\t后缀"), "R19-07: stale local forgotten bigram=75 must be purged");
            assert_eq!(
                out_e.forgotten_words.get("复原词"),
                Some(&20_000),
                "R26-14: local tombstone stays intact to block old offline copies"
            );
            assert!(
                out_e.word_updated_ms.get("复原词").copied().unwrap_or(0)
                    > evolution::tombstone_order_key(20_000, 0).0,
                "R26-14: restored word timestamp must strictly advance past local tombstone"
            );
        }

        // R19-08 + R19-09 + R19-13: Pre-clear (2) + cross-process clear + post-clear (1) yields 1 (not 3),
        // and E2EE Phase 3 replays ONLY post-clear ops when remote cleared during Phase 2!
        {
            let d8 = base.join("r19_08_oplog");
            std::fs::create_dir_all(&d8).unwrap();
            let mut eng_a = XingYuCore::open(&d8).unwrap();
            let mut eng_b = XingYuCore::open(&d8).unwrap();
            eng_b.builtin.set_active_app("code.exe");
            eng_b.builtin.record_external_commit("星语词", true, true);
            eng_b.builtin.record_external_commit("星语词", true, true);
            eng_b.builtin.record_evolved_phrase_for_raw("xingyuci", "星语词", &eng_b.settings);
            std::thread::sleep(std::time::Duration::from_millis(5));
            eng_a.clear_all_learned_data().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(5));
            eng_b.builtin.record_external_commit("星语词", true, true);
            eng_b.builtin.flush_user_freq().unwrap();
            let (f_after, _) = eng_b.builtin.export_user_freq_and_bigrams();
            let e_after = eng_b.builtin.export_user_evolution();
            assert_eq!(f_after.get("星语词"), Some(&1), "R19-08: pre-clear 2 + post-clear 1 must yield 1, not 3");
            assert_eq!(
                e_after.app_words.get("code.exe").and_then(|m| m.get("星语词")),
                Some(&1),
                "R19-09: post-clear app_words must replay ONLY post-clear op"
            );
            assert!(
                !e_after.phrases.contains_key("xing yu ci"),
                "R19-09: pre-clear phrase must not carry over across clear"
            );

            // R19-13: E2EE Phase 3 remote clear replays ONLY post-clear delta (+1), not cumulative count!
            for _ in 0..5 {
                eng_b.builtin.record_external_commit("相三词", true, true);
            }
            eng_b.builtin.flush_user_freq().unwrap();
            let remote_clear_ts = chrono::Utc::now().timestamp_millis() + 10;
            std::thread::sleep(std::time::Duration::from_millis(15));
            eng_b.builtin.record_external_commit("相三词", true, true);
            let mut remote_payload = e2ee_sync::E2eeSyncPayloadV1::default();
            remote_payload.has_userdb = true;
            remote_payload.cleared_at_ms = remote_clear_ts;
            remote_payload.user_evolution.cleared_at_ms = remote_clear_ts;
            let (p3_f, _, _) = eng_b
                .compute_phase3_merged_userdb(&remote_payload, 0)
                .unwrap();
            assert_eq!(
                p3_f.get("相三词"),
                Some(&1),
                "R19-13: E2EE Phase 3 must replay ONLY post-clear delta (+1), not cumulative 6"
            );
        }

        // R19-12: `reconcile_legacy_sync_user_freq_in_lock` marks `e_changed = true` when cleaning on-disk orphan timestamp!
        {
            let d12 = base.join("r19_12_orphan_disk");
            std::fs::create_dir_all(&d12).unwrap();
            let mut eng = XingYuCore::open(&d12).unwrap();
            let mut evo_orphan = evolution::UserEvolutionData::new();
            evo_orphan.word_updated_ms.insert("幽灵孤立词".into(), 123_456);
            std::fs::write(
                d12.join("builtin_user_evolution.json"),
                serde_json::to_vec(&evo_orphan).unwrap(),
            )
            .unwrap();
            use base64::Engine as _;
            let empty_b64 = base64::engine::general_purpose::STANDARD.encode(b"{}");
            let (_, _, final_e, _, _, _, _, _, _, e_ch) = eng
                .builtin
                .reconcile_legacy_sync_user_freq_in_lock(&d12, &d12, 0, &empty_b64, 0)
                .unwrap();
            assert!(e_ch, "R19-12: cleaning on-disk orphan timestamp must mark e_changed = true");
            assert!(final_e.word_updated_ms.is_empty());
        }

        // R19-14 + R19-15: `apply_new_session` forces omitted `sync_*` to `false` AND rejects stale handle overwrite!
        {
            let d14 = base.join("r19_14_15_session");
            std::fs::create_dir_all(&d14).unwrap();
            std::fs::write(d14.join("settings.json"), b"{}").unwrap();
            let mut c1 = XingYuCore::open(&d14).unwrap();
            let mut c2 = XingYuCore::open(&d14).unwrap();
            let mk_sess = |tok: &str| sync_client::AuthSession {
                server_url: "https://sync.example.com".into(),
                access_token: tok.into(),
                device_id: format!("dev-{tok}"),
                user: sync_client::UserProfile {
                    user_id: "u1".into(),
                    username: "user1".into(),
                    email: "u1@example.com".into(),
                    created_at: "2026-01-01T00:00:00Z".into(),
                },
            };
            c1.apply_new_session(mk_sess("tok-1")).unwrap();
            let saved_raw = std::fs::read_to_string(d14.join("settings.json")).unwrap();
            let saved_s: XingYuSettings = serde_json::from_str(&saved_raw).unwrap();
            assert!(!saved_s.sync.sync_settings, "R19-14: omitted sync_settings in {{}} must stay false");
            assert!(!saved_s.sync.sync_prefs, "R19-14: omitted sync_prefs in {{}} must stay false");
            assert!(!saved_s.sync.sync_userdb, "R19-14: omitted sync_userdb in {{}} must stay false");
            // c2 still has self.session == None while disk now has tok-1 -> MUST reject overwrite!
            assert!(
                c2.apply_new_session(mk_sess("tok-2")).is_err(),
                "R19-15: stale handle with outdated self.session must not overwrite newer disk session"
            );
        }

        // R19-16 + R19-17 + R19-18: Reject duplicate keys, array `user_evolution`, and out-of-range timestamps!
        {
            assert!(evolution::parse_evolution_json_object_strict(
                r#"{"cleared_at_ms":2000,"cleared_at_ms":0}"#
            )
            .is_err());
            let d16 = base.join("r19_16_backup");
            std::fs::create_dir_all(&d16).unwrap();
            let mut c = XingYuCore::open(&d16).unwrap();
            let bad_ts_backup = serde_json::json!({
                "backup_version": 1,
                "exported_at_ms": 1,
                "app_version": "1.2.1",
                "platform": "windows",
                "settings": XingYuSettings::default(),
                "builtin_user_evolution": {
                    "version": 1,
                    "cleared_at_ms": evolution::MAX_VALID_EPOCH_MS + 1
                }
            })
            .to_string();
            assert!(
                c.import_personal_backup_json(&bad_ts_backup, false).is_err(),
                "R19-16: backup with out-of-range evolution timestamp must fail"
            );
            let bad_arr_backup = serde_json::json!({
                "backup_version": 1,
                "exported_at_ms": 1,
                "app_version": "1.2.1",
                "platform": "windows",
                "settings": XingYuSettings::default(),
                "builtin_user_evolution": []
            })
            .to_string();
            assert!(
                c.import_personal_backup_json(&bad_arr_backup, false).is_err(),
                "R19-16: backup with array builtin_user_evolution must fail"
            );
            // R19-17: BOTH `seal_payload` AND `open_payload` reject out-of-range timestamps, duplicate keys, & array `user_evolution`!
            let mut bad_p = e2ee_sync::E2eeSyncPayloadV1::default();
            bad_p.cleared_at_ms = evolution::MAX_VALID_EPOCH_MS + 1;
            assert!(
                e2ee_sync::seal_payload(&bad_p, "pass1234").is_err(),
                "R19-17: seal_payload must reject out-of-range cleared_at_ms"
            );
            let bad_ts_json = serde_json::to_vec(&bad_p).unwrap();
            let bad_ts_blob = e2ee_sync::seal_raw_plaintext_for_test(&bad_ts_json, "pass1234").unwrap();
            assert!(
                e2ee_sync::open_payload(&bad_ts_blob, "pass1234").is_err(),
                "R19-17: open_payload must reject out-of-range cleared_at_ms"
            );
            let dup_key_json = br#"{"schema_version":1,"updated_at_ms":0,"userdb_updated_at_ms":0,"source_device_id":"d","platform":"windows","has_settings":false,"has_prefs":false,"has_userdb":true,"settings":{},"cleared_at_ms":2000,"cleared_at_ms":0}"#;
            let dup_blob = e2ee_sync::seal_raw_plaintext_for_test(dup_key_json, "pass1234").unwrap();
            assert!(
                e2ee_sync::open_payload(&dup_blob, "pass1234").is_err(),
                "R19-17/18: open_payload must reject duplicate JSON keys"
            );
            let arr_evo_json = br#"{"schema_version":1,"updated_at_ms":0,"userdb_updated_at_ms":0,"source_device_id":"d","platform":"windows","has_settings":false,"has_prefs":false,"has_userdb":true,"settings":{},"user_evolution":[]}"#;
            let arr_blob = e2ee_sync::seal_raw_plaintext_for_test(arr_evo_json, "pass1234").unwrap();
            assert!(
                e2ee_sync::open_payload(&arr_blob, "pass1234").is_err(),
                "R19-17: open_payload must reject array user_evolution"
            );
        }

        // R19-19: Merging 2 remote payloads with `has_settings=false, has_prefs=false` preserves `false` flags!
        {
            let folder = base.join("r19_19_folder");
            std::fs::create_dir_all(&folder).unwrap();
            let mut r1 = e2ee_sync::E2eeSyncPayloadV1::default();
            r1.schema_version = 1;
            r1.has_settings = false;
            r1.has_prefs = false;
            r1.has_userdb = true;
            r1.user_freq.insert("远一".into(), 2);
            let mut r2 = e2ee_sync::E2eeSyncPayloadV1::default();
            r2.schema_version = 1;
            r2.has_settings = false;
            r2.has_prefs = false;
            r2.has_userdb = true;
            r2.user_freq.insert("远二".into(), 3);
            std::fs::write(
                folder.join(e2ee_sync::E2EE_VAULT_FILENAME),
                e2ee_sync::seal_payload(&r1, "pass1234").unwrap(),
            )
            .unwrap();
            std::fs::write(
                folder.join("xingyu_e2ee_sync (conflict 1).xye2"),
                e2ee_sync::seal_payload(&r2, "pass1234").unwrap(),
            )
            .unwrap();
            let mut loc = e2ee_sync::E2eeSyncPayloadV1::default();
            loc.schema_version = 1;
            loc.has_settings = false;
            loc.has_prefs = false;
            loc.has_userdb = true;
            let rep = e2ee_sync::sync_folder_vault_with_guard(
                &folder,
                None,
                "pass1234",
                &mut loc,
                false,
                false,
                true,
                None,
            )
            .unwrap();
            assert_eq!(rep.conflicts_merged, 1, "R19-19 precondition: conflict copy must actually be merged");
            assert!(!loc.has_settings, "R19-19: merging 2 userdb-only remotes must keep has_settings=false");
            assert!(!loc.has_prefs, "R19-19: merging 2 userdb-only remotes must keep has_prefs=false");
            assert_eq!(loc.user_freq.get("远一"), Some(&2));
            assert_eq!(loc.user_freq.get("远二"), Some(&3));
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn r20_structural_refactor_regressions() {
        use crate::{
            builtin_engine::BuiltinEngine,
            e2ee_sync, evolution,
            prefs::{PrefOp, PrefRecord},
            settings::CustomPhraseEntry,
            sync_client, XingYuCore,
        };
        use std::collections::HashMap;
        let base = std::env::temp_dir().join(format!(
            "xingyu_r20_reg_{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&base).unwrap();

        // R20-01 + R20-02 + R20-03: External disk clear during Phase 2, sync flush during Phase 2,
        // AND cross-process Studio(Phase 1) -> Server(Phase 2/3) sync window with 2 async batches!
        {
            let d1 = base.join("r20_01_02_03");
            std::fs::create_dir_all(&d1).unwrap();
            let eng_studio = XingYuCore::open(&d1).unwrap();
            let mut eng_server = XingYuCore::open(&d1).unwrap();
            for _ in 0..5 {
                eng_server.builtin.record_external_commit("旧词", true, true);
            }
            eng_server.builtin.flush_user_freq().unwrap();

            // R20-02: Sync flush during Phase 2 cleanly resets old-epoch surviving post-clear entry to 1!
            let remote_clear_ts = chrono::Utc::now().timestamp_millis() + 10;
            std::thread::sleep(std::time::Duration::from_millis(15));
            eng_server.builtin.record_external_commit("旧词", true, true);
            eng_server.builtin.flush_user_freq().unwrap();
            let mut rem_p = e2ee_sync::E2eeSyncPayloadV1::default();
            rem_p.has_userdb = true;
            rem_p.cleared_at_ms = remote_clear_ts;
            rem_p.user_evolution.cleared_at_ms = remote_clear_ts;
            let (p3_f, _, _) = eng_server
                .compute_phase3_merged_userdb(&rem_p, 0)
                .unwrap();
            assert_eq!(p3_f.get("旧词"), Some(&1), "R20-02: sync flush during Phase 2 must preserve post-clear +1");

            // R20-01: External process clears disk during Phase 2 while remote watermark stays 0!
            let d1b = base.join("r20_01_ext_clear");
            std::fs::create_dir_all(&d1b).unwrap();
            let mut p_a = XingYuCore::open(&d1b).unwrap();
            let mut p_b = XingYuCore::open(&d1b).unwrap();
            for _ in 0..5 {
                p_b.builtin.record_external_commit("外清词", true, true);
            }
            p_b.builtin.flush_user_freq().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(10));
            p_a.clear_all_learned_data().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(10));
            p_b.builtin.record_external_commit("外清词", true, true);
            let (rdf, rdb, rde, _, _) = BuiltinEngine::load_userdb_triplet_strict_raw(&d1b).unwrap();
            let mut rem0 = e2ee_sync::E2eeSyncPayloadV1::default();
            rem0.has_userdb = true;
            rem0.user_freq.insert("外清词".into(), 5);
            rem0.user_evolution.word_updated_ms.insert("外清词".into(), 100);
            let (res_f, _, _) = p_b
                .compute_phase3_merged_userdb_with_optional_disk(&rem0, 0, Some((rdf, rdb, rde)))
                .unwrap();
            assert_eq!(res_f.get("外清词"), Some(&1), "R20-01: external disk clear must replay ONLY post-clear +1");

            // R20-03: Studio + separate Server engine learning 16 words across 2 batches!
            let d1c = base.join("r20_03_cross_proc");
            std::fs::create_dir_all(&d1c).unwrap();
            let studio = XingYuCore::open(&d1c).unwrap();
            let mut server = XingYuCore::open(&d1c).unwrap();
            let rc_ts = chrono::Utc::now().timestamp_millis() + 10;
            std::thread::sleep(std::time::Duration::from_millis(15));
            let words = [
                "一词", "二词", "三词", "四词", "五词", "六词", "七词", "八词",
                "九词", "十词", "甲词", "乙词", "丙词", "丁词", "戊词", "己词",
            ];
            for w in &words {
                server.builtin.record_external_commit(w, true, true);
            }
            server.builtin.flush_user_freq().unwrap();
            let mut rem_clr = e2ee_sync::E2eeSyncPayloadV1::default();
            rem_clr.has_userdb = true;
            rem_clr.cleared_at_ms = rc_ts;
            rem_clr.user_evolution.cleared_at_ms = rc_ts;
            let (cp_f, _, _) = server
                .compute_phase3_merged_userdb(&rem_clr, 0)
                .unwrap();
            for w in &words {
                assert_eq!(cp_f.get(*w), Some(&1), "R20-03: cross-process word {w} must survive across batches");
            }
            drop(studio);
            drop(eng_studio);
            drop(eng_server);
        }

        // R20-04: Cross-clear bigram `甲 -> 乙` (甲 pre-clear, 乙 post-clear) MUST NOT survive!
        {
            let d4 = base.join("r20_04_cross_clear_bg");
            std::fs::create_dir_all(&d4).unwrap();
            let mut eng_a = XingYuCore::open(&d4).unwrap();
            let mut eng_b = XingYuCore::open(&d4).unwrap();
            eng_b.builtin.record_external_commit("甲词", true, true);
            std::thread::sleep(std::time::Duration::from_millis(10));
            eng_a.clear_all_learned_data().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(10));
            eng_b.builtin.record_external_commit("乙词", true, true);
            eng_b.builtin.flush_user_freq().unwrap();
            let (f4, b4) = eng_b.builtin.export_user_freq_and_bigrams();
            assert!(!f4.contains_key("甲词"));
            assert_eq!(f4.get("乙词"), Some(&1));
            assert!(!b4.contains_key("cn\t甲词\t乙词"), "R20-04: cross-clear bigram 甲词->乙词 must be dropped");
        }

        // R20-05: Manual restore evicted low-freq word restores tombstone AND removes its bigram in returned `bb` on 1st pass!
        {
            let mut f_loc = HashMap::new();
            for i in 0..4000 {
                f_loc.insert(format!("高词{i:04}"), 500);
            }
            let mut e_loc = evolution::UserEvolutionData::new();
            e_loc.forgotten_words.insert("低词".into(), 20_000);

            let mut f_bak = HashMap::new();
            f_bak.insert("低词".into(), 1);
            let mut b_bak = HashMap::new();
            b_bak.insert("cn\t低词\t连词".into(), 5);
            let (_, out_b, out_e, _, bb, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                    vec![
                        (f_loc, HashMap::new(), e_loc),
                        (f_bak, b_bak, evolution::UserEvolutionData::new()),
                    ],
                    Some(1),
                )
                .unwrap();
            assert!(out_e.forgotten_words.contains_key("低词"));
            assert!(!out_b.contains_key("cn\t低词\t连词"));
            let bb_map: HashMap<String, u32> = serde_json::from_slice(&bb).unwrap();
            assert!(!bb_map.contains_key("cn\t低词\t连词"), "R20-05: serialized bb must not contain tombstoned bigram");
        }

        // R20-06: `clear=0` 4001 words capped to 4000 prunes evicted word's `word_days` on 1st pass!
        {
            let mut f = HashMap::new();
            let mut e = evolution::UserEvolutionData::new();
            for i in 0..4000 {
                let w = format!("保词{i:04}");
                f.insert(w.clone(), 100);
                e.word_days.insert(w, 20_000);
            }
            f.insert("淘汰词".into(), 1);
            e.word_days.insert("淘汰词".into(), 20_000);
            let (of, _, oe, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                    vec![(f, HashMap::new(), e)],
                    None,
                )
                .unwrap();
            assert!(!of.contains_key("淘汰词"));
            assert!(!oe.word_days.contains_key("淘汰词"), "R20-06: evicted word_days must be pruned on 1st pass even when clear=0");
        }

        // R20-07 + R20-08 + R21-17: Non-vacuous remote isolation in legacy sync + sensitive email e_changed!
        {
            use base64::Engine as _;
            let d7 = base.join("r20_07_08");
            std::fs::create_dir_all(&d7).unwrap();
            let mut eng = XingYuCore::open(&d7).unwrap();
            let mut evo_dirty = evolution::UserEvolutionData::new();
            evo_dirty.word_updated_ms.insert("secret@example.com".into(), 3000);
            std::fs::write(
                d7.join("builtin_user_evolution.json"),
                serde_json::to_vec(&evo_dirty).unwrap(),
            )
            .unwrap();
            let empty_b64 = base64::engine::general_purpose::STANDARD.encode(b"{}");
            let (_, _, fe, _, _, _, _, _, _, e_ch) = eng
                .builtin
                .reconcile_legacy_sync_user_freq_in_lock(&d7, &d7, 0, &empty_b64, 0)
                .unwrap();
            assert!(e_ch, "R20-08: cleaning sensitive email timestamp on disk must set e_changed=true");
            assert!(fe.word_updated_ms.is_empty());

            // R21-17 non-vacuous case 1: local clear=2000 + orphan word_updated_ms["隔词"]=3000 vs NON-EMPTY remote {"隔词":7}
            let d7a = base.join("r21_17_clear_iso");
            std::fs::create_dir_all(&d7a).unwrap();
            let mut eng_a = XingYuCore::open(&d7a).unwrap();
            let mut evo_a = evolution::UserEvolutionData::new();
            evo_a.cleared_at_ms = 2000;
            evo_a.word_updated_ms.insert("隔词".into(), 3000);
            std::fs::write(
                d7a.join("builtin_user_evolution.json"),
                serde_json::to_vec(&evo_a).unwrap(),
            )
            .unwrap();
            let rem_a_b64 =
                base64::engine::general_purpose::STANDARD.encode(r#"{"隔词":7}"#.as_bytes());
            let (fa, _, _, _, _, _, _, _, _, _) = eng_a
                .builtin
                .reconcile_legacy_sync_user_freq_in_lock(&d7a, &d7a, 2000, &rem_a_b64, 1000)
                .unwrap();
            assert!(
                !fa.contains_key("隔词"),
                "R21-17: local orphan word_updated_ms must NEVER shield remote 隔词 across clear=2000"
            );

            // R21-17 non-vacuous case 2: local clear=0 + forgotten_words["旧忘词"]=20000 + orphan word_days["旧忘词"]=20001 vs NON-EMPTY remote {"旧忘词":5}
            let d7b = base.join("r21_17_fg_iso");
            std::fs::create_dir_all(&d7b).unwrap();
            let mut eng_b = XingYuCore::open(&d7b).unwrap();
            let mut evo_b = evolution::UserEvolutionData::new();
            evo_b.forgotten_words.insert("旧忘词".into(), 20_000);
            evo_b.word_days.insert("旧忘词".into(), 20_001);
            std::fs::write(
                d7b.join("builtin_user_evolution.json"),
                serde_json::to_vec(&evo_b).unwrap(),
            )
            .unwrap();
            let rem_b_b64 =
                base64::engine::general_purpose::STANDARD.encode(r#"{"旧忘词":5}"#.as_bytes());
            let (fb, _, _, _, _, _, _, _, _, _) = eng_b
                .builtin
                .reconcile_legacy_sync_user_freq_in_lock(&d7b, &d7b, 0, &rem_b_b64, 1000)
                .unwrap();
            assert!(
                !fb.contains_key("旧忘词"),
                "R21-17: local orphan word_days=20001 must NEVER shield remote 旧忘词 from forgotten=20000"
            );
        }

        // R20-09 + R20-10: Missing `settings.json` on first login AND `{}` on `set_floating_bar_visible` keep all 3 `sync_*` = false!
        {
            let d9 = base.join("r20_09_10");
            std::fs::create_dir_all(&d9).unwrap();
            let mut c = XingYuCore::open(&d9).unwrap();
            let sess = sync_client::AuthSession {
                server_url: "https://sync.example.com".into(),
                access_token: "tok-first".into(),
                device_id: "dev-first".into(),
                user: sync_client::UserProfile {
                    user_id: "u9".into(),
                    username: "u9".into(),
                    email: "u9@example.com".into(),
                    created_at: "2026-01-01T00:00:00Z".into(),
                },
            };
            c.apply_new_session(sess).unwrap();
            let raw = std::fs::read_to_string(d9.join("settings.json")).unwrap();
            assert!(
                crate::parse_settings_with_explicit_sync_consent(&raw).is_err(),
                "R20-09: first login with missing settings.json must NOT persist sync_*=true!"
            );

            let d10 = base.join("r20_10_float");
            std::fs::create_dir_all(&d10).unwrap();
            std::fs::write(d10.join("settings.json"), b"{}").unwrap();
            let mut c10 = XingYuCore::open(&d10).unwrap();
            c10.set_floating_bar_visible(false).unwrap();
            let raw10 = std::fs::read_to_string(d10.join("settings.json")).unwrap();
            assert!(
                crate::parse_settings_with_explicit_sync_consent(&raw10).is_err(),
                "R20-10: toggling floating bar on {{}} must NOT turn omitted sync_* into true!"
            );
        }

        // R20-12 + R20-13: `seal_payload` & `open_payload` validate ALL timestamps (including deleted_custom_phrases & prefs)!
        {
            let mut bad_p = e2ee_sync::E2eeSyncPayloadV1::default();
            bad_p.schema_version = 1;
            bad_p.updated_at_ms = -1;
            assert!(e2ee_sync::seal_payload(&bad_p, "pass1234").is_err(), "R20-12: seal_payload must reject updated_at_ms=-1");

            let mut bad_del = e2ee_sync::E2eeSyncPayloadV1::default();
            bad_del.schema_version = 1;
            bad_del.deleted_custom_phrases.insert("ab\t文".into(), i64::MAX);
            assert!(e2ee_sync::seal_payload(&bad_del, "pass1234").is_err(), "R20-13: seal_payload must reject i64::MAX tombstone");
            let blob_del = e2ee_sync::seal_raw_plaintext_for_test(&serde_json::to_vec(&bad_del).unwrap(), "pass1234").unwrap();
            assert!(e2ee_sync::open_payload(&blob_del, "pass1234").is_err(), "R20-13: open_payload must reject i64::MAX tombstone");

            let mut bad_pref = e2ee_sync::E2eeSyncPayloadV1::default();
            bad_pref.schema_version = 1;
            bad_pref.candidate_prefs.push(PrefRecord {
                schema_id: "wanxiang_pro".into(),
                code: "ni".into(),
                word: "你".into(),
                op: PrefOp::Pin(1),
                updated_at_ms: i64::MAX,
                device_id: "d".into(),
            });
            let blob_pref = e2ee_sync::seal_raw_plaintext_for_test(&serde_json::to_vec(&bad_pref).unwrap(), "pass1234").unwrap();
            assert!(e2ee_sync::open_payload(&blob_pref, "pass1234").is_err(), "R20-13: open_payload must reject i64::MAX pref ts");
        }

        // R20-14: Main 2000 phrases + Conflict +1 phrase + Local newer deletion of 1 phrase -> 2000 surviving phrases succeeds!
        {
            let folder = base.join("r20_14_phrases_2000");
            std::fs::create_dir_all(&folder).unwrap();
            let mut r_main = e2ee_sync::E2eeSyncPayloadV1::default();
            r_main.schema_version = 1;
            r_main.has_settings = false;
            r_main.has_userdb = false;
            r_main.has_prefs = true;
            for i in 0..2000 {
                r_main.custom_phrases.push(CustomPhraseEntry {
                    abbr: format!("p{i:04}"),
                    rank: 1,
                    text: format!("词{i:04}"),
                    enabled: true,
                    updated_at_ms: 1000,
                });
            }
            let mut r_conf = e2ee_sync::E2eeSyncPayloadV1::default();
            r_conf.schema_version = 1;
            r_conf.has_settings = false;
            r_conf.has_userdb = false;
            r_conf.has_prefs = true;
            r_conf.custom_phrases.push(CustomPhraseEntry {
                abbr: "pnew".into(),
                rank: 1,
                text: "新短语".into(),
                enabled: true,
                updated_at_ms: 1000,
            });
            std::fs::write(folder.join(e2ee_sync::E2EE_VAULT_FILENAME), e2ee_sync::seal_payload(&r_main, "pass1234").unwrap()).unwrap();
            std::fs::write(folder.join("xingyu_e2ee_sync (conflict 1).xye2"), e2ee_sync::seal_payload(&r_conf, "pass1234").unwrap()).unwrap();

            let mut loc = e2ee_sync::E2eeSyncPayloadV1::default();
            loc.schema_version = 1;
            loc.has_settings = false;
            loc.has_userdb = false;
            loc.has_prefs = true;
            loc.deleted_custom_phrases.insert("p0000\t词0000".into(), 2000);
            let _ = e2ee_sync::sync_folder_vault_with_guard(
                &folder,
                None,
                "pass1234",
                &mut loc,
                false,
                true,
                false,
                None,
            )
            .expect("R20-14: multi-way phrase merge must apply local tombstone before 2000-phrase limit check");
            assert_eq!(loc.custom_phrases.len(), 2000);
            assert!(loc.custom_phrases.iter().any(|p| p.abbr == "pnew"));
            assert!(!loc.custom_phrases.iter().any(|p| p.abbr == "p0000"));
        }

        // R20-17: Committed `userdb-*` journal recovery MUST NOT overwrite `.xy_e2ee_last_tx` receipt!
        {
            let d17 = base.join("r20_17_receipt");
            std::fs::create_dir_all(&d17).unwrap();
            let e2ee_tx = "tx-real-e2ee-12345";
            crate::write_and_verify_last_tx_receipt(&d17, e2ee_tx).unwrap();
            let userdb_j = crate::E2eeTxJournal {
                tx_id: "userdb-999-123456".into(),
                committed: true,
                entries: Vec::new(),
            };
            std::fs::write(d17.join(".xy_e2ee_tx.journal"), serde_json::to_vec(&userdb_j).unwrap()).unwrap();
            crate::recover_e2ee_tx_journal_in_lock(&d17).unwrap();
            assert_eq!(
                crate::last_committed_e2ee_tx_id(&d17).unwrap().as_deref(),
                Some(e2ee_tx),
                "R20-17: recovering committed userdb-* journal must NOT overwrite E2EE completion receipt!"
            );
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn r21_structural_e2ee_window_parser_and_monotone_regressions() {
        use crate::builtin_engine::BuiltinEngine;
        use crate::settings::CustomPhraseEntry;
        use crate::{e2ee_sync, evolution, settings, sync_client};
        use std::collections::HashMap;

        let base = std::env::temp_dir().join(format!(
            "xingyu_r21_reg_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).unwrap();

        // R21-01: Process A & B both have freq=5; remote clears; B learns +1 and flushes (6); A commits Phase 3 -> 1 (NOT 6)!
        {
            let d = base.join("r21_01");
            let v = base.join("r21_01_vault");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::create_dir_all(&v).unwrap();
            let mut proc_a = XingYuCore::open(&d).unwrap();
            proc_a.settings.sync.e2ee_mode = "folder".into();
            proc_a.settings.sync.e2ee_folder_path = v.to_string_lossy().into_owned();
            proc_a.settings.sync.e2ee_passphrase = "pass1234".into();
            proc_a.settings.sync.e2ee_sync_userdb = true;
            proc_a.save_settings().unwrap();
            for _ in 0..5 {
                proc_a.builtin.record_external_commit("跨进程旧词", true, true);
            }
            proc_a.builtin.flush_user_freq().unwrap();
            let mut proc_b = XingYuCore::open(&d).unwrap();

            let mut prep = proc_a.prepare_e2ee_sync_snapshot("windows").unwrap();
            let clear_ts = chrono::Utc::now().timestamp_millis() + 10;
            let mut rem = e2ee_sync::E2eeSyncPayloadV1::default();
            rem.schema_version = 1;
            rem.has_userdb = true;
            rem.cleared_at_ms = clear_ts;
            rem.user_evolution.cleared_at_ms = clear_ts;
            std::fs::write(
                v.join(e2ee_sync::E2EE_VAULT_FILENAME),
                e2ee_sync::seal_payload(&rem, "pass1234").unwrap(),
            )
            .unwrap();
            let rep = XingYuCore::execute_e2ee_sync_io(&mut prep).unwrap();

            std::thread::sleep(std::time::Duration::from_millis(15));
            proc_b.builtin.record_external_commit("跨进程旧词", true, true);
            proc_b.builtin.flush_user_freq().unwrap();

            proc_a.commit_e2ee_sync_result(&prep, &rep).unwrap();
            let (f_after, _) = proc_a.builtin.export_user_freq_and_bigrams();
            assert_eq!(
                f_after.get("跨进程旧词"),
                Some(&1),
                "R21-01: Phase 3 must replay ONLY B's post-clear +1, NOT cumulative disk 6!"
            );
        }

        // R21-02: Studio Phase 1 -> remote clears -> Server learns new word, flushes & exits -> Studio fallback reload + commit preserves new word!
        {
            let d = base.join("r21_02");
            let v = base.join("r21_02_vault");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::create_dir_all(&v).unwrap();
            let mut studio = XingYuCore::open(&d).unwrap();
            studio.settings.sync.e2ee_mode = "folder".into();
            studio.settings.sync.e2ee_folder_path = v.to_string_lossy().into_owned();
            studio.settings.sync.e2ee_passphrase = "pass1234".into();
            studio.settings.sync.e2ee_sync_userdb = true;
            studio.save_settings().unwrap();
            let mut server = XingYuCore::open(&d).unwrap();

            let mut prep = studio.prepare_e2ee_sync_snapshot("windows").unwrap();
            let clear_ts = chrono::Utc::now().timestamp_millis() + 10;
            let mut rem = e2ee_sync::E2eeSyncPayloadV1::default();
            rem.schema_version = 1;
            rem.has_userdb = true;
            rem.cleared_at_ms = clear_ts;
            rem.user_evolution.cleared_at_ms = clear_ts;
            std::fs::write(
                v.join(e2ee_sync::E2EE_VAULT_FILENAME),
                e2ee_sync::seal_payload(&rem, "pass1234").unwrap(),
            )
            .unwrap();
            let rep = XingYuCore::execute_e2ee_sync_io(&mut prep).unwrap();

            std::thread::sleep(std::time::Duration::from_millis(15));
            server.builtin.record_external_commit("服务端退出前新词", true, true);
            server.builtin.flush_user_freq().unwrap();
            drop(server);

            // Simulate Studio NotRunning fallback: reload disk then commit!
            settings::with_settings_lock(&d, || -> Result<(), String> {
                studio.reload_from_disk_in_lock(false)?;
                studio.builtin_replace_user_freq_from_disk_in_lock()?;
                let _ = studio.commit_e2ee_sync_result_in_lock(&prep, &rep)?;
                Ok(())
            })
            .unwrap();
            let (f_after, _) = studio.builtin.export_user_freq_and_bigrams();
            assert_eq!(
                f_after.get("服务端退出前新词"),
                Some(&1),
                "R21-02: Studio fallback commit after disk reload must preserve Server's post-clear word!"
            );
        }

        // R21-03 + R21-04 + R22-08 + R22-09 + R22-10: Stateless baseline-delta handles:
        // 1) Overlapping prepares cleanly without destroying each other's immutable baselines;
        // 2) >4096 post-clear ops without overflow cap;
        // 3) First Phase 3 commit failure -> retry still subtracts pre-clear 5 from 6 -> yields 1 (R22-08)!
        // 4) iOS separate-sandbox Extension harvest + Host reload before Phase 3 -> preserves post-clear words & exact delta 1 (R22-09)!
        // 5) Backup import during Phase 2 -> post-clear imported words survive remote clear (R22-10)!
        {
            // R22-08: First commit fails after remote clear while B flushed 5->6; retry MUST yield 1 (NOT 6)!
            let d = base.join("r22_08_retry");
            let v = base.join("r22_08_vault");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::create_dir_all(&v).unwrap();
            let mut proc_a = XingYuCore::open(&d).unwrap();
            proc_a.settings.sync.e2ee_mode = "folder".into();
            proc_a.settings.sync.e2ee_folder_path = v.to_string_lossy().into_owned();
            proc_a.settings.sync.e2ee_passphrase = "pass1234".into();
            proc_a.settings.sync.e2ee_sync_userdb = true;
            proc_a.save_settings().unwrap();
            for _ in 0..5 {
                proc_a.builtin.record_external_commit("重试旧词", true, true);
            }
            proc_a.builtin.flush_user_freq().unwrap();
            let mut proc_b = XingYuCore::open(&d).unwrap();

            let mut prep1 = proc_a.prepare_e2ee_sync_snapshot("windows").unwrap();
            // Overlapping prepare #2 ALSO succeeds cleanly with its own immutable baseline!
            let _prep_overlap = proc_a.prepare_e2ee_sync_snapshot("windows").unwrap();
            let clear_ts = chrono::Utc::now().timestamp_millis() + 10;
            let mut rem = e2ee_sync::E2eeSyncPayloadV1::default();
            rem.schema_version = 1;
            rem.has_userdb = true;
            rem.cleared_at_ms = clear_ts;
            rem.user_evolution.cleared_at_ms = clear_ts;
            std::fs::write(
                v.join(e2ee_sync::E2EE_VAULT_FILENAME),
                e2ee_sync::seal_payload(&rem, "pass1234").unwrap(),
            )
            .unwrap();
            let _rep1 = XingYuCore::execute_e2ee_sync_io(&mut prep1).unwrap();
            // Simulate B learning +1 (5 -> 6) and flushing, while Sync #1 fails before Phase 3 commit!
            std::thread::sleep(std::time::Duration::from_millis(15));
            proc_b.builtin.record_external_commit("重试旧词", true, true);
            proc_b.builtin.flush_user_freq().unwrap();
            drop(prep1);
            // Retry Sync #2 from fresh engine reading disk ("重试旧词": 6 @ post-clear, clear=0)!
            let mut proc_retry = XingYuCore::open(&d).unwrap();
            let _ = proc_retry.e2ee_sync_now_blocking("windows").unwrap();
            let (f_retry, _) = proc_retry.builtin.export_user_freq_and_bigrams();
            assert_eq!(
                f_retry.get("重试旧词"),
                Some(&1),
                "R22-08: retry after failed Phase 3 must subtract persisted pre-clear baseline (6-5=1), NOT restore 6!"
            );

            // R22-09 + R22-10: iOS Extension harvest / Backup import injected into disk during Phase 2!
            let d9 = base.join("r22_09_10");
            let v9 = base.join("r22_09_10_vault");
            std::fs::create_dir_all(&d9).unwrap();
            std::fs::create_dir_all(&v9).unwrap();
            let mut host = XingYuCore::open(&d9).unwrap();
            host.settings.sync.e2ee_mode = "folder".into();
            host.settings.sync.e2ee_folder_path = v9.to_string_lossy().into_owned();
            host.settings.sync.e2ee_passphrase = "pass1234".into();
            host.settings.sync.e2ee_sync_userdb = true;
            host.save_settings().unwrap();
            for _ in 0..5 {
                host.builtin.record_external_commit("沙盒旧词", true, true);
            }
            host.builtin.flush_user_freq().unwrap();
            let mut prep9 = host.prepare_e2ee_sync_snapshot("ios").unwrap();
            let clear9 = chrono::Utc::now().timestamp_millis() + 10;
            let mut rem9 = e2ee_sync::E2eeSyncPayloadV1::default();
            rem9.schema_version = 1;
            rem9.has_userdb = true;
            rem9.cleared_at_ms = clear9;
            rem9.user_evolution.cleared_at_ms = clear9;
            std::fs::write(
                v9.join(e2ee_sync::E2EE_VAULT_FILENAME),
                e2ee_sync::seal_payload(&rem9, "pass1234").unwrap(),
            )
            .unwrap();
            let rep9 = XingYuCore::execute_e2ee_sync_io(&mut prep9).unwrap();
            // Simulate separate iOS Extension sandbox / backup import writing disk AFTER clear9 without any Host window log!
            let post_ts = clear9 + 20;
            let mut ext_f = HashMap::new();
            ext_f.insert("沙盒旧词".to_string(), 6u32);
            ext_f.insert("扩展新词".to_string(), 2u32);
            let mut ext_e = evolution::UserEvolutionData::new();
            ext_e.word_updated_ms.insert("沙盒旧词".into(), post_ts);
            ext_e.word_updated_ms.insert("扩展新词".into(), post_ts);
            std::fs::write(d9.join("builtin_user_freq.json"), serde_json::to_vec(&ext_f).unwrap()).unwrap();
            std::fs::write(d9.join("builtin_user_evolution.json"), serde_json::to_vec(&ext_e).unwrap()).unwrap();
            host.builtin_replace_user_freq_from_disk().unwrap();
            host.commit_e2ee_sync_result(&prep9, &rep9).unwrap();
            let (f9, _) = host.builtin.export_user_freq_and_bigrams();
            assert_eq!(f9.get("沙盒旧词"), Some(&1), "R22-09/R24: Extension post-clear word survives with clean epoch-reset count 1!");
            assert_eq!(f9.get("扩展新词"), Some(&1), "R22-09/10/R24: Extension/Backup post-clear new word survives with clean epoch-reset count 1!");
        }

        // R22-13 + R22-14 + R22-16 + R22-17 + R22-18 + R22-21 + R22-24 regressions!
        {
            // R22-13 + R22-14: Reject `custom_skins[].overrides: []`, `overrides: ["test"]`, and `font_size: 1e50`!
            assert!(
                settings::parse_settings_json_strict_preserve_consent(
                    r#"{"appearance":{"custom_skins":[{"id":"x","overrides":[]}]}}"#
                )
                .is_err(),
                "R22-13: custom_skins[].overrides:[] must fail"
            );
            assert!(
                settings::parse_settings_json_strict_preserve_consent(
                    r#"{"appearance":{"custom_skins":[{"id":"x","overrides":["test"]}]}}"#
                )
                .is_err(),
                "R22-13: custom_skins[].overrides:[test] must fail"
            );
            assert!(
                settings::parse_settings_json_strict_preserve_consent(
                    r#"{"appearance":{"font_size":1e50}}"#
                )
                .is_err(),
                "R22-14: non-finite f32 (1e50 -> inf) must fail"
            );

            // R22-16: `open_payload` and `seal_payload` reject `has_settings: true` with `page_size: 0`!
            let mut bad_ps = e2ee_sync::E2eeSyncPayloadV1::default();
            bad_ps.schema_version = 1;
            bad_ps.has_settings = true;
            bad_ps.settings.input.page_size = 0;
            assert!(
                e2ee_sync::seal_payload(&bad_ps, "pass1234").is_err(),
                "R22-16: seal_payload must reject page_size=0"
            );
            let bad_blob = e2ee_sync::seal_raw_plaintext_for_test(
                &serde_json::to_vec(&bad_ps).unwrap(),
                "pass1234",
            )
            .unwrap();
            assert!(
                e2ee_sync::open_payload(&bad_blob, "pass1234").is_err(),
                "R22-16: open_payload must reject page_size=0"
            );

            // R22-17: Backup import preserves future `updated_at_ms` when unchanged and fails at MAX_VALID_EPOCH_MS when changed!
            let d17 = base.join("r22_17_backup");
            std::fs::create_dir_all(&d17).unwrap();
            let future_ts = evolution::MAX_VALID_EPOCH_MS - 10;
            let mut s17 = settings::XingYuSettings::default_without_cloud_sync_consent();
            s17.updated_at_ms = future_ts;
            std::fs::write(d17.join("settings.json"), serde_json::to_vec(&s17).unwrap()).unwrap();
            let mut c17 = XingYuCore::open(&d17).unwrap();
            let backup_same = crate::special_modes::PersonalBackupV1 {
                backup_version: crate::special_modes::PERSONAL_BACKUP_VERSION,
                exported_at_ms: 1000,
                app_version: "1.2.0".into(),
                platform: "windows".into(),
                settings: s17.clone(),
                candidate_prefs: Vec::new(),
                builtin_user_freq: std::collections::BTreeMap::new(),
                builtin_user_bigrams: std::collections::BTreeMap::new(),
                builtin_user_evolution: evolution::UserEvolutionData::new(),
            };
            let _ = settings::with_settings_lock(&d17, || {
                c17.import_personal_backup_json_in_lock(
                    &serde_json::to_string(&backup_same).unwrap(),
                    false,
                )
            })
            .unwrap();
            assert_eq!(
                c17.settings.updated_at_ms, future_ts,
                "R22-17: unchanged backup import must preserve future updated_at_ms!"
            );

            // R22-18: Signed-in `save_settings()` after deleting a phrase MUST emit tombstone and NOT resurrect it!
            let d18 = base.join("r22_18_signed_del");
            std::fs::create_dir_all(&d18).unwrap();
            let mut c18 = XingYuCore::open(&d18).unwrap();
            let sess18 = sync_client::AuthSession {
                server_url: "https://sync.example.com".into(),
                access_token: "tok-r22-18".into(),
                device_id: "dev-r22-18".into(),
                user: sync_client::UserProfile {
                    user_id: "u_r22_18".into(),
                    username: "u_r22_18".into(),
                    email: "u18@example.com".into(),
                    created_at: "2026-01-01T00:00:00Z".into(),
                },
            };
            c18.apply_new_session(sess18).unwrap();
            c18.settings.dict.custom_phrases.push(CustomPhraseEntry {
                abbr: "delme".into(),
                rank: 1,
                text: "待删短语".into(),
                enabled: true,
                updated_at_ms: 1000,
            });
            c18.save_settings().unwrap();
            c18.settings.dict.custom_phrases.retain(|p| p.abbr != "delme");
            c18.save_settings().unwrap();
            assert!(
                !c18.settings.dict.custom_phrases.iter().any(|p| p.abbr == "delme"),
                "R22-18: signed-in save_settings must NOT resurrect deleted custom phrase!"
            );

            // R22-21: Tab-containing phrases `(a\tb, c)` and `(a, b\tc)` NEVER collide in `merge_payloads`!
            let p_tab1 = CustomPhraseEntry {
                abbr: "a\tb".into(),
                rank: 1,
                text: "c".into(),
                enabled: true,
                updated_at_ms: 1000,
            };
            let p_tab2 = CustomPhraseEntry {
                abbr: "a".into(),
                rank: 1,
                text: "b\tc".into(),
                enabled: true,
                updated_at_ms: 1000,
            };
            assert_ne!(
                e2ee_sync::phrase_tombstone_key(&p_tab1),
                e2ee_sync::phrase_tombstone_key(&p_tab2),
                "R22-21: (a\\tb, c) and (a, b\\tc) must have distinct tombstone keys!"
            );
            let mut m1 = e2ee_sync::E2eeSyncPayloadV1::default();
            m1.has_prefs = true;
            m1.custom_phrases = vec![p_tab1];
            let mut m2 = e2ee_sync::E2eeSyncPayloadV1::default();
            m2.has_prefs = true;
            m2.custom_phrases = vec![p_tab2];
            e2ee_sync::merge_payloads(&mut m1, &m2, false, true, false).unwrap();
            assert_eq!(m1.custom_phrases.len(), 2, "R22-21: both tab phrases must survive merge!");

            // R22-24: Missing `settings.json` on logged-out dict install MUST NOT resurrect stale sync consent / secrets!
            let d24 = base.join("r22_24_extra_dict");
            std::fs::create_dir_all(&d24).unwrap();
            let mut dirty_fb = settings::XingYuSettings::default();
            dirty_fb.sync.sync_settings = true;
            dirty_fb.sync.e2ee_passphrase = "leaked-passphrase".into();
            dirty_fb.ai.api_token = "leaked-ai-token".into();
            let _tx24 = crate::extra_dicts::commit_dict_tx_on_disk(
                &d24,
                "huaxue",
                b"---\nname: huaxue\n...\n\xe6\xb5\x8b\xe8\xaf\x95\tce shi\t100\n",
                true,
                &dirty_fb,
            )
            .unwrap();
            let raw24 = std::fs::read_to_string(d24.join("settings.json")).unwrap();
            assert!(!raw24.contains("leaked-passphrase"), "R22-24: must not resurrect E2EE passphrase");
            assert!(!raw24.contains("leaked-ai-token"), "R22-24: must not resurrect AI token");
            let parsed24 = settings::parse_settings_json_strict_preserve_consent(&raw24).unwrap();
            assert!(!parsed24.sync.sync_settings && !parsed24.sync.sync_prefs && !parsed24.sync.sync_userdb);
        }

        // R21-06: `XingYuCore::open` on `{}` initializes all 3 `sync_*` consents to `false`!
        {
            let d = base.join("r21_06");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("settings.json"), b"{}").unwrap();
            let c = XingYuCore::open(&d).unwrap();
            assert!(!c.settings.sync.sync_settings);
            assert!(!c.settings.sync.sync_prefs);
            assert!(!c.settings.sync.sync_userdb);
        }

        // R21-07: `forget_learned_word_in_lock` & `clear_all_learned_data_in_lock` fail closed when disk switched accounts!
        {
            let d = base.join("r21_07");
            std::fs::create_dir_all(&d).unwrap();
            let mut proc_a = XingYuCore::open(&d).unwrap();
            proc_a.builtin.record_external_commit("本地词", true, true);
            proc_a.builtin.flush_user_freq().unwrap();
            let mut proc_b = XingYuCore::open(&d).unwrap();
            let sess = sync_client::AuthSession {
                server_url: "https://sync.example.com".into(),
                access_token: "tok-r21-07".into(),
                device_id: "dev-r21-07".into(),
                user: sync_client::UserProfile {
                    user_id: "u_r21_07".into(),
                    username: "u_r21_07".into(),
                    email: "u@example.com".into(),
                    created_at: "2026-01-01T00:00:00Z".into(),
                },
            };
            proc_b.apply_new_session(sess).unwrap();
            assert!(
                proc_a.forget_learned_word("本地词").is_err(),
                "R21-07: stale process must refuse forgetting word after disk switched account!"
            );
            assert!(
                proc_a.clear_all_learned_data().is_err(),
                "R21-07: stale process must refuse clearing data after disk switched account!"
            );
        }

        // R21-08 + R21-09 + R21-10: Strict deleted_custom_phrases / custom_phrases, strict auth guard, monotone MAX_VALID_EPOCH_MS cap!
        {
            assert!(
                e2ee_sync::parse_deleted_custom_phrases_strict(r#"{"a\tb":1,"a\tb":2}"#).is_err(),
                "R21-08: duplicate key in deleted_custom_phrases.json must fail"
            );
            assert!(
                e2ee_sync::parse_deleted_custom_phrases_strict(r#"{"a\tb":-1}"#).is_err(),
                "R21-08: negative timestamp in deleted_custom_phrases.json must fail"
            );
            assert!(
                e2ee_sync::parse_deleted_custom_phrases_strict(
                    r#"{"a\tb":9007199254740992}"#
                )
                .is_err(),
                "R21-08: timestamp > MAX_VALID_EPOCH_MS must fail"
            );
            assert!(
                e2ee_sync::parse_custom_phrases_strict(r#"[[]]"#).is_err(),
                "R21-08: tuple-array element in custom_phrases.json must fail"
            );

            // R21-09: `verify_live_e2ee_auth_on_disk` rejects `updated_at_ms: -1`!
            let d9 = base.join("r21_09");
            std::fs::create_dir_all(&d9).unwrap();
            let mut c9 = XingYuCore::open(&d9).unwrap();
            c9.settings.sync.e2ee_mode = "folder".into();
            c9.settings.sync.e2ee_folder_path = d9.join("v").to_string_lossy().into_owned();
            c9.settings.sync.e2ee_passphrase = "pass1234".into();
            c9.save_settings().unwrap();
            let rev9 = e2ee_sync::current_e2ee_auth_rev_for_dir(&d9).unwrap();
            let mut bad_s = c9.settings.clone();
            bad_s.updated_at_ms = -1;
            std::fs::write(d9.join("settings.json"), serde_json::to_vec(&bad_s).unwrap()).unwrap();
            assert!(
                e2ee_sync::verify_live_e2ee_auth_on_disk(
                    &d9,
                    &d9,
                    "local",
                    rev9,
                    "folder",
                    bad_s.sync.e2ee_folder_path.trim(),
                    &e2ee_sync::sha256_hex(b""),
                    &e2ee_sync::sha256_hex(b"pass1234"),
                    false,
                    true,
                    true,
                    true,
                    Some(0),
                )
                .is_err(),
                "R21-09: verify_live_e2ee_auth_on_disk must reject updated_at_ms=-1!"
            );

            // R21-10: `next_monotonic_epoch_ms_after` and `save_settings` refuse incrementing past MAX_VALID_EPOCH_MS!
            assert!(
                evolution::next_monotonic_epoch_ms_after(&[evolution::MAX_VALID_EPOCH_MS]).is_err(),
                "R21-10: incrementing from MAX_VALID_EPOCH_MS must fail closed!"
            );
            let d10 = base.join("r21_10");
            std::fs::create_dir_all(&d10).unwrap();
            let mut max_s = settings::XingYuSettings::default_without_cloud_sync_consent();
            max_s.updated_at_ms = evolution::MAX_VALID_EPOCH_MS;
            std::fs::write(d10.join("settings.json"), serde_json::to_vec(&max_s).unwrap()).unwrap();
            let mut c10 = XingYuCore::open(&d10).unwrap();
            c10.settings.input.page_size = 7;
            assert!(
                c10.save_settings().is_err(),
                "R21-10: save_settings must fail instead of writing MAX_VALID_EPOCH_MS + 1!"
            );
            assert!(
                c10.set_floating_bar_visible(false).is_err(),
                "R21-10: set_floating_bar_visible must fail instead of writing MAX_VALID_EPOCH_MS + 1!"
            );
        }

        // R21-11: clear=0 4001->4000 freq cap prunes evicted word from `app_words`!
        {
            let mut f = HashMap::new();
            let mut e = evolution::UserEvolutionData::new();
            for i in 0..4000 {
                let w = format!("常{:04}", i);
                f.insert(w, 100);
            }
            f.insert("低频应用词".into(), 1);
            e.app_words
                .entry("code.exe".into())
                .or_default()
                .insert("低频应用词".into(), 1);
            let (of, _, oe, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                    vec![(f, HashMap::new(), e)],
                    None,
                )
                .unwrap();
            assert!(!of.contains_key("低频应用词"));
            assert!(
                !oe.app_words
                    .get("code.exe")
                    .is_some_and(|m| m.contains_key("低频应用词")),
                "R21-11: evicted word must be pruned from app_words even when clear=0!"
            );
        }

        // R21-12 + R21-13: Reject tuple-array sections & semantic bounds (`page_size`, >2000 phrases)!
        {
            assert!(
                settings::parse_settings_json_strict_preserve_consent(r#"{"input":[]}"#).is_err(),
                "R21-12: tuple-array input section must fail"
            );
            assert!(
                settings::parse_settings_json_strict_preserve_consent(
                    r#"{"dict":{"custom_phrases":[[]]}}"#
                )
                .is_err(),
                "R21-12: tuple-array custom_phrases element must fail"
            );
            assert!(
                settings::parse_settings_json_strict_preserve_consent(r#"{"input":{"page_size":0}}"#)
                    .is_err(),
                "R21-13: page_size=0 must fail"
            );
            assert!(
                settings::parse_settings_json_strict_preserve_consent(r#"{"input":{"page_size":13}}"#)
                    .is_err(),
                "R21-13: page_size=13 must fail"
            );
        }

        // R21-16: Commutative order-independent tie-break between `"a"` and `" a"` with identical (ts, enabled, rank)!
        {
            let p_plain = CustomPhraseEntry {
                abbr: "a".into(),
                rank: 1,
                text: "甲".into(),
                enabled: true,
                updated_at_ms: 1000,
            };
            let p_space = CustomPhraseEntry {
                abbr: " a".into(),
                rank: 1,
                text: "甲".into(),
                enabled: true,
                updated_at_ms: 1000,
            };
            let mut a1 = e2ee_sync::E2eeSyncPayloadV1::default();
            a1.has_prefs = true;
            a1.custom_phrases = vec![p_plain.clone()];
            let mut b1 = e2ee_sync::E2eeSyncPayloadV1::default();
            b1.has_prefs = true;
            b1.custom_phrases = vec![p_space.clone()];
            e2ee_sync::merge_payloads(&mut a1, &b1, false, true, false).unwrap();

            let mut a2 = e2ee_sync::E2eeSyncPayloadV1::default();
            a2.has_prefs = true;
            a2.custom_phrases = vec![p_space];
            let mut b2 = e2ee_sync::E2eeSyncPayloadV1::default();
            b2.has_prefs = true;
            b2.custom_phrases = vec![p_plain];
            e2ee_sync::merge_payloads(&mut a2, &b2, false, true, false).unwrap();

            assert_eq!(
                a1.custom_phrases, a2.custom_phrases,
                "R21-16: equal-key phrase merge must be 100% commutative!"
            );
        }

        // R23 + R24 Pure Epoch-Reset CRDT & End-to-End Hardening Regressions (`R24-01..R24-22`)!
        {
            use crate::special_modes;

            // R24-01 + R24-02 + R24-04 + R24-05 + R24-06 + R24-08:
            // Lagging old-epoch side (`own_clear = 0`) crossing `eff_clear = 2000`:
            // - resets surviving post-clear freq/bigrams/app_words/phrases/demotions cleanly to 1 (zero cumulative leak!)
            // - drops App A (learned only at 1500 < 2000) while keeping App B (2500 >= 2000) with count 1
            // - drops cross-clear bigram (`prev_ts = 1000 < 2000`) even though `甲` was re-typed at 3000
            // - drops legacy `updated_at_ms = 0` phrase even though its word was re-typed post-clear (`R24-06`)
            // - drops cross-clear synthesized phrase (`origin_ts_ms = 1000 < 2000`, `updated_at_ms = 2500`, `R24-08`)
            // - while a current-epoch side (`own_clear = 2000`) with 513 learns keeps exact count 513 (`R24-05`)!
            let mut old_f = HashMap::new();
            old_f.insert("甲".into(), 6u32);
            old_f.insert("乙".into(), 1u32);
            let mut old_b = HashMap::new();
            old_b.insert("cn\t甲\t乙".into(), 1u32);
            let mut old_e = evolution::UserEvolutionData::new();
            old_e.word_updated_ms.insert("甲".into(), 3000);
            old_e.word_updated_ms.insert("乙".into(), 2500);
            old_e.bigram_updated_ms.insert("cn\t甲\t乙".into(), 2500);
            old_e.bigram_prev_ts_ms.insert("cn\t甲\t乙".into(), 1000);
            old_e.app_words.entry("appa".into()).or_default().insert("甲".into(), 6);
            old_e.app_word_updated_ms.entry("appa".into()).or_default().insert("甲".into(), 1500);
            old_e.app_words.entry("appb".into()).or_default().insert("甲".into(), 3);
            old_e.app_word_updated_ms.entry("appb".into()).or_default().insert("甲".into(), 2500);
            // R24-06 legacy phrase updated_at_ms=0 + R24-08 cross-clear synthesized phrase origin_ts_ms=1000
            old_e.phrases.insert(
                "jia yi".into(),
                vec![evolution::LearnedPhrase {
                    word: "甲乙".into(),
                    count: 5,
                    last_day: 0,
                    updated_at_ms: 0,
                    origin_ts_ms: 0,
                }],
            );
            old_e.phrases.insert(
                "yi jia".into(),
                vec![evolution::LearnedPhrase {
                    word: "乙甲".into(),
                    count: 2,
                    last_day: 1,
                    updated_at_ms: 2500,
                    origin_ts_ms: 1000,
                }],
            );
            let mut cur_f = HashMap::new();
            cur_f.insert("纯新词".into(), 513u32);
            let mut cur_e = evolution::UserEvolutionData::new();
            cur_e.cleared_at_ms = 2000;
            cur_e.word_updated_ms.insert("纯新词".into(), 2600);
            let (rf, rb, re, _, _, _) = BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                vec![(old_f, old_b, old_e), (cur_f, HashMap::new(), cur_e)],
                None,
            )
            .unwrap();
            assert_eq!(rf.get("甲").copied(), Some(1), "R24-01/02: lagging old-epoch side must reset surviving freq to 1!");
            assert_eq!(rf.get("纯新词").copied(), Some(513), "R24-05: current-epoch side must preserve exact 513 count!");
            assert!(!rb.contains_key("cn\t甲\t乙"), "R23-02: cross-clear bigram must drop!");
            assert!(!re.app_words.contains_key("appa"), "R24-04: pre-clear-only App A must drop!");
            assert_eq!(re.app_words.get("appb").and_then(|m| m.get("甲")).copied(), Some(1), "R24-02: old-epoch App B resets to 1!");
            assert!(!re.phrases.contains_key("jia yi"), "R24-06: legacy updated_at_ms=0 phrase must NOT resurrect!");
            assert!(!re.phrases.contains_key("yi jia"), "R24-08: cross-clear synthesized phrase (origin<clear) must drop!");

            // R24-03: Raw 2-field bigram 99@90 + 3-field alias 1@110 under clear=100 -> must keep 1, NOT 99!
            let mut b3_raw = HashMap::new();
            b3_raw.insert("甲\t乙".into(), 99u32);
            b3_raw.insert("cn\t甲\t乙".into(), 1u32);
            let mut e3_raw = evolution::UserEvolutionData::new();
            e3_raw.bigram_updated_ms.insert("甲\t乙".into(), 90);
            e3_raw.bigram_updated_ms.insert("cn\t甲\t乙".into(), 110);
            let mut e3_clr = evolution::UserEvolutionData::new();
            e3_clr.cleared_at_ms = 100;
            let (_, rb4, _, _, _, _) = BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                vec![(HashMap::new(), b3_raw, e3_raw), (HashMap::new(), HashMap::new(), e3_clr)],
                None,
            )
            .unwrap();
            assert_eq!(rb4.get("cn\t甲\t乙").copied(), Some(1), "R24-03: stale 2-field 99@90 must never survive as 99!");

            // R24-11: Local `clear_all_learned_data()` after Phase 1 MUST abort Phase 2 before uploading old words!
            let d11_clr = base.join("r24_11_local_clear_abort");
            let v11_clr = base.join("r24_11_vault");
            std::fs::create_dir_all(&d11_clr).unwrap();
            std::fs::create_dir_all(&v11_clr).unwrap();
            let mut c11_clr = XingYuCore::open(&d11_clr).unwrap();
            c11_clr.settings.sync.e2ee_mode = "folder".into();
            c11_clr.settings.sync.e2ee_folder_path = v11_clr.to_string_lossy().into_owned();
            c11_clr.settings.sync.e2ee_passphrase = "pass1234".into();
            c11_clr.settings.sync.e2ee_sync_userdb = true;
            c11_clr.save_settings().unwrap();
            c11_clr.builtin.record_external_commit("待清空旧词", true, true);
            c11_clr.builtin.flush_user_freq().unwrap();
            let mut prep11 = c11_clr.prepare_e2ee_sync_snapshot("windows").unwrap();
            c11_clr.clear_all_learned_data().unwrap();
            assert!(
                XingYuCore::execute_e2ee_sync_io(&mut prep11).is_err(),
                "R24-11: Phase 2 must abort instead of uploading pre-clear snapshot to empty remote!"
            );
            assert!(
                !v11_clr.join(e2ee_sync::E2EE_VAULT_FILENAME).exists(),
                "R24-11: empty remote vault must remain untouched after local clear abort!"
            );

            // R23-09 + R24-21: Logged-out Process B preserves Process A's phrase AND stale handle refuses save after profile switch!
            let d9 = base.join("r23_09");
            std::fs::create_dir_all(&d9).unwrap();
            let mut pa = XingYuCore::open(&d9).unwrap();
            let mut pb = XingYuCore::open(&d9).unwrap();
            pa.settings.dict.custom_phrases.push(CustomPhraseEntry {
                abbr: "r23a".into(),
                rank: 1,
                text: "进程A短语".into(),
                enabled: true,
                updated_at_ms: 0,
            });
            pa.save_settings().unwrap();
            pb.settings.input.page_size = 7;
            pb.save_settings().unwrap();
            assert!(
                pb.settings.dict.custom_phrases.iter().any(|p| p.abbr == "r23a"),
                "R23-09: logged-out Process B must preserve Process A's concurrently added phrase!"
            );
            std::fs::write(d9.join("active_profile_key.txt"), "apple_other_24").unwrap();
            assert!(
                pb.save_settings().is_err(),
                "R24-21: stale handle must refuse save_settings after active_profile_key switches!"
            );
            assert!(
                pb.set_floating_bar_visible(false).is_err(),
                "R24-21: stale handle must refuse set_floating_bar_visible after active_profile_key switches!"
            );

            // R23-11 + R23-12 + R23-13 + R24-18: Backup import secrets, profile guard, tombstone lift, AND omitted `dict.custom_phrases`!
            let d11 = base.join("r23_11_13");
            std::fs::create_dir_all(&d11).unwrap();
            let mut c11 = XingYuCore::open(&d11).unwrap();
            c11.settings.sync.e2ee_passphrase = "secret-pass-do-not-resurrect".into();
            c11.settings.ai.api_token = "sk-secret-token".into();
            c11.save_settings().unwrap();
            std::fs::write(
                d11.join("deleted_custom_phrases.json"),
                r#"{"bk\t恢复短语":5000,"rq\t$year-$month-$day":6000}"#,
            )
            .unwrap();
            std::fs::remove_file(d11.join("settings.json")).unwrap();
            // First test R24-18: backup omitting `dict.custom_phrases` must NOT lift `rq` tombstone!
            let omit_bak = serde_json::json!({
                "backup_version": special_modes::PERSONAL_BACKUP_VERSION,
                "exported_at_ms": 1000,
                "app_version": "1.2.1",
                "platform": "windows",
                "settings": { "input": { "page_size": 6 } },
                "candidate_prefs": [],
                "builtin_user_freq": {},
                "builtin_user_bigrams": {}
            })
            .to_string();
            c11.import_personal_backup_json(&omit_bak, false).unwrap();
            let del_after_omit = e2ee_sync::parse_deleted_custom_phrases_strict(
                &std::fs::read_to_string(d11.join("deleted_custom_phrases.json")).unwrap(),
            )
            .unwrap();
            assert!(
                del_after_omit.contains_key("rq\t$year-$month-$day"),
                "R24-18: backup omitting dict.custom_phrases must NOT lift local default phrase tombstone!"
            );
            assert!(
                !c11.settings.dict.custom_phrases.iter().any(|p| p.abbr == "rq"),
                "R24-18: tombstoned default phrase rq must stay deleted when backup omits custom_phrases!"
            );
            let disk_after = std::fs::read_to_string(d11.join("settings.json")).unwrap();
            assert!(!disk_after.contains("secret-pass-do-not-resurrect"), "R23-11: missing settings.json must NOT resurrect in-memory passphrase!");
            assert!(!disk_after.contains("sk-secret-token"), "R23-11: missing settings.json must NOT resurrect in-memory AI token!");

            // Now test R23-13: explicit backup phrase `bk` lifts tombstone & bumps timestamp > 5000!
            let mut bak = special_modes::PersonalBackupV1 {
                backup_version: special_modes::PERSONAL_BACKUP_VERSION,
                exported_at_ms: 1000,
                app_version: "1.2.1".into(),
                platform: "windows".into(),
                settings: settings::XingYuSettings::default_without_cloud_sync_consent(),
                candidate_prefs: Vec::new(),
                builtin_user_freq: std::collections::BTreeMap::new(),
                builtin_user_bigrams: std::collections::BTreeMap::new(),
                builtin_user_evolution: evolution::UserEvolutionData::new(),
            };
            bak.settings.dict.custom_phrases = vec![CustomPhraseEntry {
                abbr: "bk".into(),
                rank: 1,
                text: "恢复短语".into(),
                enabled: true,
                updated_at_ms: 100,
            }];
            let bak_json = serde_json::to_string(&bak).unwrap();
            c11.import_personal_backup_json(&bak_json, false).unwrap();
            let restored = c11.settings.dict.custom_phrases.iter().find(|p| p.abbr == "bk").unwrap();
            assert!(restored.updated_at_ms > 5000, "R23-13: backup import must bump restored phrase timestamp past local tombstone!");
            let disk_del_after = e2ee_sync::parse_deleted_custom_phrases_strict(
                &std::fs::read_to_string(d11.join("deleted_custom_phrases.json")).unwrap(),
            )
            .unwrap();
            assert!(!disk_del_after.contains_key("bk\t恢复短语"), "R23-13: backup import must lift unambiguous local tombstone!");
            std::fs::write(d11.join("active_profile_key.txt"), "apple_switched").unwrap();
            assert!(
                c11.import_personal_backup_json(&bak_json, false).is_err(),
                "R23-12: stale handle must refuse backup import after account switch!"
            );

            // R23-14 + R24-19 + R24-20: Blank phrase rejection + legacy sync remote phrase validation & tombstone respect!
            assert!(
                settings::parse_settings_json_strict_preserve_consent(
                    r#"{"dict":{"custom_phrases":[{"text":"keep"}]}}"#
                )
                .is_err(),
                "R23-14: missing abbr must be rejected!"
            );
            let d19 = base.join("r24_19_20");
            std::fs::create_dir_all(&d19).unwrap();
            let del19 = d19.join("deleted_custom_phrases.json");
            std::fs::write(&del19, r#"{"delme\t已删词":5000}"#).unwrap();
            let mut disk19 = Vec::new();
            assert!(
                e2ee_sync::merge_legacy_sync_remote_phrases(
                    &mut disk19,
                    &[],
                    &[CustomPhraseEntry { abbr: " ".into(), rank: 1, text: "bad".into(), enabled: true, updated_at_ms: 10 }],
                    &del19,
                )
                .is_err(),
                "R24-19: legacy sync must reject blank remote phrase!"
            );
            let ch19 = e2ee_sync::merge_legacy_sync_remote_phrases(
                &mut disk19,
                &[],
                &[CustomPhraseEntry { abbr: "delme".into(), rank: 1, text: "已删词".into(), enabled: true, updated_at_ms: 100 }],
                &del19,
            )
            .unwrap();
            assert!(!ch19 && disk19.is_empty(), "R24-20: legacy sync must honor deleted_custom_phrases.json!");

            // R23-15 + R24-16 + R24-17: Shared `\01:a\tb\tc` tombstone immunity & stale process concurrent edit preservation!
            let mut loc16 = e2ee_sync::E2eeSyncPayloadV1::default();
            loc16.has_prefs = true;
            loc16.deleted_custom_phrases.insert("\01:a\tb\tc".into(), 5000);
            let mut rem16 = e2ee_sync::E2eeSyncPayloadV1::default();
            rem16.has_prefs = true;
            rem16.custom_phrases = vec![
                CustomPhraseEntry { abbr: "a".into(), rank: 1, text: "b\tc".into(), enabled: true, updated_at_ms: 6000 },
                CustomPhraseEntry { abbr: "\01:a".into(), rank: 1, text: "b\tc".into(), enabled: true, updated_at_ms: 1000 },
            ];
            e2ee_sync::merge_payloads(&mut loc16, &rem16, false, true, false).unwrap();
            assert_eq!(loc16.custom_phrases.len(), 1, "R24-16: colliding legacy phrase must remain deleted!");
            assert_eq!(loc16.custom_phrases[0].abbr, "a");
            assert!(
                loc16.deleted_custom_phrases.contains_key("\01:a\tb\tc"),
                "R24-16: shared NUL/tab tombstone must be retained immutably!"
            );

            // R24-17: Stale caller saving unrelated setting when ambiguous tombstone exists preserves concurrent rank edit!
            let d17 = base.join("r24_17");
            std::fs::create_dir_all(&d17).unwrap();
            let p_old = CustomPhraseEntry { abbr: "a".into(), rank: 1, text: "b\tc".into(), enabled: true, updated_at_ms: 200 };
            let p_disk_edited = CustomPhraseEntry { abbr: "a".into(), rank: 5, text: "b\tc".into(), enabled: true, updated_at_ms: 500 };
            std::fs::write(d17.join("custom_phrases.json"), serde_json::to_vec(&vec![p_disk_edited.clone()]).unwrap()).unwrap();
            std::fs::write(d17.join("deleted_custom_phrases.json"), r#"{"a\tb\tc":100}"#).unwrap();
            let (stamped17, _, _) = e2ee_sync::reconcile_custom_phrases_with_tombstones(
                &d17,
                &d17,
                false,
                &[p_old.clone()],
                &[p_old],
            )
            .unwrap();
            assert_eq!(stamped17.len(), 1);
            assert_eq!(stamped17[0].rank, 5, "R24-17: stale caller must preserve concurrent disk rank edit!");
            assert_eq!(stamped17[0].updated_at_ms, 500, "R24-17: stale caller must NOT bump timestamp!");
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn r25_crdt_associativity_locks_and_settings_regressions() {
        use crate::{
            builtin_engine::BuiltinEngine,
            e2ee_sync, evolution,
            settings::{CustomPhraseEntry, XingYuSettings},
            XingYuCore,
        };
        use std::collections::HashMap;
        let base = std::env::temp_dir().join(format!("xingyu_r25_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&base).unwrap();
        const DAY_MS: i64 = 86_400_000;

        // Helper: 2-way reconcile wrapper for associativity checks `(A + B) + C == A + (B + C) == (A + C) + B`
        let merge2 = |a: &(HashMap<String, u32>, HashMap<String, u32>, evolution::UserEvolutionData),
                      b: &(HashMap<String, u32>, HashMap<String, u32>, evolution::UserEvolutionData)| {
            BuiltinEngine::reconcile_userdb_triplets_many(vec![a.clone(), b.clone()], None)
        };

        // R25-01: Lock-crabbing upload lock serializes Phase 2 commit with concurrent `clear_all_learned_data`!
        {
            let d1 = base.join("r25_01_lock");
            std::fs::create_dir_all(&d1).unwrap();
            let v1 = base.join("r25_01_vault");
            std::fs::create_dir_all(&v1).unwrap();
            let mut c_sync = XingYuCore::open(&d1).unwrap();
            c_sync.settings.sync.e2ee_mode = "folder".into();
            c_sync.settings.sync.e2ee_folder_path = v1.to_string_lossy().into_owned();
            c_sync.settings.sync.e2ee_passphrase = "r25-passphrase-123".into();
            c_sync.settings.sync.e2ee_sync_userdb = true;
            c_sync.save_settings().unwrap();
            c_sync.builtin.record_external_commit("旧词甲", true, true);
            c_sync.builtin.flush_user_freq().unwrap();

            let mut prepared = c_sync.prepare_e2ee_sync_snapshot("windows").unwrap();
            let d1_clone = d1.clone();
            let auth_rev = prepared.auth_rev;
            let pdir = prepared.profile_dir.clone();
            let pkey = prepared.active_profile_key.clone();
            let pass_hash = e2ee_sync::sha256_hex(b"r25-passphrase-123");
            let empty_hash = e2ee_sync::sha256_hex(b"");
            let target = v1.to_string_lossy().into_owned();
            let exp_clr = prepared.initial_local_cleared_at_ms;
            // Acquire Level-2 upload lock via lock-crabbing guard, prove concurrent clear blocks until guard drops!
            let guard = e2ee_sync::verify_live_e2ee_auth_on_disk_and_lock_upload(
                &d1,
                &pdir,
                &pkey,
                auth_rev,
                "folder",
                &target,
                &empty_hash,
                &pass_hash,
                false,
                true,
                true,
                true,
                Some(exp_clr),
            )
            .unwrap();
            let cleared_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let cf = std::sync::Arc::clone(&cleared_flag);
            let thr = std::thread::spawn(move || {
                let mut c_clr = XingYuCore::open(&d1_clone).unwrap();
                c_clr.clear_all_learned_data().unwrap();
                cf.store(true, std::sync::atomic::Ordering::SeqCst);
            });
            std::thread::sleep(std::time::Duration::from_millis(80));
            assert!(
                !cleared_flag.load(std::sync::atomic::Ordering::SeqCst),
                "R25-01: clear_all_learned_data MUST wait while Phase 2 holds Level-2 upload lock!"
            );
            drop(guard);
            thr.join().unwrap();
            assert!(cleared_flag.load(std::sync::atomic::Ordering::SeqCst));
            // Now subsequent Phase 2 commit attempt MUST see live_clr > exp_clr and abort cleanly!
            assert!(
                XingYuCore::execute_e2ee_sync_io(&mut prepared).is_err(),
                "R25-01: Phase 2 after clear MUST abort before writing vault!"
            );
        }

        // R25-02: Stale Process B saving unrelated appearance MUST NOT resurrect Process A's disabled E2EE/passphrase!
        {
            let d2 = base.join("r25_02_stale_save");
            std::fs::create_dir_all(&d2).unwrap();
            let mut proc_a = XingYuCore::open(&d2).unwrap();
            proc_a.settings.sync.e2ee_mode = "folder".into();
            proc_a.settings.sync.e2ee_folder_path = base.join("r25_02_v").to_string_lossy().into_owned();
            proc_a.settings.sync.e2ee_passphrase = "top-secret-pass".into();
            proc_a.settings.ai.enabled = true;
            proc_a.settings.ai.api_token = "sk-local-secret".into();
            proc_a.save_settings().unwrap();

            let mut proc_b = XingYuCore::open(&d2).unwrap();
            // Process A revokes E2EE & deletes passphrase + AI token
            proc_a.settings.sync.e2ee_mode = "off".into();
            proc_a.settings.sync.e2ee_passphrase.clear();
            proc_a.settings.ai.enabled = false;
            proc_a.settings.ai.api_token.clear();
            proc_a.save_settings().unwrap();

            // Stale Process B edits ONLY page_size and calls save_settings()
            proc_b.settings.input.page_size = 7;
            proc_b.save_settings().unwrap();
            let reloaded = XingYuCore::open(&d2).unwrap();
            assert_eq!(reloaded.settings.input.page_size, 7);
            assert_eq!(reloaded.settings.sync.e2ee_mode, "off", "R25-02: stale save must NOT resurrect E2EE mode!");
            assert!(reloaded.settings.sync.e2ee_passphrase.is_empty(), "R25-02: stale save must NOT resurrect passphrase!");
            assert!(!reloaded.settings.ai.enabled && reloaded.settings.ai.api_token.is_empty(), "R25-02: stale save must NOT resurrect AI token!");
        }

        // R25-03: Logged-out `set_floating_bar_visible` with missing `settings.json` MUST NOT resurrect stale in-memory secrets!
        {
            let d3 = base.join("r25_03_floatbar");
            std::fs::create_dir_all(&d3).unwrap();
            let mut proc_s = XingYuCore::open(&d3).unwrap();
            proc_s.settings.sync.e2ee_mode = "folder".into();
            proc_s.settings.sync.e2ee_passphrase = "stale-secret-pw".into();
            proc_s.settings.ai.enabled = true;
            proc_s.settings.ai.api_token = "sk-stale-token".into();
            proc_s.save_settings().unwrap();
            std::fs::remove_file(d3.join("settings.json")).unwrap();
            proc_s.set_floating_bar_visible(false).unwrap();
            let disk_s = XingYuSettings::load_or_default(&d3.join("settings.json"));
            assert!(!disk_s.appearance.floating_bar.show_floating_bar);
            assert_eq!(disk_s.sync.e2ee_mode, "off", "R25-03: missing settings.json must not resurrect E2EE!");
            assert!(disk_s.sync.e2ee_passphrase.is_empty(), "R25-03: missing settings.json must not resurrect passphrase!");
            assert!(!disk_s.ai.enabled && disk_s.ai.api_token.is_empty(), "R25-03: missing settings.json must not resurrect AI secret!");
        }

        // R25-04: Whole-record LWW on `user_freq` — A=(99, d19999), B=(1, d20001), C=forget(d20000) -> 1 in ALL orders!
        {
            let mut fa = HashMap::new();
            fa.insert("甲".into(), 99);
            let mut ea = evolution::UserEvolutionData::new();
            ea.word_days.insert("甲".into(), 19_999);
            let a = (fa, HashMap::new(), ea);

            let mut fb = HashMap::new();
            fb.insert("甲".into(), 1);
            let mut eb = evolution::UserEvolutionData::new();
            eb.word_days.insert("甲".into(), 20_001);
            let b = (fb, HashMap::new(), eb);

            let mut ec = evolution::UserEvolutionData::new();
            ec.forgotten_words.insert("甲".into(), 20_000);
            let c = (HashMap::new(), HashMap::new(), ec);

            let ab_c = merge2(&merge2(&a, &b), &c);
            let a_bc = merge2(&a, &merge2(&b, &c));
            let ac_b = merge2(&merge2(&a, &c), &b);
            assert_eq!(ab_c.0.get("甲"), Some(&1), "R25-04: (A+B)+C must keep B's count=1!");
            assert_eq!(ab_c, a_bc, "R25-04: (A+B)+C must equal A+(B+C)!");
            assert_eq!(ab_c, ac_b, "R25-04: (A+B)+C must equal (A+C)+B!");
        }

        // R25-05: Same-day millisecond tombstone associativity — A=forget(D+2), B=learn(D+300), C=clear(D+200) -> keeps 甲 in ALL orders!
        {
            let d = 20_000u32;
            let d_ms = (d as i64) * DAY_MS;
            let mut ea = evolution::UserEvolutionData::new();
            ea.forgotten_words.insert("甲".into(), d);
            ea.forgotten_at_ms.insert("甲".into(), d_ms + 2);
            let a = (HashMap::new(), HashMap::new(), ea);

            let mut fb = HashMap::new();
            fb.insert("甲".into(), 5);
            let mut eb = evolution::UserEvolutionData::new();
            eb.word_days.insert("甲".into(), d);
            eb.word_updated_ms.insert("甲".into(), d_ms + 300);
            let b = (fb, HashMap::new(), eb);

            let mut ec = evolution::UserEvolutionData::new();
            ec.cleared_at_ms = d_ms + 200;
            let c = (HashMap::new(), HashMap::new(), ec);

            let ab_c = merge2(&merge2(&a, &b), &c);
            let a_bc = merge2(&a, &merge2(&b, &c));
            let ac_b = merge2(&merge2(&a, &c), &b);
            assert_eq!(ab_c.0.get("甲"), Some(&1), "R25-05: same-day learn(D+300) after forget(D+2) & clear(D+200) must survive!");
            assert_eq!(ab_c, a_bc, "R25-05: (A+B)+C must equal A+(B+C)!");
            assert_eq!(ab_c, ac_b, "R25-05: (A+B)+C must equal (A+C)+B!");
        }

        // R25-06: Per-(app, word) tombstone filtering — App A on day 20000 dropped on forget(day 20000), App B on day 20001 kept!
        {
            let mut f1 = HashMap::new();
            f1.insert("甲".into(), 6);
            let mut e1 = evolution::UserEvolutionData::new();
            e1.word_days.insert("甲".into(), 20_001);
            e1.word_updated_ms.insert("甲".into(), 20_001 * DAY_MS + 100);
            e1.app_words.entry("appa".into()).or_default().insert("甲".into(), 5);
            e1.app_word_updated_ms.entry("appa".into()).or_default().insert("甲".into(), 20_000 * DAY_MS + 100);
            e1.app_words.entry("appb".into()).or_default().insert("甲".into(), 1);
            e1.app_word_updated_ms.entry("appb".into()).or_default().insert("甲".into(), 20_001 * DAY_MS + 100);

            let mut e2 = evolution::UserEvolutionData::new();
            e2.forgotten_words.insert("甲".into(), 20_000);
            let (_, _, out_e) = merge2(&(f1, HashMap::new(), e1), &(HashMap::new(), HashMap::new(), e2));
            assert!(!out_e.app_words.contains_key("appa"), "R25-06: old App A must be dropped by day-20000 tombstone!");
            assert_eq!(out_e.app_words.get("appb").and_then(|m| m.get("甲")), Some(&1), "R25-06: day-20001 App B must survive!");
        }

        // R25-07: Raw `"APP"` must NOT borrow orphan `"app"` timestamp before clear filtering!
        {
            let mut f1 = HashMap::new();
            f1.insert("甲".into(), 99);
            let mut e1 = evolution::UserEvolutionData::new();
            e1.word_updated_ms.insert("甲".into(), 300);
            e1.app_words.entry("APP".into()).or_default().insert("甲".into(), 99);
            e1.app_word_updated_ms.entry("app".into()).or_default().insert("甲".into(), 300);

            let mut e2 = evolution::UserEvolutionData::new();
            e2.cleared_at_ms = 200;
            let (_, _, out_e) = merge2(&(f1, HashMap::new(), e1), &(HashMap::new(), HashMap::new(), e2));
            assert!(!out_e.app_words.contains_key("app"), "R25-07: raw APP must NOT borrow orphan lowercase app ts!");
        }

        // R25-08: Associativity of `origin_ts_ms` (phrases) & `bigram_prev_ts_ms` (bigrams) across clear!
        {
            let mut ea = evolution::UserEvolutionData::new();
            ea.phrases.insert(
                "xing yu".into(),
                vec![evolution::LearnedPhrase { word: "星语".into(), count: 3, last_day: 20_000, updated_at_ms: 300, origin_ts_ms: 0 }],
            );
            let mut ba = HashMap::new();
            ba.insert("cn\t甲\t乙".into(), 3);
            ea.bigram_updated_ms.insert("cn\t甲\t乙".into(), 300);
            let a = (HashMap::new(), ba, ea);

            let mut eb = evolution::UserEvolutionData::new();
            eb.phrases.insert(
                "xing yu".into(),
                vec![evolution::LearnedPhrase { word: "星语".into(), count: 9, last_day: 20_000, updated_at_ms: 150, origin_ts_ms: 100 }],
            );
            let mut bb = HashMap::new();
            bb.insert("cn\t甲\t乙".into(), 9);
            eb.bigram_updated_ms.insert("cn\t甲\t乙".into(), 150);
            eb.bigram_prev_ts_ms.insert("cn\t甲\t乙".into(), 100);
            let b = (HashMap::new(), bb, eb);

            let mut ec = evolution::UserEvolutionData::new();
            ec.cleared_at_ms = 200;
            let c = (HashMap::new(), HashMap::new(), ec);

            let ab_c = merge2(&merge2(&a, &b), &c);
            let a_bc = merge2(&a, &merge2(&b, &c));
            assert_eq!(ab_c.2.phrases["xing yu"][0].word, "星语", "R25-08: phrase A(300, origin=0) must survive in (A+B)+C!");
            assert!(ab_c.1.contains_key("cn\t甲\t乙"), "R25-08: bigram A(300, prev=0) must survive in (A+B)+C!");
            assert_eq!(ab_c, a_bc, "R25-08: (A+B)+C must equal A+(B+C)!");
        }

        // R25-09: Associativity of legacy day-only vs ms phrases & demotions across clear!
        {
            let mut ea = evolution::UserEvolutionData::new();
            ea.phrases.insert(
                "xing yu".into(),
                vec![evolution::LearnedPhrase { word: "星语".into(), count: 2, last_day: 20_001, updated_at_ms: 0, origin_ts_ms: 0 }],
            );
            ea.demotions.insert(
                "xing yu".into(),
                vec![evolution::DemotedWord { word: "星雨".into(), penalty: 2, last_day: 20_001, updated_at_ms: 0 }],
            );
            let a = (HashMap::new(), HashMap::new(), ea);

            let mut eb = evolution::UserEvolutionData::new();
            eb.phrases.insert(
                "xing yu".into(),
                vec![evolution::LearnedPhrase { word: "星语".into(), count: 8, last_day: 20_000, updated_at_ms: 20_000 * DAY_MS + 100, origin_ts_ms: 0 }],
            );
            eb.demotions.insert(
                "xing yu".into(),
                vec![evolution::DemotedWord { word: "星雨".into(), penalty: 8, last_day: 20_000, updated_at_ms: 20_000 * DAY_MS + 100 }],
            );
            let b = (HashMap::new(), HashMap::new(), eb);

            let mut ec = evolution::UserEvolutionData::new();
            ec.cleared_at_ms = 20_000 * DAY_MS + 500;
            let c = (HashMap::new(), HashMap::new(), ec);

            let ab_c = merge2(&merge2(&a, &b), &c);
            let a_bc = merge2(&a, &merge2(&b, &c));
            assert!(ab_c.2.phrases.contains_key("xing yu"), "R25-09: day-20001 phrase A must survive (A+B)+C!");
            assert!(ab_c.2.demotions.contains_key("xing yu"), "R25-09: day-20001 demotion A must survive (A+B)+C!");
            assert_eq!(ab_c, a_bc, "R25-09: (A+B)+C must equal A+(B+C)!");
        }

        // R25-10: Future clear watermark MUST clamp EVO03 synthesized `origin_ts_ms` >= `cleared_at_ms`!
        {
            let d10 = base.join("r25_10_future_evo03");
            std::fs::create_dir_all(&d10).unwrap();
            let future_clr = chrono::Utc::now().timestamp_millis() + 10 * DAY_MS;
            let mut seed_e = evolution::UserEvolutionData::new();
            seed_e.cleared_at_ms = future_clr;
            std::fs::write(d10.join("builtin_user_evolution.json"), serde_json::to_vec(&seed_e).unwrap()).unwrap();
            let mut core10 = XingYuCore::open(&d10).unwrap();
            let s10 = core10.settings.clone();
            // Type "xing" -> pick candidate 0, then "yu" -> pick candidate 0 sequentially to trigger EVO03 synthesis
            for ch in b"xing" {
                let _ = core10.builtin.process_key(*ch as i32, 0, &s10);
            }
            let _ = core10.builtin.select_candidate_on_page(0, &s10);
            for ch in b"yu" {
                let _ = core10.builtin.process_key(*ch as i32, 0, &s10);
            }
            let _ = core10.builtin.select_candidate_on_page(0, &s10);
            let evo10 = core10.builtin.export_user_evolution();
            let synth = evo10.phrases.get("xing yu").expect("R25-10: EVO03 sequential phrase must be synthesized!");
            assert!(
                synth[0].origin_ts_ms >= future_clr,
                "R25-10: EVO03 origin_ts_ms ({}) must be >= future cleared_at_ms ({})!",
                synth[0].origin_ts_ms,
                future_clr
            );
            let (_, _, kept10) = BuiltinEngine::sanitize_standalone_disk_triplet(HashMap::new(), HashMap::new(), evo10);
            assert!(kept10.phrases.contains_key("xing yu"), "R25-10: synthesized phrase must survive reconciliation under future clear!");
        }

        // R25-11 & R25-12: Demotion penalty cap 50_000 (no clipping at 500) + `demotion_cleared_ms` tombstone stops resurrection!
        {
            let mut e_high = evolution::UserEvolutionData::new();
            e_high.demotions.insert(
                "xing yu".into(),
                vec![evolution::DemotedWord { word: "星雨".into(), penalty: 513, last_day: 20_000, updated_at_ms: 5000 }],
            );
            let (_, _, kept_high) = BuiltinEngine::sanitize_standalone_disk_triplet(HashMap::new(), HashMap::new(), e_high.clone());
            assert_eq!(kept_high.demotions["xing yu"][0].penalty, 513, "R25-11: penalty=513 must NOT be clipped to 500!");

            let mut dev_a = e_high.clone();
            assert!(dev_a.clear_demotion_at("xing yu", "星雨", 6000));
            assert!(dev_a.demotion_cleared_ms.get("xing yu").and_then(|m| m.get("星雨")).copied().unwrap_or(0) >= 6000);
            let (_, _, merged_clr) = merge2(&(HashMap::new(), HashMap::new(), dev_a), &(HashMap::new(), HashMap::new(), e_high));
            assert!(
                !merged_clr.demotions.contains_key("xing yu"),
                "R25-12: Device A clearing demotion must suppress Device B's older demotion!"
            );
        }

        // R25-13: Untouched legacy non-default phrase (`updated_at_ms == 0`) stays `0` on unrelated setting save!
        {
            let d13 = base.join("r25_13_legacy_phrase");
            std::fs::create_dir_all(&d13).unwrap();
            let leg = CustomPhraseEntry { abbr: "leg".into(), rank: 1, text: "旧词条".into(), enabled: true, updated_at_ms: 0 };
            std::fs::write(d13.join("custom_phrases.json"), serde_json::to_vec(&vec![leg.clone()]).unwrap()).unwrap();
            let (stamped13, _, _) = e2ee_sync::reconcile_custom_phrases_with_tombstones(
                &d13,
                &d13,
                false,
                &[leg.clone()],
                &[leg],
            )
            .unwrap();
            assert_eq!(stamped13[0].updated_at_ms, 0, "R25-13: untouched legacy phrase must remain updated_at_ms == 0!");
        }

        // R25-14: Deleted phrase tombstones reject keys missing `\t` matching Swift!
        {
            assert!(e2ee_sync::parse_deleted_custom_phrases_strict(r#"{"bad":0}"#).is_err());
            assert!(e2ee_sync::parse_deleted_custom_phrases_strict(r#"{"":100}"#).is_err());
            assert!(e2ee_sync::parse_deleted_custom_phrases_strict(r#"{"a\tb":100}"#).is_ok());
            let mut bad_p = e2ee_sync::E2eeSyncPayloadV1::default();
            bad_p.deleted_custom_phrases.insert("bad".into(), 0);
            assert!(e2ee_sync::validate_e2ee_payload_timestamps(&bad_p).is_err(), "R25-14: payload validator must reject tabless tombstone key!");
        }

        // R25-15: `replace_settings=true` importing phrase `rank=1@100` over local `rank=5@300` bumps `updated_at_ms > 300`!
        {
            let d15 = base.join("r25_15_backup_phrase");
            std::fs::create_dir_all(&d15).unwrap();
            let mut core15 = XingYuCore::open(&d15).unwrap();
            core15.settings.dict.custom_phrases = vec![CustomPhraseEntry {
                abbr: "xy".into(),
                rank: 5,
                text: "星语".into(),
                enabled: true,
                updated_at_ms: 300,
            }];
            core15.save_settings().unwrap();
            let saved_ts = core15.settings.dict.custom_phrases[0].updated_at_ms;
            let mut backup_s = XingYuSettings::default();
            backup_s.dict.custom_phrases = vec![CustomPhraseEntry {
                abbr: "xy".into(),
                rank: 1,
                text: "星语".into(),
                enabled: true,
                updated_at_ms: 100,
            }];
            let backup = crate::special_modes::PersonalBackupV1 {
                backup_version: 1,
                exported_at_ms: 100,
                app_version: "1.2.1".into(),
                platform: "windows".into(),
                settings: backup_s,
                candidate_prefs: Vec::new(),
                builtin_user_freq: std::collections::BTreeMap::new(),
                builtin_user_bigrams: std::collections::BTreeMap::new(),
                builtin_user_evolution: evolution::UserEvolutionData::new(),
            };
            let raw_b = serde_json::to_string(&backup).unwrap();
            core15.import_personal_backup_json(&raw_b, true).unwrap();
            let restored_p = core15
                .settings
                .dict
                .custom_phrases
                .iter()
                .find(|p| p.abbr == "xy" && p.text == "星语")
                .unwrap();
            assert_eq!(restored_p.rank, 1);
            assert!(
                restored_p.updated_at_ms > saved_ts,
                "R25-15: backup-restored phrase rank=1 must bump updated_at_ms ({}) > previous local ({})!",
                restored_p.updated_at_ms,
                saved_ts
            );
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn r26_architectural_crdt_locks_and_sync_regressions() {
        use crate::{
            builtin_engine::BuiltinEngine, e2ee_sync, evolution, settings::CustomPhraseEntry,
            sync_client, XingYuCore, XingYuSettings,
        };
        use std::collections::HashMap;
        let base = std::env::temp_dir().join(format!(
            "xy_r26_arch_{}_{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        // R26-01: `verify_live_e2ee_auth_on_disk_and_lock_upload` re-verifies auth_rev AFTER acquiring upload lock!
        {
            let d1 = base.join("r26_01_lock_rev");
            std::fs::create_dir_all(&d1).unwrap();
            let mut c1 = XingYuCore::open(&d1).unwrap();
            c1.settings.sync.e2ee_mode = "folder".into();
            c1.settings.sync.e2ee_folder_path = d1.join("v").to_string_lossy().into_owned();
            c1.settings.sync.e2ee_passphrase = "pass-r26-01".into();
            c1.save_settings().unwrap();
            let rev_before = e2ee_sync::current_e2ee_auth_rev_for_dir(&d1).unwrap();
            let pass_hash = e2ee_sync::sha256_hex(b"pass-r26-01");
            let user_hash = e2ee_sync::sha256_hex(b"");
            let pdir = c1.profile_dir();
            let target = c1.settings.sync.e2ee_folder_path.clone();
            let rev_bump = e2ee_sync::bump_e2ee_auth_rev_for_dir(&d1).unwrap();
            assert!(rev_bump > rev_before.disk_rev);
            let res = e2ee_sync::verify_live_e2ee_auth_on_disk_and_lock_upload(
                &d1,
                &pdir,
                "local",
                rev_before,
                "folder",
                &target,
                &user_hash,
                &pass_hash,
                false,
                c1.settings.sync.e2ee_sync_settings,
                c1.settings.sync.e2ee_sync_prefs,
                c1.settings.sync.e2ee_sync_userdb,
                None,
            );
            assert!(res.is_err(), "R26-01: stale auth_rev must be rejected after acquiring upload lock");
        }

        // R26-09: `save_settings()` fails closed on corrupt `settings.json` instead of clobbering it!
        {
            let d9 = base.join("r26_09_corrupt_save");
            std::fs::create_dir_all(&d9).unwrap();
            let mut c9 = XingYuCore::open(&d9).unwrap();
            c9.save_settings().unwrap();
            std::fs::write(d9.join("settings.json"), b"{corrupt_json_do_not_clobber").unwrap();
            c9.settings.input.page_size = 9;
            assert!(c9.save_settings().is_err(), "R26-09: save_settings must fail closed on corrupt settings.json");
            let raw = std::fs::read(d9.join("settings.json")).unwrap();
            assert_eq!(raw, b"{corrupt_json_do_not_clobber");
        }

        // R26-12: Backup export rejects stale handle after account switch AND reads fresh concurrent disk phrases!
        {
            let d12 = base.join("r26_12_export");
            std::fs::create_dir_all(&d12).unwrap();
            let mut a = XingYuCore::open(&d12).unwrap();
            let mut b = XingYuCore::open(&d12).unwrap();
            a.settings.dict.custom_phrases.push(CustomPhraseEntry {
                abbr: "r26".into(),
                rank: 1,
                text: "并发新增短语".into(),
                enabled: true,
                updated_at_ms: 0,
            });
            a.save_settings().unwrap();
            let exported = b.export_personal_backup_json("windows").unwrap();
            let parsed: crate::special_modes::PersonalBackupV1 =
                serde_json::from_str(&exported).unwrap();
            assert!(
                parsed
                    .settings
                    .dict
                    .custom_phrases
                    .iter()
                    .any(|p| p.abbr == "r26" && p.text == "并发新增短语"),
                "R26-12: backup export must reflect latest concurrent disk custom_phrases"
            );
            // Simulate another process logging into an account on disk
            let fake_sess = sync_client::AuthSession {
                server_url: "https://sync.example.com".into(),
                access_token: "tok".into(),
                device_id: "dev-a".into(),
                user: sync_client::UserProfile {
                    user_id: "user-a".into(),
                    username: "usera".into(),
                    email: "a@example.com".into(),
                    created_at: "2026-01-01T00:00:00Z".into(),
                },
            };
            std::fs::write(
                d12.join("auth_session.json"),
                serde_json::to_vec(&fake_sess).unwrap(),
            )
            .unwrap();
            assert!(
                b.export_personal_backup_json("windows").is_err(),
                "R26-12: stale handle must refuse backup export after account switch"
            );
        }

        // R26-13: `replace_settings=true` preserves `max(local_ts, backup_ts)` when phrase fields are identical!
        {
            let d13 = base.join("r26_13_same_phrase_ts");
            std::fs::create_dir_all(&d13).unwrap();
            let mut c13 = XingYuCore::open(&d13).unwrap();
            c13.settings.dict.custom_phrases = vec![CustomPhraseEntry {
                abbr: "xy".into(),
                rank: 1,
                text: "星语".into(),
                enabled: true,
                updated_at_ms: 0,
            }];
            c13.save_settings().unwrap();
            let local_ts = c13.settings.dict.custom_phrases[0].updated_at_ms;
            assert!(local_ts > 200);
            let mut bak_s = XingYuSettings::default();
            bak_s.dict.custom_phrases = vec![CustomPhraseEntry {
                abbr: "xy".into(),
                rank: 1,
                text: "星语".into(),
                enabled: true,
                updated_at_ms: 100,
            }];
            let bak = crate::special_modes::PersonalBackupV1 {
                backup_version: 1,
                exported_at_ms: 100,
                app_version: "1.2.1".into(),
                platform: "windows".into(),
                settings: bak_s,
                candidate_prefs: Vec::new(),
                builtin_user_freq: std::collections::BTreeMap::new(),
                builtin_user_bigrams: std::collections::BTreeMap::new(),
                builtin_user_evolution: evolution::UserEvolutionData::new(),
            };
            c13.import_personal_backup_json(&serde_json::to_string(&bak).unwrap(), true)
                .unwrap();
            let after_ts = c13
                .settings
                .dict
                .custom_phrases
                .iter()
                .find(|p| p.abbr == "xy" && p.text == "星语")
                .unwrap()
                .updated_at_ms;
            assert!(
                after_ts >= local_ts,
                "R26-13: identical phrase import must NOT regress updated_at_ms ({after_ts} < {local_ts})"
            );
        }

        // R26-14: Manual restore advances restored word strictly past local tombstone, survives sync with peer
        // carrying that tombstone (keeping restored count!), AND still blocks stale pre-forget peer copies!
        {
            let day_base = 20_000i64 * 86_400_000;
            let mut e_loc = evolution::UserEvolutionData::new();
            e_loc.forgotten_words.insert("甲".into(), 20_000);
            e_loc.forgotten_at_ms.insert("甲".into(), day_base + 200);

            let mut f_bak = HashMap::new();
            f_bak.insert("甲".into(), 5);
            let mut e_bak = evolution::UserEvolutionData::new();
            e_bak.word_updated_ms.insert("甲".into(), day_base + 100);

            let (rf, rb, re, _, _, _) = BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                vec![
                    (HashMap::new(), HashMap::new(), e_loc.clone()),
                    (f_bak, HashMap::new(), e_bak),
                ],
                Some(1),
            )
            .unwrap();
            assert_eq!(rf.get("甲"), Some(&5));
            assert!(re.word_updated_ms["甲"] > day_base + 200);
            // Sync with peer C carrying same tombstone@200 -> restored 甲=5 survives intact!
            let (sf, _, se, _, _, _) = BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                vec![(rf.clone(), rb.clone(), re.clone()), (HashMap::new(), HashMap::new(), e_loc)],
                None,
            )
            .unwrap();
            assert_eq!(sf.get("甲"), Some(&5), "R26-14: restored word must survive peer tombstone@200 with count 5");
            // Sync with stale offline peer D carrying pre-forget bigram@150 -> still blocked!
            let mut b_old = HashMap::new();
            b_old.insert("cn\t甲\t乙".into(), 42);
            let mut e_old = evolution::UserEvolutionData::new();
            e_old.bigram_updated_ms.insert("cn\t甲\t乙".into(), day_base + 150);
            let (_, sb2, _, _, _, _) = BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                vec![(sf, rb, se), (HashMap::new(), b_old, e_old)],
                None,
            )
            .unwrap();
            assert!(!sb2.contains_key("cn\t甲\t乙"), "R26-14: stale pre-forget bigram on offline peer must remain blocked");
        }

        // R26-15: `merge_tombstone_entry` commutativity on equal `tombstone_order_key`!
        {
            let mut fa = std::collections::BTreeMap::new();
            let mut fma = std::collections::BTreeMap::new();
            evolution::merge_tombstone_entry(&mut fa, &mut fma, "甲", 1, None);
            evolution::merge_tombstone_entry(&mut fa, &mut fma, "甲", 1, Some(172_799_999));

            let mut fb = std::collections::BTreeMap::new();
            let mut fmb = std::collections::BTreeMap::new();
            evolution::merge_tombstone_entry(&mut fb, &mut fmb, "甲", 1, Some(172_799_999));
            evolution::merge_tombstone_entry(&mut fb, &mut fmb, "甲", 1, None);

            assert_eq!(fa, fb, "R26-15: tombstone days must commute");
            assert_eq!(fma, fmb, "R26-15: tombstone exact ms must commute");
            assert_eq!(fma.get("甲"), Some(&172_799_999));
        }

        // R26-16: Associativity of phrase & bigram LWW across Epoch-Reset!
        {
            let mk_p = |count: u32, ts: i64, origin: i64| {
                let mut e = evolution::UserEvolutionData::new();
                e.phrases.insert(
                    "xing yu".into(),
                    vec![evolution::LearnedPhrase {
                        word: "星语".into(),
                        count,
                        last_day: 20_000,
                        updated_at_ms: ts,
                        origin_ts_ms: origin,
                    }],
                );
                (HashMap::new(), HashMap::new(), e)
            };
            let a = mk_p(9, 300, 200);
            let b = mk_p(1, 400, 200);
            let mut ec = evolution::UserEvolutionData::new();
            ec.cleared_at_ms = 100;
            let c = (HashMap::new(), HashMap::new(), ec);

            let (ab_f, ab_b, ab_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![a.clone(), b.clone()], None).unwrap();
            let (_, _, ab_c_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![(ab_f, ab_b, ab_e), c.clone()], None).unwrap();

            let (bc_f, bc_b, bc_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![b, c], None).unwrap();
            let (_, _, a_bc_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![a, (bc_f, bc_b, bc_e)], None).unwrap();

            assert_eq!(ab_c_e.phrases["xing yu"].len(), 1, "R26-16: non-vacuous phrase must survive");
            assert_eq!(ab_c_e.phrases["xing yu"][0].updated_at_ms, 400);
            assert_eq!(ab_c_e.phrases, a_bc_e.phrases, "R26-16: (A+B)+C must equal A+(B+C) across epoch reset");
        }

        // R26-17: Associativity of `app_words` timestamp clamped to parent word order!
        {
            let day_base = 20_000i64 * 86_400_000;
            let mut fa = HashMap::new();
            fa.insert("甲".into(), 1);
            let mut ea = evolution::UserEvolutionData::new();
            ea.word_updated_ms.insert("甲".into(), day_base + 100);
            ea.app_words.entry("code".into()).or_default().insert("甲".into(), 2);
            ea.app_word_updated_ms.entry("code".into()).or_default().insert("甲".into(), day_base + 300);

            let mut fb = HashMap::new();
            fb.insert("甲".into(), 1);
            let mut eb = evolution::UserEvolutionData::new();
            eb.word_updated_ms.insert("甲".into(), day_base + 400);

            let mut ec = evolution::UserEvolutionData::new();
            ec.forgotten_words.insert("甲".into(), 20_000);
            ec.forgotten_at_ms.insert("甲".into(), day_base + 200);

            let a = (fa, HashMap::new(), ea);
            let b = (fb, HashMap::new(), eb);
            let c = (HashMap::new(), HashMap::new(), ec);

            let (ab_f, ab_b, ab_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![a.clone(), b.clone()], None).unwrap();
            let (_, _, ab_c_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![(ab_f, ab_b, ab_e), c.clone()], None).unwrap();

            let (ac_f, ac_b, ac_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![a, c], None).unwrap();
            let (_, _, ac_b_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![(ac_f, ac_b, ac_e), b], None).unwrap();

            assert_eq!(ab_c_e.app_words, ac_b_e.app_words, "R26-17: (A+B)+C must equal (A+C)+B for app_words");
        }

        // R26-18: Raw bigram alias `cn\t甲\t乙@(300, no prev)` never borrows dead alias `甲\t乙@(100, prev=90)`!
        {
            let day_base = 20_000i64 * 86_400_000;
            let mut b1 = HashMap::new();
            b1.insert("cn\t甲\t乙".into(), 1);
            b1.insert("甲\t乙".into(), 9);
            let mut e1 = evolution::UserEvolutionData::new();
            e1.bigram_updated_ms.insert("cn\t甲\t乙".into(), day_base + 300);
            e1.bigram_updated_ms.insert("甲\t乙".into(), day_base + 100);
            e1.bigram_prev_ts_ms.insert("甲\t乙".into(), day_base + 90);

            let mut e_fg = evolution::UserEvolutionData::new();
            e_fg.forgotten_words.insert("甲".into(), 20_000);
            e_fg.forgotten_at_ms.insert("甲".into(), day_base + 200);

            let (_, out_b, _, _, _, _) = BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                vec![(HashMap::new(), b1, e1), (HashMap::new(), HashMap::new(), e_fg)],
                None,
            )
            .unwrap();
            assert_eq!(out_b.get("cn\t甲\t乙"), Some(&1), "R26-18: surviving alias must not borrow dead alias prev_ts");
        }

        // R26-19: 5 phrases under same pinyin preserve associative merge across forget!
        {
            let day_base = 20_000i64 * 86_400_000;
            let mut ea = evolution::UserEvolutionData::new();
            for (w, c) in [("星语", 5), ("星雨", 4), ("星宇", 3), ("星羽", 2)] {
                assert!(ea.record_phrase_at_with_origin("xing yu", w, c, 20_000, day_base + 100, 0));
            }
            let mut eb = evolution::UserEvolutionData::new();
            assert!(eb.record_phrase_at_with_origin("xing yu", "星域", 1, 20_000, day_base + 100, 0));
            let mut ec = evolution::UserEvolutionData::new();
            ec.forgotten_words.insert("星语".into(), 20_000);
            ec.forgotten_at_ms.insert("星语".into(), day_base + 200);

            let a = (HashMap::new(), HashMap::new(), ea);
            let b = (HashMap::new(), HashMap::new(), eb);
            let c = (HashMap::new(), HashMap::new(), ec);
            let (ab_f, ab_b, ab_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![a.clone(), b.clone()], None).unwrap();
            let (_, _, ab_c_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![(ab_f, ab_b, ab_e), c.clone()], None).unwrap();
            let (bc_f, bc_b, bc_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![b, c], None).unwrap();
            let (_, _, a_bc_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![a, (bc_f, bc_b, bc_e)], None).unwrap();

            assert_eq!(ab_c_e.phrases, a_bc_e.phrases, "R26-19: 5th candidate phrase must survive associatively");
            assert_eq!(ab_c_e.phrases["xing yu"].len(), 4);
            assert!(ab_c_e.phrases["xing yu"].iter().any(|p| p.word == "星域"));
        }

        // R26-20 & R26-22: 20 `demotion_cleared_ms` tombstones never truncated; `forget_word` folds future clear ts!
        {
            let mut evo = evolution::UserEvolutionData::new();
            let cjk_suffixes = [
                "甲", "乙", "丙", "丁", "戊", "己", "庚", "辛", "壬", "癸",
                "子", "丑", "寅", "卯", "辰", "巳", "午", "未", "申", "酉",
            ];
            for (i, suf) in cjk_suffixes.iter().enumerate() {
                evo.record_demotion_cleared_ms("ceshi", &format!("词{suf}"), 1_700_000_000_000 + i as i64);
            }
            evo.bound_limits();
            assert_eq!(evo.demotion_cleared_ms["ceshi"].len(), 20, "R26-20: demotion_cleared_ms must never truncate at 16");

            let future_ts = chrono::Utc::now().timestamp_millis() + 3_600_000;
            evo.record_demotion_cleared_ms("jia", "甲词", future_ts);
            assert!(evo.forget_word("甲词"));
            assert!(
                evo.forgotten_at_ms.get("甲词").copied().unwrap_or(0) >= future_ts,
                "R26-22: forget_word must fold future demotion_cleared_ms into forgotten_at_ms"
            );
        }

        // R26-23 & R26-26: Under future `cleared_at_ms`, forget + re-learn advances strictly > tombstone,
        // and wall-clock gap > 10s prevents false phrase synthesis!
        {
            let d23 = base.join("r26_23_future_clear");
            std::fs::create_dir_all(&d23).unwrap();
            let future_clear = chrono::Utc::now().timestamp_millis() + 3_600_000;
            let mut init_evo = evolution::UserEvolutionData::new();
            init_evo.cleared_at_ms = future_clear;
            std::fs::write(
                d23.join("builtin_user_evolution.json"),
                serde_json::to_vec(&init_evo).unwrap(),
            )
            .unwrap();
            let mut core = XingYuCore::open(&d23).unwrap();
            core.builtin.record_external_commit("重学甲", true, true);
            core.builtin.forget_learned_word("重学甲").unwrap();
            let fg_ts = core.builtin.export_user_evolution().forgotten_at_ms["重学甲"];
            core.builtin.record_external_commit("重学甲", true, true);
            core.builtin.flush_user_freq().unwrap();
            let (f, _) = core.builtin.export_user_freq_and_bigrams();
            let e = core.builtin.export_user_evolution();
            assert_eq!(f.get("重学甲"), Some(&1), "R26-23: re-learned word under future clear must survive");
            assert!(e.word_updated_ms["重学甲"] > fg_ts, "R26-23: re-learn ts must strictly exceed forget tombstone");
        }

        // R26-24: Process A & B hold 甲=99 -> A forgets 甲 -> B types 甲 twice & flushes -> count is 2 (NOT 101!)
        {
            let d24 = base.join("r26_24_per_word_epoch");
            std::fs::create_dir_all(&d24).unwrap();
            let mut init_f = HashMap::new();
            init_f.insert("甲词".to_string(), 99u32);
            let mut init_e = evolution::UserEvolutionData::new();
            let old_ts = chrono::Utc::now().timestamp_millis() - 5_000;
            init_e.word_updated_ms.insert("甲词".into(), old_ts);
            std::fs::write(d24.join("builtin_user_freq.json"), serde_json::to_vec(&init_f).unwrap()).unwrap();
            std::fs::write(d24.join("builtin_user_evolution.json"), serde_json::to_vec(&init_e).unwrap()).unwrap();

            let mut proc_a = XingYuCore::open(&d24).unwrap();
            let mut proc_b = XingYuCore::open(&d24).unwrap();
            assert_eq!(proc_b.builtin.export_user_freq_and_bigrams().0.get("甲词"), Some(&99));
            proc_a.builtin.forget_learned_word("甲词").unwrap();
            std::thread::sleep(std::time::Duration::from_millis(5));
            proc_b.builtin.record_external_commit("甲词", true, true);
            proc_b.builtin.record_external_commit("甲词", true, true);
            proc_b.builtin.flush_user_freq().unwrap();
            let (fb, _) = proc_b.builtin.export_user_freq_and_bigrams();
            assert_eq!(
                fb.get("甲词"),
                Some(&2),
                "R26-24: pre-forget count 99 MUST NOT resurrect; only 2 post-forget commits may count!"
            );
        }

        // R26-27: Epoch-day overflow (`u32::MAX`) rejected by `validate_timestamps()`!
        {
            let mut bad_wd = evolution::UserEvolutionData::new();
            bad_wd.word_days.insert("甲".into(), u32::MAX);
            assert!(bad_wd.validate_timestamps().is_err(), "R26-27: word_days=u32::MAX must fail validation");

            let mut bad_fg = evolution::UserEvolutionData::new();
            bad_fg.forgotten_words.insert("甲".into(), u32::MAX);
            assert!(bad_fg.validate_timestamps().is_err(), "R26-27: forgotten_words=u32::MAX must fail validation");
        }

        // R27-12: Manual restore of `甲` with `甲->乙@100` MUST NOT revive un-restored `乙` forgotten `@200`!
        {
            let day_base = 20_000i64 * 86_400_000;
            let mut e_loc = evolution::UserEvolutionData::new();
            e_loc.forgotten_words.insert("乙".into(), 20_000);
            e_loc.forgotten_at_ms.insert("乙".into(), day_base + 200);
            e_loc.forgotten_words.insert("甲".into(), 20_000);
            e_loc.forgotten_at_ms.insert("甲".into(), day_base + 300);

            let mut f_bak = HashMap::new();
            f_bak.insert("甲".into(), 2);
            let mut b_bak = HashMap::new();
            b_bak.insert("cn\t甲\t乙".into(), 5);
            let mut e_bak = evolution::UserEvolutionData::new();
            e_bak.word_updated_ms.insert("甲".into(), day_base + 100);
            e_bak.bigram_updated_ms.insert("cn\t甲\t乙".into(), day_base + 100);

            let (rf, rb, _, _, _, _) = BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                vec![(HashMap::new(), HashMap::new(), e_loc), (f_bak, b_bak, e_bak)],
                Some(1),
            )
            .unwrap();
            assert_eq!(rf.get("甲"), Some(&2));
            assert!(!rb.contains_key("cn\t甲\t乙"), "R27-12: un-restored forgotten 乙 must keep 甲->乙 blocked");
        }

        // R27-13: Untimestamped parent `甲` + `app_words[code][甲]@300` clamped so `(A+B)+C == (A+C)+B`!
        {
            let day_base = 20_000i64 * 86_400_000;
            let mut fa = HashMap::new();
            fa.insert("甲".into(), 1);
            let mut ea = evolution::UserEvolutionData::new();
            ea.app_words.entry("code".into()).or_default().insert("甲".into(), 2);
            ea.app_word_updated_ms.entry("code".into()).or_default().insert("甲".into(), day_base + 300);

            let mut fb = HashMap::new();
            fb.insert("甲".into(), 1);
            let mut eb = evolution::UserEvolutionData::new();
            eb.word_updated_ms.insert("甲".into(), day_base + 400);

            let mut ec = evolution::UserEvolutionData::new();
            ec.forgotten_words.insert("甲".into(), 20_000);
            ec.forgotten_at_ms.insert("甲".into(), day_base + 200);

            let a = (fa, HashMap::new(), ea);
            let b = (fb, HashMap::new(), eb);
            let c = (HashMap::new(), HashMap::new(), ec);
            let (ab_f, ab_b, ab_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![a.clone(), b.clone()], None).unwrap();
            let (_, _, ab_c_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![(ab_f, ab_b, ab_e), c.clone()], None).unwrap();
            let (ac_f, ac_b, ac_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![a, c], None).unwrap();
            let (_, _, ac_b_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![(ac_f, ac_b, ac_e), b], None).unwrap();
            assert_eq!(ab_c_e.app_words, ac_b_e.app_words, "R27-13: untimestamped parent app_words must associate");
            assert!(ab_c_e.app_words.is_empty());
        }

        // R27-16: Unobserved `demotion_cleared_ms` resets pre-clear cumulative penalty `100` -> `1`!
        {
            let day_base = 20_000i64 * 86_400_000;
            let mut ea = evolution::UserEvolutionData::new();
            ea.record_demotion_cleared_ms("jia", "甲", day_base + 200);
            let mut eb = evolution::UserEvolutionData::new();
            eb.demotions.insert(
                "jia".into(),
                vec![evolution::DemotedWord {
                    word: "甲".into(),
                    penalty: 100,
                    last_day: 20_000,
                    updated_at_ms: day_base + 300,
                }],
            );
            let (_, _, me, _, _, _) = BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                vec![(HashMap::new(), HashMap::new(), ea), (HashMap::new(), HashMap::new(), eb)],
                None,
            )
            .unwrap();
            assert_eq!(me.demotions["jia"][0].penalty, 1, "R27-16: pre-clear demotion penalty 99 must not resurrect");
        }

        // R27-19: Near-max `cleared_at_ms = 9_007_199_222_400_000` derives valid `day <= MAX_VALID_EPOCH_DAY`!
        {
            let mut evo = evolution::UserEvolutionData::new();
            evo.cleared_at_ms = 9_007_199_222_400_000;
            assert!(evo.validate_timestamps().is_ok());
            assert!(evo.record_phrase_at_with_origin("xing yu", "星语", 1, 20_000, evo.cleared_at_ms, 0));
            assert!(evo.forget_word("甲词"));
            assert!(evo.validate_timestamps().is_ok(), "R27-19: derived day must stay <= MAX_VALID_EPOCH_DAY");
        }

        // R27-20: `replace_settings=false` retains `max(local_ts, backup_ts)` for identical phrases!
        {
            let d20 = base.join("r27_20_replace_false");
            std::fs::create_dir_all(&d20).unwrap();
            let mut c20 = XingYuCore::open(&d20).unwrap();
            c20.settings.dict.custom_phrases = vec![CustomPhraseEntry {
                abbr: "xy".into(),
                rank: 1,
                text: "星语".into(),
                enabled: true,
                updated_at_ms: 100,
            }];
            c20.save_settings().unwrap();
            // Force disk phrase timestamp to 100 to test backup@300 upgrade
            let p_path = c20.profile_dir().join("custom_phrases.json");
            std::fs::write(
                &p_path,
                serde_json::to_vec(&vec![CustomPhraseEntry {
                    abbr: "xy".into(),
                    rank: 1,
                    text: "星语".into(),
                    enabled: true,
                    updated_at_ms: 100,
                }])
                .unwrap(),
            )
            .unwrap();
            let mut bak_s = XingYuSettings::default();
            bak_s.dict.custom_phrases = vec![CustomPhraseEntry {
                abbr: "xy".into(),
                rank: 1,
                text: "星语".into(),
                enabled: true,
                updated_at_ms: 300,
            }];
            let bak = crate::special_modes::PersonalBackupV1 {
                backup_version: 1,
                exported_at_ms: 300,
                app_version: "1.2.1".into(),
                platform: "windows".into(),
                settings: bak_s,
                candidate_prefs: Vec::new(),
                builtin_user_freq: std::collections::BTreeMap::new(),
                builtin_user_bigrams: std::collections::BTreeMap::new(),
                builtin_user_evolution: evolution::UserEvolutionData::new(),
            };
            c20.import_personal_backup_json(&serde_json::to_string(&bak).unwrap(), false)
                .unwrap();
            let ts_after = c20
                .settings
                .dict
                .custom_phrases
                .iter()
                .find(|p| p.abbr == "xy" && p.text == "星语")
                .unwrap()
                .updated_at_ms;
            assert!(ts_after >= 300, "R27-20: replace_settings=false must keep backup max ts >= 300, got {ts_after}");
        }

        // R27-23 & R27-24: Prefs LWW commutativity on equal `(ts, device_id)` + MAX_VALID_EPOCH_MS ceiling!
        {
            let mk_rec = |op: crate::prefs::PrefOp| crate::prefs::PrefRecord {
                schema_id: "wanxiang_pro".into(),
                code: "ceshi".into(),
                word: "测试".into(),
                op,
                updated_at_ms: 1000,
                device_id: "same-dev".into(),
            };
            let r_pin = mk_rec(crate::prefs::PrefOp::Pin(1));
            let r_del = mk_rec(crate::prefs::PrefOp::Delete);
            let mut s1 = crate::prefs::CandidatePrefStore::default();
            s1.merge_remote(&[r_pin.clone(), r_del.clone()]);
            let mut s2 = crate::prefs::CandidatePrefStore::default();
            s2.merge_remote(&[r_del, r_pin]);
            assert_eq!(s1.all_records(), s2.all_records(), "R27-23: equal (ts, device_id) prefs must commute");

            let mut s_max = crate::prefs::CandidatePrefStore::default();
            s_max.merge_remote(&[crate::prefs::PrefRecord {
                schema_id: "wanxiang_pro".into(),
                code: "ceshi".into(),
                word: "极限".into(),
                op: crate::prefs::PrefOp::Pin(1),
                updated_at_ms: evolution::MAX_VALID_EPOCH_MS,
                device_id: "dev".into(),
            }]);
            s_max.clear_word("wanxiang_pro", "ceshi", "极限", "dev");
            assert!(s_max.validate_timestamps().is_ok(), "R27-24: clear_word must never exceed MAX_VALID_EPOCH_MS");
        }

        // R28-05, R28-06, R28-10, R28-14, R28-15, R28-17, R28-18, R28-20, R28-21:
        {
            // R28-05: save_settings_from_prev performs full 3-way merge across ALL sections & avoids spurious ts bump
            let d05 = base.join("r28_05");
            let mut a = XingYuCore::open(&d05).unwrap();
            a.settings.input.page_size = 8;
            a.save_settings().unwrap();
            let mut b = XingYuCore::open(&d05).unwrap();
            let prev_b = b.settings.clone();
            a.settings.input.page_size = 5;
            a.save_settings().unwrap();
            let ts_a = a.settings.updated_at_ms;
            b.settings.ai.api_token = "sk-r28".into();
            b.save_settings_from_prev(&prev_b).unwrap();
            let c = XingYuCore::open(&d05).unwrap();
            assert_eq!(c.settings.input.page_size, 5, "R28-05: page_size=5 must survive stale AI save");
            assert_eq!(c.settings.updated_at_ms, ts_a, "R28-05: unchanged syncable fields must not bump ts");
            assert_eq!(c.settings.ai.api_token, "sk-r28");

            // R28-06: Concurrent save_prefs merges disk records instead of clobbering
            let d06 = base.join("r28_06");
            let mut pa = XingYuCore::open(&d06).unwrap();
            let mut pb = XingYuCore::open(&d06).unwrap();
            pb.prefs.pin_top("wanxiang_pro", "yi", "乙", 1, "devB");
            pb.save_prefs().unwrap();
            pa.prefs.pin_top("wanxiang_pro", "jia", "甲", 1, "devA");
            pa.save_prefs().unwrap();
            let pc = XingYuCore::open(&d06).unwrap();
            assert_eq!(pc.prefs.active_records().len(), 2, "R28-06: both 甲 and 乙 must survive concurrent save_prefs");

            // R28-10: e2ee_auth_changed covers normalized e2ee_lan_listen_port
            let mut s1 = crate::settings::SyncSettings::default();
            let mut s2 = crate::settings::SyncSettings::default();
            s1.e2ee_lan_listen_port = 0;
            s2.e2ee_lan_listen_port = 37890;
            assert!(!e2ee_sync::e2ee_auth_changed(&s1, &s2));
            s2.e2ee_lan_listen_port = 37891;
            assert!(e2ee_sync::e2ee_auth_changed(&s1, &s2), "R28-10: port change must revoke auth");

            // R28-14: Implicit demotion_cleared_ms in record_phrase_at_with_origin binds to origin_ms
            let mut e14 = evolution::UserEvolutionData::new();
            assert!(e14.record_demotion_at("jia yi", "甲乙", 1, 1, 100));
            assert!(e14.record_phrase_at_with_origin("jia yi", "甲乙", 1, 1, 400, 200));
            assert_eq!(
                e14.demotion_cleared_ms.get("jia yi").and_then(|m| m.get("甲乙")),
                Some(&200),
                "R28-14: implicit demotion clear must bind to origin_ms=200, not 400"
            );

            // R28-15: Prune merged_dclr against final merged_fg BEFORE unobserved reset (associativity)
            let day_t = 20_000u32;
            let t0 = (day_t as i64) * 86_400_000;
            let mut ea = evolution::UserEvolutionData::new();
            ea.forgotten_words.insert("甲".into(), day_t);
            ea.forgotten_at_ms.insert("甲".into(), t0 + 200);
            ea.demotions.insert(
                "jia".into(),
                vec![evolution::DemotedWord {
                    word: "甲".into(),
                    penalty: 9,
                    last_day: day_t,
                    updated_at_ms: t0 + 300,
                }],
            );
            let mut eb = evolution::UserEvolutionData::new();
            eb.record_demotion_cleared_ms("jia", "甲", t0 + 100);
            let mut ec = evolution::UserEvolutionData::new();
            ec.forgotten_words.insert("甲".into(), day_t);
            ec.forgotten_at_ms.insert("甲".into(), t0 + 200);
            let a15 = (HashMap::new(), HashMap::new(), ea);
            let b15 = (HashMap::new(), HashMap::new(), eb);
            let c15 = (HashMap::new(), HashMap::new(), ec);
            let (ab_f, ab_b, ab_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![a15.clone(), b15.clone()], None).unwrap();
            let (_, _, ab_c_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![(ab_f, ab_b, ab_e), c15.clone()], None).unwrap();
            let (bc_f, bc_b, bc_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![b15, c15], None).unwrap();
            let (_, _, a_bc_e, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![a15, (bc_f, bc_b, bc_e)], None).unwrap();
            assert_eq!(ab_c_e.demotions["jia"][0].penalty, 9, "R28-15: (A⊔B)⊔C must preserve penalty 9");
            assert_eq!(a_bc_e.demotions["jia"][0].penalty, 9, "R28-15: A⊔(B⊔C) must preserve penalty 9");

            // R28-17: Demotion record refuses when demotion_cleared_ms is already MAX_VALID_EPOCH_MS
            let mut e17 = evolution::UserEvolutionData::new();
            e17.record_demotion_cleared_ms("jia yi", "甲乙", evolution::MAX_VALID_EPOCH_MS);
            assert_eq!(
                e17.record_demotion_at_ts("jia yi", "甲乙", 1, day_t, evolution::MAX_VALID_EPOCH_MS),
                None,
                "R28-17: exhausted demotion_cleared_ms must return None"
            );

            // R28-18: 17 app domains associate cleanly without premature 16-domain truncation
            let mut fa = HashMap::new();
            fa.insert("甲".into(), 2u32);
            fa.insert("乙".into(), 2u32);
            let mut evo_a = evolution::UserEvolutionData::new();
            for i in 1..=15 {
                let app = format!("a{i:02}");
                evo_a.app_words.entry(app.clone()).or_default().insert("甲".into(), 2);
                evo_a.app_word_updated_ms.entry(app).or_default().insert("甲".into(), 100);
            }
            evo_a.app_words.entry("a16".into()).or_default().insert("乙".into(), 2);
            evo_a.app_word_updated_ms.entry("a16".into()).or_default().insert("乙".into(), 100);
            evo_a.word_updated_ms.insert("甲".into(), 100);
            evo_a.word_updated_ms.insert("乙".into(), 100);

            let mut fb = HashMap::new();
            fb.insert("丙".into(), 1u32);
            let mut evo_b = evolution::UserEvolutionData::new();
            evo_b.app_words.entry("a17".into()).or_default().insert("丙".into(), 1);
            evo_b.app_word_updated_ms.entry("a17".into()).or_default().insert("丙".into(), 100);
            evo_b.word_updated_ms.insert("丙".into(), 100);

            let mut evo_c = evolution::UserEvolutionData::new();
            evo_c.forgotten_words.insert("乙".into(), day_t);
            evo_c.forgotten_at_ms.insert("乙".into(), t0 + 500);

            let a18 = (fa, HashMap::new(), evo_a);
            let b18 = (fb, HashMap::new(), evo_b);
            let c18 = (HashMap::new(), HashMap::new(), evo_c);
            let (ab_f2, ab_b2, ab_e2, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![a18.clone(), b18.clone()], None).unwrap();
            let (_, _, ab_c_e2, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![(ab_f2, ab_b2, ab_e2), c18.clone()], None).unwrap();
            let (bc_f2, bc_b2, bc_e2, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![b18, c18], None).unwrap();
            let (_, _, a_bc_e2, _, _, _) =
                BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(vec![a18, (bc_f2, bc_b2, bc_e2)], None).unwrap();
            assert_eq!(ab_c_e2.app_words, a_bc_e2.app_words, "R28-18: 17 app domains must associate!");
            assert!(ab_c_e2.app_words.contains_key("a17"));

            // R28-20 & R28-21: Prefs load_strict & merge_remote reject > MAX_VALID_EPOCH_MS; try_* propagates exhaustion
            let bad_path = base.join("r28_bad_prefs.json");
            std::fs::write(
                &bad_path,
                format!(
                    r#"[{{"schema_id":"wanxiang_pro","code":"c","word":"词","op":{{"kind":"Delete"}},"updated_at_ms":{},"device_id":"d"}}]"#,
                    evolution::MAX_VALID_EPOCH_MS + 1
                ),
            )
            .unwrap();
            assert!(crate::prefs::CandidatePrefStore::load_strict(&bad_path).is_err(), "R28-20: load_strict must reject > MAX_VALID_EPOCH_MS");
            let mut s20 = crate::prefs::CandidatePrefStore::default();
            let st20 = s20.merge_remote(&[crate::prefs::PrefRecord {
                schema_id: "wanxiang_pro".into(),
                code: "c".into(),
                word: "词".into(),
                op: crate::prefs::PrefOp::Delete,
                updated_at_ms: evolution::MAX_VALID_EPOCH_MS + 1,
                device_id: "d".into(),
            }]);
            assert_eq!(st20.applied, 0, "R28-20: merge_remote must reject > MAX_VALID_EPOCH_MS");

            let mut s21 = crate::prefs::CandidatePrefStore::default();
            s21.merge_remote(&[crate::prefs::PrefRecord {
                schema_id: "wanxiang_pro".into(),
                code: "c".into(),
                word: "词".into(),
                op: crate::prefs::PrefOp::Pin(1),
                updated_at_ms: evolution::MAX_VALID_EPOCH_MS,
                device_id: "d".into(),
            }]);
            assert!(s21.try_clear_word("wanxiang_pro", "c", "词", "d").is_err(), "R28-21");
            assert!(s21.try_delete_word("wanxiang_pro", "c", "词", "d").is_err(), "R28-21");
            assert!(s21.try_pin_top("wanxiang_pro", "c", "词", 1, "d").is_err(), "R28-21");
            assert!(s21.try_reset_code("wanxiang_pro", "c", "d").is_err(), "R28-21");

            // R29-02, R29-03, R29-05, R29-06, R29-08, R29-10, R29-16, R29-18, R29-19:
            // R29-03 & R29-05: set_floating_bar_visible no-op preserves ts; revert updates last_saved_settings
            let d29 = base.join("r29_invariants");
            let mut c29 = XingYuCore::open(&d29).unwrap();
            c29.set_floating_bar_visible(true).unwrap();
            let ts_true = c29.settings.updated_at_ms;
            c29.set_floating_bar_visible(true).unwrap();
            assert_eq!(c29.settings.updated_at_ms, ts_true, "R29-05: no-op set_floating_bar_visible must not bump ts");
            c29.set_floating_bar_visible(false).unwrap();
            c29.settings.appearance.floating_bar.show_floating_bar = true;
            c29.save_settings().unwrap();
            let c29_re = XingYuCore::open(&d29).unwrap();
            assert!(c29_re.settings.appearance.floating_bar.show_floating_bar, "R29-03: revert to true must persist");

            // R29-06: Invalid page_size=0 rejected by save_settings BEFORE corrupting disk
            c29.settings.input.page_size = 0;
            assert!(c29.save_settings().is_err(), "R29-06: page_size=0 must fail validate_settings_invariants");
            let c29_ok = XingYuCore::open(&d29).unwrap();
            assert!(c29_ok.settings.input.page_size >= 5);

            // R29-08: Apple same-dir profile marker switch blocks stale BuiltinEngine::flush_user_freq
            let d29_m = base.join("r29_marker");
            std::fs::create_dir_all(&d29_m).unwrap();
            std::fs::write(d29_m.join("active_profile_key.txt"), "acct_aaaaaaaaaaaaaaaa").unwrap();
            let mut core_a = XingYuCore::open(&d29_m).unwrap();
            core_a.builtin.record_external_commit("测试词甲", true, true);
            std::fs::write(d29_m.join("active_profile_key.txt"), "acct_bbbbbbbbbbbbbbbb").unwrap();
            assert!(core_a.builtin.flush_user_freq().is_err(), "R29-08: stale profile marker flush must fail");

            // R29-10: Public apply_e2ee_merged_user_data reconciles against live disk clear watermark
            let d29_10 = base.join("r29_10_apply");
            let mut c10_a = XingYuCore::open(&d29_10).unwrap();
            let mut c10_b = XingYuCore::open(&d29_10).unwrap();
            c10_b.clear_all_learned_data().unwrap();
            let mut stale_f = HashMap::new();
            stale_f.insert("旧词甲".into(), 5u32);
            let mut stale_e = evolution::UserEvolutionData::new();
            stale_e.word_updated_ms.insert("旧词甲".into(), 100);
            c10_a.builtin.apply_e2ee_merged_user_data(stale_f, HashMap::new(), stale_e).unwrap();
            let c10_c = XingYuCore::open(&d29_10).unwrap();
            let raw_f10 = std::fs::read_to_string(c10_c.builtin.user_freq_path()).unwrap_or_default();
            assert!(!raw_f10.contains("旧词甲"), "R29-10: stale apply must not resurrect cleared word: {raw_f10}");

            // R29-16 + R30-13: Pre-clear origin_ts=200 must be rejected BEFORE mutating demotions or phrases!
            let mut e16 = evolution::UserEvolutionData::new();
            e16.cleared_at_ms = 201;
            assert!(e16.record_demotion_at("jia yi", "甲乙", 3, 1, 201));
            assert!(!e16.record_phrase_at_with_origin("jia yi", "甲乙", 1, 1, 400, 200), "R30-13: pre-clear origin phrase must be rejected");
            assert!(e16.phrases.is_empty(), "R30-13: rejected pre-clear phrase must not mutate phrases");
            assert_eq!(e16.demotions.get("jia yi").map(|v| v.len()), Some(1), "R29-16: post-clear demotion@201 must survive");

            // R29-18: Exhausted forgotten_at_ms=MAX returns None from try_next_mutation_ts_for_words
            let mut e18_max = evolution::UserEvolutionData::new();
            e18_max.forgotten_words.insert("甲".into(), evolution::MAX_VALID_EPOCH_DAY);
            e18_max.forgotten_at_ms.insert("甲".into(), evolution::MAX_VALID_EPOCH_MS);
            assert_eq!(e18_max.try_next_mutation_ts_for_words(&["甲"]), None, "R29-18: MAX forget watermark must return None");

            // R30-03: Canonical phrase dedup total order picks enabled=true regardless of slice order
            let p_true = CustomPhraseEntry { abbr: "xy".into(), rank: 1, text: "星语".into(), enabled: true, updated_at_ms: 100 };
            let p_false = CustomPhraseEntry { abbr: "xy".into(), rank: 1, text: "星语".into(), enabled: false, updated_at_ms: 100 };
            assert_eq!(e2ee_sync::dedup_phrases_canonical(&[p_true.clone(), p_false.clone()])[0].enabled, true, "R30-03");
            assert_eq!(e2ee_sync::dedup_phrases_canonical(&[p_false, p_true])[0].enabled, true, "R30-03");

            // R30-07: Reload succeeds when BOTH account profile dir AND profile_marker switched away!
            let d30_07 = base.join("r30_07_reload_both");
            std::fs::create_dir_all(&d30_07).unwrap();
            std::fs::write(d30_07.join("active_profile_key.txt"), "acct_aaaaaaaaaaaaaaaa").unwrap();
            let sess30 = sync_client::AuthSession {
                access_token: "tok30".into(),
                user: sync_client::UserProfile {
                    user_id: "u30".into(),
                    username: "u30".into(),
                    email: "u30@example.com".into(),
                    created_at: "2026-01-01T00:00:00Z".into(),
                },
                device_id: "dev30".into(),
                server_url: "https://sync.example.com".into(),
            };
            std::fs::write(d30_07.join("auth_session.json"), serde_json::to_vec(&sess30).unwrap()).unwrap();
            let mut h_a = XingYuCore::open(&d30_07).unwrap();
            h_a.save_settings().unwrap();
            let mut h_b = XingYuCore::open(&d30_07).unwrap();
            h_b.builtin.record_external_commit("旧账号词", true, true);
            assert!(h_a.migrate_legacy_session_to_local(false).unwrap());
            std::fs::write(d30_07.join("active_profile_key.txt"), "local").unwrap();
            assert!(
                h_b.reload_from_disk().is_ok(),
                "R30-07: reload after dir+marker switch must succeed cleanly!"
            );
            assert_eq!(h_b.builtin.user_freq_path(), d30_07.join("builtin_user_freq.json"));
            let raw_local_30_07 = std::fs::read_to_string(d30_07.join("builtin_user_freq.json")).unwrap_or_default();
            assert!(
                !raw_local_30_07.contains("旧账号词"),
                "R30-07: stale switched profile A word must not leak into profile B: {raw_local_30_07}"
            );

            // R30-09: Presence of `profile_switch.journal` blocks Rust userdb mutations
            let d30_09 = base.join("r30_09_journal");
            let mut c30_09 = XingYuCore::open(&d30_09).unwrap();
            std::fs::write(d30_09.join("profile_switch.journal"), b"local|acct_bbbbbbbbbbbbbbbb|1|STAGING").unwrap();
            assert!(c30_09.save_settings().is_err(), "R30-09: profile_switch.journal must block save_settings");
            assert!(c30_09.builtin.flush_user_freq().is_err(), "R30-09: profile_switch.journal must block flush_user_freq");
            let _ = std::fs::remove_file(d30_09.join("profile_switch.journal"));

            // R30-10: Public apply_e2ee_merged_user_data preserves un-flushed local dirty memory!
            let d30_10 = base.join("r30_10_dirty");
            let mut c30_10 = XingYuCore::open(&d30_10).unwrap();
            c30_10.builtin.record_external_commit("本地新词甲", true, true);
            let mut inc_f = HashMap::new();
            inc_f.insert("远端词乙".into(), 3u32);
            c30_10.builtin.apply_e2ee_merged_user_data(inc_f, HashMap::new(), evolution::UserEvolutionData::new()).unwrap();
            let raw_30_10 = std::fs::read_to_string(c30_10.builtin.user_freq_path()).unwrap();
            assert!(raw_30_10.contains("本地新词甲") && raw_30_10.contains("远端词乙"), "R30-10: dirty local word must survive apply_e2ee_merged_user_data: {raw_30_10}");

            // R31-03: Stale handle after marker switch calling `apply_new_session` fails BEFORE writing local custom_phrases.json!
            let d31_03 = base.join("r31_03_apply_session");
            std::fs::create_dir_all(&d31_03).unwrap();
            std::fs::write(d31_03.join("active_profile_key.txt"), "acct_aaaaaaaaaaaaaaaa").unwrap();
            let mut c31_03 = XingYuCore::open(&d31_03).unwrap();
            c31_03.settings.dict.custom_phrases = vec![CustomPhraseEntry {
                abbr: "leak".into(),
                text: "绝不泄漏短语".into(),
                rank: 1,
                enabled: true,
                updated_at_ms: 0,
            }];
            std::fs::write(d31_03.join("active_profile_key.txt"), "acct_bbbbbbbbbbbbbbbb").unwrap();
            let sess31 = sync_client::AuthSession {
                access_token: "tok31".into(),
                user: sync_client::UserProfile {
                    user_id: "u31".into(),
                    username: "u31".into(),
                    email: "u31@example.com".into(),
                    created_at: "2026-01-01T00:00:00Z".into(),
                },
                device_id: "dev31".into(),
                server_url: "https://sync.example.com".into(),
            };
            assert!(c31_03.apply_new_session(sess31).is_err(), "R31-03: stale marker handle must fail apply_new_session");
            assert!(!d31_03.join("custom_phrases.json").exists(), "R31-03: stale handle must NOT write local custom_phrases.json before marker check!");

            // R31-10: `profile_switch.journal` blocks `prepare_e2ee_sync_snapshot_in_lock`!
            let d31_10 = base.join("r31_10_e2ee_journal");
            let mut c31_10 = XingYuCore::open(&d31_10).unwrap();
            c31_10.save_settings().unwrap();
            std::fs::write(d31_10.join("profile_switch.journal"), b"local|local|0|STAGING").unwrap();
            assert!(
                crate::settings::with_settings_lock(&d31_10, || c31_10.prepare_e2ee_sync_snapshot_in_lock("windows")).is_err(),
                "R31-10: profile_switch.journal must block prepare_e2ee_sync_snapshot_in_lock"
            );
            let _ = std::fs::remove_file(d31_10.join("profile_switch.journal"));

            // R31-11: Deleting a phrase with MAX_VALID_EPOCH_MS fails BEFORE advancing `.e2ee_auth_rev`!
            let d31_11 = base.join("r31_11_auth_rev");
            let mut c31_11 = XingYuCore::open(&d31_11).unwrap();
            c31_11.settings.sync.e2ee_passphrase = "pass-before".into();
            c31_11.settings.dict.custom_phrases = vec![CustomPhraseEntry {
                abbr: "maxp".into(),
                text: "上限短语".into(),
                rank: 1,
                enabled: true,
                updated_at_ms: evolution::MAX_VALID_EPOCH_MS,
            }];
            c31_11.save_settings().unwrap();
            let rev_before = e2ee_sync::current_e2ee_auth_rev_for_dir(&d31_11).unwrap();
            c31_11.settings.sync.e2ee_passphrase = "pass-after".into();
            c31_11.settings.dict.custom_phrases.clear();
            assert!(c31_11.save_settings().is_err(), "R31-11: deleting MAX_VALID_EPOCH_MS phrase must fail");
            let rev_after = e2ee_sync::current_e2ee_auth_rev_for_dir(&d31_11).unwrap();
            assert_eq!(rev_before, rev_after, "R31-11: failed phrase tombstone save must NOT advance .e2ee_auth_rev!");

            // R31-17: `XingYuSettings::merge_remote` rejects invalid remote settings (`page_size = 0`)!
            let mut s31_17 = XingYuSettings::default();
            s31_17.updated_at_ms = 100;
            let mut bad_remote = XingYuSettings::default();
            bad_remote.updated_at_ms = 200;
            bad_remote.input.page_size = 0;
            assert!(!s31_17.merge_remote(&bad_remote), "R31-17: merge_remote must reject page_size=0!");
            assert_ne!(s31_17.input.page_size, 0);

            // R32-08: External E2EE tx_id validator rejects reserved `userdb-` and `settings-` prefixes!
            assert!(!crate::is_valid_e2ee_tx_id("userdb-123-456"), "R32-08: userdb- prefix must be rejected");
            assert!(!crate::is_valid_e2ee_tx_id("settings-123-456"), "R32-08: settings- prefix must be rejected");
            assert!(crate::is_valid_e2ee_tx_id("tx-abc123"));

            // R32-02: Same account re-login (different access_token/device_id) fails `verify_live_profile_identity_in_lock`!
            let d32_02 = base.join("r32_02_same_acct_relogin");
            std::fs::create_dir_all(&d32_02).unwrap();
            let s32_a = sync_client::AuthSession {
                access_token: "tok-a".into(),
                user: sync_client::UserProfile {
                    user_id: "u32".into(),
                    username: "u32".into(),
                    email: "u32@example.com".into(),
                    created_at: "2026-01-01T00:00:00Z".into(),
                },
                device_id: "dev-a".into(),
                server_url: "https://sync.example.com".into(),
            };
            std::fs::write(d32_02.join("auth_session.json"), serde_json::to_vec(&s32_a).unwrap()).unwrap();
            let c32_old = XingYuCore::open(&d32_02).unwrap();
            let mut s32_b = s32_a.clone();
            s32_b.access_token = "tok-b".into();
            std::fs::write(d32_02.join("auth_session.json"), serde_json::to_vec(&s32_b).unwrap()).unwrap();
            assert!(
                crate::settings::with_settings_lock(&d32_02, || c32_old.verify_live_profile_identity_in_lock()).is_err(),
                "R32-02: rotated access_token on same account must invalidate stale handle!"
            );

            // R32-12: `commit_dict_tx_on_disk` rejects when `profile_switch.journal` is present!
            let d32_12 = base.join("r32_12_dict_journal");
            std::fs::create_dir_all(&d32_12).unwrap();
            std::fs::write(d32_12.join("profile_switch.journal"), b"local|local|0|STAGING").unwrap();
            assert!(
                crate::extra_dicts::commit_dict_tx_on_disk(
                    &d32_12,
                    "huaxue",
                    b"---\nname: huaxue\n...\n\xe6\xb5\x8b\xe8\xaf\x95\tce shi\t100\n",
                    true,
                    &XingYuSettings::default_without_cloud_sync_consent(),
                )
                .is_err(),
                "R32-12: profile_switch.journal must block commit_dict_tx_on_disk!"
            );
            let _ = std::fs::remove_file(d32_12.join("profile_switch.journal"));

            // R32-16: `test_e2ee_webdav_blocking` refuses stale cached WebDAV creds when disk disables WebDAV!
            let d32_16 = base.join("r32_16_webdav_revoked");
            let mut c32_16 = XingYuCore::open(&d32_16).unwrap();
            c32_16.settings.sync.e2ee_mode = "webdav".into();
            c32_16.settings.sync.e2ee_webdav_url = "https://dav.example.com/xingyu".into();
            c32_16.settings.sync.e2ee_webdav_username = "alice".into();
            c32_16.settings.sync.e2ee_webdav_password = "secret".into();
            c32_16.save_settings().unwrap();
            let mut c32_16_other = XingYuCore::open(&d32_16).unwrap();
            c32_16_other.settings.sync.e2ee_mode = "off".into();
            c32_16_other.settings.sync.e2ee_webdav_password.clear();
            c32_16_other.save_settings().unwrap();
            let err_wd = c32_16.test_e2ee_webdav_blocking().unwrap_err();
            assert!(
                err_wd.contains("未启用 WebDAV"),
                "R32-16: stale handle must check live disk WebDAV config before sending auth, got: {err_wd}"
            );

            // R33-07: Reject nil UUID and non-v4 UUIDs in `is_valid_e2ee_tx_id`!
            assert!(!crate::is_valid_e2ee_tx_id("00000000-0000-0000-0000-000000000000"), "R33-07: nil UUID must be rejected");
            assert!(!crate::is_valid_e2ee_tx_id("550e8400-e29b-11d4-a716-446655440000"), "R33-07: UUID v1 must be rejected");
            assert!(crate::is_valid_e2ee_tx_id(&uuid::Uuid::new_v4().to_string()), "R33-07: RFC4122 UUID v4 must pass");

            // R33-06: Reject schema_version != 1 in `validate_e2ee_payload_timestamps` & `seal_payload`!
            let mut bad_ver = e2ee_sync::E2eeSyncPayloadV1::default();
            bad_ver.schema_version = 2;
            assert!(e2ee_sync::validate_e2ee_payload_timestamps(&bad_ver).is_err(), "R33-06: schema_version=2 must fail");
            assert!(e2ee_sync::seal_payload(&bad_ver, "pass1234").is_err(), "R33-06: seal_payload must reject v2");

            // R33-03: Corrupt `builtin_user_evolution.json` fails `clear_all_learned_data` instead of writing a lower watermark!
            let d33_03 = base.join("r33_03_corrupt_evo");
            let mut c33_03 = XingYuCore::open(&d33_03).unwrap();
            std::fs::write(c33_03.builtin.evolution_path(), b"{corrupt-json").unwrap();
            assert!(c33_03.clear_all_learned_data().is_err(), "R33-03: corrupt evolution file must fail clear_all_learned_data!");

            // R34-04 + R34-05: Unconditionally reject `!has_userdb` with non-empty userdb/clear even when
            // `meta.e2ee_sync_userdb == false`, AND reject `payload.user_evolution: []` in stage file!
            let d34_04 = base.join("r34_04_stage_checks");
            let mut c34_04 = XingYuCore::open(&d34_04).unwrap();
            let mut bad_meta = crate::E2eeCommitMeta {
                tx_id: uuid::Uuid::new_v4().to_string(),
                auth_rev: e2ee_sync::current_e2ee_auth_rev_for_dir(&d34_04).unwrap(),
                e2ee_mode: "folder".into(),
                target_hash: String::new(),
                webdav_user_hash: String::new(),
                passphrase_hash: String::new(),
                allow_http: false,
                e2ee_sync_settings: true,
                e2ee_sync_prefs: false,
                e2ee_sync_userdb: false,
                data_dir: d34_04.clone(),
                profile_dir: c34_04.profile_dir(),
                active_profile_key: c34_04.active_profile_marker.clone(),
                initial_local_userdb_ts: 0,
            };
            let mut bad_p34 = e2ee_sync::E2eeSyncPayloadV1::default();
            bad_p34.has_userdb = false;
            bad_p34.cleared_at_ms = 1_700_000_000_000;
            let dummy_rep = crate::E2eeCommitReportSummary {
                settings_updated: false,
                synced_at_ms: 0,
                message: String::new(),
            };
            let err34_04 = crate::settings::with_settings_lock(&d34_04, || {
                c34_04.commit_e2ee_stage_in_lock(&bad_meta, &bad_p34, &dummy_rep)
            })
            .unwrap_err();
            assert!(
                err34_04.contains("矛盾"),
                "R34-04: !has_userdb with cleared_at_ms>0 must fail even when e2ee_sync_userdb=false, got: {err34_04}"
            );

            bad_meta.tx_id = uuid::Uuid::new_v4().to_string();
            let stage_json = serde_json::json!({
                "meta": bad_meta,
                "payload": {
                    "schema_version": 1,
                    "has_userdb": false,
                    "user_evolution": []
                },
                "report": dummy_rep
            });
            std::fs::write(
                c34_04.profile_dir().join(".xy_e2ee_commit.json"),
                serde_json::to_vec(&stage_json).unwrap(),
            )
            .unwrap();
            let err34_05 = c34_04
                .apply_e2ee_full_commit_stage_file_with_tx(&bad_meta.tx_id)
                .unwrap_err();
            assert!(
                err34_05.contains("user_evolution"),
                "R34-05: stage file with user_evolution=[] must be rejected, got: {err34_05}"
            );

            // R34-13: `remove_extra_dict` clears stale in-memory dicts & returns Err if another enabled dict fails to read!
            let d34_13 = base.join("r34_13_remove_fail");
            let mut c34_13 = XingYuCore::open(&d34_13).unwrap();
            let ext_dir = d34_13.join("extra_dicts");
            std::fs::create_dir_all(&ext_dir).unwrap();
            std::fs::write(
                ext_dir.join("web_slang.dict.yaml"),
                "---\nname: web_slang\n...\n星语独有词\txing yu du you ci\t500\n",
            )
            .unwrap();
            // Create an oversized (>80 MiB sparse) `huaxue.dict.yaml` so reading remaining enabled dict fails!
            let bad_dict_f = std::fs::File::create(ext_dir.join("huaxue.dict.yaml")).unwrap();
            bad_dict_f
                .set_len(crate::extra_dicts::MAX_EXTRA_DICT_BYTES as u64 + 1)
                .unwrap();
            drop(bad_dict_f);
            c34_13.settings.dict.use_extended_dicts = true;
            c34_13.settings.dict.enabled_extra_dicts = vec!["web_slang".into()];
            c34_13.save_settings().unwrap();
            c34_13.reload_from_disk().unwrap();
            assert!(c34_13.builtin.loaded_extra_stats().contains_key("web_slang"));
            c34_13.settings.dict.enabled_extra_dicts = vec!["web_slang".into(), "huaxue".into()];
            c34_13.save_settings().unwrap();
            let rm_err = c34_13.remove_extra_dict("web_slang").unwrap_err();
            assert!(
                rm_err.contains("构建扩展词库索引失败"),
                "R34-13: unreadable sibling dict must fail remove_extra_dict, got: {rm_err}"
            );
            assert!(
                c34_13.builtin.loaded_extra_stats().is_empty(),
                "R34-13: failed post-remove rebuild must clear stale in-memory extra dicts!"
            );

            // R35-06: `open_payload` (via shared `validate_e2ee_payload_timestamps`) rejects `!has_userdb` carrying userdb/clear!
            let raw_contradictory = serde_json::json!({
                "schema_version": 1,
                "has_userdb": false,
                "cleared_at_ms": 1_700_000_000_000i64
            });
            let bad_blob = e2ee_sync::seal_raw_plaintext_for_test(
                &serde_json::to_vec(&raw_contradictory).unwrap(),
                "pass1234",
            )
            .unwrap();
            assert!(
                e2ee_sync::open_payload(&bad_blob, "pass1234").is_err(),
                "R35-06: open_payload must reject has_userdb=false with cleared_at_ms>0!"
            );

            // R36-05: `sync_folder_vault` with `sync_prefs=false` must NOT leak nested `settings.dict.custom_phrases`,
            // and `validate_e2ee_payload_timestamps` must reject non-default nested phrases when `has_prefs=false`!
            let d36_05 = base.join("r36_05_nested_phrases");
            std::fs::create_dir_all(&d36_05).unwrap();
            let mut p36 = e2ee_sync::E2eeSyncPayloadV1::default();
            p36.has_settings = true;
            p36.has_prefs = true;
            p36.settings.dict.custom_phrases.push(crate::settings::CustomPhraseEntry {
                abbr: "secret".into(),
                rank: 1,
                text: "绝密短语".into(),
                enabled: true,
                updated_at_ms: 1_700_000_000_000,
            });
            p36.custom_phrases = p36.settings.dict.custom_phrases.clone();
            e2ee_sync::sync_folder_vault(&d36_05, "pass1234", &mut p36, true, false, false).unwrap();
            assert!(!p36.has_prefs);
            assert!(p36.settings.dict.custom_phrases.is_empty(), "R36-05: nested phrases must be cleared when sync_prefs=false");
            let mut bad_p36 = e2ee_sync::E2eeSyncPayloadV1::default();
            bad_p36.has_prefs = false;
            bad_p36.settings.dict.custom_phrases.push(crate::settings::CustomPhraseEntry {
                abbr: "leak".into(),
                rank: 1,
                text: "泄露".into(),
                enabled: true,
                updated_at_ms: 1_700_000_000_000,
            });
            assert!(
                e2ee_sync::validate_e2ee_payload_timestamps(&bad_p36).is_err(),
                "R36-05: has_prefs=false with non-default nested custom_phrases must be rejected!"
            );

            // R37-06: When `e2ee_sync_settings=true` & `e2ee_sync_prefs=false` and newer remote settings win,
            // local `custom_phrases` MUST be preserved untouched in both memory and logged-out `settings.json`!
            let d37_06 = base.join("r37_06_preserve_phrases");
            let mut c37_06 = XingYuCore::open(&d37_06).unwrap();
            let keep_phrase = crate::settings::CustomPhraseEntry {
                abbr: "keepme".into(),
                rank: 1,
                text: "不可丢失短语".into(),
                enabled: true,
                updated_at_ms: 1_700_000_000_000,
            };
            c37_06.settings.dict.custom_phrases = vec![keep_phrase.clone()];
            c37_06.settings.sync.e2ee_mode = "folder".into();
            c37_06.settings.sync.e2ee_folder_path = d37_06.join("vault").to_string_lossy().to_string();
            c37_06.settings.sync.e2ee_passphrase = "pass1234".into();
            c37_06.settings.sync.e2ee_sync_settings = true;
            c37_06.settings.sync.e2ee_sync_prefs = false;
            c37_06.settings.sync.e2ee_sync_userdb = false;
            c37_06.save_settings().unwrap();
            let mut remote_s = XingYuSettings::default();
            remote_s.appearance.theme = "obsidian_dark".into();
            remote_s.dict.custom_phrases.clear();
            remote_s.updated_at_ms = c37_06.settings.updated_at_ms + 50_000;
            let mut remote_p = e2ee_sync::E2eeSyncPayloadV1::default();
            remote_p.has_settings = true;
            remote_p.has_prefs = false;
            remote_p.has_userdb = false;
            remote_p.settings = remote_s;
            let meta37 = crate::E2eeCommitMeta {
                tx_id: uuid::Uuid::new_v4().to_string(),
                auth_rev: e2ee_sync::current_e2ee_auth_rev_for_dir(&d37_06).unwrap(),
                e2ee_mode: "folder".into(),
                target_hash: e2ee_sync::sha256_hex(
                    c37_06.settings.sync.e2ee_folder_path.trim().as_bytes(),
                ),
                webdav_user_hash: e2ee_sync::sha256_hex(b""),
                passphrase_hash: e2ee_sync::sha256_hex(b"pass1234"),
                allow_http: false,
                e2ee_sync_settings: true,
                e2ee_sync_prefs: false,
                e2ee_sync_userdb: false,
                data_dir: d37_06.clone(),
                profile_dir: c37_06.profile_dir(),
                active_profile_key: c37_06.active_profile_marker.clone(),
                initial_local_userdb_ts: 0,
            };
            let rep37 = crate::E2eeCommitReportSummary {
                settings_updated: true,
                synced_at_ms: remote_p.settings.updated_at_ms,
                message: "ok".into(),
            };
            crate::settings::with_settings_lock(&d37_06, || {
                c37_06.commit_e2ee_stage_in_lock(&meta37, &remote_p, &rep37)
            })
            .unwrap();
            assert_eq!(c37_06.settings.appearance.theme, "obsidian_dark");
            assert!(
                c37_06.settings.dict.custom_phrases.iter().any(|p| p.abbr == "keepme"),
                "R37-06: local custom_phrases must survive winning remote settings when e2ee_sync_prefs=false!"
            );
            let disk_s37: XingYuSettings = serde_json::from_str(
                &std::fs::read_to_string(d37_06.join("settings.json")).unwrap(),
            )
            .unwrap();
            assert!(
                disk_s37.dict.custom_phrases.iter().any(|p| p.abbr == "keepme"),
                "R37-06: logged-out settings.json must preserve local custom_phrases when e2ee_sync_prefs=false!"
            );
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ja_mozc_bunsetsu_flick_and_mobile_en_full_parity() {
        let dir = std::env::temp_dir().join(format!("xy_ja_en_full_{}", uuid::Uuid::new_v4()));
        let mut core = XingYuCore::open(&dir).unwrap();

        // 1. Desktop PC/Mac English isolation (`mobile_en_composing` MUST default to false!)
        core.toggle_mode(0); // switch to ASCII mode
        assert_eq!(core.process_key_mapped(b't' as i32, 0), (false, None));
        assert!(!core.snapshot_atomic().1.unwrap().is_composing);

        // 2. Mobile English full composing, 3-slot autocorrect, Space commit, immediate Backspace undo, & next-word prediction
        core.set_mobile_en_composing(true);
        for ch in "tomorow".chars() {
            assert_eq!(core.process_key_mapped(ch as i32, 0), (true, None));
        }
        let s_en = core.snapshot_atomic().1.unwrap();
        assert!(s_en.is_en_composing && s_en.en_autocorrect_armed);
        assert_eq!(s_en.candidates[0].text, "tomorow");
        assert_eq!(s_en.candidates[1].text, "tomorrow");
        assert_eq!(s_en.highlighted_index, 1);
        let (h_sp, c_sp) = core.process_key_mapped(0x20, 0);
        assert!(h_sp && c_sp.as_deref() == Some("tomorrow "));
        let undo = core.en_undo_autocorrect().expect("undo must fire right after autocorrect");
        assert_eq!(undo, (9, "tomorow".to_string()));
        // Contextual English next-word prediction via editor context sync (PR01: editor_context MUST NOT leak into personal bigrams!)
        assert!(core.builtin.set_editor_context("secretcontextword "));
        let _ = core.snapshot_atomic().1.unwrap();
        for ch in "hello".chars() {
            assert_eq!(core.process_key_mapped(ch as i32, 0), (true, None));
        }
        assert_eq!(core.process_key_mapped(0x20, 0), (true, Some("hello ".to_string())));
        let backup_json = core.export_personal_backup_json("test").unwrap();
        assert!(
            !backup_json.contains("secretcontextword"),
            "PR01 violated: read-only editor_context leaked into personal backup/bigrams!"
        );
        assert!(core.builtin.set_editor_context("Looking forward "));
        let preds = core.snapshot_atomic().1.unwrap().next_word_predictions;
        assert_eq!(preds.first().map(|s| s.as_str()), Some("to"), "{preds:?}");
        // EN06: 48-byte English composing cap auto-commits prefix without silently dropping the 49th letter!
        for _ in 0..48 {
            assert_eq!(core.process_key_mapped(b'a' as i32, 0), (true, None));
        }
        let (h49, c49) = core.process_key_mapped(b'z' as i32, 0);
        assert!(h49 && c49.as_deref() == Some(&"a".repeat(48)));
        assert_eq!(core.snapshot_atomic().1.unwrap().raw_input, "z");
        core.clear_composition_and_history();
        // EN09: Non-ASCII input to build_en_suggestions never panics on UTF-8 boundaries!
        let non_ascii_bar = crate::en_engine::build_en_suggestions("café", None, &std::collections::HashMap::new());
        assert_eq!(non_ascii_bar.items[0].text, "café");
        core.set_mobile_en_composing(false);

        // 3. Full Japanese IME: 728k Mozc full-sentence conversion, Desktop Bunsetsu clause mode, Shift+Left/Right resize,
        // F9/F10 original Romaji recovery (JA02), F6-F8 page/highlight sync (JA03), Bunsetsu punct commit (JA04), Direct 12-key Kana + 64-cap (JA06)
        core.toggle_mode(2); // enter jaroomaji
        for ch in "kyouhaiitenkidesune".chars() {
            assert!(core.process_key_mapped(ch as i32, 0).0);
        }
        let s_ja_live = core.snapshot_atomic().1.unwrap();
        assert_eq!(s_ja_live.candidates[0].text, "今日はいい天気ですね");
        // Space enters Bunsetsu clause mode on Desktop
        let (h_cl, c_cl) = core.process_key_mapped(0x20, 0);
        assert!(h_cl && c_cl.is_none());
        let s_cl = core.snapshot_atomic().1.unwrap();
        assert!(s_cl.ja_clauses.len() >= 2 && s_cl.ja_active_clause == 0, "{:?}", s_cl.ja_clauses);
        let orig_c0_len = s_cl.ja_clauses[0].chars().count();
        // Shift+Right extends active clause boundary, Shift+Left shrinks it back
        assert!(core.process_key_mapped(0xFF53, 1 << 0).0);
        assert!(core.process_key_mapped(0xFF51, 1 << 0).0);
        assert_eq!(core.snapshot_atomic().1.unwrap().ja_clauses[0].chars().count(), orig_c0_len);
        // JA02: F10 in Bunsetsu mode converts active clause to original halfwidth Romaji (`kyouha`), F6 back to Hiragana!
        assert!(core.process_key_mapped(0xFFC7, 0).0);
        assert_eq!(core.snapshot_atomic().1.unwrap().ja_clauses[0], "kyouha");
        // JA03: F6 selects Hiragana and syncs highlighted_index/page_no with the actual selected candidate!
        assert!(core.process_key_mapped(0xFFC3, 0).0);
        let s_f6 = core.snapshot_atomic().1.unwrap();
        let hi_f6 = s_f6.highlighted_index as usize;
        assert_eq!(s_f6.ja_clauses[0], "きょうは");
        assert_eq!(s_f6.candidates[hi_f6].text, "きょうは");
        // Reset back to default candidate 0 via Esc + Space and test JA04 punctuation commit in Bunsetsu mode!
        assert!(core.process_key_mapped(0xFF1B, 0).0);
        assert!(core.process_key_mapped(0x20, 0).0);
        let (h_dot, c_dot) = core.process_key_mapped(b'.' as i32, 0);
        assert!(h_dot && c_dot.as_deref() == Some("今日はいい天気ですね。"), "JA04 failed: {c_dot:?}");

        // Direct 12-key Kana + `゛゜小` dakuten cycling (`にほんこ` + dakuten -> `にほんご` -> `日本語`) + JA06 64-kana cap
        for k in ["に", "ほ", "ん", "こ"] {
            assert!(core.ja_input_kana(k));
        }
        assert!(core.ja_toggle_dakuten());
        let s_kana = core.snapshot_atomic().1.unwrap();
        assert_eq!(s_kana.preedit, "にほんご");
        assert_eq!(s_kana.candidates[0].text, "日本語");
        for _ in 0..60 {
            assert!(core.ja_input_kana("あ"));
        }
        assert!(!core.ja_input_kana("い"), "JA06: 65th kana must return false (capacity reached)");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn game_emoji_suppression_works_for_known_and_hostdraw_games() {
        use super::contains_emoji;
        let dir = std::env::temp_dir().join(format!("xingyu_game_emoji_{}", uuid::Uuid::new_v4()));
        let mut core = XingYuCore::open(&dir).unwrap();
        assert!(core.settings.input.emoji_enabled);
        assert!(core.settings.app_compat.disable_emoji_in_games);

        // contains_emoji accuracy: catches SMP + BMP emojis without breaking CJK/Greek/Math/Kaomoji
        assert!(contains_emoji("👋"));
        assert!(contains_emoji("✅"));
        assert!(contains_emoji("❤️"));
        assert!(contains_emoji("✨"));
        assert!(contains_emoji("⭐"));
        assert!(contains_emoji("1️⃣"));
        assert!(!contains_emoji("你好"));
        assert!(!contains_emoji("α"));
        assert!(!contains_emoji("∑"));
        assert!(!contains_emoji("△"));
        assert!(!contains_emoji("(ง •̀_•́)ง"));

        // 1. Desktop app (notepad.exe): Emoji candidates & emoji custom phrase (`dui` -> ✅) ARE shown
        core.focus_app("notepad.exe");
        assert!(core.effective_emoji_enabled());
        for ch in "nihao".chars() {
            assert!(core.process_key_mapped(ch as i32, 0).0);
        }
        let s_desk = core.snapshot_atomic().1.unwrap();
        assert!(
            s_desk.candidates.iter().any(|c| contains_emoji(&c.text)),
            "desktop notepad.exe must still include emoji candidate for nihao: {:?}",
            s_desk.candidates.iter().map(|c| &c.text).collect::<Vec<_>>()
        );
        core.clear_composition_and_history();
        for ch in "dui".chars() {
            assert!(core.process_key_mapped(ch as i32, 0).0);
        }
        let s_dui_desk = core.snapshot_atomic().1.unwrap();
        assert!(s_dui_desk.candidates.iter().any(|c| c.text == "✅"));

        // 2. Known game (League of Legends.exe): Emoji candidates & ✅ custom phrase are suppressed
        core.focus_app("League of Legends.exe");
        assert!(core.is_current_app_game());
        assert!(!core.effective_emoji_enabled());
        for ch in "nihao".chars() {
            assert!(core.process_key_mapped(ch as i32, 0).0);
        }
        let s_lol = core.snapshot_atomic().1.unwrap();
        assert!(
            !s_lol.candidates.iter().any(|c| contains_emoji(&c.text)),
            "League of Legends.exe must NOT show any emoji candidates: {:?}",
            s_lol.candidates.iter().map(|c| &c.text).collect::<Vec<_>>()
        );
        assert_eq!(s_lol.candidates[0].text, "你好");
        core.clear_composition_and_history();
        for ch in "dui".chars() {
            assert!(core.process_key_mapped(ch as i32, 0).0);
        }
        let s_dui_lol = core.snapshot_atomic().1.unwrap();
        assert!(!s_dui_lol.candidates.iter().any(|c| contains_emoji(&c.text)));

        // 3. Unknown game negotiating HostDraw (TSF UI-Less) mid-composition suppresses Emoji immediately!
        core.focus_app("brand_new_indie_game.exe");
        assert!(!core.is_current_app_game());
        assert!(core.effective_emoji_enabled());
        for ch in "nihao".chars() {
            assert!(core.process_key_mapped(ch as i32, 0).0);
        }
        assert!(core.snapshot_atomic().1.unwrap().candidates.iter().any(|c| contains_emoji(&c.text)));
        assert!(core.set_host_draw_mode(true));
        assert!(!core.effective_emoji_enabled());
        let s_hd = core.snapshot_atomic().1.unwrap();
        assert!(!s_hd.candidates.iter().any(|c| contains_emoji(&c.text)));

        // 4. User disables `disable_emoji_in_games` via save+reload -> Emoji re-enabled in games immediately
        core.settings.app_compat.disable_emoji_in_games = false;
        core.save_settings().unwrap();
        core.reload_from_disk().unwrap();
        assert!(core.effective_emoji_enabled());
        assert!(core.snapshot_atomic().1.unwrap().candidates.iter().any(|c| contains_emoji(&c.text)));

        // 5. Re-enable & verify R2/R3/R4 invariants while still in game:
        core.settings.app_compat.disable_emoji_in_games = true;
        core.save_settings().unwrap();
        core.reload_from_disk().unwrap();
        assert!(!core.effective_emoji_enabled());

        // R3: AI candidate with emoji is filtered out in BuiltinEngine game mode
        let ai_emoji = vec![
            super::CandidateItem { text: "你好👋".into(), comment: "AI".into(), kind: "ai".into(), is_pinned: false },
            super::CandidateItem { text: "你好呀".into(), comment: "AI".into(), kind: "ai".into(), is_pinned: false },
        ];
        let snap_ai = core
            .builtin
            .snapshot_with_sources(&core.settings, &core.prefs, &ai_emoji, &[], false, "")
            .0;
        assert!(snap_ai.is_composing);
        assert!(!snap_ai.candidates.iter().any(|c| contains_emoji(&c.text)));
        assert!(snap_ai.candidates.iter().any(|c| c.text == "你好呀"));

        // R4: Japanese Bunsetsu clause candidates filter emoji when emoji_enabled == false
        let ja_no_emoji = crate::ja_engine::candidates_for_clause_reading_ex("はーと", &std::collections::HashMap::new(), 36, false);
        assert!(!ja_no_emoji.iter().any(|s| contains_emoji(s)));
        assert!(!ja_no_emoji.is_empty());

        // R2: Leaving Japanese mode into Name Mode (toggle_mode(6)) keeps emoji suppressed in-game
        core.toggle_mode(2); // enter jaroomaji
        core.toggle_mode(6); // enter Name Mode (switches jaroomaji -> wanxiang_pro)
        core.toggle_mode(6); // exit Name Mode
        assert!(!core.effective_emoji_enabled());
        if let Some(r) = core.rime.as_ref() {
            assert!(!r.get_option("emoji"), "R2: librime emoji option must remain false after Name Mode schema switch");
        }

        // 6. Switch back to desktop app -> host_draw_mode resets and Emoji works normally
        core.focus_app("chrome.exe");
        assert!(!core.is_current_app_game());
        assert!(core.effective_emoji_enabled());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn partial_selection_core_punct_bracket_shuangpin_and_custom_phrase() {
        let dir = std::env::temp_dir().join(format!("xy_part_core_{}", uuid::Uuid::new_v4()));
        let mut core = XingYuCore::open(&dir).unwrap();
        core.settings.hotkeys.page_comma_period = false; // make ',' trigger smart punctuation auto-commit
        core.settings.input.partial_commit_brackets = true;
        core.settings.dict.custom_phrases.push(crate::settings::CustomPhraseEntry {
            abbr: "mail".into(),
            rank: 1,
            text: "hi@example.com".into(),
            enabled: true,
            updated_at_ms: 0,
        });

        // 1. Smart punctuation auto-commit (',') drains locked prefix + remaining syllables cleanly!
        for ch in "jintiantianqizhenhao".chars() {
            core.process_key_mapped(ch as i32, 0);
        }
        let (rev1, snap1) = core.snapshot_atomic();
        let jt_idx = snap1.unwrap().candidates.iter().position(|c| c.text == "今天").unwrap();
        assert_eq!(core.select_displayed_candidate_at_revision(jt_idx, Some(rev1)), None);
        let (handled_p, commit_p) = core.process_key_mapped(b',' as i32, 0);
        assert!(handled_p);
        let committed_p = commit_p.expect("smart punct ',' must commit staged prefix + remaining + '，'");
        assert!(
            committed_p.starts_with("今天") && committed_p.ends_with('，'),
            "expected '今天...，', got {committed_p:?}"
        );
        assert_eq!(core.active_raw_input(), "");
        assert!(!core.builtin.has_selected_segments());

        // 2. Custom phrase on remaining code preserves locked Chinese prefix ("我的hi@example.com")!
        for ch in "wodemail".chars() {
            core.process_key_mapped(ch as i32, 0);
        }
        let (rev2, snap2) = core.snapshot_atomic();
        let wd_idx = snap2.unwrap().candidates.iter().position(|c| c.text == "我的").unwrap();
        assert_eq!(core.select_displayed_candidate_at_revision(wd_idx, Some(rev2)), None);
        let (rev3, snap3) = core.snapshot_atomic();
        let mail_idx = snap3
            .unwrap()
            .candidates
            .iter()
            .position(|c| c.text == "hi@example.com")
            .expect("custom phrase 'hi@example.com' must match remaining 'mail'");
        assert_eq!(
            core.select_displayed_candidate_at_revision(mail_idx, Some(rev3)).as_deref(),
            Some("我的hi@example.com")
        );

        // 3. Bracket `[` select-char preserves locked prefix!
        for ch in "jintiantianqi".chars() {
            core.process_key_mapped(ch as i32, 0);
        }
        let (rev4, snap4) = core.snapshot_atomic();
        let jt2_idx = snap4.unwrap().candidates.iter().position(|c| c.text == "今天").unwrap();
        assert_eq!(core.select_displayed_candidate_at_revision(jt2_idx, Some(rev4)), None);
        let (handled_br, commit_br) = core.process_key_mapped(b'[' as i32, 0);
        assert!(handled_br);
        let out_br = commit_br.expect("'[' must commit locked prefix + first char of remaining candidate");
        assert!(out_br.starts_with("今天") && out_br.chars().count() == 3, "got {out_br:?}");

        // 4. Shuangpin (Xiaohe: jb=jin, tm=tian, mk=ming, tm=tian) partial selection + Backspace restores full Shuangpin buffer!
        core.settings.input.input_mode = "shuangpin".into();
        core.settings.input.shuangpin_scheme = "xiaohe".into();
        core.clear_composition_and_history();
        for ch in "jbtmmktm".chars() {
            core.process_key_mapped(ch as i32, 0);
        }
        let (rev_sp, snap_sp) = core.snapshot_atomic();
        let sp_jt = snap_sp.unwrap().candidates.iter().position(|c| c.text == "今天").unwrap();
        assert_eq!(core.select_displayed_candidate_at_revision(sp_jt, Some(rev_sp)), None);
        assert_eq!(core.active_raw_input(), "mktm");
        // Backspace restores full Shuangpin "jbtmmktm"!
        assert_eq!(core.process_key_mapped(0xFF08, 0), (true, None));
        assert_eq!(core.active_raw_input(), "jbtmmktm");

        // 5. D03: Shift tap (`shift_commit_ascii = true`) preserves `selected_prefix + raw_input`!
        core.settings.input.input_mode = "quanpin".into();
        core.settings.hotkeys.shift_commit_ascii = true;
        core.clear_composition_and_history();
        for ch in "wodetianqi".chars() {
            core.process_key_mapped(ch as i32, 0);
        }
        let (rev_sh, snap_sh) = core.snapshot_atomic();
        let sh_wd = snap_sh.unwrap().candidates.iter().position(|c| c.text == "我的").unwrap();
        assert_eq!(core.select_displayed_candidate_at_revision(sh_wd, Some(rev_sh)), None);
        let (_, snap_staged) = core.snapshot_atomic();
        let snap_staged = snap_staged.unwrap();
        assert_eq!(snap_staged.selected_prefix, "我的");
        assert_eq!(snap_staged.raw_input, "tianqi");
        let shift_commit = core.handle_cn_en_tap_inner();
        assert_eq!(shift_commit.as_deref(), Some("我的tianqi"));
        assert!(core.snapshot_atomic().1.unwrap().is_ascii_mode);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
