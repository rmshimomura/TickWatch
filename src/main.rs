// Release builds run without a console so Task Scheduler runs don't flash a window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod history;
mod indicators;
mod monitor;
mod notifier;
mod state;

use anyhow::Result;
use clap::Parser;
use config::Mode;
use notifier::log;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;
use tokio::time::MissedTickBehavior;
use yfinance_rs::YfClient;

/// Stock price / RSI / MACD alerts as Windows toast notifications.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Poll once, evaluate rules and exit (for Task Scheduler).
    #[arg(long, group = "run_mode")]
    once: bool,
    /// Poll every `poll_interval_seconds` until Ctrl+C.
    #[arg(long, group = "run_mode")]
    watch: bool,
    /// Show a test toast and exit.
    #[arg(long, group = "run_mode")]
    test_notify: bool,
    /// Config file (default: config.toml next to the exe).
    #[arg(long)]
    config: Option<PathBuf>,
}

/// Toast always; also every configured push channel when the config loads.
async fn test_notify(http: &reqwest::Client, config: Option<PathBuf>) -> Result<()> {
    let msg = "Test notification: TickWatch alerts are working.";
    notifier::notify("TickWatch", msg)?;
    match config::load(config) {
        Ok(cfg) => {
            let alert = notifier::Alert {
                symbol: "TEST".into(),
                alert: config::AlertKind::Warn,
                kind: config::Kind::Price,
                condition: config::Condition::Above,
                value: Default::default(),
                threshold: Default::default(),
                message: msg.into(),
                time: chrono::Utc::now(),
            };
            let tag = notifier::alert_tag(alert.alert);
            notifier::push(http, &cfg.notify, "TickWatch", msg, tag, &notifier::rule_payload(&alert)).await;
            log(&format!("test sent to toast + {} push channel(s)", cfg.notify.len()));
        }
        Err(e) => log(&format!("test toast sent; push channels skipped, config not loaded: {e:#}")),
    }
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Cli::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log(&format!("error: {e:#}"));
            ExitCode::FAILURE
        }
    }
}

/// Toast plus every push channel, so a failing run (bad config, Yahoo down) is not silent.
async fn report_error(http: &reqwest::Client, channels: &[config::Channel], e: &anyhow::Error) {
    let msg = format!("{e:#}");
    if let Err(err) = notifier::notify("TickWatch error", &monitor::toast_body(&msg)) {
        log(&format!("toast failed: {err:#}"));
    }
    let payload = serde_json::json!({ "type": "error", "message": msg, "time": chrono::Utc::now() });
    notifier::push(http, channels, "TickWatch error", &msg, "warning", &payload).await;
}

async fn run(cli: Cli) -> Result<()> {
    let http = reqwest::Client::builder().timeout(Duration::from_secs(10)).build()?;
    if cli.test_notify {
        return test_notify(&http, cli.config).await;
    }
    // Held until exit; the OS drops it on a crash too. Two copies would overwrite each other's state.json.
    let lock = std::fs::OpenOptions::new().create(true).write(true).open(config::exe_dir().join("tickwatch.lock"))?;
    if lock.try_lock().is_err() {
        log("another TickWatch is already running, exiting");
        return Ok(());
    }
    let cfg = match config::load(cli.config) {
        Ok(cfg) => cfg,
        Err(e) => {
            report_error(&http, &[], &e).await;
            return Err(e);
        }
    };
    let result = poll(&http, &cfg, cli.once, cli.watch).await;
    if let Err(e) = &result {
        report_error(&http, &cfg.notify, e).await;
    }
    result
}

async fn poll(http: &reqwest::Client, cfg: &config::Config, once: bool, watch: bool) -> Result<()> {
    let mode = match (once, watch) {
        (true, _) => Mode::Once,
        (_, true) => Mode::Watch,
        _ => cfg.mode,
    };
    let client = YfClient::builder().timeout(Duration::from_secs(20)).build()?;
    let state_path = config::exe_dir().join("state.json");
    let mut state = state::load(&state_path);
    let hist_path = config::exe_dir().join("history.json");
    let mut hist: history::Cache = state::load(&hist_path);

    match mode {
        Mode::Once => {
            log("run --once");
            monitor::run_once(&client, http, cfg, &mut state, &mut hist).await?;
            // State first: a failed cache write must not make fired alerts repeat.
            let saved = state::save(&state_path, &state);
            if let Err(e) = state::save(&hist_path, &hist) {
                log(&format!("history.json not saved: {e:#}"));
            }
            saved
        }
        Mode::Watch => {
            log(&format!("watch started, every {}s", cfg.poll_interval_seconds));
            let mut tick = tokio::time::interval(Duration::from_secs(cfg.poll_interval_seconds.max(1)));
            // After the PC wakes from sleep, poll once instead of bursting the missed ticks.
            tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
            let mut last_err = String::new();
            loop {
                tokio::select! {
                    _ = tick.tick() => {
                        let result = match monitor::run_once(&client, http, cfg, &mut state, &mut hist).await {
                            Ok(()) => {
                                if let Err(e) = state::save(&hist_path, &hist) {
                                    log(&format!("history.json not saved: {e:#}"));
                                }
                                state::save(&state_path, &state)
                            }
                            Err(e) => Err(e),
                        };
                        match result {
                            Ok(()) => last_err.clear(),
                            Err(e) => {
                                let msg = format!("{e:#}");
                                log(&format!("error: {msg}"));
                                // Notify once per distinct error, not every poll of an outage.
                                if last_err != msg {
                                    report_error(http, &cfg.notify, &e).await;
                                    last_err = msg;
                                }
                            }
                        }
                    }
                    _ = tokio::signal::ctrl_c() => {
                        log("watch stopped");
                        return Ok(());
                    }
                }
            }
        }
    }
}
