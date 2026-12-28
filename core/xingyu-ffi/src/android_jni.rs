//! Direct Android JNI bindings compiled into `libxingyu_ffi.so` on `target_os = "android"`.
//! Reuses the exact audited `xingyu-core` handle and JSON contract with zero extra C++ build step.

#![cfg(target_os = "android")]

use crate::{
    XingYuHandle, xingyu_ai_health, xingyu_auth_login, xingyu_auth_logout, xingyu_auth_register,
    xingyu_candidate_action, xingyu_clear_composition, xingyu_close, xingyu_delete_account,
    xingyu_delete_account_for, xingyu_drop_extra_dicts, xingyu_flush_user_freq, xingyu_focus_app,
    xingyu_free_string, xingyu_get_active_prefs_json, xingyu_get_builtin_skins_json,
    xingyu_get_resolved_skin_for_mode_json, xingyu_get_resolved_skin_json, xingyu_get_session_json,
    xingyu_get_settings_json, xingyu_get_snapshot_json, xingyu_install_extra_dict,
    xingyu_list_extra_dicts_json, xingyu_open, xingyu_process_key_ex, xingyu_reload_settings,
    xingyu_remove_extra_dict, xingyu_select_candidate_rev, xingyu_set_ephemeral_mode,
    xingyu_shift_tap, xingyu_sync_now, xingyu_toggle_mode, xingyu_trigger_ai,
    xingyu_update_settings_json,
};
use jni::JNIEnv;
use jni::objects::{JClass, JString};
use jni::sys::{jboolean, jint, jlong, jstring};
use std::ffi::{CStr, CString, c_char};

fn jstr_to_cstring(env: &mut JNIEnv, s: JString) -> CString {
    if s.is_null() {
        return CString::new("").unwrap();
    }
    let rust_s: String = env.get_string(&s).map(|x| x.into()).unwrap_or_default();
    CString::new(rust_s).unwrap_or_else(|_| CString::new("").unwrap())
}

fn cptr_to_jstring(env: &mut JNIEnv, ptr: *mut c_char) -> jstring {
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
    let a = jstr_to_cstring(&mut env, action);
    let sc = jstr_to_cstring(&mut env, schema_id);
    let cd = jstr_to_cstring(&mut env, code);
    let wd = jstr_to_cstring(&mut env, word);
    let nb = jstr_to_cstring(&mut env, neighbor);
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
