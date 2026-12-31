use crate::prefs::{CandidatePrefStore, MergeStats, PrefRecord};
use crate::settings::{CustomPhraseEntry, XingYuSettings};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserProfile {
    pub user_id: String,
    pub username: String,
    pub email: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub last_sync_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthSession {
    pub access_token: String,
    pub user: UserProfile,
    pub device_id: String,
    pub server_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountSummary {
    pub user: UserProfile,
    pub devices: Vec<DeviceInfo>,
    pub server_rev: i64,
    pub active_pref_count: usize,
    pub userdb_size_bytes: usize,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncExchangeRequest {
    pub device_id: String,
    pub since_rev: i64,
    pub settings: Option<XingYuSettings>,
    /// SYNC03B / NEW-PRIV04: Personal custom phrases are synced independently under `include_prefs`,
    /// never conflated with appearance/input settings!
    #[serde(default)]
    pub custom_phrases: Option<Vec<CustomPhraseEntry>>,
    pub pref_deltas: Vec<PrefRecord>,
    /// Optional base64 encoded personal word-frequency JSON snapshot
    pub userdb_snapshot_b64: Option<String>,
    pub userdb_updated_at_ms: i64,
    #[serde(default = "default_true")]
    pub include_settings: bool,
    #[serde(default = "default_true")]
    pub include_prefs: bool,
    #[serde(default = "default_true")]
    pub include_userdb: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncExchangeResponse {
    pub server_rev: i64,
    pub settings: Option<XingYuSettings>,
    #[serde(default)]
    pub custom_phrases: Option<Vec<CustomPhraseEntry>>,
    pub remote_pref_deltas: Vec<PrefRecord>,
    pub userdb_snapshot_b64: Option<String>,
    pub userdb_updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncOutcome {
    pub server_rev: i64,
    pub settings_updated: bool,
    pub prefs_merged: MergeStats,
    pub userdb_updated: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("Sync server URL not configured")]
    NotConfigured,
    #[error("Not logged in")]
    Unauthenticated,
    #[error("Server error ({0}): {1}")]
    Server(u16, String),
    #[error("Cancelled: {0}")]
    Cancelled(String),
    #[error("Network error: {0}")]
    Network(String),
}

pub struct SyncClient {
    http: reqwest::Client,
    allow_lan_http: bool,
}

impl SyncClient {
    pub fn new() -> Self {
        Self::with_lan_http(false)
    }

    pub fn with_lan_http(allow_lan_http: bool) -> Self {
        // A10: Disable automatic redirects so auth/DELETE endpoints cannot be silently bounced
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            http,
            allow_lan_http,
        }
    }

    fn is_loopback_host(host: &str) -> bool {
        let h = host.trim_matches(|c| c == '[' || c == ']').to_ascii_lowercase();
        if h == "localhost" || h == "::1" {
            return true;
        }
        if let Ok(ip) = h.parse::<std::net::Ipv4Addr>() {
            return ip.is_loopback();
        }
        false
    }

    fn clean_base_with_policy(server_url: &str, _allow_lan_http: bool) -> Result<String, SyncError> {
        let trimmed = server_url.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            return Err(SyncError::NotConfigured);
        }
        // R4-06: Legacy account sync carries account credentials / bearer tokens — ALWAYS require HTTPS
        // (except localhost loopback for local self-tests), strictly decoupled from E2EE `allow_lan_http`!
        let parsed = reqwest::Url::parse(trimmed)
            .map_err(|e| SyncError::Network(format!("无效同步服务器地址: {e}")))?;
        match parsed.scheme() {
            "https" => {}
            "http" => {
                let host = parsed.host_str().unwrap_or("");
                if Self::is_loopback_host(host) {
                    // Local loopback allowed for local diagnostics
                } else {
                    return Err(SyncError::Network(
                        "账号同步接口承载登录凭据与令牌，必须使用 HTTPS/TLS 加密传输（不受 E2EE 局域网密文 HTTP 开关影响）".into(),
                    ));
                }
            }
            other => {
                return Err(SyncError::Network(format!("不支持的协议: {other}")));
            }
        }
        Ok(trimmed.to_string())
    }

    fn clean_base(&self, server_url: &str) -> Result<String, SyncError> {
        Self::clean_base_with_policy(server_url, self.allow_lan_http)
    }

    /// LAN01: Health probe strictly enforcing SyncClient's HTTPS/private-LAN URL policy & no-redirect rule.
    pub async fn health_check(&self, server_url: &str) -> Result<u64, SyncError> {
        let base = self.clean_base(server_url)?;
        let started = std::time::Instant::now();
        let resp = self
            .http
            .get(format!("{base}/health"))
            .send()
            .await
            .map_err(|e| SyncError::Network(e.to_string()))?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(SyncError::Server(status.as_u16(), body));
        }
        Ok(started.elapsed().as_millis() as u64)
    }

    pub async fn register(
        &self,
        server_url: &str,
        username: &str,
        email: &str,
        password: &str,
        device_name: &str,
        platform: &str,
    ) -> Result<AuthSession, SyncError> {
        let base = self.clean_base(server_url)?;
        let resp = self
            .http
            .post(format!("{base}/v1/auth/register"))
            .json(&serde_json::json!({
                "username": username,
                "email": email,
                "password": password,
                "device_name": device_name,
                "platform": platform,
            }))
            .send()
            .await
            .map_err(|e| SyncError::Network(e.to_string()))?;

        Self::parse_auth_response(resp, base).await
    }

    pub async fn login(
        &self,
        server_url: &str,
        identifier: &str,
        password: &str,
        device_name: &str,
        platform: &str,
    ) -> Result<AuthSession, SyncError> {
        let base = self.clean_base(server_url)?;
        let resp = self
            .http
            .post(format!("{base}/v1/auth/login"))
            .json(&serde_json::json!({
                "identifier": identifier,
                "password": password,
                "device_name": device_name,
                "platform": platform,
            }))
            .send()
            .await
            .map_err(|e| SyncError::Network(e.to_string()))?;

        Self::parse_auth_response(resp, base).await
    }

    async fn parse_auth_response(
        resp: reqwest::Response,
        server_url: String,
    ) -> Result<AuthSession, SyncError> {
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(SyncError::Server(status.as_u16(), body));
        }
        #[derive(Deserialize)]
        struct WireAuth {
            access_token: String,
            user: UserProfile,
            device_id: String,
        }
        let wire: WireAuth = resp
            .json()
            .await
            .map_err(|e| SyncError::Network(e.to_string()))?;
        Ok(AuthSession {
            access_token: wire.access_token,
            user: wire.user,
            device_id: wire.device_id,
            server_url,
        })
    }

    pub async fn account_summary(&self, session: &AuthSession) -> Result<AccountSummary, SyncError> {
        let base = self.clean_base(&session.server_url)?;
        let resp = self
            .http
            .get(format!("{base}/v1/account/me"))
            .bearer_auth(&session.access_token)
            .send()
            .await
            .map_err(|e| SyncError::Network(e.to_string()))?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(SyncError::Server(status.as_u16(), body));
        }
        resp.json()
            .await
            .map_err(|e| SyncError::Network(e.to_string()))
    }

    /// App Store Guideline 5.1.1(v) compliant in-app permanent account deletion.
    /// A10: Verifies HTTP 2xx AND explicit `{"deleted": true}` JSON confirmation.
    pub async fn delete_account(&self, session: &AuthSession) -> Result<(), SyncError> {
        let base = self.clean_base(&session.server_url)?;
        let resp = self
            .http
            .delete(format!("{base}/v1/account/me"))
            .bearer_auth(&session.access_token)
            .send()
            .await
            .map_err(|e| SyncError::Network(e.to_string()))?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(SyncError::Server(status.as_u16(), body));
        }
        #[derive(Deserialize)]
        struct DeleteAck {
            deleted: bool,
        }
        let ack: DeleteAck = resp
            .json()
            .await
            .map_err(|e| SyncError::Network(format!("服务端未返回有效注销确认: {e}")))?;
        if !ack.deleted {
            return Err(SyncError::Server(status.as_u16(), "server returned deleted=false".into()));
        }
        Ok(())
    }

    pub async fn sync_now(
        &self,
        session: &AuthSession,
        since_rev: i64,
        settings: &mut XingYuSettings,
        prefs: &mut CandidatePrefStore,
        userdb_snapshot_b64: Option<String>,
        userdb_updated_at_ms: i64,
    ) -> Result<(SyncOutcome, Option<String>, i64), SyncError> {
        self.sync_now_with_guard(
            session,
            since_rev,
            settings,
            prefs,
            userdb_snapshot_b64,
            userdb_updated_at_ms,
            None,
        )
        .await
    }

    /// R33-08: Multi-batch sync accepting an optional `pre_batch_guard` invoked right BEFORE the first
    /// HTTP exchange AND before every continuation batch (>4000 prefs) so revoked consent or switched
    /// sessions abort immediately instead of uploading subsequent chunks with stale tokens!
    pub async fn sync_now_with_guard(
        &self,
        session: &AuthSession,
        since_rev: i64,
        settings: &mut XingYuSettings,
        prefs: &mut CandidatePrefStore,
        userdb_snapshot_b64: Option<String>,
        userdb_updated_at_ms: i64,
        pre_batch_guard: Option<&(dyn Fn() -> Result<(), String> + Sync)>,
    ) -> Result<(SyncOutcome, Option<String>, i64), SyncError> {
        const MAX_PREF_BATCH: usize = 4_000;
        let base = Self::clean_base_with_policy(
            &session.server_url,
            self.allow_lan_http || settings.sync.allow_lan_http,
        )?;
        let sync_settings = settings.sync.sync_settings;
        let sync_prefs = settings.sync.sync_prefs;
        let sync_userdb = settings.sync.sync_userdb;

        // NEW-PRIV04 / SYNC03B / R3-35: Strip ALL per-device AI fields via AiSettings::default(),
        // sync config, app_compat, AND custom_phrases from settings payload!
        let upload_settings = if sync_settings {
            let mut sanitized = settings.clone();
            sanitized.ai = crate::settings::AiSettings::default();
            sanitized.sync = crate::settings::SyncSettings::default();
            sanitized.app_compat = crate::settings::AppCompatSettings::default();
            sanitized.dict.custom_phrases.clear();
            Some(sanitized)
        } else {
            None
        };
        let upload_custom_phrases = if sync_prefs {
            Some(settings.dict.custom_phrases.clone())
        } else {
            None
        };

        // SYNC03: Chunk pref_deltas into batches of <= 4000 so large stores never trip the 10k server cap.
        let all_prefs: Vec<PrefRecord> = if sync_prefs {
            prefs.all_records()
        } else {
            Vec::new()
        };
        let mut batches: Vec<Vec<PrefRecord>> = if all_prefs.is_empty() {
            vec![Vec::new()]
        } else {
            all_prefs.chunks(MAX_PREF_BATCH).map(|c| c.to_vec()).collect()
        };

        let first_batch = batches.remove(0);
        let first_req = SyncExchangeRequest {
            device_id: session.device_id.clone(),
            since_rev,
            settings: upload_settings,
            custom_phrases: upload_custom_phrases,
            pref_deltas: first_batch,
            userdb_snapshot_b64: if sync_userdb {
                userdb_snapshot_b64
            } else {
                None
            },
            userdb_updated_at_ms: if sync_userdb { userdb_updated_at_ms } else { 0 },
            include_settings: sync_settings,
            include_prefs: sync_prefs,
            include_userdb: sync_userdb,
        };

        if let Some(guard) = pre_batch_guard {
            if let Err(e) = guard() {
                return Err(if let Some(msg) = e.strip_prefix("CANCELLED:") {
                    SyncError::Cancelled(msg.to_string())
                } else {
                    SyncError::Network(e)
                });
            }
        }
        let resp = self
            .http
            .post(format!("{base}/v1/sync/exchange"))
            .bearer_auth(&session.access_token)
            .json(&first_req)
            .send()
            .await
            .map_err(|e| SyncError::Network(e.to_string()))?;

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(SyncError::Server(status.as_u16(), body));
        }

        let wire: SyncExchangeResponse = resp
            .json()
            .await
            .map_err(|e| SyncError::Network(e.to_string()))?;

        let mut latest_rev = wire.server_rev;
        let mut all_remote_deltas = wire.remote_pref_deltas;
        let known_udb_ts = wire.userdb_updated_at_ms.max(userdb_updated_at_ms);
        for chunk in batches {
            if let Some(guard) = pre_batch_guard {
                if let Err(e) = guard() {
                    return Err(if let Some(msg) = e.strip_prefix("CANCELLED:") {
                        SyncError::Cancelled(msg.to_string())
                    } else {
                        SyncError::Network(e)
                    });
                }
            }
            // SYNC03 / NEW-PRIV05: Continuation batches carry already-fetched userdb version and only request prefs!
            let follow_req = SyncExchangeRequest {
                device_id: session.device_id.clone(),
                since_rev: latest_rev,
                settings: None,
                custom_phrases: None,
                pref_deltas: chunk,
                userdb_snapshot_b64: None,
                userdb_updated_at_ms: known_udb_ts,
                include_settings: false,
                include_prefs: sync_prefs,
                include_userdb: false,
            };
            let follow_resp = self
                .http
                .post(format!("{base}/v1/sync/exchange"))
                .bearer_auth(&session.access_token)
                .json(&follow_req)
                .send()
                .await
                .map_err(|e| SyncError::Network(e.to_string()))?;
            let st = follow_resp.status();
            if !st.is_success() {
                let body = follow_resp.text().await.unwrap_or_default();
                return Err(SyncError::Server(st.as_u16(), body));
            }
            let next_wire: SyncExchangeResponse = follow_resp
                .json()
                .await
                .map_err(|e| SyncError::Network(e.to_string()))?;
            latest_rev = next_wire.server_rev;
            all_remote_deltas.extend(next_wire.remote_pref_deltas);
        }

        let mut settings_updated = if sync_settings {
            wire.settings
                .as_ref()
                .map(|r| settings.merge_remote(r))
                .unwrap_or(false)
        } else {
            false
        };
        if sync_prefs {
            if let Some(remote_phrases) = wire.custom_phrases {
                if !remote_phrases.is_empty() && settings.dict.custom_phrases != remote_phrases {
                    // Merge remote custom phrases deterministically by (code, text)
                    let mut merged = settings.dict.custom_phrases.clone();
                    for rp in remote_phrases {
                        if !merged.iter().any(|p| p.abbr == rp.abbr && p.text == rp.text) {
                            merged.push(rp);
                        }
                    }
                    if merged != settings.dict.custom_phrases {
                        settings.dict.custom_phrases = merged;
                        settings_updated = true;
                    }
                }
            }
        }
        let prefs_merged = if sync_prefs {
            prefs.merge_remote(&all_remote_deltas)
        } else {
            MergeStats::default()
        };
        // SYNC04B: Always merge authorized server union snapshot (word-by-word max merge handles higher counts
        // even when client timestamp >= server timestamp!).
        let (userdb_updated, returned_udb, returned_udb_ts) = if sync_userdb {
            let updated = wire.userdb_snapshot_b64.is_some();
            (updated, wire.userdb_snapshot_b64, wire.userdb_updated_at_ms)
        } else {
            (false, None, userdb_updated_at_ms)
        };

        Ok((
            SyncOutcome {
                server_rev: latest_rev,
                settings_updated,
                prefs_merged,
                userdb_updated,
            },
            returned_udb,
            returned_udb_ts,
        ))
    }
}

impl Default for SyncClient {
    fn default() -> Self {
        Self::new()
    }
}
