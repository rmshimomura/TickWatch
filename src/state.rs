use crate::config::Rule;
use crate::notifier::log;
use anyhow::Result;
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct RuleState {
    pub last_triggered_at: Option<DateTime<Utc>>,
    /// The rule's metric: price for price rules, the indicator value otherwise.
    pub last_seen_price: Option<Decimal>,
    /// Set when the rule fires; cleared once the metric is back on the other side of the target.
    pub triggered_active: bool,
}

pub type State = HashMap<String, RuleState>;

/// Editing any part of a rule gives it a fresh state.
pub fn key(r: &Rule) -> String {
    let target = r.target_price.map(|t| t.normalize().to_string()).unwrap_or_default();
    format!("{}|{:?}|{:?}|{}", r.symbol, r.kind, r.condition, target)
}

pub fn load(path: &Path) -> State {
    let Ok(text) = std::fs::read_to_string(path) else {
        return State::new();
    };
    serde_json::from_str(&text).unwrap_or_else(|e| {
        // A broken file must not block every future run; worst case is one repeated alert.
        log(&format!("state.json unreadable ({e}), starting fresh"));
        State::new()
    })
}

/// Write to a temp file then rename, so a crash mid-write never leaves a truncated state.json.
pub fn save(path: &Path, state: &State) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(state)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}
