use crate::api::{ApiError, AppState};
use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use axum::{
    extract::{Path, Request, State},
    http::{header, StatusCode},
    middleware::Next,
    response::Response,
    Json,
};
use rand::RngCore;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::{Duration, Instant}};

const MIN_PASSWORD_LEN: usize = 12;
const FREE_ATTEMPTS: u32 = 5;
const MAX_LOCKOUT: Duration = Duration::from_secs(3600);

/// Failed-login tracking. One counter for the whole server: this is a
/// single-user system, and a per-IP counter is useless behind a tunnel.
#[derive(Default)]
pub struct Limiter {
    fails: u32,
    locked_until: Option<Instant>,
}

impl Limiter {
    fn check(&self) -> Result<(), u64> {
        match self.locked_until {
            Some(t) if t > Instant::now() => Err((t - Instant::now()).as_secs() + 1),
            _ => Ok(()),
        }
    }

    fn fail(&mut self) {
        self.fails += 1;
        if self.fails >= FREE_ATTEMPTS {
            let secs = 30u64.saturating_mul(1 << (self.fails - FREE_ATTEMPTS).min(12));
            self.locked_until = Some(Instant::now() + Duration::from_secs(secs).min(MAX_LOCKOUT));
        }
    }

    fn succeed(&mut self) {
        *self = Limiter::default();
    }
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn new_token() -> String {
    let mut b = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

fn bad(code: StatusCode, msg: &str) -> ApiError {
    ApiError(code, msg.to_string())
}

#[derive(Serialize)]
pub struct Status {
    pub setup_required: bool,
    pub passkeys: bool,
}

pub async fn status(State(s): State<Arc<AppState>>) -> Result<Json<Status>, ApiError> {
    let db = s.db.lock().await;
    Ok(Json(Status { setup_required: !db.has_admin()?, passkeys: db.has_passkey()? }))
}

#[derive(Deserialize)]
pub struct SetupRequest {
    password: String,
    device_name: Option<String>,
}

#[derive(Serialize)]
pub struct TokenResponse {
    pub token: String,
    pub device_id: String,
}

pub async fn setup(
    State(s): State<Arc<AppState>>,
    Json(r): Json<SetupRequest>,
) -> Result<Json<TokenResponse>, ApiError> {
    if r.password.chars().count() < MIN_PASSWORD_LEN {
        return Err(bad(
            StatusCode::BAD_REQUEST,
            &format!("password must be at least {MIN_PASSWORD_LEN} characters"),
        ));
    }
    let pw = r.password;
    let hash = tokio::task::spawn_blocking(move || {
        Argon2::default()
            .hash_password(pw.as_bytes(), &SaltString::generate(&mut OsRng))
            .map(|h| h.to_string())
    })
    .await?
    .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let db = s.db.lock().await;
    // The admin row has a fixed id, so a second setup attempt fails here even if racing.
    if !db.create_admin(&hash)? {
        return Err(bad(StatusCode::CONFLICT, "setup has already been completed"));
    }
    Ok(Json(issue_device(&db, r.device_name.as_deref().unwrap_or("This device"))?))
}

#[derive(Deserialize)]
pub struct LoginRequest {
    password: String,
    device_name: Option<String>,
}

pub async fn login(
    State(s): State<Arc<AppState>>,
    Json(r): Json<LoginRequest>,
) -> Result<Json<TokenResponse>, ApiError> {
    if let Err(wait) = s.limiter.lock().await.check() {
        return Err(bad(StatusCode::TOO_MANY_REQUESTS, &format!("too many attempts, try again in {wait}s")));
    }
    let stored = s.db.lock().await.admin_hash()?;
    let Some(stored) = stored else {
        return Err(bad(StatusCode::CONFLICT, "setup has not been completed"));
    };
    let pw = r.password;
    let ok = tokio::task::spawn_blocking(move || {
        PasswordHash::new(&stored)
            .map(|h| Argon2::default().verify_password(pw.as_bytes(), &h).is_ok())
            .unwrap_or(false)
    })
    .await?;

    let mut lim = s.limiter.lock().await;
    if !ok {
        lim.fail();
        return Err(bad(StatusCode::UNAUTHORIZED, "wrong password"));
    }
    lim.succeed();
    drop(lim);
    let db = s.db.lock().await;
    Ok(Json(issue_device(&db, r.device_name.as_deref().unwrap_or("Unnamed device"))?))
}

pub fn issue_device(db: &crate::db::Db, name: &str) -> rusqlite::Result<TokenResponse> {
    let token = new_token();
    let id = uuid::Uuid::new_v4().to_string();
    let t = now();
    let name: String = name.chars().take(64).collect();
    db.0.execute(
        "INSERT INTO devices (id, name, token_hash, created_at, last_seen) VALUES (?1, ?2, ?3, ?4, ?4)",
        params![id, name, hash_token(&token), t],
    )?;
    Ok(TokenResponse { token, device_id: id })
}

/// Rejects any request without a valid, unrevoked device token.
pub async fn require_auth(
    State(s): State<Arc<AppState>>,
    mut req: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let token = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or_else(|| bad(StatusCode::UNAUTHORIZED, "missing bearer token"))?;
    let device = s
        .db
        .lock()
        .await
        .touch_device(&hash_token(token))?
        .ok_or_else(|| bad(StatusCode::UNAUTHORIZED, "invalid or revoked token"))?;
    req.extensions_mut().insert(CurrentDevice(device));
    Ok(next.run(req).await)
}

#[derive(Clone)]
pub struct CurrentDevice(pub String);

#[derive(Serialize)]
pub struct DeviceInfo {
    id: String,
    name: String,
    created_at: i64,
    last_seen: i64,
    current: bool,
}

pub async fn list_devices(
    State(s): State<Arc<AppState>>,
    axum::Extension(cur): axum::Extension<CurrentDevice>,
) -> Result<Json<Vec<DeviceInfo>>, ApiError> {
    let db = s.db.lock().await;
    let mut st = db.0.prepare(
        "SELECT id, name, created_at, last_seen FROM devices WHERE revoked = 0 ORDER BY last_seen DESC",
    )?;
    let rows = st.query_map([], |r| {
        let id: String = r.get(0)?;
        Ok(DeviceInfo {
            current: id == cur.0,
            id,
            name: r.get(1)?,
            created_at: r.get(2)?,
            last_seen: r.get(3)?,
        })
    })?;
    Ok(Json(rows.collect::<Result<_, _>>()?))
}

pub const REAUTH_SECS: i64 = 300;

/// Risky actions need the password or a passkey within the last few minutes, even with a valid device token.
pub fn require_reauth(db: &crate::db::Db, device: &str) -> Result<(), ApiError> {
    if db.reauth_until(device)? < now() {
        return Err(bad(StatusCode::FORBIDDEN, "reauth_required"));
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct ReauthRequest {
    password: String,
}

pub async fn reauth(
    State(s): State<Arc<AppState>>,
    axum::Extension(cur): axum::Extension<CurrentDevice>,
    Json(r): Json<ReauthRequest>,
) -> Result<StatusCode, ApiError> {
    if let Err(wait) = s.limiter.lock().await.check() {
        return Err(bad(StatusCode::TOO_MANY_REQUESTS, &format!("too many attempts, try again in {wait}s")));
    }
    let stored = s.db.lock().await.admin_hash()?.ok_or_else(|| bad(StatusCode::CONFLICT, "setup has not been completed"))?;
    let pw = r.password;
    let ok = tokio::task::spawn_blocking(move || {
        PasswordHash::new(&stored).map(|h| Argon2::default().verify_password(pw.as_bytes(), &h).is_ok()).unwrap_or(false)
    })
    .await?;
    let mut lim = s.limiter.lock().await;
    if !ok {
        lim.fail();
        return Err(bad(StatusCode::UNAUTHORIZED, "wrong password"));
    }
    lim.succeed();
    drop(lim);
    s.db.lock().await.set_reauth(&cur.0, now() + REAUTH_SECS)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn revoke_device(
    State(s): State<Arc<AppState>>,
    axum::Extension(cur): axum::Extension<CurrentDevice>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_reauth(&*s.db.lock().await, &cur.0)?;
    let n = s.db.lock().await.0.execute("UPDATE devices SET revoked = 1 WHERE id = ?1", [id])?;
    if n == 0 {
        return Err(bad(StatusCode::NOT_FOUND, "no such device"));
    }
    Ok(StatusCode::NO_CONTENT)
}
