import { invoke } from "@tauri-apps/api/core";
import type {
  AiHealthReport,
  AppUpdateInfo,
  BootstrapState,
  ExtraDictStatus,
  MigrationOutcome,
  PrefRecord,
  SaveOutcome,
  SelfEvolutionStats,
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
  getSelfEvolutionStats: () => invoke<SelfEvolutionStats>("get_self_evolution_stats"),
  forgetLearnedWord: (word: string) =>
    invoke<SaveOutcome<SelfEvolutionStats>>("forget_learned_word", { word }),
  clearLearnedData: () =>
    invoke<SaveOutcome<SelfEvolutionStats>>("clear_learned_data"),
};
