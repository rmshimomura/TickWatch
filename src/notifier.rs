use crate::config::exe_dir;
use anyhow::Result;
use chrono::Local;
use std::fs::{self, OpenOptions};
use std::io::Write;
use tauri_winrt_notification::Toast;

const MAX_LOG_BYTES: u64 = 1_000_000;

/// Shows a toast under PowerShell's AppUserModelID, so no shortcut registration is needed.
pub fn notify(title: &str, body: &str) -> Result<()> {
    let when = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    Toast::new(Toast::POWERSHELL_APP_ID).title(title).text1(body).text2(&when).show()?;
    Ok(())
}

/// Appends to alerts.log next to the exe; rotates to alerts.log.1 past 1 MB.
pub fn log(msg: &str) {
    let line = format!("{} {msg}\n", Local::now().format("%Y-%m-%d %H:%M:%S"));
    if cfg!(debug_assertions) {
        eprint!("{line}");
    }
    let path = exe_dir().join("alerts.log");
    if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_LOG_BYTES) {
        let _ = fs::rename(&path, path.with_extension("log.1"));
    }
    let _ = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| f.write_all(line.as_bytes()));
}
