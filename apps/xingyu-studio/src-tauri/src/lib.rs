use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{Manager, State};
use xingyu_core::ai_client::{AiClient, AiHealthReport};
use xingyu_core::prefs::{CandidatePrefStore, PrefRecord};
use xingyu_core::settings::XingYuSettings;
use xingyu_core::skins::{builtin_skins, SkinPreset};
use xingyu_core::sync_client::{AuthSession, UserProfile};
use xingyu_core::updater::AppUpdateInfo;
use xingyu_core::XingYuCore;

pub struct AppState {
    pub core: Arc<Mutex<XingYuCore>>,
    pub ai: Arc<AiClient>,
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
pub struct MigrationOutcome {
    pub bootstrap: BootstrapState,
    pub reload_warning: Option<String>,
}

/// APP01-E: Structured save outcome distinguishing clean reload vs server not running vs reload failure!
#[derive(Debug, Clone, Serialize)]
pub struct SaveOutcome<T> {
    pub data: T,
    pub reload_status: &'static str,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PipeSendStatus {
    Ok,
    NotRunning,
    CommFailed,
}

#[cfg(target_os = "windows")]
fn send_pipe_command_detailed(msg_type: u32, timeout_ms: u32) -> PipeSendStatus {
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
        return if err == ERROR_FILE_NOT_FOUND {
            PipeSendStatus::NotRunning
        } else {
            PipeSendStatus::CommFailed
        };
    }
    let ev = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    if ev.is_null() {
        unsafe { CloseHandle(h) };
        return PipeSendStatus::CommFailed;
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
        return PipeSendStatus::CommFailed;
    }
    let ver = u32::from_le_bytes([resp[0], resp[1], resp[2], resp[3]]);
    let handled = u32::from_le_bytes([resp[4], resp[5], resp[6], resp[7]]);
    if ver == 2 && handled == 1 {
        PipeSendStatus::Ok
    } else {
        PipeSendStatus::CommFailed
    }
}

#[cfg(not(target_os = "windows"))]
fn send_pipe_command_detailed(_msg_type: u32, _timeout_ms: u32) -> PipeSendStatus {
    PipeSendStatus::NotRunning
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
        let (settings, prefs, session, sync_rev, device_id) = {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            // BAR03-B: Propagate disk reload/parse errors so corrupt disk settings are never silently masked!
            core.reload_from_disk_ex(false)
                .map_err(|e| format!("读取本地配置文件失败: {e}"))?;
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

/// BAR02 / BAR03-B / BAR03-C / APP01-E: Acquire cross-process settings lock, strictly reload latest disk settings
/// (aborting on read/parse error!), merge ONLY patched fields (whole-object replace on `skin_overrides`),
/// persist atomically, and return structured hot-reload status!
#[tauri::command]
async fn patch_settings(
    state: State<'_, AppState>,
    patch: serde_json::Value,
) -> Result<SaveOutcome<XingYuSettings>, String> {
    let core_arc = state.core.clone();
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let saved = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<XingYuSettings, String> {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            core.reload_from_disk_ex(false)
                .map_err(|e| format!("保存前读取本地配置失败（已中止以防覆盖）: {e}"))?;
            let mut merged_val = serde_json::to_value(&core.settings)
                .map_err(|e| format!("序列化当前设置失败: {e}"))?;
            deep_merge_json(&mut merged_val, patch);
            let merged: XingYuSettings = serde_json::from_value(merged_val)
                .map_err(|e| format!("合并设置字段失败: {e}"))?;
            core.settings = merged;
            core.save_settings().map_err(|e| format!("保存设置失败: {e}"))?;
            Ok(core.settings.clone())
        })?;
        let reload_status = notify_server_reload_status();
        Ok(SaveOutcome {
            data: saved,
            reload_status,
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
        let (settings, prefs, session, sync_rev, device_id) = {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            let migrated = core
                .migrate_legacy_session_to_local(merge)
                .map_err(|e| format!("迁移旧账号会话失败: {e}"))?;
            if !migrated {
                return Err("当前不存在待迁移的旧账号会话".into());
            }
            (
                core.settings.clone(),
                core.prefs.active_records(),
                core.session.as_ref().map(SessionView::from),
                core.sync_rev,
                core.device_id.clone(),
            )
        };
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
    F: FnOnce(&mut CandidatePrefStore, &str) -> R,
{
    xingyu_core::settings::with_settings_lock(data_dir, || -> Result<(R, Vec<PrefRecord>), String> {
        let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
        let prefs_path = core.profile_dir().join("candidate_prefs.json");
        let mut fresh = CandidatePrefStore::load_strict(&prefs_path)
            .map_err(|e| format!("读取最新候选偏好失败（已中止以防覆盖）: {e}"))?;
        let dev = core.device_id.clone();
        let ret = op(&mut fresh, &dev);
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
            prefs.pin_top(&schema_id, &code, &word, 1, dev);
        })?;
        let reload_status = notify_server_reload_status();
        Ok(SaveOutcome {
            data: list,
            reload_status,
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
            prefs.delete_word(&schema_id, &code, &word, dev);
        })?;
        let reload_status = notify_server_reload_status();
        Ok(SaveOutcome {
            data: list,
            reload_status,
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
            prefs.clear_word(&schema_id, &code, &word, dev);
        })?;
        let reload_status = notify_server_reload_status();
        Ok(SaveOutcome {
            data: list,
            reload_status,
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
            prefs.import_legacy_rime_files(&rime_dir, dev)
        })?;
        let reload_status = notify_server_reload_status();
        Ok(SaveOutcome {
            data: (imported, list),
            reload_status,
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

#[tauri::command]
async fn test_ai_health(
    state: State<'_, AppState>,
    endpoint_url: String,
    api_token: String,
) -> Result<AiHealthReport, String> {
    Ok(state.ai.health_check(&endpoint_url, &api_token).await)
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
    tauri::async_runtime::spawn_blocking(move || -> Result<Option<String>, String> {
        let Some(dst) = open_windows_backup_dialog(true)? else {
            return Ok(None);
        };
        let json = {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            core.reload_from_disk_ex(false)
                .map_err(|e| format!("读取最新磁盘配置失败: {e}"))?;
            core.export_personal_backup_json("windows")?
        };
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
        let (rep, settings, prefs) = {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            core.reload_from_disk_ex(false)
                .map_err(|e| format!("读取最新磁盘配置失败: {e}"))?;
            let rep = core.import_personal_backup_json(&raw, replace_settings)?;
            (rep, core.settings.clone(), core.prefs.active_records())
        };
        let reload_status = notify_server_reload_status();
        Ok(Some(SaveOutcome {
            data: (rep, settings, prefs),
            reload_status,
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn reset_default_settings(state: State<'_, AppState>) -> Result<SaveOutcome<XingYuSettings>, String> {
    let core_arc = state.core.clone();
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // BAR03-D: Acquire cross-process settings lock, reload fresh disk state strictly, and preserve
        // personal custom_phrases + device AI/sync endpoint fields when restoring defaults!
        let saved = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<XingYuSettings, String> {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            core.reload_from_disk_ex(false)
                .map_err(|e| format!("恢复默认前读取本地配置失败: {e}"))?;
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
            core.save_settings().map_err(|e| format!("恢复默认失败: {e}"))?;
            Ok(core.settings.clone())
        })?;
        let reload_status = notify_server_reload_status();
        Ok(SaveOutcome {
            data: saved,
            reload_status,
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

/// D12b + N01: Reloads fresh disk settings (propagating errors!), verifies on-disk dict signature & settings
/// match before swapping `BuiltinEngine` maps, and rebuilds off-lock if a concurrent writer changed state!
fn sync_studio_extra_dicts_from_disk(
    core_arc: &std::sync::Arc<std::sync::Mutex<xingyu_core::XingYuCore>>,
    data_dir: &Path,
    mut prebuilt: Option<(bool, Vec<String>, BuiltExtraMaps)>,
) -> Result<(Vec<xingyu_core::extra_dicts::ExtraDictStatus>, XingYuSettings), String> {
    for _ in 0..3 {
        let next_build_target = {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            core.reload_from_disk_ex(false)
                .map_err(|e| format!("读取最新配置失败: {e}"))?;
            let u_ext = core.settings.dict.use_extended_dicts;
            let en_ids = core.settings.dict.enabled_extra_dicts.clone();
            let live_sig = xingyu_core::builtin_engine::BuiltinEngine::compute_extra_dicts_sig(
                data_dir, u_ext, &en_ids,
            );
            if live_sig == core.builtin.loaded_extra_sig() {
                return Ok((core.list_extra_dicts(), core.settings.clone()));
            }
            if let Some((bu, ben, maps)) = prebuilt.take() {
                if bu == u_ext && ben == en_ids && maps.0 == live_sig {
                    let old = core
                        .builtin
                        .swap_extra_dict_maps(maps.0, maps.1, maps.2);
                    let res = (core.list_extra_dicts(), core.settings.clone());
                    drop(core);
                    drop(old);
                    return Ok(res);
                }
            }
            (u_ext, en_ids)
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
    let (_spec, _url, bytes, _entries) = xingyu_core::extra_dicts::download_extra_dict_bytes(&dict_id).await?;
    let (list, settings) = tauri::async_runtime::spawn_blocking(move || -> Result<_, String> {
        let fallback = studio_safe_fallback_settings(&core_arc, &data_dir)?;
        let tx = xingyu_core::extra_dicts::commit_dict_tx_on_disk(
            &data_dir, &dict_id, &bytes, false, &fallback,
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
                let rb_note = match tx.rollback_conditional_on_disk(&data_dir) {
                    Ok(_) => match sync_studio_extra_dicts_from_disk(&core_arc, &data_dir, None) {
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
        ) {
            Ok(v) => Ok(v),
            Err(e) => {
                // D12b: If post-build sync/reload fails, execute conditional rollback & re-sync cleanly!
                let rb_note = match tx.rollback_conditional_on_disk(&data_dir) {
                    Ok(_) => match sync_studio_extra_dicts_from_disk(&core_arc, &data_dir, None) {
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

        let data_dir = state.data_dir.clone();
        let core_arc = state.core.clone();
        let (status, list, settings) =
            tauri::async_runtime::spawn_blocking(move || -> Result<_, String> {
                let fallback = studio_safe_fallback_settings(&core_arc, &data_dir)?;
                // D09 + D10 + D11 + D12b: Pure-disk atomic commit + fallible index build + conditional rollback!
                let tx = xingyu_core::extra_dicts::commit_dict_tx_on_disk(
                    &data_dir, &dict_id, &bytes, true, &fallback,
                )?;
                let built = match xingyu_core::builtin_engine::BuiltinEngine::build_extra_dict_maps(
                    &data_dir,
                    tx.updated_use_extended,
                    &tx.updated_enabled_ids,
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        let rb_note = match tx.rollback_conditional_on_disk(&data_dir) {
                            Ok(_) => {
                                match sync_studio_extra_dicts_from_disk(&core_arc, &data_dir, None)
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
                let (list, settings) = match sync_studio_extra_dicts_from_disk(
                    &core_arc,
                    &data_dir,
                    Some((
                        tx.updated_use_extended,
                        tx.updated_enabled_ids.clone(),
                        built,
                    )),
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        // D12b: Roll back committed custom dict & forced master switch if post-build sync fails!
                        let rb_note = match tx.rollback_conditional_on_disk(&data_dir) {
                            Ok(_) => {
                                match sync_studio_extra_dicts_from_disk(&core_arc, &data_dir, None)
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
                let size_bytes = bytes.len() as u64;
                let status = list
                    .iter()
                    .find(|d| d.id == dict_id)
                    .cloned()
                    .unwrap_or_else(|| xingyu_core::extra_dicts::ExtraDictStatus {
                        id: dict_id.clone(),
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
                        enabled: settings.dict.use_extended_dicts
                            && settings.dict.enabled_extra_dicts.iter().any(|x| x == &dict_id),
                        size_bytes,
                        entry_count: entries,
                        loaded_entries: 0,
                        truncated: false,
                        source: "custom".to_string(),
                        license: "本地导入".to_string(),
                        is_custom: true,
                    });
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
    let (list, settings) = tauri::async_runtime::spawn_blocking(move || -> Result<_, String> {
        // N01 + D11: Pure-disk removal via `remove_dict_tx_on_disk` (ZERO `core_arc.lock()` inside `with_settings_lock`),
        // then fallible off-lock rebuild & verified swap!
        let fallback = studio_safe_fallback_settings(&core_arc, &data_dir)?;
        let _ = xingyu_core::extra_dicts::remove_dict_tx_on_disk(&data_dir, &dict_id, &fallback)?;
        sync_studio_extra_dicts_from_disk(&core_arc, &data_dir, None)
    })
    .await
    .map_err(|e| e.to_string())??;
    let reload_status = tauri::async_runtime::spawn_blocking(notify_server_reload_status)
        .await
        .map_err(|e| e.to_string())?;
    Ok(SaveOutcome {
        data: (list, settings),
        reload_status,
    })
}

#[tauri::command]
async fn notify_ime_reload() -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(|| send_pipe_command(7))
        .await
        .map_err(|e| e.to_string())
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

#[tauri::command]
async fn get_self_evolution_stats(
    state: State<'_, AppState>,
) -> Result<xingyu_core::evolution::SelfEvolutionStats, String> {
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // Flush any live XingYuServer in-memory learning first, then reload strictly from disk so Studio shows live stats!
        let _ = send_pipe_command_detailed(18, 5_000);
        let mut core = core_arc.lock().map_err(|_| "核心引擎锁异常".to_string())?;
        let _ = core.builtin_replace_user_freq_from_disk();
        Ok(core.self_evolution_stats())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn forget_learned_word(
    state: State<'_, AppState>,
    word: String,
) -> Result<SaveOutcome<xingyu_core::evolution::SelfEvolutionStats>, String> {
    let core_arc = state.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if send_pipe_command_detailed(18, 5_000) == PipeSendStatus::CommFailed {
            return Err("无法与正在运行的星语服务同步词频，请稍后重试".to_string());
        }
        let stats = {
            let mut core = core_arc.lock().map_err(|_| "核心引擎锁异常".to_string())?;
            core.builtin_replace_user_freq_from_disk()?;
            core.forget_learned_word(&word)?;
            core.self_evolution_stats()
        };
        let reload_status = match send_pipe_command_detailed(22, 10_000) {
            PipeSendStatus::Ok => "ok",
            PipeSendStatus::NotRunning => "not_running",
            PipeSendStatus::CommFailed => "failed",
        };
        Ok(SaveOutcome {
            data: stats,
            reload_status,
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
    tauri::async_runtime::spawn_blocking(move || {
        if send_pipe_command_detailed(18, 5_000) == PipeSendStatus::CommFailed {
            return Err("无法与正在运行的星语服务同步词频，请稍后重试".to_string());
        }
        let stats = {
            let mut core = core_arc.lock().map_err(|_| "核心引擎锁异常".to_string())?;
            core.clear_all_learned_data()?;
            core.self_evolution_stats()
        };
        let reload_status = match send_pipe_command_detailed(22, 10_000) {
            PipeSendStatus::Ok => "ok",
            PipeSendStatus::NotRunning => "not_running",
            PipeSendStatus::CommFailed => "failed",
        };
        Ok(SaveOutcome {
            data: stats,
            reload_status,
        })
    })
    .await
    .map_err(|e| e.to_string())?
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
                data_dir,
                cached_update: Mutex::new(None),
            });
            Ok(())
        })
        // DOC01-B: Desktop Studio is strictly local-only (zero online account login/sync command registrations;
        // keeps ONLY local legacy session migration + opt-in AI health check).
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
            launch_direct2d_demo,
            reset_default_settings,
            list_extra_dicts,
            install_extra_dict,
            pick_and_import_custom_dict,
            remove_extra_dict,
            notify_ime_reload,
            ping_ime_server,
            check_app_update,
            download_and_launch_update,
            get_self_evolution_stats,
            forget_learned_word,
            clear_learned_data,
        ])
        .run(tauri::generate_context!())
        .expect("error while running XingYu Studio");
}
