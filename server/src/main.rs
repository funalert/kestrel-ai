mod api;
mod auth;
mod config;
mod db;
mod lan;
mod ollama;
mod passkeys;
mod service;
mod tray;
mod tunnel;
mod webui;

use clap::{Parser, Subcommand};
use std::{net::SocketAddr, path::PathBuf, sync::Arc};
use tokio::sync::Mutex;

#[derive(Parser)]
#[command(name = "kestrel", version, about = "Kestrel AI: your own AI server")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the server
    Start {
        #[arg(long, default_value = "127.0.0.1:8787")]
        listen: SocketAddr,
        #[arg(long, default_value = "http://127.0.0.1:11434")]
        ollama: String,
        #[arg(long)]
        data_dir: Option<PathBuf>,
        /// Show a menu-bar icon (macOS)
        #[arg(long)]
        tray: bool,
    },
    /// Check Ollama, the admin account and the tunnel
    Doctor {
        #[arg(long, default_value = "http://127.0.0.1:11434")]
        ollama: String,
        #[arg(long)]
        data_dir: Option<PathBuf>,
    },
    /// Put Kestrel on your own domain through a Cloudflare Tunnel
    Tunnel {
        /// Hostname to serve Kestrel on, such as chat.example.com
        domain: String,
        #[arg(long, default_value = "127.0.0.1:8787")]
        listen: SocketAddr,
        #[arg(long)]
        data_dir: Option<PathBuf>,
    },
    /// List, download or delete Ollama models (host only)
    Models {
        #[command(subcommand)]
        action: ModelAction,
        #[arg(long, default_value = "http://127.0.0.1:11434")]
        ollama: String,
    },
    /// Start Kestrel at login
    Service {
        #[command(subcommand)]
        action: ServiceAction,
        #[arg(long)]
        data_dir: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum ModelAction {
    List,
    Pull { name: String },
    Delete { name: String },
}

#[derive(Subcommand)]
enum ServiceAction {
    Install,
    Uninstall,
}

fn default_data_dir() -> PathBuf {
    directories::ProjectDirs::from("ai", "kestrel", "kestrel")
        .map(|d| d.data_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("./kestrel-data"))
}

/// A listener serving the API. Dropping the stop handle or sending on it shuts it down gracefully.
struct Running {
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}

impl Running {
    async fn start(addr: SocketAddr, app: axum::Router) -> std::io::Result<Running> {
        let listener = tokio::net::TcpListener::bind(addr).await?;
        let (stop, rx) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).with_graceful_shutdown(async { let _ = rx.await; }).await;
        });
        Ok(Running { stop, task })
    }

    /// Stops accepting connections right away; open ones (such as a chat stream) finish on their own.
    fn stop(self) -> tokio::task::JoinHandle<()> {
        let _ = self.stop.send(());
        self.task
    }
}

/// With LAN access on, listen on every interface at the same port, which still includes localhost and the tunnel.
fn bind_addr(listen: SocketAddr, lan: bool) -> SocketAddr {
    if lan {
        SocketAddr::new(std::net::Ipv4Addr::UNSPECIFIED.into(), listen.port())
    } else {
        listen
    }
}

/// Binds `addr`, retrying briefly while a listener we just stopped releases the port.
async fn bind_retry(addr: SocketAddr, app: &axum::Router) -> std::io::Result<Running> {
    let mut tries = 0;
    loop {
        match Running::start(addr, app.clone()).await {
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && tries < 40 => {
                tries += 1;
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            other => return other,
        }
    }
}

/// Runs the API until `shutdown` resolves, then stops the tunnel.
async fn serve(
    listen: SocketAddr,
    ollama: String,
    dir: PathBuf,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    let db = db::Db::open(&dir.join("kestrel.sqlite"))?;
    let has_admin = db.has_admin()?;
    let has_passkey = db.has_passkey()?;
    let cfg = config::Config::load(&dir);
    let tunnel_domain = cfg.tunnel.map(|t| t.domain);
    // Held for the life of the server; cloudflared is killed when it exits.
    let mut tunnel = tunnel::spawn(&dir, has_admin, has_passkey)?;
    let (lan_tx, mut lan_rx) = tokio::sync::watch::channel(cfg.lan);
    let state = Arc::new(api::AppState {
        db: Mutex::new(db),
        ollama: ollama::Ollama::new(ollama),
        limiter: Mutex::new(auth::Limiter::default()),
        challenges: Mutex::new(passkeys::Challenges::default()),
        tunnel_domain,
        dir: dir.clone(),
        port: listen.port(),
        lan: lan_tx,
    });
    let app = api::router(state);
    let mut addr = bind_addr(listen, cfg.lan);
    let mut server = Running::start(addr, app.clone()).await?;
    tracing::info!("kestrel listening on http://{addr}, data in {}", dir.display());

    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            _ = &mut shutdown => break,
            Ok(()) = lan_rx.changed() => {
                let next = bind_addr(listen, *lan_rx.borrow_and_update());
                if next == addr {
                    continue;
                }
                let old = server.stop();
                match bind_retry(next, &app).await {
                    Ok(s) => {
                        server = s;
                        addr = next;
                        tracing::info!("kestrel now listening on http://{addr}");
                    }
                    Err(e) => {
                        tracing::error!("could not listen on {next}: {e}; going back to {addr}");
                        server = bind_retry(addr, &app).await?;
                    }
                }
                drop(old);
            }
        }
    }
    let _ = server.stop().await;
    if let Some(c) = tunnel.as_mut() {
        let _ = c.kill();
    }
    Ok(())
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();
    let cmd = Cli::parse().cmd;
    if let Cmd::Start { listen, ollama, data_dir, tray } = cmd {
        let dir = data_dir.unwrap_or_else(default_data_dir);
        if !tray {
            return tokio::runtime::Runtime::new()?.block_on(serve(listen, ollama, dir, async {
                let _ = tokio::signal::ctrl_c().await;
            }));
        }
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let tx = std::sync::Mutex::new(Some(tx));
        let tunnel_url = config::Config::load(&dir).tunnel.map(|t| format!("https://{}", t.domain));
        let dir2 = dir.clone();
        let server = std::thread::spawn(move || {
            let r = tokio::runtime::Runtime::new()
                .map_err(anyhow::Error::from)
                .and_then(|rt| rt.block_on(serve(listen, ollama, dir2, async { let _ = rx.await; })));
            if let Err(e) = r {
                eprintln!("kestrel: {e:#}");
                std::process::exit(1);
            }
        });
        return tray::run(format!("http://localhost:{}", listen.port()), tunnel_url, &dir, server, move || {
            if let Some(t) = tx.lock().unwrap().take() {
                let _ = t.send(());
            }
        });
    }
    tokio::runtime::Runtime::new()?.block_on(run_other(cmd))
}

async fn run_other(cmd: Cmd) -> anyhow::Result<()> {
    match cmd {
        Cmd::Start { .. } => unreachable!("handled in main"),
        Cmd::Doctor { ollama, data_dir } => {
            let dir = data_dir.unwrap_or_else(default_data_dir);
            match ollama::Ollama::new(ollama).installed().await {
                Ok(m) => println!("ok    Ollama reachable, {} model(s) installed", m.len()),
                Err(e) => println!("FAIL  Ollama not reachable: {e}"),
            }
            let d = db::Db::open(&dir.join("kestrel.sqlite"))?;
            let has_admin = d.has_admin()?;
            println!("{}", if has_admin { "ok    admin account exists" } else { "todo  no admin account yet (open the web UI to create one)" });
            println!("{}", if d.has_passkey()? { "ok    passkey registered" } else { "todo  no passkey yet (required before the tunnel starts)" });
            println!("{}", if tunnel::cloudflared_path().is_some() { "ok    cloudflared installed" } else { "todo  cloudflared missing (brew install cloudflared)" });
            match config::Config::load(&dir).tunnel {
                Some(t) => println!("ok    tunnel configured for https://{}", t.domain),
                None => println!("todo  no tunnel configured (kestrel tunnel <domain>)"),
            }
        }
        Cmd::Tunnel { domain, listen, data_dir } => {
            let dir = data_dir.unwrap_or_else(default_data_dir);
            let d = db::Db::open(&dir.join("kestrel.sqlite"))?;
            tunnel::setup(&dir, &domain, listen, d.has_admin()?, d.has_passkey()?)?;
        }
        Cmd::Models { action, ollama } => {
            let o = ollama::Ollama::new(ollama);
            match action {
                ModelAction::List => o.installed().await?.iter().for_each(|m| println!("{m}")),
                ModelAction::Pull { name } => {
                    let mut last = String::new();
                    o.pull(&name, |st| {
                        if st != last {
                            println!("{st}");
                            last = st.to_string();
                        }
                    })
                    .await?;
                }
                ModelAction::Delete { name } => {
                    o.delete(&name).await?;
                    println!("deleted {name}");
                }
            }
        }
        Cmd::Service { action, data_dir } => match action {
            ServiceAction::Install => service::install(&data_dir.unwrap_or_else(default_data_dir))?,
            ServiceAction::Uninstall => service::uninstall()?,
        },
    }
    Ok(())
}
