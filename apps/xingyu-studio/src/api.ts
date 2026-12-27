import { invoke } from "@tauri-apps/api/core";
import type {
  AccountSummary,
  AiHealthReport,
  AppUpdateInfo,
  BootstrapState,
  ExtraDictStatus,
  PrefRecord,
  SessionView,
  SyncNowView,
  XingYuSettings,
} from "./types";

export const api = {
  getBootstrap: () => invoke<BootstrapState>("get_bootstrap"),
  saveSettings: (settings: XingYuSettings) =>
    invoke<XingYuSettings>("save_settings", { settings }),
  resetDefaultSettings: () =>
    invoke<XingYuSettings>("reset_default_settings"),
  listPrefs: () => invoke<PrefRecord[]>("list_prefs"),
  pinWord: (schemaId: string, code: string, word: string) =>
    invoke<PrefRecord[]>("pin_word", { schemaId, code, word }),
  deleteWord: (schemaId: string, code: string, word: string) =>
    invoke<PrefRecord[]>("delete_word", { schemaId, code, word }),
  clearPref: (schemaId: string, code: string, word: string) =>
    invoke<PrefRecord[]>("clear_pref", { schemaId, code, word }),
  importLegacyRimePrefs: () =>
    invoke<[number, PrefRecord[]]>("import_legacy_rime_prefs"),
  authRegister: (
    serverUrl: string,
    username: string,
    email: string,
    password: string,
    deviceName: string
  ) =>
    invoke<SessionView>("auth_register", {
      serverUrl,
      username,
      email,
      password,
      deviceName,
    }),
  authLogin: (
    serverUrl: string,
    identifier: string,
    password: string,
    deviceName: string
  ) =>
    invoke<SessionView>("auth_login", {
      serverUrl,
      identifier,
      password,
      deviceName,
    }),
  authLogout: () => invoke<void>("auth_logout"),
  authDeleteAccount: () => invoke<void>("auth_delete_account"),
  getAccountSummary: () => invoke<AccountSummary>("get_account_summary"),
  syncNow: () => invoke<SyncNowView>("sync_now"),
  testAiHealth: (endpointUrl: string, apiToken: string) =>
    invoke<AiHealthReport>("test_ai_health", { endpointUrl, apiToken }),
  testSyncHealth: (serverUrl: string) =>
    invoke<AiHealthReport>("test_sync_health", { serverUrl }),
  launchDirect2dDemo: () => invoke<string>("launch_direct2d_demo"),
  listExtraDicts: () => invoke<ExtraDictStatus[]>("list_extra_dicts"),
  installExtraDict: (dictId: string) =>
    invoke<[ExtraDictStatus[], XingYuSettings]>("install_extra_dict", { dictId }),
  removeExtraDict: (dictId: string) =>
    invoke<[ExtraDictStatus[], XingYuSettings]>("remove_extra_dict", { dictId }),
  notifyImeReload: () => invoke<boolean>("notify_ime_reload"),
  checkAppUpdate: () => invoke<AppUpdateInfo>("check_app_update"),
  downloadAndLaunchUpdate: (expectedVersion: string) =>
    invoke<string>("download_and_launch_update", { expectedVersion }),
};
