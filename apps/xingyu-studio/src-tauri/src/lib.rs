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

#[tauri::command]
async fn install_extra_dict(
    state: State<'_, AppState>,
    dict_id: String,
) -> Result<SaveOutcome<(Vec<xingyu_core::extra_dicts::ExtraDictStatus>, XingYuSettings)>, String> {
    let data_dir = state.data_dir.clone();
    let core_arc = state.core.clone();
    let (spec, url, bytes, entries) = xingyu_core::extra_dicts::download_extra_dict_bytes(&dict_id).await?;
    let (list, settings) = tauri::async_runtime::spawn_blocking(move || {
        // BAR03-E: Serialize with cross-process settings lock and reload fresh disk settings BEFORE updating enabled_extra_dicts!
        xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            core.reload_from_disk_ex(false)
                .map_err(|e| format!("读取最新配置失败: {e}"))?;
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
            Ok((core.list_extra_dicts(), core.settings.clone()))
        })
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
async fn remove_extra_dict(
    state: State<'_, AppState>,
    dict_id: String,
) -> Result<SaveOutcome<(Vec<xingyu_core::extra_dicts::ExtraDictStatus>, XingYuSettings)>, String> {
    let data_dir = state.data_dir.clone();
    let core_arc = state.core.clone();
    let (list, settings) = tauri::async_runtime::spawn_blocking(move || {
        // BAR03-E: Reload fresh disk settings under cross-process settings lock before updating enabled_extra_dicts!
        xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<_, String> {
            let mut core = core_arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
            core.reload_from_disk_ex(false)
                .map_err(|e| format!("读取最新配置失败: {e}"))?;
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
            Ok((core.list_extra_dicts(), core.settings.clone()))
        })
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
            test_ai_health,
            launch_direct2d_demo,
            reset_default_settings,
            list_extra_dicts,
            install_extra_dict,
            remove_extra_dict,
            notify_ime_reload,
            ping_ime_server,
            check_app_update,
            download_and_launch_update,
        ])
        .run(tauri::generate_context!())
        .expect("error while running XingYu Studio");
}
