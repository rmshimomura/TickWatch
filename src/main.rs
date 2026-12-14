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
                kind: config::Kind::Price,
                condition: config::Condition::Above,
                value: Default::default(),
                threshold: Default::default(),
                message: msg.into(),
                time: chrono::Utc::now(),
            };
            let tag = notifier::rule_tag(alert.condition);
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

async fn run(cli: Cli) -> Result<()> {
    let http = reqwest::Client::builder().timeout(Duration::from_secs(10)).build()?;
    if cli.test_notify {
        return test_notify(&http, cli.config).await;
    }
    let cfg = config::load(cli.config)?;
    let mode = match (cli.once, cli.watch) {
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
            monitor::run_once(&client, &http, &cfg, &mut state, &mut hist).await?;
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
            loop {
                tokio::select! {
                    _ = tick.tick() => {
                        let result = match monitor::run_once(&client, &http, &cfg, &mut state, &mut hist).await {
                            Ok(()) => {
                                if let Err(e) = state::save(&hist_path, &hist) {
                                    log(&format!("history.json not saved: {e:#}"));
                                }
                                state::save(&state_path, &state)
                            }
                            Err(e) => Err(e),
                        };
                        if let Err(e) = result {
                            log(&format!("error: {e:#}"));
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
