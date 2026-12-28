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
/// LOCK02: Serializes extra-dict disk installs/removals OUTSIDE the core mutex so large writes/sync_all never stall keystrokes!
static EXTRA_DICT_IO_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn extra_dict_io_lock() -> &'static Mutex<()> {
    EXTRA_DICT_IO_LOCK.get_or_init(|| Mutex::new(()))
}

/// DICT01 + DICT02 + LOCK01 + AND08: Unified off-lock extra-dict builder with epoch + live file-signature
/// validation, bounded retry on external file change, and off-lock deallocation of superseded HashMaps.
fn reload_extra_dicts_off_lock(
    arc: &Arc<Mutex<HandleSlot>>,
    expected_epoch: Option<u64>,
) -> bool {
    for _ in 0..2 {
        let (data_dir, use_ext, enabled, epoch, loaded_sig) = {
            let Ok(core) = arc.lock() else {
                return false;
            };
            if core.closed {
                return false;
            }
            if let Some(want) = expected_epoch {
                if core.extra_dict_epoch != want {
                    return false;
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
        // PERF03: Fast-path skip reparsing 15MB+ extra dicts when live on-disk signature matches already-loaded maps!
        let live_sig = xingyu_core::builtin_engine::BuiltinEngine::compute_extra_dicts_sig(
            &data_dir,
            use_ext,
            &enabled,
        );
        if live_sig == loaded_sig {
            return true;
        }
        let Ok((built_sig, by_full_py, by_joined, stats)) =
            xingyu_core::builtin_engine::BuiltinEngine::build_extra_dict_maps(
                &data_dir,
                use_ext,
                &enabled,
            )
        else {
            return false;
        };
        let outcome = {
            let Ok(mut core) = arc.lock() else {
                return false;
            };
            if core.closed
                || core.extra_dict_epoch != epoch
                || core.settings.dict.use_extended_dicts != use_ext
                || core.settings.dict.enabled_extra_dicts != enabled
            {
                return false;
            }
            let current_sig = xingyu_core::builtin_engine::BuiltinEngine::compute_extra_dicts_sig(
                &data_dir,
                core.settings.dict.use_extended_dicts,
                &core.settings.dict.enabled_extra_dicts,
            );
            if current_sig != built_sig {
                None
            } else {
                let old = core
                    .builtin
                    .swap_extra_dict_maps(built_sig, by_full_py, by_joined, stats);
                // DICT06: Clamp active page & highlighted index after candidate list changes!
                core.clamp_builtin_page();
                core.clear_displayed_history();
                core.bump_revision();
                Some(old)
            }
        };
        if let Some(old_maps) = outcome {
            drop(old_maps);
            return true;
        }
    }
    false
}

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
        if core.closed {
            return 0;
        }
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
        let reload_epoch = {
            let Ok(mut core) = arc.lock() else {
                return 0;
            };
            if core.closed {
                return 0;
            }
            if core.reload_from_disk_ex(false).is_err() {
                return 0;
            }
            core.extra_dict_epoch
        };
        // AND08 + IC02B-01: Build & swap extra dicts off-lock after disk settings reload so keystrokes never block,
        // and propagate reload failure so rollback callers detect stale in-memory extra-dict maps!
        if reload_extra_dicts_off_lock(&arc, Some(reload_epoch)) {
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
        let commit = if index >= 0 {
            core.select_displayed_candidate_at_revision(index as usize, req_rev)
        } else {
            None
        };
        let (rev, snap) = core.snapshot_atomic();
        to_c_json(&KeyReply {
            handled: commit.is_some(),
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
                let valid = rev_ok
                    && core.rime.is_none()
                    && !core.builtin.is_composing()
                    && schema_ok
                    && !trimmed.is_empty()
                    && core
                        .builtin
                        .next_word_predictions(&core.settings)
                        .iter()
                        .any(|p| p == trimmed);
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
                // IC07D: Strictly replace in-memory user_freq/user_bigrams from disk (no max-merge) for verified rollback!
                let (ok, error) = match core.builtin.replace_user_freq_from_disk_strict() {
                    Ok(()) => {
                        core.clear_displayed_history();
                        core.bump_revision();
                        (true, None)
                    }
                    Err(e) => (false, Some(format!("重载磁盘词频失败: {e}"))),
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
        let expected_sess = core
            .session
            .as_ref()
            .map(|s| (s.server_url.clone(), s.user.user_id.clone()));
        let locked_save = xingyu_core::settings::with_migrate_lock(&data_dir, || {
            xingyu_core::settings::with_settings_lock(
                &data_dir,
                || -> Result<xingyu_core::prefs::CandidatePrefStore, String> {
                    let auth_path = data_dir.join("auth_session.json");
                    let disk_sess = match std::fs::read_to_string(&auth_path) {
                        Ok(raw) => {
                            let s: xingyu_core::sync_client::AuthSession = serde_json::from_str(&raw)
                                .map_err(|e| format!("磁盘会话文件损坏: {e}"))?;
                            Some((s.server_url, s.user.user_id))
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                        Err(e) => return Err(format!("读取磁盘会话失败: {e}")),
                    };
                    if disk_sess != expected_sess {
                        return Err("磁盘账号会话已变更，请先重载配置后再操作候选偏好".into());
                    }
                    std::fs::create_dir_all(&pdir)
                        .map_err(|e| format!("创建配置目录失败: {e}"))?;
                    let prefs_path = pdir.join("candidate_prefs.json");
                    let mut disk_prefs =
                        xingyu_core::prefs::CandidatePrefStore::load_strict(&prefs_path)
                            .map_err(|e| format!("读取最新候选偏好失败: {e}"))?;
                    match act {
                        "pin" => disk_prefs.pin_top(sc, cd, wd, pos, &dev),
                        "delete" => disk_prefs.delete_word(sc, cd, wd, &dev),
                        "up" => disk_prefs.move_up(sc, cd, wd, pos, nb_opt, &dev),
                        "down" => disk_prefs.move_down(sc, cd, wd, pos, nb_opt, &dev),
                        "reset" => {
                            disk_prefs.reset_code(sc, cd, &dev);
                        }
                        "clear_word" => disk_prefs.clear_word(sc, cd, wd, &dev),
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
        let Ok(core) = arc.lock() else {
            return ptr::null_mut();
        };
        to_c_json(&core.settings)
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
        let Ok(mut parsed) = serde_json::from_str::<XingYuSettings>(raw) else {
            return 0;
        };
        let pending_extra_load = {
            let Ok(mut core) = arc.lock() else {
                return 0;
            };
            if core.closed {
                return 0;
            }
            // SYNC07 / EXTRA02 / BAR02: Acquire cross-process settings file lock and persist to disk FIRST
            // before committing to memory so concurrent writers never clobber and failed writes never diverge!
            parsed.updated_at_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            let data_dir = core.data_dir.clone();
            let pdir = core.profile_dir();
            let is_signed_in = core.session.is_some();
            let persisted = xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<(), String> {
                std::fs::create_dir_all(&pdir).map_err(|e| e.to_string())?;
                let phrases_path = pdir.join("custom_phrases.json");
                let prev_phrases = (phrases_path.exists(), std::fs::read(&phrases_path).ok());
                let phrases_bytes = serde_json::to_vec_pretty(&parsed.dict.custom_phrases)
                    .map_err(|e| e.to_string())?;
                xingyu_core::settings::atomic_write_bytes(&phrases_path, &phrases_bytes)
                    .map_err(|e| e.to_string())?;
                let mut to_disk = parsed.clone();
                if is_signed_in {
                    to_disk.dict.custom_phrases.clear();
                }
                if let Err(e) = to_disk.save_atomic(&data_dir.join("settings.json")) {
                    // FFI04: Roll back custom_phrases.json if settings.json write failed so disk & memory stay aligned!
                    if prev_phrases.0 {
                        if let Some(ref b) = prev_phrases.1 {
                            let _ = xingyu_core::settings::atomic_write_bytes(&phrases_path, b);
                        }
                    } else {
                        let _ = std::fs::remove_file(&phrases_path);
                    }
                    return Err(e.to_string());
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
            core.settings = parsed;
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
        let expected_sess = core
            .session
            .as_ref()
            .map(|s| (s.server_url.clone(), s.user.user_id.clone()));

        // APP01-F: Reuse canonical migrate_lock -> settings_lock + disk auth_session verification + strict disk
        // candidate_prefs.json load-modify-save transaction (skipping write when 0 new prefs imported, and
        // returning -1 on lock/session/save error instead of silently clobbering concurrent edits!).
        let res = xingyu_core::settings::with_migrate_lock(&data_dir, || {
            xingyu_core::settings::with_settings_lock(
                &data_dir,
                || -> Result<(usize, xingyu_core::prefs::CandidatePrefStore), String> {
                    let auth_path = data_dir.join("auth_session.json");
                    let disk_sess = match std::fs::read_to_string(&auth_path) {
                        Ok(raw) => {
                            let s: xingyu_core::sync_client::AuthSession = serde_json::from_str(&raw)
                                .map_err(|e| format!("磁盘会话损坏: {e}"))?;
                            Some((s.server_url, s.user.user_id))
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                        Err(e) => return Err(format!("读取磁盘会话失败: {e}")),
                    };
                    if disk_sess != expected_sess {
                        return Err("磁盘账号会话已变更".into());
                    }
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
        let (ai, url, token) = {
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

/// IC07C: Validate candidate settings JSON against exact Rust `XingYuSettings` schema & field constraints.
#[unsafe(no_mangle)]
pub extern "C" fn xingyu_validate_settings_json(json_utf8: *const c_char) -> c_int {
    ffi_int(|| {
        let raw = cstr_arg(json_utf8);
        match serde_json::from_str::<XingYuSettings>(raw) {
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
            let Ok(core) = arc.lock() else {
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
            // MIG13-A: Hold migrate_lock + settings_lock BEFORE network upload to verify live on-disk session
            // identity, live on-disk sync consent toggles, fresh disk candidate_prefs.json, AND live disk sync cursor!
            let checked = xingyu_core::settings::with_migrate_lock(
                &data_dir,
                || -> Result<(XingYuSettings, xingyu_core::prefs::CandidatePrefStore, ScopedSyncCursor), String> {
                    let disk_auth_raw = std::fs::read_to_string(data_dir.join("auth_session.json"))
                        .map_err(|_| "CANCELLED:磁盘会话已不存在或已退出，已取消同步上传".to_string())?;
                    let disk_sess: xingyu_core::sync_client::AuthSession =
                        serde_json::from_str(&disk_auth_raw)
                            .map_err(|_| "CANCELLED:磁盘会话已损坏，已取消同步上传".to_string())?;
                    if disk_sess.user.user_id != s.user.user_id || disk_sess.server_url != s.server_url {
                        return Err("CANCELLED:磁盘账号会话已切换，已取消旧句柄同步上传".into());
                    }
                    xingyu_core::settings::with_settings_lock(
                        &data_dir,
                        || -> Result<(XingYuSettings, xingyu_core::prefs::CandidatePrefStore, ScopedSyncCursor), String> {
                            let settings_path = data_dir.join("settings.json");
                            let mut live_s = match std::fs::read_to_string(&settings_path) {
                                Ok(raw) => serde_json::from_str::<XingYuSettings>(&raw)
                                    .map_err(|e| format!("同步前解析最新设置失败: {e}"))?,
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                                    return Err("CANCELLED:设置文件缺失，无法确认当前同步授权".into());
                                }
                                Err(e) => return Err(format!("同步前读取最新设置失败: {e}")),
                            };
                            let phrases_path = pdir.join("custom_phrases.json");
                            live_s.dict.custom_phrases = match std::fs::read_to_string(&phrases_path) {
                                Ok(raw) => serde_json::from_str(&raw)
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
                            Ok((live_s, live_prefs, disk_cursor))
                        },
                    )
                },
            );
            match checked {
                Ok((live_settings, live_prefs, preflight_cursor)) => {
                    let sp = live_settings.sync.sync_prefs;
                    let lan = live_settings.sync.allow_lan_http;
                    // SYNC02 + MIG13-A: Use LIVE on-disk cursor from preflight lock as request baseline!
                    let since = if sp {
                        preflight_cursor.prefs_sync_rev
                    } else {
                        preflight_cursor.sync_rev
                    };
                    let preflight_phrases = live_settings.dict.custom_phrases.clone();
                    let (udb, ts) = if live_settings.sync.sync_userdb {
                        core.builtin.export_user_freq_b64()
                    } else {
                        (None, 0)
                    };
                    Ok((
                        s,
                        core.session_gen,
                        since,
                        sp,
                        lan,
                        live_settings,
                        preflight_phrases,
                        preflight_cursor,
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
            req_since_rev,
            sync_prefs_enabled,
            allow_lan_http,
            mut settings_snap,
            preflight_phrases,
            preflight_cursor,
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

                // A13 + SYNC03: Pre-validate staged user_freq BEFORE acquiring locks or writing any files.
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

                // BAR04 + MIG13 + SYNC08: Hold BOTH migrate lock (verifying disk auth_session.json identity) AND
                // settings lock across backup, fresh disk read, merge, live-toggle gating, commit, and verified rollback!
                let data_dir = core.data_dir.clone();
                let settings_path = data_dir.join("settings.json");
                let pdir = core.profile_dir();
                let prefs_path = pdir.join("candidate_prefs.json");
                let phrases_path = pdir.join("custom_phrases.json");
                let udb_path = core.builtin.user_freq_path().to_path_buf();

                type SyncCommitTuple = (
                    XingYuSettings,
                    bool,
                    Option<xingyu_core::prefs::CandidatePrefStore>,
                    bool,
                    bool,
                    ScopedSyncCursor,
                );
                let commit_res: Result<SyncCommitTuple, (bool, String)> =
                    xingyu_core::settings::with_migrate_lock(&data_dir, || -> Result<SyncCommitTuple, String> {
                        // MIG13: Re-verify live on-disk auth_session.json still matches this session inside migrate lock!
                        let disk_auth_raw = std::fs::read_to_string(data_dir.join("auth_session.json"))
                            .map_err(|_| "CANCELLED:磁盘会话已不存在或已迁移，已取消提交同步".to_string())?;
                        let disk_sess: xingyu_core::sync_client::AuthSession =
                            serde_json::from_str(&disk_auth_raw)
                                .map_err(|_| "CANCELLED:磁盘会话已损坏，已取消提交同步".to_string())?;
                        if disk_sess.user.user_id != sess.user.user_id
                            || disk_sess.server_url != sess.server_url
                        {
                            return Err("CANCELLED:磁盘账号会话已切换，已取消提交旧账号同步".into());
                        }

                        xingyu_core::settings::with_settings_lock(&data_dir, || -> Result<SyncCommitTuple, String> {
                            std::fs::create_dir_all(&pdir)
                                .map_err(|e| format!("创建账号目录失败: {e}"))?;
                            // BAR04 + MIG13 + SYNC08: Strictly re-read latest settings.json (reject NotFound!)
                            // AND latest custom_phrases.json under settings lock!
                            let mut locked_next_settings = match std::fs::read_to_string(&settings_path) {
                                Ok(raw) => serde_json::from_str::<XingYuSettings>(&raw)
                                    .map_err(|e| format!("解析最新设置失败: {e}"))?,
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                                    return Err("CANCELLED:设置文件缺失，无法确认当前同步授权".into());
                                }
                                Err(e) => return Err(format!("读取最新设置失败: {e}")),
                            };
                            locked_next_settings.dict.custom_phrases = match std::fs::read_to_string(&phrases_path) {
                                Ok(raw) => serde_json::from_str(&raw)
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
                            let mut p_phrases_changed = false;
                            if allow_prefs_commit {
                                for rp in &settings_snap.dict.custom_phrases {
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
                            let commit_udb = allow_udb_commit && staged_udb.is_some();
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
                            let prev_udb_bytes = if commit_udb {
                                read_backup_strict(&udb_path)?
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
                                    let ur = match &prev_udb_bytes {
                                        Some(b) => xingyu_core::builtin_engine::write_user_freq_atomic_serialized(&udb_path, b)
                                            .map_err(|e| format!("恢复 {} 失败: {e}", udb_path.display())),
                                        None => xingyu_core::builtin_engine::remove_user_freq_serialized(&udb_path)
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
                            if commit_udb {
                                if let Some((_, _, ref udb_bytes, _)) = staged_udb {
                                    if let Err(e) = xingyu_core::builtin_engine::write_user_freq_atomic_serialized(&udb_path, udb_bytes) {
                                        return Err(format_rollback_err(format!("保存同步词频失败: {e}"), wrote_s, wrote_ph, wrote_p, false));
                                    }
                                    wrote_u = true;
                                }
                            }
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
                                commit_udb,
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
                    commit_udb,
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
                if commit_udb {
                    if let Some((next_map, next_ts, _, udb_changed)) = staged_udb {
                        core.builtin.commit_staged_user_freq(next_map, next_ts);
                        if udb_changed {
                            core.clear_displayed_history();
                            if !rev_bumped {
                                core.bump_revision();
                            }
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
        // EXTRA03 + LOCK02: Download in memory, then serialize file backup/write under EXTRA_DICT_IO_LOCK
        // OUTSIDE core mutex so 32 MiB disk I/O + sync_all NEVER freezes keystrokes!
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
                }
                let prev_file = xingyu_core::extra_dicts::extra_dict_path(&data_dir, &id)
                    .map(|p| (p.clone(), p.exists(), std::fs::read(&p).ok()));
                let mut status = match xingyu_core::extra_dicts::write_extra_dict_bytes(
                    &data_dir,
                    spec,
                    url,
                    &bytes,
                    entries,
                ) {
                    Ok(st) => st,
                    Err(e) => return to_c_json(&serde_json::json!({ "ok": false, "error": e })),
                };
                let (expected_epoch, has_rime) = {
                    let Ok(mut core) = arc.lock() else {
                        return to_c_json(&serde_json::json!({ "ok": false, "error": "核心锁异常" }));
                    };
                    if core.closed {
                        if let Some((p, existed, prev_bytes)) = prev_file {
                            if existed {
                                if let Some(b) = prev_bytes {
                                    let _ = xingyu_core::settings::atomic_write_bytes(&p, &b);
                                }
                            } else {
                                let _ = std::fs::remove_file(&p);
                            }
                        }
                        return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
                    }
                    // BAR03: Re-read latest on-disk settings inside settings lock, mutate ONLY target dict ID,
                    // save atomically without clobbering concurrent processes' floating bar / theme / phrase writes!
                    let data_dir_lock = core.data_dir.clone();
                    let settings_path = data_dir_lock.join("settings.json");
                    let save_res = xingyu_core::settings::with_settings_lock(&data_dir_lock, || -> Result<Vec<String>, String> {
                        let mut disk_s = if settings_path.exists() {
                            let raw = std::fs::read_to_string(&settings_path)
                                .map_err(|e| format!("读取设置文件失败: {e}"))?;
                            serde_json::from_str::<XingYuSettings>(&raw)
                                .map_err(|e| format!("解析设置文件失败: {e}"))?
                        } else {
                            let mut base = core.settings.clone();
                            if core.session.is_some() {
                                base.dict.custom_phrases.clear();
                            }
                            base
                        };
                        if !disk_s.dict.enabled_extra_dicts.iter().any(|x| x == &id) {
                            disk_s.dict.enabled_extra_dicts.push(id.clone());
                        }
                        disk_s.updated_at_ms = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis() as i64)
                            .unwrap_or(0);
                        disk_s
                            .save_atomic(&settings_path)
                            .map_err(|e| format!("保存词库设置失败: {e}"))?;
                        Ok(disk_s.dict.enabled_extra_dicts)
                    });
                    match save_res {
                        Ok(updated_enabled) => {
                            core.settings.dict.enabled_extra_dicts = updated_enabled;
                        }
                        Err(err_msg) => {
                            drop(core);
                            if let Some((p, existed, prev_bytes)) = prev_file {
                                if existed {
                                    if let Some(b) = prev_bytes {
                                        let _ = xingyu_core::settings::atomic_write_bytes(&p, &b);
                                    }
                                } else {
                                    let _ = std::fs::remove_file(&p);
                                }
                            }
                            return to_c_json(&serde_json::json!({ "ok": false, "error": err_msg }));
                        }
                    }
                    core.extra_dict_epoch = core.extra_dict_epoch.wrapping_add(1);
                    (core.extra_dict_epoch, core.rime.is_some())
                };
                drop(_io_guard);

                // DICT01 + DICT02 + LOCK01: Rebuild maps off-lock; if superseded by drop_extra_dicts,
                // DO NOT call reload_from_disk (only redeploy Rime independently if attached!).
                let swapped = reload_extra_dicts_off_lock(&arc, Some(expected_epoch));
                {
                    let Ok(mut core) = arc.lock() else {
                        return to_c_json(&serde_json::json!({ "ok": false, "error": "核心锁异常" }));
                    };
                    if core.closed {
                        return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
                    }
                    if has_rime && core.rime.is_some() {
                        if let Err(e) = core.deploy_rime_only() {
                            return to_c_json(&serde_json::json!({ "ok": false, "error": e }));
                        }
                    }
                    // DICT03: Populate actual post-swap enabled/loaded_entries/truncated stats!
                    let actually_enabled = core.settings.dict.use_extended_dicts
                        && core.settings.dict.enabled_extra_dicts.iter().any(|x| x == &id);
                    status.enabled = actually_enabled;
                    if actually_enabled && swapped {
                        let (ld, tr) = core
                            .builtin
                            .loaded_extra_stats()
                            .get(&id)
                            .copied()
                            .unwrap_or((0, false));
                        status.loaded_entries = ld;
                        status.truncated = tr || (ld < status.entry_count && ld > 0);
                    } else {
                        status.loaded_entries = 0;
                        status.truncated = false;
                    }
                }
                to_c_json(&serde_json::json!({ "ok": true, "dict": status }))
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
                }
                let existed_before = xingyu_core::extra_dicts::extra_dict_path(&data_dir, &id)
                    .map(|p| p.exists())
                    .unwrap_or(false);
                match xingyu_core::extra_dicts::write_extra_dict_bytes(
                    &data_dir,
                    spec,
                    url,
                    &bytes,
                    entries,
                ) {
                    Ok(status) => to_c_json(&serde_json::json!({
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
        if xingyu_core::extra_dicts::find_extra_dict(&id).is_none() {
            return to_c_json(&serde_json::json!({ "ok": false, "error": format!("不支持的扩展词库 ID: {id}") }));
        }
        // LOCK01 + LOCK02: Serialize file removal under EXTRA_DICT_IO_LOCK and rebuild/drop maps OFF core lock!
        let _io_guard = extra_dict_io_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (data_dir, was_enabled, has_rime) = {
            let Ok(mut core) = arc.lock() else {
                return ptr::null_mut();
            };
            if core.closed {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
            }
            // BAR03: Re-read latest on-disk settings inside settings lock, remove ONLY target dict ID!
            let data_dir_lock = core.data_dir.clone();
            let settings_path = data_dir_lock.join("settings.json");
            let save_res = xingyu_core::settings::with_settings_lock(&data_dir_lock, || -> Result<(bool, Vec<String>), String> {
                let mut disk_s = if settings_path.exists() {
                    let raw = std::fs::read_to_string(&settings_path)
                        .map_err(|e| format!("读取设置文件失败: {e}"))?;
                    serde_json::from_str::<XingYuSettings>(&raw)
                        .map_err(|e| format!("解析设置文件失败: {e}"))?
                } else {
                    let mut base = core.settings.clone();
                    if core.session.is_some() {
                        base.dict.custom_phrases.clear();
                    }
                    base
                };
                let was_en = disk_s.dict.enabled_extra_dicts.iter().any(|x| x == &id);
                disk_s.dict.enabled_extra_dicts.retain(|x| x != &id);
                disk_s.updated_at_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                disk_s
                    .save_atomic(&settings_path)
                    .map_err(|e| format!("保存扩展词库配置失败: {e}"))?;
                Ok((was_en, disk_s.dict.enabled_extra_dicts))
            });
            let was_en = match save_res {
                Ok((w, updated_enabled)) => {
                    core.settings.dict.enabled_extra_dicts = updated_enabled;
                    w
                }
                Err(err_msg) => {
                    return to_c_json(&serde_json::json!({ "ok": false, "error": err_msg }));
                }
            };
            (core.data_dir.clone(), was_en, core.rime.is_some())
        };
        if let Err(e) = xingyu_core::extra_dicts::remove_extra_dict(&data_dir, &id) {
            if was_enabled {
                if let Ok(mut core) = arc.lock() {
                    if !core.closed {
                        let dd = core.data_dir.clone();
                        let sp = dd.join("settings.json");
                        if let Ok(restored_enabled) = xingyu_core::settings::with_settings_lock(&dd, || -> Result<Vec<String>, String> {
                            let mut disk_s = if sp.exists() {
                                let raw = std::fs::read_to_string(&sp).map_err(|e| e.to_string())?;
                                serde_json::from_str::<XingYuSettings>(&raw).map_err(|e| e.to_string())?
                            } else {
                                core.settings.clone()
                            };
                            if !disk_s.dict.enabled_extra_dicts.iter().any(|x| x == &id) {
                                disk_s.dict.enabled_extra_dicts.push(id.clone());
                            }
                            disk_s.save_atomic(&sp).map_err(|e| e.to_string())?;
                            Ok(disk_s.dict.enabled_extra_dicts)
                        }) {
                            core.settings.dict.enabled_extra_dicts = restored_enabled;
                        }
                    }
                }
            }
            return to_c_json(&serde_json::json!({ "ok": false, "error": e }));
        }
        let expected_epoch = {
            let Ok(mut core) = arc.lock() else {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "核心锁异常" }));
            };
            if core.closed {
                return to_c_json(&serde_json::json!({ "ok": false, "error": "引擎已关闭" }));
            }
            core.extra_dict_epoch = core.extra_dict_epoch.wrapping_add(1);
            core.extra_dict_epoch
        };
        drop(_io_guard);

        let reloaded = reload_extra_dicts_off_lock(&arc, Some(expected_epoch));
        if !reloaded {
            // DICT04: If rebuilding remaining extra dicts failed (e.g. another dict unreadable), evict stale maps
            // containing the removed dict and report the reload error instead of silently returning ok!
            let evicted = {
                if let Ok(mut core) = arc.lock() {
                    if !core.closed && core.extra_dict_epoch == expected_epoch {
                        let old = core.builtin.swap_extra_dict_maps(
                            String::new(),
                            HashMap::new(),
                            HashMap::new(),
                            HashMap::new(),
                        );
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
                "error": "词库文件已移除，但重载剩余扩展词库失败，请检查其他词库文件后重试"
            }));
        }
        if has_rime {
            if let Ok(mut core) = arc.lock() {
                if !core.closed && core.rime.is_some() {
                    if let Err(e) = core.deploy_rime_only() {
                        return to_c_json(&serde_json::json!({ "ok": false, "error": e }));
                    }
                }
            }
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

        // Compose "nihao" and verify FF02 rejects predict_commit while composing!
        for b in b"nihao" {
            let _ = take_json(xingyu_process_key(h, *b as c_int, 0));
        }
        let w_fake = CString::new("请问").unwrap();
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

        xingyu_close(h);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
