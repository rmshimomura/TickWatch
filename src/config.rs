use anyhow::{Context, Result, bail};
use chrono::NaiveTime;
use chrono_tz::Tz;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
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
    #[serde(default)]
    pub rules: Vec<Rule>,
    /// Named symbol sets sharing one set of rules; each list sends one digest per run.
    #[serde(default)]
    pub lists: Vec<List>,
    /// Extra channels on top of the Windows toast.
    #[serde(default)]
    pub notify: Vec<Channel>,
}

#[derive(Deserialize, Debug)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Channel {
    /// Plain-text push to an ntfy topic (ntfy.sh or self-hosted).
    Ntfy { url: String, token: Option<String> },
    /// JSON POST of the alert to any URL.
    Webhook { url: String },
}

#[derive(Deserialize, Debug)]
pub struct MarketHours {
    pub enabled: bool,
    pub timezone: Tz,
    pub open: NaiveTime,
    pub close: NaiveTime,
    pub weekdays_only: bool,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct List {
    pub name: String,
    pub symbols: Vec<String>,
    #[serde(rename = "match", default)]
    pub match_mode: Match,
    #[serde(default)]
    pub alert: AlertKind,
    /// Same fields as a top-level rule; `symbol` is ignored and filled in per list symbol.
    pub rules: Vec<Rule>,
    #[serde(default = "enabled_default")]
    pub enabled: bool,
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Match {
    /// Every rule alerts on its own, for every symbol.
    #[default]
    Each,
    /// Alert only when a symbol meets every rule at the same moment.
    All,
}

/// What an alert means; picks the title, emoji and webhook `alert` field.
#[derive(Deserialize, Serialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum AlertKind {
    Buy,
    Sell,
    #[default]
    Warn,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    #[serde(default)]
    pub symbol: String,
    /// Ignored inside `[[lists.rules]]`: the list's `alert` applies.
    #[serde(default)]
    pub alert: AlertKind,
    #[serde(default)]
    pub kind: Kind,
    pub condition: Condition,
    /// Required for `price` and `rsi`; MACD rules always compare against 0.
    #[serde(alias = "target")]
    pub target_price: Option<Decimal>,
    #[serde(default = "enabled_default")]
    pub enabled: bool,
}

fn enabled_default() -> bool {
    true
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Price,
    Rsi,
    MacdSignal,
    MacdZero,
    /// % change of the MACD histogram since yesterday's close; `target` defaults to 0.
    MacdHistChange,
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq)]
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
    let text = std::fs::read_to_string(&path).with_context(|| {
        format!("reading {} (first run? copy config-example.toml to config.toml and edit it)", path.display())
    })?;
    parse(&text).with_context(|| format!("parsing {}", path.display()))
}

fn check_target(r: &Rule, who: &str) -> Result<()> {
    if matches!(r.kind, Kind::Price | Kind::Rsi) && r.target_price.is_none() {
        bail!("{who} ({:?}) needs target_price", r.kind);
    }
    Ok(())
}

fn parse(text: &str) -> Result<Config> {
    let mut cfg: Config = toml::from_str(text)?;
    for r in &mut cfg.rules {
        if r.symbol.is_empty() {
            bail!("a [[rules]] entry needs a symbol");
        }
        r.symbol.make_ascii_uppercase(); // quotes come back uppercase
        check_target(r, &format!("rule {}", r.symbol))?;
    }
    let mut names = HashSet::new();
    for l in &mut cfg.lists {
        if l.name.trim().is_empty() || !names.insert(l.name.clone()) {
            bail!("list names must be non-empty and unique (got {:?})", l.name);
        }
        if l.symbols.is_empty() || !l.rules.iter().any(|r| r.enabled) {
            bail!("list {} needs symbols and at least one enabled rule (or set enabled = false on the list)", l.name);
        }
        let mut seen = HashSet::new();
        l.symbols.iter_mut().for_each(|s| s.make_ascii_uppercase());
        l.symbols.retain(|s| seen.insert(s.clone()));
        for r in &l.rules {
            check_target(r, &format!("list {} rule", l.name))?;
        }
    }
    if cfg.rules.is_empty() && cfg.lists.is_empty() {
        bail!("config has no [[rules]] or [[lists]]");
    }
    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_config_parses() {
        let cfg = parse(include_str!("../config-example.toml")).unwrap();
        assert!(!cfg.rules.is_empty());
        assert_eq!(cfg.market_hours.open, NaiveTime::from_hms_opt(9, 30, 0).unwrap());
    }

    #[test]
    fn alert_kind_defaults_to_warn_and_parses() {
        let base = include_str!("../config-example.toml");
        let cfg = parse(&format!("{base}{LIST}{LIST_RULE}")).unwrap();
        assert_eq!(cfg.lists.last().unwrap().alert, AlertKind::Warn);
        let cfg = parse(&format!("{base}{}{LIST_RULE}", LIST.replace("match", "alert = \"sell\"
match"))).unwrap();
        assert_eq!(cfg.lists.last().unwrap().alert, AlertKind::Sell);
        let hist = format!("{base}{LIST}
[[lists.rules]]
kind = \"macd_hist_change\"
condition = \"below\"
");
        assert!(parse(&hist).is_ok(), "macd_hist_change needs no target");
        assert!(parse(&format!("{hist}targt = -10
")).is_err(), "typo'd key is rejected");
    }

    #[test]
    fn price_rule_without_target_is_rejected() {
        let base = include_str!("../config-example.toml");
        let bad = format!("{base}\n[[rules]]\nsymbol = \"X\"\ncondition = \"above\"\n");
        assert!(parse(&bad).is_err());
    }

    #[test]
    fn notify_channels_parse() {
        let base = include_str!("../config-example.toml");
        let text = format!(
            "{base}\n[[notify]]\ntype = \"ntfy\"\nurl = \"https://ntfy.sh/t\"\n\n[[notify]]\ntype = \"webhook\"\nurl = \"http://x\"\n"
        );
        let cfg = parse(&text).unwrap();
        assert!(matches!(&cfg.notify[0], Channel::Ntfy { url, token: None } if url == "https://ntfy.sh/t"));
        assert!(matches!(&cfg.notify[1], Channel::Webhook { .. }));
    }

    const LIST: &str = "\n[[lists]]\nname = \"Extra\"\nsymbols = [\"mu\", \"AMD\", \"MU\"]\nmatch = \"all\"\n";
    const LIST_RULE: &str = "\n[[lists.rules]]\nkind = \"rsi\"\ncondition = \"below\"\ntarget = 30\n";

    #[test]
    fn list_parses_with_target_alias() {
        let base = include_str!("../config-example.toml");
        let cfg = parse(&format!("{base}{LIST}{LIST_RULE}")).unwrap();
        let l = cfg.lists.last().unwrap();
        assert_eq!((l.match_mode, l.enabled), (Match::All, true));
        assert_eq!(l.symbols, ["MU", "AMD"], "uppercased and deduplicated");
        assert_eq!(l.rules[0].target_price, Some(Decimal::from(30)));
    }

    #[test]
    fn bad_lists_are_rejected() {
        let base = include_str!("../config-example.toml");
        let no_rules = format!("{base}{LIST}");
        let no_symbols = format!("{base}\n[[lists]]\nname = \"X\"\nsymbols = []{LIST_RULE}");
        let dup = format!("{base}{LIST}{LIST_RULE}{LIST}{LIST_RULE}");
        let no_target = format!("{base}{LIST}\n[[lists.rules]]\nkind = \"rsi\"\ncondition = \"below\"\n");
        let all_off = format!("{base}{LIST}{LIST_RULE}enabled = false\n");
        for bad in [no_rules, no_symbols, dup, no_target, all_off] {
            assert!(parse(&bad).is_err());
        }
    }
}
