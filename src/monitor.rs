use crate::config::{Condition, Config, Kind, List, Match, MarketHours, Rule};
use crate::history::{self, Cache};
use crate::indicators::{macd, rsi};
use crate::notifier::{Alert, alert_name, alert_tag, log, notify, push, rule_payload};
use crate::state::{self, RuleState, State};
use anyhow::Result;
use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use chrono_tz::Tz;
use rust_decimal::Decimal;
use rust_decimal::prelude::{FromPrimitive, ToPrimitive};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use yfinance_rs::{HistoryBuilder, Interval, Range, YfClient};

struct Indicators {
    rsi: Option<f64>,
    macd: Option<(f64, f64)>,
    /// MACD as of yesterday's close.
    macd_prev: Option<(f64, f64)>,
}

type Prices = HashMap<String, (Decimal, String)>;
type IndicatorMap = HashMap<String, Option<Indicators>>;

/// One rule measured on one symbol: what `evaluate` needs, plus the texts used in alerts and digests.
struct Measured {
    metric: Decimal,
    threshold: Decimal,
    msg: String,
    /// Rule description shared by every symbol, e.g. "RSI(14) below 30".
    label: String,
    /// Short name and value of this symbol's reading, e.g. "RSI", "28.1".
    name: &'static str,
    value: String,
}

/// A rule of a list that fired for a symbol; `ri` indexes the list's enabled rules.
struct Hit {
    ri: usize,
    symbol: String,
    m: Measured,
}

struct Digest {
    title: String,
    text: String,
    /// Webhook body.
    payload: Value,
}

/// One poll: fetch quotes (+ daily history for indicator rules), evaluate rules and lists, notify.
pub async fn run_once(
    client: &YfClient,
    http: &reqwest::Client,
    cfg: &Config,
    state: &mut State,
    hist: &mut Cache,
) -> Result<()> {
    let now = Utc::now();
    if !market_open(&cfg.market_hours, now) {
        log("outside market hours, skipping");
        return Ok(());
    }
    let rules: Vec<&Rule> = cfg.rules.iter().filter(|r| r.enabled).collect();
    let lists: Vec<&List> = cfg.lists.iter().filter(|l| l.enabled).collect();
    let mut symbols: Vec<String> = rules.iter().map(|r| r.symbol.clone()).collect();
    symbols.extend(lists.iter().flat_map(|l| l.symbols.clone()));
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

    let mut need: Vec<String> = rules.iter().filter(|r| r.kind != Kind::Price).map(|r| r.symbol.clone()).collect();
    for l in lists.iter().filter(|l| l.rules.iter().any(|r| r.enabled && r.kind != Kind::Price)) {
        need.extend(l.symbols.clone());
    }
    need.sort();
    need.dedup();
    let tz = cfg.market_hours.timezone;
    let today = now.with_timezone(&tz).date_naive();
    // A quote dated before today is a holiday's repeated close: not a new daily candle for the indicators.
    let traded_today: HashSet<String> = quotes
        .iter()
        .filter(|q| quote_is_today(q.as_of, tz, today))
        .map(|q| q.instrument.symbol.as_str().to_uppercase())
        .collect();
    let mut ind: IndicatorMap = HashMap::new();
    hist.retain(|s, _| need.contains(s));
    for sym in need {
        let fetched = if history::is_fresh(hist, &sym, today) {
            None
        } else {
            match daily_candles(client, &sym, tz).await {
                Ok(c) => Some(c),
                Err(e) => {
                    log(&format!("{sym}: history fetch failed: {e:#}"));
                    ind.insert(sym, None);
                    continue;
                }
            }
        };
        let live = prices.get(&sym).filter(|_| traded_today.contains(&sym)).and_then(|(p, _)| p.to_f64());
        let closes = history::closes(hist, &sym, today, live, fetched);
        ind.insert(sym, Some(Indicators { rsi: rsi(&closes, 14), macd: macd(&closes), macd_prev: macd(&closes[..closes.len().saturating_sub(1)]) }));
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
        let Some(m) = measure(r, &prices, &ind) else {
            log(&format!("{}: no data for {:?} rule, skipped", r.symbol, r.kind));
            continue;
        };
        let st = state.entry(state::key(r)).or_default();
        if evaluate(is_past(r.condition, m.metric, m.threshold), st, now, cooldown) {
            let title = format!("TickWatch {}", alert_name(r.alert));
            log(&format!("ALERT {} {}", alert_name(r.alert), m.msg));
            if let Err(e) = notify(&title, &m.msg) {
                log(&format!("toast failed: {e:#}"));
            }
            let alert = Alert {
                symbol: r.symbol.clone(),
                alert: r.alert,
                kind: r.kind,
                condition: r.condition,
                value: m.metric,
                threshold: m.threshold,
                message: m.msg,
                time: now,
            };
            push(http, &cfg.notify, &title, &alert.message, alert_tag(r.alert), &rule_payload(&alert)).await;
        }
    }

    for l in lists {
        let active: Vec<&Rule> = l.rules.iter().filter(|r| r.enabled).collect();
        let hits = list_hits(l, &active, &prices, &ind, state, now, cooldown);
        if hits.is_empty() {
            continue;
        }
        let d = digest(l, &active, hits, now);
        log(&format!("ALERT {} {}: {}", alert_name(l.alert), l.name, d.text.replace('\n', " | ")));
        if let Err(e) = notify(&d.title, &toast_body(&d.text)) {
            log(&format!("toast failed: {e:#}"));
        }
        push(http, &cfg.notify, &d.title, &d.text, alert_tag(l.alert), &d.payload).await;
    }
    let keys = config_keys(cfg);
    state.retain(|k, _| keys.contains(k));
    Ok(())
}

/// False for a quote dated before today (a holiday repeating the last close); no date counts as today.
fn quote_is_today(as_of: Option<DateTime<Utc>>, tz: Tz, today: NaiveDate) -> bool {
    as_of.is_none_or(|t| t.with_timezone(&tz).date_naive() == today)
}

/// Completed and in-progress daily candles as (date in the market's timezone, close).
async fn daily_candles(client: &YfClient, symbol: &str, tz: Tz) -> Result<Vec<(NaiveDate, f64)>> {
    let candles = HistoryBuilder::new(client, symbol).range(Range::M6).interval(Interval::D1).fetch().await?;
    Ok(candles
        .iter()
        .filter_map(|c| Some((c.ts.with_timezone(&tz).date_naive(), c.ohlc.close.as_decimal().to_f64()?)))
        .collect())
}

/// Evaluates every enabled rule of a list on every symbol and returns what fired.
/// `each`: one state per (symbol, rule). `all`: one state per symbol, true only when every rule is past.
fn list_hits(
    l: &List,
    rules: &[&Rule],
    prices: &Prices,
    ind: &IndicatorMap,
    state: &mut State,
    now: DateTime<Utc>,
    cooldown: Duration,
) -> Vec<Hit> {
    let mut hits = Vec::new();
    if rules.is_empty() {
        return hits;
    }
    'sym: for sym in &l.symbols {
        let mut measured = Vec::new();
        for (ri, r) in rules.iter().enumerate() {
            let rule = Rule { symbol: sym.clone(), ..(*r).clone() };
            let Some(m) = measure(&rule, prices, ind) else {
                log(&format!("{sym}: no data for {:?} rule in list {}, skipped", r.kind, l.name));
                if l.match_mode == Match::All {
                    continue 'sym;
                }
                continue;
            };
            let past = is_past(r.condition, m.metric, m.threshold);
            if l.match_mode == Match::Each {
                let st = state.entry(each_key(l, &rule)).or_default();
                if evaluate(past, st, now, cooldown) {
                    hits.push(Hit { ri, symbol: sym.clone(), m });
                }
            } else {
                measured.push((ri, past, m));
            }
        }
        if l.match_mode == Match::All {
            let all_past = measured.iter().all(|(_, past, _)| *past);
            let st = state.entry(all_key(l, sym, rules)).or_default();
            if evaluate(all_past, st, now, cooldown) {
                hits.extend(measured.into_iter().map(|(ri, _, m)| Hit { ri, symbol: sym.clone(), m }));
            }
        }
    }
    hits
}

/// State key of one (symbol, rule) pair of an `each` list; `rule.symbol` is already filled in.
fn each_key(l: &List, rule: &Rule) -> String {
    format!("list:{}|{}", l.name, state::key(rule))
}

/// State key of one symbol of an `all` list; editing any rule changes it.
fn all_key(l: &List, sym: &str, rules: &[&Rule]) -> String {
    format!("list:{}|{}|all|{}", l.name, sym, rules.iter().map(|r| state::sig(r)).collect::<Vec<_>>().join(","))
}

/// Every state key the config can produce, enabled or not, so toggling `enabled` keeps the state.
fn config_keys(cfg: &Config) -> HashSet<String> {
    let mut keys: HashSet<String> = cfg.rules.iter().map(state::key).collect();
    for l in &cfg.lists {
        let enabled: Vec<&Rule> = l.rules.iter().filter(|r| r.enabled).collect();
        for sym in &l.symbols {
            keys.insert(all_key(l, sym, &enabled));
            keys.extend(l.rules.iter().map(|r| each_key(l, &Rule { symbol: sym.clone(), ..r.clone() })));
        }
    }
    keys
}

/// One notification per list: text (toast / ntfy) and webhook JSON.
fn digest(l: &List, rules: &[&Rule], hits: Vec<Hit>, now: DateTime<Utc>) -> Digest {
    let text = match l.match_mode {
        Match::Each => (0..rules.len())
            .filter_map(|ri| {
                let hs: Vec<&Hit> = hits.iter().filter(|h| h.ri == ri).collect();
                let items: Vec<String> = hs.iter().map(|h| format!("{} {}", h.symbol, h.m.value)).collect();
                Some(format!("{}: {}", hs.first()?.m.label, items.join(", ")))
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Match::All => {
            let items: Vec<String> = l
                .symbols
                .iter()
                .filter_map(|s| {
                    let vals: Vec<String> =
                        hits.iter().filter(|h| &h.symbol == s).map(|h| format!("{} {}", h.m.name, h.m.value)).collect();
                    (!vals.is_empty()).then(|| format!("{s} ({})", vals.join(", ")))
                })
                .collect();
            format!("All {} rules met: {}", rules.len(), items.join(", "))
        }
    };
    let alerts: Vec<Alert> = hits
        .into_iter()
        .map(|h| Alert {
            symbol: h.symbol,
            alert: l.alert,
            kind: rules[h.ri].kind,
            condition: rules[h.ri].condition,
            value: h.m.metric,
            threshold: h.m.threshold,
            message: h.m.msg,
            time: now,
        })
        .collect();
    let payload =
        json!({ "type": "list", "alert": l.alert, "list": l.name, "match": l.match_mode, "message": text, "time": now, "alerts": alerts });
    Digest { title: format!("TickWatch {}: {}", alert_name(l.alert), l.name), text, payload }
}

/// Windows toasts show about 4 lines; the full text still goes to ntfy and the webhook.
pub fn toast_body(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= 4 {
        return text.to_string();
    }
    format!("{}\n+{} more", lines[..3].join("\n"), lines.len() - 3)
}

/// Maps a rule to its measurement so every rule kind shares `evaluate`.
fn measure(r: &Rule, prices: &Prices, ind: &IndicatorMap) -> Option<Measured> {
    let sym = &r.symbol;
    let dir = match r.condition {
        Condition::Above => "above",
        Condition::Below => "below",
    };
    let indicators = || ind.get(sym.as_str())?.as_ref();
    let (metric, threshold, msg, label, name, value) = match r.kind {
        Kind::Price => {
            let (p, cur) = prices.get(sym)?;
            let t = r.target_price?;
            (
                *p,
                t,
                format!("{sym} crossed {dir} {} (Current: {})", money(t, cur), money(*p, cur)),
                format!("Price {dir} {}", money(t, cur)),
                "price",
                money(*p, cur),
            )
        }
        Kind::Rsi => {
            let v = indicators()?.rsi?;
            let t = r.target_price?;
            (
                dec(v),
                t,
                format!("{sym} RSI(14) crossed {dir} {t} (Current: {v:.1})"),
                format!("RSI(14) {dir} {t}"),
                "RSI",
                format!("{v:.1}"),
            )
        }
        Kind::MacdSignal => {
            let (m, s) = indicators()?.macd?;
            (
                dec(m - s),
                Decimal::ZERO,
                format!("{sym} MACD crossed {dir} signal (MACD {m:.2}, signal {s:.2})"),
                format!("MACD crossed {dir} signal"),
                "MACD",
                format!("{m:.2} vs signal {s:.2}"),
            )
        }
        Kind::MacdZero => {
            let (m, _) = indicators()?.macd?;
            (
                dec(m),
                Decimal::ZERO,
                format!("{sym} MACD crossed {dir} zero (MACD {m:.2})"),
                format!("MACD crossed {dir} zero"),
                "MACD",
                format!("{m:.2}"),
            )
        }
        Kind::MacdHistChange => {
            let i = indicators()?;
            let (m, s) = i.macd?;
            let (pm, ps) = i.macd_prev?;
            let (h, ph) = (m - s, pm - ps);
            if ph == 0.0 {
                return None; // % change from zero is undefined
            }
            let pct = (h - ph) / ph.abs() * 100.0;
            let t = r.target_price.unwrap_or_default();
            let verb = if pct < 0.0 { "fell" } else { "rose" };
            (
                dec(pct),
                t,
                format!("{sym} MACD histogram {verb} {:.1}% ({ph:.2} → {h:.2})", pct.abs()),
                format!("MACD histogram change {dir} {t}%"),
                "MACD hist",
                format!("{pct:.1}% ({ph:.2} → {h:.2})"),
            )
        }
    };
    Some(Measured { metric, threshold, msg, label, name, value })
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
pub fn evaluate(past: bool, st: &mut RuleState, now: DateTime<Utc>, cooldown: Duration) -> bool {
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
        evaluate(is_past(cond, d(metric), d(threshold)), st, now, cd)
    }

    #[test]
    fn fires_once_then_rearms_on_cross_back() {
        let mut st = RuleState::default();
        let cd = Duration::minutes(0);
        assert!(ev(Condition::Above, 201, 200, &mut st, t(0), cd), "fires on first run");
        assert!(!ev(Condition::Above, 205, 200, &mut st, t(5), cd), "no re-fire while past");
        assert!(!ev(Condition::Above, 199, 200, &mut st, t(10), cd), "cross back re-arms");
        assert!(ev(Condition::Above, 200, 200, &mut st, t(15), cd), "fires again");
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

    fn rule(kind: Kind, condition: Condition, target: Option<i64>) -> Rule {
        Rule { symbol: String::new(), alert: Default::default(), kind, condition, target_price: target.map(d), enabled: true }
    }

    fn list(mode: Match, symbols: &[&str], rules: Vec<Rule>) -> List {
        List {
            name: "Semis".into(),
            symbols: symbols.iter().map(|s| s.to_string()).collect(),
            match_mode: mode,
            alert: Default::default(),
            rules,
            enabled: true,
        }
    }

    /// RSI per symbol (MACD fixed at 0.42 vs signal 0.31, i.e. above), no prices.
    fn ind(rsis: &[(&str, f64)]) -> IndicatorMap {
        rsis.iter()
            .map(|(s, v)| (s.to_string(), Some(Indicators { rsi: Some(*v), macd: Some((0.42, 0.31)), macd_prev: None })))
            .collect()
    }

    fn run(l: &List, ind: &IndicatorMap, state: &mut State, min: i64) -> Vec<Hit> {
        let rules: Vec<&Rule> = l.rules.iter().collect();
        list_hits(l, &rules, &Prices::new(), ind, state, t(min), Duration::minutes(0))
    }

    #[test]
    fn each_digest_groups_by_rule_and_alerts_once() {
        let l = list(
            Match::Each,
            &["MU", "AMD"],
            vec![rule(Kind::Rsi, Condition::Below, Some(30)), rule(Kind::MacdSignal, Condition::Above, None)],
        );
        let mut state = State::new();
        let i = ind(&[("MU", 28.1), ("AMD", 45.0)]);
        let hits = run(&l, &i, &mut state, 0);
        assert_eq!(hits.len(), 3, "MU RSI + MU MACD + AMD MACD");
        assert!(state.contains_key("list:Semis|MU|Rsi|Below|30"));
        assert!(state.contains_key("list:Semis|AMD|MacdSignal|Above|"));
        let rules: Vec<&Rule> = l.rules.iter().collect();
        let dg = digest(&l, &rules, hits, t(0));
        assert_eq!(
            dg.text,
            "RSI(14) below 30: MU 28.1\nMACD crossed above signal: MU 0.42 vs signal 0.31, AMD 0.42 vs signal 0.31"
        );
        assert_eq!(dg.title, "TickWatch WARN: Semis");
        assert_eq!(dg.payload["alert"], "warn");
        assert_eq!(dg.payload["alerts"][0]["alert"], "warn");
        assert_eq!((dg.payload["type"].as_str(), dg.payload["match"].as_str()), (Some("list"), Some("each")));
        assert_eq!(dg.payload["alerts"].as_array().unwrap().len(), 3);
        assert!(run(&l, &i, &mut state, 5).is_empty(), "already alerted symbols are not repeated");
        let i2 = ind(&[("MU", 28.1), ("AMD", 25.0)]);
        let again = run(&l, &i2, &mut state, 10);
        assert_eq!(again.len(), 1, "AMD RSI newly crossed");
        assert_eq!(again[0].symbol, "AMD");
    }

    #[test]
    fn all_fires_only_when_every_rule_is_past_and_rearms() {
        let l = list(
            Match::All,
            &["MU", "AMD"],
            vec![rule(Kind::Rsi, Condition::Below, Some(30)), rule(Kind::MacdSignal, Condition::Above, None)],
        );
        let mut state = State::new();
        let hits = run(&l, &ind(&[("MU", 28.1), ("AMD", 45.0)]), &mut state, 0);
        assert_eq!(hits.len(), 2, "only MU meets both rules");
        let rules: Vec<&Rule> = l.rules.iter().collect();
        let dg = digest(&l, &rules, hits, t(0));
        assert_eq!(dg.text, "All 2 rules met: MU (RSI 28.1, MACD 0.42 vs signal 0.31)");
        assert!(run(&l, &ind(&[("MU", 27.0)]), &mut state, 5).is_empty(), "still met, no repeat");
        assert!(run(&l, &ind(&[("MU", 40.0)]), &mut state, 10).is_empty(), "a rule went false: re-arms");
        assert_eq!(run(&l, &ind(&[("MU", 20.0)]), &mut state, 15).len(), 2, "fires again");
        let mut edited = list(Match::All, &["MU"], vec![rule(Kind::Rsi, Condition::Below, Some(35))]);
        edited.name = "Semis".into();
        assert_eq!(run(&edited, &ind(&[("MU", 20.0)]), &mut state, 20).len(), 1, "edited rules reset the state");
    }

    #[test]
    fn config_keys_cover_everything_list_hits_writes() {
        let mut r = rule(Kind::Rsi, Condition::Below, Some(30));
        r.enabled = true;
        let mut off = rule(Kind::MacdSignal, Condition::Above, None);
        off.enabled = false;
        for mode in [Match::Each, Match::All] {
            let l = list(mode, &["MU", "AMD"], vec![r.clone(), off.clone()]);
            let mut state = State::new();
            let active = [&l.rules[0]];
            list_hits(&l, &active, &Prices::new(), &ind(&[("MU", 20.0), ("AMD", 20.0)]), &mut state, t(0), Duration::minutes(0));
            assert!(!state.is_empty());
            let cfg_keys = config_keys(&Config {
                mode: crate::config::Mode::Once,
                poll_interval_seconds: 60,
                cooldown_minutes: 0,
                market_hours: MarketHours {
                    enabled: false,
                    timezone: chrono_tz::UTC,
                    open: NaiveTime::MIN,
                    close: NaiveTime::MIN,
                    weekdays_only: false,
                },
                rules: vec![],
                lists: vec![l],
                notify: vec![],
            });
            assert!(state.keys().all(|k| cfg_keys.contains(k)), "{state:?} vs {cfg_keys:?}");
        }
    }

    #[test]
    fn price_and_macd_zero_rules_are_measured() {
        let prices: Prices = [("MU".to_string(), (Decimal::new(20550, 2), "USD".to_string()))].into();
        let mut r = rule(Kind::Price, Condition::Above, Some(200));
        r.symbol = "MU".into();
        let m = measure(&r, &prices, &IndicatorMap::new()).unwrap();
        assert_eq!(m.msg, "MU crossed above $200.00 (Current: $205.50)");
        assert!(is_past(r.condition, m.metric, m.threshold));
        r.symbol = "AMD".into();
        assert!(measure(&r, &prices, &IndicatorMap::new()).is_none(), "no quote, no measure");

        let mut z = rule(Kind::MacdZero, Condition::Above, None);
        z.symbol = "MU".into();
        let m = measure(&z, &prices, &ind(&[("MU", 50.0)])).unwrap();
        assert_eq!(m.msg, "MU MACD crossed above zero (MACD 0.42)");
        assert!(is_past(z.condition, m.metric, m.threshold));
    }

    fn hist_ind(now: (f64, f64), prev: Option<(f64, f64)>) -> IndicatorMap {
        [("MU".to_string(), Some(Indicators { rsi: None, macd: Some(now), macd_prev: prev }))].into()
    }

    fn hist_rule(target: i64) -> Rule {
        Rule { symbol: "MU".into(), ..rule(Kind::MacdHistChange, Condition::Below, Some(target)) }
    }

    #[test]
    fn macd_hist_change_measures_percent_move() {
        let r = hist_rule(-10);
        let prices = Prices::new();
        // histogram 0.50 -> 0.43: -14%
        let m = measure(&r, &prices, &hist_ind((1.43, 1.0), Some((1.5, 1.0)))).unwrap();
        assert!(is_past(r.condition, m.metric, m.threshold));
        assert_eq!(m.msg, "MU MACD histogram fell 14.0% (0.50 → 0.43)");
        // 0.50 -> 0.475: -5%
        let m = measure(&r, &prices, &hist_ind((1.475, 1.0), Some((1.5, 1.0)))).unwrap();
        assert!(!is_past(r.condition, m.metric, m.threshold));
        // negative histogram falling further stays negative
        let m = measure(&r, &prices, &hist_ind((0.0, 0.6), Some((0.0, 0.5)))).unwrap();
        assert!(m.metric < Decimal::ZERO);
        assert!(measure(&r, &prices, &hist_ind((1.0, 1.0), Some((1.0, 1.0)))).is_none(), "prev = 0");
        assert!(measure(&r, &prices, &hist_ind((1.0, 1.0), None)).is_none(), "no data");
    }

    #[test]
    fn sell_list_fires_only_when_both_rules_are_past() {
        let l = list(Match::All, &["MU"], vec![hist_rule(-10), rule(Kind::MacdSignal, Condition::Above, None)]);
        let mut state = State::new();
        let fading = hist_ind((1.43, 1.0), Some((1.5, 1.0)));
        assert_eq!(run(&l, &fading, &mut state, 0).len(), 2);
        let negative = hist_ind((0.0, 0.6), Some((0.0, 0.5)));
        assert!(run(&l, &negative, &mut state, 5).is_empty(), "histogram below zero: not a SELL");
    }

    #[test]
    fn holiday_quote_is_not_today() {
        let ny = chrono_tz::America::New_York;
        let today = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let quote = |day, h| Some(Utc.with_ymd_and_hms(2026, 12, day, h, 0, 0).unwrap());
        assert!(quote_is_today(quote(14, 15), ny, today), "traded this morning");
        assert!(!quote_is_today(quote(11, 21), ny, today), "Friday's close on a Monday holiday");
        assert!(quote_is_today(None, ny, today), "no date counts as today");
        assert!(quote_is_today(quote(15, 3), ny, today), "the 15th in UTC is still the 14th (22:00) in New York");
    }

    #[test]
    fn toast_body_is_cut_with_more() {
        assert_eq!(toast_body("a\nb\nc\nd"), "a\nb\nc\nd");
        assert_eq!(toast_body("a\nb\nc\nd\ne\nf"), "a\nb\nc\n+3 more");
    }
}
