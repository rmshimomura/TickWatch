# TickWatch help: rules and indicators

Everything you can put in `config.toml`. See `config-example.toml` for a ready-to-copy file and the [README](README.md) for install and setup.

## Rule fields

The same fields are used by `[[rules]]` and by `[[lists.rules]]` (a list rule has no `symbol`: it uses the list's symbols).

| Field | Values | Notes |
|---|---|---|
| `symbol` | `"MU"` | Required in `[[rules]]`, not used in lists. Any Yahoo Finance ticker; stored uppercase. |
| `alert` | `buy`, `sell`, `warn` (default) | What the alert means: sets the title (`TickWatch BUY`), the ntfy emoji and the webhook `alert` field. On a list, set it on the `[[lists]]` entry; inside `[[lists.rules]]` it is ignored. |
| `kind` | `price` (default), `rsi`, `macd_signal`, `macd_zero`, `macd_hist_change` | See below. |
| `condition` | `above`, `below` | Required. |
| `target_price` | number (alias `target`) | Required for `price` and `rsi`. For `macd_hist_change` it is a % (default 0). Ignored by the other MACD rules. |
| `enabled` | `true` (default), `false` | Turns one rule off without deleting it. |

## Rule kinds

| `kind` | True when | Needs `target_price` | Example |
|---|---|---|---|
| `price` | `above`: price ≥ target. `below`: price < target. | yes, a price | `MU` above `120.00` |
| `rsi` | `above`: RSI(14) ≥ target. `below`: RSI(14) < target. | yes, 0–100 | `HCA` below `30` (oversold) |
| `macd_signal` | `above`: MACD line ≥ signal line. `below`: MACD line < signal line. | no | bullish cross: `above` |
| `macd_zero` | `above`: MACD line ≥ 0. `below`: MACD line < 0. | no | `META` below zero |
| `macd_hist_change` | The MACD histogram (MACD − signal) changed by a % since yesterday's close: `(today − yesterday) / abs(yesterday)`. `below` `-10`: fell 10% or more. | optional, a %, default 0 | histogram fell 10% |

`macd_hist_change` is only meaningful when the histogram is well away from zero (0.02 → 0.015 is already a 25% drop). Pair it with `macd_signal above` in a `match = "all"` list to catch an uptrend that is losing steam (a SELL). If yesterday's histogram is exactly 0, the rule is skipped for that run.

"Crossed" in an alert means the condition just became true. A rule is a state check, so if it is already true on the very first run, it fires right away.

## Indicators

All indicators use **daily candles** from the last 6 months. The live quote is used as today's close.

| Indicator | Setting | Minimum data |
|---|---|---|
| RSI | 14 periods, Wilder smoothing | 15 closes |
| MACD | EMA 12, EMA 26, signal EMA 9 | 34 closes |

A symbol with too little history (a recent IPO) is skipped for those rules, and `alerts.log` says so. Values can differ slightly from your charting tool, because of how the moving averages are started. Every run logs each symbol's price, RSI and MACD to `alerts.log` so you can compare them.

## When a rule fires

- It fires once when the condition becomes true.
- It fires again only after the condition has gone false and then true again, and after `cooldown_minutes` has passed.
- Editing any part of a rule (kind, condition, target) resets its state, so it can fire again.
- Outside `[market_hours]` nothing runs. US market holidays are not skipped.

## Lists

```toml
[[lists]]
name = "Semis"                       # unique, shown in the notification title
symbols = ["MU", "AMD", "NVDA"]      # about 30 at most; duplicates are ignored
match = "each"                       # "each" (default) or "all"
alert = "warn"                       # "buy", "sell" or "warn" (default)
enabled = true                       # optional

  [[lists.rules]]
  kind = "rsi"
  condition = "below"
  target = 30
```

| `match` | Meaning | State kept per |
|---|---|---|
| `each` | Every rule alerts on its own, for every symbol. | symbol + rule |
| `all` | A symbol alerts only when it meets **every** enabled rule at once (screener). It re-arms when any rule stops being met. | symbol |

- A list needs symbols and at least one enabled rule. To switch a whole list off, use `enabled = false` on the list.
- Each list sends **one** notification per run. The toast shows about 4 lines (`+N more`); ntfy and the webhook get the full text.
- `price` rules work in lists too, with the same threshold for every symbol.

## Notification channels

Optional, on top of the Windows toast. Details in the [README](README.md).

```toml
[[notify]]
type = "ntfy"                        # phone push
url = "https://ntfy.sh/your-long-random-topic"
token = "tk_..."                     # only for protected topics

[[notify]]
type = "webhook"                     # JSON POST; "type" is "rule", "list" or "error"
url = "https://example.com/hook"
```

A failing run (broken config, Yahoo unreachable) also sends an error notification to the toast and to every channel. Only one TickWatch runs at a time (`tickwatch.lock` next to the exe).

## Top-level settings

| Setting | Meaning |
|---|---|
| `mode` | `"once"` (poll once and exit, for Task Scheduler) or `"watch"` (poll in a loop). `--once` / `--watch` override it. |
| `poll_interval_seconds` | Gap between polls in `watch` mode. |
| `cooldown_minutes` | Minimum gap between two alerts from the same rule. |
| `[market_hours]` | `enabled`, `timezone`, `open`, `close`, `weekdays_only`. Runs outside the window are skipped. |

## Not supported yet

- % change since the previous close, moving averages (SMA 50/200), volume spikes
- changing the indicator periods, or intraday candles
- combining rules with AND/OR outside a list (use `match = "all"`)
- US holiday calendar, live streaming
- loading a list from a file or an index such as the S&P 500
