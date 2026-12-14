use crate::config::{Condition, Config, Kind, MarketHours, Rule};
use crate::indicators::{macd, rsi};
use crate::notifier::{Alert, log, notify, push};
use crate::state::{self, RuleState, State};
use anyhow::Result;
use chrono::{DateTime, Datelike, Duration, Utc};
use rust_decimal::Decimal;
use rust_decimal::prelude::{FromPrimitive, ToPrimitive};
use std::collections::HashMap;
use yfinance_rs::{HistoryBuilder, Interval, Range, YfClient};

struct Indicators {
    rsi: Option<f64>,
    macd: Option<(f64, f64)>,
}

type Prices = HashMap<String, (Decimal, String)>;
type IndicatorMap<'a> = HashMap<&'a str, Option<Indicators>>;

/// One poll: fetch quotes (+ daily history for indicator rules), evaluate rules, toast what fired.
pub async fn run_once(client: &YfClient, http: &reqwest::Client, cfg: &Config, state: &mut State) -> Result<()> {
    let now = Utc::now();
    if !market_open(&cfg.market_hours, now) {
        log("outside market hours, skipping");
        return Ok(());
    }
    let rules: Vec<&Rule> = cfg.rules.iter().filter(|r| r.enabled).collect();
    let mut symbols: Vec<String> = rules.iter().map(|r| r.symbol.clone()).collect();
    symbols.sort();
    symbols.dedup();

    let quotes = yfinance_rs::quotes(client, symbols.clone()).await?;
    let prices: Prices = quotes
        .iter()
        .filter_map(|q| {
            let price = *q.price.as_ref()?.as_decimal();
            Some((q.instrument.symbol.as_str().to_uppercase(), (price, q.currency.code().to_string())))
        })
        .collect();

    let mut ind: IndicatorMap = HashMap::new();
    for r in rules.iter().filter(|r| r.kind != Kind::Price) {
        if ind.contains_key(r.symbol.as_str()) {
            continue;
        }
        let entry = match daily_closes(client, &r.symbol).await {
            Ok(c) => Some(Indicators { rsi: rsi(&c, 14), macd: macd(&c) }),
            Err(e) => {
                log(&format!("{}: history fetch failed: {e:#}", r.symbol));
                None
            }
        };
        ind.insert(&r.symbol, entry);
    }

    for sym in &symbols {
        let mut line = match prices.get(sym) {
            Some((p, cur)) => format!("{sym} price={p} {cur}"),
            None => format!("{sym} price=n/a"),
        };
        if let Some(Some(i)) = ind.get(sym.as_str()) {
            let rsi = i.rsi.map_or("n/a".to_string(), |v| format!("{v:.1}"));
            let (m, s) = i.macd.map_or(("n/a".to_string(), "n/a".to_string()), |(m, s)| {
                (format!("{m:.3}"), format!("{s:.3}"))
            });
            line += &format!(" rsi={rsi} macd={m} signal={s}");
        }
        log(&line);
    }

    let cooldown = Duration::minutes(cfg.cooldown_minutes);
    for r in rules {
        let Some((metric, threshold, msg)) = measure(r, &prices, &ind) else {
            log(&format!("{}: no data for {:?} rule, skipped", r.symbol, r.kind));
            continue;
        };
        let st = state.entry(state::key(r)).or_default();
        if evaluate(is_past(r.condition, metric, threshold), metric, st, now, cooldown) {
            log(&format!("ALERT {msg}"));
            if let Err(e) = notify("TickWatch alert", &msg) {
                log(&format!("toast failed: {e:#}"));
            }
            let alert = Alert {
                symbol: r.symbol.clone(),
                kind: r.kind,
                condition: r.condition,
                value: metric,
                threshold,
                message: msg,
                time: now,
            };
            push(http, &cfg.notify, &alert).await;
        }
    }
    Ok(())
}

async fn daily_closes(client: &YfClient, symbol: &str) -> Result<Vec<f64>> {
    let mut candles = HistoryBuilder::new(client, symbol)
        .range(Range::M6)
        .interval(Interval::D1)
        .fetch()
        .await?;
    candles.sort_by_key(|c| c.ts);
    Ok(candles.iter().filter_map(|c| c.ohlc.close.as_decimal().to_f64()).collect())
}

/// Maps a rule to (metric, threshold, alert text) so every rule kind shares `evaluate`.
fn measure(r: &Rule, prices: &Prices, ind: &IndicatorMap) -> Option<(Decimal, Decimal, String)> {
    let sym = &r.symbol;
    let dir = match r.condition {
        Condition::Above => "above",
        Condition::Below => "below",
    };
    let indicators = || ind.get(sym.as_str())?.as_ref();
    match r.kind {
        Kind::Price => {
            let (p, cur) = prices.get(sym)?;
            let t = r.target_price?;
            Some((*p, t, format!("{sym} crossed {dir} {} (Current: {})", money(t, cur), money(*p, cur))))
        }
        Kind::Rsi => {
            let v = indicators()?.rsi?;
            let t = r.target_price?;
            Some((dec(v), t, format!("{sym} RSI(14) crossed {dir} {t} (Current: {v:.1})")))
        }
        Kind::MacdSignal => {
            let (m, s) = indicators()?.macd?;
            let msg = format!("{sym} MACD crossed {dir} signal (MACD {m:.2}, signal {s:.2})");
            Some((dec(m - s), Decimal::ZERO, msg))
        }
        Kind::MacdZero => {
            let (m, _) = indicators()?.macd?;
            Some((dec(m), Decimal::ZERO, format!("{sym} MACD crossed {dir} zero (MACD {m:.2})")))
        }
    }
}

fn dec(v: f64) -> Decimal {
    Decimal::from_f64(v).unwrap_or_default().round_dp(4)
}

fn money(v: Decimal, currency: &str) -> String {
    match currency {
        "USD" => format!("${v:.2}"),
        _ => format!("{v:.2} {currency}"),
    }
}

pub fn market_open(mh: &MarketHours, now: DateTime<Utc>) -> bool {
    if !mh.enabled {
        return true;
    }
    let local = now.with_timezone(&mh.timezone);
    if mh.weekdays_only && local.weekday().number_from_monday() > 5 {
        return false;
    }
    (mh.open..mh.close).contains(&local.time())
}

pub fn is_past(cond: Condition, metric: Decimal, threshold: Decimal) -> bool {
    match cond {
        Condition::Above => metric >= threshold,
        Condition::Below => metric < threshold,
    }
}

/// Fires when `past` is true, the rule is armed and the cooldown has passed.
/// The rule re-arms only once `past` goes false.
pub fn evaluate(past: bool, metric: Decimal, st: &mut RuleState, now: DateTime<Utc>, cooldown: Duration) -> bool {
    st.last_seen_price = Some(metric);
    if !past {
        st.triggered_active = false;
        return false;
    }
    let cooled = st.last_triggered_at.is_none_or(|t| now - t >= cooldown);
    if st.triggered_active || !cooled {
        return false;
    }
    st.triggered_active = true;
    st.last_triggered_at = Some(now);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveTime, TimeZone};

    fn d(v: i64) -> Decimal {
        Decimal::from(v)
    }

    fn t(min: i64) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 14, 15, 0, 0).unwrap() + Duration::minutes(min)
    }

    fn ev(cond: Condition, metric: i64, threshold: i64, st: &mut RuleState, now: DateTime<Utc>, cd: Duration) -> bool {
        evaluate(is_past(cond, d(metric), d(threshold)), d(metric), st, now, cd)
    }

    #[test]
    fn fires_once_then_rearms_on_cross_back() {
        let mut st = RuleState::default();
        let cd = Duration::minutes(0);
        assert!(ev(Condition::Above, 201, 200, &mut st, t(0), cd), "fires on first run");
        assert!(!ev(Condition::Above, 205, 200, &mut st, t(5), cd), "no re-fire while past");
        assert!(!ev(Condition::Above, 199, 200, &mut st, t(10), cd), "cross back re-arms");
        assert!(ev(Condition::Above, 200, 200, &mut st, t(15), cd), "fires again");
        assert_eq!(st.last_seen_price, Some(d(200)));
    }

    #[test]
    fn cooldown_blocks_refire_until_expired() {
        let mut st = RuleState::default();
        let cd = Duration::minutes(30);
        assert!(ev(Condition::Below, 29, 30, &mut st, t(0), cd));
        assert!(!ev(Condition::Below, 31, 30, &mut st, t(5), cd));
        assert!(!ev(Condition::Below, 29, 30, &mut st, t(10), cd), "still cooling down");
        assert!(ev(Condition::Below, 29, 30, &mut st, t(31), cd), "cooldown over, still armed");
    }

    #[test]
    fn market_hours_window() {
        let mh = MarketHours {
            enabled: true,
            timezone: chrono_tz::America::New_York,
            open: NaiveTime::from_hms_opt(9, 30, 0).unwrap(),
            close: NaiveTime::from_hms_opt(16, 0, 0).unwrap(),
            weekdays_only: true,
        };
        let utc = |day, h, m| Utc.with_ymd_and_hms(2026, 12, day, h, m, 0).unwrap();
        assert!(market_open(&mh, utc(14, 15, 0)), "Mon 10:00 ET");
        assert!(!market_open(&mh, utc(14, 14, 0)), "Mon 09:00 ET");
        assert!(!market_open(&mh, utc(14, 21, 0)), "Mon 16:00 ET");
        assert!(!market_open(&mh, utc(19, 15, 0)), "Saturday");
    }
}
