use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager, State};
use xingyu_core::ai_client::{AiClient, AiHealthReport};
use xingyu_core::auto_updater::{
    AssetUpdateProgress, AssetUpdateReport, AutoUpdateState, AutoUpdateStatusView,
};
use xingyu_core::prefs::{CandidatePrefStore, PrefRecord};
use xingyu_core::settings::XingYuSettings;
use xingyu_core::skins::{builtin_skins, SkinPreset};
use xingyu_core::sync_client::{AuthSession, UserProfile};
use xingyu_core::updater::{AppUpdateInfo, AppUpdateProgress};
use xingyu_core::XingYuCore;

pub struct AppState {
    pub core: Arc<Mutex<XingYuCore>>,
    pub ai: Arc<AiClient>,
    pub data_dir: PathBuf,
    pub cached_update: Mutex<Option<AppUpdateInfo>>,
    pub auto_update_launch: AtomicBool,
    pub lan_relay: Arc<Mutex<Option<xingyu_core::e2ee_sync::LanE2eeRelayHandle>>>,
    /// R3-09: Serialize E2EE sync transactions within Studio so two concurrent syncs can never overwrite `.xy_e2ee_commit.json`!
    pub e2ee_sync_mu: Arc<Mutex<()>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExtraDictsUpdateOutcome {
    pub report: AssetUpdateReport,
    pub dicts: Vec<xingyu_core::extra_dicts::ExtraDictStatus>,
    pub settings: XingYuSettings,
    pub reload_status: &'static str,
    pub reload_failed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reload_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionView {
    pub user: UserProfile,
    pub device_id: String,
    pub server_url: String,
}

impl From<&AuthSession> for SessionView {
    fn from(s: &AuthSession) -> Self {
        Self {
            user: s.user.clone(),
            device_id: s.device_id.clone(),
            server_url: s.server_url.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct BootstrapState {
    pub settings: XingYuSettings,
    pub prefs: Vec<PrefRecord>,
    pub session: Option<SessionView>,
    pub sync_rev: i64,
    pub e2ee_auth_rev: u64,
    pub platform: String,
    pub hostname: String,
    pub device_id: String,
    pub data_dir: String,
    pub has_windows_server: bool,
    pub server_running: bool,
    pub app_version: String,
    pub builtin_skins: Vec<SkinPreset>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MigrationOutcome {
    pub bootstrap: BootstrapState,
    pub reload_warning: Option<String>,
}

/// APP01-E + R9-02: Structured save outcome distinguishing clean reload vs server not running vs reload failure,
/// and optionally returning the post-commit durable disk `e2ee_auth_rev`!
#[derive(Debug, Clone, Serialize)]
pub struct SaveOutcome<T> {
    pub data: T,
    pub reload_status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub e2ee_auth_rev: Option<u64>,
}

fn notify_server_reload_status() -> &'static str {
    match send_pipe_command_detailed(7, 45_000) {
        PipeSendStatus::Ok => "ok",
        PipeSendStatus::NotRunning => "not_running",
        PipeSendStatus::CommFailed => "failed",
    }
}

fn current_platform_tag() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "windows"
    }
    #[cfg(target_os = "macos")]
    {
        "macos"
    }
    #[cfg(target_os = "android")]
    {
        "android"
    }
    #[cfg(target_os = "ios")]
    {
        "ios"
    }
    #[cfg(not(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "android",
        target_os = "ios"
    )))]
    {
        "linux"
    }
}

fn detect_hostname() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| format!("XingYu-{}", current_platform_tag()))
}

fn resolve_windows_data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            let dir = PathBuf::from(local_app_data).join("XingYuIME");
            if std::fs::create_dir_all(&dir).is_ok() {
                return Some(dir);
            }
        }
    }
    None
}

fn resolve_data_dir_headless() -> PathBuf {
    if let Some(dir) = resolve_windows_data_dir() {
        return dir;
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            let dir = PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("dev.xingyu.ime.studio");
            if std::fs::create_dir_all(&dir).is_ok() {
                return dir;
            }
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            let dir = PathBuf::from(xdg).join("dev.xingyu.ime.studio");
            if std::fs::create_dir_all(&dir).is_ok() {
                return dir;
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            let dir = PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("dev.xingyu.ime.studio");
            if std::fs::create_dir_all(&dir).is_ok() {
                return dir;
            }
        }
    }
    PathBuf::from(".").join("XingYuIME")
}

fn resolve_data_dir(app: &tauri::App) -> PathBuf {
    if let Some(dir) = resolve_windows_data_dir() {
        return dir;
    }
    app.path()
        .app_local_data_dir()
        .unwrap_or_else(|_| PathBuf::from(".").join("XingYuIME"))
}

fn run_headless_auto_update_models() {
    let data_dir = resolve_data_dir_headless();
    let settings = XingYuSettings::load_or_default(&data_dir.join("settings.json"));
    if !settings.advanced.auto_update_models {
        return;
    }
    let status = xingyu_core::auto_updater::inspect_auto_update_status(&data_dir, &settings);
    if !status.auto_update_models || !status.models_due {
        return;
    }
    let _ = tauri::async_runtime::block_on(
        xingyu_core::auto_updater::update_installed_models_async(&data_dir, &settings, |_| {}),
    );
}

#[cfg(target_os = "windows")]
fn find_windows_server_exe() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("XingYuServer.exe");
            if sibling.is_file() {
                return Some(sibling);
            }
            #[cfg(debug_assertions)]
            for ancestor in dir.ancestors().take(6) {
                let candidate = ancestor
                    .join("platforms")
                    .join("windows")
                    .join("build")
                    .join("XingYuServer.exe");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let installed = PathBuf::from(local_app_data)
            .join("XingYuIME")
            .join("XingYuServer.exe");
        if installed.is_file() {
            return Some(installed);
        }
    }
    None
}

#[cfg(not(target_os = "windows"))]
fn find_windows_server_exe() -> Option<PathBuf> {
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PipeSendStatus {
    Ok,
    NotRunning,
    CommFailed,
}

#[cfg(target_os = "windows")]
fn send_pipe_command_detailed(msg_type: u32, timeout_ms: u32) -> PipeSendStatus {
    send_pipe_command_with_payload(msg_type, &[], timeout_ms).0
}

#[cfg(target_os = "windows")]
fn send_pipe_command_with_payload(msg_type: u32, payload: &[u8], timeout_ms: u32) -> (PipeSendStatus, u32) {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    const FILE_GENERIC_READ: u32 = 0x00120089;
    const FILE_WRITE_DATA: u32 = 0x00000002;
    const FILE_WRITE_ATTRIBUTES: u32 = 0x00000100;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_OVERLAPPED: u32 = 0x40000000;
    const SECURITY_SQOS_PRESENT: u32 = 0x00100000;
    const SECURITY_ANONYMOUS: u32 = 0x00000000;
    const ERROR_FILE_NOT_FOUND: u32 = 2;
    const ERROR_IO_PENDING: u32 = 997;
    const WAIT_OBJECT_0: u32 = 0;

    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: *mut c_void,
    }

    unsafe extern "system" {
        fn GetCurrentProcessId() -> u32;
        fn ProcessIdToSessionId(pid: u32, sid: *mut u32) -> i32;
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            sa: *const c_void,
            disp: u32,
            flags: u32,
            tmpl: *mut c_void,
        ) -> isize;
        fn CreateEventW(sa: *const c_void, manual: i32, initial: i32, name: *const u16) -> *mut c_void;
        fn ResetEvent(h: *mut c_void) -> i32;
        fn WriteFile(h: isize, buf: *const u8, len: u32, written: *mut u32, ov: *mut Overlapped) -> i32;
        fn ReadFile(h: isize, buf: *mut u8, len: u32, read: *mut u32, ov: *mut Overlapped) -> i32;
        fn GetLastError() -> u32;
        fn WaitForSingleObject(h: *mut c_void, ms: u32) -> u32;
        fn GetOverlappedResult(h: isize, ov: *mut Overlapped, bytes: *mut u32, wait: i32) -> i32;
        fn CancelIoEx(h: isize, ov: *mut Overlapped) -> i32;
        fn CloseHandle(h: isize) -> i32;
    }

    let mut sid: u32 = 0;
    unsafe {
        ProcessIdToSessionId(GetCurrentProcessId(), &mut sid);
    }
    let pipe_path = format!(r"\\.\pipe\XingYuIME_v1_S{sid}");
    let wide: Vec<u16> = std::ffi::OsStr::new(&pipe_path)
        .encode_wide()
        .chain(Some(0))
        .collect();

    let h = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_GENERIC_READ | FILE_WRITE_DATA | FILE_WRITE_ATTRIBUTES,
            0,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
            ptr::null_mut(),
        )
    };
    if h == -1 {
        let err = unsafe { GetLastError() };
        return (
            if err == ERROR_FILE_NOT_FOUND {
                PipeSendStatus::NotRunning
            } else {
                PipeSendStatus::CommFailed
            },
            0,
        );
    }
    let ev = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    if ev.is_null() {
        unsafe { CloseHandle(h) };
        return (PipeSendStatus::CommFailed, 0);
    }

    let io_exact = |is_write: bool, buf: *mut u8, len: u32| -> bool {
        let mut done = 0u32;
        while done < len {
            let mut ov = Overlapped {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                h_event: ev,
            };
            unsafe { ResetEvent(ev) };
            let mut xfer = 0u32;
            let ok = unsafe {
                if is_write {
                    WriteFile(h, buf.add(done as usize), len - done, &mut xfer, &mut ov)
                } else {
                    ReadFile(h, buf.add(done as usize), len - done, &mut xfer, &mut ov)
                }
            };
            if ok == 0 {
                if unsafe { GetLastError() } != ERROR_IO_PENDING {
                    return false;
                }
                if unsafe { WaitForSingleObject(ev, timeout_ms) } != WAIT_OBJECT_0 {
                    unsafe {
                        CancelIoEx(h, &mut ov);
                        let mut dummy = 0u32;
                        GetOverlappedResult(h, &mut ov, &mut dummy, 1);
                    }
                    return false;
                }
                if unsafe { GetOverlappedResult(h, &mut ov, &mut xfer, 0) } == 0 {
                    return false;
                }
            }
            if xfer == 0 {
                return false;
            }
            done += xfer;
        }
        true
    };

    let mut req = [0u8; 32];
    req[0..4].copy_from_slice(&2u32.to_le_bytes());
    req[4..8].copy_from_slice(&msg_type.to_le_bytes());
    req[28..32].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    let mut resp = [0u8; 32];

    let mut ok = io_exact(true, req.as_mut_ptr(), 32);
    if ok && !payload.is_empty() {
        ok = io_exact(true, payload.as_ptr() as *mut u8, payload.len() as u32);
    }
    if ok {
        ok = io_exact(false, resp.as_mut_ptr(), 32);
    }
    unsafe {
        CloseHandle(ev as isize);
        CloseHandle(h);
    }
    if !ok {
        return (PipeSendStatus::CommFailed, 0);
    }
    let ver = u32::from_le_bytes([resp[0], resp[1], resp[2], resp[3]]);
    let handled = u32::from_le_bytes([resp[4], resp[5], resp[6], resp[7]]);
    let state_flags = u32::from_le_bytes([resp[12], resp[13], resp[14], resp[15]]);
    if ver == 2 && handled == 1 {
        (PipeSendStatus::Ok, state_flags)
    } else {
        (PipeSendStatus::CommFailed, state_flags)
    }
}

#[cfg(not(target_os = "windows"))]
fn send_pipe_command_detailed(_msg_type: u32, _timeout_ms: u32) -> PipeSendStatus {
    PipeSendStatus::NotRunning
}

#[cfg(not(target_os = "windows"))]
fn send_pipe_command_with_payload(_msg_type: u32, _payload: &[u8], _timeout_ms: u32) -> (PipeSendStatus, u32) {
    (PipeSendStatus::NotRunning, 0)
}

fn send_pipe_command(msg_type: u32) -> bool {
    let timeout_ms = if msg_type == 7 {
        45_000
    } else if msg_type == 18 {
        5_000
    } else {
        600
    };
    send_pipe_command_detailed(msg_type, timeout_ms) == PipeSendStatus::Ok
}

/// BAR03-C: Recursive object merge with explicit whole-object replacement for map/override keys (`skin_overrides`)
/// so clearing overrides (`skin_overrides: {}`) or switching skins NEVER resurrects old keys!
fn deep_merge_json(base: &mut serde_json::Value, patch: serde_json::Value) {
    match (base, patch) {
        (serde_json::Value::Object(bmap), serde_json::Value::Object(pmap)) => {
            for (k, v) in pmap {
                if k == "skin_overrides" {
                    bmap.insert(k, v);
                } else {
                    deep_merge_json(bmap.entry(k).or_insert(serde_json::Value::Null), v);
                }
            }
        }
        (slot, v) => {
            *slot = v;
        }
    }
}

#[tauri::command]
async fn get_bootstrap(state: State<'_, AppState>) -> Result<BootstrapState, String> {
    let core_arc = state.core.clone();
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // R8-05 + R9-02: Canonical lock order (`with_settings_lock` outer -> `core_arc.lock` inner) everywhere
        // AND snapshot durable disk `e2ee_auth_rev` atomically alongside `settings`!
        let (settings, prefs, session, sync_rev, e2ee_auth_rev, device_id) =
            xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
                let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
                // BAR03-B: Propagate disk reload/parse errors so corrupt disk settings are never silently masked!
                core.reload_from_disk_in_lock(false)
                    .map_err(|e| format!("读取本地配置文件失败: {e}"))?;
                let auth_rev = xingyu_core::e2ee_sync::current_e2ee_auth_rev_for_dir(&data_dir)?.disk_rev;
                Ok((
                    core.settings.clone(),
                    core.prefs.active_records(),
                    core.session.as_ref().map(SessionView::from),
                    core.sync_rev,
                    auth_rev,
                    core.device_id.clone(),
                ))
            })?;
        // Release core mutex BEFORE probing pipe IPC
        let server_running = send_pipe_command(8);
        Ok(BootstrapState {
            settings,
            prefs,
            session,
            sync_rev,
            e2ee_auth_rev,
            platform: current_platform_tag().to_string(),
            hostname: detect_hostname(),
            device_id,
            data_dir: data_dir.to_string_lossy().to_string(),
            has_windows_server: find_windows_server_exe().is_some(),
            server_running,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            builtin_skins: builtin_skins().to_vec(),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// BAR02 / BAR03-B / BAR03-C / APP01-E: Acquire cross-process settings lock, strictly reload latest disk settings
/// (aborting on read/parse error!), merge ONLY patched fields (whole-object replace on `skin_overrides`),
/// persist atomically, and return structured hot-reload status!
#[tauri::command]
async fn patch_settings(
    state: State<'_, AppState>,
    mut patch: serde_json::Value,
) -> Result<SaveOutcome<XingYuSettings>, String> {
    let core_arc = state.core.clone();
    let relay_arc = state.lan_relay.clone();
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // R3-16: Extract optional frontend custom-phrases edit baseline so concurrent disk additions
        // from another process are NEVER misclassified as caller deletions!
        let caller_phrases_baseline: Option<Vec<xingyu_core::settings::CustomPhraseEntry>> = patch
            .as_object_mut()
            .and_then(|obj| obj.remove("__custom_phrases_baseline"))
            .and_then(|v| serde_json::from_value(v).ok());
        // R8-02: Extract optional WebDAV credential origin/username guard so another window's A->B URL
        // switch can NEVER bind window 1's old password onto site B!
        #[derive(serde::Deserialize)]
        struct WebdavCredGuard {
            expected_url: String,
            expected_username: String,
            sets_url: bool,
            sets_username: bool,
        }
        let webdav_cred_guard: Option<WebdavCredGuard> = patch
            .as_object_mut()
            .and_then(|obj| obj.remove("__webdav_cred_guard"))
            .and_then(|v| serde_json::from_value(v).ok());
        // AI07: Bind AI endpoint origin and API token atomically so a stale URL/token edit from
        // another window or queued patch can NEVER leak a local (`xy_local_*`) or foreign token across origins!
        #[derive(serde::Deserialize)]
        struct AiCredGuard {
            expected_url: String,
            sets_url: bool,
        }
        let ai_cred_guard: Option<AiCredGuard> = patch
            .as_object_mut()
            .and_then(|obj| obj.remove("__ai_cred_guard"))
            .and_then(|v| serde_json::from_value(v).ok());
        let patch_sets_ai_url = patch
            .get("ai")
            .and_then(|v| v.as_object())
            .is_some_and(|o| o.contains_key("endpoint_url"));
        let patch_sets_ai_token = patch
            .get("ai")
            .and_then(|v| v.as_object())
            .is_some_and(|o| o.contains_key("api_token"));

        // A14: Bind voice custom API URL origin and Bearer token atomically across concurrent windows!
        let voice_cred_guard: Option<AiCredGuard> = patch
            .as_object_mut()
            .and_then(|obj| obj.remove("__voice_cred_guard"))
            .and_then(|v| serde_json::from_value(v).ok());
        let patch_sets_voice_url = patch
            .get("voice")
            .and_then(|v| v.as_object())
            .is_some_and(|o| o.contains_key("custom_api_url"));
        let patch_sets_voice_token = patch
            .get("voice")
            .and_then(|v| v.as_object())
            .is_some_and(|o| o.contains_key("custom_api_token"));

        let (saved, disk_auth_rev) =
            xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
                let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
                core.reload_from_disk_in_lock(false)
                    .map_err(|e| format!("保存前读取本地配置失败（已中止以防覆盖）: {e}"))?;
                if let Some(ref g) = webdav_cred_guard {
                    if !g.sets_url
                        && core.settings.sync.e2ee_webdav_url.trim() != g.expected_url.trim()
                    {
                        return Err(
                            "检测到其他窗口已修改 WebDAV 地址，已拒绝将旧站点凭据绑定至新站点，请刷新后重新输入"
                                .into(),
                        );
                    }
                    if !g.sets_username
                        && core.settings.sync.e2ee_webdav_username.trim()
                            != g.expected_username.trim()
                    {
                        return Err(
                            "检测到其他窗口已修改 WebDAV 用户名，已拒绝写入不匹配的密码，请刷新后重新输入"
                                .into(),
                        );
                    }
                }
                if let Some(ref g) = ai_cred_guard {
                    if !g.sets_url
                        && !same_ai_url_origin(&core.settings.ai.endpoint_url, &g.expected_url)
                    {
                        return Err(
                            "检测到 AI 网关地址已发生变更，已拒绝将旧来源的访问令牌绑定至新地址，请确认后重新输入"
                                .into(),
                        );
                    }
                }
                if let Some(ref g) = voice_cred_guard {
                    if !g.sets_url
                        && xingyu_core::voice_asr::voice_url_origin(&core.settings.voice.custom_api_url)
                            != xingyu_core::voice_asr::voice_url_origin(&g.expected_url)
                    {
                        return Err(
                            "检测到语音 API 地址已发生变更，已拒绝将旧来源的令牌绑定至新地址，请刷新后重新输入"
                                .into(),
                        );
                    }
                }
                let mut prev_settings = core.settings.clone();
                let mut merged_val = serde_json::to_value(&prev_settings)
                    .map_err(|e| format!("序列化当前设置失败: {e}"))?;
                deep_merge_json(&mut merged_val, patch);
                // R22-15: Validate merged settings through canonical strict parser (rejecting page_size=0/13,
                // tuple-array sections, >2000 phrases, non-finite floats, and out-of-range timestamps!).
                let merged_raw = serde_json::to_string(&merged_val)
                    .map_err(|e| format!("序列化合并后设置失败: {e}"))?;
                let mut merged = xingyu_core::settings::parse_settings_json_strict_preserve_consent(
                    &merged_raw,
                )
                .map_err(|e| format!("合并设置字段校验失败: {e}"))?;
                // AI07: Changing AI endpoint_url to a different origin without specifying a new api_token
                // automatically clears any prior token (blocking accidental local/cross-origin token leakage!)
                if patch_sets_ai_url
                    && !patch_sets_ai_token
                    && !same_ai_url_origin(&prev_settings.ai.endpoint_url, &merged.ai.endpoint_url)
                {
                    merged.ai.api_token.clear();
                }
                // A14 + N18: Changing voice custom_api_url origin without a new token clears stale token & normalizes Bearer!
                if patch_sets_voice_url && !patch_sets_voice_token {
                    xingyu_core::voice_asr::sanitize_voice_settings_origin_change(
                        &prev_settings.voice,
                        &mut merged.voice,
                    );
                } else if patch_sets_voice_token {
                    merged.voice.custom_api_token =
                        xingyu_core::ai_client::normalize_api_token(&merged.voice.custom_api_token)
                            .to_string();
                }
                // AI07 + AI02: Never allow saving a managed `xy_local_*` token paired with a non-loopback URL!
                if xingyu_core::ai_client::normalize_api_token(&merged.ai.api_token)
                    .starts_with("xy_local_")
                    && !xingyu_core::ai_client::is_loopback_url(&merged.ai.endpoint_url)
                {
                    return Err(
                        "安全拦截：本机 AI 专属令牌（xy_local_*）禁止绑定到非本机回环地址".into(),
                    );
                }
                if let Some(base_phrases) = caller_phrases_baseline {
                    prev_settings.dict.custom_phrases = base_phrases;
                }
                core.settings = merged;
                core.save_settings_from_prev_in_lock(&prev_settings)
                    .map_err(|e| format!("保存设置失败: {e}"))?;
                let disk_rev = xingyu_core::e2ee_sync::current_e2ee_auth_rev_for_dir(&data_dir)?.disk_rev;
                Ok((core.settings.clone(), disk_rev))
            })?;
        // R2-38 + R28-12 + R29-13: Unconditionally reap ANY exited or older-generation LAN relay
        // handle whenever E2EE auth revision advanced (leaving newer or unaffected listeners intact!).
        stop_stale_lan_relay(&relay_arc, disk_auth_rev);
        let reload_status = notify_server_reload_status();
        Ok(SaveOutcome {
            data: saved,
            reload_status,
            e2ee_auth_rev: Some(disk_auth_rev),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// APP01-B / APP01-C: Strictly distinguish "server not running" (`ERROR_FILE_NOT_FOUND`) vs pipe busy/timeout
/// (retrying & aborting migration rather than skipping `FlushUserFreq`), and return structured `MigrationOutcome`
/// so Studio ALWAYS receives the fresh local snapshot even if post-migration hot-reload warns!
#[tauri::command]
async fn migrate_legacy_session(
    state: State<'_, AppState>,
    merge: bool,
) -> Result<MigrationOutcome, String> {
    let core_arc = state.core.clone();
    let relay_arc = state.lan_relay.clone();
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // APP01-B: Probe Ping with retries on CommFailed; only ERROR_FILE_NOT_FOUND means server is genuinely stopped!
        let mut ping_status = PipeSendStatus::NotRunning;
        for attempt in 0..3 {
            ping_status = send_pipe_command_detailed(8, 800);
            if ping_status != PipeSendStatus::CommFailed {
                break;
            }
            if attempt < 2 {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        }
        let server_was_running = match ping_status {
            PipeSendStatus::NotRunning => false,
            PipeSendStatus::CommFailed => {
                return Err("星语候选服务正忙或通信超时，为防漏刷最新词频与二元记忆已中止迁移，请稍后重试".into());
            }
            PipeSendStatus::Ok => true,
        };
        if server_was_running {
            let mut flush_status = PipeSendStatus::CommFailed;
            for attempt in 0..2 {
                flush_status = send_pipe_command_detailed(18, 5_000);
                if flush_status == PipeSendStatus::Ok {
                    break;
                }
                if attempt == 0 {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
            }
            if flush_status != PipeSendStatus::Ok {
                return Err("运行中的星语候选服务刷盘词频失败，已中止迁移以防丢失最新词频与二元记忆".into());
            }
        }
        // R10-01 + R18-20: Acquire locks strictly in canonical global order
        // (`with_migrate_lock` -> `with_settings_lock` -> `core_arc.lock()`) to eliminate ABBA deadlock!
        let (settings, prefs, session, sync_rev, e2ee_auth_rev, device_id) =
            xingyu_core::settings::with_migrate_lock(&data_dir, || -> Result<_, String> {
                xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
                    let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
                    let migrated = core
                        .migrate_legacy_session_to_local_in_locks(merge)
                        .map_err(|e| format!("迁移旧账号会话失败: {e}"))?;
                    if !migrated {
                        return Err("当前不存在待迁移的旧账号会话".into());
                    }
                    core.reload_from_disk_in_lock(false)
                        .map_err(|e| format!("迁移后读取最新磁盘配置失败: {e}"))?;
                    let disk_rev = xingyu_core::e2ee_sync::current_e2ee_auth_rev_for_dir(&data_dir)?.disk_rev;
                    Ok((
                        core.settings.clone(),
                        core.prefs.active_records(),
                        core.session.as_ref().map(SessionView::from),
                        core.sync_rev,
                        disk_rev,
                        core.device_id.clone(),
                    ))
                })
            })?;
        stop_stale_lan_relay(&relay_arc, e2ee_auth_rev);
        // APP01-C: Migration already committed cleanly on disk — surface reload failure as warning while returning fresh BootstrapState!
        let post_ping = send_pipe_command_detailed(8, 800);
        let mut reload_warning = None;
        if post_ping != PipeSendStatus::NotRunning || server_was_running {
            if send_pipe_command_detailed(7, 45_000) != PipeSendStatus::Ok {
                reload_warning = Some("本地会话已成功迁移解绑，但通知运行中的输入法服务热重载失败，请重启星语服务后生效".into());
            }
        }
        let bootstrap = BootstrapState {
            settings,
            prefs,
            session,
            sync_rev,
            e2ee_auth_rev,
            platform: current_platform_tag().to_string(),
            hostname: detect_hostname(),
            device_id,
            data_dir: data_dir.to_string_lossy().to_string(),
            has_windows_server: find_windows_server_exe().is_some(),
            server_running: send_pipe_command(8),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            builtin_skins: builtin_skins().to_vec(),
        };
        Ok(MigrationOutcome {
            bootstrap,
            reload_warning,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// APP01-F: Mutate candidate preferences strictly under cross-process settings lock by reading the latest
/// on-disk `candidate_prefs.json` first (preserving concurrent XingYuServer hover edits), applying the single op,
/// saving atomically, and updating in-memory `core.prefs` only on success!
fn mutate_prefs_locked<R, F>(
    core_arc: &Arc<Mutex<XingYuCore>>,
    data_dir: &Path,
    op: F,
) -> Result<(R, Vec<PrefRecord>), String>
where
    F: FnOnce(&mut CandidatePrefStore, &str) -> Result<R, String>,
{
    xingyu_core::settings::with_settings_lock(data_dir, || -> Result<(R, Vec<PrefRecord>), String> {
        let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
        // R27-09: Verify live disk profile & session identity inside settings lock BEFORE locating
        // `candidate_prefs.json` so a stale Studio instance never writes into a migrated-away account!
        core.verify_live_profile_for_userdb_mutation_in_lock()?;
        let prefs_path = core.profile_dir().join("candidate_prefs.json");
        let mut fresh = CandidatePrefStore::load_strict(&prefs_path)
            .map_err(|e| format!("读取最新候选偏好失败（已中止以防覆盖）: {e}"))?;
        let dev = core.device_id.clone();
        let ret = op(&mut fresh, &dev)?;
        fresh
            .save_atomic(&prefs_path)
            .map_err(|e| format!("保存偏好失败: {e}"))?;
        let active = fresh.active_records();
        core.prefs = fresh;
        Ok((ret, active))
    })
}

#[tauri::command]
async fn list_prefs(state: State<'_, AppState>) -> Result<Vec<PrefRecord>, String> {
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
        Ok(core.prefs.active_records())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pin_word(
    state: State<'_, AppState>,
    schema_id: String,
    code: String,
    word: String,
) -> Result<SaveOutcome<Vec<PrefRecord>>, String> {
    let core_arc = state.core.clone();
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (_, list) = mutate_prefs_locked(&core_arc, &data_dir, |prefs, dev| {
            prefs.try_pin_top(&schema_id, &code, &word, 1, dev)
        })?;
        let reload_status = notify_server_reload_status();
        Ok(SaveOutcome {
            data: list,
            reload_status,
            e2ee_auth_rev: None,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn delete_word(
    state: State<'_, AppState>,
    schema_id: String,
    code: String,
    word: String,
) -> Result<SaveOutcome<Vec<PrefRecord>>, String> {
    let core_arc = state.core.clone();
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (_, list) = mutate_prefs_locked(&core_arc, &data_dir, |prefs, dev| {
            prefs.try_delete_word(&schema_id, &code, &word, dev)
        })?;
        let reload_status = notify_server_reload_status();
        Ok(SaveOutcome {
            data: list,
            reload_status,
            e2ee_auth_rev: None,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn clear_pref(
    state: State<'_, AppState>,
    schema_id: String,
    code: String,
    word: String,
) -> Result<SaveOutcome<Vec<PrefRecord>>, String> {
    let core_arc = state.core.clone();
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (_, list) = mutate_prefs_locked(&core_arc, &data_dir, |prefs, dev| {
            prefs.try_clear_word(&schema_id, &code, &word, dev)
        })?;
        let reload_status = notify_server_reload_status();
        Ok(SaveOutcome {
            data: list,
            reload_status,
            e2ee_auth_rev: None,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn import_legacy_rime_prefs(
    state: State<'_, AppState>,
) -> Result<SaveOutcome<(usize, Vec<PrefRecord>)>, String> {
    let core_arc = state.core.clone();
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let rime_dir = detect_legacy_rime_dir()
            .ok_or_else(|| "未在本机找到旧版 Rime 用户目录".to_string())?;
        let (imported, list) = mutate_prefs_locked(&core_arc, &data_dir, |prefs, dev| {
            prefs.import_legacy_rime_files_strict(&rime_dir, dev)
        })?;
        let reload_status = notify_server_reload_status();
        Ok(SaveOutcome {
            data: (imported, list),
            reload_status,
            e2ee_auth_rev: None,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

fn detect_legacy_rime_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            let p = Path::new(&appdata).join("Rime");
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            let p = Path::new(&home).join("Library").join("Rime");
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    None
}

fn same_ai_url_origin(a: &str, b: &str) -> bool {
    xingyu_core::ai_client::same_endpoint_origin(a, b)
}

#[tauri::command]
async fn test_ai_health(
    state: State<'_, AppState>,
    endpoint_url: String,
    api_token: String,
) -> Result<AiHealthReport, String> {
    let data_dir = state.data_dir.clone();
    let ep_v = endpoint_url.clone();
    let tok_v = api_token.clone();
    if let Err(detail) = tauri::async_runtime::spawn_blocking(move || {
        xingyu_core::local_ai::verify_managed_local_ai_request_target(&data_dir, &ep_v, &tok_v)
    })
    .await
    .map_err(|e| e.to_string())?
    {
        return Ok(AiHealthReport {
            reachable: false,
            latency_ms: 0,
            detail,
        });
    }
    Ok(state.ai.health_check(&endpoint_url, &api_token).await)
}

#[derive(Debug, Clone, Serialize)]
struct LocalAiDeployResponse {
    outcome: xingyu_core::local_ai::DeployOutcome,
    settings: XingYuSettings,
    settings_applied: bool,
    settings_warning: Option<String>,
    reload_status: &'static str,
}

#[derive(Debug, Clone, Serialize)]
struct LocalAiActionResponse {
    freed_bytes: u64,
    status: xingyu_core::local_ai::LocalAiStatus,
    settings: XingYuSettings,
    settings_disabled: bool,
    reload_status: &'static str,
}

#[derive(Debug, Clone, Serialize)]
struct LocalAiQuickTestResult {
    ok: bool,
    text: String,
    candidates: Vec<String>,
    latency_ms: u64,
    model_id: String,
    error: Option<String>,
}

#[tauri::command]
async fn local_ai_status(
    state: State<'_, AppState>,
) -> Result<xingyu_core::local_ai::LocalAiStatus, String> {
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        xingyu_core::local_ai::inspect_local_ai_status(&data_dir)
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn local_ai_deploy(
    state: State<'_, AppState>,
    model_id: String,
    mirror_mode: Option<String>,
    gpu_mode: Option<String>,
) -> Result<LocalAiDeployResponse, String> {
    let data_dir = state.data_dir.clone();
    let core_arc = state.core.clone();
    let mir = mirror_mode.unwrap_or_else(|| "auto".to_string());
    let gpu = gpu_mode.unwrap_or_else(|| "auto".to_string());

    // AI06 + AI08: Acquire cross-process `LocalAiOpLock` BEFORE deploy, immediately publish `task_id`,
    // and hold continuously through settings commit!
    let data_dir_lock = data_dir.clone();
    let op_lock = tauri::async_runtime::spawn_blocking(move || {
        xingyu_core::local_ai::LocalAiOpLock::try_acquire(&data_dir_lock)
    })
    .await
    .map_err(|e| e.to_string())??;
    op_lock.begin_deploy_progress(&model_id);

    // AI10: Capture authoritative disk profile + AI settings baseline BEFORE download/deploy starts!
    let data_dir_pre = data_dir.clone();
    let core_arc_pre = core_arc.clone();
    let (baseline_profile, baseline_ai) = tauri::async_runtime::spawn_blocking(move || {
        xingyu_core::settings::with_settings_lock(
            &data_dir_pre,
            || -> Result<(String, xingyu_core::settings::AiSettings), String> {
                let mut core = core_arc_pre.lock().map_err(|_| "核心状态锁异常".to_string())?;
                core.reload_from_disk_in_lock(false)
                    .map_err(|e| format!("读取当前 AI 配置基线失败: {e}"))?;
                Ok((
                    core.active_profile_marker().to_string(),
                    core.settings.ai.clone(),
                ))
            },
        )
    })
    .await
    .map_err(|e| e.to_string())??;

    let deploy_res = xingyu_core::local_ai::deploy_local_ai_async_with_lock(
        &data_dir,
        &model_id,
        &mir,
        &gpu,
        &op_lock,
    )
    .await;

    let outcome = match deploy_res {
        Ok(o) => o,
        Err(err) => {
            // AI02: If deploy stopped a previous managed server before failing, disable stale managed config!
            let dd_err = data_dir.clone();
            let ca_err = core_arc.clone();
            let base_ai = baseline_ai.clone();
            let disabled = tauri::async_runtime::spawn_blocking(move || {
                let _lock_keep = op_lock;
                if xingyu_core::local_ai::active_local_ai_connection(&dd_err).is_none()
                    && xingyu_core::ai_client::normalize_api_token(&base_ai.api_token)
                        .starts_with("xy_local_")
                {
                    let changed = xingyu_core::settings::with_settings_lock(&dd_err, || {
                        let mut core = ca_err.lock().map_err(|_| "核心状态锁异常".to_string())?;
                        if core.reload_from_disk_in_lock(false).is_ok()
                            && core.settings.ai.endpoint_url == base_ai.endpoint_url
                            && core.settings.ai.api_token == base_ai.api_token
                        {
                            let prev = core.settings.clone();
                            core.settings.ai.enabled = false;
                            core.settings.ai.api_token.clear();
                            core.settings.ai.endpoint_url.clear();
                            core.settings.ai.model_name.clear();
                            core.settings.ai.model_label.clear();
                            let _ = core.save_settings_from_prev_in_lock(&prev);
                            return Ok::<bool, String>(true);
                        }
                        Ok::<bool, String>(false)
                    })
                    .unwrap_or(false);
                    return changed;
                }
                false
            })
            .await
            .unwrap_or(false);
            if disabled {
                let _ = tauri::async_runtime::spawn_blocking(notify_server_reload_status).await;
            }
            return Err(err);
        }
    };

    // AI06 + AI10: Re-verify deployed instance identity & baseline strictly inside BOTH `op_lock` and `settings.lock`!
    let endpoint = outcome.endpoint_url.clone();
    let api_token = outcome.api_token.clone();
    let mid = outcome.model_id.clone();
    let mlabel = outcome.model_name.clone();
    let outcome_v = outcome.clone();
    let (settings_applied, settings_warning, saved) = tauri::async_runtime::spawn_blocking(move || {
        let lock = op_lock;
        xingyu_core::local_ai::verify_deployed_instance_active(&data_dir, &outcome_v, &lock)?;
        let res = xingyu_core::settings::with_settings_lock(
            &data_dir,
            || -> Result<(bool, Option<String>, XingYuSettings), String> {
                let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
                core.reload_from_disk_in_lock(false)
                    .map_err(|e| format!("写入本机 AI 配置前读取磁盘配置失败: {e}"))?;
                if core.active_profile_marker() != baseline_profile
                    || core.settings.ai != baseline_ai
                {
                    return Ok((
                        false,
                        Some("部署期间检测到您修改了自定义 AI 网关或切换了会话，已保留最新配置未覆盖（本机 AI 已启动并就绪）。".into()),
                        core.settings.clone(),
                    ));
                }
                let prev = core.settings.clone();
                core.settings.ai.enabled = true;
                core.settings.ai.endpoint_url = endpoint;
                core.settings.ai.model_name = mid;
                core.settings.ai.model_label = mlabel;
                core.settings.ai.api_token = api_token;
                if core.settings.ai.timeout_ms < 8000 {
                    core.settings.ai.timeout_ms = 8000;
                }
                core.save_settings_from_prev_in_lock(&prev)
                    .map_err(|e| format!("保存本机 AI 配置失败: {e}"))?;
                Ok((true, None, core.settings.clone()))
            },
        );
        drop(lock);
        res
    })
    .await
    .map_err(|e| e.to_string())??;

    let reload_status = if settings_applied {
        tauri::async_runtime::spawn_blocking(notify_server_reload_status)
            .await
            .map_err(|e| e.to_string())?
    } else {
        "ok"
    };
    Ok(LocalAiDeployResponse {
        outcome,
        settings: saved,
        settings_applied,
        settings_warning,
        reload_status,
    })
}

#[tauri::command]
async fn local_ai_cancel(task_id: Option<u64>) -> Result<bool, String> {
    Ok(xingyu_core::local_ai::cancel_current_task(task_id))
}

fn disable_managed_ai_in_studio_locked(
    core_arc: &Arc<Mutex<XingYuCore>>,
    data_dir: &Path,
    stopped: Option<&xingyu_core::local_ai::StoppedManagedEndpoint>,
    deleted_model_id: Option<&str>,
    runtime_uninstalled: bool,
    _lock: &xingyu_core::local_ai::LocalAiOpLock,
) -> Result<(bool, XingYuSettings), String> {
    xingyu_core::settings::with_settings_lock(data_dir, || {
        let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
        core.reload_from_disk_in_lock(false)
            .map_err(|e| format!("停用本机 AI 配置前读取磁盘配置失败: {e}"))?;
        let prev = core.settings.clone();
        let changed = xingyu_core::local_ai::disable_matching_managed_ai_settings(
            &mut core.settings,
            stopped,
            deleted_model_id,
            runtime_uninstalled,
        );
        if changed {
            core.save_settings_from_prev_in_lock(&prev)
                .map_err(|e| format!("保存停用本机 AI 配置失败: {e}"))?;
        }
        Ok((changed, core.settings.clone()))
    })
}

#[tauri::command]
async fn local_ai_stop(state: State<'_, AppState>) -> Result<LocalAiActionResponse, String> {
    let data_dir = state.data_dir.clone();
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let op_lock = xingyu_core::local_ai::LocalAiOpLock::try_acquire(&data_dir)?;
        let (_, stopped_info) =
            xingyu_core::local_ai::stop_local_ai_with_lock(&data_dir, &op_lock)?;
        let (settings_disabled, settings) = disable_managed_ai_in_studio_locked(
            &core_arc,
            &data_dir,
            stopped_info.as_ref(),
            None,
            false,
            &op_lock,
        )?;
        let status = xingyu_core::local_ai::inspect_local_ai_status(&data_dir);
        drop(op_lock);
        let reload_status = if settings_disabled {
            notify_server_reload_status()
        } else {
            "ok"
        };
        Ok(LocalAiActionResponse {
            freed_bytes: 0,
            status,
            settings,
            settings_disabled,
            reload_status,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn local_ai_delete_model(
    state: State<'_, AppState>,
    model_id: String,
) -> Result<LocalAiActionResponse, String> {
    let data_dir = state.data_dir.clone();
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let op_lock = xingyu_core::local_ai::LocalAiOpLock::try_acquire(&data_dir)?;
        let (freed_bytes, stopped_info) =
            xingyu_core::local_ai::delete_local_ai_model_with_lock(&data_dir, &model_id, &op_lock)?;
        let (settings_disabled, settings) = disable_managed_ai_in_studio_locked(
            &core_arc,
            &data_dir,
            stopped_info.as_ref(),
            Some(&model_id),
            false,
            &op_lock,
        )?;
        let status = xingyu_core::local_ai::inspect_local_ai_status(&data_dir);
        drop(op_lock);
        let reload_status = if settings_disabled {
            notify_server_reload_status()
        } else {
            "ok"
        };
        Ok(LocalAiActionResponse {
            freed_bytes,
            status,
            settings,
            settings_disabled,
            reload_status,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn local_ai_uninstall_runtime(
    state: State<'_, AppState>,
) -> Result<LocalAiActionResponse, String> {
    let data_dir = state.data_dir.clone();
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let op_lock = xingyu_core::local_ai::LocalAiOpLock::try_acquire(&data_dir)?;
        let (freed_bytes, stopped_info) =
            xingyu_core::local_ai::uninstall_local_ai_runtime_with_lock(&data_dir, &op_lock)?;
        let (settings_disabled, settings) = disable_managed_ai_in_studio_locked(
            &core_arc,
            &data_dir,
            stopped_info.as_ref(),
            None,
            true,
            &op_lock,
        )?;
        let status = xingyu_core::local_ai::inspect_local_ai_status(&data_dir);
        drop(op_lock);
        let reload_status = if settings_disabled {
            notify_server_reload_status()
        } else {
            "ok"
        };
        Ok(LocalAiActionResponse {
            freed_bytes,
            status,
            settings,
            settings_disabled,
            reload_status,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn local_ai_quick_test(
    state: State<'_, AppState>,
    sample_input: Option<String>,
) -> Result<LocalAiQuickTestResult, String> {
    let data_dir = state.data_dir.clone();
    let conn = tauri::async_runtime::spawn_blocking(move || {
        xingyu_core::local_ai::active_local_ai_connection(&data_dir)
    })
    .await
    .map_err(|e| e.to_string())?;
    let Some(conn) = conn else {
        return Ok(LocalAiQuickTestResult {
            ok: false,
            text: String::new(),
            candidates: Vec::new(),
            latency_ms: 0,
            model_id: String::new(),
            error: Some("本机 AI 服务尚未运行或鉴权未就绪".into()),
        });
    };
    let brand_case = state
        .core
        .lock()
        .map(|c| c.settings.input.brand_case_autocorrect)
        .unwrap_or(true);
    let raw_code = sample_input
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            "jintian de demo yijing fa gei tokyo team le otsukaresamadeshita".to_string()
        });
    let req = xingyu_core::ai_client::AiRequest {
        raw_code,
        mode: "mixed".into(),
        input_mode: Some("quanpin".into()),
        shuangpin_scheme: None,
        context: None,
        rejected_outputs: Vec::new(),
        model_name: conn.model_id.clone(),
        brand_case_autocorrect: brand_case,
    };
    match state
        .ai
        .convert(&conn.endpoint_url, &conn.api_token, 12000, req)
        .await
    {
        Ok(res) => Ok(LocalAiQuickTestResult {
            ok: true,
            text: res.text,
            candidates: res.candidates,
            latency_ms: res.latency_ms,
            model_id: conn.model_id,
            error: None,
        }),
        Err(e) => Ok(LocalAiQuickTestResult {
            ok: false,
            text: String::new(),
            candidates: Vec::new(),
            latency_ms: 0,
            model_id: conn.model_id,
            error: Some(e.to_string()),
        }),
    }
}

#[tauri::command]
async fn launch_direct2d_demo() -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        // Reuse existing single-instance XingYuServer if already running via ShowDemo IPC (9)
        let signaled = tauri::async_runtime::spawn_blocking(|| send_pipe_command(9))
            .await
            .map_err(|e| e.to_string())?;
        if signaled {
            return Ok("已打开桌面候选窗交互演示".into());
        }
        let exe = find_windows_server_exe()
            .ok_or_else(|| "未找到星语输入法后台服务组件，请尝试重新安装".to_string())?;
        let work_dir = exe.parent().unwrap_or_else(|| Path::new("."));
        std::process::Command::new(&exe)
            .arg("--demo")
            .current_dir(work_dir)
            .spawn()
            .map_err(|e| format!("启动候选窗演示失败: {e}"))?;
        Ok("已打开候选窗演示，将鼠标悬停在候选词上即可体验置顶与隐藏操作".into())
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("桌面候选窗演示仅在 Windows 端可用".into())
    }
}

#[cfg(target_os = "windows")]
fn open_windows_backup_dialog(is_save: bool) -> Result<Option<PathBuf>, String> {
    use std::ffi::c_void;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::ptr;

    #[repr(C)]
    struct OpenFileNameW {
        l_struct_size: u32,
        hwnd_owner: *mut c_void,
        h_instance: *mut c_void,
        lpstr_filter: *const u16,
        lpstr_custom_filter: *mut u16,
        n_max_cust_filter: u32,
        n_filter_index: u32,
        lpstr_file: *mut u16,
        n_max_file: u32,
        lpstr_file_title: *mut u16,
        n_max_file_title: u32,
        lpstr_initial_dir: *const u16,
        lpstr_title: *const u16,
        flags: u32,
        n_file_offset: u16,
        n_file_extension: u16,
        lpstr_def_ext: *const u16,
        l_cust_data: isize,
        lpfn_hook: *const c_void,
        lp_template_name: *const u16,
        pv_reserved: *mut c_void,
        dw_reserved: u32,
        flags_ex: u32,
    }

    #[link(name = "comdlg32")]
    unsafe extern "system" {
        fn GetOpenFileNameW(lpofn: *mut OpenFileNameW) -> i32;
        fn GetSaveFileNameW(lpofn: *mut OpenFileNameW) -> i32;
        fn CommDlgExtendedError() -> u32;
    }

    const OFN_OVERWRITEPROMPT: u32 = 0x0000_0002;
    const OFN_NOCHANGEDIR: u32 = 0x0000_0008;
    const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
    const OFN_FILEMUSTEXIST: u32 = 0x0000_1000;
    const OFN_EXPLORER: u32 = 0x0008_0000;

    let filter: Vec<u16> = std::ffi::OsStr::new(
        "星语个人数据备份 (*.json)\0*.json\0所有文件 (*.*)\0*.*\0\0",
    )
    .encode_wide()
    .collect();
    let title_str = if is_save {
        "导出星语输入法个人数据备份 (.json)"
    } else {
        "导入星语输入法个人数据备份 (.json)"
    };
    let title: Vec<u16> = std::ffi::OsStr::new(title_str)
        .encode_wide()
        .chain(Some(0))
        .collect();
    let def_ext: Vec<u16> = std::ffi::OsStr::new("json")
        .encode_wide()
        .chain(Some(0))
        .collect();
    let mut buf: Vec<u16> = vec![0u16; 32_768];
    if is_save {
        let default_name: Vec<u16> = std::ffi::OsStr::new("xingyu-personal-backup.json")
            .encode_wide()
            .chain(Some(0))
            .collect();
        buf[..default_name.len()].copy_from_slice(&default_name);
    }
    let mut ofn = OpenFileNameW {
        l_struct_size: std::mem::size_of::<OpenFileNameW>() as u32,
        hwnd_owner: ptr::null_mut(),
        h_instance: ptr::null_mut(),
        lpstr_filter: filter.as_ptr(),
        lpstr_custom_filter: ptr::null_mut(),
        n_max_cust_filter: 0,
        n_filter_index: 1,
        lpstr_file: buf.as_mut_ptr(),
        n_max_file: buf.len() as u32,
        lpstr_file_title: ptr::null_mut(),
        n_max_file_title: 0,
        lpstr_initial_dir: ptr::null(),
        lpstr_title: title.as_ptr(),
        flags: if is_save {
            OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR | OFN_EXPLORER
        } else {
            OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER
        },
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: def_ext.as_ptr(),
        l_cust_data: 0,
        lpfn_hook: ptr::null(),
        lp_template_name: ptr::null(),
        pv_reserved: ptr::null_mut(),
        dw_reserved: 0,
        flags_ex: 0,
    };

    let ok = unsafe {
        if is_save {
            GetSaveFileNameW(&mut ofn)
        } else {
            GetOpenFileNameW(&mut ofn)
        }
    };
    if ok == 0 {
        let err = unsafe { CommDlgExtendedError() };
        if err == 0 {
            return Ok(None);
        }
        return Err(format!("打开文件对话框失败 (0x{err:X})"));
    }
    let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Ok(Some(PathBuf::from(std::ffi::OsString::from_wide(&buf[..nul]))))
}

#[cfg(not(target_os = "windows"))]
fn open_windows_backup_dialog(_is_save: bool) -> Result<Option<PathBuf>, String> {
    Err("当前平台请使用对应原生设置中心的导出/导入功能".into())
}

#[tauri::command]
async fn export_personal_backup_file(state: State<'_, AppState>) -> Result<Option<String>, String> {
    let core_arc = state.core.clone();
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<Option<String>, String> {
        let Some(dst) = open_windows_backup_dialog(true)? else {
            return Ok(None);
        };
        // R8-05 + R9-05: Canonical lock order (`with_settings_lock` outer -> `core_arc.lock` inner)
        // AND call in-lock export so `flush_user_freq_in_lock` never re-enters `settings.lock`!
        let json = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            core.reload_from_disk_in_lock(false)
                .map_err(|e| format!("读取最新磁盘配置失败: {e}"))?;
            core.export_personal_backup_json_in_lock("windows")
        })?;
        xingyu_core::settings::atomic_write_bytes(&dst, json.as_bytes())
            .map_err(|e| format!("写入备份文件失败: {e}"))?;
        Ok(Some(dst.to_string_lossy().into_owned()))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn import_personal_backup_file(
    state: State<'_, AppState>,
    replace_settings: bool,
) -> Result<Option<SaveOutcome<(xingyu_core::special_modes::PersonalBackupImportReport, XingYuSettings, Vec<PrefRecord>)>>, String> {
    let core_arc = state.core.clone();
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<_, String> {
        let Some(src) = open_windows_backup_dialog(false)? else {
            return Ok(None);
        };
        let meta = std::fs::metadata(&src).map_err(|e| format!("无法读取备份文件信息: {e}"))?;
        if meta.len() > xingyu_core::special_modes::MAX_PERSONAL_BACKUP_BYTES as u64 {
            return Err("备份文件超过 16 MB 大小限制".into());
        }
        let raw = std::fs::read_to_string(&src)
            .map_err(|e| format!("读取备份文件失败: {e}"))?;
        // R2-30: Strict global lock order (`with_settings_lock` outer -> `core_arc.lock` inner)!
        let (rep, settings, prefs, disk_auth_rev) =
            xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
                let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
                core.reload_from_disk_in_lock(false)
                    .map_err(|e| format!("读取最新磁盘配置失败: {e}"))?;
                let rep = core.import_personal_backup_json_in_lock(&raw, replace_settings)?;
                let disk_rev = xingyu_core::e2ee_sync::current_e2ee_auth_rev_for_dir(&data_dir)?.disk_rev;
                Ok((rep, core.settings.clone(), core.prefs.active_records(), disk_rev))
            })?;
        let reload_status = notify_server_reload_status();
        Ok(Some(SaveOutcome {
            data: (rep, settings, prefs),
            reload_status,
            e2ee_auth_rev: Some(disk_auth_rev),
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn reset_default_settings(state: State<'_, AppState>) -> Result<SaveOutcome<XingYuSettings>, String> {
    let core_arc = state.core.clone();
    let relay_arc = state.lan_relay.clone();
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // BAR03-D + R2-38: Acquire cross-process settings lock, reload fresh disk state strictly,
        // stop any running LAN relay since E2EE mode resets to "off", and preserve personal phrases/endpoints!
        let (saved, disk_auth_rev) = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            core.reload_from_disk_in_lock(false)
                .map_err(|e| format!("恢复默认前读取本地配置失败: {e}"))?;
            let prev_settings = core.settings.clone();
            let preserved_phrases = core.settings.dict.custom_phrases.clone();
            let preserved_extra_dicts = core.settings.dict.enabled_extra_dicts.clone();
            let sync_url = core.settings.sync.server_url.clone();
            let ai_url = core.settings.ai.endpoint_url.clone();
            let ai_token = core.settings.ai.api_token.clone();
            core.settings = XingYuSettings::default();
            core.settings.dict.custom_phrases = preserved_phrases;
            core.settings.dict.enabled_extra_dicts = preserved_extra_dicts;
            core.settings.sync.server_url = sync_url;
            core.settings.ai.endpoint_url = ai_url;
            core.settings.ai.api_token = ai_token;
            core.save_settings_from_prev_in_lock(&prev_settings)
                .map_err(|e| format!("恢复默认失败: {e}"))?;
            let disk_rev = xingyu_core::e2ee_sync::current_e2ee_auth_rev_for_dir(&data_dir)?.disk_rev;
            Ok((core.settings.clone(), disk_rev))
        })?;
        stop_stale_lan_relay(&relay_arc, disk_auth_rev);
        let reload_status = notify_server_reload_status();
        Ok(SaveOutcome {
            data: saved,
            reload_status,
            e2ee_auth_rev: Some(disk_auth_rev),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn list_extra_dicts(state: State<'_, AppState>) -> Result<Vec<xingyu_core::extra_dicts::ExtraDictStatus>, String> {
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
        Ok(core.list_extra_dicts())
    })
    .await
    .map_err(|e| e.to_string())?
}

type BuiltExtraMaps = (
    String,
    xingyu_core::builtin_engine::ExtraDictStore,
    std::collections::HashMap<String, (usize, bool)>,
);

/// D11: Safe fallback settings for shared `settings.json` — refuses missing settings while signed in
/// and strips account-private `custom_phrases` so personal phrases NEVER leak into shared `settings.json`!
fn studio_safe_fallback_settings(
    core_arc: &std::sync::Arc<std::sync::Mutex<xingyu_core::XingYuCore>>,
    data_dir: &Path,
) -> Result<XingYuSettings, String> {
    let core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
    let signed_in = core.session.is_some() || data_dir.join("auth_session.json").exists();
    if signed_in && !data_dir.join("settings.json").exists() {
        return Err("已登录状态下 settings.json 缺失，为防覆盖或泄露账号配置已中止操作".to_string());
    }
    let mut s = core.settings.clone();
    if signed_in {
        s.dict.custom_phrases.clear();
    }
    Ok(s)
}

/// D12b + N01 + R36-08: Reloads fresh disk settings (propagating errors!), verifies on-disk dict signature &
/// settings match before swapping `BuiltinEngine` maps, rebuilds off-lock if a concurrent writer changed state,
/// and when `verify_tx` is provided checks `tx.matches_live_bytes_in_lock()` inside the SAME final lock!
fn sync_studio_extra_dicts_from_disk(
    core_arc: &std::sync::Arc<std::sync::Mutex<xingyu_core::XingYuCore>>,
    data_dir: &Path,
    mut prebuilt: Option<(bool, Vec<String>, BuiltExtraMaps)>,
    verify_tx: Option<&xingyu_core::extra_dicts::CommittedDictTx>,
) -> Result<(Vec<xingyu_core::extra_dicts::ExtraDictStatus>, XingYuSettings, bool), String> {
    for _ in 0..3 {
        // R8-05: Canonical lock order (`with_settings_lock` outer -> `core_arc.lock` inner)!
        let next_build_target =
            xingyu_core::settings::with_settings_lock(data_dir, || -> Result<_, String> {
                let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
                core.reload_from_disk_in_lock(false)
                    .map_err(|e| format!("读取最新配置失败: {e}"))?;
                let u_ext = core.settings.dict.use_extended_dicts;
                let en_ids = core.settings.dict.enabled_extra_dicts.clone();
                let live_sig = xingyu_core::builtin_engine::BuiltinEngine::compute_extra_dicts_sig(
                    data_dir, u_ext, &en_ids,
                );
                if live_sig == core.builtin.loaded_extra_sig() {
                    let tx_live = match verify_tx {
                        Some(tx) => tx.matches_live_bytes_in_lock()?,
                        None => true,
                    };
                    return Ok(Err((core.list_extra_dicts(), core.settings.clone(), tx_live)));
                }
                if let Some((bu, ben, maps)) = prebuilt.take() {
                    if bu == u_ext && ben == en_ids && maps.0 == live_sig {
                        let tx_live = match verify_tx {
                            Some(tx) => tx.matches_live_bytes_in_lock()?,
                            None => true,
                        };
                        let old = core.builtin.swap_extra_dict_maps(maps.0, maps.1, maps.2);
                        let res = (core.list_extra_dicts(), core.settings.clone(), tx_live);
                        drop(core);
                        drop(old);
                        return Ok(Err(res));
                    }
                }
                Ok(Ok((u_ext, en_ids)))
            })?;
        let next_build_target = match next_build_target {
            Err(done) => return Ok(done),
            Ok(target) => target,
        };
        let built = xingyu_core::builtin_engine::BuiltinEngine::build_extra_dict_maps(
            data_dir,
            next_build_target.0,
            &next_build_target.1,
        )
        .map_err(|e| format!("重建扩展词库索引失败: {e}"))?;
        prebuilt = Some((next_build_target.0, next_build_target.1, built));
    }
    Err("词库配置在加载期间持续变化，未能完成同步，请重试".to_string())
}

#[tauri::command]
async fn install_extra_dict(
    state: State<'_, AppState>,
    dict_id: String,
) -> Result<SaveOutcome<(Vec<xingyu_core::extra_dicts::ExtraDictStatus>, XingYuSettings)>, String> {
    let data_dir = state.data_dir.clone();
    let core_arc = state.core.clone();
    let (identity, start_gen) = {
        let core = core_arc.lock().map_err(|e| e.to_string())?;
        (
            xingyu_core::extra_dicts::DictTxIdentity {
                profile_marker: core.active_profile_marker().to_string(),
                session: core.session.clone(),
            },
            core.session_gen,
        )
    };
    let (_spec, _url, bytes, _entries) = xingyu_core::extra_dicts::download_extra_dict_bytes(&dict_id).await?;
    let (list, settings) = tauri::async_runtime::spawn_blocking(move || -> Result<_, String> {
        {
            let core = core_arc.lock().map_err(|e| e.to_string())?;
            if core.session_gen != start_gen || core.active_profile_marker() != identity.profile_marker {
                return Err("下载扩展词库期间账号配置已切换，已取消安装".into());
            }
        }
        let fallback = studio_safe_fallback_settings(&core_arc, &data_dir)?;
        let tx = xingyu_core::extra_dicts::commit_dict_tx_on_disk_for_identity(
            &data_dir, &dict_id, &bytes, false, &fallback, &identity,
        )?;
        // D12 + D12b: Fallible off-lock build BEFORE swap; roll back cleanly on error, and re-verify
        // authoritative post-reload disk settings & file signature before swapping!
        let built = match xingyu_core::builtin_engine::BuiltinEngine::build_extra_dict_maps(
            &data_dir,
            tx.updated_use_extended,
            &tx.updated_enabled_ids,
        ) {
            Ok(v) => v,
            Err(e) => {
                let rb_note = match tx.rollback_conditional_on_disk() {
                    Ok(_) => match sync_studio_extra_dicts_from_disk(&core_arc, &data_dir, None, None) {
                        Ok(_) => String::new(),
                        Err(se) => format!("（回滚同步异常: {se}）"),
                    },
                    Err(rb) => format!("（回滚异常: {rb}）"),
                };
                return Err(format!("构建扩展词库索引失败: {e}{rb_note}"));
            }
        };
        match sync_studio_extra_dicts_from_disk(
            &core_arc,
            &data_dir,
            Some((
                tx.updated_use_extended,
                tx.updated_enabled_ids.clone(),
                built,
            )),
            Some(&tx),
        ) {
            Ok((list, settings, tx_live)) => {
                if !tx_live {
                    let _ = notify_server_reload_status();
                    return Err("扩展词库在提交后已被其他操作并发删除或替换，已同步最新磁盘状态，请刷新词库列表".into());
                }
                Ok((list, settings))
            }
            Err(e) => {
                // D12b: If post-build sync/reload fails, execute conditional rollback & re-sync cleanly!
                let rb_note = match tx.rollback_conditional_on_disk() {
                    Ok(_) => match sync_studio_extra_dicts_from_disk(&core_arc, &data_dir, None, None) {
                        Ok(_) => String::new(),
                        Err(se) => format!("（回滚同步异常: {se}）"),
                    },
                    Err(rb) => format!("（回滚异常: {rb}）"),
                };
                Err(format!("{e}{rb_note}"))
            }
        }
    })
    .await
    .map_err(|e| e.to_string())??;
    let reload_status = tauri::async_runtime::spawn_blocking(notify_server_reload_status)
        .await
        .map_err(|e| e.to_string())?;
    Ok(SaveOutcome {
        data: (list, settings),
        reload_status,
        e2ee_auth_rev: None,
    })
}

#[cfg(target_os = "windows")]
fn pick_custom_dict_file_dialog() -> Result<Option<PathBuf>, String> {
    use std::ffi::c_void;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::ptr;

    #[repr(C)]
    struct OpenFileNameW {
        l_struct_size: u32,
        hwnd_owner: *mut c_void,
        h_instance: *mut c_void,
        lpstr_filter: *const u16,
        lpstr_custom_filter: *mut u16,
        n_max_cust_filter: u32,
        n_filter_index: u32,
        lpstr_file: *mut u16,
        n_max_file: u32,
        lpstr_file_title: *mut u16,
        n_max_file_title: u32,
        lpstr_initial_dir: *const u16,
        lpstr_title: *const u16,
        flags: u32,
        n_file_offset: u16,
        n_file_extension: u16,
        lpstr_def_ext: *const u16,
        l_cust_data: isize,
        lpfn_hook: *const c_void,
        lp_template_name: *const u16,
        pv_reserved: *mut c_void,
        dw_reserved: u32,
        flags_ex: u32,
    }

    #[link(name = "comdlg32")]
    unsafe extern "system" {
        fn GetOpenFileNameW(lpofn: *mut OpenFileNameW) -> i32;
        fn CommDlgExtendedError() -> u32;
    }

    const OFN_NOCHANGEDIR: u32 = 0x0000_0008;
    const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
    const OFN_FILEMUSTEXIST: u32 = 0x0000_1000;
    const OFN_EXPLORER: u32 = 0x0008_0000;

    let filter: Vec<u16> = std::ffi::OsStr::new(
        "Rime 词库与中文词表 (*.yaml;*.yml;*.txt;*.tsv)\0*.yaml;*.yml;*.txt;*.tsv\0所有文件 (*.*)\0*.*\0\0",
    )
    .encode_wide()
    .collect();
    let title: Vec<u16> = std::ffi::OsStr::new("选择本地自定义词库 (.dict.yaml / .txt / .tsv)")
        .encode_wide()
        .chain(Some(0))
        .collect();
    let mut buf: Vec<u16> = vec![0u16; 32_768];
    let mut ofn = OpenFileNameW {
        l_struct_size: std::mem::size_of::<OpenFileNameW>() as u32,
        hwnd_owner: ptr::null_mut(),
        h_instance: ptr::null_mut(),
        lpstr_filter: filter.as_ptr(),
        lpstr_custom_filter: ptr::null_mut(),
        n_max_cust_filter: 0,
        n_filter_index: 1,
        lpstr_file: buf.as_mut_ptr(),
        n_max_file: buf.len() as u32,
        lpstr_file_title: ptr::null_mut(),
        n_max_file_title: 0,
        lpstr_initial_dir: ptr::null(),
        lpstr_title: title.as_ptr(),
        flags: OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER,
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: ptr::null(),
        l_cust_data: 0,
        lpfn_hook: ptr::null(),
        lp_template_name: ptr::null(),
        pv_reserved: ptr::null_mut(),
        dw_reserved: 0,
        flags_ex: 0,
    };

    let ok = unsafe { GetOpenFileNameW(&mut ofn) };
    if ok == 0 {
        let err = unsafe { CommDlgExtendedError() };
        if err == 0 {
            return Ok(None);
        }
        return Err(format!("打开文件选择框失败 (CommDlgError=0x{err:X})"));
    }
    let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let path = PathBuf::from(std::ffi::OsString::from_wide(&buf[..nul]));
    Ok(Some(path))
}

#[tauri::command]
async fn pick_and_import_custom_dict(
    state: State<'_, AppState>,
) -> Result<
    Option<
        SaveOutcome<(
            xingyu_core::extra_dicts::ExtraDictStatus,
            Vec<xingyu_core::extra_dicts::ExtraDictStatus>,
            XingYuSettings,
        )>,
    >,
    String,
> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = state;
        return Err("当前平台请使用原生设置界面导入自定义词库".to_string());
    }
    #[cfg(target_os = "windows")]
    {
        // R34-09: Capture `(identity, start_gen)` BEFORE opening the modal file picker dialog so a
        // session switch while the dialog is open can NEVER commit the old import into the new profile!
        let data_dir = state.data_dir.clone();
        let core_arc = state.core.clone();
        let (identity, start_gen) = {
            let core = core_arc.lock().map_err(|e| e.to_string())?;
            (
                xingyu_core::extra_dicts::DictTxIdentity {
                    profile_marker: core.active_profile_marker().to_string(),
                    session: core.session.clone(),
                },
                core.session_gen,
            )
        };
        let Some(picked_path) = tauri::async_runtime::spawn_blocking(pick_custom_dict_file_dialog)
            .await
            .map_err(|e| e.to_string())??
        else {
            return Ok(None);
        };
        let display_name = picked_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("自定义词库")
            .to_string();
        let (dict_id, title, bytes, entries) = tauri::async_runtime::spawn_blocking(move || {
            xingyu_core::extra_dicts::normalize_custom_dict_from_file(&display_name, &picked_path)
        })
        .await
        .map_err(|e| e.to_string())??;

        let (status, list, settings) =
            tauri::async_runtime::spawn_blocking(move || -> Result<_, String> {
                {
                    let core = core_arc.lock().map_err(|e| e.to_string())?;
                    if core.session_gen != start_gen
                        || core.active_profile_marker() != identity.profile_marker
                    {
                        return Err("选择或解析自定义词库期间账号配置已切换，已取消导入".into());
                    }
                }
                let fallback = studio_safe_fallback_settings(&core_arc, &data_dir)?;
                // D09 + D10 + D11 + D12b + R33-09 + R34-09: Pure-disk atomic commit with full profile identity + conditional rollback!
                let tx = xingyu_core::extra_dicts::commit_dict_tx_on_disk_for_identity(
                    &data_dir, &dict_id, &bytes, true, &fallback, &identity,
                )?;
                let built = match xingyu_core::builtin_engine::BuiltinEngine::build_extra_dict_maps(
                    &data_dir,
                    tx.updated_use_extended,
                    &tx.updated_enabled_ids,
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        let rb_note = match tx.rollback_conditional_on_disk() {
                            Ok(_) => {
                                match sync_studio_extra_dicts_from_disk(&core_arc, &data_dir, None, None)
                                {
                                    Ok(_) => String::new(),
                                    Err(se) => format!("（回滚同步异常: {se}）"),
                                }
                            }
                            Err(rb) => format!("（回滚异常: {rb}）"),
                        };
                        return Err(format!("构建自定义词库索引失败: {e}{rb_note}"));
                    }
                };
                let (list, settings, tx_live) = match sync_studio_extra_dicts_from_disk(
                    &core_arc,
                    &data_dir,
                    Some((
                        tx.updated_use_extended,
                        tx.updated_enabled_ids.clone(),
                        built,
                    )),
                    Some(&tx),
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        // D12b: Roll back committed custom dict & forced master switch if post-build sync fails!
                        let rb_note = match tx.rollback_conditional_on_disk() {
                            Ok(_) => {
                                match sync_studio_extra_dicts_from_disk(&core_arc, &data_dir, None, None)
                                {
                                    Ok(_) => String::new(),
                                    Err(se) => format!("（回滚同步异常: {se}）"),
                                }
                            }
                            Err(rb) => format!("（回滚异常: {rb}）"),
                        };
                        return Err(format!("{e}{rb_note}"));
                    }
                };
                if !tx_live {
                    let _ = notify_server_reload_status();
                    return Err("自定义词库在提交后已被其他操作并发删除或替换，已同步最新磁盘状态，请刷新词库列表".into());
                }
                let size_bytes = tx.committed_dict_len();
                let status = list
                    .iter()
                    .find(|d| d.id == dict_id && d.installed)
                    .cloned()
                    .ok_or_else(|| "自定义词库在提交后已不在磁盘列表中，请刷新确认".to_string())?;
                let _ = (title, entries, size_bytes);
                Ok((status, list, settings))
            })
            .await
            .map_err(|e| e.to_string())??;

        let reload_status = tauri::async_runtime::spawn_blocking(notify_server_reload_status)
            .await
            .map_err(|e| e.to_string())?;
        Ok(Some(SaveOutcome {
            data: (status, list, settings),
            reload_status,
            e2ee_auth_rev: None,
        }))
    }
}

#[tauri::command]
async fn remove_extra_dict(
    state: State<'_, AppState>,
    dict_id: String,
) -> Result<SaveOutcome<(Vec<xingyu_core::extra_dicts::ExtraDictStatus>, XingYuSettings)>, String> {
    let data_dir = state.data_dir.clone();
    let core_arc = state.core.clone();
    // R34-10: Capture `(identity, start_gen)` BEFORE queuing `spawn_blocking` and re-verify before commit!
    let (identity, start_gen) = {
        let core = core_arc.lock().map_err(|e| e.to_string())?;
        (
            xingyu_core::extra_dicts::DictTxIdentity {
                profile_marker: core.active_profile_marker().to_string(),
                session: core.session.clone(),
            },
            core.session_gen,
        )
    };
    let (list, settings) = tauri::async_runtime::spawn_blocking(move || -> Result<_, String> {
        {
            let core = core_arc.lock().map_err(|e| e.to_string())?;
            if core.session_gen != start_gen
                || core.active_profile_marker() != identity.profile_marker
            {
                return Err("排队删除扩展词库期间账号配置已切换，已取消删除".into());
            }
        }
        // N01 + D11 + R33-09 + R34-10 + R35-09: Pure-disk removal via `remove_dict_tx_on_disk_for_identity`,
        // then fallible off-lock rebuild & verified swap; if rebuild fails AFTER disk removal already committed,
        // purge Studio's stale in-memory extra dicts AND still notify XingYuServer to invalidate its cache!
        let fallback = studio_safe_fallback_settings(&core_arc, &data_dir)?;
        let _ = xingyu_core::extra_dicts::remove_dict_tx_on_disk_for_identity(&data_dir, &dict_id, &fallback, &identity)?;
        match sync_studio_extra_dicts_from_disk(&core_arc, &data_dir, None, None) {
            Ok((list, settings, _)) => Ok((list, settings)),
            Err(e) => {
                if let Ok(mut core) = core_arc.lock() {
                    let _ = core.builtin.clear_extra_dicts_memory();
                }
                let _ = notify_server_reload_status();
                Err(format!("词库文件已删除，但重载剩余扩展词库失败: {e}"))
            }
        }
    })
    .await
    .map_err(|e| e.to_string())??;
    let reload_status = tauri::async_runtime::spawn_blocking(notify_server_reload_status)
        .await
        .map_err(|e| e.to_string())?;
    Ok(SaveOutcome {
        data: (list, settings),
        reload_status,
        e2ee_auth_rev: None,
    })
}

#[tauri::command]
async fn notify_ime_reload(state: State<'_, AppState>) -> Result<bool, String> {
    let core_arc = state.core.clone();
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let local_res = sync_studio_extra_dicts_from_disk(&core_arc, &data_dir, None, None);
        let server_ok = send_pipe_command(7);
        if let Err(e) = local_res {
            return Err(format!("本地重载扩展词库失败: {e}"));
        }
        Ok(server_ok)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// BAR01: Pure non-mutating readiness probe (MsgType::Ping = 8) so launching Demo never clobbers Demo state!
#[tauri::command]
async fn ping_ime_server() -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(|| send_pipe_command(8))
        .await
        .map_err(|e| e.to_string())
}

#[cfg(target_os = "windows")]
fn launch_elevated_installer(installer_path: &Path) -> Result<(), String> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: *mut c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }

    const SW_SHOWNORMAL: i32 = 1;
    let verb: Vec<u16> = std::ffi::OsStr::new("open").encode_wide().chain(Some(0)).collect();
    let file: Vec<u16> = installer_path.as_os_str().encode_wide().chain(Some(0)).collect();
    let dir: Vec<u16> = installer_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();

    let rc = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            ptr::null(),
            dir.as_ptr(),
            SW_SHOWNORMAL,
        )
    };
    if rc <= 32 {
        return Err(format!(
            "无法启动更新安装向导（ShellExecuteW={rc}，可能是 UAC 已被取消）；已校验的安装包保存在 {}",
            installer_path.display()
        ));
    }
    Ok(())
}

#[tauri::command]
async fn get_auto_update_status(state: State<'_, AppState>) -> Result<AutoUpdateStatusView, String> {
    let settings = state
        .core
        .lock()
        .map_err(|_| "core lock poisoned".to_string())?
        .settings
        .clone();
    Ok(xingyu_core::auto_updater::inspect_auto_update_status(
        &state.data_dir,
        &settings,
    ))
}

#[tauri::command]
async fn record_app_update_checked(state: State<'_, AppState>) -> Result<AutoUpdateState, String> {
    xingyu_core::auto_updater::record_app_update_checked(&state.data_dir)
}

#[tauri::command]
fn consume_auto_update_launch_flag(state: State<'_, AppState>) -> bool {
    state.auto_update_launch.swap(false, Ordering::AcqRel)
}

#[tauri::command]
async fn update_installed_extra_dicts(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    dict_ids: Option<Vec<String>>,
) -> Result<ExtraDictsUpdateOutcome, String> {
    let settings = state
        .core
        .lock()
        .map_err(|_| "core lock poisoned".to_string())?
        .settings
        .clone();
    let data_dir = state.data_dir.clone();
    let only_ids = dict_ids.filter(|v| !v.is_empty());
    let report = xingyu_core::auto_updater::update_installed_extra_dicts_async(
        &data_dir,
        &settings,
        only_ids.as_deref(),
        |prog: AssetUpdateProgress| {
            let _ = app.emit("asset-update-progress", &prog);
        },
    )
    .await?;

    let (dicts, latest_settings, reload_status, reload_failed, reload_error) = if report.updated > 0 {
        let core_arc = state.core.clone();
        let dd = data_dir.clone();
        tauri::async_runtime::spawn_blocking(move || {
            // ST03: Disk dict update already succeeded — if Studio's own local reload fails,
            // do NOT early-return Err (which would skip notifying XingYuServer and lose `report`).
            let (dicts, latest_settings, local_reload_err) =
                match sync_studio_extra_dicts_from_disk(&core_arc, &dd, None, None) {
                    Ok((d, s, _)) => (d, s, None),
                    Err(err) => {
                        let (d, s) = match core_arc.lock() {
                            Ok(mut core) => {
                                let _ = core.builtin.clear_extra_dicts_memory();
                                (core.list_extra_dicts(), core.settings.clone())
                            }
                            Err(_) => {
                                let fallback = XingYuSettings::load_or_default(&dd.join("settings.json"));
                                let list = xingyu_core::extra_dicts::list_extra_dicts(
                                    &dd,
                                    fallback.dict.use_extended_dicts,
                                    &fallback.dict.enabled_extra_dicts,
                                );
                                (list, fallback)
                            }
                        };
                        (d, s, Some(err))
                    }
                };
            let server_reload_status = notify_server_reload_status();
            let (reload_status, reload_failed, reload_error) = match local_reload_err {
                Some(local_err) => {
                    let combined = match server_reload_status {
                        "failed" => format!("本地重载词库失败（{local_err}），且通知输入法服务重载失败"),
                        "not_running" => format!("本地重载词库失败（{local_err}）；输入法服务当前未运行"),
                        _ => format!("本地重载词库失败（{local_err}）；已通知输入法服务重载"),
                    };
                    let status = if server_reload_status == "failed" {
                        "failed"
                    } else {
                        "dict_reload_failed"
                    };
                    (status, true, Some(combined))
                }
                None => (
                    server_reload_status,
                    server_reload_status == "failed",
                    None,
                ),
            };
            (dicts, latest_settings, reload_status, reload_failed, reload_error)
        })
        .await
        .map_err(|e| format!("刷新词库线程异常: {e}"))?
    } else {
        let core = state
            .core
            .lock()
            .map_err(|_| "core lock poisoned".to_string())?;
        (core.list_extra_dicts(), core.settings.clone(), "ok", false, None)
    };

    Ok(ExtraDictsUpdateOutcome {
        report,
        dicts,
        settings: latest_settings,
        reload_status,
        reload_failed,
        reload_error,
    })
}

#[tauri::command]
async fn update_installed_models(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<AssetUpdateReport, String> {
    let settings = state
        .core
        .lock()
        .map_err(|_| "core lock poisoned".to_string())?
        .settings
        .clone();
    xingyu_core::auto_updater::update_installed_models_async(
        &state.data_dir,
        &settings,
        |prog: AssetUpdateProgress| {
            let _ = app.emit("asset-update-progress", &prog);
        },
    )
    .await
}

#[tauri::command]
async fn check_app_update(state: State<'_, AppState>) -> Result<AppUpdateInfo, String> {
    let cur = env!("CARGO_PKG_VERSION");
    #[cfg(target_os = "windows")]
    {
        let info = xingyu_core::updater::check_windows_update(cur).await?;
        if let Ok(mut guard) = state.cached_update.lock() {
            *guard = Some(info.clone());
        }
        Ok(info)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = state;
        Ok(AppUpdateInfo {
            current_version: cur.to_string(),
            latest_version: cur.to_string(),
            has_update: false,
            release_url: format!("https://github.com/{}/releases", xingyu_core::updater::GITHUB_REPO),
            installer_name: String::new(),
            installer_url: String::new(),
            installer_size: 0,
            expected_sha256: String::new(),
            release_notes: String::new(),
        })
    }
}

#[tauri::command]
async fn download_and_launch_update(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    expected_version: String,
) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        let emit_prog = |prog: AppUpdateProgress| {
            let _ = app.emit("app-update-progress", &prog);
        };
        let cur = env!("CARGO_PKG_VERSION");
        let want_ver = expected_version.trim().trim_start_matches(['v', 'V']).to_string();
        if want_ver.is_empty() || xingyu_core::updater::parse_semver(&want_ver).is_none() {
            return Err("请先检查更新并确认有效的目标版本".to_string());
        }
        let cached = state
            .cached_update
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let info = match cached {
            Some(c) if c.has_update && !c.expected_sha256.is_empty() && c.latest_version == want_ver => c,
            _ => {
                let fresh = xingyu_core::updater::check_windows_update(cur).await?;
                if let Ok(mut g) = state.cached_update.lock() {
                    *g = Some(fresh.clone());
                }
                fresh
            }
        };
        if !info.has_update || !xingyu_core::updater::is_newer_version(cur, &info.latest_version) {
            return Err("当前已是最新版本，无需更新".to_string());
        }
        if info.latest_version != want_ver {
            return Err(format!(
                "检测到最新版本已变更为 v{}（原确认版本 v{}），请重新确认后再更新",
                info.latest_version, want_ver
            ));
        }
        let updates_dir = state.data_dir.join("updates");
        let verified_path = match xingyu_core::updater::download_verified_windows_installer_with_progress(
            cur,
            &info.latest_version,
            &info.installer_url,
            &info.installer_name,
            info.installer_size,
            &info.expected_sha256,
            &updates_dir,
            |prog| emit_prog(prog),
        )
        .await
        {
            Ok(p) => p,
            Err(err) => {
                emit_prog(AppUpdateProgress {
                    stage: "error".to_string(),
                    version: info.latest_version.clone(),
                    downloaded_bytes: 0,
                    total_bytes: info.installer_size,
                    speed_bps: 0,
                    percent: 0.0,
                    message: format!("更新失败：{err}"),
                });
                return Err(err);
            }
        };
        emit_prog(AppUpdateProgress {
            stage: "launching".to_string(),
            version: info.latest_version.clone(),
            downloaded_bytes: info.installer_size,
            total_bytes: info.installer_size,
            speed_bps: 0,
            percent: 100.0,
            message: format!("SHA-256 校验通过，正在锁定文件并启动 v{} 安装向导…", info.latest_version),
        });
        let launch_path = verified_path.clone();
        let expected_sha = info.expected_sha256.clone();
        let launch_res = tauri::async_runtime::spawn_blocking(move || {
            // WIN01: Hold a FILE_SHARE_READ-only handle verified directly by SHA-256 across ShellExecuteW
            // so no concurrent process can overwrite, rename, or delete the binary before launch.
            let _locked_guard =
                xingyu_core::updater::open_locked_verified_file(&launch_path, &expected_sha)?;
            launch_elevated_installer(&launch_path)
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
        if let Err(err) = launch_res {
            emit_prog(AppUpdateProgress {
                stage: "error".to_string(),
                version: info.latest_version.clone(),
                downloaded_bytes: info.installer_size,
                total_bytes: info.installer_size,
                speed_bps: 0,
                percent: 0.0,
                message: format!("启动安装向导失败：{err}"),
            });
            return Err(err);
        }
        let ok_msg = format!(
            "SHA-256 校验通过，已启动星语输入法 v{} 安装向导",
            info.latest_version
        );
        emit_prog(AppUpdateProgress {
            stage: "done".to_string(),
            version: info.latest_version.clone(),
            downloaded_bytes: info.installer_size,
            total_bytes: info.installer_size,
            speed_bps: 0,
            percent: 100.0,
            message: ok_msg.clone(),
        });
        Ok(ok_msg)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, state, expected_version);
        Err("当前平台请通过对应应用商店更新".to_string())
    }
}

#[tauri::command]
async fn get_self_evolution_stats(
    state: State<'_, AppState>,
) -> Result<xingyu_core::evolution::SelfEvolutionStats, String> {
    let core_arc = state.core.clone();
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // R35-03: Flush live XingYuServer first, then acquire canonical lock order
        // (`with_settings_lock` outer -> `core_arc.lock()` inner) and propagate reload errors!
        let _ = send_pipe_command_detailed(18, 5_000);
        xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
            let mut core = core_arc.lock().map_err(|_| "核心引擎锁异常".to_string())?;
            core.reload_from_disk_in_lock(false)
                .map_err(|e| format!("读取最新账号配置失败: {e}"))?;
            core.builtin_replace_user_freq_from_disk_in_lock()
                .map_err(|e| format!("重载本地学习统计失败: {e}"))?;
            Ok(core.self_evolution_stats())
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn bump_e2ee_auth_rev(state: State<'_, AppState>) -> Result<u64, String> {
    // R5-03 + R6-01: Persist cross-process durable `.e2ee_auth_rev` FIRST (serialized & read-back verified),
    // and ONLY bump in-process rev after disk succeeds so memory never diverges ahead of disk!
    let disk_rev = xingyu_core::e2ee_sync::bump_e2ee_auth_rev_for_dir(&state.data_dir)?;
    let _ = xingyu_core::e2ee_sync::bump_e2ee_auth_rev();
    Ok(disk_rev)
}

#[tauri::command]
async fn forget_learned_word(
    state: State<'_, AppState>,
    word: String,
) -> Result<SaveOutcome<xingyu_core::evolution::SelfEvolutionStats>, String> {
    let core_arc = state.core.clone();
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // R4-11 + R5-07 + R6-08: Serialize with E2EE sync lock; execute forget atomically inside XingYuServer's
        // single `tx_mu` (IPC 24) when server is running, and when stopped preserve strict canonical lock order
        // (`with_settings_lock` outer -> `core_arc.lock()` inner)!
        xingyu_core::settings::with_e2ee_sync_lock(&data_dir, || {
            let trimmed = word.trim();
            if trimmed.is_empty() {
                let core = core_arc.lock().map_err(|_| "核心引擎锁异常".to_string())?;
                return Ok(SaveOutcome {
                    data: core.self_evolution_stats(),
                    reload_status: "ok",
                    e2ee_auth_rev: None,
                });
            }
            let (pipe_status, _) = send_pipe_command_with_payload(24, trimmed.as_bytes(), 10_000);
            match pipe_status {
                PipeSendStatus::Ok => {
                    let stats = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
                        let mut core = core_arc.lock().map_err(|_| "核心引擎锁异常".to_string())?;
                        core.reload_from_disk_in_lock(false)
                            .map_err(|e| format!("遗忘词条后重载最新账号配置失败: {e}"))?;
                        core.builtin_replace_user_freq_from_disk_in_lock()?;
                        Ok(core.self_evolution_stats())
                    })?;
                    Ok(SaveOutcome {
                        data: stats,
                        reload_status: "ok",
                        e2ee_auth_rev: None,
                    })
                }
                PipeSendStatus::NotRunning => {
                    let stats = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
                        let mut core = core_arc.lock().map_err(|_| "核心引擎锁异常".to_string())?;
                        // R21-07 + R35-02: Strictly reload live on-disk account/profile BEFORE mutating userdb
                        // using `_in_lock` so we never re-enter `with_settings_lock`!
                        core.reload_from_disk_in_lock(false)
                            .map_err(|e| format!("遗忘词条前重载最新账号配置失败: {e}"))?;
                        core.builtin_replace_user_freq_from_disk_in_lock()?;
                        core.forget_learned_word_in_lock(trimmed)?;
                        Ok(core.self_evolution_stats())
                    })?;
                    Ok(SaveOutcome {
                        data: stats,
                        reload_status: "not_running",
                        e2ee_auth_rev: None,
                    })
                }
                PipeSendStatus::CommFailed => {
                    Err("无法通知运行中的星语服务执行原子遗忘词条，请稍后重试".to_string())
                }
            }
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn clear_learned_data(
    state: State<'_, AppState>,
) -> Result<SaveOutcome<xingyu_core::evolution::SelfEvolutionStats>, String> {
    let core_arc = state.core.clone();
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // R4-11 + R5-07 + R6-08: Execute clear-all atomically inside XingYuServer's single `tx_mu` (IPC 24),
        // and when stopped preserve strict canonical lock order (`with_settings_lock` outer -> `core_arc.lock()` inner)!
        xingyu_core::settings::with_e2ee_sync_lock(&data_dir, || {
            let (pipe_status, _) = send_pipe_command_with_payload(24, &[], 10_000);
            match pipe_status {
                PipeSendStatus::Ok => {
                    let stats = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
                        let mut core = core_arc.lock().map_err(|_| "核心引擎锁异常".to_string())?;
                        core.reload_from_disk_in_lock(false)
                            .map_err(|e| format!("清空学习数据后重载最新账号配置失败: {e}"))?;
                        core.builtin_replace_user_freq_from_disk_in_lock()?;
                        Ok(core.self_evolution_stats())
                    })?;
                    Ok(SaveOutcome {
                        data: stats,
                        reload_status: "ok",
                        e2ee_auth_rev: None,
                    })
                }
                PipeSendStatus::NotRunning => {
                    let stats = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
                        let mut core = core_arc.lock().map_err(|_| "核心引擎锁异常".to_string())?;
                        // R21-07 + R35-02: Strictly reload live on-disk account/profile BEFORE clearing userdb
                        // using `_in_lock` so we never re-enter `with_settings_lock`!
                        core.reload_from_disk_in_lock(false)
                            .map_err(|e| format!("清空学习数据前重载最新账号配置失败: {e}"))?;
                        core.builtin_replace_user_freq_from_disk_in_lock()?;
                        core.clear_all_learned_data_in_lock()?;
                        Ok(core.self_evolution_stats())
                    })?;
                    Ok(SaveOutcome {
                        data: stats,
                        reload_status: "not_running",
                        e2ee_auth_rev: None,
                    })
                }
                PipeSendStatus::CommFailed => {
                    Err("无法通知运行中的星语服务执行原子清空学习数据，请稍后重试".to_string())
                }
            }
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(serde::Deserialize)]
struct ExpectedE2eeSyncBind {
    mode: String,
    target: String,
    webdav_username: String,
    allow_http: bool,
    sync_settings: bool,
    sync_prefs: bool,
    sync_userdb: bool,
    updated_at_ms: i64,
    auth_rev: u64,
}

#[derive(serde::Deserialize)]
struct ExpectedWebdavTestBind {
    url: String,
    username: String,
    allow_webdav_lan_http: bool,
    updated_at_ms: i64,
    auth_rev: u64,
}

#[tauri::command]
async fn e2ee_sync_now(
    state: State<'_, AppState>,
    expected: Option<ExpectedE2eeSyncBind>,
) -> Result<SaveOutcome<(xingyu_core::e2ee_sync::E2eeSyncReport, XingYuSettings, Vec<PrefRecord>)>, String> {
    let core_arc = state.core.clone();
    let sync_mu = state.e2ee_sync_mu.clone();
    let data_dir = state.data_dir.clone();
    let plat = current_platform_tag().to_string();
    // R6-02 + R7-05 + R8-03: Capture enqueue-time manual + durable disk auth_rev, profile, active profile key,
    // mode, target, FULL credentials (incl. WebDAV password hash!), HTTP consent, and sync scopes AT ENTRY!
    let enqueue_manual_rev = xingyu_core::e2ee_sync::current_e2ee_auth_rev();
    let enqueue_auth_rev = xingyu_core::e2ee_sync::current_e2ee_auth_rev_for_dir_with_manual(
        &data_dir,
        Some(enqueue_manual_rev),
    )?;
    let (
        enqueue_profile_dir,
        enqueue_active_profile_key,
        enqueue_mode,
        enqueue_target_hash,
        enqueue_pass_hash,
        enqueue_user_hash,
        enqueue_dav_pass_hash,
        enqueue_allow_http,
        enqueue_scopes,
    ) = {
        let core = core_arc.lock().map_err(|_| "核心引擎锁异常".to_string())?;
        let sc = &core.settings.sync;
        let mode = sc.e2ee_mode.trim().to_ascii_lowercase();
        let target = match mode.as_str() {
            "folder" => sc.e2ee_folder_path.trim(),
            "webdav" => sc.e2ee_webdav_url.trim(),
            "lan" => sc.e2ee_lan_peer_url.trim(),
            _ => "",
        };
        let allow_http = match mode.as_str() {
            "webdav" => sc.allow_webdav_lan_http,
            "lan" => sc.allow_lan_http,
            _ => false,
        };
        let active_key = xingyu_core::read_active_profile_marker(&data_dir)?;
        (
            core.profile_dir(),
            active_key,
            mode,
            xingyu_core::e2ee_sync::sha256_hex(target.as_bytes()),
            xingyu_core::e2ee_sync::sha256_hex(sc.e2ee_passphrase.as_bytes()),
            xingyu_core::e2ee_sync::sha256_hex(sc.e2ee_webdav_username.trim().as_bytes()),
            xingyu_core::e2ee_sync::sha256_hex(sc.e2ee_webdav_password.as_bytes()),
            allow_http,
            (sc.e2ee_sync_settings, sc.e2ee_sync_prefs, sc.e2ee_sync_userdb),
        )
    };
    tauri::async_runtime::spawn_blocking(move || {
        // R3-09: Serialize E2EE syncs strictly BOTH in-process AND cross-process per `data_dir`!
        let _sync_guard = sync_mu
            .try_lock()
            .map_err(|_| "已有 E2EE 同步正在执行，请等待本次完成后再重试".to_string())?;
        xingyu_core::settings::with_e2ee_sync_lock(&data_dir, || {
        // D13: Fail closed if live IME server fails to flush recent typing before E2EE merge!
        if matches!(send_pipe_command_detailed(18, 5_000), PipeSendStatus::CommFailed) {
            return Err("无法通知输入法服务刷新最新词频，请重试同步以防遗漏近期新词".into());
        }
        // D07 + PERF04 + R6-02 + R7-05 + R7-17 + R8-03: Strict global lock order (`with_settings_lock` outer ->
        // `core_arc.lock` inner), verifying BOTH enqueue snapshot (incl. WebDAV password hash!) AND frontend-confirmed
        // UI binding against fresh disk state!
        let mut prepared = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
            xingyu_core::e2ee_sync::verify_e2ee_auth_rev(&data_dir, enqueue_auth_rev)?;
            let mut core = core_arc.lock().map_err(|_| "核心引擎锁异常".to_string())?;
            core.reload_from_disk_in_lock(false)
                .map_err(|e| format!("同步前重载磁盘配置失败: {e}"))?;
            let live_active_key = xingyu_core::read_active_profile_marker(&data_dir)?;
            let sc = &core.settings.sync;
            let live_mode = sc.e2ee_mode.trim().to_ascii_lowercase();
            let live_target = match live_mode.as_str() {
                "folder" => sc.e2ee_folder_path.trim(),
                "webdav" => sc.e2ee_webdav_url.trim(),
                "lan" => sc.e2ee_lan_peer_url.trim(),
                _ => "",
            };
            let live_allow_http = match live_mode.as_str() {
                "webdav" => sc.allow_webdav_lan_http,
                "lan" => sc.allow_lan_http,
                _ => false,
            };
            if let Some(ref exp) = expected {
                if enqueue_auth_rev.disk_rev != exp.auth_rev
                    || live_mode != exp.mode.trim().to_ascii_lowercase()
                    || live_target != exp.target.trim()
                    || sc.e2ee_webdav_username.trim() != exp.webdav_username.trim()
                    || live_allow_http != exp.allow_http
                    || (sc.e2ee_sync_settings, sc.e2ee_sync_prefs, sc.e2ee_sync_userdb)
                        != (exp.sync_settings, exp.sync_prefs, exp.sync_userdb)
                    || core.settings.updated_at_ms != exp.updated_at_ms
                {
                    return Err("检测到其他窗口已修改 E2EE 同步配置或凭据，请刷新页面确认最新目标后再重试".into());
                }
            }
            if core.profile_dir() != enqueue_profile_dir
                || live_active_key != enqueue_active_profile_key
                || live_mode != enqueue_mode
                || xingyu_core::e2ee_sync::sha256_hex(live_target.as_bytes()) != enqueue_target_hash
                || xingyu_core::e2ee_sync::sha256_hex(sc.e2ee_passphrase.as_bytes()) != enqueue_pass_hash
                || xingyu_core::e2ee_sync::sha256_hex(sc.e2ee_webdav_username.trim().as_bytes()) != enqueue_user_hash
                || xingyu_core::e2ee_sync::sha256_hex(sc.e2ee_webdav_password.as_bytes()) != enqueue_dav_pass_hash
                || live_allow_http != enqueue_allow_http
                || (sc.e2ee_sync_settings, sc.e2ee_sync_prefs, sc.e2ee_sync_userdb) != enqueue_scopes
            {
                return Err("等待同步期间 E2EE 配置、凭据、目标或账号已由其他窗口修改，已中止旧同步请求".into());
            }
            core.builtin_replace_user_freq_from_disk_in_lock()
                .map_err(|e| format!("同步前重载本地词频失败: {e}"))?;
            core.prepare_e2ee_sync_snapshot_in_lock_checked(&plat, Some(enqueue_manual_rev))
        })?;
        let rep = XingYuCore::execute_e2ee_sync_io(&mut prepared)?;

        // R2-06 + R2-07 + R3-05 + R3-09 + R4-05 + R6-09 + R7-12: Write ONLY secret-free `E2eeCommitMeta` + `E2eeCommitReportSummary`
        // with unique `tx_id` AND pass `tx_id` in IPC 23 payload so delayed IPCs can never commit a newer stage!
        let tx_id = format!("tx-{}-{}", std::process::id(), rep.synced_at_ms);
        let stage_path = prepared.profile_dir.join(".xy_e2ee_commit.json");
        let meta = xingyu_core::E2eeCommitMeta::from_prepared(&prepared, tx_id.clone());
        let stage = xingyu_core::E2eeFullCommitStage {
            meta,
            payload: prepared.payload.clone(),
            report: xingyu_core::E2eeCommitReportSummary::from(&rep),
        };
        let stage_bytes = serde_json::to_vec(&stage)
            .map_err(|e| format!("序列化 E2EE 提交暂存失败: {e}"))?;
        std::fs::create_dir_all(&prepared.profile_dir)
            .map_err(|e| format!("创建配置目录失败: {e}"))?;
        xingyu_core::settings::atomic_write_bytes(&stage_path, &stage_bytes)
            .map_err(|e| format!("写入 E2EE 提交暂存失败: {e}"))?;
        let (server_commit, commit_flags) = send_pipe_command_with_payload(23, tx_id.as_bytes(), 30_000);
        const FLAG_EXTRA_DICT_RELOAD_FAILED: u32 = 1u32 << 18;

        // R10-01: Capture `post_auth_rev` atomically INSIDE each commit branch's `with_settings_lock` block
        // alongside `core.settings.clone()` so a concurrent password rotation after lock release can NEVER bind
        // the new `auth_rev` to the stale pre-rotation settings snapshot!
        let (next_settings, next_prefs, reload_status, post_auth_rev) = match server_commit {
            PipeSendStatus::Ok => {
                // Server already committed ALL 7 files + its live memory atomically!
                let (s, p, rev) = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
                    let _ = std::fs::remove_file(&stage_path);
                    let mut core = core_arc.lock().map_err(|_| "核心引擎锁异常".to_string())?;
                    core.reload_from_disk_in_lock(false)
                        .map_err(|e| format!("同步后重载磁盘配置失败: {e}"))?;
                    core.builtin_replace_user_freq_from_disk_in_lock()
                        .map_err(|e| format!("同步后重载本地词频失败: {e}"))?;
                    let disk_rev = xingyu_core::e2ee_sync::current_e2ee_auth_rev_for_dir(&data_dir)?.disk_rev;
                    Ok((core.settings.clone(), core.prefs.active_records(), disk_rev))
                })?;
                // R5-08: Distinguish committed + extra_dict_reload_failed from aborted commit!
                let r_st = if (commit_flags & FLAG_EXTRA_DICT_RELOAD_FAILED) != 0 {
                    let _ = notify_server_reload_status();
                    "dict_reload_failed"
                } else {
                    notify_server_reload_status()
                };
                (s, p, r_st, rev)
            }
            PipeSendStatus::NotRunning => {
                let (s, p, dict_reload_failed, rev) = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
                    let _ = std::fs::remove_file(&stage_path);
                    let mut core = core_arc.lock().map_err(|_| "核心引擎锁异常".to_string())?;
                    // R7-13: Strictly reload fresh disk settings & userdb triplet inside lock BEFORE fallback commit
                    // so words flushed by XingYuServer right before exit are merged rather than clobbered!
                    core.reload_from_disk_in_lock(false)
                        .map_err(|e| format!("回退提交前重载磁盘配置失败: {e}"))?;
                    core.builtin_replace_user_freq_from_disk_in_lock()
                        .map_err(|e| format!("回退提交前重载最新词库三件套失败: {e}"))?;
                    let extras_changed = core.commit_e2ee_sync_result_in_lock(&prepared, &rep)?;
                    let mut dict_err = false;
                    if extras_changed {
                        let c = &mut *core;
                        c.extra_dict_epoch = c.extra_dict_epoch.wrapping_add(1);
                        match xingyu_core::builtin_engine::BuiltinEngine::build_extra_dict_maps(
                            &c.data_dir,
                            c.settings.dict.use_extended_dicts,
                            &c.settings.dict.enabled_extra_dicts,
                        ) {
                            Ok((sig, store, stats)) => {
                                let _old = c.builtin.swap_extra_dict_maps(sig, store, stats);
                            }
                            Err(_) => {
                                dict_err = true;
                            }
                        }
                    }
                    let disk_rev = xingyu_core::e2ee_sync::current_e2ee_auth_rev_for_dir(&data_dir)?.disk_rev;
                    Ok((core.settings.clone(), core.prefs.active_records(), dict_err, disk_rev))
                })?;
                // R5-08: Commit succeeded on disk -> ALWAYS return refreshed state + explicit reload warning!
                (s, p, if dict_reload_failed { "dict_reload_failed" } else { "not_running" }, rev)
            }
            PipeSendStatus::CommFailed => {
                // R6-09 + R7-11 + R7-12: Linearize against XingYuServer's commit under `with_settings_lock`!
                // 1) Replay any committed journal first so `.xy_e2ee_last_tx` is guaranteed up to date;
                // 2) If committed -> reload & return committed result;
                // 3) If NOT committed -> persist `tx_id` in `.xy_e2ee_cancelled_txs.json` AND verify stage removal
                //    BEFORE reporting aborted (if either fails, report uncertain status instead of false abort!).
                let reconciled = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
                    xingyu_core::recover_e2ee_tx_journal_in_lock(&data_dir)?;
                    let committed_on_disk =
                        xingyu_core::last_committed_e2ee_tx_id(&data_dir)?.as_deref() == Some(tx_id.as_str());
                    if committed_on_disk {
                        let _ = std::fs::remove_file(&stage_path);
                        let mut core = core_arc.lock().map_err(|_| "核心引擎锁异常".to_string())?;
                        core.reload_from_disk_in_lock(false)
                            .map_err(|e| format!("同步超时后重载磁盘配置失败: {e}"))?;
                        core.builtin_replace_user_freq_from_disk_in_lock()
                            .map_err(|e| format!("同步超时后重载本地词频失败: {e}"))?;
                        let disk_rev = xingyu_core::e2ee_sync::current_e2ee_auth_rev_for_dir(&data_dir)?.disk_rev;
                        return Ok(Some((core.settings.clone(), core.prefs.active_records(), disk_rev)));
                    }
                    xingyu_core::mark_e2ee_tx_cancelled_in_lock(&data_dir, &tx_id)
                        .map_err(|e| format!("同步通信超时且无法持久化取消标记（提交状态未知，请刷新确认）: {e}"))?;
                    match std::fs::remove_file(&stage_path) {
                        Ok(()) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => {
                            return Err(format!(
                                "同步通信超时且无法删除暂存文件（已写入取消标记，请稍后刷新确认）: {e}"
                            ));
                        }
                    }
                    Ok(None)
                })?;
                if let Some((s, p, rev)) = reconciled {
                    let r_st = match notify_server_reload_status() {
                        "ok" => "ok",
                        _ => "dict_reload_failed",
                    };
                    (s, p, r_st, rev)
                } else {
                    return Err(
                        "无法通知运行中的输入法服务完成原子提交，已确认取消写回以防覆盖同步期间新词"
                            .into(),
                    );
                }
            }
        };

        Ok(SaveOutcome {
            data: (rep, next_settings, next_prefs),
            reload_status,
            e2ee_auth_rev: Some(post_auth_rev),
        })
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn test_e2ee_webdav(
    state: State<'_, AppState>,
    expected: Option<ExpectedWebdavTestBind>,
) -> Result<String, String> {
    let data_dir = state.data_dir.clone();
    let enqueue_manual_rev = xingyu_core::e2ee_sync::current_e2ee_auth_rev();
    // R7-06 + R8-04 + R9-02: Use guarded WebDAV endpoint test verifying frontend-confirmed target/config/auth_rev
    // (including password-only cross-window rotations!) AND re-verifying auth_rev, profile, active_profile_key,
    // mode=="webdav", URL, credentials & HTTP consent right before OPTIONS!
    let (
        expected_auth_rev,
        expected_profile_dir,
        expected_active_profile_key,
        url,
        user,
        pass,
        origin,
        allow_dav_lan,
    ) = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
        let rev = xingyu_core::e2ee_sync::current_e2ee_auth_rev_for_dir_with_manual(
            &data_dir,
            Some(enqueue_manual_rev),
        )?;
        let mut core = state.core.lock().map_err(|_| "核心引擎锁异常".to_string())?;
        core.reload_from_disk_in_lock(false)
            .map_err(|e| format!("检测前重载磁盘配置失败: {e}"))?;
        let active_key = xingyu_core::read_active_profile_marker(&data_dir)?;
        let sc = &core.settings.sync;
        if sc.e2ee_mode.trim().to_ascii_lowercase() != "webdav" {
            return Err("当前未处于 WebDAV 同步模式，已取消检测".into());
        }
        if let Some(ref exp) = expected {
            if rev.disk_rev != exp.auth_rev
                || sc.e2ee_webdav_url.trim() != exp.url.trim()
                || sc.e2ee_webdav_username.trim() != exp.username.trim()
                || sc.allow_webdav_lan_http != exp.allow_webdav_lan_http
                || core.settings.updated_at_ms != exp.updated_at_ms
            {
                return Err("检测到其他窗口已修改 WebDAV 配置或凭据，请刷新页面确认最新配置后再检测".into());
            }
        }
        xingyu_core::e2ee_sync::validate_webdav_credential_pair(sc)?;
        Ok((
            rev,
            core.profile_dir(),
            active_key,
            sc.e2ee_webdav_url.clone(),
            sc.e2ee_webdav_username.clone(),
            sc.e2ee_webdav_password.clone(),
            sc.e2ee_webdav_cred_origin.clone(),
            sc.allow_webdav_lan_http,
        ))
    })?;
    let expected_url_hash = xingyu_core::e2ee_sync::sha256_hex(url.trim().as_bytes());
    let expected_user_hash = xingyu_core::e2ee_sync::sha256_hex(user.trim().as_bytes());
    let expected_pass_hash = xingyu_core::e2ee_sync::sha256_hex(pass.as_bytes());
    let guard_dir = data_dir.clone();
    let pre_send_guard = move || -> Result<(), String> {
        xingyu_core::e2ee_sync::verify_e2ee_auth_rev(&guard_dir, expected_auth_rev)?;
        if xingyu_core::read_active_profile_marker(&guard_dir)? != expected_active_profile_key {
            return Err("检测期间账号标记已切换，已取消 WebDAV 检测".into());
        }
        let auth_path = guard_dir.join("auth_session.json");
        let disk_session: Option<xingyu_core::sync_client::AuthSession> =
            match std::fs::read_to_string(&auth_path) {
                Ok(raw) => Some(
                    serde_json::from_str(&raw)
                        .map_err(|e| format!("解析账号会话失败: {e}"))?,
                ),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(format!("读取账号会话失败: {e}")),
            };
        if xingyu_core::profile_dir_for(&guard_dir, disk_session.as_ref()) != expected_profile_dir {
            return Err("检测期间账号已切换，已取消 WebDAV 检测".into());
        }
        let raw_s = std::fs::read_to_string(guard_dir.join("settings.json"))
            .map_err(|e| format!("读取最新设置失败: {e}"))?;
        let live_s: XingYuSettings =
            xingyu_core::settings::parse_settings_json_strict_preserve_consent(&raw_s)
                .map_err(|e| format!("解析最新设置失败: {e}"))?;
        let lsc = &live_s.sync;
        if lsc.e2ee_mode.trim().to_ascii_lowercase() != "webdav" {
            return Err("检测期间已关闭或切换 WebDAV 模式，已取消请求".into());
        }
        if xingyu_core::e2ee_sync::sha256_hex(lsc.e2ee_webdav_url.trim().as_bytes()) != expected_url_hash
            || xingyu_core::e2ee_sync::sha256_hex(lsc.e2ee_webdav_username.trim().as_bytes()) != expected_user_hash
            || xingyu_core::e2ee_sync::sha256_hex(lsc.e2ee_webdav_password.as_bytes()) != expected_pass_hash
            || (allow_dav_lan && !lsc.allow_webdav_lan_http)
        {
            return Err("检测期间 WebDAV 目标、凭据或局域网 HTTP 授权已变更，已取消请求".into());
        }
        Ok(())
    };
    xingyu_core::e2ee_sync::test_webdav_endpoint_with_guard(
        &url,
        &user,
        &pass,
        &origin,
        allow_dav_lan,
        Some(&pre_send_guard),
    )
    .await
}

#[tauri::command]
async fn pick_e2ee_sync_folder() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(|| -> Result<Option<String>, String> {
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let script = "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.FolderBrowserDialog; $d.Description = '选择星语端到端加密同步文件夹（如 OneDrive / iCloud / NAS 目录）'; if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8; Write-Output $d.SelectedPath }";
            let out = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-STA", "-Command", script])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .map_err(|e| format!("打开文件夹选择器失败: {e}"))?;
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            return Ok(if p.is_empty() { None } else { Some(p) });
        }
        #[cfg(not(target_os = "windows"))]
        {
            Ok(None)
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// R28-11 + R28-12: Stop and reap ONLY already-exited LAN relay handles OR handles started before
/// `min_disk_rev`, so a concurrent `start_lan_e2ee_relay` that read the newer credentials is NEVER killed!
fn stop_stale_lan_relay(
    relay_arc: &Arc<Mutex<Option<xingyu_core::e2ee_sync::LanE2eeRelayHandle>>>,
    min_disk_rev: u64,
) {
    if let Ok(mut guard) = relay_arc.lock() {
        if guard
            .as_ref()
            .is_some_and(|h| !h.is_running() || h.start_disk_rev() < min_disk_rev)
        {
            if let Some(mut h) = guard.take() {
                h.stop();
            }
        }
    }
}

#[tauri::command]
async fn get_lan_e2ee_relay_status(state: State<'_, AppState>) -> Result<bool, String> {
    let mut guard = state
        .lan_relay
        .lock()
        .map_err(|_| "中继锁异常".to_string())?;
    if guard.as_ref().is_some_and(|h| !h.is_running()) {
        if let Some(mut exited) = guard.take() {
            exited.stop();
        }
    }
    Ok(guard.is_some())
}

#[tauri::command]
async fn start_lan_e2ee_relay(state: State<'_, AppState>) -> Result<String, String> {
    let core_arc = state.core.clone();
    let relay_arc = state.lan_relay.clone();
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // R2-38: Hold `relay_arc` while re-verifying live mode/passphrase inside `with_settings_lock` so
        // concurrent mode switch / reset / passphrase edit can NEVER leave a stale listener behind!
        let mut guard = relay_arc.lock().map_err(|_| "中继锁异常".to_string())?;
        let (port, pass, vault_file, expected_profile_dir, expected_active_profile_key, start_auth_rev) =
            xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
                let mut core = core_arc.lock().map_err(|_| "核心引擎锁异常".to_string())?;
                core.reload_from_disk_in_lock(false)
                    .map_err(|e| format!("启动中继前重载配置失败: {e}"))?;
                let sc = &core.settings.sync;
                if sc.e2ee_mode.trim().to_ascii_lowercase() != "lan" {
                    return Err("当前未处于「局域网直连」模式，已拒绝启动局域网中继".into());
                }
                let port = if sc.e2ee_lan_listen_port == 0 {
                    37890
                } else {
                    sc.e2ee_lan_listen_port
                };
                let pass = sc.e2ee_passphrase.clone();
                let vf = data_dir.join(xingyu_core::e2ee_sync::E2EE_VAULT_FILENAME);
                let active_key = xingyu_core::read_active_profile_marker(&data_dir)?;
                let start_auth_rev =
                    xingyu_core::e2ee_sync::current_e2ee_auth_rev_for_dir(&data_dir)?;
                Ok((port, pass, vf, core.profile_dir(), active_key, start_auth_rev))
            })?;
        if let Some(mut prev) = guard.take() {
            prev.stop();
        }
        // R7-07 + R27-07: Bind LAN relay to the exact durable `start_auth_rev` generation so ANY
        // cross-process disable/rotation permanently revokes AND shuts down this listener (even if
        // another process later re-enables LAN with the same port & passphrase)!
        let guard_dir = data_dir.clone();
        let expected_pass_hash = xingyu_core::e2ee_sync::sha256_hex(pass.as_bytes());
        let expected_port = port;
        let lan_auth_guard: Arc<dyn Fn() -> Result<(), String> + Send + Sync> = Arc::new(move || {
            xingyu_core::e2ee_sync::verify_e2ee_auth_rev(&guard_dir, start_auth_rev)?;
            if xingyu_core::read_active_profile_marker(&guard_dir)? != expected_active_profile_key {
                return Err("账号标记已切换".into());
            }
            let auth_path = guard_dir.join("auth_session.json");
            let disk_session: Option<xingyu_core::sync_client::AuthSession> =
                match std::fs::read_to_string(&auth_path) {
                    Ok(raw) => Some(
                        serde_json::from_str(&raw)
                            .map_err(|e| format!("解析账号会话失败: {e}"))?,
                    ),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                    Err(e) => return Err(format!("读取账号会话失败: {e}")),
                };
            if xingyu_core::profile_dir_for(&guard_dir, disk_session.as_ref()) != expected_profile_dir {
                return Err("账号配置目录已切换".into());
            }
            let raw_s = std::fs::read_to_string(guard_dir.join("settings.json"))
                .map_err(|e| format!("读取 settings.json 失败: {e}"))?;
            let live_s: XingYuSettings =
                xingyu_core::settings::parse_settings_json_strict_preserve_consent(&raw_s)
                    .map_err(|e| format!("解析 settings.json 失败: {e}"))?;
            let lsc = &live_s.sync;
            if lsc.e2ee_mode.trim().to_ascii_lowercase() != "lan" {
                return Err("局域网同步模式已关闭".into());
            }
            let live_port = if lsc.e2ee_lan_listen_port == 0 {
                37890
            } else {
                lsc.e2ee_lan_listen_port
            };
            if live_port != expected_port {
                return Err("局域网监听端口已变更".into());
            }
            if xingyu_core::e2ee_sync::sha256_hex(lsc.e2ee_passphrase.as_bytes()) != expected_pass_hash {
                return Err("局域网加密口令已变更".into());
            }
            Ok(())
        });
        let handle = xingyu_core::e2ee_sync::LanE2eeRelayHandle::start_background_with_guard_and_rev(
            format!("0.0.0.0:{port}"),
            vault_file,
            &pass,
            Some(lan_auth_guard),
            Some(data_dir.clone()),
            start_auth_rev.disk_rev,
        )?;
        *guard = Some(handle);
        Ok(format!(
            "局域网 E2EE 中继节点已启动（端口 :{port}，仅传输 AES-256-GCM 密文）"
        ))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn stop_lan_e2ee_relay(state: State<'_, AppState>) -> Result<String, String> {
    let relay_arc = state.lan_relay.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut guard = relay_arc
            .lock()
            .map_err(|_| "中继锁异常".to_string())?;
        if let Some(mut h) = guard.take() {
            h.stop();
            Ok("局域网 E2EE 中继节点已停止".into())
        } else {
            Ok("局域网 E2EE 中继节点未运行".into())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn voice_status(
    state: State<'_, AppState>,
) -> Result<xingyu_core::voice_asr::VoiceStatus, String> {
    let data_dir = state.data_dir.clone();
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let voice_cfg = core_arc
            .lock()
            .map(|c| c.settings.voice.clone())
            .unwrap_or_default();
        Ok(xingyu_core::voice_asr::inspect_voice_status(&data_dir, &voice_cfg))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn voice_deploy_model(
    state: State<'_, AppState>,
    model_id: String,
    download_source: String,
    gpu_mode: String,
) -> Result<xingyu_core::voice_asr::VoiceStatus, String> {
    let data_dir = state.data_dir.clone();
    let core_arc = state.core.clone();
    xingyu_core::voice_asr::deploy_voice_model_async(
        &data_dir,
        model_id.trim(),
        download_source.trim(),
        gpu_mode.trim(),
    )
    .await?;
    let voice_cfg = core_arc
        .lock()
        .map(|c| c.settings.voice.clone())
        .unwrap_or_default();
    Ok(xingyu_core::voice_asr::inspect_voice_status(&data_dir, &voice_cfg))
}

#[tauri::command]
async fn voice_cancel_download(task_id: u64) -> Result<bool, String> {
    // B03: Strictly require a non-zero task_id (never wildcard-cancel)!
    Ok(xingyu_core::voice_asr::cancel_voice_task(task_id))
}

#[derive(Debug, Clone, Serialize)]
struct VoiceActionResponse {
    freed_bytes: u64,
    stopped: bool,
    status: xingyu_core::voice_asr::VoiceStatus,
}

#[tauri::command]
async fn voice_delete_model(
    state: State<'_, AppState>,
    model_id: String,
) -> Result<VoiceActionResponse, String> {
    let data_dir = state.data_dir.clone();
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let freed = xingyu_core::voice_asr::delete_voice_model(&data_dir, model_id.trim())?;
        let voice_cfg = core_arc
            .lock()
            .map(|c| c.settings.voice.clone())
            .unwrap_or_default();
        Ok(VoiceActionResponse {
            freed_bytes: freed,
            stopped: false,
            status: xingyu_core::voice_asr::inspect_voice_status(&data_dir, &voice_cfg),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn voice_uninstall_runtime(
    state: State<'_, AppState>,
) -> Result<VoiceActionResponse, String> {
    let data_dir = state.data_dir.clone();
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let freed = xingyu_core::voice_asr::uninstall_sherpa_runtime(&data_dir)?;
        let voice_cfg = core_arc
            .lock()
            .map(|c| c.settings.voice.clone())
            .unwrap_or_default();
        Ok(VoiceActionResponse {
            freed_bytes: freed,
            stopped: false,
            status: xingyu_core::voice_asr::inspect_voice_status(&data_dir, &voice_cfg),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

const STUDIO_VOICE_OWNER_ID: u64 = u64::MAX - 1;

#[tauri::command]
async fn voice_stop_server(state: State<'_, AppState>) -> Result<VoiceActionResponse, String> {
    let data_dir = state.data_dir.clone();
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut stopped = xingyu_core::voice_asr::stop_llama_asr_server(&data_dir)?;
        xingyu_core::voice_asr::unload_all_sherpa_recognizers();
        // N14: Also ask Windows XingYuServer over IPC to unload its in-process Sherpa recognizers;
        // propagate IPC failure instead of pretending full unload succeeded!
        #[cfg(target_os = "windows")]
        {
            let (pst, _) = send_pipe_command_with_payload(25, b"unload_caches", 3000);
            match pst {
                PipeSendStatus::Ok => {
                    stopped = true;
                }
                PipeSendStatus::CommFailed => {
                    return Err(
                        "已停止本机语音推理进程，但通知输入法主服务（XingYuServer）释放内存缓存失败，请重试"
                            .to_string(),
                    );
                }
                PipeSendStatus::NotRunning => {}
            }
        }
        let voice_cfg = core_arc
            .lock()
            .map(|c| c.settings.voice.clone())
            .unwrap_or_default();
        Ok(VoiceActionResponse {
            freed_bytes: 0,
            stopped,
            status: xingyu_core::voice_asr::inspect_voice_status(&data_dir, &voice_cfg),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn voice_start_capture(
    state: State<'_, AppState>,
    track: String,
    active_lang_hint: String,
    is_traditional: bool,
    expected_model_id: Option<String>,
    expected_api_origin: Option<String>,
    expected_api_url: Option<String>,
    owner_epoch: Option<u64>,
) -> Result<xingyu_core::voice_asr::VoiceHudSnapshot, String> {
    let core_arc = state.core.clone();
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // N02 + N04 + R302: Fail closed on disk reload error, read latest authoritative voice + AI snapshot,
        // and verify expected model ID & full normalized API URL BEFORE opening microphone!
        let (voice_cfg, ai_cfg, snap_variant_gen) =
            xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
                let mut c = core_arc.lock().map_err(|_| "核心锁异常".to_string())?;
                c.reload_from_disk_in_lock(false)
                    .map_err(|e| format!("读取最新语音配置失败，已拒绝启动试音: {e}"))?;
                let vgen = xingyu_core::voice_asr::voice_variant_settings_gen();
                Ok((c.settings.voice.clone(), c.settings.ai.clone(), vgen))
            })?;
        let t = xingyu_core::voice_asr::VoiceTrack::parse(&track);
        if t == xingyu_core::voice_asr::VoiceTrack::Ai {
            if let Some(ref exp_mid) = expected_model_id {
                if voice_cfg.ai_model_id != *exp_mid {
                    return Err("语音模型配置已变更，请刷新确认后再试音".to_string());
                }
            }
            if voice_cfg.ai_model_id == "ai_custom_api" {
                if let Some(ref exp_url) = expected_api_url {
                    let live_norm = xingyu_core::voice_asr::normalize_voice_api_url(
                        &voice_cfg.custom_api_url,
                    );
                    let exp_norm = xingyu_core::voice_asr::normalize_voice_api_url(exp_url);
                    if live_norm.is_empty() || live_norm != exp_norm {
                        return Err("自定义语音 API 完整地址尚未保存或已变更，请确认保存后再试音".to_string());
                    }
                } else {
                    let live_orig =
                        xingyu_core::voice_asr::voice_url_origin(&voice_cfg.custom_api_url);
                    let exp_orig = expected_api_origin.as_deref().unwrap_or("");
                    if live_orig.is_empty() || live_orig != exp_orig {
                        return Err("自定义语音 API 地址尚未保存或已变更，请确认保存后再试音".to_string());
                    }
                }
            }
        }
        let opts = xingyu_core::voice_asr::VoiceCaptureStartOpts {
            owner_id: STUDIO_VOICE_OWNER_ID,
            caller_tag: "studio",
            owner_epoch,
            allow_preempt_other_owner: false,
            closed_flag: None,
            ai_settings: &ai_cfg,
            variant_settings_gen: Some(snap_variant_gen),
        };
        xingyu_core::voice_asr::start_voice_capture_checked(
            opts,
            &voice_cfg,
            t,
            &active_lang_hint,
            is_traditional,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn voice_stop_and_transcribe(
    state: State<'_, AppState>,
    expected_capture_id: Option<u64>,
) -> Result<xingyu_core::voice_asr::VoiceTranscribeResult, String> {
    let data_dir = state.data_dir.clone();
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (ai_cfg, hotwords) = {
            let c = core_arc.lock().map_err(|_| "核心锁异常".to_string())?;
            let hw: Vec<String> = c
                .settings
                .dict
                .custom_phrases
                .iter()
                .filter(|p| p.enabled && !p.text.trim().is_empty() && p.text.chars().count() <= 16)
                .take(24)
                .map(|p| p.text.trim().to_string())
                .collect();
            (c.settings.ai.clone(), hw)
        };
        Ok(xingyu_core::voice_asr::stop_and_transcribe_voice_for_owner_and_id(
            STUDIO_VOICE_OWNER_ID,
            expected_capture_id,
            &data_dir,
            None,
            &ai_cfg,
            &hotwords,
        ))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn voice_cancel_capture(
    expected_capture_id: Option<u64>,
    advance_epoch: Option<u64>,
) -> Result<bool, String> {
    // N12: When expected_capture_id is absent/0, NEVER wildcard-cancel the shared owner!
    // Atomically advance epoch and cancel ONLY captures strictly older than `advance_epoch`!
    let mut cancelled = false;
    if let Some(ep) = advance_epoch {
        cancelled |= xingyu_core::voice_asr::advance_voice_owner_epoch_and_cancel_below(
            STUDIO_VOICE_OWNER_ID,
            "studio",
            ep,
        );
    }
    if let Some(cid) = expected_capture_id {
        if cid > 0 {
            cancelled |= xingyu_core::voice_asr::cancel_voice_capture_for_owner_and_id(
                Some(STUDIO_VOICE_OWNER_ID),
                Some(cid),
            );
        }
    }
    Ok(cancelled)
}

#[tauri::command]
async fn voice_poll_hud() -> Result<xingyu_core::voice_asr::VoiceHudSnapshot, String> {
    Ok(xingyu_core::voice_asr::poll_voice_hud_snapshot())
}

#[tauri::command]
async fn voice_set_variant_override(variant: String) -> Result<String, String> {
    Ok(xingyu_core::voice_asr::set_voice_variant_override(&variant))
}

#[tauri::command]
async fn voice_start_lan_relay(
    state: State<'_, AppState>,
) -> Result<xingyu_core::voice_asr::VoiceStatus, String> {
    let data_dir = state.data_dir.clone();
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // A22 + N21: On Windows, XingYuServer is the SOLE authoritative owner of the LAN relay.
        // Never persist `lan_relay_enabled = true` permanently if binding fails!
        #[cfg(target_os = "windows")]
        {
            let voice_cfg = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
                let mut c = core_arc.lock().map_err(|_| "核心锁异常".to_string())?;
                let _ = c.reload_from_disk_in_lock(false);
                if c.settings.voice.lan_relay_token.trim().len() < 12 {
                    return Err("请先生成至少 12 位的局域网中继鉴权令牌".to_string());
                }
                let prev = c.settings.clone();
                c.settings.voice.lan_relay_enabled = true;
                c.save_settings_from_prev_in_lock(&prev)
                    .map_err(|e| format!("保存中继开关失败: {e}"))?;
                Ok(c.settings.voice.clone())
            })?;
            let rollback_and_compensate = |send_stop: bool| -> String {
                let mut notes: Vec<String> = Vec::new();
                let rb_res = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<(), String> {
                    let mut c = core_arc.lock().map_err(|_| "核心锁异常".to_string())?;
                    c.reload_from_disk_in_lock(false)
                        .map_err(|e| format!("重载配置失败: {e}"))?;
                    if c.settings.voice.lan_relay_enabled {
                        let prev = c.settings.clone();
                        c.settings.voice.lan_relay_enabled = false;
                        c.save_settings_from_prev_in_lock(&prev)
                            .map_err(|e| format!("回滚配置失败: {e}"))?;
                    }
                    Ok(())
                });
                if let Err(e) = rb_res {
                    notes.push(format!("恢复中继开关失败({e})"));
                }
                if send_stop {
                    let (stop_pst, _) = send_pipe_command_with_payload(25, b"lan_relay_stop", 2000);
                    if stop_pst == PipeSendStatus::CommFailed {
                        notes.push("通知后台服务停止中继失败".to_string());
                    }
                }
                if notes.is_empty() {
                    String::new()
                } else {
                    format!("（另注意：{}，请手动检查中继状态）", notes.join("；"))
                }
            };
            let (pst, _) = send_pipe_command_with_payload(25, b"lan_relay_start", 3000);
            if pst != PipeSendStatus::Ok {
                // N21: Roll back persisted enabled flag AND verify both rollback save & compensating stop!
                let rb_note = rollback_and_compensate(pst == PipeSendStatus::CommFailed);
                let base_err = if pst == PipeSendStatus::NotRunning {
                    "星语输入法桌面服务尚未运行，请先切换至星语输入法后再启动局域网语音中继"
                } else {
                    "启动局域网语音中继失败（端口可能被占用或防火墙拦截）"
                };
                return Err(format!("{base_err}{rb_note}"));
            }
            let st = xingyu_core::voice_asr::inspect_voice_status(&data_dir, &voice_cfg);
            if !st.lan_relay_running {
                let rb_note = rollback_and_compensate(true);
                return Err(format!(
                    "未能成功监听局域网语音中继端口，请检查端口占用后重试{rb_note}"
                ));
            }
            return Ok(st);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let (voice_cfg, ai_cfg) = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
                let mut c = core_arc.lock().map_err(|_| "核心锁异常".to_string())?;
                let _ = c.reload_from_disk_in_lock(false);
                Ok((c.settings.voice.clone(), c.settings.ai.clone()))
            })?;
            let _ = xingyu_core::voice_asr::start_voice_lan_relay(&data_dir, &voice_cfg, &ai_cfg)?;
            let saved_cfg = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
                let mut c = core_arc.lock().map_err(|_| "核心锁异常".to_string())?;
                let _ = c.reload_from_disk_in_lock(false);
                let prev = c.settings.clone();
                c.settings.voice.lan_relay_enabled = true;
                c.save_settings_from_prev_in_lock(&prev)
                    .map_err(|e| format!("保存中继开关失败: {e}"))?;
                Ok(c.settings.voice.clone())
            })?;
            Ok(xingyu_core::voice_asr::inspect_voice_status(&data_dir, &saved_cfg))
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn voice_stop_lan_relay(
    state: State<'_, AppState>,
) -> Result<xingyu_core::voice_asr::VoiceStatus, String> {
    let data_dir = state.data_dir.clone();
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let voice_cfg = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
            let mut c = core_arc.lock().map_err(|_| "核心锁异常".to_string())?;
            let _ = c.reload_from_disk_in_lock(false);
            let prev = c.settings.clone();
            c.settings.voice.lan_relay_enabled = false;
            c.save_settings_from_prev_in_lock(&prev)
                .map_err(|e| format!("保存中继开关失败: {e}"))?;
            Ok(c.settings.voice.clone())
        })?;
        let _ = xingyu_core::voice_asr::stop_voice_lan_relay();
        // A22: Synchronously stop LAN relay inside XingYuServer over IPC and propagate CommFailed!
        #[cfg(target_os = "windows")]
        {
            let (pst, _) = send_pipe_command_with_payload(25, b"lan_relay_stop", 3000);
            if pst == PipeSendStatus::CommFailed {
                return Err("通知星语输入法后台服务停止局域网语音中继失败，请重试".to_string());
            }
        }
        let st = xingyu_core::voice_asr::inspect_voice_status(&data_dir, &voice_cfg);
        if st.lan_relay_running {
            return Err("停止局域网语音中继未获确认，请重试或重启星语输入法服务".to_string());
        }
        Ok(st)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // UP05: Headless single-shot model check when delegated via `--auto-update-models`
    // (e.g. from elevated XingYuServer): never create any Studio window or linger!
    if std::env::args().any(|a| a == "--auto-update-models") {
        run_headless_auto_update_models();
        return;
    }

    tauri::Builder::default()
        .setup(|app| {
            let data_dir = resolve_data_dir(app);
            let core = XingYuCore::open(&data_dir)
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
            let ai = core.ai_client();
            app.manage(AppState {
                core: Arc::new(Mutex::new(core)),
                ai,
                data_dir,
                cached_update: Mutex::new(None),
                auto_update_launch: AtomicBool::new(
                    std::env::args().any(|a| a == "--auto-update"),
                ),
                lan_relay: Arc::new(Mutex::new(None)),
                e2ee_sync_mu: Arc::new(Mutex::new(())),
            });
            Ok(())
        })
        // DOC01-B: Desktop Studio is strictly local-only (zero online account login/sync command registrations;
        // keeps ONLY local legacy session migration + opt-in AI health check + user-owned E2EE sync).
        .invoke_handler(tauri::generate_handler![
            get_bootstrap,
            patch_settings,
            migrate_legacy_session,
            list_prefs,
            pin_word,
            delete_word,
            clear_pref,
            import_legacy_rime_prefs,
            export_personal_backup_file,
            import_personal_backup_file,
            test_ai_health,
            local_ai_status,
            local_ai_deploy,
            local_ai_cancel,
            local_ai_stop,
            local_ai_delete_model,
            local_ai_uninstall_runtime,
            local_ai_quick_test,
            voice_status,
            voice_deploy_model,
            voice_cancel_download,
            voice_delete_model,
            voice_uninstall_runtime,
            voice_stop_server,
            voice_start_capture,
            voice_stop_and_transcribe,
            voice_cancel_capture,
            voice_poll_hud,
            voice_set_variant_override,
            voice_start_lan_relay,
            voice_stop_lan_relay,
            launch_direct2d_demo,
            reset_default_settings,
            list_extra_dicts,
            install_extra_dict,
            pick_and_import_custom_dict,
            remove_extra_dict,
            notify_ime_reload,
            ping_ime_server,
            get_auto_update_status,
            record_app_update_checked,
            consume_auto_update_launch_flag,
            update_installed_extra_dicts,
            update_installed_models,
            check_app_update,
            download_and_launch_update,
            get_self_evolution_stats,
            forget_learned_word,
            clear_learned_data,
            bump_e2ee_auth_rev,
            e2ee_sync_now,
            test_e2ee_webdav,
            pick_e2ee_sync_folder,
            get_lan_e2ee_relay_status,
            start_lan_e2ee_relay,
            stop_lan_e2ee_relay,
        ])
        .run(tauri::generate_context!())
        .expect("error while running XingYu Studio");
}
