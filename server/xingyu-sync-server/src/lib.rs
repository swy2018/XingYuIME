use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::extract::{ConnectInfo, State};
use axum::http::{Extensions, HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use jsonwebtoken::{DecodingKey, EncodingKey, Header, Validation, decode, encode};
use rand::RngCore;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
use tower_http::limit::RequestBodyLimitLayer;
use xingyu_core::prefs::{MAX_PIN_SLOT, PrefOp, PrefRecord, sanitize_pref_token};
use xingyu_core::settings::XingYuSettings;
use xingyu_core::sync_client::{
    AccountSummary, DeviceInfo, SyncExchangeRequest, SyncExchangeResponse, UserProfile,
};

const MAX_BODY_BYTES: usize = 16 * 1024 * 1024; // 16 MiB cap for compressed userdb snapshots
const MAX_PASSWORD_BYTES: usize = 128;
const MAX_PREF_DELTAS_PER_SYNC: usize = 10_000;
const MAX_PREFS_PER_USER: i64 = 50_000;
const MAX_FIELD_BYTES: usize = 256;
const MAX_FUTURE_SKEW_MS: i64 = 24 * 60 * 60 * 1000; // +24h cap prevents i64::MAX LWW freeze
const AUTH_RATE_WINDOW: Duration = Duration::from_secs(60);
const AUTH_IP_RATE_LIMIT: usize = 30;
const AUTH_IDENT_RATE_LIMIT: usize = 15;
const MAX_BUCKET_KEYS: usize = 1024;
const MAX_CONCURRENT_ARGON2: usize = 2;

/// Precomputed dummy Argon2id PHC hash for constant-time unknown-user rejection
const DUMMY_PHC_HASH: &str =
    "$argon2id$v=19$m=19456,t=2,p=1$AAAAAAAAAAAAAAAAAAAAAA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

#[derive(Default)]
struct RateBucket {
    entries: HashMap<String, Vec<Instant>>,
}

impl RateBucket {
    fn check_and_record(&mut self, key: &str, limit: usize) -> bool {
        let now = Instant::now();
        if self.entries.len() >= MAX_BUCKET_KEYS {
            self.entries
                .retain(|_, ts| ts.iter().any(|t| now.duration_since(*t) < AUTH_RATE_WINDOW));
            if self.entries.len() >= MAX_BUCKET_KEYS {
                // Bounded eviction: drop oldest active key
                if let Some(oldest_k) = self
                    .entries
                    .iter()
                    .min_by_key(|(_, v)| v.last().copied().unwrap_or(now))
                    .map(|(k, _)| k.clone())
                {
                    self.entries.remove(&oldest_k);
                }
            }
        }
        let list = self.entries.entry(key.to_string()).or_default();
        list.retain(|t| now.duration_since(*t) < AUTH_RATE_WINDOW);
        if list.len() >= limit {
            return false;
        }
        list.push(now);
        true
    }
}

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<Mutex<Connection>>,
    pub jwt_secret: Arc<Vec<u8>>,
    rate_limit: Arc<Mutex<RateBucket>>,
    argon2_sem: Arc<Semaphore>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Claims {
    sub: String,
    username: String,
    exp: usize,
}

#[derive(Debug, Deserialize)]
struct RegisterReq {
    username: String,
    email: String,
    password: String,
    device_name: String,
    platform: String,
}

#[derive(Debug, Deserialize)]
struct LoginReq {
    identifier: String,
    password: String,
    device_name: String,
    platform: String,
}

#[derive(Debug, Serialize)]
struct AuthResp {
    access_token: String,
    user: UserProfile,
    device_id: String,
}

fn internal_err<E: std::fmt::Display>(ctx: &str, err: E) -> (StatusCode, String) {
    tracing::error!("{ctx}: {err}");
    (StatusCode::INTERNAL_SERVER_ERROR, "服务器内部错误".into())
}

fn clamp_ts(ts_ms: i64, now_ms: i64) -> i64 {
    ts_ms.clamp(0, now_ms.saturating_add(MAX_FUTURE_SKEW_MS))
}

impl AppState {
    pub fn open(data_dir: &Path, explicit_secret: Option<String>) -> Result<Self, String> {
        std::fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
        let db_path = data_dir.join("xingyu_sync.sqlite");
        let conn = Connection::open(&db_path).map_err(|e| e.to_string())?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA busy_timeout=5000;
             PRAGMA foreign_keys=ON;
             CREATE TABLE IF NOT EXISTS users (
                 id TEXT PRIMARY KEY,
                 username TEXT NOT NULL UNIQUE COLLATE NOCASE,
                 email TEXT NOT NULL UNIQUE COLLATE NOCASE,
                 password_hash TEXT NOT NULL,
                 created_at TEXT NOT NULL,
                 server_rev INTEGER NOT NULL DEFAULT 0,
                 settings_json TEXT,
                 settings_updated_at INTEGER NOT NULL DEFAULT 0,
                 userdb_b64 TEXT,
                 userdb_updated_at INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS devices (
                 id TEXT PRIMARY KEY,
                 user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                 device_name TEXT NOT NULL,
                 platform TEXT NOT NULL,
                 last_sync_at TEXT
             );
             CREATE TABLE IF NOT EXISTS candidate_prefs (
                 user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                 schema_id TEXT NOT NULL,
                 code TEXT NOT NULL,
                 word TEXT NOT NULL,
                 op_json TEXT NOT NULL,
                 updated_at_ms INTEGER NOT NULL,
                 device_id TEXT NOT NULL,
                 rev INTEGER NOT NULL DEFAULT 0,
                 PRIMARY KEY (user_id, schema_id, code, word)
             );",
        )
        .map_err(|e| e.to_string())?;
        // Migrate existing databases lacking incremental `rev` column
        let _ = conn.execute(
            "ALTER TABLE candidate_prefs ADD COLUMN rev INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_candidate_prefs_user_rev ON candidate_prefs(user_id, rev)",
            [],
        );

        let secret = match explicit_secret.filter(|s| s.len() >= 16) {
            Some(s) => s.into_bytes(),
            None => {
                let sec_path = data_dir.join("jwt_secret.key");
                if let Ok(existing) = std::fs::read(&sec_path) {
                    if existing.len() >= 32 {
                        existing
                    } else {
                        generate_secret(&sec_path)?
                    }
                } else {
                    generate_secret(&sec_path)?
                }
            }
        };

        Ok(Self {
            db: Arc::new(Mutex::new(conn)),
            jwt_secret: Arc::new(secret),
            rate_limit: Arc::new(Mutex::new(RateBucket::default())),
            argon2_sem: Arc::new(Semaphore::new(MAX_CONCURRENT_ARGON2)),
        })
    }

    fn check_auth_rate(&self, client_ip: &str, ident_key: &str) -> Result<(), (StatusCode, String)> {
        let mut bucket = self
            .rate_limit
            .lock()
            .map_err(|e| internal_err("rate_limit lock", e))?;
        if !bucket.check_and_record(&format!("ip:{client_ip}"), AUTH_IP_RATE_LIMIT)
            || !bucket.check_and_record(&format!("pair:{client_ip}:{ident_key}"), AUTH_IDENT_RATE_LIMIT)
        {
            return Err((
                StatusCode::TOO_MANY_REQUESTS,
                "请求过于频繁，请稍后再试".into(),
            ));
        }
        Ok(())
    }

    async fn acquire_argon2_permit(
        &self,
    ) -> Result<tokio::sync::OwnedSemaphorePermit, (StatusCode, String)> {
        tokio::time::timeout(
            Duration::from_secs(3),
            self.argon2_sem.clone().acquire_owned(),
        )
        .await
        .map_err(|_| (StatusCode::SERVICE_UNAVAILABLE, "认证服务繁忙，请稍后再试".into()))?
        .map_err(|e| internal_err("argon2 semaphore", e))
    }

    fn sign_token(&self, user_id: &str, username: &str) -> Result<String, (StatusCode, String)> {
        let exp = (Utc::now() + chrono::Duration::days(30)).timestamp() as usize;
        encode(
            &Header::default(),
            &Claims {
                sub: user_id.to_string(),
                username: username.to_string(),
                exp,
            },
            &EncodingKey::from_secret(&self.jwt_secret),
        )
        .map_err(|e| internal_err("jwt sign", e))
    }

    fn verify_bearer(&self, headers: &HeaderMap) -> Result<Claims, (StatusCode, String)> {
        let auth = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .ok_or((StatusCode::UNAUTHORIZED, "missing Authorization header".into()))?;
        let token = auth
            .strip_prefix("Bearer ")
            .ok_or((StatusCode::UNAUTHORIZED, "invalid Bearer format".into()))?;
        decode::<Claims>(
            token,
            &DecodingKey::from_secret(&self.jwt_secret),
            &Validation::default(),
        )
        .map(|d| d.claims)
        .map_err(|_| (StatusCode::UNAUTHORIZED, "invalid or expired token".into()))
    }
}

fn generate_secret(path: &Path) -> Result<Vec<u8>, String> {
    let mut buf = vec![0u8; 48];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| e.to_string())?;
        f.write_all(&buf).map_err(|e| e.to_string())?;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, &buf).map_err(|e| e.to_string())?;
    }
    Ok(buf)
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/v1/auth/register", post(register))
        .route("/v1/auth/login", post(login))
        .route("/v1/account/me", get(account_me).delete(delete_account_me))
        .route("/v1/sync/exchange", post(sync_exchange))
        .layer(axum::extract::DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(RequestBodyLimitLayer::new(MAX_BODY_BYTES))
        .with_state(state)
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "status": "ok",
        "service": "xingyu-sync-server",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

async fn register(
    State(state): State<AppState>,
    ext: Extensions,
    Json(req): Json<RegisterReq>,
) -> Result<Json<AuthResp>, (StatusCode, String)> {
    let username = req.username.trim().to_string();
    let email = req.email.trim().to_lowercase();
    let device_name = req.device_name.trim().chars().take(64).collect::<String>();
    let platform = req.platform.trim().chars().take(32).collect::<String>();

    if username.len() < 2 || username.len() > 32 || username.contains('@') {
        return Err((
            StatusCode::BAD_REQUEST,
            "用户名长度须在 2-32 字符之间且不能包含 @".into(),
        ));
    }
    if !email.contains('@') || email.len() > 128 {
        return Err((StatusCode::BAD_REQUEST, "邮箱格式无效".into()));
    }
    if req.password.len() < 6 || req.password.len() > MAX_PASSWORD_BYTES {
        return Err((StatusCode::BAD_REQUEST, "密码长度须在 6-128 字节之间".into()));
    }

    let ip_str = ext
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(a)| a.ip().to_string())
        .unwrap_or_else(|| "local".into());
    state.check_auth_rate(&ip_str, &format!("reg:{email}"))?;
    let _permit = state.acquire_argon2_permit().await?;

    let password = req.password;
    let db_arc = state.db.clone();
    let (user_id, device_id, created_at) = tokio::task::spawn_blocking(move || {
        let salt = SaltString::generate(&mut rand::rngs::OsRng);
        let hash = Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map_err(|e| internal_err("argon2 hash", e))?
            .to_string();

        let user_id = uuid::Uuid::new_v4().to_string();
        let device_id = uuid::Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();

        let mut db = db_arc.lock().map_err(|e| internal_err("db lock", e))?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| internal_err("begin tx", e))?;

        // AUTH02: Prevent cross-field collision (username matching another account's email or vice versa)
        let u_low = username.to_lowercase();
        let e_low = email.to_lowercase();
        let conflict: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM users WHERE lower(username) = ?1 OR lower(email) = ?1 OR lower(username) = ?2 OR lower(email) = ?2 LIMIT 1",
                params![&u_low, &e_low],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| internal_err("check conflict", e))?;
        if conflict.is_some() {
            return Err((StatusCode::CONFLICT, "用户名或邮箱已注册".into()));
        }

        let insert = tx.execute(
            "INSERT INTO users (id, username, email, password_hash, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![&user_id, &username, &email, &hash, &now],
        );
        if let Err(e) = insert {
            if e.to_string().contains("UNIQUE") {
                return Err((StatusCode::CONFLICT, "用户名或邮箱已注册".into()));
            }
            return Err(internal_err("insert user", e));
        }

        tx.execute(
            "INSERT INTO devices (id, user_id, device_name, platform, last_sync_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![&device_id, &user_id, &device_name, &platform, &now],
        )
        .map_err(|e| internal_err("insert device", e))?;

        tx.commit().map_err(|e| internal_err("commit register", e))?;
        Ok::<_, (StatusCode, String)>((user_id, device_id, now))
    })
    .await
    .map_err(|e| internal_err("join register", e))??;

    let token = state.sign_token(&user_id, req.username.trim())?;

    Ok(Json(AuthResp {
        access_token: token,
        user: UserProfile {
            user_id,
            username: req.username.trim().to_string(),
            email: req.email.trim().to_lowercase(),
            created_at,
        },
        device_id,
    }))
}

async fn login(
    State(state): State<AppState>,
    ext: Extensions,
    Json(req): Json<LoginReq>,
) -> Result<Json<AuthResp>, (StatusCode, String)> {
    let ident = req.identifier.trim().to_string();
    if ident.is_empty() || ident.len() > 128 || req.password.len() > MAX_PASSWORD_BYTES {
        return Err((StatusCode::UNAUTHORIZED, "账号或密码错误".into()));
    }
    let ip_str = ext
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(a)| a.ip().to_string())
        .unwrap_or_else(|| "local".into());
    state.check_auth_rate(&ip_str, &format!("login:{}", ident.to_lowercase()))?;
    let _permit = state.acquire_argon2_permit().await?;

    let password = req.password;
    let device_name = req.device_name.trim().chars().take(64).collect::<String>();
    let platform = req.platform.trim().chars().take(32).collect::<String>();
    let db_arc = state.db.clone();

    let (user_id, username, email, created_at, device_id) =
        tokio::task::spawn_blocking(move || {
            let row: Option<(String, String, String, String, String)> = {
                let db = db_arc.lock().map_err(|e| internal_err("db lock", e))?;
                // AUTH02: Match either email or legacy username (including legacy usernames containing '@')
                let sql = "SELECT id, username, email, created_at, password_hash FROM users WHERE lower(email) = lower(?1) OR lower(username) = lower(?1) LIMIT 1";
                db.query_row(
                    sql,
                    params![&ident],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()
                .map_err(|e| internal_err("select user", e))?
            };

            let Some((user_id, username, email, created_at, pw_hash)) = row else {
                // Constant-time mitigation: still run Argon2 verify before rejecting
                if let Ok(dummy) = PasswordHash::new(DUMMY_PHC_HASH) {
                    let _ = Argon2::default().verify_password(password.as_bytes(), &dummy);
                }
                return Err((StatusCode::UNAUTHORIZED, "账号或密码错误".into()));
            };

            let parsed = PasswordHash::new(&pw_hash)
                .map_err(|e| internal_err("parse hash", e))?;
            Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .map_err(|_| (StatusCode::UNAUTHORIZED, "账号或密码错误".into()))?;

            let now = Utc::now().to_rfc3339();
            let mut db = db_arc.lock().map_err(|e| internal_err("db lock", e))?;
            let tx = db
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| internal_err("begin login tx", e))?;
            let existing: Option<String> = tx
                .query_row(
                    "SELECT id FROM devices WHERE user_id = ?1 AND device_name = ?2 AND platform = ?3",
                    params![&user_id, &device_name, &platform],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| internal_err("select device", e))?;

            let device_id = match existing {
                Some(id) => {
                    let _ = tx.execute(
                        "UPDATE devices SET last_sync_at = ?1 WHERE id = ?2",
                        params![&now, &id],
                    );
                    id
                }
                None => {
                    let id = uuid::Uuid::new_v4().to_string();
                    tx.execute(
                        "INSERT INTO devices (id, user_id, device_name, platform, last_sync_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![&id, &user_id, &device_name, &platform, &now],
                    )
                    .map_err(|e| internal_err("insert device", e))?;
                    id
                }
            };
            tx.commit().map_err(|e| internal_err("commit login", e))?;
            Ok::<_, (StatusCode, String)>((user_id, username, email, created_at, device_id))
        })
        .await
        .map_err(|e| internal_err("join login", e))??;

    let token = state.sign_token(&user_id, &username)?;

    Ok(Json(AuthResp {
        access_token: token,
        user: UserProfile {
            user_id,
            username,
            email,
            created_at,
        },
        device_id,
    }))
}

async fn account_me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<AccountSummary>, (StatusCode, String)> {
    let claims = state.verify_bearer(&headers)?;
    let db_arc = state.db.clone();
    let user_id = claims.sub;

    let summary = tokio::task::spawn_blocking(move || {
        let db = db_arc.lock().map_err(|e| internal_err("db lock", e))?;

        let (username, email, created_at, server_rev, userdb_b64): (
            String,
            String,
            String,
            i64,
            Option<String>,
        ) = db
            .query_row(
                "SELECT username, email, created_at, server_rev, userdb_b64 FROM users WHERE id = ?1",
                params![&user_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()
            .map_err(|e| internal_err("account select", e))?
            .ok_or((StatusCode::UNAUTHORIZED, "user not found".into()))?;

        let mut stmt = db
            .prepare("SELECT id, device_name, platform, last_sync_at FROM devices WHERE user_id = ?1 ORDER BY last_sync_at DESC")
            .map_err(|e| internal_err("devices prepare", e))?;
        let devices: Vec<DeviceInfo> = stmt
            .query_map(params![&user_id], |r| {
                Ok(DeviceInfo {
                    device_id: r.get(0)?,
                    device_name: r.get(1)?,
                    platform: r.get(2)?,
                    last_sync_at: r.get(3)?,
                })
            })
            .map_err(|e| internal_err("devices query", e))?
            .filter_map(Result::ok)
            .collect();

        let active_pref_count: usize = db
            .query_row(
                "SELECT COUNT(*) FROM candidate_prefs WHERE user_id = ?1 AND op_json NOT LIKE '%Cleared%'",
                params![&user_id],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0) as usize;

        Ok::<_, (StatusCode, String)>(AccountSummary {
            user: UserProfile {
                user_id,
                username,
                email,
                created_at,
            },
            devices,
            server_rev,
            active_pref_count,
            userdb_size_bytes: userdb_b64.map(|s| s.len()).unwrap_or(0),
        })
    })
    .await
    .map_err(|e| internal_err("join account_me", e))??;

    Ok(Json(summary))
}

async fn delete_account_me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let claims = state.verify_bearer(&headers)?;
    let db_arc = state.db.clone();
    let user_id = claims.sub;

    let deleted = tokio::task::spawn_blocking(move || {
        let mut db = db_arc.lock().map_err(|e| internal_err("db lock", e))?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| internal_err("begin delete tx", e))?;
        tx.execute(
            "DELETE FROM candidate_prefs WHERE user_id = ?1",
            params![&user_id],
        )
        .map_err(|e| internal_err("delete prefs", e))?;
        tx.execute("DELETE FROM devices WHERE user_id = ?1", params![&user_id])
            .map_err(|e| internal_err("delete devices", e))?;
        let affected = tx
            .execute("DELETE FROM users WHERE id = ?1", params![&user_id])
            .map_err(|e| internal_err("delete user", e))?;
        tx.commit().map_err(|e| internal_err("commit delete", e))?;
        Ok::<usize, (StatusCode, String)>(affected)
    })
    .await
    .map_err(|e| internal_err("join delete_account_me", e))??;

    if deleted == 0 {
        return Err((StatusCode::UNAUTHORIZED, "user not found".into()));
    }
    Ok(Json(serde_json::json!({ "deleted": true })))
}

async fn sync_exchange(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<SyncExchangeRequest>,
) -> Result<Json<SyncExchangeResponse>, (StatusCode, String)> {
    let claims = state.verify_bearer(&headers)?;
    if req.pref_deltas.len() > MAX_PREF_DELTAS_PER_SYNC {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("单次同步偏好条数超过上限 ({MAX_PREF_DELTAS_PER_SYNC})"),
        ));
    }

    let db_arc = state.db.clone();
    let user_id = claims.sub;

    let response = tokio::task::spawn_blocking(move || {
        let now_ms = Utc::now().timestamp_millis();
        let mut db = db_arc.lock().map_err(|e| internal_err("db lock", e))?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| internal_err("begin sync tx", e))?;

        let (
            mut server_rev,
            mut srv_settings_json,
            mut srv_settings_ts,
            mut srv_userdb,
            mut srv_userdb_ts,
        ): (i64, Option<String>, i64, Option<String>, i64) = tx
            .query_row(
                "SELECT server_rev, settings_json, settings_updated_at, userdb_b64, userdb_updated_at FROM users WHERE id = ?1",
                params![&user_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()
            .map_err(|e| internal_err("select sync user", e))?
            .ok_or((StatusCode::UNAUTHORIZED, "user not found".into()))?;

        let mut mutated = false;

        // 1. LWW merge settings (ONLY when include_settings == true; preserve existing cloud custom_phrases!)
        let mut srv_custom_phrases: Vec<xingyu_core::settings::CustomPhraseEntry> = srv_settings_json
            .as_deref()
            .and_then(|s| serde_json::from_str::<XingYuSettings>(s).ok())
            .map(|s| s.dict.custom_phrases)
            .unwrap_or_default();

        // R31-16: Single authoritative server-side sanitizer stripping ALL per-device secrets & compat lists
        // (including E2EE passphrase, WebDAV username/password, LAN relay config, and AI API tokens) on BOTH
        // ingest and outbound response!
        let sanitize_cloud_settings = |s: &mut XingYuSettings| {
            s.ai = xingyu_core::settings::AiSettings::default();
            s.sync = xingyu_core::settings::SyncSettings::default();
            s.app_compat = xingyu_core::settings::AppCompatSettings::default();
        };

        if req.include_settings {
            if let Some(mut client_settings) = req.settings {
                // R31-17: Validate settings invariants BEFORE accepting into cloud storage so malformed
                // settings (e.g., page_size=0) can NEVER poison other devices' strict settings readers!
                if let Err(err) = xingyu_core::settings::validate_settings_invariants(&client_settings) {
                    return Err((StatusCode::BAD_REQUEST, format!("同步设置参数无效: {err}")));
                }
                let clamped_ts = clamp_ts(client_settings.updated_at_ms, now_ms);
                if clamped_ts > srv_settings_ts {
                    client_settings.updated_at_ms = clamped_ts;
                    sanitize_cloud_settings(&mut client_settings);
                    // SYNC01/NEW-PRIV04: ALWAYS preserve existing cloud custom_phrases during settings LWW write
                    // (step 1b below independently merges req.custom_phrases when include_prefs == true!)
                    client_settings.dict.custom_phrases = srv_custom_phrases.clone();
                    let json_str = serde_json::to_string(&client_settings)
                        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
                    srv_settings_json = Some(json_str);
                    srv_settings_ts = clamped_ts;
                    mutated = true;
                }
            }
        }

        // 1b. SYNC03B / NEW-PRIV04 / R31-18: Validate EVERY submitted custom phrase entry strictly
        // BEFORE dedup or count limits so out-of-range timestamps never enter cloud storage!
        if req.include_prefs {
            if let Some(ref client_phrases) = req.custom_phrases {
                for cp in client_phrases {
                    if let Err(err) = xingyu_core::settings::validate_custom_phrase_entry(cp) {
                        return Err((StatusCode::BAD_REQUEST, format!("同步自定义短语无效: {err}")));
                    }
                }
                let mut merged_phrases = srv_custom_phrases.clone();
                let mut changed = false;
                for cp in client_phrases {
                    if !cp.abbr.trim().is_empty()
                        && !cp.text.trim().is_empty()
                        && merged_phrases.len() < 2000
                        && !merged_phrases.iter().any(|p| p.abbr == cp.abbr && p.text == cp.text)
                    {
                        merged_phrases.push(cp.clone());
                        changed = true;
                    }
                }
                if changed {
                    srv_custom_phrases = merged_phrases;
                    let mut base = srv_settings_json
                        .as_deref()
                        .and_then(|s| serde_json::from_str::<XingYuSettings>(s).ok())
                        .unwrap_or_default();
                    base.dict.custom_phrases = srv_custom_phrases.clone();
                    srv_settings_json = Some(
                        serde_json::to_string(&base)
                            .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?,
                    );
                    mutated = true;
                }
            }
        }

        let next_rev = server_rev + 1;
        let mut current_pref_rows: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM candidate_prefs WHERE user_id = ?1",
                params![&user_id],
                |r| r.get(0),
            )
            .unwrap_or(0);

        // 2. CRDT LWW merge candidate_prefs (SYNC03: ONLY when include_prefs == true!)
        if req.include_prefs {
            for rec in &req.pref_deltas {
                // R29-20 + R30-14: Validate EVERY submitted record's timestamp range BEFORE any `continue`
                // so invalid slot/key records can NEVER bypass timestamp rejection!
                if !(0..=xingyu_core::evolution::MAX_VALID_EPOCH_MS).contains(&rec.updated_at_ms)
                    || rec.updated_at_ms > now_ms.saturating_add(MAX_FUTURE_SKEW_MS)
                {
                    return Err((
                        StatusCode::BAD_REQUEST,
                        "候选偏好时间戳超出合法或允许的时钟偏移范围".to_string(),
                    ));
                }
                if let PrefOp::Pin(slot) = rec.op {
                    if slot == 0 || slot > MAX_PIN_SLOT {
                        continue;
                    }
                }
                let sc = sanitize_pref_token(&rec.schema_id);
                let cd = sanitize_pref_token(&rec.code);
                let wd = sanitize_pref_token(&rec.word);
                let dev = sanitize_pref_token(&rec.device_id);
                if sc.is_empty()
                    || cd.is_empty()
                    || wd.is_empty()
                    || sc.len() > MAX_FIELD_BYTES
                    || cd.len() > MAX_FIELD_BYTES
                    || wd.len() > MAX_FIELD_BYTES
                    || dev.len() > MAX_FIELD_BYTES
                {
                    continue;
                }
                let rec_ts = rec.updated_at_ms;
                let op_json = serde_json::to_string(&rec.op)
                    .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;

                let existing: Option<(i64, String, String)> = tx
                    .query_row(
                        "SELECT updated_at_ms, device_id, op_json FROM candidate_prefs WHERE user_id=?1 AND schema_id=?2 AND code=?3 AND word=?4",
                        params![&user_id, &sc, &cd, &wd],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()
                    .map_err(|e| internal_err("select pref", e))?;

                let is_new_row = existing.is_none();
                if is_new_row && current_pref_rows >= MAX_PREFS_PER_USER {
                    return Err((
                        StatusCode::PAYLOAD_TOO_LARGE,
                        format!("用户置顶/删词记录数已达上限 ({MAX_PREFS_PER_USER})"),
                    ));
                }
                let should_write = match existing {
                    Some((ts, existing_dev, existing_op_json)) => {
                        let existing_op_key = serde_json::from_str::<xingyu_core::prefs::PrefOp>(&existing_op_json)
                            .map(|op| xingyu_core::prefs::pref_op_lww_key(&op))
                            .unwrap_or((0, 0));
                        let cand_k = (
                            rec_ts,
                            dev.as_bytes(),
                            xingyu_core::prefs::pref_op_lww_key(&rec.op),
                        );
                        let ex_k = (ts, existing_dev.as_bytes(), existing_op_key);
                        cand_k > ex_k
                    }
                    None => true,
                };
                if should_write {
                    tx.execute(
                        "INSERT INTO candidate_prefs (user_id, schema_id, code, word, op_json, updated_at_ms, device_id, rev)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                         ON CONFLICT(user_id, schema_id, code, word) DO UPDATE SET
                           op_json=excluded.op_json, updated_at_ms=excluded.updated_at_ms, device_id=excluded.device_id, rev=excluded.rev",
                        params![&user_id, &sc, &cd, &wd, &op_json, rec_ts, &dev, next_rev],
                    )
                    .map_err(|e| internal_err("upsert pref", e))?;
                    if is_new_row {
                        current_pref_rows += 1;
                    }
                    mutated = true;
                }
            }
        }

        // 3. SYNC03/SYNC04/SYNC04A/SYNC04C: Word-by-word CRDT union merge for personal word-frequency snapshots
        //    ONLY when include_userdb == true; rejects invalid non-JSON payloads, caps at 4000 entries & <=512 KiB,
        //    and bumps server timestamp/version ONLY when merged content actually changed!
        const MAX_UDB_ENTRIES: usize = 4_000;
        const MAX_UDB_COUNT: u32 = 50_000;
        const MAX_UDB_JSON_BYTES: usize = 512 * 1024;
        let clamped_udb_ts = clamp_ts(req.userdb_updated_at_ms, now_ms);
        let mut client_udb_needs_merged = false;
        let mut server_userdb_scrubbed = false;
        if req.include_userdb {
            use base64::Engine as _;
            let decode_map = |b64: &str| -> Result<std::collections::BTreeMap<String, u32>, String> {
                let raw = base64::engine::general_purpose::STANDARD
                    .decode(b64.trim())
                    .map_err(|e| format!("invalid base64 userdb snapshot: {e}"))?;
                if raw.len() > MAX_UDB_JSON_BYTES {
                    return Err("userdb snapshot exceeds 512 KiB limit".into());
                }
                // R35-13: Enforce strict UTF-8 & zero duplicate JSON keys (matching client `builtin_engine.rs`)
                // so duplicate-key stored snapshots fail closed (500, preserving raw bytes) and bad uploads return 400!
                let raw_str = std::str::from_utf8(&raw)
                    .map_err(|e| format!("invalid UTF-8 userdb snapshot: {e}"))?;
                xingyu_core::evolution::validate_json_root_object_no_dup_keys(raw_str)
                    .map_err(|e| format!("invalid userdb JSON structure or duplicate keys: {e}"))?;
                let parsed = serde_json::from_str::<std::collections::BTreeMap<String, u32>>(raw_str)
                    .map_err(|e| format!("invalid JSON userdb snapshot: {e}"))?;
                let mut clean = std::collections::BTreeMap::new();
                // R32-15: Reuse exact Rust client `is_safe_user_freq_key` predicate (blocking emails,
                // URLs, credentials, control chars, oversized keys) AND clamp counts to `1..=50_000`
                // BEFORE ranking & truncating to 4,000 entries!
                for (k, v) in parsed {
                    if xingyu_core::evolution::is_safe_user_freq_key(&k) && v > 0 {
                        clean.insert(k, v.min(MAX_UDB_COUNT));
                    }
                }
                Ok(clean)
            };
            let trim_and_encode = |map: &std::collections::BTreeMap<String, u32>| -> Result<String, (StatusCode, String)> {
                let mut pairs: Vec<(&String, u32)> = map
                    .iter()
                    .filter(|(k, v)| xingyu_core::evolution::is_safe_user_freq_key(k) && **v > 0)
                    .map(|(k, &v)| (k, v.min(MAX_UDB_COUNT)))
                    .collect();
                pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
                pairs.truncate(MAX_UDB_ENTRIES);
                let mut bounded: std::collections::BTreeMap<String, u32> =
                    pairs.iter().map(|(k, v)| ((*k).clone(), *v)).collect();
                let mut json_bytes = serde_json::to_vec(&bounded)
                    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
                // Enforce byte ceiling deterministically (drop lowest-freq tail entries if needed)
                while json_bytes.len() > MAX_UDB_JSON_BYTES && !pairs.is_empty() {
                    let new_len = (pairs.len() * 9) / 10;
                    pairs.truncate(new_len.max(1));
                    bounded = pairs.iter().map(|(k, v)| ((*k).clone(), *v)).collect();
                    json_bytes = serde_json::to_vec(&bounded)
                        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
                }
                Ok(base64::engine::general_purpose::STANDARD.encode(json_bytes))
            };

            // R34-15: Distinguish missing `srv_userdb` (`None`) from corrupt/unparseable stored snapshot;
            // NEVER treat a decode failure as empty and overwrite original server data!
            let existing_srv_map = match srv_userdb.as_deref() {
                None => std::collections::BTreeMap::new(),
                Some(s) => decode_map(s).map_err(|e| internal_err("decode existing server userdb", e))?,
            };

            // R33-15 + R34-16: ALWAYS sanitize any legacy pre-existing stored `srv_userdb` whenever `include_userdb`
            // is requested (even on `null` or empty client upload!) and mark `server_userdb_scrubbed` when canonical
            // encoded bytes changed so the scrubbed snapshot is guaranteed to be returned!
            let mut merged_map = existing_srv_map.clone();
            let mut server_changed = false;
            if let Some(ref client_udb) = req.userdb_snapshot_b64 {
                let client_map = decode_map(client_udb)
                    .map_err(|msg| (StatusCode::BAD_REQUEST, msg))?;
                for (word, &cnt) in &client_map {
                    let entry = merged_map.entry(word.clone()).or_insert(0);
                    if cnt > *entry {
                        *entry = cnt;
                        server_changed = true;
                    }
                }
                for (word, &cnt) in &merged_map {
                    if client_map.get(word).copied().unwrap_or(0) < cnt {
                        client_udb_needs_merged = true;
                    }
                }
            }
            if srv_userdb.is_some() || server_changed || !merged_map.is_empty() {
                let encoded = trim_and_encode(&merged_map)?;
                if srv_userdb.as_deref() != Some(encoded.as_str()) {
                    if !server_changed && srv_userdb.is_some() {
                        server_userdb_scrubbed = true;
                    }
                    srv_userdb = Some(encoded);
                    srv_userdb_ts = srv_userdb_ts.max(clamped_udb_ts).max(now_ms).saturating_add(1);
                    mutated = true;
                }
            }
        }

        if mutated {
            server_rev = next_rev;
            tx.execute(
                "UPDATE users SET server_rev=?1, settings_json=?2, settings_updated_at=?3, userdb_b64=?4, userdb_updated_at=?5 WHERE id=?6",
                params![
                    server_rev,
                    &srv_settings_json,
                    srv_settings_ts,
                    &srv_userdb,
                    srv_userdb_ts,
                    &user_id
                ],
            )
            .map_err(|e| internal_err("update user rev", e))?;
        }

        let now = Utc::now().to_rfc3339();
        let _ = tx.execute(
            "UPDATE devices SET last_sync_at = ?1 WHERE id = ?2 AND user_id = ?3",
            params![&now, &req.device_id, &user_id],
        );

        // NEW-PRIV05 / SYNC02C: Only query requested categories and propagate row/op parse errors!
        let remote_pref_deltas: Vec<PrefRecord> = if req.include_prefs {
            let since = req.since_rev.max(0);
            let mut stmt = if since > 0 {
                tx.prepare("SELECT schema_id, code, word, op_json, updated_at_ms, device_id FROM candidate_prefs WHERE user_id=?1 AND rev > ?2")
            } else {
                tx.prepare("SELECT schema_id, code, word, op_json, updated_at_ms, device_id FROM candidate_prefs WHERE user_id=?1 AND rev >= ?2")
            }
            .map_err(|e| internal_err("prepare remote prefs", e))?;
            let rows = stmt
                .query_map(params![&user_id, since], |r| {
                    let op_str: String = r.get(3)?;
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        op_str,
                        r.get::<_, i64>(4)?,
                        r.get::<_, String>(5)?,
                    ))
                })
                .map_err(|e| internal_err("query remote prefs", e))?;
            let mut out = Vec::new();
            for row in rows {
                let (schema_id, code, word, op_str, updated_at_ms, device_id) =
                    row.map_err(|e| internal_err("read remote pref row", e))?;
                let op: PrefOp = serde_json::from_str(&op_str)
                    .map_err(|e| internal_err("parse remote pref op", e))?;
                out.push(PrefRecord {
                    schema_id,
                    code,
                    word,
                    op,
                    updated_at_ms,
                    device_id,
                });
            }
            out
        } else {
            Vec::new()
        };

        tx.commit().map_err(|e| internal_err("commit sync", e))?;

        // NEW-PRIV05 + R31-16: Always sanitize ALL device-private AI/Sync/AppCompat fields & strip custom_phrases!
        let merged_settings = if req.include_settings {
            srv_settings_json
                .as_deref()
                .and_then(|s| serde_json::from_str::<XingYuSettings>(s).ok())
                .map(|mut s| {
                    s.ai = xingyu_core::settings::AiSettings::default();
                    s.sync = xingyu_core::settings::SyncSettings::default();
                    s.app_compat = xingyu_core::settings::AppCompatSettings::default();
                    s.dict.custom_phrases.clear();
                    s
                })
        } else {
            None
        };
        let return_custom_phrases = if req.include_prefs && !srv_custom_phrases.is_empty() {
            Some(srv_custom_phrases)
        } else {
            None
        };

        let return_userdb = if req.include_userdb
            && (client_udb_needs_merged || server_userdb_scrubbed || srv_userdb_ts > clamped_udb_ts)
        {
            srv_userdb
        } else {
            None
        };

        Ok::<_, (StatusCode, String)>(SyncExchangeResponse {
            server_rev,
            settings: merged_settings,
            custom_phrases: return_custom_phrases,
            remote_pref_deltas,
            userdb_snapshot_b64: return_userdb,
            userdb_updated_at_ms: if req.include_userdb { srv_userdb_ts } else { 0 },
        })
    })
    .await
    .map_err(|e| internal_err("join sync", e))??;

    Ok(Json(response))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;
    use xingyu_core::prefs::CandidatePrefStore;
    use xingyu_core::sync_client::SyncClient;

    #[tokio::test]
    async fn full_multi_device_auth_and_sync_convergence() {
        let tmp = std::env::temp_dir().join(format!("xingyu_sync_test_{}", uuid::Uuid::new_v4()));
        let state =
            AppState::open(&tmp, Some("test-super-secret-jwt-key-1234567890".into())).unwrap();
        let db_check = state.db.clone();
        let app = build_router(state);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_url = format!("http://{addr}");
        let srv = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let client = SyncClient::new();
        let pc_sess = client
            .register(
                &server_url,
                "alice",
                "alice@example.com",
                "Pass123456!",
                "PC1-Win11",
                "windows",
            )
            .await
            .unwrap();
        let phone_sess = client
            .login(
                &server_url,
                "alice",
                "Pass123456!",
                "Pixel-Android",
                "android",
            )
            .await
            .unwrap();

        let summary = client.account_summary(&pc_sess).await.unwrap();
        assert_eq!(summary.devices.len(), 2);

        // PC sets a secret AI token (must be stripped before syncing!) and pins '卧室' + real JSON word freq
        use base64::Engine as _;
        let pc_freq_b64 = base64::engine::general_purpose::STANDARD.encode(r#"{"星语":5}"#.as_bytes());
        let phone_freq_b64 = base64::engine::general_purpose::STANDARD.encode(r#"{"测试":3}"#.as_bytes());
        let mut pc_settings = XingYuSettings::default();
        pc_settings.appearance.font_contrast = 1.6;
        pc_settings.ai.api_token = "local-secret-must-not-sync".into();
        pc_settings.updated_at_ms = chrono::Utc::now().timestamp_millis();
        let mut pc_prefs = CandidatePrefStore::default();
        pc_prefs.pin_top("wanxiang_pro", "woui", "卧室", 3, &pc_sess.device_id);
        let (out1, _, _) = client
            .sync_now(
                &pc_sess,
                0,
                &mut pc_settings,
                &mut pc_prefs,
                Some(pc_freq_b64),
                1000,
            )
            .await
            .unwrap();
        assert_eq!(out1.server_rev, 1);

        // Phone syncs with disjoint word freq {"测试":3}: receives font_contrast=1.6, pinned '卧室',
        // CRDT-merged union {"测试":3,"星语":5}, AND empty api_token!
        let mut phone_settings = XingYuSettings::default();
        let mut phone_prefs = CandidatePrefStore::default();
        let (out2, remote_udb, remote_udb_ts) = client
            .sync_now(
                &phone_sess,
                0,
                &mut phone_settings,
                &mut phone_prefs,
                Some(phone_freq_b64),
                2000,
            )
            .await
            .unwrap();
        assert!(out2.settings_updated);
        assert_eq!(phone_settings.appearance.font_contrast, 1.6);
        assert!(phone_settings.ai.api_token.is_empty());
        assert_eq!(out2.prefs_merged.applied, 1);
        assert!(out2.userdb_updated);
        let merged_raw = base64::engine::general_purpose::STANDARD
            .decode(remote_udb.as_deref().unwrap())
            .unwrap();
        let merged_map: std::collections::BTreeMap<String, u32> =
            serde_json::from_slice(&merged_raw).unwrap();
        assert_eq!(merged_map.get("星语"), Some(&5));
        assert_eq!(merged_map.get("测试"), Some(&3));
        assert!(remote_udb_ts > 2000);

        // R31-16 + R31-17 + R31-18: Direct HTTP sync endpoint MUST strip E2EE/WebDAV secrets on
        // ingest & response, reject invalid settings (`page_size=0`), and reject negative phrase timestamps!
        async fn post_sync_raw(addr: std::net::SocketAddr, token: &str, body: &serde_json::Value) -> (u16, String) {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let payload = body.to_string();
            let req = format!(
                "POST /v1/sync/exchange HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
            let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
            stream.write_all(req.as_bytes()).await.unwrap();
            let mut raw = Vec::new();
            stream.read_to_end(&mut raw).await.unwrap();
            let text = String::from_utf8_lossy(&raw).into_owned();
            let status = text
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(0);
            let body_str = text.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default();
            (status, body_str)
        }
        let mut secret_settings = XingYuSettings::default();
        secret_settings.updated_at_ms = chrono::Utc::now().timestamp_millis() + 500;
        secret_settings.sync.e2ee_passphrase = "super-secret-e2ee-pass".into();
        secret_settings.sync.e2ee_webdav_username = "dav-user".into();
        secret_settings.sync.e2ee_webdav_password = "dav-secret-password".into();
        let (st_secret, body_raw) = post_sync_raw(
            addr,
            &pc_sess.access_token,
            &serde_json::json!({
                "device_id": pc_sess.device_id,
                "since_rev": 0,
                "include_settings": true,
                "include_prefs": false,
                "include_userdb": false,
                "settings": secret_settings,
                "pref_deltas": [],
                "userdb_snapshot_b64": null,
                "userdb_updated_at_ms": 0
            }),
        )
        .await;
        assert_eq!(st_secret, 200);
        let body_secret: serde_json::Value = serde_json::from_str(&body_raw).unwrap();
        assert_eq!(body_secret["settings"]["sync"]["e2ee_passphrase"], "", "R31-16: response must strip e2ee_passphrase");
        assert_eq!(body_secret["settings"]["sync"]["e2ee_webdav_password"], "", "R31-16: response must strip webdav password");
        {
            let db = db_check.lock().unwrap();
            let raw_db_s: String = db
                .query_row("SELECT settings_json FROM users LIMIT 1", [], |r| r.get(0))
                .unwrap();
            assert!(!raw_db_s.contains("super-secret-e2ee-pass"), "R31-16: DB must not persist e2ee_passphrase");
            assert!(!raw_db_s.contains("dav-secret-password"), "R31-16: DB must not persist webdav password");
        }
        let mut bad_ps = XingYuSettings::default();
        bad_ps.updated_at_ms = chrono::Utc::now().timestamp_millis() + 900;
        bad_ps.input.page_size = 0;
        let (st_bad_ps, _) = post_sync_raw(
            addr,
            &pc_sess.access_token,
            &serde_json::json!({
                "device_id": pc_sess.device_id,
                "since_rev": 0,
                "include_settings": true,
                "include_prefs": false,
                "include_userdb": false,
                "settings": bad_ps,
                "pref_deltas": [],
                "userdb_snapshot_b64": null,
                "userdb_updated_at_ms": 0
            }),
        )
        .await;
        assert_eq!(st_bad_ps, 400, "R31-17: page_size=0 must return 400");
        let (st_bad_phrase, _) = post_sync_raw(
            addr,
            &pc_sess.access_token,
            &serde_json::json!({
                "device_id": pc_sess.device_id,
                "since_rev": 0,
                "include_settings": false,
                "include_prefs": true,
                "include_userdb": false,
                "custom_phrases": [{"abbr": "bad", "text": "非法", "rank": 1, "enabled": true, "updated_at_ms": -1}],
                "pref_deltas": [],
                "userdb_snapshot_b64": null,
                "userdb_updated_at_ms": 0
            }),
        )
        .await;
        assert_eq!(st_bad_phrase, 400, "R31-18: negative phrase timestamp must return 400");

        // R32-15: Server userdb merge must drop sensitive/control keys (`user@example.com`, `a\tb`)
        // AND clamp counts to `<= 50_000`!
        let dirty_udb = base64::engine::general_purpose::STANDARD.encode(
            r#"{"user@example.com":999999,"a\tb":100,"合法词":999999}"#.as_bytes(),
        );
        let (st_udb, udb_body_raw) = post_sync_raw(
            addr,
            &pc_sess.access_token,
            &serde_json::json!({
                "device_id": pc_sess.device_id,
                "since_rev": 0,
                "include_settings": false,
                "include_prefs": false,
                "include_userdb": true,
                "settings": null,
                "pref_deltas": [],
                "userdb_snapshot_b64": dirty_udb,
                "userdb_updated_at_ms": chrono::Utc::now().timestamp_millis() + 1200
            }),
        )
        .await;
        assert_eq!(st_udb, 200);
        let udb_resp: serde_json::Value = serde_json::from_str(&udb_body_raw).unwrap();
        let ret_b64 = udb_resp["userdb_snapshot_b64"].as_str().unwrap();
        let ret_raw = base64::engine::general_purpose::STANDARD.decode(ret_b64).unwrap();
        let ret_map: std::collections::BTreeMap<String, u32> = serde_json::from_slice(&ret_raw).unwrap();
        assert!(!ret_map.contains_key("user@example.com"), "R32-15: email must be filtered out");
        assert!(!ret_map.contains_key("a\tb"), "R32-15: control char key must be filtered out");
        assert_eq!(ret_map.get("合法词"), Some(&50_000), "R32-15: count must clamp to 50_000");

        // R33-15: Legacy pre-existing dirty DB userdb snapshot is scrubbed even when client uploads `null`!
        {
            let db = db_check.lock().unwrap();
            let legacy_dirty = base64::engine::general_purpose::STANDARD.encode(
                r#"{"legacy@secret.com":777777,"保留词":888888}"#.as_bytes(),
            );
            db.execute("UPDATE users SET userdb_b64=?1, userdb_updated_at=?2", params![legacy_dirty, 9_999_999_999_999i64]).unwrap();
        }
        let (st_clean, clean_body_raw) = post_sync_raw(
            addr,
            &pc_sess.access_token,
            &serde_json::json!({
                "device_id": pc_sess.device_id,
                "since_rev": 0,
                "include_settings": false,
                "include_prefs": false,
                "include_userdb": true,
                "settings": null,
                "pref_deltas": [],
                "userdb_snapshot_b64": null,
                "userdb_updated_at_ms": 0
            }),
        )
        .await;
        assert_eq!(st_clean, 200);
        let clean_resp: serde_json::Value = serde_json::from_str(&clean_body_raw).unwrap();
        let clean_b64 = clean_resp["userdb_snapshot_b64"].as_str().unwrap();
        let clean_raw = base64::engine::general_purpose::STANDARD.decode(clean_b64).unwrap();
        let clean_map: std::collections::BTreeMap<String, u32> = serde_json::from_slice(&clean_raw).unwrap();
        assert!(!clean_map.contains_key("legacy@secret.com"), "R33-15: legacy email must be scrubbed on null upload");
        assert_eq!(clean_map.get("保留词"), Some(&50_000), "R33-15: legacy count must be clamped to 50_000");

        // R34-16: Scrubbed legacy snapshot MUST still be returned even when client sends a far-future
        // unclamped `userdb_updated_at_ms` alongside `userdb_snapshot_b64: null`!
        {
            let db = db_check.lock().unwrap();
            let legacy_dirty2 = base64::engine::general_purpose::STANDARD.encode(
                r#"{"future@leak.com":900000,"稳健词":700000}"#.as_bytes(),
            );
            db.execute("UPDATE users SET userdb_b64=?1, userdb_updated_at=?2", params![legacy_dirty2, 1_700_000_000_000i64]).unwrap();
        }
        let (st_fut, fut_body_raw) = post_sync_raw(
            addr,
            &pc_sess.access_token,
            &serde_json::json!({
                "device_id": pc_sess.device_id,
                "since_rev": 0,
                "include_settings": false,
                "include_prefs": false,
                "include_userdb": true,
                "settings": null,
                "pref_deltas": [],
                "userdb_snapshot_b64": null,
                "userdb_updated_at_ms": chrono::Utc::now().timestamp_millis() + 999_999_999
            }),
        )
        .await;
        assert_eq!(st_fut, 200);
        let fut_resp: serde_json::Value = serde_json::from_str(&fut_body_raw).unwrap();
        let fut_b64 = fut_resp["userdb_snapshot_b64"].as_str().expect("R34-16: scrubbed snapshot must be returned");
        let fut_raw = base64::engine::general_purpose::STANDARD.decode(fut_b64).unwrap();
        let fut_map: std::collections::BTreeMap<String, u32> = serde_json::from_slice(&fut_raw).unwrap();
        assert!(!fut_map.contains_key("future@leak.com"));
        assert_eq!(fut_map.get("稳健词"), Some(&50_000));

        // R34-15: Corrupt stored `userdb_b64` in DB must fail closed (HTTP 500) and preserve raw DB column untouched!
        let corrupt_marker = "!!!NOT_VALID_BASE64_OR_JSON!!!";
        {
            let db = db_check.lock().unwrap();
            db.execute("UPDATE users SET userdb_b64=?1", params![corrupt_marker]).unwrap();
        }
        let (st_corrupt, _) = post_sync_raw(
            addr,
            &pc_sess.access_token,
            &serde_json::json!({
                "device_id": pc_sess.device_id,
                "since_rev": 0,
                "include_settings": false,
                "include_prefs": false,
                "include_userdb": true,
                "settings": null,
                "pref_deltas": [],
                "userdb_snapshot_b64": null,
                "userdb_updated_at_ms": 0
            }),
        )
        .await;
        assert_eq!(st_corrupt, 500, "R34-15: corrupt stored server userdb must fail closed with 500");
        {
            let db = db_check.lock().unwrap();
            let preserved: String = db.query_row("SELECT userdb_b64 FROM users LIMIT 1", [], |r| r.get(0)).unwrap();
            assert_eq!(preserved, corrupt_marker, "R34-15: corrupt stored userdb must NOT be overwritten with empty map!");
        }

        // R35-13: Duplicate-key userdb JSON must return 500 & preserve DB on stored snapshot, and 400 on client upload!
        let dup_key_b64 = base64::engine::general_purpose::STANDARD.encode(r#"{"测试词":500,"测试词":1}"#.as_bytes());
        {
            let db = db_check.lock().unwrap();
            db.execute("UPDATE users SET userdb_b64=?1", params![dup_key_b64]).unwrap();
        }
        let (st_dup_srv, _) = post_sync_raw(
            addr,
            &pc_sess.access_token,
            &serde_json::json!({
                "device_id": pc_sess.device_id,
                "since_rev": 0,
                "include_settings": false,
                "include_prefs": false,
                "include_userdb": true,
                "settings": null,
                "pref_deltas": [],
                "userdb_snapshot_b64": null,
                "userdb_updated_at_ms": 0
            }),
        )
        .await;
        assert_eq!(st_dup_srv, 500, "R35-13: duplicate-key stored userdb must return 500");
        {
            let db = db_check.lock().unwrap();
            let preserved_dup: String = db.query_row("SELECT userdb_b64 FROM users LIMIT 1", [], |r| r.get(0)).unwrap();
            assert_eq!(preserved_dup, dup_key_b64, "R35-13: duplicate-key stored snapshot must remain untouched");
            db.execute("UPDATE users SET userdb_b64=NULL", []).unwrap();
        }
        let (st_dup_cli, _) = post_sync_raw(
            addr,
            &pc_sess.access_token,
            &serde_json::json!({
                "device_id": pc_sess.device_id,
                "since_rev": 0,
                "include_settings": false,
                "include_prefs": false,
                "include_userdb": true,
                "settings": null,
                "pref_deltas": [],
                "userdb_snapshot_b64": dup_key_b64,
                "userdb_updated_at_ms": chrono::Utc::now().timestamp_millis()
            }),
        )
        .await;
        assert_eq!(st_dup_cli, 400, "R35-13: duplicate-key client userdb upload must return 400");

        // App Store Guideline 5.1.1(v): permanent account deletion removes user, devices, & prefs and returns 401 (A35)
        client.delete_account(&pc_sess).await.unwrap();
        let after_del = client.account_summary(&phone_sess).await;
        assert!(
            matches!(after_del, Err(xingyu_core::sync_client::SyncError::Server(401, _))),
            "expected HTTP 401 after deletion, got: {after_del:?}"
        );
        {
            let db = db_check.lock().unwrap();
            let u_cnt: i64 = db.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0)).unwrap();
            let d_cnt: i64 = db.query_row("SELECT COUNT(*) FROM devices", [], |r| r.get(0)).unwrap();
            let p_cnt: i64 = db.query_row("SELECT COUNT(*) FROM candidate_prefs", [], |r| r.get(0)).unwrap();
            assert_eq!((u_cnt, d_cnt, p_cnt), (0, 0, 0), "all user rows must be deleted");
        }

        srv.abort();
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
