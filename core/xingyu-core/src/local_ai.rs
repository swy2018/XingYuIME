//! Managed One-Click Local AI Runtime (`llama.cpp` `llama-server`) & Curated Model Deployer.
//!
//! Security & Reliability Invariants (hardened across AI01..AI08):
//! - Zero external installs (no Ollama / Docker / Python required on Windows x64/arm64 & macOS Apple Silicon).
//! - Curated allowlist of Apache-2.0 GGUF models + official `llama.cpp b13879` binaries with exact verified
//!   byte sizes, hard write caps BEFORE writing to disk (AI08), HTTP 416 recovery (AI07), and pinned SHA-256.
//! - Cross-process OS file lock (`LockFileEx` / `flock`) on `<data_dir>/local_ai/.op.lock` serializing all
//!   mutating operations (`deploy`, `stop`, `delete`, `uninstall`) across multiple instances (AI06).
//! - Per-deploy cryptographically random Bearer API key passed strictly via `LLAMA_API_KEY` env var (never
//!   on CLI), dynamically bound free loopback port, authenticated `/v1/models` identity verification + 401
//!   unauthenticated rejection check (AI01), and 1-token Vulkan/Metal warmup so first Tab press is instant!
//! - Strict process identity verification (canonical `exe_path` + OS process creation timestamp) with
//!   same-HANDLE Windows verification & termination (AI03), Child ownership held until `server.json` commits
//!   (AI05), and `server.json` retained if termination fails (AI04).

use crate::ai_client::{is_loopback_url, normalize_api_token};
use crate::schema_compiler::Sha256Hasher;
use crate::settings::XingYuSettings;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::future::Future;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

pub const LOCAL_AI_DEFAULT_PORT: u16 = 18791;
pub const LLAMA_CPP_RELEASE_TAG: &str = "b13879";

/// Static curated model descriptor (100% Apache-2.0 open-weight GGUF checkpoints).
#[derive(Debug, Clone, Serialize)]
pub struct LocalAiModelSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub tier_label: &'static str,
    pub category: &'static str, // "ime_specialist" | "general_trilingual"
    pub protocol: &'static str, // "unimetype-v3" | "openai-chat"
    pub params_label: &'static str,
    pub quant_label: &'static str,
    pub languages: &'static str,
    pub license: &'static str,
    pub repo: &'static str,
    pub filename: &'static str,
    pub size_bytes: u64,
    pub sha256: &'static str,
    pub runtime_ram_min_gb: f32,
    pub runtime_ram_rec_gb: f32,
    pub min_system_ram_gb: u32,
    pub min_vram_gb: f32,
    pub cpu_friendly: bool,
    pub hardware_summary: &'static str,
    pub disk_summary: &'static str,
    pub speed_hint: &'static str,
    pub summary: &'static str,
}

pub const LOCAL_AI_CATALOG: &[LocalAiModelSpec] = &[
    LocalAiModelSpec {
        id: "transliteration-3.0-0.8b",
        name: "星语专精轻量 0.8B",
        tier_label: "超轻极速 · 入门核显/纯CPU",
        category: "ime_specialist",
        protocol: "unimetype-v3",
        params_label: "0.8B",
        quant_label: "Q4_K_M",
        languages: "中 / 英 / 日（12 语）",
        license: "Apache-2.0",
        repo: "UnimeType/Transliteration-3.0-0.8B-GGUF",
        filename: "Transliteration-3.0-0.8B-Convert-Q4_K_M.gguf",
        size_bytes: 534_702_240,
        sha256: "0e82cd0940483393c216459425600b318d83541bb034be8d8fa67cd99b0488b6",
        runtime_ram_min_gb: 0.9,
        runtime_ram_rec_gb: 1.2,
        min_system_ram_gb: 8,
        min_vram_gb: 0.0,
        cpu_friendly: true,
        hardware_summary: "8 GB 内存即可 · 纯 CPU / 轻薄本核显流畅运行",
        disk_summary: "模型 0.50 GB（含引擎总计约 0.61 GB）",
        speed_hint: "极速 · 约 80–180 ms",
        summary: "轻量级输入法专用模型，体积小、内存占用低，适合轻薄本与常规办公设备。",
    },
    LocalAiModelSpec {
        id: "transliteration-3.0-2b",
        name: "星语专精平衡 2B",
        tier_label: "轻巧平衡 · 办公本常驻",
        category: "ime_specialist",
        protocol: "unimetype-v3",
        params_label: "2B",
        quant_label: "Q4_K_M",
        languages: "中 / 英 / 日（12 语）",
        license: "Apache-2.0",
        repo: "UnimeType/Transliteration-3.0-2B-GGUF",
        filename: "Transliteration-3.0-2B-Convert-Q4_K_M.gguf",
        size_bytes: 1_285_208_224,
        sha256: "def6cf33467389a1393e72d61cb818f42ab2ab6252a2e54e48f162514b2d7d44",
        runtime_ram_min_gb: 1.8,
        runtime_ram_rec_gb: 2.3,
        min_system_ram_gb: 8,
        min_vram_gb: 2.0,
        cpu_friendly: true,
        hardware_summary: "8–16 GB 内存 · 核显 / 2 GB+ 显存 / M1+ 8 GB Mac",
        disk_summary: "模型 1.20 GB（含引擎总计约 1.31 GB）",
        speed_hint: "很快 · 约 120–240 ms",
        summary: "轻量级 12 语 IME 专精模型，在轻薄本和 8 GB 统一内存 Mac 上可低负载常驻后台。",
    },
    LocalAiModelSpec {
        id: "transliteration-3.4-4b",
        name: "多语全能推荐 4B（默认推荐）",
        tier_label: "全能推荐 · 12 语标杆",
        category: "ime_specialist",
        protocol: "unimetype-v3",
        params_label: "4B",
        quant_label: "Q4_K_M",
        languages: "中 / 英 / 日 + 欧亚 9 语",
        license: "Apache-2.0",
        repo: "UnimeType/Transliteration-3.4-4B-GGUF",
        filename: "Transliteration-3.4-4B-Convert-Q4_K_M.gguf",
        size_bytes: 2_741_241_536,
        sha256: "738fbf39752680af7d161d2ad982c2bb3553064fa0d03b6f5c13971945e094c3",
        runtime_ram_min_gb: 3.4,
        runtime_ram_rec_gb: 4.0,
        min_system_ram_gb: 16,
        min_vram_gb: 4.0,
        cpu_friendly: false,
        hardware_summary: "16 GB 内存 · 4 GB+ 独显（Vulkan）或 16 GB+ Apple Silicon Mac",
        disk_summary: "模型 2.55 GB（含引擎总计约 2.66 GB）",
        speed_hint: "均衡高速 · 约 180–350 ms",
        summary: "面向多语输入的 4B 专用模型，覆盖中、英、日及多语混输，兼顾准确度、速度与代码网址保护。",
    },
    LocalAiModelSpec {
        id: "transliteration-3.5-zh-4b",
        name: "中英极致专精 4B",
        tier_label: "中英高速 · 开发者首选",
        category: "ime_specialist",
        protocol: "unimetype-v3",
        params_label: "4B",
        quant_label: "Q4_K_M",
        languages: "中文 + 行内英文 / 代码 / URL",
        license: "Apache-2.0",
        repo: "UnimeType/Transliteration-3.5-zh-4B-GGUF",
        filename: "Transliteration-3.5-zh-4B-Convert-Q4_K_M.gguf",
        size_bytes: 2_741_241_536,
        sha256: "48ff0932039852a73b8ddddd124e6a26d3f6e9097be936de3241a01c5730eb1d",
        runtime_ram_min_gb: 3.4,
        runtime_ram_rec_gb: 4.0,
        min_system_ram_gb: 16,
        min_vram_gb: 4.0,
        cpu_friendly: false,
        hardware_summary: "16 GB 内存 · 4 GB+ 独显（Vulkan）或 16 GB+ Apple Silicon Mac",
        disk_summary: "模型 2.55 GB（含引擎总计约 2.66 GB）",
        speed_hint: "极速中英 · 约 150–260 ms",
        summary: "专注中文拼音与行内英文、代码及专业术语混输，在连打纠错与排版格式上表现突出。",
    },
    LocalAiModelSpec {
        id: "qwen3-4b",
        name: "通用三语混输 Qwen3-4B",
        tier_label: "通用三语 · 同句中英日",
        category: "general_trilingual",
        protocol: "openai-chat",
        params_label: "4B",
        quant_label: "Q4_K_M",
        languages: "中 + 英 + 日同句自由混输",
        license: "Apache-2.0",
        repo: "Qwen/Qwen3-4B-GGUF",
        filename: "Qwen3-4B-Q4_K_M.gguf",
        size_bytes: 2_497_280_256,
        sha256: "7485fe6f11af29433bc51cab58009521f205840f5b4ae3a32fa7f92e8534fdf5",
        runtime_ram_min_gb: 3.2,
        runtime_ram_rec_gb: 3.8,
        min_system_ram_gb: 16,
        min_vram_gb: 4.0,
        cpu_friendly: false,
        hardware_summary: "16 GB 内存 · 4 GB+ 独显（Vulkan）或 16 GB+ Apple Silicon Mac",
        disk_summary: "模型 2.33 GB（含引擎总计约 2.44 GB）",
        speed_hint: "快速 · 约 200–400 ms",
        summary: "通用中英日三语模型，直出响应迅速，适合单句三语混输与语境补全。",
    },
    LocalAiModelSpec {
        id: "qwen3-8b",
        name: "通用三语旗舰 Qwen3-8B",
        tier_label: "旗舰三语 · 独显/大内存",
        category: "general_trilingual",
        protocol: "openai-chat",
        params_label: "8B",
        quant_label: "Q4_K_M",
        languages: "中 + 英 + 日同句自由混输",
        license: "Apache-2.0",
        repo: "Qwen/Qwen3-8B-GGUF",
        filename: "Qwen3-8B-Q4_K_M.gguf",
        size_bytes: 5_027_783_488,
        sha256: "d98cdcbd03e17ce47681435b5150e34c1417f50b5c0019dd560e4882c5745785",
        runtime_ram_min_gb: 6.0,
        runtime_ram_rec_gb: 6.8,
        min_system_ram_gb: 16,
        min_vram_gb: 8.0,
        cpu_friendly: false,
        hardware_summary: "8 GB+ 独立显存（如 RTX 3070/4060+/5070+）或 16–24 GB+ Apple Silicon Mac",
        disk_summary: "模型 4.68 GB（含引擎总计约 4.79 GB）",
        speed_hint: "旗舰精度 · 约 250–500 ms",
        summary: "高精度通用三语模型，擅长复杂专业术语、多语敬语与长上下文语义消解。",
    },
    LocalAiModelSpec {
        id: "transliteration-3.5-zh-9b",
        name: "中英旗舰精度 9B",
        tier_label: "旗舰精度 · 中英专精",
        category: "ime_specialist",
        protocol: "unimetype-v3",
        params_label: "9B",
        quant_label: "Q4_K_M",
        languages: "中文 + 行内英文 / 代码 / URL",
        license: "Apache-2.0",
        repo: "UnimeType/Transliteration-3.5-zh-9B-GGUF",
        filename: "Transliteration-3.5-zh-9B-Convert-Q4_K_M.gguf",
        size_bytes: 5_681_010_400,
        sha256: "8434c4764e04009f335ff3ea2093acfd05baf5bdbfaab3c7a9d6f5f81ea5b794",
        runtime_ram_min_gb: 6.8,
        runtime_ram_rec_gb: 7.5,
        min_system_ram_gb: 16,
        min_vram_gb: 8.0,
        cpu_friendly: false,
        hardware_summary: "8 GB+ 独立显存（推荐 12 GB+）或 24 GB+ Apple Silicon Mac",
        disk_summary: "模型 5.29 GB（含引擎总计约 5.40 GB）",
        speed_hint: "旗舰精度 · 约 300–550 ms",
        summary: "面向高配置桌面设备的高精度中英混输专用模型，适合专业写作与研发场景。",
    },
];

#[derive(Debug, Clone)]
pub struct RuntimeArtifactSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub archive_name: &'static str,
    pub url: &'static str,
    /// Exact byte size from GitHub Releases `b13879` (AI07 + AI08)
    pub size_bytes: u64,
    pub sha256: &'static str,
    pub binary_name: &'static str,
    pub supports_gpu: bool,
}

pub fn resolve_runtime_spec(prefer_cpu_only: bool) -> Option<RuntimeArtifactSpec> {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        if prefer_cpu_only {
            return Some(RuntimeArtifactSpec {
                id: "win-cpu-x64",
                label: "Windows x64 CPU 引擎",
                archive_name: "llama-b13879-bin-win-cpu-x64.zip",
                url: "https://github.com/ggml-org/llama.cpp/releases/download/b13879/llama-b13879-bin-win-cpu-x64.zip",
                size_bytes: 27_845_165,
                sha256: "c4cc453e438a10185cd2599d47da7823fb86ef52264e41095539d109c12d2510",
                binary_name: "llama-server.exe",
                supports_gpu: false,
            });
        }
        return Some(RuntimeArtifactSpec {
            id: "win-vulkan-x64",
            label: "Windows x64 Vulkan GPU/CPU 通用加速引擎",
            archive_name: "llama-b13879-bin-win-vulkan-x64.zip",
            url: "https://github.com/ggml-org/llama.cpp/releases/download/b13879/llama-b13879-bin-win-vulkan-x64.zip",
            size_bytes: 31_274_277,
            sha256: "549b0919ce9f9919790165b6444f085dde89e7e09f72e0c1a0c64920d1c886fa",
            binary_name: "llama-server.exe",
            supports_gpu: true,
        });
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        let _ = prefer_cpu_only;
        return Some(RuntimeArtifactSpec {
            id: "win-vulkan-arm64",
            label: "Windows ARM64 Vulkan 加速引擎",
            archive_name: "llama-b13879-bin-win-vulkan-arm64.zip",
            url: "https://github.com/ggml-org/llama.cpp/releases/download/b13879/llama-b13879-bin-win-vulkan-arm64.zip",
            size_bytes: 20_460_665,
            sha256: "95697fa1365a5ebcd30ee132ac21e0d8e2b89816c14a1e06150a7847bfad2082",
            binary_name: "llama-server.exe",
            supports_gpu: true,
        });
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        let _ = prefer_cpu_only;
        return Some(RuntimeArtifactSpec {
            id: "macos-arm64-metal",
            label: "macOS Apple Silicon Metal 加速引擎",
            archive_name: "llama-b13879-bin-macos-arm64.tar.gz",
            url: "https://github.com/ggml-org/llama.cpp/releases/download/b13879/llama-b13879-bin-macos-arm64.tar.gz",
            size_bytes: 17_999_219,
            sha256: "f82de415ebe4a17252cb092da789b446cf1d5bda3c1682910b405ab3cfa4cd47",
            binary_name: "llama-server",
            supports_gpu: true,
        });
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "aarch64")
    )))]
    {
        let _ = prefer_cpu_only;
        None
    }
}

pub fn find_model_spec(model_id: &str) -> Option<&'static LocalAiModelSpec> {
    LOCAL_AI_CATALOG.iter().find(|m| m.id == model_id)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalHardwareInfo {
    pub os: String,
    pub arch: String,
    pub total_ram_gb: f64,
    pub gpu_name: String,
    pub gpu_vram_gb: f64,
    pub has_gpu_accel: bool,
    pub runtime_supported: bool,
    pub runtime_note: String,
    pub recommended_model_id: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LocalAiModelView {
    pub id: String,
    pub name: String,
    pub tier_label: String,
    pub category: String,
    pub protocol: String,
    pub params_label: String,
    pub quant_label: String,
    pub languages: String,
    pub license: String,
    pub size_bytes: u64,
    pub runtime_ram_min_gb: f32,
    pub runtime_ram_rec_gb: f32,
    pub min_system_ram_gb: u32,
    pub min_vram_gb: f32,
    pub cpu_friendly: bool,
    pub hardware_summary: String,
    pub disk_summary: String,
    pub speed_hint: String,
    pub summary: String,
    pub installed: bool,
    pub installed_bytes: u64,
    pub partial_bytes: u64,
    pub active: bool,
    /// "recommended" | "supported" | "tight" | "insufficient"
    pub fit: String,
    pub fit_label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalAiTaskProgress {
    /// AI08: Monotonic per-operation task ID bound to Cancel button & `LocalAiOpLock`
    #[serde(default)]
    pub task_id: u64,
    /// "idle" | "downloading_runtime" | "extracting_runtime" | "downloading_model" | "verifying" | "starting_server" | "ready" | "cancelled" | "error"
    pub phase: String,
    pub busy: bool,
    pub target_model_id: String,
    pub message: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_bps: u64,
    pub percent: f32,
    pub mirror_used: String,
}

impl Default for LocalAiTaskProgress {
    fn default() -> Self {
        Self {
            task_id: 0,
            phase: "idle".into(),
            busy: false,
            target_model_id: String::new(),
            message: String::new(),
            downloaded_bytes: 0,
            total_bytes: 0,
            speed_bps: 0,
            percent: 0.0,
            mirror_used: String::new(),
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ServerStateFile {
    pid: u32,
    /// AI03: Exact timezone-independent OS process start ID (`CreationTime` u64 on Windows;
    /// kernel `pbi_start_tvsec:pbi_start_tvusec` on macOS; `/proc/<pid>/stat` boot ticks on Linux).
    #[serde(default)]
    pid_start_id: String,
    port: u16,
    model_id: String,
    exe_path: String,
    backend: String,
    /// AI01: Per-deploy random Bearer token passed via `LLAMA_API_KEY` env var (never returned in status JSON!)
    #[serde(default)]
    api_token: String,
    /// AI04: `false` while process is spawning/loading/warming up, `true` once verified ready & warmed up.
    #[serde(default = "default_true")]
    ready: bool,
    started_at_ms: i64,
}

/// Captured managed endpoint/token info from a stopped server so callers can conditionally
/// disable matching `settings.ai` entries without touching external custom gateways (AI02).
#[derive(Debug, Clone)]
pub struct StoppedManagedEndpoint {
    pub endpoint_url: String,
    pub api_token: String,
    pub model_id: String,
    pub port: u16,
}

#[derive(Debug, Clone, Serialize)]
pub struct LocalAiStatus {
    pub hardware: LocalHardwareInfo,
    pub runtime_installed: bool,
    pub runtime_path: String,
    pub runtime_version: String,
    pub runtime_disk_bytes: u64,
    pub total_disk_bytes: u64,
    pub local_ai_dir: String,
    pub server_running: bool,
    pub server_healthy: bool,
    pub server_port: u16,
    pub server_endpoint: String,
    pub server_backend: String,
    pub active_model_id: String,
    pub models: Vec<LocalAiModelView>,
    pub task: LocalAiTaskProgress,
}

/// Active verified loopback endpoint + per-deploy Bearer token for internal quick-test.
#[derive(Debug, Clone)]
pub struct ActiveLocalAiConnection {
    pub endpoint_url: String,
    pub api_token: String,
    pub model_id: String,
    pub port: u16,
}

struct CancelControl {
    next_task_id: u64,
    active_task_id: u64,
    cancelled: bool,
    committing: bool,
}

struct TaskController {
    progress: Mutex<LocalAiTaskProgress>,
    cancel_ctrl: Mutex<CancelControl>,
    cancel_flag: Arc<AtomicBool>,
    cancel_notify: Arc<Notify>,
    busy_flag: AtomicBool,
}

fn controller() -> &'static TaskController {
    static CTRL: OnceLock<TaskController> = OnceLock::new();
    CTRL.get_or_init(|| TaskController {
        progress: Mutex::new(LocalAiTaskProgress::default()),
        cancel_ctrl: Mutex::new(CancelControl {
            next_task_id: 0,
            active_task_id: 0,
            cancelled: false,
            committing: false,
        }),
        cancel_flag: Arc::new(AtomicBool::new(false)),
        cancel_notify: Arc::new(Notify::new()),
        busy_flag: AtomicBool::new(false),
    })
}

/// AI06 + AI08: Public cross-process exclusive operation lock (`<data_dir>/local_ai/.op.lock`) + in-process
/// busy guard & per-task cancel scope so callers (Studio / FFI) hold the lock continuously across BOTH
/// local AI process mutation AND `settings.json` commit, and prep-phase cancels are NEVER cleared!
pub struct LocalAiOpLock {
    _file: File,
    task_id: u64,
}

impl LocalAiOpLock {
    pub fn try_acquire(data_dir: &Path) -> Result<Self, String> {
        let ctrl = controller();
        if ctrl
            .busy_flag
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("当前有本机 AI 下载或部署任务正在进行，请先取消或等待完成".into());
        }
        let root = local_ai_root(data_dir);
        if let Err(e) = fs::create_dir_all(&root) {
            ctrl.busy_flag.store(false, Ordering::SeqCst);
            return Err(format!("创建本机 AI 目录失败: {e}"));
        }
        let lock_path = root.join(".op.lock");
        let file = match OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .open(&lock_path)
        {
            Ok(f) => f,
            Err(e) => {
                ctrl.busy_flag.store(false, Ordering::SeqCst);
                return Err(format!("打开本机 AI 互斥锁失败: {e}"));
            }
        };
        if !try_lock_file_exclusive_nb(&file) {
            ctrl.busy_flag.store(false, Ordering::SeqCst);
            return Err("另一个星语设置窗口正在执行本机 AI 操作，请等待其完成后重试".into());
        }
        let task_id = {
            let mut cc = ctrl
                .cancel_ctrl
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            cc.next_task_id = cc.next_task_id.saturating_add(1).max(1);
            cc.active_task_id = cc.next_task_id;
            cc.cancelled = false;
            cc.committing = false;
            ctrl.cancel_flag.store(false, Ordering::SeqCst);
            cc.active_task_id
        };
        Ok(Self {
            _file: file,
            task_id,
        })
    }

    pub fn task_id(&self) -> u64 {
        self.task_id
    }

    /// AI08: Publishes task_id + busy state immediately upon lock acquisition BEFORE baseline prep
    /// so the Cancel button binds to this exact task from millisecond 0!
    pub fn begin_deploy_progress(&self, model_id: &str) {
        update_progress(|p| {
            p.task_id = self.task_id;
            p.phase = "downloading_runtime".into();
            p.busy = true;
            p.target_model_id = model_id.to_string();
            p.downloaded_bytes = 0;
            p.total_bytes = 0;
            p.speed_bps = 0;
            p.percent = 0.0;
            p.mirror_used.clear();
            p.message = "正在准备本机 AI 部署环境...".into();
        });
    }
}

impl Drop for LocalAiOpLock {
    fn drop(&mut self) {
        let ctrl = controller();
        if let Ok(mut cc) = ctrl.cancel_ctrl.lock() {
            if cc.active_task_id == self.task_id {
                cc.active_task_id = 0;
                cc.committing = false;
            }
        }
        if let Ok(mut p) = ctrl.progress.lock() {
            if p.task_id == self.task_id {
                p.task_id = 0;
                p.busy = false;
            }
        }
        unlock_file_exclusive(&self._file);
        ctrl.busy_flag.store(false, Ordering::SeqCst);
    }
}

#[cfg(target_os = "windows")]
fn try_lock_file_exclusive_nb(file: &File) -> bool {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    const LOCKFILE_FAIL_IMMEDIATELY: u32 = 0x00000001;
    const LOCKFILE_EXCLUSIVE_LOCK: u32 = 0x00000002;
    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: *mut c_void,
    }
    unsafe extern "system" {
        fn LockFileEx(
            h_file: *mut c_void,
            dw_flags: u32,
            dw_reserved: u32,
            n_low: u32,
            n_high: u32,
            lp_overlapped: *mut Overlapped,
        ) -> i32;
    }
    let mut ov = Overlapped {
        internal: 0,
        internal_high: 0,
        offset: 0,
        offset_high: 0,
        h_event: std::ptr::null_mut(),
    };
    unsafe {
        LockFileEx(
            file.as_raw_handle() as *mut c_void,
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            &mut ov,
        ) != 0
    }
}

#[cfg(target_os = "windows")]
fn unlock_file_exclusive(file: &File) {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: *mut c_void,
    }
    unsafe extern "system" {
        fn UnlockFileEx(
            h_file: *mut c_void,
            dw_reserved: u32,
            n_low: u32,
            n_high: u32,
            lp_overlapped: *mut Overlapped,
        ) -> i32;
    }
    let mut ov = Overlapped {
        internal: 0,
        internal_high: 0,
        offset: 0,
        offset_high: 0,
        h_event: std::ptr::null_mut(),
    };
    unsafe {
        let _ = UnlockFileEx(file.as_raw_handle() as *mut c_void, 0, 1, 0, &mut ov);
    }
}

#[cfg(unix)]
fn try_lock_file_exclusive_nb(file: &File) -> bool {
    use std::os::unix::io::AsRawFd;
    unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
}

#[cfg(unix)]
fn unlock_file_exclusive(file: &File) {
    use std::os::unix::io::AsRawFd;
    unsafe {
        let _ = libc::flock(file.as_raw_fd(), libc::LOCK_UN);
    }
}

#[cfg(target_os = "windows")]
fn lock_file_exclusive_blocking(file: &File) -> Result<(), String> {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    const LOCKFILE_EXCLUSIVE_LOCK: u32 = 0x00000002;
    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: *mut c_void,
    }
    unsafe extern "system" {
        fn LockFileEx(
            h_file: *mut c_void,
            dw_flags: u32,
            dw_reserved: u32,
            n_low: u32,
            n_high: u32,
            lp_overlapped: *mut Overlapped,
        ) -> i32;
    }
    let mut ov = Overlapped {
        internal: 0,
        internal_high: 0,
        offset: 0,
        offset_high: 0,
        h_event: std::ptr::null_mut(),
    };
    let ok = unsafe {
        LockFileEx(
            file.as_raw_handle() as *mut c_void,
            LOCKFILE_EXCLUSIVE_LOCK,
            0,
            1,
            0,
            &mut ov,
        ) != 0
    };
    if ok {
        Ok(())
    } else {
        Err("获取跨进程运行时互斥锁失败".into())
    }
}

#[cfg(unix)]
fn lock_file_exclusive_blocking(file: &File) -> Result<(), String> {
    use std::os::unix::io::AsRawFd;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
    if rc == 0 {
        Ok(())
    } else {
        Err("获取跨进程运行时互斥锁失败".into())
    }
}

/// N07: Cross-process blocking exclusive file lock used to serialize runtime extraction, verification, and uninstall.
pub(crate) struct BlockingDirLock {
    _file: File,
}

impl Drop for BlockingDirLock {
    fn drop(&mut self) {
        unlock_file_exclusive(&self._file);
    }
}

pub(crate) fn acquire_blocking_dir_lock(lock_path: &Path) -> Result<BlockingDirLock, String> {
    if let Some(parent) = lock_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建锁目录失败: {e}"))?;
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .open(lock_path)
        .map_err(|e| format!("打开跨进程运行时锁文件失败: {e}"))?;
    lock_file_exclusive_blocking(&file)?;
    Ok(BlockingDirLock { _file: file })
}

/// R301: Computes deterministic `rel_path -> sha256` manifest of every regular file in an extracted directory,
/// after verifying the directory tree contains no unsafe paths, symlinks escaping root, or special files.
pub(crate) fn collect_dir_file_sha256_map(
    root: &Path,
    cancel_flag: &AtomicBool,
) -> Result<std::collections::BTreeMap<PathBuf, String>, String> {
    verify_extracted_runtime_tree_safe(root, cancel_flag)?;
    let mut map = std::collections::BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if cancel_flag.load(Ordering::SeqCst) {
            return Err("用户已取消".into());
        }
        let rd = fs::read_dir(&dir).map_err(|e| format!("扫描目录失败: {e}"))?;
        for item in rd {
            let item = item.map_err(|e| format!("读取目录项失败: {e}"))?;
            let path = item.path();
            let md = fs::symlink_metadata(&path).map_err(|e| format!("读取元数据失败: {e}"))?;
            let ft = md.file_type();
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file() {
                let rel = path
                    .strip_prefix(root)
                    .map_err(|_| "计算相对路径失败".to_string())?
                    .to_path_buf();
                let digest = sha256_file(&path, cancel_flag)?;
                map.insert(rel, digest);
            } else if ft.is_symlink() {
                // Record symlink target text so any altered symlink fails manifest verification too
                let rel = path
                    .strip_prefix(root)
                    .map_err(|_| "计算相对路径失败".to_string())?
                    .to_path_buf();
                let target = fs::read_link(&path).map_err(|e| format!("读取符号链接失败: {e}"))?;
                map.insert(rel, format!("symlink:{}", target.to_string_lossy()));
            }
        }
    }
    Ok(map)
}

/// R301: Cryptographically verifies that `dest_dir` matches `expected` file-for-file (exact file set + SHA-256),
/// rejecting missing binaries, modified DLLs/executables, or injected rogue side-load files!
pub(crate) fn verify_dir_matches_manifest(
    dest_dir: &Path,
    expected: &std::collections::BTreeMap<PathBuf, String>,
    cancel_flag: &AtomicBool,
) -> Result<bool, String> {
    if !dest_dir.is_dir() {
        return Ok(false);
    }
    match collect_dir_file_sha256_map(dest_dir, cancel_flag) {
        Ok(actual) => Ok(actual == *expected),
        Err(e) if e.contains("取消") => Err(e),
        Err(_) => Ok(false),
    }
}

/// AI08: Task-scoped atomic cancel — refuses to cancel an unrelated task or one that has already
/// atomically entered the `committing` phase; immediately wakes all awaiting network/warmup futures!
pub fn cancel_current_task(expected_task_id: Option<u64>) -> bool {
    let c = controller();
    let accepted = {
        let mut cc = c.cancel_ctrl.lock().unwrap_or_else(|e| e.into_inner());
        if cc.active_task_id == 0 || cc.committing {
            false
        } else if let Some(tid) = expected_task_id {
            if tid != cc.active_task_id {
                false
            } else {
                cc.cancelled = true;
                c.cancel_flag.store(true, Ordering::SeqCst);
                true
            }
        } else {
            cc.cancelled = true;
            c.cancel_flag.store(true, Ordering::SeqCst);
            true
        }
    };
    if accepted {
        c.cancel_notify.notify_waiters();
        if let Ok(mut p) = c.progress.lock() {
            if p.busy {
                p.message = "正在取消任务...".into();
            }
        }
    }
    accepted
}

/// AI08: Races an async future against a wakeable `Notify` cancel signal with zero lost-wakeup window.
async fn race_cancel<T, Fut: Future<Output = T>>(
    cancel_flag: &AtomicBool,
    cancel_notify: &Notify,
    fut: Fut,
) -> Result<T, String> {
    let notified = cancel_notify.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    if cancel_flag.load(Ordering::SeqCst) {
        return Err("用户已取消".into());
    }
    tokio::select! {
        biased;
        _ = &mut notified => Err("用户已取消".into()),
        res = fut => Ok(res),
    }
}

fn update_progress<F: FnOnce(&mut LocalAiTaskProgress)>(f: F) {
    if let Ok(mut p) = controller().progress.lock() {
        f(&mut p);
    }
}

pub fn current_task_progress() -> LocalAiTaskProgress {
    controller()
        .progress
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

pub fn local_ai_root(data_dir: &Path) -> PathBuf {
    data_dir.join("local_ai")
}

pub(crate) fn runtime_dir(data_dir: &Path) -> PathBuf {
    local_ai_root(data_dir)
        .join("runtime")
        .join(LLAMA_CPP_RELEASE_TAG)
}

pub(crate) fn runtime_archive_path(data_dir: &Path, rt_spec: &RuntimeArtifactSpec) -> PathBuf {
    local_ai_root(data_dir)
        .join("runtime")
        .join("archives")
        .join(rt_spec.archive_name)
}

fn models_dir(data_dir: &Path) -> PathBuf {
    local_ai_root(data_dir).join("models")
}

pub fn model_file_path(data_dir: &Path, spec: &LocalAiModelSpec) -> PathBuf {
    models_dir(data_dir).join(spec.filename)
}

pub fn is_runtime_installed(data_dir: &Path) -> bool {
    locate_llama_server(data_dir).is_some()
}

fn dir_has_non_temp_file(root: &Path) -> bool {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_file() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if !name.ends_with(".part") && !name.ends_with(".tmp") && !name.ends_with(".lock") {
                    return true;
                }
            } else if p.is_dir() {
                stack.push(p);
            }
        }
    }
    false
}

/// UP02 + UP03: Inspects on-disk Local AI runtime install traces strictly matching recognizable
/// backend specs (exact archive/dir or backend-identifiable legacy archive names, ignoring `.part`/`.tmp`).
/// Never infers a Vulkan install from unknown/CPU/partial files!
pub fn detect_installed_runtime_specs_for_repair(
    data_dir: &Path,
    _prefer_cpu: bool,
) -> Vec<RuntimeArtifactSpec> {
    let mut specs: Vec<RuntimeArtifactSpec> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let archives_dir = local_ai_root(data_dir).join("runtime").join("archives");
    let archive_names: Vec<String> = fs::read_dir(&archives_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().to_string_lossy().to_ascii_lowercase())
        .filter(|n| !n.ends_with(".part") && !n.ends_with(".tmp"))
        .collect();
    for cpu in [false, true] {
        if let Some(rt_spec) = resolve_runtime_spec(cpu) {
            if !seen.insert(rt_spec.id) {
                continue;
            }
            let arch = runtime_archive_path(data_dir, &rt_spec);
            let dir = verified_runtime_subdir(data_dir, &rt_spec);
            let legacy_archive_match = archive_names
                .iter()
                .any(|n| n.contains(rt_spec.id));
            if arch.is_file()
                || (dir.is_dir() && dir_has_non_temp_file(&dir))
                || legacy_archive_match
            {
                specs.push(rt_spec);
            }
        }
    }
    specs
}

/// UP03: Independently repairs installed Local AI runtime trace(s) even when 0 GGUF models remain on disk.
pub async fn repair_installed_runtimes_only_async(
    data_dir: &Path,
    gpu_mode: &str,
) -> Result<bool, String> {
    let _lock = LocalAiOpLock::try_acquire(data_dir)?;
    let ctrl = controller();
    let cancel_flag = Arc::clone(&ctrl.cancel_flag);
    let cancel_notify = Arc::clone(&ctrl.cancel_notify);
    let prefer_cpu = gpu_mode.eq_ignore_ascii_case("cpu");
    let traced_specs = detect_installed_runtime_specs_for_repair(data_dir, prefer_cpu);
    let mut repaired = false;
    for rt_spec in traced_specs {
        if is_specific_runtime_ready(data_dir, &rt_spec) {
            continue;
        }
        let archive_path = runtime_archive_path(data_dir, &rt_spec);
        let urls = vec![("GitHub 官方", rt_spec.url.to_string())];
        download_resumable_verified_async(
            &urls,
            &archive_path,
            rt_spec.size_bytes,
            rt_spec.sha256,
            "downloading_runtime",
            rt_spec.label,
            &cancel_flag,
            &cancel_notify,
        )
        .await?;
        let rt_d = verified_runtime_subdir(data_dir, &rt_spec);
        let cf = Arc::clone(&cancel_flag);
        let rt_spec_c = rt_spec;
        tokio::task::spawn_blocking(move || {
            extract_runtime_archive_safe(&archive_path, &rt_d, &rt_spec_c, &cf)
        })
        .await
        .map_err(|e| format!("解压推理引擎线程异常: {e}"))??;
        repaired = true;
    }
    Ok(repaired)
}

pub fn is_specific_runtime_ready(data_dir: &Path, rt_spec: &RuntimeArtifactSpec) -> bool {
    let no_cancel = AtomicBool::new(false);
    let arch = runtime_archive_path(data_dir, rt_spec);
    let dir = verified_runtime_subdir(data_dir, rt_spec);
    if fs::metadata(&arch).map(|m| m.len()).unwrap_or(0) != rt_spec.size_bytes
        || find_llama_server_in_dir(&dir).is_none()
        || !sha256_file(&arch, &no_cancel)
            .map(|h| h.eq_ignore_ascii_case(rt_spec.sha256))
            .unwrap_or(false)
    {
        return false;
    }
    let Ok(manifest) = compute_expected_manifest_from_llama_archive(&arch, rt_spec, &no_cancel)
    else {
        return false;
    };
    verify_dir_matches_manifest(&dir, &manifest, &no_cancel).unwrap_or(false)
}

/// UP02 + UP03: Returns true if zero Local AI runtime traces exist (intentionally uninstalled) OR
/// every traced backend on disk passes full archive SHA-256 + extracted manifest verification.
pub fn installed_local_ai_runtimes_ready(data_dir: &Path, prefer_cpu: bool) -> bool {
    let traced = detect_installed_runtime_specs_for_repair(data_dir, prefer_cpu);
    if traced.is_empty() {
        return true;
    }
    traced
        .iter()
        .all(|spec| is_specific_runtime_ready(data_dir, spec))
}

/// UP05 / B03: Verifies Local AI's installed runtime for the active `prefer_cpu` mode against
/// BOTH archive SHA-256 and the complete extracted file-set manifest (or trusted Homebrew binary).
pub fn is_local_ai_runtime_ready_for_gpu_mode(data_dir: &Path, prefer_cpu: bool) -> bool {
    if let Some(rt_spec) = resolve_runtime_spec(prefer_cpu) {
        return is_specific_runtime_ready(data_dir, &rt_spec);
    }
    locate_trusted_external_llama_server().is_some()
}

/// UP01 / UP02 / UP03 / UP05 / B03 / WIN03: Artifact-only verification & repair for an installed
/// Local AI GGUF model (and ONLY runtime backend(s) with existing install traces on disk).
/// NEVER resurrects a model deleted mid-sweep, and NEVER stops, cold-spawns, or rotates `llama-server`!
pub async fn repair_local_ai_files_only_async(
    data_dir: &Path,
    model_id: &str,
    mirror_mode: &str,
    gpu_mode: &str,
    repair_runtime_if_present: bool,
) -> Result<bool, String> {
    let spec = find_model_spec(model_id).ok_or_else(|| format!("未知模型 ID: {model_id}"))?;
    let _lock = LocalAiOpLock::try_acquire(data_dir)?;
    let ctrl = controller();
    let cancel_flag = Arc::clone(&ctrl.cancel_flag);
    let cancel_notify = Arc::clone(&ctrl.cancel_notify);
    let prefer_cpu = gpu_mode.eq_ignore_ascii_case("cpu");
    let mut repaired = false;

    // 1. Verify & repair GGUF weight file on disk (never launches llama-server)
    let model_path = models_dir(data_dir).join(spec.filename);
    // UP01: Re-check under lock so a model deleted concurrently is NEVER resurrected!
    if !model_path.is_file() {
        return Ok(false);
    }
    let model_ok = fs::metadata(&model_path).map(|m| m.len()).unwrap_or(0) == spec.size_bytes
        && sha256_file(&model_path, &cancel_flag)
            .map(|h| h.eq_ignore_ascii_case(spec.sha256))
            .unwrap_or(false);
    if !model_ok {
        let mirror_url = format!(
            "https://hf-mirror.com/{}/resolve/main/{}",
            spec.repo, spec.filename
        );
        let hf_url = format!(
            "https://huggingface.co/{}/resolve/main/{}",
            spec.repo, spec.filename
        );
        let urls: Vec<(&str, String)> =
            if mirror_mode.eq_ignore_ascii_case("hf") || mirror_mode.eq_ignore_ascii_case("official")
            {
                vec![
                    ("HuggingFace 官方", hf_url),
                    ("中国加速镜像 (hf-mirror)", mirror_url),
                ]
            } else {
                vec![
                    ("中国加速镜像 (hf-mirror)", mirror_url),
                    ("HuggingFace 官方", hf_url),
                ]
            };
        download_resumable_verified_async(
            &urls,
            &model_path,
            spec.size_bytes,
            spec.sha256,
            "downloading_model",
            spec.name,
            &cancel_flag,
            &cancel_notify,
        )
        .await?;
        repaired = true;
    }

    // 2. UP02 + UP03: Repair ONLY runtime backend(s) already present on disk (supports damaged CPU or Vulkan
    // installs without downloading a different backend or reinstalling an intentionally uninstalled runtime!)
    if repair_runtime_if_present {
        let traced_specs = detect_installed_runtime_specs_for_repair(data_dir, prefer_cpu);
        for rt_spec in traced_specs {
            if is_specific_runtime_ready(data_dir, &rt_spec) {
                continue;
            }
            let archive_path = runtime_archive_path(data_dir, &rt_spec);
            let urls = vec![("GitHub 官方", rt_spec.url.to_string())];
            download_resumable_verified_async(
                &urls,
                &archive_path,
                rt_spec.size_bytes,
                rt_spec.sha256,
                "downloading_runtime",
                rt_spec.label,
                &cancel_flag,
                &cancel_notify,
            )
            .await?;
            let rt_d = verified_runtime_subdir(data_dir, &rt_spec);
            let cf = Arc::clone(&cancel_flag);
            let rt_spec_c = rt_spec;
            tokio::task::spawn_blocking(move || {
                extract_runtime_archive_safe(&archive_path, &rt_d, &rt_spec_c, &cf)
            })
            .await
            .map_err(|e| format!("解压推理引擎线程异常: {e}"))??;
            repaired = true;
        }
    }

    Ok(repaired)
}

fn server_state_path(data_dir: &Path) -> PathBuf {
    local_ai_root(data_dir).join("server.json")
}

fn server_log_path(data_dir: &Path) -> PathBuf {
    local_ai_root(data_dir).join("server.log")
}

fn generate_local_api_token() -> Result<String, String> {
    let rng = SystemRandom::new();
    let mut bytes = [0u8; 32];
    rng.fill(&mut bytes)
        .map_err(|_| "生成本机 AI 随机认证令牌失败".to_string())?;
    let mut hex = String::with_capacity(9 + 64);
    hex.push_str("xy_local_");
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{:02x}", b);
    }
    Ok(hex)
}

fn allocate_loopback_port() -> Result<u16, String> {
    if let Ok(listener) = TcpListener::bind(("127.0.0.1", LOCAL_AI_DEFAULT_PORT)) {
        let port = listener
            .local_addr()
            .map(|a| a.port())
            .unwrap_or(LOCAL_AI_DEFAULT_PORT);
        drop(listener);
        return Ok(port);
    }
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| format!("无法在本机回环地址分配空闲端口: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("读取分配端口失败: {e}"))?
        .port();
    drop(listener);
    Ok(port)
}

fn find_llama_server_in_dir(dir: &Path) -> Option<PathBuf> {
    if !dir.is_dir() {
        return None;
    }
    #[cfg(target_os = "windows")]
    let target_name = "llama-server.exe";
    #[cfg(not(target_os = "windows"))]
    let target_name = "llama-server";

    let direct = dir.join(target_name);
    if direct.is_file() {
        return Some(direct);
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                let c1 = p.join(target_name);
                if c1.is_file() {
                    return Some(c1);
                }
                if let Ok(sub) = fs::read_dir(&p) {
                    for s in sub.flatten() {
                        let sp = s.path();
                        if sp.is_dir() {
                            let c2 = sp.join(target_name);
                            if c2.is_file() {
                                return Some(c2);
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

/// AI01: Locates ONLY a verified system Homebrew `llama-server` on Intel macOS (`x86_64`),
/// strictly forbidding execution of untrusted binaries in writable user data directories on platforms
/// without a compile-time SHA-256-pinned official runtime archive!
fn locate_trusted_external_llama_server() -> Option<PathBuf> {
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        for cand in [
            "/usr/local/bin/llama-server",
            "/opt/homebrew/bin/llama-server",
        ] {
            let p = PathBuf::from(cand);
            if !p.is_file() {
                continue;
            }
            if let Ok(canon) = fs::canonicalize(&p) {
                let s = canon.to_string_lossy();
                if s.starts_with("/usr/local/") || s.starts_with("/opt/homebrew/") {
                    return Some(canon);
                }
            }
        }
    }
    None
}

/// A21: Verify at the OS kernel level that `127.0.0.1:<port>` (or `0.0.0.0:<port>`) is currently
/// bound in LISTEN state by `expected_pid` BEFORE ever transmitting a Bearer token or audio!
pub(crate) fn verify_loopback_port_owned_by_pid(port: u16, expected_pid: u32) -> bool {
    if port == 0 || expected_pid == 0 {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        #[repr(C)]
        struct MibTcpRowOwnerPid {
            dw_state: u32,
            dw_local_addr: u32,
            dw_local_port: u32,
            dw_remote_addr: u32,
            dw_remote_port: u32,
            dw_owning_pid: u32,
        }
        const AF_INET: u32 = 2;
        const TCP_TABLE_OWNER_PID_LISTENER: u32 = 3;
        const MIB_TCP_STATE_LISTEN: u32 = 2;
        const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
        const NO_ERROR: u32 = 0;

        #[link(name = "iphlpapi")]
        unsafe extern "system" {
            fn GetExtendedTcpTable(
                p_tcp_table: *mut u8,
                pdw_size: *mut u32,
                b_order: i32,
                ul_af: u32,
                table_class: u32,
                reserved: u32,
            ) -> u32;
        }

        let mut size: u32 = 0;
        let rc0 = unsafe {
            GetExtendedTcpTable(
                std::ptr::null_mut(),
                &mut size,
                0,
                AF_INET,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if rc0 != ERROR_INSUFFICIENT_BUFFER || size < 4 || size > 16 * 1024 * 1024 {
            return false;
        }
        let mut buf = vec![0u8; size as usize + 1024];
        let mut cap = buf.len() as u32;
        let rc = unsafe {
            GetExtendedTcpTable(
                buf.as_mut_ptr(),
                &mut cap,
                0,
                AF_INET,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if rc != NO_ERROR || (cap as usize) < 4 {
            return false;
        }
        let count = u32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
        let row_sz = std::mem::size_of::<MibTcpRowOwnerPid>();
        let max_rows = (cap as usize - 4) / row_sz;
        let n = count.min(max_rows);
        for i in 0..n {
            let off = 4 + i * row_sz;
            let row = unsafe {
                std::ptr::read_unaligned(buf.as_ptr().add(off) as *const MibTcpRowOwnerPid)
            };
            let local_port = u16::from_be((row.dw_local_port & 0xFFFF) as u16);
            let local_ip = row.dw_local_addr.to_ne_bytes();
            let is_loopback_or_any =
                local_ip == [127, 0, 0, 1] || local_ip == [0, 0, 0, 0];
            if row.dw_state == MIB_TCP_STATE_LISTEN
                && local_port == port
                && is_loopback_or_any
                && row.dw_owning_pid == expected_pid
            {
                return true;
            }
        }
        return false;
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = Command::new("/usr/sbin/lsof")
            .args([
                "-nP",
                &format!("-iTCP:{port}"),
                "-sTCP:LISTEN",
                "-Fp",
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        {
            if out.status.success() {
                let want = format!("p{expected_pid}");
                return String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .any(|l| l.trim() == want);
            }
        }
        return false;
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        false
    }
}

/// N07 + A28: Hash-addressed runtime directory for Local AI.
pub(crate) fn verified_runtime_subdir(data_dir: &Path, rt_spec: &RuntimeArtifactSpec) -> PathBuf {
    let prefix: String = rt_spec.sha256.chars().take(16).collect();
    runtime_dir(data_dir).join(format!("llama-{prefix}"))
}

/// N07: Isolated Voice GGUF runtime archive path under `voice_asr/runtime/llama_archives/`
/// so uninstalling Local AI runtime NEVER deletes Voice GGUF's runtime!
pub(crate) fn voice_llama_archive_path(data_dir: &Path, rt_spec: &RuntimeArtifactSpec) -> PathBuf {
    data_dir
        .join("voice_asr")
        .join("runtime")
        .join("llama_archives")
        .join(rt_spec.archive_name)
}

/// N07: Isolated Voice GGUF extracted runtime dir under `voice_asr/runtime/llama-<sha16>`.
pub(crate) fn voice_llama_runtime_subdir(data_dir: &Path, rt_spec: &RuntimeArtifactSpec) -> PathBuf {
    let prefix: String = rt_spec.sha256.chars().take(16).collect();
    data_dir
        .join("voice_asr")
        .join("runtime")
        .join(format!("llama-{prefix}"))
}

/// N07 + R301: If Local AI already has the exact compile-time SHA-256-verified runtime archive on disk,
/// copies it into Voice's isolated archive path so Voice never shares `local_ai/runtime/` and avoids re-downloading.
pub(crate) fn sync_voice_llama_archive_from_local_ai(
    data_dir: &Path,
    rt_spec: &RuntimeArtifactSpec,
    cancel_flag: &AtomicBool,
) -> Result<bool, String> {
    let voice_arch = voice_llama_archive_path(data_dir, rt_spec);
    if fs::metadata(&voice_arch).map(|m| m.len()).unwrap_or(0) == rt_spec.size_bytes
        && sha256_file(&voice_arch, cancel_flag)
            .map(|h| h.eq_ignore_ascii_case(rt_spec.sha256))
            .unwrap_or(false)
    {
        return Ok(true);
    }
    let local_arch = runtime_archive_path(data_dir, rt_spec);
    if fs::metadata(&local_arch).map(|m| m.len()).unwrap_or(0) == rt_spec.size_bytes
        && sha256_file(&local_arch, cancel_flag)
            .map(|h| h.eq_ignore_ascii_case(rt_spec.sha256))
            .unwrap_or(false)
    {
        if let Some(parent) = voice_arch.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建语音引擎归档目录失败: {e}"))?;
        }
        let tmp = voice_arch.with_extension(format!("copy.{}", uuid::Uuid::new_v4().simple()));
        fs::copy(&local_arch, &tmp).map_err(|e| format!("复用本机 AI 引擎归档失败: {e}"))?;
        if voice_arch.exists() {
            let _ = fs::remove_file(&voice_arch);
        }
        fs::rename(&tmp, &voice_arch).map_err(|e| format!("落盘语音引擎归档失败: {e}"))?;
        return Ok(true);
    }
    Ok(false)
}

/// A28 + N07 + R301 + N13: Verifies Voice's isolated `llama-server` archive SHA-256 AND full extracted
/// file-set manifest under cross-process blocking lock before returning the executable path!
pub(crate) fn ensure_verified_llama_server_for_voice(
    data_dir: &Path,
    prefer_cpu: bool,
    cancel_flag: &AtomicBool,
) -> Result<PathBuf, String> {
    if let Some(rt_spec) = resolve_runtime_spec(prefer_cpu) {
        let lock_path = data_dir.join("voice_asr").join(".llama_rt.lock");
        let _lock = acquire_blocking_dir_lock(&lock_path)?;
        let _ = sync_voice_llama_archive_from_local_ai(data_dir, &rt_spec, cancel_flag)?;
        let arch = voice_llama_archive_path(data_dir, &rt_spec);
        if !arch.is_file() {
            return Err(if prefer_cpu {
                "未找到已校验的 CPU 版 llama.cpp 推理引擎归档，请在「语音输入」中点击「重新校验/部署」或切换回自动/GPU 模式".into()
            } else {
                "未找到已校验的 llama.cpp 推理引擎归档，请先在「语音输入」中点击一键部署".into()
            });
        }
        let target_dir = voice_llama_runtime_subdir(data_dir, &rt_spec);
        return extract_runtime_archive_safe_locked(&arch, &target_dir, &rt_spec, cancel_flag);
    }
    locate_trusted_external_llama_server().ok_or_else(|| {
        "未找到受信任的 Homebrew llama-server，请先安装或改选 ONNX 语音档位".to_string()
    })
}

/// R301 + N22: In-process RAM cache of exact `rel_path -> sha256` manifests keyed by compile-time-pinned
/// archive SHA-256 (computed ONLY from verified archives, NEVER trusted from writable disk files!).
pub(crate) fn runtime_manifest_cache()
-> &'static Mutex<std::collections::HashMap<String, std::collections::BTreeMap<PathBuf, String>>> {
    static CACHE: OnceLock<
        Mutex<std::collections::HashMap<String, std::collections::BTreeMap<PathBuf, String>>>,
    > = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

fn compute_expected_manifest_from_llama_archive(
    archive_path: &Path,
    rt_spec: &RuntimeArtifactSpec,
    cancel_flag: &AtomicBool,
) -> Result<std::collections::BTreeMap<PathBuf, String>, String> {
    if let Ok(g) = runtime_manifest_cache().lock() {
        if let Some(m) = g.get(rt_spec.sha256) {
            return Ok(m.clone());
        }
    }
    let md = fs::metadata(archive_path)
        .map_err(|e| format!("读取推理引擎归档失败: {e}"))?;
    if md.len() != rt_spec.size_bytes {
        return Err("推理引擎归档长度不匹配".into());
    }
    if !sha256_file(archive_path, cancel_flag)?.eq_ignore_ascii_case(rt_spec.sha256) {
        return Err("推理引擎归档 SHA-256 不匹配".into());
    }
    #[cfg(target_os = "windows")]
    let tar_exe = {
        let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
        let p = PathBuf::from(sys).join("System32").join("tar.exe");
        if p.is_file() { p } else { PathBuf::from("tar.exe") }
    };
    #[cfg(not(target_os = "windows"))]
    let tar_exe = PathBuf::from("/usr/bin/tar");

    let staging = std::env::temp_dir().join(format!(
        "xy_llama_mf_{}_{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    struct CleanTmp(PathBuf);
    impl Drop for CleanTmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let _clean = CleanTmp(staging.clone());
    let mut ex_cmd = Command::new(&tar_exe);
    ex_cmd.arg("-xf").arg(archive_path).arg("-C").arg(&staging);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        ex_cmd.creation_flags(0x08000000);
    }
    let ex_out = ex_cmd.output().map_err(|e| e.to_string())?;
    if !ex_out.status.success() {
        return Err("解压检验归档失败".into());
    }
    let manifest = collect_dir_file_sha256_map(&staging, cancel_flag)?;
    if let Ok(mut g) = runtime_manifest_cache().lock() {
        g.insert(rt_spec.sha256.to_string(), manifest.clone());
    }
    Ok(manifest)
}

/// R301 + N22: Strictly verifies Voice's isolated llama-server runtime for the ACTIVE backend (`prefer_cpu`)
/// against BOTH archive SHA-256 AND the complete extracted file-set manifest (or trusted Homebrew on Intel Mac)!
pub(crate) fn is_voice_llama_runtime_ready(data_dir: &Path, prefer_cpu: bool) -> bool {
    if let Some(rt_spec) = resolve_runtime_spec(prefer_cpu) {
        let no_cancel = AtomicBool::new(false);
        let arch = voice_llama_archive_path(data_dir, &rt_spec);
        let dir = voice_llama_runtime_subdir(data_dir, &rt_spec);
        if fs::metadata(&arch).map(|m| m.len()).unwrap_or(0) != rt_spec.size_bytes
            || find_llama_server_in_dir(&dir).is_none()
            || !sha256_file(&arch, &no_cancel)
                .map(|h| h.eq_ignore_ascii_case(rt_spec.sha256))
                .unwrap_or(false)
        {
            return false;
        }
        let Ok(manifest) = compute_expected_manifest_from_llama_archive(&arch, &rt_spec, &no_cancel)
        else {
            return false;
        };
        return verify_dir_matches_manifest(&dir, &manifest, &no_cancel).unwrap_or(false);
    }
    locate_trusted_external_llama_server().is_some()
}

/// Locates ONLY an actually extracted/installed executable `llama-server` binary inside verified
/// hash-addressed subdirs whose pinned archive SHA-256 still verifies (or Homebrew on Intel Mac).
pub(crate) fn locate_extracted_llama_server(data_dir: &Path) -> Option<PathBuf> {
    if resolve_runtime_spec(false).is_some() || resolve_runtime_spec(true).is_some() {
        let no_cancel = AtomicBool::new(false);
        for cpu in [false, true] {
            if let Some(rt_spec) = resolve_runtime_spec(cpu) {
                let arch = runtime_archive_path(data_dir, &rt_spec);
                let d = verified_runtime_subdir(data_dir, &rt_spec);
                if fs::metadata(&arch).map(|m| m.len()).unwrap_or(0) == rt_spec.size_bytes
                    && sha256_file(&arch, &no_cancel)
                        .map(|h| h.eq_ignore_ascii_case(rt_spec.sha256))
                        .unwrap_or(false)
                {
                    if let Some(bin) = find_llama_server_in_dir(&d) {
                        return Some(bin);
                    }
                }
            }
        }
        return None;
    }
    locate_trusted_external_llama_server()
}

/// Read-only runtime presence check for Local AI UI display (checks actual SHA-256 of pinned archive
/// or verified Homebrew binary on Intel Mac).
pub fn locate_llama_server(data_dir: &Path) -> Option<PathBuf> {
    if let Some(bin) = locate_extracted_llama_server(data_dir) {
        return Some(bin);
    }
    if resolve_runtime_spec(false).is_some() || resolve_runtime_spec(true).is_some() {
        let no_cancel = AtomicBool::new(false);
        for cpu in [false, true] {
            if let Some(rt_spec) = resolve_runtime_spec(cpu) {
                let arch = runtime_archive_path(data_dir, &rt_spec);
                if fs::metadata(&arch).map(|m| m.len()).unwrap_or(0) == rt_spec.size_bytes
                    && sha256_file(&arch, &no_cancel)
                        .map(|h| h.eq_ignore_ascii_case(rt_spec.sha256))
                        .unwrap_or(false)
                {
                    return Some(arch);
                }
            }
        }
        return None;
    }
    locate_trusted_external_llama_server()
}

fn verify_extracted_runtime_tree_safe(
    root: &Path,
    cancel_flag: &AtomicBool,
) -> Result<(), String> {
    let mut stack = vec![root.to_path_buf()];
    let canonical_root =
        fs::canonicalize(root).map_err(|e| format!("解析引擎根目录失败: {e}"))?;
    while let Some(dir) = stack.pop() {
        if cancel_flag.load(Ordering::SeqCst) {
            return Err("用户已取消".into());
        }
        let rd = fs::read_dir(&dir).map_err(|e| format!("扫描推理引擎目录失败: {e}"))?;
        for item in rd {
            let item = item.map_err(|e| format!("读取推理引擎条目失败: {e}"))?;
            let path = item.path();
            let rel = path
                .strip_prefix(root)
                .map_err(|_| "计算推理引擎相对路径失败".to_string())?;
            let rel_str = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join("/");
            if !is_safe_archive_entry(&rel_str) {
                return Err(format!("推理引擎目录包含非法路径条目 `{rel_str}`"));
            }
            let md = fs::symlink_metadata(&path)
                .map_err(|e| format!("读取条目元数据失败 `{rel_str}`: {e}"))?;
            let ft = md.file_type();
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_symlink() {
                let target = fs::read_link(&path)
                    .map_err(|e| format!("读取符号链接失败 `{rel_str}`: {e}"))?;
                let target_str = target.to_string_lossy().to_string();
                if target.is_absolute() || !is_safe_archive_entry(&target_str) {
                    return Err(format!(
                        "安全拦截：推理引擎包含越界符号链接 `{rel_str}` -> `{target_str}`"
                    ));
                }
                let canonical_target = fs::canonicalize(&path)
                    .map_err(|e| format!("解析符号链接目标失败 `{rel_str}`: {e}"))?;
                if !canonical_target.starts_with(&canonical_root) {
                    return Err(format!("安全拦截：符号链接 `{rel_str}` 指向目录外部"));
                }
            } else if !ft.is_file() {
                return Err(format!("推理引擎目录包含不受支持的特殊文件 `{rel_str}`"));
            }
        }
    }
    Ok(())
}

fn dir_size_bytes(path: &Path) -> u64 {
    if !path.exists() {
        return 0;
    }
    if path.is_file() {
        return fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    }
    let mut sum = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(cur) = stack.pop() {
        if let Ok(rd) = fs::read_dir(&cur) {
            for entry in rd.flatten() {
                let p = entry.path();
                if let Ok(md) = entry.metadata() {
                    if md.is_dir() {
                        stack.push(p);
                    } else {
                        sum = sum.saturating_add(md.len());
                    }
                }
            }
        }
    }
    sum
}

/// Cached hardware detection (RAM, GPU, VRAM, recommended model).
pub fn detect_local_hardware() -> LocalHardwareInfo {
    static HW: OnceLock<LocalHardwareInfo> = OnceLock::new();
    HW.get_or_init(detect_local_hardware_uncached).clone()
}

fn detect_local_hardware_uncached() -> LocalHardwareInfo {
    let os = std::env::consts::OS.to_string();
    let arch = std::env::consts::ARCH.to_string();
    let total_ram_gb = detect_total_ram_gb();
    let (gpu_name, gpu_vram_gb, has_gpu_accel) = detect_gpu_info(total_ram_gb);

    let (runtime_supported, runtime_note) = if resolve_runtime_spec(false).is_some() {
        #[cfg(target_os = "windows")]
        {
            (
                true,
                if has_gpu_accel {
                    "内置一键下载官方 llama.cpp Vulkan 引擎（约 30 MB，自动启用显卡加速，异常时自动回退 CPU）"
                        .to_string()
                } else {
                    "内置一键下载官方 llama.cpp 引擎（纯 CPU 运行模式，推荐 0.8B / 2B 轻量模型）"
                        .to_string()
                },
            )
        }
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            (
                true,
                "内置一键下载官方 Apple Silicon Metal 加速引擎（17.2 MB），原生调用统一内存 GPU"
                    .to_string(),
            )
        }
        #[cfg(not(any(
            target_os = "windows",
            all(target_os = "macos", target_arch = "aarch64")
        )))]
        {
            (true, "支持内置一键部署本机 AI 引擎".to_string())
        }
    } else {
        #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
        {
            let has_brew = locate_trusted_external_llama_server().is_some();
            if has_brew {
                (
                    true,
                    "已检测到本机 Homebrew llama-server，可直接一键下载模型并部署".to_string(),
                )
            } else {
                (
                    false,
                    "Intel Mac 请先在终端运行 `brew install llama.cpp` 安装推理引擎，随后即可在本页一键下载并部署模型".to_string(),
                )
            }
        }
        #[cfg(not(all(target_os = "macos", target_arch = "x86_64")))]
        {
            (
                false,
                "当前平台暂不支持一键部署本机桌面推理引擎，可通过下方自定义网关连接电脑局域网或自建 AI 服务".to_string(),
            )
        }
    };

    let recommended_model_id =
        recommend_model_for_hardware(total_ram_gb, gpu_vram_gb, has_gpu_accel);

    LocalHardwareInfo {
        os,
        arch,
        total_ram_gb,
        gpu_name,
        gpu_vram_gb,
        has_gpu_accel,
        runtime_supported,
        runtime_note,
        recommended_model_id,
    }
}

pub fn recommend_model_for_hardware(
    total_ram_gb: f64,
    gpu_vram_gb: f64,
    has_gpu_accel: bool,
) -> String {
    if has_gpu_accel && gpu_vram_gb >= 4.0 && total_ram_gb >= 12.0 {
        "transliteration-3.4-4b".to_string()
    } else if (has_gpu_accel && gpu_vram_gb >= 2.0) || total_ram_gb >= 12.0 {
        "transliteration-3.0-2b".to_string()
    } else {
        "transliteration-3.0-0.8b".to_string()
    }
}

pub fn classify_model_fit(
    hw: &LocalHardwareInfo,
    spec: &LocalAiModelSpec,
) -> (&'static str, &'static str) {
    if spec.id == hw.recommended_model_id {
        return ("recommended", "最适配本机 · 推荐");
    }
    let ram_ok = hw.total_ram_gb + 0.5 >= spec.min_system_ram_gb as f64;
    let vram_ok = if spec.min_vram_gb <= 0.1 {
        true
    } else {
        hw.has_gpu_accel && hw.gpu_vram_gb + 0.3 >= spec.min_vram_gb as f64
    };

    if ram_ok && vram_ok {
        if spec.min_vram_gb >= 8.0 {
            ("supported", "旗舰适配 · 流畅")
        } else {
            ("supported", "本机流畅")
        }
    } else if spec.cpu_friendly && hw.total_ram_gb >= (spec.runtime_ram_rec_gb as f64 + 3.0) {
        ("supported", "CPU 可流畅运行")
    } else if hw.total_ram_gb >= (spec.runtime_ram_rec_gb as f64 + 4.0) {
        ("tight", "无足额独显 · CPU 较慢")
    } else {
        ("insufficient", "显存或内存不足")
    }
}

#[cfg(target_os = "windows")]
fn detect_total_ram_gb() -> f64 {
    #[repr(C)]
    struct MemoryStatusEx {
        dw_length: u32,
        dw_memory_load: u32,
        ull_total_phys: u64,
        ull_avail_phys: u64,
        ull_total_page_file: u64,
        ull_avail_page_file: u64,
        ull_total_virtual: u64,
        ull_avail_virtual: u64,
        ull_avail_extended_virtual: u64,
    }
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
    }
    let mut ms = MemoryStatusEx {
        dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
        dw_memory_load: 0,
        ull_total_phys: 0,
        ull_avail_phys: 0,
        ull_total_page_file: 0,
        ull_avail_page_file: 0,
        ull_total_virtual: 0,
        ull_avail_virtual: 0,
        ull_avail_extended_virtual: 0,
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut ms) };
    if ok != 0 && ms.ull_total_phys > 0 {
        ((ms.ull_total_phys as f64 / (1024.0 * 1024.0 * 1024.0)) * 10.0).round() / 10.0
    } else {
        16.0
    }
}

#[cfg(target_os = "macos")]
fn detect_total_ram_gb() -> f64 {
    let out = Command::new("/usr/sbin/sysctl")
        .args(["-n", "hw.memsize"])
        .output();
    if let Ok(o) = out {
        if let Ok(s) = String::from_utf8(o.stdout) {
            if let Ok(bytes) = s.trim().parse::<u64>() {
                return ((bytes as f64 / (1024.0 * 1024.0 * 1024.0)) * 10.0).round() / 10.0;
            }
        }
    }
    16.0
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn detect_total_ram_gb() -> f64 {
    16.0
}

#[cfg(target_os = "windows")]
fn detect_gpu_info(_total_ram_gb: f64) -> (String, f64, bool) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;

    if let Ok(out) = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,memory.total",
            "--format=csv,noheader,nounits",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        if out.status.success() {
            let txt = String::from_utf8_lossy(&out.stdout);
            let mut best_name = String::new();
            let mut best_gb = 0.0f64;
            for line in txt.lines() {
                let mut parts = line.split(',');
                if let (Some(name), Some(mib_s)) = (parts.next(), parts.next()) {
                    if let Ok(mib) = mib_s.trim().parse::<f64>() {
                        let gb = ((mib / 1024.0) * 10.0).round() / 10.0;
                        if gb > best_gb {
                            best_gb = gb;
                            best_name = name.trim().to_string();
                        }
                    }
                }
            }
            if !best_name.is_empty() && best_gb > 0.0 {
                return (best_name, best_gb, true);
            }
        }
    }

    let ps_cmd = r#"
$bestName = ""; $bestBytes = [uint64]0;
Get-ItemProperty -Path 'HKLM:\SYSTEM\ControlSet001\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0*' -ErrorAction SilentlyContinue | ForEach-Object {
  $n = $_.DriverDesc
  $q = $_.'HardwareInformation.qwMemorySize'
  if (-not $q) { $q = $_.'HardwareInformation.MemorySize' }
  if ($n -and $q) {
    $b = if ($q -is [byte[]]) { [BitConverter]::ToUInt32($q, 0) } else { [uint64]$q }
    if ($b -gt $bestBytes -and $n -notmatch 'Microsoft Basic') {
      $bestBytes = $b; $bestName = "$n"
    }
  }
}
if ($bestName) { Write-Output "$bestName|$bestBytes" }
"#;
    if let Ok(out) = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", ps_cmd])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        if out.status.success() {
            let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if let Some((name, bytes_s)) = line.split_once('|') {
                if let Ok(bytes) = bytes_s.trim().parse::<u64>() {
                    let gb = ((bytes as f64 / (1024.0 * 1024.0 * 1024.0)) * 10.0).round() / 10.0;
                    if !name.is_empty() && gb > 0.0 {
                        return (name.trim().to_string(), gb, gb >= 1.5);
                    }
                }
            }
        }
    }
    ("集成显卡 / CPU 模式".into(), 0.0, false)
}

#[cfg(target_os = "macos")]
fn detect_gpu_info(total_ram_gb: f64) -> (String, f64, bool) {
    let brand = Command::new("/usr/sbin/sysctl")
        .args(["-n", "machdep.cpu.brand_string"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "Apple Mac".to_string());
    #[cfg(target_arch = "aarch64")]
    {
        let metal_gb = ((total_ram_gb * 0.75) * 10.0).round() / 10.0;
        (format!("{brand} (Metal 统一内存)"), metal_gb, true)
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        let _ = total_ram_gb;
        (format!("{brand} (Intel x86_64)"), 0.0, false)
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn detect_gpu_info(_total_ram_gb: f64) -> (String, f64, bool) {
    ("未知设备".into(), 0.0, false)
}

/// Validates that an archive entry path has zero directory traversal or absolute root components.
pub fn is_safe_archive_entry(entry: &str) -> bool {
    let clean = entry.trim();
    if clean.is_empty() {
        return false;
    }
    if clean.starts_with('/') || clean.starts_with('\\') || clean.contains(':') {
        return false;
    }
    for seg in clean.split(['/', '\\']) {
        if seg == ".." {
            return false;
        }
    }
    true
}

fn canonical_exe_string(path: &Path) -> String {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = resolved.to_string_lossy().to_string();
    #[cfg(target_os = "windows")]
    {
        s.strip_prefix(r"\\?\")
            .unwrap_or(&s)
            .replace('/', "\\")
            .to_ascii_lowercase()
    }
    #[cfg(not(target_os = "windows"))]
    {
        s
    }
}

fn normalize_exe_path_for_compare(raw: &str) -> String {
    #[cfg(target_os = "windows")]
    {
        raw.strip_prefix(r"\\?\")
            .unwrap_or(raw)
            .replace('/', "\\")
            .to_ascii_lowercase()
    }
    #[cfg(not(target_os = "windows"))]
    {
        fs::canonicalize(raw)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| raw.to_string())
    }
}

/// AI04: Strictly distinguishes `ErrorKind::NotFound` (`Ok(None)`) from read/permission/corruption errors
/// (`Err(...)`) so mutating operations (`stop`/`delete`/`uninstall`/`deploy`) NEVER silently ignore a
/// corrupted state file and orphan a running `llama-server`!
fn read_server_state_strict(data_dir: &Path) -> Result<Option<ServerStateFile>, String> {
    let p = server_state_path(data_dir);
    let raw = match fs::read_to_string(&p) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(format!(
                "读取本机 AI 状态文件失败（已中止操作以防遗留运行中的推理进程）: {e}"
            ));
        }
    };
    let parsed: ServerStateFile = serde_json::from_str(&raw).map_err(|e| {
        format!(
            "本机 AI 状态文件已损坏（已中止操作以防遗留运行中的进程，请确认 llama-server 已退出后清理 {}）: {e}",
            p.display()
        )
    })?;
    Ok(Some(parsed))
}

/// AI04: Atomically writes `server.json` via `settings::atomic_write_bytes` (`0o600` on Unix +
/// `sync_all()` + `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)` on Windows /
/// `rename()` on Unix) with ZERO delete-then-rename window!
fn write_server_state(data_dir: &Path, st: &ServerStateFile) -> Result<(), String> {
    let p = server_state_path(data_dir);
    let raw = serde_json::to_string_pretty(st).map_err(|e| e.to_string())?;
    crate::settings::atomic_write_bytes(&p, raw.as_bytes())
        .map_err(|e| format!("原子写入状态文件失败: {e}"))?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProcessLiveness {
    AliveMatching,
    NotRunningOrMismatch,
    /// Query failed (e.g. EPERM / ERROR_ACCESS_DENIED / kernel error) — NEVER treat as exited!
    UnknownError,
}

#[cfg(target_os = "windows")]
mod win_proc {
    use super::{normalize_exe_path_for_compare, ProcessLiveness};
    use std::ffi::c_void;

    const PROCESS_TERMINATE: u32 = 0x0001;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const SYNCHRONIZE: u32 = 0x00100000;
    const STILL_ACTIVE: u32 = 259;
    const ERROR_ACCESS_DENIED: u32 = 5;
    const ERROR_INVALID_PARAMETER: u32 = 87;

    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    unsafe extern "system" {
        fn GetLastError() -> u32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn GetExitCodeProcess(h: *mut c_void, code: *mut u32) -> i32;
        fn GetProcessTimes(
            h: *mut c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
        fn QueryFullProcessImageNameW(
            h: *mut c_void,
            flags: u32,
            buf: *mut u16,
            size: *mut u32,
        ) -> i32;
        fn TerminateProcess(h: *mut c_void, code: u32) -> i32;
        fn WaitForSingleObject(h: *mut c_void, ms: u32) -> u32;
        fn CloseHandle(h: *mut c_void) -> i32;
    }

    enum HandleIdentity {
        Exited,
        Alive(String, String),
        QueryFailed,
    }

    fn query_handle_identity(h: *mut c_void) -> HandleIdentity {
        let mut exit_code: u32 = 0;
        if unsafe { GetExitCodeProcess(h, &mut exit_code) == 0 } {
            return HandleIdentity::QueryFailed;
        }
        if exit_code != STILL_ACTIVE {
            return HandleIdentity::Exited;
        }
        let mut buf = vec![0u16; 1024];
        let mut sz = buf.len() as u32;
        if unsafe { QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut sz) == 0 } {
            return HandleIdentity::QueryFailed;
        }
        let actual_exe =
            normalize_exe_path_for_compare(&String::from_utf16_lossy(&buf[..sz as usize]));
        let mut ct = FileTime::default();
        let mut ex = FileTime::default();
        let mut kr = FileTime::default();
        let mut us = FileTime::default();
        if unsafe { GetProcessTimes(h, &mut ct, &mut ex, &mut kr, &mut us) == 0 } {
            return HandleIdentity::QueryFailed;
        }
        let start_u64 = ((ct.high as u64) << 32) | (ct.low as u64);
        HandleIdentity::Alive(actual_exe, start_u64.to_string())
    }

    pub fn capture_pid_start_id(pid: u32) -> Result<String, String> {
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if h.is_null() {
            return Err("无法读取本机 AI 子进程启动时间戳".into());
        }
        let id = match query_handle_identity(h) {
            HandleIdentity::Alive(_, st) => Some(st),
            _ => None,
        };
        unsafe { CloseHandle(h) };
        id.ok_or_else(|| "无法确认本机 AI 子进程启动时间戳".into())
    }

    pub fn check_verified_liveness(
        pid: u32,
        expected_exe: &str,
        expected_start_id: &str,
    ) -> ProcessLiveness {
        if expected_exe.is_empty() || expected_start_id.is_empty() {
            return ProcessLiveness::UnknownError;
        }
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if h.is_null() {
            let err = unsafe { GetLastError() };
            return match err {
                ERROR_INVALID_PARAMETER => ProcessLiveness::NotRunningOrMismatch,
                ERROR_ACCESS_DENIED => ProcessLiveness::UnknownError,
                _ => ProcessLiveness::UnknownError,
            };
        }
        let expected_norm = normalize_exe_path_for_compare(expected_exe);
        let res = match query_handle_identity(h) {
            HandleIdentity::Exited => ProcessLiveness::NotRunningOrMismatch,
            HandleIdentity::QueryFailed => ProcessLiveness::UnknownError,
            HandleIdentity::Alive(exe, st) => {
                if exe == expected_norm && st == expected_start_id {
                    ProcessLiveness::AliveMatching
                } else {
                    ProcessLiveness::NotRunningOrMismatch
                }
            }
        };
        unsafe { CloseHandle(h) };
        res
    }

    /// AI03 + AI04: Opens ONE HANDLE, verifies canonical exe_path + CreationTime on that exact handle,
    /// terminates & waits on THAT SAME HANDLE, and confirms exit before returning Ok(true)!
    pub fn terminate_verified_same_handle(
        pid: u32,
        expected_exe: &str,
        expected_start_id: &str,
    ) -> Result<bool, String> {
        if expected_exe.is_empty() || expected_start_id.is_empty() {
            return Err("服务状态缺少进程身份标识，已拒绝清理以防误删运行中的实例".into());
        }
        let h = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | SYNCHRONIZE,
                0,
                pid,
            )
        };
        if h.is_null() {
            let err = unsafe { GetLastError() };
            if err == ERROR_INVALID_PARAMETER {
                return Ok(false);
            }
            return match check_verified_liveness(pid, expected_exe, expected_start_id) {
                ProcessLiveness::NotRunningOrMismatch => Ok(false),
                ProcessLiveness::AliveMatching => {
                    Err("无权限终止正在运行的本机 AI 进程，请手动结束 llama-server.exe".into())
                }
                ProcessLiveness::UnknownError => {
                    Err(format!(
                        "无法查询或终止本机 AI 进程（Win32 错误码 {err}），已保留状态记录并中止清理"
                    ))
                }
            };
        }
        let expected_norm = normalize_exe_path_for_compare(expected_exe);
        match query_handle_identity(h) {
            HandleIdentity::Exited => {
                unsafe { CloseHandle(h) };
                return Ok(false);
            }
            HandleIdentity::QueryFailed => {
                unsafe { CloseHandle(h) };
                return Err("无法核验本机 AI 进程身份，已保留状态记录并中止清理".into());
            }
            HandleIdentity::Alive(exe, st) => {
                if exe != expected_norm || st != expected_start_id {
                    unsafe { CloseHandle(h) };
                    return Ok(false);
                }
            }
        }
        let term_ok = unsafe { TerminateProcess(h, 0) != 0 };
        if term_ok {
            unsafe { WaitForSingleObject(h, 5000) };
        }
        let mut exit_code: u32 = STILL_ACTIVE;
        let still_alive =
            unsafe { GetExitCodeProcess(h, &mut exit_code) != 0 && exit_code == STILL_ACTIVE };
        unsafe { CloseHandle(h) };
        if still_alive {
            Err("本机 AI 进程终止超时，仍在运行中".into())
        } else {
            Ok(true)
        }
    }
}

#[cfg(target_os = "macos")]
mod unix_proc {
    use super::{normalize_exe_path_for_compare, ProcessLiveness};
    use std::ffi::CStr;
    use std::time::Duration;

    const SZOMB: u32 = 5;

    enum QueryIdentity {
        Exited,
        Alive(String, String),
        Error(i32),
    }

    /// AI03: Uses Darwin kernel APIs (`proc_pidpath` + `proc_pidinfo(PROC_PIDTBSDINFO)`) returning
    /// the exact executable path and timezone-independent numeric UTC start timestamp (`tvsec:tvusec`).
    fn query_pid_identity(pid: u32) -> QueryIdentity {
        if pid == 0 || pid > i32::MAX as u32 {
            return QueryIdentity::Exited;
        }
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let info_size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        let ret = unsafe {
            libc::proc_pidinfo(
                pid as libc::c_int,
                libc::PROC_PIDTBSDINFO,
                0,
                (&mut info as *mut libc::proc_bsdinfo).cast::<libc::c_void>(),
                info_size,
            )
        };
        if ret <= 0 {
            let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
            return if err == libc::ESRCH {
                QueryIdentity::Exited
            } else {
                // Confirm whether PID exists via kill(pid, 0)
                if unsafe { libc::kill(pid as libc::pid_t, 0) != 0 } {
                    let kerr = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
                    if kerr == libc::ESRCH {
                        return QueryIdentity::Exited;
                    }
                }
                QueryIdentity::Error(err)
            };
        }
        if (ret as usize) < std::mem::size_of::<libc::proc_bsdinfo>() {
            return QueryIdentity::Error(libc::EIO);
        }
        if info.pbi_status == SZOMB {
            return QueryIdentity::Exited;
        }

        let mut path_buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        let path_len = unsafe {
            libc::proc_pidpath(
                pid as libc::c_int,
                path_buf.as_mut_ptr().cast::<libc::c_void>(),
                path_buf.len() as u32,
            )
        };
        if path_len <= 0 {
            let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
            return if err == libc::ESRCH {
                QueryIdentity::Exited
            } else {
                QueryIdentity::Error(err)
            };
        }
        let cstr = unsafe { CStr::from_ptr(path_buf.as_ptr().cast::<libc::c_char>()) };
        let exe_raw = cstr.to_string_lossy().to_string();
        if exe_raw.is_empty() {
            return QueryIdentity::Error(libc::EIO);
        }
        let start_id = format!("{}:{}", info.pbi_start_tvsec, info.pbi_start_tvusec);
        QueryIdentity::Alive(normalize_exe_path_for_compare(&exe_raw), start_id)
    }

    pub fn capture_pid_start_id(pid: u32) -> Result<String, String> {
        match query_pid_identity(pid) {
            QueryIdentity::Alive(_, st) => Ok(st),
            QueryIdentity::Exited => Err("本机 AI 子进程已提前退出".into()),
            QueryIdentity::Error(e) => {
                Err(format!("无法通过内核接口读取本机 AI 子进程启动时间 (errno={e})"))
            }
        }
    }

    pub fn check_verified_liveness(
        pid: u32,
        expected_exe: &str,
        expected_start_id: &str,
    ) -> ProcessLiveness {
        if expected_exe.is_empty() || expected_start_id.is_empty() {
            return ProcessLiveness::UnknownError;
        }
        let expected_norm = normalize_exe_path_for_compare(expected_exe);
        match query_pid_identity(pid) {
            QueryIdentity::Exited => ProcessLiveness::NotRunningOrMismatch,
            QueryIdentity::Error(_) => ProcessLiveness::UnknownError,
            QueryIdentity::Alive(exe, st) => {
                if exe == expected_norm && st == expected_start_id {
                    ProcessLiveness::AliveMatching
                } else {
                    ProcessLiveness::NotRunningOrMismatch
                }
            }
        }
    }

    pub fn terminate_verified_same_handle(
        pid: u32,
        expected_exe: &str,
        expected_start_id: &str,
    ) -> Result<bool, String> {
        match check_verified_liveness(pid, expected_exe, expected_start_id) {
            ProcessLiveness::NotRunningOrMismatch => return Ok(false),
            ProcessLiveness::UnknownError => {
                return Err("无法通过内核核验本机 AI 进程身份，已保留状态记录并中止清理".into());
            }
            ProcessLiveness::AliveMatching => {}
        }
        if unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) != 0 } {
            let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
            if err == libc::ESRCH {
                return Ok(false);
            }
            return Err(format!("发送 SIGTERM 停止本机 AI 进程失败 (errno={err})"));
        }
        for _ in 0..25 {
            std::thread::sleep(Duration::from_millis(100));
            match check_verified_liveness(pid, expected_exe, expected_start_id) {
                ProcessLiveness::NotRunningOrMismatch => return Ok(true),
                ProcessLiveness::UnknownError => {
                    return Err("停止等待期间无法核验进程状态，已保留状态记录并中止清理".into());
                }
                ProcessLiveness::AliveMatching => {}
            }
        }
        if check_verified_liveness(pid, expected_exe, expected_start_id)
            == ProcessLiveness::AliveMatching
        {
            if unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) != 0 } {
                let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
                if err != libc::ESRCH {
                    return Err(format!("发送 SIGKILL 强制停止本机 AI 进程失败 (errno={err})"));
                }
            }
            for _ in 0..15 {
                std::thread::sleep(Duration::from_millis(100));
                match check_verified_liveness(pid, expected_exe, expected_start_id) {
                    ProcessLiveness::NotRunningOrMismatch => return Ok(true),
                    ProcessLiveness::UnknownError => {
                        return Err("强制停止期间无法核验进程状态，已保留状态记录并中止清理".into());
                    }
                    ProcessLiveness::AliveMatching => {}
                }
            }
        }
        match check_verified_liveness(pid, expected_exe, expected_start_id) {
            ProcessLiveness::NotRunningOrMismatch => Ok(true),
            ProcessLiveness::AliveMatching => Err("本机 AI 进程终止超时，仍在运行中".into()),
            ProcessLiveness::UnknownError => {
                Err("无法确认本机 AI 进程是否已退出，已保留状态记录并中止清理".into())
            }
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod unix_proc {
    use super::{normalize_exe_path_for_compare, ProcessLiveness};
    use std::fs;
    use std::time::Duration;

    fn query_procfs_identity(pid: u32) -> Result<Option<(String, String)>, ()> {
        let exe_path = format!("/proc/{pid}/exe");
        let stat_path = format!("/proc/{pid}/stat");
        let exe = match fs::read_link(&exe_path) {
            Ok(p) => normalize_exe_path_for_compare(&p.to_string_lossy()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(()),
        };
        let stat_raw = match fs::read_to_string(&stat_path) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(()),
        };
        let Some(close_paren) = stat_raw.rfind(')') else {
            return Err(());
        };
        let fields: Vec<&str> = stat_raw[close_paren + 1..].split_whitespace().collect();
        // field 0 is state ('Z' = zombie), field 19 is starttime (22nd field overall, numeric boot ticks)
        if fields.first().copied() == Some("Z") {
            return Ok(None);
        }
        let Some(start_ticks) = fields.get(19) else {
            return Err(());
        };
        Ok(Some((exe, (*start_ticks).to_string())))
    }

    pub fn capture_pid_start_id(pid: u32) -> Result<String, String> {
        match query_procfs_identity(pid) {
            Ok(Some((_, st))) => Ok(st),
            _ => Err("无法读取本机 AI 子进程启动时间戳".into()),
        }
    }

    pub fn check_verified_liveness(
        pid: u32,
        expected_exe: &str,
        expected_start_id: &str,
    ) -> ProcessLiveness {
        if expected_exe.is_empty() || expected_start_id.is_empty() {
            return ProcessLiveness::UnknownError;
        }
        let expected_norm = normalize_exe_path_for_compare(expected_exe);
        match query_procfs_identity(pid) {
            Ok(None) => ProcessLiveness::NotRunningOrMismatch,
            Err(()) => {
                if unsafe { libc::kill(pid as libc::pid_t, 0) != 0 } {
                    let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
                    if err == libc::ESRCH {
                        return ProcessLiveness::NotRunningOrMismatch;
                    }
                }
                ProcessLiveness::UnknownError
            }
            Ok(Some((exe, st))) => {
                if exe == expected_norm && st == expected_start_id {
                    ProcessLiveness::AliveMatching
                } else {
                    ProcessLiveness::NotRunningOrMismatch
                }
            }
        }
    }

    pub fn terminate_verified_same_handle(
        pid: u32,
        expected_exe: &str,
        expected_start_id: &str,
    ) -> Result<bool, String> {
        match check_verified_liveness(pid, expected_exe, expected_start_id) {
            ProcessLiveness::NotRunningOrMismatch => return Ok(false),
            ProcessLiveness::UnknownError => {
                return Err("无法核验本机 AI 进程身份，已保留状态记录并中止清理".into());
            }
            ProcessLiveness::AliveMatching => {}
        }
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGTERM);
        }
        for _ in 0..25 {
            std::thread::sleep(Duration::from_millis(100));
            match check_verified_liveness(pid, expected_exe, expected_start_id) {
                ProcessLiveness::NotRunningOrMismatch => return Ok(true),
                ProcessLiveness::UnknownError => {
                    return Err("停止期间无法核验进程状态，已保留状态记录并中止清理".into());
                }
                ProcessLiveness::AliveMatching => {}
            }
        }
        if check_verified_liveness(pid, expected_exe, expected_start_id)
            == ProcessLiveness::AliveMatching
        {
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGKILL);
            }
            for _ in 0..15 {
                std::thread::sleep(Duration::from_millis(100));
                match check_verified_liveness(pid, expected_exe, expected_start_id) {
                    ProcessLiveness::NotRunningOrMismatch => return Ok(true),
                    ProcessLiveness::UnknownError => {
                        return Err("强制停止期间无法核验进程状态，已保留状态记录并中止清理".into());
                    }
                    ProcessLiveness::AliveMatching => {}
                }
            }
        }
        match check_verified_liveness(pid, expected_exe, expected_start_id) {
            ProcessLiveness::NotRunningOrMismatch => Ok(true),
            ProcessLiveness::AliveMatching => Err("本机 AI 进程终止超时，仍在运行中".into()),
            ProcessLiveness::UnknownError => {
                Err("无法确认本机 AI 进程是否已退出，已保留状态记录并中止清理".into())
            }
        }
    }
}

pub(crate) fn capture_pid_start_id(pid: u32) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        win_proc::capture_pid_start_id(pid)
    }
    #[cfg(unix)]
    {
        unix_proc::capture_pid_start_id(pid)
    }
}

pub(crate) fn query_verified_pid_liveness(
    pid: u32,
    expected_exe: &str,
    expected_start_id: &str,
) -> ProcessLiveness {
    #[cfg(target_os = "windows")]
    {
        win_proc::check_verified_liveness(pid, expected_exe, expected_start_id)
    }
    #[cfg(unix)]
    {
        unix_proc::check_verified_liveness(pid, expected_exe, expected_start_id)
    }
}

pub(crate) fn check_verified_pid_liveness(
    pid: u32,
    expected_exe: &str,
    expected_start_id: &str,
) -> bool {
    query_verified_pid_liveness(pid, expected_exe, expected_start_id)
        == ProcessLiveness::AliveMatching
}

pub(crate) fn terminate_verified_pid(
    pid: u32,
    expected_exe: &str,
    expected_start_id: &str,
) -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    {
        win_proc::terminate_verified_same_handle(pid, expected_exe, expected_start_id)
    }
    #[cfg(unix)]
    {
        unix_proc::terminate_verified_same_handle(pid, expected_exe, expected_start_id)
    }
}

fn check_managed_pid_liveness(st: &ServerStateFile) -> ProcessLiveness {
    #[cfg(target_os = "windows")]
    {
        win_proc::check_verified_liveness(st.pid, &st.exe_path, &st.pid_start_id)
    }
    #[cfg(unix)]
    {
        unix_proc::check_verified_liveness(st.pid, &st.exe_path, &st.pid_start_id)
    }
}

fn terminate_managed_pid(st: &ServerStateFile) -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    {
        win_proc::terminate_verified_same_handle(st.pid, &st.exe_path, &st.pid_start_id)
    }
    #[cfg(unix)]
    {
        unix_proc::terminate_verified_same_handle(st.pid, &st.exe_path, &st.pid_start_id)
    }
}

fn loopback_http_get(port: u16, path: &str, bearer_token: Option<&str>) -> Option<(u16, String)> {
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(500)).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let auth_hdr = bearer_token
        .filter(|t| !t.is_empty())
        .map(|t| format!("Authorization: Bearer {t}\r\n"))
        .unwrap_or_default();
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth_hdr}Connection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).ok()?;
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 1024];
    while buf.len() < 16_384 {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&buf).to_string();
    let first_line = text.lines().next()?;
    let code = first_line.split_whitespace().nth(1)?.parse::<u16>().ok()?;
    Some((code, text))
}

/// AI01: Verifies that `127.0.0.1:<port>` rejects unauthenticated `/v1/models` with 401 AND
/// accepts our exact per-deploy Bearer token returning HTTP 200 with our exact model alias!
pub fn verify_authenticated_server_ready(port: u16, api_token: &str, model_id: &str) -> bool {
    if api_token.is_empty() {
        return false;
    }
    // 1. Unauthenticated /v1/models MUST be rejected (401/403) — blocks port hijacking by unrelated open services
    let Some((unauth_code, _)) = loopback_http_get(port, "/v1/models", None) else {
        return false;
    };
    if unauth_code != 401 && unauth_code != 403 {
        return false;
    }
    // 2. Authenticated /v1/models MUST return 200 and list our exact deployed model alias
    let Some((auth_code, body)) = loopback_http_get(port, "/v1/models", Some(api_token)) else {
        return false;
    };
    auth_code == 200 && body.contains(model_id)
}

/// Returns active verified loopback connection details (endpoint + per-deploy Bearer token) for internal tests.
pub fn active_local_ai_connection(data_dir: &Path) -> Option<ActiveLocalAiConnection> {
    let st = read_server_state_strict(data_dir).ok()??;
    if !st.ready {
        return None;
    }
    if check_managed_pid_liveness(&st) != ProcessLiveness::AliveMatching {
        return None;
    }
    if !verify_authenticated_server_ready(st.port, &st.api_token, &st.model_id) {
        return None;
    }
    Some(ActiveLocalAiConnection {
        endpoint_url: format!("http://127.0.0.1:{}/v1/chat/completions", st.port),
        api_token: st.api_token,
        model_id: st.model_id,
        port: st.port,
    })
}

/// AI02A: Strict pre-request ownership verification for ANY live inference/health request configured with
/// a XingYu-managed local AI token (`xy_local_*`) — requires EXACT canonical HTTP origin `http://127.0.0.1:<st.port>`
/// and path `/v1/chat/completions` (blocking `127.0.0.2`, `[::1]`, `localhost`, `https://`, userinfo, or port reuse)
/// PLUS live verified OS process identity & authenticated `/v1/models`!
pub fn verify_managed_local_ai_request_target(
    data_dir: &Path,
    endpoint_url: &str,
    api_token: &str,
) -> Result<(), String> {
    let norm_tok = normalize_api_token(api_token);
    if !norm_tok.starts_with("xy_local_") {
        return Ok(());
    }
    let trimmed_ep = endpoint_url.trim();
    let parsed = reqwest::Url::parse(trimmed_ep)
        .map_err(|_| "本机 AI 接口地址无效".to_string())?;
    if parsed.scheme() != "http"
        || parsed.host_str() != Some("127.0.0.1")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(
            "安全拦截：本机 AI 专属令牌（xy_local_*）仅允许发送至托管实例精确地址 http://127.0.0.1:<port>/v1/chat/completions"
                .into(),
        );
    }
    let Some(port) = parsed.port() else {
        return Err("本机 AI 接口缺少有效端口".into());
    };
    let Some(st) = read_server_state_strict(data_dir)? else {
        return Err("本机 AI 服务已停止，已拦截请求以防发送至未托管端口；请重新部署本机 AI".into());
    };
    let expected_ep = format!("http://127.0.0.1:{}/v1/chat/completions", st.port);
    if !st.ready
        || st.port != port
        || trimmed_ep.trim_end_matches('/') != expected_ep
        || st.api_token != norm_tok
    {
        return Err(
            "本机 AI 服务配置与当前运行实例不匹配，已拦截发送；请重新部署或刷新本机 AI 状态"
                .into(),
        );
    }
    if check_managed_pid_liveness(&st) != ProcessLiveness::AliveMatching {
        return Err("本机 AI 服务进程已退出，已拦截发送以防端口被其他程序复用".into());
    }
    if !verify_authenticated_server_ready(st.port, &st.api_token, &st.model_id) {
        return Err("本机 AI 端口鉴权归属校验未通过，已拦截发送".into());
    }
    Ok(())
}

/// AI02C: Conditionally disables AND clears the ENTIRE matching managed `settings.ai` target
/// (`enabled=false`, `api_token=""`, `endpoint_url=""`, `model_name=""`, `model_label=""`) ONLY when
/// it points to a stopped/deleted/uninstalled XingYu-managed local AI instance, so re-enabling AI
/// later can NEVER treat the dead loopback port as an unauthenticated custom gateway!
pub fn disable_matching_managed_ai_settings(
    settings: &mut XingYuSettings,
    stopped: Option<&StoppedManagedEndpoint>,
    deleted_model_id: Option<&str>,
    runtime_uninstalled: bool,
) -> bool {
    let cur_ep = settings.ai.endpoint_url.trim().trim_end_matches('/');
    let cur_tok = normalize_api_token(&settings.ai.api_token);
    let is_managed_tok = cur_tok.starts_with("xy_local_");

    let mut matched = false;
    if let Some(s) = stopped {
        let stop_ep = s.endpoint_url.trim().trim_end_matches('/');
        if cur_ep == stop_ep && (cur_tok == s.api_token || is_managed_tok) {
            matched = true;
        }
    }
    if !matched && is_managed_tok && is_loopback_url(cur_ep) {
        if runtime_uninstalled {
            matched = true;
        } else if let Some(mid) = deleted_model_id {
            if settings.ai.model_name == mid {
                matched = true;
            }
        }
    }
    if !matched {
        return false;
    }
    let changed = settings.ai.enabled
        || !settings.ai.api_token.is_empty()
        || !settings.ai.endpoint_url.is_empty()
        || !settings.ai.model_name.is_empty()
        || !settings.ai.model_label.is_empty();
    settings.ai.enabled = false;
    settings.ai.api_token.clear();
    settings.ai.endpoint_url.clear();
    settings.ai.model_name.clear();
    settings.ai.model_label.clear();
    changed
}

/// Inspects full local AI state strictly READ-ONLY (never mutates files or kills processes).
pub fn inspect_local_ai_status(data_dir: &Path) -> LocalAiStatus {
    let hardware = detect_local_hardware();
    let rt_bin = locate_llama_server(data_dir);
    let runtime_installed = rt_bin.is_some();
    let runtime_path = rt_bin
        .as_ref()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let runtime_disk_bytes = dir_size_bytes(&local_ai_root(data_dir).join("runtime"));
    let mdir = models_dir(data_dir);

    let (server_running, server_healthy, server_port, active_model_id, server_backend) =
        match read_server_state_strict(data_dir) {
            Ok(Some(st)) => match check_managed_pid_liveness(&st) {
                ProcessLiveness::AliveMatching => {
                    let healthy = st.ready
                        && verify_authenticated_server_ready(st.port, &st.api_token, &st.model_id);
                    (true, healthy, st.port, st.model_id, st.backend)
                }
                ProcessLiveness::UnknownError => {
                    (true, false, st.port, st.model_id, st.backend)
                }
                ProcessLiveness::NotRunningOrMismatch => {
                    (false, false, LOCAL_AI_DEFAULT_PORT, String::new(), String::new())
                }
            },
            Ok(None) => (false, false, LOCAL_AI_DEFAULT_PORT, String::new(), String::new()),
            Err(_) => (
                true,
                false,
                LOCAL_AI_DEFAULT_PORT,
                String::new(),
                "状态文件异常".into(),
            ),
        };

    let mut models = Vec::with_capacity(LOCAL_AI_CATALOG.len());
    let mut models_disk_sum = 0u64;
    for spec in LOCAL_AI_CATALOG {
        let model_path = mdir.join(spec.filename);
        let part_path = mdir.join(format!("{}.part", spec.filename));
        let installed_bytes = fs::metadata(&model_path).map(|m| m.len()).unwrap_or(0);
        let installed = installed_bytes == spec.size_bytes;
        let partial_bytes = fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
        models_disk_sum = models_disk_sum
            .saturating_add(installed_bytes)
            .saturating_add(partial_bytes);
        let (fit, fit_label) = classify_model_fit(&hardware, spec);
        models.push(LocalAiModelView {
            id: spec.id.to_string(),
            name: spec.name.to_string(),
            tier_label: spec.tier_label.to_string(),
            category: spec.category.to_string(),
            protocol: spec.protocol.to_string(),
            params_label: spec.params_label.to_string(),
            quant_label: spec.quant_label.to_string(),
            languages: spec.languages.to_string(),
            license: spec.license.to_string(),
            size_bytes: spec.size_bytes,
            runtime_ram_min_gb: spec.runtime_ram_min_gb,
            runtime_ram_rec_gb: spec.runtime_ram_rec_gb,
            min_system_ram_gb: spec.min_system_ram_gb,
            min_vram_gb: spec.min_vram_gb,
            cpu_friendly: spec.cpu_friendly,
            hardware_summary: spec.hardware_summary.to_string(),
            disk_summary: spec.disk_summary.to_string(),
            speed_hint: spec.speed_hint.to_string(),
            summary: spec.summary.to_string(),
            installed,
            installed_bytes,
            partial_bytes,
            active: server_running && active_model_id == spec.id,
            fit: fit.to_string(),
            fit_label: fit_label.to_string(),
        });
    }

    LocalAiStatus {
        hardware,
        runtime_installed,
        runtime_path,
        runtime_version: LLAMA_CPP_RELEASE_TAG.to_string(),
        runtime_disk_bytes,
        total_disk_bytes: runtime_disk_bytes.saturating_add(models_disk_sum),
        local_ai_dir: local_ai_root(data_dir).to_string_lossy().to_string(),
        server_running,
        server_healthy,
        server_port,
        server_endpoint: format!("http://127.0.0.1:{server_port}/v1/chat/completions"),
        server_backend,
        active_model_id,
        models,
        task: current_task_progress(),
    }
}

/// AI02 + AI03 + AI04: Stops managed `llama-server` strictly inside `LocalAiOpLock`.
/// Only deletes `server.json` AFTER confirming the verified process is definitively not running;
/// preserves `server.json` and returns `Err` on kill failure OR `UnknownError` liveness!
fn stop_local_ai_locked(data_dir: &Path) -> Result<(bool, Option<StoppedManagedEndpoint>), String> {
    let Some(st) = read_server_state_strict(data_dir)? else {
        return Ok((false, None));
    };
    let stopped_info = StoppedManagedEndpoint {
        endpoint_url: format!("http://127.0.0.1:{}/v1/chat/completions", st.port),
        api_token: st.api_token.clone(),
        model_id: st.model_id.clone(),
        port: st.port,
    };
    let stopped = terminate_managed_pid(&st)?;
    // Double-check verified process is definitively gone (NOT AliveMatching and NOT UnknownError!)
    match check_managed_pid_liveness(&st) {
        ProcessLiveness::NotRunningOrMismatch => {}
        ProcessLiveness::AliveMatching => {
            return Err("本机 AI 服务未能退出，已保留状态记录以便重试停止".into());
        }
        ProcessLiveness::UnknownError => {
            return Err("无法确认本机 AI 进程是否已退出，已保留状态记录并中止清理".into());
        }
    }
    let sp = server_state_path(data_dir);
    if sp.exists() {
        fs::remove_file(&sp).map_err(|e| format!("清理服务状态文件失败: {e}"))?;
    }
    Ok((stopped, Some(stopped_info)))
}

/// AI06: Stop helper callable while caller holds `LocalAiOpLock` through settings commit.
pub fn stop_local_ai_with_lock(
    data_dir: &Path,
    _lock: &LocalAiOpLock,
) -> Result<(bool, Option<StoppedManagedEndpoint>), String> {
    stop_local_ai_locked(data_dir)
}

/// Public stop entry point protected by cross-process `LocalAiOpLock` (AI04 + AI06).
pub fn stop_local_ai(data_dir: &Path) -> Result<bool, String> {
    let lock = LocalAiOpLock::try_acquire(data_dir)?;
    Ok(stop_local_ai_with_lock(data_dir, &lock)?.0)
}

/// AI06: Delete model helper callable while caller holds `LocalAiOpLock` through settings commit.
pub fn delete_local_ai_model_with_lock(
    data_dir: &Path,
    model_id: &str,
    _lock: &LocalAiOpLock,
) -> Result<(u64, Option<StoppedManagedEndpoint>), String> {
    let spec = find_model_spec(model_id).ok_or_else(|| format!("未知模型 ID: {model_id}"))?;
    let mut stopped_info = None;
    if let Some(st) = read_server_state_strict(data_dir)? {
        if st.model_id == spec.id {
            // AI04: Abort deletion if active server cannot be cleanly stopped
            stopped_info = stop_local_ai_locked(data_dir)?.1;
        }
    }
    let mdir = models_dir(data_dir);
    let mut freed = 0u64;
    for path in [
        mdir.join(spec.filename),
        mdir.join(format!("{}.part", spec.filename)),
    ] {
        if path.is_file() {
            freed = freed.saturating_add(fs::metadata(&path).map(|m| m.len()).unwrap_or(0));
            fs::remove_file(&path).map_err(|e| format!("删除模型文件失败: {e}"))?;
        }
    }
    Ok((freed, stopped_info))
}

/// Deletes an allowlisted local GGUF model (and any partial `.part` file), stopping the server first if active.
pub fn delete_local_ai_model(data_dir: &Path, model_id: &str) -> Result<u64, String> {
    let lock = LocalAiOpLock::try_acquire(data_dir)?;
    Ok(delete_local_ai_model_with_lock(data_dir, model_id, &lock)?.0)
}

/// AI06 + N07: Uninstall runtime helper callable while caller holds `LocalAiOpLock` through settings commit.
/// Acquires cross-process `.runtime.lock` and ONLY deletes `local_ai/runtime` (never touching `voice_asr/runtime`).
pub fn uninstall_local_ai_runtime_with_lock(
    data_dir: &Path,
    _lock: &LocalAiOpLock,
) -> Result<(u64, Option<StoppedManagedEndpoint>), String> {
    // AI04: Abort uninstall if running server cannot be confirmed exited
    let stopped_info = stop_local_ai_locked(data_dir)?.1;
    let _rt_lock = acquire_blocking_dir_lock(&local_ai_root(data_dir).join(".runtime.lock"))?;
    let rt_root = local_ai_root(data_dir).join("runtime");
    let freed = dir_size_bytes(&rt_root);
    if rt_root.exists() {
        fs::remove_dir_all(&rt_root).map_err(|e| format!("卸载本机推理引擎失败: {e}"))?;
    }
    Ok((freed, stopped_info))
}

/// Stops the managed server and removes the downloaded `llama.cpp` runtime binaries (keeps downloaded models intact).
pub fn uninstall_local_ai_runtime(data_dir: &Path) -> Result<u64, String> {
    let lock = LocalAiOpLock::try_acquire(data_dir)?;
    Ok(uninstall_local_ai_runtime_with_lock(data_dir, &lock)?.0)
}

fn build_https_download_client() -> Result<reqwest::Client, String> {
    let https_only_redirect = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 10 {
            attempt.error("重定向次数过多")
        } else if attempt.url().scheme() != "https" {
            attempt.error("安全策略：仅允许 HTTPS 重定向")
        } else {
            attempt.follow()
        }
    });
    // AI08: Per-request & per-chunk 30s idle timeouts + wakeable cancel handle stalls immediately
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .user_agent("XingYuIME-LocalAI/1.4")
        .redirect(https_only_redirect)
        .build()
        .map_err(|e| format!("初始化 HTTP 下载客户端失败: {e}"))
}

fn sha256_file(path: &Path, cancel_flag: &AtomicBool) -> Result<String, String> {
    let mut f = File::open(path).map_err(|e| format!("打开待校验文件失败: {e}"))?;
    let mut hasher = Sha256Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        if cancel_flag.load(Ordering::SeqCst) {
            return Err("用户已取消".into());
        }
        let n = f
            .read(&mut buf)
            .map_err(|e| format!("读取校验数据失败: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize_hex())
}

/// AI07 + AI08: Resumable streaming download with exact expected_size ceiling enforced BEFORE every write,
/// HTTP 416 verify-or-reset recovery, wakeable async cancellation + 30s read-idle timeout, and mandatory SHA-256!
async fn download_resumable_verified_async(
    urls: &[(&str, String)],
    dest_path: &Path,
    expected_size: u64,
    expected_sha256: &str,
    phase: &str,
    label: &str,
    cancel_flag: &AtomicBool,
    cancel_notify: &Notify,
) -> Result<(), String> {
    if expected_size == 0 {
        return Err("内部安全错误：下载目标必须指定精确字节长度上限".into());
    }
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建存储目录失败: {e}"))?;
    }
    let part_path = PathBuf::from(format!("{}.part", dest_path.display()));
    let client = build_https_download_client()?;

    // Fast path: already downloaded completely & verified
    if dest_path.is_file() {
        if let Ok(md) = fs::metadata(dest_path) {
            if md.len() == expected_size {
                update_progress(|p| {
                    p.phase = "verifying".into();
                    p.message = format!("校验已下载的 {label} (SHA-256)...");
                    p.downloaded_bytes = expected_size;
                    p.total_bytes = expected_size;
                    p.percent = 100.0;
                });
                let got = sha256_file(dest_path, cancel_flag)?;
                if got.eq_ignore_ascii_case(expected_sha256) {
                    return Ok(());
                }
                let _ = fs::remove_file(dest_path);
            }
        }
    }

    let mut last_err = String::new();
    for (mirror_name, url) in urls {
        // At most 2 attempts per mirror (second attempt handles HTTP 416 reset cleanly)
        for attempt in 0..2 {
            if cancel_flag.load(Ordering::SeqCst) {
                return Err("用户已取消".into());
            }
            let mut resume_from = fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
            if resume_from > expected_size {
                let _ = fs::remove_file(&part_path);
                resume_from = 0;
            }

            // If `.part` already equals exact expected_size (e.g. cancelled during previous SHA-256 check),
            // verify directly without sending Range at EOF!
            if resume_from < expected_size {
                update_progress(|p| {
                    p.phase = phase.into();
                    p.mirror_used = (*mirror_name).into();
                    p.downloaded_bytes = resume_from;
                    p.total_bytes = expected_size;
                    p.percent = ((resume_from as f64 / expected_size as f64) * 100.0).min(99.9) as f32;
                    p.message = format!("正在连接 {mirror_name} 下载 {label}...");
                });

                let mut req = client.get(url);
                if resume_from > 0 {
                    req = req.header(reqwest::header::RANGE, format!("bytes={resume_from}-"));
                }
                // AI08: Wakeable cancel + 30s response header timeout
                let send_res = race_cancel(
                    cancel_flag,
                    cancel_notify,
                    tokio::time::timeout(Duration::from_secs(30), req.send()),
                )
                .await?;
                let mut resp = match send_res {
                    Ok(Ok(r)) => r,
                    Ok(Err(e)) => {
                        last_err = format!("{mirror_name} 连接失败: {e}");
                        break;
                    }
                    Err(_) => {
                        last_err = format!("{mirror_name} 连接响应超时（30 秒）");
                        break;
                    }
                };
                let status = resp.status();
                if status.as_u16() == 416 {
                    // AI07: HTTP 416 — verify existing .part first, else remove & retry fresh once
                    if resume_from == expected_size {
                        if let Ok(got) = sha256_file(&part_path, cancel_flag) {
                            if got.eq_ignore_ascii_case(expected_sha256) {
                                if dest_path.exists() {
                                    let _ = fs::remove_file(dest_path);
                                }
                                fs::rename(&part_path, dest_path)
                                    .map_err(|e| format!("保存已校验文件失败: {e}"))?;
                                return Ok(());
                            }
                        }
                    }
                    let _ = fs::remove_file(&part_path);
                    last_err = format!("{mirror_name} 续传偏移失效 (HTTP 416)，已重置重新下载");
                    if attempt == 0 {
                        continue;
                    }
                    break;
                }
                if !status.is_success() && status.as_u16() != 206 {
                    last_err = format!("{mirror_name} 返回 HTTP {}", status.as_u16());
                    break;
                }

                // AI08: Reject declared oversized Content-Length before writing any bytes
                let (mut file, mut written) = if resume_from > 0 && status.as_u16() == 206 {
                    if let Some(cl) = resp.content_length() {
                        if resume_from.saturating_add(cl) > expected_size {
                            let _ = fs::remove_file(&part_path);
                            last_err = format!(
                                "{mirror_name} 响应长度超限（声明 {} B > 上限 {} B）",
                                resume_from.saturating_add(cl),
                                expected_size
                            );
                            break;
                        }
                    }
                    let f = OpenOptions::new()
                        .append(true)
                        .create(true)
                        .open(&part_path)
                        .map_err(|e| format!("打开续传文件失败: {e}"))?;
                    (f, resume_from)
                } else {
                    if let Some(cl) = resp.content_length() {
                        if cl > expected_size {
                            last_err = format!(
                                "{mirror_name} 响应长度超限（声明 {cl} B > 上限 {expected_size} B）"
                            );
                            break;
                        }
                    }
                    let f = File::create(&part_path)
                        .map_err(|e| format!("创建临时下载文件失败: {e}"))?;
                    (f, 0u64)
                };

                let mut last_tick = Instant::now();
                let mut bytes_since_tick = 0u64;
                let mut stream_err: Option<String> = None;
                let mut overflowed = false;
                let mut cancelled = false;

                loop {
                    // AI08: Wakeable cancel + 30s chunk read-idle timeout (preserves .part breakpoint!)
                    let chunk_step = race_cancel(
                        cancel_flag,
                        cancel_notify,
                        tokio::time::timeout(Duration::from_secs(30), resp.chunk()),
                    )
                    .await;
                    let chunk_timeout = match chunk_step {
                        Ok(res) => res,
                        Err(_) => {
                            cancelled = true;
                            break;
                        }
                    };
                    match chunk_timeout {
                        Ok(Ok(Some(chunk))) => {
                            let n = chunk.len() as u64;
                            // AI08: Enforce strict byte cap BEFORE writing to disk!
                            if written.saturating_add(n) > expected_size {
                                overflowed = true;
                                stream_err = Some(format!(
                                    "{mirror_name} 返回字节数超出预期上限（> {expected_size} B），已中止写入"
                                ));
                                break;
                            }
                            file.write_all(&chunk).map_err(|e| {
                                format!("写入磁盘失败（请检查磁盘剩余空间）: {e}")
                            })?;
                            written = written.saturating_add(n);
                            bytes_since_tick = bytes_since_tick.saturating_add(n);
                            let elapsed = last_tick.elapsed();
                            if elapsed >= Duration::from_millis(250) {
                                let speed =
                                    (bytes_since_tick as f64 / elapsed.as_secs_f64()) as u64;
                                let pct = ((written as f64 / expected_size as f64) * 100.0)
                                    .min(100.0) as f32;
                                update_progress(|p| {
                                    p.phase = phase.into();
                                    p.mirror_used = (*mirror_name).into();
                                    p.downloaded_bytes = written;
                                    p.total_bytes = expected_size;
                                    p.speed_bps = speed;
                                    p.percent = pct;
                                    p.message =
                                        format!("正在从 {mirror_name} 下载 {label} ({:.1}%)", pct);
                                });
                                last_tick = Instant::now();
                                bytes_since_tick = 0;
                            }
                        }
                        Ok(Ok(None)) => break,
                        Ok(Err(e)) => {
                            stream_err = Some(format!("{mirror_name} 下载中断: {e}"));
                            break;
                        }
                        Err(_) => {
                            stream_err =
                                Some(format!("{mirror_name} 下载读取空闲超时（30 秒，断点已保留）"));
                            break;
                        }
                    }
                }
                let _ = file.flush();
                drop(file);
                if cancelled {
                    return Err("用户已取消".into());
                }
                if overflowed {
                    let _ = fs::remove_file(&part_path);
                }
                if let Some(err) = stream_err {
                    last_err = err;
                    break;
                }
            }

            let actual_size = fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
            if actual_size != expected_size {
                let _ = fs::remove_file(&part_path);
                last_err = format!(
                    "{mirror_name} 文件长度不符（预期 {expected_size} B，实际 {actual_size} B）"
                );
                break;
            }
            update_progress(|p| {
                p.phase = "verifying".into();
                p.downloaded_bytes = actual_size;
                p.total_bytes = actual_size;
                p.speed_bps = 0;
                p.percent = 100.0;
                p.message = format!("正在执行 SHA-256 完整性校验：{label}...");
            });
            let got_sha = sha256_file(&part_path, cancel_flag)?;
            if !got_sha.eq_ignore_ascii_case(expected_sha256) {
                let _ = fs::remove_file(&part_path);
                last_err = "SHA-256 校验失败（文件可能已损坏，已自动清除临时包）".into();
                break;
            }

            if dest_path.exists() {
                let _ = fs::remove_file(dest_path);
            }
            fs::rename(&part_path, dest_path)
                .map_err(|e| format!("保存已校验文件失败: {e}"))?;
            return Ok(());
        }
    }

    Err(if last_err.is_empty() {
        format!("下载 {label} 失败，请检查网络连接")
    } else {
        last_err
    })
}

/// AI01 + N07 + R301: Acquires cross-process `.runtime.lock`, verifies the archive's compile-time
/// pinned SHA-256, extracts into a clean staging dir, computes the exact file-by-file SHA-256 manifest,
/// and ONLY reuses `dest_dir` if EVERY file in `dest_dir` matches the manifest bit-for-bit with ZERO
/// extra/tampered files (never trusting any writable `.verified` marker!).
fn extract_runtime_archive_safe(
    archive_path: &Path,
    dest_dir: &Path,
    rt_spec: &RuntimeArtifactSpec,
    cancel_flag: &AtomicBool,
) -> Result<PathBuf, String> {
    // Lock in grandparent/root outside `dest_dir` so Windows can cleanly remove/replace `dest_dir`!
    let lock_base = dest_dir
        .parent()
        .and_then(|p| p.parent())
        .or_else(|| dest_dir.parent())
        .unwrap_or(dest_dir);
    let _lock = acquire_blocking_dir_lock(&lock_base.join(".runtime.lock"))?;
    extract_runtime_archive_safe_locked(archive_path, dest_dir, rt_spec, cancel_flag)
}

fn extract_runtime_archive_safe_locked(
    archive_path: &Path,
    dest_dir: &Path,
    rt_spec: &RuntimeArtifactSpec,
    cancel_flag: &AtomicBool,
) -> Result<PathBuf, String> {
    let md = fs::metadata(archive_path)
        .map_err(|e| format!("读取已校验推理引擎归档失败: {e}"))?;
    if md.len() != rt_spec.size_bytes {
        return Err("推理引擎归档长度不匹配（可能已篡改），已拒绝解压".into());
    }
    let got_sha = sha256_file(archive_path, cancel_flag)?;
    if !got_sha.eq_ignore_ascii_case(rt_spec.sha256) {
        return Err("推理引擎归档 SHA-256 校验失败（与内置官方摘要不符），已拒绝解压".into());
    }

    #[cfg(target_os = "windows")]
    let tar_exe = {
        let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
        let p = PathBuf::from(sys).join("System32").join("tar.exe");
        if p.is_file() {
            p
        } else {
            PathBuf::from("tar.exe")
        }
    };
    #[cfg(not(target_os = "windows"))]
    let tar_exe = PathBuf::from("/usr/bin/tar");

    // 1. Inspect archive entries first to block Zip-Slip / Tar-Slip path traversal!
    let mut list_cmd = Command::new(&tar_exe);
    list_cmd.arg("-tf").arg(archive_path);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        list_cmd.creation_flags(0x08000000);
    }
    let list_out = list_cmd
        .output()
        .map_err(|e| format!("检查压缩包条目失败: {e}"))?;
    if !list_out.status.success() {
        return Err(format!(
            "读取压缩包目录失败: {}",
            String::from_utf8_lossy(&list_out.stderr).trim()
        ));
    }
    for line in String::from_utf8_lossy(&list_out.stdout).lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if !is_safe_archive_entry(t) {
            return Err(format!("安全拦截：压缩包包含非法路径条目 `{t}`"));
        }
    }

    // 2. Extract into unique clean staging directory guarded by RAII Drop (B23)
    struct StagingCleanupGuard(Option<PathBuf>);
    impl Drop for StagingCleanupGuard {
        fn drop(&mut self) {
            if let Some(p) = self.0.take() {
                let _ = fs::remove_dir_all(p);
            }
        }
    }
    let staging = dest_dir.with_extension(format!(
        "staging.{}.{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    if staging.exists() {
        let _ = fs::remove_dir_all(&staging);
    }
    fs::create_dir_all(&staging).map_err(|e| format!("创建解压暂存目录失败: {e}"))?;
    let mut guard = StagingCleanupGuard(Some(staging.clone()));

    if cancel_flag.load(Ordering::Relaxed) {
        return Err("已取消部署".into());
    }

    let mut ex_cmd = Command::new(&tar_exe);
    ex_cmd.arg("-xf").arg(archive_path).arg("-C").arg(&staging);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        ex_cmd.creation_flags(0x08000000);
    }
    let ex_out = ex_cmd
        .output()
        .map_err(|e| format!("解压推理引擎失败: {e}"))?;
    if !ex_out.status.success() {
        return Err(format!(
            "解压推理引擎出错: {}",
            String::from_utf8_lossy(&ex_out.stderr).trim()
        ));
    }

    // 3. R301: Build exact cryptographic SHA-256 manifest of every file extracted from the pinned archive
    // and record it in RAM cache (keyed by pinned archive sha256) for fast status manifest checks!
    let expected_manifest = collect_dir_file_sha256_map(&staging, cancel_flag)?;
    if let Ok(mut g) = runtime_manifest_cache().lock() {
        g.insert(rt_spec.sha256.to_string(), expected_manifest.clone());
    }
    let Some(staged_bin) = find_llama_server_in_dir(&staging) else {
        return Err("解压完成但未在压缩包中找到 llama-server 可执行文件".into());
    };
    let binary_rel_path = staged_bin
        .strip_prefix(&staging)
        .map_err(|_| "计算引擎相对路径失败".to_string())?
        .to_path_buf();

    if cancel_flag.load(Ordering::Relaxed) {
        return Err("已取消部署".into());
    }
    if let Some(parent) = dest_dir.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    // 4. R301 + N07: Under the exclusive lock, ONLY reuse `dest_dir` if its entire file tree matches
    // `expected_manifest` bit-for-bit (zero missing, tampered, or extra DLLs)! Never trust a `.verified` file!
    if verify_dir_matches_manifest(dest_dir, &expected_manifest, cancel_flag)? {
        let server_bin = dest_dir.join(&binary_rel_path);
        if server_bin.is_file() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(md) = fs::metadata(&server_bin) {
                    let mut perms = md.permissions();
                    perms.set_mode(0o755);
                    let _ = fs::set_permissions(&server_bin, perms);
                }
            }
            return Ok(server_bin);
        }
    }

    if dest_dir.exists() {
        fs::remove_dir_all(dest_dir).map_err(|e| format!("清理旧推理引擎目录失败: {e}"))?;
    }
    fs::rename(&staging, dest_dir).map_err(|e| format!("提交推理引擎目录失败: {e}"))?;
    guard.0 = None;

    let server_bin = dest_dir.join(&binary_rel_path);
    if !server_bin.is_file() {
        return Err("引擎目录已就绪但未能定位 llama-server".into());
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(md) = fs::metadata(&server_bin) {
            let mut perms = md.permissions();
            perms.set_mode(0o755);
            let _ = fs::set_permissions(&server_bin, perms);
        }
    }

    Ok(server_bin)
}

/// AI01 + AI03 + AI04 + AI05: Spawns `llama-server` with `LLAMA_API_KEY` env auth, IMMEDIATELY persists
/// pending `server.json` (`ready: false`) so a Studio crash mid-load never orphans an unstoppable process,
/// waits for strict authenticated readiness (401 without token + 200 with token + model alias match + child alive),
/// and RETURNS ownership of `Child` + pending `ServerStateFile` to caller for warmup & final ready commit!
#[allow(clippy::too_many_arguments)]
fn spawn_llama_server_attempt(
    data_dir: &Path,
    server_bin: &Path,
    model_path: &Path,
    model_id: &str,
    backend_label: &str,
    port: u16,
    api_token: &str,
    ngl: u32,
    log_path: &Path,
    cancel_flag: &AtomicBool,
) -> Result<(Child, ServerStateFile), String> {
    if let Some(parent) = log_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let log_file = File::create(log_path).map_err(|e| format!("创建引擎日志失败: {e}"))?;
    let err_file = log_file
        .try_clone()
        .map_err(|e| format!("复制日志句柄失败: {e}"))?;

    let mut cmd = Command::new(server_bin);
    if let Some(bin_dir) = server_bin.parent() {
        cmd.current_dir(bin_dir);
    }
    cmd.env("LLAMA_API_KEY", api_token)
        .args([
            "--model",
            &model_path.to_string_lossy(),
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--ctx-size",
            "2048",
            "--parallel",
            "1",
            "--temp",
            "0",
            "--reasoning",
            "off",
            "--alias",
            model_id,
            "-ngl",
            &ngl.to_string(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_file))
        .stderr(Stdio::from(err_file));

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000 | 0x00000200);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动本机 llama-server 失败: {e}"))?;
    let pid = child.id();
    let pid_start_id = match capture_pid_start_id(pid) {
        Ok(id) => id,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
    };

    // AI04: Persist pending process ownership IMMEDIATELY after spawn so a crash during model loading
    // is still recoverable & stoppable via UI/next deploy!
    let pending_state = ServerStateFile {
        pid,
        pid_start_id,
        port,
        model_id: model_id.to_string(),
        exe_path: canonical_exe_string(server_bin),
        backend: backend_label.to_string(),
        api_token: api_token.to_string(),
        ready: false,
        started_at_ms: chrono::Utc::now().timestamp_millis(),
    };
    if let Err(e) = write_server_state(data_dir, &pending_state) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }

    let cleanup_failed_child = |ch: &mut Child| {
        let _ = ch.kill();
        let _ = ch.wait();
        let sp = server_state_path(data_dir);
        if let Ok(Some(cur)) = read_server_state_strict(data_dir) {
            if cur.pid == pending_state.pid && cur.pid_start_id == pending_state.pid_start_id {
                let _ = fs::remove_file(&sp);
            }
        }
    };

    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if cancel_flag.load(Ordering::SeqCst) {
            cleanup_failed_child(&mut child);
            return Err("用户已取消".into());
        }
        if let Ok(Some(exit_status)) = child.try_wait() {
            cleanup_failed_child(&mut child);
            let tail = fs::read_to_string(log_path)
                .ok()
                .map(|s| {
                    s.lines()
                        .rev()
                        .take(6)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect::<Vec<_>>()
                        .join(" | ")
                })
                .unwrap_or_default();
            return Err(format!(
                "llama-server 提前退出（退出码 {:?}）: {}",
                exit_status.code(),
                tail
            ));
        }
        if verify_authenticated_server_ready(port, api_token, model_id) {
            if matches!(child.try_wait(), Ok(None)) {
                return Ok((child, pending_state));
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }

    cleanup_failed_child(&mut child);
    Err("等待本机 AI 模型加载超时（60 秒），请检查内存/显存余量或尝试更轻量模型".into())
}

/// AI05 + AI08: Runs a cancellable 1-token warmup request against the freshly started loopback server
/// so Vulkan SPIR-V / Metal pipeline shaders compile during deploy instead of on first Tab press,
/// and surfaces HTTP/network/cancel errors instead of silently ignoring them!
async fn warmup_local_server(
    endpoint_url: &str,
    api_token: &str,
    model_id: &str,
    cancel_flag: &AtomicBool,
    cancel_notify: &Notify,
) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(2))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| format!("初始化预热客户端失败: {e}"))?;
    let payload = serde_json::json!({
        "model": model_id,
        "temperature": 0.0,
        "max_tokens": 1,
        "messages": [
            {"role": "user", "content": "hi"}
        ]
    });
    let resp_res = race_cancel(
        cancel_flag,
        cancel_notify,
        tokio::time::timeout(
            Duration::from_secs(25),
            client
                .post(endpoint_url)
                .bearer_auth(api_token)
                .json(&payload)
                .send(),
        ),
    )
    .await?;
    let resp = match resp_res {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => return Err(format!("本机 AI 预热请求失败: {e}")),
        Err(_) => return Err("本机 AI 预热推理超时（25 秒）".into()),
    };
    if !resp.status().is_success() {
        return Err(format!("本机 AI 预热返回 HTTP {}", resp.status().as_u16()));
    }
    // Drain small body cleanly while remaining cancellable
    let _ = race_cancel(
        cancel_flag,
        cancel_notify,
        tokio::time::timeout(Duration::from_secs(5), resp.bytes()),
    )
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct DeployOutcome {
    pub model_id: String,
    pub model_name: String,
    pub endpoint_url: String,
    /// Returned to internal caller for writing into local `XingYuSettings.ai.api_token`; never logged or synced
    #[serde(skip_serializing)]
    pub api_token: String,
    #[serde(skip_serializing)]
    pub pid: u32,
    #[serde(skip_serializing)]
    pub pid_start_id: String,
    pub port: u16,
    pub backend: String,
    pub status: LocalAiStatus,
}

/// AI06: Re-verifies inside `LocalAiOpLock` right before committing `settings.json` that the
/// exact deployed `DeployOutcome` instance is still the active, ready, alive, authenticated server!
pub fn verify_deployed_instance_active(
    data_dir: &Path,
    outcome: &DeployOutcome,
    _lock: &LocalAiOpLock,
) -> Result<(), String> {
    let Some(st) = read_server_state_strict(data_dir)? else {
        return Err("本机 AI 实例状态已不存在，已取消写入配置".into());
    };
    if !st.ready
        || st.pid != outcome.pid
        || st.pid_start_id != outcome.pid_start_id
        || st.port != outcome.port
        || st.model_id != outcome.model_id
        || st.api_token != outcome.api_token
    {
        return Err("本机 AI 实例已被停止或替换，已取消写入过期配置".into());
    }
    if check_managed_pid_liveness(&st) != ProcessLiveness::AliveMatching {
        return Err("本机 AI 进程在提交配置前已退出，已取消写入失效配置".into());
    }
    if !verify_authenticated_server_ready(st.port, &st.api_token, &st.model_id) {
        return Err("本机 AI 实例在提交配置前健康鉴权未通过，已取消写入失效配置".into());
    }
    Ok(())
}

/// AI01 + AI04 + AI05 + AI06 + AI08: Async one-click deploy callable while caller holds `LocalAiOpLock`
/// continuously across BOTH deploy AND `settings.json` commit!
pub async fn deploy_local_ai_async_with_lock(
    data_dir: &Path,
    model_id: &str,
    mirror_mode: &str,
    gpu_mode: &str,
    lock: &LocalAiOpLock,
) -> Result<DeployOutcome, String> {
    let spec = find_model_spec(model_id).ok_or_else(|| format!("未知模型 ID: {model_id}"))?;
    let ctrl = controller();
    // AI08: NEVER clear `cancel_flag` here — it was initialized atomically when `LocalAiOpLock` was acquired!
    // Check immediately in case Cancel arrived during baseline preparation!
    if ctrl.cancel_flag.load(Ordering::SeqCst) {
        update_progress(|p| {
            p.task_id = 0;
            p.phase = "cancelled".into();
            p.busy = false;
            p.speed_bps = 0;
            p.message = "已取消下载与部署（断点进度已保留，下次点击可续传）".into();
        });
        return Err("用户已取消".into());
    }

    update_progress(|p| {
        p.task_id = lock.task_id();
        p.phase = "downloading_runtime".into();
        p.busy = true;
        p.target_model_id = spec.id.to_string();
        p.downloaded_bytes = 0;
        p.total_bytes = 0;
        p.speed_bps = 0;
        p.percent = 0.0;
        p.mirror_used.clear();
        p.message = format!("正在准备本机 AI 环境与 {}...", spec.name);
    });

    let result: Result<DeployOutcome, String> = async {
        let prefer_cpu = gpu_mode.eq_ignore_ascii_case("cpu");

        // 1. AI01: Ensure official runtime archive is downloaded & matches compile-time pinned `rt_spec.sha256`
        // (Does NOT stop an already-running server until both runtime archive & GGUF model are verified ready!)
        let rt_spec_opt = resolve_runtime_spec(prefer_cpu);
        let verified_archive_opt = if let Some(ref rt_spec) = rt_spec_opt {
            let archive_path = runtime_archive_path(data_dir, rt_spec);
            let urls = vec![("GitHub 官方", rt_spec.url.to_string())];
            download_resumable_verified_async(
                &urls,
                &archive_path,
                rt_spec.size_bytes,
                rt_spec.sha256,
                "downloading_runtime",
                rt_spec.label,
                &ctrl.cancel_flag,
                &ctrl.cancel_notify,
            )
            .await?;
            Some((archive_path, rt_spec.clone()))
        } else if locate_trusted_external_llama_server().is_some() {
            None
        } else {
            return Err(
                "当前平台未提供预编译 llama.cpp 二进制（Intel Mac 请先执行 `brew install llama.cpp`）"
                    .to_string(),
            );
        };

        // 2. Ensure GGUF model is downloaded & SHA-256 verified against compile-time pinned digest
        let model_path = models_dir(data_dir).join(spec.filename);
        let mirror_url = format!(
            "https://hf-mirror.com/{}/resolve/main/{}",
            spec.repo, spec.filename
        );
        let hf_url = format!(
            "https://huggingface.co/{}/resolve/main/{}",
            spec.repo, spec.filename
        );
        let urls: Vec<(&str, String)> =
            if mirror_mode.eq_ignore_ascii_case("hf") || mirror_mode.eq_ignore_ascii_case("official")
            {
            vec![
                ("HuggingFace 官方", hf_url),
                ("中国加速镜像 (hf-mirror)", mirror_url),
            ]
        } else {
            vec![
                ("中国加速镜像 (hf-mirror)", mirror_url),
                ("HuggingFace 官方", hf_url),
            ]
        };
        download_resumable_verified_async(
            &urls,
            &model_path,
            spec.size_bytes,
            spec.sha256,
            "downloading_model",
            spec.name,
            &ctrl.cancel_flag,
            &ctrl.cancel_notify,
        )
        .await?;

        // 3. Stop previous managed server strictly (AI04: abort if cannot stop!)
        stop_local_ai_locked(data_dir)?;

        // 3b. AI01: Re-verify archive SHA-256 and extract clean runtime binaries fresh (or strictly use
        // verified Homebrew binary on Intel Mac — NEVER execute unverified binaries in writable `data_dir`!)
        let server_bin = if let Some((archive_path, rt_spec)) = verified_archive_opt {
            update_progress(|p| {
                p.phase = "extracting_runtime".into();
                p.message = format!("正在校验并重新解压干净的推理引擎：{}...", rt_spec.label);
                p.speed_bps = 0;
            });
            let rt_d = verified_runtime_subdir(data_dir, &rt_spec);
            let cancel_ex = Arc::clone(&ctrl.cancel_flag);
            tokio::task::spawn_blocking(move || {
                extract_runtime_archive_safe(&archive_path, &rt_d, &rt_spec, &cancel_ex)
            })
            .await
            .map_err(|e| format!("解压线程异常: {e}"))??
        } else {
            locate_trusted_external_llama_server().ok_or_else(|| {
                "当前平台未找到受信任的 Homebrew llama-server，已拒绝执行未校验二进制".to_string()
            })?
        };

        let port = allocate_loopback_port()?;
        let api_token = generate_local_api_token()?;
        let endpoint_url = format!("http://127.0.0.1:{port}/v1/chat/completions");

        update_progress(|p| {
            p.phase = "starting_server".into();
            p.message = format!("正在本机 127.0.0.1:{port} 加载 {}...", spec.name);
            p.speed_bps = 0;
            p.percent = 100.0;
        });

        let hw = detect_local_hardware();
        let try_gpu = !prefer_cpu && hw.has_gpu_accel;
        let data_dir_c = data_dir.to_path_buf();
        let server_bin_c = server_bin.clone();
        let model_path_c = model_path.clone();
        let model_id_s = spec.id.to_string();
        let token_c = api_token.clone();
        let log_path_c = server_log_path(data_dir);
        let cancel_c = Arc::clone(&ctrl.cancel_flag);

        let (mut child, mut pending_state) =
            tokio::task::spawn_blocking(move || -> Result<(Child, ServerStateFile), String> {
                if try_gpu {
                    #[cfg(target_os = "macos")]
                    let gpu_label = "Metal GPU 加速";
                    #[cfg(not(target_os = "macos"))]
                    let gpu_label = "Vulkan GPU 加速";

                    match spawn_llama_server_attempt(
                        &data_dir_c,
                        &server_bin_c,
                        &model_path_c,
                        &model_id_s,
                        gpu_label,
                        port,
                        &token_c,
                        99,
                        &log_path_c,
                        &cancel_c,
                    ) {
                        Ok(res) => Ok(res),
                        Err(gpu_err) if !cancel_c.load(Ordering::SeqCst) => {
                            update_progress(|p| {
                                p.phase = "starting_server".into();
                                p.message = format!(
                                    "GPU 加速启动失败（{gpu_err}），自动回退至 CPU 模式加载..."
                                );
                            });
                            spawn_llama_server_attempt(
                                &data_dir_c,
                                &server_bin_c,
                                &model_path_c,
                                &model_id_s,
                                "CPU 回退模式",
                                port,
                                &token_c,
                                0,
                                &log_path_c,
                                &cancel_c,
                            )
                        }
                        Err(e) => Err(e),
                    }
                } else {
                    spawn_llama_server_attempt(
                        &data_dir_c,
                        &server_bin_c,
                        &model_path_c,
                        &model_id_s,
                        "CPU 模式",
                        port,
                        &token_c,
                        0,
                        &log_path_c,
                        &cancel_c,
                    )
                }
            })
            .await
            .map_err(|e| format!("服务启动线程异常: {e}"))??;

        let rollback_spawned = |ch: &mut Child, st: &ServerStateFile| {
            let _ = ch.kill();
            let _ = ch.wait();
            if check_managed_pid_liveness(st) == ProcessLiveness::NotRunningOrMismatch {
                let sp = server_state_path(data_dir);
                if let Ok(Some(cur)) = read_server_state_strict(data_dir) {
                    if cur.pid == st.pid && cur.pid_start_id == st.pid_start_id {
                        let _ = fs::remove_file(&sp);
                    }
                }
            }
        };

        // 4. Pre-warm GPU/Vulkan/Metal shaders while STILL holding `Child` (AI05 + AI08)
        update_progress(|p| {
            p.phase = "starting_server".into();
            p.message = format!("正在预热 {} 推理管线...", spec.name);
        });
        if let Err(warm_err) = warmup_local_server(
            &endpoint_url,
            &api_token,
            spec.id,
            &ctrl.cancel_flag,
            &ctrl.cancel_notify,
        )
        .await
        {
            rollback_spawned(&mut child, &pending_state);
            return Err(warm_err);
        }

        // 5. AI05 + AI08: Re-verify live Child, OS identity, AND authenticated /v1/models AFTER warmup,
        // then ATOMICALLY check `cancel_ctrl` and enter `committing = true` BEFORE promoting `ready: true`!
        if !matches!(child.try_wait(), Ok(None)) {
            rollback_spawned(&mut child, &pending_state);
            return Err("本机 AI 推理进程在预热阶段意外退出，已终止部署并保留原配置".into());
        }
        if check_managed_pid_liveness(&pending_state) != ProcessLiveness::AliveMatching
            || !verify_authenticated_server_ready(port, &api_token, spec.id)
        {
            rollback_spawned(&mut child, &pending_state);
            return Err("本机 AI 预热后健康鉴权校验失败，已回收进程并保留原配置".into());
        }
        {
            let mut cc = ctrl.cancel_ctrl.lock().unwrap_or_else(|e| e.into_inner());
            if cc.cancelled
                || ctrl.cancel_flag.load(Ordering::SeqCst)
                || cc.active_task_id != lock.task_id()
            {
                drop(cc);
                rollback_spawned(&mut child, &pending_state);
                return Err("用户已取消".into());
            }
            cc.committing = true;
        }

        // 6. Atomically promote server.json -> ready: true while still holding Child (AI04)
        pending_state.ready = true;
        if let Err(e) = write_server_state(data_dir, &pending_state) {
            rollback_spawned(&mut child, &pending_state);
            return Err(e);
        }

        // State file durably promoted to ready — hand Child to background reaper thread (zero Unix zombies)
        std::thread::spawn(move || {
            let _ = child.wait();
        });

        let backend = pending_state.backend.clone();
        update_progress(|p| {
            p.task_id = 0;
            p.phase = "ready".into();
            p.busy = false;
            p.target_model_id = spec.id.to_string();
            p.percent = 100.0;
            p.speed_bps = 0;
            p.message = format!("已就绪：{}（{} · 127.0.0.1:{port}）", spec.name, backend);
        });

        Ok(DeployOutcome {
            model_id: spec.id.to_string(),
            model_name: spec.name.to_string(),
            endpoint_url,
            api_token,
            pid: pending_state.pid,
            pid_start_id: pending_state.pid_start_id,
            port,
            backend,
            status: inspect_local_ai_status(data_dir),
        })
    }
    .await;

    if let Err(err) = &result {
        let cancelled = ctrl.cancel_flag.load(Ordering::SeqCst) || err.contains("已取消");
        update_progress(|p| {
            p.task_id = 0;
            p.phase = if cancelled {
                "cancelled".into()
            } else {
                "error".into()
            };
            p.busy = false;
            p.speed_bps = 0;
            p.message = if cancelled {
                "已取消下载与部署（断点进度已保留，下次点击可续传）".into()
            } else {
                err.clone()
            };
        });
    }
    result
}

/// Async one-click deploy acquiring its own `LocalAiOpLock`.
pub async fn deploy_local_ai_async(
    data_dir: &Path,
    model_id: &str,
    mirror_mode: &str,
    gpu_mode: &str,
) -> Result<DeployOutcome, String> {
    let lock = LocalAiOpLock::try_acquire(data_dir)?;
    deploy_local_ai_async_with_lock(data_dir, model_id, mirror_mode, gpu_mode, &lock).await
}

/// Blocking wrapper callable while caller holds `LocalAiOpLock` across FFI settings commit (AI06).
pub fn deploy_local_ai_blocking_with_lock(
    data_dir: &Path,
    model_id: &str,
    mirror_mode: &str,
    gpu_mode: &str,
    lock: &LocalAiOpLock,
) -> Result<DeployOutcome, String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("初始化异步运行时失败: {e}"))?;
    rt.block_on(deploy_local_ai_async_with_lock(
        data_dir,
        model_id,
        mirror_mode,
        gpu_mode,
        lock,
    ))
}

/// Blocking wrapper for standalone tests / callers.
pub fn deploy_local_ai_blocking(
    data_dir: &Path,
    model_id: &str,
    mirror_mode: &str,
    gpu_mode: &str,
) -> Result<DeployOutcome, String> {
    let lock = LocalAiOpLock::try_acquire(data_dir)?;
    deploy_local_ai_blocking_with_lock(data_dir, model_id, mirror_mode, gpu_mode, &lock)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalog_and_runtime_integrity_sha256_and_exact_sizes_valid() {
        assert!(LOCAL_AI_CATALOG.len() >= 6);
        let mut ids = HashSet::new();
        let mut filenames = HashSet::new();
        for m in LOCAL_AI_CATALOG {
            assert!(ids.insert(m.id), "duplicate model id {}", m.id);
            assert!(filenames.insert(m.filename), "duplicate filename {}", m.filename);
            assert!(m.filename.ends_with(".gguf"));
            assert_eq!(m.sha256.len(), 64, "invalid sha256 length for {}", m.id);
            assert!(
                m.sha256.bytes().all(|b| b.is_ascii_hexdigit()),
                "non-hex sha256 for {}",
                m.id
            );
            assert!(m.size_bytes > 100_000_000, "suspicious size for {}", m.id);
            assert_eq!(m.license, "Apache-2.0");
            assert!(is_safe_archive_entry(m.filename));
        }
        if let Some(rt) = resolve_runtime_spec(false) {
            assert!(rt.size_bytes > 10_000_000);
            assert_eq!(rt.sha256.len(), 64);
        }
        if let Some(rt_cpu) = resolve_runtime_spec(true) {
            assert!(rt_cpu.size_bytes > 10_000_000);
            assert_eq!(rt_cpu.sha256.len(), 64);
        }
    }

    #[test]
    fn hardware_recommendation_and_fit_tiers_behave_accurately() {
        assert_eq!(
            recommend_model_for_hardware(8.0, 0.0, false),
            "transliteration-3.0-0.8b"
        );
        assert_eq!(
            recommend_model_for_hardware(16.0, 0.0, false),
            "transliteration-3.0-2b"
        );
        assert_eq!(
            recommend_model_for_hardware(16.0, 6.0, true),
            "transliteration-3.4-4b"
        );
        assert_eq!(
            recommend_model_for_hardware(48.0, 16.0, true),
            "transliteration-3.4-4b"
        );

        let hw_low = LocalHardwareInfo {
            os: "windows".into(),
            arch: "x86_64".into(),
            total_ram_gb: 8.0,
            gpu_name: "Intel UHD".into(),
            gpu_vram_gb: 0.0,
            has_gpu_accel: false,
            runtime_supported: true,
            runtime_note: String::new(),
            recommended_model_id: "transliteration-3.0-0.8b".into(),
        };
        assert_eq!(
            classify_model_fit(&hw_low, find_model_spec("transliteration-3.0-0.8b").unwrap()).0,
            "recommended"
        );
        assert_eq!(
            classify_model_fit(&hw_low, find_model_spec("transliteration-3.5-zh-9b").unwrap()).0,
            "insufficient"
        );

        let hw_high = LocalHardwareInfo {
            os: "windows".into(),
            arch: "x86_64".into(),
            total_ram_gb: 48.0,
            gpu_name: "NVIDIA GeForce RTX 5080".into(),
            gpu_vram_gb: 16.0,
            has_gpu_accel: true,
            runtime_supported: true,
            runtime_note: String::new(),
            recommended_model_id: "transliteration-3.4-4b".into(),
        };
        assert_eq!(
            classify_model_fit(&hw_high, find_model_spec("transliteration-3.4-4b").unwrap()).0,
            "recommended"
        );
        assert_eq!(
            classify_model_fit(&hw_high, find_model_spec("qwen3-8b").unwrap()).0,
            "supported"
        );
    }

    #[test]
    fn archive_path_traversal_guard_rejects_unsafe_entries() {
        assert!(is_safe_archive_entry("llama-server.exe"));
        assert!(is_safe_archive_entry("build/bin/llama-server"));
        assert!(!is_safe_archive_entry("../evil.dll"));
        assert!(!is_safe_archive_entry("a/../../evil.exe"));
        assert!(!is_safe_archive_entry("/etc/passwd"));
        assert!(!is_safe_archive_entry("\\Windows\\System32\\cmd.exe"));
        assert!(!is_safe_archive_entry("C:\\evil.exe"));
        assert!(!is_safe_archive_entry(""));
    }

    #[test]
    fn detect_hardware_and_token_generation_and_op_lock_work() {
        let hw = detect_local_hardware();
        assert!(hw.total_ram_gb >= 1.0);
        assert!(find_model_spec(&hw.recommended_model_id).is_some());

        let t1 = generate_local_api_token().unwrap();
        let t2 = generate_local_api_token().unwrap();
        assert!(t1.starts_with("xy_local_"));
        assert_eq!(t1.len(), 73);
        assert_ne!(t1, t2);

        // AI06: Second concurrent acquire fails cleanly and releases on drop
        let tmp = std::env::temp_dir().join(format!("xy_op_lock_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        {
            let _g1 = LocalAiOpLock::try_acquire(&tmp).expect("first acquire");
            assert!(LocalAiOpLock::try_acquire(&tmp).is_err());
        }
        let _g2 = LocalAiOpLock::try_acquire(&tmp).expect("re-acquire after drop");
        drop(_g2);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn runtime_archive_integrity_and_managed_request_guards_work() {
        let tmp = std::env::temp_dir().join(format!("xy_r3_guards_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        // AI01: extract_runtime_archive_safe MUST reject tampered/wrong-size/wrong-SHA archive!
        if let Some(rt_spec) = resolve_runtime_spec(false) {
            let fake_arch = runtime_archive_path(&tmp, &rt_spec);
            fs::create_dir_all(fake_arch.parent().unwrap()).unwrap();
            fs::write(&fake_arch, b"tampered-archive").unwrap();
            let cancel = AtomicBool::new(false);
            assert!(
                extract_runtime_archive_safe(&fake_arch, &runtime_dir(&tmp), &rt_spec, &cancel)
                    .is_err()
            );
        }

        // AI04: Corrupt server.json MUST fail strict read & abort stop/delete/uninstall (never silently None!)
        fs::create_dir_all(local_ai_root(&tmp)).unwrap();
        fs::write(server_state_path(&tmp), b"{corrupt-json").unwrap();
        assert!(read_server_state_strict(&tmp).is_err());
        assert!(stop_local_ai(&tmp).is_err());
        assert!(uninstall_local_ai_runtime(&tmp).is_err());
        let _ = fs::remove_file(server_state_path(&tmp));
        assert!(read_server_state_strict(&tmp).unwrap().is_none());

        // AI02A: Managed xy_local_* token rejected on dead port, external host, AND loopback aliases (127.0.0.2 / [::1] / localhost)!
        let tok = generate_local_api_token().unwrap();
        for bad_url in [
            "http://127.0.0.1:18791/v1/chat/completions",
            "http://127.0.0.2:18791/v1/chat/completions",
            "http://[::1]:18791/v1/chat/completions",
            "http://localhost:18791/v1/chat/completions",
            "https://127.0.0.1:18791/v1/chat/completions",
            "https://evil.example.com/v1/chat/completions",
        ] {
            assert!(
                verify_managed_local_ai_request_target(&tmp, bad_url, &tok).is_err(),
                "must reject managed token against {bad_url}"
            );
        }
        // External non-managed gateway is unaffected
        assert!(verify_managed_local_ai_request_target(
            &tmp,
            "https://api.example.com/v1/chat/completions",
            "sk-user-external-key"
        )
        .is_ok());

        // AI02C: disable_matching_managed_ai_settings clears enabled, token, endpoint_url, model_name, model_label!
        let stopped = StoppedManagedEndpoint {
            endpoint_url: "http://127.0.0.1:18791/v1/chat/completions".into(),
            api_token: tok.clone(),
            model_id: "transliteration-3.4-4b".into(),
            port: 18791,
        };
        let mut s_managed = XingYuSettings::default();
        s_managed.ai.enabled = true;
        s_managed.ai.endpoint_url = stopped.endpoint_url.clone();
        s_managed.ai.api_token = tok.clone();
        s_managed.ai.model_name = "transliteration-3.4-4b".into();
        s_managed.ai.model_label = "多语全能推荐 4B".into();
        assert!(disable_matching_managed_ai_settings(
            &mut s_managed,
            Some(&stopped),
            None,
            false
        ));
        assert!(!s_managed.ai.enabled);
        assert!(s_managed.ai.api_token.is_empty());
        assert!(s_managed.ai.endpoint_url.is_empty());
        assert!(s_managed.ai.model_name.is_empty());
        assert!(s_managed.ai.model_label.is_empty());

        let mut s_custom = XingYuSettings::default();
        s_custom.ai.enabled = true;
        s_custom.ai.endpoint_url = "https://my-nas.example.com/v1/chat/completions".into();
        s_custom.ai.api_token = "sk-custom".into();
        assert!(!disable_matching_managed_ai_settings(
            &mut s_custom,
            Some(&stopped),
            None,
            true
        ));
        assert!(s_custom.ai.enabled);
        assert_eq!(s_custom.ai.api_token, "sk-custom");
        assert_eq!(
            s_custom.ai.endpoint_url,
            "https://my-nas.example.com/v1/chat/completions"
        );

        // AI08: Task-scoped cancel rejects wrong task_id, preserves prep-phase cancel, and wakes async wait immediately!
        {
            let lock = LocalAiOpLock::try_acquire(&tmp).expect("acquire for cancel test");
            let tid = lock.task_id();
            assert!(!cancel_current_task(Some(tid + 999)));
            assert!(cancel_current_task(Some(tid)));
            // Must reject deploy immediately without clearing cancel flag!
            let rt_c = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let err = rt_c
                .block_on(deploy_local_ai_async_with_lock(
                    &tmp,
                    "transliteration-3.0-0.8b",
                    "auto",
                    "auto",
                    &lock,
                ))
                .unwrap_err();
            assert!(err.contains("已取消"), "expected prep cancel, got: {err}");
        }

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let flag = Arc::new(AtomicBool::new(false));
        let notify = Arc::new(Notify::new());
        let flag_c = Arc::clone(&flag);
        let notify_c = Arc::clone(&notify);
        let elapsed = rt.block_on(async move {
            let t0 = Instant::now();
            let jh = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(30)).await;
                flag_c.store(true, Ordering::SeqCst);
                notify_c.notify_waiters();
            });
            let res = race_cancel(
                &flag,
                &notify,
                tokio::time::sleep(Duration::from_secs(30)),
            )
            .await;
            let _ = jh.await;
            assert!(res.is_err());
            t0.elapsed()
        });
        assert!(
            elapsed < Duration::from_secs(2),
            "cancel wakeup took too long: {elapsed:?}"
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    #[ignore = "requires live internet access to download llama.cpp + 0.8B GGUF (~530 MB)"]
    fn live_deploy_and_convert_local_ai_0_8b() {
        let tmp = std::env::temp_dir().join(format!("xy_local_ai_live_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).expect("create temp dir");

        let hw = detect_local_hardware();
        println!(
            "HW: ram={:.1}GB gpu={} vram={:.1}GB accel={} rec={}",
            hw.total_ram_gb, hw.gpu_name, hw.gpu_vram_gb, hw.has_gpu_accel, hw.recommended_model_id
        );

        let out = deploy_local_ai_blocking(&tmp, "transliteration-3.0-0.8b", "auto", "auto")
            .expect("live deploy 0.8b");
        println!(
            "DEPLOYED: id={} port={} backend={} endpoint={} disk={}B",
            out.model_id, out.port, out.backend, out.endpoint_url, out.status.total_disk_bytes
        );
        assert!(out.status.server_running);
        assert!(out.status.server_healthy);
        assert_eq!(out.status.active_model_id, "transliteration-3.0-0.8b");
        assert!(out.api_token.starts_with("xy_local_"));

        let ai = crate::ai_client::AiClient::new();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let req = crate::ai_client::AiRequest {
            raw_code: "jintian xiawu zai GitHub shang tijiao Rust daima".into(),
            mode: "mixed".into(),
            input_mode: Some("quanpin".into()),
            shuangpin_scheme: None,
            context: None,
            rejected_outputs: Vec::new(),
            model_name: out.model_id.clone(),
            brand_case_autocorrect: true,
        };
        let res = rt
            .block_on(ai.convert(&out.endpoint_url, &out.api_token, 12000, req))
            .expect("live AI convert");
        println!("LIVE_CONVERT ({} ms): {}", res.latency_ms, res.text);
        assert!(!res.text.is_empty());
        assert!(!res.text.contains("<think>"));
        // Verify unauthenticated request is rejected by llama-server
        let unauth_req = crate::ai_client::AiRequest {
            raw_code: "nihao".into(),
            mode: "mixed".into(),
            input_mode: Some("quanpin".into()),
            shuangpin_scheme: None,
            context: None,
            rejected_outputs: Vec::new(),
            model_name: out.model_id.clone(),
            brand_case_autocorrect: true,
        };
        assert!(rt
            .block_on(ai.convert(&out.endpoint_url, "", 5000, unauth_req))
            .is_err());

        let stopped = stop_local_ai(&tmp).expect("stop local ai");
        assert!(stopped);
        let freed_m = delete_local_ai_model(&tmp, "transliteration-3.0-0.8b").expect("delete model");
        let freed_r = uninstall_local_ai_runtime(&tmp).expect("uninstall runtime");
        println!("CLEANUP: model_freed={}B runtime_freed={}B", freed_m, freed_r);
        assert!(freed_m >= 500_000_000);
        assert!(freed_r > 1_000_000);
        let _ = fs::remove_dir_all(&tmp);
    }
}
