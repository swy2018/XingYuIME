use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{Manager, State};
use xingyu_core::ai_client::{AiClient, AiHealthReport};
use xingyu_core::prefs::PrefRecord;
use xingyu_core::settings::XingYuSettings;
use xingyu_core::skins::{builtin_skins, SkinPreset};
use xingyu_core::sync_client::{AccountSummary, AuthSession, SyncClient, SyncOutcome, UserProfile};
use xingyu_core::updater::AppUpdateInfo;
use xingyu_core::XingYuCore;

pub struct AppState {
    pub core: Arc<Mutex<XingYuCore>>,
    pub ai: Arc<AiClient>,
    pub sync: Arc<SyncClient>,
    pub data_dir: PathBuf,
    pub cached_update: Mutex<Option<AppUpdateInfo>>,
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
pub struct SyncNowView {
    pub outcome: SyncOutcome,
    pub settings: XingYuSettings,
    pub prefs: Vec<PrefRecord>,
    pub sync_rev: i64,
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

fn resolve_data_dir(app: &tauri::App) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            let dir = PathBuf::from(local_app_data).join("XingYuIME");
            if std::fs::create_dir_all(&dir).is_ok() {
                return dir;
            }
        }
    }
    app.path()
        .app_local_data_dir()
        .unwrap_or_else(|_| PathBuf::from(".").join("XingYuIME"))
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

#[cfg(target_os = "windows")]
fn send_pipe_command_timeout(msg_type: u32, timeout_ms: u32) -> bool {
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
        return false;
    }
    let ev = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    if ev.is_null() {
        unsafe { CloseHandle(h) };
        return false;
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
    let mut resp = [0u8; 32];

    let ok = io_exact(true, req.as_mut_ptr(), 32) && io_exact(false, resp.as_mut_ptr(), 32);
    unsafe {
        CloseHandle(ev as isize);
        CloseHandle(h);
    }
    if !ok {
        return false;
    }
    let ver = u32::from_le_bytes([resp[0], resp[1], resp[2], resp[3]]);
    let handled = u32::from_le_bytes([resp[4], resp[5], resp[6], resp[7]]);
    ver == 2 && handled == 1
}

#[cfg(target_os = "windows")]
fn send_pipe_command(msg_type: u32) -> bool {
    let timeout_ms = if msg_type == 7 { 45_000 } else { 300 };
    send_pipe_command_timeout(msg_type, timeout_ms)
}

#[cfg(not(target_os = "windows"))]
fn send_pipe_command(_msg_type: u32) -> bool {
    false
}

#[tauri::command]
async fn get_bootstrap(state: State<'_, AppState>) -> Result<BootstrapState, String> {
    let core_arc = state.core.clone();
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (settings, prefs, session, sync_rev, device_id) = {
            let core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            (
                core.settings.clone(),
                core.prefs.active_records(),
                core.session.as_ref().map(SessionView::from),
                core.sync_rev,
                core.device_id.clone(),
            )
        };
        // Release core mutex BEFORE probing pipe IPC
        let server_running = send_pipe_command(8);
        Ok(BootstrapState {
            settings,
            prefs,
            session,
            sync_rev,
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

#[tauri::command]
async fn save_settings(
    state: State<'_, AppState>,
    settings: XingYuSettings,
) -> Result<XingYuSettings, String> {
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let saved = {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            core.settings = settings;
            core.save_settings().map_err(|e| format!("保存设置失败: {e}"))?;
            core.settings.clone()
        };
        let _ = send_pipe_command(7);
        Ok(saved)
    })
    .await
    .map_err(|e| e.to_string())?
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
) -> Result<Vec<PrefRecord>, String> {
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let list = {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            let dev = core.device_id.clone();
            core.prefs.pin_top(&schema_id, &code, &word, 1, &dev);
            core.save_prefs().map_err(|e| format!("保存偏好失败: {e}"))?;
            core.prefs.active_records()
        };
        let _ = send_pipe_command(7);
        Ok(list)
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
) -> Result<Vec<PrefRecord>, String> {
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let list = {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            let dev = core.device_id.clone();
            core.prefs.delete_word(&schema_id, &code, &word, &dev);
            core.save_prefs().map_err(|e| format!("保存偏好失败: {e}"))?;
            core.prefs.active_records()
        };
        let _ = send_pipe_command(7);
        Ok(list)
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
) -> Result<Vec<PrefRecord>, String> {
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let list = {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            let dev = core.device_id.clone();
            core.prefs.clear_word(&schema_id, &code, &word, &dev);
            core.save_prefs().map_err(|e| format!("保存偏好失败: {e}"))?;
            core.prefs.active_records()
        };
        let _ = send_pipe_command(7);
        Ok(list)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn import_legacy_rime_prefs(
    state: State<'_, AppState>,
) -> Result<(usize, Vec<PrefRecord>), String> {
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let rime_dir = detect_legacy_rime_dir()
            .ok_or_else(|| "未在本机找到旧版 Rime 用户目录".to_string())?;
        let (imported, list) = {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            let dev = core.device_id.clone();
            let imported = core.prefs.import_legacy_rime_files(&rime_dir, &dev);
            core.save_prefs().map_err(|e| format!("保存偏好失败: {e}"))?;
            (imported, core.prefs.active_records())
        };
        let _ = send_pipe_command(7);
        Ok((imported, list))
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

#[tauri::command]
async fn auth_register(
    state: State<'_, AppState>,
    server_url: String,
    username: String,
    email: String,
    password: String,
    device_name: String,
) -> Result<SessionView, String> {
    let dev_name = if device_name.trim().is_empty() {
        detect_hostname()
    } else {
        device_name.trim().to_string()
    };
    let allow_lan_http = {
        let core = state.core.lock().map_err(|_| "核心状态锁异常".to_string())?;
        core.settings.sync.allow_lan_http
    };
    let client = SyncClient::with_lan_http(allow_lan_http);
    // Run network I/O completely outside core mutex
    let sess = client
        .register(
            server_url.trim(),
            username.trim(),
            email.trim(),
            &password,
            &dev_name,
            current_platform_tag(),
        )
        .await
        .map_err(|e| e.to_string())?;

    let view = SessionView::from(&sess);
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
        core.apply_new_session(sess)
            .map_err(|e| format!("保存会话失败: {e}"))?;
        drop(core);
        let _ = send_pipe_command(7);
        Ok::<_, String>(())
    })
    .await
    .map_err(|e| e.to_string())??;

    Ok(view)
}

#[tauri::command]
async fn auth_login(
    state: State<'_, AppState>,
    server_url: String,
    identifier: String,
    password: String,
    device_name: String,
) -> Result<SessionView, String> {
    let dev_name = if device_name.trim().is_empty() {
        detect_hostname()
    } else {
        device_name.trim().to_string()
    };
    let allow_lan_http = {
        let core = state.core.lock().map_err(|_| "核心状态锁异常".to_string())?;
        core.settings.sync.allow_lan_http
    };
    let client = SyncClient::with_lan_http(allow_lan_http);
    let sess = client
        .login(
            server_url.trim(),
            identifier.trim(),
            &password,
            &dev_name,
            current_platform_tag(),
        )
        .await
        .map_err(|e| e.to_string())?;

    let view = SessionView::from(&sess);
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
        core.apply_new_session(sess)
            .map_err(|e| format!("保存会话失败: {e}"))?;
        drop(core);
        let _ = send_pipe_command(7);
        Ok::<_, String>(())
    })
    .await
    .map_err(|e| e.to_string())??;

    Ok(view)
}

#[tauri::command]
async fn auth_logout(state: State<'_, AppState>) -> Result<(), String> {
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            core.logout().map_err(|e| format!("退出登录失败: {e}"))?;
        }
        let _ = send_pipe_command(7);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn auth_delete_account(state: State<'_, AppState>) -> Result<(), String> {
    let core_arc = state.core.clone();
    let (sess, allow_lan_http) = tauri::async_runtime::spawn_blocking(move || {
        let core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
        let s = core.session.clone().ok_or_else(|| "Not logged in".to_string())?;
        Ok::<_, String>((s, core.settings.sync.allow_lan_http))
    })
    .await
    .map_err(|e| e.to_string())??;

    let client = SyncClient::with_lan_http(allow_lan_http);
    client
        .delete_account(&sess)
        .await
        .map_err(|e| e.to_string())?;

    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            core.logout().map_err(|e| format!("远端已注销但本地会话清理失败: {e}"))?;
        }
        let _ = send_pipe_command(7);
        Ok::<_, String>(())
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(())
}

#[tauri::command]
async fn get_account_summary(state: State<'_, AppState>) -> Result<AccountSummary, String> {
    let core_arc = state.core.clone();
    let (sess, allow_lan_http) = tauri::async_runtime::spawn_blocking(move || {
        let core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
        let s = core.session.clone().ok_or_else(|| "Not logged in".to_string())?;
        Ok::<_, String>((s, core.settings.sync.allow_lan_http))
    })
    .await
    .map_err(|e| e.to_string())??;

    let client = SyncClient::with_lan_http(allow_lan_http);
    client
        .account_summary(&sess)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn sync_now(state: State<'_, AppState>) -> Result<SyncNowView, String> {
    let core_arc = state.core.clone();
    let (sess, since_rev, sync_prefs_enabled, allow_lan_http, mut settings_snap, mut prefs_snap, udb_b64, udb_ts) =
        tauri::async_runtime::spawn_blocking(move || {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            // PRIV03 + NEW-PRIV04: Strictly reload latest disk config & prefs; abort sync on corrupt/unreadable config!
            core.reload_from_disk()
                .map_err(|e| format!("同步前重载本地配置失败，已中止同步: {e}"))?;
            let s = core.session.clone().ok_or_else(|| "Not logged in".to_string())?;
            let sp = core.settings.sync.sync_prefs;
            let since = if sp { core.prefs_sync_rev } else { core.sync_rev };
            let (udb, ts) = if core.settings.sync.sync_userdb {
                core.builtin.export_user_freq_b64()
            } else {
                (None, 0)
            };
            Ok::<_, String>((
                s,
                since,
                sp,
                core.settings.sync.allow_lan_http,
                core.settings.clone(),
                core.prefs.clone(),
                udb,
                ts,
            ))
        })
        .await
        .map_err(|e| e.to_string())??;

    // Network exchange runs completely outside core mutex
    let client = SyncClient::with_lan_http(allow_lan_http);
    let (outcome, returned_udb, returned_udb_ts) = client
        .sync_now(
            &sess,
            since_rev,
            &mut settings_snap,
            &mut prefs_snap,
            udb_b64,
            udb_ts,
        )
        .await
        .map_err(|e| e.to_string())?;

    let core_arc = state.core.clone();
    let view = tauri::async_runtime::spawn_blocking(move || {
        let view = {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            if core.session.as_ref().map(|s| (&s.user.user_id, &s.server_url))
                != Some((&sess.user.user_id, &sess.server_url))
            {
                return Err("同步期间账号已变更，已放弃合并".to_string());
            }
            // PRIV03/PRIV04: Reload latest disk prefs & stage all merges BEFORE persisting; commit memory ONLY on full disk success!
            let pdir = core.profile_dir();
            std::fs::create_dir_all(&pdir).map_err(|e| format!("创建账号目录失败: {e}"))?;
            let mut staged_settings = core.settings.clone();
            let mut settings_changed = outcome.settings_updated && staged_settings.merge_remote(&settings_snap);
            if sync_prefs_enabled && staged_settings.dict.custom_phrases != settings_snap.dict.custom_phrases {
                for rp in &settings_snap.dict.custom_phrases {
                    if !staged_settings
                        .dict
                        .custom_phrases
                        .iter()
                        .any(|p| p.abbr == rp.abbr && p.text == rp.text)
                    {
                        staged_settings.dict.custom_phrases.push(rp.clone());
                        settings_changed = true;
                    }
                }
            }
            let mut staged_prefs =
                xingyu_core::prefs::CandidatePrefStore::load_or_default(&pdir.join("candidate_prefs.json"));
            let _ = staged_prefs.merge_remote(&core.prefs.all_records());
            let merged_stats = if sync_prefs_enabled {
                staged_prefs.merge_remote(&prefs_snap.all_records())
            } else {
                Default::default()
            };
            let staged_udb = if outcome.userdb_updated {
                if let Some(b64) = returned_udb.as_deref() {
                    Some(
                        core.builtin
                            .stage_user_freq_import(b64, returned_udb_ts)
                            .map_err(|e| format!("校验同步词频失败: {e}"))?,
                    )
                } else {
                    None
                }
            } else {
                None
            };

            if settings_changed {
                let phrases_bytes = serde_json::to_vec_pretty(&staged_settings.dict.custom_phrases)
                    .map_err(|e| format!("序列化短语失败: {e}"))?;
                xingyu_core::settings::atomic_write_bytes(&pdir.join("custom_phrases.json"), &phrases_bytes)
                    .map_err(|e| format!("保存同步短语失败: {e}"))?;
                let mut disk_s = staged_settings.clone();
                disk_s.dict.custom_phrases.clear();
                disk_s
                    .save_atomic(&core.data_dir.join("settings.json"))
                    .map_err(|e| format!("保存同步设置失败: {e}"))?;
            }
            if sync_prefs_enabled && merged_stats.applied > 0 {
                staged_prefs
                    .save_atomic(&pdir.join("candidate_prefs.json"))
                    .map_err(|e| format!("保存同步偏好失败: {e}"))?;
            }
            if let Some((_, _, ref udb_bytes, _)) = staged_udb {
                xingyu_core::settings::atomic_write_bytes(core.builtin.user_freq_path(), udb_bytes)
                    .map_err(|e| format!("保存同步词频失败: {e}"))?;
            }
            let next_cursor = xingyu_core::ScopedSyncCursor {
                sync_rev: outcome.server_rev,
                prefs_sync_rev: if sync_prefs_enabled {
                    outcome.server_rev
                } else {
                    core.prefs_sync_rev
                },
            };
            xingyu_core::save_scoped_sync_cursor(
                &core.data_dir,
                &sess.server_url,
                &sess.user.user_id,
                &next_cursor,
            )
            .map_err(|e| format!("保存同步游标失败: {e}"))?;

            if settings_changed {
                core.settings = staged_settings;
            }
            if sync_prefs_enabled && merged_stats.applied > 0 {
                core.prefs = staged_prefs;
            }
            if let Some((next_map, next_ts, _, _)) = staged_udb {
                core.builtin.commit_staged_user_freq(next_map, next_ts);
            }
            core.sync_rev = next_cursor.sync_rev;
            core.prefs_sync_rev = next_cursor.prefs_sync_rev;
            SyncNowView {
                outcome,
                settings: core.settings.clone(),
                prefs: core.prefs.active_records(),
                sync_rev: core.sync_rev,
            }
        };
        let _ = send_pipe_command(7);
        Ok::<_, String>(view)
    })
    .await
    .map_err(|e| e.to_string())??;

    Ok(view)
}

#[tauri::command]
async fn test_ai_health(
    state: State<'_, AppState>,
    endpoint_url: String,
    api_token: String,
) -> Result<AiHealthReport, String> {
    Ok(state.ai.health_check(&endpoint_url, &api_token).await)
}

#[tauri::command]
async fn test_sync_health(
    state: State<'_, AppState>,
    server_url: String,
) -> Result<AiHealthReport, String> {
    let clean = server_url.trim().trim_end_matches('/').to_string();
    if clean.is_empty() {
        return Ok(AiHealthReport {
            reachable: false,
            latency_ms: 0,
            detail: "请先填写同步服务器地址".into(),
        });
    }
    // LAN01: Reuse SyncClient's exact URL parsing, HTTPS/RFC1918 private-LAN policy, and no-redirect client!
    let allow_lan_http = state
        .core
        .lock()
        .map(|c| c.settings.sync.allow_lan_http)
        .unwrap_or(false);
    let client = SyncClient::with_lan_http(allow_lan_http);
    match client.health_check(&clean).await {
        Ok(ms) => Ok(AiHealthReport {
            reachable: true,
            latency_ms: ms,
            detail: "同步节点在线".into(),
        }),
        Err(e) => Ok(AiHealthReport {
            reachable: false,
            latency_ms: 0,
            detail: e.to_string(),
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
            return Ok("已在运行中的 Direct2D 悬浮窗上打开交互演示".into());
        }
        let exe = find_windows_server_exe()
            .ok_or_else(|| "未找到 XingYuServer.exe，请将其放置在程序同目录".to_string())?;
        let work_dir = exe.parent().unwrap_or_else(|| Path::new("."));
        std::process::Command::new(&exe)
            .arg("--demo")
            .current_dir(work_dir)
            .spawn()
            .map_err(|e| format!("启动 Direct2D 悬浮窗失败: {e}"))?;
        Ok("已拉起实机 Direct2D 悬浮候选窗（将鼠标停在候选词上即可体验悬停微操作条）".into())
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("实机 Direct2D 悬浮窗演示仅在 Windows 端可用".into())
    }
}

#[tauri::command]
async fn reset_default_settings(state: State<'_, AppState>) -> Result<XingYuSettings, String> {
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let saved = {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            let sync_url = core.settings.sync.server_url.clone();
            let ai_url = core.settings.ai.endpoint_url.clone();
            let ai_token = core.settings.ai.api_token.clone();
            core.settings = XingYuSettings::default();
            core.settings.sync.server_url = sync_url;
            core.settings.ai.endpoint_url = ai_url;
            core.settings.ai.api_token = ai_token;
            core.save_settings().map_err(|e| format!("恢复默认失败: {e}"))?;
            core.settings.clone()
        };
        let _ = send_pipe_command(7);
        Ok(saved)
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

#[tauri::command]
async fn install_extra_dict(
    state: State<'_, AppState>,
    dict_id: String,
) -> Result<(Vec<xingyu_core::extra_dicts::ExtraDictStatus>, XingYuSettings), String> {
    let data_dir = state.data_dir.clone();
    let core_arc = state.core.clone();
    let (spec, url, bytes, entries) = xingyu_core::extra_dicts::download_extra_dict_bytes(&dict_id).await?;
    let (list, settings) = tauri::async_runtime::spawn_blocking(move || {
        let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
        let prev_file = xingyu_core::extra_dicts::extra_dict_path(&data_dir, &dict_id)
            .map(|p| (p.clone(), p.exists(), std::fs::read(&p).ok()));
        let _ = xingyu_core::extra_dicts::write_extra_dict_bytes(&data_dir, spec, url, &bytes, entries)?;
        let prev_enabled = core.settings.dict.enabled_extra_dicts.clone();
        if !core.settings.dict.enabled_extra_dicts.iter().any(|x| x == &dict_id) {
            core.settings.dict.enabled_extra_dicts.push(dict_id);
        }
        if let Err(e) = core.save_settings() {
            core.settings.dict.enabled_extra_dicts = prev_enabled;
            if let Some((p, existed, prev_bytes)) = prev_file {
                if existed {
                    if let Some(b) = prev_bytes {
                        let _ = xingyu_core::settings::atomic_write_bytes(&p, &b);
                    }
                } else {
                    let _ = std::fs::remove_file(&p);
                }
            }
            return Err(format!("保存扩展词库配置失败: {e}"));
        }
        let use_ext = core.settings.dict.use_extended_dicts;
        let enabled = core.settings.dict.enabled_extra_dicts.clone();
        core.builtin.reload_extra_dicts(&data_dir, use_ext, &enabled);
        Ok::<_, String>((core.list_extra_dicts(), core.settings.clone()))
    })
    .await
    .map_err(|e| e.to_string())??;
    let _ = tauri::async_runtime::spawn_blocking(|| send_pipe_command(7)).await;
    Ok((list, settings))
}

#[tauri::command]
async fn remove_extra_dict(
    state: State<'_, AppState>,
    dict_id: String,
) -> Result<(Vec<xingyu_core::extra_dicts::ExtraDictStatus>, XingYuSettings), String> {
    let data_dir = state.data_dir.clone();
    let core_arc = state.core.clone();
    let (list, settings) = tauri::async_runtime::spawn_blocking(move || {
        let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
        let prev_enabled = core.settings.dict.enabled_extra_dicts.clone();
        core.settings.dict.enabled_extra_dicts.retain(|x| x != &dict_id);
        if let Err(e) = core.save_settings() {
            core.settings.dict.enabled_extra_dicts = prev_enabled;
            return Err(format!("保存扩展词库配置失败: {e}"));
        }
        if let Err(e) = xingyu_core::extra_dicts::remove_extra_dict(&data_dir, &dict_id) {
            core.settings.dict.enabled_extra_dicts = prev_enabled;
            let _ = core.save_settings();
            return Err(e);
        }
        let use_ext = core.settings.dict.use_extended_dicts;
        let enabled = core.settings.dict.enabled_extra_dicts.clone();
        core.builtin.reload_extra_dicts(&data_dir, use_ext, &enabled);
        Ok::<_, String>((core.list_extra_dicts(), core.settings.clone()))
    })
    .await
    .map_err(|e| e.to_string())??;
    let _ = tauri::async_runtime::spawn_blocking(|| send_pipe_command(7)).await;
    Ok((list, settings))
}

#[tauri::command]
async fn notify_ime_reload() -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(|| send_pipe_command(7))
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
    state: State<'_, AppState>,
    expected_version: String,
) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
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
        let verified_path = xingyu_core::updater::download_verified_windows_installer(
            cur,
            &info.installer_url,
            &info.installer_name,
            &info.expected_sha256,
            &updates_dir,
        )
        .await?;
        let launch_path = verified_path.clone();
        let expected_sha = info.expected_sha256.clone();
        tauri::async_runtime::spawn_blocking(move || {
            // WIN01: Hold a FILE_SHARE_READ-only handle verified directly by SHA-256 across ShellExecuteW
            // so no concurrent process can overwrite, rename, or delete the binary before launch.
            let _locked_guard =
                xingyu_core::updater::open_locked_verified_file(&launch_path, &expected_sha)?;
            launch_elevated_installer(&launch_path)
        })
        .await
        .map_err(|e| e.to_string())??;
        Ok(format!(
            "SHA-256 校验通过，已启动星语输入法 v{} 安装向导",
            info.latest_version
        ))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = state;
        Err("当前平台请通过对应应用商店更新".to_string())
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let data_dir = resolve_data_dir(app);
            let core = XingYuCore::open(&data_dir)
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
            let ai = core.ai_client();
            app.manage(AppState {
                core: Arc::new(Mutex::new(core)),
                ai,
                sync: Arc::new(SyncClient::new()),
                data_dir,
                cached_update: Mutex::new(None),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_bootstrap,
            save_settings,
            list_prefs,
            pin_word,
            delete_word,
            clear_pref,
            import_legacy_rime_prefs,
            auth_register,
            auth_login,
            auth_logout,
            auth_delete_account,
            get_account_summary,
            sync_now,
            test_ai_health,
            test_sync_health,
            launch_direct2d_demo,
            reset_default_settings,
            list_extra_dicts,
            install_extra_dict,
            remove_extra_dict,
            notify_ime_reload,
            check_app_update,
            download_and_launch_update,
        ])
        .run(tauri::generate_context!())
        .expect("error while running XingYu Studio");
}
