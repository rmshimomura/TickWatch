use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Closes of completed days only, oldest first, as of the day they were fetched.
#[derive(Serialize, Deserialize, Debug)]
pub struct Entry {
    pub date: NaiveDate,
    pub closes: Vec<f64>,
}

pub type Cache = HashMap<String, Entry>;

pub fn is_fresh(cache: &Cache, sym: &str, today: NaiveDate) -> bool {
    cache.get(sym).is_some_and(|e| e.date == today)
}

/// Stores the candles sorted, without today's (still forming) one.
pub fn store(cache: &mut Cache, sym: &str, today: NaiveDate, mut candles: Vec<(NaiveDate, f64)>) {
    candles.retain(|(d, _)| *d < today);
    candles.sort_by_key(|(d, _)| *d);
    cache.insert(sym.to_string(), Entry { date: today, closes: candles.into_iter().map(|(_, c)| c).collect() });
}

/// Closes for indicators: `fetched` (candles just downloaded, `None` when the cache is fresh)
/// goes into the cache first, then the live price is appended as today's close.
pub fn closes(cache: &mut Cache, sym: &str, today: NaiveDate, live: Option<f64>, fetched: Option<Vec<(NaiveDate, f64)>>) -> Vec<f64> {
    if let Some(c) = fetched {
        store(cache, sym, today, c);
    }
    with_live(&cache[sym].closes, live)
}

/// Cached closes plus the live price as today's close.
// shortcut: a quote without a date counts as today's (holidays are caught by the date in monitor::run_once), upgrade if Yahoo stops sending it
pub fn with_live(closes: &[f64], live: Option<f64>) -> Vec<f64> {
    closes.iter().copied().chain(live).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, d).unwrap()
    }

    #[test]
    fn fresh_stale_and_today_dropped() {
        let mut c = Cache::new();
        assert!(!is_fresh(&c, "MU", day(14)), "missing");
        store(&mut c, "MU", day(14), vec![(day(14), 9.0), (day(11), 2.0), (day(10), 1.0)]);
        assert_eq!(c["MU"].closes, [1.0, 2.0], "sorted, today's candle dropped");
        assert!(is_fresh(&c, "MU", day(14)), "same day reuses the cache");
        assert!(!is_fresh(&c, "MU", day(15)), "next day refetches");
    }

    #[test]
    fn closes_fetches_only_when_stale() {
        let mut c = Cache::new();
        let fetched = vec![(day(10), 1.0), (day(11), 2.0), (day(14), 9.0)];
        assert_eq!(closes(&mut c, "MU", day(14), Some(3.0), Some(fetched)), [1.0, 2.0, 3.0]);
        assert!(is_fresh(&c, "MU", day(14)));
        assert_eq!(closes(&mut c, "MU", day(14), Some(4.0), None), [1.0, 2.0, 4.0], "cache reused, new live price");
    }

    #[test]
    fn live_price_is_appended() {
        assert_eq!(with_live(&[1.0, 2.0], Some(3.0)), [1.0, 2.0, 3.0]);
        assert_eq!(with_live(&[1.0], None), [1.0]);
    }
}
