use crate::api::{ApiError, AppState};
use crate::auth::{self, CurrentDevice, TokenResponse};
use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, StatusCode},
    Json,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use webauthn_rs::prelude::*;

const CHALLENGE_TTL: Duration = Duration::from_secs(300);
/// Single-user server: every passkey belongs to this fixed user handle.
const OWNER: Uuid = Uuid::from_u128(1);

pub enum Pending {
    Register(PasskeyRegistration),
    Login(PasskeyAuthentication),
}

#[derive(Default)]
pub struct Challenges(HashMap<String, (Instant, Pending)>);

impl Challenges {
    fn put(&mut self, p: Pending) -> String {
        self.0.retain(|_, (t, _)| t.elapsed() < CHALLENGE_TTL);
        let id = uuid::Uuid::new_v4().to_string();
        self.0.insert(id.clone(), (Instant::now(), p));
        id
    }

    fn take(&mut self, id: &str) -> Option<Pending> {
        self.0.remove(id).filter(|(t, _)| t.elapsed() < CHALLENGE_TTL).map(|(_, p)| p)
    }
}

fn err(code: StatusCode, msg: &str) -> ApiError {
    ApiError(code, msg.to_string())
}

/// WebAuthn binds a passkey to the site's hostname, so the relying party comes from the page's Origin,
/// and only localhost or the configured tunnel domain are accepted.
fn webauthn(s: &AppState, headers: &HeaderMap) -> Result<Webauthn, ApiError> {
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .and_then(|o| url::Url::parse(o).ok())
        .ok_or_else(|| err(StatusCode::BAD_REQUEST, "missing Origin header"))?;
    let host = origin.host_str().unwrap_or_default().to_string();
    let allowed = (host == "localhost" && origin.scheme() == "http")
        || (origin.scheme() == "https" && s.tunnel_domain.as_deref() == Some(host.as_str()));
    if !allowed {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "passkeys only work on http://localhost or your tunnel domain over https",
        ));
    }
    WebauthnBuilder::new(&host, &origin)
        .and_then(|b| b.rp_name("Kestrel").build())
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))
}

fn stored_passkeys(db: &crate::db::Db) -> rusqlite::Result<Vec<(String, Passkey)>> {
    let mut st = db.0.prepare("SELECT id, credential FROM passkeys")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    Ok(rows
        .filter_map(Result::ok)
        .filter_map(|(id, j)| serde_json::from_str(&j).ok().map(|p| (id, p)))
        .collect())
}

#[derive(Serialize)]
pub struct PasskeyInfo {
    id: String,
    name: String,
    created_at: i64,
}

pub async fn list(State(s): State<Arc<AppState>>) -> Result<Json<Vec<PasskeyInfo>>, ApiError> {
    let db = s.db.lock().await;
    let mut st = db.0.prepare("SELECT id, name, created_at FROM passkeys ORDER BY created_at")?;
    let rows = st.query_map([], |r| Ok(PasskeyInfo { id: r.get(0)?, name: r.get(1)?, created_at: r.get(2)? }))?;
    Ok(Json(rows.collect::<Result<_, _>>()?))
}

#[derive(Serialize)]
pub struct Start<T> {
    challenge_id: String,
    options: T,
}

pub async fn register_start(
    State(s): State<Arc<AppState>>,
    axum::Extension(cur): axum::Extension<CurrentDevice>,
    headers: HeaderMap,
) -> Result<Json<Start<CreationChallengeResponse>>, ApiError> {
    let wa = webauthn(&s, &headers)?;
    let existing = {
        let db = s.db.lock().await;
        let existing = stored_passkeys(&db)?;
        // Adding a second way in is sensitive; the first passkey only needs the login that got you here.
        if !existing.is_empty() {
            auth::require_reauth(&db, &cur.0)?;
        }
        existing
    };
    let exclude: Vec<CredentialID> = existing.iter().map(|(_, p)| p.cred_id().clone()).collect();
    let (options, state) = wa
        .start_passkey_registration(OWNER, "owner", "Kestrel owner", Some(exclude))
        .map_err(|e| err(StatusCode::BAD_REQUEST, &e.to_string()))?;
    let challenge_id = s.challenges.lock().await.put(Pending::Register(state));
    Ok(Json(Start { challenge_id, options }))
}

#[derive(Deserialize)]
pub struct RegisterFinish {
    challenge_id: String,
    name: Option<String>,
    credential: RegisterPublicKeyCredential,
}

pub async fn register_finish(
    State(s): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(r): Json<RegisterFinish>,
) -> Result<StatusCode, ApiError> {
    let wa = webauthn(&s, &headers)?;
    let Some(Pending::Register(state)) = s.challenges.lock().await.take(&r.challenge_id) else {
        return Err(err(StatusCode::BAD_REQUEST, "challenge expired, try again"));
    };
    let key = wa
        .finish_passkey_registration(&r.credential, &state)
        .map_err(|e| err(StatusCode::BAD_REQUEST, &e.to_string()))?;
    let name: String = r.name.unwrap_or_else(|| "Passkey".into()).chars().take(64).collect();
    s.db.lock().await.0.execute(
        "INSERT INTO passkeys (id, name, credential, created_at) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![uuid::Uuid::new_v4().to_string(), name, serde_json::to_string(&key).map_err(|e| e.to_string())?, auth::now()],
    )?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete(
    State(s): State<Arc<AppState>>,
    axum::Extension(cur): axum::Extension<CurrentDevice>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let db = s.db.lock().await;
    auth::require_reauth(&db, &cur.0)?;
    if s.tunnel_domain.is_some() && stored_passkeys(&db)?.len() <= 1 {
        return Err(err(StatusCode::CONFLICT, "the tunnel is on, so at least one passkey must remain"));
    }
    if db.0.execute("DELETE FROM passkeys WHERE id = ?1", [id])? == 0 {
        return Err(err(StatusCode::NOT_FOUND, "no such passkey"));
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn login_start(
    State(s): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Start<RequestChallengeResponse>>, ApiError> {
    let wa = webauthn(&s, &headers)?;
    let keys: Vec<Passkey> = stored_passkeys(&*s.db.lock().await)?.into_iter().map(|(_, p)| p).collect();
    if keys.is_empty() {
        return Err(err(StatusCode::CONFLICT, "no passkeys are registered"));
    }
    let (options, state) =
        wa.start_passkey_authentication(&keys).map_err(|e| err(StatusCode::BAD_REQUEST, &e.to_string()))?;
    let challenge_id = s.challenges.lock().await.put(Pending::Login(state));
    Ok(Json(Start { challenge_id, options }))
}

#[derive(Deserialize)]
pub struct LoginFinish {
    challenge_id: String,
    credential: PublicKeyCredential,
    device_name: Option<String>,
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum LoginResult {
    Token(TokenResponse),
    Reauthed { reauthed: bool },
}

/// Signs in with a passkey. If the request also carries a valid device token, it renews that device's
/// re-auth window instead of issuing a new token.
pub async fn login_finish(
    State(s): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(r): Json<LoginFinish>,
) -> Result<Json<LoginResult>, ApiError> {
    let wa = webauthn(&s, &headers)?;
    let Some(Pending::Login(state)) = s.challenges.lock().await.take(&r.challenge_id) else {
        return Err(err(StatusCode::BAD_REQUEST, "challenge expired, try again"));
    };
    let result = wa
        .finish_passkey_authentication(&r.credential, &state)
        .map_err(|_| err(StatusCode::UNAUTHORIZED, "passkey was not accepted"))?;

    let db = s.db.lock().await;
    for (id, mut key) in stored_passkeys(&db)? {
        if key.update_credential(&result).is_some() {
            db.0.execute(
                "UPDATE passkeys SET credential = ?1 WHERE id = ?2",
                rusqlite::params![serde_json::to_string(&key).map_err(|e| e.to_string())?, id],
            )?;
        }
    }

    let existing = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .and_then(|t| db.touch_device(&auth::hash_token(t)).ok().flatten());
    if let Some(device) = existing {
        db.set_reauth(&device, auth::now() + auth::REAUTH_SECS)?;
        return Ok(Json(LoginResult::Reauthed { reauthed: true }));
    }
    let name = r.device_name.as_deref().unwrap_or("Unnamed device");
    Ok(Json(LoginResult::Token(auth::issue_device(&db, name)?)))
}
