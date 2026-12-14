/// EMA seeded with the SMA of the first `period` values; element `i` aligns with `values[i + period - 1]`.
fn ema(values: &[f64], period: usize) -> Vec<f64> {
    if values.len() < period {
        return Vec::new();
    }
    let k = 2.0 / (period as f64 + 1.0);
    let mut out = vec![values[..period].iter().sum::<f64>() / period as f64];
    for v in &values[period..] {
        let prev = *out.last().unwrap();
        out.push(prev + k * (v - prev));
    }
    out
}

/// Wilder's RSI of the last close. `closes` must be oldest first.
pub fn rsi(closes: &[f64], period: usize) -> Option<f64> {
    if closes.len() <= period {
        return None;
    }
    let p = period as f64;
    let (mut gain, mut loss) = (0.0, 0.0);
    for w in closes[..=period].windows(2) {
        let d = w[1] - w[0];
        gain += d.max(0.0);
        loss += (-d).max(0.0);
    }
    gain /= p;
    loss /= p;
    for w in closes[period..].windows(2) {
        let d = w[1] - w[0];
        gain = (gain * (p - 1.0) + d.max(0.0)) / p;
        loss = (loss * (p - 1.0) + (-d).max(0.0)) / p;
    }
    Some(match (gain, loss) {
        (g, l) if l == 0.0 && g == 0.0 => 50.0,
        (_, l) if l == 0.0 => 100.0,
        (g, l) => 100.0 - 100.0 / (1.0 + g / l),
    })
}

/// MACD(12, 26, 9) of the last close as (macd line, signal line). `closes` must be oldest first.
pub fn macd(closes: &[f64]) -> Option<(f64, f64)> {
    let e12 = ema(closes, 12);
    let e26 = ema(closes, 26);
    // e26[k] aligns with closes[k + 25], e12[k + 14] with the same close.
    let line: Vec<f64> = e26.iter().enumerate().map(|(k, v)| e12[k + 14] - v).collect();
    let signal = ema(&line, 9);
    Some((*line.last()?, *signal.last()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ema_is_sma_seeded() {
        assert_eq!(ema(&[1.0, 2.0, 3.0, 4.0, 5.0], 3), vec![2.0, 3.0, 4.0]);
    }

    #[test]
    fn rsi_matches_wilder_reference() {
        // StockCharts' RSI worked example; they print 70.53 / 66.32 because they round the
        // averages first. Unrounded: avg gain 3.34/14, avg loss 1.40/14.
        let mut c = vec![
            44.34, 44.09, 44.15, 43.61, 44.33, 44.83, 45.10, 45.42, 45.84, 46.08, 45.89, 46.03, 45.61, 46.28, 46.28,
        ];
        assert!((rsi(&c, 14).unwrap() - 70.464).abs() < 0.01);
        c.push(46.00);
        assert!((rsi(&c, 14).unwrap() - 66.250).abs() < 0.01);
    }

    #[test]
    fn rsi_edge_cases() {
        assert_eq!(rsi(&[1.0; 14], 14), None);
        assert_eq!(rsi(&[5.0; 20], 14), Some(50.0));
        let rising: Vec<f64> = (0..20).map(f64::from).collect();
        assert_eq!(rsi(&rising, 14), Some(100.0));
    }

    #[test]
    fn macd_needs_34_closes() {
        assert_eq!(macd(&[1.0; 33]), None);
        assert_eq!(macd(&[7.0; 34]), Some((0.0, 0.0)));
    }

    #[test]
    fn macd_positive_in_uptrend() {
        let up: Vec<f64> = (0..60).map(|i| 100.0 + i as f64).collect();
        let (m, s) = macd(&up).unwrap();
        assert!(m > 0.0 && s > 0.0);
        let down: Vec<f64> = up.iter().rev().copied().collect();
        assert!(macd(&down).unwrap().0 < 0.0);
    }
}
