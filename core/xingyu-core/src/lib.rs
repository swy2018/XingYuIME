pub mod ai_client;
pub mod builtin_engine;
pub mod extra_dicts;
pub mod phrases;
pub mod prefs;
pub mod rime_engine;
pub mod schema_compiler;
pub mod settings;
pub mod skins;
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

fn is_active_url_prefix(lower: &str) -> bool {
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("ftp://")
        || lower.starts_with("file:/")
        || lower.starts_with("mailto:")
        || lower.starts_with("www.")
}

fn looks_like_url_or_email(raw: &str, next_ch: char) -> bool {
    let lower = raw.to_ascii_lowercase();
    let active_url = is_active_url_prefix(&lower);
    if active_url {
        // Note: Exclude '[' and ']' because wanxiang_pro's lua_processor@*wanxiang.super_processor
        // runs before recognizer and interprets '['/']' as select-first/last-char, destroying the URL!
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
        ':' => matches!(lower.as_str(), "http" | "https" | "ftp" | "mailto" | "file"),
        '.' => lower.contains('@') || lower.contains('.') || lower == "www",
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
    let key = sync_cursor_scope_key(&s.server_url, &s.user.user_id);
    if let Ok(raw) = std::fs::read_to_string(data_dir.join("sync_cursors.json")) {
        if let Ok(map) = serde_json::from_str::<HashMap<String, ScopedSyncCursor>>(&raw) {
            if let Some(cur) = map.get(&key) {
                return cur.clone();
            }
        }
    }
    // SYNC02: Never inherit sync_rev into missing prefs_sync_rev; always start prefs from 0!
    ScopedSyncCursor::default()
}

pub fn save_scoped_sync_cursor(
    data_dir: &Path,
    server_url: &str,
    user_id: &str,
    cursor: &ScopedSyncCursor,
) -> std::io::Result<()> {
    let path = data_dir.join("sync_cursors.json");
    let mut map: HashMap<String, ScopedSyncCursor> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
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
    if !path.exists() {
        return Ok(());
    }
    let mut map: HashMap<String, ScopedSyncCursor> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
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
    ephemeral_no_learn: bool,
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
            ephemeral_no_learn: false,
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
    /// returns evicted maps + `(wake_cb, rev)` so callers drop memory and fire UI wake OUTSIDE the core mutex!
    pub fn drop_extra_dicts_memory(
        &mut self,
    ) -> Option<(
        (
            HashMap<String, Vec<(String, u32)>>,
            HashMap<String, Vec<(String, u32)>>,
        ),
        Arc<WakeRegistry>,
        u64,
    )> {
        self.extra_dict_epoch = self.extra_dict_epoch.wrapping_add(1);
        let old_maps = self.builtin.clear_extra_dicts_memory()?;
        self.displayed_history.clear();
        let rev = self.bump_revision();
        Some((old_maps, self.wake_cb.clone(), rev))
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

    /// A24: Disable local frequency learning across both BuiltinEngine and RimeEngine.
    pub fn set_ephemeral_no_learn(&mut self, no_learn: bool) {
        self.ephemeral_no_learn = no_learn;
        self.builtin.set_ephemeral_no_learn(no_learn);
        if let Some(r) = self.rime.as_mut() {
            r.set_ephemeral_no_learn(no_learn);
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
            if let Some(ascii) = preserved_ascii {
                r.set_option("ascii_mode", ascii);
            } else if self.current_app.is_none() {
                r.set_option("ascii_mode", initial_ascii);
            }
        }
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

    /// DICT02: Redeploy Rime extra-dict configuration independently without touching BuiltinEngine maps.
    pub fn deploy_rime_only(&mut self) -> Result<(), String> {
        let Some(user_dir) = self.rime_user_dir.clone() else {
            return Ok(());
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
            let Some(r) = self.rime.as_mut() else {
                return Err("librime 引擎未就绪，无法部署方案".into());
            };
            if schema_compiler::restore_cached_build(&user_dir, &prep.hash)
                && r.reinit_session().is_ok()
                && r.has_valid_session()
            {
                schema_compiler::mark_deployed_hash(&user_dir, &prep.hash)
                    .map_err(|e| format!("写入部署标记失败: {e}"))?;
            } else {
                r.deploy_workspace(true)?;
                if !r.has_valid_session() {
                    return Err("部署后会话失效".into());
                }
                let _ = schema_compiler::save_cached_build(&user_dir, &prep.hash);
                schema_compiler::mark_deployed_hash(&user_dir, &prep.hash)
                    .map_err(|e| format!("写入部署标记失败: {e}"))?;
            }
            self.displayed_history.clear();
            self.bump_revision();
        }
        Ok(())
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
        self.clear_ai_state();
        self.displayed_history.clear();

        // RUST05 + B09A: Preserve active application's CN/EN mode AND active runtime TW/JP mode across hot-reload
        // when disk `schema_id` did not change (so iOS/macOS AI pre-check reload never resets JP/TW mode!).
        let preserved_ascii = Some(
            self.rime
                .as_ref()
                .map(|r| r.get_option("ascii_mode"))
                .unwrap_or_else(|| self.builtin.get_option("ascii_mode")),
        );
        let preserved_runtime_schema = if new_settings.input.schema_id == prev_settings.input.schema_id {
            let cur_ja = self
                .rime
                .as_ref()
                .map(|r| r.current_schema_id() == "jaroomaji")
                .unwrap_or_else(|| self.builtin.current_schema_id() == "jaroomaji");
            let cur_tw = self
                .rime
                .as_ref()
                .map(|r| r.get_option("s2tw"))
                .unwrap_or_else(|| self.builtin.get_option("s2tw"));
            Some((cur_ja, cur_tw))
        } else {
            None
        };

        // RUST04B: If a previous deploy failure dropped self.rime, re-initialize it so reload can recover!
        if self.rime.is_none() {
            if let (Some(dll), Some(shared), Some(user)) = (
                self.rime_dll_path.clone(),
                self.rime_shared_dir.clone(),
                self.rime_user_dir.clone(),
            ) {
                let log_dir = self.data_dir.join("logs");
                let engine = RimeEngine::initialize(&dll, &shared, &user, &log_dir)
                    .map_err(|e| format!("无法重新初始化 librime 引擎: {e}"))?;
                self.rime = Some(engine);
            }
        }

        if let Some(user_dir) = self.rime_user_dir.clone() {
            let has_dicts = user_dir.join("dicts").is_dir()
                || self
                    .rime_shared_dir
                    .as_ref()
                    .map(|d| d.join("dicts").is_dir())
                    .unwrap_or(false);
            let prep = schema_compiler::prepare_rime_user_config_with_extras(
                &user_dir,
                &new_settings,
                Some(&self.data_dir),
                self.rime_shared_dir.as_deref(),
            )
            .map_err(|e| format!("写入方案配置失败: {e}"))?;
            if prep.needs_deploy && has_dicts {
                let Some(r) = self.rime.as_mut() else {
                    return Err("librime 引擎未就绪，无法部署方案".into());
                };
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
                    // RUST04 + DICT02: Unified rollback restoring prev_settings AND prev extra-dict overrides!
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
                                if eng.has_valid_session() && eng.deploy_workspace(true).is_ok() && eng.has_valid_session() {
                                    let _ = schema_compiler::mark_deployed_hash(&user_dir, &rp.hash);
                                } else {
                                    self.rime = None;
                                    rollback_note = "（旧会话未能恢复，下次重载将自动重建）".into();
                                }
                            }
                        }
                        Err(re) => {
                            rollback_note = format!("（回滚配置失败: {re}）");
                        }
                    }
                    self.settings = prev_settings;
                    self.prefs = prev_prefs;
                    self.apply_runtime_options(preserved_ascii);
                    self.displayed_history.clear();
                    self.bump_revision();
                    return Err(format!("方案热部署失败: {err_msg}{rollback_note}"));
                }
            }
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
        self.extra_dict_epoch = self.extra_dict_epoch.wrapping_add(1);
        self.builtin.switch_user_freq_dir(&new_profile_dir);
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
        self.apply_runtime_options(preserved_ascii);
        if let Some((was_ja, was_tw)) = preserved_runtime_schema {
            if let Some(r) = self.rime.as_mut() {
                if was_ja {
                    r.select_schema("jaroomaji");
                } else {
                    r.select_schema("wanxiang_pro");
                    r.set_option("s2tw", was_tw);
                }
            } else if was_ja {
                self.builtin.select_schema("jaroomaji");
            } else {
                self.builtin.select_schema("wanxiang_pro");
                self.builtin.set_option("s2tw", was_tw);
            }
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

        self.current_app = Some(norm);
        if let Some(r) = self.rime.as_mut() {
            r.set_option("ascii_mode", target_ascii);
        } else {
            self.builtin.set_option("ascii_mode", target_ascii);
        }
        self.displayed_history.clear();
        self.bump_revision();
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
        let mut commit = None;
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
        self.clear_ai_state();
        self.displayed_history.clear();
        self.bump_revision();
        commit
    }

    /// Mode commands: 0=toggle CN/EN, 1=toggle Taiwan Traditional, 2=toggle Full Japanese, 3=toggle CN/EN punct, 4=accent picker
    pub fn toggle_mode(&mut self, cmd: u32) {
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
            _ => {}
        }
        self.clear_ai_state();
        self.displayed_history.clear();
        self.bump_revision();
    }

    pub fn reset_sync_rev(&mut self) -> std::io::Result<()> {
        self.sync_rev = 0;
        self.prefs_sync_rev = 0;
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
        Ok(())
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
        if let Some(r) = self.rime.as_mut() {
            r.clear();
        }
        self.builtin.clear();
        self.clear_ai_state();
        self.displayed_history.clear();
        self.bump_revision();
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
        let tag = if res.mode == "ja" { "✨日AI" } else { "✨AI" };
        let comment = format!("{tag} {}ms", res.latency_ms);
        if !st.candidates.iter().any(|c| c.text == res.text) {
            st.candidates.insert(
                0,
                CandidateItem {
                    text: res.text,
                    comment,
                    kind: "ai_mixed".into(),
                    is_pinned: false,
                },
            );
            st.candidates.truncate(5);
        }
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
                if let Some(r) = self.rime.as_ref() {
                    r.snapshot_with_sources(&self.prefs, ai_cands, &custom_phrases, loading, status)
                        .1
                } else {
                    self.builtin
                        .snapshot_with_sources(
                            &self.settings,
                            &self.prefs,
                            ai_cands,
                            &custom_phrases,
                            loading,
                            status,
                        )
                        .1
                }
            }
        };

        let chosen = sources.get(display_index).cloned();
        let out = match chosen {
            Some(CandidateSource::Ai(text)) | Some(CandidateSource::CustomPhrase(text)) => {
                if let Some(r) = self.rime.as_mut() {
                    r.clear();
                } else {
                    self.builtin.clear();
                }
                self.clear_ai_state();
                Some(text)
            }
            Some(CandidateSource::Accent(text)) => {
                if let Some(r) = self.rime.as_mut() {
                    r.exit_accent_mode();
                } else {
                    self.builtin.exit_accent_mode();
                }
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
                if commit.is_some() || after_raw != prev_raw {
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
            self.last_was_digit = false;
            return (false, None);
        }

        let is_release = (mask & (1 << 30)) != 0;
        let shift = (mask & (1 << 0)) != 0;
        let lock = (mask & (1 << 1)) != 0;
        let ctrl = (mask & (1 << 2)) != 0;
        let alt = (mask & (1 << 3)) != 0;

        // Global Ctrl+Shift shortcuts (Taiwan Traditional / Full Japanese / Accent Picker)
        if !is_release && ctrl && shift && !alt {
            if keycode == b'F' as i32 || keycode == b'f' as i32 {
                self.toggle_mode(1);
                return (true, None);
            }
            if keycode == b'J' as i32 || keycode == b'j' as i32 {
                self.toggle_mode(2);
                return (true, None);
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
        let is_plain_alpha = (b'a' as i32..=b'z' as i32).contains(&effective_keycode)
            && !shift
            && !select_keys_has_letter;
        let needs_pre_snapshot = matches!(
            effective_keycode,
            0x20 | 0xFF09 | 0xFF0D | 0xFF51..=0xFF56
        ) || ((0x21..=0x7E).contains(&effective_keycode) && !is_plain_alpha);

        if was_composing
            && needs_pre_snapshot
            && ((!is_release && !shift && !ctrl && !alt) || is_shift_space || is_shifted_digit)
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
                let (snap, sources, keys) = if let Some(r) = self.rime.as_ref() {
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

                // W25: Allow Tab AI mixed-input trigger whenever composing (even when local candidates are temporarily empty!)
                if snap.is_composing
                    && effective_keycode == 0xFF09
                    && self.settings.ai.enabled
                    && !sensitive
                {
                    if self.trigger_ai_async(None).is_ok() {
                        return (true, None);
                    }
                }

                // Standard Enter key behavior (applies even when local candidates are temporarily empty)
                if snap.is_composing && effective_keycode == 0xFF0D {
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
                let is_display_nav_key = matches!(
                    effective_keycode,
                    0xFF51..=0xFF56 | 0x2D | 0x3D | 0x2C | 0x2E
                );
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
                        // URL01: When already inside a recognized URL prefix on librime, apply URL rules FIRST
                        // (allowing IPv6 '[' / ']' and matrix ';' before blocking brackets!).
                        let is_url_cont =
                            self.rime.is_some() && looks_like_url_or_email(&before_raw, ch);
                        if !is_url_cont && (ch == '[' || ch == ']') {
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
                            // PUNC01: BuiltinEngine only accepts alnum, speller ';', Xiaohe '/', "'", and JA '-'
                            ch.is_ascii_alphanumeric()
                                || is_sp_semicolon
                                || is_xiaohe_slash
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
                                    self.builtin.clear();
                                }
                                self.clear_ai_state();
                                self.displayed_history.clear();
                                self.bump_revision();
                                return (true, Some(out));
                            }
                        }
                    }

                    let selected_idx = if effective_keycode == 0x20 {
                        Some(snap.highlighted_index.max(0) as usize)
                    } else if (0x21..=0x7E).contains(&effective_keycode) {
                        let ch = (effective_keycode as u8) as char;
                        let effective_keys = if select_keys.is_empty() {
                            "123456789"
                        } else {
                            select_keys.as_str()
                        };
                        effective_keys.chars().position(|k| k == ch)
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
                let is_url_cont = self.rime.is_some() && looks_like_url_or_email(&before_raw, ch);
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
            if self.settings.input.smart_punct_after_number
                && self.last_was_digit
                && (effective_keycode == b'.' as i32 || effective_keycode == b':' as i32)
            {
                self.last_was_digit = false;
                let ch = (effective_keycode as u8) as char;
                return (true, Some(ch.to_string()));
            }
            if !shift && (b'0' as i32..=b'9' as i32).contains(&effective_keycode) {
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
                0xFF53 | 0xFF54 | 0xFF56 | 0x3D | 0x2E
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

        let (mut handled, mut commit) = match self.rime.as_mut() {
            Some(r) => r.process_key(effective_keycode, effective_mask),
            None => self.builtin.process_key_with_total(
                effective_keycode,
                effective_mask,
                &self.settings,
                builtin_merged_total,
            ),
        };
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
                    "(" => Some("()"),
                    "[" => Some("[]"),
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
        // AI01: Cancel inflight/displayed AI whenever composition text, schema, or commit changes (including Shift+A!)
        let after_raw = self.active_raw_input();
        let after_schema = self.active_schema_id();
        if commit.is_some() || after_raw != before_raw || after_schema != before_schema {
            self.clear_ai_state();
        }
        if handled || commit.is_some() {
            self.displayed_history.clear();
            self.bump_revision();
        }
        (handled, commit)
    }

    /// Non-blocking async AI trigger: bumps revision and invokes registered wake callback when ready.
    pub fn trigger_ai_async(&mut self, context: Option<String>) -> Result<(), String> {
        // A05: Enforce explicit opt-in ai.enabled gate at core boundary
        if !self.settings.ai.enabled {
            return Err("AI 混输未启用".into());
        }
        let raw_code = self.active_raw_input();
        if raw_code.len() < 2 {
            return Err("输入过短".into());
        }
        if self.settings.ai.endpoint_url.trim().is_empty() {
            return Err("未配置 AI 推理服务地址".into());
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
        let req = AiRequest {
            raw_code,
            mode,
            input_mode: Some(self.settings.input.input_mode.clone()),
            shuangpin_scheme: Some(self.settings.input.shuangpin_scheme.clone()),
            context,
            rejected_outputs: rejected,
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
        // A05: Enforce explicit opt-in ai.enabled gate at core boundary
        if !self.settings.ai.enabled {
            return Err("AI 混输未启用".into());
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
        let req = AiRequest {
            raw_code,
            mode,
            input_mode: Some(self.settings.input.input_mode.clone()),
            shuangpin_scheme: Some(self.settings.input.shuangpin_scheme.clone()),
            context,
            rejected_outputs: rejected,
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
        let url = self.settings.ai.endpoint_url.clone();
        let token = self.settings.ai.api_token.clone();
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
        let custom_phrases = self.current_custom_phrases();
        let overlay = self.ai_overlay.lock().ok();
        let rev = self.state_revision.load(Ordering::Acquire);
        let ai_cands = overlay
            .as_ref()
            .map(|o| o.candidates.as_slice())
            .unwrap_or(&[]);
        let loading = overlay.as_ref().map(|o| o.loading).unwrap_or(false);
        let status = overlay.as_ref().map(|o| o.status.as_str()).unwrap_or("");
        let (snap, sources, _keys) = if let Some(r) = self.rime.as_ref() {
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
        self.record_displayed_sources(rev, sources);
        (rev, Some(snap))
    }

    pub fn snapshot(&self) -> Option<CompositionSnapshot> {
        let custom_phrases = self.current_custom_phrases();
        let overlay = self.ai_overlay.lock().ok();
        let ai_cands = overlay
            .as_ref()
            .map(|o| o.candidates.as_slice())
            .unwrap_or(&[]);
        let loading = overlay.as_ref().map(|o| o.loading).unwrap_or(false);
        let status = overlay.as_ref().map(|o| o.status.as_str()).unwrap_or("");
        if let Some(r) = self.rime.as_ref() {
            Some(r.snapshot(&self.prefs, ai_cands, &custom_phrases, loading, status))
        } else {
            Some(
                self.builtin
                    .snapshot_with_sources(
                        &self.settings,
                        &self.prefs,
                        ai_cands,
                        &custom_phrases,
                        loading,
                        status,
                    )
                    .0,
            )
        }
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
        // AUTH01B + PRIV01 + PRIV01-B: Preserve legacy local custom_phrases into local custom_phrases.json
        // BEFORE switching to a signed-in account profile, persist auth_session.json FIRST,
        // then switch personal prefs / user_freq / custom_phrases to the new account's isolated profile dir!
        if self.session.is_none() && !self.settings.dict.custom_phrases.is_empty() {
            let local_phrases_path = self.data_dir.join("custom_phrases.json");
            if !local_phrases_path.exists() {
                let bytes = serde_json::to_vec_pretty(&self.settings.dict.custom_phrases)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                settings::atomic_write_bytes(&local_phrases_path, &bytes)?;
            }
        }
        let user_changed = self
            .session
            .as_ref()
            .map(|old| old.user.user_id != sess.user.user_id || old.server_url != sess.server_url)
            .unwrap_or(true);
        let auth_path = self.data_dir.join("auth_session.json");
        let sess_bytes = serde_json::to_vec_pretty(&sess)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        settings::atomic_write_bytes(&auth_path, &sess_bytes)?;

        let new_pdir = profile_dir_for(&self.data_dir, Some(&sess));
        std::fs::create_dir_all(&new_pdir)?;
        self.settings.sync.server_url = sess.server_url.clone();
        self.session = Some(sess);
        self.session_gen = self.session_gen.wrapping_add(1);
        if user_changed {
            let cur = load_scoped_sync_cursor(&self.data_dir, self.session.as_ref());
            self.sync_rev = cur.sync_rev;
            self.prefs_sync_rev = cur.prefs_sync_rev;
            self.prefs = CandidatePrefStore::load_or_default(&new_pdir.join("candidate_prefs.json"));
            self.builtin.switch_user_freq_dir(&new_pdir);
            self.settings.dict.custom_phrases =
                std::fs::read_to_string(new_pdir.join("custom_phrases.json"))
                    .ok()
                    .and_then(|raw| serde_json::from_str(&raw).ok())
                    .unwrap_or_default();
            self.displayed_history.clear();
            self.bump_revision();
        }
        self.persist_settings_without_bump()
    }

    pub fn logout(&mut self) -> std::io::Result<()> {
        // AUTH01B + PRIV01: Remove auth_session.json on disk FIRST before mutating memory,
        // then switch personal prefs / user_freq / custom_phrases cleanly back to logged-out local profile!
        let auth_path = self.data_dir.join("auth_session.json");
        match std::fs::remove_file(&auth_path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        self.reset_sync_rev()?;
        self.session = None;
        self.session_gen = self.session_gen.wrapping_add(1);
        let local_dir = profile_dir_for(&self.data_dir, None);
        self.prefs = CandidatePrefStore::load_or_default(&local_dir.join("candidate_prefs.json"));
        self.builtin.switch_user_freq_dir(&local_dir);
        self.settings.dict.custom_phrases =
            std::fs::read_to_string(local_dir.join("custom_phrases.json"))
                .ok()
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default();
        self.displayed_history.clear();
        self.bump_revision();
        Ok(())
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
        let sync_prefs_enabled = self.settings.sync.sync_prefs;
        let req_since_rev = if sync_prefs_enabled {
            self.prefs_sync_rev
        } else {
            self.sync_rev
        };
        let (udb_b64, udb_ts) = if self.settings.sync.sync_userdb {
            self.builtin.export_user_freq_b64()
        } else {
            (None, 0)
        };

        // A14: Stage ALL merges (settings, prefs, user_freq, cursor) & pre-validate BEFORE writing disk;
        // roll back earlier file writes if any later write fails so memory and disk never diverge!
        let mut staged_settings = self.settings.clone();
        let mut staged_prefs = self.prefs.clone();
        let client = SyncClient::with_lan_http(self.settings.sync.allow_lan_http);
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

        let settings_path = self.data_dir.join("settings.json");
        let pdir = self.profile_dir();
        let _ = std::fs::create_dir_all(&pdir);
        let prefs_path = pdir.join("candidate_prefs.json");
        let phrases_path = pdir.join("custom_phrases.json");
        let udb_path = self.builtin.user_freq_path().to_path_buf();
        let prev_settings = if outcome.settings_updated {
            (settings_path.exists(), std::fs::read(&settings_path).ok(), phrases_path.exists(), std::fs::read(&phrases_path).ok())
        } else {
            (false, None, false, None)
        };
        let prev_prefs = if sync_prefs_enabled && outcome.prefs_merged.applied > 0 {
            (prefs_path.exists(), std::fs::read(&prefs_path).ok())
        } else {
            (false, None)
        };
        let prev_udb = if staged_udb.is_some() {
            (udb_path.exists(), std::fs::read(&udb_path).ok())
        } else {
            (false, None)
        };

        let restore_or_remove = |path: &Path, existed: bool, prev: &Option<Vec<u8>>| {
            if existed {
                if let Some(b) = prev {
                    let _ = settings::atomic_write_bytes(path, b);
                }
            } else {
                let _ = std::fs::remove_file(path);
            }
        };
        let rollback_files = |wrote_s: bool, wrote_p: bool, wrote_u: bool| {
            if wrote_s {
                restore_or_remove(&settings_path, prev_settings.0, &prev_settings.1);
                restore_or_remove(&phrases_path, prev_settings.2, &prev_settings.3);
            }
            if wrote_p {
                restore_or_remove(&prefs_path, prev_prefs.0, &prev_prefs.1);
            }
            if wrote_u {
                if prev_udb.0 {
                    if let Some(ref b) = prev_udb.1 {
                        let _ = builtin_engine::write_user_freq_atomic_serialized(&udb_path, b);
                    }
                } else {
                    let _ = builtin_engine::remove_user_freq_serialized(&udb_path);
                }
            }
        };

        let mut wrote_s = false;
        let mut wrote_p = false;
        let mut wrote_u = false;

        if outcome.settings_updated {
            let phrases_bytes = serde_json::to_vec_pretty(&staged_settings.dict.custom_phrases)
                .map_err(|e| SyncError::Network(format!("序列化短语失败: {e}")))?;
            settings::atomic_write_bytes(&phrases_path, &phrases_bytes)
                .map_err(|e| SyncError::Network(format!("本地保存同步短语失败: {e}")))?;
            let mut disk_s = staged_settings.clone();
            disk_s.dict.custom_phrases.clear();
            if let Err(e) = disk_s.save_atomic(&settings_path) {
                restore_or_remove(&phrases_path, prev_settings.2, &prev_settings.3);
                return Err(SyncError::Network(format!("本地保存同步设置失败: {e}")));
            }
            wrote_s = true;
        }
        if sync_prefs_enabled && outcome.prefs_merged.applied > 0 {
            if let Err(e) = staged_prefs.save_atomic(&prefs_path) {
                rollback_files(wrote_s, false, false);
                return Err(SyncError::Network(format!("本地保存同步偏好失败: {e}")));
            }
            wrote_p = true;
        }
        if let Some((_, _, ref udb_bytes, _)) = staged_udb {
            if let Err(e) = builtin_engine::write_user_freq_atomic_serialized(&udb_path, udb_bytes) {
                rollback_files(wrote_s, wrote_p, false);
                return Err(SyncError::Network(format!("本地保存同步词频失败: {e}")));
            }
            wrote_u = true;
        }
        let next_cursor = ScopedSyncCursor {
            sync_rev: outcome.server_rev,
            prefs_sync_rev: if sync_prefs_enabled {
                outcome.server_rev
            } else {
                self.prefs_sync_rev
            },
        };
        if let Err(e) = save_scoped_sync_cursor(&self.data_dir, &sess.server_url, &sess.user.user_id, &next_cursor) {
            rollback_files(wrote_s, wrote_p, wrote_u);
            return Err(SyncError::Network(format!("本地保存同步游标失败: {e}")));
        }

        // All disk persistence succeeded — commit staged state cleanly!
        let mut rev_bumped = false;
        if outcome.settings_updated {
            self.settings = staged_settings;
            self.clear_ai_state();
            self.displayed_history.clear();
            self.builtin.reload_extra_dicts(
                &self.data_dir,
                self.settings.dict.use_extended_dicts,
                &self.settings.dict.enabled_extra_dicts,
            );
            self.apply_runtime_options(None);
            self.clamp_builtin_page();
            self.bump_revision();
            rev_bumped = true;
        }
        if sync_prefs_enabled && outcome.prefs_merged.applied > 0 {
            self.prefs = staged_prefs;
            self.displayed_history.clear();
            if !rev_bumped {
                self.bump_revision();
                rev_bumped = true;
            }
        }
        if let Some((next_map, next_ts, _, changed)) = staged_udb {
            self.builtin.commit_staged_user_freq(next_map, next_ts);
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
}
