use anyhow::{Context, Result, bail};
use chrono::NaiveTime;
use chrono_tz::Tz;
use rust_decimal::Decimal;
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Once,
    Watch,
}

#[derive(Deserialize, Debug)]
pub struct Config {
    pub mode: Mode,
    pub poll_interval_seconds: u64,
    pub cooldown_minutes: i64,
    pub market_hours: MarketHours,
    pub rules: Vec<Rule>,
}

#[derive(Deserialize, Debug)]
pub struct MarketHours {
    pub enabled: bool,
    pub timezone: Tz,
    pub open: NaiveTime,
    pub close: NaiveTime,
    pub weekdays_only: bool,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Rule {
    pub symbol: String,
    #[serde(default)]
    pub kind: Kind,
    pub condition: Condition,
    /// Required for `price` and `rsi`; MACD rules always compare against 0.
    pub target_price: Option<Decimal>,
    #[serde(default = "enabled_default")]
    pub enabled: bool,
}

fn enabled_default() -> bool {
    true
}

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Price,
    Rsi,
    MacdSignal,
    MacdZero,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Condition {
    Above,
    Below,
}

/// Directory holding the executable; config, state and log live here.
pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn load(path: Option<PathBuf>) -> Result<Config> {
    let path = path.unwrap_or_else(|| exe_dir().join("config.toml"));
    let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    parse(&text).with_context(|| format!("parsing {}", path.display()))
}

fn parse(text: &str) -> Result<Config> {
    let mut cfg: Config = toml::from_str(text)?;
    for r in &mut cfg.rules {
        r.symbol.make_ascii_uppercase(); // quotes come back uppercase

        if matches!(r.kind, Kind::Price | Kind::Rsi) && r.target_price.is_none() {
            bail!("rule {} ({:?}) needs target_price", r.symbol, r.kind);
        }
    }
    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_config_parses() {
        let cfg = parse(include_str!("../config.toml")).unwrap();
        assert!(!cfg.rules.is_empty());
        assert_eq!(cfg.market_hours.open, NaiveTime::from_hms_opt(9, 30, 0).unwrap());
    }

    #[test]
    fn price_rule_without_target_is_rejected() {
        let base = include_str!("../config.toml");
        let bad = format!("{base}\n[[rules]]\nsymbol = \"X\"\ncondition = \"above\"\n");
        assert!(parse(&bad).is_err());
    }
}
