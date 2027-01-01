import { invoke } from "@tauri-apps/api/core";
import type {
  AiHealthReport,
  AppUpdateInfo,
  AssetUpdateReport,
  AutoUpdateState,
  AutoUpdateStatusView,
  BootstrapState,
  E2eeSyncReport,
  ExtraDictStatus,
  LocalAiActionResponse,
  LocalAiDeployResponse,
  LocalAiQuickTestResult,
  LocalAiStatus,
  MigrationOutcome,
  PrefRecord,
  ReloadStatus,
  SaveOutcome,
  SelfEvolutionStats,
  VoiceActionResponse,
  VoiceHudSnapshot,
  VoiceStatus,
  VoiceTranscribeResult,
  XingYuSettings,
} from "./types";

export const api = {
  getBootstrap: () => invoke<BootstrapState>("get_bootstrap"),
  patchSettings: (patch: Record<string, unknown>) =>
    invoke<SaveOutcome<XingYuSettings>>("patch_settings", { patch }),
  migrateLegacySession: (merge: boolean) =>
    invoke<MigrationOutcome>("migrate_legacy_session", { merge }),
  resetDefaultSettings: () =>
    invoke<SaveOutcome<XingYuSettings>>("reset_default_settings"),
  listPrefs: () => invoke<PrefRecord[]>("list_prefs"),
  pinWord: (schemaId: string, code: string, word: string) =>
    invoke<SaveOutcome<PrefRecord[]>>("pin_word", { schemaId, code, word }),
  deleteWord: (schemaId: string, code: string, word: string) =>
    invoke<SaveOutcome<PrefRecord[]>>("delete_word", { schemaId, code, word }),
  clearPref: (schemaId: string, code: string, word: string) =>
    invoke<SaveOutcome<PrefRecord[]>>("clear_pref", { schemaId, code, word }),
  importLegacyRimePrefs: () =>
    invoke<SaveOutcome<[number, PrefRecord[]]>>("import_legacy_rime_prefs"),
  exportPersonalBackupFile: () =>
    invoke<string | null>("export_personal_backup_file"),
  importPersonalBackupFile: (replaceSettings: boolean) =>
    invoke<SaveOutcome<[{
      ok: boolean;
      prefs_applied: number;
      prefs_ignored: number;
      freq_entries: number;
      bigram_entries: number;
      phrases_total: number;
      settings_applied: boolean;
      missing_extra_dicts: string[];
    }, XingYuSettings, PrefRecord[]]> | null>("import_personal_backup_file", { replaceSettings }),
  testAiHealth: (endpointUrl: string, apiToken: string) =>
    invoke<AiHealthReport>("test_ai_health", { endpointUrl, apiToken }),
  localAiStatus: () => invoke<LocalAiStatus>("local_ai_status"),
  localAiDeploy: (modelId: string, mirrorMode: string, gpuMode: string) =>
    invoke<LocalAiDeployResponse>("local_ai_deploy", { modelId, mirrorMode, gpuMode }),
  localAiCancel: (taskId?: number) => invoke<boolean>("local_ai_cancel", { taskId: taskId ?? null }),
  localAiStop: () => invoke<LocalAiActionResponse>("local_ai_stop"),
  localAiDeleteModel: (modelId: string) =>
    invoke<LocalAiActionResponse>("local_ai_delete_model", { modelId }),
  localAiUninstallRuntime: () =>
    invoke<LocalAiActionResponse>("local_ai_uninstall_runtime"),
  localAiQuickTest: (sampleInput?: string) =>
    invoke<LocalAiQuickTestResult>("local_ai_quick_test", { sampleInput: sampleInput ?? null }),
  voiceStatus: () => invoke<VoiceStatus>("voice_status"),
  voiceDeployModel: (modelId: string, downloadSource: string, gpuMode: string) =>
    invoke<VoiceStatus>("voice_deploy_model", { modelId, downloadSource, gpuMode }),
  voiceCancelDownload: (taskId: number) =>
    invoke<boolean>("voice_cancel_download", { taskId }),
  voiceDeleteModel: (modelId: string) =>
    invoke<VoiceActionResponse>("voice_delete_model", { modelId }),
  voiceUninstallRuntime: () => invoke<VoiceActionResponse>("voice_uninstall_runtime"),
  voiceStopServer: () => invoke<VoiceActionResponse>("voice_stop_server"),
  voiceStartCapture: (
    track: "base" | "ai",
    activeLangHint: string,
    isTraditional: boolean,
    opts?: {
      expectedModelId?: string;
      expectedApiOrigin?: string;
      expectedApiUrl?: string;
      ownerEpoch?: number;
    }
  ) =>
    invoke<VoiceHudSnapshot>("voice_start_capture", {
      track,
      activeLangHint,
      isTraditional,
      expectedModelId: opts?.expectedModelId ?? null,
      expectedApiOrigin: opts?.expectedApiOrigin ?? null,
      expectedApiUrl: opts?.expectedApiUrl ?? null,
      ownerEpoch: opts?.ownerEpoch ?? null,
    }),
  voiceStopAndTranscribe: (expectedCaptureId?: number) =>
    invoke<VoiceTranscribeResult>("voice_stop_and_transcribe", {
      expectedCaptureId: expectedCaptureId ?? null,
    }),
  voiceCancelCapture: (expectedCaptureId?: number, advanceEpoch?: number) =>
    invoke<boolean>("voice_cancel_capture", {
      expectedCaptureId: expectedCaptureId ?? null,
      advanceEpoch: advanceEpoch ?? null,
    }),
  voicePollHud: () => invoke<VoiceHudSnapshot>("voice_poll_hud"),
  voiceSetVariantOverride: (variant: string) =>
    invoke<string>("voice_set_variant_override", { variant }),
  voiceStartLanRelay: () => invoke<VoiceStatus>("voice_start_lan_relay"),
  voiceStopLanRelay: () => invoke<VoiceStatus>("voice_stop_lan_relay"),
  launchDirect2dDemo: () => invoke<string>("launch_direct2d_demo"),
  listExtraDicts: () => invoke<ExtraDictStatus[]>("list_extra_dicts"),
  installExtraDict: (dictId: string) =>
    invoke<SaveOutcome<[ExtraDictStatus[], XingYuSettings]>>("install_extra_dict", { dictId }),
  pickAndImportCustomDict: () =>
    invoke<SaveOutcome<[ExtraDictStatus, ExtraDictStatus[], XingYuSettings]> | null>(
      "pick_and_import_custom_dict"
    ),
  removeExtraDict: (dictId: string) =>
    invoke<SaveOutcome<[ExtraDictStatus[], XingYuSettings]>>("remove_extra_dict", { dictId }),
  notifyImeReload: () => invoke<boolean>("notify_ime_reload"),
  pingImeServer: () => invoke<boolean>("ping_ime_server"),
  checkAppUpdate: () => invoke<AppUpdateInfo>("check_app_update"),
  downloadAndLaunchUpdate: (expectedVersion: string) =>
    invoke<string>("download_and_launch_update", { expectedVersion }),
  getAutoUpdateStatus: () => invoke<AutoUpdateStatusView>("get_auto_update_status"),
  recordAppUpdateChecked: () => invoke<AutoUpdateState>("record_app_update_checked"),
  consumeAutoUpdateLaunchFlag: () => invoke<boolean>("consume_auto_update_launch_flag"),
  updateInstalledExtraDicts: (dictIds?: string[]) =>
    invoke<{
      report: AssetUpdateReport;
      dicts: ExtraDictStatus[];
      settings: XingYuSettings;
      reload_status: ReloadStatus;
      reload_failed: boolean;
      reload_error?: string;
    }>("update_installed_extra_dicts", { dictIds: dictIds ?? null }),
  updateInstalledModels: () => invoke<AssetUpdateReport>("update_installed_models"),
  getSelfEvolutionStats: () => invoke<SelfEvolutionStats>("get_self_evolution_stats"),
  forgetLearnedWord: (word: string) =>
    invoke<SaveOutcome<SelfEvolutionStats>>("forget_learned_word", { word }),
  clearLearnedData: () =>
    invoke<SaveOutcome<SelfEvolutionStats>>("clear_learned_data"),
  bumpE2eeAuthRev: () => invoke<number>("bump_e2ee_auth_rev"),
  e2eeSyncNow: (expected?: {
    mode: string;
    target: string;
    webdav_username: string;
    allow_http: boolean;
    sync_settings: boolean;
    sync_prefs: boolean;
    sync_userdb: boolean;
    updated_at_ms: number;
    auth_rev: number;
  }) =>
    invoke<SaveOutcome<[E2eeSyncReport, XingYuSettings, PrefRecord[]]>>("e2ee_sync_now", {
      expected: expected ?? null,
    }),
  testE2eeWebdav: (expected?: {
    url: string;
    username: string;
    allow_webdav_lan_http: boolean;
    updated_at_ms: number;
    auth_rev: number;
  }) => invoke<string>("test_e2ee_webdav", { expected: expected ?? null }),
  pickE2eeSyncFolder: () => invoke<string | null>("pick_e2ee_sync_folder"),
  getLanE2eeRelayStatus: () => invoke<boolean>("get_lan_e2ee_relay_status"),
  startLanE2eeRelay: () => invoke<string>("start_lan_e2ee_relay"),
  stopLanE2eeRelay: () => invoke<string>("stop_lan_e2ee_relay"),
};
