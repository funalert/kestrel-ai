use crate::{auth, passkeys};
use crate::db::{Conversation, Db, Message, ModelConfig};
use crate::ollama::{ChatMsg, Ollama};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, post, put},
    Json, Router,
};
use futures_util::{Stream, StreamExt};
use serde::{Deserialize, Serialize};
use std::{convert::Infallible, sync::Arc};
use tokio::sync::Mutex;

pub struct AppState {
    pub db: Mutex<Db>,
    pub ollama: Ollama,
    pub limiter: Mutex<crate::auth::Limiter>,
    pub challenges: Mutex<crate::passkeys::Challenges>,
    pub tunnel_domain: Option<String>,
    pub dir: std::path::PathBuf,
    pub port: u16,
    /// Whether to listen on the local network. Changing it makes the server rebind.
    pub lan: tokio::sync::watch::Sender<bool>,
}

type Shared = Arc<AppState>;

pub struct ApiError(pub StatusCode, pub String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

impl<E: std::fmt::Display> From<E> for ApiError {
    fn from(e: E) -> Self {
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    }
}

type ApiResult<T> = Result<T, ApiError>;

pub fn router(state: Shared) -> Router {
    let protected = Router::new()
        .route("/api/reauth", post(auth::reauth))
        .route("/api/passkeys", get(passkeys::list))
        .route("/api/passkeys/register/start", post(passkeys::register_start))
        .route("/api/passkeys/register/finish", post(passkeys::register_finish))
        .route("/api/passkeys/{id}", axum::routing::delete(passkeys::delete))
        .route("/api/lan", get(crate::lan::get).put(crate::lan::put))
        .route("/api/devices", get(auth::list_devices))
        .route("/api/devices/{id}", axum::routing::delete(auth::revoke_device))
        .route("/api/models", get(visible_models))
        .route("/api/admin/models", get(admin_models))
        .route("/api/admin/models/{name}", put(update_model))
        .route("/api/conversations", get(list_conversations).post(new_conversation))
        .route("/api/conversations/{id}", axum::routing::delete(delete_conversation))
        .route("/api/conversations/{id}/messages", get(messages))
        .route("/api/conversations/{id}/chat", post(chat))
        .route_layer(axum::middleware::from_fn_with_state(state.clone(), auth::require_auth));

    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/api/status", get(auth::status))
        .route("/api/setup", post(auth::setup))
        .route("/api/login", post(auth::login))
        .route("/api/passkey/login/start", post(passkeys::login_start))
        .route("/api/passkey/login/finish", post(passkeys::login_finish))
        .merge(protected)
        .fallback(crate::webui::serve)
        .with_state(state)
}

#[derive(Serialize)]
struct ModelEntry {
    name: String,
    display_name: String,
    is_default: bool,
}

async fn visible_models(State(s): State<Shared>) -> ApiResult<Json<Vec<ModelEntry>>> {
    let installed = s.ollama.installed().await?;
    let cfg = s.db.lock().await.model_configs()?;
    let out = cfg
        .into_iter()
        .filter(|c| c.visible && installed.contains(&c.name))
        .map(|c| ModelEntry {
            display_name: c.display_name.unwrap_or_else(|| c.name.clone()),
            name: c.name,
            is_default: c.is_default,
        })
        .collect();
    Ok(Json(out))
}

#[derive(Serialize)]
struct AdminModel {
    #[serde(flatten)]
    config: ModelConfig,
    installed: bool,
}

async fn admin_models(State(s): State<Shared>) -> ApiResult<Json<Vec<AdminModel>>> {
    let installed = s.ollama.installed().await?;
    let cfg = s.db.lock().await.model_configs()?;
    let mut out: Vec<AdminModel> = installed
        .iter()
        .map(|n| AdminModel {
            config: cfg.iter().find(|c| &c.name == n).cloned().unwrap_or(ModelConfig {
                name: n.clone(),
                visible: false,
                display_name: None,
                is_default: false,
            }),
            installed: true,
        })
        .collect();
    out.sort_by(|a, b| a.config.name.cmp(&b.config.name));
    Ok(Json(out))
}

#[derive(Deserialize)]
struct ModelUpdate {
    visible: Option<bool>,
    // absent = leave alone, null = clear, string = set
    #[serde(default, deserialize_with = "double_option")]
    display_name: Option<Option<String>>,
    is_default: Option<bool>,
}

fn double_option<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d).map(Some)
}

async fn update_model(
    State(s): State<Shared>,
    Path(name): Path<String>,
    Json(u): Json<ModelUpdate>,
) -> ApiResult<StatusCode> {
    if !s.ollama.installed().await?.contains(&name) {
        return Err(ApiError(StatusCode::NOT_FOUND, "model is not installed".into()));
    }
    s.db.lock().await.upsert_model(&name, u.visible, u.display_name, u.is_default)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_conversations(State(s): State<Shared>) -> ApiResult<Json<Vec<Conversation>>> {
    Ok(Json(s.db.lock().await.list_conversations()?))
}

async fn new_conversation(State(s): State<Shared>) -> ApiResult<Json<Conversation>> {
    Ok(Json(s.db.lock().await.create_conversation("New chat")?))
}

async fn messages(State(s): State<Shared>, Path(id): Path<String>) -> ApiResult<Json<Vec<Message>>> {
    let db = s.db.lock().await;
    if !db.conversation_exists(&id)? {
        return Err(ApiError(StatusCode::NOT_FOUND, "no such conversation".into()));
    }
    Ok(Json(db.messages(&id)?))
}

#[derive(Deserialize)]
struct ChatRequest {
    content: String,
    model: String,
}

async fn chat(
    State(s): State<Shared>,
    Path(id): Path<String>,
    Json(req): Json<ChatRequest>,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    let history: Vec<ChatMsg> = {
        let db = s.db.lock().await;
        if !db.conversation_exists(&id)? {
            return Err(ApiError(StatusCode::NOT_FOUND, "no such conversation".into()));
        }
        let allowed = db
            .model_configs()?
            .iter()
            .any(|c| c.visible && c.name == req.model);
        if !allowed {
            return Err(ApiError(StatusCode::FORBIDDEN, "model is not enabled".into()));
        }
        let first = db.messages(&id)?.is_empty();
        db.add_message(&id, "user", &req.content, None)?;
        if first {
            let title: String = req.content.chars().take(48).collect();
            db.set_title(&id, title.trim())?;
        }
        db.messages(&id)?
            .into_iter()
            .map(|m| ChatMsg { role: m.role, content: m.content })
            .collect()
    };

    let upstream = s.ollama.chat_stream(&req.model, &history).await?;
    let model = req.model.clone();
    let stream = async_stream::stream! {
        let mut full = String::new();
        futures_util::pin_mut!(upstream);
        while let Some(piece) = upstream.next().await {
            match piece {
                Ok(t) => {
                    full.push_str(&t);
                    yield Ok(Event::default().event("token").data(t));
                }
                Err(e) => {
                    yield Ok(Event::default().event("error").data(e.to_string()));
                    break;
                }
            }
        }
        if !full.is_empty() {
            let _ = s.db.lock().await.add_message(&id, "assistant", &full, Some(&model));
        }
        yield Ok(Event::default().event("done").data(""));
    };
    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

async fn delete_conversation(State(s): State<Shared>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    if !s.db.lock().await.delete_conversation(&id)? {
        return Err(ApiError(StatusCode::NOT_FOUND, "no such conversation".into()));
    }
    Ok(StatusCode::NO_CONTENT)
}
