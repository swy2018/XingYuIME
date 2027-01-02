#ifndef XINGYU_CORE_H
#define XINGYU_CORE_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct XingYuHandle XingYuHandle;
typedef void (*XingYuWakeCallback)(void* userdata, uint64_t revision);

XingYuHandle* xingyu_open(const char* data_dir_utf8);
XingYuHandle* xingyu_open_ex(const char* data_dir_utf8, int defer_extra_dicts);
int xingyu_set_extra_dicts_suppressed(XingYuHandle* handle, int suppressed);
void xingyu_close(XingYuHandle* handle);
void xingyu_free_string(char* ptr);

int xingyu_attach_rime(
    XingYuHandle* handle,
    const char* dll_path,
    const char* shared_dir,
    const char* user_dir);

int xingyu_reload_settings(XingYuHandle* handle);
int xingyu_clear_composition(XingYuHandle* handle);

int xingyu_set_wake_callback(XingYuHandle* handle, XingYuWakeCallback cb, void* userdata);
int xingyu_set_ephemeral_mode(XingYuHandle* handle, int enabled);
int xingyu_set_mobile_en_composing(XingYuHandle* handle, int enabled);
char* xingyu_ja_input_kana(XingYuHandle* handle, const char* kana_utf8);
char* xingyu_ja_toggle_dakuten(XingYuHandle* handle);
char* xingyu_en_undo_autocorrect(XingYuHandle* handle);
int xingyu_flush_user_freq(XingYuHandle* handle);
char* xingyu_list_extra_dicts_json(XingYuHandle* handle);
char* xingyu_install_extra_dict(XingYuHandle* handle, const char* dict_id);
char* xingyu_download_extra_dict_file(XingYuHandle* handle, const char* dict_id);
char* xingyu_import_custom_dict(XingYuHandle* handle, const char* display_name, const char* file_path);
char* xingyu_stage_custom_dict_file(XingYuHandle* handle, const char* display_name, const char* file_path);
char* xingyu_remove_extra_dict(XingYuHandle* handle, const char* dict_id);
uint64_t xingyu_get_state_revision(XingYuHandle* handle);
char* xingyu_focus_app(XingYuHandle* handle, const char* process_name_utf8);
char* xingyu_set_host_draw_mode(XingYuHandle* handle, int host_draw);
char* xingyu_shift_tap(XingYuHandle* handle);
char* xingyu_ctrl_tap(XingYuHandle* handle);
char* xingyu_toggle_mode(XingYuHandle* handle, unsigned int mode_cmd);
char* xingyu_get_self_evolution_stats_json(XingYuHandle* handle);
char* xingyu_forget_learned_word(XingYuHandle* handle, const char* word_utf8);
char* xingyu_clear_learned_data(XingYuHandle* handle);
int xingyu_get_next_key_weights(XingYuHandle* handle, float* out_weights_26);
char* xingyu_e2ee_sync_now(XingYuHandle* handle, const char* platform);
char* xingyu_e2ee_sync_prepare(XingYuHandle* handle, const char* platform);
char* xingyu_e2ee_sync_prepare_checked(XingYuHandle* handle, const char* platform, uint64_t expected_manual_rev);
char* xingyu_e2ee_sync_execute(uint64_t token);
char* xingyu_e2ee_sync_commit(XingYuHandle* handle, uint64_t token);
void xingyu_e2ee_sync_abort(uint64_t token);
uint64_t xingyu_bump_e2ee_auth_rev(void);
uint64_t xingyu_current_e2ee_auth_rev(void);
char* xingyu_sanitize_evolution_json(const char* json_utf8);
int xingyu_is_sensitive_word(const char* word_utf8);
char* xingyu_sanitize_user_freq_json(const char* json_utf8);
char* xingyu_sanitize_user_bigrams_json(const char* json_utf8);
char* xingyu_reconcile_userdb_triplets_json(
    const char* a_freq_json,
    const char* a_bigrams_json,
    const char* a_evo_json,
    const char* b_freq_json,
    const char* b_bigrams_json,
    const char* b_evo_json,
    int is_manual_restore);
char* xingyu_reconcile_userdb_triplets_many_json(
    const char* sides_json_utf8,
    int manual_restore_from_idx);
char* xingyu_test_e2ee_webdav(XingYuHandle* handle);
char* xingyu_test_e2ee_webdav_checked(XingYuHandle* handle, uint64_t expected_manual_rev);

char* xingyu_process_key(XingYuHandle* handle, int keycode, int mask);
char* xingyu_process_key_ex(XingYuHandle* handle, int keycode, int mask, int sensitive);
char* xingyu_select_candidate(XingYuHandle* handle, int index);
char* xingyu_select_candidate_rev(XingYuHandle* handle, int index, uint64_t expected_revision);
char* xingyu_get_snapshot_json(XingYuHandle* handle);
char* xingyu_candidate_action(
    XingYuHandle* handle,
    const char* action,
    const char* schema_id,
    const char* code,
    const char* word,
    int from_pos,
    const char* neighbor_word);

char* xingyu_get_settings_json(XingYuHandle* handle);
char* xingyu_get_resolved_skin_json(XingYuHandle* handle);
char* xingyu_get_resolved_skin_for_mode_json(XingYuHandle* handle, int system_is_dark);
int xingyu_drop_extra_dicts(XingYuHandle* handle);
char* xingyu_get_builtin_skins_json(void);
int xingyu_update_settings_json(XingYuHandle* handle, const char* json_utf8);
int xingyu_validate_settings_json(const char* json_utf8);
int xingyu_validate_json_object_no_dup_keys(const char* json_utf8);
char* xingyu_canonical_syncable_settings_json(const char* json_utf8);
char* xingyu_icloud_decode_userfreq_blob_json(const char* raw_json_utf8);
char* xingyu_icloud_encode_userfreq_envelope_json(
    const char* freq_json_utf8,
    const char* evo_json_utf8,
    int64_t fallback_updated_at_ms,
    int max_cloud_entries,
    int max_payload_bytes);
char* xingyu_active_profile_info_json(XingYuHandle* handle);
char* xingyu_get_active_prefs_json(XingYuHandle* handle);
int xingyu_import_legacy_rime_prefs(XingYuHandle* handle, const char* rime_dir);
char* xingyu_export_personal_backup_json(XingYuHandle* handle, const char* platform);
char* xingyu_import_personal_backup_json(XingYuHandle* handle, const char* json_utf8, int replace_settings);

char* xingyu_trigger_ai(XingYuHandle* handle, const char* context_utf8);
char* xingyu_ai_health(XingYuHandle* handle);
char* xingyu_local_ai_status_json(XingYuHandle* handle);
char* xingyu_local_ai_deploy_json(
    XingYuHandle* handle,
    const char* model_id,
    const char* mirror_mode,
    const char* gpu_mode);
int xingyu_local_ai_cancel(void);
char* xingyu_local_ai_stop_json(XingYuHandle* handle);
char* xingyu_local_ai_delete_model_json(XingYuHandle* handle, const char* model_id);
char* xingyu_local_ai_uninstall_runtime_json(XingYuHandle* handle);
char* xingyu_local_ai_quick_test_json(XingYuHandle* handle, const char* sample_input);
char* xingyu_voice_status_json(XingYuHandle* handle);
char* xingyu_voice_deploy_model_json(
    XingYuHandle* handle,
    const char* model_id,
    const char* download_source,
    const char* gpu_mode);
int xingyu_voice_cancel_download(uint64_t expected_task_id);
char* xingyu_voice_delete_model_json(XingYuHandle* handle, const char* model_id);
char* xingyu_voice_uninstall_runtime_json(XingYuHandle* handle);
char* xingyu_voice_stop_server_json(XingYuHandle* handle);
char* xingyu_voice_start_capture_json(
    XingYuHandle* handle,
    const char* track,
    const char* active_lang_hint,
    int is_traditional);
char* xingyu_voice_stop_and_transcribe_json(XingYuHandle* handle);
char* xingyu_voice_stop_and_transcribe_capture_json(XingYuHandle* handle, uint64_t expected_capture_id);
int xingyu_voice_cancel_capture_for_handle(XingYuHandle* handle, uint64_t expected_capture_id);
int xingyu_voice_cancel_capture(void);
char* xingyu_voice_poll_hud_json(void);
char* xingyu_voice_set_variant_override_json(const char* variant);
char* xingyu_voice_transcribe_pcm16_json(
    XingYuHandle* handle,
    const int16_t* pcm_ptr,
    int sample_count,
    int sample_rate,
    const char* track,
    const char* active_lang_hint,
    int is_traditional);
char* xingyu_voice_finalize_transcript_json(
    XingYuHandle* handle,
    const char* raw_text,
    const char* api_lang,
    const int16_t* pcm_ptr,
    int sample_count,
    const char* track,
    const char* active_lang_hint,
    int is_traditional);
char* xingyu_voice_start_lan_relay_json(XingYuHandle* handle);
char* xingyu_voice_stop_lan_relay_json(XingYuHandle* handle);
char* xingyu_auto_update_status_json(XingYuHandle* handle);
int xingyu_record_app_update_checked(XingYuHandle* handle);
char* xingyu_update_installed_extra_dicts_json(
    XingYuHandle* handle,
    const char* only_ids_csv);
char* xingyu_cleanup_legacy_mobile_ai_models_json(XingYuHandle* handle);
char* xingyu_update_installed_models_json(XingYuHandle* handle);
char* xingyu_check_windows_update_if_due_json(
    XingYuHandle* handle,
    const char* current_version);
char* xingyu_sync_now(XingYuHandle* handle);
char* xingyu_get_session_json(XingYuHandle* handle);
char* xingyu_auth_register(
    XingYuHandle* handle,
    const char* server_url,
    const char* username,
    const char* email,
    const char* password,
    const char* device_name,
    const char* platform);
char* xingyu_auth_login(
    XingYuHandle* handle,
    const char* server_url,
    const char* identifier,
    const char* password,
    const char* device_name,
    const char* platform);
int xingyu_auth_logout(XingYuHandle* handle);
char* xingyu_delete_account(XingYuHandle* handle);
char* xingyu_delete_account_for(
    XingYuHandle* handle,
    const char* expected_user_id,
    const char* expected_server_url);

void xingyu_warmup_static_models(void);

#ifdef __cplusplus
}
#endif

#endif // XINGYU_CORE_H
