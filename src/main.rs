// Release builds run without a console so Task Scheduler runs don't flash a window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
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
    if cli.test_notify {
        return notifier::notify("TickWatch", "Test notification: toasts are working.");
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

    match mode {
        Mode::Once => {
            log("run --once");
            monitor::run_once(&client, &cfg, &mut state).await?;
            state::save(&state_path, &state)
        }
        Mode::Watch => {
            log(&format!("watch started, every {}s", cfg.poll_interval_seconds));
            let mut tick = tokio::time::interval(Duration::from_secs(cfg.poll_interval_seconds.max(1)));
            // After the PC wakes from sleep, poll once instead of bursting the missed ticks.
            tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = tick.tick() => {
                        let result = match monitor::run_once(&client, &cfg, &mut state).await {
                            Ok(()) => state::save(&state_path, &state),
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
