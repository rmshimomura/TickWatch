use crate::config::Rule;
use crate::notifier::log;
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct RuleState {
    pub last_triggered_at: Option<DateTime<Utc>>,
    /// Set when the rule fires; cleared once the metric is back on the other side of the target.
    pub triggered_active: bool,
}

pub type State = HashMap<String, RuleState>;

/// The rule without its symbol; editing any part of it gives it a fresh state.
pub fn sig(r: &Rule) -> String {
    let target = r.target_price.map(|t| t.normalize().to_string()).unwrap_or_default();
    format!("{:?}|{:?}|{}", r.kind, r.condition, target)
}

pub fn key(r: &Rule) -> String {
    format!("{}|{}", r.symbol, sig(r))
}

/// Reads a JSON file (state.json, history.json); a missing or broken one gives an empty value.
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> T {
    let Ok(text) = std::fs::read_to_string(path) else {
        return T::default();
    };
    serde_json::from_str(&text).unwrap_or_else(|e| {
        // A broken file must not block every future run; worst case is one repeated alert.
        log(&format!("{} unreadable ({e}), starting fresh", path.display()));
        T::default()
    })
}

/// Write to a temp file then rename, so a crash mid-write never leaves a truncated file.
pub fn save<T: Serialize>(path: &Path, state: &T) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(state)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_then_load_round_trips_and_bad_file_is_empty() {
        let path = std::env::temp_dir().join("tickwatch-state-test.json");
        let mut s = State::new();
        s.insert("MU|Price|Above|200".into(), RuleState { triggered_active: true, ..Default::default() });
        save(&path, &s).unwrap();
        assert!(load::<State>(&path)["MU|Price|Above|200"].triggered_active);
        std::fs::write(&path, "{broken").unwrap();
        assert!(load::<State>(&path).is_empty());
        std::fs::remove_file(&path).unwrap();
    }
}
