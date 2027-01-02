#[cfg(target_os = "android")]
mod android_jni;

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::ops::{Deref, DerefMut};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use xingyu_core::prefs::MAX_PIN_SLOT;
use xingyu_core::rime_engine::CompositionSnapshot;
use xingyu_core::settings::XingYuSettings;
use xingyu_core::{
    ScopedSyncCursor, WakeCallbackFn, XingYuCore, save_scoped_sync_cursor,
};

/// Typed FFI hot-path response struct — serializes directly to JSON without allocating an
/// intermediate `serde_json::Value` BTreeMap DOM on every keystroke!
/// FFI01: Preserve `commit: null` serialization to stay 100% compatible with existing JSON consumers.
#[derive(serde::Serialize)]
struct KeyReply<'a> {
    handled: bool,
    commit: Option<String>,
    revision: u64,
    shift_switch: bool,
    cn_en_switch: &'a str,
    snapshot: Option<CompositionSnapshot>,
}

#[derive(serde::Serialize)]
struct ActionReply<'a> {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    revision: u64,
    shift_switch: bool,
    cn_en_switch: &'a str,
    snapshot: Option<CompositionSnapshot>,
}

/// Opaque C handle type. Internally stores a monotonic registry ID backed by Arc<Mutex<HandleSlot>>
/// so concurrent async/network FFI calls can NEVER hit use-after-free or mutate disk state after close (A02/AUTH01).
pub struct XingYuHandle {
    _private: [u8; 0],
}

struct HandleSlot {
    closed: bool,
    extra_dicts_suppressed: bool,
    core: XingYuCore,
}

#[cfg(target_os = "ios")]
fn ios_has_extra_dict_headroom() -> bool {
    unsafe extern "C" {
        fn os_proc_available_memory() -> usize;
    }
    let avail = unsafe { os_proc_available_memory() };
    // Fail-open when simulator/platform returns 0; on real iOS Keyboard Extensions (~48-60 MiB ceiling)
    // require >= 22 MiB free headroom before inflating ExtraDictStore to stay proactively Jetsam-safe!
    avail == 0 || avail >= 22 * 1024 * 1024
}

struct RegistryEntry {
    slot: Arc<Mutex<HandleSlot>>,
    closed_atomic: Arc<std::sync::atomic::AtomicBool>,
}

impl Deref for HandleSlot {
    type Target = XingYuCore;
    fn deref(&self) -> &Self::Target {
        &self.core
    }
}

impl DerefMut for HandleSlot {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.core
    }
}

static NEXT_HANDLE_ID: AtomicUsize = AtomicUsize::new(1);
static HANDLE_REGISTRY: OnceLock<Mutex<HashMap<usize, RegistryEntry>>> = OnceLock::new();
/// LOCK02: Serializes extra-dict disk installs/removals OUTSIDE the core mutex so large writes/sync_all never stall keystrokes!
static EXTRA_DICT_IO_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static EXTRA_STAGE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn extra_dict_io_lock() -> &'static Mutex<()> {
    EXTRA_DICT_IO_LOCK.get_or_init(|| Mutex::new(()))
}

#[derive(Debug)]
enum ReloadExtraOutcome {
    Applied,
    Superseded,
    Failed,
}

/// DICT01 + DICT02 + LOCK01 + AND08 + D12: Unified off-lock extra-dict builder distinguishing
/// `Applied`, `Superseded` (newer epoch / handle closed), and real `Failed(io_err)`.
fn reload_extra_dicts_off_lock_ex(
    arc: &Arc<Mutex<HandleSlot>>,
    expected_epoch: Option<u64>,
) -> ReloadExtraOutcome {
    for _ in 0..2 {
        let (data_dir, use_ext, enabled, epoch, loaded_sig) = {
            let Ok(core) = arc.lock() else {
                return ReloadExtraOutcome::Failed;
            };
            if core.closed {
                return ReloadExtraOutcome::Superseded;
            }
            if core.extra_dicts_suppressed || core.has_rime_attached() {
                // PERF-MEM / IOS-JETSAM: Respect low-memory suppression (prevents reloadSettings()
                // from re-inflating extra dicts before dropExtraDicts()) and skip duplicate maps when librime is attached.
                return ReloadExtraOutcome::Applied;
            }
            if let Some(want) = expected_epoch {
                if core.extra_dict_epoch != want {
                    return ReloadExtraOutcome::Superseded;
                }
            }
            (
                core.data_dir.clone(),
                core.settings.dict.use_extended_dicts,
                core.settings.dict.enabled_extra_dicts.clone(),
                core.extra_dict_epoch,
                core.builtin.loaded_extra_sig().to_string(),
            )
        };
        let live_sig = xingyu_core::builtin_engine::BuiltinEngine::compute_extra_dicts_sig(
            &data_dir,
            use_ext,
            &enabled,
        );
        if live_sig == loaded_sig {
            return ReloadExtraOutcome::Applied;
        }
        // R1 + R2: Helper to drop extra dicts + stats + invalidate stale candidate history & wake UI off-lock.
        let evict_extra_and_wake = || {
            let dropped = {
                if let Ok(mut core) = arc.lock() {
                    if !core.closed && core.extra_dict_epoch == epoch {
                        let res = core.drop_extra_dicts_memory();
                        core.clamp_builtin_page();
                        res
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            if let Some((old_maps, wake_cb, rev)) = dropped {
                drop(old_maps);
                wake_cb.fire(rev);
            }
        };
        #[cfg(target_os = "ios")]
        if !ios_has_extra_dict_headroom() {
            evict_extra_and_wake();
            return ReloadExtraOutcome::Applied;
        }
        // MOBILE-MEM + R2: On iOS/Android drop the previous ExtraDictStore off-lock BEFORE building the new one
        // so mobile processes never hold 2x ExtraDictStore in dirty RAM simultaneously, while bumping revision
        // and clearing displayed_history so concurrent select_candidate_rev never resolves stale indices!
        #[cfg(any(target_os = "ios", target_os = "android"))]
        let pre_dropped = {
            let old_to_free = {
                if let Ok(mut core) = arc.lock() {
                    if !core.closed && !core.extra_dicts_suppressed && core.extra_dict_epoch == epoch {
                        let old = core.builtin.clear_extra_dicts_maps_keep_stats();
                        if old.is_some() {
                            core.clamp_builtin_page();
                            core.clear_displayed_history();
                            core.bump_revision();
                        }
                        old
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            let did_drop = old_to_free.is_some();
            drop(old_to_free);
            did_drop
        };
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        let pre_dropped = false;
        #[cfg(target_os = "ios")]
        if !ios_has_extra_dict_headroom() {
            evict_extra_and_wake();
            return ReloadExtraOutcome::Applied;
        }
        let (built_sig, store, stats) =
            match xingyu_core::builtin_engine::BuiltinEngine::build_extra_dict_maps(
                &data_dir,
                use_ext,
                &enabled,
            ) {
                Ok(v) => v,
                Err(_) => {
                    if pre_dropped {
                        evict_extra_and_wake();
                    }
                    return ReloadExtraOutcome::Failed;
                }
            };
        let outcome = {
            let Ok(mut core) = arc.lock() else {
                return ReloadExtraOutcome::Failed;
            };
            if core.closed
                || core.extra_dicts_suppressed
                || core.has_rime_attached()
                || core.extra_dict_epoch != epoch
                || core.settings.dict.use_extended_dicts != use_ext
                || core.settings.dict.enabled_extra_dicts != enabled
            {
                return ReloadExtraOutcome::Superseded;
            }
            let current_sig = xingyu_core::builtin_engine::BuiltinEngine::compute_extra_dicts_sig(
                &data_dir,
                core.settings.dict.use_extended_dicts,
                &core.settings.dict.enabled_extra_dicts,
            );
            if current_sig != built_sig {
                None
            } else {
                let old = core.builtin.swap_extra_dict_maps(built_sig, store, stats);
                core.clamp_builtin_page();
                core.clear_displayed_history();
                core.bump_revision();
                Some(old)
            }
        };
        if let Some(old_maps) = outcome {
            drop(old_maps);
            return ReloadExtraOutcome::Applied;
        }
    }
    ReloadExtraOutcome::Failed
}

fn reload_extra_dicts_off_lock(
    arc: &Arc<Mutex<HandleSlot>>,
    expected_epoch: Option<u64>,
) -> bool {
    matches!(
        reload_extra_dicts_off_lock_ex(arc, expected_epoch),
        ReloadExtraOutcome::Applied
    )
}

fn registry() -> &'static Mutex<HashMap<usize, RegistryEntry>> {
    HANDLE_REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lookup_handle(handle: *mut XingYuHandle) -> Option<Arc<Mutex<HandleSlot>>> {
    let id = handle as usize;
    if id == 0 {
        return None;
    }
    registry().lock().ok()?.get(&id).map(|e| e.slot.clone())
}

fn lookup_handle_with_closed(
    handle: *mut XingYuHandle,
) -> Option<(Arc<Mutex<HandleSlot>>, Arc<std::sync::atomic::AtomicBool>)> {
    let id = handle as usize;
    if id == 0 {
        return None;
    }
    registry()
        .lock()
        .ok()?
        .get(&id)
        .map(|e| (e.slot.clone(), e.closed_atomic.clone()))
}

fn to_c_json<T: serde::Serialize + ?Sized>(val: &T) -> *mut c_char {
    let s = serde_json::to_string(val).unwrap_or_else(|_| "{}".into());
    CString::new(s).map(|c| c.into_raw()).unwrap_or(ptr::null_mut())
}

fn cstr_arg<'a>(p: *const c_char) -> &'a str {
    if p.is_null() {
        ""
    } else {
        unsafe { CStr::from_ptr(p) }.to_str().unwrap_or("")
    }
}

fn ffi_ptr<F: FnOnce() -> *mut c_char>(f: F) -> *mut c_char {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(ptr::null_mut())
}

fn ffi_int<F: FnOnce() -> c_int>(f: F) -> c_int {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
            drop(CString::from_raw(ptr))
        }));
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_open(data_dir_utf8: *const c_char) -> *mut XingYuHandle {
    xingyu_open_ex(data_dir_utf8, 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_open_ex(
    data_dir_utf8: *const c_char,
    defer_extra_dicts: c_int,
) -> *mut XingYuHandle {
    catch_unwind(AssertUnwindSafe(|| {
        let dir = cstr_arg(data_dir_utf8);
        if dir.is_empty() {
            return ptr::null_mut();
        }
        let load_now = defer_extra_dicts == 0;
        #[cfg(target_os = "ios")]
        let load_now = load_now && ios_has_extra_dict_headroom();
        match XingYuCore::open_with_extra_dicts(Path::new(dir), load_now) {
            Ok(core) => {
                let id = NEXT_HANDLE_ID.fetch_add(1, Ordering::Relaxed);
                let slot = Arc::new(Mutex::new(HandleSlot {
                    closed: false,
                    extra_dicts_suppressed: false,
                    core,
                }));
                let closed_atomic = Arc::new(std::sync::atomic::AtomicBool::new(false));
                if let Ok(mut map) = registry().lock() {
                    map.insert(
                        id,
                        RegistryEntry {
                            slot,
                            closed_atomic,
                        },
                    );
                    return id as *mut XingYuHandle;
                }
                ptr::null_mut()
            }
            Err(_) => ptr::null_mut(),
        }
    }))
    .unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_set_extra_dicts_suppressed(
    handle: *mut XingYuHandle,
    suppressed: c_int,
) -> c_int {
    ffi_int(|| {
        let Some(arc) = lookup_handle(handle) else {
            return 0;
        };
        let dropped = {
            let Ok(mut slot) = arc.lock() else {
                return 0;
            };
            if slot.closed {
                return 0;
            }
            slot.extra_dicts_suppressed = suppressed != 0;
            if suppressed != 0 {
                let res = slot.drop_extra_dicts_memory();
                slot.clamp_builtin_page();
                res
            } else {
                None
            }
        };
        if let Some((old_maps, wake_cb, rev)) = dropped {
            drop(old_maps);
            wake_cb.fire(rev);
        }
        1
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_close(handle: *mut XingYuHandle) {
    let id = handle as usize;
    if id != 0 {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let removed = registry().lock().ok().and_then(|mut map| map.remove(&id));
            if let Some(entry) = removed {
                // A12: Set atomic closed flag FIRST before anything else so any racing voice start
                // rejects atomically BEFORE opening the microphone!
                entry
                    .closed_atomic
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                let arc = entry.slot;
                // A03 / AUTH01: Mark closed & flush under lock, then DROP core lock BEFORE draining wake callback!
                let wake = {
                    if let Ok(mut slot) = arc.lock() {
                        slot.closed = true;
                        let _ = slot.builtin.flush_user_freq();
                        Some(slot.wake_registry())
                    } else {
                        None
                    }
                };
                // A12: Cancel any voice capture owned by this handle (acquires capture_op_lock to drain races!)
                xingyu_core::voice_asr::cancel_voice_capture_for_owner_and_id(
                    Some(id as u64),
                    None,
                );
                if let Some(w) = wake {
                    w.close_and_drain();
                }
                // D07: Drain any in-flight extra/custom dict disk write holding `extra_dict_io_lock()`
                // BEFORE `xingyu_close` returns (once `slot.closed = true`, no new write can enter).
                {
                    let _io_drain = extra_dict_io_lock()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                }
                drop(arc);
            }
        }));
    }
}

/// Pre-warms static `OnceLock` lexicon, `LmStore`, and `NeuralReranker` tables off the keystroke path
/// so the very first keystroke after server startup never pays cold lazy-init latency.
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_warmup_static_models() {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        xingyu_core::builtin_engine::warmup_static_models();
    }));
}

static RIME_ATTACH_SERIAL: OnceLock<Mutex<()>> = OnceLock::new();

fn attach_rime_off_lock(
    arc: &Arc<Mutex<HandleSlot>>,
    dll: PathBuf,
    shared: PathBuf,
    user: PathBuf,
) -> bool {
    let _serial = RIME_ATTACH_SERIAL
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    {
        let Ok(mut core) = arc.lock() else {
            return false;
        };
        if core.closed {
            return false;
        }
        core.begin_rime_attach();
    }
    struct AttachResetGuard {
        arc: Arc<Mutex<HandleSlot>>,
        dll: PathBuf,
        shared: PathBuf,
        user: PathBuf,
        completed: bool,
    }
    impl Drop for AttachResetGuard {
        fn drop(&mut self) {
            if !self.completed {
                if let Ok(mut core) = self.arc.lock() {
                    core.abort_rime_attach(
                        self.dll.clone(),
                        self.shared.clone(),
                        self.user.clone(),
                    );
                }
            }
        }
    }
    let mut guard = AttachResetGuard {
        arc: Arc::clone(arc),
        dll: dll.clone(),
        shared: shared.clone(),
        user: user.clone(),
        completed: false,
    };

    for attempt in 0..4 {
        // Lock order strictly matches extra_dict mutations: extra_dict_io_lock -> arc.lock() (D07 safe!)
        let (data_dir, snapshot_settings, snapshot_epoch, prep) = {
            let _io = extra_dict_io_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let (data_dir, snapshot_settings, snapshot_epoch) = {
                let Ok(core) = arc.lock() else {
                    return false;
                };
                if core.closed {
                    return false;
                }
                core.rime_attach_inputs()
            };
            let prep = match xingyu_core::schema_compiler::prepare_rime_user_config_with_extras(
                &user,
                &snapshot_settings,
                Some(&data_dir),
                Some(&shared),
            ) {
                Ok(p) => p,
                Err(_) => return false,
            };
            (data_dir, snapshot_settings, snapshot_epoch, prep)
        };

        let prepared = match XingYuCore::init_rime_engine_off_lock(
            &data_dir, &dll, &shared, &user, &prep,
        ) {
            Ok(p) => p,
            Err(_) => return false,
        };

        enum InstallDecision {
            Installed(Option<xingyu_core::builtin_engine::ExtraDictStore>),
            Closed(xingyu_core::PreparedRimeAttach),
            Retry(xingyu_core::PreparedRimeAttach),
            DriftExhausted(xingyu_core::PreparedRimeAttach),
        }
        let decision = {
            let Ok(mut core) = arc.lock() else {
                drop(prepared);
                return false;
            };
            if core.closed {
                InstallDecision::Closed(prepared)
            } else if core.rime_settings_changed_since(snapshot_epoch, &snapshot_settings) {
                if attempt < 3 {
                    InstallDecision::Retry(prepared)
                } else {
                    // R2-03: Never install a stale prepared Rime engine on final retry mismatch; abort cleanly so
                    // Builtin continues serving and the next reload re-attaches with settled settings.
                    InstallDecision::DriftExhausted(prepared)
                }
            } else {
                let old_extra = core.finish_rime_attach(prepared);
                InstallDecision::Installed(old_extra)
            }
        };
        match decision {
            InstallDecision::Installed(old_extra) => {
                // R2-03: Drop ~180 MB old Builtin extra-dict maps strictly OFF-LOCK!
                drop(old_extra);
                guard.completed = true;
                return true;
            }
            InstallDecision::Closed(stale) => {
                drop(stale);
                return false;
            }
            InstallDecision::DriftExhausted(stale) => {
                drop(stale);
                return false;
            }
            InstallDecision::Retry(stale) => {
                drop(stale);
            }
        }
    }
    false
}

/// UP04 + PERF-RELOAD + R2-01 + R2-02 + R3-01: Atomically evaluates cold Rime redeploy/reattach inside
/// `reload_from_disk_deferrable` on the exact loaded `new_settings` (zero TOCTOU, zero torn Rime state on error),
/// then runs any heavy Rime compilation or Builtin extra-dict parsing strictly OFF-LOCK!
fn reload_settings_off_lock_inner(arc: &Arc<Mutex<HandleSlot>>) -> Result<(), String> {
    let (reload_epoch, claimed_redeploy_paths) = {
        let Ok(mut core) = arc.lock() else {
            return Err("引擎锁异常".into());
        };
        if core.closed {
            return Err("引擎句柄已关闭".into());
        }
        let claimed = core.reload_from_disk_deferrable(false, true)?;
        (core.extra_dict_epoch, claimed)
    };

    if let Some((dll, shared, user)) = claimed_redeploy_paths {
        let arc_bg = Arc::clone(arc);
        let dll_bg = dll.clone();
        let shared_bg = shared.clone();
        let user_bg = user.clone();
        if let Err(e) = std::thread::Builder::new()
            .name("xy-rime-redeploy".into())
            .spawn(move || {
                // RIME04: If background Rime redeploy fails, log clearly, reload Builtin extra dicts so
                // Builtin stays 100% functional, and notify host wake callback to refresh engine state!
                if !attach_rime_off_lock(&arc_bg, dll_bg, shared_bg, user_bg) {
                    eprintln!(
                        "[XingYuFFI] background Rime attach/redeploy failed; keeping Builtin engine active with extra dicts"
                    );
                    if matches!(
                        reload_extra_dicts_off_lock_ex(&arc_bg, None),
                        ReloadExtraOutcome::Failed
                    ) {
                        eprintln!(
                            "[XingYuFFI] warning: Builtin extra-dict recovery after background Rime failure also failed"
                        );
                    }
                    let wake = arc_bg
                        .lock()
                        .ok()
                        .map(|core| (core.wake_registry(), core.bump_revision()));
                    if let Some((wake_cb, rev)) = wake {
                        wake_cb.fire(rev);
                    }
                }
            })
        {
            // R2-01 + R3-01: Abort attaching state AND reload Builtin extra dicts so typing stays seamless!
            if let Ok(mut core) = arc.lock() {
                core.abort_rime_attach(dll, shared, user);
            }
            let _ = reload_extra_dicts_off_lock_ex(arc, Some(reload_epoch));
            return Err(format!("启动后台词库编译线程失败: {e}"));
        }
        // RIME04: Load Builtin extra dicts off-lock for seamless typing during background Rime deploy,
        // propagating any synchronous recovery failure honestly instead of swallowing it!
        return match reload_extra_dicts_off_lock_ex(arc, Some(reload_epoch)) {
            ReloadExtraOutcome::Applied | ReloadExtraOutcome::Superseded => Ok(()),
            ReloadExtraOutcome::Failed => Err("后台重载扩展词库索引失败".into()),
        };
    }

    match reload_extra_dicts_off_lock_ex(arc, Some(reload_epoch)) {
        ReloadExtraOutcome::Applied | ReloadExtraOutcome::Superseded => Ok(()),
        ReloadExtraOutcome::Failed => Err("后台重载扩展词库索引失败".into()),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_attach_rime(
    handle: *mut XingYuHandle,
    dll_path: *const c_char,
    shared_dir: *const c_char,
    user_dir: *const c_char,
) -> c_int {
    ffi_int(|| {
        let Some(arc) = lookup_handle(handle) else {
            return 0;
        };
        let dll = PathBuf::from(cstr_arg(dll_path));
        let shared = PathBuf::from(cstr_arg(shared_dir));
        let user = PathBuf::from(cstr_arg(user_dir));
        if attach_rime_off_lock(&arc, dll, shared, user) {
            1
        } else {
            0
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_reload_settings(handle: *mut XingYuHandle) -> c_int {
    ffi_int(|| {
        let Some(arc) = lookup_handle(handle) else {
            return 0;
        };
        if reload_settings_off_lock_inner(&arc).is_ok() {
            1
        } else {
            0
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_set_wake_callback(
    handle: *mut XingYuHandle,
    cb: Option<WakeCallbackFn>,
    userdata: *mut c_void,
) -> c_int {
    ffi_int(|| {
        let Some(arc) = lookup_handle(handle) else {
            return 0;
        };
        // A03: Clone WakeRegistry under lock, then RELEASE core lock BEFORE waiting for callback drain!
        let wake = {
            let Ok(slot) = arc.lock() else {
                return 0;
            };
            if slot.closed {
                return 0;
            }
            slot.wake_registry()
        };
        wake.set(cb.map(|f| (f, userdata as usize)));
        1
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_flush_user_freq(handle: *mut XingYuHandle) -> c_int {
    ffi_int(|| {
        let Some(arc) = lookup_handle(handle) else {
            return 0;
        };
        let Ok(mut core) = arc.lock() else {
            return 0;
        };
        if core.closed {
            return 0;
        }
        if core.builtin.flush_user_freq().is_ok() { 1 } else { 0 }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_set_ephemeral_mode(handle: *mut XingYuHandle, enabled: c_int) -> c_int {
    ffi_int(|| {
        let Some(arc) = lookup_handle(handle) else {
            return 0;
        };
        let Ok(mut core) = arc.lock() else {
            return 0;
        };
        if core.closed {
            return 0;
        }
        core.set_ephemeral_no_learn(enabled != 0);
        1
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_set_mobile_en_composing(handle: *mut XingYuHandle, enabled: c_int) -> c_int {
    ffi_int(|| {
        let Some(arc) = lookup_handle(handle) else {
            return 0;
        };
        let Ok(mut core) = arc.lock() else {
            return 0;
        };
        if core.closed {
            return 0;
        }
        core.set_mobile_en_composing(enabled != 0);
        1
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_ja_input_kana(
    handle: *mut XingYuHandle,
    kana_utf8: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(mut core) = arc.lock() else {
            return ptr::null_mut();
        };
        if core.closed {
            return ptr::null_mut();
        }
        let kana = cstr_arg(kana_utf8);
        let ok = core.ja_input_kana(kana);
        let (rev, snap) = core.snapshot_atomic();
        to_c_json(&ActionReply {
            ok,
            error: None,
            revision: rev,
            shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
            cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
            snapshot: snap,
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_ja_toggle_dakuten(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(mut core) = arc.lock() else {
            return ptr::null_mut();
        };
        if core.closed {
            return ptr::null_mut();
        }
        let ok = core.ja_toggle_dakuten();
        let (rev, snap) = core.snapshot_atomic();
        to_c_json(&ActionReply {
            ok,
            error: None,
            revision: rev,
            shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
            cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
            snapshot: snap,
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_en_undo_autocorrect(handle: *mut XingYuHandle) -> *mut c_char {
    #[derive(serde::Serialize)]
    struct EnUndoReply {
        ok: bool,
        delete_chars: usize,
        restored: String,
        revision: u64,
        snapshot: Option<xingyu_core::rime_engine::CompositionSnapshot>,
    }
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(mut core) = arc.lock() else {
            return ptr::null_mut();
        };
        if core.closed {
            return ptr::null_mut();
        }
        let res = core.en_undo_autocorrect();
        let (rev, snap) = core.snapshot_atomic();
        let (ok, delete_chars, restored) = match res {
            Some((n, s)) => (true, n, s),
            None => (false, 0, String::new()),
        };
        to_c_json(&EnUndoReply {
            ok,
            delete_chars,
            restored,
            revision: rev,
            snapshot: snap,
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_get_state_revision(handle: *mut XingYuHandle) -> u64 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(arc) = lookup_handle(handle) else {
            return 0;
        };
        let Ok(core) = arc.lock() else {
            return 0;
        };
        if core.closed {
            return 0;
        }
        core.state_revision()
    }))
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_focus_app(
    handle: *mut XingYuHandle,
    process_name_utf8: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(mut core) = arc.lock() else {
            return ptr::null_mut();
        };
        if core.closed {
            return ptr::null_mut();
        }
        core.focus_app(cstr_arg(process_name_utf8));
        let (rev, snap) = core.snapshot_atomic();
        to_c_json(&KeyReply {
            handled: true,
            commit: None,
            revision: rev,
            shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
            cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
            snapshot: snap,
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_set_host_draw_mode(
    handle: *mut XingYuHandle,
    host_draw: c_int,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(mut core) = arc.lock() else {
            return ptr::null_mut();
        };
        if core.closed {
            return ptr::null_mut();
        }
        if !core.set_host_draw_mode(host_draw != 0) {
            return ptr::null_mut();
        }
        let (rev, snap) = core.snapshot_atomic();
        to_c_json(&KeyReply {
            handled: true,
            commit: None,
            revision: rev,
            shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
            cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
            snapshot: snap,
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_shift_tap(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(mut core) = arc.lock() else {
            return ptr::null_mut();
        };
        if core.closed {
            return ptr::null_mut();
        }
        let commit = core.handle_shift_tap();
        let (rev, snap) = core.snapshot_atomic();
        to_c_json(&KeyReply {
            handled: true,
            commit,
            revision: rev,
            shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
            cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
            snapshot: snap,
        })
    })
}

/// A07: Ctrl-tap CN/EN handler honoring `shift_commit_ascii` when `cn_en_switch == "ctrl"`.
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_ctrl_tap(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(mut core) = arc.lock() else {
            return ptr::null_mut();
        };
        if core.closed {
            return ptr::null_mut();
        }
        let commit = core.handle_ctrl_tap();
        let (rev, snap) = core.snapshot_atomic();
        to_c_json(&KeyReply {
            handled: true,
            commit,
            revision: rev,
            shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
            cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
            snapshot: snap,
        })
    })
}

/// A21: Returns JSON summary of local self-evolution state (word count, bigrams, synthesized phrases, corrections, adapted apps).
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_get_self_evolution_stats_json(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(core) = arc.lock() else {
            return ptr::null_mut();
        };
        if core.closed {
            return ptr::null_mut();
        }
        to_c_json(&core.self_evolution_stats())
    })
}

/// A21: Forget a single learned word across user_freq, user_bigrams, and self-evolution tables.
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_forget_learned_word(
    handle: *mut XingYuHandle,
    word_utf8: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return to_c_json(&serde_json::json!({ "ok": false, "error": "invalid handle" }));
        };
        let Ok(mut core) = arc.lock() else {
            return to_c_json(&serde_json::json!({ "ok": false, "error": "lock poisoned" }));
        };
        if core.closed {
            return to_c_json(&serde_json::json!({ "ok": false, "error": "closed" }));
        }
        match core.forget_learned_word(cstr_arg(word_utf8)) {
            Ok(removed) => to_c_json(&serde_json::json!({ "ok": true, "removed": removed })),
            Err(e) => to_c_json(&serde_json::json!({ "ok": false, "error": e })),
        }
    })
}

/// A21: Clear all local self-evolution, word frequency, and bigram learning data for the active profile.
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_clear_learned_data(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return to_c_json(&serde_json::json!({ "ok": false, "error": "invalid handle" }));
        };
        let Ok(mut core) = arc.lock() else {
            return to_c_json(&serde_json::json!({ "ok": false, "error": "lock poisoned" }));
        };
        if core.closed {
            return to_c_json(&serde_json::json!({ "ok": false, "error": "closed" }));
        }
        match core.clear_all_learned_data() {
            Ok(()) => to_c_json(&serde_json::json!({ "ok": true })),
            Err(e) => to_c_json(&serde_json::json!({ "ok": false, "error": e })),
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_toggle_mode(handle: *mut XingYuHandle, mode_cmd: c_uint) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(mut core) = arc.lock() else {
            return ptr::null_mut();
        };
        if core.closed {
            return ptr::null_mut();
        }
        core.toggle_mode(mode_cmd);
        let (rev, snap) = core.snapshot_atomic();
        to_c_json(&KeyReply {
            handled: true,
            commit: None,
            revision: rev,
            shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
            cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
            snapshot: snap,
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_process_key_ex(
    handle: *mut XingYuHandle,
    keycode: c_int,
    mask: c_int,
    sensitive: c_int,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(mut core) = arc.lock() else {
            return ptr::null_mut();
        };
        if core.closed {
            return ptr::null_mut();
        }
        let (handled, commit) = core.process_key_mapped_ex(keycode, mask, sensitive != 0);
        let (rev, snap) = core.snapshot_atomic();
        to_c_json(&KeyReply {
            handled,
            commit,
            revision: rev,
            shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
            cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
            snapshot: snap,
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_process_key(
    handle: *mut XingYuHandle,
    keycode: c_int,
    mask: c_int,
) -> *mut c_char {
    xingyu_process_key_ex(handle, keycode, mask, 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_clear_composition(handle: *mut XingYuHandle) -> c_int {
    ffi_int(|| {
        let Some(arc) = lookup_handle(handle) else {
            return 0;
        };
        let Ok(mut core) = arc.lock() else {
            return 0;
        };
        if core.closed {
            return 0;
        }
        core.clear_composition_and_history();
        1
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_select_candidate_rev(
    handle: *mut XingYuHandle,
    index: c_int,
    expected_revision: u64,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(mut core) = arc.lock() else {
            return ptr::null_mut();
        };
        if core.closed {
            return ptr::null_mut();
        }
        let req_rev = if expected_revision > 0 {
            Some(expected_revision)
        } else {
            None
        };
        let prev_rev = core.state_revision();
        let commit = if index >= 0 {
            core.select_displayed_candidate_at_revision(index as usize, req_rev)
        } else {
            None
        };
        let (rev, snap) = core.snapshot_atomic();
        to_c_json(&KeyReply {
            handled: commit.is_some() || (index >= 0 && rev != prev_rev),
            commit,
            revision: rev,
            shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
            cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
            snapshot: snap,
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_select_candidate(
    handle: *mut XingYuHandle,
    index: c_int,
) -> *mut c_char {
    xingyu_select_candidate_rev(handle, index, 0)
}

/// Action on hovered/selected candidate: "pin" | "delete" | "up" | "down" | "reset" | "clear_word"
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_candidate_action(
    handle: *mut XingYuHandle,
    action: *const c_char,
    schema_id: *const c_char,
    code: *const c_char,
    word: *const c_char,
    from_pos: c_int,
    neighbor_word: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(mut core) = arc.lock() else {
            return ptr::null_mut();
        };
        if core.closed {
            return ptr::null_mut();
        }
        let act = cstr_arg(action);
        let sc = cstr_arg(schema_id);
        let cd = cstr_arg(code);
        let wd = cstr_arg(word);
        let nb = cstr_arg(neighbor_word);

        // AND13b: Optional atomic account-scope guard (`neighbor_word = "acct:<expected>"`) verified
        // strictly inside `core` lock so concurrent legacy migration can NEVER interleave between check & op!
        let account_matches = |core_ref: &XingYuCore, nb_arg: &str| -> bool {
            let Some(expected) = nb_arg.strip_prefix("acct:") else {
                return true;
            };
            let current = match core_ref.session.as_ref() {
                Some(s) => format!("acct|{}|{}", s.server_url.trim(), s.user.user_id.trim()),
                None => "local".to_string(),
            };
            expected == current
        };

        // Zero-ABI-expansion in-memory mobile actions: T9 syllable lock, next-word prediction commit/clear,
        // and legacy cloud-session migration/detachment (T901/FF01/FF02/APP01/AND14)
        match act {
            "t9_pick" => {
                if !account_matches(&core, nb) {
                    let (rev, snap) = core.snapshot_atomic();
                    return to_c_json(&ActionReply {
                        ok: false,
                        error: Some("account_mismatch".into()),
                        revision: rev,
                        shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
                        cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
                        snapshot: snap,
                    });
                }
                // T907: Require Builtin engine, active T9 layout, and NOT in accent picker mode
                let picked = if core.rime.is_none()
                    && core.builtin.is_t9_active(&core.settings)
                    && !core.builtin.is_accent_mode()
                {
                    core.builtin.pick_t9_syllable(cd)
                } else {
                    false
                };
                if picked {
                    // T901: Cancel inflight & displayed AI overlay immediately when T9 syllable lock mutates raw input!
                    core.clear_ai_state();
                    core.clear_ja_override();
                    core.clear_displayed_history();
                    core.bump_revision();
                }
                let (rev, snap) = core.snapshot_atomic();
                return to_c_json(&ActionReply {
                    ok: picked,
                    error: if picked { None } else { Some("无法锁定该九宫格音节".into()) },
                    revision: rev,
                    shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
                    cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
                    snapshot: snap,
                });
            }
            "predict_commit" => {
                if !account_matches(&core, nb) {
                    let (rev, snap) = core.snapshot_atomic();
                    return to_c_json(&ActionReply {
                        ok: false,
                        error: Some("account_mismatch".into()),
                        revision: rev,
                        shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
                        cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
                        snapshot: snap,
                    });
                }
                // FF02 + AND05 + KB06: Atomically verify optional expected revision (`code = "rev:<u64>"`),
                // builtin engine, idle state, matching schema, and membership in active predictions!
                let trimmed = wd.trim();
                let rev_ok = if let Some(rev_str) = cd.strip_prefix("rev:") {
                    rev_str
                        .parse::<u64>()
                        .map(|exp| exp == core.state_revision())
                        .unwrap_or(false)
                } else {
                    true
                };
                let schema_ok = sc.is_empty() || sc == core.builtin.current_schema_id();
                let active_preds = core.builtin.next_word_predictions(&core.settings);
                let pred_allowed = active_preds.iter().any(|p| p == trimmed)
                    || (active_preds.is_empty()
                        && core
                            .builtin
                            .is_valid_starter_prediction(&core.settings, trimmed));
                let valid = rev_ok
                    && core.rime.is_none()
                    && !core.is_special_mode_active()
                    && !core.builtin.is_composing()
                    && schema_ok
                    && !trimmed.is_empty()
                    && pred_allowed;
                let ok = if valid {
                    let learn = core.settings.input.learn_freq;
                    let learn_nw = core.settings.input.learn_new_word;
                    !core.builtin.commit_predicted_word(trimmed, learn, learn_nw).is_empty()
                } else {
                    false
                };
                if ok {
                    core.clear_displayed_history();
                    core.bump_revision();
                }
                let (rev, snap) = core.snapshot_atomic();
                return to_c_json(&ActionReply {
                    ok,
                    error: if ok { None } else { Some("预测词无效或状态已变更".into()) },
                    revision: rev,
                    shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
                    cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
                    snapshot: snap,
                });
            }
            "set_floating_bar" => {
                // BAR02: Serialized cross-process read-modify-write for floating bar visibility ONLY
                let visible = cd != "false" && cd != "0";
                let res = core.set_floating_bar_visible(visible);
                let (rev, snap) = core.snapshot_atomic();
                return to_c_json(&ActionReply {
                    ok: res.is_ok(),
                    error: res.err(),
                    revision: rev,
                    shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
                    cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
                    snapshot: snap,
                });
            }
            "literal_digit" => {
                // KB02: Clear composition cleanly while preserving smart_punct_after_number digit context (3.14, 12:30)
                core.mark_literal_digit_commit();
                let (rev, snap) = core.snapshot_atomic();
                return to_c_json(&ActionReply {
                    ok: true,
                    error: None,
                    revision: rev,
                    shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
                    cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
                    snapshot: snap,
                });
            }
            "clear_predictions" => {
                if !account_matches(&core, nb) {
                    let (rev, snap) = core.snapshot_atomic();
                    return to_c_json(&ActionReply {
                        ok: false,
                        error: Some("account_mismatch".into()),
                        revision: rev,
                        shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
                        cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
                        snapshot: snap,
                    });
                }
                let _ = core.builtin.reset_prediction_context();
                // FF01: Invalidate prior displayed candidate history whenever prediction context changes DP ranking!
                core.clear_displayed_history();
                core.bump_revision();
                let (rev, snap) = core.snapshot_atomic();
                return to_c_json(&ActionReply {
                    ok: true,
                    error: None,
                    revision: rev,
                    shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
                    cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
                    snapshot: snap,
                });
            }
            "set_continuous_candidates" => {
                let enabled = cd != "false" && cd != "0";
                core.builtin.set_continuous_candidates(enabled);
                core.clear_displayed_history();
                core.bump_revision();
                let (rev, snap) = core.snapshot_atomic();
                return to_c_json(&ActionReply {
                    ok: true,
                    error: None,
                    revision: rev,
                    shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
                    cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
                    snapshot: snap,
                });
            }
            "sync_context" => {
                if !account_matches(&core, nb) {
                    let (rev, snap) = core.snapshot_atomic();
                    return to_c_json(&ActionReply {
                        ok: false,
                        error: Some("account_mismatch".into()),
                        revision: rev,
                        shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
                        cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
                        snapshot: snap,
                    });
                }
                let ok = if core.rime.is_none()
                    && !core.is_special_mode_active()
                    && !core.builtin.is_composing()
                {
                    let changed = core.builtin.set_editor_context(wd);
                    if changed {
                        core.clear_displayed_history();
                        core.bump_revision();
                    }
                    true
                } else {
                    false
                };
                let (rev, snap) = core.snapshot_atomic();
                return to_c_json(&ActionReply {
                    ok,
                    error: None,
                    revision: rev,
                    shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
                    cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
                    snapshot: snap,
                });
            }
            "migrate_legacy_merge" | "migrate_legacy_detach" => {
                // MIG07 + AND14b: Distinguish migrated(true) vs no_legacy_session(false) vs real error!
                let merge = act == "migrate_legacy_merge";
                let (ok, error) = match core.migrate_legacy_session_to_local(merge) {
                    Ok(true) => (true, None),
                    Ok(false) => (false, Some("no_legacy_session".into())),
                    Err(e) => (false, Some(format!("迁移旧会话失败: {e}"))),
                };
                let (rev, snap) = core.snapshot_atomic();
                return to_c_json(&ActionReply {
                    ok,
                    error,
                    revision: rev,
                    shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
                    cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
                    snapshot: snap,
                });
            }
            "replace_user_freq_from_disk" => {
                // IC07D + R30-08: Verify live profile identity under `settings.lock` and replace
                // userdb strictly from disk WITHOUT rebinding `builtin.profile_marker`!
                let res = core.builtin_replace_user_freq_from_disk();
                let (ok, error) = match res {
                    Ok(()) => {
                        core.clear_displayed_history();
                        core.bump_revision();
                        (true, None)
                    }
                    Err(e) => (false, Some(e)),
                };
                let (rev, snap) = core.snapshot_atomic();
                return to_c_json(&ActionReply {
                    ok,
                    error,
                    revision: rev,
                    shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
                    cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
                    snapshot: snap,
                });
            }
            "merge_e2ee_userdb_stage" => {
                // SYNC06 + R2-06 + R2-07 + R2-41 + R4-25 + R7-12 + R8-11 + R11-02: Executed by live Windows
                // `XingYuServer.exe` inside `app.tx_mu` to atomically commit ALL 7 E2EE files + live memory;
                // strictly validates RAW `wd` (NO `.trim()`!) via `is_valid_e2ee_tx_id`!
                let (ok, committed, reload_failed, error) = if !xingyu_core::is_valid_e2ee_tx_id(wd) {
                    (false, false, false, Some("E2EE 事务 ID 缺失或格式非法，已拒绝提交暂存".to_string()))
                } else {
                    match core.apply_e2ee_full_commit_stage_file_with_tx(wd) {
                        Ok(ec) => {
                            if ec {
                                core.extra_dict_epoch = core.extra_dict_epoch.wrapping_add(1);
                                let d = core.data_dir.clone();
                                let u = core.settings.dict.use_extended_dicts;
                                let en = core.settings.dict.enabled_extra_dicts.clone();
                                if core.rime.is_some() {
                                    // R3-03: Rime serves Chinese — release Builtin maps and refresh stats only!
                                    let _old_maps = core.builtin.clear_extra_dicts_maps_keep_stats();
                                    core.clamp_builtin_page();
                                    core.clear_displayed_history();
                                    core.bump_revision();
                                    (true, true, false, None)
                                } else {
                                    match xingyu_core::builtin_engine::BuiltinEngine::build_extra_dict_maps(&d, u, &en) {
                                        Ok((sig, store, stats)) => {
                                            let _old = core.builtin.swap_extra_dict_maps(sig, store, stats);
                                            core.clamp_builtin_page();
                                            core.clear_displayed_history();
                                            core.bump_revision();
                                            (true, true, false, None)
                                        }
                                        Err(e) => (
                                            false,
                                            true,
                                            true,
                                            Some(format!(
                                                "E2EE 同步已提交，但扩展词库热重载失败（请前往词库页检查并重试）: {e}"
                                            )),
                                        ),
                                    }
                                }
                            } else {
                                (true, true, false, None)
                            }
                        }
                        Err(e) => (false, false, false, Some(e)),
                    }
                };
                // R5-08: Always expose distinct `committed` and `extra_dict_reload_failed` flags!
                return to_c_json(&serde_json::json!({
                    "ok": ok,
                    "committed": committed,
                    "extra_dict_reload_failed": reload_failed,
                    "error": error,
                }));
            }
            "forget_learned_word" => {
                // R5-07: Single-transaction forget inside XingYuServer tx_mu (zero race window!)
                match core.forget_learned_word(wd) {
                    Ok(removed) => {
                        return to_c_json(&serde_json::json!({ "ok": true, "removed": removed }));
                    }
                    Err(e) => {
                        return to_c_json(&serde_json::json!({ "ok": false, "error": e }));
                    }
                }
            }
            "clear_learned_data" => {
                // R5-07: Single-transaction clear inside XingYuServer tx_mu (zero race window!)
                match core.clear_all_learned_data() {
                    Ok(()) => {
                        return to_c_json(&serde_json::json!({ "ok": true }));
                    }
                    Err(e) => {
                        return to_c_json(&serde_json::json!({ "ok": false, "error": e }));
                    }
                }
            }
            _ => {}
        }

        let nb_opt = if nb.is_empty() { None } else { Some(nb) };
        let dev = core.device_id.clone();
        let pos = from_pos.clamp(1, MAX_PIN_SLOT as c_int) as u16;
        // FFI03 + APP01-F: Reject unknown actions, acquire BOTH migrate_lock and settings_lock in canonical
        // order so concurrent migration/logout can NEVER interleave with session check & candidate_prefs.json write!
        if !matches!(act, "pin" | "delete" | "up" | "down" | "reset" | "clear_word") {
            let (rev, snap) = core.snapshot_atomic();
            return to_c_json(&ActionReply {
                ok: false,
                error: Some(format!("不支持的候选操作: {act}")),
                revision: rev,
                shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
                cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
                snapshot: snap,
            });
        }
        let data_dir = core.data_dir.clone();
        let pdir = core.profile_dir();
        let locked_save = xingyu_core::settings::with_migrate_lock(&data_dir, || {
            xingyu_core::settings::with_settings_lock(
                &data_dir,
                || -> Result<xingyu_core::prefs::CandidatePrefStore, String> {
                    // R5-13 + R29-07: Recover pending journal AND run canonical live-profile check
                    // (covering BOTH `auth_session.json` AND Apple same-dir `active_profile_key.txt`!)
                    xingyu_core::recover_e2ee_tx_journal_in_lock(&data_dir)?;
                    core.verify_live_profile_for_userdb_mutation_in_lock()?;
                    std::fs::create_dir_all(&pdir)
                        .map_err(|e| format!("创建配置目录失败: {e}"))?;
                    let prefs_path = pdir.join("candidate_prefs.json");
                    let mut disk_prefs =
                        xingyu_core::prefs::CandidatePrefStore::load_strict(&prefs_path)
                            .map_err(|e| format!("读取最新候选偏好失败: {e}"))?;
                    match act {
                        "pin" => disk_prefs.try_pin_top(sc, cd, wd, pos, &dev)?,
                        "delete" => disk_prefs.try_delete_word(sc, cd, wd, &dev)?,
                        "up" => disk_prefs.try_move_up(sc, cd, wd, pos, nb_opt, &dev)?,
                        "down" => disk_prefs.try_move_down(sc, cd, wd, pos, nb_opt, &dev)?,
                        "reset" => {
                            let _ = disk_prefs.try_reset_code(sc, cd, &dev)?;
                        }
                        "clear_word" => disk_prefs.try_clear_word(sc, cd, wd, &dev)?,
                        _ => unreachable!(),
                    }
                    disk_prefs
                        .save_atomic(&prefs_path)
                        .map_err(|e| format!("保存候选偏好失败: {e}"))?;
                    Ok(disk_prefs)
                },
            )
        });
        match locked_save {
            Ok(next_prefs) => {
                core.prefs = next_prefs;
            }
            Err(e) => {
                let (rev, snap) = core.snapshot_atomic();
                return to_c_json(&ActionReply {
                    ok: false,
                    error: Some(e),
                    revision: rev,
                    shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
                    cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
                    snapshot: snap,
                });
            }
        }
        core.clamp_builtin_page();
        core.clear_displayed_history();
        core.bump_revision();
        let (rev, snap) = core.snapshot_atomic();
        to_c_json(&ActionReply {
            ok: true,
            error: None,
            revision: rev,
            shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
            cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
            snapshot: snap,
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_get_settings_json(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(mut core) = arc.lock() else {
            return ptr::null_mut();
        };
        // R26-08 + R27-03 + R29-01 + R30-01 + R30-02: Mint a unique isolated snapshot token and
        // immutable baseline entry per read so concurrent callers sharing this handle NEVER clobber
        // each other's 3-way merge baseline or bypass post-switch isolation!
        let (token, snap_settings) = core.issue_ffi_settings_snapshot();
        let mut val = match serde_json::to_value(&snap_settings) {
            Ok(v) => v,
            Err(_) => return ptr::null_mut(),
        };
        if let Some(obj) = val.as_object_mut() {
            obj.insert(
                "_xy_profile_token".to_string(),
                serde_json::Value::String(token),
            );
        }
        to_c_json(&val)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_get_resolved_skin_json(handle: *mut XingYuHandle) -> *mut c_char {
    xingyu_get_resolved_skin_for_mode_json(handle, 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_get_resolved_skin_for_mode_json(
    handle: *mut XingYuHandle,
    system_is_dark: c_int,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(core) = arc.lock() else {
            return ptr::null_mut();
        };
        let resolved = xingyu_core::skins::resolve_skin_for_mode(
            &core.settings.appearance,
            system_is_dark != 0,
        );
        to_c_json(&resolved)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_drop_extra_dicts(handle: *mut XingYuHandle) -> c_int {
    ffi_int(|| {
        let Some(arc) = lookup_handle(handle) else {
            return 0;
        };
        let dropped = {
            let Ok(mut core) = arc.lock() else {
                return 0;
            };
            if core.closed {
                return 0;
            }
            #[cfg(target_os = "ios")]
            {
                core.extra_dicts_suppressed = true;
            }
            let res = core.drop_extra_dicts_memory();
            core.clamp_builtin_page();
            res
        };
        // DICT02 + LOCK01: Drop freed HashMaps and wake UI outside the core mutex!
        if let Some((old_maps, wake_cb, rev)) = dropped {
            drop(old_maps);
            wake_cb.fire(rev);
        }
        1
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_get_builtin_skins_json() -> *mut c_char {
    ffi_ptr(|| to_c_json(xingyu_core::skins::builtin_skins()))
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_update_settings_json(
    handle: *mut XingYuHandle,
    json_utf8: *const c_char,
) -> c_int {
    ffi_int(|| {
        let Some(arc) = lookup_handle(handle) else {
            return 0;
        };
        let raw = cstr_arg(json_utf8);
        // R29-01: Extract optional snapshot profile/session token embedded by `xingyu_get_settings_json`
        // (rejecting non-string values immediately if the key is present!).
        let submitted_profile_token: Option<String> =
            match serde_json::from_str::<serde_json::Value>(raw)
                .ok()
                .and_then(|v| v.as_object().and_then(|o| o.get("_xy_profile_token").cloned()))
            {
                Some(serde_json::Value::String(s)) => Some(s),
                Some(_) => return 0,
                None => None,
            };
        // R20-11: Require valid non-duplicate-key JSON object root and preserve explicit sync consents!
        let Ok(mut parsed) = xingyu_core::settings::parse_settings_json_strict_preserve_consent(raw) else {
            return 0;
        };
        let pending_extra_load = {
            let Ok(mut core) = arc.lock() else {
                return 0;
            };
            if core.closed {
                return 0;
            }
            // R28-03 + R29-01 + R30-01 + R30-02: Resolve this caller's OWN isolated 3-way merge baseline:
            // - Tokened snapshots MUST match live profile/session AND exist in `core.ffi_snapshots`!
            // - Untokened legacy JSON is STRICTLY rejected after ANY profile/session switch on this
            //   handle (`ffi_profile_switched`), and otherwise uses the isolated initial baseline!
            let obs_snapshot = match submitted_profile_token.as_deref() {
                Some(tok) => {
                    let Some(s) = core.get_ffi_snapshot(tok) else {
                        return 0;
                    };
                    s.clone()
                }
                None => {
                    if core.ffi_profile_switched() || !core.ffi_observed_matches_live_profile() {
                        return 0;
                    }
                    core.ffi_observed_settings().clone()
                }
            };
            // SYNC07 / EXTRA02 / BAR02 / SYNC02: Acquire cross-process settings file lock and ONLY bump
            // `updated_at_ms` when syncable settings actually changed (so saving E2EE/AI/local fields before
            // manual sync NEVER prevents newer remote settings from winning!).
            let data_dir = core.data_dir.clone();
            let pdir = core.profile_dir();
            let is_signed_in = core.session.is_some();
            let prev_mem_settings = core.settings.clone();
            let submitted_snapshot = parsed.clone();
            let prev_mem_phrases = obs_snapshot.dict.custom_phrases.clone();
            let persisted = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<(), String> {
                // R5-13 + R24-21: Always recover any pending E2EE journal AND verify active profile identity
                // BEFORE accepting normal settings writes!
                xingyu_core::recover_e2ee_tx_journal_in_lock(&data_dir)?;
                core.verify_live_profile_for_userdb_mutation_in_lock()?;
                let disk_prev = match std::fs::read_to_string(data_dir.join("settings.json")) {
                    Ok(s) => Some(xingyu_core::settings::parse_settings_json_strict_preserve_consent(&s)?),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                    Err(e) => return Err(format!("读取本地 settings.json 失败: {e}")),
                };
                let default_s = XingYuSettings::default_without_cloud_sync_consent();
                let baseline = disk_prev.as_ref().unwrap_or(&default_s);
                parsed = xingyu_core::e2ee_sync::merge_three_way_all_settings_sections(
                    &obs_snapshot,
                    baseline,
                    &parsed,
                )?;
                // R2-28 + R6-01 + R22-20 + R27-01: Reject incomplete WebDAV credentials BEFORE origin binding!
                xingyu_core::e2ee_sync::validate_webdav_credential_pair(&parsed.sync)?;
                xingyu_core::e2ee_sync::enforce_webdav_credential_origin(&baseline.sync, &mut parsed.sync);
                // A15 + N18: Enforce voice custom API origin-change token clearing & Bearer normalization on FFI save path too!
                xingyu_core::voice_asr::sanitize_voice_settings_origin_change(&baseline.voice, &mut parsed.voice);
                // R30-06 + R31-11: Compute & validate monotonic `updated_at_ms` AND prepare ALL phrase
                // timestamps/budgets/serialized bytes BEFORE advancing `.e2ee_auth_rev`!
                if !xingyu_core::e2ee_sync::syncable_settings_equal(baseline, &parsed) {
                    parsed.updated_at_ms = xingyu_core::evolution::next_monotonic_epoch_ms_after(&[
                        baseline.updated_at_ms,
                        prev_mem_settings.updated_at_ms,
                    ])?;
                } else {
                    parsed.updated_at_ms = baseline.updated_at_ms;
                }
                let prep = xingyu_core::e2ee_sync::prepare_settings_transactional(
                    &data_dir,
                    &pdir,
                    is_signed_in,
                    &prev_mem_phrases,
                    &parsed,
                )
                .map_err(|e| e.to_string())?;
                if xingyu_core::e2ee_sync::e2ee_auth_changed(&baseline.sync, &parsed.sync) {
                    xingyu_core::e2ee_sync::bump_e2ee_auth_rev_for_dir(&data_dir)?;
                }
                // R3-02 + R31-12: Commit prepared 3-file transaction via durable `.xy_e2ee_tx.journal`!
                let stamped = xingyu_core::e2ee_sync::commit_prepared_settings_tx(&data_dir, prep)
                    .map_err(|e| e.to_string())?;
                parsed.dict.custom_phrases = stamped;
                // B06 + R306 + R502: Synchronize idle voice reaper (including 0) after commit, and ONLY update
                // variant override when `mandarin_variant` differs from pre-commit in-memory settings!
                xingyu_core::voice_asr::sync_idle_voice_reaper(&data_dir, parsed.voice.idle_unload_mins);
                if prev_mem_settings.voice.mandarin_variant != parsed.voice.mandarin_variant {
                    xingyu_core::voice_asr::sync_voice_variant_from_settings(&parsed.voice.mandarin_variant);
                }
                Ok(())
            });
            if persisted.is_err() {
                return 0;
            }
            let prev_settings = core.settings.clone();
            let extras_changed = prev_settings.dict.enabled_extra_dicts != parsed.dict.enabled_extra_dicts
                || prev_settings.dict.use_extended_dicts != parsed.dict.use_extended_dicts;
            let clear_ai = prev_settings.input.schema_id != parsed.input.schema_id
                || prev_settings.input.input_mode != parsed.input.input_mode
                || prev_settings.input.shuangpin_scheme != parsed.input.shuangpin_scheme
                || prev_settings.input.mobile_layout != parsed.input.mobile_layout
                || !parsed.ai.enabled
                || prev_settings.ai.endpoint_url != parsed.ai.endpoint_url;
            // AI02 + BAR02: Clear AI only when input/AI settings changed; always invalidate stale displayed mappings
            if clear_ai {
                core.clear_ai_state();
            }
            core.clear_displayed_history();
            core.settings = parsed.clone();
            core.sync_saved_baselines();
            // R27-01..04 + R28-01..04 + R30-02 + R30-03: Advance ONLY THIS caller's OWN isolated
            // snapshot baseline selectively for sections & phrase keys whose submitted values landed!
            if let Some(obs) = match submitted_profile_token.as_deref() {
                Some(tok) => core.get_ffi_snapshot_mut(tok),
                None => Some(core.ffi_observed_settings_mut()),
            } {
                if submitted_snapshot.schema_version == parsed.schema_version {
                    obs.schema_version = parsed.schema_version;
                }
                if serde_json::to_vec(&submitted_snapshot.input).ok()
                    == serde_json::to_vec(&parsed.input).ok()
                {
                    obs.input = parsed.input.clone();
                }
                if serde_json::to_vec(&submitted_snapshot.appearance).ok()
                    == serde_json::to_vec(&parsed.appearance).ok()
                {
                    obs.appearance = parsed.appearance.clone();
                }
                if serde_json::to_vec(&submitted_snapshot.hotkeys).ok()
                    == serde_json::to_vec(&parsed.hotkeys).ok()
                {
                    obs.hotkeys = parsed.hotkeys.clone();
                }
                if serde_json::to_vec(&submitted_snapshot.app_compat).ok()
                    == serde_json::to_vec(&parsed.app_compat).ok()
                {
                    obs.app_compat = parsed.app_compat.clone();
                }
                if serde_json::to_vec(&submitted_snapshot.advanced).ok()
                    == serde_json::to_vec(&parsed.advanced).ok()
                {
                    obs.advanced = parsed.advanced.clone();
                }
                if submitted_snapshot.sync == parsed.sync {
                    obs.sync = parsed.sync.clone();
                }
                if submitted_snapshot.ai == parsed.ai {
                    obs.ai = parsed.ai.clone();
                }
                if submitted_snapshot.voice == parsed.voice {
                    obs.voice = parsed.voice.clone();
                }
                let mut sub_d = submitted_snapshot.dict.clone();
                let mut fin_d = parsed.dict.clone();
                let sub_p = std::mem::take(&mut sub_d.custom_phrases);
                let fin_p = std::mem::take(&mut fin_d.custom_phrases);
                let prev_obs_p = obs.dict.custom_phrases.clone();
                if serde_json::to_vec(&sub_d).ok() == serde_json::to_vec(&fin_d).ok() {
                    obs.dict = fin_d;
                }
                // R28-01 + R28-02 + R30-03: Per-key phrase baseline transition using shared canonical
                // total order `phrase_lww_rank` matching `e2ee_sync`!
                fn phrase_biz(p: &xingyu_core::settings::CustomPhraseEntry) -> (&str, &str, u8, bool) {
                    (p.abbr.as_str(), p.text.as_str(), p.rank, p.enabled)
                }
                let mut obs_map: std::collections::BTreeMap<String, xingyu_core::settings::CustomPhraseEntry> =
                    std::collections::BTreeMap::new();
                for p in xingyu_core::e2ee_sync::dedup_phrases_canonical(&prev_obs_p) {
                    obs_map.insert(xingyu_core::e2ee_sync::phrase_tombstone_key(&p), p);
                }
                let mut sub_map: std::collections::BTreeMap<String, xingyu_core::settings::CustomPhraseEntry> =
                    std::collections::BTreeMap::new();
                for p in xingyu_core::e2ee_sync::dedup_phrases_canonical(&sub_p) {
                    sub_map.insert(xingyu_core::e2ee_sync::phrase_tombstone_key(&p), p);
                }
                let mut fin_map: std::collections::BTreeMap<String, xingyu_core::settings::CustomPhraseEntry> =
                    std::collections::BTreeMap::new();
                for p in xingyu_core::e2ee_sync::dedup_phrases_canonical(&fin_p) {
                    fin_map.insert(xingyu_core::e2ee_sync::phrase_tombstone_key(&p), p);
                }
                let mut next_obs: Vec<xingyu_core::settings::CustomPhraseEntry> = Vec::new();
                for (k, sp) in &sub_map {
                    if let Some(fp) = fin_map.get(k) {
                        if phrase_biz(fp) == phrase_biz(sp) {
                            next_obs.push(fp.clone());
                            continue;
                        }
                    }
                    if let Some(op) = obs_map.get(k) {
                        next_obs.push(op.clone());
                    }
                }
                for (k, op) in &obs_map {
                    if !sub_map.contains_key(k) && fin_map.contains_key(k) {
                        next_obs.push(op.clone());
                    }
                }
                obs.dict.custom_phrases = next_obs;
            }
            let extra_epoch = if extras_changed {
                core.extra_dict_epoch = core.extra_dict_epoch.wrapping_add(1);
                Some(core.extra_dict_epoch)
            } else {
                None
            };
            // AND03 + BAR02 + KB05: Preserve live runtime CN/EN/JA/TW/punct/full-shape when unrelated fields change!
            core.apply_settings_delta(&prev_settings);
            core.clamp_builtin_page();
            core.bump_revision();
            extra_epoch
        };
        // AND08 + DICT01 + LOCK01: Build extra dicts off-lock, verify epoch + live file sig before swapping,
        // and drop previous HashMaps outside the lock!
        if let Some(expected_epoch) = pending_extra_load {
            let _ = reload_extra_dicts_off_lock(&arc, Some(expected_epoch));
        }
        1
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_get_active_prefs_json(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(core) = arc.lock() else {
            return ptr::null_mut();
        };
        if core.closed {
            return ptr::null_mut();
        }
        to_c_json(&core.prefs.active_records())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_import_legacy_rime_prefs(
    handle: *mut XingYuHandle,
    rime_dir: *const c_char,
) -> c_int {
    ffi_int(|| {
        let Some(arc) = lookup_handle(handle) else {
            return -1;
        };
        let Ok(mut core) = arc.lock() else {
            return -1;
        };
        if core.closed {
            return -1;
        }
        if rime_dir.is_null() {
            return -1;
        }
        let Ok(rime_str) = unsafe { CStr::from_ptr(rime_dir) }.to_str() else {
            return -1;
        };
        if rime_str.is_empty() {
            return -1;
        }
        let rime_path = Path::new(rime_str).to_path_buf();
        let dev = core.device_id.clone();
        let data_dir = core.data_dir.clone();
        let pdir = core.profile_dir();

        // APP01-F + R31-04: Reuse canonical migrate_lock -> settings_lock + unified live profile identity
        // & `profile_switch.journal` verification + strict disk candidate_prefs.json transaction!
        let res = xingyu_core::settings::with_migrate_lock(&data_dir, || {
            xingyu_core::settings::with_settings_lock(
                &data_dir,
                || -> Result<(usize, xingyu_core::prefs::CandidatePrefStore), String> {
                    // R6-12 + R31-04: Recover any pending E2EE journal AND verify live session/marker/journal!
                    xingyu_core::recover_e2ee_tx_journal_in_lock(&data_dir)?;
                    core.verify_live_profile_for_userdb_mutation_in_lock()?;
                    std::fs::create_dir_all(&pdir)
                        .map_err(|e| format!("创建配置目录失败: {e}"))?;
                    let prefs_path = pdir.join("candidate_prefs.json");
                    let mut disk_prefs =
                        xingyu_core::prefs::CandidatePrefStore::load_strict(&prefs_path)
                            .map_err(|e| format!("读取候选偏好失败: {e}"))?;
                    let imported = disk_prefs.import_legacy_rime_files_strict(&rime_path, &dev)?;
                    if imported > 0 {
                        disk_prefs
                            .save_atomic(&prefs_path)
                            .map_err(|e| format!("保存候选偏好失败: {e}"))?;
                    }
                    Ok((imported, disk_prefs))
                },
            )
        });
        match res {
            Ok((imported, next_prefs)) => {
                let to_pref_map = |store: &xingyu_core::prefs::CandidatePrefStore| {
                    let mut m = std::collections::BTreeMap::new();
                    for r in store.all_records() {
                        m.insert(
                            (r.schema_id, r.code, r.word),
                            (serde_json::to_string(&r.op).unwrap_or_default(), r.updated_at_ms, r.device_id),
                        );
                    }
                    m
                };
                let prefs_changed = imported > 0 || to_pref_map(&core.prefs) != to_pref_map(&next_prefs);
                core.prefs = next_prefs;
                if prefs_changed {
                    core.clamp_builtin_page();
                    core.clear_displayed_history();
                    core.bump_revision();
                }
                imported.min(c_int::MAX as usize) as c_int
            }
            Err(_) => -1,
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_trigger_ai(
    handle: *mut XingYuHandle,
    context_utf8: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(mut core) = arc.lock() else {
            return ptr::null_mut();
        };
        if core.closed {
            return ptr::null_mut();
        }
        let ctx_str = cstr_arg(context_utf8);
        let ctx_opt = if ctx_str.is_empty() {
            None
        } else {
            Some(ctx_str.to_string())
        };
        // A20: Always return atomic revision + snapshot from snapshot_atomic()
        match core.trigger_ai_async(ctx_opt) {
            Ok(()) => {
                let (rev, snap) = core.snapshot_atomic();
                to_c_json(&serde_json::json!({
                    "ok": true,
                    "async": true,
                    "revision": rev,
                    "snapshot": snap,
                }))
            }
            Err(err) => {
                let (rev, snap) = core.snapshot_atomic();
                to_c_json(&serde_json::json!({
                    "ok": false,
                    "error": err,
                    "revision": rev,
                    "snapshot": snap,
                }))
            }
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_get_snapshot_json(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(mut core) = arc.lock() else {
            return ptr::null_mut();
        };
        if core.closed {
            return ptr::null_mut();
        }
        let (rev, snap) = core.snapshot_atomic();
        to_c_json(&KeyReply {
            handled: true,
            commit: None,
            revision: rev,
            shift_switch: matches!(core.settings.hotkeys.cn_en_switch.as_str(), "shift" | "lshift" | "rshift"),
            cn_en_switch: core.settings.hotkeys.cn_en_switch.as_str(),
            snapshot: snap,
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_ai_health(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let (ai, data_dir, url, token) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            // AND13: Enforce closed & explicit ai.enabled gate BEFORE initiating any network probe with credentials!
            if core.closed {
                return to_c_json(&xingyu_core::ai_client::AiHealthReport {
                    reachable: false,
                    latency_ms: 0,
                    detail: "引擎句柄已关闭".into(),
                });
            }
            if !core.settings.ai.enabled {
                return to_c_json(&xingyu_core::ai_client::AiHealthReport {
                    reachable: false,
                    latency_ms: 0,
                    detail: "AI 混输未启用".into(),
                });
            }
            (
                core.ai_client(),
                core.data_dir.clone(),
                core.settings.ai.endpoint_url.clone(),
                core.settings.ai.api_token.clone(),
            )
        };
        // AI02B: Enforce BOTH transport policy AND managed loopback instance ownership check
        // AFTER releasing core lock and BEFORE sending Bearer token over the network!
        if let Err(detail) = xingyu_core::ai_client::validate_ai_endpoint_transport(&url, &token) {
            return to_c_json(&xingyu_core::ai_client::AiHealthReport {
                reachable: false,
                latency_ms: 0,
                detail,
            });
        }
        if let Err(detail) =
            xingyu_core::local_ai::verify_managed_local_ai_request_target(&data_dir, &url, &token)
        {
            return to_c_json(&xingyu_core::ai_client::AiHealthReport {
                reachable: false,
                latency_ms: 0,
                detail,
            });
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        let report = match rt {
            Ok(r) => r.block_on(ai.health_check(&url, &token)),
            Err(e) => xingyu_core::ai_client::AiHealthReport {
                reachable: false,
                latency_ms: 0,
                detail: e.to_string(),
            },
        };
        to_c_json(&report)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_local_ai_status_json(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let data_dir = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return ptr::null_mut();
            }
            core.data_dir.clone()
        };
        let st = xingyu_core::local_ai::inspect_local_ai_status(&data_dir);
        to_c_json(&st)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_local_ai_deploy_json(
    handle: *mut XingYuHandle,
    model_id: *const c_char,
    mirror_mode: *const c_char,
    gpu_mode: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        // AI06 + AI09 + AI10: Read data_dir, acquire cross-process `LocalAiOpLock` FIRST, then capture
        // authoritative baseline profile & AI settings INSIDE `op_lock` (strict FFI lock order:
        // `LocalAiOpLock` -> `arc.lock()` -> `with_settings_lock`).
        let data_dir = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({"ok": false, "error": "引擎句柄已关闭"}));
            }
            core.data_dir.clone()
        };
        let op_lock = match xingyu_core::local_ai::LocalAiOpLock::try_acquire(&data_dir) {
            Ok(l) => l,
            Err(e) => return to_c_json(&serde_json::json!({"ok": false, "error": e})),
        };
        let mid = cstr_arg(model_id);
        let mir = cstr_arg(mirror_mode);
        let gpu = cstr_arg(gpu_mode);
        op_lock.begin_deploy_progress(&mid);
        let (baseline_profile, baseline_ai) = {
            let Ok(mut core) = arc.lock() else {
                drop(op_lock);
                return ptr::null_mut();
            };
            if core.closed {
                drop(op_lock);
                return to_c_json(&serde_json::json!({"ok": false, "error": "引擎句柄已关闭"}));
            }
            let reload_res = xingyu_core::settings::with_settings_lock(&data_dir, || {
                core.reload_from_disk_in_lock(false)
                    .map_err(|e| format!("读取当前 AI 配置基线失败: {e}"))
            });
            if let Err(e) = reload_res {
                drop(op_lock);
                return to_c_json(&serde_json::json!({"ok": false, "error": e}));
            }
            (
                core.active_profile_marker().to_string(),
                core.settings.ai.clone(),
            )
        };
        match xingyu_core::local_ai::deploy_local_ai_blocking_with_lock(
            &data_dir,
            &mid,
            &mir,
            &gpu,
            &op_lock,
        ) {
            Ok(outcome) => {
                // AI06 + AI09 + AI10: Acquire `arc.lock()` OUTER -> `with_settings_lock` INNER while STILL
                // holding `op_lock`, re-verify deployed instance identity, and check profile/AI baseline!
                let save_res = (|| -> Result<(bool, Option<String>, xingyu_core::settings::XingYuSettings), String> {
                    xingyu_core::local_ai::verify_deployed_instance_active(&data_dir, &outcome, &op_lock)?;
                    let mut core = arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
                    if core.closed {
                        return Err("引擎句柄已关闭".into());
                    }
                    xingyu_core::settings::with_settings_lock(&data_dir, || {
                        core.reload_from_disk_in_lock(false)
                            .map_err(|e| format!("提交本机 AI 配置前读取磁盘配置失败: {e}"))?;
                        if core.active_profile_marker() != baseline_profile
                            || core.settings.ai != baseline_ai
                        {
                            return Ok((
                                false,
                                Some("下载部署期间检测到 AI 网关配置或账号会话已变更，已保留您的最新网关设置（本机 AI 服务已就绪于回环端口，未覆盖现有网关）".into()),
                                core.settings.clone(),
                            ));
                        }
                        let prev = core.settings.clone();
                        core.settings.ai.enabled = true;
                        core.settings.ai.endpoint_url = outcome.endpoint_url.clone();
                        core.settings.ai.model_name = outcome.model_id.clone();
                        core.settings.ai.model_label = outcome.model_name.clone();
                        core.settings.ai.api_token = outcome.api_token.clone();
                        if core.settings.ai.timeout_ms < 8000 {
                            core.settings.ai.timeout_ms = 8000;
                        }
                        core.save_settings_from_prev_in_lock(&prev)
                            .map_err(|e| format!("保存 AI 配置失败: {e}"))?;
                        Ok((true, None, core.settings.clone()))
                    })
                })();
                drop(op_lock);
                match save_res {
                    Ok((applied, warning, saved)) => to_c_json(&serde_json::json!({
                        "ok": true,
                        "settings_applied": applied,
                        "settings_warning": warning,
                        "outcome": outcome,
                        "settings": saved
                    })),
                    Err(e) => to_c_json(&serde_json::json!({
                        "ok": false,
                        "error": e,
                        "outcome": outcome
                    })),
                }
            }
            Err(e) => {
                // AI02C: If deploy stopped a prior managed server before failing, clear the ENTIRE
                // matching managed AI config (endpoint_url, api_token, model_name, model_label, enabled=false)!
                if xingyu_core::local_ai::active_local_ai_connection(&data_dir).is_none()
                    && xingyu_core::ai_client::normalize_api_token(&baseline_ai.api_token)
                        .starts_with("xy_local_")
                {
                    if let Ok(mut core) = arc.lock() {
                        if !core.closed {
                            let _ = xingyu_core::settings::with_settings_lock(&data_dir, || {
                                if core.reload_from_disk_in_lock(false).is_ok()
                                    && core.settings.ai.endpoint_url == baseline_ai.endpoint_url
                                    && core.settings.ai.api_token == baseline_ai.api_token
                                {
                                    let prev = core.settings.clone();
                                    core.settings.ai.enabled = false;
                                    core.settings.ai.api_token.clear();
                                    core.settings.ai.endpoint_url.clear();
                                    core.settings.ai.model_name.clear();
                                    core.settings.ai.model_label.clear();
                                    let _ = core.save_settings_from_prev_in_lock(&prev);
                                }
                                Ok::<(), String>(())
                            });
                        }
                    }
                }
                drop(op_lock);
                to_c_json(&serde_json::json!({"ok": false, "error": e}))
            }
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_local_ai_cancel() -> c_int {
    ffi_int(|| {
        if xingyu_core::local_ai::cancel_current_task(None) {
            1
        } else {
            0
        }
    })
}

fn disable_managed_ai_in_ffi_locked(
    arc: &Arc<Mutex<HandleSlot>>,
    data_dir: &Path,
    stopped: Option<&xingyu_core::local_ai::StoppedManagedEndpoint>,
    deleted_model_id: Option<&str>,
    runtime_uninstalled: bool,
    _op_lock: &xingyu_core::local_ai::LocalAiOpLock,
) -> Result<(bool, xingyu_core::settings::XingYuSettings), String> {
    let mut core = arc.lock().map_err(|_| "核心状态锁异常".to_string())?;
    if core.closed {
        return Err("引擎句柄已关闭".into());
    }
    xingyu_core::settings::with_settings_lock(data_dir, || {
        core.reload_from_disk_in_lock(false)
            .map_err(|e| format!("读取最新配置失败: {e}"))?;
        let prev = core.settings.clone();
        let changed = xingyu_core::local_ai::disable_matching_managed_ai_settings(
            &mut core.settings,
            stopped,
            deleted_model_id,
            runtime_uninstalled,
        );
        if changed {
            core.save_settings_from_prev_in_lock(&prev)
                .map_err(|e| format!("停用已停止的本机 AI 配置失败: {e}"))?;
        }
        Ok((changed, core.settings.clone()))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_local_ai_stop_json(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let data_dir = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({"ok": false, "error": "引擎句柄已关闭"}));
            }
            core.data_dir.clone()
        };
        let op_lock = match xingyu_core::local_ai::LocalAiOpLock::try_acquire(&data_dir) {
            Ok(l) => l,
            Err(e) => return to_c_json(&serde_json::json!({"ok": false, "error": e})),
        };
        match xingyu_core::local_ai::stop_local_ai_with_lock(&data_dir, &op_lock) {
            Ok((stopped, stopped_info)) => {
                let dis_res = disable_managed_ai_in_ffi_locked(
                    &arc,
                    &data_dir,
                    stopped_info.as_ref(),
                    None,
                    false,
                    &op_lock,
                );
                let st = xingyu_core::local_ai::inspect_local_ai_status(&data_dir);
                drop(op_lock);
                match dis_res {
                    Ok((settings_disabled, saved)) => to_c_json(&serde_json::json!({
                        "ok": true,
                        "stopped": stopped,
                        "settings_disabled": settings_disabled,
                        "settings": saved,
                        "status": st
                    })),
                    Err(e) => to_c_json(&serde_json::json!({
                        "ok": false,
                        "error": e,
                        "stopped": stopped,
                        "status": st
                    })),
                }
            }
            Err(e) => {
                drop(op_lock);
                to_c_json(&serde_json::json!({"ok": false, "error": e}))
            }
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_local_ai_delete_model_json(
    handle: *mut XingYuHandle,
    model_id: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let data_dir = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({"ok": false, "error": "引擎句柄已关闭"}));
            }
            core.data_dir.clone()
        };
        let mid = cstr_arg(model_id);
        let op_lock = match xingyu_core::local_ai::LocalAiOpLock::try_acquire(&data_dir) {
            Ok(l) => l,
            Err(e) => return to_c_json(&serde_json::json!({"ok": false, "error": e})),
        };
        match xingyu_core::local_ai::delete_local_ai_model_with_lock(&data_dir, &mid, &op_lock) {
            Ok((freed, stopped_info)) => {
                let dis_res = disable_managed_ai_in_ffi_locked(
                    &arc,
                    &data_dir,
                    stopped_info.as_ref(),
                    Some(&mid),
                    false,
                    &op_lock,
                );
                let st = xingyu_core::local_ai::inspect_local_ai_status(&data_dir);
                drop(op_lock);
                match dis_res {
                    Ok((settings_disabled, saved)) => to_c_json(&serde_json::json!({
                        "ok": true,
                        "freed_bytes": freed,
                        "settings_disabled": settings_disabled,
                        "settings": saved,
                        "status": st
                    })),
                    Err(e) => to_c_json(&serde_json::json!({
                        "ok": false,
                        "error": e,
                        "freed_bytes": freed,
                        "status": st
                    })),
                }
            }
            Err(e) => {
                drop(op_lock);
                to_c_json(&serde_json::json!({"ok": false, "error": e}))
            }
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_local_ai_uninstall_runtime_json(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let data_dir = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({"ok": false, "error": "引擎句柄已关闭"}));
            }
            core.data_dir.clone()
        };
        let op_lock = match xingyu_core::local_ai::LocalAiOpLock::try_acquire(&data_dir) {
            Ok(l) => l,
            Err(e) => return to_c_json(&serde_json::json!({"ok": false, "error": e})),
        };
        match xingyu_core::local_ai::uninstall_local_ai_runtime_with_lock(&data_dir, &op_lock) {
            Ok((freed, stopped_info)) => {
                let dis_res = disable_managed_ai_in_ffi_locked(
                    &arc,
                    &data_dir,
                    stopped_info.as_ref(),
                    None,
                    true,
                    &op_lock,
                );
                let st = xingyu_core::local_ai::inspect_local_ai_status(&data_dir);
                drop(op_lock);
                match dis_res {
                    Ok((settings_disabled, saved)) => to_c_json(&serde_json::json!({
                        "ok": true,
                        "freed_bytes": freed,
                        "settings_disabled": settings_disabled,
                        "settings": saved,
                        "status": st
                    })),
                    Err(e) => to_c_json(&serde_json::json!({
                        "ok": false,
                        "error": e,
                        "freed_bytes": freed,
                        "status": st
                    })),
                }
            }
            Err(e) => {
                drop(op_lock);
                to_c_json(&serde_json::json!({"ok": false, "error": e}))
            }
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_local_ai_quick_test_json(
    handle: *mut XingYuHandle,
    sample_input: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let (ai, data_dir, brand_case) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({"ok": false, "error": "引擎句柄已关闭"}));
            }
            (
                core.ai_client(),
                core.data_dir.clone(),
                core.settings.input.brand_case_autocorrect,
            )
        };
        let Some(conn) = xingyu_core::local_ai::active_local_ai_connection(&data_dir) else {
            return to_c_json(&serde_json::json!({
                "ok": false,
                "error": "本机 AI 服务尚未运行或鉴权未就绪"
            }));
        };
        let sample = cstr_arg(sample_input);
        let raw_code = if sample.trim().is_empty() {
            "jintian de demo yijing fa gei tokyo team le otsukaresamadeshita".to_string()
        } else {
            sample.trim().to_string()
        };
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
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        match rt {
            Ok(r) => match r.block_on(ai.convert(&conn.endpoint_url, &conn.api_token, 12000, req)) {
                Ok(res) => to_c_json(&serde_json::json!({
                    "ok": true,
                    "text": res.text,
                    "candidates": res.candidates,
                    "latency_ms": res.latency_ms,
                    "model_id": conn.model_id
                })),
                Err(e) => to_c_json(&serde_json::json!({"ok": false, "error": e.to_string()})),
            },
            Err(e) => to_c_json(&serde_json::json!({"ok": false, "error": e.to_string()})),
        }
    })
}

fn collect_voice_hotwords(core: &XingYuCore) -> Vec<String> {
    let mut out = Vec::new();
    for p in &core.settings.dict.custom_phrases {
        if p.enabled && !p.text.trim().is_empty() && p.text.chars().count() <= 16 {
            out.push(p.text.trim().to_string());
            if out.len() >= 24 {
                break;
            }
        }
    }
    out
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_voice_status_json(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let (data_dir, voice_cfg) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return ptr::null_mut();
            }
            (core.data_dir.clone(), core.settings.voice.clone())
        };
        let st = xingyu_core::voice_asr::inspect_voice_status(&data_dir, &voice_cfg);
        to_c_json(&st)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_voice_deploy_model_json(
    handle: *mut XingYuHandle,
    model_id: *const c_char,
    download_source: *const c_char,
    gpu_mode: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let (data_dir, voice_cfg) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({"ok": false, "error": "引擎句柄已关闭"}));
            }
            (core.data_dir.clone(), core.settings.voice.clone())
        };
        let mid = cstr_arg(model_id).trim().to_string();
        let src = {
            let s = cstr_arg(download_source).trim();
            if s.is_empty() {
                voice_cfg.download_source.clone()
            } else {
                s.to_string()
            }
        };
        let gm = {
            let s = cstr_arg(gpu_mode).trim();
            if s.is_empty() {
                voice_cfg.gpu_mode.clone()
            } else {
                s.to_string()
            }
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        match rt {
            Ok(r) => match r.block_on(xingyu_core::voice_asr::deploy_voice_model_async(
                &data_dir, &mid, &src, &gm,
            )) {
                Ok(_) => {
                    let st = xingyu_core::voice_asr::inspect_voice_status(&data_dir, &voice_cfg);
                    to_c_json(&serde_json::json!({"ok": true, "status": st}))
                }
                Err(e) => to_c_json(&serde_json::json!({"ok": false, "error": e})),
            },
            Err(e) => to_c_json(&serde_json::json!({"ok": false, "error": e.to_string()})),
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_voice_cancel_download(expected_task_id: u64) -> c_int {
    ffi_int(|| {
        // B03: Zero task_id is strictly rejected (never acts as a wildcard global cancel)!
        if xingyu_core::voice_asr::cancel_voice_task(expected_task_id) {
            1
        } else {
            0
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_voice_delete_model_json(
    handle: *mut XingYuHandle,
    model_id: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let (data_dir, voice_cfg) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({"ok": false, "error": "引擎句柄已关闭"}));
            }
            (core.data_dir.clone(), core.settings.voice.clone())
        };
        let mid = cstr_arg(model_id).trim();
        match xingyu_core::voice_asr::delete_voice_model(&data_dir, mid) {
            Ok(freed) => {
                let st = xingyu_core::voice_asr::inspect_voice_status(&data_dir, &voice_cfg);
                to_c_json(&serde_json::json!({"ok": true, "freed_bytes": freed, "status": st}))
            }
            Err(e) => to_c_json(&serde_json::json!({"ok": false, "error": e})),
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_voice_uninstall_runtime_json(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let (data_dir, voice_cfg) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({"ok": false, "error": "引擎句柄已关闭"}));
            }
            (core.data_dir.clone(), core.settings.voice.clone())
        };
        match xingyu_core::voice_asr::uninstall_sherpa_runtime(&data_dir) {
            Ok(freed) => {
                let st = xingyu_core::voice_asr::inspect_voice_status(&data_dir, &voice_cfg);
                to_c_json(&serde_json::json!({"ok": true, "freed_bytes": freed, "status": st}))
            }
            Err(e) => to_c_json(&serde_json::json!({"ok": false, "error": e})),
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_auto_update_status_json(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let (data_dir, settings) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({"ok": false, "error": "引擎句柄已关闭"}));
            }
            (core.data_dir.clone(), core.settings.clone())
        };
        let view = xingyu_core::auto_updater::inspect_auto_update_status(&data_dir, &settings);
        to_c_json(&view)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_record_app_update_checked(handle: *mut XingYuHandle) -> c_int {
    ffi_int(|| {
        let Some(arc) = lookup_handle(handle) else {
            return 0;
        };
        let data_dir = {
            let Ok(core) = arc.lock() else {
                return 0;
            };
            if core.closed {
                return 0;
            }
            core.data_dir.clone()
        };
        if xingyu_core::auto_updater::record_app_update_checked(&data_dir).is_ok() {
            1
        } else {
            0
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_update_installed_extra_dicts_json(
    handle: *mut XingYuHandle,
    only_ids_csv: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let (data_dir, settings) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({"ok": false, "error": "引擎句柄已关闭"}));
            }
            (core.data_dir.clone(), core.settings.clone())
        };
        let ids_vec: Vec<String> = cstr_arg(only_ids_csv)
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let only_slice = if ids_vec.is_empty() {
            None
        } else {
            Some(ids_vec.as_slice())
        };
        let rt = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(r) => r,
            Err(e) => {
                return to_c_json(
                    &serde_json::json!({"ok": false, "error": format!("创建异步运行时失败: {e}")}),
                );
            }
        };
        match rt.block_on(
            xingyu_core::auto_updater::update_installed_extra_dicts_async(
                &data_dir,
                &settings,
                only_slice,
                |_| {},
            ),
        ) {
            Ok(report) => {
                // UP04: Reload updated extra dicts OFF-LOCK (never blocking keystrokes inside arc.lock()!)
                // and propagate any reload error explicitly instead of swallowing it.
                if report.updated > 0 {
                    if let Err(reload_err) = reload_settings_off_lock_inner(&arc) {
                        return to_c_json(&serde_json::json!({
                            "ok": false,
                            "error": format!("词库已写入磁盘，但热重载失败: {reload_err}"),
                            "reload_failed": true,
                            "report": report
                        }));
                    }
                }
                let all_failed = report.checked > 0 && report.failed == report.checked && report.updated == 0;
                to_c_json(&serde_json::json!({
                    "ok": !all_failed,
                    "error": if all_failed { report.summary.clone() } else { String::new() },
                    "report": report
                }))
            }
            Err(e) => to_c_json(&serde_json::json!({"ok": false, "error": e})),
        }
    })
}

/// B10: Cleans up stranded legacy local Track B (`ai_*`) voice directories on mobile upgrades from <=v1.4.0.
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_cleanup_legacy_mobile_ai_models_json(
    handle: *mut XingYuHandle,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let data_dir = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({"ok": false, "freed_bytes": 0}));
            }
            core.data_dir.clone()
        };
        let (freed, errors) = xingyu_core::voice_asr::cleanup_legacy_mobile_ai_models(&data_dir);
        to_c_json(&serde_json::json!({
            "ok": errors.is_empty(),
            "freed_bytes": freed,
            "errors": errors,
        }))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_update_installed_models_json(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let (data_dir, settings) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({"ok": false, "error": "引擎句柄已关闭"}));
            }
            (core.data_dir.clone(), core.settings.clone())
        };
        let rt = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(r) => r,
            Err(e) => {
                return to_c_json(
                    &serde_json::json!({"ok": false, "error": format!("创建异步运行时失败: {e}")}),
                );
            }
        };
        match rt.block_on(xingyu_core::auto_updater::update_installed_models_async(
            &data_dir,
            &settings,
            |_| {},
        )) {
            Ok(report) => to_c_json(&serde_json::json!({"ok": true, "report": report})),
            Err(e) => to_c_json(&serde_json::json!({"ok": false, "error": e})),
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_check_windows_update_if_due_json(
    handle: *mut XingYuHandle,
    current_version: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let (data_dir, settings) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({"checked": false, "due": false, "has_update": false}));
            }
            (core.data_dir.clone(), core.settings.clone())
        };
        let view = xingyu_core::auto_updater::inspect_auto_update_status(&data_dir, &settings);
        if !view.app_due {
            return to_c_json(&serde_json::json!({
                "checked": false,
                "due": false,
                "has_update": false,
                "latest_version": ""
            }));
        }
        #[cfg(target_os = "windows")]
        {
            let cur = cstr_arg(current_version).trim();
            let cur_ver = if cur.is_empty() {
                env!("CARGO_PKG_VERSION")
            } else {
                cur
            };
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(r) => r,
                Err(e) => {
                    return to_c_json(&serde_json::json!({
                        "checked": false,
                        "due": true,
                        "has_update": false,
                        "error": format!("创建异步运行时失败: {e}")
                    }));
                }
            };
            match rt.block_on(xingyu_core::updater::check_windows_update(cur_ver)) {
                Ok(info) => {
                    let _ = xingyu_core::auto_updater::record_app_update_checked(&data_dir);
                    to_c_json(&serde_json::json!({
                        "checked": true,
                        "due": true,
                        "has_update": info.has_update,
                        "latest_version": info.latest_version,
                        "info": info
                    }))
                }
                Err(e) => to_c_json(&serde_json::json!({
                    "checked": false,
                    "due": true,
                    "has_update": false,
                    "error": e
                })),
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = current_version;
            to_c_json(&serde_json::json!({
                "checked": false,
                "due": false,
                "has_update": false,
                "latest_version": ""
            }))
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_voice_stop_server_json(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let (data_dir, voice_cfg) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({"ok": false, "error": "引擎句柄已关闭"}));
            }
            (core.data_dir.clone(), core.settings.voice.clone())
        };
        xingyu_core::voice_asr::unload_all_sherpa_recognizers();
        match xingyu_core::voice_asr::stop_llama_asr_server(&data_dir) {
            Ok(stopped) => {
                let st = xingyu_core::voice_asr::inspect_voice_status(&data_dir, &voice_cfg);
                to_c_json(&serde_json::json!({"ok": true, "stopped": stopped, "status": st}))
            }
            Err(e) => {
                let st = xingyu_core::voice_asr::inspect_voice_status(&data_dir, &voice_cfg);
                to_c_json(&serde_json::json!({"ok": false, "stopped": false, "error": e, "status": st}))
            }
        }
    })
}

fn read_fresh_voice_and_ai_settings_strict(
    core: &XingYuCore,
) -> Result<(xingyu_core::settings::VoiceSettings, xingyu_core::settings::AiSettings), String> {
    let settings_path = core.data_dir.join("settings.json");
    // N03: Fail closed when settings.json is missing or unreadable (NEVER fall back to stale in-memory config!)
    let raw = std::fs::read_to_string(&settings_path)
        .map_err(|e| format!("未找到或无法读取已保存的语音配置，请先保存设置后再试: {e}"))?;
    let parsed = xingyu_core::settings::parse_settings_json_strict_preserve_consent(&raw)
        .map_err(|e| format!("解析最新语音配置失败: {e}"))?;
    Ok((parsed.voice, parsed.ai))
}

fn verify_expected_voice_target(
    voice_cfg: &xingyu_core::settings::VoiceSettings,
    req: &xingyu_core::voice_asr::VoiceTargetRequest,
) -> Result<(), String> {
    if let Some(ref exp_mid) = req.expected_model_id {
        if req.track_kind() == xingyu_core::voice_asr::VoiceTrack::Ai {
            if !voice_cfg.ai_mixed_enabled {
                return Err("AI 语音混合听写已关闭，已取消启动".to_string());
            }
            if voice_cfg.ai_model_id != *exp_mid {
                return Err("语音模型配置已变更，请确认后重试".to_string());
            }
        }
    }
    if req.track_kind() == xingyu_core::voice_asr::VoiceTrack::Ai
        && voice_cfg.ai_model_id == "ai_custom_api"
    {
        // N04: Strictly verify full normalized URL (scheme + host + port + path + query), catching same-origin path changes!
        if let Some(ref exp_url) = req.expected_api_url {
            let live_norm = xingyu_core::voice_asr::normalize_voice_api_url(&voice_cfg.custom_api_url);
            let exp_norm = xingyu_core::voice_asr::normalize_voice_api_url(exp_url);
            if live_norm.is_empty() || live_norm != exp_norm {
                return Err("自定义语音 API 完整地址尚未保存或已变更，请先保存后再试".to_string());
            }
        } else if let Some(ref exp_orig) = req.expected_api_origin {
            let live_orig = xingyu_core::voice_asr::voice_url_origin(&voice_cfg.custom_api_url);
            if live_orig.is_empty() || live_orig != *exp_orig {
                return Err("自定义语音 API 地址尚未保存或已变更，请先保存后再试".to_string());
            }
        }
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_voice_start_capture_json(
    handle: *mut XingYuHandle,
    track: *const c_char,
    active_lang_hint: *const c_char,
    is_traditional: c_int,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some((arc, closed_atomic)) = lookup_handle_with_closed(handle) else {
            return ptr::null_mut();
        };
        let req = xingyu_core::voice_asr::VoiceTargetRequest::parse(cstr_arg(track));
        let t = req.track_kind();
        let (voice_cfg, ai_cfg, snap_lang, snap_tw, snap_variant_gen) = {
            let Ok(mut core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed || closed_atomic.load(std::sync::atomic::Ordering::SeqCst) {
                return to_c_json(&serde_json::json!({"ok": false, "error": "引擎句柄已关闭"}));
            }
            // N03 + N04 + R302 + R502: Snapshot variant_settings_gen BEFORE cloning voice settings under lock
            // so any settings update racing with capture_op_lock or cpal init is merged cleanly!
            let v_gen = xingyu_core::voice_asr::voice_variant_settings_gen();
            let (v_cfg, a_cfg) = if req.expected_model_id.is_some()
                || req.expected_api_origin.is_some()
                || req.expected_api_url.is_some()
            {
                match read_fresh_voice_and_ai_settings_strict(&core) {
                    Ok(pair) => pair,
                    Err(e) => return to_c_json(&serde_json::json!({"ok": false, "error": e})),
                }
            } else {
                (core.settings.voice.clone(), core.settings.ai.clone())
            };
            if let Err(e) = verify_expected_voice_target(&v_cfg, &req) {
                return to_c_json(&serde_json::json!({"ok": false, "error": e}));
            }
            let (_, snap_opt) = core.snapshot_atomic();
            let (auto_lang, snap_tw) = match snap_opt {
                Some(ref snap) => {
                    let al = if snap.is_ja_mode {
                        "ja"
                    } else if snap.is_ascii_mode {
                        "en"
                    } else {
                        "zh"
                    };
                    (al, snap.is_traditional)
                }
                None => ("zh", core.settings.input.schema_id == "wanxiang_pro_tw"),
            };
            (v_cfg, a_cfg, auto_lang.to_string(), snap_tw, v_gen)
        };
        let lang_in = cstr_arg(active_lang_hint).trim();
        let eff_lang = if lang_in.is_empty() {
            snap_lang.as_str()
        } else {
            lang_in
        };
        let eff_tw = if is_traditional < 0 {
            snap_tw
        } else {
            is_traditional != 0
        };
        let owner_id = handle as usize as u64;
        let opts = xingyu_core::voice_asr::VoiceCaptureStartOpts {
            owner_id,
            caller_tag: req.caller_tag.as_deref().unwrap_or(""),
            owner_epoch: req.owner_epoch,
            allow_preempt_other_owner: req.allow_preempt.unwrap_or(true),
            closed_flag: Some(closed_atomic),
            ai_settings: &ai_cfg,
            variant_settings_gen: Some(snap_variant_gen),
        };
        match xingyu_core::voice_asr::start_voice_capture_checked(
            opts, &voice_cfg, t, eff_lang, eff_tw,
        ) {
            Ok(hud) => to_c_json(&serde_json::json!({"ok": true, "hud": hud})),
            Err(e) => to_c_json(&serde_json::json!({"ok": false, "error": e})),
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_voice_stop_and_transcribe_json(handle: *mut XingYuHandle) -> *mut c_char {
    xingyu_voice_stop_and_transcribe_capture_json(handle, 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_voice_stop_and_transcribe_capture_json(
    handle: *mut XingYuHandle,
    expected_capture_id: u64,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let (data_dir, ai_cfg, hotwords) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({"ok": false, "error": "引擎句柄已关闭"}));
            }
            (
                core.data_dir.clone(),
                core.settings.ai.clone(),
                collect_voice_hotwords(&core),
            )
        };
        // A09 + A12: Verify handle ownership & optional capture_id, using VoiceSettings snapshot captured at start!
        let owner_id = handle as usize as u64;
        let cid_opt = if expected_capture_id == 0 {
            None
        } else {
            Some(expected_capture_id)
        };
        let res = xingyu_core::voice_asr::stop_and_transcribe_voice_for_owner_and_id(
            owner_id, cid_opt, &data_dir, None, &ai_cfg, &hotwords,
        );
        to_c_json(&res)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_voice_cancel_capture_for_handle(
    handle: *mut XingYuHandle,
    expected_capture_id: u64,
) -> c_int {
    ffi_int(|| {
        let owner_id = handle as usize as u64;
        if owner_id == 0 {
            return 0;
        }
        let cid_opt = if expected_capture_id == 0 {
            None
        } else {
            Some(expected_capture_id)
        };
        if xingyu_core::voice_asr::cancel_voice_capture_for_owner_and_id(Some(owner_id), cid_opt) {
            1
        } else {
            0
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_voice_cancel_capture() -> c_int {
    ffi_int(|| {
        // A12: Never allow unauthenticated no-arg cancel to bypass handle ownership (only owner 0)!
        if xingyu_core::voice_asr::cancel_voice_capture_for_owner_and_id(Some(0), None) {
            1
        } else {
            0
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_voice_poll_hud_json() -> *mut c_char {
    ffi_ptr(|| to_c_json(&xingyu_core::voice_asr::poll_voice_hud_snapshot()))
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_voice_set_variant_override_json(variant: *const c_char) -> *mut c_char {
    ffi_ptr(|| {
        let arg = cstr_arg(variant);
        if arg.trim() == "?" {
            let (cur, vgen) = xingyu_core::voice_asr::query_effective_voice_variant();
            return to_c_json(&serde_json::json!({"ok": true, "variant": cur, "settings_gen": vgen}));
        }
        let (cur, vgen) = xingyu_core::voice_asr::set_voice_variant_override_with_gen(arg);
        to_c_json(&serde_json::json!({"ok": true, "variant": cur, "settings_gen": vgen}))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_voice_transcribe_pcm16_json(
    handle: *mut XingYuHandle,
    pcm_ptr: *const i16,
    sample_count: c_int,
    sample_rate: c_int,
    track: *const c_char,
    active_lang_hint: *const c_char,
    is_traditional: c_int,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let req = xingyu_core::voice_asr::VoiceTargetRequest::parse(cstr_arg(track));
        let t = req.track_kind();
        let (data_dir, voice_cfg, ai_cfg, hotwords) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({"ok": false, "error": "引擎句柄已关闭"}));
            }
            // N04: Read fresh persisted settings under the SAME lock and verify full normalized target URL!
            let (v_cfg, a_cfg) = if req.expected_model_id.is_some()
                || req.expected_api_origin.is_some()
                || req.expected_api_url.is_some()
            {
                match read_fresh_voice_and_ai_settings_strict(&core) {
                    Ok(pair) => pair,
                    Err(e) => return to_c_json(&serde_json::json!({"ok": false, "error": e})),
                }
            } else {
                (core.settings.voice.clone(), core.settings.ai.clone())
            };
            if let Err(e) = verify_expected_voice_target(&v_cfg, &req) {
                return to_c_json(&serde_json::json!({"ok": false, "error": e}));
            }
            (
                core.data_dir.clone(),
                v_cfg,
                a_cfg,
                collect_voice_hotwords(&core),
            )
        };
        let count = sample_count.max(0) as usize;
        let samples_f32: Vec<f32> = if !pcm_ptr.is_null() && count > 0 {
            let slice = unsafe { std::slice::from_raw_parts(pcm_ptr, count) };
            let raw_f32: Vec<f32> = slice.iter().map(|&s| s as f32 / 32768.0).collect();
            xingyu_core::voice_asr::resample_linear_to_16k(
                &raw_f32,
                sample_rate.max(8000) as u32,
            )
        } else {
            Vec::new()
        };
        let res = xingyu_core::voice_asr::transcribe_pcm_f32_16k(
            &data_dir,
            &voice_cfg,
            &ai_cfg,
            &samples_f32,
            t,
            cstr_arg(active_lang_hint),
            is_traditional != 0,
            &hotwords,
        );
        to_c_json(&res)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_voice_finalize_transcript_json(
    handle: *mut XingYuHandle,
    raw_text: *const c_char,
    api_lang: *const c_char,
    pcm_ptr: *const i16,
    sample_count: c_int,
    track: *const c_char,
    active_lang_hint: *const c_char,
    is_traditional: c_int,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let variant_setting = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({"ok": false, "error": "引擎句柄已关闭"}));
            }
            core.settings.voice.mandarin_variant.clone()
        };
        let count = sample_count.max(0) as usize;
        let samples_f32: Vec<f32> = if !pcm_ptr.is_null() && count > 0 {
            let slice = unsafe { std::slice::from_raw_parts(pcm_ptr, count) };
            slice.iter().map(|&s| s as f32 / 32768.0).collect()
        } else {
            Vec::new()
        };
        let t = xingyu_core::voice_asr::VoiceTrack::parse(cstr_arg(track));
        let (text, detected_lang, detected_variant, dialect_label) =
            xingyu_core::voice_asr::finalize_voice_transcript(
                cstr_arg(raw_text),
                cstr_arg(api_lang),
                &samples_f32,
                t,
                cstr_arg(active_lang_hint),
                is_traditional != 0,
                &variant_setting,
            );
        // N16: Tag-only or whitespace-only transcripts must report ok=false!
        if text.trim().is_empty() {
            return to_c_json(&serde_json::json!({
                "ok": false,
                "text": "",
                "detected_lang": detected_lang,
                "detected_variant": detected_variant,
                "dialect_label": dialect_label,
                "error": "未识别到清晰语音",
            }));
        }
        to_c_json(&serde_json::json!({
            "ok": true,
            "text": text,
            "detected_lang": detected_lang,
            "detected_variant": detected_variant,
            "dialect_label": dialect_label,
        }))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_voice_start_lan_relay_json(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let (data_dir, voice_cfg, ai_cfg) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({"ok": false, "error": "引擎句柄已关闭"}));
            }
            (
                core.data_dir.clone(),
                core.settings.voice.clone(),
                core.settings.ai.clone(),
            )
        };
        match xingyu_core::voice_asr::start_voice_lan_relay(&data_dir, &voice_cfg, &ai_cfg) {
            Ok((port, urls)) => {
                let st = xingyu_core::voice_asr::inspect_voice_status(&data_dir, &voice_cfg);
                to_c_json(&serde_json::json!({"ok": true, "port": port, "urls": urls, "status": st}))
            }
            Err(e) => to_c_json(&serde_json::json!({"ok": false, "error": e})),
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_voice_stop_lan_relay_json(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let (data_dir, voice_cfg) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({"ok": false, "error": "引擎句柄已关闭"}));
            }
            (core.data_dir.clone(), core.settings.voice.clone())
        };
        let stopped = xingyu_core::voice_asr::stop_voice_lan_relay();
        let st = xingyu_core::voice_asr::inspect_voice_status(&data_dir, &voice_cfg);
        to_c_json(&serde_json::json!({"ok": true, "stopped": stopped, "status": st}))
    })
}

/// IC07C + R20-11: Validate candidate settings JSON strictly requiring a non-duplicate-key JSON object root
/// (`{...}`, rejecting `[]` / duplicate keys / out-of-range timestamps!) and exact field constraints!
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_validate_settings_json(json_utf8: *const c_char) -> c_int {
    ffi_int(|| {
        let raw = cstr_arg(json_utf8);
        match xingyu_core::settings::parse_settings_json_strict_preserve_consent(raw) {
            Ok(s) => {
                if s.input.page_size < 1 || s.input.page_size > 12 {
                    return 0;
                }
                if s.dict.custom_phrases.len() > 2000 {
                    return 0;
                }
                1
            }
            Err(_) => 0,
        }
    })
}

/// R20-15: Validate raw UTF-8 JSON bytes have an object root (`{...}`) with ZERO duplicate keys at ANY depth!
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_validate_json_object_no_dup_keys(json_utf8: *const c_char) -> c_int {
    ffi_int(|| {
        if json_utf8.is_null() {
            return 0;
        }
        let Ok(raw) = unsafe { CStr::from_ptr(json_utf8) }.to_str() else {
            return 0;
        };
        if raw.is_empty() || raw.len() > 1024 * 1024 {
            return 0;
        }
        if xingyu_core::evolution::validate_json_root_object_no_dup_keys(raw).is_ok() {
            1
        } else {
            0
        }
    })
}

/// R26-30: Produce Rust's exact canonical syncable `XingYuSettings` JSON bytes (struct-field order,
/// scrubbed local-only sections, cleared `custom_phrases`, expanded serde defaults) so Swift iCloud
/// sync uses the 100% identical tie-break byte order and schema projection as Rust E2EE sync!
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_canonical_syncable_settings_json(json_utf8: *const c_char) -> *mut c_char {
    ffi_ptr(|| {
        if json_utf8.is_null() {
            return ptr::null_mut();
        }
        let Ok(raw) = unsafe { CStr::from_ptr(json_utf8) }.to_str() else {
            return ptr::null_mut();
        };
        if raw.is_empty() || raw.len() > 1024 * 1024 {
            return ptr::null_mut();
        }
        let Ok(s) = xingyu_core::settings::parse_settings_json_strict_preserve_consent(raw) else {
            return ptr::null_mut();
        };
        if s.input.page_size < 1 || s.input.page_size > 12 || s.dict.custom_phrases.len() > 2000 {
            return ptr::null_mut();
        }
        let Ok(bytes) = xingyu_core::e2ee_sync::canonical_syncable_settings_json_bytes(&s) else {
            return ptr::null_mut();
        };
        let Ok(text) = String::from_utf8(bytes) else {
            return ptr::null_mut();
        };
        match CString::new(text) {
            Ok(cs) => cs.into_raw(),
            Err(_) => ptr::null_mut(),
        }
    })
}

/// R26-29: Pure-UTF-8 iCloud KVS `xy_userfreq_v1` blob decoder (supporting both v2 envelopes and
/// legacy v1 word->count maps) that NEVER passes user words or tombstones through Swift's
/// NFC/NFD-folding `[String: Any]` dictionary! Returns `{"freq_json":"...","evo_json":"...","cleared_at_ms":...,"updated_at_ms":...}`.
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_icloud_decode_userfreq_blob_json(
    raw_json_utf8: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        if raw_json_utf8.is_null() {
            return ptr::null_mut();
        }
        let Ok(raw) = unsafe { CStr::from_ptr(raw_json_utf8) }.to_str() else {
            return ptr::null_mut();
        };
        if raw.is_empty() || raw.len() > 512 * 1024 {
            return ptr::null_mut();
        }
        if xingyu_core::evolution::validate_json_root_object_no_dup_keys(raw).is_err() {
            return ptr::null_mut();
        }
        let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(raw)
        else {
            return ptr::null_mut();
        };
        let parse_epoch_ms = |v: &serde_json::Value| -> Option<i64> {
            let u = v.as_u64()?;
            if u <= xingyu_core::evolution::MAX_VALID_EPOCH_MS as u64 {
                Some(u as i64)
            } else {
                None
            }
        };
        let parse_day = |v: &serde_json::Value| -> Option<u32> {
            let u = v.as_u64()?;
            if u <= xingyu_core::evolution::MAX_VALID_EPOCH_DAY as u64 {
                Some(u as u32)
            } else {
                None
            }
        };
        let parse_pos_count = |v: &serde_json::Value| -> Option<u32> {
            let u = v.as_u64()?;
            if u >= 1 && u <= u32::MAX as u64 {
                Some(u as u32)
            } else {
                None
            }
        };

        let has_v2_version = map
            .get("version")
            .and_then(|v| v.as_u64())
            .is_some_and(|v| v >= 2);
        let looks_like_plain_legacy = !matches!(map.get("freq"), Some(serde_json::Value::Object(_)))
            && map.values().all(|v| parse_pos_count(v).is_some());

        let mut freq_map: std::collections::BTreeMap<String, u32> =
            std::collections::BTreeMap::new();
        let mut evo = xingyu_core::evolution::UserEvolutionData::new();
        let updated_at_ms: i64;

        if has_v2_version && !looks_like_plain_legacy {
            let Some(serde_json::Value::Object(fdict)) = map.get("freq") else {
                return ptr::null_mut();
            };
            if let Some(raw_c) = map.get("cleared_at_ms") {
                let Some(c) = parse_epoch_ms(raw_c) else {
                    return ptr::null_mut();
                };
                evo.cleared_at_ms = c;
            }
            updated_at_ms = if let Some(raw_u) = map.get("updated_at_ms") {
                let Some(u) = parse_epoch_ms(raw_u) else {
                    return ptr::null_mut();
                };
                u
            } else {
                0
            };
            if let Some(raw_fg) = map.get("forgotten_words") {
                let serde_json::Value::Object(fg) = raw_fg else {
                    return ptr::null_mut();
                };
                for (k, v) in fg {
                    if k.is_empty() || k.len() > 64 {
                        return ptr::null_mut();
                    }
                    let Some(d) = parse_day(v) else {
                        return ptr::null_mut();
                    };
                    if d > 0
                        && xingyu_core::evolution::is_valid_learnable_key(k)
                        && !xingyu_core::evolution::is_sensitive_forget_input(k)
                    {
                        evo.forgotten_words.insert(k.clone(), d);
                    }
                }
            }
            if let Some(raw_fm) = map.get("forgotten_at_ms") {
                let serde_json::Value::Object(fm) = raw_fm else {
                    return ptr::null_mut();
                };
                for (k, v) in fm {
                    if k.is_empty() || k.len() > 64 {
                        return ptr::null_mut();
                    }
                    let Some(ts) = parse_epoch_ms(v) else {
                        return ptr::null_mut();
                    };
                    if ts > 0
                        && xingyu_core::evolution::is_valid_learnable_key(k)
                        && !xingyu_core::evolution::is_sensitive_forget_input(k)
                    {
                        evo.forgotten_at_ms.insert(k.clone(), ts);
                    }
                }
            }
            if let Some(raw_wt) = map.get("word_updated_ms") {
                let serde_json::Value::Object(wt) = raw_wt else {
                    return ptr::null_mut();
                };
                for (k, v) in wt {
                    if k.is_empty() || k.len() > 64 {
                        return ptr::null_mut();
                    }
                    let Some(ts) = parse_epoch_ms(v) else {
                        return ptr::null_mut();
                    };
                    if ts > 0 && xingyu_core::evolution::is_safe_user_freq_key(k) {
                        evo.word_updated_ms.insert(k.clone(), ts);
                    }
                }
            }
            if let Some(raw_wd) = map.get("word_days") {
                let serde_json::Value::Object(wd) = raw_wd else {
                    return ptr::null_mut();
                };
                for (k, v) in wd {
                    if k.is_empty() || k.len() > 64 {
                        return ptr::null_mut();
                    }
                    let Some(d) = parse_day(v) else {
                        return ptr::null_mut();
                    };
                    if d > 0 && xingyu_core::evolution::is_safe_cjk_word(k) {
                        evo.word_days.insert(k.clone(), d);
                    }
                }
            }
            for (k, v) in fdict {
                if k.is_empty() || k.len() > 64 {
                    return ptr::null_mut();
                }
                let Some(c) = parse_pos_count(v) else {
                    return ptr::null_mut();
                };
                if xingyu_core::evolution::is_safe_user_freq_key(k) {
                    freq_map.insert(k.clone(), c.min(50_000));
                }
            }
        } else {
            updated_at_ms = 0;
            for (k, v) in &map {
                if k.is_empty() || k.len() > 64 {
                    return ptr::null_mut();
                }
                let Some(c) = parse_pos_count(v) else {
                    return ptr::null_mut();
                };
                if xingyu_core::evolution::is_safe_user_freq_key(k) {
                    freq_map.insert(k.clone(), c.min(50_000));
                }
            }
        }

        let Ok(freq_json) = serde_json::to_string(&freq_map) else {
            return ptr::null_mut();
        };
        let Ok(evo_json) = serde_json::to_string(&evo) else {
            return ptr::null_mut();
        };
        to_c_json(&serde_json::json!({
            "freq_json": freq_json,
            "evo_json": evo_json,
            "cleared_at_ms": evo.cleared_at_ms,
            "updated_at_ms": updated_at_ms,
        }))
    })
}

/// R26-29: Pure-UTF-8 iCloud KVS `xy_userfreq_v1` v2 envelope encoder preserving 100% of raw UTF-8
/// `forgotten_words` & `forgotten_at_ms` keys (zero NFC/NFD folding!) and binary-searching surviving
/// `freq` entries to fit strictly within `max_payload_bytes`. Returns NULL if tombstones alone exceed limit.
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_icloud_encode_userfreq_envelope_json(
    freq_json_utf8: *const c_char,
    evo_json_utf8: *const c_char,
    fallback_updated_at_ms: i64,
    max_cloud_entries: c_int,
    max_payload_bytes: c_int,
) -> *mut c_char {
    ffi_ptr(|| {
        if freq_json_utf8.is_null()
            || evo_json_utf8.is_null()
            || max_cloud_entries < 0
            || max_payload_bytes <= 0
            || max_payload_bytes > 512 * 1024
            || fallback_updated_at_ms < 0
            || fallback_updated_at_ms > xingyu_core::evolution::MAX_VALID_EPOCH_MS
        {
            return ptr::null_mut();
        }
        let Ok(f_raw) = unsafe { CStr::from_ptr(freq_json_utf8) }.to_str() else {
            return ptr::null_mut();
        };
        let Ok(e_raw) = unsafe { CStr::from_ptr(evo_json_utf8) }.to_str() else {
            return ptr::null_mut();
        };
        if f_raw.is_empty()
            || f_raw.len() > 512 * 1024
            || e_raw.is_empty()
            || e_raw.len() > 512 * 1024
        {
            return ptr::null_mut();
        }
        if xingyu_core::evolution::validate_json_root_object_no_dup_keys(f_raw).is_err()
            || xingyu_core::evolution::validate_json_root_object_no_dup_keys(e_raw).is_err()
        {
            return ptr::null_mut();
        }
        let Ok(freq_map) = serde_json::from_str::<std::collections::BTreeMap<String, u32>>(f_raw)
        else {
            return ptr::null_mut();
        };
        let Ok(evo) = serde_json::from_str::<xingyu_core::evolution::UserEvolutionData>(e_raw)
        else {
            return ptr::null_mut();
        };
        if evo.validate_timestamps().is_err() {
            return ptr::null_mut();
        }

        let max_bytes = max_payload_bytes as usize;
        let cleared_at_ms = evo.cleared_at_ms;
        let fg_full: std::collections::BTreeMap<&str, u32> = evo
            .forgotten_words
            .iter()
            .filter(|(_, d)| **d > 0)
            .map(|(k, &d)| (k.as_str(), d))
            .collect();
        let fg_ms_full: std::collections::BTreeMap<&str, i64> = evo
            .forgotten_at_ms
            .iter()
            .filter(|(k, ts)| **ts > 0 && fg_full.contains_key(k.as_str()))
            .map(|(k, &ts)| (k.as_str(), ts))
            .collect();

        let mut sorted_pairs: Vec<(&str, u32)> = freq_map
            .iter()
            .filter(|(_, c)| **c > 0)
            .map(|(k, &c)| (k.as_str(), c))
            .collect();
        sorted_pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.as_bytes().cmp(b.0.as_bytes())));

        #[derive(serde::Serialize)]
        struct ICloudUserFreqEnvelopeV2<'a> {
            cleared_at_ms: i64,
            #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
            forgotten_at_ms: &'a std::collections::BTreeMap<&'a str, i64>,
            forgotten_words: &'a std::collections::BTreeMap<&'a str, u32>,
            freq: std::collections::BTreeMap<&'a str, u32>,
            updated_at_ms: i64,
            version: u32,
            #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
            word_days: std::collections::BTreeMap<&'a str, u32>,
            word_updated_ms: std::collections::BTreeMap<&'a str, i64>,
        }

        let serialize = |limit: usize| -> Option<String> {
            let mut slice_freq: std::collections::BTreeMap<&str, u32> =
                std::collections::BTreeMap::new();
            let mut slice_ts: std::collections::BTreeMap<&str, i64> =
                std::collections::BTreeMap::new();
            let mut slice_wd: std::collections::BTreeMap<&str, u32> =
                std::collections::BTreeMap::new();
            let mut slice_max_ts: i64 = 0;
            for &(k, v) in sorted_pairs.iter().take(limit) {
                slice_freq.insert(k, v);
                if let Some(&ts) = evo.word_updated_ms.get(k) {
                    if ts > 0 {
                        slice_ts.insert(k, ts);
                        if ts > slice_max_ts {
                            slice_max_ts = ts;
                        }
                    }
                }
                if let Some(&wd) = evo.word_days.get(k) {
                    if wd > 0 {
                        slice_wd.insert(k, wd);
                    }
                }
            }
            let slice_updated_at_ms = if slice_max_ts > 0 {
                cleared_at_ms.max(slice_max_ts)
            } else if slice_freq.is_empty() {
                cleared_at_ms
            } else {
                cleared_at_ms.max(fallback_updated_at_ms)
            };
            let env = ICloudUserFreqEnvelopeV2 {
                cleared_at_ms,
                forgotten_at_ms: &fg_ms_full,
                forgotten_words: &fg_full,
                freq: slice_freq,
                updated_at_ms: slice_updated_at_ms,
                version: 2,
                word_days: slice_wd,
                word_updated_ms: slice_ts,
            };
            let s = serde_json::to_string(&env).ok()?;
            if s.len() <= max_bytes {
                Some(s)
            } else {
                None
            }
        };

        let Some(empty_str) = serialize(0) else {
            return ptr::null_mut();
        };
        let max_try = sorted_pairs.len().min(max_cloud_entries as usize);
        let best = if max_try == 0 {
            empty_str
        } else if let Some(full_str) = serialize(max_try) {
            full_str
        } else {
            let mut lo = 0usize;
            let mut hi = max_try;
            let mut cur_best = empty_str;
            while lo + 1 < hi {
                let mid = (lo + hi) / 2;
                if let Some(s) = serialize(mid) {
                    cur_best = s;
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            cur_best
        };
        match CString::new(best) {
            Ok(cs) => cs.into_raw(),
            Err(_) => ptr::null_mut(),
        }
    })
}

/// IC08 + IC09: Return exact Rust-resolved active profile directory & strict UTF-8 session status,
/// AND verify disk session matches this handle's loaded `core.session` so stale handles report `valid=false`!
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_active_profile_info_json(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(core) = arc.lock() else {
            return ptr::null_mut();
        };
        if core.closed {
            return ptr::null_mut();
        }
        let auth_path = core.data_dir.join("auth_session.json");
        let mem_id = core
            .session
            .as_ref()
            .map(|s| (s.user.user_id.as_str(), s.server_url.as_str()));
        let (has_session, valid, profile_dir) = match std::fs::read_to_string(&auth_path) {
            Ok(raw) => match serde_json::from_str::<xingyu_core::sync_client::AuthSession>(&raw) {
                Ok(sess) => {
                    let disk_id = Some((sess.user.user_id.as_str(), sess.server_url.as_str()));
                    if mem_id != disk_id {
                        (true, false, String::new())
                    } else {
                        (
                            true,
                            true,
                            xingyu_core::profile_dir_for(&core.data_dir, Some(&sess))
                                .to_string_lossy()
                                .into_owned(),
                        )
                    }
                }
                Err(_) => (true, false, String::new()),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if mem_id.is_some() {
                    (false, false, String::new())
                } else {
                    (
                        false,
                        true,
                        xingyu_core::profile_dir_for(&core.data_dir, None)
                            .to_string_lossy()
                            .into_owned(),
                    )
                }
            }
            Err(_) => (false, false, String::new()),
        };
        to_c_json(&serde_json::json!({
            "has_session": has_session,
            "valid": valid,
            "profile_dir": profile_dir,
        }))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_sync_now(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let preflight = {
            let Ok(mut core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({ "ok": false, "cancelled": true, "error": "引擎句柄已关闭" }));
            }
            let Some(s) = core.session.clone() else {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "Not logged in" }));
            };
            let data_dir = core.data_dir.clone();
            let pdir = core.profile_dir();
            // MIG13-A + R17-01: Hold migrate_lock + settings_lock BEFORE network upload to verify live on-disk session
            // identity, live sync toggles, fresh prefs/cursor, reconcile live userdb, AND export upload snapshot!
            type FfiPreflightTuple = (
                XingYuSettings,
                xingyu_core::prefs::CandidatePrefStore,
                ScopedSyncCursor,
                i64,
                Option<String>,
                i64,
            );
            let checked = xingyu_core::settings::with_migrate_lock(
                &data_dir,
                || -> Result<FfiPreflightTuple, String> {
                    let disk_auth_raw = std::fs::read_to_string(data_dir.join("auth_session.json"))
                        .map_err(|_| "CANCELLED:磁盘会话已不存在或已退出，已取消同步上传".to_string())?;
                    let disk_sess: xingyu_core::sync_client::AuthSession =
                        serde_json::from_str(&disk_auth_raw)
                            .map_err(|_| "CANCELLED:磁盘会话已损坏，已取消同步上传".to_string())?;
                    if !xingyu_core::same_auth_session(&disk_sess, &s) {
                        return Err("CANCELLED:磁盘账号会话已重新登录或切换，已取消旧句柄同步上传".into());
                    }
                    xingyu_core::settings::with_settings_lock(
                        &data_dir,
                        || -> Result<FfiPreflightTuple, String> {
                            // R32-10 + R35-07: Recover any pending `.xy_e2ee_tx.journal`, map confirmed profile
                            // switch / `profile_switch.journal` barriers uniformly to `CANCELLED:`!
                            xingyu_core::recover_e2ee_tx_journal_in_lock(&data_dir)?;
                            if data_dir.join("profile_switch.journal").exists() {
                                return Err("CANCELLED:检测到未完成的账号配置切换事务 (profile_switch.journal)，已取消同步".into());
                            }
                            let live_marker = xingyu_core::read_active_profile_marker(&data_dir)?;
                            if live_marker != core.active_profile_marker() {
                                return Err("CANCELLED:磁盘账号配置标记已切换，已取消旧句柄同步".into());
                            }
                            core.verify_live_profile_for_userdb_mutation_in_lock()?;
                            let settings_path = data_dir.join("settings.json");
                            let raw_settings = match std::fs::read_to_string(&settings_path) {
                                Ok(raw) => raw,
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                                    return Err("CANCELLED:设置文件缺失，无法确认当前同步授权".into());
                                }
                                Err(e) => return Err(format!("同步前读取最新设置失败: {e}")),
                            };
                            let mut live_s = xingyu_core::parse_settings_with_explicit_sync_consent(&raw_settings)?;
                            let phrases_path = pdir.join("custom_phrases.json");
                            live_s.dict.custom_phrases = match std::fs::read_to_string(&phrases_path) {
                                Ok(raw) => xingyu_core::e2ee_sync::parse_custom_phrases_strict(&raw)
                                    .map_err(|e| format!("同步前解析最新短语失败: {e}"))?,
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                                Err(e) => return Err(format!("同步前读取最新短语失败: {e}")),
                            };
                            if !live_s.sync.sync_settings && !live_s.sync.sync_prefs && !live_s.sync.sync_userdb {
                                return Err("CANCELLED:磁盘配置已关闭所有同步开关，已取消本次同步".into());
                            }
                            let live_prefs = xingyu_core::prefs::CandidatePrefStore::load_strict(
                                &pdir.join("candidate_prefs.json"),
                            )
                            .map_err(|e| format!("同步前读取最新候选偏好失败: {e}"))?;
                            let disk_cursor = xingyu_core::load_scoped_sync_cursor_strict(
                                &data_dir,
                                &s.server_url,
                                &s.user.user_id,
                            )
                            .map_err(|e| format!("同步前读取最新游标失败: {e}"))?;
                            let (udb, ts) = if live_s.sync.sync_userdb {
                                core.builtin
                                    .drain_and_flush_userdb_for_tx()
                                    .map_err(|e| format!("同步前协调本机词库失败: {e}"))?;
                                core.builtin.export_user_freq_b64()
                            } else {
                                (None, 0)
                            };
                            let clr = xingyu_core::builtin_engine::BuiltinEngine::read_disk_cleared_at_ms_for_dir(&pdir)?;
                            Ok((live_s, live_prefs, disk_cursor, clr, udb, ts))
                        },
                    )
                },
            );
            match checked {
                Ok((live_settings, live_prefs, preflight_cursor, preflight_cleared_ms, udb, ts)) => {
                    let sp = live_settings.sync.sync_prefs;
                    let lan = live_settings.sync.allow_lan_http;
                    // SYNC02 + MIG13-A: Use LIVE on-disk cursor from preflight lock as request baseline!
                    let since = if sp {
                        preflight_cursor.prefs_sync_rev
                    } else {
                        preflight_cursor.sync_rev
                    };
                    let preflight_phrases = live_settings.dict.custom_phrases.clone();
                    let active_marker = core.active_profile_marker().to_string();
                    Ok((
                        s,
                        core.session_gen,
                        active_marker,
                        since,
                        sp,
                        lan,
                        live_settings,
                        preflight_phrases,
                        preflight_cursor,
                        preflight_cleared_ms,
                        live_prefs,
                        udb,
                        ts,
                    ))
                }
                Err(e) => Err(e),
            }
        };
        let (
            sess,
            start_gen,
            expected_marker,
            req_since_rev,
            sync_prefs_enabled,
            allow_lan_http,
            mut settings_snap,
            preflight_phrases,
            preflight_cursor,
            preflight_cleared_ms,
            mut prefs_snap,
            udb_b64,
            udb_ts,
        ) = match preflight {
            Ok(v) => v,
            Err(e) => {
                if let Some(msg) = e.strip_prefix("CANCELLED:") {
                    return to_c_json(&serde_json::json!({ "ok": false, "cancelled": true, "error": msg }));
                }
                return to_c_json(&serde_json::json!({ "ok": false, "error": e }));
            }
        };

        let sync_client = xingyu_core::sync_client::SyncClient::with_lan_http(allow_lan_http);
        let rt = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(r) => r,
            Err(e) => {
                return to_c_json(&serde_json::json!({ "ok": false, "error": e.to_string() }));
            }
        };
        let want_s = settings_snap.sync.sync_settings;
        let want_p = settings_snap.sync.sync_prefs;
        let want_u = settings_snap.sync.sync_userdb;
        let batch_guard_dir = {
            let Ok(core) = arc.lock() else {
                return to_c_json(&serde_json::json!({ "ok": false, "cancelled": true, "error": "核心锁异常" }));
            };
            core.data_dir.clone()
        };
        let pre_batch_guard = || -> Result<(), String> {
            xingyu_core::verify_legacy_sync_batch_guard(
                &batch_guard_dir,
                &expected_marker,
                &sess,
                want_s,
                want_p,
                want_u,
            )
        };
        let res = rt.block_on(sync_client.sync_now_with_guard(
            &sess,
            req_since_rev,
            &mut settings_snap,
            &mut prefs_snap,
            udb_b64,
            udb_ts,
            Some(&pre_batch_guard),
        ));

        match res {
            Ok((outcome, returned_udb, returned_udb_ts)) => {
                // AUTH01 / SYNC06: Verify handle is still open AND session unchanged WHILE HOLDING CORE LOCK!
                let Ok(mut core) = arc.lock() else {
                    return to_c_json(&serde_json::json!({ "ok": false, "cancelled": true, "error": "核心锁异常" }));
                };
                if core.closed
                    || core.session_gen != start_gen
                    || core
                        .session
                        .as_ref()
                        .is_none_or(|cur| !xingyu_core::same_auth_session(cur, &sess))
                {
                    return to_c_json(&serde_json::json!({
                        "ok": false,
                        "cancelled": true,
                        "error": "同步已取消（会话已切换或句柄已关闭）",
                    }));
                }

                // BAR04 + MIG13 + SYNC08 + R16-19 + R18-15 + R18-17 + R18-18: Hold BOTH migrate lock AND settings lock!
                let data_dir = core.data_dir.clone();
                let settings_path = data_dir.join("settings.json");
                let pdir = core.profile_dir();
                let prefs_path = pdir.join("candidate_prefs.json");
                let phrases_path = pdir.join("custom_phrases.json");
                let udb_path = core.builtin.user_freq_path().to_path_buf();
                let udb_bg_path = core.builtin.user_bigrams_path().to_path_buf();
                let udb_evo_path = pdir.join("builtin_user_evolution.json");

                type SyncCommitTuple = (
                    XingYuSettings,
                    bool,
                    Option<xingyu_core::prefs::CandidatePrefStore>,
                    bool,
                    Option<(
                        std::collections::HashMap<String, u32>,
                        std::collections::HashMap<String, u32>,
                        xingyu_core::evolution::UserEvolutionData,
                        i64,
                        [u8; 32],
                        bool,
                    )>,
                    ScopedSyncCursor,
                );
                let commit_res: Result<SyncCommitTuple, (bool, String)> =
                    xingyu_core::settings::with_migrate_lock(&data_dir, || -> Result<SyncCommitTuple, String> {
                        // MIG13 + R18-18: Re-verify FULL on-disk auth_session.json identity inside migrate lock!
                        let disk_auth_raw = std::fs::read_to_string(data_dir.join("auth_session.json"))
                            .map_err(|_| "CANCELLED:磁盘会话已不存在或已迁移，已取消提交同步".to_string())?;
                        let disk_sess: xingyu_core::sync_client::AuthSession =
                            serde_json::from_str(&disk_auth_raw)
                                .map_err(|_| "CANCELLED:磁盘会话已损坏，已取消提交同步".to_string())?;
                        if !xingyu_core::same_auth_session(&disk_sess, &sess) {
                            return Err("CANCELLED:磁盘账号会话已重新登录或切换，已取消提交旧账号同步".into());
                        }

                        xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<SyncCommitTuple, String> {
                            // R32-10 + R35-07: Recover any pending `.xy_e2ee_tx.journal`, map confirmed profile
                            // switch / `profile_switch.journal` barriers uniformly to `CANCELLED:`!
                            xingyu_core::recover_e2ee_tx_journal_in_lock(&data_dir)?;
                            if data_dir.join("profile_switch.journal").exists() {
                                return Err("CANCELLED:检测到未完成的账号配置切换事务 (profile_switch.journal)，已取消提交同步".into());
                            }
                            let live_marker = xingyu_core::read_active_profile_marker(&data_dir)?;
                            if live_marker != expected_marker || live_marker != core.active_profile_marker() {
                                return Err("CANCELLED:磁盘账号配置标记已切换，已取消提交旧句柄同步".into());
                            }
                            core.verify_live_profile_for_userdb_mutation_in_lock()?;
                            std::fs::create_dir_all(&pdir)
                                .map_err(|e| format!("创建账号目录失败: {e}"))?;
                            let raw_settings = match std::fs::read_to_string(&settings_path) {
                                Ok(raw) => raw,
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                                    return Err("CANCELLED:设置文件缺失，无法确认当前同步授权".into());
                                }
                                Err(e) => return Err(format!("读取最新设置失败: {e}")),
                            };
                            let mut locked_next_settings = xingyu_core::parse_settings_with_explicit_sync_consent(&raw_settings)?;
                            locked_next_settings.dict.custom_phrases = match std::fs::read_to_string(&phrases_path) {
                                Ok(raw) => xingyu_core::e2ee_sync::parse_custom_phrases_strict(&raw)
                                    .map_err(|e| format!("解析最新账号短语失败: {e}"))?,
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                                Err(e) => return Err(format!("读取最新账号短语失败: {e}")),
                            };
                            // MIG13: Re-verify live on-disk sync consent toggles right before committing!
                            if !locked_next_settings.sync.sync_settings
                                && !locked_next_settings.sync.sync_prefs
                                && !locked_next_settings.sync.sync_userdb
                            {
                                return Err("CANCELLED:同步开关已在其他进程关闭，已取消写入同步数据".into());
                            }
                            let allow_settings_commit = locked_next_settings.sync.sync_settings;
                            let allow_prefs_commit = sync_prefs_enabled && locked_next_settings.sync.sync_prefs;
                            let allow_udb_commit = locked_next_settings.sync.sync_userdb;

                            // BAR04 + MIG13-C: Preserve disk custom_phrases across merge_remote, then merge ONLY
                            // genuinely new remote phrases (absent from preflight_phrases!) so concurrent local
                            // phrase deletions are NEVER resurrected by the preflight snapshot!
                            let disk_phrases = locked_next_settings.dict.custom_phrases.clone();
                            let s_file_changed = allow_settings_commit
                                && outcome.settings_updated
                                && locked_next_settings.merge_remote(&settings_snap);
                            locked_next_settings.dict.custom_phrases = disk_phrases;
                            let p_phrases_changed = if allow_prefs_commit {
                                xingyu_core::e2ee_sync::merge_legacy_sync_remote_phrases(
                                    &mut locked_next_settings.dict.custom_phrases,
                                    &preflight_phrases,
                                    &settings_snap.dict.custom_phrases,
                                    &pdir.join("deleted_custom_phrases.json"),
                                )?
                            } else {
                                false
                            };
                            let locked_settings_changed = s_file_changed || p_phrases_changed;
                            if locked_settings_changed {
                                xingyu_core::settings::validate_settings_invariants(&locked_next_settings)?;
                            }

                            // MIG13-B: Separate disk write condition (write_prefs) from memory refresh
                            // (committed_prefs = Some(disk_prefs)) so concurrent disk pref edits always refresh memory!
                            let mut committed_prefs: Option<xingyu_core::prefs::CandidatePrefStore> = None;
                            let mut write_prefs = false;
                            if allow_prefs_commit {
                                let mut disk_prefs =
                                    xingyu_core::prefs::CandidatePrefStore::load_strict(&prefs_path)
                                        .map_err(|e| format!("读取最新候选偏好失败: {e}"))?;
                                if disk_prefs.merge_remote(&prefs_snap.all_records()).applied > 0 {
                                    write_prefs = true;
                                }
                                committed_prefs = Some(disk_prefs);
                            }
                            // R16-19 + R17-02..05: Flush live in-flight dirty memory & reconcile returned user_freq
                            // STRICTLY INSIDE `with_settings_lock` against LIVE on-disk 3-table state!
                            let locked_udb = if allow_udb_commit && outcome.userdb_updated {
                                if let Some(b64) = returned_udb.as_deref() {
                                    Some(
                                        core.builtin.reconcile_legacy_sync_user_freq_in_lock(
                                            &data_dir,
                                            &pdir,
                                            preflight_cleared_ms,
                                            b64,
                                            returned_udb_ts,
                                        )?,
                                    )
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
                            let disk_cursor = xingyu_core::load_scoped_sync_cursor_strict(
                                &data_dir,
                                &sess.server_url,
                                &sess.user.user_id,
                            )
                            .map_err(|e| format!("读取当前账号同步游标失败: {e}"))?;
                            if disk_cursor.sync_rev < preflight_cursor.sync_rev
                                || disk_cursor.prefs_sync_rev < preflight_cursor.prefs_sync_rev
                            {
                                return Err("CANCELLED:同步期间磁盘游标已被重置，已取消旧同步提交".into());
                            }
                            let next_cursor = ScopedSyncCursor {
                                sync_rev: outcome.server_rev.max(disk_cursor.sync_rev),
                                prefs_sync_rev: if allow_prefs_commit {
                                    outcome.server_rev.max(disk_cursor.prefs_sync_rev)
                                } else {
                                    disk_cursor.prefs_sync_rev
                                },
                            };

                            // SYNC08: Strictly capture exact pre-transaction backups (propagating read errors BEFORE any write!)
                            // and verify EVERY rollback restore/remove operation!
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
                                    Some(b) => xingyu_core::settings::atomic_write_bytes(path, b)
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
                                            Some(b) => xingyu_core::builtin_engine::write_user_freq_atomic_serialized(p, b)
                                                .map_err(|e| format!("恢复 {} 失败: {e}", p.display())),
                                            None => xingyu_core::builtin_engine::remove_user_freq_serialized(p)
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
                            let format_rollback_err = |op_err: String, ws: bool, wph: bool, wp: bool, wu: bool| -> String {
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
                                let phrases_bytes =
                                    serde_json::to_vec_pretty(&locked_next_settings.dict.custom_phrases)
                                        .map_err(|_| "序列化同步短语失败".to_string())?;
                                xingyu_core::settings::atomic_write_bytes(&phrases_path, &phrases_bytes)
                                    .map_err(|e| format!("保存同步短语失败: {e}"))?;
                                wrote_ph = true;
                            }
                            if s_file_changed {
                                let mut disk_s = locked_next_settings.clone();
                                disk_s.dict.custom_phrases.clear();
                                if let Err(e) = disk_s.save_atomic(&settings_path) {
                                    return Err(format_rollback_err(format!("保存同步设置失败: {e}"), false, wrote_ph, false, false));
                                }
                                wrote_s = true;
                            }
                            if write_prefs {
                                if let Some(ref cp) = committed_prefs {
                                    if let Err(e) = cp.save_atomic(&prefs_path) {
                                        return Err(format_rollback_err(format!("保存同步偏好失败: {e}"), wrote_s, wrote_ph, false, false));
                                    }
                                    wrote_p = true;
                                }
                            }
                            if write_udb {
                                if let Some((_, _, _, _, ref f_bytes, ref b_bytes, ref e_bytes, wf, wb, we)) = locked_udb {
                                    if wf {
                                        if let Err(e) = xingyu_core::builtin_engine::write_user_freq_atomic_serialized(&udb_path, f_bytes) {
                                            return Err(format_rollback_err(format!("保存同步词频失败: {e}"), wrote_s, wrote_ph, wrote_p, false));
                                        }
                                        wrote_u = true;
                                    }
                                    if wb {
                                        if let Err(e) = xingyu_core::builtin_engine::write_user_freq_atomic_serialized(&udb_bg_path, b_bytes) {
                                            return Err(format_rollback_err(format!("保存同步二元组失败: {e}"), wrote_s, wrote_ph, wrote_p, wrote_u));
                                        }
                                        wrote_u = true;
                                    }
                                    if we {
                                        if let Err(e) = xingyu_core::builtin_engine::write_user_freq_atomic_serialized(&udb_evo_path, e_bytes) {
                                            return Err(format_rollback_err(format!("保存同步自进化失败: {e}"), wrote_s, wrote_ph, wrote_p, wrote_u));
                                        }
                                        wrote_u = true;
                                    }
                                }
                            }
                            // R17-03: Capture exact 3-file disk fingerprint INSIDE `with_settings_lock` before cursor write!
                            let committed_udb_full = match locked_udb {
                                Some((nf, nb, ne, nts, _, _, _, wf, wb, we)) => {
                                    let fp = match xingyu_core::builtin_engine::compute_userdb_disk_fingerprint_for_dir(&pdir) {
                                        Ok(fp) => fp,
                                        Err(e) => {
                                            return Err(format_rollback_err(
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
                            if let Err(e) = save_scoped_sync_cursor(
                                &data_dir,
                                &sess.server_url,
                                &sess.user.user_id,
                                &next_cursor,
                            ) {
                                return Err(format_rollback_err(format!("保存同步游标失败: {e}"), wrote_s, wrote_ph, wrote_p, wrote_u));
                            }
                            Ok((
                                locked_next_settings,
                                locked_settings_changed,
                                committed_prefs,
                                allow_prefs_commit,
                                committed_udb_full,
                                next_cursor,
                            ))
                        })
                    })
                    .map_err(|e| {
                        if let Some(msg) = e.strip_prefix("CANCELLED:") {
                            (true, msg.to_string())
                        } else {
                            (false, e)
                        }
                    });

                let (
                    final_next_settings,
                    final_settings_changed,
                    final_prefs,
                    commit_prefs,
                    committed_udb,
                    committed_cursor,
                ) = match commit_res {
                    Ok(v) => v,
                    Err((cancelled, err_msg)) => {
                        return to_c_json(&serde_json::json!({
                            "ok": false,
                            "cancelled": cancelled,
                            "error": err_msg,
                        }));
                    }
                };

                // Commit staged state to memory ONLY gated by live commit flags after ALL disk writes succeeded!
                // MIG13-C: Also refresh in-memory settings/phrases whenever concurrent disk deletions/edits
                // caused `final_next_settings.dict.custom_phrases` to differ from `core.settings`!
                let mut rev_bumped = false;
                let mut pending_sync_extra_epoch: Option<u64> = None;
                let mut rime_deploy_error: Option<String> = None;
                let mem_phrases_differ = final_next_settings.dict.custom_phrases.len()
                    != core.settings.dict.custom_phrases.len()
                    || final_next_settings
                        .dict
                        .custom_phrases
                        .iter()
                        .zip(core.settings.dict.custom_phrases.iter())
                        .any(|(a, b)| {
                            a.abbr != b.abbr
                                || a.text != b.text
                                || a.rank != b.rank
                                || a.enabled != b.enabled
                        });
                if final_settings_changed || mem_phrases_differ {
                    let prev_settings = core.settings.clone();
                    let extras_changed = prev_settings.dict.use_extended_dicts != final_next_settings.dict.use_extended_dicts
                        || prev_settings.dict.enabled_extra_dicts != final_next_settings.dict.enabled_extra_dicts;
                    // CFG04: Capture live runtime state BEFORE ANY schema switch or Rime redeploy!
                    let live_before = core.capture_live_runtime_state();
                    let schema_default_unchanged =
                        final_next_settings.input.schema_id == prev_settings.input.schema_id;
                    let punct_default_unchanged =
                        final_next_settings.input.ascii_punct_default == prev_settings.input.ascii_punct_default;
                    let full_shape_default_unchanged =
                        final_next_settings.input.full_shape_default == prev_settings.input.full_shape_default;

                    core.settings = final_next_settings;
                    core.sync_saved_baselines();
                    core.clear_ai_state();
                    core.clear_displayed_history();
                    if extras_changed {
                        core.extra_dict_epoch = core.extra_dict_epoch.wrapping_add(1);
                        pending_sync_extra_epoch = Some(core.extra_dict_epoch);
                    }
                    // CFG03 + CFG04: Delegate deploy decision to canonical schema_compiler hash (covers ALL compiled
                    // fields including learn_freq, pinyin_correction, super_jianpin, hotkeys, etc.) BEFORE delta-apply!
                    let rime_rebuilt = if core.rime.is_some() {
                        match core.deploy_rime_only_with_live(
                            Some(live_before),
                            schema_default_unchanged,
                            punct_default_unchanged,
                            full_shape_default_unchanged,
                        ) {
                            Ok(rebuilt) => rebuilt,
                            Err(e) => {
                                rime_deploy_error = Some(e);
                                false
                            }
                        }
                    } else {
                        false
                    };
                    if !rime_rebuilt {
                        core.apply_settings_delta(&prev_settings);
                    }
                    core.clamp_builtin_page();
                    core.bump_revision();
                    rev_bumped = true;
                }
                if commit_prefs {
                    if let Some(cp) = final_prefs {
                        core.prefs = cp;
                        core.clamp_builtin_page();
                        core.clear_displayed_history();
                        if !rev_bumped {
                            core.bump_revision();
                            rev_bumped = true;
                        }
                    }
                }
                if let Some((next_f, next_b, next_e, next_ts, final_fp, udb_changed)) = committed_udb {
                    core.builtin
                        .commit_reconciled_userdb_with_fp(next_f, next_b, next_e, next_ts, final_fp);
                    if udb_changed {
                        core.clear_displayed_history();
                        if !rev_bumped {
                            core.bump_revision();
                        }
                    }
                }
                core.sync_rev = committed_cursor.sync_rev;
                core.prefs_sync_rev = committed_cursor.prefs_sync_rev;
                drop(core);
                // AND08: Rebuild extra dicts off-lock after sync settings update so keystrokes never stall!
                if let Some(ep) = pending_sync_extra_epoch {
                    let _ = reload_extra_dicts_off_lock(&arc, Some(ep));
                }
                if let Some(de) = rime_deploy_error {
                    return to_c_json(&serde_json::json!({
                        "ok": false,
                        "error": format!("同步设置已保存，但方案热部署失败: {de}"),
                        "outcome": outcome
                    }));
                }
                to_c_json(&serde_json::json!({ "ok": true, "outcome": outcome }))
            }
            Err(xingyu_core::sync_client::SyncError::Cancelled(msg)) => {
                // R34-06: Dedicated Cancelled variant preserves `cancelled: true` even when another
                // process revoked sync consent/session without incrementing this handle's `session_gen`!
                to_c_json(&serde_json::json!({
                    "ok": false,
                    "cancelled": true,
                    "error": msg,
                }))
            }
            Err(e) => {
                // SYNC06B: Check session_gen/closed on error branch too so mid-flight logout returns cancelled:true
                if let Ok(core) = arc.lock() {
                    if core.closed || core.session_gen != start_gen {
                        return to_c_json(&serde_json::json!({
                            "ok": false,
                            "cancelled": true,
                            "error": "同步期间会话已变更或关闭，操作已取消",
                        }));
                    }
                }
                to_c_json(&serde_json::json!({ "ok": false, "error": e.to_string() }))
            }
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_auth_register(
    handle: *mut XingYuHandle,
    server_url: *const c_char,
    username: *const c_char,
    email: *const c_char,
    password: *const c_char,
    device_name: *const c_char,
    platform: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let (start_gen, allow_lan_http) = match arc.lock() {
            Ok(core) => {
                if core.closed {
                    return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
                }
                (core.session_gen, core.settings.sync.allow_lan_http)
            }
            Err(_) => return ptr::null_mut(),
        };
        let url = cstr_arg(server_url).to_string();
        let user = cstr_arg(username).to_string();
        let mail = cstr_arg(email).to_string();
        let pass = cstr_arg(password).to_string();
        let dev = cstr_arg(device_name).to_string();
        let plat = cstr_arg(platform).to_string();

        let sync_client = xingyu_core::sync_client::SyncClient::with_lan_http(allow_lan_http);
        let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(r) => r,
            Err(e) => return to_c_json(&serde_json::json!({ "ok": false, "error": e.to_string() })),
        };
        match rt.block_on(sync_client.register(&url, &user, &mail, &pass, &dev, &plat)) {
            Ok(sess) => {
                // AUTH01: Check closed flag & session_gen atomically UNDER core lock!
                let Ok(mut core) = arc.lock() else {
                    return to_c_json(&serde_json::json!({ "ok": false, "error": "核心锁异常" }));
                };
                if core.closed {
                    return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭，注册会话已放弃" }));
                }
                if core.session_gen != start_gen {
                    return to_c_json(&serde_json::json!({ "ok": false, "error": "账号状态已变更，请重试注册" }));
                }
                if let Err(e) = core.apply_new_session(sess.clone()) {
                    return to_c_json(&serde_json::json!({ "ok": false, "error": e.to_string() }));
                }
                to_c_json(&serde_json::json!({
                    "ok": true,
                    "user": sess.user,
                    "device_id": sess.device_id,
                    "server_url": sess.server_url,
                }))
            }
            Err(e) => to_c_json(&serde_json::json!({ "ok": false, "error": e.to_string() })),
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_auth_login(
    handle: *mut XingYuHandle,
    server_url: *const c_char,
    identifier: *const c_char,
    password: *const c_char,
    device_name: *const c_char,
    platform: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let (start_gen, allow_lan_http) = match arc.lock() {
            Ok(core) => {
                if core.closed {
                    return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
                }
                (core.session_gen, core.settings.sync.allow_lan_http)
            }
            Err(_) => return ptr::null_mut(),
        };
        let url = cstr_arg(server_url).to_string();
        let ident = cstr_arg(identifier).to_string();
        let pass = cstr_arg(password).to_string();
        let dev = cstr_arg(device_name).to_string();
        let plat = cstr_arg(platform).to_string();

        let sync_client = xingyu_core::sync_client::SyncClient::with_lan_http(allow_lan_http);
        let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(r) => r,
            Err(e) => return to_c_json(&serde_json::json!({ "ok": false, "error": e.to_string() })),
        };
        match rt.block_on(sync_client.login(&url, &ident, &pass, &dev, &plat)) {
            Ok(sess) => {
                // AUTH01: Check closed flag & session_gen atomically UNDER core lock!
                let Ok(mut core) = arc.lock() else {
                    return to_c_json(&serde_json::json!({ "ok": false, "error": "核心锁异常" }));
                };
                if core.closed {
                    return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭，登录会话已放弃" }));
                }
                if core.session_gen != start_gen {
                    return to_c_json(&serde_json::json!({ "ok": false, "error": "账号状态已变更或已退出，请重试登录" }));
                }
                if let Err(e) = core.apply_new_session(sess.clone()) {
                    return to_c_json(&serde_json::json!({ "ok": false, "error": e.to_string() }));
                }
                to_c_json(&serde_json::json!({
                    "ok": true,
                    "user": sess.user,
                    "device_id": sess.device_id,
                    "server_url": sess.server_url,
                }))
            }
            Err(e) => to_c_json(&serde_json::json!({ "ok": false, "error": e.to_string() })),
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_auth_logout(handle: *mut XingYuHandle) -> c_int {
    ffi_int(|| {
        let Some(arc) = lookup_handle(handle) else {
            return 0;
        };
        let Ok(mut core) = arc.lock() else {
            return 0;
        };
        if core.closed {
            return 0;
        }
        if core.logout().is_ok() { 1 } else { 0 }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_get_session_json(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(core) = arc.lock() else {
            return ptr::null_mut();
        };
        match &core.session {
            Some(s) => to_c_json(&serde_json::json!({
                "logged_in": true,
                "user": s.user,
                "device_id": s.device_id,
                "server_url": s.server_url,
                "sync_rev": core.sync_rev,
            })),
            None => to_c_json(&serde_json::json!({
                "logged_in": false,
                "sync_rev": core.sync_rev,
            })),
        }
    })
}

fn delete_account_inner(
    handle: *mut XingYuHandle,
    expected: Option<(&str, &str)>,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let (sess, start_gen, allow_lan_http, _data_dir) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
            }
            let Some(s) = core.session.clone() else {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "Not logged in" }));
            };
            if let Some((want_uid, want_srv)) = expected {
                // A01: Bound delete REQUIRES both non-empty and exact match
                if want_uid.trim().is_empty() || want_srv.trim().is_empty() {
                    return to_c_json(&serde_json::json!({
                        "ok": false,
                        "error": "缺少绑定的账号或同步节点信息，拒绝执行注销"
                    }));
                }
                if s.user.user_id != want_uid || s.server_url != want_srv {
                    return to_c_json(&serde_json::json!({
                        "ok": false,
                        "error": "账号会话已变更，已中止注销以防误删"
                    }));
                }
            }
            (s, core.session_gen, core.settings.sync.allow_lan_http, core.data_dir.clone())
        };
        let sync_client = xingyu_core::sync_client::SyncClient::with_lan_http(allow_lan_http);
        let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(r) => r,
            Err(e) => return to_c_json(&serde_json::json!({ "ok": false, "error": e.to_string() })),
        };
        match rt.block_on(sync_client.delete_account(&sess)) {
            Ok(()) => {
                // A11 / AUTH01: Check closed & identity under lock; if closed mid-flight, report explicit
                // local_cleanup_failed if the deleted session still remains on disk!
                if let Ok(mut core) = arc.lock() {
                    if !core.closed
                        && core.session_gen == start_gen
                        && core.session.as_ref().map(|s| (&s.user.user_id, &s.server_url))
                            == Some((&sess.user.user_id, &sess.server_url))
                    {
                        if let Err(e) = core.logout() {
                            return to_c_json(&serde_json::json!({
                                "ok": false,
                                "deleted": true,
                                "remote_deleted": true,
                                "local_cleanup_failed": true,
                                "error": format!("远端账号已永久注销，但本地会话清理失败，请点击退出登录重试: {e}"),
                            }));
                        }
                        return to_c_json(&serde_json::json!({
                            "ok": true,
                            "deleted": true,
                            "remote_deleted": true,
                        }));
                    }
                    // A11: Never touch shared auth_session.json after handle closure — report explicit local_cleanup_failed!
                    return to_c_json(&serde_json::json!({
                        "ok": false,
                        "deleted": true,
                        "remote_deleted": true,
                        "local_cleanup_failed": true,
                        "error": "远端账号已永久注销，但引擎句柄已关闭，本地会话未能清理，请在重启后点击退出登录",
                    }));
                }
                to_c_json(&serde_json::json!({
                    "ok": false,
                    "deleted": true,
                    "remote_deleted": true,
                    "local_cleanup_failed": true,
                    "error": "远端账号已注销，但本地会话清理状态未确认",
                }))
            }
            Err(e) => to_c_json(&serde_json::json!({ "ok": false, "error": e.to_string() })),
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_list_extra_dicts_json(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        // AND-P0-03 / AP-13 / DICT03: Snapshot metadata + real loaded stats under lock, stat disk OUTSIDE arc.lock()!
        let (data_dir, use_ext, enabled, loaded_stats) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return ptr::null_mut();
            }
            (
                core.data_dir.clone(),
                core.settings.dict.use_extended_dicts,
                core.settings.dict.enabled_extra_dicts.clone(),
                core.builtin.loaded_extra_stats().clone(),
            )
        };
        to_c_json(&xingyu_core::extra_dicts::list_extra_dicts_with_loaded(
            &data_dir,
            use_ext,
            &enabled,
            Some(&loaded_stats),
        ))
    })
}

fn read_disk_dict_settings_ffi(
    data_dir: &Path,
    fallback_u: bool,
    fallback_en: &[String],
) -> Result<(bool, Vec<String>), String> {
    let settings_path = data_dir.join("settings.json");
    match xingyu_core::extra_dicts::read_existing_file_bounded_distinguishing_missing(
        &settings_path,
        4 * 1024 * 1024,
    )? {
        Some(bytes) => {
            let raw = std::str::from_utf8(&bytes)
                .map_err(|e| format!("读取设置文件编码异常: {e}"))?;
            let parsed: xingyu_core::settings::XingYuSettings =
                serde_json::from_str(raw).map_err(|e| format!("解析最新设置文件失败: {e}"))?;
            Ok((
                parsed.dict.use_extended_dicts,
                parsed.dict.enabled_extra_dicts,
            ))
        }
        None => Ok((fallback_u, fallback_en.to_vec())),
    }
}

/// D07 + D08 + D10 + D10b + D10c + D12 + D12b + D13:
/// Unified transactional local commit + off-lock index build + Rime deploy + conditional rollback
/// shared by BOTH `xingyu_install_extra_dict` and `xingyu_import_custom_dict`.
/// - Strictly avoids nesting `arc.lock()` inside `with_settings_lock()` (eliminates ABBA deadlock!)
/// - Holds `extra_dict_io_lock()` across disk commit, build, deploy & rollback (drained by `xingyu_close`!)
/// - Preserves old `BuiltinEngine` maps untouched until BOTH index build AND Rime deploy succeed!
fn commit_and_load_dict_ffi(
    arc: &Arc<Mutex<HandleSlot>>,
    data_dir: &Path,
    id: &str,
    new_bytes: &[u8],
    ensure_master_enabled: bool,
    mut status: xingyu_core::extra_dicts::ExtraDictStatus,
    start_identity: &xingyu_core::extra_dicts::DictTxIdentity,
    start_session_gen: u64,
) -> *mut c_char {
    let _io_guard = extra_dict_io_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());

    let (fallback_settings, pre_commit_epoch) = {
        let Ok(core) = arc.lock() else {
            return to_c_json(&serde_json::json!({ "ok": false, "error": "核心锁异常" }));
        };
        if core.closed {
            return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
        }
        // R33-10: Reject commit if handle switched session/profile while downloading or normalizing!
        if core.session_gen != start_session_gen
            || core.active_profile_marker() != start_identity.profile_marker
        {
            return to_c_json(&serde_json::json!({ "ok": false, "error": "下载或解析词库期间账号配置已切换，已取消提交" }));
        }
        let mut base = core.settings.clone();
        if core.session.is_some() {
            base.dict.custom_phrases.clear();
        }
        (base, core.extra_dict_epoch)
    };

    let tx = match xingyu_core::extra_dicts::commit_dict_tx_on_disk_for_identity(
        data_dir,
        id,
        new_bytes,
        ensure_master_enabled,
        &fallback_settings,
        start_identity,
    ) {
        Ok(t) => t,
        Err(e) => return to_c_json(&serde_json::json!({ "ok": false, "error": e })),
    };
    // R36-10: Use exact committed byte length (including stamped `# xingyu-rev:` header) so `size_bytes`
    // matches `list_extra_dicts()` byte-for-byte!
    status.size_bytes = tx.committed_dict_len();
    if status.is_custom {
        let sb = status.size_bytes;
        status.approx_size = if sb >= 1024 * 1024 {
            format!("{:.1} MB", (sb as f64) / (1024.0 * 1024.0))
        } else if sb >= 1024 {
            format!("{} KB", (sb + 512) / 1024)
        } else {
            format!("{sb} B")
        };
    }

    let abort_with_rollback = |reason: String,
                               need_rime_recover: bool,
                               pre_live_opts: Option<(bool, bool, bool, bool, bool)>|
     -> *mut c_char {
        let mut rb_errs: Vec<String> = Vec::new();
        let rb_disk = tx.rollback_conditional_on_disk();
        let restored_dict_state = match rb_disk {
            Ok(state) => Some(state),
            Err(e) => {
                rb_errs.push(e);
                None
            }
        };
        // R36-06 + R37-07: ALWAYS verify post-rollback disk state, rebuild or evict stale maps EVEN WHEN
        // `rollback_conditional_on_disk()` returns `Err` (partial rollback may have reverted files on disk!).
        let mut rb_disk_opt = match restored_dict_state {
            Some((u, en)) => match read_disk_dict_settings_ffi(data_dir, u, &en) {
                Ok(v) => Some(v),
                Err(_) => Some((u, en)),
            },
            None => read_disk_dict_settings_ffi(
                data_dir,
                fallback_settings.dict.use_extended_dicts,
                &fallback_settings.dict.enabled_extra_dicts,
            )
            .ok(),
        };
        if let Some((mut u_ext, mut en_ids)) = rb_disk_opt.take() {
            let need_rebuild = {
                if let Ok(mut core) = arc.lock() {
                    if !core.closed {
                        core.sync_dict_settings_baseline(u_ext, en_ids.clone());
                        if need_rime_recover {
                            if let Err(re) = core.recover_rime_after_rollback_with_live(pre_live_opts) {
                                rb_errs.push(format!("Rime 回滚恢复失败: {re}"));
                            }
                        }
                        let want_sig =
                            xingyu_core::builtin_engine::BuiltinEngine::compute_extra_dicts_sig(
                                data_dir, u_ext, &en_ids,
                            );
                        want_sig != core.builtin.loaded_extra_sig()
                    } else {
                        false
                    }
                } else {
                    rb_errs.push("回滚同步核心锁异常".into());
                    false
                }
            };
            if need_rebuild {
                let mut rebuilt_ok = false;
                for _ in 0..3 {
                    match xingyu_core::builtin_engine::BuiltinEngine::build_extra_dict_maps(
                        data_dir, u_ext, &en_ids,
                    ) {
                        Ok((sig, store, stats)) => {
                            enum RbSwap {
                                Done(Option<xingyu_core::builtin_engine::ExtraDictStore>),
                                Retry(bool, Vec<String>),
                                Err(String),
                            }
                            let swap_res = {
                                if let Ok(mut core) = arc.lock() {
                                    if core.closed {
                                        RbSwap::Done(None)
                                    } else {
                                        match read_disk_dict_settings_ffi(data_dir, u_ext, &en_ids) {
                                            Err(de) => RbSwap::Err(de),
                                            Ok((disk_u, disk_en)) => {
                                                let cur_sig =
                                                    xingyu_core::builtin_engine::BuiltinEngine::compute_extra_dicts_sig(
                                                        data_dir, disk_u, &disk_en,
                                                    );
                                                if core.builtin.loaded_extra_sig() == cur_sig
                                                    && core.settings.dict.use_extended_dicts == disk_u
                                                    && core.settings.dict.enabled_extra_dicts == disk_en
                                                {
                                                    core.sync_dict_settings_baseline(disk_u, disk_en);
                                                    RbSwap::Done(None)
                                                } else if disk_u != u_ext || disk_en != en_ids || cur_sig != sig {
                                                    RbSwap::Retry(disk_u, disk_en)
                                                } else {
                                                    core.sync_dict_settings_baseline(disk_u, disk_en);
                                                    core.extra_dict_epoch =
                                                        core.extra_dict_epoch.wrapping_add(1);
                                                    let o = if core.rime.is_some() {
                                                        // R3-03: Rime recovered — keep Builtin maps empty and drop any old store off-lock!
                                                        core.builtin.set_extra_dict_stats_only(stats)
                                                    } else {
                                                        Some(core.builtin.swap_extra_dict_maps(
                                                            sig, store, stats,
                                                        ))
                                                    };
                                                    core.clamp_builtin_page();
                                                    core.clear_displayed_history();
                                                    core.bump_revision();
                                                    RbSwap::Done(o)
                                                }
                                            }
                                        }
                                    }
                                } else {
                                    RbSwap::Err("回滚切换词库索引锁异常".into())
                                }
                            };
                            match swap_res {
                                RbSwap::Done(old) => {
                                    drop(old);
                                    rebuilt_ok = true;
                                    break;
                                }
                                RbSwap::Err(msg) => {
                                    rb_errs.push(msg);
                                    break;
                                }
                                RbSwap::Retry(nu, nen) => {
                                    u_ext = nu;
                                    en_ids = nen;
                                    continue;
                                }
                            }
                        }
                        Err(e) => {
                            rb_errs.push(format!("回滚重建词库索引失败: {e}"));
                            break;
                        }
                    }
                }
                if !rebuilt_ok {
                    if rb_errs.is_empty() {
                        rb_errs.push("回滚重建词库索引时磁盘持续变化".into());
                    }
                    // R36-06: Clear stale extra-dict maps if rollback rebuild could not complete!
                    let evicted = if let Ok(mut core) = arc.lock() {
                        if !core.closed {
                            let old = core.builtin.swap_extra_dict_maps(
                                String::new(),
                                xingyu_core::builtin_engine::ExtraDictStore::default(),
                                HashMap::new(),
                            );
                            core.extra_dict_epoch = core.extra_dict_epoch.wrapping_add(1);
                            core.clamp_builtin_page();
                            core.clear_displayed_history();
                            core.bump_revision();
                            Some(old)
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    drop(evicted);
                }
            }
        } else {
            // R37-07: Disk dict state could not be verified after rollback error — evict stale maps & recover Rime!
            let evicted = if let Ok(mut core) = arc.lock() {
                if !core.closed {
                    if need_rime_recover {
                        if let Err(re) = core.recover_rime_after_rollback_with_live(pre_live_opts) {
                            rb_errs.push(format!("Rime 回滚恢复失败: {re}"));
                        }
                    }
                    let old = core.builtin.swap_extra_dict_maps(
                        String::new(),
                        xingyu_core::builtin_engine::ExtraDictStore::default(),
                        HashMap::new(),
                    );
                    core.extra_dict_epoch = core.extra_dict_epoch.wrapping_add(1);
                    core.clamp_builtin_page();
                    core.clear_displayed_history();
                    core.bump_revision();
                    Some(old)
                } else {
                    None
                }
            } else {
                None
            };
            drop(evicted);
        }
        let msg = if rb_errs.is_empty() {
            format!("{reason}（已完整回滚恢复原有词库与设置）")
        } else {
            format!("{reason}（且回滚未完全成功: {}）", rb_errs.join("; "))
        };
        to_c_json(&serde_json::json!({ "ok": false, "error": msg }))
    };

    // D12 + D12-1: Build new maps OFF core lock while old maps remain intact; track `deployed_rime_once`
    // and original `first_live_opts` across attempts so ANY post-deploy abort recovers Rime cleanly!
    let mut target_u_ext = tx.updated_use_extended;
    let mut target_en_ids = tx.updated_enabled_ids.clone();
    let mut final_deploy_err: Option<(String, (bool, bool, bool, bool, bool))> = None;
    let mut deployed_rime_once = false;
    let mut first_live_opts: Option<(bool, bool, bool, bool, bool)> = None;
    let mut completed = false;
    for attempt in 0..3 {
        let (built_sig, store, stats) =
            match xingyu_core::builtin_engine::BuiltinEngine::build_extra_dict_maps(
                data_dir,
                target_u_ext,
                &target_en_ids,
            ) {
                Ok(v) => v,
                Err(e) => {
                    return abort_with_rollback(
                        format!("构建扩展词库索引失败: {e}"),
                        deployed_rime_once,
                        first_live_opts,
                    );
                }
            };

        enum SwapOutcome {
            Done(Option<xingyu_core::builtin_engine::ExtraDictStore>, bool),
            RetryDiskChanged(bool, Vec<String>, bool, Option<(bool, bool, bool, bool, bool)>),
            DiskReadErr(String, bool, Option<(bool, bool, bool, bool, bool)>),
            Closed,
            DeployErr(String, (bool, bool, bool, bool, bool)),
        }

        let outcome = {
            let Ok(mut core) = arc.lock() else {
                return abort_with_rollback("核心锁异常".into(), deployed_rime_once, first_live_opts);
            };
            if core.closed {
                SwapOutcome::Closed
            } else {
                // R36-07: Acquire `with_settings_lock` (strictly inner to `core.lock()`, matching FFI lock order!)
                // to read live disk dict settings, compute file signature, AND verify `tx.matches_live_bytes_in_lock()`!
                let check_disk_locked = |fb_u: bool, fb_en: &[String]| {
                    xingyu_core::settings::with_settings_lock(data_dir, || -> Result<(bool, Vec<String>, String, bool), String> {
                        let (du, den) = read_disk_dict_settings_ffi(data_dir, fb_u, fb_en)?;
                        let sig = xingyu_core::builtin_engine::BuiltinEngine::compute_extra_dicts_sig(
                            data_dir, du, &den,
                        );
                        let tx_live = tx.matches_live_bytes_in_lock()?;
                        Ok((du, den, sig, tx_live))
                    })
                };
                match check_disk_locked(target_u_ext, &target_en_ids) {
                    Err(de) => SwapOutcome::DiskReadErr(de, false, None),
                    Ok((disk_u, disk_en, live_sig, tx_live)) => {
                        // R35-08 + R36-07 + R37-08: Only take the fast already-synced path when Builtin maps
                        // match disk truth AND Rime does NOT still need deployment (a concurrent
                        // `xingyu_update_settings_json` can reload Builtin without deploying Rime!).
                        if core.extra_dict_epoch != pre_commit_epoch
                            && (core.rime.is_none() || deployed_rime_once)
                            && core.builtin.loaded_extra_sig() == live_sig
                            && core.settings.dict.use_extended_dicts == disk_u
                            && core.settings.dict.enabled_extra_dicts == disk_en
                        {
                            core.sync_dict_settings_baseline(disk_u, disk_en.clone());
                            let live_stats = core.builtin.loaded_extra_stats();
                            let (ld, tr) = live_stats.get(id).copied().unwrap_or((0, false));
                            let actually_enabled = disk_u && disk_en.iter().any(|x| x == id);
                            status.enabled = actually_enabled;
                            status.loaded_entries = if actually_enabled { ld } else { 0 };
                            status.truncated = if actually_enabled { tr } else { false };
                            SwapOutcome::Done(None, tx_live)
                        } else if disk_u != target_u_ext || disk_en != target_en_ids || live_sig != built_sig {
                            SwapOutcome::RetryDiskChanged(disk_u, disk_en, false, None)
                        } else {
                            let prev_use_ext = core.settings.dict.use_extended_dicts;
                            let prev_enabled = core.settings.dict.enabled_extra_dicts.clone();
                            let pre_live_opts =
                                first_live_opts.unwrap_or_else(|| core.capture_live_runtime_state());
                            core.settings.dict.use_extended_dicts = disk_u;
                            core.settings.dict.enabled_extra_dicts = disk_en.clone();

                            if core.rime.is_some() {
                                if let Err(e) = core.deploy_rime_only_with_live(
                                    Some(pre_live_opts),
                                    true,
                                    true,
                                    true,
                                ) {
                                    core.settings.dict.use_extended_dicts = prev_use_ext;
                                    core.settings.dict.enabled_extra_dicts = prev_enabled;
                                    SwapOutcome::DeployErr(e, pre_live_opts)
                                } else {
                                    // D12-1 + R36-07: Re-verify disk settings, signature & tx ownership AFTER Rime deploy!
                                    match check_disk_locked(disk_u, &disk_en) {
                                        Err(de) => SwapOutcome::DiskReadErr(de, true, Some(pre_live_opts)),
                                        Ok((post_u, post_en, post_sig, post_tx_live)) => {
                                            if post_u != disk_u || post_en != disk_en || post_sig != built_sig {
                                                SwapOutcome::RetryDiskChanged(
                                                    post_u,
                                                    post_en,
                                                    true,
                                                    Some(pre_live_opts),
                                                )
                                            } else {
                                                core.sync_dict_settings_baseline(post_u, post_en);
                                                let (ld, tr) = stats.get(id).copied().unwrap_or((0, false));
                                                let actually_enabled = core.settings.dict.use_extended_dicts
                                                    && core.settings.dict.enabled_extra_dicts.iter().any(|x| x == id);
                                                status.enabled = actually_enabled;
                                                status.loaded_entries = if actually_enabled { ld } else { 0 };
                                                status.truncated = if actually_enabled { tr } else { false };
                                                // R2-03: Rime is attached in this branch — store UI stats only and keep Builtin maps empty!
                                                let old = core.builtin.set_extra_dict_stats_only(stats);
                                                core.extra_dict_epoch = core.extra_dict_epoch.wrapping_add(1);
                                                core.clamp_builtin_page();
                                                core.clear_displayed_history();
                                                core.bump_revision();
                                                SwapOutcome::Done(old, post_tx_live)
                                            }
                                        }
                                    }
                                }
                            } else {
                                core.sync_dict_settings_baseline(disk_u, disk_en);
                                let (ld, tr) = stats.get(id).copied().unwrap_or((0, false));
                                let actually_enabled = core.settings.dict.use_extended_dicts
                                    && core.settings.dict.enabled_extra_dicts.iter().any(|x| x == id);
                                status.enabled = actually_enabled;
                                status.loaded_entries = if actually_enabled { ld } else { 0 };
                                status.truncated = if actually_enabled { tr } else { false };
                                let old = core.builtin.swap_extra_dict_maps(
                                    built_sig, store, stats,
                                );
                                core.extra_dict_epoch = core.extra_dict_epoch.wrapping_add(1);
                                core.clamp_builtin_page();
                                core.clear_displayed_history();
                                core.bump_revision();
                                SwapOutcome::Done(Some(old), tx_live)
                            }
                        }
                    }
                }
            }
        };

        match outcome {
            SwapOutcome::Done(old_maps, tx_live) => {
                drop(old_maps);
                if !tx_live {
                    return to_c_json(&serde_json::json!({
                        "ok": false,
                        "error": "扩展词库在提交后已被其他操作并发删除或替换，已同步最新磁盘状态，请刷新确认"
                    }));
                }
                completed = true;
                break;
            }
            SwapOutcome::Closed => {
                return abort_with_rollback("引擎已关闭".into(), deployed_rime_once, first_live_opts);
            }
            SwapOutcome::DiskReadErr(de, did_deploy, opts) => {
                if did_deploy {
                    deployed_rime_once = true;
                    if first_live_opts.is_none() {
                        first_live_opts = opts;
                    }
                }
                return abort_with_rollback(de, deployed_rime_once, first_live_opts);
            }
            SwapOutcome::DeployErr(e, opts) => {
                final_deploy_err = Some((e, opts));
                break;
            }
            SwapOutcome::RetryDiskChanged(nu, nen, did_deploy, opts) => {
                if did_deploy {
                    deployed_rime_once = true;
                    if first_live_opts.is_none() {
                        first_live_opts = opts;
                    }
                }
                if attempt < 2 {
                    target_u_ext = nu;
                    target_en_ids = nen;
                    continue;
                }
                return abort_with_rollback(
                    "词库配置在加载期间持续变化，未能完成索引切换".into(),
                    deployed_rime_once,
                    first_live_opts,
                );
            }
        }
    }

    if let Some((e, opts)) = final_deploy_err {
        return abort_with_rollback(format!("Rime 热部署失败: {e}"), true, Some(opts));
    }
    if !completed {
        return abort_with_rollback("未能完成词库索引切换".into(), deployed_rime_once, first_live_opts);
    }

    to_c_json(&serde_json::json!({ "ok": true, "dict": status }))
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_install_extra_dict(
    handle: *mut XingYuHandle,
    dict_id: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let id = cstr_arg(dict_id).to_string();
        let (data_dir, start_identity, start_session_gen) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
            }
            (
                core.data_dir.clone(),
                xingyu_core::extra_dicts::DictTxIdentity {
                    profile_marker: core.active_profile_marker().to_string(),
                    session: core.session.clone(),
                },
                core.session_gen,
            )
        };
        let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(r) => r,
            Err(e) => return to_c_json(&serde_json::json!({ "ok": false, "error": e.to_string() })),
        };
        match rt.block_on(xingyu_core::extra_dicts::download_extra_dict_bytes(&id)) {
            Ok((spec, url, bytes, entries)) => {
                let status = xingyu_core::extra_dicts::ExtraDictStatus {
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
                    loaded_entries: 0,
                    truncated: false,
                    source: spec.source.to_string(),
                    license: spec.license.to_string(),
                    is_custom: false,
                };
                commit_and_load_dict_ffi(
                    &arc,
                    &data_dir,
                    &id,
                    &bytes,
                    false,
                    status,
                    &start_identity,
                    start_session_gen,
                )
            }
            Err(e) => to_c_json(&serde_json::json!({ "ok": false, "error": e })),
        }
    })
}

/// IC05: Download and atomically write an official Wanxiang extra dictionary file WITHOUT mutating
/// `settings.json` or acquiring settings transaction locks, so hosts (e.g. iOS) can run the network
/// download completely off-lock and commit `enabled_extra_dicts` in a brief serialized transaction.
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_download_extra_dict_file(
    handle: *mut XingYuHandle,
    dict_id: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let id = cstr_arg(dict_id).to_string();
        let (data_dir, start_identity, start_session_gen) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
            }
            let ident = xingyu_core::extra_dicts::DictTxIdentity {
                profile_marker: core.active_profile_marker().to_string(),
                session: core.session.clone(),
            };
            (core.data_dir.clone(), ident, core.session_gen)
        };
        let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(r) => r,
            Err(e) => return to_c_json(&serde_json::json!({ "ok": false, "error": e.to_string() })),
        };
        match rt.block_on(xingyu_core::extra_dicts::download_extra_dict_bytes(&id)) {
            Ok((spec, url, bytes, entries)) => {
                let _io_guard = extra_dict_io_lock()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                {
                    let Ok(core) = arc.lock() else {
                        return to_c_json(&serde_json::json!({ "ok": false, "error": "核心锁异常" }));
                    };
                    if core.closed {
                        return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
                    }
                    // R34-07: Reject stale writes if handle switched profile/session while downloading!
                    if core.session_gen != start_session_gen
                        || core.active_profile_marker() != start_identity.profile_marker
                    {
                        return to_c_json(&serde_json::json!({
                            "ok": false,
                            "error": "下载扩展词库期间账号配置已切换，已取消写入"
                        }));
                    }
                }
                match xingyu_core::extra_dicts::write_extra_dict_bytes_for_identity(
                    &data_dir,
                    spec,
                    url,
                    &bytes,
                    entries,
                    &start_identity,
                ) {
                    Ok((status, existed_before)) => to_c_json(&serde_json::json!({
                        "ok": true,
                        "dict": status,
                        "existed_before": existed_before,
                    })),
                    Err(e) => to_c_json(&serde_json::json!({ "ok": false, "error": e })),
                }
            }
            Err(e) => to_c_json(&serde_json::json!({ "ok": false, "error": e })),
        }
    })
}

/// D06 + D07 + IC05: Stage a local custom dictionary file into an isolated unique `.stage_*.tmp`
/// file WITHOUT touching live `extra_dicts/<id>.dict.yaml` or `settings.json`, serialized against `xingyu_close`.
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_stage_custom_dict_file(
    handle: *mut XingYuHandle,
    display_name: *const c_char,
    file_path: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let name = cstr_arg(display_name).to_string();
        let path_str = cstr_arg(file_path).to_string();
        if path_str.trim().is_empty() {
            return to_c_json(&serde_json::json!({ "ok": false, "error": "文件路径为空" }));
        }
        let data_dir = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
            }
            core.data_dir.clone()
        };
        match xingyu_core::extra_dicts::normalize_custom_dict_from_file(
            &name,
            std::path::Path::new(&path_str),
        ) {
            Ok((dict_id, title, bytes, entries)) => {
                let _io_guard = extra_dict_io_lock()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                {
                    let Ok(core) = arc.lock() else {
                        return to_c_json(&serde_json::json!({ "ok": false, "error": "核心锁异常" }));
                    };
                    if core.closed {
                        return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
                    }
                }
                let existed_before = xingyu_core::extra_dicts::extra_dict_path(&data_dir, &dict_id)
                    .map(|p| p.exists())
                    .unwrap_or(false);
                let extra_dir = xingyu_core::extra_dicts::extra_dicts_dir(&data_dir);
                if let Err(e) = std::fs::create_dir_all(&extra_dir) {
                    return to_c_json(&serde_json::json!({ "ok": false, "error": format!("创建词库目录失败: {e}") }));
                }
                let seq = EXTRA_STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
                let stage_path = extra_dir.join(format!(".stage_{dict_id}_{}_{seq}.tmp", std::process::id()));
                if let Err(e) = xingyu_core::settings::atomic_write_bytes(&stage_path, &bytes) {
                    return to_c_json(&serde_json::json!({ "ok": false, "error": format!("写入暂存词库失败: {e}") }));
                }
                let size_bytes = bytes.len() as u64;
                let status = xingyu_core::extra_dicts::ExtraDictStatus {
                    id: dict_id,
                    name: title.clone(),
                    name_en: title,
                    description: "本机导入的自定义词库（100% 离线本地保存，支持 Rime .dict.yaml 与中文词表）".to_string(),
                    approx_size: if size_bytes >= 1024 * 1024 {
                        format!("{:.1} MB", (size_bytes as f64) / (1024.0 * 1024.0))
                    } else if size_bytes >= 1024 {
                        format!("{} KB", (size_bytes + 512) / 1024)
                    } else {
                        format!("{size_bytes} B")
                    },
                    download_url: String::new(),
                    installed: false,
                    enabled: false,
                    size_bytes,
                    entry_count: entries,
                    loaded_entries: 0,
                    truncated: false,
                    source: "custom".to_string(),
                    license: "本地导入".to_string(),
                    is_custom: true,
                };
                to_c_json(&serde_json::json!({
                    "ok": true,
                    "dict": status,
                    "staged_path": stage_path.to_string_lossy(),
                    "existed_before": existed_before,
                }))
            }
            Err(e) => to_c_json(&serde_json::json!({ "ok": false, "error": e })),
        }
    })
}

/// D08 + D10 + D10b + D10c + D12 + D13 + MAC01 + MAC02:
/// Delegates to `commit_and_load_dict_ffi` after off-lock single-FD bounded read & normalization.
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_import_custom_dict(
    handle: *mut XingYuHandle,
    display_name: *const c_char,
    file_path: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let name = cstr_arg(display_name).to_string();
        let path_str = cstr_arg(file_path).to_string();
        if path_str.trim().is_empty() {
            return to_c_json(&serde_json::json!({ "ok": false, "error": "文件路径为空" }));
        }
        let (data_dir, start_identity, start_session_gen) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
            }
            (
                core.data_dir.clone(),
                xingyu_core::extra_dicts::DictTxIdentity {
                    profile_marker: core.active_profile_marker().to_string(),
                    session: core.session.clone(),
                },
                core.session_gen,
            )
        };
        let (id, title, bytes, entries) =
            match xingyu_core::extra_dicts::normalize_custom_dict_from_file(
                &name,
                std::path::Path::new(&path_str),
            ) {
                Ok(v) => v,
                Err(e) => return to_c_json(&serde_json::json!({ "ok": false, "error": e })),
            };
        let size_bytes = bytes.len() as u64;
        let status = xingyu_core::extra_dicts::ExtraDictStatus {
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
            enabled: true,
            size_bytes,
            entry_count: entries,
            loaded_entries: 0,
            truncated: false,
            source: "custom".to_string(),
            license: "本地导入".to_string(),
            is_custom: true,
        };
        commit_and_load_dict_ffi(
            &arc,
            &data_dir,
            &id,
            &bytes,
            true,
            status,
            &start_identity,
            start_session_gen,
        )
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_remove_extra_dict(
    handle: *mut XingYuHandle,
    dict_id: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let id = cstr_arg(dict_id).to_string();
        if !xingyu_core::extra_dicts::is_valid_extra_dict_id(&id) {
            return to_c_json(&serde_json::json!({ "ok": false, "error": format!("不支持的扩展词库 ID: {id}") }));
        }
        // R34-08: Capture `(data_dir, start_identity, start_session_gen)` BEFORE waiting on `extra_dict_io_lock()`
        // so a profile/session switch while queued can NEVER rebind this delete request to the new profile!
        let (data_dir, start_identity, start_session_gen) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
            }
            let ident = xingyu_core::extra_dicts::DictTxIdentity {
                profile_marker: core.active_profile_marker().to_string(),
                session: core.session.clone(),
            };
            (core.data_dir.clone(), ident, core.session_gen)
        };
        // D07 + D10b + N01: Serialize under EXTRA_DICT_IO_LOCK; NEVER nest core lock inside settings lock;
        // delete dict file AND update settings.json inside ONE cross-process `with_settings_lock`!
        let _io_guard = extra_dict_io_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (fallback_settings, pre_remove_epoch) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
            }
            if core.session_gen != start_session_gen
                || core.active_profile_marker() != start_identity.profile_marker
            {
                return to_c_json(&serde_json::json!({
                    "ok": false,
                    "error": "等待删除词库期间账号配置已切换，已取消删除"
                }));
            }
            let mut base = core.settings.clone();
            if core.session.is_some() {
                base.dict.custom_phrases.clear();
            }
            (base, core.extra_dict_epoch)
        };
        let (mut target_u_ext, mut target_en_ids) =
            match xingyu_core::extra_dicts::remove_dict_tx_on_disk_for_identity(
                &data_dir,
                &id,
                &fallback_settings,
                &start_identity,
            ) {
                Ok(v) => v,
                Err(e) => return to_c_json(&serde_json::json!({ "ok": false, "error": e })),
            };

        // D12-2: Verify `extra_dict_epoch`, authoritative disk `settings.json`, AND file signature
        // BEFORE and AFTER off-lock rebuild & Rime deploy so concurrent updates are NEVER overwritten!
        let mut synced_ok = false;
        let mut last_err: Option<String> = None;
        for _ in 0..3 {
            let (disk_u, disk_en) =
                match read_disk_dict_settings_ffi(&data_dir, target_u_ext, &target_en_ids) {
                    Ok(v) => v,
                    Err(e) => {
                        last_err = Some(e);
                        break;
                    }
                };
            target_u_ext = disk_u;
            target_en_ids = disk_en;

            let (built_sig, store, stats) =
                match xingyu_core::builtin_engine::BuiltinEngine::build_extra_dict_maps(
                    &data_dir,
                    target_u_ext,
                    &target_en_ids,
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        last_err = Some(format!(
                            "词库文件已移除，但重载剩余扩展词库失败: {e}"
                        ));
                        break;
                    }
                };

            enum RmOutcome {
                Done(Option<xingyu_core::builtin_engine::ExtraDictStore>),
                Retry(bool, Vec<String>),
                Err(String),
            }

            let out = {
                let Ok(mut core) = arc.lock() else {
                    last_err = Some("核心锁异常".into());
                    break;
                };
                if core.closed {
                    RmOutcome::Err("引擎已关闭".into())
                } else {
                    match read_disk_dict_settings_ffi(&data_dir, target_u_ext, &target_en_ids) {
                        Err(e) => RmOutcome::Err(e),
                        Ok((cur_u, cur_en)) => {
                            let cur_sig =
                                xingyu_core::builtin_engine::BuiltinEngine::compute_extra_dicts_sig(
                                    &data_dir, cur_u, &cur_en,
                                );
                            // R35-08: Only accept a concurrent epoch bump as complete if the loaded signature
                            // ACTUALLY matches post-delete disk truth; otherwise sync/swap to purge deleted dict!
                            if core.extra_dict_epoch != pre_remove_epoch
                                && core.builtin.loaded_extra_sig() == cur_sig
                                && core.settings.dict.use_extended_dicts == cur_u
                                && core.settings.dict.enabled_extra_dicts == cur_en
                            {
                                RmOutcome::Done(None)
                            } else if cur_u != target_u_ext || cur_en != target_en_ids || cur_sig != built_sig {
                                RmOutcome::Retry(cur_u, cur_en)
                            } else {
                                core.settings.dict.use_extended_dicts = cur_u;
                                core.settings.dict.enabled_extra_dicts = cur_en.clone();
                                if core.rime.is_some() {
                                    if let Err(e) = core.deploy_rime_only() {
                                        RmOutcome::Err(e)
                                    } else {
                                        match read_disk_dict_settings_ffi(&data_dir, cur_u, &cur_en) {
                                            Err(e) => RmOutcome::Err(e),
                                            Ok((post_u, post_en)) => {
                                                let post_sig =
                                                    xingyu_core::builtin_engine::BuiltinEngine::compute_extra_dicts_sig(
                                                        &data_dir, post_u, &post_en,
                                                    );
                                                if post_u != cur_u || post_en != cur_en || post_sig != built_sig {
                                                    RmOutcome::Retry(post_u, post_en)
                                                } else {
                                                    // R2-03: Rime is attached in this branch — keep Builtin maps empty!
                                                    let old = core.builtin.set_extra_dict_stats_only(stats);
                                                    core.extra_dict_epoch =
                                                        core.extra_dict_epoch.wrapping_add(1);
                                                    core.clamp_builtin_page();
                                                    core.clear_displayed_history();
                                                    core.bump_revision();
                                                    RmOutcome::Done(old)
                                                }
                                            }
                                        }
                                    }
                                } else {
                                    let old = core.builtin.swap_extra_dict_maps(
                                        built_sig, store, stats,
                                    );
                                    core.extra_dict_epoch = core.extra_dict_epoch.wrapping_add(1);
                                    core.clamp_builtin_page();
                                    core.clear_displayed_history();
                                    core.bump_revision();
                                    RmOutcome::Done(Some(old))
                                }
                            }
                        }
                    }
                }
            };

            match out {
                RmOutcome::Done(old) => {
                    drop(old);
                    synced_ok = true;
                    break;
                }
                RmOutcome::Err(e) => {
                    last_err = Some(e);
                    break;
                }
                RmOutcome::Retry(nu, nen) => {
                    target_u_ext = nu;
                    target_en_ids = nen;
                    continue;
                }
            }
        }

        if !synced_ok {
            let evicted = {
                if let Ok(mut core) = arc.lock() {
                    let already_matches_disk = read_disk_dict_settings_ffi(
                        &data_dir,
                        target_u_ext,
                        &target_en_ids,
                    )
                    .map(|(cu, cen)| {
                        let csig = xingyu_core::builtin_engine::BuiltinEngine::compute_extra_dicts_sig(
                            &data_dir, cu, &cen,
                        );
                        core.builtin.loaded_extra_sig() == csig
                            && core.settings.dict.use_extended_dicts == cu
                            && core.settings.dict.enabled_extra_dicts == cen
                    })
                    .unwrap_or(false);
                    if !core.closed && !already_matches_disk {
                        let old = core.builtin.swap_extra_dict_maps(
                            String::new(),
                            xingyu_core::builtin_engine::ExtraDictStore::default(),
                            HashMap::new(),
                        );
                        core.extra_dict_epoch = core.extra_dict_epoch.wrapping_add(1);
                        core.clamp_builtin_page();
                        core.clear_displayed_history();
                        core.bump_revision();
                        Some(old)
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            drop(evicted);
            return to_c_json(&serde_json::json!({
                "ok": false,
                "error": last_err.unwrap_or_else(|| "词库文件已移除，但重载剩余扩展词库失败，请检查其他词库文件后重试".into())
            }));
        }
        to_c_json(&serde_json::json!({ "ok": true }))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_delete_account_for(
    handle: *mut XingYuHandle,
    expected_user_id: *const c_char,
    expected_server_url: *const c_char,
) -> *mut c_char {
    let uid = cstr_arg(expected_user_id).to_string();
    let srv = cstr_arg(expected_server_url).to_string();
    delete_account_inner(handle, Some((&uid, &srv)))
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_export_personal_backup_json(
    handle: *mut XingYuHandle,
    platform: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let plat = cstr_arg(platform);
        let Ok(mut core) = arc.lock() else {
            return ptr::null_mut();
        };
        if core.closed {
            return ptr::null_mut();
        }
        match core.export_personal_backup_json(&plat) {
            Ok(json) => CString::new(json).map(CString::into_raw).unwrap_or(ptr::null_mut()),
            Err(_) => ptr::null_mut(),
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_import_personal_backup_json(
    handle: *mut XingYuHandle,
    json_utf8: *const c_char,
    replace_settings: c_int,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let raw = cstr_arg(json_utf8);
        let Ok(mut core) = arc.lock() else {
            return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎锁异常" }));
        };
        if core.closed {
            return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
        }
        match core.import_personal_backup_json(&raw, replace_settings != 0) {
            Ok(rep) => to_c_json(&rep),
            Err(e) => to_c_json(&serde_json::json!({ "ok": false, "error": e })),
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_get_next_key_weights(
    handle: *mut XingYuHandle,
    out_weights_26: *mut f32,
) -> c_int {
    ffi_int(|| {
        if out_weights_26.is_null() {
            return 0;
        }
        let Some(arc) = lookup_handle(handle) else {
            return 0;
        };
        let Ok(core) = arc.lock() else {
            return 0;
        };
        if core.closed {
            return 0;
        }
        let weights = core.next_key_weights();
        unsafe {
            std::ptr::copy_nonoverlapping(weights.as_ptr(), out_weights_26, 26);
        }
        1
    })
}

static NEXT_E2EE_STAGE_TOKEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// R20-18 + R21-05 + R22-07: Explicit 3-state slot machine with a cooperative `Arc<E2eeCancelToken>`
/// passed straight into `execute_e2ee_sync_io_with_cancel` so concurrent `xingyu_e2ee_sync_abort(token)`
/// immediately cancels in-flight HTTP GET/PUT futures AND synchronizes with Folder write start!
enum StagedE2eeSlot {
    Ready(xingyu_core::E2eePreparedSync),
    Executing {
        cancel_token: Arc<xingyu_core::e2ee_sync::E2eeCancelToken>,
    },
    Executed {
        prepared: xingyu_core::E2eePreparedSync,
        report: xingyu_core::e2ee_sync::E2eeSyncReport,
    },
}

fn e2ee_stage_map() -> &'static Mutex<HashMap<u64, StagedE2eeSlot>> {
    static MAP: OnceLock<Mutex<HashMap<u64, StagedE2eeSlot>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn e2ee_sync_prepare_inner(
    handle: *mut XingYuHandle,
    platform: *const c_char,
    expected_manual_rev: Option<u64>,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎句柄无效" }));
        };
        if let Some(exp) = expected_manual_rev {
            if xingyu_core::e2ee_sync::current_e2ee_auth_rev() != exp {
                return to_c_json(&serde_json::json!({
                    "ok": false,
                    "error": "同步排队期间 E2EE 授权配置已变更，已中止旧同步"
                }));
            }
        }
        let plat = cstr_arg(platform);
        let prepared = {
            let Ok(mut core) = arc.lock() else {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎锁异常" }));
            };
            if core.closed {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
            }
            match core.prepare_e2ee_sync_snapshot_checked(&plat, expected_manual_rev) {
                Ok(p) => p,
                Err(e) => return to_c_json(&serde_json::json!({ "ok": false, "error": e })),
            }
        };
        let tok = NEXT_E2EE_STAGE_TOKEN.fetch_add(1, Ordering::Relaxed);
        let mut map = e2ee_stage_map().lock().unwrap_or_else(|e| e.into_inner());
        if map.len() > 16 {
            // Only evict idle non-executing tokens if stage map overflows
            map.retain(|_, v| matches!(v, StagedE2eeSlot::Executing { .. }));
        }
        map.insert(tok, StagedE2eeSlot::Ready(prepared));
        to_c_json(&serde_json::json!({ "ok": true, "token": tok }))
    })
}

/// SYNC07 Phase 1 (iOS/macOS staged E2EE): Prepare snapshot under brief lock and return a token.
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_e2ee_sync_prepare(
    handle: *mut XingYuHandle,
    platform: *const c_char,
) -> *mut c_char {
    e2ee_sync_prepare_inner(handle, platform, None)
}

/// R6-02: Same as `xingyu_e2ee_sync_prepare`, binding the caller's enqueue-time manual auth revision so
/// revocation while queued aborts BEFORE snapshotting or sending any authenticated network request!
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_e2ee_sync_prepare_checked(
    handle: *mut XingYuHandle,
    platform: *const c_char,
    expected_manual_rev: u64,
) -> *mut c_char {
    e2ee_sync_prepare_inner(handle, platform, Some(expected_manual_rev))
}

/// SYNC07 Phase 2 (lock-free network/Argon2id I/O): Execute E2EE transport using staged `token`.
/// R20-18: Keeps token in `Executing { cancelled }` while off-lock so concurrent `abort(token)` marks
/// it cancelled and prevents post-I/O re-insertion or commit!
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_e2ee_sync_execute(token: u64) -> *mut c_char {
    ffi_ptr(|| {
        let cancel_token = Arc::new(xingyu_core::e2ee_sync::E2eeCancelToken::new());
        let mut prepared = {
            let mut map = e2ee_stage_map().lock().unwrap_or_else(|e| e.into_inner());
            match map.remove(&token) {
                Some(StagedE2eeSlot::Ready(p)) => {
                    map.insert(
                        token,
                        StagedE2eeSlot::Executing {
                            cancel_token: Arc::clone(&cancel_token),
                        },
                    );
                    p
                }
                Some(other) => {
                    map.insert(token, other);
                    return to_c_json(&serde_json::json!({ "ok": false, "error": "同步会话正在执行或已执行" }));
                }
                None => {
                    return to_c_json(&serde_json::json!({ "ok": false, "error": "无效或已过期的同步会话" }));
                }
            }
        };
        let io_res =
            XingYuCore::execute_e2ee_sync_io_with_cancel(&mut prepared, Some(cancel_token.as_ref()));
        let mut map = e2ee_stage_map().lock().unwrap_or_else(|e| e.into_inner());
        let was_cancelled = match map.remove(&token) {
            Some(StagedE2eeSlot::Executing { cancel_token }) => cancel_token.is_cancelled(),
            _ => true,
        };
        if was_cancelled {
            return to_c_json(&serde_json::json!({ "ok": false, "error": "同步会话已被取消" }));
        }
        match io_res {
            Ok(report) => {
                let rep_json = to_c_json(&report);
                map.insert(token, StagedE2eeSlot::Executed { prepared, report });
                rep_json
            }
            Err(e) => to_c_json(&serde_json::json!({ "ok": false, "error": e })),
        }
    })
}

/// SYNC07 Phase 3 (post-reharvest commit): Commit staged E2EE sync result into `handle` after caller
/// has re-harvested any fresh keyboard-extension writes performed during Phase 2!
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_e2ee_sync_commit(
    handle: *mut XingYuHandle,
    token: u64,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            xingyu_e2ee_sync_abort(token);
            return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎句柄无效" }));
        };
        let (prepared, report) = {
            let mut map = e2ee_stage_map().lock().unwrap_or_else(|e| e.into_inner());
            match map.remove(&token) {
                Some(StagedE2eeSlot::Executed { prepared, report }) => (prepared, report),
                Some(StagedE2eeSlot::Ready(_)) => {
                    return to_c_json(&serde_json::json!({ "ok": false, "error": "同步网络阶段尚未完成" }));
                }
                Some(StagedE2eeSlot::Executing { cancel_token }) => {
                    map.insert(token, StagedE2eeSlot::Executing { cancel_token });
                    return to_c_json(&serde_json::json!({ "ok": false, "error": "同步网络阶段仍在执行中" }));
                }
                None => {
                    return to_c_json(&serde_json::json!({ "ok": false, "error": "无效或已过期的同步会话" }));
                }
            }
        };
        let commit_res = {
            let Ok(mut core) = arc.lock() else {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎锁异常" }));
            };
            if core.closed {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭，已放弃回写" }));
            }
            match core.commit_e2ee_sync_result(&prepared, &report) {
                Ok(extras_changed) => {
                    let epoch = if extras_changed {
                        core.extra_dict_epoch = core.extra_dict_epoch.wrapping_add(1);
                        Some(core.extra_dict_epoch)
                    } else {
                        None
                    };
                    Ok(epoch)
                }
                Err(e) => Err(e),
            }
        };
        match commit_res {
            Ok(extra_epoch) => {
                // R2-41 + R3-26 + R4-24: Return explicit `committed: true` alongside `extra_dict_reload_failed`
                // so iOS Host App ALWAYS publishes committed files to App Group & updates UI even on dict reload error!
                if let Some(ep) = extra_epoch {
                    if matches!(
                        reload_extra_dicts_off_lock_ex(&arc, Some(ep)),
                        ReloadExtraOutcome::Failed
                    ) {
                        return to_c_json(&serde_json::json!({
                            "ok": false,
                            "committed": true,
                            "extra_dict_reload_failed": true,
                            "message": report.message,
                            "error": format!(
                                "E2EE 同步配置已保存（{}），但扩展词库热重载失败（词库文件可能损坏或超过体积上限），请前往词库页检查并重试",
                                report.message
                            )
                        }));
                    }
                }
                let mut val = serde_json::to_value(&report).unwrap_or_else(|_| serde_json::json!({ "ok": true }));
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("committed".into(), serde_json::Value::Bool(true));
                    obj.insert("extra_dict_reload_failed".into(), serde_json::Value::Bool(false));
                }
                to_c_json(&val)
            }
            Err(e) => to_c_json(&serde_json::json!({ "ok": false, "committed": false, "error": e })),
        }
    })
}

/// R4-02 + R4-03: Immediately bump the in-process E2EE authorization revision without taking any mutex
/// so an in-flight slow network sync aborts right before remote write/commit when the user revokes consent!
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_bump_e2ee_auth_rev() -> u64 {
    xingyu_core::e2ee_sync::bump_e2ee_auth_rev()
}

/// R6-02 + R6-05: Read the current in-process E2EE authorization revision at enqueue time.
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_current_e2ee_auth_rev() -> u64 {
    xingyu_core::e2ee_sync::current_e2ee_auth_rev()
}

/// SYNC07 + R20-18 + R23-08: Atomically remove the staged slot while holding `e2ee_stage_map`
/// BEFORE cancelling so a finishing `xingyu_e2ee_sync_execute` can NEVER observe `!is_cancelled()`
/// and insert `Executed`, then signal `cancel_token.cancel()` outside the lock!
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_e2ee_sync_abort(token: u64) {
    let _ = std::panic::catch_unwind(|| {
        let cancel_opt = {
            let mut map = e2ee_stage_map().lock().unwrap_or_else(|e| e.into_inner());
            match map.remove(&token) {
                Some(StagedE2eeSlot::Executing { cancel_token }) => Some(cancel_token),
                _ => None,
            }
        };
        if let Some(cancel_token) = cancel_opt {
            cancel_token.cancel();
        }
    });
}

/// R2-12 + R17-23 + R17-24: Sanitize & serialize `UserEvolutionData` JSON strictly within 512 KiB using Rust's
/// authoritative `to_bounded_json_vec` (returns `NULL` on NULL/empty/invalid-UTF8/parse error or >512 KiB overflow!).
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_sanitize_evolution_json(json_utf8: *const c_char) -> *mut c_char {
    ffi_ptr(|| {
        const MAX_JSON_BYTES: usize = xingyu_core::evolution::MAX_EVOLUTION_FILE_BYTES as usize;
        if json_utf8.is_null() {
            return ptr::null_mut();
        }
        let Ok(raw) = unsafe { CStr::from_ptr(json_utf8) }.to_str() else {
            return ptr::null_mut();
        };
        if raw.is_empty() || raw.len() > MAX_JSON_BYTES {
            return ptr::null_mut();
        }
        let Ok(mut evo) = xingyu_core::evolution::parse_evolution_json_object_strict(raw) else {
            return ptr::null_mut();
        };
        let Ok(bytes) = evo.to_bounded_json_vec() else {
            return ptr::null_mut();
        };
        let Ok(s) = String::from_utf8(bytes) else {
            return ptr::null_mut();
        };
        CString::new(s).map(CString::into_raw).unwrap_or(ptr::null_mut())
    })
}

/// R10-11 + R10-12: Single-source-of-truth sensitive input predicate (URLs, emails, IPv4/IPv6, credentials)
/// so Swift/iOS filters sensitive entries BEFORE sorting & truncating to 4000/1500 entries!
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_is_sensitive_word(word_utf8: *const c_char) -> c_int {
    ffi_int(|| {
        if word_utf8.is_null() {
            return 0;
        }
        let Ok(raw) = unsafe { CStr::from_ptr(word_utf8) }.to_str() else {
            return 1;
        };
        if xingyu_core::evolution::is_sensitive_forget_input(raw) {
            1
        } else {
            0
        }
    })
}

/// R9-13 + R9-14 + R17-23 + R17-24: Filter sensitive words/URLs/emails/IPs/secrets and enforce count & 512 KiB
/// bounds on `builtin_user_freq.json` using Rust core's single source of truth (returns `NULL` on error!).
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_sanitize_user_freq_json(json_utf8: *const c_char) -> *mut c_char {
    ffi_ptr(|| {
        const MAX_JSON_BYTES: usize = xingyu_core::evolution::MAX_EVOLUTION_FILE_BYTES as usize;
        if json_utf8.is_null() {
            return ptr::null_mut();
        }
        let Ok(raw) = unsafe { CStr::from_ptr(json_utf8) }.to_str() else {
            return ptr::null_mut();
        };
        if raw.is_empty() || raw.len() > MAX_JSON_BYTES {
            return ptr::null_mut();
        }
        if xingyu_core::evolution::validate_json_root_object_no_dup_keys(raw).is_err() {
            return ptr::null_mut();
        }
        let Ok(mut freq) = serde_json::from_str::<std::collections::HashMap<String, u32>>(raw) else {
            return ptr::null_mut();
        };
        let mut empty_bg = std::collections::HashMap::new();
        let Ok((freq_bytes, _)) =
            xingyu_core::builtin_engine::BuiltinEngine::bound_user_freq_and_bigrams(&mut freq, &mut empty_bg)
        else {
            return ptr::null_mut();
        };
        let Ok(s) = String::from_utf8(freq_bytes) else {
            return ptr::null_mut();
        };
        CString::new(s).map(CString::into_raw).unwrap_or(ptr::null_mut())
    })
}

/// R9-13 + R9-14 + R17-23 + R17-24: Normalize legacy 2-field keys, filter sensitive bigrams, and enforce count &
/// 512 KiB bounds on `builtin_user_bigrams.json` using Rust core's single source of truth (returns `NULL` on error!).
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_sanitize_user_bigrams_json(json_utf8: *const c_char) -> *mut c_char {
    ffi_ptr(|| {
        const MAX_JSON_BYTES: usize = xingyu_core::evolution::MAX_EVOLUTION_FILE_BYTES as usize;
        if json_utf8.is_null() {
            return ptr::null_mut();
        }
        let Ok(raw) = unsafe { CStr::from_ptr(json_utf8) }.to_str() else {
            return ptr::null_mut();
        };
        if raw.is_empty() || raw.len() > MAX_JSON_BYTES {
            return ptr::null_mut();
        }
        if xingyu_core::evolution::validate_json_root_object_no_dup_keys(raw).is_err() {
            return ptr::null_mut();
        }
        let Ok(mut bg) = serde_json::from_str::<std::collections::HashMap<String, u32>>(raw) else {
            return ptr::null_mut();
        };
        let mut empty_freq = std::collections::HashMap::new();
        let Ok((_, bg_bytes)) =
            xingyu_core::builtin_engine::BuiltinEngine::bound_user_freq_and_bigrams(&mut empty_freq, &mut bg)
        else {
            return ptr::null_mut();
        };
        let Ok(s) = String::from_utf8(bg_bytes) else {
            return ptr::null_mut();
        };
        CString::new(s).map(CString::into_raw).unwrap_or(ptr::null_mut())
    })
}

/// R16-03..R16-12 + R17-23 + R17-24: Single-source-of-truth 3-table userdb reconciler exposed over FFI so Apple
/// `XingYuSharedStorage` and `XingYuICloudSync` delegate 100% of watermark, epoch-tombstone, surviving-key
/// timestamp, and capacity-bounded triplet merging directly to Rust!
/// Strictly treats ONLY `NULL` as missing; non-null empty `""` (truncated 0-byte file) or invalid UTF-8 (`0xFF`)
/// returns `NULL`!
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_reconcile_userdb_triplets_json(
    a_freq_json: *const c_char,
    a_bigrams_json: *const c_char,
    a_evo_json: *const c_char,
    b_freq_json: *const c_char,
    b_bigrams_json: *const c_char,
    b_evo_json: *const c_char,
    is_manual_restore: c_int,
) -> *mut c_char {
    ffi_ptr(|| {
        const MAX_JSON_BYTES: usize = xingyu_core::evolution::MAX_EVOLUTION_FILE_BYTES as usize;
        let parse_map_opt = |p: *const c_char| -> Result<std::collections::HashMap<String, u32>, ()> {
            if p.is_null() {
                return Ok(std::collections::HashMap::new());
            }
            let raw = unsafe { CStr::from_ptr(p) }.to_str().map_err(|_| ())?;
            if raw.is_empty() || raw.len() > MAX_JSON_BYTES {
                return Err(());
            }
            xingyu_core::evolution::validate_json_root_object_no_dup_keys(raw).map_err(|_| ())?;
            serde_json::from_str::<std::collections::HashMap<String, u32>>(raw).map_err(|_| ())
        };
        let parse_evo_opt = |p: *const c_char| -> Result<xingyu_core::evolution::UserEvolutionData, ()> {
            if p.is_null() {
                return Ok(xingyu_core::evolution::UserEvolutionData::new());
            }
            let raw = unsafe { CStr::from_ptr(p) }.to_str().map_err(|_| ())?;
            if raw.is_empty() || raw.len() > MAX_JSON_BYTES {
                return Err(());
            }
            // R18-25 + R18-23: Reject non-object JSON roots (e.g. `[]`, `[1]`) and out-of-range timestamps!
            xingyu_core::evolution::parse_evolution_json_object_strict(raw).map_err(|_| ())
        };

        let (Ok(af), Ok(ab), Ok(ae), Ok(bf), Ok(bb), Ok(be)) = (
            parse_map_opt(a_freq_json),
            parse_map_opt(a_bigrams_json),
            parse_evo_opt(a_evo_json),
            parse_map_opt(b_freq_json),
            parse_map_opt(b_bigrams_json),
            parse_evo_opt(b_evo_json),
        ) else {
            return ptr::null_mut();
        };

        let Ok((_, _, _, fb, bb_out, eb)) =
            xingyu_core::builtin_engine::BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                vec![(af, ab, ae), (bf, bb, be)],
                if is_manual_restore != 0 { Some(1) } else { None },
            )
        else {
            return ptr::null_mut();
        };
        let (Ok(fs), Ok(bs), Ok(es)) = (
            String::from_utf8(fb),
            String::from_utf8(bb_out),
            String::from_utf8(eb),
        ) else {
            return ptr::null_mut();
        };
        to_c_json(&serde_json::json!({
            "freq_json": fs,
            "bigrams_json": bs,
            "evolution_json": es,
        }))
    })
}

/// R18-22 + R18-25: Multi-party N-way 3-table userdb CRDT reconciler exposed over FFI so Apple iOS iCloud sync
/// reconciles `[Host, Extension, iCloud]` in ONE single order-invariant pass without premature 2-stage bounding!
/// `sides_json_utf8`: JSON array of objects `[{"freq_json": str|null, "bigrams_json": str|null, "evolution_json": str|null}, ...]`.
/// `manual_restore_from_idx`: `-1` for normal sync, or `0..N-1` for manual restore from that side index.
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_reconcile_userdb_triplets_many_json(
    sides_json_utf8: *const c_char,
    manual_restore_from_idx: c_int,
) -> *mut c_char {
    ffi_ptr(|| {
        const MAX_JSON_BYTES: usize = xingyu_core::evolution::MAX_EVOLUTION_FILE_BYTES as usize;
        if sides_json_utf8.is_null() {
            return ptr::null_mut();
        }
        let Ok(raw_sides_str) = unsafe { CStr::from_ptr(sides_json_utf8) }.to_str() else {
            return ptr::null_mut();
        };
        if raw_sides_str.is_empty() || raw_sides_str.len() > 16 * 1024 * 1024 {
            return ptr::null_mut();
        }
        if xingyu_core::evolution::validate_json_no_dup_keys(raw_sides_str).is_err() {
            return ptr::null_mut();
        }
        let Ok(root) = serde_json::from_str::<serde_json::Value>(raw_sides_str) else {
            return ptr::null_mut();
        };
        let Some(arr) = root.as_array() else {
            return ptr::null_mut();
        };
        if arr.is_empty() || arr.len() > 32 {
            return ptr::null_mut();
        }
        let mut parsed_sides: Vec<(
            std::collections::HashMap<String, u32>,
            std::collections::HashMap<String, u32>,
            xingyu_core::evolution::UserEvolutionData,
        )> = Vec::with_capacity(arr.len());
        for item in arr {
            let Some(obj) = item.as_object() else {
                return ptr::null_mut();
            };
            let parse_map_field = |key: &str| -> Result<std::collections::HashMap<String, u32>, ()> {
                match obj.get(key) {
                    None | Some(serde_json::Value::Null) => Ok(std::collections::HashMap::new()),
                    Some(serde_json::Value::String(s)) => {
                        if s.is_empty() || s.len() > MAX_JSON_BYTES {
                            return Err(());
                        }
                        xingyu_core::evolution::validate_json_root_object_no_dup_keys(s)
                            .map_err(|_| ())?;
                        serde_json::from_str::<std::collections::HashMap<String, u32>>(s)
                            .map_err(|_| ())
                    }
                    _ => Err(()),
                }
            };
            let parse_evo_field = |key: &str| -> Result<xingyu_core::evolution::UserEvolutionData, ()> {
                match obj.get(key) {
                    None | Some(serde_json::Value::Null) => {
                        Ok(xingyu_core::evolution::UserEvolutionData::new())
                    }
                    Some(serde_json::Value::String(s)) => {
                        if s.is_empty() || s.len() > MAX_JSON_BYTES {
                            return Err(());
                        }
                        xingyu_core::evolution::parse_evolution_json_object_strict(s)
                            .map_err(|_| ())
                    }
                    _ => Err(()),
                }
            };
            let (Ok(f), Ok(b), Ok(e)) = (
                parse_map_field("freq_json"),
                parse_map_field("bigrams_json"),
                parse_evo_field("evolution_json"),
            ) else {
                return ptr::null_mut();
            };
            parsed_sides.push((f, b, e));
        }
        // R19-23: Explicitly accept ONLY `-1` (normal sync) or `0..parsed_sides.len()`; reject `< -1`!
        let restore_idx = if manual_restore_from_idx == -1 {
            None
        } else if manual_restore_from_idx >= 0 {
            let idx = manual_restore_from_idx as usize;
            if idx >= parsed_sides.len() {
                return ptr::null_mut();
            }
            Some(idx)
        } else {
            return ptr::null_mut();
        };
        let Ok((_, _, _, fb, bb_out, eb)) =
            xingyu_core::builtin_engine::BuiltinEngine::reconcile_and_prepare_userdb_triplets_many(
                parsed_sides,
                restore_idx,
            )
        else {
            return ptr::null_mut();
        };
        let (Ok(fs), Ok(bs), Ok(es)) = (
            String::from_utf8(fb),
            String::from_utf8(bb_out),
            String::from_utf8(eb),
        ) else {
            return ptr::null_mut();
        };
        to_c_json(&serde_json::json!({
            "freq_json": fs,
            "bigrams_json": bs,
            "evolution_json": es,
        }))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_e2ee_sync_now(
    handle: *mut XingYuHandle,
    platform: *const c_char,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎句柄无效" }));
        };
        let plat = cstr_arg(platform);
        // D07 Phase 1: Snapshot under brief mutex lock (<2ms), then DROP mutex before Argon2id + network I/O!
        let mut prepared = {
            let Ok(mut core) = arc.lock() else {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎锁异常" }));
            };
            if core.closed {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
            }
            match core.prepare_e2ee_sync_snapshot(&plat) {
                Ok(p) => p,
                Err(e) => return to_c_json(&serde_json::json!({ "ok": false, "error": e })),
            }
        };
        // D07 Phase 2: Lock-free Argon2id KDF + Folder/WebDAV/LAN network I/O (never blocks IME typing!)
        let report = match XingYuCore::execute_e2ee_sync_io(&mut prepared) {
            Ok(r) => r,
            Err(e) => return to_c_json(&serde_json::json!({ "ok": false, "error": e })),
        };
        // D07 Phase 3: Re-acquire mutex briefly to re-merge fresh disk state and commit atomically
        let commit_res = {
            let Ok(mut core) = arc.lock() else {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎锁异常" }));
            };
            if core.closed {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭，已放弃回写" }));
            }
            match core.commit_e2ee_sync_result(&prepared, &report) {
                Ok(extras_changed) => {
                    let epoch = if extras_changed {
                        core.extra_dict_epoch = core.extra_dict_epoch.wrapping_add(1);
                        Some(core.extra_dict_epoch)
                    } else {
                        None
                    };
                    Ok(epoch)
                }
                Err(e) => Err(e),
            }
        };
        match commit_res {
            Ok(extra_epoch) => {
                // R2-41 + R3-26 + R4-24: Return explicit `committed: true` alongside `extra_dict_reload_failed`!
                if let Some(ep) = extra_epoch {
                    if matches!(
                        reload_extra_dicts_off_lock_ex(&arc, Some(ep)),
                        ReloadExtraOutcome::Failed
                    ) {
                        return to_c_json(&serde_json::json!({
                            "ok": false,
                            "committed": true,
                            "extra_dict_reload_failed": true,
                            "message": report.message,
                            "error": format!(
                                "E2EE 同步配置已保存（{}），但扩展词库热重载失败（词库文件可能损坏或超过体积上限），请前往词库页检查并重试",
                                report.message
                            )
                        }));
                    }
                }
                let mut val = serde_json::to_value(&report).unwrap_or_else(|_| serde_json::json!({ "ok": true }));
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("committed".into(), serde_json::Value::Bool(true));
                    obj.insert("extra_dict_reload_failed".into(), serde_json::Value::Bool(false));
                }
                to_c_json(&val)
            }
            Err(e) => to_c_json(&serde_json::json!({ "ok": false, "committed": false, "error": e })),
        }
    })
}

fn test_e2ee_webdav_inner(
    handle: *mut XingYuHandle,
    expected_manual_rev: Option<u64>,
) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎句柄无效" }));
        };
        // D07 + R6-05 + R33-16: Delegate to Core's canonical 2-phase WebDAV probe (acquiring
        // `with_settings_lock`, recovering journal, rejecting `profile_switch.journal`, verifying
        // full `same_auth_session` + handle marker + expected_manual_rev, then dropping mutex for off-lock I/O!).
        let probe = {
            let Ok(core) = arc.lock() else {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎锁异常" }));
            };
            if core.closed {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
            }
            match core.prepare_e2ee_webdav_probe(expected_manual_rev) {
                Ok(p) => p,
                Err(e) => return to_c_json(&serde_json::json!({ "ok": false, "error": e })),
            }
        };
        match XingYuCore::execute_e2ee_webdav_probe(&probe) {
            Ok(msg) => to_c_json(&serde_json::json!({ "ok": true, "message": msg })),
            Err(e) => to_c_json(&serde_json::json!({ "ok": false, "error": e })),
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_test_e2ee_webdav(handle: *mut XingYuHandle) -> *mut c_char {
    test_e2ee_webdav_inner(handle, None)
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_test_e2ee_webdav_checked(
    handle: *mut XingYuHandle,
    expected_manual_rev: u64,
) -> *mut c_char {
    test_e2ee_webdav_inner(handle, Some(expected_manual_rev))
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_delete_account(handle: *mut XingYuHandle) -> *mut c_char {
    delete_account_inner(handle, None)
}

#[cfg(test)]
mod ffi_round1_tests {
    use super::*;
    use std::ffi::CString;

    fn take_json(p: *mut c_char) -> serde_json::Value {
        assert!(!p.is_null());
        let s = unsafe { CStr::from_ptr(p) }.to_str().unwrap().to_string();
        xingyu_free_string(p);
        serde_json::from_str(&s).unwrap()
    }

    #[test]
    fn ffi_clear_predictions_predict_commit_and_delta_settings_work() {
        let dir = std::env::temp_dir().join(format!("xy_ffi_r1_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let dir_c = CString::new(dir.to_string_lossy().as_ref()).unwrap();
        let h = xingyu_open(dir_c.as_ptr());
        assert!(!h.is_null());

        let empty = CString::new("").unwrap();
        let act_pc = CString::new("predict_commit").unwrap();
        let act_cp = CString::new("clear_predictions").unwrap();
        let act_t9 = CString::new("t9_pick").unwrap();
        let sc_cn = CString::new("wanxiang_pro").unwrap();
        let sc_ja = CString::new("jaroomaji").unwrap();

        // F02: Idle empty state accepts allowlisted starter ("我") -> chains single-char predictions,
        // while still rejecting arbitrary non-starter words!
        let w_arbitrary = CString::new("随机非法词").unwrap();
        let bad_idle = take_json(xingyu_candidate_action(
            h,
            act_pc.as_ptr(),
            sc_cn.as_ptr(),
            empty.as_ptr(),
            w_arbitrary.as_ptr(),
            1,
            empty.as_ptr(),
        ));
        assert_eq!(bad_idle["ok"], false, "F02 must reject non-starter word in idle state");
        let w_starter = CString::new("我").unwrap();
        let starter_ok = take_json(xingyu_candidate_action(
            h,
            act_pc.as_ptr(),
            sc_cn.as_ptr(),
            empty.as_ptr(),
            w_starter.as_ptr(),
            1,
            empty.as_ptr(),
        ));
        assert_eq!(starter_ok["ok"], true, "F02 must accept allowlisted starter '我': {starter_ok}");
        let starter_preds: Vec<String> = starter_ok["snapshot"]["next_word_predictions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect();
        assert!(
            starter_preds.len() >= 6 && starter_preds.iter().any(|p| p == "们") && starter_preds.iter().any(|p| p == "的"),
            "F02 starter commit '我' must immediately chain contextual predictions: {starter_preds:?}"
        );
        // Contextual editor sync (`三区11号楼二`) predicts building words (`单元`, `楼`, `号`, `层`, `会议室`)
        // AND URL/token sync clears predictions!
        let act_sync = CString::new("sync_context").unwrap();
        let ctx_addr = CString::new("三区11号楼二").unwrap();
        let sync_ok = take_json(xingyu_candidate_action(
            h,
            act_sync.as_ptr(),
            empty.as_ptr(),
            empty.as_ptr(),
            ctx_addr.as_ptr(),
            1,
            empty.as_ptr(),
        ));
        assert_eq!(sync_ok["ok"], true);
        let addr_preds: Vec<String> = sync_ok["snapshot"]["next_word_predictions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect();
        assert!(
            addr_preds.iter().any(|p| p == "单元")
                && addr_preds.iter().any(|p| p == "楼")
                && addr_preds.iter().any(|p| p == "会议室"),
            "sync_context('三区11号楼二') must predict address words (单元/楼/会议室): {addr_preds:?}"
        );
        let ctx_url = CString::new("https://a.cn/?token=secret123").unwrap();
        let sync_url = take_json(xingyu_candidate_action(
            h,
            act_sync.as_ptr(),
            empty.as_ptr(),
            empty.as_ptr(),
            ctx_url.as_ptr(),
            1,
            empty.as_ptr(),
        ));
        assert_eq!(
            sync_url["snapshot"]["next_word_predictions"].as_array().unwrap().len(),
            0,
            "sync_context must clear predictions on URL/token text"
        );
        // Continuous mobile candidate stream delivers ALL single chars (>20 items) without pagination
        // and supports selecting candidate at deep index > 9!
        let act_cont = CString::new("set_continuous_candidates").unwrap();
        let one_c = CString::new("1").unwrap();
        let _ = take_json(xingyu_candidate_action(
            h,
            act_cont.as_ptr(),
            empty.as_ptr(),
            one_c.as_ptr(),
            empty.as_ptr(),
            1,
            empty.as_ptr(),
        ));
        for b in b"baoerkechajin" {
            let _ = take_json(xingyu_process_key(h, *b as c_int, 0));
        }
        let cont_snap = take_json(xingyu_get_snapshot_json(h));
        let cont_cands: Vec<String> = cont_snap["snapshot"]["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["text"].as_str().map(|s| s.to_string()))
            .collect();
        assert!(
            cont_cands.len() >= 25,
            "continuous mobile mode must deliver ALL bao chars without pagination, got {} ({cont_cands:?})",
            cont_cands.len()
        );
        assert!(
            !cont_cands.iter().any(|c| c == "包而可查" || c == "包而可"),
            "must NOT dump synthetic Viterbi prefix gibberish: {cont_cands:?}"
        );
        // Select deep single-char candidate (e.g. `保` at index > 0) and confirm:
        // (a) D01: OOB index returns handled=false without bumping revision or wiping displayed_history;
        // (b) D01: partial selection returns handled=true, commit=null, selected_prefix="保", rev > prev_rev;
        // (c) Backspace restores full `baoerkechajin` for re-selection!
        let bao_idx = cont_cands.iter().position(|c| c == "保").expect("must contain 保");
        let rev_before = cont_snap["revision"].as_u64().unwrap();
        let oob_pick = take_json(xingyu_select_candidate_rev(h, 999, rev_before));
        assert_eq!(oob_pick["handled"], false, "D01: OOB candidate index must report handled=false");
        assert!(oob_pick["commit"].is_null());
        assert_eq!(oob_pick["revision"].as_u64().unwrap(), rev_before);
        let pick_bao = take_json(xingyu_select_candidate_rev(h, bao_idx as c_int, rev_before));
        assert_eq!(pick_bao["handled"], true, "D01: valid partial stage must report handled=true");
        assert!(pick_bao["revision"].as_u64().unwrap() > rev_before);
        assert!(pick_bao["commit"].is_null(), "partial pick must stage in preedit instead of premature commit");
        assert_eq!(pick_bao["snapshot"]["is_composing"], true);
        assert_eq!(pick_bao["snapshot"]["selected_prefix"], "保");
        assert!(
            pick_bao["snapshot"]["preedit"].as_str().unwrap_or("").starts_with("保"),
            "staged preedit must start with 保, got {:?}",
            pick_bao["snapshot"]["preedit"]
        );
        assert_eq!(pick_bao["snapshot"]["raw_input"], "erkechajin");
        let bs_undo = take_json(xingyu_process_key(h, 0xFF08, 0));
        assert_eq!(bs_undo["handled"], true);
        assert!(bs_undo["commit"].is_null());
        assert_eq!(bs_undo["snapshot"]["raw_input"], "baoerkechajin");
        let _ = xingyu_clear_composition(h);
        let zero_c = CString::new("0").unwrap();
        let _ = take_json(xingyu_candidate_action(
            h,
            act_cont.as_ptr(),
            empty.as_ptr(),
            zero_c.as_ptr(),
            empty.as_ptr(),
            1,
            empty.as_ptr(),
        ));
        // Clear predictions before proceeding to special-mode & composition tests
        let _ = take_json(xingyu_candidate_action(
            h,
            act_cp.as_ptr(),
            empty.as_ptr(),
            empty.as_ptr(),
            empty.as_ptr(),
            0,
            empty.as_ptr(),
        ));

        // F02: Name Mode (6) & Radical Mode (7) use special_mode even when builtin.is_composing() is false;
        // predict_commit MUST reject starter commits in both special modes!
        for mode_cmd in [6, 7] {
            let _ = take_json(xingyu_toggle_mode(h, mode_cmd));
            let bad_special = take_json(xingyu_candidate_action(
                h,
                act_pc.as_ptr(),
                sc_cn.as_ptr(),
                empty.as_ptr(),
                w_starter.as_ptr(),
                1,
                empty.as_ptr(),
            ));
            assert_eq!(
                bad_special["ok"], false,
                "F02 must reject predict_commit while special_mode {mode_cmd} is active"
            );
            let _ = take_json(xingyu_toggle_mode(h, mode_cmd));
        }

        // Compose "nihao" and verify FF02 rejects predict_commit while composing!
        for b in b"nihao" {
            let _ = take_json(xingyu_process_key(h, *b as c_int, 0));
        }
        let w_fake = CString::new("吗").unwrap();
        let bad_while_comp = take_json(xingyu_candidate_action(
            h,
            act_pc.as_ptr(),
            sc_cn.as_ptr(),
            empty.as_ptr(),
            w_fake.as_ptr(),
            1,
            empty.as_ptr(),
        ));
        assert_eq!(bad_while_comp["ok"], false, "FF02 must reject predict_commit while composing");

        // Commit "你好", verify wrong schema or arbitrary word rejected, valid prediction accepted
        let committed = take_json(xingyu_process_key(h, 0x20, 0));
        assert_eq!(committed["commit"], "你好");
        let bad_schema = take_json(xingyu_candidate_action(
            h,
            act_pc.as_ptr(),
            sc_ja.as_ptr(),
            empty.as_ptr(),
            w_fake.as_ptr(),
            1,
            empty.as_ptr(),
        ));
        assert_eq!(bad_schema["ok"], false, "FF02 must reject mismatched schema");
        let bad_word = CString::new("完全无关词").unwrap();
        let bad_pred = take_json(xingyu_candidate_action(
            h,
            act_pc.as_ptr(),
            sc_cn.as_ptr(),
            empty.as_ptr(),
            bad_word.as_ptr(),
            1,
            empty.as_ptr(),
        ));
        assert_eq!(bad_pred["ok"], false, "FF02 must reject word absent from predictions");
        let good_pred = take_json(xingyu_candidate_action(
            h,
            act_pc.as_ptr(),
            sc_cn.as_ptr(),
            empty.as_ptr(),
            w_fake.as_ptr(),
            1,
            empty.as_ptr(),
        ));
        assert_eq!(good_pred["ok"], true);

        // FF01: Compose after prediction, then clear_predictions must invalidate old revision!
        for b in b"haoshi" {
            let _ = take_json(xingyu_process_key(h, *b as c_int, 0));
        }
        let rev_before = xingyu_get_state_revision(h);
        let cleared = take_json(xingyu_candidate_action(
            h,
            act_cp.as_ptr(),
            empty.as_ptr(),
            empty.as_ptr(),
            empty.as_ptr(),
            1,
            empty.as_ptr(),
        ));
        assert_eq!(cleared["ok"], true);
        let stale_sel = take_json(xingyu_select_candidate_rev(h, 0, rev_before));
        assert_eq!(stale_sel["handled"], false, "FF01 must reject stale revision after clear_predictions");

        // BAR02/AND03: xingyu_update_settings_json changing show_floating_bar preserves live JA + full-shape!
        xingyu_clear_composition(h);
        let _ = take_json(xingyu_toggle_mode(h, 2)); // JA
        let _ = take_json(xingyu_toggle_mode(h, 5)); // full_shape
        let mut s = take_json(xingyu_get_settings_json(h));
        s["appearance"]["floating_bar"]["show_floating_bar"] = serde_json::json!(false);
        let s_c = CString::new(s.to_string()).unwrap();
        assert_eq!(xingyu_update_settings_json(h, s_c.as_ptr()), 1);
        let snap_after = take_json(xingyu_get_snapshot_json(h));
        assert_eq!(snap_after["snapshot"]["is_ja_mode"], true);
        assert_eq!(snap_after["snapshot"]["is_full_shape"], true);

        // T901: t9_pick clears stale AI overlay
        let _ = take_json(xingyu_toggle_mode(h, 2)); // back to CN
        s["input"]["mobile_layout"] = serde_json::json!("t9");
        let s_t9 = CString::new(s.to_string()).unwrap();
        assert_eq!(xingyu_update_settings_json(h, s_t9.as_ptr()), 1);
        for b in b"64426" {
            let _ = take_json(xingyu_process_key(h, *b as c_int, 0));
        }
        // Inject synthetic AI candidate into overlay
        if let Some(arc) = lookup_handle(h) {
            if let Ok(mut core) = arc.lock() {
                core.push_ai_result(xingyu_core::ai_client::AiResult {
                    text: "旧AI候选".into(),
                    candidates: vec!["旧AI候选".into()],
                    mode: "mixed".into(),
                    latency_ms: 10,
                });
            }
        }
        let ni_c = CString::new("ni").unwrap();
        let t9_res = take_json(xingyu_candidate_action(
            h,
            act_t9.as_ptr(),
            empty.as_ptr(),
            ni_c.as_ptr(),
            empty.as_ptr(),
            1,
            empty.as_ptr(),
        ));
        assert_eq!(t9_res["ok"], true);
        let cands = t9_res["snapshot"]["candidates"].as_array().unwrap();
        assert!(
            !cands.iter().any(|c| c["text"] == "旧AI候选"),
            "T901 must clear AI overlay on t9_pick"
        );

        // T907: Entering accent mode while T9 buffer exists must reject t9_pick
        let _ = take_json(xingyu_toggle_mode(h, 4)); // enter accent picker
        let hao_c = CString::new("hao").unwrap();
        let t9_in_ac = take_json(xingyu_candidate_action(
            h,
            act_t9.as_ptr(),
            empty.as_ptr(),
            hao_c.as_ptr(),
            empty.as_ptr(),
            1,
            empty.as_ptr(),
        ));
        assert_eq!(t9_in_ac["ok"], false, "T907 must reject t9_pick inside accent mode");
        let _ = take_json(xingyu_toggle_mode(h, 4)); // exit accent picker

        // AND05/KB06: Atomic predict_commit rejects stale expected_rev and accepts exact rev
        xingyu_clear_composition(h);
        s["input"]["mobile_layout"] = serde_json::json!("qwerty");
        let s_qw = CString::new(s.to_string()).unwrap();
        assert_eq!(xingyu_update_settings_json(h, s_qw.as_ptr()), 1);
        for b in b"nihao" {
            let _ = take_json(xingyu_process_key(h, *b as c_int, 0));
        }
        let comm = take_json(xingyu_process_key(h, 0x20, 0));
        let cur_rev = comm["revision"].as_u64().unwrap();
        let first_pred = comm["snapshot"]["next_word_predictions"][0].as_str().unwrap();
        let pred_c = CString::new(first_pred).unwrap();
        let stale_rev_c = CString::new(format!("rev:{}", cur_rev - 1)).unwrap();
        let bad_rev = take_json(xingyu_candidate_action(
            h, act_pc.as_ptr(), sc_cn.as_ptr(), stale_rev_c.as_ptr(), pred_c.as_ptr(), 1, empty.as_ptr(),
        ));
        assert_eq!(bad_rev["ok"], false, "predict_commit must reject stale expected_rev");
        let exact_rev_c = CString::new(format!("rev:{cur_rev}")).unwrap();
        let ok_rev = take_json(xingyu_candidate_action(
            h, act_pc.as_ptr(), sc_cn.as_ptr(), exact_rev_c.as_ptr(), pred_c.as_ptr(), 1, empty.as_ptr(),
        ));
        assert_eq!(ok_rev["ok"], true, "predict_commit must accept exact expected_rev");

        // MIG07: No legacy session returns ok=false with error="no_legacy_session"
        let act_mig = CString::new("migrate_legacy_detach").unwrap();
        let no_mig = take_json(xingyu_candidate_action(
            h, act_mig.as_ptr(), empty.as_ptr(), empty.as_ptr(), empty.as_ptr(), 1, empty.as_ptr(),
        ));
        assert_eq!(no_mig["ok"], false);
        assert_eq!(no_mig["error"], "no_legacy_session");

        // Custom local dict FFI round-trip: import -> list -> type -> remove -> evicted
        let src_dict_path = dir.join("白霜测试词库.dict.yaml");
        std::fs::write(
            &src_dict_path,
            "---\nname: test_frost\nversion: \"1.0\"\nsort: by_weight\n...\n星语玊嘂测试词\txing yu su jiao ce shi ci\t9000\n",
        )
        .unwrap();
        let disp_c = CString::new("白霜测试词库.dict.yaml").unwrap();
        let path_c = CString::new(src_dict_path.to_string_lossy().as_ref()).unwrap();
        // D06: Stage API must write into isolated `.stage_*.tmp` without touching live extra_dicts file!
        let stg_res = take_json(xingyu_stage_custom_dict_file(h, disp_c.as_ptr(), path_c.as_ptr()));
        assert_eq!(stg_res["ok"], true, "stage failed: {stg_res}");
        let stg_path = stg_res["staged_path"].as_str().unwrap();
        assert!(std::path::Path::new(stg_path).is_file(), "staged file missing: {stg_path}");
        assert!(stg_path.contains(".stage_"), "must use isolated stage path: {stg_path}");
        let _ = std::fs::remove_file(stg_path);

        let imp_res = take_json(xingyu_import_custom_dict(h, disp_c.as_ptr(), path_c.as_ptr()));
        assert_eq!(imp_res["ok"], true, "custom import failed: {imp_res}");
        let custom_id = imp_res["dict"]["id"].as_str().unwrap().to_string();
        assert!(custom_id.starts_with("custom_"));
        assert_eq!(imp_res["dict"]["name"], "白霜测试词库");
        assert_eq!(imp_res["dict"]["is_custom"], true);
        assert_eq!(imp_res["dict"]["loaded_entries"], 1);

        let listed = take_json(xingyu_list_extra_dicts_json(h));
        let listed_arr = listed.as_array().unwrap();
        assert!(
            listed_arr.iter().any(|d| d["id"] == custom_id && d["is_custom"] == true && d["enabled"] == true),
            "custom dict missing in list: {listed}"
        );

        xingyu_clear_composition(h);
        for b in b"xingyusujiaoceshici" {
            let _ = take_json(xingyu_process_key(h, *b as c_int, 0));
        }
        let snap = take_json(xingyu_get_snapshot_json(h));
        let cands_after = snap["snapshot"]["candidates"].as_array().unwrap();
        assert!(
            cands_after.iter().any(|c| c["text"] == "星语玊嘂测试词"),
            "imported custom word must appear in candidates: {snap}"
        );
        xingyu_clear_composition(h);

        let id_c = CString::new(custom_id.as_str()).unwrap();
        let rm_res = take_json(xingyu_remove_extra_dict(h, id_c.as_ptr()));
        assert_eq!(rm_res["ok"], true, "custom remove failed: {rm_res}");
        let listed_post = take_json(xingyu_list_extra_dicts_json(h));
        assert!(
            !listed_post.as_array().unwrap().iter().any(|d| d["id"] == custom_id),
            "removed custom dict still listed"
        );
        for b in b"xingyusujiaoceshici" {
            let _ = take_json(xingyu_process_key(h, *b as c_int, 0));
        }
        let snap_post = take_json(xingyu_get_snapshot_json(h));
        let cands_post = snap_post["snapshot"]["candidates"].as_array().unwrap();
        assert!(
            !cands_post.iter().any(|c| c["text"] == "星语玊嘂测试词"),
            "removed custom word must be evicted from candidates: {snap_post}"
        );
        xingyu_clear_composition(h);

        // Personal Backup FFI round-trip
        let plat_c = CString::new("windows").unwrap();
        let exp_ptr = xingyu_export_personal_backup_json(h, plat_c.as_ptr());
        assert!(!exp_ptr.is_null());
        let exp_str = unsafe { CStr::from_ptr(exp_ptr) }.to_str().unwrap().to_string();
        xingyu_free_string(exp_ptr);
        let exp_val: serde_json::Value = serde_json::from_str(&exp_str).unwrap();
        assert_eq!(exp_val["backup_version"], 1);
        let exp_c = CString::new(exp_str).unwrap();
        let imp_b = take_json(xingyu_import_personal_backup_json(h, exp_c.as_ptr(), 1));
        assert_eq!(imp_b["ok"], true, "backup import FFI failed: {imp_b}");

        // Pillar 1 + Pillar 3 FFI check: next_key_weights & mixed_en_cn (`anzhuangCodexbanben`, `A-Avjxm`)
        xingyu_clear_composition(h);
        s["input"]["input_mode"] = serde_json::json!("quanpin");
        let s_qp = CString::new(s.to_string()).unwrap();
        assert_eq!(xingyu_update_settings_json(h, s_qp.as_ptr()), 1);
        let _ = take_json(xingyu_process_key(h, b'j' as c_int, 0));
        let mut w26 = [0.0f32; 26];
        assert_eq!(xingyu_get_next_key_weights(h, w26.as_mut_ptr()), 1);
        // After 'j' in Quanpin, 'i' and 'u' must strongly outweigh invalid neighbors 'o' and 'k'
        assert!(w26[(b'i' - b'a') as usize] > w26[(b'o' - b'a') as usize] * 2.0, "w26={w26:?}");
        assert!(w26[(b'u' - b'a') as usize] > w26[(b'k' - b'a') as usize] * 2.0, "w26={w26:?}");
        xingyu_clear_composition(h);
        for b in b"anzhuangCodexbanben" {
            let mask = if b.is_ascii_uppercase() { 1 } else { 0 };
            let _ = take_json(xingyu_process_key(h, *b as c_int, mask));
        }
        let mixed_snap = take_json(xingyu_get_snapshot_json(h));
        let top_mixed = mixed_snap["snapshot"]["candidates"][0]["text"].as_str().unwrap_or("");
        assert_eq!(top_mixed, "安装Codex版本", "mixed_en_cn unknown cap split failed: {mixed_snap}");
        xingyu_clear_composition(h);

        // Pillar 2 FFI round-trip: E2EE Folder Sync (Argon2id + AES-256-GCM)
        let sync_dir = dir.join("e2ee_vault");
        s["sync"]["e2ee_mode"] = serde_json::json!("folder");
        s["sync"]["e2ee_folder_path"] = serde_json::json!(sync_dir.to_string_lossy().to_string());
        s["sync"]["e2ee_passphrase"] = serde_json::json!("xingyu-ffi-e2ee-test-2026");
        let s_e2ee = CString::new(s.to_string()).unwrap();
        assert_eq!(xingyu_update_settings_json(h, s_e2ee.as_ptr()), 1);
        let e2ee_rep = take_json(xingyu_e2ee_sync_now(h, plat_c.as_ptr()));
        assert_eq!(e2ee_rep["ok"], true, "E2EE folder sync FFI failed: {e2ee_rep}");
        assert!(sync_dir.join("xingyu_e2ee_sync.xye2").is_file());

        // R17-23 & R17-24: FFI userdb reconciler & sanitizers MUST fail closed (`NULL`) on invalid UTF-8
        // (0xFF) AND on non-null empty string `""` (truncated 0-byte file), while accepting `NULL` as missing!
        let bad_utf8: [u8; 2] = [0xFF, 0x00];
        let empty_c = CString::new("").unwrap();
        let valid_f = CString::new("{\"星语\":3}").unwrap();
        assert!(
            xingyu_reconcile_userdb_triplets_json(
                bad_utf8.as_ptr() as *const c_char,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                0
            )
            .is_null(),
            "R17-23: invalid UTF-8 0xFF must return NULL"
        );
        assert!(
            xingyu_reconcile_userdb_triplets_json(
                valid_f.as_ptr(),
                ptr::null(),
                empty_c.as_ptr(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                0
            )
            .is_null(),
            "R17-24: non-null empty string (0-byte truncated evolution file) must return NULL"
        );
        assert!(xingyu_sanitize_evolution_json(bad_utf8.as_ptr() as *const c_char).is_null());
        assert!(xingyu_sanitize_evolution_json(empty_c.as_ptr()).is_null());
        assert!(xingyu_sanitize_user_freq_json(bad_utf8.as_ptr() as *const c_char).is_null());
        assert!(xingyu_sanitize_user_freq_json(empty_c.as_ptr()).is_null());
        assert!(xingyu_sanitize_user_bigrams_json(bad_utf8.as_ptr() as *const c_char).is_null());
        assert!(xingyu_sanitize_user_bigrams_json(empty_c.as_ptr()).is_null());
        // R18-25: Serde array root `[]` and `[1]` MUST fail closed (`NULL`) across reconciler & sanitizer!
        let arr_empty = CString::new("[]").unwrap();
        let arr_one = CString::new("[1]").unwrap();
        assert!(xingyu_sanitize_evolution_json(arr_empty.as_ptr()).is_null(), "R18-25: [] must fail");
        assert!(xingyu_sanitize_evolution_json(arr_one.as_ptr()).is_null(), "R18-25: [1] must fail");
        assert!(
            xingyu_reconcile_userdb_triplets_json(
                valid_f.as_ptr(),
                ptr::null(),
                arr_empty.as_ptr(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                0
            )
            .is_null(),
            "R18-25: array evolution root must fail reconcile"
        );
        // R18-22: Multi-party 3-way FFI reconciler (`Host` 99@500 + `Extension` 1@2001 + `iCloud` clear@2000 -> 1!)
        let sides3 = CString::new(
            serde_json::json!([
                {
                    "freq_json": "{\"三方词\":99}",
                    "bigrams_json": null,
                    "evolution_json": "{\"version\":1,\"cleared_at_ms\":0,\"word_updated_ms\":{\"三方词\":500}}"
                },
                {
                    "freq_json": "{\"三方词\":1}",
                    "bigrams_json": null,
                    "evolution_json": "{\"version\":1,\"cleared_at_ms\":0,\"word_updated_ms\":{\"三方词\":2001}}"
                },
                {
                    "freq_json": "{}",
                    "bigrams_json": null,
                    "evolution_json": "{\"version\":1,\"cleared_at_ms\":2000}"
                }
            ])
            .to_string(),
        )
        .unwrap();
        let many_rec = take_json(xingyu_reconcile_userdb_triplets_many_json(sides3.as_ptr(), -1));
        let many_f: serde_json::Value =
            serde_json::from_str(many_rec["freq_json"].as_str().unwrap()).unwrap();
        assert_eq!(
            many_f["三方词"], 1,
            "R18-22: 3-way single-pass FFI must filter Host 99@500 under iCloud clear=2000 while keeping Ext 1@2001"
        );
        // R19-18 + R19-23: Reject duplicate keys across evolution/freq/many-sides AND reject `manual_restore_from_idx < -1`!
        let dup_evo = CString::new("{\"cleared_at_ms\":2000,\"cleared_at_ms\":0}").unwrap();
        let dup_freq = CString::new("{\"星语\":99,\"星语\":1}").unwrap();
        assert!(xingyu_sanitize_evolution_json(dup_evo.as_ptr()).is_null(), "R19-18: duplicate cleared_at_ms must return NULL");
        assert!(xingyu_sanitize_user_freq_json(dup_freq.as_ptr()).is_null(), "R19-18: duplicate freq key must return NULL");
        assert!(
            xingyu_reconcile_userdb_triplets_json(
                valid_f.as_ptr(),
                ptr::null(),
                dup_evo.as_ptr(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                0
            )
            .is_null(),
            "R19-18: duplicate cleared_at_ms must fail reconcile"
        );
        assert!(
            xingyu_reconcile_userdb_triplets_many_json(sides3.as_ptr(), -2).is_null(),
            "R19-23: manual_restore_from_idx == -2 must return NULL"
        );
        assert!(
            xingyu_reconcile_userdb_triplets_many_json(sides3.as_ptr(), i32::MIN).is_null(),
            "R19-23: manual_restore_from_idx == i32::MIN must return NULL"
        );
        // R20-11 + R20-15: `xingyu_validate_settings_json` & `xingyu_validate_json_object_no_dup_keys` reject `[]` & duplicate keys!
        assert_eq!(xingyu_validate_settings_json(arr_empty.as_ptr()), 0, "R20-11: settings validator must reject []");
        assert_eq!(xingyu_validate_settings_json(dup_evo.as_ptr()), 0, "R20-11: settings validator must reject duplicate keys");
        assert_eq!(xingyu_update_settings_json(h, arr_empty.as_ptr()), 0, "R20-11: settings update must reject []");
        assert_eq!(xingyu_validate_json_object_no_dup_keys(dup_evo.as_ptr()), 0, "R20-15: dup cleared_at_ms must return 0");
        assert_eq!(xingyu_validate_json_object_no_dup_keys(arr_empty.as_ptr()), 0, "R20-15: array root must return 0");
        assert_eq!(xingyu_validate_json_object_no_dup_keys(valid_f.as_ptr()), 1, "R20-15: clean object must return 1");

        let ok_rec = take_json(xingyu_reconcile_userdb_triplets_json(
            valid_f.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            0,
        ));
        assert!(
            ok_rec["freq_json"].as_str().is_some_and(|s| s.contains("星语")),
            "R17-24: NULL missing files must still reconcile cleanly: {ok_rec}"
        );

        // R21-06 + R21-10 + R21-12 + R21-13 + R22-13 + R22-14 + R22-20: Strict settings parse/update!
        {
            let bad_inp = CString::new(r#"{"input":[]}"#).unwrap();
            let bad_cp = CString::new(r#"{"dict":{"custom_phrases":[[]]}}"#).unwrap();
            let bad_ps = CString::new(r#"{"input":{"page_size":0}}"#).unwrap();
            let bad_ov = CString::new(r#"{"appearance":{"custom_skins":[{"id":"x","overrides":[]}]}}"#).unwrap();
            let bad_inf = CString::new(r#"{"appearance":{"font_size":1e50}}"#).unwrap();
            let bad_dav_cred = CString::new(r#"{"sync":{"e2ee_mode":"webdav","e2ee_webdav_url":"https://dav.example.com/","e2ee_webdav_username":"","e2ee_webdav_password":"secret"}}"#).unwrap();
            assert_eq!(xingyu_validate_settings_json(bad_inp.as_ptr()), 0, "R21-12: reject input:[]");
            assert_eq!(xingyu_update_settings_json(h, bad_inp.as_ptr()), 0, "R21-12: update reject input:[]");
            assert_eq!(xingyu_validate_settings_json(bad_cp.as_ptr()), 0, "R21-12: reject custom_phrases:[[]]");
            assert_eq!(xingyu_update_settings_json(h, bad_cp.as_ptr()), 0, "R21-12: update reject custom_phrases:[[]]");
            assert_eq!(xingyu_validate_settings_json(bad_ps.as_ptr()), 0, "R21-13: reject page_size:0");
            assert_eq!(xingyu_update_settings_json(h, bad_ps.as_ptr()), 0, "R21-13: update reject page_size:0");
            assert_eq!(xingyu_validate_settings_json(bad_ov.as_ptr()), 0, "R22-13: reject custom_skins[].overrides:[]");
            assert_eq!(xingyu_update_settings_json(h, bad_ov.as_ptr()), 0, "R22-13: update reject custom_skins[].overrides:[]");
            assert_eq!(xingyu_validate_settings_json(bad_inf.as_ptr()), 0, "R22-14: reject font_size:1e50");
            assert_eq!(xingyu_update_settings_json(h, bad_inf.as_ptr()), 0, "R22-14: update reject font_size:1e50");
            assert_eq!(xingyu_update_settings_json(h, bad_dav_cred.as_ptr()), 0, "R22-20: reject password with empty username");
            let bad_blank_abbr = CString::new(r#"{"dict":{"custom_phrases":[{"text":"keep"}]}}"#).unwrap();
            assert_eq!(xingyu_validate_settings_json(bad_blank_abbr.as_ptr()), 0, "R23-14: validate must reject missing abbr");
            assert_eq!(xingyu_update_settings_json(h, bad_blank_abbr.as_ptr()), 0, "R23-14: update must reject missing abbr");

            let d_r21 = dir.join("r21_empty_consent");
            std::fs::create_dir_all(&d_r21).unwrap();
            std::fs::write(d_r21.join("settings.json"), b"{}").unwrap();
            let d_r21_c = CString::new(d_r21.to_string_lossy().as_ref()).unwrap();
            let h_r21 = xingyu_open(d_r21_c.as_ptr());
            assert!(!h_r21.is_null());
            let s_got = take_json(xingyu_get_settings_json(h_r21));
            assert_eq!(s_got["sync"]["sync_settings"], false, "R21-06: {{}} startup must keep sync_settings=false");
            assert_eq!(s_got["sync"]["sync_prefs"], false, "R21-06: {{}} startup must keep sync_prefs=false");
            assert_eq!(s_got["sync"]["sync_userdb"], false, "R21-06: {{}} startup must keep sync_userdb=false");

            // R21-10: Update from MAX_VALID_EPOCH_MS must fail instead of persisting 9007199254740992!
            let max_json = CString::new(
                serde_json::json!({
                    "updated_at_ms": xingyu_core::evolution::MAX_VALID_EPOCH_MS,
                    "input": { "page_size": 5 }
                })
                .to_string(),
            )
            .unwrap();
            assert_eq!(xingyu_update_settings_json(h_r21, max_json.as_ptr()), 1);
            let mut on_disk = std::fs::read_to_string(d_r21.join("settings.json")).unwrap();
            on_disk = on_disk.replace(
                &serde_json::from_str::<serde_json::Value>(&on_disk).unwrap()["updated_at_ms"].to_string(),
                &xingyu_core::evolution::MAX_VALID_EPOCH_MS.to_string(),
            );
            std::fs::write(d_r21.join("settings.json"), &on_disk).unwrap();
            let next_json = CString::new(r#"{"input":{"page_size":6}}"#).unwrap();
            assert_eq!(
                xingyu_update_settings_json(h_r21, next_json.as_ptr()),
                0,
                "R21-10: FFI update from MAX_VALID_EPOCH_MS must fail closed!"
            );
            xingyu_close(h_r21);
        }

        // R21-05: Calling `xingyu_e2ee_sync_abort(token)` during blocking WebDAV GET prevents PUT!
        {
            use std::io::{Read as _, Write as _};
            use std::net::TcpListener;
            use std::sync::{
                atomic::{AtomicUsize, Ordering},
                Arc, Barrier,
            };

            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let get_entered = Arc::new(Barrier::new(2));
            let allow_get_reply = Arc::new(Barrier::new(2));
            let put_count = Arc::new(AtomicUsize::new(0));
            let g_in = Arc::clone(&get_entered);
            let g_out = Arc::clone(&allow_get_reply);
            let pc = Arc::clone(&put_count);
            let done_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let df = Arc::clone(&done_flag);
            let srv = std::thread::spawn(move || {
                listener.set_nonblocking(true).unwrap();
                while !df.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                            let mut buf = [0u8; 4096];
                            let n = stream.read(&mut buf).unwrap_or(0);
                            let req = String::from_utf8_lossy(&buf[..n]);
                            if req.starts_with("GET ") {
                                g_in.wait();
                                g_out.wait();
                                let _ = stream.write_all(
                                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                                );
                            } else if req.starts_with("PUT ") {
                                pc.fetch_add(1, Ordering::SeqCst);
                                let _ = stream.write_all(
                                    b"HTTP/1.1 201 Created\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                                );
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(std::time::Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });

            let d_dav = dir.join("r21_05_dav");
            std::fs::create_dir_all(&d_dav).unwrap();
            let d_dav_c = CString::new(d_dav.to_string_lossy().as_ref()).unwrap();
            let h_dav = xingyu_open(d_dav_c.as_ptr());
            assert!(!h_dav.is_null());
            let dav_cfg = CString::new(
                serde_json::json!({
                    "sync": {
                        "e2ee_mode": "webdav",
                        "e2ee_webdav_url": format!("http://127.0.0.1:{port}/dav/"),
                        "e2ee_passphrase": "pass1234",
                        "e2ee_sync_userdb": true
                    }
                })
                .to_string(),
            )
            .unwrap();
            assert_eq!(xingyu_update_settings_json(h_dav, dav_cfg.as_ptr()), 1);
            let plat_c = CString::new("windows").unwrap();
            let prep = take_json(xingyu_e2ee_sync_prepare(h_dav, plat_c.as_ptr()));
            assert_eq!(prep["ok"], true, "R21-05 prepare failed: {prep}");
            let tok = prep["token"].as_u64().unwrap();
            let exec_thr = std::thread::spawn(move || take_json(xingyu_e2ee_sync_execute(tok)));
            get_entered.wait();
            xingyu_e2ee_sync_abort(tok);
            allow_get_reply.wait();
            let exec_res = exec_thr.join().unwrap();
            done_flag.store(true, Ordering::Release);
            let _ = srv.join();
            assert_eq!(exec_res["ok"], false, "R21-05: aborted execute must return ok=false");
            assert_eq!(
                put_count.load(Ordering::SeqCst),
                0,
                "R21-05: abort during blocking WebDAV GET MUST block subsequent PUT!"
            );
            xingyu_close(h_dav);
        }

        // R25-02 FFI: Stale FFI handle calling `xingyu_update_settings_json` with only page_size changed
        // MUST NOT resurrect E2EE mode/passphrase disabled by another handle!
        {
            let d_r25 = dir.join("r25_02_ffi");
            std::fs::create_dir_all(&d_r25).unwrap();
            let d_c = CString::new(d_r25.to_string_lossy().as_ref()).unwrap();
            let h1 = xingyu_open(d_c.as_ptr());
            assert!(!h1.is_null());
            let enable_cfg = CString::new(
                serde_json::json!({
                    "sync": {
                        "e2ee_mode": "folder",
                        "e2ee_folder_path": dir.join("r25_02_v").to_string_lossy(),
                        "e2ee_passphrase": "ffi-secret-pass"
                    },
                    "ai": {
                        "enabled": true,
                        "api_token": "sk-ffi-secret"
                    }
                })
                .to_string(),
            )
            .unwrap();
            assert_eq!(xingyu_update_settings_json(h1, enable_cfg.as_ptr()), 1);

            let h2 = xingyu_open(d_c.as_ptr());
            assert!(!h2.is_null());
            let stale_json = take_json(xingyu_get_settings_json(h2));

            // h1 disables E2EE & AI and clears secrets (reading from its own handle h1)
            let mut off_val = take_json(xingyu_get_settings_json(h1));
            off_val["sync"]["e2ee_mode"] = serde_json::json!("off");
            off_val["sync"]["e2ee_passphrase"] = serde_json::json!("");
            off_val["ai"]["enabled"] = serde_json::json!(false);
            off_val["ai"]["api_token"] = serde_json::json!("");
            let off_c = CString::new(off_val.to_string()).unwrap();
            assert_eq!(xingyu_update_settings_json(h1, off_c.as_ptr()), 1);

            // Stale h2 updates ONLY input.page_size from its stale snapshot (1st AND 2nd repeated submit!)
            let mut stale_edit = stale_json.clone();
            stale_edit["input"]["page_size"] = serde_json::json!(7);
            let stale_c = CString::new(stale_edit.to_string()).unwrap();
            assert_eq!(xingyu_update_settings_json(h2, stale_c.as_ptr()), 1);

            // R26-08: A SECOND repeated submit of stale snapshot from h2 WITHOUT calling
            // `xingyu_get_settings_json` MUST STILL keep E2EE & AI disabled!
            stale_edit["input"]["page_size"] = serde_json::json!(8);
            let stale_c2 = CString::new(stale_edit.to_string()).unwrap();
            assert_eq!(xingyu_update_settings_json(h2, stale_c2.as_ptr()), 1);

            let h3 = xingyu_open(d_c.as_ptr());
            let live = take_json(xingyu_get_settings_json(h3));
            assert_eq!(live["input"]["page_size"], 8);
            assert_eq!(live["sync"]["e2ee_mode"], "off", "R26-08 FFI: repeated stale update must NOT resurrect E2EE!");
            assert_eq!(live["sync"]["e2ee_passphrase"], "", "R26-08 FFI: repeated stale update must NOT resurrect passphrase!");
            assert_eq!(live["ai"]["enabled"], false, "R26-08 FFI: repeated stale update must NOT resurrect AI!");
            assert_eq!(live["ai"]["api_token"], "", "R26-08 FFI: repeated stale update must NOT resurrect AI token!");

            // Once h2 reads back fresh settings via `xingyu_get_settings_json`, deliberate edit succeeds!
            let mut fresh_h2 = take_json(xingyu_get_settings_json(h2));
            assert_eq!(fresh_h2["sync"]["e2ee_mode"], "off");
            fresh_h2["ai"]["enabled"] = serde_json::json!(true);
            fresh_h2["ai"]["api_token"] = serde_json::json!("sk-new-explicit");
            let fresh_c = CString::new(fresh_h2.to_string()).unwrap();
            assert_eq!(xingyu_update_settings_json(h2, fresh_c.as_ptr()), 1);
            let h4 = xingyu_open(d_c.as_ptr());
            let live2 = take_json(xingyu_get_settings_json(h4));
            assert_eq!(live2["ai"]["enabled"], true);
            assert_eq!(live2["ai"]["api_token"], "sk-new-explicit");

            // R27-04: A & B both open & read `page_size=8`; A changes `page_size=5`; B edits ONLY AI
            // from its stale snapshot -> `page_size` MUST stay `5`!
            let ha = xingyu_open(d_c.as_ptr());
            let hb = xingyu_open(d_c.as_ptr());
            let stale_b = take_json(xingyu_get_settings_json(hb));
            let mut a_edit = take_json(xingyu_get_settings_json(ha));
            assert_eq!(a_edit["input"]["page_size"], 8);
            a_edit["input"]["page_size"] = serde_json::json!(5);
            let a_c = CString::new(a_edit.to_string()).unwrap();
            assert_eq!(xingyu_update_settings_json(ha, a_c.as_ptr()), 1);

            let mut b_edit = stale_b;
            b_edit["ai"]["api_token"] = serde_json::json!("sk-b-only");
            let b_c = CString::new(b_edit.to_string()).unwrap();
            assert_eq!(xingyu_update_settings_json(hb, b_c.as_ptr()), 1);
            let h5 = xingyu_open(d_c.as_ptr());
            let live3 = take_json(xingyu_get_settings_json(h5));
            assert_eq!(live3["input"]["page_size"], 5, "R27-04: editing only AI from stale snapshot must NOT overwrite page_size=5!");
            assert_eq!(live3["ai"]["api_token"], "sk-b-only");
            xingyu_close(hb);
            xingyu_close(ha);

            // R27-01: Switching WebDAV URL A -> B while retaining old creds strips creds on 1st submit
            // AND rejects replaying identical stale JSON on 2nd submit (never re-binding old password to B)!
            let mut wd_a = take_json(xingyu_get_settings_json(h5));
            wd_a["sync"]["e2ee_mode"] = serde_json::json!("webdav");
            wd_a["sync"]["e2ee_webdav_url"] = serde_json::json!("https://a.example.com/dav/");
            wd_a["sync"]["e2ee_webdav_username"] = serde_json::json!("alice");
            wd_a["sync"]["e2ee_webdav_password"] = serde_json::json!("secret-a");
            let wd_a_c = CString::new(wd_a.to_string()).unwrap();
            assert_eq!(xingyu_update_settings_json(h5, wd_a_c.as_ptr()), 1);
            let mut wd_b = take_json(xingyu_get_settings_json(h5));
            wd_b["sync"]["e2ee_webdav_url"] = serde_json::json!("https://b.example.com/dav/");
            let wd_b_c = CString::new(wd_b.to_string()).unwrap();
            assert_eq!(xingyu_update_settings_json(h5, wd_b_c.as_ptr()), 1);
            // 2nd identical stale submit MUST fail closed (conflict), never re-binding secret-a to B!
            assert_eq!(xingyu_update_settings_json(h5, wd_b_c.as_ptr()), 0, "R27-01: replaying cross-origin stale creds must fail closed");
            let h6 = xingyu_open(d_c.as_ptr());
            let live_wd = take_json(xingyu_get_settings_json(h6));
            assert_eq!(live_wd["sync"]["e2ee_webdav_password"], "", "R27-01: old password must never bind to site B");

            xingyu_close(h6);
            xingyu_close(h5);
            xingyu_close(h4);
            xingyu_close(h3);
            xingyu_close(h2);
            xingyu_close(h1);
        }

        // R26-29: Pure-UTF-8 iCloud userfreq decode/encode preserves NFC `é` vs NFD `e\u{0301}` distinctly!
        {
            let nfc = "\u{00e9}";
            let nfd = "e\u{0301}";
            let raw_blob = format!(
                r#"{{"version":2,"cleared_at_ms":100,"updated_at_ms":200,"freq":{{"{nfc}":3,"{nfd}":4}},"forgotten_words":{{"{nfc}":20000,"{nfd}":20001}},"forgotten_at_ms":{{"{nfc}":1728000000100,"{nfd}":1728000000200}},"word_updated_ms":{{"{nfc}":1728000000300,"{nfd}":1728000000400}}}}"#
            );
            let raw_c = CString::new(raw_blob).unwrap();
            let decoded = take_json(xingyu_icloud_decode_userfreq_blob_json(raw_c.as_ptr()));
            let freq_str = decoded["freq_json"].as_str().unwrap();
            let evo_str = decoded["evo_json"].as_str().unwrap();
            let freq_map: std::collections::BTreeMap<String, u32> =
                serde_json::from_str(freq_str).unwrap();
            let evo: xingyu_core::evolution::UserEvolutionData =
                serde_json::from_str(evo_str).unwrap();
            assert_eq!(freq_map.get(nfc), Some(&3));
            assert_eq!(freq_map.get(nfd), Some(&4));
            assert_eq!(evo.forgotten_words.get(nfc), Some(&20_000));
            assert_eq!(evo.forgotten_words.get(nfd), Some(&20_001));

            let f_c = CString::new(freq_str).unwrap();
            let e_c = CString::new(evo_str).unwrap();
            let reencoded = take_json(xingyu_icloud_encode_userfreq_envelope_json(
                f_c.as_ptr(),
                e_c.as_ptr(),
                200,
                2500,
                220 * 1024,
            ));
            let fg_obj = reencoded["forgotten_words"].as_object().unwrap();
            assert_eq!(fg_obj.get(nfc).and_then(|v| v.as_u64()), Some(20_000));
            assert_eq!(fg_obj.get(nfd).and_then(|v| v.as_u64()), Some(20_001));

            // R26-27 parity: reject out-of-range epoch day in iCloud decoder!
            let bad_day = CString::new(r#"{"version":2,"freq":{},"forgotten_words":{"甲":4294967295}}"#).unwrap();
            assert!(xingyu_icloud_decode_userfreq_blob_json(bad_day.as_ptr()).is_null());
        }

        // R26-30: `xingyu_canonical_syncable_settings_json` matches Rust struct-field tie-break order (`input` before `appearance`)!
        {
            let a_c = CString::new(
                r#"{"updated_at_ms":1000,"input":{"page_size":9},"appearance":{"font_size":12}}"#,
            )
            .unwrap();
            let b_c = CString::new(
                r#"{"updated_at_ms":1000,"input":{"page_size":5},"appearance":{"font_size":16}}"#,
            )
            .unwrap();
            let pa = xingyu_canonical_syncable_settings_json(a_c.as_ptr());
            let pb = xingyu_canonical_syncable_settings_json(b_c.as_ptr());
            assert!(!pa.is_null() && !pb.is_null());
            let sa = unsafe { CStr::from_ptr(pa) }.to_str().unwrap().to_string();
            let sb = unsafe { CStr::from_ptr(pb) }.to_str().unwrap().to_string();
            xingyu_free_string(pa);
            xingyu_free_string(pb);
            assert!(
                sa.as_bytes() > sb.as_bytes(),
                "R26-30: canonical settings byte order must rank input.page_size=9 > 5 before appearance.font_size!"
            );
        }

        // R28-01, R28-02, R28-04, R28-21: Per-key phrase baseline, advanced section 3-way merge,
        // and explicit pref timestamp exhaustion propagation through FFI!
        {
            let dir28 = std::env::temp_dir().join(format!(
                "xingyu_r28_ffi_{}_{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let _ = std::fs::remove_dir_all(&dir28);
            std::fs::create_dir_all(&dir28).unwrap();
            let d28_c = CString::new(dir28.to_string_lossy().as_ref()).unwrap();

            // Seed phrase P(rank=1) and advanced.clipboard_quick_paste=true
            let h_seed = xingyu_open(d28_c.as_ptr());
            let mut s0 = take_json(xingyu_get_settings_json(h_seed));
            s0["dict"]["custom_phrases"] = serde_json::json!([
                {"abbr": "pp", "text": "短语甲", "rank": 1, "enabled": true, "updated_at_ms": 0}
            ]);
            s0["advanced"]["clipboard_quick_paste"] = serde_json::json!(true);
            let s0_c = CString::new(s0.to_string()).unwrap();
            assert_eq!(xingyu_update_settings_json(h_seed, s0_c.as_ptr()), 1);
            xingyu_close(h_seed);

            // R28-01 & R28-04: A & B both read P(rank=1) & clipboard_quick_paste=true;
            // A updates P.rank=2 & clipboard_quick_paste=false; B submits stale snapshot TWICE editing ONLY AI!
            let ha = xingyu_open(d28_c.as_ptr());
            let hb = xingyu_open(d28_c.as_ptr());
            let mut a_s = take_json(xingyu_get_settings_json(ha));
            let b_stale = take_json(xingyu_get_settings_json(hb));
            a_s["dict"]["custom_phrases"][0]["rank"] = serde_json::json!(2);
            a_s["advanced"]["clipboard_quick_paste"] = serde_json::json!(false);
            let a_c = CString::new(a_s.to_string()).unwrap();
            assert_eq!(xingyu_update_settings_json(ha, a_c.as_ptr()), 1);

            let mut b1 = b_stale.clone();
            b1["ai"]["model_label"] = serde_json::json!("m1");
            let b1_c = CString::new(b1.to_string()).unwrap();
            assert_eq!(xingyu_update_settings_json(hb, b1_c.as_ptr()), 1);

            let mut b2 = b_stale;
            b2["ai"]["model_label"] = serde_json::json!("m2");
            let b2_c = CString::new(b2.to_string()).unwrap();
            assert_eq!(xingyu_update_settings_json(hb, b2_c.as_ptr()), 1);

            let hc = xingyu_open(d28_c.as_ptr());
            let live = take_json(xingyu_get_settings_json(hc));
            assert_eq!(
                live["dict"]["custom_phrases"][0]["rank"], 2,
                "R28-01: two stale AI submits must NOT roll back concurrent P.rank=2 to 1!"
            );
            assert_eq!(
                live["advanced"]["clipboard_quick_paste"], false,
                "R28-04: stale AI submits must NOT re-enable concurrent clipboard_quick_paste=false!"
            );
            xingyu_close(hc);
            xingyu_close(hb);
            xingyu_close(ha);

            // R28-02: A & B start empty; A adds P; B adds Q; then B deletes Q -> disk MUST keep ONLY P!
            let dir_p = std::env::temp_dir().join(format!(
                "xingyu_r28_02_ffi_{}_{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let _ = std::fs::remove_dir_all(&dir_p);
            std::fs::create_dir_all(&dir_p).unwrap();
            let dp_c = CString::new(dir_p.to_string_lossy().as_ref()).unwrap();
            let h_init = xingyu_open(dp_c.as_ptr());
            let mut empty_s = take_json(xingyu_get_settings_json(h_init));
            empty_s["dict"]["custom_phrases"] = serde_json::json!([]);
            let empty_c = CString::new(empty_s.to_string()).unwrap();
            assert_eq!(xingyu_update_settings_json(h_init, empty_c.as_ptr()), 1);
            xingyu_close(h_init);

            let ha2 = xingyu_open(dp_c.as_ptr());
            let hb2 = xingyu_open(dp_c.as_ptr());
            let mut a2 = take_json(xingyu_get_settings_json(ha2));
            let mut b_add = take_json(xingyu_get_settings_json(hb2));
            a2["dict"]["custom_phrases"] = serde_json::json!([
                {"abbr": "pa", "text": "短语P", "rank": 1, "enabled": true, "updated_at_ms": 0}
            ]);
            assert_eq!(
                xingyu_update_settings_json(ha2, CString::new(a2.to_string()).unwrap().as_ptr()),
                1
            );
            b_add["dict"]["custom_phrases"] = serde_json::json!([
                {"abbr": "qb", "text": "短语Q", "rank": 1, "enabled": true, "updated_at_ms": 0}
            ]);
            assert_eq!(
                xingyu_update_settings_json(hb2, CString::new(b_add.to_string()).unwrap().as_ptr()),
                1
            );
            let mut b_del = b_add;
            b_del["dict"]["custom_phrases"] = serde_json::json!([]);
            assert_eq!(
                xingyu_update_settings_json(hb2, CString::new(b_del.to_string()).unwrap().as_ptr()),
                1
            );
            let hc2 = xingyu_open(dp_c.as_ptr());
            let live_p = take_json(xingyu_get_settings_json(hc2));
            let arr = live_p["dict"]["custom_phrases"].as_array().unwrap();
            assert_eq!(arr.len(), 1, "R28-02: deleting Q must leave ONLY concurrent P: {arr:?}");
            assert_eq!(arr[0]["abbr"], "pa");
            xingyu_close(hc2);
            xingyu_close(hb2);
            xingyu_close(ha2);
            let _ = std::fs::remove_dir_all(&dir_p);

            // R28-21: Pref timestamp exhaustion at MAX_VALID_EPOCH_MS returns ok=false without bumping rev!
            let mut pref_store = xingyu_core::prefs::CandidatePrefStore::default();
            pref_store.merge_remote(&[xingyu_core::prefs::PrefRecord {
                schema_id: "wanxiang_pro".into(),
                code: "ceshi".into(),
                word: "极限".into(),
                op: xingyu_core::prefs::PrefOp::Pin(1),
                updated_at_ms: xingyu_core::evolution::MAX_VALID_EPOCH_MS,
                device_id: "dev".into(),
            }]);
            pref_store
                .save_atomic(&dir28.join("candidate_prefs.json"))
                .unwrap();
            let hp = xingyu_open(d28_c.as_ptr());
            let rev_before = xingyu_get_state_revision(hp);
            let act_c = CString::new("clear_word").unwrap();
            let sc_c = CString::new("wanxiang_pro").unwrap();
            let cd_c = CString::new("ceshi").unwrap();
            let wd_c = CString::new("极限").unwrap();
            let empty_nb = CString::new("").unwrap();
            let reply = take_json(xingyu_candidate_action(
                hp,
                act_c.as_ptr(),
                sc_c.as_ptr(),
                cd_c.as_ptr(),
                wd_c.as_ptr(),
                1,
                empty_nb.as_ptr(),
            ));
            assert_eq!(reply["ok"], false, "R28-21: clear_word at MAX_VALID_EPOCH_MS must return ok=false");
            assert_eq!(xingyu_get_state_revision(hp), rev_before, "R28-21: failed action must NOT bump revision");
            let active = take_json(xingyu_get_active_prefs_json(hp));
            assert_eq!(active.as_array().unwrap().len(), 1, "R28-21: Pin(1) must stay intact");
            xingyu_close(hp);

            // R28-03: Signed-in handle reads account-private phrase P, detaches to local profile,
            // then submits stale snapshot editing ONLY AI -> MUST be rejected (0) and P MUST NOT leak!
            let dir03 = std::env::temp_dir().join(format!(
                "xingyu_r28_03_ffi_{}_{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let _ = std::fs::remove_dir_all(&dir03);
            std::fs::create_dir_all(&dir03).unwrap();
            let sess03 = serde_json::json!({
                "server_url": "https://sync.example.com",
                "access_token": "tok03",
                "user": {
                    "user_id": "u03",
                    "username": "u03",
                    "email": "u03@example.com",
                    "created_at": "2026-01-01T00:00:00Z"
                },
                "device_id": "dev03"
            });
            std::fs::write(dir03.join("auth_session.json"), sess03.to_string()).unwrap();
            let d03_c = CString::new(dir03.to_string_lossy().as_ref()).unwrap();
            let h03 = xingyu_open(d03_c.as_ptr());
            let mut acc_s = take_json(xingyu_get_settings_json(h03));
            acc_s["dict"]["custom_phrases"] = serde_json::json!([
                {"abbr": "priv", "text": "账号私有短语P", "rank": 1, "enabled": true, "updated_at_ms": 0}
            ]);
            assert_eq!(
                xingyu_update_settings_json(h03, CString::new(acc_s.to_string()).unwrap().as_ptr()),
                1
            );
            let stale_acc = take_json(xingyu_get_settings_json(h03));
            let det_reply = take_json(xingyu_candidate_action(
                h03,
                CString::new("migrate_legacy_detach").unwrap().as_ptr(),
                CString::new("").unwrap().as_ptr(),
                CString::new("").unwrap().as_ptr(),
                CString::new("").unwrap().as_ptr(),
                1,
                CString::new("").unwrap().as_ptr(),
            ));
            assert_eq!(det_reply["ok"], true, "R28-03: migrate_legacy_detach must succeed");
            let mut stale_ai = stale_acc;
            stale_ai["ai"]["model_label"] = serde_json::json!("after-detach");
            assert_eq!(
                xingyu_update_settings_json(h03, CString::new(stale_ai.to_string()).unwrap().as_ptr()),
                0,
                "R28-03: stale pre-detach snapshot MUST be rejected until re-reading settings!"
            );
            // R29-01 + R30-01: Even AFTER another caller reads local settings, BOTH a stale tokened
            // pre-detach snapshot AND an untokened (token-stripped) snapshot MUST be rejected!
            let fresh_local = take_json(xingyu_get_settings_json(h03));
            assert_eq!(
                xingyu_update_settings_json(h03, CString::new(stale_ai.to_string()).unwrap().as_ptr()),
                0,
                "R29-01: stale pre-detach snapshot with old _xy_profile_token must STILL be rejected after local re-read!"
            );
            let mut stripped_stale = stale_ai.clone();
            stripped_stale.as_object_mut().unwrap().remove("_xy_profile_token");
            assert_eq!(
                xingyu_update_settings_json(h03, CString::new(stripped_stale.to_string()).unwrap().as_ptr()),
                0,
                "R30-01: token-stripped stale snapshot MUST be rejected after profile switch!"
            );
            let local_arr = fresh_local["dict"]["custom_phrases"].as_array().unwrap();
            assert!(
                !local_arr.iter().any(|p| p["text"] == "账号私有短语P"),
                "R28-03/R29-01/R30-01: account-private phrase P must NEVER leak into local profile!"
            );
            let mut fresh_ai = fresh_local;
            fresh_ai["ai"]["model_label"] = serde_json::json!("fresh-local-ai");
            assert_eq!(
                xingyu_update_settings_json(h03, CString::new(fresh_ai.to_string()).unwrap().as_ptr()),
                1,
                "R28-03: after explicit re-read, update on local profile must succeed"
            );
            // R30-02: Two callers A & B on the SAME handle read passphrase="secret-p"; B clears passphrase;
            // A edits ONLY appearance from its own snapshot -> passphrase MUST stay "" (never resurrecting)!
            let mut seed_p = take_json(xingyu_get_settings_json(h03));
            seed_p["sync"]["e2ee_passphrase"] = serde_json::json!("secret-p");
            assert_eq!(xingyu_update_settings_json(h03, CString::new(seed_p.to_string()).unwrap().as_ptr()), 1);
            let mut snap_a = take_json(xingyu_get_settings_json(h03));
            let mut snap_b = take_json(xingyu_get_settings_json(h03));
            snap_b["sync"]["e2ee_passphrase"] = serde_json::json!("");
            assert_eq!(xingyu_update_settings_json(h03, CString::new(snap_b.to_string()).unwrap().as_ptr()), 1);
            snap_a["appearance"]["theme"] = serde_json::json!("porcelain_slate_dark");
            assert_eq!(xingyu_update_settings_json(h03, CString::new(snap_a.to_string()).unwrap().as_ptr()), 1);
            let after_ab = take_json(xingyu_get_settings_json(h03));
            assert_eq!(after_ab["sync"]["e2ee_passphrase"], "", "R30-02: same-handle caller A must NOT resurrect B's cleared passphrase!");
            assert_eq!(after_ab["appearance"]["theme"], "porcelain_slate_dark");

            // R29-07 + R30-08: Switching Apple `active_profile_key.txt` marker A -> B blocks BOTH pin AND replace_user_freq_from_disk!
            std::fs::write(dir03.join("active_profile_key.txt"), "acct_bbbbbbbbbbbbbbbb").unwrap();
            let pin_reply = take_json(xingyu_candidate_action(
                h03,
                CString::new("pin").unwrap().as_ptr(),
                CString::new("wanxiang_pro").unwrap().as_ptr(),
                CString::new("ceshi").unwrap().as_ptr(),
                CString::new("测试").unwrap().as_ptr(),
                1,
                CString::new("").unwrap().as_ptr(),
            ));
            assert_eq!(pin_reply["ok"], false, "R29-07: stale profile_marker handle must fail pin!");
            let rep_reply = take_json(xingyu_candidate_action(
                h03,
                CString::new("replace_user_freq_from_disk").unwrap().as_ptr(),
                CString::new("").unwrap().as_ptr(),
                CString::new("").unwrap().as_ptr(),
                CString::new("").unwrap().as_ptr(),
                1,
                CString::new("").unwrap().as_ptr(),
            ));
            assert_eq!(rep_reply["ok"], false, "R30-08: stale profile_marker handle must fail replace_user_freq_from_disk!");

            // R31-01 + R31-02 + R31-04:
            // 1) Token minted on handle h_a is rejected by reopened handle h_b (per-handle UUID)!
            // 2) Marker bounce A -> B -> A invalidates old A snapshot token!
            // 3) `profile_switch.journal` blocks `xingyu_import_legacy_rime_prefs` (-1)!
            let d31 = std::env::temp_dir().join(format!("xingyu_ffi_r31_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d31);
            std::fs::create_dir_all(&d31).unwrap();
            std::fs::write(d31.join("active_profile_key.txt"), "acct_aaaaaaaaaaaaaaaa").unwrap();
            let d31_c = CString::new(d31.to_string_lossy().as_ref()).unwrap();
            let h31_a = xingyu_open(d31_c.as_ptr());
            let mut snap_a31 = take_json(xingyu_get_settings_json(h31_a));
            snap_a31["input"]["page_size"] = serde_json::json!(6);
            assert_eq!(xingyu_update_settings_json(h31_a, CString::new(snap_a31.to_string()).unwrap().as_ptr()), 1);
            let old_a_snap = take_json(xingyu_get_settings_json(h31_a));
            let h31_b = xingyu_open(d31_c.as_ptr());
            let _ = take_json(xingyu_get_settings_json(h31_b));
            assert_eq!(
                xingyu_update_settings_json(h31_b, CString::new(old_a_snap.to_string()).unwrap().as_ptr()),
                0,
                "R31-01: snapshot token from h31_a must be rejected by distinct handle h31_b!"
            );
            // Marker bounce A -> B -> A on h31_a must invalidate old_a_snap!
            std::fs::write(d31.join("active_profile_key.txt"), "acct_bbbbbbbbbbbbbbbb").unwrap();
            assert_eq!(xingyu_reload_settings(h31_a), 1);
            std::fs::write(d31.join("active_profile_key.txt"), "acct_aaaaaaaaaaaaaaaa").unwrap();
            assert_eq!(xingyu_reload_settings(h31_a), 1);
            assert_eq!(
                xingyu_update_settings_json(h31_a, CString::new(old_a_snap.to_string()).unwrap().as_ptr()),
                0,
                "R31-02: A->B->A marker bounce must invalidate pre-bounce A snapshot token!"
            );
            // R31-04: profile_switch.journal blocks legacy Rime pref import!
            std::fs::write(d31.join("profile_switch.journal"), b"acct_aaaaaaaaaaaaaaaa|acct_bbbbbbbbbbbbbbbb|1|STAGING").unwrap();
            let rime_dummy = CString::new(d31.to_string_lossy().as_ref()).unwrap();
            assert_eq!(
                xingyu_import_legacy_rime_prefs(h31_a, rime_dummy.as_ptr()),
                -1,
                "R31-04: profile_switch.journal must block xingyu_import_legacy_rime_prefs!"
            );
            xingyu_close(h31_b);
            xingyu_close(h31_a);
            let _ = std::fs::remove_dir_all(&d31);

            xingyu_close(h03);
            let _ = std::fs::remove_dir_all(&dir03);

            let _ = std::fs::remove_dir_all(&dir28);
        }

        xingyu_close(h);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
