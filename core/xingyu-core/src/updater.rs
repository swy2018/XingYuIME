use crate::schema_compiler::Sha256Hasher;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const GITHUB_REPO: &str = "swy2018/XingYuIME";
pub const GITHUB_LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/swy2018/XingYuIME/releases/latest";
const ALLOWED_RELEASE_PATH_PREFIX: &str = "/swy2018/XingYuIME/releases/download/";
const MAX_CHECKSUM_BYTES: usize = 64 * 1024;
const MAX_INSTALLER_BYTES: u64 = 150 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppUpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_url: String,
    pub installer_name: String,
    pub installer_url: String,
    pub installer_size: u64,
    pub expected_sha256: String,
    pub release_notes: String,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: Option<String>,
    body: Option<String>,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
    pub pre: Option<String>,
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    let mut ia = a.split('.');
    let mut ib = b.split('.');
    loop {
        match (ia.next(), ib.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(sa), Some(sb)) => {
                let a_num = !sa.is_empty() && sa.bytes().all(|x| x.is_ascii_digit());
                let b_num = !sb.is_empty() && sb.bytes().all(|x| x.is_ascii_digit());
                let ord = match (a_num, b_num) {
                    // WIN10: Leading zeros already rejected in parse_semver, so (len, lex) is exact arbitrary-precision numeric order
                    (true, true) => (sa.len(), sa).cmp(&(sb.len(), sb)),
                    (true, false) => Ordering::Less,
                    (false, true) => Ordering::Greater,
                    (false, false) => sa.cmp(sb),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater, // stable > prerelease
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_prerelease(a, b),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn is_valid_prerelease(pre: &str) -> bool {
    if pre.is_empty() {
        return false;
    }
    for seg in pre.split('.') {
        if seg.is_empty()
            || !seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return false;
        }
        // WIN10: SemVer 2.0.0 §9 forbids leading zeros on numeric prerelease identifiers, keeping Ord == Eq consistent
        if seg.len() > 1 && seg.starts_with('0') && seg.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    true
}

pub fn parse_semver(raw: &str) -> Option<SemVer> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let (core, pre) = match trimmed.split_once('-') {
        Some((c, p)) if is_valid_prerelease(p) => (c, Some(p.to_string())),
        Some(_) => return None,
        None => (trimmed, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next()?.parse::<u32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(SemVer {
        major,
        minor,
        patch,
        pre,
    })
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

pub fn validate_windows_setup_name(name: &str) -> bool {
    if name.contains('/') || name.contains('\\') || name.contains("..") {
        return false;
    }
    let Some(ver_part) = name
        .strip_prefix("XingYuIME-")
        .and_then(|s| s.strip_suffix("-Setup-x64.exe"))
    else {
        return false;
    };
    parse_semver(ver_part).is_some()
}

pub fn validate_sha256_hex(hex: &str) -> Option<String> {
    let s = hex.trim().to_ascii_lowercase();
    if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(s)
    } else {
        None
    }
}

pub fn validate_github_release_download_url(raw: &str) -> Result<(), String> {
    let url = reqwest::Url::parse(raw).map_err(|_| "无效的下载地址".to_string())?;
    if url.scheme() != "https" {
        return Err("仅允许 HTTPS 下载地址".to_string());
    }
    if url.host_str() != Some("github.com") || url.port().is_some() {
        return Err("下载地址域名不在白名单内".to_string());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("下载地址不允许携带凭据".to_string());
    }
    let path = url.path();
    if !path.starts_with(ALLOWED_RELEASE_PATH_PREFIX) || path.contains("..") {
        return Err("下载地址路径不在官方发布目录内".to_string());
    }
    Ok(())
}

pub fn validate_github_release_page_url(raw: &str) -> Option<String> {
    let url = reqwest::Url::parse(raw).ok()?;
    if url.scheme() != "https"
        || url.host_str() != Some("github.com")
        || url.port().is_some()
        || !url.path().starts_with("/swy2018/XingYuIME/releases/")
        || url.path().contains("..")
    {
        return None;
    }
    Some(url.to_string())
}

pub fn parse_sha256_for_asset(text: &str, filename: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let hash_part = parts.next()?.trim();
        let file_part = parts.next()?.trim().trim_start_matches('*');
        if file_part == filename {
            if let Some(valid) = validate_sha256_hex(hash_part) {
                return Some(valid);
            }
        }
    }
    None
}

fn is_allowed_download_redirect_host(host: &str) -> bool {
    matches!(
        host,
        "github.com" | "objects.githubusercontent.com" | "release-assets.githubusercontent.com"
    )
}

fn build_api_client(user_agent: &str) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(user_agent)
        .build()
        .map_err(|e| format!("初始化更新客户端失败: {e}"))
}

fn build_download_client(user_agent: &str) -> Result<reqwest::Client, String> {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("下载重定向次数过多");
        }
        let url = attempt.url();
        if url.scheme() != "https"
            || url.port().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return attempt.error("拒绝非法的下载重定向");
        }
        match url.host_str() {
            Some(h) if is_allowed_download_redirect_host(h) => attempt.follow(),
            _ => attempt.error("拒绝跳转至未授权域名"),
        }
    });
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300))
        .redirect(policy)
        .user_agent(user_agent)
        .build()
        .map_err(|e| format!("初始化下载客户端失败: {e}"))
}

async fn fetch_bounded_text(
    client: &reqwest::Client,
    url: &str,
    max_bytes: usize,
) -> Result<String, String> {
    validate_github_release_download_url(url)?;
    let mut resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("拉取校验文件失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("校验文件返回 HTTP {}", resp.status()));
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("读取校验文件失败: {e}"))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err("校验文件体积超出安全上限".to_string());
        }
        buf.extend_from_slice(&chunk);
    }
    String::from_utf8(buf).map_err(|_| "校验文件不是有效 UTF-8 文本".to_string())
}

fn sha256_file_streaming(path: &Path, max_bytes: u64) -> Result<String, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("读取文件属性失败: {e}"))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("拒绝校验符号链接或非常规文件".to_string());
    }
    if meta.len() > max_bytes {
        return Err("文件体积超出安全上限".to_string());
    }
    let mut f = fs::File::open(path).map_err(|e| format!("打开文件失败: {e}"))?;
    let mut hasher = Sha256Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("读取文件失败: {e}"))?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > max_bytes {
            return Err("文件体积超出安全上限".to_string());
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize_hex())
}

pub async fn check_windows_update(current_version: &str) -> Result<AppUpdateInfo, String> {
    let ua = format!("XingYuIME/{current_version}");
    let api_client = build_api_client(&ua)?;
    let resp = api_client
        .get(GITHUB_LATEST_RELEASE_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("无法连接 GitHub 检查更新: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("GitHub Releases API 返回 HTTP {}", resp.status()));
    }
    let rel: GhRelease = resp
        .json()
        .await
        .map_err(|e| format!("解析版本发布信息失败: {e}"))?;

    let latest_ver = rel.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    if parse_semver(&latest_ver).is_none() {
        return Err(format!("无效的发布版本号: {}", rel.tag_name));
    }

    let has_update = is_newer_version(current_version, &latest_ver);
    let release_url = rel
        .html_url
        .as_deref()
        .and_then(validate_github_release_page_url)
        .unwrap_or_else(|| format!("https://github.com/{GITHUB_REPO}/releases"));

    let expected_setup_name = format!("XingYuIME-{latest_ver}-Setup-x64.exe");
    let setup_asset = rel
        .assets
        .iter()
        .find(|a| a.name == expected_setup_name && validate_windows_setup_name(&a.name));

    let (installer_name, installer_url, installer_size, expected_sha256) =
        if let Some(asset) = setup_asset {
            validate_github_release_download_url(&asset.browser_download_url)?;
            let mut sha = String::new();
            if has_update {
                let dl_client = build_download_client(&ua)?;
                let sidecar_name = format!("{}.sha256", asset.name);
                if let Some(sidecar) = rel.assets.iter().find(|a| a.name == sidecar_name) {
                    if let Ok(txt) = fetch_bounded_text(
                        &dl_client,
                        &sidecar.browser_download_url,
                        MAX_CHECKSUM_BYTES,
                    )
                    .await
                    {
                        if let Some(h) = parse_sha256_for_asset(&txt, &asset.name) {
                            sha = h;
                        }
                    }
                }
                if sha.is_empty() {
                    if let Some(sums) = rel.assets.iter().find(|a| a.name == "SHA256SUMS.txt") {
                        if let Ok(txt) = fetch_bounded_text(
                            &dl_client,
                            &sums.browser_download_url,
                            MAX_CHECKSUM_BYTES,
                        )
                        .await
                        {
                            if let Some(h) = parse_sha256_for_asset(&txt, &asset.name) {
                                sha = h;
                            }
                        }
                    }
                }
                if sha.is_empty() {
                    return Err("新版本缺少可验证的 SHA-256 校验值，已拒绝自动更新".to_string());
                }
            }
            (
                asset.name.clone(),
                asset.browser_download_url.clone(),
                asset.size,
                sha,
            )
        } else if has_update {
            return Err(format!(
                "发现新版本 v{latest_ver}，但该版本尚未包含对应的 Windows 安装包 ({expected_setup_name})，请稍后重试或前往 Releases 页面查看"
            ));
        } else {
            (String::new(), String::new(), 0, String::new())
        };

    Ok(AppUpdateInfo {
        current_version: current_version.trim().trim_start_matches(['v', 'V']).to_string(),
        latest_version: latest_ver,
        has_update,
        release_url,
        installer_name,
        installer_url,
        installer_size,
        expected_sha256,
        release_notes: rel.body.unwrap_or_default().chars().take(1200).collect(),
    })
}

fn cleanup_stale_updates(dest_dir: &Path, keep_filename: &str) {
    let Ok(entries) = fs::read_dir(dest_dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if name_str == keep_filename {
            continue;
        }
        // WIN06/WIN09: Only reap orphaned .part or older installers > 1h old so concurrent instances never race
        let is_managed = name_str.ends_with(".part")
            || (name_str.starts_with("XingYuIME-") && name_str.ends_with("-Setup-x64.exe"));
        if is_managed {
            let is_stale = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| now.duration_since(t).ok())
                .map(|d| d > Duration::from_secs(3600))
                .unwrap_or(false);
            if is_stale {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// WIN01: Re-opens the final verified installer with read-only sharing (denying write/delete on Windows)
/// and verifies its SHA-256 directly through the locked handle so no writer can swap the file before execution.
pub fn open_locked_verified_file(path: &Path, expected_sha256: &str) -> Result<fs::File, String> {
    let expected = validate_sha256_hex(expected_sha256)
        .ok_or_else(|| "无效的 SHA-256 校验值".to_string())?;
    let meta = fs::symlink_metadata(path).map_err(|e| format!("读取安装包属性失败: {e}"))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("拒绝锁定符号链接或非常规文件".to_string());
    }
    if meta.len() > MAX_INSTALLER_BYTES {
        return Err("安装包体积超出安全上限".to_string());
    }
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x0000_0001;
        opts.share_mode(FILE_SHARE_READ);
    }
    let mut f = opts
        .open(path)
        .map_err(|e| format!("锁定已下载安装包失败: {e}"))?;
    let mut hasher = Sha256Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("复验安装包失败: {e}"))?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > MAX_INSTALLER_BYTES {
            return Err("安装包体积超出安全上限".to_string());
        }
        hasher.update(&buf[..n]);
    }
    let actual = hasher.finalize_hex();
    if actual != expected {
        return Err(format!(
            "启动前最终 SHA-256 校验不匹配，已中止执行！\n期望: {expected}\n实际: {actual}"
        ));
    }
    Ok(f)
}

struct UpdateDirLock(#[allow(dead_code)] fs::File);

fn acquire_update_dir_lock(dest_dir: &Path) -> Result<UpdateDirLock, String> {
    fs::create_dir_all(dest_dir).map_err(|e| format!("创建更新目录失败: {e}"))?;
    let lock_path = dest_dir.join(".update.lock");
    let mut opts = fs::OpenOptions::new();
    opts.create(true).read(true).write(true);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Exclusive cross-process lock: prevents concurrent Studio instances from racing on cache/rename/cleanup
        opts.share_mode(0);
    }
    let f = opts
        .open(&lock_path)
        .map_err(|_| "已有另一个星语更新任务正在进行，请稍候再试".to_string())?;
    Ok(UpdateDirLock(f))
}

pub async fn download_verified_windows_installer(
    current_version: &str,
    installer_url: &str,
    installer_name: &str,
    expected_sha256: &str,
    dest_dir: &Path,
) -> Result<PathBuf, String> {
    validate_github_release_download_url(installer_url)?;
    if !validate_windows_setup_name(installer_name) {
        return Err("安装包文件名不合法".to_string());
    }
    let expected = validate_sha256_hex(expected_sha256)
        .ok_or_else(|| "缺少有效的 64 位 SHA-256 校验值，已拒绝下载执行".to_string())?;

    // WIN09: Hold cross-process exclusive lock across cache verification, download, replacement, and stale cleanup
    let _dir_lock = acquire_update_dir_lock(dest_dir)?;
    let final_path = dest_dir.join(installer_name);

    // Reuse already-verified installer in user-private updates dir if regular file & SHA-256 matches
    if final_path.exists() {
        if let Ok(actual) = sha256_file_streaming(&final_path, MAX_INSTALLER_BYTES) {
            if actual == expected {
                cleanup_stale_updates(dest_dir, installer_name);
                return Ok(final_path);
            }
        }
        let _ = fs::remove_file(&final_path);
    }

    let part_path = dest_dir.join(format!("{installer_name}.{}.part", uuid::Uuid::new_v4()));
    let ua = format!("XingYuIME/{current_version}");
    let dl_client = build_download_client(&ua)?;
    let mut resp = dl_client
        .get(installer_url)
        .send()
        .await
        .map_err(|e| format!("下载安装包失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("下载安装包返回 HTTP {}", resp.status()));
    }
    if let Some(len) = resp.content_length() {
        if len > MAX_INSTALLER_BYTES {
            return Err("安装包体积超出安全上限 (150 MB)".to_string());
        }
    }

    let mut file = fs::File::create(&part_path)
        .map_err(|e| format!("创建临时安装包文件失败: {e}"))?;
    let mut hasher = Sha256Hasher::new();
    let mut written: u64 = 0;
    while let Some(chunk) = resp.chunk().await.map_err(|e| {
        let _ = fs::remove_file(&part_path);
        format!("下载流中断: {e}")
    })? {
        written = written.saturating_add(chunk.len() as u64);
        if written > MAX_INSTALLER_BYTES {
            drop(file);
            let _ = fs::remove_file(&part_path);
            return Err("安装包体积超出安全上限 (150 MB)".to_string());
        }
        hasher.update(&chunk);
        file.write_all(&chunk).map_err(|e| {
            let _ = fs::remove_file(&part_path);
            format!("写入临时文件失败: {e}")
        })?;
    }
    file.flush().map_err(|e| {
        let _ = fs::remove_file(&part_path);
        format!("刷新临时文件失败: {e}")
    })?;
    let _ = file.sync_all();
    drop(file);

    let actual = hasher.finalize_hex();
    if actual != expected {
        let _ = fs::remove_file(&part_path);
        return Err(format!(
            "SHA-256 校验不匹配（文件可能已损坏或被篡改），已自动删除临时文件！\n期望: {expected}\n实际: {actual}"
        ));
    }

    if final_path.exists() {
        let _ = fs::remove_file(&final_path);
    }
    fs::rename(&part_path, &final_path).map_err(|e| {
        let _ = fs::remove_file(&part_path);
        format!("重命名已校验安装包失败: {e}")
    })?;
    cleanup_stale_updates(dest_dir, installer_name);

    Ok(final_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_ordering_handles_prerelease_and_multidigit() {
        assert!(is_newer_version("1.0.0", "1.0.1"));
        assert!(is_newer_version("1.2.0", "1.10.0"));
        assert!(is_newer_version("1.0.0-beta.2", "1.0.0-beta.10"));
        assert!(is_newer_version("1.0.0-rc.1", "1.0.0"));
        assert!(!is_newer_version("1.0.0", "1.0.0"));
        assert!(!is_newer_version("1.0.1", "1.0.0"));
        assert!(!is_newer_version("1.0.0", "1.0.0-beta.1"));
        assert!(!is_newer_version("1.0.0-beta.10", "1.0.0-beta.2"));
        assert!(parse_semver("1.0.0-beta.01").is_none());
    }

    #[test]
    fn url_and_filename_validators_block_tampering() {
        assert!(validate_github_release_download_url(
            "https://github.com/swy2018/XingYuIME/releases/download/v1.0.1/XingYuIME-1.0.1-Setup-x64.exe"
        )
        .is_ok());
        assert!(validate_github_release_download_url(
            "http://github.com/swy2018/XingYuIME/releases/download/v1.0.1/XingYuIME-1.0.1-Setup-x64.exe"
        )
        .is_err());
        assert!(validate_github_release_download_url(
            "https://evil.example/swy2018/XingYuIME/releases/download/v1.0.1/XingYuIME-1.0.1-Setup-x64.exe"
        )
        .is_err());
        assert!(validate_github_release_download_url(
            "https://github.com/swy2018/XingYuIME/releases/download/../evil.exe"
        )
        .is_err());

        assert!(validate_windows_setup_name("XingYuIME-1.0.1-Setup-x64.exe"));
        assert!(validate_windows_setup_name("XingYuIME-1.2.0-rc.1-Setup-x64.exe"));
        assert!(!validate_windows_setup_name("XingYuIME-Setup-x64.exe"));
        assert!(!validate_windows_setup_name("../XingYuIME-1.0.1-Setup-x64.exe"));
        assert!(!validate_windows_setup_name("other.exe"));
    }

    #[test]
    fn sha256_sidecar_and_streaming_hasher_match_fips_vectors() {
        let mut h_empty = Sha256Hasher::new();
        h_empty.update(b"");
        assert_eq!(
            h_empty.finalize_hex(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        let mut h_abc = Sha256Hasher::new();
        h_abc.update(b"a");
        h_abc.update(b"bc");
        assert_eq!(
            h_abc.finalize_hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let mut h_multi = Sha256Hasher::new();
        let payload = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        h_multi.update(&payload[..17]);
        h_multi.update(&payload[17..49]);
        h_multi.update(&payload[49..]);
        assert_eq!(
            h_multi.finalize_hex(),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );

        let sample = "\
0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  XingYuIME-1.0.1-Setup-x64.exe\n\
aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa *XingYuIME-1.0.1-Android-arm64.apk\n";
        assert_eq!(
            parse_sha256_for_asset(sample, "XingYuIME-1.0.1-Setup-x64.exe").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(
            parse_sha256_for_asset(sample, "XingYuIME-1.0.1-Android-arm64.apk").as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert!(parse_sha256_for_asset(sample, "missing.exe").is_none());
    }
}
