#[cfg(target_os = "android")]
mod android_jni;

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::ops::{Deref, DerefMut};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use xingyu_core::prefs::MAX_PIN_SLOT;
use xingyu_core::settings::XingYuSettings;
use xingyu_core::{
    ScopedSyncCursor, WakeCallbackFn, XingYuCore, save_scoped_sync_cursor,
};

/// Opaque C handle type. Internally stores a monotonic registry ID backed by Arc<Mutex<HandleSlot>>
/// so concurrent async/network FFI calls can NEVER hit use-after-free or mutate disk state after close (A02/AUTH01).
pub struct XingYuHandle {
    _private: [u8; 0],
}

struct HandleSlot {
    closed: bool,
    core: XingYuCore,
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
static HANDLE_REGISTRY: OnceLock<Mutex<HashMap<usize, Arc<Mutex<HandleSlot>>>>> = OnceLock::new();

fn registry() -> &'static Mutex<HashMap<usize, Arc<Mutex<HandleSlot>>>> {
    HANDLE_REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lookup_handle(handle: *mut XingYuHandle) -> Option<Arc<Mutex<HandleSlot>>> {
    let id = handle as usize;
    if id == 0 {
        return None;
    }
    registry().lock().ok()?.get(&id).cloned()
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
    catch_unwind(AssertUnwindSafe(|| {
        let dir = cstr_arg(data_dir_utf8);
        if dir.is_empty() {
            return ptr::null_mut();
        }
        match XingYuCore::open(Path::new(dir)) {
            Ok(core) => {
                let id = NEXT_HANDLE_ID.fetch_add(1, Ordering::Relaxed);
                let arc = Arc::new(Mutex::new(HandleSlot { closed: false, core }));
                if let Ok(mut map) = registry().lock() {
                    map.insert(id, arc);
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
pub extern "C" fn xingyu_close(handle: *mut XingYuHandle) {
    let id = handle as usize;
    if id != 0 {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let removed = registry().lock().ok().and_then(|mut map| map.remove(&id));
            if let Some(arc) = removed {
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
                if let Some(w) = wake {
                    w.close_and_drain();
                }
                drop(arc);
            }
        }));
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
        let Ok(mut core) = arc.lock() else {
            return 0;
        };
        match core.attach_rime(
            Path::new(cstr_arg(dll_path)),
            Path::new(cstr_arg(shared_dir)),
            Path::new(cstr_arg(user_dir)),
        ) {
            Ok(()) => 1,
            Err(_) => 0,
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_reload_settings(handle: *mut XingYuHandle) -> c_int {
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
        if core.reload_from_disk().is_ok() { 1 } else { 0 }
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
pub extern "C" fn xingyu_get_state_revision(handle: *mut XingYuHandle) -> u64 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(arc) = lookup_handle(handle) else {
            return 0;
        };
        let Ok(core) = arc.lock() else {
            return 0;
        };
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
        core.focus_app(cstr_arg(process_name_utf8));
        let (rev, snap) = core.snapshot_atomic();
        to_c_json(&serde_json::json!({
            "handled": true,
            "revision": rev,
            "shift_switch": core.settings.hotkeys.cn_en_switch != "none",
            "snapshot": snap,
        }))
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
        let commit = core.handle_shift_tap();
        let (rev, snap) = core.snapshot_atomic();
        to_c_json(&serde_json::json!({
            "handled": true,
            "commit": commit,
            "revision": rev,
            "shift_switch": core.settings.hotkeys.cn_en_switch != "none",
            "snapshot": snap,
        }))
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
        core.toggle_mode(mode_cmd);
        let (rev, snap) = core.snapshot_atomic();
        to_c_json(&serde_json::json!({
            "handled": true,
            "revision": rev,
            "shift_switch": core.settings.hotkeys.cn_en_switch != "none",
            "snapshot": snap,
        }))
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
        let (handled, commit) = core.process_key_mapped_ex(keycode, mask, sensitive != 0);
        let (rev, snap) = core.snapshot_atomic();
        to_c_json(&serde_json::json!({
            "handled": handled,
            "commit": commit,
            "revision": rev,
            "shift_switch": core.settings.hotkeys.cn_en_switch != "none",
            "snapshot": snap,
        }))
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
        let req_rev = if expected_revision > 0 {
            Some(expected_revision)
        } else {
            None
        };
        let commit = if index >= 0 {
            core.select_displayed_candidate_at_revision(index as usize, req_rev)
        } else {
            None
        };
        let (rev, snap) = core.snapshot_atomic();
        to_c_json(&serde_json::json!({
            "handled": commit.is_some(),
            "commit": commit,
            "revision": rev,
            "shift_switch": core.settings.hotkeys.cn_en_switch != "none",
            "snapshot": snap,
        }))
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
        let nb_opt = if nb.is_empty() { None } else { Some(nb) };
        let dev = core.device_id.clone();
        let pos = from_pos.clamp(1, MAX_PIN_SLOT as c_int) as u16;

        match act {
            "pin" => core.prefs.pin_top(sc, cd, wd, pos, &dev),
            "delete" => core.prefs.delete_word(sc, cd, wd, &dev),
            "up" => core.prefs.move_up(sc, cd, wd, pos, nb_opt, &dev),
            "down" => core.prefs.move_down(sc, cd, wd, pos, nb_opt, &dev),
            "reset" => {
                core.prefs.reset_code(sc, cd, &dev);
            }
            "clear_word" => core.prefs.clear_word(sc, cd, wd, &dev),
            _ => {}
        }
        let _ = core.save_prefs();
        core.clamp_builtin_page();
        core.clear_displayed_history();
        core.bump_revision();
        let (rev, snap) = core.snapshot_atomic();
        to_c_json(&serde_json::json!({
            "ok": true,
            "revision": rev,
            "shift_switch": core.settings.hotkeys.cn_en_switch != "none",
            "snapshot": snap,
        }))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_get_settings_json(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(core) = arc.lock() else {
            return ptr::null_mut();
        };
        to_c_json(&core.settings)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_get_resolved_skin_json(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let Ok(core) = arc.lock() else {
            return ptr::null_mut();
        };
        let resolved = xingyu_core::skins::resolve_skin(&core.settings.appearance);
        to_c_json(&resolved)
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
        let Ok(mut core) = arc.lock() else {
            return 0;
        };
        let raw = cstr_arg(json_utf8);
        if let Ok(mut parsed) = serde_json::from_str::<XingYuSettings>(raw) {
            if core.closed {
                return 0;
            }
            // SYNC07 / EXTRA02: Persist to disk FIRST before committing to memory so failed writes never
            // leave in-memory authorization/settings diverged from disk!
            parsed.updated_at_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            let pdir = core.profile_dir();
            if std::fs::create_dir_all(&pdir).is_err() {
                return 0;
            }
            let Ok(phrases_bytes) = serde_json::to_vec_pretty(&parsed.dict.custom_phrases) else {
                return 0;
            };
            if xingyu_core::settings::atomic_write_bytes(&pdir.join("custom_phrases.json"), &phrases_bytes).is_err() {
                return 0;
            }
            let mut to_disk = parsed.clone();
            if core.session.is_some() {
                to_disk.dict.custom_phrases.clear();
            }
            if to_disk.save_atomic(&core.data_dir.join("settings.json")).is_err() {
                return 0;
            }
            // AI02: Clear inflight/cached AI and stale displayed revision mappings before applying new settings
            core.clear_ai_state();
            core.clear_displayed_history();
            let extras_changed = core.settings.dict.enabled_extra_dicts != parsed.dict.enabled_extra_dicts
                || core.settings.dict.use_extended_dicts != parsed.dict.use_extended_dicts;
            core.settings = parsed;
            if extras_changed {
                let data_dir = core.data_dir.clone();
                let use_ext = core.settings.dict.use_extended_dicts;
                let enabled = core.settings.dict.enabled_extra_dicts.clone();
                core.builtin.reload_extra_dicts(&data_dir, use_ext, &enabled);
            }
            core.apply_runtime_options(None);
            core.clamp_builtin_page();
            core.bump_revision();
            return 1;
        }
        0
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
            return 0;
        };
        let Ok(mut core) = arc.lock() else {
            return 0;
        };
        if core.closed {
            return 0;
        }
        let dev = core.device_id.clone();
        let n = core
            .prefs
            .import_legacy_rime_files(Path::new(cstr_arg(rime_dir)), &dev);
        let _ = core.save_prefs();
        n as c_int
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
        let (rev, snap) = core.snapshot_atomic();
        to_c_json(&serde_json::json!({
            "handled": true,
            "revision": rev,
            "shift_switch": core.settings.hotkeys.cn_en_switch != "none",
            "snapshot": snap,
        }))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn xingyu_ai_health(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let (ai, url, token) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            (
                core.ai.clone(),
                core.settings.ai.endpoint_url.clone(),
                core.settings.ai.api_token.clone(),
            )
        };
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
pub extern "C" fn xingyu_sync_now(handle: *mut XingYuHandle) -> *mut c_char {
    ffi_ptr(|| {
        let Some(arc) = lookup_handle(handle) else {
            return ptr::null_mut();
        };
        let (sess, start_gen, req_since_rev, sync_prefs_enabled, allow_lan_http, mut settings_snap, mut prefs_snap, udb_b64, udb_ts) = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({ "ok": false, "cancelled": true, "error": "引擎句柄已关闭" }));
            }
            let Some(s) = core.session.clone() else {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "Not logged in" }));
            };
            let sp = core.settings.sync.sync_prefs;
            let lan = core.settings.sync.allow_lan_http;
            // SYNC02: Track prefs_sync_rev independently so re-enabling sync_prefs catches up skipped deltas
            let since = if sp { core.prefs_sync_rev } else { core.sync_rev };
            let (udb, ts) = if core.settings.sync.sync_userdb {
                core.builtin.export_user_freq_b64()
            } else {
                (None, 0)
            };
            (
                s,
                core.session_gen,
                since,
                sp,
                lan,
                core.settings.clone(),
                core.prefs.clone(),
                udb,
                ts,
            )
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
        let res = rt.block_on(sync_client.sync_now(
            &sess,
            req_since_rev,
            &mut settings_snap,
            &mut prefs_snap,
            udb_b64,
            udb_ts,
        ));

        match res {
            Ok((outcome, returned_udb, returned_udb_ts)) => {
                // AUTH01 / SYNC06: Verify handle is still open AND session unchanged WHILE HOLDING CORE LOCK!
                let Ok(mut core) = arc.lock() else {
                    return to_c_json(&serde_json::json!({ "ok": false, "cancelled": true, "error": "核心锁异常" }));
                };
                if core.closed
                    || core.session_gen != start_gen
                    || core.session.as_ref().map(|s| (&s.user.user_id, &s.server_url))
                        != Some((&sess.user.user_id, &sess.server_url))
                {
                    return to_c_json(&serde_json::json!({
                        "ok": false,
                        "cancelled": true,
                        "error": "同步已取消（会话已切换或句柄已关闭）",
                    }));
                }

                // A13 + SYNC03: Pre-validate ALL staged data BEFORE writing any files; merge custom_phrases
                // independently under sync_prefs_enabled even when sync_settings is OFF!
                let mut next_settings = core.settings.clone();
                let settings_file_changed = outcome.settings_updated && next_settings.merge_remote(&settings_snap);
                let mut phrases_changed = false;
                if sync_prefs_enabled {
                    for rp in &settings_snap.dict.custom_phrases {
                        if !next_settings
                            .dict
                            .custom_phrases
                            .iter()
                            .any(|p| p.abbr == rp.abbr && p.text == rp.text)
                        {
                            next_settings.dict.custom_phrases.push(rp.clone());
                            phrases_changed = true;
                        }
                    }
                }
                let settings_changed = settings_file_changed || phrases_changed;

                let mut next_prefs = core.prefs.clone();
                let prefs_changed = if sync_prefs_enabled {
                    next_prefs.merge_remote(&prefs_snap.all_records()).applied > 0
                } else {
                    false
                };

                let staged_udb = if outcome.userdb_updated {
                    if let Some(b64) = returned_udb.as_deref() {
                        match core.builtin.stage_user_freq_import(b64, returned_udb_ts) {
                            Ok(st) => Some(st),
                            Err(e) => {
                                return to_c_json(&serde_json::json!({
                                    "ok": false,
                                    "error": format!("校验同步词频失败: {e}"),
                                }));
                            }
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };

                let settings_path = core.data_dir.join("settings.json");
                let pdir = core.profile_dir();
                let _ = std::fs::create_dir_all(&pdir);
                let prefs_path = pdir.join("candidate_prefs.json");
                let phrases_path = pdir.join("custom_phrases.json");
                let udb_path = core.builtin.user_freq_path().to_path_buf();
                let prev_s = if settings_changed {
                    (settings_path.exists(), std::fs::read(&settings_path).ok(), phrases_path.exists(), std::fs::read(&phrases_path).ok())
                } else {
                    (false, None, false, None)
                };
                let prev_p = if prefs_changed {
                    (prefs_path.exists(), std::fs::read(&prefs_path).ok())
                } else {
                    (false, None)
                };
                let prev_u = if staged_udb.is_some() {
                    (udb_path.exists(), std::fs::read(&udb_path).ok())
                } else {
                    (false, None)
                };
                let restore_or_remove = |path: &Path, existed: bool, prev: &Option<Vec<u8>>| {
                    if existed {
                        if let Some(b) = prev {
                            let _ = xingyu_core::settings::atomic_write_bytes(path, b);
                        }
                    } else {
                        let _ = std::fs::remove_file(path);
                    }
                };
                let rollback = |ws: bool, wp: bool, wu: bool| {
                    if ws {
                        restore_or_remove(&settings_path, prev_s.0, &prev_s.1);
                        restore_or_remove(&phrases_path, prev_s.2, &prev_s.3);
                    }
                    if wp {
                        restore_or_remove(&prefs_path, prev_p.0, &prev_p.1);
                    }
                    if wu {
                        restore_or_remove(&udb_path, prev_u.0, &prev_u.1);
                    }
                };

                let mut wrote_s = false;
                let mut wrote_p = false;
                let mut wrote_u = false;

                if settings_changed {
                    let Ok(phrases_bytes) = serde_json::to_vec_pretty(&next_settings.dict.custom_phrases) else {
                        return to_c_json(&serde_json::json!({ "ok": false, "error": "序列化同步短语失败" }));
                    };
                    if let Err(e) = xingyu_core::settings::atomic_write_bytes(&phrases_path, &phrases_bytes) {
                        return to_c_json(&serde_json::json!({ "ok": false, "error": format!("保存同步短语失败: {e}") }));
                    }
                    let mut disk_s = next_settings.clone();
                    disk_s.dict.custom_phrases.clear();
                    if let Err(e) = disk_s.save_atomic(&settings_path) {
                        restore_or_remove(&phrases_path, prev_s.2, &prev_s.3);
                        return to_c_json(&serde_json::json!({ "ok": false, "error": format!("保存同步设置失败: {e}") }));
                    }
                    wrote_s = true;
                }
                if prefs_changed {
                    if let Err(e) = next_prefs.save_atomic(&prefs_path) {
                        rollback(wrote_s, false, false);
                        return to_c_json(&serde_json::json!({ "ok": false, "error": format!("保存同步偏好失败: {e}") }));
                    }
                    wrote_p = true;
                }
                if let Some((_, _, ref udb_bytes, _)) = staged_udb {
                    if let Err(e) = xingyu_core::settings::atomic_write_bytes(&udb_path, udb_bytes) {
                        rollback(wrote_s, wrote_p, false);
                        return to_c_json(&serde_json::json!({ "ok": false, "error": format!("保存同步词频失败: {e}") }));
                    }
                    wrote_u = true;
                }

                let next_cursor = ScopedSyncCursor {
                    sync_rev: outcome.server_rev,
                    prefs_sync_rev: if sync_prefs_enabled {
                        outcome.server_rev
                    } else {
                        core.prefs_sync_rev
                    },
                };
                if let Err(e) = save_scoped_sync_cursor(
                    &core.data_dir,
                    &sess.server_url,
                    &sess.user.user_id,
                    &next_cursor,
                ) {
                    rollback(wrote_s, wrote_p, wrote_u);
                    return to_c_json(&serde_json::json!({ "ok": false, "error": format!("保存同步游标失败: {e}") }));
                }

                // Commit staged state to memory only after ALL disk writes succeeded!
                let mut rev_bumped = false;
                if settings_changed {
                    core.settings = next_settings;
                    core.clear_ai_state();
                    core.clear_displayed_history();
                    let data_dir = core.data_dir.clone();
                    let use_ext = core.settings.dict.use_extended_dicts;
                    let enabled = core.settings.dict.enabled_extra_dicts.clone();
                    core.builtin.reload_extra_dicts(&data_dir, use_ext, &enabled);
                    core.apply_runtime_options(None);
                    core.clamp_builtin_page();
                    core.bump_revision();
                    rev_bumped = true;
                }
                if prefs_changed {
                    core.prefs = next_prefs;
                    core.clamp_builtin_page();
                    core.clear_displayed_history();
                    if !rev_bumped {
                        core.bump_revision();
                        rev_bumped = true;
                    }
                }
                if let Some((next_map, next_ts, _, udb_changed)) = staged_udb {
                    core.builtin.commit_staged_user_freq(next_map, next_ts);
                    if udb_changed {
                        core.clear_displayed_history();
                        if !rev_bumped {
                            core.bump_revision();
                        }
                    }
                }
                core.sync_rev = next_cursor.sync_rev;
                core.prefs_sync_rev = next_cursor.prefs_sync_rev;
                to_c_json(&serde_json::json!({ "ok": true, "outcome": outcome }))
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
        let Ok(core) = arc.lock() else {
            return ptr::null_mut();
        };
        to_c_json(&core.list_extra_dicts())
    })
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
        let data_dir = {
            let Ok(core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
            }
            core.data_dir.clone()
        };
        let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(r) => r,
            Err(e) => return to_c_json(&serde_json::json!({ "ok": false, "error": e.to_string() })),
        };
        // EXTRA03: Download & validate purely in memory first, THEN re-verify `!core.closed` under lock before writing disk!
        match rt.block_on(xingyu_core::extra_dicts::download_extra_dict_bytes(&id)) {
            Ok((spec, url, bytes, entries)) => {
                let Ok(mut core) = arc.lock() else {
                    return to_c_json(&serde_json::json!({ "ok": false, "error": "核心锁异常" }));
                };
                if core.closed {
                    return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
                }
                let prev_file = xingyu_core::extra_dicts::extra_dict_path(&data_dir, &id)
                    .map(|p| (p.clone(), p.exists(), std::fs::read(&p).ok()));
                let status = match xingyu_core::extra_dicts::write_extra_dict_bytes(
                    &data_dir,
                    spec,
                    url,
                    &bytes,
                    entries,
                ) {
                    Ok(st) => st,
                    Err(e) => return to_c_json(&serde_json::json!({ "ok": false, "error": e })),
                };
                let prev_enabled = core.settings.dict.enabled_extra_dicts.clone();
                if !core.settings.dict.enabled_extra_dicts.iter().any(|x| x == &id) {
                    core.settings.dict.enabled_extra_dicts.push(id.clone());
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
                    return to_c_json(&serde_json::json!({ "ok": false, "error": format!("保存词库设置失败: {e}") }));
                }
                // EXTRA02: Reload BOTH builtin AND mounted Rime cleanly, propagating any deploy failure
                let use_ext = core.settings.dict.use_extended_dicts;
                let enabled = core.settings.dict.enabled_extra_dicts.clone();
                core.builtin.reload_extra_dicts(&data_dir, use_ext, &enabled);
                if core.rime.is_some() {
                    if let Err(e) = core.reload_from_disk() {
                        return to_c_json(&serde_json::json!({ "ok": false, "error": e }));
                    }
                } else {
                    core.clear_displayed_history();
                    core.bump_revision();
                }
                to_c_json(&serde_json::json!({ "ok": true, "dict": status }))
            }
            Err(e) => to_c_json(&serde_json::json!({ "ok": false, "error": e })),
        }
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
        let Ok(mut core) = arc.lock() else {
            return ptr::null_mut();
        };
        if core.closed {
            return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
        }
        match core.remove_extra_dict(&id) {
            Ok(()) => to_c_json(&serde_json::json!({ "ok": true })),
            Err(e) => to_c_json(&serde_json::json!({ "ok": false, "error": e })),
        }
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
pub extern "C" fn xingyu_delete_account(handle: *mut XingYuHandle) -> *mut c_char {
    delete_account_inner(handle, None)
}
