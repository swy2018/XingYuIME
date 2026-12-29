use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Trims whitespace and strips an accidental leading `Bearer ` prefix (case-insensitive)
/// so pasting `Bearer <token>` into a settings box never sends `Authorization: Bearer Bearer ...`.
pub fn normalize_api_token(raw: &str) -> &str {
    let s = raw.trim();
    if let Some(rest) = s
        .get(..6)
        .filter(|p| p.eq_ignore_ascii_case("bearer"))
        .and_then(|_| s.get(6..))
    {
        if rest.starts_with(char::is_whitespace) {
            return rest.trim();
        }
    }
    s
}

/// AND13: Unified transport policy across all platforms (Windows/macOS/Android/iOS):
/// - Allows `https://` for any host.
/// - Allows `http://` without an API token (e.g. local Ollama/llama.cpp without auth).
/// - When `http://` carries a non-empty Bearer token, strictly parses the host and allows ONLY
///   loopback (`127.0.0.0/8`, `::1`), RFC1918 private IPv4 (`10/8`, `172.16/12`, `192.168/16`),
///   link-local (`169.254/16`, `fe80::/10`), ULA IPv6 (`fc00::/7`), `localhost`, or `*.local`.
///   Never uses prefix string matching!
pub fn validate_ai_endpoint_transport(endpoint_url: &str, api_token: &str) -> Result<String, String> {
    let clean = endpoint_url.trim().trim_end_matches('/');
    if clean.is_empty() {
        return Err("未配置 AI 推理服务地址".into());
    }
    let parsed = reqwest::Url::parse(clean).map_err(|_| "AI 接口地址格式无效".to_string())?;
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        return Err("AI 接口仅支持 http:// 或 https:// 协议".into());
    }
    let host_raw = parsed
        .host_str()
        .ok_or_else(|| "AI 接口地址缺少主机名".to_string())?;
    if scheme == "http" && !normalize_api_token(api_token).is_empty() {
        let host_unbracketed = host_raw.trim_start_matches('[').trim_end_matches(']');
        let is_local_or_private = if let Ok(ip) = host_unbracketed.parse::<IpAddr>() {
            match ip {
                IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
                IpAddr::V6(v6) => {
                    let seg0 = v6.segments()[0];
                    let is_ula = (seg0 & 0xfe00) == 0xfc00;
                    let is_link_local = (seg0 & 0xffc0) == 0xfe80;
                    v6.is_loopback()
                        || is_ula
                        || is_link_local
                        || v6
                            .to_ipv4_mapped()
                            .map(|v4| v4.is_loopback() || v4.is_private() || v4.is_link_local())
                            .unwrap_or(false)
                }
            }
        } else {
            let lower = host_unbracketed.trim_end_matches('.').to_ascii_lowercase();
            lower == "localhost" || (lower.len() > 6 && lower.ends_with(".local"))
        };
        if !is_local_or_private {
            return Err("安全策略：公网地址携带 API Token 时必须使用 HTTPS，禁止通过明文 HTTP 发送密钥".into());
        }
    }
    Ok(clean.to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiRequest {
    pub raw_code: String,
    pub mode: String, // "mixed" | "ja"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_mode: Option<String>, // "quanpin" | "shuangpin"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shuangpin_scheme: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub rejected_outputs: Vec<String>,
    #[serde(skip)]
    pub brand_case_autocorrect: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiResult {
    pub text: String,
    pub latency_ms: u64,
    pub mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiHealthReport {
    pub reachable: bool,
    pub latency_ms: u64,
    pub detail: String,
}

#[derive(Debug, thiserror::Error)]
pub enum AiError {
    #[error("AI endpoint not configured")]
    NotConfigured,
    #[error("AI offline cooldown")]
    Cooldown,
    #[error("Cancelled by newer keystroke")]
    Cancelled,
    #[error("No alternative candidate")]
    NoAlternative,
    #[error("HTTP error: {0}")]
    Http(String),
}

pub struct AiClient {
    http: reqwest::Client,
    generation: AtomicU64,
    last_fail_epoch: AtomicI64,
    cooldown_sec: i64,
}

impl AiClient {
    pub fn new() -> Self {
        // AND13: Disable automatic HTTP redirects so an HTTPS endpoint can NEVER downgrade
        // to plain HTTP (or cross-host redirect) while forwarding `Authorization: Bearer` tokens!
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_millis(800))
            .pool_idle_timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| {
                reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                    .expect("reqwest client build")
            });
        Self {
            http,
            generation: AtomicU64::new(0),
            last_fail_epoch: AtomicI64::new(0),
            cooldown_sec: 5,
        }
    }

    /// Cancels any older in-flight AI request (called on every new keystroke or Esc).
    pub fn cancel_inflight(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub async fn convert(
        &self,
        endpoint_url: &str,
        api_token: &str,
        timeout_ms: u64,
        req: AiRequest,
    ) -> Result<AiResult, AiError> {
        let my_gen = self.cancel_inflight();
        self.convert_with_gen(endpoint_url, api_token, timeout_ms, req, my_gen)
            .await
    }

    pub async fn convert_with_gen(
        &self,
        endpoint_url: &str,
        api_token: &str,
        timeout_ms: u64,
        req: AiRequest,
        my_gen: u64,
    ) -> Result<AiResult, AiError> {
        let clean_url = match validate_ai_endpoint_transport(endpoint_url, api_token) {
            Ok(u) => u,
            Err(_e) if endpoint_url.trim().is_empty() => return Err(AiError::NotConfigured),
            Err(e) => return Err(AiError::Http(e)),
        };
        let now = chrono::Utc::now().timestamp();
        let last_fail = self.last_fail_epoch.load(Ordering::Relaxed);
        if last_fail > 0 && (now - last_fail) < self.cooldown_sec {
            return Err(AiError::Cooldown);
        }
        if self.current_generation() != my_gen {
            return Err(AiError::Cancelled);
        }

        let norm_token = normalize_api_token(api_token);
        let started = Instant::now();
        let mut builder = self
            .http
            .post(&clean_url)
            .timeout(Duration::from_millis(timeout_ms.clamp(1000, 30000)))
            .json(&req);
        if !norm_token.is_empty() {
            builder = builder.bearer_auth(norm_token);
        }

        let resp = match builder.send().await {
            Ok(r) => r,
            Err(e) => {
                if self.current_generation() != my_gen {
                    return Err(AiError::Cancelled);
                }
                self.last_fail_epoch.store(chrono::Utc::now().timestamp(), Ordering::Relaxed);
                return Err(AiError::Http(e.to_string()));
            }
        };

        if self.current_generation() != my_gen {
            return Err(AiError::Cancelled);
        }
        if !resp.status().is_success() {
            return Err(AiError::Http(format!("HTTP {}", resp.status().as_u16())));
        }

        let val: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| AiError::Http(e.to_string()))?;

        if self.current_generation() != my_gen {
            return Err(AiError::Cancelled);
        }

        let raw_text = val
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if raw_text == "UNIMETYPE_NO_ALTERNATIVE" {
            return Err(AiError::NoAlternative);
        }
        if raw_text.is_empty() {
            let err = val
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("empty response");
            return Err(AiError::Http(err.to_string()));
        }
        let text = if req.mode == "ja" {
            polish_ai_output(&raw_text, req.brand_case_autocorrect, false)
        } else {
            polish_ai_output(&raw_text, req.brand_case_autocorrect, true)
        };

        let latency_ms = val
            .get("latency_ms")
            .and_then(|v| v.as_u64())
            .unwrap_or_else(|| started.elapsed().as_millis() as u64);

        Ok(AiResult {
            text,
            latency_ms,
            mode: req.mode,
        })
    }

    pub async fn health_check(&self, endpoint_url: &str, api_token: &str) -> AiHealthReport {
        let clean = match validate_ai_endpoint_transport(endpoint_url, api_token) {
            Ok(u) => u,
            Err(detail) => {
                return AiHealthReport {
                    reachable: false,
                    latency_ms: 0,
                    detail,
                };
            }
        };
        let norm_token = normalize_api_token(api_token);
        let (is_convert_endpoint, health_url) = derive_health_check_target(&clean);
        let started = Instant::now();
        let mut req = self.http.get(&health_url).timeout(Duration::from_secs(3));
        if !norm_token.is_empty() {
            req = req.bearer_auth(norm_token);
        }
        match req.send().await {
            Ok(resp) => {
                let status_code = resp.status().as_u16();
                let ok = resp.status().is_success();
                let body = resp.text().await.unwrap_or_default();
                if !ok {
                    return AiHealthReport {
                        reachable: false,
                        latency_ms: started.elapsed().as_millis() as u64,
                        detail: if status_code == 401 || status_code == 403 {
                            format!("HTTP {status_code} 鉴权失败，请检查 API Token 是否填写正确")
                        } else {
                            format!("HTTP {} {}", status_code, body.chars().take(80).collect::<String>())
                        },
                    };
                }
                // Probe /v1/convert auth when /health succeeded so an unauthenticated /health endpoint
                // never hides a missing or wrong Bearer token (HTTP 401/403)!
                if is_convert_endpoint {
                    let probe_req = AiRequest {
                        raw_code: "ni".into(),
                        mode: "mixed".into(),
                        input_mode: None,
                        shuangpin_scheme: None,
                        context: None,
                        rejected_outputs: Vec::new(),
                        brand_case_autocorrect: true,
                    };
                    let mut auth_req = self
                        .http
                        .post(&clean)
                        .timeout(Duration::from_secs(5))
                        .json(&probe_req);
                    if !norm_token.is_empty() {
                        auth_req = auth_req.bearer_auth(norm_token);
                    }
                    match auth_req.send().await {
                        Ok(auth_resp) => {
                            let a_code = auth_resp.status().as_u16();
                            if a_code == 401 || a_code == 403 {
                                return AiHealthReport {
                                    reachable: false,
                                    latency_ms: started.elapsed().as_millis() as u64,
                                    detail: format!("HTTP {a_code} 鉴权失败：服务在线但 API Token 缺失或不正确"),
                                };
                            }
                            if !auth_resp.status().is_success() {
                                let abody = auth_resp.text().await.unwrap_or_default();
                                return AiHealthReport {
                                    reachable: false,
                                    latency_ms: started.elapsed().as_millis() as u64,
                                    detail: format!(
                                        "HTTP {} (/v1/convert) {}",
                                        a_code,
                                        abody.chars().take(80).collect::<String>()
                                    ),
                                };
                            }
                        }
                        Err(e) => {
                            return AiHealthReport {
                                reachable: false,
                                latency_ms: started.elapsed().as_millis() as u64,
                                detail: format!("健康检查通过，但 /v1/convert 探测失败: {e}"),
                            };
                        }
                    }
                }
                let total_ms = started.elapsed().as_millis() as u64;
                AiHealthReport {
                    reachable: true,
                    latency_ms: total_ms,
                    detail: format!("连通正常 ({total_ms} ms)"),
                }
            }
            Err(e) => AiHealthReport {
                reachable: false,
                latency_ms: started.elapsed().as_millis() as u64,
                detail: format!("连接失败: {e}"),
            },
        }
    }
}

/// R14: Parse endpoint URL properly so query strings/trailing slashes like
/// `/v1/convert?tenant=test` still map to `/health` while POST auth probing preserves `&clean`.
fn derive_health_check_target(clean_url: &str) -> (bool, String) {
    if let Ok(mut parsed) = reqwest::Url::parse(clean_url) {
        let trimmed_path = parsed.path().trim_end_matches('/').to_string();
        if let Some(prefix) = trimmed_path.strip_suffix("/v1/convert") {
            let health_path = if prefix.is_empty() {
                "/health".to_string()
            } else {
                format!("{prefix}/health")
            };
            parsed.set_path(&health_path);
            parsed.set_query(None);
            parsed.set_fragment(None);
            return (true, parsed.to_string());
        }
        return (false, clean_url.to_string());
    }
    let is_convert = clean_url.ends_with("/v1/convert");
    let health_url = clean_url
        .strip_suffix("/v1/convert")
        .map(|base| format!("{base}/health"))
        .unwrap_or_else(|| clean_url.to_string());
    (is_convert, health_url)
}

impl Default for AiClient {
    fn default() -> Self {
        Self::new()
    }
}

fn canonical_brand_case(word: &str) -> Option<&'static str> {
    // Only normalize all-lowercase tokens so intentional user/model casing (e.g. "iOS", "MyApp") is preserved.
    if !word.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) {
        return None;
    }
    match word {
        "rust" => Some("Rust"),
        "windows" => Some("Windows"),
        "win11" => Some("Win11"),
        "win10" => Some("Win10"),
        "macos" => Some("macOS"),
        "ios" => Some("iOS"),
        "ipados" => Some("iPadOS"),
        "iphone" => Some("iPhone"),
        "ipad" => Some("iPad"),
        "macbook" => Some("MacBook"),
        "macbookpro" => Some("MacBook Pro"),
        "android" => Some("Android"),
        "linux" => Some("Linux"),
        "ubuntu" => Some("Ubuntu"),
        "debian" => Some("Debian"),
        "github" => Some("GitHub"),
        "gitlab" => Some("GitLab"),
        "typescript" => Some("TypeScript"),
        "javascript" => Some("JavaScript"),
        "python" => Some("Python"),
        "golang" => Some("Golang"),
        "swift" => Some("Swift"),
        "swiftui" => Some("SwiftUI"),
        "kotlin" => Some("Kotlin"),
        "flutter" => Some("Flutter"),
        "react" => Some("React"),
        "nextjs" => Some("Next.js"),
        "nodejs" => Some("Node.js"),
        "tauri" => Some("Tauri"),
        "electron" => Some("Electron"),
        "docker" => Some("Docker"),
        "kubernetes" => Some("Kubernetes"),
        "k8s" => Some("K8s"),
        "xcode" => Some("Xcode"),
        "vscode" => Some("VS Code"),
        "chrome" => Some("Chrome"),
        "chromium" => Some("Chromium"),
        "edge" => Some("Edge"),
        "safari" => Some("Safari"),
        "firefox" => Some("Firefox"),
        "google" => Some("Google"),
        "apple" => Some("Apple"),
        "microsoft" => Some("Microsoft"),
        "nvidia" => Some("NVIDIA"),
        "rtx" => Some("RTX"),
        "steam" => Some("Steam"),
        "claude" => Some("Claude"),
        "codex" => Some("Codex"),
        "gemini" => Some("Gemini"),
        "openai" => Some("OpenAI"),
        "chatgpt" => Some("ChatGPT"),
        "antigravity" => Some("Antigravity"),
        "comfyui" => Some("ComfyUI"),
        "deepseek" => Some("DeepSeek"),
        "qwen" => Some("Qwen"),
        "ollama" => Some("Ollama"),
        "cursor" => Some("Cursor"),
        "istoreos" => Some("iStoreOS"),
        "fnos" => Some("fnOS"),
        "flclash" => Some("FlClash"),
        "mihomo" => Some("Mihomo"),
        "adguard" => Some("AdGuard"),
        "pytorch" => Some("PyTorch"),
        "onnx" => Some("ONNX"),
        "lora" => Some("LoRA"),
        "sdxl" => Some("SDXL"),
        "gguf" => Some("GGUF"),
        "llama" => Some("Llama"),
        "lmstudio" => Some("LM Studio"),
        "huggingface" => Some("HuggingFace"),
        "proxmox" => Some("Proxmox"),
        "pve" => Some("PVE"),
        "nas" => Some("NAS"),
        "api" => Some("API"),
        "sdk" => Some("SDK"),
        "cli" => Some("CLI"),
        "gui" => Some("GUI"),
        "ui" => Some("UI"),
        "ux" => Some("UX"),
        "ai" => Some("AI"),
        "llm" => Some("LLM"),
        "pc" => Some("PC"),
        "cpu" => Some("CPU"),
        "gpu" => Some("GPU"),
        "vram" => Some("VRAM"),
        "ram" => Some("RAM"),
        "ssd" => Some("SSD"),
        "sql" => Some("SQL"),
        "sqlite" => Some("SQLite"),
        "postgres" | "postgresql" => Some("PostgreSQL"),
        "redis" => Some("Redis"),
        "nginx" => Some("Nginx"),
        "http" => Some("HTTP"),
        "https" => Some("HTTPS"),
        "json" => Some("JSON"),
        "yaml" => Some("YAML"),
        "html" => Some("HTML"),
        "css" => Some("CSS"),
        "direct2d" => Some("Direct2D"),
        "directwrite" => Some("DirectWrite"),
        "winui" => Some("WinUI"),
        "rime" => Some("Rime"),
        "ff14" => Some("FF14"),
        "ffxiv" => Some("FFXIV"),
        "cs2" => Some("CS2"),
        "dota2" => Some("Dota2"),
        "wow" => Some("WoW"),
        _ => None,
    }
}

fn is_han(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
}

/// AI03: Shared protected-span detector for URLs (including non-ASCII/CJK URLs),
/// Windows/POSIX file paths, emails, snake_case, and kebab-case identifiers.
fn collect_protected_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let len = text.len();
    // AI03: Shared protected-span detector covering URLs/IRIs, Windows/POSIX paths (incl. CJK segments),
    // emails (incl. `+` tags), snake_case, and kebab-case identifiers.
    let mut i = 0usize;
    while i < len {
        let rest = &text[i..];
        let ch = rest.chars().next().unwrap();
        // 1. URL/IRI starting with http://, https://, or ftp://
        //    Preserves IRI segments containing CJK (e.g. `https://example.com/中文`, `https://example.com/wiki/中文123`),
        //    while trimming pure trailing Chinese prose attached directly to an ASCII word (e.g. `.../vscode看看`).
        if rest.starts_with("http://") || rest.starts_with("https://") || rest.starts_with("ftp://") {
            let start = i;
            while i < len {
                let c = text[i..].chars().next().unwrap();
                if c.is_whitespace()
                    || matches!(
                        c,
                        '，' | '。' | '！' | '？' | '；' | '：' | '（' | '）' | '【' | '】' | '《' | '》' | '、' | '"' | '\'' | '<' | '>' | ')' | ']'
                    )
                {
                    break;
                }
                i += c.len_utf8();
            }
            let mut end = i;
            let raw_url = &text[start..end];
            // Separate trailing Chinese prose after an ASCII URL segment (e.g. `https://example.com/api/vscode看看`),
            // while preserving CJK IRI paths like `https://zh.wikipedia.org/wiki/中文` (preceded by '/').
            if raw_url.chars().last().map(is_han).unwrap_or(false) {
                let mut trim_pos = raw_url.len();
                for (idx, c) in raw_url.char_indices().rev() {
                    if is_han(c) {
                        trim_pos = idx;
                    } else {
                        if c.is_ascii_alphanumeric() && raw_url[..trim_pos].is_ascii() {
                            end = start + trim_pos;
                        }
                        break;
                    }
                }
            }
            i = end;
            ranges.push((start, end));
            continue;
        }
        // 2. Windows drive/UNC path or POSIX absolute path (incl. mixed CJK path segments like /tmp/中文rust项目)
        let is_win_drive = ch.is_ascii_alphabetic()
            && rest.as_bytes().get(1) == Some(&b':')
            && matches!(rest.as_bytes().get(2), Some(b'\\') | Some(b'/'));
        let is_unc = rest.starts_with("\\\\");
        let is_posix_abs = ch == '/'
            && rest
                .chars()
                .nth(1)
                .map(|n| !n.is_whitespace() && !matches!(n, '，' | '。' | '！' | '？' | '；' | '/' | ')' | ']'))
                .unwrap_or(false);
        if is_win_drive || is_unc || is_posix_abs {
            let start = i;
            while i < len {
                let c = text[i..].chars().next().unwrap();
                if c.is_whitespace()
                    || matches!(c, '，' | '。' | '！' | '？' | '；' | '、' | '"' | '\'' | '<' | '>' | ')' | ']')
                {
                    break;
                }
                i += c.len_utf8();
            }
            ranges.push((start, i));
            continue;
        }
        // 3. Contiguous ASCII token that is a relative path, email (incl. `+` tags), domain/version, snake_case, or kebab-case identifier
        if ch.is_ascii_alphanumeric() || matches!(ch, '/' | '\\' | '@' | '_' | '-' | '.' | '+') {
            let start = i;
            while i < len {
                let c = text[i..].chars().next().unwrap();
                if c.is_ascii_alphanumeric()
                    || matches!(c, '/' | '\\' | '@' | ':' | '.' | '_' | '-' | '+' | '?' | '&' | '=' | '%')
                {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            let span = &text[start..i];
            let has_internal_hyphen = span.contains('-')
                && !span.starts_with('-')
                && !span.ends_with('-')
                && span.bytes().any(|b| b.is_ascii_alphanumeric());
            let is_protected = span.contains("://")
                || span.contains('/')
                || span.contains('\\')
                || span.contains('@')
                || span.contains('_')
                || has_internal_hyphen
                || (span.contains('.') && !span.ends_with('.'));
            if is_protected {
                ranges.push((start, i));
            }
            continue;
        }
        i += ch.len_utf8();
    }
    ranges
}

/// Deterministic post-processing for AI mixed-language outputs:
/// 1) Auto-capitalizes standard technical/brand terms at standalone ASCII word boundaries (`rust` -> `Rust`, `windows` -> `Windows`),
///    sharing one unified protected-span detector across BOTH passes so URLs (incl. CJK URLs),
///    Windows/POSIX paths, emails, snake_case, and kebab-case identifiers stay 100% untouched (AI03).
/// 2) Inserts clean CJK↔Latin spacing (盘古之白) in Chinese mixed mode (`我用 Rust 写了一个 Windows 原生...`).
pub fn polish_ai_output(text: &str, brand_case: bool, cjk_latin_space: bool) -> String {
    let protected = collect_protected_ranges(text);
    // Split into (segment, is_protected) chunks
    let mut chunks: Vec<(&str, bool)> = Vec::new();
    let mut pos = 0usize;
    for &(s, e) in &protected {
        if s > pos {
            chunks.push((&text[pos..s], false));
        }
        chunks.push((&text[s..e], true));
        pos = e;
    }
    if pos < text.len() {
        chunks.push((&text[pos..], false));
    }

    let mut processed: Vec<(String, bool)> = Vec::with_capacity(chunks.len());
    for (seg, is_prot) in chunks {
        if is_prot || !brand_case {
            processed.push((seg.to_string(), is_prot));
            continue;
        }
        let mut cased = String::with_capacity(seg.len() + 8);
        let bytes = seg.as_bytes();
        let mut j = 0usize;
        while j < bytes.len() {
            let c = seg[j..].chars().next().unwrap();
            if c.is_ascii_alphanumeric() {
                let ws = j;
                while j < bytes.len() && bytes[j].is_ascii_alphanumeric() {
                    j += 1;
                }
                let word = &seg[ws..j];
                if let Some(canon) = canonical_brand_case(word) {
                    cased.push_str(canon);
                } else {
                    cased.push_str(word);
                }
            } else {
                cased.push(c);
                j += c.len_utf8();
            }
        }
        processed.push((cased, false));
    }

    if !cjk_latin_space {
        return processed.into_iter().map(|(s, _)| s).collect();
    }

    let mut out = String::with_capacity(text.len() + 16);
    for (seg, is_prot) in processed {
        if is_prot {
            // Never insert spaces inside protected URLs/paths/identifiers!
            // Add clean boundary space only outside the protected span when adjacent to Han.
            if let (Some(prev), Some(first)) = (out.chars().last(), seg.chars().next()) {
                if is_han(prev) && first.is_ascii_alphanumeric() {
                    out.push(' ');
                }
            }
            out.push_str(&seg);
        } else {
            let mut prev = out.chars().last();
            for ch in seg.chars() {
                if let Some(p) = prev {
                    let need_space = (is_han(p) && ch.is_ascii_alphanumeric())
                        || (p.is_ascii_alphanumeric() && is_han(ch));
                    if need_space {
                        out.push(' ');
                    }
                }
                out.push(ch);
                prev = Some(ch);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polish_ai_output_fixes_tech_casing_and_pangu_spacing() {
        assert_eq!(
            polish_ai_output("我用rust写了一个windows原生多标签文件管理器", true, true),
            "我用 Rust 写了一个 Windows 原生多标签文件管理器"
        );
        assert_eq!(
            polish_ai_output("我把comfyui接进了antigravity", true, true),
            "我把 ComfyUI 接进了 Antigravity"
        );
        // AI03: Respects brand_case=false and protects URLs (incl. CJK URLs), Windows/POSIX paths, emails, kebab/snake ids
        assert_eq!(
            polish_ai_output("打开https://example.com/api/vscode看看", true, true),
            "打开 https://example.com/api/vscode 看看"
        );
        assert_eq!(
            polish_ai_output("请访问https://example.com/wiki/中文rust路径 谢谢", true, true),
            "请访问 https://example.com/wiki/中文rust路径 谢谢"
        );
        assert_eq!(
            polish_ai_output("请访问https://example.com/中文测试 谢谢", true, true),
            "请访问 https://example.com/中文测试 谢谢"
        );
        assert_eq!(
            polish_ai_output("路径在C:\\Users\\rust\\windows项目里", true, true),
            "路径在 C:\\Users\\rust\\windows项目里"
        );
        assert_eq!(
            polish_ai_output("这是my-rust-windows工具", true, true),
            "这是 my-rust-windows 工具"
        );
        assert_eq!(
            polish_ai_output("我用rust写代码", false, true),
            "我用 rust 写代码"
        );
        assert_eq!(
            polish_ai_output("rustでwindowsアプリを作る", true, false),
            "RustでWindowsアプリを作る"
        );
    }

    #[test]
    fn normalize_api_token_strips_optional_bearer_prefix_utf8_safely() {
        assert_eq!(normalize_api_token("  xy_secret_123  "), "xy_secret_123");
        assert_eq!(normalize_api_token("Bearer xy_secret_123"), "xy_secret_123");
        assert_eq!(normalize_api_token("  bearer\t xy_secret_123 \n"), "xy_secret_123");
        assert_eq!(normalize_api_token("Bearer"), "Bearer");
        assert_eq!(normalize_api_token("中文密钥"), "中文密钥");
        assert_eq!(normalize_api_token("   "), "");
        assert!(validate_ai_endpoint_transport("http://10.3.22.3:18790/v1/convert", "Bearer xy_secret").is_ok());
        assert!(validate_ai_endpoint_transport("http://8.8.8.8:18790/v1/convert", "Bearer xy_secret").is_err());

        // R14: Query strings & trailing slashes on /v1/convert still derive /health and keep POST auth probing
        assert_eq!(
            derive_health_check_target("http://10.3.22.3:18790/v1/convert?tenant=test"),
            (true, "http://10.3.22.3:18790/health".to_string())
        );
        assert_eq!(
            derive_health_check_target("https://ai.example.com/proxy/v1/convert/?k=1"),
            (true, "https://ai.example.com/proxy/health".to_string())
        );
        assert_eq!(
            derive_health_check_target("https://ai.example.com/custom?foo=1"),
            (false, "https://ai.example.com/custom?foo=1".to_string())
        );
    }
}
