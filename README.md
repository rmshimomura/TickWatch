# TickWatch

Windows background tool that watches US tickers through Yahoo Finance (`yfinance-rs`) and shows a native toast when a rule fires. A rule can be any of:
- a price threshold
- RSI(14) above or below a level
- the MACD line crossing its signal line
- the MACD line crossing zero

RSI and MACD use daily candles.

## Build

Requirements: Rust stable ≥ 1.91 with the MSVC toolchain, and the Visual Studio C++ Build Tools.

```powershell
winget install Rustlang.Rustup
winget install Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"

cargo test
cargo build --release
```

The binary is `target\release\tickwatch.exe`. Copy it and `config.toml` into one folder, for example `C:\Tools\TickWatch\`. `state.json` and `alerts.log` are created in that same folder.

The release build has no console window, so all output goes to `alerts.log`. To see log lines in the terminal, use a debug build (`cargo run -- --once --config config.toml`).

## Usage

```
tickwatch.exe --test-notify            # show a test toast right away
tickwatch.exe --once                   # poll once, alert, exit (Task Scheduler)
tickwatch.exe --watch                  # poll every poll_interval_seconds until Ctrl+C / logoff
tickwatch.exe --once --config D:\x.toml
```

If `--test-notify` shows nothing, check Windows Settings → System → Notifications: notifications must be on, Do Not Disturb off, and "Windows PowerShell" allowed. Toasts are sent under PowerShell's app ID, so that is the name they show.

## Rules

See `config.toml`. Each `[[rules]]` entry has `symbol`, `condition` (`above`/`below`), an optional `kind` (`price`, `rsi`, `macd_signal`, `macd_zero`), `target_price` (required for `price` and `rsi`) and `enabled`.

When rules fire:
- A rule fires once when its condition becomes true, including on the very first run.
- It fires again only after the condition has gone false and then true again, and after `cooldown_minutes` has passed.
- Editing a rule resets its state.
- Every run logs each symbol's price, RSI and MACD values to `alerts.log`, so you can compare them with your charting tool.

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

The `market_hours` block in `config.toml` also skips runs outside 09:30–16:00 ET on weekdays, so a loose trigger is harmless. US market holidays are not skipped, but they cause no duplicate alerts, because prices don't move.

### Alternative: `--watch` at logon

Create a task with the trigger **At log on** (your user) and the action `tickwatch.exe --watch`, using the same "Start in" folder and **Run only when user is logged on**. It polls every `poll_interval_seconds` and still respects `market_hours`.

## Not in v1

- `--stream` (live WebSocket ticks)
- a custom toast app name
- configurable indicator periods and intraday indicator intervals
- a US holiday calendar
