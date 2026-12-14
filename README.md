# TickWatch

Windows background tool that watches US tickers through Yahoo Finance (`yfinance-rs`) and alerts you when a rule fires. Alerts go to a native toast, and optionally to your phone through [ntfy](#phone-notifications-ntfy) or to any [webhook](#webhooks). A rule can be any of:
- a price threshold
- RSI(14) above or below a level
- the MACD line crossing its signal line
- the MACD line crossing zero

RSI and MACD use daily candles. Rules can be set one by one, or applied to a whole [list](#lists) of symbols with one digest notification. See [help.md](help.md) for every rule, indicator and option.

> **Disclaimer:** TickWatch uses Yahoo Finance's unofficial API. It can change, break or rate-limit without notice, and quotes may be delayed. This is not financial advice; don't rely on it for trading decisions.

## TL;DR

1. **First time:** run `.\update.ps1` (builds the exe and copies it to `C:\Tools\TickWatch`, creating the folder if needed, and creating `config.toml` from `config-example.toml` if there is none). Edit `C:\Tools\TickWatch\config.toml`, run `tickwatch.exe --test-notify`, and create the [Task Scheduler](#windows-task-scheduler-recommended---once) task once.
2. **Change a list or rules:** edit `C:\Tools\TickWatch\config.toml`. The next `--once` run picks it up; with `--watch`, restart it (it reads the config only at start). If the config is broken you get an error notification.
3. **New version of the program:** change the code here, then run `.\update.ps1` again. Only the exe is replaced.

## Install

1. Download `tickwatch-<version>-windows-x64.zip` from the [Releases](../../releases) page and unzip it to a folder, for example `C:\Tools\TickWatch\`.
2. In that folder, copy `config-example.toml` to **`config.toml`** and edit it: set your tickers and rules, and optionally a phone channel.
3. Run `tickwatch.exe --test-notify` to check that notifications arrive.

`config.toml` holds your personal setup, so keep it out of version control (it is already in `.gitignore`). `state.json`, `history.json` (a daily cache of price history) and `alerts.log` are created next to the exe, so the exe's folder must be writable.

The release build has no console window, so all output goes to `alerts.log`.

## Build from source

Requirements: Rust stable ≥ 1.91 with the MSVC toolchain, and the Visual Studio C++ Build Tools.

```powershell
winget install Rustlang.Rustup
winget install Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"

cargo test
cargo build --release
```

The binary is `target\release\tickwatch.exe`. To see log lines in the terminal, use a debug build: `cargo run -- --once --config config.toml`.

### Updating an installed copy

`.\update.ps1` builds a release and copies the exe over the installed one (default folder `C:\Tools\TickWatch`, or pass `-Dest <folder>`). Your `config.toml` (created from the example only if missing), state, cache, log and Task Scheduler task stay as they are. If the copy fails, a scheduled run has the exe open: retry in a few seconds.

### Publishing a release

Push a version tag. GitHub Actions then runs the tests, builds the exe and attaches the zip to a new release:

```powershell
git tag v0.2.0
git push origin v0.2.0
```

Keep `version` in `Cargo.toml` in step with the tag.

## Usage

```
tickwatch.exe --test-notify            # show a test toast right away
tickwatch.exe --once                   # poll once, alert, exit (Task Scheduler)
tickwatch.exe --watch                  # poll every poll_interval_seconds until Ctrl+C / logoff
tickwatch.exe --once --config D:\x.toml
```

`--test-notify` also sends a test message to every `[[notify]]` channel in your config (see below). Check `alerts.log` for `push failed` lines.

If `--test-notify` shows nothing, check Windows Settings → System → Notifications: notifications must be on, Do Not Disturb off, and "Windows PowerShell" allowed. Toasts are sent under PowerShell's app ID, so that is the name they show.

## Rules

See `config-example.toml` for a commented example of every option, and [help.md](help.md) for what each rule kind and indicator means. Each `[[rules]]` entry has `symbol`, `condition` (`above`/`below`), an optional `alert` (`buy`, `sell`, `warn`; default `warn`), an optional `kind` (`price`, `rsi`, `macd_signal`, `macd_zero`, `macd_hist_change`), `target_price` (required for `price` and `rsi`) and `enabled`.

When rules fire:
- A rule fires once when its condition becomes true, including on the very first run.
- It fires again only after the condition has gone false and then true again, and after `cooldown_minutes` has passed.
- Editing a rule resets its state.
- Every run logs each symbol's price, RSI and MACD values to `alerts.log`, so you can compare them with your charting tool.

## Lists

A `[[lists]]` entry applies one set of rules to many symbols (about 30 at most) and sends **one digest notification per list per run**, not one per stock. `[[rules]]` and `[[lists]]` can be mixed; a config needs at least one of them.

```toml
[[lists]]
name = "Semis"
symbols = ["MU", "AMD", "NVDA", "AVGO"]
match = "each"            # "each" (default) | "all"
  [[lists.rules]]
  kind = "rsi"
  condition = "below"
  target = 30             # same as target_price
```

- **`match = "each"`**: every rule alerts on its own, for every symbol. Each (symbol, rule) pair fires once and re-arms like a normal rule.
- **`match = "all"`**: a symbol alerts only when it meets **every** rule at the same moment. It re-arms as soon as any rule stops being met.
- Editing a list's rules resets their state. List state is separate from `[[rules]]` state.
- Toast, ntfy and webhook all get the same digest. The toast is cut to about 4 lines (`+N more`).

Digest text:

```
RSI(14) below 30: MU 28.1, AMD 29.4                         (each: one line per rule)
MACD crossed above signal: NVDA 0.42 vs signal 0.31

All 2 rules met: MU (RSI 28.1, MACD 0.42 vs signal 0.31)    (all)
```

Daily candles are cached in `history.json` next to the exe, so history is requested once per symbol per day and every other run is a single quote request. Delete the file to force a refresh. The first run of each day downloads one history per symbol, so with a big list it can take a while: keep Task Scheduler on **Do not start a new instance** (see below). A list needs at least one enabled rule; use `enabled = false` on the list to switch it off.

## Phone notifications (ntfy)

[ntfy](https://ntfy.sh) pushes alerts to your phone for free, with no account. It works on Android (including Samsung) and on iOS.

1. Install **ntfy** from the Google Play Store or F-Droid. On iPhone, use the App Store.
2. Make up a **long, random topic name**. Anyone who knows the name can read your alerts, so treat it like a password. For example, generate one in PowerShell:
   ```powershell
   "tickwatch-" + [guid]::NewGuid().ToString("N")
   ```
3. In the app, tap **+ → Subscribe to topic**, paste the topic name and keep the server as `ntfy.sh`.
4. Add the channel to `config.toml`:
   ```toml
   [[notify]]
   type = "ntfy"
   url = "https://ntfy.sh/PASTE-YOUR-TOPIC-NAME-HERE"
   ```
5. Run `tickwatch.exe --test-notify`. You should get both a Windows toast and a phone notification.

**Samsung / Android battery saving:** if notifications arrive late or not at all, open Settings → Apps → ntfy → Battery and choose **Unrestricted**.

**Self-hosted or protected topics:** point `url` at your own server, for example `https://ntfy.example.com/my-topic`. If the topic needs auth, add `token = "tk_..."`, which is sent as a Bearer token.

Alerts come from your PC, so your phone only gets them while the PC is on and awake.

## Webhooks

A `webhook` channel sends each alert as an HTTP `POST` with a JSON body to any URL you give it:

```toml
[[notify]]
type = "webhook"
url = "https://example.com/your-webhook"
```

Body (`Content-Type: application/json`):

```json
{
  "type": "rule",
  "alert": "warn",
  "symbol": "MU",
  "kind": "rsi",
  "condition": "below",
  "value": "28.4",
  "threshold": "30",
  "message": "MU RSI(14) crossed below 30 (Current: 28.4)",
  "time": "2026-12-14T15:05:00Z"
}
```

- `type` is `"rule"` for a single-rule alert (the body above) and `"list"` for a list digest, whose body is
  `{"type": "list", "list": "Semis", "match": "each", "message": "...", "time": "...", "alerts": [...]}`.
  Each item in `alerts` has the single-rule fields above. A failing run sends `{"type": "error", "message": "...", "time": "..."}`.
- `alert` is `buy`, `sell` or `warn`. A list digest has it at the top level too, next to `type`.
- `kind` is `price`, `rsi`, `macd_signal`, `macd_zero` or `macd_hist_change`.
- `value` and `threshold` are strings, so decimals stay exact.
- For MACD rules, `value` is MACD − signal (for `macd_signal`) or the MACD line (for `macd_zero`), and `threshold` is `0`. For `macd_hist_change`, `value` is the % change of the histogram since yesterday and `threshold` is the rule's `target`.

How to set one up:
- **Try it first:** open [webhook.site](https://webhook.site), copy your unique URL into `url`, run `tickwatch.exe --test-notify`, and watch the request arrive.
- **Home Assistant:** create an automation with a **Webhook** trigger and use `http://<your-ha>:8123/api/webhook/<webhook_id>` as `url`. The fields are available as `trigger.json.symbol`, `trigger.json.message`, and so on.
- **n8n / Make / Zapier:** add a "Webhook" trigger node, paste its URL, and route the alert anywhere (email, Telegram, a spreadsheet…).
- **Discord / Slack:** their incoming webhooks expect their own JSON shape (`content` / `text`), so they won't accept this payload directly. Put n8n or Make in between, or use ntfy.

You can add as many `[[notify]]` blocks as you like. Each alert goes to all of them, and a failing channel is retried once, then logged to `alerts.log` (without its URL) without affecting the others.

## Error notifications

If a run fails (broken `config.toml`, Yahoo unreachable), you get a **TickWatch error** toast, plus a push to every `[[notify]]` channel once the config has loaded. With `--once` that is one notification per failed run, so a Yahoo outage sends one every 5 minutes. With `--watch` it is once per distinct error. Only one TickWatch runs at a time: a second copy logs "already running" and exits (it uses `tickwatch.lock` next to the exe).

## Windows Task Scheduler (recommended: `--once`)

1. Open **Task Scheduler**, then choose **Create Task…** (not "Basic Task").
2. **General** tab:
   - Name it `TickWatch`.
   - Choose **Run only when user is logged on**. Toasts only show in your interactive session; "Run whether user is logged on or not" runs in session 0 and the toasts never appear.
3. **Triggers** tab, **New…**:
   - Begin the task **On a schedule**, **Weekly**, on Mon–Fri, starting at 09:30. Use your local time equivalent of 09:30 ET.
   - Tick **Repeat task every 5 minutes** for a duration of **7 hours**.
4. **Actions** tab, **New…**:
   - Program: `C:\Tools\TickWatch\tickwatch.exe`
   - Arguments: `--once`
   - Start in: `C:\Tools\TickWatch`
5. **Conditions** tab: untick "Start the task only if the computer is on AC power" if you're on a laptop.
6. **Settings** tab: set "If the task is already running" to **Do not start a new instance**.

The `market_hours` block in `config.toml` also skips runs outside 09:30–16:00 ET on weekdays, so a loose trigger is harmless. US market holidays are not skipped, but they cause no duplicate alerts, because prices don't move. On a holiday the stale quote is not added as a new daily candle, so RSI and MACD stay put.

### Alternative: `--watch` at logon

Create a task with the trigger **At log on** (your user) and the action `tickwatch.exe --watch`, using the same "Start in" folder and **Run only when user is logged on**. It polls every `poll_interval_seconds` and still respects `market_hours`.

## Not supported yet

See [help.md](help.md) for the full list. The main gaps:

- `--stream` (live WebSocket ticks)
- a custom toast app name
- configurable indicator periods and intraday indicator intervals
- a US holiday calendar

## License

[MIT](LICENSE)
