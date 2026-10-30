use crate::config::{Config, TunnelConfig};
use anyhow::{bail, Context};
use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

const TUNNEL_NAME: &str = "kestrel";

pub fn cloudflared_path() -> Option<PathBuf> {
    ["cloudflared", "/opt/homebrew/bin/cloudflared", "/usr/local/bin/cloudflared"]
        .iter()
        .find(|c| Command::new(c).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false))
        .map(PathBuf::from)
}

fn cf_home() -> PathBuf {
    directories::BaseDirs::new().map(|d| d.home_dir().join(".cloudflared")).unwrap_or_default()
}

fn config_file(dir: &Path) -> PathBuf {
    dir.join("cloudflared.yml")
}

/// A tunnel exposes the server to the internet, so it never starts without an admin login.
pub fn require_admin(has_admin: bool, has_passkey: bool) -> anyhow::Result<()> {
    if !has_admin {
        bail!("refusing to expose Kestrel: create the admin account first (open http://localhost:8787 and finish setup)");
    }
    if !has_passkey {
        bail!("refusing to expose Kestrel: add a passkey first (open http://localhost:8787, then Settings, then Add passkey)");
    }
    Ok(())
}

pub fn setup(dir: &Path, domain: &str, listen: SocketAddr, has_admin: bool, has_passkey: bool) -> anyhow::Result<()> {
    require_admin(has_admin, has_passkey)?;
    let cf = cloudflared_path().context("cloudflared is not installed. Run: brew install cloudflared")?;

    if !cf_home().join("cert.pem").exists() {
        println!("Opening Cloudflare login in your browser. Pick the domain you want to use.");
        let ok = Command::new(&cf).args(["tunnel", "login"]).status()?.success();
        if !ok {
            bail!("cloudflared login failed");
        }
    }

    let out = Command::new(&cf).args(["tunnel", "create", TUNNEL_NAME]).output()?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let id = if out.status.success() {
        text.split(" with id ").nth(1).and_then(|r| r.split_whitespace().next()).map(str::to_string)
    } else if text.contains("already exists") {
        existing_tunnel_id(&cf)?
    } else {
        bail!("could not create tunnel: {}", text.trim());
    }
    .context("could not read the tunnel id")?;

    let routed = Command::new(&cf).args(["tunnel", "route", "dns", "--overwrite-dns", TUNNEL_NAME, domain]).status()?;
    if !routed.success() {
        bail!("could not create the DNS record for {domain}");
    }

    let creds = cf_home().join(format!("{id}.json"));
    std::fs::create_dir_all(dir)?;
    std::fs::write(
        config_file(dir),
        format!(
            "tunnel: {id}\ncredentials-file: {}\ningress:\n  - hostname: {domain}\n    service: http://{listen}\n  - service: http_status:404\n",
            creds.display()
        ),
    )?;

    let mut cfg = Config::load(dir);
    cfg.tunnel = Some(TunnelConfig { name: TUNNEL_NAME.into(), id, domain: domain.into() });
    cfg.save(dir)?;
    println!("Tunnel ready. Start Kestrel and it will be reachable at https://{domain}");
    Ok(())
}

fn existing_tunnel_id(cf: &Path) -> anyhow::Result<Option<String>> {
    let out = Command::new(cf).args(["tunnel", "list", "--name", TUNNEL_NAME, "--output", "json"]).output()?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    Ok(v.get(0).and_then(|t| t.get("id")).and_then(|i| i.as_str()).map(str::to_string))
}

/// Starts cloudflared as a child that dies with the server.
pub fn spawn(dir: &Path, has_admin: bool, has_passkey: bool) -> anyhow::Result<Option<Child>> {
    let cfg = Config::load(dir);
    let Some(t) = cfg.tunnel else { return Ok(None) };
    require_admin(has_admin, has_passkey)?;
    let cf = cloudflared_path().context("cloudflared is not installed")?;
    let child = Command::new(cf)
        .arg("tunnel")
        .arg("--config")
        .arg(config_file(dir))
        .arg("run")
        .arg(&t.name)
        .stdin(Stdio::null())
        .spawn()?;
    tracing::info!("tunnel running at https://{}", t.domain);
    Ok(Some(child))
}
