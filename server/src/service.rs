use anyhow::Context;
use std::{path::{Path, PathBuf}, process::Command};

const LABEL: &str = "ai.kestrel.server";

fn plist_path() -> anyhow::Result<PathBuf> {
    let home = directories::BaseDirs::new().context("no home directory")?.home_dir().to_path_buf();
    Ok(home.join("Library/LaunchAgents").join(format!("{LABEL}.plist")))
}

fn domain() -> String {
    let uid = String::from_utf8(Command::new("id").arg("-u").output().map(|o| o.stdout).unwrap_or_default()).unwrap_or_default();
    format!("gui/{}", uid.trim())
}

/// Registers a LaunchAgent so Kestrel starts at login and restarts if it exits.
pub fn install(data_dir: &Path) -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    std::fs::create_dir_all(data_dir)?;
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key><array>
    <string>{exe}</string><string>start</string><string>--tray</string><string>--data-dir</string><string>{data}</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>StandardOutPath</key><string>{data}/kestrel.log</string>
  <key>StandardErrorPath</key><string>{data}/kestrel.log</string>
</dict></plist>
"#,
        exe = exe.display(),
        data = data_dir.display()
    );
    let path = plist_path()?;
    std::fs::create_dir_all(path.parent().unwrap())?;
    std::fs::write(&path, plist)?;
    let _ = Command::new("launchctl").args(["bootout", &format!("{}/{LABEL}", domain())]).status();
    let ok = Command::new("launchctl").args(["bootstrap", &domain()]).arg(&path).status()?.success();
    anyhow::ensure!(ok, "launchctl could not load the agent");
    println!("Kestrel will now start at login. Logs: {}/kestrel.log", data_dir.display());
    Ok(())
}

pub fn uninstall() -> anyhow::Result<()> {
    let _ = Command::new("launchctl").args(["bootout", &format!("{}/{LABEL}", domain())]).status();
    let path = plist_path()?;
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    println!("Kestrel will no longer start at login.");
    Ok(())
}
