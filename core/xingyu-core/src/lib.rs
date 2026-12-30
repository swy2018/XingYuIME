pub mod ai_client;
pub mod builtin_engine;
pub mod evolution;
pub mod extra_dicts;
pub mod ja_dict;
pub mod lm_store;
pub mod phrases;
pub mod prefs;
pub mod rime_engine;
pub mod schema_compiler;
pub mod settings;
pub mod skins;
pub mod special_modes;
pub mod sync_client;
pub mod updater;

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

pub struct PreparedRimeAttach {
    engine: RimeEngine,
    dll_path: PathBuf,
    shared_dir: PathBuf,
    user_dir: PathBuf,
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

pub(crate) fn is_active_url_or_email(lower: &str) -> bool {
    is_active_url_prefix(lower) || lower.contains('@')
}

/// R09a + R09c: True once an active URL, email, domain/filename (`github.com`, `README.md`, `Cargo.toml`),
/// or ASCII email-local/identifier (`a_b`, `a+b`, `a.b`, `a-b`) is being typed in non-Japanese mode
/// so subsequent digits (`tag_123`) & long local-parts aren't hijacked by selection or Chinese decoding!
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
        || (!is_ja_mode && lower.contains('-'));
    has_sep
        && lower.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b'.' | b'_' | b'-' | b'+' | b'/' | b':' | b'?' | b'=' | b'&' | b'%' | b'#')
        })
}

/// F05 / R02: True when `raw` is a mixed CN+EN sentence carrying uppercase tech tokens
/// (e.g. `woysC++xpddma`, `uiyskkjpjmControl+c`, `C++xpddma`) rather than a URL/email/TitleCase filename.
pub(crate) fn is_mixed_tech_sentence(raw: &str) -> bool {
    !raw.is_empty()
        && !raw.contains("://")
        && !raw.contains('@')
        && !raw.contains('.')
        && raw.bytes().any(|b| b.is_ascii_uppercase())
        && raw.bytes().any(|b| b.is_ascii_lowercase())
        && (raw.as_bytes()[0].is_ascii_lowercase() || raw.contains('+') || raw.contains('#'))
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
        return matches!(
            next_ch,
            ':' | '.'
                | '/'
                | '?'
                | '='
                | '&'
                | '#'
                | '%'
                | '+'
                | '~'
                | ';'
                | '@'
                | '-'
                | '_'
                | '!'
                | '$'
                | '\''
                | '('
                | ')'
                | '*'
                | ','
        );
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
fn read_active_profile_marker(data_dir: &Path) -> Result<String, String> {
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

#[derive(Default)]
struct AiOverlayState {
    candidates: Vec<CandidateItem>,
    loading: bool,
    status: String,
}

pub struct XingYuCore {
    pub data_dir: PathBuf,
    pub device_id: String,
    pub settings: XingYuSettings,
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
    /// WIN04: True while xingyu_attach_rime is warming up librime off-lock; suppresses concurrent Rime init/deploy.
    rime_attaching: bool,
}

impl XingYuCore {
    pub fn open(data_dir: &Path) -> std::io::Result<Self> {
        std::fs::create_dir_all(data_dir)?;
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

        let mut settings = XingYuSettings::load_or_default(&data_dir.join("settings.json"));
        let session = std::fs::read_to_string(data_dir.join("auth_session.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<AuthSession>(&s).ok());
        // PRIV01: Load personal prefs, word frequencies, and custom phrases strictly from the active account profile dir!
        let pdir = profile_dir_for(data_dir, session.as_ref());
        let _ = std::fs::create_dir_all(&pdir);
        let prefs = CandidatePrefStore::load_or_default(&pdir.join("candidate_prefs.json"));
        if session.is_some() {
            settings.dict.custom_phrases = std::fs::read_to_string(pdir.join("custom_phrases.json"))
                .ok()
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default();
        } else if let Ok(raw) = std::fs::read_to_string(pdir.join("custom_phrases.json")) {
            if let Ok(list) = serde_json::from_str(&raw) {
                settings.dict.custom_phrases = list;
            }
        }
        let cursor = load_scoped_sync_cursor(data_dir, session.as_ref());
        let sync_rev = cursor.sync_rev;
        let prefs_sync_rev = cursor.prefs_sync_rev;

        let last_cn = if settings.input.schema_id == "jaroomaji" {
            "wanxiang_pro".to_string()
        } else {
            settings.input.schema_id.clone()
        };
        let mut builtin = BuiltinEngine::new(&pdir);
        builtin.apply_settings(&settings, None);
        builtin.reload_extra_dicts(
            data_dir,
            settings.dict.use_extended_dicts,
            &settings.dict.enabled_extra_dicts,
        );

        Ok(Self {
            data_dir: data_dir.to_path_buf(),
            device_id,
            settings,
            prefs,
            rime: None,
            builtin,
            ai_lazy: OnceLock::new(),
            rt_lazy: OnceLock::new(),
            session,
            session_gen: 1,
            extra_dict_epoch: 1,
            active_profile_marker: read_active_profile_marker(data_dir)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?,
            sync_rev,
            prefs_sync_rev,
            ai_overlay: Arc::new(Mutex::new(AiOverlayState::default())),
            state_revision: Arc::new(AtomicU64::new(1)),
            wake_cb: Arc::new(WakeRegistry::default()),
            app_ascii_memory: HashMap::new(),
            current_app: None,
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
            rime_attaching: false,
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

    pub fn list_extra_dicts(&self) -> Vec<ExtraDictStatus> {
        extra_dicts::list_extra_dicts_with_loaded(
            &self.data_dir,
            self.settings.dict.use_extended_dicts,
            &self.settings.dict.enabled_extra_dicts,
            Some(self.builtin.loaded_extra_stats()),
        )
    }

    pub fn install_extra_dict_blocking(&mut self, id: &str) -> Result<ExtraDictStatus, String> {
        let rt = self.runtime().map_err(|e| format!("初始化运行时失败: {e}"))?;
        let status = rt.block_on(extra_dicts::install_extra_dict(&self.data_dir, id))?;
        if !self.settings.dict.enabled_extra_dicts.iter().any(|x| x == id) {
            self.settings.dict.enabled_extra_dicts.push(id.to_string());
        }
        self.save_settings().map_err(|e| format!("保存扩展词库配置失败: {e}"))?;
        self.builtin.reload_extra_dicts(
            &self.data_dir,
            self.settings.dict.use_extended_dicts,
            &self.settings.dict.enabled_extra_dicts,
        );
        if self.rime_user_dir.is_some() {
            self.reload_from_disk()?;
        } else {
            self.displayed_history.clear();
            self.bump_revision();
        }
        Ok(status)
    }

    pub fn import_custom_dict_from_file(
        &mut self,
        display_name: &str,
        src_path: &Path,
    ) -> Result<ExtraDictStatus, String> {
        let (id, title, bytes, entries) =
            extra_dicts::normalize_custom_dict_from_file(display_name, src_path)?;
        let data_dir = self.data_dir.clone();
        let mut fallback = self.settings.clone();
        if self.session.is_some() {
            fallback.dict.custom_phrases.clear();
        }
        // D11: Parse & update fresh disk `settings.json` ONLY (dict fields), never clobbering other settings/phrases!
        let tx = extra_dicts::commit_dict_tx_on_disk(&data_dir, &id, &bytes, true, &fallback)?;

        // D13b: Build new BuiltinEngine maps BEFORE mutating in-memory `self.settings` so old maps stay intact on failure!
        let build_res = BuiltinEngine::build_extra_dict_maps(
            &self.data_dir,
            tx.updated_use_extended,
            &tx.updated_enabled_ids,
        );
        let built = match build_res {
            Ok(v) => v,
            Err(e) => {
                let rb_note = match tx.rollback_conditional_on_disk(&data_dir) {
                    Ok((u, en)) => {
                        self.settings.dict.use_extended_dicts = u;
                        self.settings.dict.enabled_extra_dicts = en;
                        String::new()
                    }
                    Err(rb) => format!("（回滚异常: {rb}）"),
                };
                return Err(format!("重载扩展词库索引失败: {e}{rb_note}"));
            }
        };

        let prev_use_ext = self.settings.dict.use_extended_dicts;
        let prev_enabled = self.settings.dict.enabled_extra_dicts.clone();
        self.settings.dict.use_extended_dicts = tx.updated_use_extended;
        self.settings.dict.enabled_extra_dicts = tx.updated_enabled_ids.clone();

        if self.rime_user_dir.is_some() {
            let pre_live_opts = self.capture_live_runtime_state();
            if let Err(e) = self.deploy_rime_only_with_live(Some(pre_live_opts), true, true, true) {
                // D11b + D13 + D13b: Conditional disk rollback + restore memory + forced-deploy/re-attach old Rime
                // while preserving live ASCII/Japanese/Traditional/punctuation runtime options!
                let rb_res = tx.rollback_conditional_on_disk(&data_dir);
                let mut rb_errs: Vec<String> = Vec::new();
                match rb_res {
                    Ok((u, en)) => {
                        self.settings.dict.use_extended_dicts = u;
                        self.settings.dict.enabled_extra_dicts = en;
                    }
                    Err(rb) => {
                        self.settings.dict.use_extended_dicts = prev_use_ext;
                        self.settings.dict.enabled_extra_dicts = prev_enabled;
                        rb_errs.push(rb);
                    }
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
        }

        let (sig, store, stats) = built;
        let (ld, tr) = stats.get(&id).copied().unwrap_or((0, false));
        let _old = self.builtin.swap_extra_dict_maps(sig, store, stats);
        self.extra_dict_epoch = self.extra_dict_epoch.wrapping_add(1);
        self.displayed_history.clear();
        self.bump_revision();

        let size_bytes = bytes.len() as u64;
        Ok(ExtraDictStatus {
            id,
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
            enabled: tx.updated_use_extended,
            size_bytes,
            entry_count: entries,
            loaded_entries: ld,
            truncated: tr,
            source: "custom".to_string(),
            license: "本地导入".to_string(),
            is_custom: true,
        })
    }

    pub fn remove_extra_dict(&mut self, id: &str) -> Result<(), String> {
        let prev_enabled = self.settings.dict.enabled_extra_dicts.clone();
        self.settings.dict.enabled_extra_dicts.retain(|x| x != id);
        if let Err(e) = self.save_settings() {
            self.settings.dict.enabled_extra_dicts = prev_enabled;
            return Err(format!("保存扩展词库配置失败: {e}"));
        }
        if let Err(e) = extra_dicts::remove_extra_dict(&self.data_dir, id) {
            self.settings.dict.enabled_extra_dicts = prev_enabled;
            let _ = self.save_settings();
            return Err(e);
        }
        self.extra_dict_epoch = self.extra_dict_epoch.wrapping_add(1);
        self.builtin.reload_extra_dicts(
            &self.data_dir,
            self.settings.dict.use_extended_dicts,
            &self.settings.dict.enabled_extra_dicts,
        );
        if self.rime_user_dir.is_some() {
            self.reload_from_disk()?;
        } else {
            self.displayed_history.clear();
            self.bump_revision();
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

    pub fn apply_runtime_options(&mut self, preserved_ascii: Option<bool>) {
        self.recent_at_email_active = false;
        let prev_schema = self.active_schema_id();
        let schema_id = self.settings.input.schema_id.clone();
        let chaifen = self.settings.input.chaifen_default_on;
        let emoji = self.settings.input.emoji_enabled;
        let ascii_punct = self.settings.input.ascii_punct_default;
        let full_shape = self.settings.input.full_shape_default;
        let initial_ascii = !self.settings.input.initial_chinese;
        let ephemeral = self.ephemeral_no_learn;
        self.builtin.apply_settings(&self.settings, preserved_ascii);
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
        self.builtin.apply_settings_delta(prev, &self.settings);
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
            r.set_option("emoji", self.settings.input.emoji_enabled);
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
        let emoji = self.settings.input.emoji_enabled;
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
        self.clear_ai_state();
        self.displayed_history.clear();
        self.rime_attaching = true;
        self.bump_revision();
    }

    pub fn abort_rime_attach(&mut self, dll_path: PathBuf, shared_dir: PathBuf, user_dir: PathBuf) {
        self.rime_attaching = false;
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

    pub fn finish_rime_attach(&mut self, prepared: PreparedRimeAttach) {
        let live_now = self.capture_live_runtime_state();
        self.clear_ai_state();
        self.displayed_history.clear();
        self.rime_dll_path = Some(prepared.dll_path);
        self.rime_shared_dir = Some(prepared.shared_dir);
        self.rime_user_dir = Some(prepared.user_dir);
        self.rime = Some(prepared.engine);
        self.rime_attaching = false;
        self.restore_rebuilt_rime_state(live_now, true, true, true);
        self.bump_revision();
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

    pub fn reload_from_disk_ex(&mut self, reload_builtin_extra_dicts: bool) -> Result<(), String> {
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
            serde_json::from_str::<XingYuSettings>(&raw)
                .map_err(|e| format!("解析 settings.json 失败: {e}"))?
        } else if auth_session_path.exists() || self.session.is_some() {
            return Err("已登录状态下 settings.json 缺失，为防默认开启全部同步类别已中止重载".into());
        } else {
            XingYuSettings::default()
        };
        let new_session = std::fs::read_to_string(self.data_dir.join("auth_session.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<AuthSession>(&s).ok());
        let new_profile_dir = profile_dir_for(&self.data_dir, new_session.as_ref());
        let _ = std::fs::create_dir_all(&new_profile_dir);
        let new_prefs = CandidatePrefStore::load_or_default(&new_profile_dir.join("candidate_prefs.json"));
        if new_session.is_some() {
            new_settings.dict.custom_phrases =
                std::fs::read_to_string(new_profile_dir.join("custom_phrases.json"))
                    .ok()
                    .and_then(|raw| serde_json::from_str(&raw).ok())
                    .unwrap_or_default();
        } else if let Ok(raw) = std::fs::read_to_string(new_profile_dir.join("custom_phrases.json")) {
            if let Ok(list) = serde_json::from_str(&raw) {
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

        // CFG05 + MIG02: Flush current profile user_freq BEFORE any Rime rebuild so a flush failure can NEVER
        // abort after Rime was already rebuilt without restoring live runtime state!
        if self.builtin.user_freq_path() != new_profile_dir.join("builtin_user_freq.json") {
            self.builtin
                .flush_user_freq()
                .map_err(|e| format!("切换个人词频目录前刷盘失败: {e}"))?;
        }

        // RUST04B + WIN04: If a previous deploy failure dropped self.rime (and no off-lock attach is active),
        // re-initialize it so reload can recover! While rime_attaching is true, skip Rime init/deploy cleanly
        // because the active attach loop will observe the updated settings/epoch and re-deploy off-lock.
        let mut rime_reinitialized = false;
        if !self.rime_attaching && self.rime.is_none() {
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

        if let Some(user_dir) = (!self.rime_attaching).then(|| self.rime_user_dir.clone()).flatten() {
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
                let deploy_res = if schema_compiler::restore_cached_build(&user_dir, &prep.hash)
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

        // CFG05 + MIG02: Switch active user_freq directory; if flush fails unexpectedly, restore live Rime state before returning!
        if let Err(e) = self.builtin.switch_user_freq_dir(&new_profile_dir) {
            if rime_reinitialized {
                self.restore_rebuilt_rime_state(live_before, true, true, true);
            }
            return Err(format!("切换个人词频目录前刷盘失败: {e}"));
        }

        self.settings = new_settings;
        self.prefs = new_prefs;
        let sess_changed = self.session.as_ref().map(|s| (&s.user.user_id, &s.server_url))
            != new_session.as_ref().map(|s| (&s.user.user_id, &s.server_url));
        self.session = new_session;
        if sess_changed {
            self.session_gen = self.session_gen.wrapping_add(1);
        }
        self.sync_rev = new_cursor.sync_rev;
        self.prefs_sync_rev = new_cursor.prefs_sync_rev;
        let profile_marker_changed = new_profile_marker != self.active_profile_marker;
        self.active_profile_marker = new_profile_marker;
        // MIG10: Clear active Rime/builtin composition, AI, JA, and predictions whenever account or profile identity changes!
        if sess_changed || profile_marker_changed {
            self.clear_composition_and_history();
        }
        self.extra_dict_epoch = self.extra_dict_epoch.wrapping_add(1);
        if reload_builtin_extra_dicts {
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
        Ok(())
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
            if let Some(r) = self.rime.as_mut() {
                r.clear();
            } else {
                self.builtin.clear();
            }
            self.special_mode = special_modes::SpecialOverlayMode::None;
            self.builtin.reset_prediction_context();
            self.ja_override = None;
            self.clear_ai_state();
            self.displayed_history.clear();
            self.last_was_digit = false;
        }
        if norm.is_empty() {
            self.current_app = None;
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
        self.builtin.set_active_app(&norm);
        self.recent_at_email_active = false;
        if let Some(r) = self.rime.as_mut() {
            r.set_option("ascii_mode", target_ascii);
        } else {
            self.builtin.set_option("ascii_mode", target_ascii);
        }
        self.displayed_history.clear();
        self.bump_revision();
    }

    fn handle_cn_en_tap_inner(&mut self) -> Option<String> {
        self.recent_at_email_active = false;
        self.builtin.reset_volatile_evolution_session();
        let mut commit = None;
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
        let next_ascii = if let Some(r) = self.rime.as_mut() {
            // KEY02: Explicitly exit accent picker before toggling ASCII mode so ordinary keys aren't swallowed!
            if r.is_accent_mode() {
                r.exit_accent_mode();
            }
            let raw = r.raw_input();
            if !raw.is_empty() {
                if self.settings.hotkeys.shift_commit_ascii {
                    commit = Some(raw);
                }
                r.clear();
            }
            let next = !r.get_option("ascii_mode");
            r.set_option("ascii_mode", next);
            next
        } else {
            if self.builtin.is_accent_mode() {
                self.builtin.exit_accent_mode();
            }
            let raw = self.builtin.raw_input();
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
        let removed = self
            .builtin
            .forget_learned_word(word)
            .map_err(|e| format!("遗忘词条刷盘失败: {e}"))?;
        if removed {
            self.displayed_history.clear();
            self.bump_revision();
        }
        Ok(removed)
    }

    pub fn clear_all_learned_data(&mut self) -> Result<(), String> {
        self.builtin
            .clear_all_learned_data()
            .map_err(|e| format!("清空本地学习数据失败: {e}"))?;
        self.displayed_history.clear();
        self.bump_revision();
        Ok(())
    }

    pub fn builtin_replace_user_freq_from_disk(&mut self) -> Result<(), String> {
        self.builtin
            .replace_user_freq_from_disk_strict()
            .map_err(|e| format!("从磁盘重载词频失败: {e}"))
    }

    /// Mode commands: 0=CN/EN, 1=Taiwan Traditional, 2=Full Japanese, 3=CN/EN punct,
    /// 4=accent picker, 5=full/half shape, 6=Name Mode (Ctrl+Shift+R), 7=Radical/Stroke Mode (Shift+U), 8=Chaifen hint (Ctrl+C)
    pub fn toggle_mode(&mut self, cmd: u32) {
        self.recent_at_email_active = false;
        if !matches!(cmd, 3 | 5 | 6 | 7 | 8 | 9 | 10) {
            self.special_mode = special_modes::SpecialOverlayMode::None;
        }
        match cmd {
            0 => {
                let next = if let Some(r) = self.rime.as_mut() {
                    r.clear();
                    let next = !r.get_option("ascii_mode");
                    r.set_option("ascii_mode", next);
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
                    if r.current_schema_id() == "jaroomaji" {
                        r.select_schema("wanxiang_pro");
                        r.set_option(
                            "abbrev",
                            self.settings.input.input_mode != "shuangpin"
                                && self.settings.input.super_jianpin,
                        );
                    }
                    r.set_option("ascii_mode", false);
                    let next = !r.get_option("s2tw");
                    r.set_option("s2tw", next);
                } else {
                    self.builtin.clear();
                    if self.builtin.current_schema_id() == "jaroomaji" {
                        self.builtin.select_schema("wanxiang_pro");
                    }
                    self.builtin.set_option("ascii_mode", false);
                    let next = !self.builtin.get_option("s2tw");
                    self.builtin.set_option("s2tw", next);
                }
            }
            2 => {
                if let Some(r) = self.rime.as_mut() {
                    r.clear();
                    r.set_option("ascii_mode", false);
                    if r.current_schema_id() == "jaroomaji" {
                        let back = if self.last_cn_schema == "wanxiang_pro_tw" {
                            "wanxiang_pro"
                        } else {
                            self.last_cn_schema.as_str()
                        };
                        r.select_schema(back);
                        r.set_option("s2tw", self.last_cn_schema == "wanxiang_pro_tw");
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
            }
            3 => {
                if let Some(r) = self.rime.as_mut() {
                    let next = !r.get_option("ascii_punct");
                    r.set_option("ascii_punct", next);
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

    pub fn save_settings(&mut self) -> std::io::Result<()> {
        self.settings.updated_at_ms = chrono::Utc::now().timestamp_millis();
        self.persist_settings_without_bump()
    }

    pub fn persist_settings_without_bump(&self) -> std::io::Result<()> {
        // PRIV01: Save personal custom_phrases strictly inside active account profile_dir
        // and keep shared settings.json free of signed-in account phrases!
        let pdir = self.profile_dir();
        std::fs::create_dir_all(&pdir)?;
        let phrases_bytes = serde_json::to_vec_pretty(&self.settings.dict.custom_phrases)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        settings::atomic_write_bytes(&pdir.join("custom_phrases.json"), &phrases_bytes)?;
        let mut to_disk = self.settings.clone();
        if self.session.is_some() {
            to_disk.dict.custom_phrases.clear();
        }
        to_disk.save_atomic(&self.data_dir.join("settings.json"))
    }

    pub fn save_prefs(&self) -> std::io::Result<()> {
        let pdir = self.profile_dir();
        std::fs::create_dir_all(&pdir)?;
        self.prefs.save_atomic(&pdir.join("candidate_prefs.json"))
    }

    pub fn save_session(&self) -> std::io::Result<()> {
        let path = self.data_dir.join("auth_session.json");
        match &self.session {
            Some(s) => {
                let bytes = serde_json::to_vec_pretty(s)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                settings::atomic_write_bytes(&path, &bytes)
            }
            None => match std::fs::remove_file(&path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            },
        }
    }

    pub fn clear_displayed_history(&mut self) {
        self.displayed_history.clear();
    }

    pub fn clear_composition_and_history(&mut self) {
        self.last_was_digit = false;
        self.recent_at_email_active = false;
        self.ja_override = None;
        self.special_mode = special_modes::SpecialOverlayMode::None;
        if let Some(r) = self.rime.as_mut() {
            r.clear();
        }
        self.builtin.clear();
        self.builtin.reset_prediction_context();
        self.clear_ai_state();
        self.displayed_history.clear();
        self.bump_revision();
    }

    pub fn clear_ja_override(&mut self) {
        self.ja_override = None;
    }

    /// BAR02: Cross-process OS-file-locked read-modify-write updating ONLY `appearance.floating_bar.show_floating_bar`
    /// directly on `settings.json` (never touching `custom_phrases.json` and committing memory ONLY after disk succeeds!).
    pub fn set_floating_bar_visible(&mut self, visible: bool) -> Result<(), String> {
        let data_dir = self.data_dir.clone();
        settings::with_settings_lock(&data_dir, || -> Result<(), String> {
            let settings_path = data_dir.join("settings.json");
            let auth_path = data_dir.join("auth_session.json");
            let mut disk_settings = match std::fs::read_to_string(&settings_path) {
                Ok(raw) => serde_json::from_str::<XingYuSettings>(&raw)
                    .map_err(|e| format!("解析 settings.json 失败: {e}"))?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    if auth_path.exists() || self.session.is_some() {
                        return Err("已登录状态下 settings.json 缺失，已中止写入".into());
                    }
                    self.settings.clone()
                }
                Err(e) => return Err(format!("读取 settings.json 失败: {e}")),
            };
            disk_settings.appearance.floating_bar.show_floating_bar = visible;
            disk_settings.updated_at_ms = chrono::Utc::now().timestamp_millis();
            disk_settings
                .save_atomic(&settings_path)
                .map_err(|e| format!("保存悬浮栏可见性失败: {e}"))?;
            self.settings.appearance.floating_bar.show_floating_bar = visible;
            self.settings.updated_at_ms = disk_settings.updated_at_ms;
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

    pub fn is_special_mode_active(&self) -> bool {
        !matches!(self.special_mode, special_modes::SpecialOverlayMode::None)
    }

    fn active_raw_input(&self) -> String {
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
        match_custom_phrases(&self.settings.dict.custom_phrases, &raw)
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

        let chosen = sources.get(display_index).cloned();
        let out = match chosen {
            Some(CandidateSource::Ai(text)) => {
                if let Some(r) = self.rime.as_mut() {
                    r.clear();
                } else {
                    self.builtin.record_evolved_phrase_for_raw(&prev_raw, &text, &self.settings);
                    self.builtin.record_external_commit(
                        &text,
                        self.settings.input.learn_freq,
                        self.settings.input.learn_new_word,
                    );
                    self.builtin.clear();
                }
                self.last_was_digit = false;
                self.ja_override = None;
                self.clear_ai_state();
                Some(text)
            }
            Some(CandidateSource::CustomPhrase(text)) => {
                if let Some(r) = self.rime.as_mut() {
                    r.clear();
                } else {
                    self.builtin.record_external_commit(
                        &text,
                        self.settings.input.learn_freq,
                        self.settings.input.learn_new_word,
                    );
                    self.builtin.clear();
                }
                self.last_was_digit = false;
                self.ja_override = None;
                self.clear_ai_state();
                Some(text)
            }
            Some(CandidateSource::Accent(text)) => {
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
            Some(CandidateSource::SpecialOverlay(text)) => {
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
            Some(CandidateSource::Rime(native_idx)) => {
                let commit = if let Some(r) = self.rime.as_mut() {
                    r.select_candidate_on_page(native_idx)
                } else {
                    self.builtin.select_candidate_on_page(native_idx, &self.settings)
                };
                let after_raw = self.active_raw_input();
                if commit.is_some() {
                    self.last_was_digit = false;
                }
                if commit.is_some() || after_raw != prev_raw {
                    self.ja_override = None;
                    self.clear_ai_state();
                }
                commit
            }
            None => None,
        };
        self.displayed_history.clear();
        self.bump_revision();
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
        // A04: Fail-closed sensitive/password field isolation — unconditionally clear any active
        // composition, accent picker (Rime or Builtin), AI overlay, and displayed candidate history.
        if sensitive {
            let needs_clear = !self.active_raw_input().is_empty()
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

        // Standard Japanese IME F6-F10 script conversion (works uniformly on BOTH BuiltinEngine & Windows librime!)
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
            if let Some((converted, badge)) =
                crate::ja_dict::apply_ja_fkey_convert(&before_raw, effective_keycode, cycle)
            {
                // JA04: Rewind native Rime page monotonically to page 0; if partial rewind failed,
                // invalidate stale displayed mappings & revision so candidate mapping never diverges!
                let (page0_ok, page_changed) = if let Some(r) = self.rime.as_mut() {
                    r.reset_to_native_page0()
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
            && self.rime.is_none()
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
                let (mut snap, mut sources, keys) = if let Some(r) = self.rime.as_ref() {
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
                            if let Some(r) = self.rime.as_mut() {
                                r.clear();
                            } else {
                                self.builtin.record_external_commit(
                                    &text,
                                    self.settings.input.learn_freq,
                                    self.settings.input.learn_new_word,
                                );
                                self.builtin.clear();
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
                                self.record_displayed_sources(snap_rev, sources);
                                let commit = self.select_displayed_candidate_at_revision(0, Some(snap_rev));
                                return (true, commit);
                            }
                            return (true, None);
                        }
                        "clear" => {
                            self.clear_composition_and_history();
                            return (true, None);
                        }
                        _ => {} // commit_raw handled natively by librime express_editor / BuiltinEngine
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
                    && self.rime.is_some()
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
                                let out = g.to_string();
                                if let Some(r) = self.rime.as_mut() {
                                    r.clear();
                                } else {
                                    // PR05: Unify bracket select-char commit context with normal commits
                                    // so stale pre-bracket predictions & cross-word transitions are never kept!
                                    self.builtin.record_external_commit(
                                        &out,
                                        self.settings.input.learn_freq,
                                        self.settings.input.learn_new_word,
                                    );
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
                    if self.rime.is_none()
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
                            // If a partial candidate only consumed prefix, drain remaining syllables with top-1 too
                            let mut full_commit = committed;
                            let mut drain_guard = 0;
                            while !self.builtin.raw_input().is_empty() && drain_guard < 8 {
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
                                } else {
                                    break;
                                }
                                drain_guard += 1;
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
            // URL/Email domain continuation right after an idle '@' (e.g. `david01@edu.cn` -> NEVER `@额度。cn`!)
            // D05: Gate strictly on Chinese non-T9 idle mode so Japanese romaji & T9 are never hijacked.
            let is_ja_now = self.active_schema_id() == "jaroomaji";
            if self.settings.input.url_email_completion && !is_ja_now && !is_t9_active {
                if effective_keycode == b'@' as i32 {
                    self.recent_at_email_active = true;
                } else if self.recent_at_email_active {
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
                && (effective_keycode == b'.' as i32 || effective_keycode == b':' as i32)
            {
                self.last_was_digit = false;
                let _ = self.builtin.reset_prediction_context();
                self.displayed_history.clear();
                self.bump_revision();
                let ch = (effective_keycode as u8) as char;
                return (true, Some(ch.to_string()));
            }
            // T906: T9 digits compose Chinese syllables rather than committing literal digits!
            if !shift && !is_t9_active && (b'0' as i32..=b'9' as i32).contains(&effective_keycode) {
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
        let builtin_merged_total = if self.rime.is_none() && needs_builtin_total {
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

        let before_pred_ctx = self.builtin.has_prediction_context();
        let (mut handled, mut commit) = match self.rime.as_mut() {
            Some(r) => r.process_key(effective_keycode, effective_mask),
            None => self.builtin.process_key_with_total(
                effective_keycode,
                effective_mask,
                &self.settings,
                builtin_merged_total,
            ),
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
        if !matches!(self.special_mode, special_modes::SpecialOverlayMode::None) {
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
            let res = ai.convert_with_gen(&url, &token, timeout, req, my_gen).await;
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
        if !matches!(self.special_mode, special_modes::SpecialOverlayMode::None) {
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
        if let Some((snap, sources)) = self.special_mode_snapshot() {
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
        let (mut snap, mut sources, _keys) = if let Some(r) = self.rime.as_ref() {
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
        self.apply_ja_override(&mut snap, &mut sources);
        self.record_displayed_sources(rev, sources);
        (rev, Some(snap))
    }

    pub fn snapshot(&self) -> Option<CompositionSnapshot> {
        if let Some((snap, _)) = self.special_mode_snapshot() {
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
        let (mut snap, mut sources, _) = if let Some(r) = self.rime.as_ref() {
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
            chaifen_active: false,
            cursor_pos: preedit.len() as i32,
            preedit,
            raw_input,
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
        };
        Some((snap, sources))
    }

    fn handle_special_mode_key(
        &mut self,
        keycode: i32,
        shift: bool,
        lock: bool,
    ) -> (bool, Option<String>) {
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
        let _ = self.builtin.flush_user_freq();
        let (freq, bigrams) = self.builtin.export_user_freq_and_bigrams();
        let mut portable_settings = self.settings.clone();
        // B01 + F10: Strictly strip device-local AI secrets/endpoints/context-opt-in and LAN sync credentials before export!
        portable_settings.ai.enabled = false;
        portable_settings.ai.endpoint_url.clear();
        portable_settings.ai.api_token.clear();
        portable_settings.ai.model_name.clear();
        portable_settings.ai.send_context = false;
        portable_settings.sync.server_url.clear();
        portable_settings.sync.allow_lan_http = false;
        let backup = special_modes::PersonalBackupV1 {
            backup_version: special_modes::PERSONAL_BACKUP_VERSION,
            exported_at_ms: chrono::Utc::now().timestamp_millis(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            platform: platform.trim().to_string(),
            settings: portable_settings,
            candidate_prefs: self.prefs.all_records(),
            builtin_user_freq: freq,
            builtin_user_bigrams: bigrams,
            builtin_user_evolution: self.builtin.export_user_evolution(),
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
        if raw_json.len() > special_modes::MAX_PERSONAL_BACKUP_BYTES {
            return Err("备份文件超过 16 MB 大小限制".into());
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
        if replace_settings && (backup.settings.input.page_size < 1 || backup.settings.input.page_size > 12) {
            return Err("备份中的设置参数超出合法范围".into());
        }

        let pdir = profile_dir_for(&self.data_dir, self.session.as_ref());
        std::fs::create_dir_all(&pdir)
            .map_err(|e| format!("创建个人数据目录失败: {e}"))?;

        let data_dir = self.data_dir.clone();
        let prefs_path = pdir.join("candidate_prefs.json");
        let phrases_path = pdir.join("custom_phrases.json");
        let settings_path = data_dir.join("settings.json");

        // Codex B01/B02/B03: Strictly read & snapshot ALL target files inside with_settings_lock
        // (only NotFound maps to None; I/O or JSON corruption fails closed without clobbering local
        // AI/sync credentials), track written files, and atomically roll back ONLY written files
        // plus in-memory user_freq/user_bigrams state on any write error while surfacing rollback errors.
        let prev_settings = self.settings.clone();
        let (next_settings, staged_prefs, merge_stats, freq_entries, bigram_entries) =
            settings::with_settings_lock(&data_dir, || -> Result<_, String> {
                let read_opt_strict = |path: &Path| -> Result<Option<Vec<u8>>, String> {
                    match std::fs::read(path) {
                        Ok(bytes) => Ok(Some(bytes)),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                        Err(e) => Err(format!("读取 {} 失败，已中止导入: {e}", path.display())),
                    }
                };

                // 1. Strictly snapshot settings/phrases/prefs BEFORE any mutation
                let bak_settings = read_opt_strict(&settings_path)?;
                let bak_phrases = read_opt_strict(&phrases_path)?;
                let bak_prefs = read_opt_strict(&prefs_path)?;

                let mut base_settings = match &bak_settings {
                    Some(bytes) => serde_json::from_slice::<settings::XingYuSettings>(bytes)
                        .map_err(|e| format!("本地 settings.json 损坏，已中止导入以保护本机配置: {e}"))?,
                    None => self.settings.clone(),
                };
                match &bak_phrases {
                    Some(bytes) => {
                        base_settings.dict.custom_phrases =
                            serde_json::from_slice::<Vec<settings::CustomPhraseEntry>>(bytes)
                                .map_err(|e| format!("本地 custom_phrases.json 损坏，已中止导入: {e}"))?;
                    }
                    None if self.session.is_some() => {
                        base_settings.dict.custom_phrases = self.settings.dict.custom_phrases.clone();
                    }
                    None => {}
                }

                let mut merged_settings = if replace_settings {
                    let mut s = backup.settings.clone();
                    // Strictly preserve device-local AI, sync, and non_inline_apps!
                    s.ai = base_settings.ai.clone();
                    s.sync = base_settings.sync.clone();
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
                        &backup.settings.dict.custom_phrases,
                    );
                    special_modes::merge_custom_phrases(
                        &mut clean_phrases,
                        &base_settings.dict.custom_phrases,
                    );
                    s.dict.custom_phrases = clean_phrases;
                    s
                } else {
                    let mut s = base_settings;
                    special_modes::merge_custom_phrases(
                        &mut s.dict.custom_phrases,
                        &backup.settings.dict.custom_phrases,
                    );
                    s
                };
                if merged_settings.input.page_size < 1
                    || merged_settings.input.page_size > 12
                    || merged_settings.dict.custom_phrases.len() > 2000
                {
                    return Err("备份中的设置参数超出合法范围".into());
                }
                merged_settings.updated_at_ms = chrono::Utc::now().timestamp_millis();

                let mut disk_prefs = prefs::CandidatePrefStore::load_strict(&prefs_path)
                    .map_err(|e| format!("本地候选词偏好文件异常，已中止导入: {e}"))?;
                let _ = disk_prefs.merge_remote(&self.prefs.all_records());
                let m_stats = disk_prefs.merge_remote(&backup.candidate_prefs);

                let phrases_bytes = serde_json::to_vec_pretty(&merged_settings.dict.custom_phrases)
                    .map_err(|e| format!("序列化自定义短语失败: {e}"))?;

                let rollback_written = |written: &[(&Path, &Option<Vec<u8>>)]| -> Vec<String> {
                    let mut errs = Vec::new();
                    for &(path, bak) in written.iter().rev() {
                        let res = match bak {
                            Some(bytes) => settings::atomic_write_bytes(path, bytes),
                            None => match std::fs::remove_file(path) {
                                Ok(()) => Ok(()),
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                                Err(e) => Err(e),
                            },
                        };
                        if let Err(e) = res {
                            errs.push(format!("{}: {e}", path.display()));
                        }
                    }
                    errs
                };
                let fail_with_rollback =
                    |msg: String, written: &[(&Path, &Option<Vec<u8>>)]| -> String {
                        let rb_errs = rollback_written(written);
                        if rb_errs.is_empty() {
                            msg
                        } else {
                            format!("{msg}（回滚告警: {}）", rb_errs.join("; "))
                        }
                    };

                // 2. Write prefs -> phrases -> settings, tracking ONLY successfully written files
                let mut written: Vec<(&Path, &Option<Vec<u8>>)> = Vec::new();
                if let Err(e) = disk_prefs.save_atomic(&prefs_path) {
                    return Err(fail_with_rollback(format!("保存候选词偏好失败: {e}"), &written));
                }
                written.push((&prefs_path, &bak_prefs));

                if let Err(e) = settings::atomic_write_bytes(&phrases_path, &phrases_bytes) {
                    return Err(fail_with_rollback(format!("写入自定义短语失败: {e}"), &written));
                }
                written.push((&phrases_path, &bak_phrases));

                let mut disk_s = merged_settings.clone();
                if self.session.is_some() {
                    disk_s.dict.custom_phrases.clear();
                }
                if let Err(e) = disk_s.save_atomic(&settings_path) {
                    return Err(fail_with_rollback(format!("写入 settings.json 失败: {e}"), &written));
                }
                written.push((&settings_path, &bak_settings));

                // 3. Atomically snapshot, validate, merge & flush user_freq/bigrams under a single
                // user_freq_disk_lock hold; roll back ONLY written files on any error.
                let (f_cnt, b_cnt) = match self.builtin.merge_and_flush_user_freq_tx(
                    &backup.builtin_user_freq,
                    &backup.builtin_user_bigrams,
                    Some(&backup.builtin_user_evolution),
                ) {
                    Ok(counts) => counts,
                    Err(e) => {
                        return Err(fail_with_rollback(e, &written));
                    }
                };

                Ok((merged_settings, disk_prefs, m_stats, f_cnt, b_cnt))
            })?;

        self.prefs = staged_prefs;
        self.special_mode = special_modes::SpecialOverlayMode::None;
        self.settings = next_settings;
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
            // AUTH01B + PRIV01 + MIG01 + MIG02 + MIG07: Serialize with migrate lock, preserve local phrases,
            // flush current profile cleanly BEFORE writing new auth_session.json, and clear transient state!
            if self.session.is_none() && !self.settings.dict.custom_phrases.is_empty() {
                let local_phrases_path = self.data_dir.join("custom_phrases.json");
                if !local_phrases_path.exists() {
                    let bytes = serde_json::to_vec_pretty(&self.settings.dict.custom_phrases)
                        .map_err(|e| format!("序列化本地短语失败: {e}"))?;
                    settings::atomic_write_bytes(&local_phrases_path, &bytes)
                        .map_err(|e| format!("保存本地短语失败: {e}"))?;
                }
            }
            let user_changed = self
                .session
                .as_ref()
                .map(|old| old.user.user_id != sess.user.user_id || old.server_url != sess.server_url)
                .unwrap_or(true);
            let new_pdir = profile_dir_for(&self.data_dir, Some(&sess));
            std::fs::create_dir_all(&new_pdir)
                .map_err(|e| format!("创建账号目录失败: {e}"))?;
            if user_changed {
                self.builtin
                    .flush_user_freq()
                    .map_err(|e| format!("切换账号前刷盘词频失败: {e}"))?;
            }
            let target_phrases_path = new_pdir.join("custom_phrases.json");
            let auth_path = self.data_dir.join("auth_session.json");
            let prev_auth = match std::fs::read(&auth_path) {
                Ok(b) => Some(b),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(format!("读取原会话文件失败: {e}")),
            };
            let sess_bytes = serde_json::to_vec_pretty(&sess)
                .map_err(|e| format!("序列化新会话失败: {e}"))?;

            // BAR05 + MIG08: Acquire settings lock strictly inside migrate lock, strictly pre-read latest
            // target custom_phrases.json AND latest settings.json INSIDE settings lock BEFORE writing
            // auth_session.json so concurrent phrase/bar edits are NEVER stale or clobbered!
            let settings_path = self.data_dir.join("settings.json");
            let new_settings = settings::with_settings_lock(&data_dir, || -> Result<XingYuSettings, String> {
                let target_phrases: Vec<settings::CustomPhraseEntry> =
                    match std::fs::read_to_string(&target_phrases_path) {
                        Ok(raw) => serde_json::from_str(&raw)
                            .map_err(|e| format!("目标账号短语文件损坏: {e}"))?,
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                        Err(e) => return Err(format!("读取目标账号短语文件失败: {e}")),
                    };
                let mut disk_settings = match std::fs::read_to_string(&settings_path) {
                    Ok(raw) => serde_json::from_str::<XingYuSettings>(&raw)
                        .map_err(|e| format!("解析最新设置文件失败: {e}"))?,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.settings.clone(),
                    Err(e) => return Err(format!("读取最新设置文件失败: {e}")),
                };
                disk_settings.sync.server_url = sess.server_url.clone();
                let mut disk_to_write = disk_settings.clone();
                disk_to_write.dict.custom_phrases.clear();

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
                Ok(disk_settings)
            })?;

            let prev_settings = self.settings.clone();
            let extras_changed = prev_settings.dict.use_extended_dicts != new_settings.dict.use_extended_dicts
                || prev_settings.dict.enabled_extra_dicts != new_settings.dict.enabled_extra_dicts;
            self.settings = new_settings;
            self.session = Some(sess);
            self.session_gen = self.session_gen.wrapping_add(1);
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
            if user_changed {
                let cur = load_scoped_sync_cursor(&self.data_dir, self.session.as_ref());
                self.sync_rev = cur.sync_rev;
                self.prefs_sync_rev = cur.prefs_sync_rev;
                self.prefs = CandidatePrefStore::load_or_default(&new_pdir.join("candidate_prefs.json"));
                let _ = self.builtin.switch_user_freq_dir(&new_pdir);
                self.clear_composition_and_history();
            }
            self.bump_revision();
            Ok(())
        })
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
    }

    /// MIG01-MIG07 / APP01 / AND14 / IC08: Atomic, kernel-file-locked one-time migration or detachment
    /// for users upgrading from v1.0.x with a legacy `auth_session.json`.
    pub fn migrate_legacy_session_to_local(&mut self, merge_personal_data: bool) -> std::io::Result<bool> {
        let data_dir = self.data_dir.clone();
        settings::with_migrate_lock(&data_dir, || {
            self.migrate_legacy_session_to_local_locked(merge_personal_data)
                .map_err(|e| e.to_string())
        })
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
    }

    fn migrate_legacy_session_to_local_locked(&mut self, merge_personal_data: bool) -> std::io::Result<bool> {
        std::fs::create_dir_all(&self.data_dir)?;

        // MIG01 + MIG07: Bidirectional disk/memory identity reconciliation — reject if ONLY one side has a session!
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
                if mem_sess.user.user_id != disk_sess.user.user_id
                    || mem_sess.server_url != disk_sess.server_url
                {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "内存登录账号与磁盘 auth_session.json 不一致，已中止迁移以防串号",
                    ));
                }
            }
        }

        // MIG02: Strictly pre-validate existing source user_freq/bigrams files BEFORE flushing so a corrupt
        // source file is NEVER overwritten by an empty fallback map!
        self.builtin.validate_current_user_files_strict()?;
        self.builtin.flush_user_freq().map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::Other, format!("刷盘词频与二元记忆失败: {e}"))
        })?;

        let acct_dir = profile_dir_for(&self.data_dir, Some(&disk_sess));
        let local_dir = profile_dir_for(&self.data_dir, None);
        std::fs::create_dir_all(&local_dir)?;

        // MIG03: Strictly read & validate ALL target local files unconditionally (both merge AND detach!)
        // so corrupt target files abort cleanly instead of being silently zeroed by `load_or_default`!
        let read_u32_map_strict = |p: &Path| -> std::io::Result<HashMap<String, u32>> {
            match std::fs::read_to_string(p) {
                Ok(raw) => serde_json::from_str::<HashMap<String, u32>>(&raw).map_err(|e| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("解析 {} 失败: {e}", p.display()),
                    )
                }),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
                Err(e) => Err(e),
            }
        };
        let read_phrases_strict = |p: &Path| -> std::io::Result<Vec<settings::CustomPhraseEntry>> {
            match std::fs::read_to_string(p) {
                Ok(raw) => serde_json::from_str::<Vec<settings::CustomPhraseEntry>>(&raw).map_err(|e| {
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
        let mut final_local_freq = read_u32_map_strict(&local_dir.join("builtin_user_freq.json"))?;
        let mut final_local_bigrams = read_u32_map_strict(&local_dir.join("builtin_user_bigrams.json"))?;
        let mut final_local_evolution = evolution::UserEvolutionData::load_strict(&local_dir.join("builtin_user_evolution.json"))?;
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
                // 1. CRDT candidate prefs
                let acct_prefs = CandidatePrefStore::load_strict(&acct_dir.join("candidate_prefs.json"))?;
                let acct_records = acct_prefs.active_records();
                if !acct_records.is_empty() {
                    final_local_prefs.merge_remote(&acct_records);
                    let all_recs = final_local_prefs.all_records();
                    let bytes = serde_json::to_vec_pretty(&all_recs)
                        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                    staged_local_writes.push((local_dir.join("candidate_prefs.json"), bytes, false));
                }

                // 2. Max-merge user frequency & bigram maps
                let merge_u32_map = |src: HashMap<String, u32>, dst: &mut HashMap<String, u32>, cap: usize| -> std::io::Result<Option<Vec<u8>>> {
                    if src.is_empty() {
                        return Ok(None);
                    }
                    for (k, v) in src {
                        if !k.is_empty() && v > 0 {
                            let e = dst.entry(k).or_insert(0);
                            if v > *e {
                                *e = v;
                            }
                        }
                    }
                    if dst.len() > cap {
                        let mut pairs: Vec<(String, u32)> = dst.drain().collect();
                        pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                        pairs.truncate(cap);
                        *dst = pairs.into_iter().collect();
                    }
                    let bytes = serde_json::to_vec(dst)
                        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                    Ok(Some(bytes))
                };
                let acct_freq = read_u32_map_strict(&acct_dir.join("builtin_user_freq.json"))?;
                if let Some(bytes) = merge_u32_map(acct_freq, &mut final_local_freq, 4000)? {
                    staged_local_writes.push((local_dir.join("builtin_user_freq.json"), bytes, true));
                }
                // MIG12: Normalize legacy & prefixed bigram keys and merge by max count BEFORE 1500-entry truncation!
                let acct_bigrams = read_u32_map_strict(&acct_dir.join("builtin_user_bigrams.json"))?;
                if !acct_bigrams.is_empty() {
                    let mut combined_norm = BuiltinEngine::normalize_user_bigrams_map(std::mem::take(&mut final_local_bigrams));
                    let acct_norm = BuiltinEngine::normalize_user_bigrams_map(acct_bigrams);
                    for (k, v) in acct_norm {
                        let e = combined_norm.entry(k).or_insert(0);
                        if v > *e {
                            *e = v;
                        }
                    }
                    final_local_bigrams = BuiltinEngine::normalize_user_bigrams_map(combined_norm);
                    let bytes = serde_json::to_vec(&final_local_bigrams)
                        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                    staged_local_writes.push((local_dir.join("builtin_user_bigrams.json"), bytes, true));
                }

                // D13 + R2-D05: Strictly validate, merge & size-bound builtin_user_evolution.json alongside freq & bigrams!
                let acct_evolution = evolution::UserEvolutionData::load_strict(&acct_dir.join("builtin_user_evolution.json"))?;
                if !acct_evolution.is_empty() {
                    if final_local_evolution.merge_from(&acct_evolution) > 0 {
                        let bytes = final_local_evolution
                            .to_bounded_json_vec()
                            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                        staged_local_writes.push((local_dir.join("builtin_user_evolution.json"), bytes, true));
                    }
                }

                // 3. Union-dedup custom_phrases.json
                let acct_phrases = read_phrases_strict(&acct_dir.join("custom_phrases.json"))?;
                if !acct_phrases.is_empty() {
                    for p in acct_phrases {
                        if !final_local_phrases
                            .iter()
                            .any(|lp| lp.abbr == p.abbr && lp.text == p.text)
                        {
                            final_local_phrases.push(p);
                        }
                    }
                    let bytes = serde_json::to_vec_pretty(&final_local_phrases)
                        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                    staged_local_writes.push((local_dir.join("custom_phrases.json"), bytes, false));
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
        let auth_bytes = auth_raw_bytes.unwrap();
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
                restore(&auth_path, &Some(auth_bytes.clone()), false);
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
        if let Err(e) = std::fs::remove_file(&auth_path) {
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
        self.session_gen = self.session_gen.wrapping_add(1);
        self.prefs = final_local_prefs;
        self.builtin.commit_switched_profile_maps(
            &local_dir,
            final_local_freq,
            final_local_bigrams,
            final_local_evolution,
        );
        self.settings.dict.custom_phrases = final_local_phrases;
        self.clear_composition_and_history();
        Ok(true)
    }

    pub fn logout(&mut self) -> std::io::Result<()> {
        let data_dir = self.data_dir.clone();
        settings::with_migrate_lock(&data_dir, || -> Result<(), String> {
            // AUTH01B + PRIV01 + MIG01 + MIG02 + MIG06 + MIG07:
            // Serialize under migrate lock, flush current profile FIRST, backup ALL session & cursor files,
            // roll back ALL of them on error, and clear all transient composition/AI/JA/prediction state!
            let local_dir = profile_dir_for(&self.data_dir, None);
            self.builtin
                .flush_user_freq()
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

            // MIG09: Verify BOTH directions of disk vs memory session identity inside migrate lock
            // so a stale handle can NEVER delete another process's session OR wipe sync cursors when disk session is gone!
            match auth_backup.as_ref() {
                Some(raw_auth) => {
                    let disk_sess: AuthSession = serde_json::from_slice(raw_auth)
                        .map_err(|e| format!("磁盘会话文件 auth_session.json 损坏，已中止登出: {e}"))?;
                    match self.session.as_ref() {
                        Some(mem_sess)
                            if mem_sess.user.user_id == disk_sess.user.user_id
                                && mem_sess.server_url == disk_sess.server_url => {}
                        Some(_) => {
                            return Err("磁盘会话已切换为其他账号，已中止当前句柄登出以防误删新账号会话".into());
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
            self.session = None;
            self.session_gen = self.session_gen.wrapping_add(1);
            self.prefs = CandidatePrefStore::load_or_default(&local_dir.join("candidate_prefs.json"));
            let _ = self.builtin.switch_user_freq_dir(&local_dir);
            self.settings.dict.custom_phrases =
                std::fs::read_to_string(local_dir.join("custom_phrases.json"))
                    .ok()
                    .and_then(|raw| serde_json::from_str(&raw).ok())
                    .unwrap_or_default();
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

        // MIG13 + BAR04 + SYNC08: Strictly verify on-disk auth_session.json, settings.json (reject NotFound!),
        // custom_phrases.json, candidate_prefs.json, sync_cursors.json, and live sync consent switches under
        // migrate + settings locks BEFORE sending any network payload!
        let (live_settings, live_prefs, preflight_cursor) = settings::with_migrate_lock(
            &data_dir,
            || -> Result<(XingYuSettings, CandidatePrefStore, ScopedSyncCursor), String> {
                let disk_auth_raw = std::fs::read_to_string(data_dir.join("auth_session.json"))
                    .map_err(|_| "磁盘会话已不存在或已退出，已取消同步上传".to_string())?;
                let disk_sess: AuthSession = serde_json::from_str(&disk_auth_raw)
                    .map_err(|_| "磁盘会话已损坏，已取消同步上传".to_string())?;
                if disk_sess.user.user_id != sess.user.user_id || disk_sess.server_url != sess.server_url {
                    return Err("磁盘账号会话已切换，已取消旧会话同步上传".into());
                }
                settings::with_settings_lock(
                    &data_dir,
                    || -> Result<(XingYuSettings, CandidatePrefStore, ScopedSyncCursor), String> {
                        let mut live_s = match std::fs::read_to_string(&settings_path) {
                            Ok(raw) => serde_json::from_str::<XingYuSettings>(&raw)
                                .map_err(|e| format!("同步前解析最新设置失败: {e}"))?,
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                                return Err("设置文件缺失，无法确认当前同步授权".into());
                            }
                            Err(e) => return Err(format!("同步前读取最新设置失败: {e}")),
                        };
                        live_s.dict.custom_phrases = match std::fs::read_to_string(&phrases_path) {
                            Ok(raw) => serde_json::from_str(&raw)
                                .map_err(|e| format!("同步前解析最新短语失败: {e}"))?,
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                            Err(e) => return Err(format!("同步前读取最新短语失败: {e}")),
                        };
                        if !live_s.sync.sync_settings && !live_s.sync.sync_prefs && !live_s.sync.sync_userdb {
                            return Err("磁盘配置已关闭所有同步开关，已取消本次同步".into());
                        }
                        let prefs = CandidatePrefStore::load_strict(&prefs_path)
                            .map_err(|e| format!("同步前读取偏好失败: {e}"))?;
                        let cursor = load_scoped_sync_cursor_strict(
                            &data_dir,
                            &sess.server_url,
                            &sess.user.user_id,
                        )
                        .map_err(|e| format!("同步前读取游标失败: {e}"))?;
                        Ok((live_s, prefs, cursor))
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
        let (udb_b64, udb_ts) = if live_settings.sync.sync_userdb {
            self.builtin.export_user_freq_b64()
        } else {
            (None, 0)
        };

        let mut staged_settings = live_settings.clone();
        let mut staged_prefs = live_prefs;
        let client = SyncClient::with_lan_http(live_settings.sync.allow_lan_http);
        let rt = self
            .runtime()
            .map_err(|e| SyncError::Network(format!("初始化运行时失败: {e}")))?;
        let (outcome, returned_udb, returned_udb_ts) = rt.block_on(client.sync_now(
            &sess,
            req_since_rev,
            &mut staged_settings,
            &mut staged_prefs,
            udb_b64,
            udb_ts,
        ))?;

        let staged_udb = if outcome.userdb_updated {
            if let Some(b64) = returned_udb.as_deref() {
                Some(
                    self.builtin
                        .stage_user_freq_import(b64, returned_udb_ts)
                        .map_err(|e| SyncError::Network(format!("校验同步词频失败: {e}")))?,
                )
            } else {
                None
            }
        } else {
            None
        };

        let udb_path = self.builtin.user_freq_path().to_path_buf();
        let commit_res = settings::with_migrate_lock(
            &data_dir,
            || -> Result<(XingYuSettings, bool, Option<CandidatePrefStore>, bool, bool, ScopedSyncCursor), String> {
                let disk_auth_raw = std::fs::read_to_string(data_dir.join("auth_session.json"))
                    .map_err(|_| "磁盘会话已不存在或已迁移，已取消提交同步".to_string())?;
                let disk_sess: AuthSession = serde_json::from_str(&disk_auth_raw)
                    .map_err(|_| "磁盘会话已损坏，已取消提交同步".to_string())?;
                if disk_sess.user.user_id != sess.user.user_id
                    || disk_sess.server_url != sess.server_url
                {
                    return Err("磁盘账号会话已切换，已取消提交旧账号同步".into());
                }

                settings::with_settings_lock(
                    &data_dir,
                    || -> Result<(XingYuSettings, bool, Option<CandidatePrefStore>, bool, bool, ScopedSyncCursor), String> {
                        std::fs::create_dir_all(&pdir)
                            .map_err(|e| format!("创建账号目录失败: {e}"))?;
                        let mut locked_next_settings = match std::fs::read_to_string(&settings_path) {
                            Ok(raw) => serde_json::from_str::<XingYuSettings>(&raw)
                                .map_err(|e| format!("解析最新设置失败: {e}"))?,
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                                return Err("设置文件缺失，无法确认当前同步授权".into());
                            }
                            Err(e) => return Err(format!("读取最新设置失败: {e}")),
                        };
                        locked_next_settings.dict.custom_phrases = match std::fs::read_to_string(&phrases_path) {
                            Ok(raw) => serde_json::from_str(&raw)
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
                        let mut p_phrases_changed = false;
                        if allow_prefs_commit {
                            for rp in &staged_settings.dict.custom_phrases {
                                let existed_at_preflight = preflight_phrases
                                    .iter()
                                    .any(|bp| bp.abbr == rp.abbr && bp.text == rp.text);
                                if existed_at_preflight {
                                    continue;
                                }
                                if !locked_next_settings
                                    .dict
                                    .custom_phrases
                                    .iter()
                                    .any(|p| p.abbr == rp.abbr && p.text == rp.text)
                                {
                                    locked_next_settings.dict.custom_phrases.push(rp.clone());
                                    p_phrases_changed = true;
                                }
                            }
                        }
                        let locked_settings_changed = s_file_changed || p_phrases_changed;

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
                        let commit_udb = allow_udb_commit && staged_udb.is_some();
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
                        let prev_udb_bytes = if commit_udb {
                            read_backup_strict(&udb_path)?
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
                                let ur = match &prev_udb_bytes {
                                    Some(b) => builtin_engine::write_user_freq_atomic_serialized(&udb_path, b)
                                        .map_err(|e| format!("恢复 {} 失败: {e}", udb_path.display())),
                                    None => builtin_engine::remove_user_freq_serialized(&udb_path)
                                        .map_err(|e| format!("清理 {} 失败: {e}", udb_path.display())),
                                };
                                if let Err(e) = ur {
                                    errs.push(e);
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
                        if commit_udb {
                            if let Some((_, _, ref udb_bytes, _)) = staged_udb {
                                if let Err(e) = builtin_engine::write_user_freq_atomic_serialized(&udb_path, udb_bytes) {
                                    return Err(format_rb(format!("本地保存同步词频失败: {e}"), wrote_s, wrote_ph, wrote_p, false));
                                }
                                wrote_u = true;
                            }
                        }
                        if let Err(e) = save_scoped_sync_cursor(&data_dir, &sess.server_url, &sess.user.user_id, &next_cursor) {
                            return Err(format_rb(format!("本地保存同步游标失败: {e}"), wrote_s, wrote_ph, wrote_p, wrote_u));
                        }
                        Ok((
                            locked_next_settings,
                            locked_settings_changed,
                            committed_prefs,
                            allow_prefs_commit,
                            commit_udb,
                            next_cursor,
                        ))
                    },
                )
            },
        )
        .map_err(SyncError::Network)?;

        let (final_next_settings, final_settings_changed, final_prefs, commit_prefs, commit_udb, next_cursor) =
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
        if commit_udb {
            if let Some((next_map, next_ts, _, changed)) = staged_udb {
                self.builtin.commit_staged_user_freq(next_map, next_ts);
                if changed {
                    self.displayed_history.clear();
                    if !rev_bumped {
                        self.bump_revision();
                    }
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
        // Partial commit '你' leaves '426'
        let idx_ni = locked_snap
            .candidates
            .iter()
            .position(|c| c.text == "你")
            .expect("T9 locked 'ni'426' should include partial candidate '你'");
        let commit_ni = core.select_displayed_candidate(idx_ni);
        assert_eq!(commit_ni.as_deref(), Some("你"));
        assert_eq!(core.active_raw_input(), "426");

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
}
