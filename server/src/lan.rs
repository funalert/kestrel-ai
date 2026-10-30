use crate::{
    api::{ApiError, AppState},
    auth::{self, CurrentDevice},
    config::Config,
};
use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};
use std::{
    net::{IpAddr, UdpSocket},
    sync::Arc,
};

#[derive(Serialize)]
pub struct LanInfo {
    enabled: bool,
    /// Addresses a phone on the same network can use. Shown whether or not access is on.
    urls: Vec<String>,
}

/// The address this machine uses on the local network. Connecting a UDP socket sends nothing; it only picks a route.
fn lan_ip() -> Option<IpAddr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("192.0.2.1:9").ok()?;
    sock.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_loopback())
}

/// The Bonjour name other Apple devices can resolve, such as `Ethans-Mac-mini.local`.
fn local_name() -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let out = std::process::Command::new("scutil").args(["--get", "LocalHostName"]).output().ok()?;
    let name = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !name.is_empty()).then(|| format!("{name}.local"))
}

fn info(enabled: bool, port: u16) -> LanInfo {
    let hosts = local_name().into_iter().chain(lan_ip().map(|ip| ip.to_string()));
    LanInfo { enabled, urls: hosts.map(|h| format!("http://{h}:{port}")).collect() }
}

pub async fn get(State(s): State<Arc<AppState>>) -> Json<LanInfo> {
    Json(info(*s.lan.borrow(), s.port))
}

#[derive(Deserialize)]
pub struct LanUpdate {
    enabled: bool,
}

/// Turning access on exposes the login page to the network, so it needs a recent re-auth. Turning it off does not.
pub async fn put(
    State(s): State<Arc<AppState>>,
    axum::Extension(cur): axum::Extension<CurrentDevice>,
    Json(u): Json<LanUpdate>,
) -> Result<Json<LanInfo>, ApiError> {
    if u.enabled {
        auth::require_reauth(&*s.db.lock().await, &cur.0)?;
    }
    let mut cfg = Config::load(&s.dir);
    cfg.lan = u.enabled;
    cfg.save(&s.dir)?;
    s.lan.send_replace(u.enabled);
    Ok(Json(info(u.enabled, s.port)))
}
