//! Unified Scheduled & Manual Updater for Extra Dictionaries, Optional Models, and App Update Scheduling.
//!
//! Schedule policy (all user-toggleable in `XingYuSettings::advanced`):
//! - Software self-update check: every 8 hours by default (`auto_update_app`, `app_update_interval_hours = 8`;
//!   strictly disabled on iOS where App Store handles app binary delivery).
//! - Installed official extra dictionaries: daily (24h, `auto_update_dicts`) + manual one-click update
//!   with disk-hash-verified HTTP `If-None-Match` ETag + normalized SHA-256 deduplication and transactional commit.
//! - Installed optional Local AI & Track B Voice models (+ runtimes): daily (24h, `auto_update_models`)
//!   + manual one-click artifact-only verification/repair against pinned catalog SHA-256 digests and manifests
//!   (never cold-spawns or kills live `llama-server` daemons or rotates ports/tokens; on mobile verifies built-in Track A).

use crate::extra_dicts::{
    self, extra_dict_path, find_extra_dict, list_extra_dicts, ConditionalDictDownload,
};
use crate::local_ai::{self, LOCAL_AI_CATALOG};
use crate::schema_compiler::Sha256Hasher;
use crate::settings::{self, atomic_write_bytes, XingYuSettings};
use crate::voice_asr::{self, VoiceEngineKind, VoiceTrack, VOICE_MODEL_CATALOG};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_APP_UPDATE_INTERVAL_HOURS: u32 = 8;
pub const DAILY_ASSET_UPDATE_INTERVAL_MS: i64 = 24 * 3_600 * 1000;
const STATE_FILENAME: &str = "auto_update_state.json";
const STATE_LOCK_FILENAME: &str = ".xingyu_auto_update.lock";
const MAX_STATE_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AutoUpdateState {
    pub last_app_check_ms: i64,
    pub last_dict_update_ms: i64,
    pub last_model_update_ms: i64,
    pub last_dict_summary: String,
    pub last_model_summary: String,
    pub dict_etags: HashMap<String, String>,
    pub dict_hashes: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoUpdateStatusView {
    pub app_supported: bool,
    pub auto_update_app: bool,
    pub app_update_interval_hours: u32,
    pub auto_update_dicts: bool,
    pub auto_update_models: bool,
    pub app_due: bool,
    pub dicts_due: bool,
    pub models_due: bool,
    pub state: AutoUpdateState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetUpdateProgress {
    pub kind: String, // "dicts" | "models"
    pub current_index: usize,
    pub total: usize,
    pub current_name: String,
    pub percent: f32,
    pub stage: String, // "checking" | "updating" | "done" | "error"
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetUpdateReport {
    pub kind: String, // "dicts" | "models"
    pub checked: usize,
    pub updated: usize,
    pub up_to_date: usize,
    pub failed: usize,
    pub updated_ids: Vec<String>,
    pub errors: Vec<String>,
    pub summary: String,
    pub checked_at_ms: i64,
}

static DICT_TASK_RUNNING: AtomicBool = AtomicBool::new(false);
static MODEL_TASK_RUNNING: AtomicBool = AtomicBool::new(false);

struct AtomicTaskGuard(&'static AtomicBool);
impl AtomicTaskGuard {
    fn try_acquire(flag: &'static AtomicBool, busy_msg: &str) -> Result<Self, String> {
        if flag
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(busy_msg.to_string());
        }
        Ok(Self(flag))
    }
}
impl Drop for AtomicTaskGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

pub fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

fn state_path(data_dir: &Path) -> PathBuf {
    data_dir.join(STATE_FILENAME)
}

fn load_auto_update_state_unlocked(data_dir: &Path) -> AutoUpdateState {
    let p = state_path(data_dir);
    let Ok(bytes) = extra_dicts::read_file_bounded(&p, MAX_STATE_BYTES) else {
        return AutoUpdateState::default();
    };
    serde_json::from_slice::<AutoUpdateState>(&bytes).unwrap_or_default()
}

pub fn load_auto_update_state(data_dir: &Path) -> AutoUpdateState {
    load_auto_update_state_unlocked(data_dir)
}

/// UP01 / B09: Cross-process locked read-modify-write merging ONLY the caller's mutated fields so
/// concurrent app/dict/model updaters across `XingYuServer` and `xingyu-studio` never clobber each other!
fn mutate_auto_update_state<F>(data_dir: &Path, mutate: F) -> Result<AutoUpdateState, String>
where
    F: FnOnce(&mut AutoUpdateState),
{
    fs::create_dir_all(data_dir).map_err(|e| format!("创建更新状态目录失败: {e}"))?;
    let _lock = local_ai::acquire_blocking_dir_lock(&data_dir.join(STATE_LOCK_FILENAME))?;
    let mut st = load_auto_update_state_unlocked(data_dir);
    mutate(&mut st);
    let bytes = serde_json::to_vec_pretty(&st).map_err(|e| format!("序列化更新状态失败: {e}"))?;
    atomic_write_bytes(&state_path(data_dir), &bytes)
        .map_err(|e| format!("保存更新状态失败: {e}"))?;
    Ok(st)
}

pub fn save_auto_update_state(data_dir: &Path, st: &AutoUpdateState) -> Result<(), String> {
    let cloned = st.clone();
    mutate_auto_update_state(data_dir, |cur| {
        *cur = cloned;
    })?;
    Ok(())
}

pub fn is_app_update_supported() -> bool {
    !cfg!(target_os = "ios")
}

pub fn is_app_update_due(state: &AutoUpdateState, settings: &XingYuSettings, now_ms: i64) -> bool {
    if !is_app_update_supported() || !settings.advanced.auto_update_app {
        return false;
    }
    let hours = settings.advanced.app_update_interval_hours.clamp(1, 168) as i64;
    let interval_ms = hours.saturating_mul(3_600 * 1000);
    state.last_app_check_ms <= 0 || now_ms.saturating_sub(state.last_app_check_ms) >= interval_ms
}

pub fn is_dict_update_due(state: &AutoUpdateState, settings: &XingYuSettings, now_ms: i64) -> bool {
    if !settings.advanced.auto_update_dicts {
        return false;
    }
    state.last_dict_update_ms <= 0
        || now_ms.saturating_sub(state.last_dict_update_ms) >= DAILY_ASSET_UPDATE_INTERVAL_MS
}

pub fn is_model_update_due(state: &AutoUpdateState, settings: &XingYuSettings, now_ms: i64) -> bool {
    // iOS has no local voice/AI model downloads; Windows, macOS, and Android verify/repair installed models daily.
    if cfg!(target_os = "ios") {
        return false;
    }
    if !settings.advanced.auto_update_models {
        return false;
    }
    state.last_model_update_ms <= 0
        || now_ms.saturating_sub(state.last_model_update_ms) >= DAILY_ASSET_UPDATE_INTERVAL_MS
}

pub fn inspect_auto_update_status(data_dir: &Path, settings: &XingYuSettings) -> AutoUpdateStatusView {
    let st = load_auto_update_state(data_dir);
    let now = now_epoch_ms();
    let models_supported = !cfg!(target_os = "ios");
    AutoUpdateStatusView {
        app_supported: is_app_update_supported(),
        auto_update_app: is_app_update_supported() && settings.advanced.auto_update_app,
        app_update_interval_hours: settings.advanced.app_update_interval_hours.clamp(1, 168),
        auto_update_dicts: settings.advanced.auto_update_dicts,
        auto_update_models: models_supported && settings.advanced.auto_update_models,
        app_due: is_app_update_due(&st, settings, now),
        dicts_due: is_dict_update_due(&st, settings, now),
        models_due: is_model_update_due(&st, settings, now),
        state: st,
    }
}

pub fn record_app_update_checked(data_dir: &Path) -> Result<AutoUpdateState, String> {
    let now = now_epoch_ms();
    mutate_auto_update_state(data_dir, |st| {
        st.last_app_check_ms = now;
    })
}

fn sha256_bytes_hex(bytes: &[u8]) -> String {
    let mut h = Sha256Hasher::new();
    h.update(bytes);
    h.finalize_hex()
}

fn sha256_file_hex(path: &Path) -> Option<String> {
    let mut f = fs::File::open(path).ok()?;
    let mut h = Sha256Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(h.finalize_hex())
}

/// Checks & updates currently installed official extra dictionaries (custom user imports are untouched).
/// - UP01/B09: Serialized with per-kind mutex + field-level cross-process state merge (never clobbers app/model timestamps).
/// - UP02/B08: Re-verifies inside `settings::with_settings_lock` that each dict is STILL installed before committing bytes.
/// - UP03/B08: Only sends `If-None-Match` ETag when live on-disk SHA-256 matches saved `dict_hashes`, and compares
///   strictly against live on-disk SHA-256 so corrupted/truncated local files are always repaired!
pub async fn update_installed_extra_dicts_async<F>(
    data_dir: &Path,
    settings: &XingYuSettings,
    only_ids: Option<&[String]>,
    mut on_progress: F,
) -> Result<AssetUpdateReport, String>
where
    F: FnMut(AssetUpdateProgress),
{
    let _in_proc_guard =
        AtomicTaskGuard::try_acquire(&DICT_TASK_RUNNING, "已有扩展词库更新任务正在运行，请稍候")?;

    let filter_set: Option<std::collections::HashSet<&str>> = only_ids
        .filter(|ids| !ids.is_empty())
        .map(|ids| ids.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect());
    let installed: Vec<_> = list_extra_dicts(
        data_dir,
        settings.dict.use_extended_dicts,
        &settings.dict.enabled_extra_dicts,
    )
    .into_iter()
    .filter(|d| {
        d.installed
            && !d.is_custom
            && find_extra_dict(&d.id).is_some()
            && filter_set
                .as_ref()
                .map(|set| set.contains(d.id.as_str()))
                .unwrap_or(true)
    })
    .collect();

    let initial_st = load_auto_update_state(data_dir);
    let now = now_epoch_ms();
    let is_full_sweep = filter_set.is_none();
    if installed.is_empty() {
        let summary = if is_full_sweep {
            "当前未安装任何官方扩展词库，无需更新".to_string()
        } else {
            "所选词库中没有已安装的官方扩展词库可更新".to_string()
        };
        let summary_c = summary.clone();
        let _ = mutate_auto_update_state(data_dir, |st| {
            if is_full_sweep {
                st.last_dict_update_ms = now;
            }
            st.last_dict_summary = summary_c;
        });
        on_progress(AssetUpdateProgress {
            kind: "dicts".to_string(),
            current_index: 0,
            total: 0,
            current_name: String::new(),
            percent: 100.0,
            stage: "done".to_string(),
            message: summary.clone(),
        });
        return Ok(AssetUpdateReport {
            kind: "dicts".to_string(),
            checked: 0,
            updated: 0,
            up_to_date: 0,
            failed: 0,
            updated_ids: Vec::new(),
            errors: Vec::new(),
            summary,
            checked_at_ms: now,
        });
    }

    let total = installed.len();
    let mut updated = 0usize;
    let mut up_to_date = 0usize;
    let mut failed = 0usize;
    let mut updated_ids = Vec::new();
    let mut errors = Vec::new();
    let mut etag_updates: HashMap<String, Option<String>> = HashMap::new();
    let mut hash_updates: HashMap<String, String> = HashMap::new();

    for (idx, item) in installed.iter().enumerate() {
        let pct = ((idx as f32 * 100.0) / total as f32).clamp(0.0, 95.0);
        on_progress(AssetUpdateProgress {
            kind: "dicts".to_string(),
            current_index: idx + 1,
            total,
            current_name: item.name.clone(),
            percent: pct,
            stage: "checking".to_string(),
            message: format!("正在检查词库「{}」({}/{})…", item.name, idx + 1, total),
        });

        // UP03: Compute live disk SHA-256 BEFORE sending If-None-Match; only reuse ETag if disk file matches recorded hash!
        let pre_disk_hash = extra_dict_path(data_dir, &item.id).and_then(|p| sha256_file_hex(&p));
        let recorded_hash = initial_st.dict_hashes.get(&item.id).map(String::as_str);
        let can_use_etag = pre_disk_hash.is_some()
            && recorded_hash.is_some()
            && pre_disk_hash.as_deref() == recorded_hash;
        let saved_etag = if can_use_etag {
            initial_st.dict_etags.get(&item.id).map(String::as_str)
        } else {
            None
        };

        match extra_dicts::download_extra_dict_bytes_conditional(&item.id, saved_etag).await {
            Ok(ConditionalDictDownload::NotModified { etag }) => {
                if let Some(et) = etag {
                    etag_updates.insert(item.id.clone(), Some(et));
                }
                up_to_date += 1;
            }
            Ok(ConditionalDictDownload::Updated {
                spec,
                url,
                bytes,
                entries,
                etag,
            }) => {
                let new_hash = sha256_bytes_hex(&bytes);
                // UP02 + UP03 + B08: Acquire settings transaction lock, re-verify dict still exists on disk
                // (never resurrect a dict uninstalled mid-download!), and compare strictly against LIVE disk hash!
                enum CommitOutcome {
                    SkippedRemoved,
                    AlreadyMatchesDisk,
                    WroteNew,
                }
                let commit_res = settings::with_settings_lock(data_dir, || -> Result<CommitOutcome, String> {
                    let Some(target_path) = extra_dict_path(data_dir, &item.id) else {
                        return Ok(CommitOutcome::SkippedRemoved);
                    };
                    if !target_path.is_file() {
                        return Ok(CommitOutcome::SkippedRemoved);
                    }
                    let live_disk_hash = sha256_file_hex(&target_path);
                    if live_disk_hash.as_deref() == Some(new_hash.as_str()) {
                        return Ok(CommitOutcome::AlreadyMatchesDisk);
                    }
                    extra_dicts::write_extra_dict_bytes(data_dir, spec, url, &bytes, entries)?;
                    Ok(CommitOutcome::WroteNew)
                });
                match commit_res {
                    Ok(CommitOutcome::SkippedRemoved) => {
                        up_to_date += 1;
                    }
                    Ok(CommitOutcome::AlreadyMatchesDisk) => {
                        etag_updates.insert(item.id.clone(), etag);
                        hash_updates.insert(item.id.clone(), new_hash);
                        up_to_date += 1;
                    }
                    Ok(CommitOutcome::WroteNew) => {
                        on_progress(AssetUpdateProgress {
                            kind: "dicts".to_string(),
                            current_index: idx + 1,
                            total,
                            current_name: item.name.clone(),
                            percent: ((idx as f32 + 0.5) * 100.0 / total as f32).clamp(0.0, 98.0),
                            stage: "updating".to_string(),
                            message: format!("已更新词库「{}」({} 词)", item.name, entries),
                        });
                        etag_updates.insert(item.id.clone(), etag);
                        hash_updates.insert(item.id.clone(), new_hash);
                        updated += 1;
                        updated_ids.push(item.id.clone());
                    }
                    Err(e) => {
                        failed += 1;
                        errors.push(format!("{}: {}", item.name, e));
                    }
                }
            }
            Err(e) => {
                failed += 1;
                errors.push(format!("{}: {}", item.name, e));
            }
        }
    }

    let summary = if updated > 0 && failed == 0 {
        format!("已更新 {updated} 套扩展词库，{up_to_date} 套已是最新")
    } else if updated > 0 {
        format!("已更新 {updated} 套词库，{up_to_date} 套最新，{failed} 套失败")
    } else if failed > 0 {
        format!("检查 {total} 套词库：{up_to_date} 套最新，{failed} 套检查失败")
    } else {
        format!("全部 {total} 套已安装扩展词库均为最新")
    };

    let summary_c = summary.clone();
    let _ = mutate_auto_update_state(data_dir, |st| {
        for (k, v) in etag_updates {
            if let Some(et) = v {
                st.dict_etags.insert(k, et);
            } else {
                st.dict_etags.remove(&k);
            }
        }
        for (k, v) in hash_updates {
            st.dict_hashes.insert(k, v);
        }
        if is_full_sweep {
            st.last_dict_update_ms = now;
        }
        st.last_dict_summary = summary_c;
    });

    on_progress(AssetUpdateProgress {
        kind: "dicts".to_string(),
        current_index: total,
        total,
        current_name: String::new(),
        percent: 100.0,
        stage: if failed > 0 && updated == 0 {
            "error".to_string()
        } else {
            "done".to_string()
        },
        message: summary.clone(),
    });

    Ok(AssetUpdateReport {
        kind: "dicts".to_string(),
        checked: total,
        updated,
        up_to_date,
        failed,
        updated_ids,
        errors,
        summary,
        checked_at_ms: now,
    })
}

/// Checks & repairs ALL currently installed optional Local AI GGUF models and optional Track B Voice AI models
/// (+ matching runtimes if installed) against verified catalog SHA-256 digests & manifests.
/// - UP05/B03/WIN03: Artifact-only verification & repair — NEVER kills/spawns `llama-server` or rotates ports/tokens!
/// - UP06: Cryptographically verifies ONNX model `.xingyu_manifest.sha256` & archive digest (not just filenames).
/// - AND07/B10: On mobile (`android`/`ios`), verifies built-in Track A voice integrity without attempting Track B downloads.
pub async fn update_installed_models_async<F>(
    data_dir: &Path,
    settings: &XingYuSettings,
    mut on_progress: F,
) -> Result<AssetUpdateReport, String>
where
    F: FnMut(AssetUpdateProgress),
{
    let _in_proc_guard =
        AtomicTaskGuard::try_acquire(&MODEL_TASK_RUNNING, "已有模型校验与更新任务正在运行，请稍候")?;

    let now = now_epoch_ms();

    // Mobile platforms:
    // - iOS does not bundle or download local voice models.
    // - Android downloads lightweight Track A base models on demand inside the app (never Track B local models),
    //   so daily model checks verify/repair ONLY base models the user has actually downloaded.
    if cfg!(target_os = "ios") {
        let summary = "当前平台无需本地语音模型更新".to_string();
        let summary_c = summary.clone();
        let _ = mutate_auto_update_state(data_dir, |st| {
            st.last_model_update_ms = now;
            st.last_model_summary = summary_c;
        });
        on_progress(AssetUpdateProgress {
            kind: "models".to_string(),
            current_index: 0,
            total: 0,
            current_name: String::new(),
            percent: 100.0,
            stage: "done".to_string(),
            message: summary.clone(),
        });
        return Ok(AssetUpdateReport {
            kind: "models".to_string(),
            checked: 0,
            updated: 0,
            up_to_date: 0,
            failed: 0,
            updated_ids: Vec::new(),
            errors: Vec::new(),
            summary,
            checked_at_ms: now,
        });
    }

    if cfg!(target_os = "android") {
        let installed_base: Vec<_> = VOICE_MODEL_CATALOG
            .iter()
            .filter(|s| s.track == VoiceTrack::Base && voice_asr::has_voice_model_install_trace(data_dir, s))
            .collect();
        let total = installed_base.len();
        if total == 0 {
            let summary = "当前尚未下载基础离线语音模型，无需更新".to_string();
            let summary_c = summary.clone();
            let _ = mutate_auto_update_state(data_dir, |st| {
                st.last_model_update_ms = now;
                st.last_model_summary = summary_c;
            });
            on_progress(AssetUpdateProgress {
                kind: "models".to_string(),
                current_index: 0,
                total: 0,
                current_name: String::new(),
                percent: 100.0,
                stage: "done".to_string(),
                message: summary.clone(),
            });
            return Ok(AssetUpdateReport {
                kind: "models".to_string(),
                checked: 0,
                updated: 0,
                up_to_date: 0,
                failed: 0,
                updated_ids: Vec::new(),
                errors: Vec::new(),
                summary,
                checked_at_ms: now,
            });
        }
        let mut updated = 0usize;
        let mut up_to_date = 0usize;
        let mut failed = 0usize;
        let mut updated_ids = Vec::new();
        let mut errors = Vec::new();
        for (idx, spec) in installed_base.iter().enumerate() {
            on_progress(AssetUpdateProgress {
                kind: "models".to_string(),
                current_index: idx + 1,
                total,
                current_name: spec.name.to_string(),
                percent: ((idx as f32 * 100.0) / total.max(1) as f32).clamp(0.0, 95.0),
                stage: "checking".to_string(),
                message: format!("正在校验已下载语音模型「{}」({}/{})…", spec.name, idx + 1, total),
            });
            if voice_asr::verify_voice_model_integrity(data_dir, spec) {
                up_to_date += 1;
            } else {
                on_progress(AssetUpdateProgress {
                    kind: "models".to_string(),
                    current_index: idx + 1,
                    total,
                    current_name: spec.name.to_string(),
                    percent: (((idx as f32 + 0.5) * 100.0) / total.max(1) as f32).clamp(0.0, 98.0),
                    stage: "updating".to_string(),
                    message: format!("正在更新/修复语音模型「{}」…", spec.name),
                });
                match voice_asr::repair_voice_model_files_only_async(
                    data_dir,
                    spec.id,
                    &settings.voice.download_source,
                    &settings.voice.gpu_mode,
                )
                .await
                {
                    Ok(true) => {
                        updated += 1;
                        updated_ids.push(spec.id.to_string());
                    }
                    Ok(false) => {
                        up_to_date += 1;
                    }
                    Err(e) => {
                        failed += 1;
                        errors.push(format!("{}: {}", spec.name, e));
                    }
                }
            }
        }
        let summary = if updated > 0 && failed == 0 {
            format!("已更新/修复 {updated} 套基础语音模型，{up_to_date} 套已是最新")
        } else if updated > 0 {
            format!("已更新 {updated} 套语音模型，{up_to_date} 套最新，{failed} 套失败")
        } else if failed > 0 {
            format!("检查 {total} 套已下载基础语音模型：{up_to_date} 套正常，{failed} 套失败")
        } else {
            format!("全部 {up_to_date} 套已下载基础语音模型完整可用")
        };
        let summary_c = summary.clone();
        let _ = mutate_auto_update_state(data_dir, |st| {
            st.last_model_update_ms = now;
            st.last_model_summary = summary_c;
        });
        on_progress(AssetUpdateProgress {
            kind: "models".to_string(),
            current_index: total,
            total,
            current_name: String::new(),
            percent: 100.0,
            stage: if failed > 0 { "error" } else { "done" }.to_string(),
            message: summary.clone(),
        });
        return Ok(AssetUpdateReport {
            kind: "models".to_string(),
            checked: total,
            updated,
            up_to_date,
            failed,
            updated_ids,
            errors,
            summary,
            checked_at_ms: now,
        });
    }

    let mut installed_local_ai: Vec<&local_ai::LocalAiModelSpec> = Vec::new();
    for spec in LOCAL_AI_CATALOG {
        if local_ai::model_file_path(data_dir, spec).is_file() {
            installed_local_ai.push(spec);
        }
    }
    let mut installed_voice_ai: Vec<&voice_asr::VoiceModelSpec> = Vec::new();
    for spec in VOICE_MODEL_CATALOG {
        // UP04: Include partially damaged Track B directories so daily/manual model checks repair them!
        if spec.track == VoiceTrack::Ai && voice_asr::has_voice_model_install_trace(data_dir, spec) {
            installed_voice_ai.push(spec);
        }
    }

    let prefer_cpu = settings.voice.gpu_mode.eq_ignore_ascii_case("cpu");
    // UP02 + UP03: Detect runtime install traces on disk independently of GGUF model presence so
    // a damaged Local AI runtime is still verified/repaired even after the last GGUF model was removed!
    let local_ai_rt_present =
        !local_ai::detect_installed_runtime_specs_for_repair(data_dir, prefer_cpu).is_empty();
    let check_standalone_local_ai_rt = installed_local_ai.is_empty() && local_ai_rt_present;

    let total = installed_local_ai.len()
        + installed_voice_ai.len()
        + usize::from(check_standalone_local_ai_rt);
    if total == 0 {
        let summary = "尚未安装可选高级 AI 或语音模型".to_string();
        let summary_c = summary.clone();
        let _ = mutate_auto_update_state(data_dir, |st| {
            st.last_model_update_ms = now;
            st.last_model_summary = summary_c;
        });
        on_progress(AssetUpdateProgress {
            kind: "models".to_string(),
            current_index: 0,
            total: 0,
            current_name: String::new(),
            percent: 100.0,
            stage: "done".to_string(),
            message: summary.clone(),
        });
        return Ok(AssetUpdateReport {
            kind: "models".to_string(),
            checked: 0,
            updated: 0,
            up_to_date: 0,
            failed: 0,
            updated_ids: Vec::new(),
            errors: Vec::new(),
            summary,
            checked_at_ms: now,
        });
    }

    let mut checked = 0usize;
    let mut updated = 0usize;
    let mut up_to_date = 0usize;
    let mut failed = 0usize;
    let mut updated_ids = Vec::new();
    let mut errors = Vec::new();

    if check_standalone_local_ai_rt {
        checked += 1;
        let pct = (((checked - 1) as f32) * 100.0 / total as f32).clamp(0.0, 95.0);
        on_progress(AssetUpdateProgress {
            kind: "models".to_string(),
            current_index: checked,
            total,
            current_name: "本机 AI 推理引擎".to_string(),
            percent: pct,
            stage: "checking".to_string(),
            message: format!("正在校验本机 AI 推理引擎 ({}/{})…", checked, total),
        });
        if local_ai::installed_local_ai_runtimes_ready(data_dir, prefer_cpu) {
            up_to_date += 1;
        } else {
            on_progress(AssetUpdateProgress {
                kind: "models".to_string(),
                current_index: checked,
                total,
                current_name: "本机 AI 推理引擎".to_string(),
                percent: (((checked as f32 - 0.5) * 100.0) / total as f32).clamp(0.0, 98.0),
                stage: "updating".to_string(),
                message: "正在校验并修复本机 AI 推理引擎…".to_string(),
            });
            match local_ai::repair_installed_runtimes_only_async(data_dir, &settings.voice.gpu_mode)
                .await
            {
                Ok(true) => {
                    updated += 1;
                    updated_ids.push("local_ai_runtime".to_string());
                }
                Ok(false) => {
                    up_to_date += 1;
                }
                Err(e) => {
                    failed += 1;
                    errors.push(format!("本机 AI 推理引擎: {e}"));
                }
            }
        }
    }

    // 1. Verify / artifact-only repair installed Local AI GGUF models (+ traced runtime ONLY if already installed!)
    for spec in installed_local_ai {
        checked += 1;
        let pct = (((checked - 1) as f32) * 100.0 / total as f32).clamp(0.0, 95.0);
        on_progress(AssetUpdateProgress {
            kind: "models".to_string(),
            current_index: checked,
            total,
            current_name: spec.name.to_string(),
            percent: pct,
            stage: "checking".to_string(),
            message: format!("正在校验本机 AI 模型「{}」({}/{})…", spec.name, checked, total),
        });
        let path = local_ai::model_file_path(data_dir, spec);
        let size_ok = fs::metadata(&path).map(|m| m.len()).unwrap_or(0) == spec.size_bytes;
        let hash_ok = size_ok
            && sha256_file_hex(&path)
                .map(|h| h.eq_ignore_ascii_case(spec.sha256))
                .unwrap_or(false);
        let runtime_ok = !local_ai_rt_present
            || local_ai::installed_local_ai_runtimes_ready(data_dir, prefer_cpu);
        if hash_ok && runtime_ok {
            up_to_date += 1;
        } else {
            on_progress(AssetUpdateProgress {
                kind: "models".to_string(),
                current_index: checked,
                total,
                current_name: spec.name.to_string(),
                percent: (((checked as f32 - 0.5) * 100.0) / total as f32).clamp(0.0, 98.0),
                stage: "updating".to_string(),
                message: format!("正在校验并修复本机 AI 模型文件「{}」…", spec.name),
            });
            match local_ai::repair_local_ai_files_only_async(
                data_dir,
                spec.id,
                &settings.voice.download_source,
                &settings.voice.gpu_mode,
                local_ai_rt_present,
            )
            .await
            {
                Ok(true) => {
                    updated += 1;
                    updated_ids.push(spec.id.to_string());
                }
                Ok(false) => {
                    up_to_date += 1;
                }
                Err(e) => {
                    failed += 1;
                    errors.push(format!("{}: {}", spec.name, e));
                }
            }
        }
    }

    // 2. Verify / artifact-only repair installed optional Track B Voice AI models + runtimes
    for spec in installed_voice_ai {
        checked += 1;
        let pct = (((checked - 1) as f32) * 100.0 / total as f32).clamp(0.0, 95.0);
        on_progress(AssetUpdateProgress {
            kind: "models".to_string(),
            current_index: checked,
            total,
            current_name: spec.name.to_string(),
            percent: pct,
            stage: "checking".to_string(),
            message: format!("正在校验高级语音模型「{}」({}/{})…", spec.name, checked, total),
        });

        let rt_ok = match spec.engine {
            VoiceEngineKind::LlamaServerAsr => {
                local_ai::is_voice_llama_runtime_ready(data_dir, prefer_cpu)
            }
            _ => voice_asr::is_sherpa_runtime_ready(data_dir),
        };
        let files_valid = rt_ok && voice_asr::verify_voice_model_integrity(data_dir, spec);

        if files_valid {
            up_to_date += 1;
        } else {
            on_progress(AssetUpdateProgress {
                kind: "models".to_string(),
                current_index: checked,
                total,
                current_name: spec.name.to_string(),
                percent: (((checked as f32 - 0.5) * 100.0) / total as f32).clamp(0.0, 98.0),
                stage: "updating".to_string(),
                message: format!("正在校验并修复高级语音模型文件「{}」…", spec.name),
            });
            match voice_asr::repair_voice_model_files_only_async(
                data_dir,
                spec.id,
                &settings.voice.download_source,
                &settings.voice.gpu_mode,
            )
            .await
            {
                Ok(true) => {
                    updated += 1;
                    updated_ids.push(spec.id.to_string());
                }
                Ok(false) => {
                    up_to_date += 1;
                }
                Err(e) => {
                    failed += 1;
                    errors.push(format!("{}: {}", spec.name, e));
                }
            }
        }
    }

    let summary = if updated > 0 && failed == 0 {
        format!("已更新/修复 {updated} 个模型文件，{up_to_date} 个已是最新")
    } else if updated > 0 {
        format!("已更新 {updated} 个模型，{up_to_date} 个最新，{failed} 个失败")
    } else if failed > 0 {
        format!("检查 {total} 个模型：{up_to_date} 个最新，{failed} 个失败")
    } else {
        format!("全部 {total} 个已安装模型均为最新且完整可用")
    };

    let summary_c = summary.clone();
    let _ = mutate_auto_update_state(data_dir, |st| {
        st.last_model_update_ms = now;
        st.last_model_summary = summary_c;
    });

    on_progress(AssetUpdateProgress {
        kind: "models".to_string(),
        current_index: total,
        total,
        current_name: String::new(),
        percent: 100.0,
        stage: if failed > 0 && updated == 0 {
            "error".to_string()
        } else {
            "done".to_string()
        },
        message: summary.clone(),
    });

    Ok(AssetUpdateReport {
        kind: "models".to_string(),
        checked: total,
        updated,
        up_to_date,
        failed,
        updated_ids,
        errors,
        summary,
        checked_at_ms: now,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_due_checks_respect_toggles_and_intervals() {
        let mut s = XingYuSettings::default();
        let st = AutoUpdateState::default();
        let now = 1_750_000_000_000i64;

        assert_eq!(s.advanced.app_update_interval_hours, 8);
        assert!(s.advanced.auto_update_app);
        assert!(s.advanced.auto_update_dicts);
        assert!(s.advanced.auto_update_models);

        assert_eq!(is_app_update_due(&st, &s, now), !cfg!(target_os = "ios"));
        assert!(is_dict_update_due(&st, &s, now));
        assert_eq!(
            is_model_update_due(&st, &s, now),
            !cfg!(target_os = "ios")
        );

        let recent = AutoUpdateState {
            last_app_check_ms: now - 3 * 3_600 * 1000,
            last_dict_update_ms: now - 12 * 3_600 * 1000,
            last_model_update_ms: now - 23 * 3_600 * 1000,
            ..Default::default()
        };
        assert!(!is_app_update_due(&recent, &s, now));
        assert!(!is_dict_update_due(&recent, &s, now));
        assert!(!is_model_update_due(&recent, &s, now));

        let due_app = AutoUpdateState {
            last_app_check_ms: now - 8 * 3_600 * 1000 - 1,
            ..recent.clone()
        };
        assert_eq!(is_app_update_due(&due_app, &s, now), !cfg!(target_os = "ios"));

        s.advanced.auto_update_app = false;
        s.advanced.auto_update_dicts = false;
        s.advanced.auto_update_models = false;
        assert!(!is_app_update_due(&st, &s, now));
        assert!(!is_dict_update_due(&st, &s, now));
        assert!(!is_model_update_due(&st, &s, now));
    }

    #[test]
    fn state_field_merge_does_not_clobber_sibling_fields() {
        let dir = std::env::temp_dir().join(format!("xy_autoupd_merge_{}", uuid::Uuid::new_v4().simple()));
        let _ = fs::create_dir_all(&dir);
        mutate_auto_update_state(&dir, |st| {
            st.last_dict_update_ms = 12345;
            st.dict_etags.insert("shici".into(), "\"etag1\"".into());
        })
        .unwrap();
        let after = record_app_update_checked(&dir).unwrap();
        assert!(after.last_app_check_ms > 0);
        assert_eq!(after.last_dict_update_ms, 12345);
        assert_eq!(after.dict_etags.get("shici").map(String::as_str), Some("\"etag1\""));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn contains_emoji_preserves_text_symbols_and_kaomoji() {
        assert!(!crate::contains_emoji("✓"));
        assert!(!crate::contains_emoji("✧"));
        assert!(!crate::contains_emoji("☞"));
        assert!(!crate::contains_emoji("✿"));
        assert!(!crate::contains_emoji("(✿◡‿◡)"));
        assert!(!crate::contains_emoji("★☆♪♫"));
        assert!(crate::contains_emoji("😀"));
        assert!(crate::contains_emoji("🔥"));
        assert!(crate::contains_emoji("✅"));
        assert!(crate::contains_emoji("✨"));
        assert!(crate::contains_emoji("❤️"));
        assert!(crate::contains_emoji("1️⃣"));
    }
}
