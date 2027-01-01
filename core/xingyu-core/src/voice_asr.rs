//! Dual-Track Offline Voice-to-Text Engine for XingYu IME (`v1.4.0`):
//! - **Track A (Base Monolingual Dictation)**: Ultra-small dedicated offline Moonshine v2 models per active language
//!   (`base_zh` 95.3 MB, `base_en` 28.5 MB, `base_ja` 45.7 MB) with automatic punctuation, executed via dynamically
//!   loaded `sherpa-onnx v2.0.4` (zero installer bloat, compile-time SHA-256 verified before load).
//! - **Track B (AI Multilingual Mixed + 22 Chinese Dialects + Adaptive Mainland/Taiwan)**:
//!   Dedicated separate toggle offering on-demand tiers:
//!   - `ai_sensevoice` (158 MB, CN/EN/JA/KO/Cantonese, sherpa-onnx, desktop + mobile)
//!   - `ai_qwen3_0_6b_onnx` (838 MB, 30 langs + 22 dialects + CN/EN/JA mixed, sherpa-onnx, desktop + mobile)
//!   - `ai_qwen3_0_6b_gguf` (0.95 GB, official ggml-org Q8_0, reuses `llama-server b13879` Vulkan/Metal GPU)
//!   - `ai_qwen3_1_7b_gguf` (2.35 GB, official ggml-org Q8_0 flagship, reuses `llama-server b13879` Vulkan/Metal GPU)
//!   - `ai_custom_api` (0 MB, OpenAI `/v1/audio/transcriptions` compatible private/cloud API or Desktop LAN Relay)
//! - **Three-Layer Mainland Mandarin vs Taiwan Mandarin Adaptive Router**:
//!   Explicit lock/IME state -> dialect & lexical cues -> pure-Rust acoustic prosody/spectral accent analyzer with
//!   multi-utterance hysteresis + Taiwan lexical (`s2twp`) / Mainland (`tw2s`) conversion preserving Japanese clauses.

use crate::builtin_engine::{convert_s2tw, convert_tw2s};
use crate::local_ai::{self, is_safe_archive_entry};
use crate::schema_compiler::Sha256Hasher;
use crate::settings::{atomic_write_bytes, AiSettings, VoiceSettings};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::fs;
use std::io::{Read, Write};
use std::os::raw::{c_char, c_float, c_void};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

struct TempDirGuard(Option<PathBuf>);
impl TempDirGuard {
    fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }
    fn disarm(&mut self) {
        self.0 = None;
    }
}
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = fs::remove_dir_all(p);
        }
    }
}

pub fn voice_url_origin(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let Ok(u) = reqwest::Url::parse(trimmed) else {
        return String::new();
    };
    let Some(host) = u.host_str() else {
        return String::new();
    };
    let port = u.port_or_known_default().unwrap_or(0);
    format!(
        "{}://{}:{}",
        u.scheme().to_ascii_lowercase(),
        host.to_ascii_lowercase(),
        port
    )
}

/// A14/A15/A16 + N18: Normalize Bearer prefix AND clear saved `custom_api_token` whenever
/// `custom_api_url` origin changes (including `"" -> B`!) or is cleared, preventing credential leakage or double `Bearer Bearer`.
pub fn sanitize_voice_settings_origin_change(prev: &VoiceSettings, next: &mut VoiceSettings) -> bool {
    let prev_orig = voice_url_origin(&prev.custom_api_url);
    let next_orig = voice_url_origin(&next.custom_api_url);
    let prev_tok = crate::ai_client::normalize_api_token(&prev.custom_api_token).to_string();
    let next_tok = crate::ai_client::normalize_api_token(&next.custom_api_token).to_string();
    next.custom_api_token = next_tok.clone();
    if (next_orig.is_empty() || prev_orig != next_orig)
        && !next_tok.is_empty()
        && next_tok == prev_tok
    {
        next.custom_api_token.clear();
        return true;
    }
    false
}

/// N04: Single canonical transcription endpoint resolver shared by BOTH validation AND actual HTTP upload.
/// Parses URL FIRST and modifies ONLY `path` (never corrupting or trimming `query` parameters!).
pub fn resolve_voice_transcription_url(raw: &str) -> Result<String, String> {
    let validated = validate_voice_api_url(raw)?;
    let mut u = reqwest::Url::parse(&validated).map_err(|_| "无效的语音 API 地址".to_string())?;
    if !u.path().contains("/audio/transcriptions") {
        let base_path = u.path().trim_end_matches('/');
        let next_path = format!("{base_path}/v1/audio/transcriptions");
        u.set_path(&next_path);
    }
    let host = u
        .host_str()
        .ok_or_else(|| "语音 API 地址缺少主机名".to_string())?;
    let port = u.port_or_known_default().unwrap_or(0);
    let mut out = format!(
        "{}://{}:{}{}",
        u.scheme().to_ascii_lowercase(),
        host.to_ascii_lowercase(),
        port,
        u.path()
    );
    if let Some(q) = u.query() {
        out.push('?');
        out.push_str(q);
    }
    Ok(out)
}

/// N04: Canonical comparison key for custom ASR URL validation — delegates directly to `resolve_voice_transcription_url`
/// so validation ALWAYS compares the exact URL that `post_openai_audio_transcription` will transmit!
pub fn normalize_voice_api_url(raw: &str) -> String {
    resolve_voice_transcription_url(raw).unwrap_or_default()
}

/// Unified optional request descriptor accepted in FFI `track` strings (`"base"` | `"ai"` | JSON object)
/// so macOS Settings/HUD & Android JNI can atomically enforce expected target model/URL, owner epoch,
/// and cross-owner preemption policy without changing C/JNI ABI signatures!
#[derive(Debug, Clone, Default, Deserialize)]
pub struct VoiceTargetRequest {
    #[serde(default)]
    pub track: String,
    #[serde(default)]
    pub expected_model_id: Option<String>,
    #[serde(default)]
    pub expected_api_origin: Option<String>,
    #[serde(default)]
    pub expected_api_url: Option<String>,
    #[serde(default)]
    pub caller_tag: Option<String>,
    #[serde(default)]
    pub owner_epoch: Option<u64>,
    #[serde(default)]
    pub allow_preempt: Option<bool>,
}

impl VoiceTargetRequest {
    pub fn parse(raw: &str) -> Self {
        let t = raw.trim();
        if t.starts_with('{') {
            if let Ok(parsed) = serde_json::from_str::<Self>(t) {
                return parsed;
            }
        }
        Self {
            track: t.to_string(),
            ..Default::default()
        }
    }

    pub fn track_kind(&self) -> VoiceTrack {
        VoiceTrack::parse(&self.track)
    }
}

pub const VOICE_LLAMA_DEFAULT_PORT: u16 = 18792;
pub const VOICE_LAN_RELAY_DEFAULT_PORT: u16 = 18793;
pub const SHERPA_ONNX_VERSION: &str = "v2.0.4";
#[allow(dead_code)]
const MAX_AUDIO_DURATION_SECS: usize = 60;
const TARGET_SAMPLE_RATE: u32 = 16_000;
const MAX_WAV_UPLOAD_BYTES: usize = 12 * 1024 * 1024;
const MAX_ARCHIVE_BYTES: u64 = 3 * 1024 * 1024 * 1024;
const READ_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceTrack {
    Base,
    Ai,
}

impl VoiceTrack {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ai" | "mixed" | "ai_mixed" => Self::Ai,
            _ => Self::Base,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Base => "base",
            Self::Ai => "ai",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceEngineKind {
    SherpaTransducer,
    SherpaMoonshineV2,
    SherpaSenseVoice,
    SherpaQwen3Asr,
    LlamaServerAsr,
}

#[derive(Debug, Clone, Copy)]
pub struct VoiceFileSpec {
    pub filename: &'static str,
    pub official_url: &'static str,
    pub mirror_url: &'static str,
    pub size_bytes: u64,
    pub sha256: &'static str,
    pub is_tar_bz2: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct VoiceModelSpec {
    pub id: &'static str,
    pub track: VoiceTrack,
    /// For Track A: "zh" | "en" | "ja"; For Track B: "multi_5" | "multi_52"
    pub lang_scope: &'static str,
    pub engine: VoiceEngineKind,
    pub desktop_only: bool,
    pub name: &'static str,
    pub badge: &'static str,
    pub summary: &'static str,
    pub license: &'static str,
    pub hardware_req: &'static str,
    pub ram_vram_req: &'static str,
    pub expected_latency: &'static str,
    pub total_size_bytes: u64,
    pub files: &'static [VoiceFileSpec],
}

const FILES_BASE_ZH: &[VoiceFileSpec] = &[VoiceFileSpec {
    filename: "sherpa-onnx-moonshine-base-zh-quantized-2026-02-27.tar.bz2",
    official_url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-moonshine-base-zh-quantized-2026-02-27.tar.bz2",
    mirror_url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-moonshine-base-zh-quantized-2026-02-27.tar.bz2",
    size_bytes: 99_905_420,
    sha256: "6495d4240f66bcdd2bbbbfefaa687c463150d467854001270934e88940b733c1",
    is_tar_bz2: true,
}];

const FILES_BASE_EN: &[VoiceFileSpec] = &[VoiceFileSpec {
    filename: "sherpa-onnx-moonshine-tiny-en-quantized-2026-02-27.tar.bz2",
    official_url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-moonshine-tiny-en-quantized-2026-02-27.tar.bz2",
    mirror_url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-moonshine-tiny-en-quantized-2026-02-27.tar.bz2",
    size_bytes: 29_858_559,
    sha256: "9ec31b342d8fa3240c3b81b8f82e1cf7e3ac467c93ca5a999b741d5887164f8d",
    is_tar_bz2: true,
}];

const FILES_BASE_JA: &[VoiceFileSpec] = &[VoiceFileSpec {
    filename: "sherpa-onnx-moonshine-tiny-ja-quantized-2026-02-27.tar.bz2",
    official_url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-moonshine-tiny-ja-quantized-2026-02-27.tar.bz2",
    mirror_url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-moonshine-tiny-ja-quantized-2026-02-27.tar.bz2",
    size_bytes: 47_889_565,
    sha256: "880305c9a6c33572ab269ff9731977ea42ca34c8cffcdd5d99558a9ea2b47cc2",
    is_tar_bz2: true,
}];

const FILES_AI_SENSEVOICE: &[VoiceFileSpec] = &[VoiceFileSpec {
    filename: "sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2025-09-09.tar.bz2",
    official_url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2025-09-09.tar.bz2",
    mirror_url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2025-09-09.tar.bz2",
    size_bytes: 165_783_878,
    sha256: "7305f7905bfcf77fa0b39388a313f3da35c68d971661a65475b56fb2162c8e63",
    is_tar_bz2: true,
}];

const FILES_AI_QWEN3_0_6B_ONNX: &[VoiceFileSpec] = &[VoiceFileSpec {
    filename: "sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25.tar.bz2",
    official_url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25.tar.bz2",
    mirror_url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25.tar.bz2",
    size_bytes: 878_702_423,
    sha256: "393f8a14e2f5fb96746aaab342997a40641001fbd5bf9592a080a8329178ee96",
    is_tar_bz2: true,
}];

const FILES_AI_QWEN3_0_6B_GGUF: &[VoiceFileSpec] = &[
    VoiceFileSpec {
        filename: "Qwen3-ASR-0.6B-Q8_0.gguf",
        official_url: "https://huggingface.co/ggml-org/Qwen3-ASR-0.6B-GGUF/resolve/main/Qwen3-ASR-0.6B-Q8_0.gguf",
        mirror_url: "https://hf-mirror.com/ggml-org/Qwen3-ASR-0.6B-GGUF/resolve/main/Qwen3-ASR-0.6B-Q8_0.gguf",
        size_bytes: 804_749_536,
        sha256: "05c9e10cecb37f6fc0cac0e786195dba82f12c15021f0b8a09473dbf3b6f090d",
        is_tar_bz2: false,
    },
    VoiceFileSpec {
        filename: "mmproj-Qwen3-ASR-0.6B-Q8_0.gguf",
        official_url: "https://huggingface.co/ggml-org/Qwen3-ASR-0.6B-GGUF/resolve/main/mmproj-Qwen3-ASR-0.6B-Q8_0.gguf",
        mirror_url: "https://hf-mirror.com/ggml-org/Qwen3-ASR-0.6B-GGUF/resolve/main/mmproj-Qwen3-ASR-0.6B-Q8_0.gguf",
        size_bytes: 214_392_544,
        sha256: "3b5e371a03e7d14bc1b5a66f38ff3c5eec3a99b3f96deb72b3814da9adafb16d",
        is_tar_bz2: false,
    },
];

const FILES_AI_QWEN3_1_7B_GGUF: &[VoiceFileSpec] = &[
    VoiceFileSpec {
        filename: "Qwen3-ASR-1.7B-Q8_0.gguf",
        official_url: "https://huggingface.co/ggml-org/Qwen3-ASR-1.7B-GGUF/resolve/main/Qwen3-ASR-1.7B-Q8_0.gguf",
        mirror_url: "https://hf-mirror.com/ggml-org/Qwen3-ASR-1.7B-GGUF/resolve/main/Qwen3-ASR-1.7B-Q8_0.gguf",
        size_bytes: 2_165_035_232,
        sha256: "cd5f5ce9d7c9c03ff47d54d7f2726e63a39e61e3001640c5d08b6e4d3aed1e6d",
        is_tar_bz2: false,
    },
    VoiceFileSpec {
        filename: "mmproj-Qwen3-ASR-1.7B-Q8_0.gguf",
        official_url: "https://huggingface.co/ggml-org/Qwen3-ASR-1.7B-GGUF/resolve/main/mmproj-Qwen3-ASR-1.7B-Q8_0.gguf",
        mirror_url: "https://hf-mirror.com/ggml-org/Qwen3-ASR-1.7B-GGUF/resolve/main/mmproj-Qwen3-ASR-1.7B-Q8_0.gguf",
        size_bytes: 355_709_376,
        sha256: "24eaf9a96fa94fe36ed0c1de68d44cccdb3f2229ee614e5b1b5bab951bc37883",
        is_tar_bz2: false,
    },
];

pub const VOICE_MODEL_CATALOG: &[VoiceModelSpec] = &[
    // --- Track A: Ultra-Small Monolingual Base Dictation ---
    VoiceModelSpec {
        id: "base_zh",
        track: VoiceTrack::Base,
        lang_scope: "zh",
        engine: VoiceEngineKind::SherpaMoonshineV2,
        desktop_only: false,
        name: "中文基础语音",
        badge: "内置 · 95 MB",
        summary: "中文模式下自动启用的离线语音模型，支持自动标点，并随当前简繁体设置输出对应文字。",
        license: "Moonshine Community License",
        hardware_req: "通用 CPU / 移动设备",
        ram_vram_req: "约 160–240 MB 内存",
        expected_latency: "约 100–300 ms",
        total_size_bytes: 99_905_420,
        files: FILES_BASE_ZH,
    },
    VoiceModelSpec {
        id: "base_en",
        track: VoiceTrack::Base,
        lang_scope: "en",
        engine: VoiceEngineKind::SherpaMoonshineV2,
        desktop_only: false,
        name: "英语基础语音",
        badge: "内置 · 29 MB",
        summary: "英文模式下自动启用的轻量离线语音模型，体积小巧，响应迅速。",
        license: "MIT",
        hardware_req: "通用 CPU / 移动设备",
        ram_vram_req: "约 80–130 MB 内存",
        expected_latency: "约 40–120 ms",
        total_size_bytes: 29_858_559,
        files: FILES_BASE_EN,
    },
    VoiceModelSpec {
        id: "base_ja",
        track: VoiceTrack::Base,
        lang_scope: "ja",
        engine: VoiceEngineKind::SherpaMoonshineV2,
        desktop_only: false,
        name: "日语基础语音",
        badge: "内置 · 46 MB",
        summary: "日语模式下自动启用的轻量离线语音模型，支持日常假名与汉字听写。",
        license: "Moonshine Community License",
        hardware_req: "通用 CPU / 移动设备",
        ram_vram_req: "约 100–160 MB 内存",
        expected_latency: "约 60–150 ms",
        total_size_bytes: 47_889_565,
        files: FILES_BASE_JA,
    },
    // --- Track B: AI Multilingual Mixed + 22 Dialects + Mainland/Taiwan Adaptive ---
    VoiceModelSpec {
        id: "ai_sensevoice",
        track: VoiceTrack::Ai,
        lang_scope: "multi_5",
        engine: VoiceEngineKind::SherpaSenseVoice,
        desktop_only: true,
        name: "AI 轻量五语听写 (SenseVoice)",
        badge: "中英日韩粤 · 158 MB",
        summary: "覆盖中、英、日、韩、粤五语自动识别与标点，纯 CPU 即可流畅运行。",
        license: "MIT",
        hardware_req: "4 GB+ 内存 · 纯 CPU 通用",
        ram_vram_req: "约 450–700 MB 内存",
        expected_latency: "约 80–250 ms",
        total_size_bytes: 165_783_878,
        files: FILES_AI_SENSEVOICE,
    },
    VoiceModelSpec {
        id: "ai_qwen3_0_6b_onnx",
        track: VoiceTrack::Ai,
        lang_scope: "multi_52",
        engine: VoiceEngineKind::SherpaQwen3Asr,
        desktop_only: true,
        name: "AI 多语方言轻巧版 (Qwen3-ASR 0.6B ONNX)",
        badge: "30 语 + 22 方言 · 838 MB",
        summary: "支持中英日同句混说、22 种中文方言、大陆/台湾用语自适应与热词增强，纯 CPU 即可运行。",
        license: "Apache-2.0",
        hardware_req: "8 GB+ 内存 · 纯 CPU 通用",
        ram_vram_req: "约 1.3–1.8 GB 内存",
        expected_latency: "约 0.4–0.9 s",
        total_size_bytes: 878_702_423,
        files: FILES_AI_QWEN3_0_6B_ONNX,
    },
    VoiceModelSpec {
        id: "ai_qwen3_0_6b_gguf",
        track: VoiceTrack::Ai,
        lang_scope: "multi_52",
        engine: VoiceEngineKind::LlamaServerAsr,
        desktop_only: true,
        name: "AI 多语方言 GPU 轻享版 (Qwen3-ASR 0.6B Q8)",
        badge: "GPU 加速 · 0.95 GB",
        summary: "Q8_0 量化模型，支持 Vulkan / Metal GPU 加速，兼顾较低显存占用与多语方言混说识别。",
        license: "Apache-2.0",
        hardware_req: "8 GB 内存 · 2 GB+ 显存 / Apple Silicon",
        ram_vram_req: "约 1.3–1.6 GB 显存/内存",
        expected_latency: "约 120–260 ms",
        total_size_bytes: 804_749_536 + 214_392_544,
        files: FILES_AI_QWEN3_0_6B_GGUF,
    },
    VoiceModelSpec {
        id: "ai_qwen3_1_7b_gguf",
        track: VoiceTrack::Ai,
        lang_scope: "multi_52",
        engine: VoiceEngineKind::LlamaServerAsr,
        desktop_only: true,
        name: "AI 多语方言旗舰版 (Qwen3-ASR 1.7B Q8 · 推荐)",
        badge: "高精度 · 2.35 GB",
        summary: "高精度多语与方言语音模型，支持普通话、台湾国语、22 种中文方言及中英日同句混说，支持热词增强与 GPU 加速。",
        license: "Apache-2.0",
        hardware_req: "16 GB 内存 · 4 GB+ 独显 / 16 GB+ Apple Silicon",
        ram_vram_req: "约 2.8–3.4 GB 显存/内存",
        expected_latency: "约 180–420 ms",
        total_size_bytes: 2_165_035_232 + 355_709_376,
        files: FILES_AI_QWEN3_1_7B_GGUF,
    },
];

pub fn find_voice_model(model_id: &str) -> Option<&'static VoiceModelSpec> {
    VOICE_MODEL_CATALOG.iter().find(|m| m.id == model_id)
}

#[derive(Debug, Clone, Copy)]
pub struct SherpaRuntimeSpec {
    pub filename: &'static str,
    pub url: &'static str,
    pub size_bytes: u64,
    pub sha256: &'static str,
}

pub fn resolve_sherpa_runtime_spec() -> Option<SherpaRuntimeSpec> {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        return Some(SherpaRuntimeSpec {
            filename: "sherpa-onnx-v2.0.4-win-x64-shared-MT-Release-no-tts-lib.tar.bz2",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/sherpa-onnx-v2.0.4-win-x64-shared-MT-Release-no-tts-lib.tar.bz2",
            size_bytes: 8_477_986,
            sha256: "cb82aa455d4058ab68b64ba0db79f35aabc407c93b679608116555ea1b6a18ae",
        });
    }
    #[cfg(target_os = "macos")]
    {
        return Some(SherpaRuntimeSpec {
            filename: "sherpa-onnx-v2.0.4-osx-universal2-shared-no-tts-lib.tar.bz2",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/sherpa-onnx-v2.0.4-osx-universal2-shared-no-tts-lib.tar.bz2",
            size_bytes: 20_060_312,
            sha256: "0f39ddf8f652b8753547c54e649190fdb406feb700e6c65df3ce0b19b30ebaa0",
        });
    }
    #[allow(unreachable_code)]
    None
}

// ============================================================================
// Status / Progress / HUD / Result DTOs
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceModelView {
    pub id: String,
    pub track: String,
    pub lang_scope: String,
    pub engine: String,
    pub desktop_only: bool,
    pub builtin: bool,
    pub name: String,
    pub badge: String,
    pub summary: String,
    pub license: String,
    pub hardware_req: String,
    pub ram_vram_req: String,
    pub expected_latency: String,
    pub total_size_bytes: u64,
    pub installed: bool,
    pub disk_bytes: u64,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VoiceTaskProgress {
    pub task_id: u64,
    pub phase: String, // "idle" | "downloading" | "verifying" | "extracting" | "starting" | "done" | "cancelled" | "error"
    pub busy: bool,
    pub target_model_id: String,
    pub message: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_bps: u64,
    pub percent: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceStatus {
    pub voice_dir: String,
    pub sherpa_runtime_installed: bool,
    pub sherpa_runtime_builtin: bool,
    pub sherpa_runtime_version: String,
    pub sherpa_runtime_bytes: u64,
    pub llama_runtime_installed: bool,
    pub llama_asr_running: bool,
    pub llama_asr_port: u16,
    pub llama_asr_model_id: String,
    pub llama_asr_backend: String,
    pub lan_relay_running: bool,
    pub lan_relay_port: u16,
    pub lan_relay_urls: Vec<String>,
    pub total_disk_bytes: u64,
    pub models: Vec<VoiceModelView>,
    pub task: VoiceTaskProgress,
    pub accent_memory: String, // "auto" | "zh_cn" | "zh_tw"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceHudSnapshot {
    pub state: String, // "idle" | "listening" | "limit_reached" | "processing" | "done" | "error"
    pub track: String, // "base" | "ai"
    #[serde(default)]
    pub capture_id: u64,
    #[serde(default)]
    pub is_remote: bool,
    pub lang_badge: String,
    pub variant_badge: String, // "自动" | "简" | "臺"
    pub level: u16,            // 0..=1000
    pub bars: [u8; 12],        // 0..=100
    pub duration_ms: u64,
    pub preview_text: String,
    pub error: String,
    pub updated_at_ms: i64,
}

impl Default for VoiceHudSnapshot {
    fn default() -> Self {
        Self {
            state: "idle".to_string(),
            track: "base".to_string(),
            capture_id: 0,
            is_remote: false,
            lang_badge: "中".to_string(),
            variant_badge: "自动".to_string(),
            level: 0,
            bars: [0; 12],
            duration_ms: 0,
            preview_text: String::new(),
            error: String::new(),
            updated_at_ms: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceTranscribeResult {
    pub ok: bool,
    pub text: String,
    pub raw_text: String,
    pub track: String,
    pub model_id: String,
    pub detected_lang: String,
    pub detected_variant: String, // "zh_cn" | "zh_tw" | "en" | "ja" | "dialect"
    pub dialect_label: String,
    pub latency_ms: u64,
    pub error: String,
}

// ============================================================================
// Directory Layout & Task Progress State
// ============================================================================

pub fn voice_root(data_dir: &Path) -> PathBuf {
    data_dir.join("voice_asr")
}

pub fn sherpa_runtime_dir(data_dir: &Path) -> PathBuf {
    voice_root(data_dir).join("runtime").join("sherpa-onnx")
}

/// N07: Hash-addressed immutable Sherpa runtime dir so Studio & Server NEVER delete each other's loaded DLLs!
pub fn sherpa_verified_runtime_dir(data_dir: &Path, spec: &SherpaRuntimeSpec) -> PathBuf {
    let prefix: String = spec.sha256.chars().take(16).collect();
    voice_root(data_dir)
        .join("runtime")
        .join(format!("sherpa-{prefix}"))
}

pub fn sherpa_archive_path(data_dir: &Path, spec: &SherpaRuntimeSpec) -> PathBuf {
    voice_root(data_dir)
        .join("runtime")
        .join("archives")
        .join(spec.filename)
}

pub fn voice_model_dir(data_dir: &Path, model_id: &str) -> PathBuf {
    voice_root(data_dir).join("models").join(model_id)
}

/// Platform policy: Desktop (Windows / macOS) bundles Track A base voice models inside the installer/app;
/// Android downloads lightweight Track A base models on demand inside the app so the APK stays compact (~50 MB)
/// and remains compatible with all existing in-app OTA updaters.
#[inline]
pub const fn is_base_voice_builtin_on_platform() -> bool {
    !cfg!(any(target_os = "android", target_os = "ios"))
}

/// Ordered candidate roots for bundled read-only built-in Track A voice models & verified sherpa-onnx runtime:
/// - Windows install/portable: `<exe_dir>/voice_builtin`
/// - macOS bundle: `XingYuIME.app/Contents/Resources/voice_builtin` (and `<exe_dir>/voice_builtin`)
/// - Android APK-staged builtin dir: `<data_dir>/voice_builtin`
pub fn bundled_voice_roots(data_dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if !out.iter().any(|x| x == &p) {
            out.push(p);
        }
    };
    #[cfg(test)]
    if let Some(env_dir) = std::env::var_os("XINGYU_VOICE_BUILTIN_DIR") {
        if !env_dir.is_empty() {
            push_unique(PathBuf::from(env_dir));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            push_unique(dir.join("voice_builtin"));
            #[cfg(target_os = "macos")]
            if let Some(contents) = dir.parent() {
                push_unique(contents.join("Resources").join("voice_builtin"));
            }
        }
    }
    push_unique(data_dir.join("voice_builtin"));
    out
}

fn bundled_sherpa_verified_runtime_dir(root: &Path, spec: &SherpaRuntimeSpec) -> PathBuf {
    let prefix: String = spec.sha256.chars().take(16).collect();
    root.join("runtime").join(format!("sherpa-{prefix}"))
}

fn bundled_sherpa_archive_path(root: &Path, spec: &SherpaRuntimeSpec) -> PathBuf {
    root.join("runtime").join("archives").join(spec.filename)
}

fn bundled_model_archive_path(root: &Path, spec: &VoiceModelSpec) -> Option<PathBuf> {
    let f = spec.files.first()?;
    if !f.is_tar_bz2 {
        return None;
    }
    Some(root.join("models").join("archives").join(f.filename))
}

/// B02: On macOS, bundled `sherpa-onnx` dylibs MUST live signed inside `XingYuIME.app/Contents/Frameworks/`
/// (NOT inside an unsigned `.tar.bz2` archive in `Contents/Resources/`, which Apple `notarytool` rejects!).
#[cfg(target_os = "macos")]
fn find_bundled_macos_framework_sherpa_runtime() -> Option<(PathBuf, PathBuf)> {
    let exe = std::env::current_exe().ok()?;
    let contents = exe.parent()?.parent()?;
    let fw = contents.join("Frameworks");
    locate_sherpa_c_api_lib_in_dir(&fw)
}

#[cfg(not(target_os = "macos"))]
fn find_bundled_macos_framework_sherpa_runtime() -> Option<(PathBuf, PathBuf)> {
    None
}

#[derive(Clone, PartialEq, Eq)]
struct BundledArchiveCacheKey {
    expected_sha: String,
    size_bytes: u64,
    mtime_ns: u128,
}

fn bundled_archive_verify_cache() -> &'static Mutex<HashMap<PathBuf, (BundledArchiveCacheKey, bool)>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (BundledArchiveCacheKey, bool)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// VOICE03: Metadata-cached check for bundled `.tar.bz2` archives during frequent UI status polls
/// (avoids re-hashing ~170 MiB every 300ms on macOS while extraction still runs full uncached SHA-256!).
fn find_verified_bundled_model_archive_cached(
    data_dir: &Path,
    spec: &VoiceModelSpec,
) -> Option<PathBuf> {
    let f = spec.files.first()?;
    if !f.is_tar_bz2 {
        return None;
    }
    for root in bundled_voice_roots(data_dir) {
        let Some(arch) = bundled_model_archive_path(&root, spec) else {
            continue;
        };
        let Ok(md) = fs::metadata(&arch) else {
            continue;
        };
        if md.len() != f.size_bytes {
            continue;
        }
        let mtime_ns = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let key = BundledArchiveCacheKey {
            expected_sha: f.sha256.to_ascii_lowercase(),
            size_bytes: md.len(),
            mtime_ns,
        };
        if let Ok(guard) = bundled_archive_verify_cache().lock() {
            if let Some((ck, ok)) = guard.get(&arch) {
                if *ck == key {
                    if *ok {
                        return Some(arch);
                    }
                    continue;
                }
            }
        }
        let ok = verify_file_sha256(&arch, f.sha256).unwrap_or(false);
        if let Ok(mut guard) = bundled_archive_verify_cache().lock() {
            if guard.len() > 32 {
                guard.clear();
            }
            guard.insert(arch.clone(), (key, ok));
        }
        if ok {
            return Some(arch);
        }
    }
    None
}

/// CI03: Checks for a compile-time SHA-256-verified bundled `.tar.bz2` model archive under `voice_builtin/models/archives/`
/// (used on macOS to keep the signed `.app` under the 250 MiB legacy updater cap while keeping Track A 100% offline!).
fn find_verified_bundled_model_archive(data_dir: &Path, spec: &VoiceModelSpec) -> Option<PathBuf> {
    let f = spec.files.first()?;
    if !f.is_tar_bz2 {
        return None;
    }
    for root in bundled_voice_roots(data_dir) {
        if let Some(arch) = bundled_model_archive_path(&root, spec) {
            if fs::metadata(&arch).map(|m| m.len()).unwrap_or(0) == f.size_bytes
                && verify_file_sha256(&arch, f.sha256).unwrap_or(false)
            {
                return Some(arch);
            }
        }
    }
    None
}

/// Fast existence/size check for bundled model archive (used in UI status polls without hashing 170 MB every poll).
/// VOICE01: Resolves the active model directory. Track A built-in models prefer a manifest-verified
/// bundled `voice_builtin/models/<id>` directory read-only (zero duplication into user AppData) and
/// fall back to `data_dir/voice_asr/models/<id>` whenever the bundled copy is missing or damaged.
pub fn resolve_voice_model_dir(data_dir: &Path, spec: &VoiceModelSpec) -> PathBuf {
    if spec.track == VoiceTrack::Base {
        let expected_arch_sha = spec.files.first().map(|f| f.sha256);
        for root in bundled_voice_roots(data_dir) {
            let cand = root.join("models").join(spec.id);
            if is_voice_model_dir_valid(&cand, spec)
                && verify_voice_model_manifest(&cand, expected_arch_sha)
            {
                return cand;
            }
        }
    }
    voice_model_dir(data_dir, spec.id)
}

/// VOICE01: Ensures an extracted, manifest-verified directory exists for `spec` (extracting from a
/// SHA-256-verified bundled `.tar.bz2` archive atomically into `data_dir/voice_asr/models/<id>` on
/// first use or when the bundled directory is missing/damaged).
pub fn ensure_voice_model_ready_dir(data_dir: &Path, spec: &VoiceModelSpec) -> Result<PathBuf, String> {
    let dir = resolve_voice_model_dir(data_dir, spec);
    let expected_arch_sha = spec.files.first().map(|f| f.sha256);
    let dir_ready = match spec.engine {
        VoiceEngineKind::LlamaServerAsr => is_voice_model_dir_valid(&dir, spec),
        _ => {
            is_voice_model_dir_valid(&dir, spec)
                && (spec.track != VoiceTrack::Base
                    || verify_voice_model_manifest(&dir, expected_arch_sha))
        }
    };
    if dir_ready {
        return Ok(dir);
    }
    if spec.track == VoiceTrack::Base {
        if let Some(arch) = find_verified_bundled_model_archive(data_dir, spec) {
            let _lock = local_ai::acquire_blocking_dir_lock(
                &voice_root(data_dir).join(format!(".voice_model_{}.lock", spec.id)),
            )?;
            let recheck = resolve_voice_model_dir(data_dir, spec);
            if is_voice_model_dir_valid(&recheck, spec)
                && verify_voice_model_manifest(&recheck, expected_arch_sha)
            {
                return Ok(recheck);
            }
            let dest = voice_model_dir(data_dir, spec.id);
            extract_tar_bz2_to_dir(&arch, &dest, None, expected_arch_sha)?;
            if is_voice_model_dir_valid(&dest, spec)
                && verify_voice_model_manifest(&dest, expected_arch_sha)
            {
                return Ok(dest);
            }
        }
        if is_base_voice_builtin_on_platform() {
            return Err(format!(
                "内置基础语音模型「{}」缺失或校验失败，请检查应用安装目录中的内置语音资源",
                spec.name
            ));
        }
        return Err(format!(
            "基础语音模型「{}」尚未下载，请先在「设置 → AI 与语音」中按需下载",
            spec.name
        ));
    }
    Err(format!("语音模型「{}」尚未下载，请先在设置中一键安装", spec.name))
}

fn voice_server_state_path(data_dir: &Path) -> PathBuf {
    voice_root(data_dir).join("voice_server.json")
}

fn voice_lan_relay_state_path(data_dir: &Path) -> PathBuf {
    voice_root(data_dir).join("lan_relay.json")
}

fn voice_task_lock() -> &'static Mutex<VoiceTaskProgress> {
    static LOCK: OnceLock<Mutex<VoiceTaskProgress>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(VoiceTaskProgress::default()))
}

fn next_voice_task_id() -> u64 {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    SEQ.fetch_add(1, Ordering::Relaxed)
}

struct TaskCancelRegistry {
    active_id: u64,
    cancelled: bool,
}

fn cancel_registry() -> &'static (Mutex<TaskCancelRegistry>, Condvar) {
    static REG: OnceLock<(Mutex<TaskCancelRegistry>, Condvar)> = OnceLock::new();
    REG.get_or_init(|| {
        (
            Mutex::new(TaskCancelRegistry {
                active_id: 0,
                cancelled: false,
            }),
            Condvar::new(),
        )
    })
}

/// B03: Strictly require a non-zero `expected_task_id` matching the active download task (zero never wildcards!).
pub fn cancel_voice_task(expected_task_id: u64) -> bool {
    if expected_task_id == 0 {
        return false;
    }
    let (mu, cv) = cancel_registry();
    if let Ok(mut g) = mu.lock() {
        if g.active_id == 0 || g.active_id != expected_task_id {
            return false;
        }
        g.cancelled = true;
        cv.notify_all();
        true
    } else {
        false
    }
}

fn is_task_cancelled(task_id: u64) -> bool {
    let (mu, _) = cancel_registry();
    mu.lock()
        .map(|g| g.active_id == task_id && g.cancelled)
        .unwrap_or(false)
}

fn begin_voice_task(model_id: &str, msg: &str) -> Result<u64, String> {
    let mut prog = voice_task_lock()
        .lock()
        .map_err(|_| "语音任务锁异常".to_string())?;
    if prog.busy {
        return Err("已有语音模型下载或部署任务正在进行，请稍候或先取消".to_string());
    }
    let tid = next_voice_task_id();
    let (mu, _) = cancel_registry();
    if let Ok(mut c) = mu.lock() {
        c.active_id = tid;
        c.cancelled = false;
    }
    *prog = VoiceTaskProgress {
        task_id: tid,
        phase: "downloading".to_string(),
        busy: true,
        target_model_id: model_id.to_string(),
        message: msg.to_string(),
        downloaded_bytes: 0,
        total_bytes: 0,
        speed_bps: 0,
        percent: 0.0,
    };
    Ok(tid)
}

fn update_voice_task<F: FnOnce(&mut VoiceTaskProgress)>(task_id: u64, f: F) {
    if let Ok(mut prog) = voice_task_lock().lock() {
        if prog.task_id == task_id {
            f(&mut prog);
        }
    }
}

fn finish_voice_task_progress(task_id: u64, phase: &str, msg: &str) {
    if let Ok(mut prog) = voice_task_lock().lock() {
        if prog.task_id == task_id {
            prog.busy = false;
            prog.phase = phase.to_string();
            prog.message = msg.to_string();
            if phase == "done" {
                prog.percent = 100.0;
            }
        }
    }
}

/// R501: Atomically closes the cancel window under `cancel_registry` lock ONCE for ANY terminal outcome
/// (done, error, or cancelled), returning whether a cancel was accepted before lockout!
/// After this returns, `cancel_voice_task(task_id)` is guaranteed to return `false`.
fn close_voice_task_cancel_window(task_id: u64) -> bool {
    let (mu, _) = cancel_registry();
    if let Ok(mut c) = mu.lock() {
        let was_cancelled = c.active_id == task_id && c.cancelled;
        if c.active_id == task_id {
            c.active_id = 0;
            c.cancelled = false;
        }
        was_cancelled
    } else {
        false
    }
}

pub fn current_voice_task_progress() -> VoiceTaskProgress {
    voice_task_lock()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

fn dir_size_bytes(path: &Path) -> u64 {
    if !path.exists() {
        return 0;
    }
    if path.is_file() {
        return fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    }
    let mut sum = 0u64;
    if let Ok(rd) = fs::read_dir(path) {
        for entry in rd.flatten() {
            let p = entry.path();
            if let Ok(md) = fs::symlink_metadata(&p) {
                if md.file_type().is_symlink() {
                    continue;
                }
                if md.is_dir() {
                    sum = sum.saturating_add(dir_size_bytes(&p));
                } else if md.is_file() {
                    sum = sum.saturating_add(md.len());
                }
            }
        }
    }
    sum
}

fn locate_sherpa_c_api_lib_in_dir(root: &Path) -> Option<(PathBuf, PathBuf)> {
    if !root.is_dir() {
        return None;
    }
    #[cfg(target_os = "windows")]
    let (ort_name, api_name) = ("onnxruntime.dll", "sherpa-onnx-c-api.dll");
    #[cfg(target_os = "macos")]
    let (ort_name, api_name) = ("libonnxruntime.dylib", "libsherpa-onnx-c-api.dylib");
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let (ort_name, api_name) = ("libonnxruntime.so", "libsherpa-onnx-c-api.so");

    fn walk(
        dir: &Path,
        ort_name: &str,
        api_name: &str,
        found_ort: &mut Option<PathBuf>,
        found_api: &mut Option<PathBuf>,
        depth: usize,
    ) {
        if depth > 4 || (found_ort.is_some() && found_api.is_some()) {
            return;
        }
        let Ok(rd) = fs::read_dir(dir) else { return };
        for entry in rd.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if p.is_file() {
                if found_ort.is_none()
                    && (name == ort_name
                        || (name.starts_with("libonnxruntime.") && name.ends_with(".dylib")))
                {
                    *found_ort = Some(p);
                } else if found_api.is_none() && name == api_name {
                    *found_api = Some(p);
                }
            } else if p.is_dir() {
                walk(&p, ort_name, api_name, found_ort, found_api, depth + 1);
            }
        }
    }
    let mut found_ort = None;
    let mut found_api = None;
    walk(root, ort_name, api_name, &mut found_ort, &mut found_api, 0);
    match (found_ort, found_api) {
        (Some(o), Some(a)) => Some((o, a)),
        // Require BOTH ort and c-api libs on Windows/macOS so missing onnxruntime.dll is never treated as healthy!
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        (None, Some(a)) => Some((a.clone(), a)),
        _ => None,
    }
}

/// R301 + N22: Strictly locates Sherpa libraries ONLY inside hash-addressed verified runtime directories
/// (checking bundled read-only `voice_builtin` first, then writable `data_dir/voice_asr`).
pub fn locate_sherpa_c_api_lib(data_dir: &Path) -> Option<(PathBuf, PathBuf)> {
    if let Some(pair) = find_bundled_macos_framework_sherpa_runtime() {
        return Some(pair);
    }
    let rs = resolve_sherpa_runtime_spec()?;
    for root in bundled_voice_roots(data_dir) {
        let imm = bundled_sherpa_verified_runtime_dir(&root, &rs);
        if let Some(pair) = locate_sherpa_c_api_lib_in_dir(&imm) {
            return Some(pair);
        }
    }
    let imm = sherpa_verified_runtime_dir(data_dir, &rs);
    locate_sherpa_c_api_lib_in_dir(&imm)
}

fn find_file_in_dir(dir: &Path, predicate: impl Fn(&str) -> bool + Copy) -> Option<PathBuf> {
    fn walk(dir: &Path, pred: &dyn Fn(&str) -> bool, depth: usize) -> Option<PathBuf> {
        if depth > 4 {
            return None;
        }
        let Ok(rd) = fs::read_dir(dir) else {
            return None;
        };
        let mut subdirs = Vec::new();
        for entry in rd.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if p.is_file() && pred(&name) {
                return Some(p);
            } else if p.is_dir() {
                subdirs.push(p);
            }
        }
        for sd in subdirs {
            if let Some(found) = walk(&sd, pred, depth + 1) {
                return Some(found);
            }
        }
        None
    }
    walk(dir, &predicate, 0)
}

fn find_dir_in_dir(dir: &Path, target_name: &str) -> Option<PathBuf> {
    fn walk(dir: &Path, target: &str, depth: usize) -> Option<PathBuf> {
        if depth > 4 {
            return None;
        }
        let Ok(rd) = fs::read_dir(dir) else {
            return None;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if entry.file_name().to_string_lossy() == target {
                    return Some(p);
                }
                if let Some(found) = walk(&p, target, depth + 1) {
                    return Some(found);
                }
            }
        }
        None
    }
    walk(dir, target_name, 0)
}

fn is_voice_model_dir_valid(dir: &Path, spec: &VoiceModelSpec) -> bool {
    if !dir.exists() {
        return false;
    }
    match spec.engine {
        VoiceEngineKind::LlamaServerAsr => spec
            .files
            .iter()
            .all(|f| dir.join(f.filename).is_file()),
        VoiceEngineKind::SherpaTransducer => {
            find_file_in_dir(dir, |n| n.starts_with("encoder") && n.ends_with(".onnx")).is_some()
                && find_file_in_dir(dir, |n| n.starts_with("decoder") && n.ends_with(".onnx"))
                    .is_some()
                && find_file_in_dir(dir, |n| n.starts_with("joiner") && n.ends_with(".onnx"))
                    .is_some()
                && find_file_in_dir(dir, |n| n == "tokens.txt").is_some()
        }
        VoiceEngineKind::SherpaMoonshineV2 => {
            find_file_in_dir(dir, |n| {
                n.starts_with("encoder") && (n.ends_with(".ort") || n.ends_with(".onnx"))
            })
            .is_some()
                && find_file_in_dir(dir, |n| {
                    n.starts_with("decoder") && (n.ends_with(".ort") || n.ends_with(".onnx"))
                })
                .is_some()
                && find_file_in_dir(dir, |n| n == "tokens.txt").is_some()
        }
        VoiceEngineKind::SherpaSenseVoice => {
            find_file_in_dir(dir, |n| n.ends_with(".onnx")).is_some()
                && find_file_in_dir(dir, |n| n == "tokens.txt").is_some()
        }
        VoiceEngineKind::SherpaQwen3Asr => {
            find_file_in_dir(dir, |n| n.contains("conv_frontend") && n.ends_with(".onnx"))
                .is_some()
                && find_file_in_dir(dir, |n| n.starts_with("encoder") && n.ends_with(".onnx"))
                    .is_some()
                && find_file_in_dir(dir, |n| n.starts_with("decoder") && n.ends_with(".onnx"))
                    .is_some()
                && find_dir_in_dir(dir, "tokenizer").is_some()
        }
    }
}

pub const VOICE_MODEL_MANIFEST_FILE: &str = ".xingyu_manifest.sha256";

fn path_to_manifest_rel(p: &Path) -> String {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn write_voice_model_manifest(dir: &Path, archive_sha256: Option<&str>) -> Result<(), String> {
    let no_cancel = AtomicBool::new(false);
    let mut map = local_ai::collect_dir_file_sha256_map(dir, &no_cancel)?;
    map.remove(Path::new(VOICE_MODEL_MANIFEST_FILE));
    let mut entries: Vec<(String, String)> = map
        .into_iter()
        .map(|(p, sha)| (path_to_manifest_rel(&p), sha))
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = String::new();
    if let Some(asha) = archive_sha256 {
        out.push_str(&format!("# archive-sha256: {}\n", asha.to_ascii_lowercase()));
    }
    for (rel, sha) in entries {
        let sz = fs::metadata(dir.join(&rel)).map(|m| m.len()).unwrap_or(0);
        out.push_str(&format!("{sz} {sha} {rel}\n"));
    }
    atomic_write_bytes(&dir.join(VOICE_MODEL_MANIFEST_FILE), out.as_bytes())
        .map_err(|e| format!("写入模型校验清单失败: {e}"))
}

#[derive(Clone, PartialEq, Eq)]
struct ManifestCacheKey {
    expected_arch_sha: Option<String>,
    entries: Vec<(String, u64, u128)>,
}

fn manifest_verify_cache() -> &'static Mutex<HashMap<PathBuf, (ManifestCacheKey, bool)>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (ManifestCacheKey, bool)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// VOICE03: Captures sorted `(relative_path, size_bytes, mtime_ns)` for EVERY regular file in `dir`
/// so renaming, truncating, adding, deleting, or editing any file immediately invalidates the cache!
fn stat_dir_fingerprint(dir: &Path) -> Option<Vec<(String, u64, u128)>> {
    let mut stack = vec![dir.to_path_buf()];
    let mut entries: Vec<(String, u64, u128)> = Vec::new();
    while let Some(cur) = stack.pop() {
        let rd = fs::read_dir(&cur).ok()?;
        for entry in rd.flatten() {
            let p = entry.path();
            let md = fs::symlink_metadata(&p).ok()?;
            if md.is_dir() {
                stack.push(p);
            } else if md.is_file() {
                let rel = p.strip_prefix(dir).ok()?;
                let mtime_ns = md
                    .modified()
                    .ok()
                    .and_then(|mt| mt.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|dur| dur.as_nanos())
                    .unwrap_or(0);
                entries.push((path_to_manifest_rel(rel), md.len(), mtime_ns));
            }
        }
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Some(entries)
}

/// UP06 + AND04 + CI05 + VOICE03: Cryptographically verifies every file in an extracted ONNX model directory
/// against `.xingyu_manifest.sha256` (including archive digest match, size, SHA-256, and zero extra/missing files),
/// caching the verified result keyed by full per-file `(rel_path, size, mtime)` fingerprint!
pub fn verify_voice_model_manifest(dir: &Path, expected_archive_sha: Option<&str>) -> bool {
    let want_key = stat_dir_fingerprint(dir).map(|entries| ManifestCacheKey {
        expected_arch_sha: expected_archive_sha.map(|s| s.to_ascii_lowercase()),
        entries,
    });
    if let Some(ref k) = want_key {
        if let Ok(guard) = manifest_verify_cache().lock() {
            if let Some((cached_k, cached_ok)) = guard.get(dir) {
                if cached_k == k {
                    return *cached_ok;
                }
            }
        }
    }
    let ok = verify_voice_model_manifest_uncached(dir, expected_archive_sha);
    if let Some(k) = want_key {
        if let Ok(mut guard) = manifest_verify_cache().lock() {
            if guard.len() > 64 {
                guard.clear();
            }
            guard.insert(dir.to_path_buf(), (k, ok));
        }
    }
    ok
}

fn verify_voice_model_manifest_uncached(dir: &Path, expected_archive_sha: Option<&str>) -> bool {
    let mf_path = dir.join(VOICE_MODEL_MANIFEST_FILE);
    let Ok(raw) = fs::read_to_string(&mf_path) else {
        return false;
    };
    let mut declared_archive_sha: Option<String> = None;
    let mut expected: HashMap<String, (u64, String)> = HashMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("# archive-sha256:") {
            declared_archive_sha = Some(rest.trim().to_ascii_lowercase());
            continue;
        }
        if trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(3, ' ');
        let Some(sz_s) = parts.next() else { return false };
        let Some(sha) = parts.next() else { return false };
        let Some(rel) = parts.next() else { return false };
        let Ok(sz) = sz_s.parse::<u64>() else { return false };
        if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return false;
        }
        expected.insert(rel.to_string(), (sz, sha.to_ascii_lowercase()));
    }
    if expected.is_empty() {
        return false;
    }
    if let Some(want_arch) = expected_archive_sha {
        if declared_archive_sha.as_deref() != Some(want_arch.to_ascii_lowercase().as_str()) {
            return false;
        }
    }
    let no_cancel = AtomicBool::new(false);
    let Ok(mut actual_raw) = local_ai::collect_dir_file_sha256_map(dir, &no_cancel) else {
        return false;
    };
    actual_raw.remove(Path::new(VOICE_MODEL_MANIFEST_FILE));
    let actual: HashMap<String, String> = actual_raw
        .into_iter()
        .map(|(p, sha)| (path_to_manifest_rel(&p), sha))
        .collect();
    if actual.len() != expected.len() {
        return false;
    }
    for (rel, (exp_sz, exp_sha)) in &expected {
        let Some(act_sha) = actual.get(rel) else {
            return false;
        };
        let act_sz = fs::metadata(dir.join(rel)).map(|m| m.len()).unwrap_or(0);
        if act_sz != *exp_sz || !act_sha.eq_ignore_ascii_case(exp_sha) {
            return false;
        }
    }
    true
}

/// UP06 / B03 / AND07: Full cryptographic integrity check for ANY voice model (GGUF SHA-256 or ONNX manifest/bundled archive).
pub fn verify_voice_model_integrity(data_dir: &Path, spec: &VoiceModelSpec) -> bool {
    let dir = resolve_voice_model_dir(data_dir, spec);
    match spec.engine {
        VoiceEngineKind::LlamaServerAsr => spec.files.iter().all(|f| {
            let p = dir.join(f.filename);
            fs::metadata(&p).map(|m| m.len()).unwrap_or(0) == f.size_bytes
                && verify_file_sha256(&p, f.sha256).unwrap_or(false)
        }),
        _ => {
            let expected_arch_sha = spec.files.first().map(|f| f.sha256);
            if is_voice_model_dir_valid(&dir, spec)
                && verify_voice_model_manifest(&dir, expected_arch_sha)
            {
                return true;
            }
            if spec.track == VoiceTrack::Base
                && find_verified_bundled_model_archive(data_dir, spec).is_some()
            {
                return true;
            }
            false
        }
    }
}

pub fn is_voice_model_installed(data_dir: &Path, spec: &VoiceModelSpec) -> bool {
    if spec.track == VoiceTrack::Base {
        return verify_voice_model_integrity(data_dir, spec);
    }
    let dir = resolve_voice_model_dir(data_dir, spec);
    is_voice_model_dir_valid(&dir, spec)
}

/// UP04: Detects whether a Track B model has any real install trace on disk (ignoring `.part`/`.tmp`/`.lock`
/// files left by an interrupted download so unfinished multi-GB downloads are never auto-resumed!).
pub fn has_voice_model_install_trace(data_dir: &Path, spec: &VoiceModelSpec) -> bool {
    if is_voice_model_installed(data_dir, spec) {
        return true;
    }
    let dir = voice_model_dir(data_dir, spec.id);
    if !dir.is_dir() {
        return false;
    }
    let mut stack = vec![(dir, 0usize)];
    while let Some((cur, depth)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if p.is_file() {
                if !name.ends_with(".part") && !name.ends_with(".tmp") && !name.ends_with(".lock") {
                    return true;
                }
            } else if p.is_dir() && depth < 2 {
                stack.push((p, depth + 1));
            }
        }
    }
    false
}

/// B10 + AND06: Removes stranded legacy local Track B (`ai_*`) model directories AND cached/partial
/// download artifacts on mobile devices upgrading from <=v1.4.0, reporting freed bytes strictly on
/// verified removal and surfacing any removal errors.
pub fn cleanup_legacy_mobile_ai_models(data_dir: &Path) -> (u64, Vec<String>) {
    let mut freed = 0u64;
    let mut errors = Vec::new();
    let cache_dir = voice_root(data_dir).join("downloads");
    for spec in VOICE_MODEL_CATALOG {
        if spec.track == VoiceTrack::Ai {
            let dir = voice_model_dir(data_dir, spec.id);
            if dir.exists() {
                let sz = dir_size_bytes(&dir);
                match fs::remove_dir_all(&dir) {
                    Ok(()) => freed = freed.saturating_add(sz),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => errors.push(format!("{}: {e}", dir.display())),
                }
            }
            for f in spec.files {
                let part_appended = format!("{}.part", f.filename);
                for cand in [
                    cache_dir.join(f.filename),
                    cache_dir.join(f.filename).with_extension("part"),
                    cache_dir.join(&part_appended),
                ] {
                    if cand.exists() {
                        let sz = fs::metadata(&cand).map(|m| m.len()).unwrap_or(0);
                        match fs::remove_file(&cand) {
                            Ok(()) => freed = freed.saturating_add(sz),
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                            Err(e) => errors.push(format!("{}: {e}", cand.display())),
                        }
                    }
                }
            }
        }
    }
    (freed, errors)
}

// ============================================================================
// Download + SHA-256 + Pure-Rust Safe `.tar.bz2` Extraction
// ============================================================================

fn build_download_client() -> Result<reqwest::Client, String> {
    let https_only_redirect = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 10 {
            attempt.error("下载重定向次数过多")
        } else if attempt.url().scheme() != "https" {
            attempt.error("安全策略：禁止语音模型下载降级到明文 HTTP")
        } else {
            attempt.follow()
        }
    });
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .user_agent(format!("XingYuIME/{}", env!("CARGO_PKG_VERSION")))
        .redirect(https_only_redirect)
        .build()
        .map_err(|e| format!("初始化语音下载客户端失败: {e}"))
}

fn verify_file_sha256(path: &Path, expected_hex: &str) -> Result<bool, String> {
    let mut f = fs::File::open(path).map_err(|e| format!("打开校验文件失败: {e}"))?;
    let mut hasher = Sha256Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("读取校验文件失败: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize_hex().eq_ignore_ascii_case(expected_hex))
}

async fn download_verified_file(
    client: &reqwest::Client,
    urls: &[&str],
    dest_file: &Path,
    expected_sha256: &str,
    expected_size: u64,
    task_id: u64,
    base_downloaded: u64,
    grand_total: u64,
    label: &str,
) -> Result<(), String> {
    if dest_file.is_file() {
        update_voice_task(task_id, |p| {
            p.phase = "verifying".to_string();
            p.message = format!("正在校验本地已有文件 {label}…");
        });
        if verify_file_sha256(dest_file, expected_sha256)? {
            return Ok(());
        }
        let _ = fs::remove_file(dest_file);
    }
    if let Some(parent) = dest_file.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }
    let part_path = dest_file.with_extension("part");
    let mut last_err = String::new();

    for (idx, url) in urls.iter().enumerate() {
        for attempt in 0..2u8 {
            if is_task_cancelled(task_id) {
                let _ = fs::remove_file(&part_path);
                return Err("已取消下载".to_string());
            }
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(800)).await;
            }
            let mut resume_from = fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
            if resume_from > expected_size && expected_size > 0 {
                let _ = fs::remove_file(&part_path);
                resume_from = 0;
            }
            let mut req = client.get(*url);
            if resume_from > 0 {
                req = req.header("Range", format!("bytes={resume_from}-"));
            }
            let resp = match tokio::time::timeout(Duration::from_secs(20), req.send()).await {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => {
                    last_err = format!("下载源 {} 连接失败: {e}", idx + 1);
                    continue;
                }
                Err(_) => {
                    last_err = format!("下载源 {} 响应头超时（20 秒）", idx + 1);
                    continue;
                }
            };
            let status = resp.status();
            if status.as_u16() == 416 {
                let _ = fs::remove_file(&part_path);
                last_err = "断点范围失效，正在重试".to_string();
                continue;
            }
            if !status.is_success() {
                last_err = format!("下载源 {} 返回 HTTP {status}", idx + 1);
                continue;
            }
            let is_partial = status.as_u16() == 206;
            let mut written = if is_partial { resume_from } else { 0 };
            let mut file = if is_partial {
                fs::OpenOptions::new()
                    .append(true)
                    .open(&part_path)
                    .map_err(|e| format!("打开续传临时文件失败: {e}"))?
            } else {
                fs::File::create(&part_path).map_err(|e| format!("创建临时文件失败: {e}"))?
            };
            let file_total = if is_partial {
                resp.content_length()
                    .map(|rem| resume_from.saturating_add(rem))
                    .unwrap_or(expected_size)
            } else {
                resp.content_length().unwrap_or(expected_size)
            };
            let eff_grand_total = grand_total.max(base_downloaded.saturating_add(file_total));

            let mut resp = resp;
            let started = Instant::now();
            let mut win_at = started;
            let mut win_bytes = written;
            let mut last_emit = started;
            let mut speed_bps = 0u64;
            let mut stream_err: Option<String> = None;

            loop {
                if is_task_cancelled(task_id) {
                    drop(file);
                    let _ = fs::remove_file(&part_path);
                    return Err("已取消下载".to_string());
                }
                let chunk_res = tokio::time::timeout(READ_IDLE_TIMEOUT, resp.chunk()).await;
                let chunk = match chunk_res {
                    Ok(Ok(Some(c))) => c,
                    Ok(Ok(None)) => break,
                    Ok(Err(e)) => {
                        stream_err = Some(format!("下载流中断: {e}"));
                        break;
                    }
                    Err(_) => {
                        stream_err = Some("下载读取超时（30 秒无数据）".to_string());
                        break;
                    }
                };
                written = written.saturating_add(chunk.len() as u64);
                if written > MAX_ARCHIVE_BYTES {
                    drop(file);
                    let _ = fs::remove_file(&part_path);
                    return Err("文件体积超出安全上限".to_string());
                }
                file.write_all(&chunk)
                    .map_err(|e| format!("写入临时文件失败: {e}"))?;

                let now = Instant::now();
                let dt = now.duration_since(win_at).as_secs_f64();
                if dt >= 0.25 {
                    let inst = (written.saturating_sub(win_bytes) as f64 / dt) as u64;
                    speed_bps = if speed_bps > 0 {
                        ((speed_bps as f64 * 0.6) + (inst as f64 * 0.4)) as u64
                    } else {
                        inst
                    };
                    win_at = now;
                    win_bytes = written;
                }
                if now.duration_since(last_emit) >= Duration::from_millis(120) {
                    last_emit = now;
                    let total_dl = base_downloaded.saturating_add(written);
                    // N17: Cap file download phase strictly to 0..=94% so extract(95%)/start(97%)/done(100%) stays monotonic!
                    let pct = if eff_grand_total > 0 {
                        ((total_dl as f64 * 94.0) / eff_grand_total as f64).clamp(0.0, 94.0) as f32
                    } else {
                        0.0
                    };
                    update_voice_task(task_id, |p| {
                        p.phase = "downloading".to_string();
                        p.downloaded_bytes = total_dl;
                        p.total_bytes = eff_grand_total;
                        p.speed_bps = speed_bps;
                        p.percent = p.percent.max(pct);
                        p.message = format!("正在下载 {label}… {:.0}%", p.percent);
                    });
                }
            }
            let _ = file.flush();
            drop(file);
            if let Some(err) = stream_err {
                last_err = err;
                continue;
            }

            if is_task_cancelled(task_id) {
                let _ = fs::remove_file(&part_path);
                return Err("已取消下载".to_string());
            }
            update_voice_task(task_id, |p| {
                p.phase = "verifying".to_string();
                p.message = format!("正在校验 {label} SHA-256 哈希…");
            });
            if !verify_file_sha256(&part_path, expected_sha256)? {
                let _ = fs::remove_file(&part_path);
                last_err = format!("{label} SHA-256 校验不匹配（已删除损坏文件）");
                continue;
            }
            if is_task_cancelled(task_id) {
                let _ = fs::remove_file(&part_path);
                return Err("已取消下载".to_string());
            }
            if dest_file.exists() {
                let _ = fs::remove_file(dest_file);
            }
            fs::rename(&part_path, dest_file).map_err(|e| format!("落盘已校验文件失败: {e}"))?;
            return Ok(());
        }
    }
    // R308: Always re-check cancellation after retry loop exits (e.g. cancelled during final 30s read timeout!)
    if is_task_cancelled(task_id) {
        let _ = fs::remove_file(&part_path);
        return Err("已取消下载".to_string());
    }
    Err(if last_err.is_empty() {
        format!("下载 {label} 失败")
    } else {
        last_err
    })
}

fn unpack_tar_bz2_into_staging(
    archive_path: &Path,
    stage_dir: &Path,
    cancel_task_id: Option<u64>,
) -> Result<(), String> {
    let check_cancel = || -> Result<(), String> {
        if let Some(tid) = cancel_task_id {
            if is_task_cancelled(tid) {
                return Err("已取消下载".to_string());
            }
        }
        Ok(())
    };
    check_cancel()?;
    fs::create_dir_all(stage_dir).map_err(|e| format!("创建解包临时目录失败: {e}"))?;
    let f = fs::File::open(archive_path).map_err(|e| format!("打开压缩包失败: {e}"))?;
    let bz = bzip2_rs::DecoderReader::new(std::io::BufReader::new(f));
    let mut tar = tar::Archive::new(bz);
    let mut total_unpacked = 0u64;
    for entry_res in tar.entries().map_err(|e| format!("读取 tar 压缩包失败: {e}"))? {
        check_cancel()?;
        let mut entry = entry_res.map_err(|e| format!("读取 tar 条目失败: {e}"))?;
        let etype = entry.header().entry_type();
        if etype.is_symlink() || etype.is_hard_link() {
            continue;
        }
        let rel = entry
            .path()
            .map_err(|e| format!("解析压缩包路径失败: {e}"))?
            .to_path_buf();
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if !is_safe_archive_entry(&rel_str) {
            return Err(format!("压缩包包含非法路径: {rel_str}"));
        }
        let out_path = stage_dir.join(&rel);
        if etype.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| format!("创建目录失败: {e}"))?;
        } else if etype.is_file() {
            if let Some(p) = out_path.parent() {
                fs::create_dir_all(p).map_err(|e| format!("创建父目录失败: {e}"))?;
            }
            let sz = entry.size();
            total_unpacked = total_unpacked.saturating_add(sz);
            if total_unpacked > MAX_ARCHIVE_BYTES {
                return Err("解压体积超出安全上限".to_string());
            }
            let mut out_f =
                fs::File::create(&out_path).map_err(|e| format!("写入解压文件失败: {e}"))?;
            std::io::copy(&mut entry, &mut out_f)
                .map_err(|e| format!("解压文件内容失败: {e}"))?;
        }
    }
    check_cancel()
}

/// B04 + UP06: Cancellable tar.bz2 extraction for model directories with RAII TempDirGuard & `.xingyu_manifest.sha256`.
fn extract_tar_bz2_to_dir(
    archive_path: &Path,
    dest_dir: &Path,
    cancel_task_id: Option<u64>,
    archive_sha256: Option<&str>,
) -> Result<(), String> {
    let stage_dir = dest_dir.with_extension(format!("stage_{}", uuid::Uuid::new_v4().simple()));
    let mut guard = TempDirGuard::new(stage_dir.clone());
    unpack_tar_bz2_into_staging(archive_path, &stage_dir, cancel_task_id)?;
    write_voice_model_manifest(&stage_dir, archive_sha256)?;
    if let Some(parent) = dest_dir.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目标父目录失败: {e}"))?;
    }
    if dest_dir.exists() {
        fs::remove_dir_all(dest_dir).map_err(|e| format!("清理旧模型目录失败: {e}"))?;
    }
    fs::rename(&stage_dir, dest_dir).map_err(|e| format!("提交解压目录失败: {e}"))?;
    guard.disarm();
    Ok(())
}

fn verify_sherpa_pair_readonly(
    arch: &Path,
    imm: &Path,
    rs: &SherpaRuntimeSpec,
    cancel: &AtomicBool,
) -> Option<(PathBuf, PathBuf)> {
    let pair = locate_sherpa_c_api_lib_in_dir(imm)?;
    if fs::metadata(arch).map(|m| m.len()).unwrap_or(0) != rs.size_bytes
        || !verify_file_sha256(arch, rs.sha256).unwrap_or(false)
    {
        return None;
    }
    let manifest_opt = local_ai::runtime_manifest_cache()
        .lock()
        .ok()
        .and_then(|g| g.get(rs.sha256).cloned());
    let manifest = match manifest_opt {
        Some(m) => m,
        None => {
            let tmp = std::env::temp_dir().join(format!(
                "xy_sherpa_mf_{}_{}",
                std::process::id(),
                uuid::Uuid::new_v4().simple()
            ));
            let _guard = TempDirGuard::new(tmp.clone());
            if unpack_tar_bz2_into_staging(arch, &tmp, None).is_err() {
                return None;
            }
            let Ok(m) = local_ai::collect_dir_file_sha256_map(&tmp, cancel) else {
                return None;
            };
            if let Ok(mut g) = local_ai::runtime_manifest_cache().lock() {
                g.insert(rs.sha256.to_string(), m.clone());
            }
            m
        }
    };
    if local_ai::verify_dir_matches_manifest(imm, &manifest, cancel).unwrap_or(false) {
        Some(pair)
    } else {
        None
    }
}

fn find_verified_bundled_sherpa_runtime(
    data_dir: &Path,
    rs: &SherpaRuntimeSpec,
    cancel: &AtomicBool,
) -> Option<(PathBuf, PathBuf)> {
    for root in bundled_voice_roots(data_dir) {
        let arch = bundled_sherpa_archive_path(&root, rs);
        let imm = bundled_sherpa_verified_runtime_dir(&root, rs);
        if let Some(pair) = verify_sherpa_pair_readonly(&arch, &imm, rs, cancel) {
            return Some(pair);
        }
    }
    None
}

fn find_verified_bundled_sherpa_archive(
    data_dir: &Path,
    rs: &SherpaRuntimeSpec,
) -> Option<PathBuf> {
    for root in bundled_voice_roots(data_dir) {
        let arch = bundled_sherpa_archive_path(&root, rs);
        if fs::metadata(&arch).map(|m| m.len()).unwrap_or(0) == rs.size_bytes
            && verify_file_sha256(&arch, rs.sha256).unwrap_or(false)
        {
            return Some(arch);
        }
    }
    None
}

/// R301 + N07 + N22: Checks read-only bundled `voice_builtin/runtime` first with the exact same
/// compile-time SHA-256 archive + file-by-file manifest verification (zero Program Files writes).
/// Falls back to unpacking a bundled verified archive (macOS codesign-safe) or writable `data_dir/voice_asr/runtime` under `.sherpa_rt.lock`.
fn ensure_verified_sherpa_runtime(
    data_dir: &Path,
    cancel_task_id: Option<u64>,
) -> Result<(PathBuf, PathBuf), String> {
    if let Some(pair) = find_bundled_macos_framework_sherpa_runtime() {
        return Ok(pair);
    }
    let rs = resolve_sherpa_runtime_spec()
        .ok_or_else(|| "当前平台不支持 sherpa-onnx 桌面动态库".to_string())?;
    let no_cancel = AtomicBool::new(false);
    if let Some(pair) = find_verified_bundled_sherpa_runtime(data_dir, &rs, &no_cancel) {
        return Ok(pair);
    }
    let _lock = local_ai::acquire_blocking_dir_lock(&voice_root(data_dir).join(".sherpa_rt.lock"))?;
    let arch = find_verified_bundled_sherpa_archive(data_dir, &rs)
        .unwrap_or_else(|| sherpa_archive_path(data_dir, &rs));
    if !arch.is_file() {
        return Err("未找到已校验的 sherpa-onnx 语音引擎归档，请先在「语音输入」中点击一键下载".to_string());
    }
    let md = fs::metadata(&arch).map_err(|e| format!("读取 sherpa-onnx 归档失败: {e}"))?;
    if md.len() != rs.size_bytes || !verify_file_sha256(&arch, rs.sha256)? {
        return Err("sherpa-onnx 语音引擎归档 SHA-256 校验不匹配，已拒绝加载".to_string());
    }
    let imm_dir = sherpa_verified_runtime_dir(data_dir, &rs);
    let stage_dir = imm_dir.with_extension(format!("stage_{}", uuid::Uuid::new_v4().simple()));
    let mut guard = TempDirGuard::new(stage_dir.clone());
    unpack_tar_bz2_into_staging(&arch, &stage_dir, cancel_task_id)?;

    let Some((stage_ort, stage_api)) = locate_sherpa_c_api_lib_in_dir(&stage_dir) else {
        return Err("sherpa-onnx 压缩包缺少核心动态库，已拒绝部署".to_string());
    };
    let ort_rel = stage_ort
        .strip_prefix(&stage_dir)
        .map_err(|_| "计算 onnxruntime 相对路径失败".to_string())?
        .to_path_buf();
    let api_rel = stage_api
        .strip_prefix(&stage_dir)
        .map_err(|_| "计算 sherpa-onnx 相对路径失败".to_string())?
        .to_path_buf();

    let (cancel_flag, bridge_done) = if let Some(tid) = cancel_task_id {
        let (cf, bd) = spawn_task_cancel_bridge(tid);
        (cf, Some(bd))
    } else {
        (Arc::new(AtomicBool::new(false)), None)
    };
    let expected_manifest = local_ai::collect_dir_file_sha256_map(&stage_dir, &cancel_flag);
    let expected_manifest = match expected_manifest {
        Ok(m) => {
            if let Ok(mut g) = local_ai::runtime_manifest_cache().lock() {
                g.insert(rs.sha256.to_string(), m.clone());
            }
            m
        }
        Err(e) => {
            if let Some(bd) = bridge_done {
                bd.store(true, Ordering::Relaxed);
            }
            return Err(e);
        }
    };
    let matches_existing =
        local_ai::verify_dir_matches_manifest(&imm_dir, &expected_manifest, &cancel_flag);
    if let Some(bd) = bridge_done {
        bd.store(true, Ordering::Relaxed);
    }
    if matches_existing? {
        let ort = imm_dir.join(&ort_rel);
        let api = imm_dir.join(&api_rel);
        if ort.is_file() && api.is_file() {
            return Ok((ort, api));
        }
    }
    if let Some(tid) = cancel_task_id {
        if is_task_cancelled(tid) {
            return Err("已取消下载".to_string());
        }
    }
    if let Some(parent) = imm_dir.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目标父目录失败: {e}"))?;
    }
    if imm_dir.exists() {
        fs::remove_dir_all(&imm_dir).map_err(|e| format!("清理损坏的 sherpa-onnx 目录失败: {e}"))?;
    }
    fs::rename(&stage_dir, &imm_dir).map_err(|e| format!("提交 sherpa-onnx 目录失败: {e}"))?;
    guard.disarm();
    let ort = imm_dir.join(&ort_rel);
    let api = imm_dir.join(&api_rel);
    if !ort.is_file() || !api.is_file() {
        return Err("提交 sherpa-onnx 目录后未找到预期动态库".to_string());
    }
    Ok((ort, api))
}

/// R301 + N22 + B02: Verify bundled signed macOS Frameworks dylibs first, then read-only bundled runtime/archive,
/// then writable `sherpa-<sha16>` archive + file-set manifest!
pub fn is_sherpa_runtime_ready(data_dir: &Path) -> bool {
    if find_bundled_macos_framework_sherpa_runtime().is_some() {
        return true;
    }
    let Some(rs) = resolve_sherpa_runtime_spec() else {
        return true;
    };
    let no_cancel = AtomicBool::new(false);
    if find_verified_bundled_sherpa_runtime(data_dir, &rs, &no_cancel).is_some()
        || find_verified_bundled_sherpa_archive(data_dir, &rs).is_some()
    {
        return true;
    }
    let arch = sherpa_archive_path(data_dir, &rs);
    let imm = sherpa_verified_runtime_dir(data_dir, &rs);
    verify_sherpa_pair_readonly(&arch, &imm, &rs, &no_cancel).is_some()
}

fn spawn_task_cancel_bridge(task_id: u64) -> (Arc<AtomicBool>, Arc<AtomicBool>) {
    let cancel_flag = Arc::new(AtomicBool::new(is_task_cancelled(task_id)));
    let done_flag = Arc::new(AtomicBool::new(false));
    let cf = cancel_flag.clone();
    let df = done_flag.clone();
    let _ = std::thread::Builder::new()
        .name("xy-voice-cancel-bridge".to_string())
        .spawn(move || {
            let (mu, cv) = cancel_registry();
            while !df.load(Ordering::Relaxed) {
                if let Ok(g) = mu.lock() {
                    if g.active_id == task_id && g.cancelled {
                        cf.store(true, Ordering::Relaxed);
                        break;
                    }
                    let _ = cv.wait_timeout(g, Duration::from_millis(120));
                } else {
                    break;
                }
            }
        });
    (cancel_flag, done_flag)
}

pub async fn deploy_voice_model_async(
    data_dir: &Path,
    model_id: &str,
    download_source: &str,
    gpu_mode: &str,
) -> Result<VoiceStatus, String> {
    let spec = find_voice_model(model_id)
        .ok_or_else(|| format!("未知语音模型: {model_id}"))?;
    if cfg!(any(target_os = "android", target_os = "ios")) && spec.track == VoiceTrack::Ai {
        return Err("移动端支持按需下载轻量基础离线语音，高级 AI 语音请通过远程或局域网中继部署，不支持本地下载".to_string());
    }
    let task_id = begin_voice_task(model_id, &format!("准备部署「{}」…", spec.name))?;
    // R701 + R801: Track exact `(pid, pid_start_id)` and any process cleanup failure OUTSIDE the async block
    // so ALL cancellation paths flow through ONE single cleanup handler and NEVER mask cleanup errors as cancelled!
    let mut spawned_identity: Option<(u32, String)> = None;
    let mut cleanup_failure: Option<String> = None;
    let result: Result<(), String> = async {
        let client = build_download_client()?;
        let cache_dir = voice_root(data_dir).join("downloads");
        fs::create_dir_all(&cache_dir).map_err(|e| format!("创建缓存目录失败: {e}"))?;

        let need_sherpa = matches!(
            spec.engine,
            VoiceEngineKind::SherpaTransducer
                | VoiceEngineKind::SherpaMoonshineV2
                | VoiceEngineKind::SherpaSenseVoice
                | VoiceEngineKind::SherpaQwen3Asr
        ) && cfg!(any(target_os = "windows", target_os = "macos"));

        // N22 + R301: Always verify archive SHA-256 and ensure extracted runtime matches manifest bit-for-bit!
        let sherpa_spec = if need_sherpa {
            resolve_sherpa_runtime_spec()
        } else {
            None
        };
        let sherpa_bundled_ready = find_bundled_macos_framework_sherpa_runtime().is_some()
            || sherpa_spec.is_some_and(|rs| {
                let no_cancel = AtomicBool::new(false);
                find_verified_bundled_sherpa_runtime(data_dir, &rs, &no_cancel).is_some()
                    || find_verified_bundled_sherpa_archive(data_dir, &rs).is_some()
            });
        let sherpa_need_download = !sherpa_bundled_ready
            && sherpa_spec.is_some_and(|rs| {
                let arch = sherpa_archive_path(data_dir, &rs);
                !(fs::metadata(&arch).map(|m| m.len()).unwrap_or(0) == rs.size_bytes
                    && verify_file_sha256(&arch, rs.sha256).unwrap_or(false))
            });

        let prefer_cpu = gpu_mode.eq_ignore_ascii_case("cpu");
        let llama_rt_spec = if spec.engine == VoiceEngineKind::LlamaServerAsr {
            if let Some(rt_spec) = local_ai::resolve_runtime_spec(prefer_cpu) {
                let no_cancel = AtomicBool::new(false);
                let _ = local_ai::sync_voice_llama_archive_from_local_ai(
                    data_dir, &rt_spec, &no_cancel,
                );
                Some(rt_spec)
            } else if local_ai::is_voice_llama_runtime_ready(data_dir, prefer_cpu) {
                None
            } else {
                return Err("当前平台不支持自动下载 llama.cpp 推理引擎，请先安装 Homebrew llama-server 或改选 ONNX 档位".to_string());
            }
        } else {
            None
        };
        let llama_need_download = llama_rt_spec.as_ref().is_some_and(|rt_spec| {
            let arch = local_ai::voice_llama_archive_path(data_dir, rt_spec);
            !(fs::metadata(&arch).map(|m| m.len()).unwrap_or(0) == rt_spec.size_bytes
                && verify_file_sha256(&arch, rt_spec.sha256).unwrap_or(false))
        });

        let mut grand_total = spec.total_size_bytes;
        if sherpa_need_download {
            if let Some(rs) = sherpa_spec {
                grand_total = grand_total.saturating_add(rs.size_bytes);
            }
        }
        if llama_need_download {
            if let Some(ref lrt) = llama_rt_spec {
                grand_total = grand_total.saturating_add(lrt.size_bytes);
            }
        }
        let mut base_done = 0u64;

        // 1. Ensure runtime (A26 + A28 + N07 + R301 + N22: isolated runtime dirs + full cryptographic verification!)
        if let Some(rs) = sherpa_spec {
            if !sherpa_bundled_ready {
                let arc_path = sherpa_archive_path(data_dir, &rs);
                if sherpa_need_download {
                    download_verified_file(
                        &client,
                        &[rs.url],
                        &arc_path,
                        rs.sha256,
                        rs.size_bytes,
                        task_id,
                        base_done,
                        grand_total,
                        "sherpa-onnx 语音引擎",
                    )
                    .await?;
                    base_done = base_done.saturating_add(rs.size_bytes);
                }
                if is_task_cancelled(task_id) {
                    return Err("已取消下载".to_string());
                }
                // R401: Keep Step 1 runtime extraction proportional to grand_total (NEVER jump to 95% before model download!)
                let rt_pct = ((base_done as f64 * 94.0) / grand_total.max(1) as f64).clamp(0.0, 94.0) as f32;
                update_voice_task(task_id, |p| {
                    p.phase = "extracting".to_string();
                    p.percent = p.percent.max(rt_pct);
                    p.message = "正在安全校验并准备 sherpa-onnx 推理库…".to_string();
                });
                let dd = data_dir.to_path_buf();
                tokio::task::spawn_blocking(move || {
                    ensure_verified_sherpa_runtime(&dd, Some(task_id)).map(|_| ())
                })
                .await
                .map_err(|e| format!("解压线程异常: {e}"))??;
            }
        } else if let Some(rt_spec) = llama_rt_spec {
            let arc_path = local_ai::voice_llama_archive_path(data_dir, &rt_spec);
            if llama_need_download {
                update_voice_task(task_id, |p| {
                    p.phase = "downloading".to_string();
                    p.message = "正在自动准备 llama.cpp 推理引擎…".to_string();
                });
                download_verified_file(
                    &client,
                    &[rt_spec.url],
                    &arc_path,
                    rt_spec.sha256,
                    rt_spec.size_bytes,
                    task_id,
                    base_done,
                    grand_total,
                    "llama.cpp 推理引擎",
                )
                .await?;
                base_done = base_done.saturating_add(rt_spec.size_bytes);
            }
            if is_task_cancelled(task_id) {
                return Err("已取消下载".to_string());
            }
            // R401: Keep Step 1 runtime extraction proportional to grand_total (NEVER jump to 95% before model download!)
            let rt_pct = ((base_done as f64 * 94.0) / grand_total.max(1) as f64).clamp(0.0, 94.0) as f32;
            update_voice_task(task_id, |p| {
                p.phase = "extracting".to_string();
                p.percent = p.percent.max(rt_pct);
                p.message = "正在安全校验并准备 llama.cpp 引擎…".to_string();
            });
            let dd = data_dir.to_path_buf();
            // B04: Pass real cancel bridge flag into runtime extraction!
            let (cancel_flag, bridge_done) = spawn_task_cancel_bridge(task_id);
            let cf = cancel_flag.clone();
            let ex_res = tokio::task::spawn_blocking(move || {
                local_ai::ensure_verified_llama_server_for_voice(&dd, prefer_cpu, &cf).map(|_| ())
            })
            .await
            .map_err(|e| format!("解压 llama.cpp 引擎异常: {e}"))?;
            bridge_done.store(true, Ordering::Relaxed);
            ex_res?;
        }

        // 2. Download & verify model files
        let model_dir = voice_model_dir(data_dir, spec.id);
        fs::create_dir_all(&model_dir).map_err(|e| format!("创建模型目录失败: {e}"))?;
        let prefer_mirror = !download_source.eq_ignore_ascii_case("official");

        let total_files = spec.files.len();
        for (file_idx, f) in spec.files.iter().enumerate() {
            if is_task_cancelled(task_id) {
                return Err("已取消下载".to_string());
            }
            let urls: Vec<&str> = if f.mirror_url == f.official_url {
                vec![f.official_url]
            } else if prefer_mirror {
                vec![f.mirror_url, f.official_url]
            } else {
                vec![f.official_url, f.mirror_url]
            };
            let dest = if f.is_tar_bz2 {
                cache_dir.join(f.filename)
            } else {
                model_dir.join(f.filename)
            };
            download_verified_file(
                &client,
                &urls,
                &dest,
                f.sha256,
                f.size_bytes,
                task_id,
                base_done,
                grand_total,
                spec.name,
            )
            .await?;
            if is_task_cancelled(task_id) {
                if f.is_tar_bz2 {
                    let _ = fs::remove_file(&dest);
                }
                return Err("已取消下载".to_string());
            }
            base_done = base_done.saturating_add(f.size_bytes);
            if f.is_tar_bz2 {
                // R401: Only jump to 95% on the FINAL file extraction; earlier files stay proportional!
                let ex_pct = if file_idx + 1 >= total_files {
                    95.0
                } else {
                    ((base_done as f64 * 94.0) / grand_total.max(1) as f64).clamp(0.0, 94.0) as f32
                };
                update_voice_task(task_id, |p| {
                    p.phase = "extracting".to_string();
                    p.percent = p.percent.max(ex_pct);
                    p.message = format!("正在解压「{}」…", spec.name);
                });
                let dest_clone = dest.clone();
                let mdir_clone = model_dir.clone();
                let exp_sha = f.sha256;
                // B04 + UP06: Cancellable model extraction with persisted `.xingyu_manifest.sha256`!
                tokio::task::spawn_blocking(move || {
                    extract_tar_bz2_to_dir(&dest_clone, &mdir_clone, Some(task_id), Some(exp_sha))
                })
                .await
                .map_err(|e| format!("解压模型线程异常: {e}"))??;
                let _ = fs::remove_file(&dest);
            }
        }

        if is_task_cancelled(task_id) {
            return Err("已取消下载".to_string());
        }

        // 3. For GGUF ASR models, start & warm up dedicated llama-server ASR daemon (cancellable!)
        if spec.engine == VoiceEngineKind::LlamaServerAsr {
            update_voice_task(task_id, |p| {
                p.phase = "starting".to_string();
                p.percent = p.percent.max(97.0);
                p.message = format!("正在启动「{}」本地语音服务…", spec.name);
            });
            let dd = data_dir.to_path_buf();
            let mid = spec.id.to_string();
            let gm = gpu_mode.to_string();
            let (cancel_flag, bridge_done) = spawn_task_cancel_bridge(task_id);
            let cf = cancel_flag.clone();
            let start_res = tokio::task::spawn_blocking(move || {
                ensure_llama_asr_server_running_cancellable_ex(&dd, &mid, &gm, Some(&cf))
            })
            .await
            .map_err(|e| format!("启动语音服务线程异常: {e}"))?;
            bridge_done.store(true, Ordering::Relaxed);
            let (_, _, spawned_id) = match start_res {
                Ok(v) => v,
                Err(e) => {
                    if e.contains("清理失败") {
                        cleanup_failure = Some(e.clone());
                    }
                    return Err(e);
                }
            };
            spawned_identity = spawned_id;
            if is_task_cancelled(task_id) {
                return Err("已取消下载".to_string());
            }
            // B06: Serialize disk idle_unload_mins read + reaper sync under the settings lock
            // so concurrent saves (e.g. setting 0 = never unload) can NEVER be overwritten by a stale read!
            sync_idle_voice_reaper_from_disk_locked(data_dir);
        }
        Ok(())
    }
    .await;

    // R501: Atomically close the cancel window ONCE for ALL outcomes (`Ok` and `Err`) under `cancel_registry` lock!
    let cancel_accepted = close_voice_task_cancel_window(task_id);
    let was_cancelled = cancel_accepted || matches!(&result, Err(e) if e == "已取消下载");

    if !was_cancelled {
        match result {
            Ok(()) => {
                finish_voice_task_progress(
                    task_id,
                    "done",
                    &format!("「{}」已校验部署完成", spec.name),
                );
                return Ok(inspect_voice_status(data_dir, &VoiceSettings::default()));
            }
            Err(e) => {
                finish_voice_task_progress(task_id, "error", &e);
                return Err(e);
            }
        }
    }

    // R308 + R501: Clean ONLY temporary files belonging to THIS cancelled task's model & runtime!
    let cache_dir = voice_root(data_dir).join("downloads");
    let model_dir = voice_model_dir(data_dir, spec.id);
    for f in spec.files {
        if f.is_tar_bz2 {
            let p = cache_dir.join(f.filename);
            let _ = fs::remove_file(&p);
            let _ = fs::remove_file(p.with_extension("part"));
        } else {
            let p = model_dir.join(f.filename);
            let _ = fs::remove_file(p.with_extension("part"));
        }
    }
    if !is_voice_model_installed(data_dir, spec) {
        let _ = fs::remove_dir_all(&model_dir);
    }
    if spec.engine == VoiceEngineKind::LlamaServerAsr {
        let prefer_cpu = gpu_mode.eq_ignore_ascii_case("cpu");
        if let Some(lrt) = local_ai::resolve_runtime_spec(prefer_cpu) {
            let _ = fs::remove_file(
                local_ai::voice_llama_archive_path(data_dir, &lrt).with_extension("part"),
            );
        }
    } else if cfg!(any(target_os = "windows", target_os = "macos")) {
        if let Some(rs) = resolve_sherpa_runtime_spec() {
            let _ = fs::remove_file(sherpa_archive_path(data_dir, &rs).with_extension("part"));
        }
    }
    // R701 + R801 + R901: On cancel, stop ONLY the exact newly-spawned instance (never killing a pre-existing
    // or concurrent replacement), AND propagate any stop/cleanup failure to terminal `phase = "error"` without
    // using the clean-cancel wording so UI displays the actual cleanup failure!
    if let Some((pid, ref sid)) = spawned_identity {
        if let Err(e) = stop_llama_asr_server_by_identity(data_dir, pid, sid) {
            cleanup_failure = Some(format!(
                "新建语音服务停止清理失败 (PID {pid}, start_id={sid})，进程可能仍在运行：{e}"
            ));
        }
    }
    if let Some(err_msg) = cleanup_failure {
        finish_voice_task_progress(task_id, "error", &err_msg);
        return Err(err_msg);
    }
    let cancel_msg = "已取消下载".to_string();
    finish_voice_task_progress(task_id, "cancelled", &cancel_msg);
    Err(cancel_msg)
}

pub fn delete_voice_model(data_dir: &Path, model_id: &str) -> Result<u64, String> {
    let spec = find_voice_model(model_id)
        .ok_or_else(|| format!("未知语音模型: {model_id}"))?;
    if spec.track == VoiceTrack::Base && is_base_voice_builtin_on_platform() {
        return Err("基础单语语音模型为内置核心组件，不可卸载".to_string());
    }
    // B08 + UP01: Hold `.voice_srv.lock` (if LlamaServerAsr) AND per-model `.voice_model_<id>.lock`
    // across stop & model deletion so neither concurrent startup nor concurrent background repair can race!
    let _srv_lock = if spec.engine == VoiceEngineKind::LlamaServerAsr {
        Some(local_ai::acquire_blocking_dir_lock(
            &voice_root(data_dir).join(".voice_srv.lock"),
        )?)
    } else {
        None
    };
    let _model_lock = local_ai::acquire_blocking_dir_lock(
        &voice_root(data_dir).join(format!(".voice_model_{}.lock", spec.id)),
    )?;
    if spec.engine == VoiceEngineKind::LlamaServerAsr {
        let mut rt = llama_asr_runtime()
            .lock()
            .map_err(|_| "语音服务锁异常".to_string())?;
        stop_llama_asr_locked_for_model(data_dir, &mut rt, Some(model_id), None)?;
    }
    unload_cached_sherpa_recognizer(model_id);
    let dir = voice_model_dir(data_dir, model_id);
    let mut freed = dir_size_bytes(&dir);
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|e| format!("删除语音模型目录失败: {e}"))?;
    }
    // On mobile (where base models are on-demand), also clear any legacy staged `data_dir/voice_builtin/models/<id>` copy.
    if spec.track == VoiceTrack::Base && !is_base_voice_builtin_on_platform() {
        let legacy_staged = data_dir.join("voice_builtin").join("models").join(model_id);
        if legacy_staged.exists() {
            freed = freed.saturating_add(dir_size_bytes(&legacy_staged));
            fs::remove_dir_all(&legacy_staged)
                .map_err(|e| format!("删除旧版内置语音目录失败: {e}"))?;
        }
    }
    // R308: Also remove any leftover download cache archive/part files for this model!
    let cache_dir = voice_root(data_dir).join("downloads");
    for f in spec.files {
        for cand in [
            cache_dir.join(f.filename),
            cache_dir.join(f.filename).with_extension("part"),
        ] {
            if cand.is_file() {
                freed = freed.saturating_add(fs::metadata(&cand).map(|m| m.len()).unwrap_or(0));
                let _ = fs::remove_file(&cand);
            }
        }
    }
    Ok(freed)
}

/// Built-in Track A monolingual dictation depends on sherpa-onnx runtime, so runtime uninstallation is disallowed.
pub fn uninstall_sherpa_runtime(_data_dir: &Path) -> Result<u64, String> {
    Err("基础语音听写运行时为内置核心组件，不可卸载".to_string())
}

/// UP05 / UP06 / B03 / WIN03: Artifact-only verification & repair for voice models (+ matching runtime ONLY if needed).
/// NEVER stops, cold-spawns, or rotates ports/tokens of `llama-server`, and NEVER downloads Track B on mobile!
pub async fn repair_voice_model_files_only_async(
    data_dir: &Path,
    model_id: &str,
    download_source: &str,
    gpu_mode: &str,
) -> Result<bool, String> {
    let spec = find_voice_model(model_id)
        .ok_or_else(|| format!("未知语音模型: {model_id}"))?;
    if cfg!(any(target_os = "android", target_os = "ios")) && spec.track == VoiceTrack::Ai {
        return Err("移动端支持按需下载轻量基础离线语音，高级 AI 语音请通过远程或局域网中继部署，不支持本地下载".to_string());
    }
    let prefer_cpu = gpu_mode.eq_ignore_ascii_case("cpu");

    // Track A built-in model on desktop: prefer offline re-extraction from verified bundled archive if writable copy is damaged
    if spec.track == VoiceTrack::Base && is_base_voice_builtin_on_platform() {
        if verify_voice_model_integrity(data_dir, spec) {
            return Ok(false);
        }
        if let Some(arch) = find_verified_bundled_model_archive(data_dir, spec) {
            let dest = voice_model_dir(data_dir, spec.id);
            let exp_sha = spec.files.first().map(|f| f.sha256);
            tokio::task::spawn_blocking(move || {
                extract_tar_bz2_to_dir(&arch, &dest, None, exp_sha)
            })
            .await
            .map_err(|e| format!("解压内置语音模型线程异常: {e}"))??;
            return Ok(true);
        }
        return Err(format!("内置基础语音模型「{}」校验不完整，请重新安装软件以恢复完整内置资源", spec.name));
    }

    // Track B optional model on desktop: check weights + runtime integrity without starting/stopping daemons
    let model_ok = verify_voice_model_integrity(data_dir, spec);
    let rt_ok = match spec.engine {
        VoiceEngineKind::LlamaServerAsr => local_ai::is_voice_llama_runtime_ready(data_dir, prefer_cpu),
        _ => is_sherpa_runtime_ready(data_dir),
    };
    if model_ok && rt_ok {
        return Ok(false);
    }

    let task_id = begin_voice_task(model_id, &format!("正在校验与修复「{}」…", spec.name))?;
    let res: Result<bool, String> = async {
        // UP01: Re-check install trace after entering serialized task so a concurrently deleted model is never resurrected!
        if !has_voice_model_install_trace(data_dir, spec) {
            return Ok(false);
        }
        let client = build_download_client()?;
        let cache_dir = voice_root(data_dir).join("downloads");
        fs::create_dir_all(&cache_dir).map_err(|e| format!("创建缓存目录失败: {e}"))?;

        if !rt_ok {
            if spec.engine == VoiceEngineKind::LlamaServerAsr {
                if let Some(rt_spec) = local_ai::resolve_runtime_spec(prefer_cpu) {
                    let no_cancel = AtomicBool::new(false);
                    let _ = local_ai::sync_voice_llama_archive_from_local_ai(
                        data_dir, &rt_spec, &no_cancel,
                    );
                    let arc_path = local_ai::voice_llama_archive_path(data_dir, &rt_spec);
                    let need_dl = !(fs::metadata(&arc_path).map(|m| m.len()).unwrap_or(0)
                        == rt_spec.size_bytes
                        && verify_file_sha256(&arc_path, rt_spec.sha256).unwrap_or(false));
                    if need_dl {
                        download_verified_file(
                            &client,
                            &[rt_spec.url],
                            &arc_path,
                            rt_spec.sha256,
                            rt_spec.size_bytes,
                            task_id,
                            0,
                            rt_spec.size_bytes.saturating_add(spec.total_size_bytes),
                            "llama.cpp 推理引擎",
                        )
                        .await?;
                    }
                    let dd = data_dir.to_path_buf();
                    let (cf, bd) = spawn_task_cancel_bridge(task_id);
                    let cf2 = cf.clone();
                    let ex = tokio::task::spawn_blocking(move || {
                        local_ai::ensure_verified_llama_server_for_voice(&dd, prefer_cpu, &cf2)
                            .map(|_| ())
                    })
                    .await
                    .map_err(|e| format!("解压 llama.cpp 引擎异常: {e}"))?;
                    bd.store(true, Ordering::Relaxed);
                    ex?;
                }
            } else if cfg!(any(target_os = "windows", target_os = "macos")) {
                if let Some(rs) = resolve_sherpa_runtime_spec() {
                    let arc_path = sherpa_archive_path(data_dir, &rs);
                    let bundled_ok = find_bundled_macos_framework_sherpa_runtime().is_some()
                        || find_verified_bundled_sherpa_archive(data_dir, &rs).is_some();
                    if !bundled_ok {
                        let need_dl = !(fs::metadata(&arc_path).map(|m| m.len()).unwrap_or(0)
                            == rs.size_bytes
                            && verify_file_sha256(&arc_path, rs.sha256).unwrap_or(false));
                        if need_dl {
                            download_verified_file(
                                &client,
                                &[rs.url],
                                &arc_path,
                                rs.sha256,
                                rs.size_bytes,
                                task_id,
                                0,
                                rs.size_bytes.saturating_add(spec.total_size_bytes),
                                "sherpa-onnx 语音引擎",
                            )
                            .await?;
                        }
                    }
                    let dd = data_dir.to_path_buf();
                    tokio::task::spawn_blocking(move || {
                        ensure_verified_sherpa_runtime(&dd, Some(task_id)).map(|_| ())
                    })
                    .await
                    .map_err(|e| format!("解压 sherpa-onnx 线程异常: {e}"))??;
                }
            }
        }

        if !model_ok {
            // UP01: Use a UUID-isolated per-invocation staging dir (never colliding across concurrent Server
            // and Studio processes whose task_id counters both start at 1!), then acquire `.voice_model_<id>.lock`,
            // re-verify trace + integrity under lock, and replace atomically without deleting target first!
            let stage_dir = cache_dir.join(format!(
                "repair_{}_{}",
                spec.id,
                uuid::Uuid::new_v4().simple()
            ));
            fs::create_dir_all(&stage_dir).map_err(|e| format!("创建临时暂存目录失败: {e}"))?;
            let prefer_mirror = !download_source.eq_ignore_ascii_case("official");
            let mut base_done = 0u64;
            let mut staged_files = Vec::new();
            let dl_res: Result<(), String> = async {
                for f in spec.files {
                    if is_task_cancelled(task_id) {
                        return Err("已取消更新".to_string());
                    }
                    let urls: Vec<&str> = if f.mirror_url == f.official_url {
                        vec![f.official_url]
                    } else if prefer_mirror {
                        vec![f.mirror_url, f.official_url]
                    } else {
                        vec![f.official_url, f.mirror_url]
                    };
                    let dest = stage_dir.join(f.filename);
                    download_verified_file(
                        &client,
                        &urls,
                        &dest,
                        f.sha256,
                        f.size_bytes,
                        task_id,
                        base_done,
                        spec.total_size_bytes,
                        spec.name,
                    )
                    .await?;
                    base_done = base_done.saturating_add(f.size_bytes);
                    staged_files.push((f, dest));
                }
                Ok(())
            }
            .await;
            if let Err(e) = dl_res {
                let _ = fs::remove_dir_all(&stage_dir);
                return Err(e);
            }
            let dd_commit = data_dir.to_path_buf();
            let committed = tokio::task::spawn_blocking(move || -> Result<bool, String> {
                let _model_lock = local_ai::acquire_blocking_dir_lock(
                    &voice_root(&dd_commit).join(format!(".voice_model_{}.lock", spec.id)),
                )?;
                if !has_voice_model_install_trace(&dd_commit, spec) {
                    return Ok(false);
                }
                // UP01: If a concurrent process already finished repairing this model while we downloaded, skip!
                if verify_voice_model_integrity(&dd_commit, spec) {
                    return Ok(false);
                }
                let model_dir = voice_model_dir(&dd_commit, spec.id);
                fs::create_dir_all(&model_dir)
                    .map_err(|e| format!("创建模型目录失败: {e}"))?;
                for (f, staged) in &staged_files {
                    if !staged.is_file() {
                        return Err(format!("暂存模型文件缺失: {}", staged.display()));
                    }
                    if f.is_tar_bz2 {
                        extract_tar_bz2_to_dir(staged, &model_dir, Some(task_id), Some(f.sha256))?;
                    } else {
                        let target = model_dir.join(f.filename);
                        let tmp_target = model_dir.join(format!(
                            ".{}.new.{}",
                            f.filename,
                            uuid::Uuid::new_v4().simple()
                        ));
                        // Stage onto target filesystem BEFORE touching `target` (never delete or move `target` away first!)
                        let copied_cross_fs = if fs::rename(staged, &tmp_target).is_err() {
                            let copy_res = (|| -> std::io::Result<()> {
                                let mut src = fs::File::open(staged)?;
                                let mut dst = fs::File::create(&tmp_target)?;
                                std::io::copy(&mut src, &mut dst)?;
                                dst.sync_all()?;
                                Ok(())
                            })();
                            if let Err(e) = copy_res {
                                let _ = fs::remove_file(&tmp_target);
                                return Err(format!("跨分区暂存并同步语音模型文件失败: {e}"));
                            }
                            true
                        } else {
                            false
                        };
                        if copied_cross_fs {
                            let size_ok = fs::metadata(&tmp_target)
                                .map(|m| f.size_bytes == 0 || m.len() == f.size_bytes)
                                .unwrap_or(false);
                            let hash_ok = verify_file_sha256(&tmp_target, f.sha256)
                                .unwrap_or(false);
                            if !size_ok || !hash_ok {
                                let _ = fs::remove_file(&tmp_target);
                                return Err(format!(
                                    "跨分区复制后语音模型校验失败: {}",
                                    f.filename
                                ));
                            }
                            let _ = fs::remove_file(staged);
                        }
                        if let Err(e) = crate::settings::replace_file_atomic(&tmp_target, &target) {
                            let _ = fs::remove_file(&tmp_target);
                            return Err(format!("原子替换语音模型文件失败: {e}"));
                        }
                    }
                }
                Ok(true)
            })
            .await
            .map_err(|e| format!("提交语音模型修复异常: {e}"))?;
            let _ = fs::remove_dir_all(&stage_dir);
            if !committed? {
                return Ok(false);
            }
            unload_cached_sherpa_recognizer(spec.id);
        }
        Ok(true)
    }
    .await;

    // VOICE02: Always close the cancel window before returning so cancel_voice_task never hangs
    // waiting on a finished repair task_id!
    let cancel_accepted = close_voice_task_cancel_window(task_id);
    if cancel_accepted || is_task_cancelled(task_id) {
        finish_voice_task_progress(task_id, "cancelled", "已取消更新");
        return Err("已取消更新".to_string());
    }

    match res {
        Ok(true) => {
            finish_voice_task_progress(task_id, "done", &format!("「{}」文件已校验并更新完成", spec.name));
            Ok(true)
        }
        Ok(false) => {
            finish_voice_task_progress(task_id, "done", &format!("「{}」已移除，已跳过修复", spec.name));
            Ok(false)
        }
        Err(e) => {
            finish_voice_task_progress(task_id, "error", &e);
            Err(e)
        }
    }
}

pub fn inspect_voice_status(data_dir: &Path, settings: &VoiceSettings) -> VoiceStatus {
    let rt_root = voice_root(data_dir).join("runtime");
    // R301 + N22: Verify actual archive SHA-256 AND full extracted file-set manifest for active backend!
    let sherpa_installed = is_sherpa_runtime_ready(data_dir);
    // R402: Measure sherpa-onnx runtime bytes separately from isolated llama-* runtime bytes!
    let mut sherpa_bytes = 0u64;
    let mut llama_rt_bytes = 0u64;
    if let Ok(rd) = fs::read_dir(&rt_root) {
        for entry in rd.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let sz = dir_size_bytes(&p);
            if name.starts_with("sherpa-") || name == "archives" {
                sherpa_bytes = sherpa_bytes.saturating_add(sz);
            } else if name.starts_with("llama-") || name == "llama_archives" {
                llama_rt_bytes = llama_rt_bytes.saturating_add(sz);
            }
        }
    }
    let prefer_cpu = settings.gpu_mode.eq_ignore_ascii_case("cpu");
    let llama_installed = local_ai::is_voice_llama_runtime_ready(data_dir, prefer_cpu);
    let (llama_running, llama_port, llama_mid, llama_backend) = active_llama_asr_info(data_dir);
    let (relay_running, relay_port, relay_urls) = active_lan_relay_info_for(data_dir, settings);

    let cache_dir = voice_root(data_dir).join("downloads");
    let mut total_disk = llama_rt_bytes;
    let mut models = Vec::with_capacity(VOICE_MODEL_CATALOG.len());
    for spec in VOICE_MODEL_CATALOG {
        let builtin = spec.track == VoiceTrack::Base && is_base_voice_builtin_on_platform();
        let resolved_dir = resolve_voice_model_dir(data_dir, spec);
        // VOICE01 + VOICE03: Track A models verify cryptographic manifest (cached by dir metadata
        // fingerprint so repeated polls take <0.1ms instead of re-hashing ~776 MB!) without double-resolving!
        let installed = if spec.track == VoiceTrack::Base {
            let expected_arch_sha = spec.files.first().map(|f| f.sha256);
            (is_voice_model_dir_valid(&resolved_dir, spec)
                && verify_voice_model_manifest(&resolved_dir, expected_arch_sha))
                || (builtin && find_verified_bundled_model_archive_cached(data_dir, spec).is_some())
        } else {
            is_voice_model_dir_valid(&resolved_dir, spec)
        };
        let mut user_disk = dir_size_bytes(&voice_model_dir(data_dir, spec.id));
        for f in spec.files {
            for cand in [
                cache_dir.join(f.filename),
                cache_dir.join(f.filename).with_extension("part"),
            ] {
                if let Ok(md) = fs::metadata(&cand) {
                    user_disk = user_disk.saturating_add(md.len());
                }
            }
        }
        if !builtin {
            total_disk = total_disk.saturating_add(user_disk);
        }
        let disk = if installed {
            dir_size_bytes(&resolved_dir).max(user_disk)
        } else {
            user_disk
        };
        let active = match spec.track {
            VoiceTrack::Base => settings.base_enabled && installed,
            VoiceTrack::Ai => {
                settings.ai_mixed_enabled
                    && settings.ai_model_id == spec.id
                    && (installed || (llama_running && llama_mid == spec.id))
            }
        };
        models.push(VoiceModelView {
            id: spec.id.to_string(),
            track: spec.track.as_str().to_string(),
            lang_scope: spec.lang_scope.to_string(),
            engine: format!("{:?}", spec.engine),
            desktop_only: spec.desktop_only,
            builtin,
            name: spec.name.to_string(),
            badge: spec.badge.to_string(),
            summary: spec.summary.to_string(),
            license: spec.license.to_string(),
            hardware_req: spec.hardware_req.to_string(),
            ram_vram_req: spec.ram_vram_req.to_string(),
            expected_latency: spec.expected_latency.to_string(),
            total_size_bytes: spec.total_size_bytes,
            installed,
            disk_bytes: disk,
            active,
        });
    }

    VoiceStatus {
        voice_dir: voice_root(data_dir).to_string_lossy().into_owned(),
        sherpa_runtime_installed: sherpa_installed,
        sherpa_runtime_builtin: true,
        sherpa_runtime_version: SHERPA_ONNX_VERSION.to_string(),
        sherpa_runtime_bytes: sherpa_bytes,
        llama_runtime_installed: llama_installed,
        llama_asr_running: llama_running,
        llama_asr_port: llama_port,
        llama_asr_model_id: llama_mid,
        llama_asr_backend: llama_backend,
        lan_relay_running: relay_running,
        lan_relay_port: relay_port,
        lan_relay_urls: relay_urls,
        total_disk_bytes: total_disk,
        models,
        task: current_voice_task_progress(),
        accent_memory: current_accent_memory(),
    }
}

// ============================================================================
// Dynamic `sherpa-onnx v2.0.4` C-API FFI (ABI verified against v2.0.4 c-api.h)
// ============================================================================

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxFeatureConfig {
    sample_rate: i32,
    feature_dim: i32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineTransducerModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    joiner: *const c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineParaformerModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineNemoEncDecCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineWhisperModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    language: *const c_char,
    task: *const c_char,
    tail_paddings: i32,
    enable_token_timestamps: i32,
    enable_segment_timestamps: i32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineTdnnModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineSenseVoiceModelConfig {
    model: *const c_char,
    language: *const c_char,
    use_itn: i32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineMoonshineModelConfig {
    preprocessor: *const c_char,
    encoder: *const c_char,
    uncached_decoder: *const c_char,
    cached_decoder: *const c_char,
    merged_decoder: *const c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineFireRedAsrModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineDolphinModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineZipformerCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineCanaryModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    src_lang: *const c_char,
    tgt_lang: *const c_char,
    use_pnc: i32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineWenetCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineOmnilingualAsrCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineMedAsrCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineFunASRNanoModelConfig {
    encoder_adaptor: *const c_char,
    llm: *const c_char,
    embedding: *const c_char,
    tokenizer: *const c_char,
    system_prompt: *const c_char,
    user_prompt: *const c_char,
    max_new_tokens: i32,
    temperature: f32,
    top_p: f32,
    seed: i32,
    language: *const c_char,
    itn: i32,
    hotwords: *const c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineFireRedAsrCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineQwen3ASRModelConfig {
    conv_frontend: *const c_char,
    encoder: *const c_char,
    decoder: *const c_char,
    tokenizer: *const c_char,
    max_total_len: i32,
    max_new_tokens: i32,
    temperature: f32,
    top_p: f32,
    seed: i32,
    hotwords: *const c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineCohereTranscribeModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    language: *const c_char,
    use_punct: i32,
    use_itn: i32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineW2vBertCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxKaldiModelConfig {
    model_dir: *const c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineModelConfig {
    transducer: SherpaOnnxOfflineTransducerModelConfig,
    paraformer: SherpaOnnxOfflineParaformerModelConfig,
    nemo_ctc: SherpaOnnxOfflineNemoEncDecCtcModelConfig,
    whisper: SherpaOnnxOfflineWhisperModelConfig,
    tdnn: SherpaOnnxOfflineTdnnModelConfig,
    tokens: *const c_char,
    num_threads: i32,
    debug: i32,
    provider: *const c_char,
    model_type: *const c_char,
    modeling_unit: *const c_char,
    bpe_vocab: *const c_char,
    telespeech_ctc: *const c_char,
    sense_voice: SherpaOnnxOfflineSenseVoiceModelConfig,
    moonshine: SherpaOnnxOfflineMoonshineModelConfig,
    fire_red_asr: SherpaOnnxOfflineFireRedAsrModelConfig,
    dolphin: SherpaOnnxOfflineDolphinModelConfig,
    zipformer_ctc: SherpaOnnxOfflineZipformerCtcModelConfig,
    canary: SherpaOnnxOfflineCanaryModelConfig,
    wenet_ctc: SherpaOnnxOfflineWenetCtcModelConfig,
    omnilingual: SherpaOnnxOfflineOmnilingualAsrCtcModelConfig,
    medasr: SherpaOnnxOfflineMedAsrCtcModelConfig,
    funasr_nano: SherpaOnnxOfflineFunASRNanoModelConfig,
    fire_red_asr_ctc: SherpaOnnxOfflineFireRedAsrCtcModelConfig,
    qwen3_asr: SherpaOnnxOfflineQwen3ASRModelConfig,
    cohere_transcribe: SherpaOnnxOfflineCohereTranscribeModelConfig,
    w2v_bert_ctc: SherpaOnnxOfflineW2vBertCtcModelConfig,
    kaldi: SherpaOnnxKaldiModelConfig,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineLMConfig {
    model: *const c_char,
    scale: f32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxHomophoneReplacerConfig {
    dict_dir: *const c_char,
    lexicon: *const c_char,
    rule_fsts: *const c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineCtcFstDecoderConfig {
    graph: *const c_char,
    max_active: i32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SherpaOnnxOfflineRecognizerConfig {
    feat_config: SherpaOnnxFeatureConfig,
    model_config: SherpaOnnxOfflineModelConfig,
    lm_config: SherpaOnnxOfflineLMConfig,
    decoding_method: *const c_char,
    max_active_paths: i32,
    hotwords_file: *const c_char,
    hotwords_score: f32,
    rule_fsts: *const c_char,
    rule_fars: *const c_char,
    blank_penalty: f32,
    hr: SherpaOnnxHomophoneReplacerConfig,
    ctc_fst_decoder_config: SherpaOnnxOfflineCtcFstDecoderConfig,
}

type FnCreateOfflineRecognizer =
    unsafe extern "C" fn(*const SherpaOnnxOfflineRecognizerConfig) -> *mut c_void;
type FnDestroyOfflineRecognizer = unsafe extern "C" fn(*mut c_void);
type FnCreateOfflineStream = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FnDestroyOfflineStream = unsafe extern "C" fn(*mut c_void);
type FnAcceptWaveformOffline = unsafe extern "C" fn(*mut c_void, i32, *const c_float, i32);
type FnDecodeOfflineStream = unsafe extern "C" fn(*mut c_void, *mut c_void);
type FnGetOfflineStreamResultAsJson = unsafe extern "C" fn(*const c_void) -> *const c_char;
type FnDestroyOfflineStreamResultJson = unsafe extern "C" fn(*const c_char);

struct SherpaDynLib {
    _ort_lib: Option<libloading::Library>,
    _api_lib: libloading::Library,
    create_recognizer: FnCreateOfflineRecognizer,
    destroy_recognizer: FnDestroyOfflineRecognizer,
    create_stream: FnCreateOfflineStream,
    destroy_stream: FnDestroyOfflineStream,
    accept_waveform: FnAcceptWaveformOffline,
    decode_stream: FnDecodeOfflineStream,
    get_result_json: FnGetOfflineStreamResultAsJson,
    destroy_result_json: FnDestroyOfflineStreamResultJson,
}

unsafe impl Send for SherpaDynLib {}
unsafe impl Sync for SherpaDynLib {}

struct CachedSherpaRecognizer {
    ptr: *mut c_void,
    last_used: Instant,
    hotwords_sig: String,
}

unsafe impl Send for CachedSherpaRecognizer {}

struct SherpaRuntimePool {
    loaded_api_path: Option<PathBuf>,
    lib: Option<SherpaDynLib>,
    recognizers: HashMap<String, CachedSherpaRecognizer>,
}

impl SherpaRuntimePool {
    fn new() -> Self {
        Self {
            loaded_api_path: None,
            lib: None,
            recognizers: HashMap::new(),
        }
    }

    fn unload_model(&mut self, model_id: &str) {
        if let Some(rec) = self.recognizers.remove(model_id) {
            if let Some(ref lib) = self.lib {
                unsafe { (lib.destroy_recognizer)(rec.ptr) };
            }
        }
    }

    fn unload_all(&mut self) {
        if let Some(ref lib) = self.lib {
            for (_, rec) in self.recognizers.drain() {
                unsafe { (lib.destroy_recognizer)(rec.ptr) };
            }
        } else {
            self.recognizers.clear();
        }
        self.lib = None;
        self.loaded_api_path = None;
    }

    fn unload_idle(&mut self, idle_mins: u32) {
        if idle_mins == 0 {
            return;
        }
        let max_idle = Duration::from_secs(idle_mins as u64 * 60);
        let now = Instant::now();
        let expired: Vec<String> = self
            .recognizers
            .iter()
            .filter(|(_, r)| now.duration_since(r.last_used) >= max_idle)
            .map(|(k, _)| k.clone())
            .collect();
        for k in expired {
            self.unload_model(&k);
        }
    }

    fn ensure_lib(&mut self, data_dir: &Path) -> Result<(), String> {
        // R301 + A26 + N07 + N22: When loading dynamically, cryptographically verify archive SHA-256
        // AND the complete extracted file-set manifest before calling `Library::new`!
        if self.lib.is_some()
            && self.loaded_api_path.as_ref().is_some_and(|p| p.is_file())
        {
            return Ok(());
        }
        self.unload_all();
        let (ort_path, api_path) = ensure_verified_sherpa_runtime(data_dir, None)?;
        unsafe {
            let ort_lib = if ort_path != api_path {
                libloading::Library::new(&ort_path).ok()
            } else {
                None
            };
            let api_lib = libloading::Library::new(&api_path)
                .map_err(|e| format!("加载 sherpa-onnx 语音引擎动态库失败: {e}"))?;
            let create_recognizer: FnCreateOfflineRecognizer = *api_lib
                .get(b"SherpaOnnxCreateOfflineRecognizer\0")
                .map_err(|e| format!("缺少符号 SherpaOnnxCreateOfflineRecognizer: {e}"))?;
            let destroy_recognizer: FnDestroyOfflineRecognizer = *api_lib
                .get(b"SherpaOnnxDestroyOfflineRecognizer\0")
                .map_err(|e| format!("缺少符号 SherpaOnnxDestroyOfflineRecognizer: {e}"))?;
            let create_stream: FnCreateOfflineStream = *api_lib
                .get(b"SherpaOnnxCreateOfflineStream\0")
                .map_err(|e| format!("缺少符号 SherpaOnnxCreateOfflineStream: {e}"))?;
            let destroy_stream: FnDestroyOfflineStream = *api_lib
                .get(b"SherpaOnnxDestroyOfflineStream\0")
                .map_err(|e| format!("缺少符号 SherpaOnnxDestroyOfflineStream: {e}"))?;
            let accept_waveform: FnAcceptWaveformOffline = *api_lib
                .get(b"SherpaOnnxAcceptWaveformOffline\0")
                .map_err(|e| format!("缺少符号 SherpaOnnxAcceptWaveformOffline: {e}"))?;
            let decode_stream: FnDecodeOfflineStream = *api_lib
                .get(b"SherpaOnnxDecodeOfflineStream\0")
                .map_err(|e| format!("缺少符号 SherpaOnnxDecodeOfflineStream: {e}"))?;
            let get_result_json: FnGetOfflineStreamResultAsJson = *api_lib
                .get(b"SherpaOnnxGetOfflineStreamResultAsJson\0")
                .map_err(|e| format!("缺少符号 SherpaOnnxGetOfflineStreamResultAsJson: {e}"))?;
            let destroy_result_json: FnDestroyOfflineStreamResultJson = *api_lib
                .get(b"SherpaOnnxDestroyOfflineStreamResultJson\0")
                .map_err(|e| format!("缺少符号 SherpaOnnxDestroyOfflineStreamResultJson: {e}"))?;

            self.lib = Some(SherpaDynLib {
                _ort_lib: ort_lib,
                _api_lib: api_lib,
                create_recognizer,
                destroy_recognizer,
                create_stream,
                destroy_stream,
                accept_waveform,
                decode_stream,
                get_result_json,
                destroy_result_json,
            });
            self.loaded_api_path = Some(api_path);
        }
        Ok(())
    }
}

fn sherpa_pool() -> &'static Mutex<SherpaRuntimePool> {
    static POOL: OnceLock<Mutex<SherpaRuntimePool>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(SherpaRuntimePool::new()))
}

pub fn unload_cached_sherpa_recognizer(model_id: &str) {
    if let Ok(mut p) = sherpa_pool().lock() {
        p.unload_model(model_id);
    }
}

pub fn unload_all_sherpa_recognizers() {
    if let Ok(mut p) = sherpa_pool().lock() {
        p.unload_all();
    }
}

pub fn maybe_unload_idle_voice_engines(data_dir: &Path, idle_mins: u32) {
    if idle_mins == 0 {
        return;
    }
    if let Ok(mut p) = sherpa_pool().lock() {
        let live_mins = idle_reaper_mins_atomic().load(Ordering::Relaxed);
        if live_mins == 0 {
            return;
        }
        p.unload_idle(live_mins);
    }
    // B06: Under `.voice_srv.lock`, RE-CHECK live `idle_reaper_mins_atomic()` AFTER acquiring the lock
    // (immediately aborting if set to `0` while waiting!), and verify cross-process `last_used_at_ms` & `(pid, pid_start_id)`!
    if let Ok(_srv_lock) =
        local_ai::acquire_blocking_dir_lock(&voice_root(data_dir).join(".voice_srv.lock"))
    {
        let live_mins = idle_reaper_mins_atomic().load(Ordering::Relaxed);
        if live_mins == 0 {
            return;
        }
        if let Ok(mut st) = llama_asr_runtime().lock() {
            if let Some(last) = st.last_used {
                let threshold = Duration::from_secs(live_mins as u64 * 60);
                if last.elapsed() >= threshold {
                    let expected_id = st
                        .state
                        .as_ref()
                        .map(|s| (s.pid, s.pid_start_id.clone()));
                    let disk_st = fs::read_to_string(voice_server_state_path(data_dir))
                        .ok()
                        .and_then(|raw| serde_json::from_str::<VoiceLlamaServerState>(&raw).ok());
                    let now_ms = chrono::Utc::now().timestamp_millis();
                    let threshold_ms = (live_mins as i64) * 60 * 1000;
                    match (expected_id, disk_st) {
                        (Some((exp_pid, exp_start)), Some(ds)) => {
                            let same_instance =
                                ds.pid == exp_pid && ds.pid_start_id == exp_start;
                            let disk_ref = ds.last_used_at_ms.max(ds.started_at_ms);
                            if same_instance && now_ms.saturating_sub(disk_ref) >= threshold_ms {
                                let _ = stop_llama_asr_locked_for_model(
                                    data_dir,
                                    &mut st,
                                    None,
                                    Some((exp_pid, exp_start.as_str())),
                                );
                            } else if !same_instance {
                                // Disk now belongs to a different instance (Process B); only clear our stale local ref!
                                st.state = None;
                                st.last_used = None;
                            }
                        }
                        (Some((exp_pid, exp_start)), None) => {
                            let _ = stop_llama_asr_locked_for_model(
                                data_dir,
                                &mut st,
                                None,
                                Some((exp_pid, exp_start.as_str())),
                            );
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}

fn idle_reaper_mins_atomic() -> &'static AtomicU32 {
    static REAPER_MINS: AtomicU32 = AtomicU32::new(5);
    &REAPER_MINS
}

/// B06: Synchronize idle voice reaper timeout (including `0` = never unload, which immediately disables reaping!).
pub fn sync_idle_voice_reaper(data_dir: &Path, idle_mins: u32) {
    idle_reaper_mins_atomic().store(idle_mins, Ordering::Relaxed);
    if idle_mins > 0 {
        schedule_idle_voice_reaper(data_dir, idle_mins);
    }
}

/// B06: Reads persisted `idle_unload_mins` and updates the reaper STRICTLY inside `with_settings_lock`
/// so concurrent settings saves (e.g. changing to `0`) and post-transcribe/deploy re-arms are serialized!
fn sync_idle_voice_reaper_from_disk_locked(data_dir: &Path) {
    let _ = crate::settings::with_settings_lock(data_dir, || -> Result<(), String> {
        let mins = match fs::read_to_string(data_dir.join("settings.json")) {
            Ok(raw) => crate::settings::parse_settings_json_strict_preserve_consent(&raw)
                .map(|s| s.voice.idle_unload_mins)
                .unwrap_or_else(|_| idle_reaper_mins_atomic().load(Ordering::Relaxed)),
            Err(_) => idle_reaper_mins_atomic().load(Ordering::Relaxed),
        };
        sync_idle_voice_reaper(data_dir, mins);
        Ok(())
    });
}

/// B06: Lazily spawns a single lightweight background watchdog whenever `idle_mins > 0`
/// so cached sherpa recognizers and dedicated llama-server ASR instances are automatically
/// unloaded after `idle_mins` minutes of inactivity; exits cleanly once nothing is loaded or disabled.
fn schedule_idle_voice_reaper(data_dir: &Path, idle_mins: u32) {
    static REAPER_RUNNING: AtomicBool = AtomicBool::new(false);
    idle_reaper_mins_atomic().store(idle_mins, Ordering::Relaxed);
    if idle_mins == 0 {
        return;
    }
    if REAPER_RUNNING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    let dd = data_dir.to_path_buf();
    let _ = std::thread::Builder::new()
        .name("xingyu-voice-idle-reaper".to_string())
        .spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(30));
                let mins = idle_reaper_mins_atomic().load(Ordering::Relaxed);
                if mins == 0 {
                    break;
                }
                maybe_unload_idle_voice_engines(&dd, mins);
                let sherpa_empty = sherpa_pool()
                    .lock()
                    .map(|p| p.recognizers.is_empty())
                    .unwrap_or(true);
                let llama_empty = llama_asr_status_cache()
                    .lock()
                    .map(|s| s.is_none())
                    .unwrap_or(true);
                if sherpa_empty && llama_empty {
                    break;
                }
            }
            REAPER_RUNNING.store(false, Ordering::SeqCst);
        });
}

fn to_cstring(s: &str) -> Result<CString, String> {
    CString::new(s).map_err(|_| "路径包含非法空字节".to_string())
}

fn transcribe_with_sherpa(
    data_dir: &Path,
    spec: &VoiceModelSpec,
    samples_16k: &[f32],
    hotwords_csv: &str,
) -> Result<(String, String), String> {
    let model_dir = ensure_voice_model_ready_dir(data_dir, spec)?;
    let mut pool = sherpa_pool()
        .lock()
        .map_err(|_| "语音引擎锁异常".to_string())?;
    pool.ensure_lib(data_dir)?;

    let hw_sig = if spec.engine == VoiceEngineKind::SherpaQwen3Asr {
        hotwords_csv.to_string()
    } else {
        String::new()
    };
    let need_rebuild = match pool.recognizers.get(spec.id) {
        Some(r) => r.hotwords_sig != hw_sig,
        None => true,
    };

    if need_rebuild {
        pool.unload_model(spec.id);
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(2, 6) as i32)
            .unwrap_or(4);
        let mut keep_alive: Vec<CString> = Vec::new();
        let mut keep = |s: &str| -> Result<*const c_char, String> {
            let cs = to_cstring(s)?;
            let ptr = cs.as_ptr();
            keep_alive.push(cs);
            Ok(ptr)
        };

        let mut cfg: SherpaOnnxOfflineRecognizerConfig = unsafe { std::mem::zeroed() };
        cfg.feat_config.sample_rate = TARGET_SAMPLE_RATE as i32;
        cfg.feat_config.feature_dim = 80;
        cfg.model_config.num_threads = threads;
        cfg.model_config.debug = 0;
        cfg.model_config.provider = keep("cpu")?;
        cfg.decoding_method = keep("greedy_search")?;
        cfg.max_active_paths = 4;

        match spec.engine {
            VoiceEngineKind::SherpaTransducer => {
                let enc = find_file_in_dir(&model_dir, |n| {
                    n.starts_with("encoder") && n.ends_with(".onnx")
                })
                .ok_or("缺少 encoder.onnx")?;
                let dec = find_file_in_dir(&model_dir, |n| {
                    n.starts_with("decoder") && n.ends_with(".onnx")
                })
                .ok_or("缺少 decoder.onnx")?;
                let join = find_file_in_dir(&model_dir, |n| {
                    n.starts_with("joiner") && n.ends_with(".onnx")
                })
                .ok_or("缺少 joiner.onnx")?;
                let tok = find_file_in_dir(&model_dir, |n| n == "tokens.txt")
                    .ok_or("缺少 tokens.txt")?;
                cfg.model_config.transducer.encoder = keep(&enc.to_string_lossy())?;
                cfg.model_config.transducer.decoder = keep(&dec.to_string_lossy())?;
                cfg.model_config.transducer.joiner = keep(&join.to_string_lossy())?;
                cfg.model_config.tokens = keep(&tok.to_string_lossy())?;
            }
            VoiceEngineKind::SherpaMoonshineV2 => {
                let enc = find_file_in_dir(&model_dir, |n| {
                    n.starts_with("encoder") && (n.ends_with(".ort") || n.ends_with(".onnx"))
                })
                .ok_or("缺少 Moonshine encoder")?;
                let dec = find_file_in_dir(&model_dir, |n| {
                    n.starts_with("decoder") && (n.ends_with(".ort") || n.ends_with(".onnx"))
                })
                .ok_or("缺少 Moonshine merged decoder")?;
                let tok = find_file_in_dir(&model_dir, |n| n == "tokens.txt")
                    .ok_or("缺少 tokens.txt")?;
                cfg.model_config.moonshine.encoder = keep(&enc.to_string_lossy())?;
                cfg.model_config.moonshine.merged_decoder = keep(&dec.to_string_lossy())?;
                cfg.model_config.tokens = keep(&tok.to_string_lossy())?;
            }
            VoiceEngineKind::SherpaSenseVoice => {
                let model = find_file_in_dir(&model_dir, |n| n.ends_with(".onnx"))
                    .ok_or("缺少 SenseVoice model.onnx")?;
                let tok = find_file_in_dir(&model_dir, |n| n == "tokens.txt")
                    .ok_or("缺少 tokens.txt")?;
                cfg.model_config.sense_voice.model = keep(&model.to_string_lossy())?;
                cfg.model_config.sense_voice.language = keep("auto")?;
                cfg.model_config.sense_voice.use_itn = 1;
                cfg.model_config.tokens = keep(&tok.to_string_lossy())?;
            }
            VoiceEngineKind::SherpaQwen3Asr => {
                let conv = find_file_in_dir(&model_dir, |n| {
                    n.contains("conv_frontend") && n.ends_with(".onnx")
                })
                .ok_or("缺少 conv_frontend.onnx")?;
                let enc = find_file_in_dir(&model_dir, |n| {
                    n.starts_with("encoder") && n.ends_with(".onnx")
                })
                .ok_or("缺少 encoder.onnx")?;
                let dec = find_file_in_dir(&model_dir, |n| {
                    n.starts_with("decoder") && n.ends_with(".onnx")
                })
                .ok_or("缺少 decoder.onnx")?;
                let tok_dir =
                    find_dir_in_dir(&model_dir, "tokenizer").ok_or("缺少 tokenizer 目录")?;
                cfg.model_config.qwen3_asr.conv_frontend = keep(&conv.to_string_lossy())?;
                cfg.model_config.qwen3_asr.encoder = keep(&enc.to_string_lossy())?;
                cfg.model_config.qwen3_asr.decoder = keep(&dec.to_string_lossy())?;
                cfg.model_config.qwen3_asr.tokenizer = keep(&tok_dir.to_string_lossy())?;
                cfg.model_config.qwen3_asr.max_total_len = 512;
                cfg.model_config.qwen3_asr.max_new_tokens = 128;
                cfg.model_config.qwen3_asr.temperature = 0.0;
                cfg.model_config.qwen3_asr.top_p = 1.0;
                cfg.model_config.qwen3_asr.seed = 42;
                if !hw_sig.is_empty() {
                    cfg.model_config.qwen3_asr.hotwords = keep(&hw_sig)?;
                }
            }
            VoiceEngineKind::LlamaServerAsr => {
                return Err("该模型应通过 llama-server 推理".to_string());
            }
        }

        let lib = pool.lib.as_ref().ok_or("sherpa-onnx 引擎未初始化")?;
        let ptr = unsafe { (lib.create_recognizer)(&cfg) };
        drop(keep_alive);
        if ptr.is_null() {
            return Err(format!("初始化「{}」识别器失败（模型文件可能损坏）", spec.name));
        }
        pool.recognizers.insert(
            spec.id.to_string(),
            CachedSherpaRecognizer {
                ptr,
                last_used: Instant::now(),
                hotwords_sig: hw_sig,
            },
        );
    }

    let rec_ptr = {
        let rec = pool.recognizers.get_mut(spec.id).ok_or("识别器缓存异常")?;
        rec.last_used = Instant::now();
        rec.ptr
    };
    let lib = pool.lib.as_ref().ok_or("sherpa-onnx 引擎未初始化")?;
    let json_str = unsafe {
        let stream = (lib.create_stream)(rec_ptr);
        if stream.is_null() {
            return Err("创建语音识别流失败".to_string());
        }
        (lib.accept_waveform)(
            stream,
            TARGET_SAMPLE_RATE as i32,
            samples_16k.as_ptr(),
            samples_16k.len().min(i32::MAX as usize) as i32,
        );
        (lib.decode_stream)(rec_ptr, stream);
        let raw_ptr = (lib.get_result_json)(stream);
        let out = if raw_ptr.is_null() {
            String::new()
        } else {
            let s = CStr::from_ptr(raw_ptr).to_string_lossy().into_owned();
            (lib.destroy_result_json)(raw_ptr);
            s
        };
        (lib.destroy_stream)(stream);
        out
    };

    let parsed: serde_json::Value = serde_json::from_str(&json_str).unwrap_or_default();
    let text = parsed
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let lang = parsed
        .get("lang")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    Ok((text, lang))
}

// ============================================================================
// Dedicated `llama-server b13879` Qwen3-ASR Daemon (127.0.0.1:18792)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
struct VoiceLlamaServerState {
    pid: u32,
    #[serde(default)]
    exe_path: String,
    #[serde(default)]
    pid_start_id: String,
    #[serde(default)]
    use_cpu: bool,
    port: u16,
    api_token: String,
    model_id: String,
    backend: String,
    started_at_ms: i64,
    #[serde(default)]
    last_used_at_ms: i64,
}

struct LlamaAsrRuntime {
    child: Option<Child>,
    state: Option<VoiceLlamaServerState>,
    last_used: Option<Instant>,
}

fn llama_asr_runtime() -> &'static Mutex<LlamaAsrRuntime> {
    static RT: OnceLock<Mutex<LlamaAsrRuntime>> = OnceLock::new();
    RT.get_or_init(|| {
        Mutex::new(LlamaAsrRuntime {
            child: None,
            state: None,
            last_used: None,
        })
    })
}

fn run_voice_http_blocking<F, T>(fut: F) -> Result<T, String>
where
    F: std::future::Future<Output = Result<T, String>> + Send,
    T: Send,
{
    let exec = move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("创建临时异步运行时失败: {e}"))?;
        rt.block_on(fut)
    };
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::scope(|s| {
            s.spawn(exec)
                .join()
                .map_err(|_| "语音 HTTP 请求线程异常终止".to_string())?
        })
    } else {
        exec()
    }
}

/// N24: Non-blocking mirror of active llama-server state so `inspect_voice_status` NEVER blocks behind a 45s startup!
fn llama_asr_status_cache() -> &'static Mutex<Option<VoiceLlamaServerState>> {
    static CACHE: OnceLock<Mutex<Option<VoiceLlamaServerState>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn expected_gguf_model_stem(model_id: &str) -> String {
    find_voice_model(model_id)
        .and_then(|s| s.files.first())
        .map(|f| f.filename.to_ascii_lowercase())
        .unwrap_or_default()
}

fn is_voice_llama_healthy(port: u16, token: &str, expected_model_file: &str) -> bool {
    let models_url = format!("http://127.0.0.1:{port}/v1/models");
    let tok = token.to_string();
    let want_model = expected_model_file.to_ascii_lowercase();
    let want_stem = want_model.trim_end_matches(".gguf").to_string();
    run_voice_http_blocking(async move {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_millis(800))
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
        // A21: Verify authenticated `/v1/models` returns HTTP 200 JSON containing the expected loaded GGUF model!
        let mresp = client
            .get(&models_url)
            .header("Authorization", format!("Bearer {tok}"))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !mresp.status().is_success() {
            return Ok(false);
        }
        let body = mresp.text().await.unwrap_or_default();
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
            return Ok(false);
        };
        let Some(arr) = v.get("data").and_then(|d| d.as_array()) else {
            return Ok(false);
        };
        if arr.is_empty() {
            return Ok(false);
        }
        if want_stem.is_empty() {
            return Ok(true);
        }
        let matched = arr.iter().any(|item| {
            let id = item
                .get("id")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            id.contains(&want_model) || id.contains(&want_stem)
        });
        Ok(matched)
    })
    .unwrap_or(false)
}

/// A21: Strictly verify (1) kernel PID + exe_path + start_id, (2) kernel TCP LISTEN socket ownership on `port`,
/// BEFORE EVER sending the Bearer token to `/v1/models` to verify the loaded model!
fn is_voice_llama_verified_alive(st: &VoiceLlamaServerState) -> bool {
    if st.exe_path.is_empty() || st.pid_start_id.is_empty() {
        return false;
    }
    if !local_ai::check_verified_pid_liveness(st.pid, &st.exe_path, &st.pid_start_id) {
        return false;
    }
    if !local_ai::verify_loopback_port_owned_by_pid(st.port, st.pid) {
        return false;
    }
    let expected_file = expected_gguf_model_stem(&st.model_id);
    is_voice_llama_healthy(st.port, &st.api_token, &expected_file)
}

fn active_llama_asr_info(data_dir: &Path) -> (bool, u16, String, String) {
    // N24: Read non-blocking status cache first (never acquiring llama_asr_runtime() during 45s startup!)
    let cached = llama_asr_status_cache().lock().ok().and_then(|g| g.clone());
    if let Some(st) = cached {
        if is_voice_llama_verified_alive(&st) {
            return (true, st.port, st.model_id, st.backend);
        }
    }
    if let Ok(raw) = fs::read_to_string(voice_server_state_path(data_dir)) {
        if let Ok(st) = serde_json::from_str::<VoiceLlamaServerState>(&raw) {
            if is_voice_llama_verified_alive(&st) {
                return (true, st.port, st.model_id, st.backend);
            }
        }
    }
    (false, 0, String::new(), String::new())
}

/// B08 + B06: Stops managed voice llama-server instances filtered by optional `only_model_id` and
/// optional exact `(pid, pid_start_id)` identity so neither delete nor idle-reaper can kill an unrelated instance B!
fn stop_llama_asr_locked_for_model(
    data_dir: &Path,
    rt: &mut LlamaAsrRuntime,
    only_model_id: Option<&str>,
    only_identity: Option<(u32, &str)>,
) -> Result<bool, String> {
    let mut stopped = false;
    let sp = voice_server_state_path(data_dir);
    // B08: Treat ONLY explicit `ErrorKind::NotFound` as absent; fail closed on ANY I/O or JSON parse error!
    let disk_state: Option<VoiceLlamaServerState> = match fs::read_to_string(&sp) {
        Ok(raw) => {
            let st = serde_json::from_str::<VoiceLlamaServerState>(&raw)
                .map_err(|e| format!("解析语音服务状态文件失败，已中止停止/删除: {e}"))?;
            Some(st)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("读取语音服务状态文件失败，已中止停止/删除: {e}")),
    };
    let mem_state = rt.state.clone();
    let matches_target = |s: &VoiceLlamaServerState| -> bool {
        only_model_id.map_or(true, |mid| s.model_id == mid)
            && only_identity.map_or(true, |(pid, sid)| s.pid == pid && s.pid_start_id == sid)
    };

    let mut targets: Vec<VoiceLlamaServerState> = Vec::new();
    if let Some(ref st) = mem_state {
        if matches_target(st) {
            targets.push(st.clone());
        }
    }
    if let Some(ref st) = disk_state {
        if matches_target(st)
            && !targets
                .iter()
                .any(|x| x.pid == st.pid && x.pid_start_id == st.pid_start_id)
        {
            targets.push(st.clone());
        }
    }

    let mut stopped_identities: Vec<(u32, String)> = Vec::new();
    for st in &targets {
        let mut handled_via_child = false;
        let child_matches_identity = rt.child.as_ref().is_some_and(|ch| ch.id() == st.pid)
            && rt
                .state
                .as_ref()
                .is_some_and(|ms| ms.pid == st.pid && ms.pid_start_id == st.pid_start_id);
        if child_matches_identity {
            let mut ch = rt.child.take().unwrap();
            match ch.try_wait() {
                Ok(Some(_)) => {
                    stopped = true;
                    stopped_identities.push((st.pid, st.pid_start_id.clone()));
                    handled_via_child = true;
                }
                _ => {
                    if let Err(e) = ch.kill() {
                        if !matches!(ch.try_wait(), Ok(Some(_))) {
                            rt.child = Some(ch);
                            return Err(format!("终止语音推理进程 (PID {}) 失败: {e}", st.pid));
                        }
                    }
                    if let Err(e) = ch.wait() {
                        return Err(format!("等待语音推理进程 (PID {}) 退出失败: {e}", st.pid));
                    }
                    stopped = true;
                    stopped_identities.push((st.pid, st.pid_start_id.clone()));
                    handled_via_child = true;
                }
            }
        }
        if !handled_via_child {
            // B08: Refuse to skip termination when process identity fields are missing!
            if st.exe_path.is_empty() || st.pid_start_id.is_empty() {
                return Err(format!(
                    "语音推理进程 (PID {}) 身份标识缺失，无法安全确认其已退出",
                    st.pid
                ));
            }
            let term = local_ai::terminate_verified_pid(st.pid, &st.exe_path, &st.pid_start_id)?;
            if term {
                stopped = true;
            }
            stopped_identities.push((st.pid, st.pid_start_id.clone()));
        }
    }

    // Only clean up an orphaned owned child when doing an unconditional stop
    if only_model_id.is_none() && only_identity.is_none() {
        if let Some(mut stale_ch) = rt.child.take() {
            let stale_pid = stale_ch.id();
            if !matches!(stale_ch.try_wait(), Ok(Some(_))) {
                if let Err(e) = stale_ch.kill() {
                    if !matches!(stale_ch.try_wait(), Ok(Some(_))) {
                        rt.child = Some(stale_ch);
                        return Err(format!("终止旧语音推理进程 (PID {stale_pid}) 失败: {e}"));
                    }
                }
                let _ = stale_ch.wait();
                stopped = true;
            }
        }
    }

    if rt.state.as_ref().is_some_and(matches_target)
        || (only_model_id.is_none() && only_identity.is_none())
    {
        rt.state = None;
        rt.last_used = None;
        if let Ok(mut c) = llama_asr_status_cache().lock() {
            if c.as_ref().is_some_and(matches_target)
                || (only_model_id.is_none() && only_identity.is_none())
            {
                *c = None;
            }
        }
    }

    // B08 + R701: Only remove voice_server.json when its current record matches the stop target
    // AND is CONFIRMED stopped by exact `(pid, pid_start_id)` or explicitly `NotRunningOrMismatch`
    // (NEVER delete a replacement instance's state or delete on `UnknownError` / parse failure!).
    if sp.exists() {
        let safe_to_remove = fs::read_to_string(&sp)
            .ok()
            .and_then(|raw| serde_json::from_str::<VoiceLlamaServerState>(&raw).ok())
            .map(|cur| {
                matches_target(&cur)
                    && (stopped_identities
                        .iter()
                        .any(|(p, sid)| *p == cur.pid && *sid == cur.pid_start_id)
                        || (!cur.exe_path.is_empty()
                            && !cur.pid_start_id.is_empty()
                            && local_ai::query_verified_pid_liveness(
                                cur.pid,
                                &cur.exe_path,
                                &cur.pid_start_id,
                            ) == local_ai::ProcessLiveness::NotRunningOrMismatch))
            })
            .unwrap_or(false);
        if safe_to_remove {
            let _ = fs::remove_file(&sp);
        }
    }
    Ok(stopped)
}

fn stop_llama_asr_locked(data_dir: &Path, rt: &mut LlamaAsrRuntime) -> Result<bool, String> {
    stop_llama_asr_locked_for_model(data_dir, rt, None, None)
}

pub fn stop_llama_asr_server(data_dir: &Path) -> Result<bool, String> {
    let _srv_lock =
        local_ai::acquire_blocking_dir_lock(&voice_root(data_dir).join(".voice_srv.lock"))?;
    let mut rt = llama_asr_runtime()
        .lock()
        .map_err(|_| "语音服务锁异常".to_string())?;
    stop_llama_asr_locked_for_model(data_dir, &mut rt, None, None)
}

fn stop_llama_asr_server_by_identity(
    data_dir: &Path,
    pid: u32,
    pid_start_id: &str,
) -> Result<bool, String> {
    let _srv_lock =
        local_ai::acquire_blocking_dir_lock(&voice_root(data_dir).join(".voice_srv.lock"))?;
    let mut rt = llama_asr_runtime()
        .lock()
        .map_err(|_| "语音服务锁异常".to_string())?;
    stop_llama_asr_locked_for_model(data_dir, &mut rt, None, Some((pid, pid_start_id)))
}

fn pick_voice_loopback_port() -> u16 {
    for port in VOICE_LLAMA_DEFAULT_PORT..VOICE_LLAMA_DEFAULT_PORT + 20 {
        if port == VOICE_LAN_RELAY_DEFAULT_PORT {
            continue;
        }
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or(VOICE_LLAMA_DEFAULT_PORT)
}

fn ensure_llama_asr_server_running(
    data_dir: &Path,
    model_id: &str,
    gpu_mode: &str,
) -> Result<(u16, String), String> {
    let (port, tok, _) =
        ensure_llama_asr_server_running_cancellable_ex(data_dir, model_id, gpu_mode, None)?;
    Ok((port, tok))
}

/// R701 + B08: Returns `(port, token, spawned_identity)` where `spawned_identity` is `Some((pid, pid_start_id))`
/// ONLY when this call spawned a new child process (and `None` when reusing an existing server).
fn ensure_llama_asr_server_running_cancellable_ex(
    data_dir: &Path,
    model_id: &str,
    gpu_mode: &str,
    cancel_flag: Option<&AtomicBool>,
) -> Result<(u16, String, Option<(u32, String)>), String> {
    let is_cancelled = || cancel_flag.is_some_and(|f| f.load(Ordering::Relaxed));
    if is_cancelled() {
        return Err("已取消下载".to_string());
    }
    let spec = find_voice_model(model_id)
        .ok_or_else(|| format!("未知语音模型: {model_id}"))?;
    if spec.engine != VoiceEngineKind::LlamaServerAsr {
        return Err("该模型不是 llama-server GGUF 模型".to_string());
    }
    let mdir = voice_model_dir(data_dir, spec.id);
    if spec.files.len() < 2 {
        return Err("Qwen3-ASR GGUF 缺少权重或 mmproj 定义".to_string());
    }
    let model_path = mdir.join(spec.files[0].filename);
    let mmproj_path = mdir.join(spec.files[1].filename);
    if !model_path.is_file() || !mmproj_path.is_file() {
        return Err(format!("语音模型「{}」未完整下载，请先一键部署", spec.name));
    }
    let use_cpu = gpu_mode.eq_ignore_ascii_case("cpu");

    // B08: Hold cross-process `.voice_srv.lock` continuously across reuse check, spawn, ready wait,
    // and `voice_server.json` publication so another process can NEVER delete the model during startup!
    let _srv_lock =
        local_ai::acquire_blocking_dir_lock(&voice_root(data_dir).join(".voice_srv.lock"))?;
    let mut rt = llama_asr_runtime()
        .lock()
        .map_err(|_| "语音服务锁异常".to_string())?;
    // A21 + B07 + B06: Verify PID identity, port ownership, model_id, AND use_cpu backend match before reusing,
    // and stamp cross-process `last_used_at_ms` in `voice_server.json`!
    if let Some(mut st) = rt
        .state
        .as_ref()
        .filter(|st| {
            st.model_id == model_id
                && st.use_cpu == use_cpu
                && is_voice_llama_verified_alive(st)
        })
        .cloned()
    {
        st.last_used_at_ms = chrono::Utc::now().timestamp_millis();
        if let Ok(bytes) = serde_json::to_vec_pretty(&st) {
            let _ = atomic_write_bytes(&voice_server_state_path(data_dir), &bytes);
        }
        let ret = (st.port, st.api_token.clone(), None);
        rt.state = Some(st.clone());
        rt.last_used = Some(Instant::now());
        if let Ok(mut c) = llama_asr_status_cache().lock() {
            *c = Some(st);
        }
        return Ok(ret);
    }
    // Check cross-process persisted instance (e.g. started by XingYu Studio and used by XingYuServer)
    if let Ok(raw) = fs::read_to_string(voice_server_state_path(data_dir)) {
        if let Ok(mut st) = serde_json::from_str::<VoiceLlamaServerState>(&raw) {
            if st.model_id == model_id
                && st.use_cpu == use_cpu
                && is_voice_llama_verified_alive(&st)
            {
                st.last_used_at_ms = chrono::Utc::now().timestamp_millis();
                if let Ok(bytes) = serde_json::to_vec_pretty(&st) {
                    let _ = atomic_write_bytes(&voice_server_state_path(data_dir), &bytes);
                }
                let ret = (st.port, st.api_token.clone(), None);
                rt.state = Some(st.clone());
                rt.last_used = Some(Instant::now());
                if let Ok(mut c) = llama_asr_status_cache().lock() {
                    *c = Some(st);
                }
                return Ok(ret);
            }
        }
    }

    if is_cancelled() {
        return Err("已取消下载".to_string());
    }
    // N13 + A28 + N07: Verify & prepare target runtime archive into immutable hash-addressed dir BEFORE
    // stopping any existing working server, so switching Vulkan->CPU when CPU archive is missing never bricks the old server!
    let dummy_cancel = AtomicBool::new(false);
    let eff_cancel = cancel_flag.unwrap_or(&dummy_cancel);
    let server_exe = local_ai::ensure_verified_llama_server_for_voice(data_dir, use_cpu, eff_cancel)?;
    if is_cancelled() {
        return Err("已取消下载".to_string());
    }

    stop_llama_asr_locked(data_dir, &mut rt)?;
    let port = pick_voice_loopback_port();
    let api_token = format!(
        "xy_voice_{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let hw = local_ai::detect_local_hardware();
    let ngl = if use_cpu { "0" } else { "99" };
    let backend = if use_cpu {
        "CPU".to_string()
    } else if cfg!(target_os = "macos") && cfg!(target_arch = "aarch64") {
        "Metal GPU".to_string()
    } else if hw.gpu_vram_gb > 0.0 || !hw.gpu_name.is_empty() {
        format!("Vulkan GPU ({})", hw.gpu_name)
    } else {
        "CPU".to_string()
    };

    let mut cmd = Command::new(&server_exe);
    cmd.args([
        "-m",
        &model_path.to_string_lossy(),
        "--mmproj",
        &mmproj_path.to_string_lossy(),
        "--host",
        "127.0.0.1",
        "--port",
        &port.to_string(),
        "--api-key",
        &api_token,
        "-ngl",
        ngl,
        "-c",
        "4096",
        "--jinja",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动本机语音 llama-server 失败: {e}"))?;
    let pid = child.id();
    // R801: Capture OS process start identity immediately after spawn and check kill/wait errors on ALL abort paths
    // (preserving `rt.child` if termination fails so subsequent stop/retry can cleanly reap it!).
    let initial_start_id = local_ai::capture_pid_start_id(pid)
        .ok()
        .filter(|s| !s.is_empty());
    let terminate_spawned = |child: &mut Child| -> Result<(), String> {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return Ok(());
        }
        let sid_disp = initial_start_id.as_deref().unwrap_or("unknown");
        if let Err(e) = child.kill() {
            if !matches!(child.try_wait(), Ok(Some(_))) {
                return Err(format!(
                    "语音服务进程停止清理失败 (PID {pid}, start_id={sid_disp})，进程可能仍在运行：{e}"
                ));
            }
        }
        if let Err(e) = child.wait() {
            return Err(format!(
                "等待语音服务进程退出清理失败 (PID {pid}, start_id={sid_disp})，进程可能仍在运行：{e}"
            ));
        }
        Ok(())
    };

    let expected_file = spec.files[0].filename;
    let deadline = Instant::now() + Duration::from_secs(45);
    let mut ready = false;
    while Instant::now() < deadline {
        if is_cancelled() {
            if let Err(kill_err) = terminate_spawned(&mut child) {
                rt.child = Some(child);
                return Err(kill_err);
            }
            return Err("已取消下载".to_string());
        }
        if let Ok(Some(exit)) = child.try_wait() {
            return Err(format!(
                "本机语音引擎提前退出 ({exit})，请检查显存/内存是否充足或改选轻量档位"
            ));
        }
        if local_ai::verify_loopback_port_owned_by_pid(port, pid)
            && is_voice_llama_healthy(port, &api_token, expected_file)
        {
            ready = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    if !ready {
        if let Err(kill_err) = terminate_spawned(&mut child) {
            rt.child = Some(child);
            return Err(kill_err);
        }
        return Err("等待本机语音服务就绪超时（45 秒）".to_string());
    }

    let now_ms = chrono::Utc::now().timestamp_millis();
    // B08: Fail closed and reap child process if OS PID start identity cannot be captured
    // (NEVER publish empty `pid_start_id` that would prevent cross-process stop/delete/restart!).
    let pid_start_id = match local_ai::capture_pid_start_id(pid) {
        Ok(s) if !s.is_empty() => s,
        Ok(_) => {
            if let Err(kill_err) = terminate_spawned(&mut child) {
                rt.child = Some(child);
                return Err(kill_err);
            }
            return Err("获取语音推理进程启动标识为空（已终止子进程）".to_string());
        }
        Err(e) => {
            if let Err(kill_err) = terminate_spawned(&mut child) {
                rt.child = Some(child);
                return Err(kill_err);
            }
            return Err(format!("获取语音推理进程启动标识失败（已终止子进程）：{}", e));
        }
    };
    let exe_path_str = server_exe.to_string_lossy().to_string();
    if exe_path_str.is_empty() {
        if let Err(kill_err) = terminate_spawned(&mut child) {
            rt.child = Some(child);
            return Err(kill_err);
        }
        return Err("语音推理进程可执行路径为空（已终止子进程）".to_string());
    }
    let st = VoiceLlamaServerState {
        pid,
        exe_path: exe_path_str,
        pid_start_id: pid_start_id.clone(),
        use_cpu,
        port,
        api_token: api_token.clone(),
        model_id: model_id.to_string(),
        backend,
        started_at_ms: now_ms,
        last_used_at_ms: now_ms,
    };
    // B08: Fail closed and reap child process if persisting voice_server.json fails
    // so another process can NEVER see missing state and delete a running model!
    let state_bytes = match serde_json::to_vec_pretty(&st) {
        Ok(b) => b,
        Err(e) => {
            if let Err(kill_err) = terminate_spawned(&mut child) {
                rt.child = Some(child);
                return Err(kill_err);
            }
            return Err(format!("序列化语音服务状态失败: {e}"));
        }
    };
    if let Err(e) = atomic_write_bytes(&voice_server_state_path(data_dir), &state_bytes) {
        if let Err(kill_err) = terminate_spawned(&mut child) {
            rt.child = Some(child);
            return Err(kill_err);
        }
        return Err(format!("持久化语音服务状态失败（已终止子进程）: {e}"));
    }
    if let Ok(mut c) = llama_asr_status_cache().lock() {
        *c = Some(st.clone());
    }
    rt.child = Some(child);
    rt.state = Some(st);
    rt.last_used = Some(Instant::now());
    Ok((port, api_token, Some((pid, pid_start_id))))
}

// ============================================================================
// Pure-Rust WAV PCM16 Encoder & OpenAI `/v1/audio/transcriptions` Client
// ============================================================================

pub fn encode_wav_pcm16(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36u32.saturating_add(data_bytes);
    let byte_rate = sample_rate.saturating_mul(2);
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

pub fn decode_wav_pcm16_to_f32_16k(wav: &[u8]) -> Result<Vec<f32>, String> {
    if wav.len() < 44 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return Err("无效的 WAV 音频头".to_string());
    }
    let mut pos = 12usize;
    let mut channels = 1u16;
    let mut sample_rate = TARGET_SAMPLE_RATE;
    let mut bits_per_sample = 16u16;
    let mut pcm_data: Option<&[u8]> = None;

    while pos + 8 <= wav.len() {
        let chunk_id = &wav[pos..pos + 4];
        let chunk_len =
            u32::from_le_bytes([wav[pos + 4], wav[pos + 5], wav[pos + 6], wav[pos + 7]]) as usize;
        pos += 8;
        if pos.saturating_add(chunk_len) > wav.len() {
            break;
        }
        if chunk_id == b"fmt " && chunk_len >= 16 {
            let audio_fmt = u16::from_le_bytes([wav[pos], wav[pos + 1]]);
            if audio_fmt != 1 {
                return Err("仅支持未压缩 PCM WAV 音频".to_string());
            }
            channels = u16::from_le_bytes([wav[pos + 2], wav[pos + 3]]).max(1);
            sample_rate =
                u32::from_le_bytes([wav[pos + 4], wav[pos + 5], wav[pos + 6], wav[pos + 7]]);
            bits_per_sample = u16::from_le_bytes([wav[pos + 14], wav[pos + 15]]);
        } else if chunk_id == b"data" {
            pcm_data = Some(&wav[pos..pos + chunk_len]);
            break;
        }
        pos = pos.saturating_add(chunk_len + (chunk_len % 2));
    }
    if bits_per_sample != 16 {
        return Err(format!("仅支持 16-bit PCM WAV（收到 {bits_per_sample}-bit）"));
    }
    // A23: Reject pathological sample rates / channel counts / durations before allocating!
    if !(8_000..=192_000).contains(&sample_rate) {
        return Err(format!("不支持的 WAV 采样率: {sample_rate} Hz（仅支持 8k–192k Hz）"));
    }
    if !(1..=8).contains(&channels) {
        return Err(format!("不支持的 WAV 声道数: {channels}"));
    }
    let data = pcm_data.ok_or("WAV 缺少 data 音频块")?;
    let frame_bytes = channels as usize * 2;
    let frames = data.len() / frame_bytes;
    let max_src_frames = (sample_rate as usize).saturating_mul(120);
    if frames > max_src_frames {
        return Err("音频时长超出 120 秒安全上限".to_string());
    }
    let mut mono = Vec::with_capacity(frames);
    for i in 0..frames {
        let mut acc = 0.0f32;
        for ch in 0..channels as usize {
            let off = i * frame_bytes + ch * 2;
            let sample = i16::from_le_bytes([data[off], data[off + 1]]);
            acc += sample as f32 / 32768.0;
        }
        mono.push(acc / channels as f32);
    }
    Ok(resample_linear_to_16k(&mono, sample_rate))
}

pub fn resample_linear_to_16k(input: &[f32], src_rate: u32) -> Vec<f32> {
    if input.is_empty() || src_rate == 0 || src_rate == TARGET_SAMPLE_RATE {
        return input.to_vec();
    }
    let ratio = src_rate as f64 / TARGET_SAMPLE_RATE as f64;
    let max_out = (TARGET_SAMPLE_RATE as usize).saturating_mul(120);
    let out_len = (((input.len() as f64) / ratio).round().max(1.0) as usize).min(max_out);
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src_pos = i as f64 * ratio;
        let idx = src_pos.floor() as usize;
        let frac = (src_pos - idx as f64) as f32;
        let s0 = input.get(idx).copied().unwrap_or(0.0);
        let s1 = input.get(idx + 1).copied().unwrap_or(s0);
        out.push(s0 + (s1 - s0) * frac);
    }
    out
}

pub fn validate_voice_api_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请先配置语音转写 API 地址".to_string());
    }
    let parsed = reqwest::Url::parse(trimmed).map_err(|_| "无效的语音 API 地址".to_string())?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("语音 API 地址不允许内嵌账号密码".to_string());
    }
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    match parsed.scheme() {
        "https" => Ok(trimmed.to_string()),
        "http" => {
            if is_loopback_or_private_lan_host(&host) {
                Ok(trimmed.to_string())
            } else {
                Err("公网语音 API 必须使用 HTTPS（仅本机环回与局域网内网 IP 允许 HTTP）".to_string())
            }
        }
        _ => Err("仅支持 https:// 或局域网 http:// 语音 API 地址".to_string()),
    }
}

fn is_loopback_or_private_lan_host(host: &str) -> bool {
    if host == "localhost" || host == "127.0.0.1" || host == "::1" || host == "[::1]" {
        return true;
    }
    let cleaned = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = cleaned.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => {
                v4.is_loopback() || v4.is_private() || v4.is_link_local()
            }
            std::net::IpAddr::V6(v6) => v6.is_loopback(),
        };
    }
    host.ends_with(".local")
}

fn build_multipart_wav_body(
    boundary: &str,
    wav_bytes: &[u8],
    model: &str,
    prompt: &str,
    language: &str,
) -> Vec<u8> {
    let mut body = Vec::with_capacity(wav_bytes.len() + 1024);
    let mut push_field = |name: &str, val: &str| {
        if val.is_empty() {
            return;
        }
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n{val}\r\n").as_bytes(),
        );
    };
    push_field("model", if model.is_empty() { "qwen3-asr" } else { model });
    push_field("response_format", "json");
    if !language.is_empty() {
        push_field("language", language);
    }
    if !prompt.is_empty() {
        push_field("prompt", prompt);
    }
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        b"Content-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n",
    );
    body.extend_from_slice(wav_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

fn post_openai_audio_transcription(
    endpoint_url: &str,
    api_token: &str,
    model_name: &str,
    wav_bytes: &[u8],
    prompt: &str,
    language: &str,
    timeout_secs: u64,
) -> Result<(String, String), String> {
    // N04: Always resolve through the SINGLE canonical URL builder used by target validation!
    let full_url = resolve_voice_transcription_url(endpoint_url)?;
    let is_local = reqwest::Url::parse(&full_url)
        .ok()
        .and_then(|u| u.host_str().map(is_loopback_or_private_lan_host))
        .unwrap_or(false);
    let boundary = format!("----XingYuVoice{}", uuid::Uuid::new_v4().simple());
    let body = build_multipart_wav_body(&boundary, wav_bytes, model_name, prompt, language);
    // N18: Always strip any accidental leading "Bearer " prefix before formatting Authorization header!
    let token_clean = crate::ai_client::normalize_api_token(api_token).to_string();

    let (status, resp_text) = run_voice_http_blocking(async move {
        // A17: Disable automatic HTTP redirects so 307/308 can NEVER replay audio/Bearer token to another origin or plaintext HTTP!
        let mut builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(timeout_secs.clamp(5, 90)))
            .redirect(reqwest::redirect::Policy::none());
        if is_local {
            builder = builder.no_proxy();
        }
        let client = builder
            .build()
            .map_err(|e| format!("初始化 HTTP 语音客户端失败: {e}"))?;
        let mut req = client
            .post(&full_url)
            .header(
                "Content-Type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(body);
        if !token_clean.is_empty() {
            req = req.header("Authorization", format!("Bearer {token_clean}"));
        }
        let resp = req
            .send()
            .await
            .map_err(|e| format!("语音转写请求失败: {e}"))?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        Ok((status, text))
    })?;
    if !status.is_success() {
        let preview: String = resp_text.chars().take(160).collect();
        return Err(format!("语音接口返回 HTTP {status}: {preview}"));
    }
    // B14: Strictly require valid JSON with a non-empty `text` string (never commit raw HTML/error pages!)
    let v: serde_json::Value = serde_json::from_str(&resp_text)
        .map_err(|_| "语音接口未返回合法 JSON 响应".to_string())?;
    let text = v
        .get("text")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "语音接口响应缺少 text 字段".to_string())?
        .trim()
        .to_string();
    if text.is_empty() {
        return Err("未识别到清晰语音".to_string());
    }
    let lang = v
        .get("detected_lang")
        .or_else(|| v.get("language"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    Ok((text, lang))
}

// ============================================================================
// Three-Layer Mainland Mandarin vs Taiwan Mandarin Adaptive Router
// + Pure-Rust Acoustic Accent Analyzer + CJK/EN/JA Mixed Formatter
// ============================================================================

struct AccentMemoryState {
    /// Positive = Taiwan Mandarin leaning, Negative = Mainland Mandarin leaning, clamped [-4, 4]
    score: i32,
    /// Optional explicit HUD toggle override: None | Some("auto") | Some("zh_cn") | Some("zh_tw")
    manual_override: Option<String>,
}

#[cfg(test)]
fn test_accent_rwlock() -> &'static std::sync::RwLock<()> {
    static LOCK: OnceLock<std::sync::RwLock<()>> = OnceLock::new();
    LOCK.get_or_init(|| std::sync::RwLock::new(()))
}

fn accent_memory_lock() -> &'static Mutex<AccentMemoryState> {
    static MEM: OnceLock<Mutex<AccentMemoryState>> = OnceLock::new();
    MEM.get_or_init(|| {
        Mutex::new(AccentMemoryState {
            score: 0,
            manual_override: None,
        })
    })
}

/// Synchronize variant state from persisted settings (`XingYuCore::open`, `reload_settings`, `save_settings`).
/// Clears any temporary HUD manual override so persisted `settings.voice.mandarin_variant` governs transcription.
/// R503: Always lock `voice_hud_runtime()` BEFORE `accent_memory_lock()` (same universal lock order as poll/start/stop)
/// so clearing `manual_override` and bumping `variant_settings_gen` happen atomically in one critical section!
pub fn sync_voice_variant_from_settings(setting: &str) {
    #[cfg(test)]
    let _test_guard = test_accent_rwlock().read().ok();
    let trimmed = setting.trim().to_ascii_lowercase();
    let canon = match trimmed.as_str() {
        "zh_tw" | "tw" | "hant" | "taiwan" => "zh_tw",
        "zh_cn" | "cn" | "hans" | "mainland" => "zh_cn",
        _ => "auto",
    };
    let is_locked = canon != "auto";
    if let Ok(mut rt) = voice_hud_runtime().lock() {
        if let Ok(mut g) = accent_memory_lock().lock() {
            g.manual_override = None;
            if !is_locked {
                g.score = 0;
            }
        }
        rt.persisted_mandarin_variant = canon.to_string();
        rt.variant_settings_gen = rt.variant_settings_gen.wrapping_add(1);
        // R306: Sync active capture's mandarin_variant so live transcription matches the updated HUD badge
        // without altering any other bound target/API/AI snapshot fields!
        if let Some(ref mut cap) = rt.capture {
            cap.settings_snapshot.mandarin_variant = canon.to_string();
        }
        if rt.snapshot.state != "idle" {
            rt.snapshot.variant_badge = match canon {
                "zh_tw" => "臺".to_string(),
                "zh_cn" => "简".to_string(),
                _ => "自动".to_string(),
            };
        }
    }
}

/// R409 + R503: Atomic read-only snapshot of effective voice variant + monotonic persisted-settings generation
/// under universal lock order (`voice_hud_runtime` -> `accent_memory_lock`).
pub fn query_effective_voice_variant() -> (String, u64) {
    let Ok(rt) = voice_hud_runtime().lock() else {
        return ("auto".to_string(), 0);
    };
    let manual = accent_memory_lock()
        .lock()
        .ok()
        .and_then(|g| g.manual_override.clone());
    let persisted = rt
        .capture
        .as_ref()
        .map(|c| c.settings_snapshot.mandarin_variant.clone())
        .unwrap_or_else(|| rt.persisted_mandarin_variant.clone());
    let vgen = rt.variant_settings_gen;
    let raw = manual.unwrap_or(persisted);
    let canon = match raw.trim().to_ascii_lowercase().as_str() {
        "zh_tw" | "tw" | "hant" | "taiwan" => "zh_tw".to_string(),
        "zh_cn" | "cn" | "hans" | "mainland" => "zh_cn".to_string(),
        _ => "auto".to_string(),
    };
    (canon, vgen)
}

pub fn voice_variant_settings_gen() -> u64 {
    voice_hud_runtime()
        .lock()
        .map(|rt| rt.variant_settings_gen)
        .unwrap_or(0)
}

/// R602: Atomically update manual variant override AND return `(effective_variant, variant_settings_gen)`
/// within the SAME `voice_hud_runtime()` critical section (universal HUD -> ACCENT lock order).
pub fn set_voice_variant_override_with_gen(variant: &str) -> (String, u64) {
    let trimmed = variant.trim().to_ascii_lowercase();
    let norm = match trimmed.as_str() {
        "" => None,
        "zh_tw" | "tw" | "hant" | "taiwan" => Some("zh_tw".to_string()),
        "zh_cn" | "cn" | "hans" | "mainland" => Some("zh_cn".to_string()),
        _ => Some("auto".to_string()),
    };
    let mut out = norm.clone().unwrap_or_else(|| "auto".to_string());
    let mut vgen = 0u64;
    // R503 + R602: Lock `voice_hud_runtime` FIRST, then `accent_memory_lock` SECOND for atomic state + generation!
    if let Ok(mut rt) = voice_hud_runtime().lock() {
        if let Ok(mut g) = accent_memory_lock().lock() {
            g.manual_override = norm.clone();
            if !matches!(norm.as_deref(), Some("zh_tw") | Some("zh_cn")) {
                g.score = 0;
            }
        }
        vgen = rt.variant_settings_gen;
        if norm.is_none() {
            let eff_raw = rt
                .capture
                .as_ref()
                .map(|c| c.settings_snapshot.mandarin_variant.as_str())
                .unwrap_or(rt.persisted_mandarin_variant.as_str());
            out = match eff_raw.trim().to_ascii_lowercase().as_str() {
                "zh_tw" | "tw" | "hant" | "taiwan" => "zh_tw".to_string(),
                "zh_cn" | "cn" | "hans" | "mainland" => "zh_cn".to_string(),
                _ => "auto".to_string(),
            };
        }
        if rt.snapshot.state != "idle" {
            rt.snapshot.variant_badge = match out.as_str() {
                "zh_tw" => "臺".to_string(),
                "zh_cn" => "简".to_string(),
                _ => "自动".to_string(),
            };
        }
    }
    (out, vgen)
}

pub fn set_voice_variant_override(variant: &str) -> String {
    set_voice_variant_override_with_gen(variant).0
}

pub fn current_accent_memory() -> String {
    if let Ok(g) = accent_memory_lock().lock() {
        if let Some(ref ov) = g.manual_override {
            if ov == "zh_tw" || ov == "zh_cn" {
                return ov.clone();
            }
        }
        if g.score >= 2 {
            return "zh_tw".to_string();
        }
        if g.score <= -2 {
            return "zh_cn".to_string();
        }
    }
    "auto".to_string()
}

/// Strip raw ASR control tokens (`<think>language Chinese</think>`, `language Chinese<asr_text>`,
/// SenseVoice `<|zh|><|NEUTRAL|><|Speech|><|withitn|>`) and extract detected language/dialect label.
pub fn parse_asr_tags_and_clean_raw(raw: &str, api_lang_hint: &str) -> (String, String) {
    let mut text = raw.trim().to_string();
    let mut detected = api_lang_hint
        .trim()
        .trim_start_matches("<|")
        .trim_end_matches("|>")
        .trim()
        .to_string();

    // 1. Handle Qwen3-ASR `<think>language X</think>` thinking block
    if let Some(start) = text.find("<think>") {
        if let Some(end_rel) = text[start..].find("</think>") {
            let think_inner = &text[start + 7..start + end_rel];
            if let Some(lang_pos) = think_inner.to_ascii_lowercase().find("language") {
                let rest = think_inner[lang_pos + 8..].trim();
                let tok = rest
                    .split(|c: char| c.is_whitespace() || c == '<' || c == ',' || c == ';')
                    .next()
                    .unwrap_or("")
                    .trim();
                if !tok.is_empty() && detected.is_empty() {
                    detected = tok.to_string();
                }
            }
            let mut stripped = String::new();
            stripped.push_str(&text[..start]);
            stripped.push_str(&text[start + end_rel + 8..]);
            text = stripped.trim().to_string();
        }
    }

    // 2. Handle Qwen3-ASR `language X<asr_text>Actual text`
    if let Some(tag_pos) = text.find("<asr_text>") {
        let prefix = text[..tag_pos].trim();
        if let Some(lang_pos) = prefix.to_ascii_lowercase().find("language") {
            let rest = prefix[lang_pos + 8..].trim();
            let tok = rest.split_whitespace().next().unwrap_or("").trim();
            if !tok.is_empty() && detected.is_empty() {
                detected = tok.to_string();
            }
        }
        text = text[tag_pos + 10..].trim().to_string();
    }

    // 3. Handle SenseVoice `<|zh|><|NEUTRAL|><|Speech|><|withitn|>` tags (B13: search AFTER `<|` so `<|>` never panics!)
    while let Some(s) = text.find("<|") {
        let content_start = s + 2;
        if let Some(e_rel) = text[content_start..].find("|>") {
            let tag = text[content_start..content_start + e_rel].trim();
            let low = tag.to_ascii_lowercase();
            if matches!(low.as_str(), "zh" | "en" | "ja" | "ko" | "yue") && detected.is_empty() {
                detected = low;
            }
            let mut next = String::new();
            next.push_str(&text[..s]);
            next.push_str(&text[content_start + e_rel + 2..]);
            text = next;
        } else {
            break;
        }
    }

    (text.trim().to_string(), detected)
}

/// High-precision Mainland Simplified -> Taiwan Traditional vocabulary table (s2twp)
/// applied strictly BEFORE `convert_s2tw()` when Taiwan Mandarin output is selected.
const S2TWP_LEXICAL_RULES: &[(&str, &str)] = &[
    ("视频会议", "視訊會議"),
    ("人工智能", "人工智慧"),
    ("机器学习", "機器學習"),
    ("操作系统", "作業系統"),
    ("数据库", "資料庫"),
    ("服务器", "伺服器"),
    ("存储器", "記憶體"),
    ("内存", "記憶體"),
    ("硬盘", "硬碟"),
    ("U盘", "隨身碟"),
    ("u盘", "隨身碟"),
    ("文件夹", "資料夾"),
    ("软件", "軟體"),
    ("硬件", "硬體"),
    ("网络", "網路"),
    ("互联网", "網際網路"),
    ("视频", "影片"),
    ("音频", "音訊"),
    ("信息", "資訊"),
    ("鼠标", "滑鼠"),
    ("屏幕", "螢幕"),
    ("默认", "預設"),
    ("项目", "專案"),
    ("程序", "程式"),
    ("代码", "程式碼"),
    ("博客", "部落格"),
    ("激光", "雷射"),
    ("打印", "列印"),
    ("打印机", "印表機"),
    ("出租车", "計程車"),
    ("地铁", "捷運"),
    ("公交车", "公車"),
    ("摩托车", "機車"),
    ("自行车", "腳踏車"),
    ("盒饭", "便當"),
    ("方便面", "泡麵"),
    ("土豆", "馬鈴薯"),
    ("西红柿", "番茄"),
    ("菠萝", "鳳梨"),
    ("质量", "品質"),
    ("支持", "支援"),
    ("反馈", "回饋"),
    ("联系", "聯絡"),
    ("激活", "啟用"),
    ("登录", "登入"),
    ("注销", "登出"),
    ("缓存", "快取"),
    ("带宽", "頻寬"),
    ("像素", "畫素"),
    ("分辨率", "解析度"),
    ("云端", "雲端"),
    ("账号", "帳號"),
    ("短信", "簡訊"),
    ("充电宝", "行動電源"),
    ("优盘", "隨身碟"),
    ("笔记本电脑", "筆記型電腦"),
];

pub fn convert_to_taiwan_mandarin(text: &str) -> String {
    // Preserve Japanese clauses intact inside CN+JA mixed sentences: only apply s2twp + s2tw
    // to segments that do NOT contain Japanese Hiragana/Katakana.
    if contains_japanese_kana(text) {
        let mut out = String::with_capacity(text.len());
        let mut seg = String::new();
        let flush_seg = |s: &mut String, dst: &mut String| {
            if s.is_empty() {
                return;
            }
            if contains_japanese_kana(s) {
                dst.push_str(s);
            } else {
                let mut work = s.clone();
                for &(src, rep) in S2TWP_LEXICAL_RULES {
                    if work.contains(src) {
                        work = work.replace(src, rep);
                    }
                }
                dst.push_str(&convert_s2tw(&work));
            }
            s.clear();
        };
        for ch in text.chars() {
            seg.push(ch);
            if matches!(ch, '。' | '！' | '？' | '\n' | ';' | '；') {
                flush_seg(&mut seg, &mut out);
            }
        }
        flush_seg(&mut seg, &mut out);
        return out;
    }
    let mut work = text.to_string();
    for &(src, dst) in S2TWP_LEXICAL_RULES {
        if work.contains(src) {
            work = work.replace(src, dst);
        }
    }
    convert_s2tw(&work)
}

/// B11: Reverse Taiwan -> Mainland Simplified lexical + character conversion (preserving Japanese clauses),
/// applied when user explicitly locks Mainland Simplified (`zh_cn`) so Traditional ASR output still converts cleanly!
pub fn convert_to_mainland_mandarin(text: &str) -> String {
    const TW2CN_LEXICAL_RULES: &[(&str, &str)] = &[
        ("視訊會議", "视频会议"),
        ("人工智慧", "人工智能"),
        ("機器學習", "机器学习"),
        ("作業系統", "操作系统"),
        ("資料庫", "数据库"),
        ("伺服器", "服务器"),
        ("記憶體", "内存"),
        ("硬碟", "硬盘"),
        ("隨身碟", "U盘"),
        ("資料夾", "文件夹"),
        ("軟體", "软件"),
        ("硬體", "硬件"),
        ("網際網路", "互联网"),
        ("網路", "网络"),
        ("影片", "视频"),
        ("音訊", "音频"),
        ("資訊", "信息"),
        ("滑鼠", "鼠标"),
        ("螢幕", "屏幕"),
        ("預設", "默认"),
        ("專案", "项目"),
        ("程式碼", "代码"),
        ("程式", "程序"),
        ("部落格", "博客"),
        ("雷射", "激光"),
        ("印表機", "打印机"),
        ("列印", "打印"),
        ("計程車", "出租车"),
        ("捷運", "地铁"),
        ("腳踏車", "自行车"),
        ("便當", "盒饭"),
        ("泡麵", "方便面"),
        ("馬鈴薯", "土豆"),
        ("鳳梨", "菠萝"),
        ("品質", "质量"),
        ("支援", "支持"),
        ("回饋", "反馈"),
        ("聯絡", "联系"),
        ("啟用", "激活"),
        ("登入", "登录"),
        ("登出", "注销"),
        ("快取", "缓存"),
        ("頻寬", "带宽"),
        ("畫素", "像素"),
        ("解析度", "分辨率"),
        ("雲端", "云端"),
        ("帳號", "账号"),
        ("簡訊", "短信"),
        ("行動電源", "充电宝"),
        ("筆記型電腦", "笔记本电脑"),
    ];
    let convert_clause = |clause: &str| -> String {
        let mut work = clause.to_string();
        for &(src, dst) in TW2CN_LEXICAL_RULES {
            if work.contains(src) {
                work = work.replace(src, dst);
            }
        }
        convert_tw2s(&work)
    };
    if contains_japanese_kana(text) {
        let mut out = String::with_capacity(text.len());
        let mut seg = String::new();
        let flush_seg = |s: &mut String, dst: &mut String| {
            if s.is_empty() {
                return;
            }
            if contains_japanese_kana(s) {
                dst.push_str(s);
            } else {
                dst.push_str(&convert_clause(s));
            }
            s.clear();
        };
        for ch in text.chars() {
            seg.push(ch);
            if matches!(ch, '。' | '！' | '？' | '\n' | ';' | '；') {
                flush_seg(&mut seg, &mut out);
            }
        }
        flush_seg(&mut seg, &mut out);
        return out;
    }
    convert_clause(text)
}

const TAIWAN_LEXICAL_CUES: &[(&str, i32)] = &[
    ("捷运", 3), ("捷運", 3), ("计程车", 3), ("計程車", 3), ("便当", 2), ("便當", 2),
    ("机车", 2), ("機車", 2), ("滑鼠", 3), ("软体", 3), ("軟體", 3), ("硬体", 3), ("硬體", 3),
    ("影片", 2), ("资料夹", 3), ("資料夾", 3), ("记忆体", 3), ("記憶體", 3), ("伺服器", 3),
    ("专案", 2), ("專案", 2), ("网路", 2), ("網路", 2), ("讯息", 2), ("訊息", 2),
    ("简讯", 2), ("簡訊", 2), ("行动电源", 3), ("行動電源", 3), ("脚踏车", 2), ("腳踏車", 2),
    ("列印", 2), ("视讯", 2), ("視訊", 2), ("预设", 2), ("預設", 2), ("软体工程", 3),
    ("超赞", 2), ("超讚", 2), ("蛮不错", 1), ("滿不錯", 2), ("好喔", 2), ("对呀", 1),
    ("谢谢喔", 2), ("拜托啦", 1), ("没关系啦", 1), ("台北", 2), ("高雄", 2), ("台中", 2),
];

const MAINLAND_LEXICAL_CUES: &[(&str, i32)] = &[
    ("地铁", 3), ("出租车", 3), ("盒饭", 2), ("鼠标", 3), ("软件", 2), ("硬件", 2),
    ("视频", 2), ("文件夹", 2), ("内存", 2), ("服务器", 3), ("数据库", 2), ("网络", 2),
    ("默认", 2), ("打印", 2), ("充电宝", 3), ("短信", 2), ("微信", 2), ("支付宝", 3),
    ("扫码", 2), ("咱们", 3), ("啥意思", 2), ("挺好的", 2), ("有点儿", 3), ("这儿", 3),
    ("那儿", 3), ("北京", 1), ("上海", 1), ("深圳", 1), ("广州", 1),
];

/// Pure-Rust `< 2 ms` spectral & acoustic accent cue estimator on 16kHz PCM.
/// Returns a mild bounded score: `+1` if voiced high-frequency retroflex energy is consistently
/// softened (characteristic of Taiwan Mandarin flat/alveolar sibilants + gentler pitch excursion),
/// `-1` if strong retroflex/rhotic high-band sibilant energy dominates, `0` if inconclusive/too short.
pub fn estimate_acoustic_mandarin_accent_cue(samples_16k: &[f32]) -> i32 {
    // Require at least 2.0 seconds of audio (32,000 samples) before making any acoustic guess
    if samples_16k.len() < 32_000 {
        return 0;
    }
    let frame_len = 512usize;
    let hop = 256usize;
    let mut active_frames = 0usize;
    let mut sibilant_frames = 0usize;
    let mut retroflex_ratio_sum = 0.0f64;

    // Goertzel power probes at 2.8 kHz, 3.6 kHz (alveolar/soft) vs 5.2 kHz, 6.4 kHz (sharp retroflex)
    let goertzel_power = |frame: &[f32], target_hz: f64| -> f64 {
        let k = (0.5 + (frame.len() as f64 * target_hz) / TARGET_SAMPLE_RATE as f64).floor();
        let omega = 2.0 * std::f64::consts::PI * k / frame.len() as f64;
        let coeff = 2.0 * omega.cos();
        let (mut q1, mut q2) = (0.0f64, 0.0f64);
        for &s in frame {
            let q0 = coeff * q1 - q2 + s as f64;
            q2 = q1;
            q1 = q0;
        }
        (q1 * q1 + q2 * q2 - q1 * q2 * coeff).max(0.0)
    };

    let mut pos = 0usize;
    while pos + frame_len <= samples_16k.len() {
        let frame = &samples_16k[pos..pos + frame_len];
        let mut energy = 0.0f64;
        let mut zcr = 0usize;
        for i in 0..frame.len() {
            let v = frame[i] as f64;
            energy += v * v;
            if i > 0 && ((frame[i] >= 0.0) != (frame[i - 1] >= 0.0)) {
                zcr += 1;
            }
        }
        let rms = (energy / frame.len() as f64).sqrt();
        if rms > 0.015 {
            active_frames += 1;
            let zcr_rate = zcr as f64 / frame.len() as f64;
            // Fricative / sibilant frames have high zero-crossing rate
            if zcr_rate > 0.16 && zcr_rate < 0.55 {
                let low_sib = goertzel_power(frame, 2800.0) + goertzel_power(frame, 3600.0);
                let hi_sib = goertzel_power(frame, 5200.0) + goertzel_power(frame, 6400.0);
                let denom = low_sib + hi_sib + 1e-9;
                retroflex_ratio_sum += hi_sib / denom;
                sibilant_frames += 1;
            }
        }
        pos += hop;
    }

    if active_frames < 40 || sibilant_frames < 8 {
        return 0;
    }
    let avg_hi_ratio = retroflex_ratio_sum / sibilant_frames as f64;
    if avg_hi_ratio < 0.24 {
        1 // Mild Taiwan Mandarin softening cue
    } else if avg_hi_ratio > 0.48 {
        -1 // Mild Northern/Mainland strong retroflex cue
    } else {
        0
    }
}

fn contains_cjk_han(s: &str) -> bool {
    s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

fn contains_japanese_kana(s: &str) -> bool {
    s.chars()
        .any(|c| ('\u{3040}'..='\u{30FF}').contains(&c))
}

/// Clean up inter-CJK spacing, preserve English word spacing, and keep mixed CN/EN/JA readable.
pub fn format_trilingual_transcript(raw: &str) -> String {
    let mut chars: Vec<char> = raw.trim().chars().collect();
    // Collapse multiple whitespace runs to single ASCII space
    let mut compact = Vec::with_capacity(chars.len());
    let mut prev_ws = false;
    for ch in chars.drain(..) {
        if ch.is_whitespace() {
            if !prev_ws {
                compact.push(' ');
                prev_ws = true;
            }
        } else {
            compact.push(ch);
            prev_ws = false;
        }
    }
    let is_cjk = |c: char| {
        ('\u{4E00}'..='\u{9FFF}').contains(&c)
            || ('\u{3040}'..='\u{30FF}').contains(&c)
            || ('\u{3000}'..='\u{303F}').contains(&c)
            || ('\u{FF01}'..='\u{FF60}').contains(&c)
    };
    let mut out = String::with_capacity(compact.len() * 2);
    for i in 0..compact.len() {
        let c = compact[i];
        if c == ' ' {
            let prev = if i > 0 { Some(compact[i - 1]) } else { None };
            let next = compact.get(i + 1).copied();
            if let (Some(p), Some(n)) = (prev, next) {
                // Drop spurious spaces between CJK/Kana characters or before CJK punctuation
                if is_cjk(p) && is_cjk(n) {
                    continue;
                }
            }
        }
        out.push(c);
    }
    out.trim().to_string()
}

/// Unified Three-Layer Mainland/Taiwan Adaptive Router + Trilingual Post-Processor.
/// Called identically by Desktop (Windows/macOS) AND Android JNI (`xingyu_voice_finalize_transcript_json`).
pub fn finalize_voice_transcript(
    raw_asr_text: &str,
    api_lang_hint: &str,
    samples_16k: &[f32],
    track: VoiceTrack,
    active_lang_hint: &str,
    ime_is_traditional: bool,
    mandarin_variant_setting: &str,
) -> (String, String, String, String) {
    let (cleaned_raw, parsed_lang) = parse_asr_tags_and_clean_raw(raw_asr_text, api_lang_hint);
    // B12: Preserve `\n` clause boundaries during routing & conversion, then run spacing cleanup at the end!
    if cleaned_raw.trim().is_empty() {
        return (String::new(), parsed_lang, "auto".to_string(), String::new());
    }

    let low_lang = parsed_lang.to_ascii_lowercase();
    let dialect_label = match low_lang.as_str() {
        "minnan" | "fujian" => "闽南语/台语",
        "cantonese" | "yue" => "粤语",
        "sichuan" => "四川话",
        "wu" | "zhejiang" => "吴语",
        "dongbei" => "东北话",
        "henan" => "河南话",
        "shandong" => "山东话",
        "shaanxi" => "陕西话",
        "hunan" => "湖南话",
        "hubei" => "湖北话",
        "tianjin" => "天津话",
        _ => "",
    }
    .to_string();

    // Non-Chinese pure English or pure Japanese (contains kana & no Chinese preference override)
    let has_han = contains_cjk_han(&cleaned_raw);
    let has_kana = contains_japanese_kana(&cleaned_raw);
    let has_han_only_clause = cleaned_raw
        .split(|c: char| matches!(c, '。' | '！' | '？' | '\n' | ';' | '；'))
        .any(|seg| contains_cjk_han(seg) && !contains_japanese_kana(seg));
    if track == VoiceTrack::Base {
        if active_lang_hint.eq_ignore_ascii_case("en") && !has_han {
            return (format_trilingual_transcript(&cleaned_raw), "en".to_string(), "en".to_string(), dialect_label);
        }
        if active_lang_hint.eq_ignore_ascii_case("ja") || (has_kana && !ime_is_traditional) {
            return (format_trilingual_transcript(&cleaned_raw), "ja".to_string(), "ja".to_string(), dialect_label);
        }
    } else if !has_han {
        let dl = if has_kana || low_lang.starts_with("ja") {
            "ja"
        } else {
            "en"
        };
        return (format_trilingual_transcript(&cleaned_raw), dl.to_string(), dl.to_string(), dialect_label);
    } else if has_kana
        && !has_han_only_clause
        && (low_lang.starts_with("ja")
            || (low_lang.is_empty() && active_lang_hint.eq_ignore_ascii_case("ja"))
            || low_lang.is_empty())
    {
        // Pure Japanese utterance (every Han-containing clause also contains Japanese kana) — DO NOT run Chinese s2tw!
        return (format_trilingual_transcript(&cleaned_raw), "ja".to_string(), "ja".to_string(), dialect_label);
    }

    // Layer 1: Explicit user lock or HUD manual override
    let manual_override = accent_memory_lock()
        .lock()
        .ok()
        .and_then(|g| g.manual_override.clone());
    let eff_setting = manual_override
        .as_deref()
        .unwrap_or(mandarin_variant_setting.trim());

    let explicit_cn = matches!(eff_setting, "zh_cn" | "cn" | "hans");
    let use_tw = match eff_setting {
        "zh_tw" | "tw" | "hant" => true,
        "zh_cn" | "cn" | "hans" => false,
        _ => {
            // Auto mode: IME Taiwan Traditional state takes immediate priority for Track A base dictation
            if track == VoiceTrack::Base {
                ime_is_traditional
            } else {
                // Layer 2: Dialect tag + lexical cue scoring
                let mut tw_score = 0i32;
                let mut cn_score = 0i32;
                if matches!(low_lang.as_str(), "minnan" | "taiwanese" | "zh-tw") {
                    tw_score += 4;
                }
                for &(cue, w) in TAIWAN_LEXICAL_CUES {
                    if cleaned_raw.contains(cue) {
                        tw_score += w;
                    }
                }
                for &(cue, w) in MAINLAND_LEXICAL_CUES {
                    if cleaned_raw.contains(cue) {
                        cn_score += w;
                    }
                }
                // Layer 3: Pure-Rust acoustic accent cue + multi-utterance hysteresis
                let acoustic_cue = estimate_acoustic_mandarin_accent_cue(samples_16k);
                let delta = if tw_score >= cn_score + 2 {
                    2
                } else if cn_score >= tw_score + 2 {
                    -2
                } else {
                    acoustic_cue
                };
                let smoothed_tw = if let Ok(mut mem) = accent_memory_lock().lock() {
                    mem.score = (mem.score + delta).clamp(-4, 4);
                    if tw_score >= cn_score + 2 {
                        true
                    } else if cn_score >= tw_score + 2 {
                        false
                    } else if mem.score >= 2 {
                        true
                    } else if mem.score <= -2 {
                        false
                    } else {
                        ime_is_traditional
                    }
                } else {
                    ime_is_traditional
                };
                smoothed_tw
            }
        }
    };

    let routed_text = if use_tw {
        convert_to_taiwan_mandarin(&cleaned_raw)
    } else if explicit_cn {
        // B11: Explicitly locked Mainland Simplified converts any Traditional Chinese clauses to Simplified!
        convert_to_mainland_mandarin(&cleaned_raw)
    } else {
        cleaned_raw
    };
    let final_text = format_trilingual_transcript(&routed_text);
    let final_lang = if !parsed_lang.is_empty() {
        parsed_lang
    } else if use_tw {
        "zh-TW".to_string()
    } else {
        "zh-CN".to_string()
    };
    let final_variant = if use_tw { "zh_tw" } else { "zh_cn" }.to_string();
    (final_text, final_lang, final_variant, dialect_label)
}

// ============================================================================
// Desktop Microphone Capture (`cpal`) + Live 12-Bar HUD State
// ============================================================================

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn next_voice_capture_id() -> u64 {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    SEQ.fetch_add(1, Ordering::Relaxed)
}

struct ActiveCaptureMeta {
    owner_id: u64,
    caller_tag: String,
    capture_epoch: Option<u64>,
    capture_id: u64,
    track: VoiceTrack,
    active_lang_hint: String,
    ime_is_traditional: bool,
    settings_snapshot: VoiceSettings,
    ai_settings_snapshot: AiSettings,
    started_at: Instant,
    samples_16k: Arc<Mutex<Vec<f32>>>,
    level_u16: Arc<AtomicU16>,
    bars: Arc<Mutex<[u8; 12]>>,
    stop_flag: Arc<AtomicBool>,
    limit_reached: Arc<AtomicBool>,
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Drop for ActiveCaptureMeta {
    fn drop(&mut self) {
        // A08: Guarantee mic worker is stopped & joined whenever ActiveCaptureMeta is replaced or dropped!
        self.stop_flag.store(true, Ordering::Relaxed);
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

struct VoiceHudRuntime {
    snapshot: VoiceHudSnapshot,
    capture: Option<ActiveCaptureMeta>,
    /// R204 + R408: Last persisted mandarin_variant + monotonic generation so clearing HUD override ("")
    /// restores the true effective badge and mid-init settings changes are merged into newly installed captures!
    persisted_mandarin_variant: String,
    variant_settings_gen: u64,
    /// A09 + N12: Per-(owner_id, caller_tag) monotonic epoch watermark rejecting late/stale starts BEFORE opening mic!
    max_owner_epoch: HashMap<(u64, String), u64>,
}

fn voice_hud_runtime() -> &'static Mutex<VoiceHudRuntime> {
    static HUD: OnceLock<Mutex<VoiceHudRuntime>> = OnceLock::new();
    HUD.get_or_init(|| {
        Mutex::new(VoiceHudRuntime {
            snapshot: VoiceHudSnapshot::default(),
            capture: None,
            persisted_mandarin_variant: "auto".to_string(),
            variant_settings_gen: 0,
            max_owner_epoch: HashMap::new(),
        })
    })
}

/// N12: Atomically advance a caller's minimum capture epoch AND cancel ONLY an active capture belonging to
/// `(owner_id, caller_tag)` whose `capture_epoch` is strictly `< epoch` (NEVER touching a newer remounted tab!).
pub fn advance_voice_owner_epoch_and_cancel_below(
    owner_id: u64,
    caller_tag: &str,
    epoch: u64,
) -> bool {
    let Ok(_op_guard) = capture_op_lock().lock() else {
        return false;
    };
    let cap = {
        let Ok(mut rt) = voice_hud_runtime().lock() else {
            return false;
        };
        let entry = rt
            .max_owner_epoch
            .entry((owner_id, caller_tag.to_string()))
            .or_insert(0);
        if epoch > *entry {
            *entry = epoch;
        }
        let should_cancel = rt.capture.as_ref().is_some_and(|c| {
            c.owner_id == owner_id
                && c.caller_tag == caller_tag
                && c.capture_epoch.is_some_and(|ce| ce < epoch)
        });
        if should_cancel {
            rt.snapshot = VoiceHudSnapshot::default();
            rt.capture.take()
        } else {
            None
        }
    };
    if let Some(c) = cap {
        drop(c);
        true
    } else {
        false
    }
}

/// Advance a caller's minimum capture epoch (e.g., on unmount or deactivate) so any earlier queued
/// start request for that caller is atomically rejected BEFORE opening the microphone!
pub fn advance_voice_owner_epoch(owner_id: u64, caller_tag: &str, epoch: u64) {
    let _ = advance_voice_owner_epoch_and_cancel_below(owner_id, caller_tag, epoch);
}

/// A08: Serializes capture start / cancel / stop across threads so concurrent starts can never orphan a mic stream!
fn capture_op_lock() -> &'static Mutex<()> {
    static OP: OnceLock<Mutex<()>> = OnceLock::new();
    OP.get_or_init(|| Mutex::new(()))
}

pub fn poll_voice_hud_snapshot() -> VoiceHudSnapshot {
    let Ok(mut rt) = voice_hud_runtime().lock() else {
        return VoiceHudSnapshot::default();
    };
    let live_fields = rt.capture.as_ref().map(|cap| {
        let level = cap.level_u16.load(Ordering::Relaxed);
        let bars = cap.bars.lock().map(|b| *b).unwrap_or([0; 12]);
        let limit_hit = cap.limit_reached.load(Ordering::Relaxed);
        let dur = if limit_hit {
            (MAX_AUDIO_DURATION_SECS as u64) * 1000
        } else {
            cap.started_at
                .elapsed()
                .as_millis()
                .min((MAX_AUDIO_DURATION_SECS as u128) * 1000) as u64
        };
        (level, bars, dur, limit_hit)
    });
    if let Some((level, bars, dur, limit_hit)) = live_fields {
        rt.snapshot.level = if limit_hit { 0 } else { level };
        rt.snapshot.bars = if limit_hit { [0; 12] } else { bars };
        rt.snapshot.duration_ms = dur;
        if limit_hit && rt.snapshot.state == "listening" {
            rt.snapshot.state = "limit_reached".to_string();
            rt.snapshot.preview_text = "已达 60 秒上限，点击停止或再按快捷键上屏".to_string();
        }
        rt.snapshot.updated_at_ms = chrono::Utc::now().timestamp_millis();
    }
    if let Some(ov) = accent_memory_lock()
        .lock()
        .ok()
        .and_then(|g| g.manual_override.clone())
    {
        if rt.snapshot.state != "idle" {
            rt.snapshot.variant_badge = match ov.as_str() {
                "zh_tw" => "臺".to_string(),
                "zh_cn" => "简".to_string(),
                _ => "自动".to_string(),
            };
        }
    }
    rt.snapshot.clone()
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn lang_badge_for(track: VoiceTrack, active_lang_hint: &str, ime_is_traditional: bool) -> String {
    match track {
        VoiceTrack::Ai => "AI混输".to_string(),
        VoiceTrack::Base => match active_lang_hint.to_ascii_lowercase().as_str() {
            "en" => "基础·EN".to_string(),
            "ja" => "基础·日".to_string(),
            _ if ime_is_traditional => "基础·臺".to_string(),
            _ => "基础·中".to_string(),
        },
    }
}

fn variant_badge_for(setting: &str) -> String {
    let ov = accent_memory_lock()
        .lock()
        .ok()
        .and_then(|g| g.manual_override.clone());
    let eff = ov.as_deref().unwrap_or(setting.trim());
    match eff {
        "zh_tw" | "tw" | "hant" => "臺".to_string(),
        "zh_cn" | "cn" | "hans" => "简".to_string(),
        _ => "自动".to_string(),
    }
}

pub struct VoiceCaptureStartOpts<'a> {
    pub owner_id: u64,
    pub caller_tag: &'a str,
    pub owner_epoch: Option<u64>,
    pub allow_preempt_other_owner: bool,
    pub closed_flag: Option<Arc<AtomicBool>>,
    pub ai_settings: &'a AiSettings,
    /// R502: Generation captured atomically when `settings` was cloned (before waiting on capture_op_lock / old worker join)!
    pub variant_settings_gen: Option<u64>,
}

pub fn start_voice_capture(
    settings: &VoiceSettings,
    track: VoiceTrack,
    active_lang_hint: &str,
    ime_is_traditional: bool,
) -> Result<VoiceHudSnapshot, String> {
    let default_ai = AiSettings::default();
    start_voice_capture_checked(
        VoiceCaptureStartOpts {
            owner_id: 0,
            caller_tag: "",
            owner_epoch: None,
            allow_preempt_other_owner: true,
            closed_flag: None,
            ai_settings: &default_ai,
            variant_settings_gen: None,
        },
        settings,
        track,
        active_lang_hint,
        ime_is_traditional,
    )
}

pub fn start_voice_capture_for_owner(
    owner_id: u64,
    settings: &VoiceSettings,
    track: VoiceTrack,
    active_lang_hint: &str,
    ime_is_traditional: bool,
) -> Result<VoiceHudSnapshot, String> {
    let default_ai = AiSettings::default();
    start_voice_capture_checked(
        VoiceCaptureStartOpts {
            owner_id,
            caller_tag: "",
            owner_epoch: None,
            allow_preempt_other_owner: true,
            closed_flag: None,
            ai_settings: &default_ai,
            variant_settings_gen: None,
        },
        settings,
        track,
        active_lang_hint,
        ime_is_traditional,
    )
}

/// A09 + A12 + N12 + R302: Atomically validates handle liveness, monotonic owner epoch, and cross-owner
/// preemption policy BEFORE opening the microphone stream (and re-checks inside the mic thread & before commit)!
pub fn start_voice_capture_checked(
    opts: VoiceCaptureStartOpts<'_>,
    settings: &VoiceSettings,
    track: VoiceTrack,
    active_lang_hint: &str,
    ime_is_traditional: bool,
) -> Result<VoiceHudSnapshot, String> {
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (opts, settings, track, active_lang_hint, ime_is_traditional);
        return Err("移动端请使用平台原生麦克风录音后调用转写接口".to_string());
    }

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        let _op_guard = capture_op_lock()
            .lock()
            .map_err(|_| "语音录音操作锁异常".to_string())?;
        if opts
            .closed_flag
            .as_ref()
            .is_some_and(|f| f.load(Ordering::SeqCst))
        {
            return Err("引擎句柄已关闭".to_string());
        }
        // A09 + N12: Check monotonic owner_epoch & preemption policy BEFORE opening mic or replacing capture!
        let epoch_key = (opts.owner_id, opts.caller_tag.to_string());
        let prev_cap = {
            let mut rt = voice_hud_runtime()
                .lock()
                .map_err(|_| "语音状态锁异常".to_string())?;
            if let Some(ep) = opts.owner_epoch {
                let prev_ep = rt.max_owner_epoch.get(&epoch_key).copied().unwrap_or(0);
                if ep <= prev_ep {
                    return Err("过期的语音启动请求已忽略".to_string());
                }
            }
            if !opts.allow_preempt_other_owner && rt.capture.is_some() {
                return Err("当前已有正在进行的语音听写会话，已拒绝抢占".to_string());
            }
            if let Some(ep) = opts.owner_epoch {
                rt.max_owner_epoch.insert(epoch_key.clone(), ep);
            }
            rt.snapshot = VoiceHudSnapshot::default();
            rt.capture.take()
        };
        drop(prev_cap);

        // R408 + R502: Use generation captured when caller cloned `settings` (covering waits on capture_op_lock & old capture drop)!
        let start_variant_gen = opts
            .variant_settings_gen
            .unwrap_or_else(voice_variant_settings_gen);
        let samples_16k = Arc::new(Mutex::new(Vec::<f32>::with_capacity(16_000 * 10)));
        let level_u16 = Arc::new(AtomicU16::new(0));
        let bars = Arc::new(Mutex::new([0u8; 12]));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let limit_reached = Arc::new(AtomicBool::new(false));

        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let buf_c = samples_16k.clone();
        let lvl_c = level_u16.clone();
        let bars_c = bars.clone();
        let stop_c = stop_flag.clone();
        let limit_c = limit_reached.clone();
        let closed_c = opts.closed_flag.clone();

        let worker = std::thread::Builder::new()
            .name("xingyu-voice-mic".to_string())
            .spawn(move || {
                use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
                if closed_c.as_ref().is_some_and(|f| f.load(Ordering::SeqCst)) {
                    let _ = ready_tx.send(Err("引擎句柄已关闭".to_string()));
                    return;
                }
                let host = cpal::default_host();
                let Some(device) = host.default_input_device() else {
                    let _ = ready_tx.send(Err("未检测到可用麦克风设备，请检查系统音频输入设置".to_string()));
                    return;
                };
                let cfg = match device.default_input_config() {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("获取默认麦克风配置失败: {e}")));
                        return;
                    }
                };
                let src_rate = cfg.sample_rate().0.max(8000);
                let channels = cfg.channels().max(1) as usize;
                let max_samples = TARGET_SAMPLE_RATE as usize * MAX_AUDIO_DURATION_SECS;
                let stop_in_cb = stop_c.clone();
                let limit_in_cb = limit_c.clone();

                let push_chunk = move |mono: &[f32]| {
                    if mono.is_empty() || stop_in_cb.load(Ordering::Relaxed) {
                        return;
                    }
                    let mut sq = 0.0f32;
                    for &s in mono {
                        sq += s * s;
                    }
                    let rms = (sq / mono.len() as f32).sqrt();
                    let norm = ((rms * 6.5).min(1.0) * 1000.0) as u16;
                    lvl_c.store(norm, Ordering::Relaxed);
                    if let Ok(mut b) = bars_c.lock() {
                        for i in 0..11 {
                            b[i] = b[i + 1];
                        }
                        b[11] = ((norm / 10).min(100)) as u8;
                    }
                    let resampled = resample_linear_to_16k(mono, src_rate);
                    if let Ok(mut v) = buf_c.lock() {
                        if v.len() < max_samples {
                            let remain = max_samples - v.len();
                            let take = remain.min(resampled.len());
                            v.extend_from_slice(&resampled[..take]);
                        }
                        // B09: Auto-stop mic stream immediately on reaching 60s hard cap!
                        if v.len() >= max_samples {
                            limit_in_cb.store(true, Ordering::Relaxed);
                            stop_in_cb.store(true, Ordering::Relaxed);
                        }
                    }
                };

                let err_fn = |err| {
                    tracing::warn!("xingyu voice mic stream error: {err}");
                };
                let stream_res = match cfg.sample_format() {
                    cpal::SampleFormat::F32 => {
                        let mut mono = Vec::<f32>::new();
                        device.build_input_stream(
                            &cfg.into(),
                            move |data: &[f32], _| {
                                mono.clear();
                                for frame in data.chunks(channels) {
                                    let sum: f32 = frame.iter().copied().sum();
                                    mono.push(sum / frame.len() as f32);
                                }
                                push_chunk(&mono);
                            },
                            err_fn,
                            None,
                        )
                    }
                    cpal::SampleFormat::I16 => {
                        let mut mono = Vec::<f32>::new();
                        device.build_input_stream(
                            &cfg.into(),
                            move |data: &[i16], _| {
                                mono.clear();
                                for frame in data.chunks(channels) {
                                    let sum: f32 =
                                        frame.iter().map(|&s| s as f32 / 32768.0).sum();
                                    mono.push(sum / frame.len() as f32);
                                }
                                push_chunk(&mono);
                            },
                            err_fn,
                            None,
                        )
                    }
                    cpal::SampleFormat::U16 => {
                        let mut mono = Vec::<f32>::new();
                        device.build_input_stream(
                            &cfg.into(),
                            move |data: &[u16], _| {
                                mono.clear();
                                for frame in data.chunks(channels) {
                                    let sum: f32 = frame
                                        .iter()
                                        .map(|&s| (s as f32 - 32768.0) / 32768.0)
                                        .sum();
                                    mono.push(sum / frame.len() as f32);
                                }
                                push_chunk(&mono);
                            },
                            err_fn,
                            None,
                        )
                    }
                    other => Err(cpal::BuildStreamError::BackendSpecific {
                        err: cpal::BackendSpecificError {
                            description: format!("不支持的麦克风采样格式: {other:?}"),
                        },
                    }),
                };
                let stream = match stream_res {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("打开麦克风音频流失败: {e}")));
                        return;
                    }
                };
                // A12: Re-verify handle was NOT closed right before starting audio capture!
                if closed_c.as_ref().is_some_and(|f| f.load(Ordering::SeqCst)) {
                    drop(stream);
                    let _ = ready_tx.send(Err("引擎句柄已关闭".to_string()));
                    return;
                }
                if let Err(e) = stream.play() {
                    let _ = ready_tx.send(Err(format!("启动麦克风录音失败: {e}")));
                    return;
                }
                let _ = ready_tx.send(Ok(()));
                while !stop_c.load(Ordering::Relaxed)
                    && !closed_c.as_ref().is_some_and(|f| f.load(Ordering::SeqCst))
                {
                    std::thread::sleep(Duration::from_millis(20));
                }
                drop(stream);
            })
            .map_err(|e| format!("创建麦克风录音线程失败: {e}"))?;

        match ready_rx.recv_timeout(Duration::from_secs(4)) {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                stop_flag.store(true, Ordering::Relaxed);
                let _ = worker.join();
                return Err(e);
            }
            Err(_) => {
                // N20: Do NOT block caller indefinitely joining a hung audio-device init thread!
                stop_flag.store(true, Ordering::Relaxed);
                drop(worker);
                return Err("麦克风初始化超时，请检查系统麦克风权限".to_string());
            }
        }

        // A12 + N12: Re-verify handle is still open and epoch was not superseded during mic init!
        let still_valid = !opts
            .closed_flag
            .as_ref()
            .is_some_and(|f| f.load(Ordering::SeqCst))
            && voice_hud_runtime()
                .lock()
                .map(|rt| {
                    opts.owner_epoch.map_or(true, |ep| {
                        rt.max_owner_epoch.get(&epoch_key).copied().unwrap_or(0) == ep
                    })
                })
                .unwrap_or(false);
        if !still_valid {
            stop_flag.store(true, Ordering::Relaxed);
            let _ = worker.join();
            return Err("语音录音会话已被取消或句柄已关闭".to_string());
        }

        let capture_id = next_voice_capture_id();
        let is_remote = track == VoiceTrack::Ai && settings.ai_model_id == "ai_custom_api";
        let mut snap = VoiceHudSnapshot {
            state: "listening".to_string(),
            track: track.as_str().to_string(),
            capture_id,
            is_remote,
            lang_badge: lang_badge_for(track, active_lang_hint, ime_is_traditional),
            variant_badge: variant_badge_for(&settings.mandarin_variant),
            level: 0,
            bars: [0; 12],
            duration_ms: 0,
            preview_text: "正在聆听…".to_string(),
            error: String::new(),
            updated_at_ms: chrono::Utc::now().timestamp_millis(),
        };
        let mut cap_settings = settings.clone();
        let replaced = if let Ok(mut rt) = voice_hud_runtime().lock() {
            // R408: If persisted mandarin_variant changed while cpal mic was initializing, merge latest persisted variant
            // into both the installed capture snapshot and HUD badge instead of clobbering with stale pre-init settings!
            if rt.variant_settings_gen != start_variant_gen {
                cap_settings.mandarin_variant = rt.persisted_mandarin_variant.clone();
                snap.variant_badge = variant_badge_for(&cap_settings.mandarin_variant);
            } else {
                rt.persisted_mandarin_variant = cap_settings.mandarin_variant.clone();
            }
            rt.snapshot = snap.clone();
            rt.capture.replace(ActiveCaptureMeta {
                owner_id: opts.owner_id,
                caller_tag: opts.caller_tag.to_string(),
                capture_epoch: opts.owner_epoch,
                capture_id,
                track,
                active_lang_hint: active_lang_hint.to_string(),
                ime_is_traditional,
                settings_snapshot: cap_settings,
                ai_settings_snapshot: opts.ai_settings.clone(),
                started_at: Instant::now(),
                samples_16k,
                level_u16,
                bars,
                stop_flag,
                limit_reached,
                worker: Some(worker),
            })
        } else {
            None
        };
        drop(replaced);
        Ok(snap)
    }
}

pub fn cancel_voice_capture() -> bool {
    cancel_voice_capture_for_owner_and_id(None, None)
}

pub fn cancel_voice_capture_for_owner(expected_owner: Option<u64>) -> bool {
    cancel_voice_capture_for_owner_and_id(expected_owner, None)
}

/// A09 + A12 + N12: Cancel active capture ONLY if both owner_id (when specified) and capture_id (when specified) match!
pub fn cancel_voice_capture_for_owner_and_id(
    expected_owner: Option<u64>,
    expected_capture_id: Option<u64>,
) -> bool {
    let Ok(_op_guard) = capture_op_lock().lock() else {
        return false;
    };
    let cap = {
        let Ok(mut rt) = voice_hud_runtime().lock() else {
            return false;
        };
        if let Some(exp_o) = expected_owner {
            if rt.capture.as_ref().is_some_and(|c| c.owner_id != exp_o) {
                return false;
            }
        }
        if let Some(exp_cid) = expected_capture_id {
            if exp_cid > 0 && rt.capture.as_ref().is_some_and(|c| c.capture_id != exp_cid) {
                return false;
            }
        }
        rt.snapshot = VoiceHudSnapshot::default();
        rt.capture.take()
    };
    if let Some(c) = cap {
        drop(c);
        true
    } else {
        false
    }
}

pub fn stop_and_transcribe_voice(
    data_dir: &Path,
    settings: &VoiceSettings,
    ai_settings: &AiSettings,
    hotwords: &[String],
) -> VoiceTranscribeResult {
    stop_and_transcribe_voice_for_owner_and_id(0, None, data_dir, Some(settings), ai_settings, hotwords)
}

pub fn stop_and_transcribe_voice_for_owner(
    owner_id: u64,
    data_dir: &Path,
    settings_override: Option<&VoiceSettings>,
    ai_settings: &AiSettings,
    hotwords: &[String],
) -> VoiceTranscribeResult {
    stop_and_transcribe_voice_for_owner_and_id(owner_id, None, data_dir, settings_override, ai_settings, hotwords)
}

/// A09 + A12: Stop and transcribe ONLY when owner_id and optional capture_id match the live capture!
pub fn stop_and_transcribe_voice_for_owner_and_id(
    owner_id: u64,
    expected_capture_id: Option<u64>,
    data_dir: &Path,
    settings_override: Option<&VoiceSettings>,
    ai_settings: &AiSettings,
    hotwords: &[String],
) -> VoiceTranscribeResult {
    let make_err = |msg: &str| VoiceTranscribeResult {
        ok: false,
        text: String::new(),
        raw_text: String::new(),
        track: "base".to_string(),
        model_id: String::new(),
        detected_lang: String::new(),
        detected_variant: String::new(),
        dialect_label: String::new(),
        latency_ms: 0,
        error: msg.to_string(),
    };
    let cap = {
        let Ok(_op_guard) = capture_op_lock().lock() else {
            return make_err("语音录音操作锁异常");
        };
        let Ok(mut rt) = voice_hud_runtime().lock() else {
            return make_err("语音状态锁异常");
        };
        // A12 + A09: Reject cross-owner or stale capture_id stop attempts!
        if owner_id != 0 {
            if let Some(ref c) = rt.capture {
                if c.owner_id != owner_id {
                    return make_err("当前语音录制归属其他会话，已拒绝跨句柄停止");
                }
            }
        }
        if let Some(exp_cid) = expected_capture_id {
            if exp_cid > 0 {
                match rt.capture {
                    Some(ref c) if c.capture_id == exp_cid => {}
                    _ => return make_err("该录音会话已被新会话替代或取消"),
                }
            }
        }
        let taken = rt.capture.take();
        if let Some(ref c) = taken {
            let is_rem = c.track == VoiceTrack::Ai && c.settings_snapshot.ai_model_id == "ai_custom_api";
            rt.snapshot.state = "processing".to_string();
            rt.snapshot.is_remote = is_rem;
            rt.snapshot.preview_text = if is_rem {
                "正在上传至自定义语音 API 转写…".to_string()
            } else {
                "正在离线识别转写…".to_string()
            };
            rt.snapshot.updated_at_ms = chrono::Utc::now().timestamp_millis();
        }
        taken
    };
    #[allow(unused_mut)]
    let Some(mut cap) = cap else {
        return make_err("当前未在录音");
    };
    cap.stop_flag.store(true, Ordering::Relaxed);
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    if let Some(w) = cap.worker.take() {
        let _ = w.join();
    }
    let samples = cap
        .samples_16k
        .lock()
        .map(|v| v.clone())
        .unwrap_or_default();
    let eff_settings = settings_override.unwrap_or(&cap.settings_snapshot);
    // R302: Always use the AI settings snapshot bound at capture start (never live post-edit config)!
    let eff_ai = if settings_override.is_some() {
        ai_settings
    } else {
        &cap.ai_settings_snapshot
    };
    let res = transcribe_pcm_f32_16k_inner(
        data_dir,
        eff_settings,
        eff_ai,
        &samples,
        cap.track,
        &cap.active_lang_hint,
        cap.ime_is_traditional,
        hotwords,
        false,
    );
    // B09: Only publish completion snapshot if this capture is still the active snapshot owner!
    if let Ok(mut rt) = voice_hud_runtime().lock() {
        if rt.snapshot.capture_id == cap.capture_id {
            rt.snapshot.state = if res.ok { "done" } else { "error" }.to_string();
            rt.snapshot.preview_text = res.text.clone();
            rt.snapshot.error = res.error.clone();
            rt.snapshot.variant_badge = variant_badge_for(&eff_settings.mandarin_variant);
            rt.snapshot.updated_at_ms = chrono::Utc::now().timestamp_millis();
        }
    }
    res
}

/// Core synchronous transcription entry point shared by Desktop (`stop_and_transcribe_voice`),
/// Android JNI (`xingyu_voice_transcribe_pcm16_json`), LAN Relay server, and automated E2E tests!
#[allow(clippy::too_many_arguments)]
pub fn transcribe_pcm_f32_16k(
    data_dir: &Path,
    settings: &VoiceSettings,
    ai_settings: &AiSettings,
    samples_16k: &[f32],
    track: VoiceTrack,
    active_lang_hint: &str,
    ime_is_traditional: bool,
    hotwords: &[String],
) -> VoiceTranscribeResult {
    transcribe_pcm_f32_16k_inner(
        data_dir,
        settings,
        ai_settings,
        samples_16k,
        track,
        active_lang_hint,
        ime_is_traditional,
        hotwords,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn transcribe_pcm_f32_16k_inner(
    data_dir: &Path,
    settings: &VoiceSettings,
    ai_settings: &AiSettings,
    samples_16k: &[f32],
    track: VoiceTrack,
    active_lang_hint: &str,
    ime_is_traditional: bool,
    hotwords: &[String],
    from_lan_relay: bool,
) -> VoiceTranscribeResult {
    let started = Instant::now();
    let make_err = |mid: &str, msg: String| VoiceTranscribeResult {
        ok: false,
        text: String::new(),
        raw_text: String::new(),
        track: track.as_str().to_string(),
        model_id: mid.to_string(),
        detected_lang: String::new(),
        detected_variant: String::new(),
        dialect_label: String::new(),
        latency_ms: started.elapsed().as_millis() as u64,
        error: msg,
    };

    if samples_16k.len() < 1600 {
        return make_err("", "录音时长过短（不足 0.1 秒），请按住说话后再松开".to_string());
    }
    // Check if audio is pure silence
    let peak = samples_16k
        .iter()
        .fold(0.0f32, |acc, &s| acc.max(s.abs()));
    if peak < 0.002 {
        return make_err("", "未检测到清晰人声，请检查麦克风是否静音".to_string());
    }

    let hotwords_csv: String = hotwords
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && s.chars().count() <= 16)
        .take(30)
        .collect::<Vec<_>>()
        .join(",");

    let (model_id, raw_res): (String, Result<(String, String), String>) = match track {
        VoiceTrack::Base => {
            let target_id = match active_lang_hint.to_ascii_lowercase().as_str() {
                "en" => "base_en",
                "ja" => "base_ja",
                _ => "base_zh",
            };
            let Some(spec) = find_voice_model(target_id) else {
                return make_err(target_id, "内部基础语音模型定义缺失".to_string());
            };
            (
                target_id.to_string(),
                transcribe_with_sherpa(data_dir, spec, samples_16k, ""),
            )
        }
        VoiceTrack::Ai => {
            if settings.ai_model_id == "ai_custom_api" {
                let wav = encode_wav_pcm16(samples_16k, TARGET_SAMPLE_RATE);
                // A13: NEVER send personal phrases/hotwords to external custom ASR APIs!
                (
                    "ai_custom_api".to_string(),
                    post_openai_audio_transcription(
                        &settings.custom_api_url,
                        &settings.custom_api_token,
                        &settings.custom_api_model,
                        &wav,
                        "",
                        "",
                        35,
                    ),
                )
            } else {
                let chosen_id = if find_voice_model(&settings.ai_model_id)
                    .is_some_and(|m| m.track == VoiceTrack::Ai)
                {
                    settings.ai_model_id.as_str()
                } else {
                    "ai_qwen3_1_7b_gguf"
                };
                let Some(spec) = find_voice_model(chosen_id) else {
                    return make_err(chosen_id, "未知的 AI 混合语音模型".to_string());
                };
                let r = match spec.engine {
                    VoiceEngineKind::LlamaServerAsr => {
                        match ensure_llama_asr_server_running(
                            data_dir,
                            spec.id,
                            &settings.gpu_mode,
                        ) {
                            Ok((port, token)) => {
                                let wav = encode_wav_pcm16(samples_16k, TARGET_SAMPLE_RATE);
                                post_openai_audio_transcription(
                                    &format!("http://127.0.0.1:{port}/v1/audio/transcriptions"),
                                    &token,
                                    spec.id,
                                    &wav,
                                    &hotwords_csv,
                                    "",
                                    45,
                                )
                            }
                            Err(e) => Err(e),
                        }
                    }
                    _ => transcribe_with_sherpa(data_dir, spec, samples_16k, &hotwords_csv),
                };
                (spec.id.to_string(), r)
            }
        }
    };

    // B06: Re-arm idle unload watchdog under the settings lock using the LATEST committed timeout
    // (never racing with or overwriting a concurrent save setting `0` = never unload!)
    if model_id != "ai_custom_api" {
        sync_idle_voice_reaper_from_disk_locked(data_dir);
    }

    let (raw_text, api_lang) = match raw_res {
        Ok(pair) => pair,
        Err(e) => return make_err(&model_id, e),
    };

    let (mut final_text, detected_lang, detected_variant, dialect_label) =
        finalize_voice_transcript(
            &raw_text,
            &api_lang,
            samples_16k,
            track,
            active_lang_hint,
            ime_is_traditional,
            &settings.mandarin_variant,
        );

    // A18: Optional opt-in LLM polish runs ONLY on local Track B AI dictation (NEVER on Base track or LAN relay)
    // AND skips texts containing sensitive secrets/PII!
    if !from_lan_relay
        && track == VoiceTrack::Ai
        && settings.llm_polish
        && ai_settings.enabled
        && !final_text.is_empty()
        && final_text.chars().count() >= 6
        && !crate::ai_client::contains_sensitive_secret(&final_text)
    {
        if let Some(polished) =
            try_polish_transcript_with_ai(data_dir, ai_settings, &final_text, &detected_variant)
        {
            final_text = polished;
        }
    }

    // N16: Never return ok=true when cleaned/finalized transcript is empty (e.g. tag-only ASR output)!
    if final_text.trim().is_empty() {
        return make_err(&model_id, "未识别到清晰语音".to_string());
    }

    VoiceTranscribeResult {
        ok: true,
        text: final_text,
        raw_text,
        track: track.as_str().to_string(),
        model_id,
        detected_lang,
        detected_variant,
        dialect_label,
        latency_ms: started.elapsed().as_millis() as u64,
        error: String::new(),
    }
}

fn try_polish_transcript_with_ai(
    data_dir: &Path,
    ai: &AiSettings,
    text: &str,
    variant: &str,
) -> Option<String> {
    if crate::ai_client::contains_sensitive_secret(text) {
        return None;
    }
    // R302: Strictly restrict voice transcript LLM polish to local loopback AI (127.0.0.1 / localhost / ::1)
    // so public cloud LLM APIs NEVER silently receive local offline dictation transcripts!
    if !crate::ai_client::is_loopback_url(&ai.endpoint_url) {
        return None;
    }
    if crate::ai_client::validate_ai_endpoint_transport(&ai.endpoint_url, &ai.api_token).is_err() {
        return None;
    }
    if local_ai::verify_managed_local_ai_request_target(data_dir, &ai.endpoint_url, &ai.api_token)
        .is_err()
    {
        return None;
    }
    let script_rule = if variant == "zh_tw" {
        "保持台灣正體中文與台灣慣用語"
    } else {
        "保持原語種（中文簡體/英文/日文混排原樣保留）"
    };
    let sys = format!(
        "你是语音听写润色助手。仅去除明显口头禅（呃、那个、就是说）与口误重复并修正标点，严禁扩写或改变原意，{script_rule}。只输出润色后的最终文本。"
    );
    let url = ai.endpoint_url.trim().to_string();
    if !url.contains("/chat/completions") {
        return None;
    }
    let timeout_ms = ai.timeout_ms.clamp(1500, 6000);
    let token_clean = crate::ai_client::normalize_api_token(&ai.api_token).to_string();
    let payload = serde_json::json!({
        "model": if ai.model_name.trim().is_empty() { "local" } else { ai.model_name.trim() },
        "temperature": 0.0,
        "max_tokens": 256,
        "messages": [
            {"role": "system", "content": sys},
            {"role": "user", "content": text}
        ]
    });
    let v: serde_json::Value = run_voice_http_blocking(async move {
        // A17: Disable redirects so 307/308 can NEVER forward transcript or Bearer token to another host/HTTP!
        let client = reqwest::Client::builder()
            .timeout(Duration::from_millis(timeout_ms))
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
        let mut req = client.post(&url).json(&payload);
        if !token_clean.is_empty() {
            req = req.header("Authorization", format!("Bearer {token_clean}"));
        }
        let resp = req.send().await.map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }
        resp.json().await.map_err(|e| e.to_string())
    })
    .ok()?;
    let out = v
        .pointer("/choices/0/message/content")
        .and_then(|x| x.as_str())?
        .trim();
    if out.is_empty() || out.len() > text.len().saturating_mul(2) + 32 {
        return None;
    }
    Some(out.to_string())
}

// ============================================================================
// Desktop Optional LAN Voice Relay Server (Android/iOS -> PC/Mac 1.7B Flagship)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
struct VoiceLanRelayPersistedState {
    pid: u32,
    exe_path: String,
    pid_start_id: String,
    port: u16,
    urls: Vec<String>,
}

struct VoiceLanRelayHandle {
    stop_flag: Arc<AtomicBool>,
    port: u16,
    urls: Vec<String>,
    state_path: PathBuf,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn lan_relay_state() -> &'static Mutex<Option<VoiceLanRelayHandle>> {
    static RELAY: OnceLock<Mutex<Option<VoiceLanRelayHandle>>> = OnceLock::new();
    RELAY.get_or_init(|| Mutex::new(None))
}

fn detect_local_lan_ips() -> Vec<String> {
    let mut ips = Vec::new();
    if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("223.5.5.5:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                let s = addr.ip().to_string();
                if !s.starts_with("127.") {
                    ips.push(s);
                }
            }
        }
    }
    ips
}

fn is_lan_relay_health_ok(port: u16, token: &str) -> bool {
    if token.trim().len() < 12 {
        return false;
    }
    let url = format!("http://127.0.0.1:{port}/health");
    let tok = token.trim().to_string();
    run_voice_http_blocking(async move {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_millis(500))
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client
            .get(&url)
            .header("Authorization", format!("Bearer {tok}"))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        Ok(resp.status().is_success())
    })
    .unwrap_or(false)
}

/// A22: Reports in-process relay OR verified cross-process relay owned by XingYuServer!
pub fn active_lan_relay_info_for(data_dir: &Path, settings: &VoiceSettings) -> (bool, u16, Vec<String>) {
    if let Ok(g) = lan_relay_state().lock() {
        if let Some(ref h) = *g {
            if !h.stop_flag.load(Ordering::Relaxed) {
                return (true, h.port, h.urls.clone());
            }
        }
    }
    if let Ok(raw) = fs::read_to_string(voice_lan_relay_state_path(data_dir)) {
        if let Ok(st) = serde_json::from_str::<VoiceLanRelayPersistedState>(&raw) {
            if !st.exe_path.is_empty()
                && !st.pid_start_id.is_empty()
                && local_ai::check_verified_pid_liveness(st.pid, &st.exe_path, &st.pid_start_id)
                && is_lan_relay_health_ok(st.port, &settings.lan_relay_token)
            {
                return (true, st.port, st.urls);
            }
        }
    }
    (false, 0, Vec::new())
}

pub fn stop_voice_lan_relay() -> bool {
    let handle = lan_relay_state().lock().ok().and_then(|mut g| g.take());
    if let Some(mut h) = handle {
        h.stop_flag.store(true, Ordering::Relaxed);
        let _ = fs::remove_file(&h.state_path);
        // A24: Accept loop polls nonblocking every 60ms, so join returns promptly without blocking on slow clients!
        if let Some(t) = h.thread.take() {
            let _ = t.join();
        }
        true
    } else {
        false
    }
}

pub fn start_voice_lan_relay(
    data_dir: &Path,
    settings: &VoiceSettings,
    ai_settings: &AiSettings,
) -> Result<(u16, Vec<String>), String> {
    let token = settings.lan_relay_token.trim().to_string();
    if token.len() < 12 {
        return Err("局域网语音中继令牌长度不能少于 12 位".to_string());
    }
    let port = if settings.lan_relay_port >= 1024 {
        settings.lan_relay_port
    } else {
        VOICE_LAN_RELAY_DEFAULT_PORT
    };
    let _ = stop_voice_lan_relay();

    // A22: If another XingYu process (e.g. XingYuServer) already owns this verified relay on `port`, reuse it cleanly!
    let (other_running, other_port, other_urls) = active_lan_relay_info_for(data_dir, settings);
    if other_running && other_port == port {
        return Ok((other_port, other_urls));
    }

    let listener = std::net::TcpListener::bind(("0.0.0.0", port))
        .map_err(|e| format!("启动局域网语音中继端口 {port} 失败: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("配置局域网语音中继非阻塞监听失败: {e}"))?;
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_c = stop_flag.clone();
    let dd = data_dir.to_path_buf();
    let voice_cfg = settings.clone();
    let ai_cfg = ai_settings.clone();

    let urls: Vec<String> = detect_local_lan_ips()
        .into_iter()
        .map(|ip| format!("http://{ip}:{port}/v1/audio/transcriptions"))
        .collect();
    let urls_ret = urls.clone();
    let active_workers = Arc::new(AtomicUsize::new(0));

    let thread = std::thread::Builder::new()
        .name("xingyu-voice-lan-relay".to_string())
        .spawn(move || {
            while !stop_c.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let prev = active_workers.fetch_add(1, Ordering::SeqCst);
                        if prev >= 2 {
                            active_workers.fetch_sub(1, Ordering::SeqCst);
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                            write_http_json(
                                &mut stream,
                                "503 Service Unavailable",
                                r#"{"error":"relay busy"}"#,
                            );
                            continue;
                        }
                        let w_stop = stop_c.clone();
                        let w_dd = dd.clone();
                        let w_vcfg = voice_cfg.clone();
                        let w_acfg = ai_cfg.clone();
                        let w_tok = token.clone();
                        let w_cnt = active_workers.clone();
                        let spawned = std::thread::Builder::new()
                            .name("xingyu-voice-lan-worker".to_string())
                            .spawn(move || {
                                let _ = stream.set_nonblocking(false);
                                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                                let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
                                handle_lan_voice_http_conn(
                                    &mut stream,
                                    &w_dd,
                                    &w_vcfg,
                                    &w_acfg,
                                    &w_tok,
                                    &w_stop,
                                );
                                w_cnt.fetch_sub(1, Ordering::SeqCst);
                            });
                        if spawned.is_err() {
                            active_workers.fetch_sub(1, Ordering::SeqCst);
                        }
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(60));
                    }
                    Err(_) => {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            }
        })
        .map_err(|e| format!("启动局域网语音中继线程失败: {e}"))?;

    let state_path = voice_lan_relay_state_path(data_dir);
    let pid = std::process::id();
    let exe_path = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let pid_start_id = local_ai::capture_pid_start_id(pid).unwrap_or_default();
    let persisted = VoiceLanRelayPersistedState {
        pid,
        exe_path,
        pid_start_id,
        port,
        urls: urls.clone(),
    };
    if let Ok(bytes) = serde_json::to_vec_pretty(&persisted) {
        let _ = atomic_write_bytes(&state_path, &bytes);
    }

    if let Ok(mut g) = lan_relay_state().lock() {
        *g = Some(VoiceLanRelayHandle {
            stop_flag,
            port,
            urls,
            state_path,
            thread: Some(thread),
        });
    }
    Ok((port, urls_ret))
}

fn write_http_json(stream: &mut std::net::TcpStream, status: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

fn handle_lan_voice_http_conn(
    stream: &mut std::net::TcpStream,
    data_dir: &Path,
    voice_cfg: &VoiceSettings,
    ai_cfg: &AiSettings,
    expected_token: &str,
    stop_flag: &AtomicBool,
) {
    // A24: Hard 15-second total request read deadline + stop_flag interruption!
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut header_buf = Vec::<u8>::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let mut header_end = None;
    while header_buf.len() < 32 * 1024 {
        if stop_flag.load(Ordering::Relaxed) || Instant::now() >= deadline {
            return;
        }
        match stream.read(&mut tmp) {
            Ok(0) => return,
            Ok(n) => {
                header_buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = header_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    header_end = Some(pos + 4);
                    break;
                }
            }
            Err(ref e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(_) => return,
        }
    }
    let Some(hdr_end) = header_end else {
        write_http_json(stream, "400 Bad Request", r#"{"error":"invalid headers"}"#);
        return;
    };
    let hdr_str = String::from_utf8_lossy(&header_buf[..hdr_end]);
    let mut lines = hdr_str.lines();
    let req_line = lines.next().unwrap_or("");
    let mut content_length = 0usize;
    let mut auth_header = String::new();
    let mut content_type = String::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            let vt = v.trim();
            if kl == "content-length" {
                content_length = vt.parse().unwrap_or(0);
            } else if kl == "authorization" {
                auth_header = vt.to_string();
            } else if kl == "content-type" {
                content_type = vt.to_string();
            }
        }
    }

    let provided_tok = auth_header
        .strip_prefix("Bearer ")
        .or_else(|| auth_header.strip_prefix("bearer "))
        .unwrap_or("")
        .trim();
    let tokens_match = {
        let a = provided_tok.as_bytes();
        let b = expected_token.as_bytes();
        if a.len() != b.len() {
            false
        } else {
            let mut diff = 0u8;
            for (&x, &y) in a.iter().zip(b.iter()) {
                diff |= x ^ y;
            }
            diff == 0
        }
    };
    if !tokens_match {
        write_http_json(stream, "401 Unauthorized", r#"{"error":"unauthorized"}"#);
        return;
    }

    if req_line.starts_with("GET /health") {
        write_http_json(
            stream,
            "200 OK",
            &serde_json::json!({"ok": true, "model_id": voice_cfg.ai_model_id}).to_string(),
        );
        return;
    }
    if !req_line.starts_with("POST /v1/audio/transcriptions") {
        write_http_json(stream, "404 Not Found", r#"{"error":"not found"}"#);
        return;
    }
    if content_length == 0 || content_length > MAX_WAV_UPLOAD_BYTES {
        write_http_json(
            stream,
            "413 Payload Too Large",
            r#"{"error":"audio payload out of bounds"}"#,
        );
        return;
    }

    let mut body = Vec::with_capacity(content_length);
    body.extend_from_slice(&header_buf[hdr_end..]);
    while body.len() < content_length {
        if stop_flag.load(Ordering::Relaxed) || Instant::now() >= deadline {
            write_http_json(stream, "408 Request Timeout", r#"{"error":"request timeout"}"#);
            return;
        }
        let want = (content_length - body.len()).min(tmp.len());
        match stream.read(&mut tmp[..want]) {
            Ok(0) => break,
            Ok(n) => body.extend_from_slice(&tmp[..n]),
            Err(ref e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(_) => return,
        }
    }
    // B15: Reject truncated bodies where peer closed before sending full Content-Length!
    if body.len() < content_length {
        write_http_json(
            stream,
            "400 Bad Request",
            r#"{"error":"incomplete request body"}"#,
        );
        return;
    }
    body.truncate(content_length);

    let wav_slice = extract_wav_from_request(&body, &content_type);
    let samples = match decode_wav_pcm16_to_f32_16k(wav_slice) {
        Ok(s) => s,
        Err(e) => {
            write_http_json(
                stream,
                "400 Bad Request",
                &serde_json::json!({"error": e}).to_string(),
            );
            return;
        }
    };

    let mut local_cfg = voice_cfg.clone();
    // A18: LAN relay requests NEVER inherit desktop `llm_polish` or forward audio to external APIs!
    local_cfg.llm_polish = false;
    if local_cfg.ai_model_id == "ai_custom_api" {
        local_cfg.ai_model_id = "ai_qwen3_1_7b_gguf".to_string();
    }
    let res = transcribe_pcm_f32_16k_inner(
        data_dir,
        &local_cfg,
        ai_cfg,
        &samples,
        VoiceTrack::Ai,
        "zh",
        false,
        &[],
        true,
    );
    if res.ok {
        write_http_json(
            stream,
            "200 OK",
            &serde_json::json!({
                "text": res.text,
                "raw_text": res.raw_text,
                "detected_lang": res.detected_lang,
                "detected_variant": res.detected_variant,
                "dialect_label": res.dialect_label,
                "model_id": res.model_id,
                "latency_ms": res.latency_ms,
            })
            .to_string(),
        );
    } else {
        write_http_json(
            stream,
            "500 Internal Server Error",
            &serde_json::json!({"error": res.error}).to_string(),
        );
    }
}

fn extract_wav_from_request<'a>(body: &'a [u8], content_type: &str) -> &'a [u8] {
    if body.len() >= 12 && &body[0..4] == b"RIFF" && &body[8..12] == b"WAVE" {
        return body;
    }
    if let Some(bpos) = content_type.find("boundary=") {
        let boundary = content_type[bpos + 9..]
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches('"');
        if !boundary.is_empty() {
            if let Some(riff_pos) = body.windows(4).position(|w| w == b"RIFF") {
                if riff_pos + 12 <= body.len() && &body[riff_pos + 8..riff_pos + 12] == b"WAVE" {
                    let delim = format!("\r\n--{boundary}");
                    let end = body[riff_pos..]
                        .windows(delim.len())
                        .position(|w| w == delim.as_bytes())
                        .map(|off| riff_pos + off)
                        .unwrap_or(body.len());
                    return &body[riff_pos..end];
                }
            }
        }
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_tracks_and_digests_are_well_formed() {
        let base_count = VOICE_MODEL_CATALOG
            .iter()
            .filter(|m| m.track == VoiceTrack::Base)
            .count();
        let ai_count = VOICE_MODEL_CATALOG
            .iter()
            .filter(|m| m.track == VoiceTrack::Ai)
            .count();
        assert_eq!(base_count, 3);
        assert_eq!(ai_count, 4);
        for m in VOICE_MODEL_CATALOG {
            assert!(!m.files.is_empty());
            for f in m.files {
                assert_eq!(f.sha256.len(), 64, "bad sha256 on {}", f.filename);
                assert!(f.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
            }
        }
    }

    #[test]
    fn asr_tag_parser_strips_qwen3_and_sensevoice_metadata() {
        let _accent_guard = test_accent_rwlock().write().unwrap();
        let _ = set_voice_variant_override("");
        let (t1, l1) = parse_asr_tags_and_clean_raw(
            "<think>language Minnan</think>今天去捷运站买便当",
            "",
        );
        assert_eq!(t1, "今天去捷运站买便当");
        assert_eq!(l1, "Minnan");

        let (t2, l2) = parse_asr_tags_and_clean_raw(
            "language Chinese<asr_text>把那个 PR merge 了再去渋谷吃ラーメン",
            "",
        );
        assert_eq!(t2, "把那个 PR merge 了再去渋谷吃ラーメン");
        assert_eq!(l2, "Chinese");

        let (t3, l3) = parse_asr_tags_and_clean_raw(
            "<|yue|><|NEUTRAL|><|Speech|><|withitn|>唔该帮我睇下",
            "",
        );
        assert_eq!(t3, "唔该帮我睇下");
        assert_eq!(l3, "yue");

        // B13: Truncated `<|>` tag must NEVER panic!
        let (t4, _) = parse_asr_tags_and_clean_raw("测试<|>继续", "");
        assert_eq!(t4, "测试<|>继续");

        // B11 + B12: Explicit zh_cn lock converts Traditional (including 老闆的手錶/回覆) & newline-separated CN+JA keeps JA intact!
        let (cn_locked, _, cn_var, _) = finalize_voice_transcript(
            "這個軟體的影片品質很不錯，老闆的手錶已經回覆了\nそれから渋谷でラーメンを食べます。",
            "",
            &[],
            VoiceTrack::Ai,
            "zh",
            false,
            "zh_cn",
        );
        assert_eq!(cn_var, "zh_cn");
        assert!(cn_locked.contains("这个软件的视频质量很不错"), "got {cn_locked}");
        assert!(cn_locked.contains("老板的手表已经回复了"), "got {cn_locked}");
        assert!(cn_locked.contains("それから渋谷でラーメンを食べます。"), "got {cn_locked}");

        // A14 + A15 + N18: Origin change (including "" -> B!) clears stale custom_api_token & normalizes Bearer prefix
        let prev_v = VoiceSettings {
            custom_api_url: "https://a.example.com/v1/audio/transcriptions".to_string(),
            custom_api_token: "Bearer secret_tok_123".to_string(),
            ..VoiceSettings::default()
        };
        let mut next_v = prev_v.clone();
        next_v.custom_api_url = "https://b.example.com/v1/audio/transcriptions".to_string();
        assert!(sanitize_voice_settings_origin_change(&prev_v, &mut next_v));
        assert!(next_v.custom_api_token.is_empty());
        // A15: Empty origin -> non-empty origin B with carried-over token MUST also clear stale token!
        let prev_empty_url = VoiceSettings {
            custom_api_url: String::new(),
            custom_api_token: "stale_old_tok".to_string(),
            ..VoiceSettings::default()
        };
        let mut rebound_b = prev_empty_url.clone();
        rebound_b.custom_api_url = "https://b.example.com/v1/audio/transcriptions".to_string();
        assert!(sanitize_voice_settings_origin_change(&prev_empty_url, &mut rebound_b));
        assert!(rebound_b.custom_api_token.is_empty());
        let mut same_v = prev_v.clone();
        assert!(!sanitize_voice_settings_origin_change(&prev_v, &mut same_v));
        assert_eq!(same_v.custom_api_token, "secret_tok_123");

        // R302: Public cloud LLM endpoint MUST NEVER be used for voice transcript polish!
        let public_ai = AiSettings {
            enabled: true,
            endpoint_url: "https://api.openai.com/v1/chat/completions".to_string(),
            api_token: "sk-test-token".to_string(),
            ..AiSettings::default()
        };
        assert!(try_polish_transcript_with_ai(Path::new("."), &public_ai, "今天天气不错测试一下", "zh_cn").is_none());

        // B06: sync_idle_voice_reaper(0) must immediately disable reaping atomic!
        sync_idle_voice_reaper(Path::new("."), 0);
        assert_eq!(idle_reaper_mins_atomic().load(Ordering::Relaxed), 0);

        // A09 + N12: Monotonic owner_epoch must reject stale start requests before opening mic!
        let test_owner = 987654321u64;
        advance_voice_owner_epoch(test_owner, "test_tag", 10);
        let default_ai = AiSettings::default();
        let stale_res = start_voice_capture_checked(
            VoiceCaptureStartOpts {
                owner_id: test_owner,
                caller_tag: "test_tag",
                owner_epoch: Some(9),
                allow_preempt_other_owner: false,
                closed_flag: None,
                ai_settings: &default_ai,
                variant_settings_gen: None,
            },
            &VoiceSettings::default(),
            VoiceTrack::Base,
            "zh",
            false,
        );
        assert!(stale_res.is_err());

        // A23: Reject pathological 1 Hz WAV sample rate before allocating huge resampled Vec
        let mut bad_wav = encode_wav_pcm16(&[0.1; 100], 16_000);
        bad_wav[24..28].copy_from_slice(&1u32.to_le_bytes());
        assert!(decode_wav_pcm16_to_f32_16k(&bad_wav).is_err());
    }

    #[test]
    fn adaptive_router_distinguishes_mainland_taiwan_and_preserves_japanese() {
        let _accent_guard = test_accent_rwlock().write().unwrap();
        let _ = set_voice_variant_override("");
        // Taiwan lexical + Minnan tag -> Taiwan Traditional + Taiwan vocabulary!
        let (tw_text, _, tw_var, tw_dia) = finalize_voice_transcript(
            "<think>language Minnan</think>今天坐捷运去买便当，顺便买一个滑鼠和记忆体",
            "",
            &[],
            VoiceTrack::Ai,
            "zh",
            false,
            "auto",
        );
        assert_eq!(tw_var, "zh_tw");
        assert_eq!(tw_dia, "闽南语/台语");
        assert!(tw_text.contains("捷運"));
        assert!(tw_text.contains("便當"));
        assert!(tw_text.contains("滑鼠"));
        assert!(tw_text.contains("記憶體"));

        // Explicit zh_tw lock converts Mainland words to Taiwan Traditional + Taiwan terms
        let (locked_tw, _, v2, _) = finalize_voice_transcript(
            "这个软件的视频质量很不错，默认支持服务器内存",
            "",
            &[],
            VoiceTrack::Ai,
            "zh",
            false,
            "zh_tw",
        );
        assert_eq!(v2, "zh_tw");
        assert!(locked_tw.contains("軟體"));
        assert!(locked_tw.contains("影片"));
        assert!(locked_tw.contains("品質"));
        assert!(locked_tw.contains("預設"));
        assert!(locked_tw.contains("支援"));
        assert!(locked_tw.contains("伺服器"));
        assert!(locked_tw.contains("記憶體"));

        // V10: Explicit HUD "auto" override MUST beat a persisted "zh_tw" setting and update variant badge,
        // and sync_voice_variant_from_settings("zh_tw") clears the temporary override back to persisted "zh_tw".
        assert_eq!(set_voice_variant_override("auto"), "auto");
        assert_eq!(variant_badge_for("zh_tw"), "自动");
        let (auto_over_tw, _, v_auto, _) = finalize_voice_transcript(
            "这个软件的视频质量很不错，默认支持服务器内存",
            "",
            &[],
            VoiceTrack::Ai,
            "zh",
            false,
            "zh_tw",
        );
        assert_eq!(v_auto, "zh_cn");
        assert!(auto_over_tw.contains("软件") && auto_over_tw.contains("内存"));
        // R204: Clearing override with "" MUST restore effective badge from persisted mandarin_variant (not always "自动")!
        {
            if let Ok(mut rt) = voice_hud_runtime().lock() {
                rt.persisted_mandarin_variant = "zh_tw".to_string();
                rt.snapshot.state = "listening".to_string();
                rt.snapshot.variant_badge = "自动".to_string();
            }
            assert_eq!(set_voice_variant_override(""), "zh_tw");
            assert_eq!(poll_voice_hud_snapshot().variant_badge, "臺");
            let (q_var, _) = query_effective_voice_variant();
            assert_eq!(q_var, "zh_tw");
            if let Ok(mut rt) = voice_hud_runtime().lock() {
                rt.persisted_mandarin_variant = "auto".to_string();
                rt.snapshot.state = "idle".to_string();
                rt.snapshot.variant_badge.clear();
            }
        }
        assert_eq!(variant_badge_for("zh_tw"), "臺");

        // Pure Japanese must NOT be mangled by Chinese s2tw (even when llama-server omits api_lang)!
        let (ja_text, ja_lang, ja_var, _) = finalize_voice_transcript(
            "今日は東京の渋谷でラーメンを食べます。",
            "",
            &[],
            VoiceTrack::Ai,
            "ja",
            true,
            "zh_tw",
        );
        assert_eq!(ja_lang, "ja");
        assert_eq!(ja_var, "ja");
        assert_eq!(ja_text, "今日は東京の渋谷でラーメンを食べます。");

        // Mixed CN+JA sentence under zh_tw converts Chinese clause to Taiwan Traditional while keeping JA clause intact
        let (mix_tw, _, mix_var, _) = finalize_voice_transcript(
            "这个软件的视频很不错。それから渋谷でラーメンを食べます。",
            "",
            &[],
            VoiceTrack::Ai,
            "zh",
            false,
            "zh_tw",
        );
        assert_eq!(mix_var, "zh_tw");
        assert!(mix_tw.contains("軟體") && mix_tw.contains("影片"));
        assert!(mix_tw.contains("それから渋谷でラーメンを食べます。"));

        // CJK spacing cleanup preserves English word spaces
        assert_eq!(
            format_trilingual_transcript("今 天 把 这个 PR   merge 了 顺便 去 渋谷"),
            "今天把这个 PR merge 了顺便去渋谷"
        );
    }

    #[test]
    fn wav_pcm16_roundtrip_and_api_url_validation() {
        let samples: Vec<f32> = (0..1600)
            .map(|i| (i as f32 * 0.05).sin() * 0.5)
            .collect();
        let wav = encode_wav_pcm16(&samples, 16_000);
        let decoded = decode_wav_pcm16_to_f32_16k(&wav).unwrap();
        assert_eq!(decoded.len(), samples.len());
        for (a, b) in samples.iter().zip(decoded.iter()) {
            assert!((a - b).abs() < 0.002);
        }

        assert!(validate_voice_api_url("https://api.example.com/v1/audio/transcriptions").is_ok());
        assert!(validate_voice_api_url("http://127.0.0.1:18792/v1/audio/transcriptions").is_ok());
        assert!(validate_voice_api_url("http://192.168.1.50:18793/v1/audio/transcriptions").is_ok());
        assert!(validate_voice_api_url("http://10.3.22.102:18793/v1/audio/transcriptions").is_ok());
        assert!(validate_voice_api_url("http://public.example.com/v1/audio/transcriptions").is_err());
    }

    #[test]
    #[ignore = "live end-to-end audio test: downloads verified models and runs sherpa-onnx + LAN relay"]
    fn live_e2e_dual_track_voice_and_lan_relay() {
        let wav_dir = std::env::var("XY_VOICE_E2E_WAV_DIR")
            .expect("set XY_VOICE_E2E_WAV_DIR to directory with zh_cn/zh_tw/en_us/ja_jp/mixed_tri.wav");
        let tmp_root = std::env::var("XY_VOICE_E2E_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                std::env::temp_dir().join(format!("xy_voice_e2e_{}", uuid::Uuid::new_v4().simple()))
            });
        fs::create_dir_all(&tmp_root).unwrap();

        // Reuse pre-downloaded sherpa runtime archive into verified archive path if provided
        if let Some(rs) = resolve_sherpa_runtime_spec() {
            let dest_arc = sherpa_archive_path(&tmp_root, &rs);
            if !dest_arc.is_file() {
                if let Ok(sherpa_arc) = std::env::var("XY_VOICE_SHERPA_ARCHIVE") {
                    let p = PathBuf::from(&sherpa_arc);
                    if p.is_file() {
                        if let Some(par) = dest_arc.parent() {
                            let _ = fs::create_dir_all(par);
                        }
                        fs::copy(&p, &dest_arc).expect("copy cached sherpa archive");
                        ensure_verified_sherpa_runtime(&tmp_root, None).expect("extract cached sherpa runtime");
                        assert!(locate_sherpa_c_api_lib(&tmp_root).is_some(), "sherpa c api dll must exist");
                    }
                }
            }
        }

        let load_wav = |name: &str| -> Vec<f32> {
            let raw = fs::read(Path::new(&wav_dir).join(name)).expect(name);
            decode_wav_pcm16_to_f32_16k(&raw).expect("decode wav")
        };
        let zh_cn = load_wav("zh_cn.wav");
        let zh_tw = load_wav("zh_tw.wav");
        let en_us = load_wav("en_us.wav");
        let ja_jp = load_wav("ja_jp.wav");
        let mixed = load_wav("mixed_tri.wav");

        let rt = tokio::runtime::Runtime::new().unwrap();
        for mid in ["base_en", "base_ja", "base_zh", "ai_sensevoice"] {
            let spec = find_voice_model(mid).unwrap();
            if is_voice_model_installed(&tmp_root, spec) {
                println!("[DEPLOY] {mid} reused from cache");
                continue;
            }
            let t0 = Instant::now();
            rt.block_on(deploy_voice_model_async(&tmp_root, mid, "auto", "auto"))
                .unwrap_or_else(|e| panic!("deploy {mid} failed: {e}"));
            println!("[DEPLOY] {mid} ready in {} ms", t0.elapsed().as_millis());
        }

        let mut cfg = VoiceSettings::default();
        cfg.base_enabled = true;
        cfg.ai_mixed_enabled = true;
        cfg.ai_model_id = "ai_sensevoice".to_string();
        cfg.mandarin_variant = "auto".to_string();
        let ai_cfg = AiSettings::default();

        // Track A: Monolingual ultra-small models
        let r_en = transcribe_pcm_f32_16k(&tmp_root, &cfg, &ai_cfg, &en_us, VoiceTrack::Base, "en", false, &[]);
        println!("[Track A · base_en] ok={} latency={}ms text={:?} err={:?}", r_en.ok, r_en.latency_ms, r_en.text, r_en.error);
        assert!(r_en.ok && r_en.text.to_ascii_lowercase().contains("hello"), "base_en failed: {r_en:?}");

        let r_ja = transcribe_pcm_f32_16k(&tmp_root, &cfg, &ai_cfg, &ja_jp, VoiceTrack::Base, "ja", false, &[]);
        println!("[Track A · base_ja] ok={} latency={}ms text={:?} err={:?}", r_ja.ok, r_ja.latency_ms, r_ja.text, r_ja.error);
        assert!(r_ja.ok && !r_ja.text.trim().is_empty(), "base_ja failed: {r_ja:?}");

        let r_zh = transcribe_pcm_f32_16k(&tmp_root, &cfg, &ai_cfg, &zh_cn, VoiceTrack::Base, "zh", false, &[]);
        println!("[Track A · base_zh] ok={} latency={}ms text={:?} err={:?}", r_zh.ok, r_zh.latency_ms, r_zh.text, r_zh.error);
        assert!(r_zh.ok && (r_zh.text.contains("天气") || r_zh.text.contains("语音") || r_zh.text.contains("输入法")), "base_zh failed: {r_zh:?}");

        // Track B: AI SenseVoice multilingual + Taiwan Mandarin adaptive routing
        let _ = set_voice_variant_override("auto");
        let r_ai_cn = transcribe_pcm_f32_16k(&tmp_root, &cfg, &ai_cfg, &zh_cn, VoiceTrack::Ai, "zh", false, &[]);
        println!("[Track B · SenseVoice CN] ok={} latency={}ms var={} lang={} text={:?}", r_ai_cn.ok, r_ai_cn.latency_ms, r_ai_cn.detected_variant, r_ai_cn.detected_lang, r_ai_cn.text);
        assert!(r_ai_cn.ok && r_ai_cn.detected_variant == "zh_cn", "SenseVoice CN failed: {r_ai_cn:?}");

        let r_ai_tw = transcribe_pcm_f32_16k(&tmp_root, &cfg, &ai_cfg, &zh_tw, VoiceTrack::Ai, "zh", false, &[]);
        println!("[Track B · SenseVoice TW] ok={} latency={}ms var={} dia={} text={:?}", r_ai_tw.ok, r_ai_tw.latency_ms, r_ai_tw.detected_variant, r_ai_tw.dialect_label, r_ai_tw.text);
        assert!(r_ai_tw.ok && r_ai_tw.detected_variant == "zh_tw", "SenseVoice TW adaptive routing failed: {r_ai_tw:?}");

        let r_ai_en = transcribe_pcm_f32_16k(&tmp_root, &cfg, &ai_cfg, &en_us, VoiceTrack::Ai, "en", false, &[]);
        println!("[Track B · SenseVoice EN] ok={} latency={}ms lang={} text={:?}", r_ai_en.ok, r_ai_en.latency_ms, r_ai_en.detected_lang, r_ai_en.text);
        assert!(r_ai_en.ok && r_ai_en.text.to_ascii_lowercase().contains("hello"), "SenseVoice EN failed: {r_ai_en:?}");

        let r_ai_ja = transcribe_pcm_f32_16k(&tmp_root, &cfg, &ai_cfg, &ja_jp, VoiceTrack::Ai, "ja", false, &[]);
        println!("[Track B · SenseVoice JA] ok={} latency={}ms lang={} text={:?}", r_ai_ja.ok, r_ai_ja.latency_ms, r_ai_ja.detected_lang, r_ai_ja.text);
        assert!(r_ai_ja.ok && !r_ai_ja.text.trim().is_empty(), "SenseVoice JA failed: {r_ai_ja:?}");

        let r_ai_mix = transcribe_pcm_f32_16k(&tmp_root, &cfg, &ai_cfg, &mixed, VoiceTrack::Ai, "zh", false, &[]);
        println!("[Track B · SenseVoice MIX] ok={} latency={}ms lang={} text={:?}", r_ai_mix.ok, r_ai_mix.latency_ms, r_ai_mix.detected_lang, r_ai_mix.text);
        assert!(r_ai_mix.ok && !r_ai_mix.text.trim().is_empty(), "SenseVoice MIX failed: {r_ai_mix:?}");

        // Desktop LAN Voice Relay HTTP E2E (Auth reject 401 + Valid Bearer multipart POST -> 200 JSON)
        let relay_port = 18799u16;
        let relay_tok = "xy_e2e_relay_secret_1234567890";
        cfg.lan_relay_enabled = true;
        cfg.lan_relay_port = relay_port;
        cfg.lan_relay_token = relay_tok.to_string();
        start_voice_lan_relay(&tmp_root, &cfg, &ai_cfg).expect("start LAN relay");
        std::thread::sleep(Duration::from_millis(250));

        let mut client_cfg = cfg.clone();
        client_cfg.ai_model_id = "ai_custom_api".to_string();
        client_cfg.custom_api_url = format!("http://127.0.0.1:{relay_port}/v1/audio/transcriptions");
        client_cfg.custom_api_model = "xingyu-lan".to_string();
        client_cfg.custom_api_token = "wrong_token".to_string();
        let bad_auth = transcribe_pcm_f32_16k(&tmp_root, &client_cfg, &ai_cfg, &en_us, VoiceTrack::Ai, "en", false, &[]);
        assert!(!bad_auth.ok, "LAN relay must reject invalid Bearer token");

        client_cfg.custom_api_token = relay_tok.to_string();
        let relay_res = transcribe_pcm_f32_16k(&tmp_root, &client_cfg, &ai_cfg, &en_us, VoiceTrack::Ai, "en", false, &[]);
        println!("[LAN Relay E2E] 401 guard passed; 200 OK latency={}ms text={:?} err={:?}", relay_res.latency_ms, relay_res.text, relay_res.error);
        assert!(relay_res.ok && relay_res.text.to_ascii_lowercase().contains("hello"), "LAN relay text mismatch: {relay_res:?}");
        stop_voice_lan_relay();

        // Full cleanup verification: built-in Track A base models & runtime refuse uninstall; optional AI deletes cleanly!
        for mid in ["base_en", "base_ja", "base_zh"] {
            assert!(delete_voice_model(&tmp_root, mid).is_err(), "{mid} must refuse uninstall");
        }
        assert!(uninstall_sherpa_runtime(&tmp_root).is_err(), "sherpa runtime must refuse uninstall");
        delete_voice_model(&tmp_root, "ai_sensevoice").expect("delete optional ai model");
        let st = inspect_voice_status(&tmp_root, &cfg);
        assert!(
            st.models.iter().filter(|m| m.track == "ai").all(|m| !m.installed),
            "optional ai models must be cleanly deleted"
        );
        let _ = fs::remove_dir_all(&tmp_root);
    }

    #[test]
    #[ignore = "live GPU E2E test: downloads llama-server b13879 + Qwen3-ASR 0.6B GGUF and verifies trilingual mixed ASR"]
    fn live_e2e_qwen3_asr_gguf_gpu() {
        let wav_dir = std::env::var("XY_VOICE_E2E_WAV_DIR")
            .expect("set XY_VOICE_E2E_WAV_DIR");
        let tmp_root = std::env::var("XY_VOICE_QWEN3_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                std::env::temp_dir().join(format!("xy_qwen3_asr_e2e_{}", uuid::Uuid::new_v4().simple()))
            });
        fs::create_dir_all(&tmp_root).unwrap();

        let load_wav = |name: &str| -> Vec<f32> {
            let raw = fs::read(Path::new(&wav_dir).join(name)).expect(name);
            decode_wav_pcm16_to_f32_16k(&raw).expect("decode wav")
        };
        let zh_cn = load_wav("zh_cn.wav");
        let zh_tw = load_wav("zh_tw.wav");
        let en_us = load_wav("en_us.wav");
        let ja_jp = load_wav("ja_jp.wav");
        let mixed = load_wav("mixed_tri.wav");

        let rt = tokio::runtime::Runtime::new().unwrap();
        let t0 = Instant::now();
        let deploy_res = rt.block_on(deploy_voice_model_async(&tmp_root, "ai_qwen3_0_6b_gguf", "auto", "auto"));
        if let Err(ref e) = deploy_res {
            let _ = stop_llama_asr_server(&tmp_root);
            let _ = fs::remove_dir_all(&tmp_root);
            panic!("deploy ai_qwen3_0_6b_gguf failed: {e}");
        }
        println!("[DEPLOY] llama-server b13879 + Qwen3-ASR 0.6B GGUF ready in {} ms", t0.elapsed().as_millis());

        let mut cfg = VoiceSettings::default();
        cfg.ai_mixed_enabled = true;
        cfg.ai_model_id = "ai_qwen3_0_6b_gguf".to_string();
        cfg.mandarin_variant = "auto".to_string();
        let ai_cfg = AiSettings::default();

        let _ = set_voice_variant_override("auto");
        let r_cn = transcribe_pcm_f32_16k(&tmp_root, &cfg, &ai_cfg, &zh_cn, VoiceTrack::Ai, "zh", false, &[]);
        println!("[Qwen3-ASR 0.6B GGUF · CN] ok={} latency={}ms lang={} var={} text={:?} err={:?}", r_cn.ok, r_cn.latency_ms, r_cn.detected_lang, r_cn.detected_variant, r_cn.text, r_cn.error);

        let r_tw = transcribe_pcm_f32_16k(&tmp_root, &cfg, &ai_cfg, &zh_tw, VoiceTrack::Ai, "zh", false, &[]);
        println!("[Qwen3-ASR 0.6B GGUF · TW] ok={} latency={}ms lang={} var={} text={:?} err={:?}", r_tw.ok, r_tw.latency_ms, r_tw.detected_lang, r_tw.detected_variant, r_tw.text, r_tw.error);

        let r_en = transcribe_pcm_f32_16k(&tmp_root, &cfg, &ai_cfg, &en_us, VoiceTrack::Ai, "en", false, &[]);
        println!("[Qwen3-ASR 0.6B GGUF · EN] ok={} latency={}ms lang={} text={:?} err={:?}", r_en.ok, r_en.latency_ms, r_en.detected_lang, r_en.text, r_en.error);

        let r_ja = transcribe_pcm_f32_16k(&tmp_root, &cfg, &ai_cfg, &ja_jp, VoiceTrack::Ai, "ja", false, &[]);
        println!("[Qwen3-ASR 0.6B GGUF · JA] ok={} latency={}ms lang={} text={:?} err={:?}", r_ja.ok, r_ja.latency_ms, r_ja.detected_lang, r_ja.text, r_ja.error);

        let r_mix = transcribe_pcm_f32_16k(&tmp_root, &cfg, &ai_cfg, &mixed, VoiceTrack::Ai, "zh", false, &[]);
        println!("[Qwen3-ASR 0.6B GGUF · MIX] ok={} latency={}ms lang={} text={:?} err={:?}", r_mix.ok, r_mix.latency_ms, r_mix.detected_lang, r_mix.text, r_mix.error);

        let _ = stop_llama_asr_server(&tmp_root);
        let _ = delete_voice_model(&tmp_root, "ai_qwen3_0_6b_gguf");
        let _ = fs::remove_dir_all(&tmp_root);

        assert!(r_cn.ok && r_cn.text.contains("星语输入法"), "CN failed: {r_cn:?}");
        assert!(r_tw.ok && r_tw.detected_variant == "zh_tw" && r_tw.text.contains("捷運"), "TW failed: {r_tw:?}");
        assert!(r_en.ok && r_en.text.to_ascii_lowercase().contains("hello"), "EN failed: {r_en:?}");
        assert!(r_ja.ok && r_ja.text.contains("渋谷"), "JA failed: {r_ja:?}");
        assert!(r_mix.ok && r_mix.text.to_ascii_lowercase().contains("pull request") && r_mix.text.contains("ラーメン"), "MIX trilingual failed: {r_mix:?}");
    }

    #[test]
    fn builtin_base_voice_models_resolve_and_refuse_uninstall() {
        let root = std::env::temp_dir().join(format!("xy_voice_builtin_{}", uuid::Uuid::new_v4().simple()));
        let data_dir = root.join("data");
        let builtin_dir = data_dir.join("voice_builtin");
        fs::create_dir_all(&data_dir).unwrap();

        // Populate valid manifest-verified Moonshine v2 layout inside `<data_dir>/voice_builtin/models/{base_zh,base_en,base_ja}`
        for mid in ["base_zh", "base_en", "base_ja"] {
            let spec = find_voice_model(mid).expect(mid);
            let mdir = builtin_dir.join("models").join(mid);
            fs::create_dir_all(&mdir).unwrap();
            fs::write(mdir.join("encoder_model.ort"), b"stub").unwrap();
            fs::write(mdir.join("decoder_model_merged.ort"), b"stub").unwrap();
            fs::write(mdir.join("tokens.txt"), b"0 <blank>\n").unwrap();
            write_voice_model_manifest(&mdir, Some(spec.files[0].sha256)).unwrap();
        }

        // Also seed an optional Track B model + stale download artifact under writable `voice_asr/`
        let sv_dir = voice_model_dir(&data_dir, "ai_sensevoice");
        fs::create_dir_all(&sv_dir).unwrap();
        fs::write(sv_dir.join("model.int8.onnx"), b"stub").unwrap();
        fs::write(sv_dir.join("tokens.txt"), b"0 <blank>\n").unwrap();
        let dl_dir = voice_root(&data_dir).join("downloads");
        fs::create_dir_all(&dl_dir).unwrap();
        let sv_spec = find_voice_model("ai_sensevoice").unwrap();
        let stale_part = dl_dir.join(format!("{}.part", sv_spec.files[0].filename));
        fs::write(&stale_part, b"partial-bytes").unwrap();

        let cfg = VoiceSettings::default();
        assert!(cfg.base_enabled, "Track A built-in dictation must default to enabled");
        let st = inspect_voice_status(&data_dir, &cfg);
        assert!(st.sherpa_runtime_builtin);
        for mid in ["base_zh", "base_en", "base_ja"] {
            let mv = st.models.iter().find(|m| m.id == mid).expect(mid);
            assert!(mv.builtin, "{mid} must be marked builtin");
            assert!(mv.installed, "{mid} must resolve from bundled voice_builtin");
            assert!(mv.active, "{mid} must be active by default");
            assert!(delete_voice_model(&data_dir, mid).is_err(), "{mid} must refuse uninstall");
        }
        assert!(uninstall_sherpa_runtime(&data_dir).is_err(), "built-in sherpa runtime must refuse uninstall");

        // VOICE01: Tampering a bundled Track A file MUST invalidate resolve/installed immediately!
        fs::write(builtin_dir.join("models").join("base_zh").join("encoder_model.ort"), b"").unwrap();
        let base_zh_spec = find_voice_model("base_zh").unwrap();
        assert!(!is_voice_model_installed(&data_dir, base_zh_spec), "tampered base_zh must NOT report installed");
        assert!(ensure_voice_model_ready_dir(&data_dir, base_zh_spec).is_err(), "tampered base_zh must fail ready check");

        // AND06: Legacy mobile AI cleanup removes Track B dirs AND partial download caches cleanly
        let (freed, errs) = cleanup_legacy_mobile_ai_models(&data_dir);
        assert!(errs.is_empty(), "legacy cleanup errors: {errs:?}");
        assert!(freed > 0, "legacy cleanup must report verified freed bytes");
        assert!(!sv_dir.exists() && !stale_part.exists(), "legacy Track B dir & .part must be deleted");

        let st2 = inspect_voice_status(&data_dir, &cfg);
        let sv = st2.models.iter().find(|m| m.id == "ai_sensevoice").unwrap();
        assert!(!sv.builtin && !sv.installed);

        let _ = fs::remove_dir_all(&root);
    }
}
