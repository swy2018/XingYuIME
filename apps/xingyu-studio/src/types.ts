export interface FuzzyPinyinSettings {
  enabled: boolean;
  z_zh: boolean;
  c_ch: boolean;
  s_sh: boolean;
  l_n: boolean;
  f_h: boolean;
  r_l: boolean;
  an_ang: boolean;
  en_eng: boolean;
  in_ing: boolean;
  ian_iang: boolean;
  uan_uang: boolean;
}

export interface InputSettings {
  schema_id: string;
  input_mode: string;
  shuangpin_scheme: string;
  initial_chinese: boolean;
  full_shape_default: boolean;
  page_size: number;
  xiaohe_aux_enabled: boolean;
  chaifen_default_on: boolean;
  super_jianpin: boolean;
  last_initial_enabled: boolean;
  partial_commit_brackets: boolean;
  emoji_enabled: boolean;
  kaomoji_shortcut_only: boolean;
  full_pinyin_preedit: boolean;
  ascii_punct_default: boolean;
  learn_freq: boolean;
  learn_new_word: boolean;
  pinyin_correction: boolean;
  symbol_pair_completion: boolean;
  smart_punct_after_number: boolean;
  url_email_completion: boolean;
  brand_case_autocorrect: boolean;
  adaptive_touch_hitbox?: boolean;
  fuzzy: FuzzyPinyinSettings;
}

export interface FloatingBarSettings {
  show_floating_bar: boolean;
  auto_hide_edge: boolean;
  show_taskbar_mode_icon: boolean;
  show_cn_en_btn: boolean;
  show_trad_ja_btn: boolean;
  show_punct_btn: boolean;
  show_shape_btn: boolean;
  show_ai_badge_btn: boolean;
  show_symbol_btn: boolean;
  show_settings_btn: boolean;
}

export interface SkinPreset {
  id: string;
  name: string;
  category: "light" | "dark" | "creative" | string;
  mode: "light" | "dark" | string;
  tagline: string;
  fill_style: "solid" | "linear" | string;
  panel_bg: string;
  panel_bg2: string;
  gradient_angle: number;
  panel_border: string;
  border_width: number;
  panel_opacity: number;
  shadow_strength: number;
  divider_visible: boolean;
  divider_color: string;
  preedit_text: string;
  text_color: string;
  label_color: string;
  comment_color: string;
  highlight_style: "bar" | "pill" | "underline" | "outline" | "block" | string;
  hilite_bg: string;
  hilite_border: string;
  hilite_text: string;
  hilite_label: string;
  accent_color: string;
  pill_bg: string;
  pill_border: string;
  pill_hover_bg: string;
  corner_radius: number;
  highlight_radius: number;
  padding_x: number;
  padding_y: number;
}

export interface SkinOverrides {
  fill_style?: string;
  panel_bg?: string;
  panel_bg2?: string;
  gradient_angle?: number;
  panel_border?: string;
  border_width?: number;
  panel_opacity?: number;
  shadow_strength?: number;
  divider_visible?: boolean;
  divider_color?: string;
  preedit_text?: string;
  text_color?: string;
  label_color?: string;
  comment_color?: string;
  highlight_style?: string;
  hilite_bg?: string;
  hilite_border?: string;
  hilite_text?: string;
  hilite_label?: string;
  accent_color?: string;
  corner_radius?: number;
  highlight_radius?: number;
  padding_x?: number;
  padding_y?: number;
}

export interface CustomSkinEntry {
  id: string;
  name: string;
  base_id: string;
  overrides: SkinOverrides;
}

export interface AppearanceSettings {
  theme: string;
  dark_theme: string;
  follow_system_theme: boolean;
  orientation: string;
  cursor_follow: boolean;
  font_family: string;
  english_font_family: string;
  override_skin_font: boolean;
  font_size: number;
  font_weight: number;
  font_contrast: number;
  label_same_size: boolean;
  label_spacing: number;
  candidate_spacing: number;
  corner_radius: number;
  hover_toolbar_enabled: boolean;
  hover_delay_ms: number;
  acrylic_backdrop: boolean;
  show_comment_badges: boolean;
  floating_bar: FloatingBarSettings;
  skin_overrides: SkinOverrides;
  custom_skins: CustomSkinEntry[];
}

export interface AiSettings {
  enabled: boolean;
  trigger_mode: string;
  endpoint_url: string;
  api_token: string;
  timeout_ms: number;
  model_label: string;
  model_name?: string;
  send_context?: boolean;
}

export interface VoiceSettings {
  base_enabled: boolean;
  ai_mixed_enabled: boolean;
  ai_model_id: string;
  mandarin_variant: string;
  trigger_mode: string;
  base_hotkey: string;
  ai_hotkey: string;
  llm_polish: boolean;
  idle_unload_mins: number;
  download_source: string;
  gpu_mode: string;
  custom_api_url: string;
  custom_api_token: string;
  custom_api_model: string;
  lan_relay_enabled: boolean;
  lan_relay_port: number;
  lan_relay_token: string;
}

export interface VoiceModelView {
  id: string;
  track: "base" | "ai" | string;
  lang_scope: string;
  engine: string;
  desktop_only: boolean;
  builtin?: boolean;
  name: string;
  badge: string;
  summary: string;
  license: string;
  hardware_req: string;
  ram_vram_req: string;
  expected_latency: string;
  total_size_bytes: number;
  installed: boolean;
  disk_bytes: number;
  active: boolean;
}

export interface VoiceTaskProgress {
  task_id: number;
  phase: string;
  busy: boolean;
  target_model_id: string;
  message: string;
  downloaded_bytes: number;
  total_bytes: number;
  speed_bps: number;
  percent: number;
}

export interface VoiceStatus {
  voice_dir: string;
  sherpa_runtime_installed: boolean;
  sherpa_runtime_builtin?: boolean;
  sherpa_runtime_version: string;
  sherpa_runtime_bytes: number;
  llama_runtime_installed: boolean;
  llama_asr_running: boolean;
  llama_asr_port: number;
  llama_asr_model_id: string;
  llama_asr_backend: string;
  lan_relay_running: boolean;
  lan_relay_port: number;
  lan_relay_urls: string[];
  total_disk_bytes: number;
  models: VoiceModelView[];
  task: VoiceTaskProgress;
  accent_memory: string;
}

export interface VoiceHudSnapshot {
  state: "idle" | "listening" | "limit_reached" | "processing" | "done" | "error" | string;
  track: "base" | "ai" | string;
  capture_id?: number;
  is_remote?: boolean;
  lang_badge: string;
  variant_badge: string;
  level: number;
  bars: number[];
  duration_ms: number;
  preview_text: string;
  error: string;
  updated_at_ms: number;
}

export interface VoiceTranscribeResult {
  ok: boolean;
  text: string;
  raw_text: string;
  track: string;
  model_id: string;
  detected_lang: string;
  detected_variant: string;
  dialect_label: string;
  latency_ms: number;
  error: string;
}

export interface VoiceActionResponse {
  freed_bytes: number;
  stopped: boolean;
  status: VoiceStatus;
}

export interface HotkeySettings {
  cn_en_switch: string;
  shift_commit_ascii: boolean;
  enter_key_behavior: string;
  second_third_cand_key: string;
  page_comma_period: boolean;
  page_minus_equal: boolean;
  page_brackets: boolean;
  page_mouse_wheel: boolean;
  toggle_tw: string;
  toggle_ja: string;
  accent_picker: string;
  candidate_menu: string;
  kaomoji: string;
  toggle_chaifen: string;
  ai_trigger: string;
  toggle_name_mode: string;
  toggle_radical: string;
}

export interface CustomPhraseEntry {
  abbr: string;
  rank: number;
  text: string;
  enabled: boolean;
}

export interface ExtraDictStatus {
  id: string;
  name: string;
  name_en: string;
  description: string;
  approx_size: string;
  download_url: string;
  installed: boolean;
  enabled: boolean;
  size_bytes: number;
  entry_count: number;
  loaded_entries?: number;
  truncated?: boolean;
  source?: string;
  license?: string;
  is_custom?: boolean;
}

export interface DictSettings {
  auto_update_hours: number;
  use_extended_dicts: boolean;
  custom_phrases: CustomPhraseEntry[];
  enabled_extra_dicts: string[];
}

export interface AppCompatSettings {
  auto_game_compat: boolean;
  disable_emoji_in_games: boolean;
  per_app_state_memory: boolean;
  non_inline_apps: string[];
  english_default_apps: string[];
}

export interface AdvancedSettings {
  block_image_stickers: boolean;
  local_typing_stats: boolean;
  clipboard_quick_paste: boolean;
  start_on_boot: boolean;
  auto_update_app: boolean;
  app_update_interval_hours: number;
  auto_update_dicts: boolean;
  auto_update_models: boolean;
}

export interface SyncSettings {
  server_url: string;
  auto_sync_minutes: number;
  sync_settings: boolean;
  sync_prefs: boolean;
  sync_userdb: boolean;
  e2ee_sync_settings?: boolean;
  e2ee_sync_prefs?: boolean;
  e2ee_sync_userdb?: boolean;
  allow_lan_http: boolean;
  allow_webdav_lan_http?: boolean;
  e2ee_mode?: string;
  e2ee_folder_path?: string;
  e2ee_webdav_url?: string;
  e2ee_webdav_cred_origin?: string;
  e2ee_webdav_username?: string;
  e2ee_webdav_password?: string;
  e2ee_passphrase?: string;
  e2ee_lan_peer_url?: string;
  e2ee_lan_listen_port?: number;
  e2ee_last_sync_ms?: number;
  e2ee_last_status?: string;
}

export interface E2eeSyncReport {
  ok: boolean;
  transport: string;
  target: string;
  remote_found: boolean;
  settings_updated: boolean;
  prefs_merged: number;
  phrases_total: number;
  freq_entries: number;
  bigram_entries: number;
  conflicts_merged: number;
  synced_at_ms: number;
  message: string;
}

export interface XingYuSettings {
  schema_version: number;
  updated_at_ms: number;
  input: InputSettings;
  appearance: AppearanceSettings;
  ai: AiSettings;
  voice?: VoiceSettings;
  hotkeys: HotkeySettings;
  dict: DictSettings;
  app_compat: AppCompatSettings;
  advanced: AdvancedSettings;
  sync: SyncSettings;
}

export interface EvolutionPhraseView {
  pinyin: string;
  word: string;
  count: number;
  last_day: number;
}

export interface SelfEvolutionStats {
  learned_words: number;
  learned_bigrams: number;
  synthesized_phrases: number;
  correction_rules: number;
  adapted_apps: number;
  top_phrases: EvolutionPhraseView[];
  top_words: [string, number][];
}

export type PrefOp =
  | { kind: "Pin"; slot: number }
  | { kind: "Delete" }
  | { kind: "Cleared" };

export interface PrefRecord {
  schema_id: string;
  code: string;
  word: string;
  op: PrefOp;
  updated_at_ms: number;
  device_id: string;
}

export interface UserProfile {
  user_id: string;
  username: string;
  email: string;
  created_at: string;
}

export interface DeviceInfo {
  device_id: string;
  device_name: string;
  platform: string;
  last_sync_at: string | null;
}

export interface SessionView {
  user: UserProfile;
  device_id: string;
  server_url: string;
}

export interface AccountSummary {
  user: UserProfile;
  devices: DeviceInfo[];
  server_rev: number;
  active_pref_count: number;
  userdb_size_bytes: number;
}

export interface MergeStats {
  applied: number;
  ignored: number;
}

export interface SyncOutcome {
  server_rev: number;
  settings_updated: boolean;
  prefs_merged: MergeStats;
  userdb_updated: boolean;
}

export interface SyncNowView {
  outcome: SyncOutcome;
  settings: XingYuSettings;
  prefs: PrefRecord[];
  sync_rev: number;
}

export interface AiHealthReport {
  reachable: boolean;
  latency_ms: number;
  detail: string;
}

export interface LocalHardwareInfo {
  os: string;
  arch: string;
  total_ram_gb: number;
  gpu_name: string;
  gpu_vram_gb: number;
  has_gpu_accel: boolean;
  runtime_supported: boolean;
  runtime_note: string;
  recommended_model_id: string;
}

export interface LocalAiModelView {
  id: string;
  name: string;
  tier_label: string;
  category: "ime_specialist" | "general_trilingual" | string;
  protocol: "unimetype-v3" | "openai-chat" | string;
  params_label: string;
  quant_label: string;
  languages: string;
  license: string;
  size_bytes: number;
  runtime_ram_min_gb: number;
  runtime_ram_rec_gb: number;
  min_system_ram_gb: number;
  min_vram_gb: number;
  cpu_friendly: boolean;
  hardware_summary: string;
  disk_summary: string;
  speed_hint: string;
  summary: string;
  installed: boolean;
  installed_bytes: number;
  partial_bytes: number;
  active: boolean;
  fit: "recommended" | "supported" | "tight" | "insufficient" | string;
  fit_label: string;
}

export interface LocalAiTaskProgress {
  task_id: number;
  phase: string;
  busy: boolean;
  target_model_id: string;
  message: string;
  downloaded_bytes: number;
  total_bytes: number;
  speed_bps: number;
  percent: number;
  mirror_used: string;
}

export interface LocalAiStatus {
  hardware: LocalHardwareInfo;
  runtime_installed: boolean;
  runtime_path: string;
  runtime_version: string;
  runtime_disk_bytes: number;
  total_disk_bytes: number;
  local_ai_dir: string;
  server_running: boolean;
  server_healthy: boolean;
  server_port: number;
  server_endpoint: string;
  server_backend: string;
  active_model_id: string;
  models: LocalAiModelView[];
  task: LocalAiTaskProgress;
}

export interface LocalAiDeployResponse {
  outcome: {
    model_id: string;
    model_name: string;
    endpoint_url: string;
    port: number;
    backend: string;
    status: LocalAiStatus;
  };
  settings: XingYuSettings;
  settings_applied: boolean;
  settings_warning: string | null;
  reload_status: ReloadStatus;
}

export interface LocalAiActionResponse {
  freed_bytes: number;
  status: LocalAiStatus;
  settings: XingYuSettings;
  settings_disabled: boolean;
  reload_status: ReloadStatus;
}

export interface LocalAiQuickTestResult {
  ok: boolean;
  text: string;
  candidates: string[];
  latency_ms: number;
  model_id: string;
  error: string | null;
}

export interface AppUpdateInfo {
  current_version: string;
  latest_version: string;
  has_update: boolean;
  release_url: string;
  installer_name: string;
  installer_url: string;
  installer_size: number;
  expected_sha256: string;
  release_notes: string;
}

export interface AppUpdateProgress {
  stage: "downloading" | "verifying" | "launching" | "done" | "error" | string;
  version: string;
  downloaded_bytes: number;
  total_bytes: number;
  speed_bps: number;
  percent: number;
  message: string;
}

export interface AutoUpdateState {
  last_app_check_ms: number;
  last_dict_update_ms: number;
  last_model_update_ms: number;
  last_dict_summary: string;
  last_model_summary: string;
}

export interface AutoUpdateStatusView {
  app_supported: boolean;
  auto_update_app: boolean;
  app_update_interval_hours: number;
  auto_update_dicts: boolean;
  auto_update_models: boolean;
  app_due: boolean;
  dicts_due: boolean;
  models_due: boolean;
  state: AutoUpdateState;
}

export interface AssetUpdateProgress {
  kind: "dicts" | "models" | string;
  current_index: number;
  total: number;
  current_name: string;
  percent: number;
  stage: "checking" | "updating" | "done" | "error" | string;
  message: string;
}

export interface AssetUpdateReport {
  kind: "dicts" | "models" | string;
  checked: number;
  updated: number;
  up_to_date: number;
  failed: number;
  updated_ids: string[];
  errors: string[];
  summary: string;
  checked_at_ms: number;
}

export interface BootstrapState {
  settings: XingYuSettings;
  prefs: PrefRecord[];
  session: SessionView | null;
  sync_rev: number;
  e2ee_auth_rev: number;
  platform: string;
  hostname: string;
  device_id: string;
  data_dir: string;
  has_windows_server: boolean;
  server_running: boolean;
  app_version: string;
  builtin_skins: SkinPreset[];
}

export type ReloadStatus = "ok" | "not_running" | "failed" | "dict_reload_failed";

export interface SaveOutcome<T> {
  data: T;
  reload_status: ReloadStatus;
  e2ee_auth_rev?: number;
}

export interface MigrationOutcome {
  bootstrap: BootstrapState;
  reload_warning: string | null;
}

export type NavSection =
  | "common"
  | "appearance"
  | "keys"
  | "dict"
  | "advanced"
  | "ai"
  | "voice"
  | "account"
  | "ecosystem";
