//! Zero-Account Cross-Platform End-to-End Encrypted (E2EE) Auto-Sync (`XYE2` v1).
//!
//! Reuses user-owned storage without any XingYu account or developer server:
//! - **Folder Sync**: OneDrive, iCloud Drive, Syncthing, Dropbox, or mounted NAS folder.
//! - **WebDAV Sync**: Jianguoyun, Nextcloud, OwnCloud, Synology/fnOS/QNAP NAS WebDAV (HTTPS default; private LAN opt-in).
//! - **LAN Direct Peer Sync**: Built-in lightweight Argon2id + challenge-response HMAC-SHA256 authenticated
//!   encrypted-blob relay for local Wi-Fi sync.
//!
//! Cryptographic envelope (`XYE2` v1):
//!   `[0..4]   magic = "XYE2"`
//!   `[4]      version = 1`
//!   `[5]      cipher = 1 (AES-256-GCM)`
//!   `[6]      kdf = 1 (Argon2id v19, m=19456 KiB, t=2, p=1)`
//!   `[7]      flags = 0`
//!   `[8..24]  random 16-byte salt`
//!   `[24..36] random 12-byte GCM nonce`
//!   `[36..]   AES-256-GCM ciphertext + 16-byte tag (AAD = header[0..36])`

use crate::evolution::UserEvolutionData;
use crate::extra_dicts::read_file_bounded;
use crate::prefs::{CandidatePrefStore, PrefRecord};
use crate::settings::{atomic_write_bytes, CustomPhraseEntry, XingYuSettings};
use argon2::{Algorithm, Argon2, Params, Version};
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use ring::{digest, hmac};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

/// R4-02 + R4-03 + R5-01: Cross-process durable E2EE authorization revision (`data_dir/.e2ee_auth_rev`)
/// paired with an in-process immediate cancellation counter (`manual`, checked only within `origin_pid`)
/// so Studio <-> XingYuServer IPC commits work seamlessly across processes while UI consent revocation
/// immediately aborts any in-flight sync!
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct E2eeAuthRev {
    pub manual: u64,
    #[serde(default, alias = "dir")]
    pub disk_rev: u64,
    #[serde(default)]
    pub origin_pid: u32,
}

static E2EE_AUTH_REV: AtomicU64 = AtomicU64::new(1);
static E2EE_DIR_AUTH_REVS: OnceLock<Mutex<HashMap<PathBuf, u64>>> = OnceLock::new();
pub const E2EE_AUTH_REV_FILENAME: &str = ".e2ee_auth_rev";

fn normalized_auth_dir_key(data_dir: &Path) -> PathBuf {
    std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf())
}

fn read_disk_e2ee_auth_rev(data_dir: &Path) -> Result<u64, String> {
    let p = data_dir.join(E2EE_AUTH_REV_FILENAME);
    match std::fs::read_to_string(&p) {
        Ok(raw) => raw
            .trim()
            .parse::<u64>()
            .map_err(|e| format!("解析 .e2ee_auth_rev 失败: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(format!("读取 .e2ee_auth_rev 失败: {e}")),
    }
}

#[inline]
pub fn current_e2ee_auth_rev() -> u64 {
    E2EE_AUTH_REV.load(Ordering::Acquire)
}

#[inline]
pub fn bump_e2ee_auth_rev() -> u64 {
    E2EE_AUTH_REV.fetch_add(1, Ordering::AcqRel) + 1
}

pub fn current_e2ee_auth_rev_for_dir(data_dir: &Path) -> Result<E2eeAuthRev, String> {
    current_e2ee_auth_rev_for_dir_with_manual(data_dir, None)
}

/// R6-01 + R6-02: Capture durable disk revision strictly (failing closed on unreadable/corrupt/regressed
/// `.e2ee_auth_rev`) and verify `expected_manual` (if supplied at enqueue time) has not changed.
pub fn current_e2ee_auth_rev_for_dir_with_manual(
    data_dir: &Path,
    expected_manual: Option<u64>,
) -> Result<E2eeAuthRev, String> {
    let manual = current_e2ee_auth_rev();
    if let Some(exp) = expected_manual {
        if manual != exp {
            return Err("同步期间 E2EE 授权配置已发生变更，已即时中止旧同步写入".into());
        }
    }
    let key = normalized_auth_dir_key(data_dir);
    let mem_floor = E2EE_DIR_AUTH_REVS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
        .copied()
        .unwrap_or(0);
    let disk_rev = read_disk_e2ee_auth_rev(data_dir)?;
    if disk_rev < mem_floor {
        return Err("检测到 .e2ee_auth_rev 异常回退，已中止旧同步写入".into());
    }
    Ok(E2eeAuthRev {
        manual,
        disk_rev,
        origin_pid: std::process::id(),
    })
}

/// R6-01 + R25-01 + R27-06 + R28-09: Increment durable `.e2ee_auth_rev` under Level-3 lock when
/// caller ALREADY holds BOTH Level-2a `e2ee_upload.lock` AND Level-2b `lan_relay_write.lock`.
pub fn bump_e2ee_auth_rev_in_level2_locks(data_dir: &Path) -> Result<u64, String> {
    crate::settings::with_e2ee_auth_rev_lock(data_dir, || {
        let key = normalized_auth_dir_key(data_dir);
        let mut map = E2EE_DIR_AUTH_REVS
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let disk_cur = read_disk_e2ee_auth_rev(data_dir)?;
        let mem_cur = map.get(&key).copied().unwrap_or(0);
        let next = mem_cur
            .max(disk_cur)
            .checked_add(1)
            .ok_or_else(|| "E2EE 授权版本号溢出".to_string())?;
        std::fs::create_dir_all(data_dir).map_err(|e| format!("创建数据目录失败: {e}"))?;
        crate::settings::atomic_write_bytes(
            &data_dir.join(E2EE_AUTH_REV_FILENAME),
            next.to_string().as_bytes(),
        )
        .map_err(|e| format!("写入 .e2ee_auth_rev 失败: {e}"))?;
        let verify = read_disk_e2ee_auth_rev(data_dir)?;
        if verify != next {
            return Err("回读核验 .e2ee_auth_rev 失败".into());
        }
        map.insert(key, next);
        Ok(next)
    })
}

/// R6-01 + R25-01 + R27-06: Cross-process serialized monotonic durable `.e2ee_auth_rev` increment with
/// read-back verification. Acquires Level-2a `.xingyu_e2ee_upload.lock` -> Level-2b
/// `.xingyu_lan_relay_write.lock` -> Level-3 `.xingyu_e2ee_auth_rev.lock` in strict acyclic order so
/// revoking E2EE auth linearizes atomically with BOTH outbound uploads AND inbound LAN relay writes!
pub fn bump_e2ee_auth_rev_for_dir(data_dir: &Path) -> Result<u64, String> {
    let _upload_guard = crate::settings::acquire_e2ee_upload_lock(data_dir)?;
    let _lan_guard = crate::settings::acquire_lan_relay_write_lock(data_dir)?;
    bump_e2ee_auth_rev_in_level2_locks(data_dir)
}

pub fn verify_e2ee_auth_rev(data_dir: &Path, expected: E2eeAuthRev) -> Result<(), String> {
    if expected.origin_pid != 0
        && expected.origin_pid == std::process::id()
        && current_e2ee_auth_rev() != expected.manual
    {
        return Err("同步期间 E2EE 授权配置已发生变更，已即时中止旧同步写入".into());
    }
    let live_disk = read_disk_e2ee_auth_rev(data_dir)?;
    if live_disk != expected.disk_rev {
        return Err("同步期间 E2EE 授权配置已发生变更，已即时中止旧同步写入".into());
    }
    Ok(())
}

/// Returns true iff any E2EE authorization / transport policy / listen port / consent field changed (`R28-10`).
pub fn e2ee_auth_changed(a: &crate::settings::SyncSettings, b: &crate::settings::SyncSettings) -> bool {
    let norm_port = |p: u16| if p == 0 { 37890 } else { p };
    a.e2ee_mode.trim() != b.e2ee_mode.trim()
        || a.e2ee_folder_path.trim() != b.e2ee_folder_path.trim()
        || a.e2ee_webdav_url.trim() != b.e2ee_webdav_url.trim()
        || a.e2ee_webdav_username.trim() != b.e2ee_webdav_username.trim()
        || a.e2ee_webdav_password != b.e2ee_webdav_password
        || a.e2ee_lan_peer_url.trim() != b.e2ee_lan_peer_url.trim()
        || norm_port(a.e2ee_lan_listen_port) != norm_port(b.e2ee_lan_listen_port)
        || a.e2ee_passphrase != b.e2ee_passphrase
        || a.allow_lan_http != b.allow_lan_http
        || a.allow_webdav_lan_http != b.allow_webdav_lan_http
        || a.e2ee_sync_settings != b.e2ee_sync_settings
        || a.e2ee_sync_prefs != b.e2ee_sync_prefs
        || a.e2ee_sync_userdb != b.e2ee_sync_userdb
}

/// R25-02: True 3-way merge for device-local sensitive/policy sections (`sync`, `ai`) when saving settings:
/// - If caller did NOT modify `section` vs its own baseline (`caller == base`), adopt `disk` cleanly
///   so a stale process saving an unrelated setting NEVER resurrects revoked E2EE/AI auth or deleted passphrases!
/// - If `disk == base` or `caller == disk`, accept `caller` cleanly!
/// - If BOTH `disk != base` AND `caller != base` AND `caller != disk`, fail closed with a conflict error!
pub fn merge_three_way_local_section<T: Clone + PartialEq>(
    base: &T,
    disk: &T,
    caller: &T,
    label: &str,
) -> Result<T, String> {
    if caller == base {
        Ok(disk.clone())
    } else if disk == base || caller == disk {
        Ok(caller.clone())
    } else {
        Err(format!(
            "检测到其他进程已并发修改 {label} 配置，请先刷新最新配置后再保存"
        ))
    }
}

/// R27-04: True 3-way merge for any `Serialize` settings section (including sections with `f32` fields
/// like `AppearanceSettings`) using deterministic JSON byte equality!
pub fn merge_three_way_serializable_section<T: Clone + Serialize>(
    base: &T,
    disk: &T,
    caller: &T,
    label: &str,
) -> Result<T, String> {
    let b_bytes = serde_json::to_vec(base).map_err(|e| format!("序列化 {label} 基线失败: {e}"))?;
    let d_bytes = serde_json::to_vec(disk).map_err(|e| format!("序列化 {label} 磁盘配置失败: {e}"))?;
    let c_bytes = serde_json::to_vec(caller).map_err(|e| format!("序列化 {label} 提交配置失败: {e}"))?;
    if c_bytes == b_bytes {
        Ok(disk.clone())
    } else if d_bytes == b_bytes || c_bytes == d_bytes {
        Ok(caller.clone())
    } else {
        Err(format!(
            "检测到其他进程已并发修改 {label} 配置，请先刷新最新配置后再保存"
        ))
    }
}

/// R28-04 + R28-05: Unified 3-way merge across EVERY persisted `XingYuSettings` section
/// (`schema_version`, `input`, `appearance`, `hotkeys`, non-phrase `dict`, `app_compat`, `advanced`, `sync`, `ai`),
/// leaving `dict.custom_phrases` as `caller`'s submitted list for dedicated per-key phrase reconciliation!
pub fn merge_three_way_all_settings_sections(
    base: &XingYuSettings,
    disk: &XingYuSettings,
    caller: &XingYuSettings,
) -> Result<XingYuSettings, String> {
    let mut out = caller.clone();
    out.schema_version = merge_three_way_local_section(
        &base.schema_version,
        &disk.schema_version,
        &caller.schema_version,
        "配置版本",
    )?;
    out.input = merge_three_way_serializable_section(&base.input, &disk.input, &caller.input, "输入")?;
    out.appearance = merge_three_way_serializable_section(
        &base.appearance,
        &disk.appearance,
        &caller.appearance,
        "外观",
    )?;
    out.hotkeys =
        merge_three_way_serializable_section(&base.hotkeys, &disk.hotkeys, &caller.hotkeys, "快捷键")?;
    {
        let mut b_d = base.dict.clone();
        let mut d_d = disk.dict.clone();
        let mut c_d = caller.dict.clone();
        let call_phrases = std::mem::take(&mut c_d.custom_phrases);
        b_d.custom_phrases.clear();
        d_d.custom_phrases.clear();
        let mut merged_d =
            merge_three_way_serializable_section(&b_d, &d_d, &c_d, "词库")?;
        merged_d.custom_phrases = call_phrases;
        out.dict = merged_d;
    }
    out.app_compat = merge_three_way_serializable_section(
        &base.app_compat,
        &disk.app_compat,
        &caller.app_compat,
        "应用兼容",
    )?;
    out.advanced = merge_three_way_serializable_section(
        &base.advanced,
        &disk.advanced,
        &caller.advanced,
        "高级",
    )?;
    out.sync = merge_three_way_local_section(&base.sync, &disk.sync, &caller.sync, "同步")?;
    out.ai = merge_three_way_local_section(&base.ai, &disk.ai, &caller.ai, "AI")?;
    out.voice = merge_three_way_local_section(&base.voice, &disk.voice, &caller.voice, "语音")?;
    Ok(out)
}

/// R25-14: Cross-platform deleted-phrase tombstone key validation matching Swift `XingYuICloudSync`
/// (`!key.is_empty() && key.as_bytes().contains(&b'\t')`).
#[inline]
pub fn is_valid_deleted_phrase_tombstone_key(key: &str) -> bool {
    !key.is_empty() && key.as_bytes().contains(&b'\t')
}

pub const E2EE_MAGIC: &[u8; 4] = b"XYE2";
pub const E2EE_VERSION: u8 = 1;
const E2EE_CIPHER_AES256GCM: u8 = 1;
const E2EE_KDF_ARGON2ID: u8 = 1;
const E2EE_HEADER_LEN: usize = 36;
pub const MAX_E2EE_BLOB_BYTES: usize = 16 * 1024 * 1024;
pub const E2EE_VAULT_FILENAME: &str = "xingyu_e2ee_sync.xye2";

const ARGON2_MEM_KIB: u32 = 19_456; // 19 MiB (OWASP interactive recommendation, safe on mobile)
const ARGON2_TIME: u32 = 2;
const ARGON2_PARALLELISM: u32 = 1;
/// Domain-separated 16-byte salt for deriving the LAN challenge-response HMAC key via Argon2id.
const LAN_AUTH_ARGON2_SALT: [u8; 16] = *b"XYE2LanAuthV1!\x01\x09";
const MAX_LAN_CONCURRENT_CONNS: usize = 16;
const MAX_LAN_TOTAL_BODY_BYTES: usize = 24 * 1024 * 1024;
const MAX_LAN_PENDING_NONCES: usize = 64;
const LAN_NONCE_TTL_SECS: u64 = 30;
const LAN_CONN_DEADLINE_SECS: u64 = 20;
const MAX_CUSTOM_PHRASES_LIMIT: usize = 2000;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct E2eeSyncPayloadV1 {
    pub schema_version: u32,
    pub updated_at_ms: i64,
    /// Actual last local mutation timestamp (epoch-ms) of learned user_freq/user_bigrams/user_evolution.
    /// Never stamped with `Utc::now()` during sync so offline pre-clear devices cannot resurrect cleared data.
    pub userdb_updated_at_ms: i64,
    pub source_device_id: String,
    pub platform: String,
    /// SYNC01: Explicit category presence bits (default true for legacy v1 blobs) so disabled categories
    /// are omitted on first create and preserved untouched from remote when merging!
    #[serde(default = "default_true")]
    pub has_settings: bool,
    #[serde(default = "default_true")]
    pub has_prefs: bool,
    #[serde(default = "default_true")]
    pub has_userdb: bool,
    pub settings: XingYuSettings,
    pub candidate_prefs: Vec<PrefRecord>,
    pub custom_phrases: Vec<CustomPhraseEntry>,
    /// Anti-resurrection tombstones for deleted custom phrases: `"abbr\ttext" -> deleted_at_ms`
    pub deleted_custom_phrases: BTreeMap<String, i64>,
    pub user_freq: HashMap<String, u32>,
    pub user_bigrams: HashMap<String, u32>,
    pub user_evolution: UserEvolutionData,
    /// Watermark (epoch-ms) of last explicit "clear all learned data" action.
    pub cleared_at_ms: i64,
}

impl Default for E2eeSyncPayloadV1 {
    fn default() -> Self {
        Self {
            schema_version: 1,
            updated_at_ms: 0,
            userdb_updated_at_ms: 0,
            source_device_id: String::new(),
            platform: String::new(),
            has_settings: true,
            has_prefs: true,
            has_userdb: true,
            settings: XingYuSettings::default(),
            candidate_prefs: Vec::new(),
            custom_phrases: Vec::new(),
            deleted_custom_phrases: BTreeMap::new(),
            user_freq: HashMap::new(),
            user_bigrams: HashMap::new(),
            user_evolution: UserEvolutionData::new(),
            cleared_at_ms: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct E2eeSyncReport {
    pub ok: bool,
    pub transport: String,
    pub target: String,
    pub remote_found: bool,
    pub settings_updated: bool,
    pub prefs_merged: usize,
    pub phrases_total: usize,
    pub freq_entries: usize,
    pub bigram_entries: usize,
    pub conflicts_merged: usize,
    pub synced_at_ms: i64,
    pub message: String,
}

/// SEC02 + R2-02: Reset ALL device-local AI settings (including `timeout_ms`, `trigger_mode`, `model_label`),
/// sync credentials/passphrases, and host-specific app compatibility lists (`non_inline_apps`, `english_default_apps`)
/// so changing any local AI/sync option NEVER bumps syncable timestamp or leaks across devices!
pub fn scrub_settings_for_sync(settings: &XingYuSettings) -> XingYuSettings {
    let mut s = settings.clone();
    s.ai = crate::settings::AiSettings::default();
    s.voice = crate::settings::VoiceSettings::default();
    s.sync = crate::settings::SyncSettings::default();
    s.app_compat.non_inline_apps.clear();
    s.app_compat.english_default_apps.clear();
    s
}

/// R2-28: Normalized URL origin (`scheme://host:port`) for binding WebDAV credentials to a single host!
pub fn url_origin(raw_url: &str) -> String {
    let Ok(parsed) = reqwest::Url::parse(raw_url.trim()) else {
        return String::new();
    };
    let scheme = parsed.scheme().to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return String::new();
    }
    let Some(host) = parsed.host_str() else {
        return String::new();
    };
    let port = parsed
        .port_or_known_default()
        .unwrap_or(if scheme == "https" { 443 } else { 80 });
    format!("{scheme}://{}:{port}", host.to_ascii_lowercase())
}

/// R2-28 + R3-01: Bind WebDAV Basic Auth credentials strictly to `scheme://host:port` across every save path.
/// Clearing or invalidating the WebDAV URL IMMEDIATELY wipes stored credentials & origin binding so
/// A -> empty -> B can NEVER re-bind Site A's credentials onto Site B!
pub fn enforce_webdav_credential_origin(
    prev_sync: &crate::settings::SyncSettings,
    next_sync: &mut crate::settings::SyncSettings,
) {
    let prev_origin = if !prev_sync.e2ee_webdav_cred_origin.trim().is_empty() {
        prev_sync.e2ee_webdav_cred_origin.trim().to_ascii_lowercase()
    } else {
        url_origin(&prev_sync.e2ee_webdav_url)
    };
    let next_origin = url_origin(&next_sync.e2ee_webdav_url);

    // R3-01: Empty or unparseable WebDAV URL clears both credentials and bound origin!
    if next_origin.is_empty() {
        next_sync.e2ee_webdav_username.clear();
        next_sync.e2ee_webdav_password.clear();
        next_sync.e2ee_webdav_cred_origin.clear();
        return;
    }

    let origin_changed = next_origin != prev_origin;
    if origin_changed {
        // R2-28 + R7-08: Cross-origin change rebinds as a whole credential pair!
        // Only preserve credentials across an origin change when the user explicitly provided a NEW
        // non-empty password alongside a non-empty username; otherwise wipe BOTH username & password.
        let has_new_pair = !next_sync.e2ee_webdav_username.trim().is_empty()
            && !next_sync.e2ee_webdav_password.is_empty()
            && next_sync.e2ee_webdav_password != prev_sync.e2ee_webdav_password;
        if !has_new_pair {
            next_sync.e2ee_webdav_username.clear();
            next_sync.e2ee_webdav_password.clear();
        }
    }
    // R7-08 + R8-07: Do NOT silently wipe password when username is empty — callers validate via
    // `validate_webdav_credential_pair` and reject incomplete credentials loudly instead of downgrading to anonymous!
    if !next_sync.e2ee_webdav_username.trim().is_empty() || !next_sync.e2ee_webdav_password.is_empty()
    {
        next_sync.e2ee_webdav_cred_origin = next_origin;
    } else {
        next_sync.e2ee_webdav_cred_origin.clear();
    }
}

/// R8-07: Strictly reject incomplete WebDAV credentials (non-empty password with empty username)
/// BEFORE persisting or sending requests so a partial credential edit NEVER silently downgrades to anonymous!
pub fn validate_webdav_credential_pair(sync: &crate::settings::SyncSettings) -> Result<(), String> {
    if sync.e2ee_webdav_username.trim().is_empty() && !sync.e2ee_webdav_password.is_empty() {
        return Err("已填写 WebDAV 密码但用户名为空，请补充用户名或清空密码后再保存".into());
    }
    Ok(())
}

/// R26-30: Single authoritative canonical JSON byte projection shared by Rust E2EE merge AND
/// Apple Swift iCloud KVS equal-timestamp tie-breaking (exact Rust struct declaration field order!).
pub fn canonical_syncable_settings_json_bytes(s: &XingYuSettings) -> Result<Vec<u8>, String> {
    let mut clean = scrub_settings_for_sync(s);
    clean.dict.custom_phrases.clear();
    serde_json::to_vec(&clean).map_err(|e| format!("序列化规范同步设置失败: {e}"))
}

/// SYNC02: Returns true iff the syncable portion of `a` and `b` is identical (ignoring device-local
/// AI/sync/app-compat fields, `updated_at_ms`, and `custom_phrases` which track per-entry timestamps).
pub fn syncable_settings_equal(a: &XingYuSettings, b: &XingYuSettings) -> bool {
    let mut sa = scrub_settings_for_sync(a);
    let mut sb = scrub_settings_for_sync(b);
    sa.updated_at_ms = 0;
    sb.updated_at_ms = 0;
    sa.dict.custom_phrases.clear();
    sb.dict.custom_phrases.clear();
    serde_json::to_vec(&sa).ok() == serde_json::to_vec(&sb).ok()
}

/// SEC01: Character-count (Unicode scalar value) passphrase validation matching user-facing hints.
#[inline]
pub fn is_valid_e2ee_passphrase(passphrase: &str) -> bool {
    passphrase.trim().chars().count() >= 4
}

fn derive_key(passphrase: &str, salt: &[u8; 16]) -> Result<Zeroizing<[u8; 32]>, String> {
    if !is_valid_e2ee_passphrase(passphrase) {
        return Err("同步加密口令长度至少需要 4 个字符".into());
    }
    let params = Params::new(ARGON2_MEM_KIB, ARGON2_TIME, ARGON2_PARALLELISM, Some(32))
        .map_err(|e| format!("Argon2id 参数初始化失败: {e}"))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = Zeroizing::new([0u8; 32]);
    argon2
        .hash_password_into(passphrase.as_bytes(), salt, key.as_mut())
        .map_err(|e| format!("Argon2id 密钥派生失败: {e}"))?;
    Ok(key)
}

/// D01: Derive the LAN challenge-response HMAC-SHA256 key via full Argon2id (19 MiB) with a
/// domain-separated 16-byte salt so a passive LAN sniffer CANNOT fast-crack the passphrase!
pub fn derive_lan_auth_key(passphrase: &str) -> Result<Zeroizing<[u8; 32]>, String> {
    derive_key(passphrase, &LAN_AUTH_ARGON2_SALT)
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn hex_decode(hex: &str) -> Option<Vec<u8>> {
    let b = hex.as_bytes();
    if b.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(b.len() / 2);
    for pair in b.chunks_exact(2) {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
    }
    Some(out)
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex_encode(digest::digest(&digest::SHA256, data).as_ref())
}

fn blob_etag(data: &[u8]) -> String {
    let d = digest::digest(&digest::SHA256, data);
    format!("\"{}\"", hex_encode(&d.as_ref()[..16]))
}

fn compute_lan_request_hmac(
    auth_key: &[u8; 32],
    method: &str,
    path: &str,
    nonce: &str,
    content_len: usize,
    body_sha256_hex: &str,
) -> String {
    let k = hmac::Key::new(hmac::HMAC_SHA256, auth_key);
    let msg = format!("{method}\n{path}\n{nonce}\n{content_len}\n{body_sha256_hex}");
    hex_encode(hmac::sign(&k, msg.as_bytes()).as_ref())
}

fn verify_lan_request_hmac(
    auth_key: &[u8; 32],
    method: &str,
    path: &str,
    nonce: &str,
    content_len: usize,
    body_sha256_hex: &str,
    provided_hex: &str,
) -> bool {
    let Some(sig_bytes) = hex_decode(provided_hex.trim()) else {
        return false;
    };
    let k = hmac::Key::new(hmac::HMAC_SHA256, auth_key);
    let msg = format!("{method}\n{path}\n{nonce}\n{content_len}\n{body_sha256_hex}");
    hmac::verify(&k, msg.as_bytes(), &sig_bytes).is_ok()
}

/// Encrypt an `E2eeSyncPayloadV1` into a self-contained authenticated `XYE2` binary blob.
/// PERF01 + PERF02 + R2-20: Enforces custom-phrase <= 2000 limit AND entry/512 KiB per-table bounds before encrypting!
/// R20-12 + R20-13: Single canonical validator enforcing `0..=MAX_VALID_EPOCH_MS` across EVERY
/// conflict-resolution timestamp in `E2eeSyncPayloadV1` (shared by BOTH `seal_payload` and `open_payload`!).
pub fn validate_e2ee_payload_timestamps(payload: &E2eeSyncPayloadV1) -> Result<(), String> {
    // R33-06: Enforce schema_version == 1 uniformly across seal_payload, open_payload, AND stage commit!
    if payload.schema_version != 1 {
        return Err(format!("不支持的同步数据结构版本 v{}", payload.schema_version));
    }
    // R34-04 + R35-06: Enforce category presence-flag vs content consistency UNIFORMLY across
    // `seal_payload`, `open_payload`, AND `commit_e2ee_stage_in_lock`!
    if !payload.has_userdb
        && (payload.cleared_at_ms > 0
            || payload.user_evolution.cleared_at_ms > 0
            || !payload.user_freq.is_empty()
            || !payload.user_bigrams.is_empty()
            || !payload.user_evolution.is_empty())
    {
        return Err("E2EE 词库载荷标记与内容矛盾，已拒绝同步".into());
    }
    if !payload.has_prefs {
        // R36-05: Reject real nested `settings.dict.custom_phrases` when `has_prefs == false`,
        // while staying backward-compatible with untouched `DictSettings::default().custom_phrases` placeholders!
        let has_non_default_nested_phrases = !payload.settings.dict.custom_phrases.is_empty()
            && payload.settings.dict.custom_phrases
                != crate::settings::DictSettings::default().custom_phrases;
        if !payload.candidate_prefs.is_empty()
            || !payload.custom_phrases.is_empty()
            || !payload.deleted_custom_phrases.is_empty()
            || has_non_default_nested_phrases
        {
            return Err("E2EE 偏好与短语载荷标记与内容矛盾，已拒绝同步".into());
        }
    }
    let valid_ts = |ts: i64| (0..=crate::evolution::MAX_VALID_EPOCH_MS).contains(&ts);
    if !valid_ts(payload.updated_at_ms)
        || !valid_ts(payload.userdb_updated_at_ms)
        || !valid_ts(payload.cleared_at_ms)
        || !valid_ts(payload.settings.updated_at_ms)
        || payload
            .deleted_custom_phrases
            .iter()
            .any(|(k, &ts)| !is_valid_deleted_phrase_tombstone_key(k) || !valid_ts(ts))
        || payload
            .candidate_prefs
            .iter()
            .any(|r| !valid_ts(r.updated_at_ms))
    {
        return Err("E2EE 同步数据包含超出合法范围的时间戳或无效短语墓碑键".into());
    }
    for p in payload
        .settings
        .dict
        .custom_phrases
        .iter()
        .chain(payload.custom_phrases.iter())
    {
        crate::settings::validate_custom_phrase_entry(p)
            .map_err(|e| format!("E2EE 自定义短语无效: {e}"))?;
    }
    payload
        .user_evolution
        .validate_timestamps()
        .map_err(|e| format!("E2EE 自进化数据时间戳超出合法范围: {e}"))?;
    Ok(())
}

/// R22-07: Cooperative async + synchronous cancellation token shared across `xingyu_e2ee_sync_abort`
/// and Phase 2 transports (Folder/WebDAV/LAN) so aborting during GET or auth checks immediately cancels
/// in-flight HTTP futures and serializes against Folder atomic write start!
pub struct E2eeCancelToken {
    cancelled: std::sync::atomic::AtomicBool,
    write_gate: std::sync::Mutex<()>,
    notify: tokio::sync::Notify,
}

impl Default for E2eeCancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl E2eeCancelToken {
    pub fn new() -> Self {
        Self {
            cancelled: std::sync::atomic::AtomicBool::new(false),
            write_gate: std::sync::Mutex::new(()),
            notify: tokio::sync::Notify::new(),
        }
    }

    pub fn cancel(&self) {
        let _g = self.write_gate.lock().unwrap_or_else(|e| e.into_inner());
        self.cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
        drop(_g);
        self.notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn run_if_not_cancelled<T, F>(&self, f: F) -> Result<T, String>
    where
        F: FnOnce() -> Result<T, String>,
    {
        let _g = self.write_gate.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_cancelled() {
            return Err("同步会话已被取消".into());
        }
        f()
    }

    pub async fn cancelled(&self) {
        let notified = self.notify.notified();
        if self.is_cancelled() {
            return;
        }
        notified.await;
    }
}

async fn run_cancellable<T, F>(cancel: Option<&E2eeCancelToken>, fut: F) -> Result<T, String>
where
    F: std::future::Future<Output = T>,
{
    match cancel {
        None => Ok(fut.await),
        Some(tok) => {
            if tok.is_cancelled() {
                return Err("同步会话已被取消".into());
            }
            tokio::select! {
                biased;
                _ = tok.cancelled() => Err("同步会话已被取消".into()),
                res = fut => Ok(res),
            }
        }
    }
}

pub fn seal_payload(payload: &E2eeSyncPayloadV1, passphrase: &str) -> Result<Vec<u8>, String> {
    // R20-12 + R22-16: Validate ALL timestamps AND settings invariants BEFORE sealing!
    validate_e2ee_payload_timestamps(payload)?;
    if payload.has_settings {
        crate::settings::validate_settings_invariants(&payload.settings)?;
    }
    let mut bounded = payload.clone();
    if bounded.has_prefs && bounded.custom_phrases.len() > MAX_CUSTOM_PHRASES_LIMIT {
        return Err(format!(
            "待同步的自定义短语总数（{} 条）超过 {} 条上限，已中止加密上传以防超限",
            bounded.custom_phrases.len(),
            MAX_CUSTOM_PHRASES_LIMIT
        ));
    }
    if bounded.has_userdb {
        // R10-09 + R17-08 + R18-09: Run unified fixed-point 3-table reconciliation & joint 512 KiB bounding!
        bounded.user_evolution.cleared_at_ms = bounded
            .cleared_at_ms
            .max(bounded.user_evolution.cleared_at_ms);
        let (bf, bb, be, _, _, _) =
            crate::builtin_engine::BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                vec![(
                    std::mem::take(&mut bounded.user_freq),
                    std::mem::take(&mut bounded.user_bigrams),
                    std::mem::take(&mut bounded.user_evolution),
                )],
                None,
            )
            .map_err(|e| format!("裁剪待加密词库数据失败: {e}"))?;
        bounded.user_freq = bf;
        bounded.user_bigrams = bb;
        bounded.user_evolution = be;
        bounded.cleared_at_ms = bounded.user_evolution.cleared_at_ms;
    }
    let plaintext = serde_json::to_vec(&bounded)
        .map_err(|e| format!("序列化 E2EE 同步数据失败: {e}"))?;
    seal_plaintext_bytes(plaintext, passphrase)
}

fn seal_plaintext_bytes(plaintext: Vec<u8>, passphrase: &str) -> Result<Vec<u8>, String> {
    if plaintext.len() > MAX_E2EE_BLOB_BYTES - 128 {
        return Err("同步数据体积超过 16 MB 上限".into());
    }

    let rng = SystemRandom::new();
    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; 12];
    rng.fill(&mut salt)
        .map_err(|_| "系统随机源生成 salt 失败".to_string())?;
    rng.fill(&mut nonce_bytes)
        .map_err(|_| "系统随机源生成 nonce 失败".to_string())?;

    let key_bytes = derive_key(passphrase, &salt)?;
    let unbound = UnboundKey::new(&AES_256_GCM, key_bytes.as_ref())
        .map_err(|_| "初始化 AES-256-GCM 密钥失败".to_string())?;
    let key = LessSafeKey::new(unbound);

    let mut header = [0u8; E2EE_HEADER_LEN];
    header[0..4].copy_from_slice(E2EE_MAGIC);
    header[4] = E2EE_VERSION;
    header[5] = E2EE_CIPHER_AES256GCM;
    header[6] = E2EE_KDF_ARGON2ID;
    header[7] = 0;
    header[8..24].copy_from_slice(&salt);
    header[24..36].copy_from_slice(&nonce_bytes);

    let mut in_out = plaintext;
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    key.seal_in_place_append_tag(nonce, Aad::from(&header), &mut in_out)
        .map_err(|_| "AES-256-GCM 加密失败".to_string())?;

    let mut out = Vec::with_capacity(E2EE_HEADER_LEN + in_out.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&in_out);
    Ok(out)
}

#[cfg(test)]
pub fn seal_raw_plaintext_for_test(plaintext: &[u8], passphrase: &str) -> Result<Vec<u8>, String> {
    seal_plaintext_bytes(plaintext.to_vec(), passphrase)
}

/// Authenticate & decrypt an `XYE2` binary blob back into `E2eeSyncPayloadV1`.
pub fn open_payload(blob: &[u8], passphrase: &str) -> Result<E2eeSyncPayloadV1, String> {
    if blob.len() < E2EE_HEADER_LEN + aead::AES_256_GCM.tag_len() {
        return Err("同步文件过短或格式损坏".into());
    }
    if blob.len() > MAX_E2EE_BLOB_BYTES {
        return Err("同步文件超过 16 MB 上限".into());
    }
    if &blob[0..4] != E2EE_MAGIC {
        return Err("不是有效的星语 E2EE 同步文件（魔数不匹配）".into());
    }
    if blob[4] != E2EE_VERSION {
        return Err(format!("不支持的 E2EE 同步文件版本 v{}", blob[4]));
    }
    if blob[5] != E2EE_CIPHER_AES256GCM || blob[6] != E2EE_KDF_ARGON2ID {
        return Err("不支持的 E2EE 加密或密钥派生套件".into());
    }

    let mut salt = [0u8; 16];
    salt.copy_from_slice(&blob[8..24]);
    let mut nonce_bytes = [0u8; 12];
    nonce_bytes.copy_from_slice(&blob[24..36]);

    let key_bytes = derive_key(passphrase, &salt)?;
    let unbound = UnboundKey::new(&AES_256_GCM, key_bytes.as_ref())
        .map_err(|_| "初始化 AES-256-GCM 密钥失败".to_string())?;
    let key = LessSafeKey::new(unbound);

    let mut buf = blob[E2EE_HEADER_LEN..].to_vec();
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let plaintext = key
        .open_in_place(nonce, Aad::from(&blob[0..E2EE_HEADER_LEN]), &mut buf)
        .map_err(|_| "解密失败：加密口令不正确或同步文件已被篡改".to_string())?;

    // R19-17 + R19-18: Validate UTF-8, object root, ZERO duplicate keys at any depth, object shape for
    // `user_evolution`, and strict `0..=MAX_VALID_EPOCH_MS` range on ALL timestamp fields!
    let raw_str = std::str::from_utf8(plaintext)
        .map_err(|e| format!("解密后数据不是有效的 UTF-8 JSON: {e}"))?;
    crate::evolution::validate_json_root_object_no_dup_keys(raw_str)
        .map_err(|e| format!("解密后数据包含非法结构或重复键: {e}"))?;
    let val: serde_json::Value = serde_json::from_str(raw_str)
        .map_err(|e| format!("解密后数据 JSON 校验失败: {e}"))?;
    validate_e2ee_payload_json_value_shape(&val, "解密后数据")?;
    let payload: E2eeSyncPayloadV1 = serde_json::from_str(raw_str)
        .map_err(|e| format!("解密后数据解析失败: {e}"))?;
    if payload.schema_version != 1 {
        return Err(format!("不支持的同步数据结构版本 v{}", payload.schema_version));
    }
    if payload.has_settings {
        crate::settings::validate_settings_invariants(&payload.settings)
            .map_err(|e| format!("解密后数据的 settings 参数非法: {e}"))?;
    }
    // R20-12 + R20-13: Validate EVERY conflict-resolution timestamp recursively (settings, phrases, tombstones, prefs, userdb)!
    validate_e2ee_payload_timestamps(&payload)?;
    Ok(payload)
}

/// R22-16 + R23-14 + R34-05: Shared strict JSON shape validator for `E2eeSyncPayloadV1` used by BOTH
/// `open_payload` and IPC stage file commit (`apply_e2ee_full_commit_stage_file_with_tx`) so malformed
/// shapes (e.g. `user_evolution: []`, non-object `settings`, invalid `custom_phrases[]`) are always rejected!
pub fn validate_e2ee_payload_json_value_shape(
    val: &serde_json::Value,
    label: &str,
) -> Result<(), String> {
    let Some(obj) = val.as_object() else {
        return Err(format!("{label}必须是 JSON 对象"));
    };
    if let Some(evo_val) = obj.get("user_evolution") {
        if !evo_val.is_object() {
            return Err(format!("{label}的 user_evolution 字段必须是 JSON 对象"));
        }
    }
    if let Some(settings_val) = obj.get("settings") {
        crate::settings::validate_settings_json_value_shape(settings_val)
            .map_err(|e| format!("{label}的 settings 结构非法: {e}"))?;
    }
    if let Some(phrases_val) = obj.get("custom_phrases") {
        let Some(arr) = phrases_val.as_array() else {
            return Err(format!("{label}的 custom_phrases 字段必须是 JSON 数组"));
        };
        for item in arr {
            let Some(pobj) = item.as_object() else {
                return Err(format!("{label}的 custom_phrases 元素必须是 JSON 对象"));
            };
            crate::settings::validate_custom_phrase_json_obj(pobj, "E2EE custom_phrases[]")
                .map_err(|e| format!("{label}的 custom_phrases 结构非法: {e}"))?;
        }
    }
    Ok(())
}

/// R22-21: Unambiguous injective tombstone key matching Swift `CanonicalPhrase.tombstoneKey()` —
/// preserves legacy `abbr\ttext` format for plain phrases while length-prefixing any phrase containing
/// `\t` or leading `\0` so `(a\tb, c)` and `(a, b\tc)` NEVER collide!
#[inline]
pub fn phrase_tombstone_key(p: &CustomPhraseEntry) -> String {
    let a = p.abbr.trim();
    let t = p.text.trim();
    if a.contains('\t') || a.starts_with('\0') || t.contains('\t') {
        format!("\0{}:{a}\t{t}", a.len())
    } else {
        format!("{a}\t{t}")
    }
}

/// R23-15: Return the pre-R22 legacy `abbr\ttext` tombstone key whenever `phrase_tombstone_key(p)`
/// uses the length-prefixed format so upgraded devices still honor existing legacy tab/NUL tombstones!
#[inline]
pub fn legacy_phrase_tombstone_key(p: &CustomPhraseEntry) -> Option<String> {
    let a = p.abbr.trim();
    let t = p.text.trim();
    if a.contains('\t') || a.starts_with('\0') || t.contains('\t') {
        Some(format!("{a}\t{t}"))
    } else {
        None
    }
}

/// R23-15: Look up the effective tombstone timestamp for phrase `p`, honoring BOTH the canonical
/// injective key AND any pre-R22 legacy `abbr\ttext` tombstone!
#[inline]
pub fn lookup_phrase_tombstone_ts(
    del_map: &BTreeMap<String, i64>,
    p: &CustomPhraseEntry,
) -> Option<i64> {
    let canon = del_map.get(&phrase_tombstone_key(p)).copied();
    let legacy = legacy_phrase_tombstone_key(p).and_then(|lk| del_map.get(&lk).copied());
    match (canon, legacy) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// R24-16: True ONLY for plain `abbr\ttext` keys that do NOT start with `\0` and contain exactly ONE `\t`.
/// Such a key can NEVER collide with any other phrase's canonical or legacy tombstone key; keys with
/// leading `\0` or `>= 2` tabs may be shared between a canonical key and a legacy key, so they are
/// retained immutably in `deleted_custom_phrases` while surviving phrases beat them via `updated_at_ms > del_ts`.
#[inline]
pub fn is_unambiguous_tombstone_key(key: &str) -> bool {
    let b = key.as_bytes();
    !b.starts_with(b"\0") && b.iter().filter(|&&c| c == b'\t').count() == 1
}

/// R23-15 + R24-16: Remove `p`'s tombstone ONLY when the tombstone key is mathematically unambiguous
/// (`!starts_with('\0') && tab_count == 1`). Any potentially shared tab/NUL tombstone key is preserved
/// immutably so colliding phrases with `updated_at_ms <= del_ts` can never resurrect!
pub fn lift_phrase_tombstone(
    del_map: &mut BTreeMap<String, i64>,
    p: &CustomPhraseEntry,
) -> bool {
    let canon = phrase_tombstone_key(p);
    if is_unambiguous_tombstone_key(&canon) {
        del_map.remove(&canon).is_some()
    } else {
        false
    }
}

/// R24-19 + R24-20: Unified strict legacy-sync custom-phrase merger shared by `XingYuCore::sync_now`
/// and `xingyu-ffi` legacy `sync_now` — validates every remote phrase (`abbr`/`text`/timestamp),
/// reads & honors `deleted_custom_phrases.json` (canonical + legacy tab keys), deduplicates via
/// `phrase_tombstone_key`, and enforces `MAX_CUSTOM_PHRASES_LIMIT` (2000) before committing!
pub fn merge_legacy_sync_remote_phrases(
    disk_phrases: &mut Vec<CustomPhraseEntry>,
    preflight_phrases: &[CustomPhraseEntry],
    remote_phrases: &[CustomPhraseEntry],
    deleted_phrases_path: &Path,
) -> Result<bool, String> {
    let del_map: BTreeMap<String, i64> = match std::fs::read_to_string(deleted_phrases_path) {
        Ok(raw) => parse_deleted_custom_phrases_strict(&raw)
            .map_err(|e| format!("解析最新短语删除记录失败: {e}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
        Err(e) => return Err(format!("读取最新短语删除记录失败: {e}")),
    };
    let preflight_keys: std::collections::HashSet<String> = preflight_phrases
        .iter()
        .map(phrase_tombstone_key)
        .collect();
    let mut disk_keys: std::collections::HashSet<String> =
        disk_phrases.iter().map(phrase_tombstone_key).collect();
    let mut changed = false;
    for rp in remote_phrases {
        crate::settings::validate_custom_phrase_entry(rp)
            .map_err(|e| format!("云端自定义短语格式无效: {e}"))?;
        let rk = phrase_tombstone_key(rp);
        if preflight_keys.contains(&rk) {
            continue;
        }
        if lookup_phrase_tombstone_ts(&del_map, rp).is_some_and(|dts| rp.updated_at_ms <= dts) {
            continue;
        }
        if disk_keys.insert(rk) {
            disk_phrases.push(rp.clone());
            changed = true;
        }
    }
    if disk_phrases.len() > MAX_CUSTOM_PHRASES_LIMIT {
        return Err(format!(
            "合并后的自定义短语总数（{} 条）超过 {} 条上限，已中止同步",
            disk_phrases.len(),
            MAX_CUSTOM_PHRASES_LIMIT
        ));
    }
    Ok(changed)
}

/// R21-08 + R23-14: Strict `custom_phrases.json` parser — rejects duplicate keys at any nesting level,
/// rejects non-array root, tuple-array element smuggling (`[[]]`), missing/blank `abbr`/`text`, and
/// validates every `updated_at_ms` lies in `0..=MAX_VALID_EPOCH_MS`.
/// R30-03: Single deterministic total-order LWW rank for duplicate custom phrase keys shared across
/// local transactional save, FFI baseline tracking, and E2EE `merge_payloads`!
#[inline]
pub fn phrase_lww_rank(p: &CustomPhraseEntry) -> (i64, bool, u8, &str, &str) {
    (
        p.updated_at_ms,
        p.enabled,
        p.rank,
        p.abbr.as_str(),
        p.text.as_str(),
    )
}

/// R29-02 + R30-03: Canonical deduplication of custom phrases by `phrase_tombstone_key` using
/// strict total order `phrase_lww_rank` (order-independent across `[true, false]` vs `[false, true]`).
pub fn dedup_phrases_canonical(list: &[CustomPhraseEntry]) -> Vec<CustomPhraseEntry> {
    let mut by_key: HashMap<String, usize> = HashMap::with_capacity(list.len());
    let mut out: Vec<CustomPhraseEntry> = Vec::with_capacity(list.len());
    for item in list {
        let k = phrase_tombstone_key(item);
        if let Some(&idx) = by_key.get(&k) {
            if phrase_lww_rank(item) > phrase_lww_rank(&out[idx]) {
                out[idx] = item.clone();
            }
        } else {
            by_key.insert(k, out.len());
            out.push(item.clone());
        }
    }
    out
}

pub fn parse_custom_phrases_strict(raw: &str) -> Result<Vec<CustomPhraseEntry>, String> {
    crate::evolution::validate_json_no_dup_keys(raw)
        .map_err(|e| format!("custom_phrases.json 格式非法或存在重复键: {e}"))?;
    let val: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("解析 custom_phrases.json 失败: {e}"))?;
    let Some(arr) = val.as_array() else {
        return Err("custom_phrases.json 根节点必须是 JSON 数组".into());
    };
    for item in arr {
        let Some(obj) = item.as_object() else {
            return Err("custom_phrases.json 的每个元素必须是 JSON 对象".into());
        };
        crate::settings::validate_custom_phrase_json_obj(obj, "custom_phrases.json[]")?;
    }
    let list: Vec<CustomPhraseEntry> =
        serde_json::from_str(raw).map_err(|e| format!("解析 custom_phrases.json 失败: {e}"))?;
    for p in &list {
        crate::settings::validate_custom_phrase_entry(p)?;
    }
    Ok(list)
}

/// R21-08 + R25-14: Strict `deleted_custom_phrases.json` parser — requires JSON object root with ZERO
/// duplicate keys, valid tab-delimited non-empty tombstone keys (matching Swift), and `0..=MAX_VALID_EPOCH_MS`.
pub fn parse_deleted_custom_phrases_strict(raw: &str) -> Result<BTreeMap<String, i64>, String> {
    crate::evolution::validate_json_root_object_no_dup_keys(raw)
        .map_err(|e| format!("deleted_custom_phrases.json 格式非法或存在重复键: {e}"))?;
    let map: BTreeMap<String, i64> = serde_json::from_str(raw)
        .map_err(|e| format!("解析 deleted_custom_phrases.json 失败: {e}"))?;
    if map.iter().any(|(k, &ts)| {
        !is_valid_deleted_phrase_tombstone_key(k)
            || !(0..=crate::evolution::MAX_VALID_EPOCH_MS).contains(&ts)
    }) {
        return Err("deleted_custom_phrases.json 包含无效墓碑键或超出合法范围的时间戳".into());
    }
    Ok(map)
}

/// R2-02 + R3-01 + SYNC10 + SYNC11 + SYNC13: Shared custom-phrase timestamp stamping and deletion-tombstone
/// reconciler.
/// - SYNC13: Fails closed on corrupt `custom_phrases.json` or `deleted_custom_phrases.json` (never silently treats
///   parse errors as empty!).
/// - SYNC10: Compares full business fields `(rank, enabled)` and bumps `updated_at_ms = max(now, prev + 1)` on edits.
/// - SYNC11: Compares `prev_mem_phrases` vs `next_phrases` so a stale process saving unrelated settings NEVER
///   resurrects phrases deleted on disk and NEVER clobbers concurrently added disk phrases!
pub fn reconcile_custom_phrases_with_tombstones(
    data_dir: &Path,
    pdir: &Path,
    is_signed_in: bool,
    prev_mem_phrases: &[CustomPhraseEntry],
    next_phrases: &[CustomPhraseEntry],
) -> std::io::Result<(Vec<CustomPhraseEntry>, BTreeMap<String, i64>, bool)> {
    let phrases_path = pdir.join("custom_phrases.json");
    let del_path = pdir.join("deleted_custom_phrases.json");

    let (disk_phrases, had_disk_phrases_file): (Vec<CustomPhraseEntry>, bool) =
        match std::fs::read_to_string(&phrases_path) {
            Ok(raw) => {
                let parsed = parse_custom_phrases_strict(&raw).map_err(|e| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("custom_phrases.json 格式损坏: {e}"),
                    )
                })?;
                (parsed, true)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let fallback = if is_signed_in || pdir != data_dir {
                    prev_mem_phrases.to_vec()
                } else {
                    std::fs::read_to_string(data_dir.join("settings.json"))
                        .ok()
                        .and_then(|raw| {
                            crate::settings::parse_settings_json_strict_preserve_consent(&raw).ok()
                        })
                        .map(|s| s.dict.custom_phrases)
                        .filter(|v| !v.is_empty())
                        .unwrap_or_else(|| {
                            if prev_mem_phrases != next_phrases {
                                prev_mem_phrases.to_vec()
                            } else {
                                crate::settings::DictSettings::default().custom_phrases
                            }
                        })
                };
                (fallback, false)
            }
            Err(e) => return Err(e),
        };

    let mut del_map: BTreeMap<String, i64> = match std::fs::read_to_string(&del_path) {
        Ok(raw) => parse_deleted_custom_phrases_strict(&raw).map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("deleted_custom_phrases.json 格式损坏: {e}"),
            )
        })?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
        Err(e) => return Err(e),
    };

    // R29-02: Validate EVERY submitted phrase entry before deduplicating so malformed duplicates cannot hide.
    for p in next_phrases {
        crate::settings::validate_custom_phrase_entry(p)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    }
    // R29-02 + R30-03: Canonical-deduplicate `prev_mem_phrases`, `disk_phrases`, and `next_phrases` by
    // `phrase_tombstone_key` using shared total order `phrase_lww_rank` BEFORE 3-way merge!
    let prev_mem_dedup = dedup_phrases_canonical(prev_mem_phrases);
    let disk_dedup = dedup_phrases_canonical(&disk_phrases);
    let next_dedup = dedup_phrases_canonical(next_phrases);

    let prev_mem_map: HashMap<String, &CustomPhraseEntry> = prev_mem_dedup
        .iter()
        .map(|p| (phrase_tombstone_key(p), p))
        .collect();
    let disk_map: HashMap<String, &CustomPhraseEntry> = disk_dedup
        .iter()
        .map(|p| (phrase_tombstone_key(p), p))
        .collect();
    let default_phrases_by_key: HashMap<String, CustomPhraseEntry> =
        crate::settings::DictSettings::default()
            .custom_phrases
            .into_iter()
            .map(|p| (phrase_tombstone_key(&p), p))
            .collect();

    // R2-17 + R2-18 + R2-19 + R29-02: True per-key 3-way merge of deduplicated `(prev_mem, next_caller, disk_phrases, del_map)`:
    let mut del_changed = false;
    let mut stamped: Vec<CustomPhraseEntry> = Vec::with_capacity(next_dedup.len().max(disk_dedup.len()));
    let mut next_keys: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut tombstone_obeyed_keys: std::collections::HashSet<String> = std::collections::HashSet::new();

    for orig_p in &next_dedup {
        crate::settings::validate_custom_phrase_entry(orig_p)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
        let mut p = orig_p.clone();
        let k = phrase_tombstone_key(&p);
        let prev_mem = prev_mem_map.get(&k).copied();
        let prev_disk = disk_map.get(&k).copied();

        let caller_changed_vs_mem = match prev_mem {
            None => true,
            Some(pm) => pm.rank != p.rank || pm.enabled != p.enabled,
        };

        // R24-17: Resolve unchanged entries from latest disk state FIRST before comparing against
        // (possibly retained ambiguous) tombstones so stale processes NEVER clobber concurrent disk edits!
        let eff_del = lookup_phrase_tombstone_ts(&del_map, &p);
        if !caller_changed_vs_mem {
            if let Some(dp) = prev_disk {
                p = dp.clone();
            }
            if let Some(del_ts) = eff_del {
                if p.updated_at_ms <= del_ts {
                    // R3-17 + R23-15: Unchanged in caller's stale view -> obey existing disk tombstone WITHOUT advancing del_ts!
                    tombstone_obeyed_keys.insert(k);
                    continue;
                }
                if lift_phrase_tombstone(&mut del_map, &p) {
                    del_changed = true;
                }
            }
            // R25-13: Never stamp `now_ms` onto an untouched legacy phrase (`updated_at_ms == 0`)
            // when saving an unrelated setting, so another device's deletion tombstone still wins!
        } else {
            // Caller explicitly added or modified `rank`/`enabled`!
            let mut base_ts = prev_disk
                .map(|d| d.updated_at_ms)
                .unwrap_or(0)
                .max(prev_mem.map(|m| m.updated_at_ms).unwrap_or(0));
            if let Some(del_ts) = eff_del {
                base_ts = base_ts.max(del_ts);
                if lift_phrase_tombstone(&mut del_map, &p) {
                    del_changed = true;
                }
            }
            // R30-04: Only skip stamping an untouched built-in default on a local profile's very first
            // save when ALL business fields (`abbr`, `text`, `rank`, `enabled`) match the default verbatim!
            let is_unchanged_default_on_first_save = !is_signed_in
                && !had_disk_phrases_file
                && prev_mem.is_none()
                && eff_del.is_none()
                && p.updated_at_ms == 0
                && default_phrases_by_key.get(&k).is_some_and(|def| {
                    def.abbr == p.abbr
                        && def.text == p.text
                        && def.rank == p.rank
                        && def.enabled == p.enabled
                });
            if !is_unchanged_default_on_first_save {
                let min_next = crate::evolution::next_monotonic_epoch_ms_after(&[base_ts])
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
                p.updated_at_ms = min_next.max(p.updated_at_ms);
            }
        }

        next_keys.insert(k);
        stamped.push(p);
    }

    // R2-19 + R23-15 + R29-02: Always preserve concurrently added disk phrases that were NOT in caller's `prev_mem` baseline
    // and NOT killed by a canonical or legacy disk tombstone!
    if had_disk_phrases_file {
        for dp in &disk_dedup {
            let dk = phrase_tombstone_key(dp);
            let dead_by_tombstone =
                lookup_phrase_tombstone_ts(&del_map, dp).is_some_and(|dts| dp.updated_at_ms <= dts);
            if !next_keys.contains(&dk) && !prev_mem_map.contains_key(&dk) && !dead_by_tombstone {
                next_keys.insert(dk);
                stamped.push(dp.clone());
            }
        }
    }

    // Emit deletion tombstones ONLY for phrases explicitly removed from caller's baseline:
    // - When `custom_phrases.json` exists: phrases in `prev_mem_dedup` absent from `next_keys`
    // - Before first `custom_phrases.json`: phrases in initial `disk_dedup` (settings/defaults) absent from `next_keys`
    let deletion_baseline: &[CustomPhraseEntry] = if had_disk_phrases_file {
        &prev_mem_dedup
    } else if !prev_mem_dedup.is_empty() {
        &prev_mem_dedup
    } else {
        &disk_dedup
    };
    for old_p in deletion_baseline {
        let old_k = phrase_tombstone_key(old_p);
        // R3-17: Only emit a fresh deletion timestamp if the caller actively removed `old_k`
        // (NEVER bump an existing disk tombstone when a stale caller simply obeyed it!).
        if !next_keys.contains(&old_k) && !tombstone_obeyed_keys.contains(&old_k) {
            let disk_ts = disk_map.get(&old_k).map(|d| d.updated_at_ms).unwrap_or(0);
            let prev_del = del_map.get(&old_k).copied().unwrap_or(0);
            let next_del =
                crate::evolution::next_monotonic_epoch_ms_after(&[old_p.updated_at_ms, disk_ts])
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?
                    .max(prev_del);
            if next_del > prev_del {
                del_map.insert(old_k, next_del);
                del_changed = true;
            }
        }
    }

    // R3-18: Enforce the 2000-phrase ceiling BEFORE any disk write after 3-way merge!
    if stamped.len() > MAX_CUSTOM_PHRASES_LIMIT {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "合并后自定义短语数量 ({}) 超过上限 ({MAX_CUSTOM_PHRASES_LIMIT})，请精简后再保存",
                stamped.len()
            ),
        ));
    }

    // R4-17: Never silently drop phrase deletion tombstones; enforce only a hard byte budget (512 KiB).
    if del_changed {
        let del_size = serde_json::to_vec(&del_map)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?
            .len();
        if del_size > 512 * 1024 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "已删除短语墓碑体积超过 512 KiB 上限，已拒绝写入以防丢弃历史删除记录",
            ));
        }
    }
    Ok((stamped, del_map, del_changed))
}

/// R31-11 + R31-12: Pre-validated, pre-serialized settings transaction payload so callers can run
/// ALL phrase timestamp/capacity/settings-invariant checks BEFORE advancing `.e2ee_auth_rev`, then
/// commit atomically via durable `.xy_e2ee_tx.journal` with strict rollback error propagation!
pub struct PreparedSettingsTx {
    pdir: PathBuf,
    phrases_path: PathBuf,
    del_path: PathBuf,
    settings_path: PathBuf,
    stamped_phrases: Vec<CustomPhraseEntry>,
    phrases_bytes: Vec<u8>,
    del_bytes: Option<Vec<u8>>,
    settings_bytes: Vec<u8>,
}

pub fn prepare_settings_transactional(
    data_dir: &Path,
    pdir: &Path,
    is_signed_in: bool,
    prev_mem_phrases: &[CustomPhraseEntry],
    next_settings: &XingYuSettings,
) -> std::io::Result<PreparedSettingsTx> {
    crate::settings::validate_settings_invariants(next_settings)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    let (stamped_phrases, del_map, del_changed) = reconcile_custom_phrases_with_tombstones(
        data_dir,
        pdir,
        is_signed_in,
        prev_mem_phrases,
        &next_settings.dict.custom_phrases,
    )?;

    let phrases_bytes = serde_json::to_vec_pretty(&stamped_phrases)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    // R32-06: Always serialize `deleted_custom_phrases.json` in compact JSON matching the 512 KiB
    // byte budget check (and Swift's 524,288-byte cap) identically!
    let del_bytes = if del_changed {
        let bytes = serde_json::to_vec(&del_map)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        if bytes.len() > 512 * 1024 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "已删除短语墓碑体积超过 512 KiB 上限，已拒绝写入以防丢弃历史删除记录",
            ));
        }
        Some(bytes)
    } else {
        None
    };

    let mut to_disk = next_settings.clone();
    if is_signed_in {
        to_disk.dict.custom_phrases.clear();
    } else {
        to_disk.dict.custom_phrases = stamped_phrases.clone();
    }
    let settings_bytes = serde_json::to_vec_pretty(&to_disk)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    Ok(PreparedSettingsTx {
        pdir: pdir.to_path_buf(),
        phrases_path: pdir.join("custom_phrases.json"),
        del_path: pdir.join("deleted_custom_phrases.json"),
        settings_path: data_dir.join("settings.json"),
        stamped_phrases,
        phrases_bytes,
        del_bytes,
        settings_bytes,
    })
}

pub fn commit_prepared_settings_tx(
    data_dir: &Path,
    prep: PreparedSettingsTx,
) -> std::io::Result<Vec<CustomPhraseEntry>> {
    std::fs::create_dir_all(data_dir)?;
    std::fs::create_dir_all(&prep.pdir)?;

    let read_backup_strict = |path: &Path| -> std::io::Result<Option<Vec<u8>>> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    };

    let bak_phrases = read_backup_strict(&prep.phrases_path)?;
    let bak_del = if prep.del_bytes.is_some() {
        Some(read_backup_strict(&prep.del_path)?)
    } else {
        None
    };
    let bak_settings = read_backup_strict(&prep.settings_path)?;

    let mut entries = vec![crate::E2eeTxJournalEntry {
        path: prep.phrases_path.clone(),
        orig_bytes: bak_phrases,
        is_userdb: false,
    }];
    if let Some(bd) = bak_del {
        entries.push(crate::E2eeTxJournalEntry {
            path: prep.del_path.clone(),
            orig_bytes: bd,
            is_userdb: false,
        });
    }
    entries.push(crate::E2eeTxJournalEntry {
        path: prep.settings_path.clone(),
        orig_bytes: bak_settings,
        is_userdb: false,
    });

    let tx_id = format!(
        "settings-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
    );
    let journal = crate::E2eeTxJournal {
        tx_id: tx_id.clone(),
        committed: false,
        entries,
    };
    let journal_path = data_dir.join(".xy_e2ee_tx.journal");
    let journal_bytes = serde_json::to_vec(&journal)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    atomic_write_bytes(&journal_path, &journal_bytes)?;

    let write_res: std::io::Result<()> = (|| {
        atomic_write_bytes(&prep.phrases_path, &prep.phrases_bytes)?;
        if let Some(ref db) = prep.del_bytes {
            atomic_write_bytes(&prep.del_path, db)?;
        }
        atomic_write_bytes(&prep.settings_path, &prep.settings_bytes)?;
        let committed_journal = crate::E2eeTxJournal {
            tx_id,
            committed: true,
            entries: Vec::new(),
        };
        let committed_bytes = serde_json::to_vec(&committed_journal)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        atomic_write_bytes(&journal_path, &committed_bytes)?;
        Ok(())
    })();

    if let Err(err) = write_res {
        return match crate::recover_e2ee_tx_journal_in_lock(data_dir) {
            Ok(()) => Err(err),
            Err(rb_err) => Err(std::io::Error::new(
                err.kind(),
                format!("{err}；且事务回滚恢复校验失败: {rb_err}"),
            )),
        };
    }

    let _ = std::fs::remove_file(&journal_path);
    Ok(prep.stamped_phrases)
}

/// R3-01 + R3-02 + R31-12: Single unified transactional persistence helper for `custom_phrases.json`,
/// `deleted_custom_phrases.json`, and `settings.json` used by BOTH `XingYuCore` and `xingyu-ffi`.
pub fn persist_settings_transactional(
    data_dir: &Path,
    pdir: &Path,
    is_signed_in: bool,
    prev_mem_phrases: &[CustomPhraseEntry],
    next_settings: &XingYuSettings,
) -> std::io::Result<Vec<CustomPhraseEntry>> {
    let prep = prepare_settings_transactional(
        data_dir,
        pdir,
        is_signed_in,
        prev_mem_phrases,
        next_settings,
    )?;
    commit_prepared_settings_tx(data_dir, prep)
}

/// R23-15 + R24-16: Single authoritative CRDT custom-phrase + deletion-tombstone reconciler shared across
/// `merge_payloads` and multi-way `sync_folder_vault_with_guard_ex`, evaluating survival strictly against an
/// immutable tombstone snapshot and lifting ONLY mathematically unambiguous plain `abbr\ttext` keys!
pub(crate) fn reconcile_merged_phrases_with_tombstones(
    by_key: BTreeMap<String, CustomPhraseEntry>,
    deleted: &mut BTreeMap<String, i64>,
) -> Result<Vec<CustomPhraseEntry>, String> {
    let del_snapshot = deleted.clone();
    let mut merged_phrases: Vec<CustomPhraseEntry> = Vec::with_capacity(by_key.len());
    for (_key, p) in by_key {
        if let Some(del_ts) = lookup_phrase_tombstone_ts(&del_snapshot, &p) {
            if p.updated_at_ms <= del_ts {
                continue;
            }
            let _ = lift_phrase_tombstone(deleted, &p);
        }
        merged_phrases.push(p);
    }
    if merged_phrases.len() > MAX_CUSTOM_PHRASES_LIMIT {
        return Err(format!(
            "合并后的自定义短语总数（{} 条）超过 {} 条上限，已中止同步以防丢失短语，请先清理部分短语后重试",
            merged_phrases.len(),
            MAX_CUSTOM_PHRASES_LIMIT
        ));
    }
    let del_bytes_len = serde_json::to_vec(deleted)
        .map_err(|e| format!("序列化短语删除墓碑失败: {e}"))?
        .len();
    if del_bytes_len > 512 * 1024 {
        return Err(
            "合并后的自定义短语删除墓碑超过 512 KiB 上限，已中止同步以防静默丢弃删除记录".into(),
        );
    }
    Ok(merged_phrases)
}

/// Deterministic, commutative CRDT merge of `remote` into `local`, honoring:
/// - SYNC01: Disabled categories NEVER upload local data AND preserve existing remote category data verbatim!
/// - SYNC03 / R24 Epoch-Reset CRDT: Per-entry mutation timestamps + epoch reset on old-epoch sides prevent
///   offline post-clear learning from resurrecting pre-clear vocabulary or counts!
/// - SYNC10 / R24-16: Deterministic tie-breaking & immutable shared tombstone snapshot!
/// - SYNC12: Fails closed with an actionable error if merged active custom phrases exceed 2,000 (zero silent loss!).
/// - PERF01/02: Enforces bounded entry & 512 KiB limits before returning.
pub fn merge_payloads(
    local: &mut E2eeSyncPayloadV1,
    remote: &E2eeSyncPayloadV1,
    sync_settings: bool,
    sync_prefs: bool,
    sync_userdb: bool,
) -> Result<(bool, usize), String> {
    let mut settings_updated = false;
    let mut prefs_applied = 0usize;

    // 1. Settings (LWW with deterministic commutative canonical-bytes tie-breaker on equal timestamps — R3-15!)
    if sync_settings {
        local.has_settings = true;
        let take_remote = if !remote.has_settings {
            false
        } else if remote.settings.updated_at_ms != local.settings.updated_at_ms {
            remote.settings.updated_at_ms > local.settings.updated_at_ms
        } else {
            match (
                canonical_syncable_settings_json_bytes(&local.settings),
                canonical_syncable_settings_json_bytes(&remote.settings),
            ) {
                (Ok(la), Ok(rb)) => rb > la,
                _ => false,
            }
        };
        if take_remote {
            // R4-21: Keep persisted CRDT merge 100% platform-independent & commutative (zero OS-specific
            // font rewriting during merge; font fallback belongs strictly to runtime rendering!).
            let mut next = scrub_settings_for_sync(&remote.settings);
            next.dict.custom_phrases = local.custom_phrases.clone();
            local.settings = next;
            settings_updated = true;
        }
    } else if remote.has_settings {
        // SYNC01: Preserve remote's settings intact in the vault without claiming local update!
        local.settings = scrub_settings_for_sync(&remote.settings);
        local.has_settings = true;
    } else {
        local.settings = XingYuSettings::default();
        local.has_settings = false;
    }

    // 2. Candidate Prefs (CRDT LWW with deletion tombstones) + Custom Phrases (LWW union vs tombstones)
    if sync_prefs {
        local.has_prefs = true;
        if remote.has_prefs {
            let mut store = CandidatePrefStore::default();
            let _ = store.merge_remote(&local.candidate_prefs);
            let st = store.merge_remote(&remote.candidate_prefs);
            prefs_applied = st.applied;
            local.candidate_prefs = store.all_records();

            for (k, &ts) in &remote.deleted_custom_phrases {
                let cur = local.deleted_custom_phrases.entry(k.clone()).or_insert(0);
                if ts > *cur {
                    *cur = ts;
                }
            }
        }
        // SYNC10 + SYNC12 + R11-06: ALWAYS reconcile local `custom_phrases` against `deleted_custom_phrases`
        // (including on first vault creation when `remote.has_prefs == false`!), only adding remote phrases
        // when `remote.has_prefs == true`!
        let mut by_key: BTreeMap<String, CustomPhraseEntry> = BTreeMap::new();
        let remote_phrases: &[CustomPhraseEntry] = if remote.has_prefs {
            &remote.custom_phrases
        } else {
            &[]
        };
        for p in local.custom_phrases.iter().chain(remote_phrases.iter()) {
            if p.abbr.trim().is_empty() || p.text.trim().is_empty() {
                continue;
            }
            let key = phrase_tombstone_key(p);
            if let Some(ex) = by_key.get_mut(&key) {
                if phrase_lww_rank(p) > phrase_lww_rank(ex) {
                    *ex = p.clone();
                }
            } else {
                by_key.insert(key, p.clone());
            }
        }
        let merged_phrases =
            reconcile_merged_phrases_with_tombstones(by_key, &mut local.deleted_custom_phrases)?;
        local.custom_phrases = merged_phrases;
        if local.has_settings {
            local.settings.dict.custom_phrases = local.custom_phrases.clone();
        } else {
            local.settings.dict.custom_phrases.clear();
        }
    } else if remote.has_prefs {
        // SYNC01 + R36-05: Preserve remote's prefs/phrases verbatim in vault without applying locally,
        // and NEVER leak unsynced local `settings.dict.custom_phrases` into the vault!
        local.candidate_prefs = remote.candidate_prefs.clone();
        local.custom_phrases = remote.custom_phrases.clone();
        local.deleted_custom_phrases = remote.deleted_custom_phrases.clone();
        local.has_prefs = true;
        if local.has_settings {
            local.settings.dict.custom_phrases = local.custom_phrases.clone();
        } else {
            local.settings.dict.custom_phrases.clear();
        }
    } else {
        local.candidate_prefs.clear();
        local.custom_phrases.clear();
        local.deleted_custom_phrases.clear();
        local.settings.dict.custom_phrases.clear();
        local.has_prefs = false;
    }

        // 3. Learned User Freq / Bigrams / Self-Evolution with pure Epoch-Reset CRDT reconciliation
    if sync_userdb {
        local.has_userdb = true;
        let local_clear = local.cleared_at_ms.max(local.user_evolution.cleared_at_ms);
        local.user_evolution.cleared_at_ms = local_clear;
        let (merged_f, merged_b, merged_e) = if remote.has_userdb {
            let mut rem_evo = remote.user_evolution.clone();
            rem_evo.cleared_at_ms = remote.cleared_at_ms.max(rem_evo.cleared_at_ms);
            let (f, b, e, _, _, _) =
                crate::builtin_engine::BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                    vec![
                        (
                            std::mem::take(&mut local.user_freq),
                            std::mem::take(&mut local.user_bigrams),
                            std::mem::take(&mut local.user_evolution),
                        ),
                        (remote.user_freq.clone(), remote.user_bigrams.clone(), rem_evo),
                    ],
                    None,
                )?;
            (f, b, e)
        } else {
            let (f, b, e, _, _, _) =
                crate::builtin_engine::BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                    vec![(
                        std::mem::take(&mut local.user_freq),
                        std::mem::take(&mut local.user_bigrams),
                        std::mem::take(&mut local.user_evolution),
                    )],
                    None,
                )?;
            (f, b, e)
        };
        local.user_freq = merged_f;
        local.user_bigrams = merged_b;
        local.user_evolution = merged_e;
        let effective_clear = local.user_evolution.cleared_at_ms;
        local.cleared_at_ms = effective_clear;
        let max_entry_ts = local
            .user_evolution
            .word_updated_ms
            .values()
            .chain(local.user_evolution.bigram_updated_ms.values())
            .copied()
            .max()
            .unwrap_or(0);
        local.userdb_updated_at_ms = effective_clear.max(max_entry_ts);
    } else if remote.has_userdb {
        // SYNC01: Preserve remote's userdb verbatim in vault without applying locally
        local.user_freq = remote.user_freq.clone();
        local.user_bigrams = remote.user_bigrams.clone();
        local.user_evolution = remote.user_evolution.clone();
        local.cleared_at_ms = remote.cleared_at_ms;
        local.userdb_updated_at_ms = remote.userdb_updated_at_ms;
        local.has_userdb = true;
    } else {
        local.user_freq.clear();
        local.user_bigrams.clear();
        local.user_evolution = UserEvolutionData::new();
        local.cleared_at_ms = 0;
        local.userdb_updated_at_ms = 0;
        local.has_userdb = false;
    }

    local.updated_at_ms = local
        .updated_at_ms
        .max(remote.updated_at_ms)
        .max(chrono::Utc::now().timestamp_millis());
    Ok((settings_updated, prefs_applied))
}

/// NET04: Strip userinfo, query string, and fragment from any URL before placing it in reports or errors.
pub fn sanitize_url_for_display(raw_url: &str) -> String {
    match reqwest::Url::parse(raw_url.trim()) {
        Ok(mut u) => {
            let _ = u.set_username("");
            let _ = u.set_password(None);
            u.set_query(None);
            u.set_fragment(None);
            u.to_string()
        }
        Err(_) => "<invalid-url>".into(),
    }
}

/// NET04: Format a reqwest error WITHOUT echoing full URLs that could hold query tokens or credentials.
fn sanitize_reqwest_err(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        return "请求超时".into();
    }
    if e.is_connect() {
        return "无法建立网络连接".into();
    }
    if e.is_redirect() {
        return "目标节点返回重定向，已按安全策略拒绝".into();
    }
    if let Some(st) = e.status() {
        return format!("HTTP {}", st.as_u16());
    }
    "网络传输异常".into()
}

/// R2-29: Strict WebDAV URL policy — Basic Auth credentials MUST use HTTPS (except localhost loopback);
/// anonymous private-LAN HTTP WebDAV requires explicit separate `allow_webdav_lan_http` opt-in (NEVER shared with LAN relay!).
pub fn validate_webdav_http_url(
    raw_url: &str,
    has_creds: bool,
    allow_webdav_lan_http: bool,
) -> Result<String, String> {
    let trimmed = raw_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("请先填写 WebDAV 同步地址".into());
    }
    let parsed = reqwest::Url::parse(trimmed).map_err(|_| "无效的 WebDAV URL 格式".to_string())?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("WebDAV URL 不允许内嵌用户名或密码，请填写在专用凭据输入框中".into());
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("WebDAV URL 不允许包含查询参数或片段令牌".into());
    }
    let host = parsed
        .host_str()
        .unwrap_or("")
        .trim_matches(|c| c == '[' || c == ']')
        .to_ascii_lowercase();
    let is_loopback = host == "localhost"
        || host == "::1"
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback());
    let is_private_lan = host.ends_with(".local")
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_private() || ip.is_link_local());

    match parsed.scheme() {
        "https" => Ok(trimmed.to_string()),
        "http" => {
            // R3-02: Basic Auth credentials ALWAYS require HTTPS (even on loopback — matching PRIVACY.md strictly!).
            if has_creds {
                Err("包含用户名/密码的 WebDAV 必须使用 HTTPS/TLS 加密连接，禁止通过明文 HTTP 发送 Basic 凭据".into())
            } else if is_loopback || (allow_webdav_lan_http && is_private_lan) {
                Ok(trimmed.to_string())
            } else if is_private_lan {
                Err("局域网匿名 HTTP WebDAV 默认关闭；建议改用 HTTPS 或显式启用「允许局域网匿名 HTTP WebDAV」".into())
            } else {
                Err("公网 WebDAV 节点必须使用 HTTPS/TLS 加密传输".into())
            }
        }
        other => Err(format!("不支持的协议: {other}")),
    }
}

/// Validates LAN relay sync URL enforcing HTTPS by default, rejecting embedded URL credentials (NET04),
/// and allowing cleartext HTTP ONLY on loopback or private LAN when `allow_lan_http` is opted in.
pub fn validate_e2ee_http_url(raw_url: &str, allow_lan_http: bool) -> Result<String, String> {
    let trimmed = raw_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("请先填写同步地址（WebDAV 或局域网节点 URL）".into());
    }
    let parsed = reqwest::Url::parse(trimmed).map_err(|_| "无效的同步 URL 格式".to_string())?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("同步 URL 不允许内嵌用户名或密码，请填写在专用凭据输入框中".into());
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("同步 URL 不允许包含查询参数或片段令牌".into());
    }
    let host = parsed
        .host_str()
        .unwrap_or("")
        .trim_matches(|c| c == '[' || c == ']')
        .to_ascii_lowercase();
    let is_loopback = host == "localhost"
        || host == "::1"
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback());
    let is_private_lan = host.ends_with(".local")
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_private() || ip.is_link_local());

    match parsed.scheme() {
        "https" => Ok(trimmed.to_string()),
        "http" => {
            if is_loopback || (allow_lan_http && is_private_lan) {
                Ok(trimmed.to_string())
            } else if is_private_lan {
                Err("局域网明文 HTTP 同步默认关闭；请改用 HTTPS 或勾选「允许局域网 HTTP 同步」".into())
            } else {
                Err("公网 WebDAV/同步节点必须使用 HTTPS/TLS 加密传输".into())
            }
        }
        other => Err(format!("不支持的协议: {other}")),
    }
}

fn build_e2ee_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(25))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

/// D08: Stream HTTP response body with a hard upper cap so an oversized/malicious peer can NEVER
/// trigger OOM or iOS Jetsam termination.
async fn read_http_body_bounded(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    if let Some(cl) = resp.content_length() {
        if cl as usize > max_bytes {
            return Err(format!("远端同步文件体积 ({cl} B) 超过 {max_bytes} B 上限"));
        }
    }
    let mut out = Vec::with_capacity(
        resp.content_length()
            .map(|c| (c as usize).min(max_bytes).min(2 * 1024 * 1024))
            .unwrap_or(16 * 1024),
    );
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("读取远端同步数据流失败: {e}"))?
    {
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!("远端同步数据流超过 {max_bytes} B 上限，已中止读取"));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// SYNC14 + R2-22: Kernel-managed OS advisory file lock (automatically released on process crash,
/// zero stale-file deletion race, strictly bounded timeout!).
struct FolderVaultLock {
    _file: std::fs::File,
}

impl FolderVaultLock {
    fn acquire(folder_path: &Path) -> Result<Self, String> {
        // R4-15: Distinct lock filename from `data_dir/.xingyu_e2ee_sync.lock` so selecting `data_dir`
        // itself as the sync folder NEVER self-deadlocks against the outer data_dir transaction lock!
        let lock_path = folder_path.join(".xingyu_folder_vault.lock");
        let file = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&lock_path)
            .map_err(|e| format!("无法打开同步文件夹事务锁文件: {e}"))?;
        let start = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self { _file: file }),
                Err(std::fs::TryLockError::WouldBlock) => {
                    if start.elapsed() > Duration::from_secs(8) {
                        return Err("同步文件夹正被另一端进程占用，请稍后重试".into());
                    }
                    std::thread::sleep(Duration::from_millis(60));
                }
                Err(std::fs::TryLockError::Error(e)) => {
                    return Err(format!("获取同步文件夹操作系统文件锁失败: {e}"));
                }
            }
        }
    }
}

/// R4-13 + R4-14: Structured per-vault conflict cache bound to `(vault_key, main_vault_hash, passphrase_hash)`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct FolderVaultConflictEntry {
    last_main_hash: Option<String>,
    passphrase_hash: String,
    merged_hashes: HashMap<String, i64>,
    failed_hashes: HashMap<String, i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct FolderConflictCacheV2 {
    version: u32,
    vaults: HashMap<String, FolderVaultConflictEntry>,
}

fn load_folder_conflict_cache(cache_path: &Path) -> FolderConflictCacheV2 {
    let Ok(s) = std::fs::read_to_string(cache_path) else {
        return FolderConflictCacheV2 {
            version: 2,
            vaults: HashMap::new(),
        };
    };
    if let Ok(mut parsed) = serde_json::from_str::<FolderConflictCacheV2>(&s) {
        parsed.version = 2;
        return parsed;
    }
    FolderConflictCacheV2 {
        version: 2,
        vaults: HashMap::new(),
    }
}

fn save_folder_conflict_cache(cache_path: &Path, cache: &mut FolderConflictCacheV2) {
    cache.version = 2;
    for entry in cache.vaults.values_mut() {
        for map in [&mut entry.merged_hashes, &mut entry.failed_hashes] {
            if map.len() > 4096 {
                let mut vec: Vec<(String, i64)> = map.drain().collect();
                vec.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                vec.truncate(4096);
                *map = vec.into_iter().collect();
            }
        }
    }
    if cache.vaults.len() > 16 {
        let mut keys: Vec<String> = cache.vaults.keys().cloned().collect();
        keys.sort();
        for k in keys.into_iter().skip(16) {
            cache.vaults.remove(&k);
        }
    }
    if let Ok(bytes) = serde_json::to_vec(cache) {
        let _ = atomic_write_bytes(cache_path, &bytes);
    }
}

/// Transport 1: Zero-Account E2EE Folder Sync (OneDrive / iCloud Drive / Syncthing / NAS share).
/// SYNC14 + SYNC15: Uses cross-process lockfile + pre-write SHA-256 verification (re-merging on
/// concurrent change) + batched conflict-copy processing with merged-hash cache and unmerged count reporting.
pub fn sync_folder_vault(
    folder_path: &Path,
    passphrase: &str,
    local: &mut E2eeSyncPayloadV1,
    sync_settings: bool,
    sync_prefs: bool,
    sync_userdb: bool,
) -> Result<E2eeSyncReport, String> {
    sync_folder_vault_with_cache(
        folder_path,
        None,
        passphrase,
        local,
        sync_settings,
        sync_prefs,
        sync_userdb,
    )
}

#[allow(clippy::too_many_arguments)]
fn verify_live_e2ee_auth_in_settings_lock(
    data_dir: &Path,
    expected_profile_dir: &Path,
    expected_active_profile_key: &str,
    expected_auth_rev: E2eeAuthRev,
    expected_mode: &str,
    expected_target: &str,
    expected_webdav_user_hash: &str,
    expected_passphrase_hash: &str,
    expected_allow_http: bool,
    want_settings: bool,
    want_prefs: bool,
    want_userdb: bool,
    expected_userdb_cleared_at_ms: Option<i64>,
) -> Result<(), String> {
    verify_e2ee_auth_rev(data_dir, expected_auth_rev)?;
    // R7-02: Verify `active_profile_key.txt` (critical on iOS where Apple IDs share the same `data_dir`!)
    let live_profile_key = crate::read_active_profile_marker(data_dir)?;
    if live_profile_key != expected_active_profile_key {
        return Err("同步期间活跃账号标识已切换，已中止远端写入以防串号".into());
    }
    // Verify active account/profile has not switched on disk (auth_session.json)!
    let auth_path = data_dir.join("auth_session.json");
    let live_session: Option<crate::sync_client::AuthSession> =
        match std::fs::read_to_string(&auth_path) {
            Ok(raw) => Some(
                serde_json::from_str(&raw)
                    .map_err(|e| format!("核验磁盘账号会话失败，已取消远端写入: {e}"))?,
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("读取磁盘账号会话失败，已取消远端写入: {e}")),
        };
    let live_profile_dir = crate::profile_dir_for(data_dir, live_session.as_ref());
    if live_profile_dir != expected_profile_dir {
        return Err("同步期间账号配置已切换，已中止远端写入以防串号".into());
    }

    let settings_path = data_dir.join("settings.json");
    let raw = std::fs::read_to_string(&settings_path)
        .map_err(|e| format!("核验最新同步授权失败，已取消远端写入: {e}"))?;
    // R21-09: Use canonical strict parser so invalid timestamps / dup keys / malformed sections abort Phase 2 remote write!
    let live: XingYuSettings =
        crate::settings::parse_settings_json_strict_preserve_consent(&raw)
            .map_err(|e| format!("解析最新同步授权失败，已取消远端写入: {e}"))?;
    let live_mode = live.sync.e2ee_mode.trim().to_ascii_lowercase();
    if live_mode != expected_mode || live_mode.is_empty() || live_mode == "off" {
        return Err("同步期间 E2EE 同步已关闭或切换模式，已中止写入".into());
    }
    let live_target = match live_mode.as_str() {
        "folder" => live.sync.e2ee_folder_path.trim(),
        "webdav" => live.sync.e2ee_webdav_url.trim(),
        "lan" => live.sync.e2ee_lan_peer_url.trim(),
        _ => "",
    };
    if live_target != expected_target {
        return Err("同步期间同步目标地址已变更，已中止旧同步写入".into());
    }
    if sha256_hex(live.sync.e2ee_passphrase.as_bytes()) != expected_passphrase_hash {
        return Err("同步期间端到端加密口令已变更，已中止旧口令写入".into());
    }
    if live_mode == "webdav" {
        if sha256_hex(live.sync.e2ee_webdav_username.trim().as_bytes())
            != expected_webdav_user_hash
        {
            return Err("同步期间 WebDAV 账号已变更，已中止旧同步写入".into());
        }
        if expected_allow_http && !live.sync.allow_webdav_lan_http {
            return Err("同步期间局域网匿名 HTTP WebDAV 授权已撤销，已中止写入".into());
        }
    } else if live_mode == "lan" && expected_allow_http && !live.sync.allow_lan_http {
        return Err("同步期间局域网 HTTP 密文传输授权已撤销，已中止写入".into());
    }
    if (want_settings && !live.sync.e2ee_sync_settings)
        || (want_prefs && !live.sync.e2ee_sync_prefs)
        || (want_userdb && !live.sync.e2ee_sync_userdb)
    {
        return Err("同步期间类别授权已被撤销，已中止写入".into());
    }
    // R24-11: Abort Phase 2 before remote upload if local disk cleared userdb after Phase 1 snapshot!
    if want_userdb {
        if let Some(exp_clr) = expected_userdb_cleared_at_ms {
            let live_clr = crate::builtin_engine::BuiltinEngine::read_disk_cleared_at_ms_for_dir(
                expected_profile_dir,
            )?;
            if live_clr > exp_clr {
                return Err("同步期间本地已执行清空词库，已中止旧快照上传，请重试同步".into());
            }
        }
    }
    Ok(())
}

/// R3-03 + R24-11: Re-verify live on-disk E2EE authorization under `with_settings_lock(data_dir)`!
#[allow(clippy::too_many_arguments)]
pub fn verify_live_e2ee_auth_on_disk(
    data_dir: &Path,
    expected_profile_dir: &Path,
    expected_active_profile_key: &str,
    expected_auth_rev: E2eeAuthRev,
    expected_mode: &str,
    expected_target: &str,
    expected_webdav_user_hash: &str,
    expected_passphrase_hash: &str,
    expected_allow_http: bool,
    want_settings: bool,
    want_prefs: bool,
    want_userdb: bool,
    expected_userdb_cleared_at_ms: Option<i64>,
) -> Result<(), String> {
    verify_e2ee_auth_rev(data_dir, expected_auth_rev)?;
    crate::settings::with_settings_lock(data_dir, || {
        verify_live_e2ee_auth_in_settings_lock(
            data_dir,
            expected_profile_dir,
            expected_active_profile_key,
            expected_auth_rev,
            expected_mode,
            expected_target,
            expected_webdav_user_hash,
            expected_passphrase_hash,
            expected_allow_http,
            want_settings,
            want_prefs,
            want_userdb,
            expected_userdb_cleared_at_ms,
        )
    })
}

/// R25-01: Deadlock-free lock-crabbing commit guard (`settings.lock` Level 1 -> `.xingyu_e2ee_upload.lock`
/// Level 2). Verifies live disk auth & clear watermark inside `settings.lock`, acquires Level-2 upload lock
/// BEFORE releasing `settings.lock`, and returns the `FileLockGuard` held strictly across the final write/PUT!
#[allow(clippy::too_many_arguments)]
pub fn verify_live_e2ee_auth_on_disk_and_lock_upload(
    data_dir: &Path,
    expected_profile_dir: &Path,
    expected_active_profile_key: &str,
    expected_auth_rev: E2eeAuthRev,
    expected_mode: &str,
    expected_target: &str,
    expected_webdav_user_hash: &str,
    expected_passphrase_hash: &str,
    expected_allow_http: bool,
    want_settings: bool,
    want_prefs: bool,
    want_userdb: bool,
    expected_userdb_cleared_at_ms: Option<i64>,
) -> Result<crate::settings::FileLockGuard, String> {
    verify_e2ee_auth_rev(data_dir, expected_auth_rev)?;
    crate::settings::with_settings_lock(data_dir, || {
        verify_live_e2ee_auth_in_settings_lock(
            data_dir,
            expected_profile_dir,
            expected_active_profile_key,
            expected_auth_rev,
            expected_mode,
            expected_target,
            expected_webdav_user_hash,
            expected_passphrase_hash,
            expected_allow_http,
            want_settings,
            want_prefs,
            want_userdb,
            expected_userdb_cleared_at_ms,
        )?;
        let guard = crate::settings::acquire_e2ee_upload_lock(data_dir)?;
        // R26-01: Re-check `.e2ee_auth_rev` AFTER acquiring Level-2 upload lock so any standalone
        // `bump_e2ee_auth_rev_for_dir` that completed while waiting for Level-2 lock aborts commit!
        verify_e2ee_auth_rev(data_dir, expected_auth_rev)?;
        Ok(guard)
    })
}

pub type E2eeCommitGuard<'a> =
    dyn Fn() -> Result<Option<crate::settings::FileLockGuard>, String> + Sync + 'a;

pub fn sync_folder_vault_with_cache(
    folder_path: &Path,
    merged_cache_path: Option<&Path>,
    passphrase: &str,
    local: &mut E2eeSyncPayloadV1,
    sync_settings: bool,
    sync_prefs: bool,
    sync_userdb: bool,
) -> Result<E2eeSyncReport, String> {
    sync_folder_vault_with_guard(
        folder_path,
        merged_cache_path,
        passphrase,
        local,
        sync_settings,
        sync_prefs,
        sync_userdb,
        None,
    )
}

pub fn sync_folder_vault_with_guard(
    folder_path: &Path,
    merged_cache_path: Option<&Path>,
    passphrase: &str,
    local: &mut E2eeSyncPayloadV1,
    sync_settings: bool,
    sync_prefs: bool,
    sync_userdb: bool,
    pre_write_guard: Option<&(dyn Fn() -> Result<(), String> + Sync)>,
) -> Result<E2eeSyncReport, String> {
    sync_folder_vault_with_guard_ex(
        folder_path,
        merged_cache_path,
        passphrase,
        local,
        sync_settings,
        sync_prefs,
        sync_userdb,
        pre_write_guard,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn sync_folder_vault_with_guard_ex(
    folder_path: &Path,
    merged_cache_path: Option<&Path>,
    passphrase: &str,
    local: &mut E2eeSyncPayloadV1,
    sync_settings: bool,
    sync_prefs: bool,
    sync_userdb: bool,
    pre_write_guard: Option<&(dyn Fn() -> Result<(), String> + Sync)>,
    cancel_token: Option<&E2eeCancelToken>,
) -> Result<E2eeSyncReport, String> {
    sync_folder_vault_with_guards(
        folder_path,
        merged_cache_path,
        passphrase,
        local,
        sync_settings,
        sync_prefs,
        sync_userdb,
        pre_write_guard,
        None,
        cancel_token,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn sync_folder_vault_with_guards(
    folder_path: &Path,
    merged_cache_path: Option<&Path>,
    passphrase: &str,
    local: &mut E2eeSyncPayloadV1,
    sync_settings: bool,
    sync_prefs: bool,
    sync_userdb: bool,
    pre_write_guard: Option<&(dyn Fn() -> Result<(), String> + Sync)>,
    commit_guard: Option<&E2eeCommitGuard<'_>>,
    cancel_token: Option<&E2eeCancelToken>,
) -> Result<E2eeSyncReport, String> {
    if folder_path.as_os_str().is_empty() {
        return Err("请先选择用于 E2EE 同步的本地文件夹（如 OneDrive / iCloud Drive 目录）".into());
    }
    std::fs::create_dir_all(folder_path)
        .map_err(|e| format!("无法访问同步文件夹 {}: {e}", folder_path.display()))?;

    let _folder_lock = FolderVaultLock::acquire(folder_path)?;
    let canonical = folder_path.join(E2EE_VAULT_FILENAME);
    let vault_key = sha256_hex(
        canonical
            .canonicalize()
            .unwrap_or_else(|_| canonical.clone())
            .to_string_lossy()
            .as_bytes(),
    );
    let pass_hash = sha256_hex(passphrase.as_bytes());
    let orig_local = local.clone();
    let mut full_cache = merged_cache_path
        .map(load_folder_conflict_cache)
        .unwrap_or_else(|| FolderConflictCacheV2 {
            version: 2,
            vaults: HashMap::new(),
        });
    let base_entry = full_cache
        .vaults
        .get(&vault_key)
        .cloned()
        .unwrap_or_default();

    let read_file_bounded_optional = |path: &Path| -> Result<Option<Vec<u8>>, String> {
        use std::io::Read;
        let mut f = match std::fs::File::open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("读取同步文件 {} 失败: {e}", path.display())),
        };
        if let Ok(meta) = f.metadata() {
            if meta.len() as usize > MAX_E2EE_BLOB_BYTES {
                return Err(format!("同步文件体积 ({} B) 超过上限", meta.len()));
            }
        }
        let mut buf = Vec::new();
        f.by_ref()
            .take((MAX_E2EE_BLOB_BYTES + 1) as u64)
            .read_to_end(&mut buf)
            .map_err(|e| format!("读取同步文件 {} 失败: {e}", path.display()))?;
        if buf.len() > MAX_E2EE_BLOB_BYTES {
            return Err(format!("同步文件体积超过 {MAX_E2EE_BLOB_BYTES} B 上限"));
        }
        Ok(Some(buf))
    };

    let read_canonical_hash_strict = |path: &Path| -> Result<Option<String>, String> {
        match read_file_bounded_optional(path) {
            Ok(Some(bytes)) => Ok(Some(sha256_hex(&bytes))),
            Ok(None) => Ok(None),
            Err(e) => Err(format!("核验同步文件状态失败，已中止覆盖: {e}")),
        }
    };

    for attempt in 0..3 {
        // R2-01 + R2-23 + R3-13 + R17-10: Start EVERY attempt cleanly from `orig_local` and `base_merged_hashes`.
        // Collect ALL remote payloads (canonical + valid conflict copies) BEFORE bounding userdb so global
        // clear watermarks & tombstones across local + every remote copy filter BEFORE capacity eviction!
        let mut working_local = orig_local.clone();
        let mut remote_payloads: Vec<E2eeSyncPayloadV1> = Vec::new();
        let mut remote_found = false;
        let mut settings_updated = false;
        let mut prefs_merged = 0usize;
        let mut conflicts_merged = 0usize;
        let mut remaining_conflicts = 0usize;
        let mut failed_conflicts = 0usize;
        let mut attempt_entry = base_entry.clone();
        let mut cache_dirty = false;

        let pre_canonical_hash: Option<String> = match read_file_bounded_optional(&canonical)? {
            Some(bytes) => {
                let h = sha256_hex(&bytes);
                let remote = open_payload(&bytes, passphrase)?;
                remote_payloads.push(remote);
                remote_found = true;
                Some(h)
            }
            None => None,
        };

        // R4-14: If the main vault was deleted, switched, or reverted, invalidate cached merged conflict skips!
        if pre_canonical_hash.is_none() || attempt_entry.last_main_hash != pre_canonical_hash {
            if !attempt_entry.merged_hashes.is_empty() {
                attempt_entry.merged_hashes.clear();
                cache_dirty = true;
            }
        }
        // R4-13: If passphrase rotated, invalidate cached decryption-failure skips so copies get retried!
        if attempt_entry.passphrase_hash != pass_hash {
            attempt_entry.failed_hashes.clear();
            attempt_entry.passphrase_hash = pass_hash.clone();
            cache_dirty = true;
        }

        if let Ok(entries) = std::fs::read_dir(folder_path) {
            let mut conflict_paths: Vec<(i64, PathBuf)> = entries
                .filter_map(|e| e.ok().map(|de| de.path()))
                .filter(|p| {
                    if p == &canonical {
                        return false;
                    }
                    let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                        return false;
                    };
                    name.starts_with("xingyu_e2ee_sync") && name.ends_with(".xye2")
                })
                .map(|p| {
                    let mt = std::fs::metadata(&p)
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_millis() as i64)
                        .unwrap_or(0);
                    (mt, p)
                })
                .collect();
            conflict_paths.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            let mut merged_this_run = 0usize;
            let mut kdf_attempts = 0usize;
            // R18-21: Never partially truncate & cache the first 16 copies while skipping #17+ (which could carry
            // a newer clear watermark!). Collect ALL valid unmerged conflict copies in ONE complete pass up to
            // a generous safety cap (128); if exceeded, abort cleanly asking the user to prune stale copies!
            const MAX_CONFLICT_COPIES_ATOMIC: usize = 128;
            const MAX_CONFLICT_KDF_ATTEMPTS: usize = 160;
            for (mt, cp) in conflict_paths {
                let Ok(bytes) = read_file_bounded(&cp, MAX_E2EE_BLOB_BYTES) else {
                    failed_conflicts += 1;
                    continue;
                };
                let chash = sha256_hex(&bytes);
                if attempt_entry.merged_hashes.contains_key(&chash) {
                    continue;
                }
                if attempt_entry.failed_hashes.contains_key(&chash) {
                    failed_conflicts += 1;
                    continue;
                }
                if merged_this_run >= MAX_CONFLICT_COPIES_ATOMIC
                    || kdf_attempts >= MAX_CONFLICT_KDF_ATTEMPTS
                {
                    remaining_conflicts += 1;
                    continue;
                }
                kdf_attempts += 1;
                let Ok(remote) = open_payload(&bytes, passphrase) else {
                    failed_conflicts += 1;
                    attempt_entry.failed_hashes.insert(chash, mt.max(1));
                    cache_dirty = true;
                    continue;
                };
                merged_this_run += 1;
                remote_payloads.push(remote);
                conflicts_merged += 1;
                remote_found = true;
                attempt_entry.merged_hashes.insert(chash, mt.max(1));
                cache_dirty = true;
            }
            if remaining_conflicts > 0 {
                return Err(format!(
                    "同步文件夹内未合并冲突副本数量过多（已读取 {merged_this_run} 份，仍有 {remaining_conflicts} 份超出单次原子协调上限），为防部分提前裁剪已中止写入，请清理多余冲突副本后重试"
                ));
            }
        }

        // Preserve local userdb untouched while reconciling settings & prefs first; then perform ONE
        // multi-way `reconcile_userdb_triplets_many` pass over ALL participating copies (`R17-10`)!
        let local_raw_f = std::mem::take(&mut working_local.user_freq);
        let local_raw_b = std::mem::take(&mut working_local.user_bigrams);
        let mut local_raw_e = std::mem::take(&mut working_local.user_evolution);
        local_raw_e.cleared_at_ms = working_local
            .cleared_at_ms
            .max(local_raw_e.cleared_at_ms);

        // R19-19 + R20-14: Single order-invariant multi-way reconciliation of settings, candidate prefs,
        // custom phrases, and phrase deletion tombstones across `[working_local, remote_1, remote_2, ...]`
        // BEFORE checking the 2,000-phrase ceiling so a newer local tombstone pruning a remote phrase never
        // triggers a false premature 2001-phrase abort when combining remote conflict copies!
        {
            // 1. Multi-way Settings LWW
            let mut best_remote_settings: Option<&E2eeSyncPayloadV1> = None;
            for rp in &remote_payloads {
                if !rp.has_settings {
                    continue;
                }
                let take = match best_remote_settings {
                    None => true,
                    Some(cur) => {
                        if rp.settings.updated_at_ms != cur.settings.updated_at_ms {
                            rp.settings.updated_at_ms > cur.settings.updated_at_ms
                        } else {
                            let mut sa = scrub_settings_for_sync(&cur.settings);
                            let mut sb = scrub_settings_for_sync(&rp.settings);
                            sa.dict.custom_phrases.clear();
                            sb.dict.custom_phrases.clear();
                            match (serde_json::to_vec(&sa), serde_json::to_vec(&sb)) {
                                (Ok(la), Ok(rb)) => rb > la,
                                _ => false,
                            }
                        }
                    }
                };
                if take {
                    best_remote_settings = Some(rp);
                }
            }
            if sync_settings {
                working_local.has_settings = true;
                if let Some(best_r) = best_remote_settings {
                    let take_remote = if best_r.settings.updated_at_ms != working_local.settings.updated_at_ms {
                        best_r.settings.updated_at_ms > working_local.settings.updated_at_ms
                    } else {
                        let mut sa = scrub_settings_for_sync(&working_local.settings);
                        let mut sb = scrub_settings_for_sync(&best_r.settings);
                        sa.dict.custom_phrases.clear();
                        sb.dict.custom_phrases.clear();
                        match (serde_json::to_vec(&sa), serde_json::to_vec(&sb)) {
                            (Ok(la), Ok(rb)) => rb > la,
                            _ => false,
                        }
                    };
                    if take_remote {
                        let mut next = scrub_settings_for_sync(&best_r.settings);
                        next.dict.custom_phrases = working_local.custom_phrases.clone();
                        working_local.settings = next;
                        settings_updated = true;
                    }
                }
            } else if let Some(best_r) = best_remote_settings {
                working_local.settings = scrub_settings_for_sync(&best_r.settings);
                working_local.has_settings = true;
            } else {
                working_local.settings = XingYuSettings::default();
                working_local.has_settings = false;
            }

            // 2. Multi-way Candidate Prefs + Custom Phrases + Deletion Tombstones
            let any_remote_prefs = remote_payloads.iter().any(|rp| rp.has_prefs);
            if sync_prefs || any_remote_prefs {
                let mut pref_store = CandidatePrefStore::default();
                let mut all_deleted: BTreeMap<String, i64> = BTreeMap::new();
                let mut by_key: BTreeMap<String, CustomPhraseEntry> = BTreeMap::new();
                let mut fold_phrases = |phrases: &[CustomPhraseEntry]| {
                    for p in phrases {
                        if p.abbr.trim().is_empty() || p.text.trim().is_empty() {
                            continue;
                        }
                        let key = phrase_tombstone_key(p);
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
                };
                if sync_prefs {
                    let _ = pref_store.merge_remote(&working_local.candidate_prefs);
                    for (k, &ts) in &working_local.deleted_custom_phrases {
                        let slot = all_deleted.entry(k.clone()).or_insert(0);
                        if ts > *slot {
                            *slot = ts;
                        }
                    }
                    fold_phrases(&working_local.custom_phrases);
                }
                for rp in &remote_payloads {
                    if !rp.has_prefs {
                        continue;
                    }
                    let st = pref_store.merge_remote(&rp.candidate_prefs);
                    if sync_prefs {
                        prefs_merged += st.applied;
                    }
                    for (k, &ts) in &rp.deleted_custom_phrases {
                        let slot = all_deleted.entry(k.clone()).or_insert(0);
                        if ts > *slot {
                            *slot = ts;
                        }
                    }
                    fold_phrases(&rp.custom_phrases);
                }
                let merged_phrases =
                    reconcile_merged_phrases_with_tombstones(by_key, &mut all_deleted)?;
                working_local.candidate_prefs = pref_store.all_records();
                working_local.custom_phrases = merged_phrases;
                working_local.deleted_custom_phrases = all_deleted;
                working_local.has_prefs = true;
                if working_local.has_settings {
                    working_local.settings.dict.custom_phrases = working_local.custom_phrases.clone();
                } else {
                    working_local.settings.dict.custom_phrases.clear();
                }
            } else {
                working_local.candidate_prefs.clear();
                working_local.custom_phrases.clear();
                working_local.deleted_custom_phrases.clear();
                working_local.settings.dict.custom_phrases.clear();
                working_local.has_prefs = false;
            }
            for rp in &remote_payloads {
                working_local.updated_at_ms = working_local.updated_at_ms.max(rp.updated_at_ms);
            }
            working_local.updated_at_ms = working_local
                .updated_at_ms
                .max(chrono::Utc::now().timestamp_millis());
        }

        // R17-10 + R24 Epoch-Reset CRDT: Single order-invariant multi-way userdb reconciliation across local + ALL remote copies!
        if sync_userdb {
            working_local.has_userdb = true;
            let mut sides: Vec<(
                HashMap<String, u32>,
                HashMap<String, u32>,
                UserEvolutionData,
            )> = Vec::with_capacity(1 + remote_payloads.len());
            sides.push((local_raw_f, local_raw_b, local_raw_e));
            for rp in remote_payloads {
                if rp.has_userdb {
                    let mut re = rp.user_evolution;
                    re.cleared_at_ms = rp.cleared_at_ms.max(re.cleared_at_ms);
                    sides.push((rp.user_freq, rp.user_bigrams, re));
                }
            }
            let (mf, mb, me, _, _, _) =
                crate::builtin_engine::BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                    sides,
                    None,
                )?;
            let effective_clear = me.cleared_at_ms;
            let max_entry_ts = me
                .word_updated_ms
                .values()
                .chain(me.bigram_updated_ms.values())
                .copied()
                .max()
                .unwrap_or(0);
            working_local.user_freq = mf;
            working_local.user_bigrams = mb;
            working_local.user_evolution = me;
            working_local.cleared_at_ms = effective_clear;
            working_local.userdb_updated_at_ms = effective_clear.max(max_entry_ts);
        } else {
            let mut remote_sides: Vec<(
                HashMap<String, u32>,
                HashMap<String, u32>,
                UserEvolutionData,
            )> = Vec::new();
            for rp in remote_payloads {
                if rp.has_userdb {
                    let mut re = rp.user_evolution;
                    re.cleared_at_ms = rp.cleared_at_ms.max(re.cleared_at_ms);
                    remote_sides.push((rp.user_freq, rp.user_bigrams, re));
                }
            }
            if !remote_sides.is_empty() {
                let (mf, mb, me, _, _, _) =
                    crate::builtin_engine::BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                        remote_sides,
                        None,
                    )?;
                let effective_clear = me.cleared_at_ms;
                let max_entry_ts = me
                    .word_updated_ms
                    .values()
                    .chain(me.bigram_updated_ms.values())
                    .copied()
                    .max()
                    .unwrap_or(0);
                working_local.has_userdb = true;
                working_local.user_freq = mf;
                working_local.user_bigrams = mb;
                working_local.user_evolution = me;
                working_local.cleared_at_ms = effective_clear;
                working_local.userdb_updated_at_ms = effective_clear.max(max_entry_ts);
            } else {
                working_local.has_userdb = false;
                working_local.user_freq.clear();
                working_local.user_bigrams.clear();
                working_local.user_evolution = UserEvolutionData::new();
                working_local.cleared_at_ms = 0;
                working_local.userdb_updated_at_ms = 0;
            }
        }

        let sealed = seal_payload(&working_local, passphrase)?;
        let next_main_hash = sha256_hex(&sealed);

        // SYNC14 + R2-23 + R4-01 + R25-01 + R26-03: Acquire lock-crabbed commit guard (holding Level-2
        // `.xingyu_e2ee_upload.lock`) FIRST, THEN re-verify pre-write canonical file hash AFTER lock
        // acquisition so cloud-drive replacements during lock wait retry cleanly instead of overwriting!
        let _upload_commit_guard = if let Some(cguard) = commit_guard {
            cguard()?
        } else {
            if let Some(guard) = pre_write_guard {
                guard()?;
            }
            None
        };
        let cur_canonical_hash = read_canonical_hash_strict(&canonical)?;
        if cur_canonical_hash != pre_canonical_hash {
            drop(_upload_commit_guard);
            if attempt < 2 {
                continue;
            }
            return Err("同步文件夹在写入前发生并发更新，请重试同步".into());
        }

        if let Some(tok) = cancel_token {
            tok.run_if_not_cancelled(|| {
                atomic_write_bytes(&canonical, &sealed)
                    .map_err(|e| format!("写入同步文件失败: {e}"))
            })?;
        } else {
            atomic_write_bytes(&canonical, &sealed)
                .map_err(|e| format!("写入同步文件失败: {e}"))?;
        }
        drop(_upload_commit_guard);
        *local = working_local;
        attempt_entry.last_main_hash = Some(next_main_hash);
        if cache_dirty || base_entry.last_main_hash != attempt_entry.last_main_hash {
            if let Some(cp) = merged_cache_path {
                full_cache.vaults.insert(vault_key.clone(), attempt_entry);
                save_folder_conflict_cache(cp, &mut full_cache);
            }
        }

        let now_ms = chrono::Utc::now().timestamp_millis();
        let mut msg = if remote_found {
            format!(
                "文件夹 E2EE 双向同步完成（合并 {} 词频 / {} 偏好）",
                local.user_freq.len(),
                prefs_merged
            )
        } else {
            "已在所选文件夹初始化端到端加密同步库".into()
        };
        if remaining_conflicts > 0 {
            msg.push_str(&format!(
                "；另有 {remaining_conflicts} 份有效冲突副本待下次同步继续合并"
            ));
        }
        if failed_conflicts > 0 {
            msg.push_str(&format!("；跳过 {failed_conflicts} 份损坏或口令不匹配的冲突副本"));
        }
        return Ok(E2eeSyncReport {
            ok: true,
            transport: "folder".into(),
            target: canonical.display().to_string(),
            remote_found,
            settings_updated,
            prefs_merged,
            phrases_total: local.custom_phrases.len(),
            freq_entries: local.user_freq.len(),
            bigram_entries: local.user_bigrams.len(),
            conflicts_merged,
            synced_at_ms: now_ms,
            message: msg,
        });
    }
    Err("同步文件夹并发冲突，请稍后重试".into())
}

/// R2-25 + R3-27: Strict RFC 9110 §8.8.3 strong entity-tag parser (`"` + etagc* + `"`,
/// where `etagc = %x21 / %x23-7E / %x80-FF` — explicitly rejects `0x20` space, `"`, `W/`, `*`, CR/LF!).
pub fn is_strong_etag(tag: &str) -> bool {
    let t = tag.trim();
    let bytes = t.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'"' || bytes[bytes.len() - 1] != b'"' {
        return false;
    }
    let inner = &bytes[1..bytes.len() - 1];
    inner
        .iter()
        .all(|&b| b == 0x21 || (0x23..=0x7E).contains(&b) || b >= 0x80)
}

async fn try_webdav_lock(
    client: &reqwest::Client,
    vault_url: &str,
    user_trim: &str,
    password: &str,
) -> Option<String> {
    let lock_method = reqwest::Method::from_bytes(b"LOCK").ok()?;
    let body = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
        <D:lockinfo xmlns:D=\"DAV:\">\
        <D:lockscope><D:exclusive/></D:lockscope>\
        <D:locktype><D:write/></D:locktype>\
        </D:lockinfo>";
    let mut req = client
        .request(lock_method, vault_url)
        .header("Timeout", "Second-60")
        .header("Depth", "0")
        .header(reqwest::header::CONTENT_TYPE, "application/xml; charset=utf-8")
        .body(body);
    if !user_trim.is_empty() {
        req = req.basic_auth(user_trim, Some(password));
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    if let Some(tok) = resp
        .headers()
        .get("Lock-Token")
        .and_then(|v| v.to_str().ok())
    {
        let trimmed = tok.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    let text = String::from_utf8(read_http_body_bounded(resp, 16 * 1024).await.ok()?).ok()?;
    let start = text.find("opaquelocktoken:")?;
    let rest = &text[start..];
    let end = rest.find('<').unwrap_or(rest.len());
    Some(format!("<{}>", rest[..end].trim()))
}

async fn webdav_unlock(
    client: &reqwest::Client,
    vault_url: &str,
    user_trim: &str,
    password: &str,
    lock_token: &str,
) {
    if let Ok(unlock_method) = reqwest::Method::from_bytes(b"UNLOCK") {
        let mut req = client
            .request(unlock_method, vault_url)
            .header("Lock-Token", lock_token);
        if !user_trim.is_empty() {
            req = req.basic_auth(user_trim, Some(password));
        }
        let _ = req.send().await;
    }
}

/// Transport 2: Zero-Account E2EE WebDAV Sync (Jianguoyun / Nextcloud / Synology / fnOS NAS).
/// NET01 + NET04: Enforces `If-None-Match: *` on create, strong `If-Match` ETag or RFC 4918 `LOCK` on update,
/// rejects URL credentials, and strips sensitive URL parts from reports/errors.
pub async fn sync_webdav_vault(
    base_url: &str,
    username: &str,
    password: &str,
    cred_origin: &str,
    passphrase: &str,
    allow_webdav_lan_http: bool,
    local: &mut E2eeSyncPayloadV1,
    sync_settings: bool,
    sync_prefs: bool,
    sync_userdb: bool,
) -> Result<E2eeSyncReport, String> {
    sync_webdav_vault_with_guard(
        base_url,
        username,
        password,
        cred_origin,
        passphrase,
        allow_webdav_lan_http,
        local,
        sync_settings,
        sync_prefs,
        sync_userdb,
        None,
    )
    .await
}

pub async fn sync_webdav_vault_with_guard(
    base_url: &str,
    username: &str,
    password: &str,
    cred_origin: &str,
    passphrase: &str,
    allow_webdav_lan_http: bool,
    local: &mut E2eeSyncPayloadV1,
    sync_settings: bool,
    sync_prefs: bool,
    sync_userdb: bool,
    pre_write_guard: Option<&(dyn Fn() -> Result<(), String> + Sync)>,
) -> Result<E2eeSyncReport, String> {
    sync_webdav_vault_with_guard_ex(
        base_url,
        username,
        password,
        cred_origin,
        passphrase,
        allow_webdav_lan_http,
        local,
        sync_settings,
        sync_prefs,
        sync_userdb,
        pre_write_guard,
        None,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn sync_webdav_vault_with_guard_ex(
    base_url: &str,
    username: &str,
    password: &str,
    cred_origin: &str,
    passphrase: &str,
    allow_webdav_lan_http: bool,
    local: &mut E2eeSyncPayloadV1,
    sync_settings: bool,
    sync_prefs: bool,
    sync_userdb: bool,
    pre_write_guard: Option<&(dyn Fn() -> Result<(), String> + Sync)>,
    cancel_token: Option<&E2eeCancelToken>,
) -> Result<E2eeSyncReport, String> {
    sync_webdav_vault_with_guards(
        base_url,
        username,
        password,
        cred_origin,
        passphrase,
        allow_webdav_lan_http,
        local,
        sync_settings,
        sync_prefs,
        sync_userdb,
        pre_write_guard,
        None,
        cancel_token,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn sync_webdav_vault_with_guards(
    base_url: &str,
    username: &str,
    password: &str,
    cred_origin: &str,
    passphrase: &str,
    allow_webdav_lan_http: bool,
    local: &mut E2eeSyncPayloadV1,
    sync_settings: bool,
    sync_prefs: bool,
    sync_userdb: bool,
    pre_write_guard: Option<&(dyn Fn() -> Result<(), String> + Sync)>,
    commit_guard: Option<&E2eeCommitGuard<'_>>,
    cancel_token: Option<&E2eeCancelToken>,
) -> Result<E2eeSyncReport, String> {
    let user_trim = username.trim();
    if user_trim.is_empty() && !password.is_empty() {
        return Err("WebDAV 用户名不能为空（不允许仅填写密码的残缺凭据）".into());
    }
    let has_creds = !user_trim.is_empty() || !password.is_empty();
    let base = validate_webdav_http_url(base_url, has_creds, allow_webdav_lan_http)?;
    if has_creds && !cred_origin.trim().is_empty() {
        let target_origin = url_origin(&base);
        if !target_origin.is_empty() && target_origin != cred_origin.trim().to_ascii_lowercase() {
            return Err("WebDAV 服务器地址已变更为新站点，请重新输入新站点的用户名与应用密码".into());
        }
    }
    let vault_url = if base.ends_with(".xye2") {
        base.clone()
    } else {
        format!("{base}/{E2EE_VAULT_FILENAME}")
    };
    let display_target = sanitize_url_for_display(&vault_url);
    let client = build_e2ee_http_client();

    let orig_local = local.clone();

    for attempt in 0..3 {
        // R5-02: Re-verify live authorization BEFORE sending any authenticated WebDAV GET!
        if let Some(guard) = pre_write_guard {
            guard()?;
        }
        // R4-12: Start EVERY retry cleanly from `orig_local` so 412 -> 404 NEVER re-uploads stale state!
        let mut working_local = orig_local.clone();
        let mut remote_found = false;
        let mut settings_updated = false;
        let mut prefs_merged = 0usize;

        let mut get_req = client.get(&vault_url);
        if !user_trim.is_empty() {
            get_req = get_req.basic_auth(user_trim, Some(password));
        }
        let resp = run_cancellable(cancel_token, get_req.send())
            .await?
            .map_err(|e| format!("连接 WebDAV 失败: {}", sanitize_reqwest_err(&e)))?;
        let status = resp.status();
        let raw_etag = resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string());
        let strong_etag = raw_etag.filter(|t| is_strong_etag(t));

        let mut lock_token: Option<String> = None;
        let is_create: bool;

        if status.is_success() {
            is_create = false;
            if strong_etag.is_none() {
                // R6-03: Re-verify live authorization BEFORE acquiring authenticated WebDAV LOCK!
                if let Some(guard) = pre_write_guard {
                    guard()?;
                }
                // NET01: Existing remote file lacks a strong ETag -> acquire RFC 4918 LOCK and re-GET!
                let tok = run_cancellable(
                    cancel_token,
                    try_webdav_lock(&client, &vault_url, user_trim, password),
                )
                .await?
                .ok_or_else(|| {
                    "WebDAV 服务器未提供强 ETag 且不支持 LOCK 并发锁，为防并发覆盖已中止同步"
                        .to_string()
                })?;
                lock_token = Some(tok);
                // R6-03: Re-verify live authorization AFTER LOCK and BEFORE sending authenticated re-GET!
                if let Some(guard) = pre_write_guard {
                    if let Err(e) = guard() {
                        if let Some(ref t) = lock_token {
                            webdav_unlock(&client, &vault_url, user_trim, password, t).await;
                        }
                        return Err(e);
                    }
                }
                // Re-GET under exclusive lock so merge sees exact locked version
                let mut re_get = client.get(&vault_url);
                if !user_trim.is_empty() {
                    re_get = re_get.basic_auth(user_trim, Some(password));
                }
                let re_resp = match run_cancellable(cancel_token, re_get.send()).await {
                    Ok(Ok(r)) if r.status().is_success() => r,
                    Ok(Ok(r)) => {
                        if let Some(ref t) = lock_token {
                            webdav_unlock(&client, &vault_url, user_trim, password, t).await;
                        }
                        return Err(format!("WebDAV 加锁后重读异常 (HTTP {})", r.status().as_u16()));
                    }
                    Ok(Err(e)) => {
                        if let Some(ref t) = lock_token {
                            webdav_unlock(&client, &vault_url, user_trim, password, t).await;
                        }
                        return Err(format!("WebDAV 加锁后重读失败: {}", sanitize_reqwest_err(&e)));
                    }
                    Err(cancel_err) => {
                        if let Some(ref t) = lock_token {
                            webdav_unlock(&client, &vault_url, user_trim, password, t).await;
                        }
                        return Err(cancel_err);
                    }
                };
                let bytes = match run_cancellable(
                    cancel_token,
                    read_http_body_bounded(re_resp, MAX_E2EE_BLOB_BYTES),
                )
                .await
                {
                    Ok(Ok(b)) => b,
                    Ok(Err(e)) | Err(e) => {
                        if let Some(ref t) = lock_token {
                            webdav_unlock(&client, &vault_url, user_trim, password, t).await;
                        }
                        return Err(e);
                    }
                };
                let remote = match open_payload(&bytes, passphrase) {
                    Ok(r) => r,
                    Err(e) => {
                        if let Some(ref t) = lock_token {
                            webdav_unlock(&client, &vault_url, user_trim, password, t).await;
                        }
                        return Err(e);
                    }
                };
                let (su, pm) = match merge_payloads(
                    &mut working_local,
                    &remote,
                    sync_settings,
                    sync_prefs,
                    sync_userdb,
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        if let Some(ref t) = lock_token {
                            webdav_unlock(&client, &vault_url, user_trim, password, t).await;
                        }
                        return Err(e);
                    }
                };
                settings_updated |= su;
                prefs_merged += pm;
                remote_found = true;
            } else {
                let bytes = run_cancellable(
                    cancel_token,
                    read_http_body_bounded(resp, MAX_E2EE_BLOB_BYTES),
                )
                .await??;
                let remote = open_payload(&bytes, passphrase)?;
                let (su, pm) = merge_payloads(
                    &mut working_local,
                    &remote,
                    sync_settings,
                    sync_prefs,
                    sync_userdb,
                )?;
                settings_updated |= su;
                prefs_merged += pm;
                remote_found = true;
            }
        } else if status.as_u16() == 404 {
            is_create = true;
            // R10-08: First WebDAV vault creation MUST still filter local clear watermark, tombstones & sensitive keys!
            let empty_remote = E2eeSyncPayloadV1 {
                has_settings: false,
                has_prefs: false,
                has_userdb: false,
                ..E2eeSyncPayloadV1::default()
            };
            if let Err(e) =
                merge_payloads(&mut working_local, &empty_remote, sync_settings, sync_prefs, sync_userdb)
            {
                if let Some(ref t) = lock_token {
                    webdav_unlock(&client, &vault_url, user_trim, password, t).await;
                }
                return Err(e);
            }
        } else if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(format!(
                "WebDAV 认证失败 ({})，请检查用户名与应用密码",
                status.as_u16()
            ));
        } else {
            return Err(format!("WebDAV 读取异常 (HTTP {})", status.as_u16()));
        }

        let sealed = match seal_payload(&working_local, passphrase) {
            Ok(b) => b,
            Err(e) => {
                if let Some(ref t) = lock_token {
                    webdav_unlock(&client, &vault_url, user_trim, password, t).await;
                }
                return Err(e);
            }
        };
        // R3-03 + R4-01 + R25-01: Re-verify live authorization AND hold Level-2 upload lock across WebDAV PUT!
        let _upload_commit_guard = if let Some(cguard) = commit_guard {
            match cguard() {
                Ok(g) => g,
                Err(e) => {
                    if let Some(ref t) = lock_token {
                        webdav_unlock(&client, &vault_url, user_trim, password, t).await;
                    }
                    return Err(e);
                }
            }
        } else {
            if let Some(guard) = pre_write_guard {
                if let Err(e) = guard() {
                    if let Some(ref t) = lock_token {
                        webdav_unlock(&client, &vault_url, user_trim, password, t).await;
                    }
                    return Err(e);
                }
            }
            None
        };
        let mut put_req = client
            .put(&vault_url)
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(sealed);
        if !user_trim.is_empty() {
            put_req = put_req.basic_auth(user_trim, Some(password));
        }
        if is_create {
            put_req = put_req.header(reqwest::header::IF_NONE_MATCH, "*");
        } else if let Some(ref tag) = strong_etag {
            put_req = put_req.header(reqwest::header::IF_MATCH, tag);
        } else if let Some(ref tok) = lock_token {
            put_req = put_req.header("If", format!("({tok})"));
        }
        let put_res = run_cancellable(cancel_token, put_req.send()).await;
        drop(_upload_commit_guard);
        let put_res = match put_res {
            Ok(r) => r,
            Err(cancel_err) => {
                if let Some(ref tok) = lock_token {
                    webdav_unlock(&client, &vault_url, user_trim, password, tok).await;
                }
                return Err(cancel_err);
            }
        };
        if let Some(ref tok) = lock_token {
            webdav_unlock(&client, &vault_url, user_trim, password, tok).await;
        }
        let put_resp =
            put_res.map_err(|e| format!("上传 WebDAV 同步文件失败: {}", sanitize_reqwest_err(&e)))?;
        let p_status = put_resp.status();
        if p_status.is_success() {
            *local = working_local;
            let now_ms = chrono::Utc::now().timestamp_millis();
            return Ok(E2eeSyncReport {
                ok: true,
                transport: "webdav".into(),
                target: display_target,
                remote_found,
                settings_updated,
                prefs_merged,
                phrases_total: local.custom_phrases.len(),
                freq_entries: local.user_freq.len(),
                bigram_entries: local.user_bigrams.len(),
                conflicts_merged: attempt,
                synced_at_ms: now_ms,
                message: if remote_found {
                    format!("WebDAV E2EE 双向同步完成（{} 词频）", local.user_freq.len())
                } else {
                    "已在 WebDAV 初始化端到端加密同步库".into()
                },
            });
        }
        if (p_status.as_u16() == 412 || p_status.as_u16() == 423) && attempt < 2 {
            continue;
        }
        return Err(format!("WebDAV 写入失败 (HTTP {})", p_status.as_u16()));
    }
    Err("WebDAV 并发冲突，请稍后重试".into())
}

/// Probe a WebDAV endpoint without modifying any remote files.
pub async fn test_webdav_endpoint(
    base_url: &str,
    username: &str,
    password: &str,
    cred_origin: &str,
    allow_webdav_lan_http: bool,
) -> Result<String, String> {
    test_webdav_endpoint_with_guard(
        base_url,
        username,
        password,
        cred_origin,
        allow_webdav_lan_http,
        None,
    )
    .await
}

/// R6-05: Probe a WebDAV endpoint while re-verifying live authorization immediately before sending OPTIONS.
pub async fn test_webdav_endpoint_with_guard(
    base_url: &str,
    username: &str,
    password: &str,
    cred_origin: &str,
    allow_webdav_lan_http: bool,
    pre_send_guard: Option<&(dyn Fn() -> Result<(), String> + Sync)>,
) -> Result<String, String> {
    let user_trim = username.trim();
    if user_trim.is_empty() && !password.is_empty() {
        return Err("WebDAV 用户名不能为空（不允许仅填写密码的残缺凭据）".into());
    }
    let has_creds = !user_trim.is_empty() || !password.is_empty();
    let base = validate_webdav_http_url(base_url, has_creds, allow_webdav_lan_http)?;
    if has_creds && !cred_origin.trim().is_empty() {
        let target_origin = url_origin(&base);
        if !target_origin.is_empty() && target_origin != cred_origin.trim().to_ascii_lowercase() {
            return Err("WebDAV 服务器地址已变更为新站点，请重新输入新站点的用户名与应用密码".into());
        }
    }
    if let Some(guard) = pre_send_guard {
        guard()?;
    }
    let client = build_e2ee_http_client();
    let mut req = client.request(reqwest::Method::OPTIONS, &base);
    if !user_trim.is_empty() {
        req = req.basic_auth(user_trim, Some(password));
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("无法连接 WebDAV 节点: {}", sanitize_reqwest_err(&e)))?;
    let code = resp.status().as_u16();
    if code == 401 || code == 403 {
        return Err(format!("认证失败 (HTTP {code})，请检查用户名/应用密码"));
    }
    if (200..400).contains(&code) || code == 405 {
        return Ok(format!("WebDAV 连接正常 (HTTP {code})"));
    }
    Err(format!("WebDAV 返回状态 HTTP {code}"))
}

async fn fetch_lan_challenge(client: &reqwest::Client, base: &str) -> Result<String, String> {
    let resp = client
        .get(format!("{base}/xye2/challenge"))
        .send()
        .await
        .map_err(|e| format!("连接局域网同步节点获取挑战码失败: {}", sanitize_reqwest_err(&e)))?;
    if !resp.status().is_success() {
        return Err(format!(
            "局域网同步节点不支持挑战握手 (HTTP {})",
            resp.status().as_u16()
        ));
    }
    let body = read_http_body_bounded(resp, 4096).await?;
    #[derive(Deserialize)]
    struct ChallengeResp {
        nonce: String,
    }
    let parsed: ChallengeResp = serde_json::from_slice(&body)
        .map_err(|_| "局域网同步节点挑战响应格式无效".to_string())?;
    if parsed.nonce.len() < 16 || parsed.nonce.len() > 64 {
        return Err("局域网同步节点返回的挑战随机数长度异常".into());
    }
    Ok(parsed.nonce)
}

/// Transport 3: Zero-Account LAN Direct Peer E2EE Sync (`GET /xye2/challenge` + header pre-auth
/// HMAC-SHA256 `GET/PUT /xye2/blob` with strict `If-None-Match: *` create & `If-Match` update CAS).
pub async fn sync_lan_peer_vault(
    peer_url: &str,
    passphrase: &str,
    allow_lan_http: bool,
    local: &mut E2eeSyncPayloadV1,
    sync_settings: bool,
    sync_prefs: bool,
    sync_userdb: bool,
) -> Result<E2eeSyncReport, String> {
    sync_lan_peer_vault_with_guard(
        peer_url,
        passphrase,
        allow_lan_http,
        local,
        sync_settings,
        sync_prefs,
        sync_userdb,
        None,
    )
    .await
}

pub async fn sync_lan_peer_vault_with_guard(
    peer_url: &str,
    passphrase: &str,
    allow_lan_http: bool,
    local: &mut E2eeSyncPayloadV1,
    sync_settings: bool,
    sync_prefs: bool,
    sync_userdb: bool,
    pre_write_guard: Option<&(dyn Fn() -> Result<(), String> + Sync)>,
) -> Result<E2eeSyncReport, String> {
    sync_lan_peer_vault_with_guard_ex(
        peer_url,
        passphrase,
        allow_lan_http,
        local,
        sync_settings,
        sync_prefs,
        sync_userdb,
        pre_write_guard,
        None,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn sync_lan_peer_vault_with_guard_ex(
    peer_url: &str,
    passphrase: &str,
    allow_lan_http: bool,
    local: &mut E2eeSyncPayloadV1,
    sync_settings: bool,
    sync_prefs: bool,
    sync_userdb: bool,
    pre_write_guard: Option<&(dyn Fn() -> Result<(), String> + Sync)>,
    cancel_token: Option<&E2eeCancelToken>,
) -> Result<E2eeSyncReport, String> {
    sync_lan_peer_vault_with_guards(
        peer_url,
        passphrase,
        allow_lan_http,
        local,
        sync_settings,
        sync_prefs,
        sync_userdb,
        pre_write_guard,
        None,
        cancel_token,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn sync_lan_peer_vault_with_guards(
    peer_url: &str,
    passphrase: &str,
    allow_lan_http: bool,
    local: &mut E2eeSyncPayloadV1,
    sync_settings: bool,
    sync_prefs: bool,
    sync_userdb: bool,
    pre_write_guard: Option<&(dyn Fn() -> Result<(), String> + Sync)>,
    commit_guard: Option<&E2eeCommitGuard<'_>>,
    cancel_token: Option<&E2eeCancelToken>,
) -> Result<E2eeSyncReport, String> {
    let base = validate_e2ee_http_url(peer_url, allow_lan_http)?;
    let blob_url = format!("{base}/xye2/blob");
    let display_target = sanitize_url_for_display(&blob_url);
    let auth_key = derive_lan_auth_key(passphrase)?;
    let client = build_e2ee_http_client();

    let orig_local = local.clone();
    let empty_hash = sha256_hex(&[]);

    for attempt in 0..3 {
        // R5-02: Re-verify live authorization BEFORE contacting LAN peer or sending HMAC GET!
        if let Some(guard) = pre_write_guard {
            guard()?;
        }
        // R4-12: Start EVERY LAN retry cleanly from `orig_local` so 412 -> 404 NEVER re-uploads stale state!
        let mut working_local = orig_local.clone();
        let mut remote_found = false;
        let mut settings_updated = false;
        let mut prefs_merged = 0usize;

        let get_nonce = run_cancellable(cancel_token, fetch_lan_challenge(&client, &base)).await??;
        // R6-04: Re-verify live authorization AFTER challenge wait and BEFORE sending signed LAN GET!
        if let Some(guard) = pre_write_guard {
            guard()?;
        }
        let get_sig =
            compute_lan_request_hmac(&auth_key, "GET", "/xye2/blob", &get_nonce, 0, &empty_hash);
        let resp = run_cancellable(
            cancel_token,
            client
                .get(&blob_url)
                .header("X-XingYu-Nonce", &get_nonce)
                .header("X-XingYu-Auth", &get_sig)
                .header("X-XingYu-Body-Sha256", &empty_hash)
                .send(),
        )
        .await?
        .map_err(|e| format!("连接局域网同步节点失败: {}", sanitize_reqwest_err(&e)))?;
        let code = resp.status().as_u16();
        let etag = resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|t| is_strong_etag(t));

        let is_create: bool;
        if code == 200 {
            is_create = false;
            if etag.is_none() {
                return Err("局域网同步节点未返回 ETag 版本标记，已中止写入以防覆盖".into());
            }
            let bytes = run_cancellable(
                cancel_token,
                read_http_body_bounded(resp, MAX_E2EE_BLOB_BYTES),
            )
            .await??;
            let remote = open_payload(&bytes, passphrase)?;
            let (su, pm) = merge_payloads(
                &mut working_local,
                &remote,
                sync_settings,
                sync_prefs,
                sync_userdb,
            )?;
            settings_updated |= su;
            prefs_merged += pm;
            remote_found = true;
        } else if code == 404 {
            is_create = true;
            // R10-08: First LAN vault creation MUST still filter local clear watermark, tombstones & sensitive keys!
            let empty_remote = E2eeSyncPayloadV1 {
                has_settings: false,
                has_prefs: false,
                has_userdb: false,
                ..E2eeSyncPayloadV1::default()
            };
            let _ = merge_payloads(&mut working_local, &empty_remote, sync_settings, sync_prefs, sync_userdb)?;
        } else if code == 401 || code == 403 {
            return Err("局域网同步节点校验失败：两端加密口令不一致".into());
        } else {
            return Err(format!("局域网同步节点返回异常 HTTP {code}"));
        }

        let sealed = seal_payload(&working_local, passphrase)?;
        let body_hash = sha256_hex(&sealed);
        let body_len = sealed.len();
        // R6-04: Re-verify live authorization BEFORE requesting 2nd LAN challenge as well!
        if let Some(guard) = pre_write_guard {
            guard()?;
        }
        let put_nonce = run_cancellable(cancel_token, fetch_lan_challenge(&client, &base)).await??;
        let put_sig = compute_lan_request_hmac(
            &auth_key,
            "PUT",
            "/xye2/blob",
            &put_nonce,
            body_len,
            &body_hash,
        );
        // R3-03 + R4-01 + R25-01: Re-verify live authorization AND hold Level-2 upload lock across LAN PUT!
        let _upload_commit_guard = if let Some(cguard) = commit_guard {
            cguard()?
        } else {
            if let Some(guard) = pre_write_guard {
                guard()?;
            }
            None
        };
        let mut put_req = client
            .put(&blob_url)
            .header("X-XingYu-Nonce", &put_nonce)
            .header("X-XingYu-Auth", &put_sig)
            .header("X-XingYu-Body-Sha256", &body_hash)
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(sealed);
        if is_create {
            put_req = put_req.header(reqwest::header::IF_NONE_MATCH, "*");
        } else if let Some(ref tag) = etag {
            put_req = put_req.header(reqwest::header::IF_MATCH, tag);
        }
        let put_res = run_cancellable(cancel_token, put_req.send()).await;
        drop(_upload_commit_guard);
        let put_resp = put_res?
            .map_err(|e| format!("推送局域网加密同步数据失败: {}", sanitize_reqwest_err(&e)))?;
        let p_code = put_resp.status().as_u16();
        if (200..300).contains(&p_code) {
            *local = working_local;
            let now_ms = chrono::Utc::now().timestamp_millis();
            return Ok(E2eeSyncReport {
                ok: true,
                transport: "lan".into(),
                target: display_target,
                remote_found,
                settings_updated,
                prefs_merged,
                phrases_total: local.custom_phrases.len(),
                freq_entries: local.user_freq.len(),
                bigram_entries: local.user_bigrams.len(),
                conflicts_merged: attempt,
                synced_at_ms: now_ms,
                message: "局域网 E2EE 点对点同步完成".into(),
            });
        }
        if p_code == 412 && attempt < 2 {
            continue;
        }
        return Err(format!("局域网同步节点写入失败 (HTTP {p_code})"));
    }
    Err("局域网同步并发冲突，请稍后重试".into())
}

struct LanRelayState {
    vault_file: PathBuf,
    auth_key: Zeroizing<[u8; 32]>,
    nonces: Mutex<HashMap<String, Instant>>,
    vault_io_lock: Arc<tokio::sync::Mutex<()>>,
    /// NET03: Global bounded RAM budget across all concurrent authenticated PUT bodies (24 MiB max).
    body_mem_sem: Arc<Semaphore>,
    /// R7-07: Optional live disk authorization guard re-checked on EVERY incoming request & write
    /// so another Studio instance disabling LAN mode or rotating passphrase immediately blocks old listeners!
    auth_guard: Option<Arc<dyn Fn() -> Result<(), String> + Send + Sync>>,
    /// R26-02 + R27-06: Optional `data_dir` for Level-2b `lan_relay_write.lock` guarding every inbound
    /// PUT final write (disjoint from Level-2a `upload_lock` so local loopback & mutual A<->B pushes never deadlock!).
    lock_data_dir: Option<PathBuf>,
    /// R27-07: One-shot listener revocation notifier triggered when `auth_guard` detects revoked auth/epoch
    /// so an outdated Studio listener immediately closes its socket instead of reviving later!
    revoked_notify: Arc<tokio::sync::Notify>,
    /// R29-11: Immediate listener shutdown flag checked atomically inside blocking GET/PUT tasks so
    /// manual stop or auth revocation aborts in-flight blocking writes even if Tokio drops the outer future!
    shutdown_flag: Arc<std::sync::atomic::AtomicBool>,
    /// R30-11: Tracks all in-flight blocking GET/PUT tasks so `serve_lan_e2ee_relay_on` awaits their
    /// exit before returning (guaranteeing no old generation task can write after shutdown returns!).
    io_drain_sem: Arc<Semaphore>,
}

/// R31-15: Canonicalize the deepest existing ancestor directory and append remaining path components
/// so relative vs absolute paths to a not-yet-created vault ALWAYS resolve to the exact same lock key!
fn canonical_path_key(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(path)
    } else {
        path.to_path_buf()
    };
    if let Ok(c) = std::fs::canonicalize(&abs) {
        return c;
    }
    let mut cur = abs.as_path();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    while let Some(name) = cur.file_name() {
        tail.push(name.to_os_string());
        match cur.parent() {
            Some(parent) => {
                cur = parent;
                if let Ok(mut canon) = std::fs::canonicalize(cur) {
                    for seg in tail.into_iter().rev() {
                        canon.push(seg);
                    }
                    return canon;
                }
            }
            None => break,
        }
    }
    abs
}

/// R30-11 + R31-15: Process-global per-vault mutex shared across ALL generations of `serve_lan_e2ee_relay`
/// so a restarting listener on the same `vault_file` (whether relative or absolute, before or after first
/// file creation!) strictly serializes ETag CAS & atomic writes!
fn lan_vault_commit_lock(vault_file: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    let map = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let key = canonical_path_key(vault_file);
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    Arc::clone(guard.entry(key).or_insert_with(|| Arc::new(Mutex::new(()))))
}

impl LanRelayState {
    fn issue_nonce(&self) -> Result<String, ()> {
        let mut raw = [0u8; 16];
        SystemRandom::new().fill(&mut raw).map_err(|_| ())?;
        let nonce = hex_encode(&raw);
        let now = Instant::now();
        let mut map = self.nonces.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, ts| now.duration_since(*ts).as_secs() < LAN_NONCE_TTL_SECS);
        if map.len() >= MAX_LAN_PENDING_NONCES {
            // Evict oldest nonce so bounded memory is guaranteed
            if let Some(oldest_k) = map
                .iter()
                .min_by_key(|(_, ts)| *ts)
                .map(|(k, _)| k.clone())
            {
                map.remove(&oldest_k);
            }
        }
        map.insert(nonce.clone(), now);
        Ok(nonce)
    }

    fn consume_nonce(&self, nonce: &str) -> bool {
        let now = Instant::now();
        let mut map = self.nonces.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, ts| now.duration_since(*ts).as_secs() < LAN_NONCE_TTL_SECS);
        map.remove(nonce.trim()).is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LanPutCommitState {
    Pending,
    Committed,
    TimedOut,
}

/// Hardened authenticated LAN E2EE ciphertext relay listener:
/// - `GET /xye2/health`
/// - `GET /xye2/challenge` (single-use 30s TTL random nonce)
/// - `GET/PUT /xye2/blob` (Argon2id-derived HMAC-SHA256 challenge-response auth + ETag/If-Match CAS)
pub struct LanE2eeRelayHandle {
    shutdown_tx: Option<tokio::sync::oneshot::Sender<()>>,
    join_handle: Option<std::thread::JoinHandle<()>>,
    alive: Arc<std::sync::atomic::AtomicBool>,
    shutdown_flag: Arc<std::sync::atomic::AtomicBool>,
    start_disk_rev: u64,
}

impl LanE2eeRelayHandle {
    pub fn start_background(
        bind_addr: String,
        vault_file: PathBuf,
        passphrase: &str,
    ) -> Result<Self, String> {
        Self::start_background_with_guard(bind_addr, vault_file, passphrase, None)
    }

    /// R7-07: Start LAN E2EE relay with a live disk authorization guard checked on every incoming request.
    pub fn start_background_with_guard(
        bind_addr: String,
        vault_file: PathBuf,
        passphrase: &str,
        auth_guard: Option<Arc<dyn Fn() -> Result<(), String> + Send + Sync>>,
    ) -> Result<Self, String> {
        Self::start_background_with_guard_and_lock_dir(
            bind_addr, vault_file, passphrase, auth_guard, None,
        )
    }

    /// R7-07 + R26-02 + R28-11 + R28-12: Start LAN E2EE relay with live disk authorization guard,
    /// Level-2b lock dir, thread-liveness tracking (`is_running`), and starting auth generation (`start_disk_rev`)!
    pub fn start_background_with_guard_and_lock_dir(
        bind_addr: String,
        vault_file: PathBuf,
        passphrase: &str,
        auth_guard: Option<Arc<dyn Fn() -> Result<(), String> + Send + Sync>>,
        lock_data_dir: Option<PathBuf>,
    ) -> Result<Self, String> {
        Self::start_background_with_guard_and_rev(
            bind_addr,
            vault_file,
            passphrase,
            auth_guard,
            lock_data_dir,
            0,
        )
    }

    pub fn start_background_with_guard_and_rev(
        bind_addr: String,
        vault_file: PathBuf,
        passphrase: &str,
        auth_guard: Option<Arc<dyn Fn() -> Result<(), String> + Send + Sync>>,
        lock_data_dir: Option<PathBuf>,
        start_disk_rev: u64,
    ) -> Result<Self, String> {
        let auth_key = derive_lan_auth_key(passphrase)?;
        let (tx, rx) = tokio::sync::oneshot::channel();
        let std_listener = std::net::TcpListener::bind(&bind_addr)
            .map_err(|e| format!("监听局域网同步端口 {bind_addr} 失败: {e}"))?;
        std_listener
            .set_nonblocking(true)
            .map_err(|e| format!("配置局域网监听 socket 失败: {e}"))?;
        let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let alive_thr = Arc::clone(&alive);
        let shutdown_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let shutdown_flag_thr = Arc::clone(&shutdown_flag);
        let jh = std::thread::Builder::new()
            .name("xingyu-lan-e2ee-relay".into())
            .spawn(move || {
                struct AliveReset(Arc<std::sync::atomic::AtomicBool>, Arc<std::sync::atomic::AtomicBool>);
                impl Drop for AliveReset {
                    fn drop(&mut self) {
                        self.1.store(true, std::sync::atomic::Ordering::Release);
                        self.0.store(false, std::sync::atomic::Ordering::SeqCst);
                    }
                }
                let _reset = AliveReset(alive_thr, Arc::clone(&shutdown_flag_thr));
                if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    rt.block_on(async move {
                        if let Ok(listener) = TcpListener::from_std(std_listener) {
                            let _ = serve_lan_e2ee_relay_on(
                                listener,
                                vault_file,
                                auth_key,
                                auth_guard,
                                lock_data_dir,
                                shutdown_flag_thr,
                                rx,
                            )
                            .await;
                        }
                    });
                }
            })
            .map_err(|e| format!("启动局域网中继线程失败: {e}"))?;
        Ok(Self {
            shutdown_tx: Some(tx),
            join_handle: Some(jh),
            alive,
            shutdown_flag,
            start_disk_rev,
        })
    }

    /// R28-11: True only while the background listener loop is still alive.
    pub fn is_running(&self) -> bool {
        self.alive.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// R28-12: Starting disk auth revision bound to this listener instance.
    pub fn start_disk_rev(&self) -> u64 {
        self.start_disk_rev
    }

    pub fn stop(&mut self) {
        self.shutdown_flag.store(true, std::sync::atomic::Ordering::Release);
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(jh) = self.join_handle.take() {
            let _ = jh.join();
        }
        self.alive.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

impl Drop for LanE2eeRelayHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub async fn serve_lan_e2ee_relay(
    bind_addr: &str,
    vault_file: PathBuf,
    passphrase: &str,
    shutdown: tokio::sync::oneshot::Receiver<()>,
) -> Result<(), String> {
    let auth_key = derive_lan_auth_key(passphrase)?;
    let listener = TcpListener::bind(bind_addr)
        .await
        .map_err(|e| format!("监听局域网同步端口 {bind_addr} 失败: {e}"))?;
    let shutdown_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    serve_lan_e2ee_relay_on(listener, vault_file, auth_key, None, None, shutdown_flag, shutdown).await
}

async fn serve_lan_e2ee_relay_on(
    listener: TcpListener,
    vault_file: PathBuf,
    auth_key: Zeroizing<[u8; 32]>,
    auth_guard: Option<Arc<dyn Fn() -> Result<(), String> + Send + Sync>>,
    lock_data_dir: Option<PathBuf>,
    shutdown_flag: Arc<std::sync::atomic::AtomicBool>,
    mut shutdown: tokio::sync::oneshot::Receiver<()>,
) -> Result<(), String> {
    let revoked_notify = Arc::new(tokio::sync::Notify::new());
    let io_drain_sem = Arc::new(Semaphore::new(MAX_LAN_CONCURRENT_CONNS));
    let state = Arc::new(LanRelayState {
        vault_file,
        auth_key,
        nonces: Mutex::new(HashMap::new()),
        vault_io_lock: Arc::new(tokio::sync::Mutex::new(())),
        body_mem_sem: Arc::new(Semaphore::new(MAX_LAN_TOTAL_BODY_BYTES)),
        auth_guard,
        lock_data_dir,
        revoked_notify: Arc::clone(&revoked_notify),
        shutdown_flag: Arc::clone(&shutdown_flag),
        io_drain_sem: Arc::clone(&io_drain_sem),
    });
    let sem = Arc::new(Semaphore::new(MAX_LAN_CONCURRENT_CONNS));
    let mut poll_interval = tokio::time::interval(Duration::from_secs(2));
    poll_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = &mut shutdown => break,
            _ = revoked_notify.notified() => break,
            _ = poll_interval.tick() => {
                // R27-07: Proactively detect cross-process LAN auth revocation and drop TCP listener cleanly!
                if let Some(ref g) = state.auth_guard {
                    if g().is_err() {
                        break;
                    }
                }
            }
            accept_res = listener.accept() => {
                let Ok((mut stream, _)) = accept_res else { continue; };
                if let Some(ref g) = state.auth_guard {
                    if g().is_err() {
                        let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                        break;
                    }
                }
                let Ok(permit) = sem.clone().try_acquire_owned() else {
                    let _ = stream.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                    continue;
                };
                let st = Arc::clone(&state);
                tokio::spawn(async move {
                    let _permit = permit;
                    let commit_state = Arc::new(Mutex::new(LanPutCommitState::Pending));
                    let conn_deadline = Instant::now() + Duration::from_secs(LAN_CONN_DEADLINE_SECS);
                    if tokio::time::timeout(
                        Duration::from_secs(LAN_CONN_DEADLINE_SECS),
                        handle_lan_http_conn(&mut stream, &st, Arc::clone(&commit_state), conn_deadline),
                    )
                    .await
                    .is_err()
                    {
                        let mut cs = commit_state.lock().unwrap_or_else(|e| e.into_inner());
                        if *cs == LanPutCommitState::Pending {
                            *cs = LanPutCommitState::TimedOut;
                        }
                    }
                });
            }
        }
    }
    drop(listener);
    shutdown_flag.store(true, std::sync::atomic::Ordering::Release);
    // R30-11: Wait for every in-flight blocking GET/PUT task to exit before returning from
    // `serve_lan_e2ee_relay` so a subsequent listener generation can NEVER race with a lingering write!
    let _ = io_drain_sem
        .acquire_many(MAX_LAN_CONCURRENT_CONNS as u32)
        .await;
    Ok(())
}

async fn handle_lan_http_conn(
    stream: &mut tokio::net::TcpStream,
    state: &LanRelayState,
    commit_state: Arc<Mutex<LanPutCommitState>>,
    conn_deadline: Instant,
) -> std::io::Result<()> {
    let mut head_buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 2048];
    let header_end;
    loop {
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut tmp))
            .await
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "header timeout"))??;
        if n == 0 {
            return Ok(());
        }
        head_buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = head_buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if head_buf.len() > 16384 {
            let _ = stream
                .write_all(b"HTTP/1.1 431 Request Header Fields Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
            return Ok(());
        }
    }

    let head_str = String::from_utf8_lossy(&head_buf[..header_end]);
    let mut lines = head_str.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");

    let mut content_len: usize = 0;
    let mut provided_nonce = String::new();
    let mut provided_auth = String::new();
    let mut provided_body_sha256 = String::new();
    let mut if_match: Option<String> = None;
    let mut if_none_match: Option<String> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            let vt = v.trim();
            if kl == "content-length" {
                content_len = vt.parse::<usize>().unwrap_or(0);
            } else if kl == "x-xingyu-nonce" {
                provided_nonce = vt.to_string();
            } else if kl == "x-xingyu-auth" {
                provided_auth = vt.to_string();
            } else if kl == "x-xingyu-body-sha256" {
                provided_body_sha256 = vt.to_ascii_lowercase();
            } else if kl == "if-match" {
                if_match = Some(vt.to_string());
            } else if kl == "if-none-match" {
                if_none_match = Some(vt.to_string());
            }
        }
    }

    // R7-07 + R27-07: Re-verify live on-disk LAN relay authorization on EVERY incoming connection BEFORE serving
    // health, challenge, GET, or PUT; if revoked, reject 403 AND shut down this stale listener!
    if let Some(ref guard) = state.auth_guard {
        if guard().is_err() {
            state.revoked_notify.notify_waiters();
            stream
                .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await?;
            return Ok(());
        }
    }

    if method == "GET" && path == "/xye2/health" {
        let body = b"{\"ok\":true,\"protocol\":\"xye2-v1\",\"auth\":\"argon2id-hmac-challenge\"}";
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(resp.as_bytes()).await?;
        stream.write_all(body).await?;
        return Ok(());
    }

    if method == "GET" && path == "/xye2/challenge" {
        let Ok(nonce) = state.issue_nonce() else {
            stream
                .write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await?;
            return Ok(());
        };
        let body = format!("{{\"nonce\":\"{nonce}\"}}");
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(resp.as_bytes()).await?;
        stream.write_all(body.as_bytes()).await?;
        return Ok(());
    }

    match (method, path) {
        ("GET", "/xye2/blob") => {
            let empty_hash = sha256_hex(&[]);
            if !state.consume_nonce(&provided_nonce)
                || !verify_lan_request_hmac(
                    &state.auth_key,
                    "GET",
                    "/xye2/blob",
                    &provided_nonce,
                    0,
                    &empty_hash,
                    &provided_auth,
                )
            {
                stream
                    .write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await?;
                return Ok(());
            }
            let _io_guard = state.vault_io_lock.lock().await;
            let Ok(io_drain_permit) = state.io_drain_sem.clone().acquire_owned().await else {
                stream
                    .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await?;
                return Ok(());
            };
            let vf = state.vault_file.clone();
            let auth_guard_get = state.auth_guard.clone();
            let lock_dir_get = state.lock_data_dir.clone();
            let revoked_get = Arc::clone(&state.revoked_notify);
            let shutdown_flag_get = Arc::clone(&state.shutdown_flag);
            let read_res = tokio::task::spawn_blocking(move || -> Result<Option<Vec<u8>>, u16> {
                let _io_drain_permit = io_drain_permit;
                let vault_mu = lan_vault_commit_lock(&vf);
                let _vault_guard = vault_mu.lock().unwrap_or_else(|e| e.into_inner());
                // R8-06 + R29-12 + R30-11: Acquire shared per-vault mutex + Level-2b `lan_relay_write.lock`
                // symmetrically on GET and re-verify live authorization + shutdown state INSIDE the lock!
                let _lan_guard = if let Some(ref ldir) = lock_dir_get {
                    Some(crate::settings::acquire_lan_relay_write_lock(ldir).map_err(|_| 503u16)?)
                } else {
                    None
                };
                if shutdown_flag_get.load(std::sync::atomic::Ordering::Acquire) {
                    return Err(403);
                }
                if let Some(ref g) = auth_guard_get {
                    if g().is_err() {
                        revoked_get.notify_waiters();
                        return Err(403);
                    }
                }
                if !vf.exists() {
                    return Ok(None);
                }
                read_file_bounded(&vf, MAX_E2EE_BLOB_BYTES)
                    .map(Some)
                    .map_err(|_| 500u16)
            })
            .await
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::Other, "join err"))?;

            match read_res {
                Ok(Some(bytes)) => {
                    let etag = blob_etag(&bytes);
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nETag: {etag}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        bytes.len()
                    );
                    stream.write_all(resp.as_bytes()).await?;
                    stream.write_all(&bytes).await?;
                }
                Ok(None) => {
                    stream
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await?;
                }
                Err(403) => {
                    stream
                        .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await?;
                }
                Err(_) => {
                    stream
                        .write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await?;
                }
            }
        }
        ("PUT", "/xye2/blob") => {
            // NET02: Require explicit create-only (`If-None-Match: *`) or conditional update (`If-Match`)
            let create_only = match (&if_none_match, &if_match) {
                (Some(inm), None) if inm.trim() == "*" => true,
                (None, Some(im)) if is_strong_etag(im) => false,
                _ => {
                    stream
                        .write_all(b"HTTP/1.1 428 Precondition Required\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await?;
                    return Ok(());
                }
            };
            if content_len < E2EE_HEADER_LEN + 16 || content_len > MAX_E2EE_BLOB_BYTES {
                stream
                    .write_all(b"HTTP/1.1 413 Payload Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await?;
                return Ok(());
            }
            // NET03: Verify nonce + header HMAC BEFORE allocating or reading ANY request body bytes!
            if provided_body_sha256.len() != 64
                || hex_decode(&provided_body_sha256).is_none()
                || !state.consume_nonce(&provided_nonce)
                || !verify_lan_request_hmac(
                    &state.auth_key,
                    "PUT",
                    "/xye2/blob",
                    &provided_nonce,
                    content_len,
                    &provided_body_sha256,
                    &provided_auth,
                )
            {
                stream
                    .write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await?;
                return Ok(());
            }

            // NET03 + R2-27: Acquire global body-RAM budget permit (<= 24 MiB total across all concurrent uploads),
            // allocate exact `content_len` capacity once (zero Vec doubling overshoot!), and move BOTH
            // `mem_permit` and `io_guard` into `spawn_blocking` so neither is released prematurely on timeout (R2-26)!
            let Ok(mem_permit) = state
                .body_mem_sem
                .clone()
                .try_acquire_many_owned(content_len as u32)
            else {
                stream
                    .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await?;
                return Ok(());
            };

            let mut body = Vec::with_capacity(content_len);
            let mut hasher = digest::Context::new(&digest::SHA256);
            let initial_slice = &head_buf[header_end..];
            let take_init = initial_slice.len().min(content_len);
            if take_init > 0 {
                body.extend_from_slice(&initial_slice[..take_init]);
                hasher.update(&initial_slice[..take_init]);
            }
            if body.len() >= 4 && &body[0..4] != E2EE_MAGIC {
                stream
                    .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await?;
                return Ok(());
            }
            while body.len() < content_len {
                let need = (content_len - body.len()).min(tmp.len());
                let n = stream.read(&mut tmp[..need]).await?;
                if n == 0 {
                    break;
                }
                body.extend_from_slice(&tmp[..n]);
                hasher.update(&tmp[..n]);
                if body.len() >= 4 && &body[0..4] != E2EE_MAGIC {
                    stream
                        .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await?;
                    return Ok(());
                }
            }
            if body.len() != content_len || &body[0..4] != E2EE_MAGIC {
                stream
                    .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await?;
                return Ok(());
            }
            let actual_hash = hex_encode(hasher.finish().as_ref());
            if actual_hash != provided_body_sha256 {
                stream
                    .write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await?;
                return Ok(());
            }

            let io_guard = state.vault_io_lock.clone().lock_owned().await;
            let Ok(io_drain_permit) = state.io_drain_sem.clone().acquire_owned().await else {
                stream
                    .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await?;
                return Ok(());
            };
            let vf = state.vault_file.clone();
            let req_if_match = if_match.clone();
            let auth_guard_put = state.auth_guard.clone();
            let lock_dir_put = state.lock_data_dir.clone();
            let commit_state_put = Arc::clone(&commit_state);
            let revoked_put = Arc::clone(&state.revoked_notify);
            let shutdown_flag_put = Arc::clone(&state.shutdown_flag);
            let write_res = tokio::task::spawn_blocking(move || -> Result<String, u16> {
                let _io_drain_permit = io_drain_permit;
                let _io_guard = io_guard;
                let _mem_permit = mem_permit;
                let vault_mu = lan_vault_commit_lock(&vf);
                let _vault_guard = vault_mu.lock().unwrap_or_else(|e| e.into_inner());
                // R8-06 + R26-02 + R27-06 + R28-08 + R29-11 + R30-11: Acquire shared per-vault mutex +
                // Level-2b `lan_relay_write.lock`, verify live `auth_guard` + ETag CAS, then hold
                // `commit_state` mutex atomically across BOTH deadline/shutdown check AND final write!
                let _lan_write_guard = if let Some(ref ldir) = lock_dir_put {
                    Some(crate::settings::acquire_lan_relay_write_lock(ldir).map_err(|_| 503u16)?)
                } else {
                    None
                };
                if shutdown_flag_put.load(std::sync::atomic::Ordering::Acquire)
                    || Instant::now() >= conn_deadline
                {
                    return Err(408);
                }
                if let Some(ref g) = auth_guard_put {
                    if g().is_err() {
                        revoked_put.notify_waiters();
                        return Err(403);
                    }
                }
                if create_only {
                    // NET02: Create-only MUST fail 412 if vault already exists inside critical section!
                    if vf.exists() {
                        return Err(412);
                    }
                } else {
                    let expected_etag = req_if_match.ok_or(428u16)?;
                    let cur_etag = if vf.exists() {
                        read_file_bounded(&vf, MAX_E2EE_BLOB_BYTES)
                            .ok()
                            .map(|b| blob_etag(&b))
                    } else {
                        None
                    };
                    if cur_etag.as_deref() != Some(expected_etag.as_str()) {
                        return Err(412);
                    }
                }
                let new_etag = blob_etag(&body);
                let mut cs = commit_state_put.lock().unwrap_or_else(|e| e.into_inner());
                if *cs != LanPutCommitState::Pending
                    || Instant::now() >= conn_deadline
                    || shutdown_flag_put.load(std::sync::atomic::Ordering::Acquire)
                {
                    if *cs == LanPutCommitState::Pending {
                        *cs = LanPutCommitState::TimedOut;
                    }
                    return Err(408);
                }
                *cs = LanPutCommitState::Committed;
                atomic_write_bytes(&vf, &body).map_err(|_| 500u16)?;
                drop(cs);
                Ok(new_etag)
            })
            .await
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::Other, "join err"))?;

            match write_res {
                Ok(new_etag) => {
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nETag: {new_etag}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    stream.write_all(resp.as_bytes()).await?;
                }
                Err(403) => {
                    stream
                        .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await?;
                }
                Err(412) => {
                    stream
                        .write_all(b"HTTP/1.1 412 Precondition Failed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await?;
                }
                Err(428) => {
                    stream
                        .write_all(b"HTTP/1.1 428 Precondition Required\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await?;
                }
                Err(_) => {
                    stream
                        .write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await?;
                }
            }
        }
        _ => {
            stream
                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_open_roundtrip_and_tamper_detection() {
        let mut p = E2eeSyncPayloadV1::default();
        p.updated_at_ms = 1_770_000_000_000;
        p.platform = "windows".into();
        p.user_freq.insert("星语输入法".into(), 12);

        let blob = seal_payload(&p, "correct-horse-battery-staple").expect("seal");
        assert_eq!(&blob[0..4], b"XYE2");

        let opened = open_payload(&blob, "correct-horse-battery-staple").expect("open");
        assert_eq!(opened.user_freq.get("星语输入法"), Some(&12));

        assert!(open_payload(&blob, "wrong-passphrase").is_err());

        let mut bad_hdr = blob.clone();
        bad_hdr[7] ^= 0x01;
        assert!(open_payload(&bad_hdr, "correct-horse-battery-staple").is_err());

        let mut bad_ct = blob.clone();
        let last = bad_ct.len() - 1;
        bad_ct[last] ^= 0xFF;
        assert!(open_payload(&bad_ct, "correct-horse-battery-staple").is_err());
    }

    #[test]
    fn crdt_merge_honors_forgotten_word_3field_bigrams_clear_watermark_and_phrase_readd() {
        // D03: 3-field bigram tombstone pruning ("cn\tprev\tnext")
        let mut dev_a = E2eeSyncPayloadV1::default();
        dev_a.updated_at_ms = 2_000;
        dev_a.userdb_updated_at_ms = 2_000;
        dev_a.user_freq.insert("好词".into(), 5);
        dev_a.user_evolution.word_days.insert("好词".into(), 20_500);
        dev_a.user_evolution.forgotten_words.insert("错词".into(), 20_500);
        dev_a.deleted_custom_phrases.insert("old\t旧短语".into(), 1_500);
        dev_a.deleted_custom_phrases.insert("readd\t复活词".into(), 1_500);

        let mut dev_b = E2eeSyncPayloadV1::default();
        dev_b.updated_at_ms = 1_900;
        dev_b.userdb_updated_at_ms = 1_900;
        dev_b.user_freq.insert("错词".into(), 99);
        dev_b.user_bigrams.insert("cn\t你好\t错词".into(), 77);
        dev_b.user_bigrams.insert("cn\t错词\t世界".into(), 55);
        dev_b.user_bigrams.insert("cn\t你好\t新词".into(), 12);
        dev_b.user_evolution.word_days.insert("错词".into(), 20_499);
        dev_b.user_freq.insert("新词".into(), 3);
        dev_b.user_evolution.word_days.insert("新词".into(), 20_500);
        // Old phrase (updated_at_ms=1000 <= 1500) must stay deleted; re-added phrase (updated_at_ms=2500 > 1500) must win!
        dev_b.custom_phrases.push(CustomPhraseEntry {
            abbr: "old".into(),
            rank: 1,
            text: "旧短语".into(),
            enabled: true,
            updated_at_ms: 1_000,
        });
        dev_b.custom_phrases.push(CustomPhraseEntry {
            abbr: "readd".into(),
            rank: 1,
            text: "复活词".into(),
            enabled: true,
            updated_at_ms: 2_500,
        });

        merge_payloads(&mut dev_a, &dev_b, true, true, true).unwrap();
        assert!(dev_a.user_freq.contains_key("好词"));
        assert!(dev_a.user_freq.contains_key("新词"));
        assert!(!dev_a.user_freq.contains_key("错词"));
        assert!(!dev_a.user_bigrams.contains_key("cn\t你好\t错词"));
        assert!(!dev_a.user_bigrams.contains_key("cn\t错词\t世界"));
        assert!(dev_a.user_bigrams.contains_key("cn\t你好\t新词"));
        assert!(!dev_a.custom_phrases.iter().any(|p| p.abbr == "old"));
        assert!(dev_a.custom_phrases.iter().any(|p| p.abbr == "readd"));

        // SYNC03: Offline device learned ONE new word AFTER clear -> old pre-clear words MUST vanish
        // while ONLY the post-clear new word survives!
        let mut cleared_remote = E2eeSyncPayloadV1::default();
        cleared_remote.updated_at_ms = 5_000;
        cleared_remote.userdb_updated_at_ms = 5_000;
        cleared_remote.cleared_at_ms = 5_000;
        cleared_remote.user_evolution.cleared_at_ms = 5_000;

        let mut offline_local = E2eeSyncPayloadV1::default();
        offline_local.updated_at_ms = 99_999;
        offline_local.userdb_updated_at_ms = 9_000; // File mtime refreshed by 1 post-clear word!
        offline_local.user_freq.insert("旧隐私词".into(), 42);
        offline_local.user_evolution.word_updated_ms.insert("旧隐私词".into(), 4_000);
        offline_local.user_freq.insert("清空后新词".into(), 1);
        offline_local.user_evolution.word_updated_ms.insert("清空后新词".into(), 9_000);
        offline_local.user_bigrams.insert("cn\t旧隐私词\t测试".into(), 9);
        offline_local.user_evolution.bigram_updated_ms.insert("cn\t旧隐私词\t测试".into(), 4_000);

        merge_payloads(&mut offline_local, &cleared_remote, true, true, true).unwrap();
        assert!(
            !offline_local.user_freq.contains_key("旧隐私词"),
            "pre-clear offline word must not resurrect even when file mtime advances"
        );
        assert_eq!(offline_local.user_freq.get("清空后新词"), Some(&1));
        assert!(offline_local.user_bigrams.is_empty());
        assert_eq!(offline_local.cleared_at_ms, 5_000);
    }

    #[test]
    fn sync01_disabled_categories_do_not_clobber_remote_and_sec01_sec02_net04_enforced() {
        // SEC01: 2 Chinese chars = 6 UTF-8 bytes must be rejected (< 4 chars!)
        assert!(!is_valid_e2ee_passphrase("中文"));
        assert!(is_valid_e2ee_passphrase("星语同步"));
        // NET04: embedded creds & query rejected
        assert!(validate_e2ee_http_url("https://user:pass@dav.example.com/dav", false).is_err());
        assert!(validate_e2ee_http_url("https://dav.example.com/dav?token=abc", false).is_err());
        assert_eq!(
            sanitize_url_for_display("https://user:secret@dav.example.com/dav/x.xye2?k=1#f"),
            "https://dav.example.com/dav/x.xye2"
        );
        // SEC02: english_default_apps scrubbed
        let mut s = XingYuSettings::default();
        s.app_compat.english_default_apps = vec!["code.exe".into()];
        assert!(scrub_settings_for_sync(&s).app_compat.english_default_apps.is_empty());
        // SYNC01: disabled category preserves remote data in vault
        let mut remote = E2eeSyncPayloadV1::default();
        remote.settings.updated_at_ms = 500;
        remote.settings.input.page_size = 9;
        remote.user_freq.insert("远端词".into(), 8);
        let mut local = E2eeSyncPayloadV1::default();
        local.has_settings = false;
        local.has_userdb = false;
        let (su, _) = merge_payloads(&mut local, &remote, false, true, false).unwrap();
        assert!(!su);
        assert_eq!(local.settings.input.page_size, 9);
        assert_eq!(local.user_freq.get("远端词"), Some(&8));
    }

    #[test]
    fn folder_sync_merges_two_devices_and_conflict_copy() {
        let dir = std::env::temp_dir().join(format!("xy_e2ee_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let pass = "xingyu-test-pass-2026";

        let mut pc = E2eeSyncPayloadV1::default();
        pc.updated_at_ms = 10_000;
        pc.userdb_updated_at_ms = 10_000;
        pc.user_freq.insert("星语".into(), 10);
        let rep1 = sync_folder_vault(&dir, pass, &mut pc, true, true, true).unwrap();
        assert!(!rep1.remote_found);

        let mut mac = E2eeSyncPayloadV1::default();
        mac.updated_at_ms = 11_000;
        mac.userdb_updated_at_ms = 11_000;
        mac.user_freq.insert("双拼".into(), 7);
        let conflict_blob = seal_payload(&mac, pass).unwrap();
        std::fs::write(
            dir.join("xingyu_e2ee_sync (MacBook conflict).xye2"),
            conflict_blob,
        )
        .unwrap();

        let mut phone = E2eeSyncPayloadV1::default();
        phone.updated_at_ms = 12_000;
        phone.userdb_updated_at_ms = 12_000;
        phone.user_freq.insert("触控".into(), 4);
        let rep2 = sync_folder_vault(&dir, pass, &mut phone, true, true, true).unwrap();
        assert!(rep2.remote_found);
        assert_eq!(rep2.conflicts_merged, 1);
        assert_eq!(phone.user_freq.get("星语"), Some(&10));
        assert_eq!(phone.user_freq.get("双拼"), Some(&7));
        assert_eq!(phone.user_freq.get("触控"), Some(&4));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lan_relay_challenge_hmac_and_wrong_passphrase_rejected() {
        let dir = std::env::temp_dir().join(format!("xy_lan_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let vf = dir.join(E2EE_VAULT_FILENAME);
        let pass = "lan-secret-pass-2026";

        // Pick an ephemeral free port
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        let mut relay =
            LanE2eeRelayHandle::start_background(format!("127.0.0.1:{port}"), vf, pass)
                .expect("start relay");

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let url = format!("http://127.0.0.1:{port}");

        let mut dev1 = E2eeSyncPayloadV1::default();
        dev1.updated_at_ms = 20_000;
        dev1.userdb_updated_at_ms = 20_000;
        dev1.user_freq.insert("局域网词".into(), 9);
        let rep1 = rt
            .block_on(sync_lan_peer_vault(
                &url, pass, false, &mut dev1, true, true, true,
            ))
            .expect("lan sync 1");
        assert!(!rep1.remote_found);

        // Wrong passphrase must fail challenge-response HMAC auth!
        let mut bad = E2eeSyncPayloadV1::default();
        let err = rt.block_on(sync_lan_peer_vault(
            &url,
            "wrong-lan-pass",
            false,
            &mut bad,
            true,
            true,
            true,
        ));
        assert!(err.is_err());

        // Second valid device merges cleanly!
        let mut dev2 = E2eeSyncPayloadV1::default();
        dev2.updated_at_ms = 21_000;
        dev2.userdb_updated_at_ms = 21_000;
        dev2.user_freq.insert("手机词".into(), 4);
        let rep2 = rt
            .block_on(sync_lan_peer_vault(
                &url, pass, false, &mut dev2, true, true, true,
            ))
            .expect("lan sync 2");
        assert!(rep2.remote_found);
        assert_eq!(dev2.user_freq.get("局域网词"), Some(&9));
        assert_eq!(dev2.user_freq.get("手机词"), Some(&4));

        relay.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn url_policy_blocks_public_cleartext_http() {
        assert!(validate_e2ee_http_url("https://dav.jianguoyun.com/dav/XingYu", false).is_ok());
        assert!(validate_e2ee_http_url("http://127.0.0.1:37890", false).is_ok());
        assert!(validate_e2ee_http_url("http://192.168.1.50:5005/dav", false).is_err());
        assert!(validate_e2ee_http_url("http://192.168.1.50:5005/dav", true).is_ok());
        assert!(validate_e2ee_http_url("http://example.com/dav", true).is_err());

        // R31-15: Relative vs absolute non-existent vault path must share the exact same commit mutex!
        let cwd = std::env::current_dir().unwrap();
        let rel = PathBuf::from(format!("nonexistent_r31_15_vault_{}.xyvault", std::process::id()));
        let abs = cwd.join(&rel);
        assert!(
            Arc::ptr_eq(&lan_vault_commit_lock(&rel), &lan_vault_commit_lock(&abs)),
            "R31-15: relative and absolute paths to not-yet-created vault must share one mutex"
        );
    }
}
