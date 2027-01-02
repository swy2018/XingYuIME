//! Direct Android JNI bindings compiled into `libxingyu_ffi.so` on `target_os = "android"`.
//! Reuses the exact audited `xingyu-core` handle and JSON contract with zero extra C++ build step.

#![cfg(target_os = "android")]

use crate::{
    XingYuHandle, xingyu_ai_health, xingyu_auth_login, xingyu_auth_logout, xingyu_auth_register,
    xingyu_candidate_action, xingyu_clear_composition, xingyu_clear_learned_data, xingyu_close,
    xingyu_delete_account, xingyu_delete_account_for, xingyu_drop_extra_dicts,
    xingyu_e2ee_sync_now, xingyu_export_personal_backup_json, xingyu_flush_user_freq,
    xingyu_focus_app, xingyu_forget_learned_word, xingyu_free_string, xingyu_get_active_prefs_json,
    xingyu_get_builtin_skins_json, xingyu_get_next_key_weights,
    xingyu_get_resolved_skin_for_mode_json, xingyu_get_resolved_skin_json,
    xingyu_get_self_evolution_stats_json, xingyu_get_session_json, xingyu_get_settings_json,
    xingyu_get_snapshot_json, xingyu_import_custom_dict, xingyu_import_personal_backup_json,
    xingyu_install_extra_dict, xingyu_list_extra_dicts_json, xingyu_open, xingyu_process_key_ex,
    xingyu_reload_settings, xingyu_remove_extra_dict, xingyu_select_candidate_rev,
    xingyu_en_undo_autocorrect, xingyu_ja_input_kana, xingyu_ja_toggle_dakuten,
    xingyu_set_ephemeral_mode, xingyu_set_mobile_en_composing, xingyu_shift_tap, xingyu_sync_now,
    xingyu_test_e2ee_webdav,
    xingyu_toggle_mode, xingyu_trigger_ai, xingyu_update_settings_json,
};
use jni::JNIEnv;
use jni::objects::{JClass, JShortArray, JString};
use jni::sys::{jboolean, jint, jlong, jstring};
use std::ffi::{CStr, CString, c_char};

fn jstr_to_cstring(env: &mut JNIEnv, s: JString) -> CString {
    if s.is_null() {
        return CString::new("").unwrap();
    }
    let rust_s: String = env.get_string(&s).map(|x| x.into()).unwrap_or_default();
    CString::new(rust_s).unwrap_or_else(|_| CString::new("").unwrap())
}

// AND13b-3: Strict JNI UTF-16 string conversion via GetStringLength + GetStringRegion!
// Handles ALL valid UTF-16 including surrogate pairs (Emoji / CJK Ext B-G) identically on Android ART
// and Hotspot, cannot leak native buffers, and strictly rejects null JString, pending JNI exceptions,
// embedded NUL (0x0000), and lone UTF-16 surrogates with ZERO lossy fallback!
fn try_jstr_to_cstring(env: &mut JNIEnv, s: JString) -> Result<CString, ()> {
    if s.is_null() {
        return Err(());
    }
    if env.exception_check().unwrap_or(true) {
        return Err(());
    }
    let raw_env = env.get_raw();
    if raw_env.is_null() {
        return Err(());
    }
    let vtbl = unsafe { *raw_env };
    if vtbl.is_null() {
        return Err(());
    }
    let get_len = unsafe { (*vtbl).GetStringLength.ok_or(())? };
    let get_region = unsafe { (*vtbl).GetStringRegion.ok_or(())? };

    let len = unsafe { get_len(raw_env, s.as_raw()) };
    if env.exception_check().unwrap_or(true) || len < 0 || len > 1_048_576 {
        return Err(());
    }
    if len == 0 {
        return Ok(CString::new("").unwrap());
    }
    let mut buf = vec![0u16; len as usize];
    unsafe { get_region(raw_env, s.as_raw(), 0, len, buf.as_mut_ptr()) };
    if env.exception_check().unwrap_or(true) {
        return Err(());
    }
    let mut out = String::with_capacity(buf.len());
    for ch_res in std::char::decode_utf16(buf.iter().copied()) {
        let ch = ch_res.map_err(|_| ())?;
        if ch == '\0' {
            return Err(());
        }
        out.push(ch);
    }
    CString::new(out).map_err(|_| ())
}

fn cptr_to_jstring(env: &mut JNIEnv, ptr: *mut c_char) -> jstring {
    if env.exception_check().unwrap_or(true) {
        if !ptr.is_null() {
            xingyu_free_string(ptr);
        }
        return std::ptr::null_mut();
    }
    if ptr.is_null() {
        return env
            .new_string("{}")
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut());
    }
    let owned = unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned();
    xingyu_free_string(ptr);
    env.new_string(owned)
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_open(
    mut env: JNIEnv,
    _cls: JClass,
    data_dir: JString,
) -> jlong {
    let cs = jstr_to_cstring(&mut env, data_dir);
    xingyu_open(cs.as_ptr()) as jlong
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_warmupStaticModels(
    _env: JNIEnv,
    _cls: JClass,
) {
    crate::xingyu_warmup_static_models();
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_close(
    _env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) {
    if handle != 0 {
        xingyu_close(handle as *mut XingYuHandle);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_processKey(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    keycode: jint,
    mask: jint,
    sensitive: jboolean,
) -> jstring {
    let ptr = xingyu_process_key_ex(
        handle as *mut XingYuHandle,
        keycode,
        mask,
        if sensitive != 0 { 1 } else { 0 },
    );
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_selectCandidate(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    index: jint,
    expected_rev: jlong,
) -> jstring {
    let ptr = xingyu_select_candidate_rev(
        handle as *mut XingYuHandle,
        index,
        expected_rev.max(0) as u64,
    );
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_shiftTap(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let ptr = xingyu_shift_tap(handle as *mut XingYuHandle);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_toggleMode(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    cmd: jint,
) -> jstring {
    let ptr = xingyu_toggle_mode(handle as *mut XingYuHandle, cmd.max(0) as u32);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_focusApp(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    pkg_name: JString,
) -> jstring {
    let cs = jstr_to_cstring(&mut env, pkg_name);
    let ptr = xingyu_focus_app(handle as *mut XingYuHandle, cs.as_ptr());
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_clearComposition(
    _env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jint {
    xingyu_clear_composition(handle as *mut XingYuHandle)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_getSnapshotJson(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let ptr = xingyu_get_snapshot_json(handle as *mut XingYuHandle);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_candidateAction(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    action: JString,
    schema_id: JString,
    code: JString,
    word: JString,
    from_pos: jint,
    neighbor: JString,
) -> jstring {
    // AND13b-3: Short-circuit on first conversion failure so no subsequent JNI call runs with a pending exception!
    let parsed = (|| -> Result<(CString, CString, CString, CString, CString), ()> {
        let a = try_jstr_to_cstring(&mut env, action)?;
        let sc = try_jstr_to_cstring(&mut env, schema_id)?;
        let cd = try_jstr_to_cstring(&mut env, code)?;
        let wd = try_jstr_to_cstring(&mut env, word)?;
        let nb = try_jstr_to_cstring(&mut env, neighbor)?;
        Ok((a, sc, cd, wd, nb))
    })();
    let Ok((a, sc, cd, wd, nb)) = parsed else {
        if env.exception_check().unwrap_or(true) {
            return std::ptr::null_mut();
        }
        return env
            .new_string(r#"{"ok":false,"error":"invalid_jni_string"}"#)
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut());
    };
    let ptr = xingyu_candidate_action(
        handle as *mut XingYuHandle,
        a.as_ptr(),
        sc.as_ptr(),
        cd.as_ptr(),
        wd.as_ptr(),
        from_pos,
        nb.as_ptr(),
    );
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_getSettingsJson(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let ptr = xingyu_get_settings_json(handle as *mut XingYuHandle);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_getResolvedSkinJson(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let ptr = xingyu_get_resolved_skin_json(handle as *mut XingYuHandle);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_getResolvedSkinForModeJson(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    system_is_dark: jboolean,
) -> jstring {
    let ptr = xingyu_get_resolved_skin_for_mode_json(
        handle as *mut XingYuHandle,
        if system_is_dark != 0 { 1 } else { 0 },
    );
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_dropExtraDicts(
    _env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jint {
    xingyu_drop_extra_dicts(handle as *mut XingYuHandle)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_getBuiltinSkinsJson(
    mut env: JNIEnv,
    _cls: JClass,
) -> jstring {
    let ptr = xingyu_get_builtin_skins_json();
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_getSessionJson(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let ptr = xingyu_get_session_json(handle as *mut XingYuHandle);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_updateSettingsJson(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    json: JString,
) -> jint {
    let cs = jstr_to_cstring(&mut env, json);
    xingyu_update_settings_json(handle as *mut XingYuHandle, cs.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_reloadSettings(
    _env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jint {
    xingyu_reload_settings(handle as *mut XingYuHandle)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_getActivePrefsJson(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let ptr = xingyu_get_active_prefs_json(handle as *mut XingYuHandle);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_triggerAi(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    context: JString,
) -> jstring {
    let cs = jstr_to_cstring(&mut env, context);
    let ptr = xingyu_trigger_ai(handle as *mut XingYuHandle, cs.as_ptr());
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_aiHealth(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let ptr = xingyu_ai_health(handle as *mut XingYuHandle);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_syncNow(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let ptr = xingyu_sync_now(handle as *mut XingYuHandle);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_authRegister(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    server_url: JString,
    username: JString,
    email: JString,
    password: JString,
    device_name: JString,
) -> jstring {
    let u = jstr_to_cstring(&mut env, server_url);
    let n = jstr_to_cstring(&mut env, username);
    let e = jstr_to_cstring(&mut env, email);
    let p = jstr_to_cstring(&mut env, password);
    let d = jstr_to_cstring(&mut env, device_name);
    let plat = CString::new("android").unwrap();
    let ptr = xingyu_auth_register(
        handle as *mut XingYuHandle,
        u.as_ptr(),
        n.as_ptr(),
        e.as_ptr(),
        p.as_ptr(),
        d.as_ptr(),
        plat.as_ptr(),
    );
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_authLogin(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    server_url: JString,
    identifier: JString,
    password: JString,
    device_name: JString,
) -> jstring {
    let u = jstr_to_cstring(&mut env, server_url);
    let id = jstr_to_cstring(&mut env, identifier);
    let p = jstr_to_cstring(&mut env, password);
    let d = jstr_to_cstring(&mut env, device_name);
    let plat = CString::new("android").unwrap();
    let ptr = xingyu_auth_login(
        handle as *mut XingYuHandle,
        u.as_ptr(),
        id.as_ptr(),
        p.as_ptr(),
        d.as_ptr(),
        plat.as_ptr(),
    );
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_authLogout(
    _env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jint {
    xingyu_auth_logout(handle as *mut XingYuHandle)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_setEphemeralMode(
    _env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    enabled: jboolean,
) -> jint {
    xingyu_set_ephemeral_mode(handle as *mut XingYuHandle, if enabled != 0 { 1 } else { 0 })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_deleteAccount(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let ptr = xingyu_delete_account(handle as *mut XingYuHandle);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_deleteAccountFor(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    expected_user_id: JString,
    expected_server_url: JString,
) -> jstring {
    let uid = jstr_to_cstring(&mut env, expected_user_id);
    let srv = jstr_to_cstring(&mut env, expected_server_url);
    let ptr = xingyu_delete_account_for(handle as *mut XingYuHandle, uid.as_ptr(), srv.as_ptr());
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_flushUserFreq(
    _env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jint {
    xingyu_flush_user_freq(handle as *mut XingYuHandle)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_listExtraDictsJson(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let ptr = xingyu_list_extra_dicts_json(handle as *mut XingYuHandle);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_installExtraDict(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    dict_id: JString,
) -> jstring {
    let id = jstr_to_cstring(&mut env, dict_id);
    let ptr = xingyu_install_extra_dict(handle as *mut XingYuHandle, id.as_ptr());
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_removeExtraDict(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    dict_id: JString,
) -> jstring {
    let id = jstr_to_cstring(&mut env, dict_id);
    let ptr = xingyu_remove_extra_dict(handle as *mut XingYuHandle, id.as_ptr());
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_importCustomDict(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    display_name: JString,
    file_path: JString,
) -> jstring {
    let name = jstr_to_cstring(&mut env, display_name);
    let path = jstr_to_cstring(&mut env, file_path);
    let ptr = xingyu_import_custom_dict(handle as *mut XingYuHandle, name.as_ptr(), path.as_ptr());
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_exportPersonalBackupJson(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let plat = CString::new("android").unwrap();
    let ptr = xingyu_export_personal_backup_json(handle as *mut XingYuHandle, plat.as_ptr());
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_importPersonalBackupJson(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    json_str: JString,
    replace_settings: jboolean,
) -> jstring {
    let raw = jstr_to_cstring(&mut env, json_str);
    let ptr = xingyu_import_personal_backup_json(
        handle as *mut XingYuHandle,
        raw.as_ptr(),
        if replace_settings != 0 { 1 } else { 0 },
    );
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_getSelfEvolutionStatsJson(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let ptr = xingyu_get_self_evolution_stats_json(handle as *mut XingYuHandle);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_forgetLearnedWord(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    word: JString,
) -> jstring {
    let w = jstr_to_cstring(&mut env, word);
    let ptr = xingyu_forget_learned_word(handle as *mut XingYuHandle, w.as_ptr());
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_clearLearnedData(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let ptr = xingyu_clear_learned_data(handle as *mut XingYuHandle);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_setMobileEnComposing(
    _env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    enabled: jboolean,
) -> jint {
    xingyu_set_mobile_en_composing(handle as *mut XingYuHandle, if enabled != 0 { 1 } else { 0 })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_jaInputKana(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    kana: JString,
) -> jstring {
    // JNI01: Use exception-safe try_jstr_to_cstring so pending JNI exceptions never abort ART inside NewStringUTF!
    let Ok(k) = try_jstr_to_cstring(&mut env, kana) else {
        return std::ptr::null_mut();
    };
    let ptr = xingyu_ja_input_kana(handle as *mut XingYuHandle, k.as_ptr());
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_jaToggleDakuten(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let ptr = xingyu_ja_toggle_dakuten(handle as *mut XingYuHandle);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_enUndoAutocorrect(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let ptr = xingyu_en_undo_autocorrect(handle as *mut XingYuHandle);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_getNextKeyWeights(
    env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jni::sys::jfloatArray {
    let mut buf = [0.5f32; 26];
    let _ = xingyu_get_next_key_weights(handle as *mut XingYuHandle, buf.as_mut_ptr());
    match env.new_float_array(26) {
        Ok(arr) => {
            let _ = env.set_float_array_region(&arr, 0, &buf);
            arr.into_raw()
        }
        Err(_) => std::ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_e2eeSyncNow(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let plat = CString::new("android").unwrap();
    let ptr = xingyu_e2ee_sync_now(handle as *mut XingYuHandle, plat.as_ptr());
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_testE2eeWebdav(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let ptr = xingyu_test_e2ee_webdav(handle as *mut XingYuHandle);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_testE2eeWebdavChecked(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    expected_manual_rev: jlong,
) -> jstring {
    let ptr = crate::xingyu_test_e2ee_webdav_checked(handle as *mut XingYuHandle, expected_manual_rev as u64);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_bumpE2eeAuthRev(
    _env: JNIEnv,
    _cls: JClass,
) -> jlong {
    crate::xingyu_bump_e2ee_auth_rev() as jlong
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_currentE2eeAuthRev(
    _env: JNIEnv,
    _cls: JClass,
) -> jlong {
    crate::xingyu_current_e2ee_auth_rev() as jlong
}

// R5-05 + R6-02: 3-phase E2EE JNI bindings so Phase 1 (prepare) and Phase 3 (commit) stay serialized on `coreIo`
// while Phase 2 (slow Argon2id + network I/O) runs off `coreIo` on `e2eeNetExecutor`!
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_e2eeSyncPrepare(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let plat = CString::new("android").unwrap();
    let ptr = crate::xingyu_e2ee_sync_prepare(handle as *mut XingYuHandle, plat.as_ptr());
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_e2eeSyncPrepareChecked(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    expected_manual_rev: jlong,
) -> jstring {
    let plat = CString::new("android").unwrap();
    let ptr = crate::xingyu_e2ee_sync_prepare_checked(
        handle as *mut XingYuHandle,
        plat.as_ptr(),
        expected_manual_rev as u64,
    );
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_e2eeSyncExecute(
    mut env: JNIEnv,
    _cls: JClass,
    token: jlong,
) -> jstring {
    let ptr = crate::xingyu_e2ee_sync_execute(token as u64);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_e2eeSyncCommit(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    token: jlong,
) -> jstring {
    let ptr = crate::xingyu_e2ee_sync_commit(handle as *mut XingYuHandle, token as u64);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_e2eeSyncAbort(
    _env: JNIEnv,
    _cls: JClass,
    token: jlong,
) {
    crate::xingyu_e2ee_sync_abort(token as u64);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_voiceStatusJson(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let ptr = crate::xingyu_voice_status_json(handle as *mut XingYuHandle);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_voiceDeployModelJson(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    model_id: JString,
    download_source: JString,
) -> jstring {
    let mid = jstr_to_cstring(&mut env, model_id);
    let src = jstr_to_cstring(&mut env, download_source);
    let gm = CString::new("cpu").unwrap();
    let ptr = crate::xingyu_voice_deploy_model_json(
        handle as *mut XingYuHandle,
        mid.as_ptr(),
        src.as_ptr(),
        gm.as_ptr(),
    );
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_voiceCancelDownload(
    _env: JNIEnv,
    _cls: JClass,
    task_id: jlong,
) -> jint {
    crate::xingyu_voice_cancel_download(task_id.max(0) as u64) as jint
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_voiceDeleteModelJson(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    model_id: JString,
) -> jstring {
    let mid = jstr_to_cstring(&mut env, model_id);
    let ptr = crate::xingyu_voice_delete_model_json(handle as *mut XingYuHandle, mid.as_ptr());
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_voiceSetVariantOverrideJson(
    mut env: JNIEnv,
    _cls: JClass,
    variant: JString,
) -> jstring {
    let v = jstr_to_cstring(&mut env, variant);
    let ptr = crate::xingyu_voice_set_variant_override_json(v.as_ptr());
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_voiceTranscribePcm16Json(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    pcm16: JShortArray,
    sample_rate: jint,
    track: JString,
    active_lang_hint: JString,
    is_traditional: jboolean,
) -> jstring {
    let t = jstr_to_cstring(&mut env, track);
    let lang = jstr_to_cstring(&mut env, active_lang_hint);
    let mut samples: Vec<i16> = Vec::new();
    if !pcm16.is_null() {
        if let Ok(len) = env.get_array_length(&pcm16) {
            if len > 0 {
                samples.resize(len as usize, 0);
                let _ = env.get_short_array_region(&pcm16, 0, &mut samples);
            }
        }
    }
    let ptr = crate::xingyu_voice_transcribe_pcm16_json(
        handle as *mut XingYuHandle,
        samples.as_ptr(),
        samples.len() as i32,
        sample_rate as i32,
        t.as_ptr(),
        lang.as_ptr(),
        if is_traditional != 0 { 1 } else { 0 },
    );
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_voiceFinalizeTranscriptJson(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    raw_text: JString,
    api_lang: JString,
    pcm16: JShortArray,
    track: JString,
    active_lang_hint: JString,
    is_traditional: jboolean,
) -> jstring {
    let raw = jstr_to_cstring(&mut env, raw_text);
    let al = jstr_to_cstring(&mut env, api_lang);
    let t = jstr_to_cstring(&mut env, track);
    let hint = jstr_to_cstring(&mut env, active_lang_hint);
    let mut samples: Vec<i16> = Vec::new();
    if !pcm16.is_null() {
        if let Ok(len) = env.get_array_length(&pcm16) {
            if len > 0 {
                samples.resize(len as usize, 0);
                let _ = env.get_short_array_region(&pcm16, 0, &mut samples);
            }
        }
    }
    let ptr = crate::xingyu_voice_finalize_transcript_json(
        handle as *mut XingYuHandle,
        raw.as_ptr(),
        al.as_ptr(),
        samples.as_ptr(),
        samples.len() as i32,
        t.as_ptr(),
        hint.as_ptr(),
        if is_traditional != 0 { 1 } else { 0 },
    );
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_autoUpdateStatusJson(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let ptr = crate::xingyu_auto_update_status_json(handle as *mut XingYuHandle);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_recordAppUpdateChecked(
    _env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jint {
    crate::xingyu_record_app_update_checked(handle as *mut XingYuHandle) as jint
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_updateInstalledExtraDictsJson(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
    only_ids_csv: JString,
) -> jstring {
    let csv = jstr_to_cstring(&mut env, only_ids_csv);
    let ptr = crate::xingyu_update_installed_extra_dicts_json(
        handle as *mut XingYuHandle,
        csv.as_ptr(),
    );
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_updateInstalledModelsJson(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let ptr = crate::xingyu_update_installed_models_json(handle as *mut XingYuHandle);
    cptr_to_jstring(&mut env, ptr)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xingyuime_android_XingYuNative_cleanupLegacyMobileAiModelsJson(
    mut env: JNIEnv,
    _cls: JClass,
    handle: jlong,
) -> jstring {
    let ptr = crate::xingyu_cleanup_legacy_mobile_ai_models_json(handle as *mut XingYuHandle);
    cptr_to_jstring(&mut env, ptr)
}
