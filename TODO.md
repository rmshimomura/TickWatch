# TickWatch: To Do

## Done (v0.1.0)

### Core
- [x] `--once` (Task Scheduler), `--watch` (polling loop, Ctrl+C to stop) and `--test-notify`
- [x] `config.toml` next to the exe, or passed with `--config <path>`. A missing config logs a hint to copy `config-example.toml`
- [x] Rule kinds: `price`, `rsi` (RSI 14), `macd_signal` and `macd_zero` (MACD 12/26/9), all on daily candles
- [x] Quotes for every symbol in one batch call. History is fetched only for symbols that have indicator rules
- [x] Alerts fire once when a condition becomes true, re-arm when it goes false, and respect `cooldown_minutes`
- [x] Market-hours filter (America/New_York, 09:30–16:00, weekdays)
- [x] `state.json` with atomic writes (write a temp file, then rename). A corrupt file resets instead of blocking
- [x] `alerts.log` rotates at 1 MB to `alerts.log.1`. Each run logs every ticker's price, RSI and MACD
- [x] Release build has no console window (`windows_subsystem`)

### Notifications
- [x] Native Windows toast, under the PowerShell AppUserModelID
- [x] ntfy push to the phone (ntfy.sh or self-hosted, optional token)
- [x] Generic webhook that POSTs the alert as JSON
- [x] A failing channel is logged and skipped; secret URLs never reach the log

### Quality
- [x] 12 unit tests: rule logic, cooldown, market hours, RSI/MACD (checked against StockCharts' worked example), config parsing, and a webhook POST against a local socket
- [x] Live tests with MU, META, HCA and VST, plus an ntfy.sh round trip
- [x] Resource use measured: about 3 MB private memory and about 0% CPU in `--watch`

### Public release prep
- [x] `config-example.toml` ships in the repo; `config.toml` is gitignored
- [x] MIT `LICENSE`, Cargo metadata, and a disclaimer that the Yahoo API is unofficial
- [x] GitHub Actions release workflow: a `v*` tag runs the tests, builds, and attaches the zip to a release
- [x] Git history cleaned: commits use the noreply email and SPEC.md is removed
- [x] README covers install, ntfy, webhooks and Task Scheduler

## Pending: before the first release
- [x] Recreate the GitHub repo with the **SHA-1** object format, empty (no README, .gitignore or license)
- [x] `git branch -D backup-before-rewrite` (it still has the old email and SPEC.md)
- [x] `git push -u origin master`
- [x] Check the copyright name in `LICENSE` and the `repository` URL in `Cargo.toml`
- [x] Local setup: install to `C:\Tools\TickWatch`, write your own rules, set up the ntfy topic, run `--test-notify`
- [x] Register the Task Scheduler task and confirm it repeats every 5 minutes
- [x] `git tag v0.1.0 && git push origin v0.1.0`, then confirm the Actions run and the release zip (v0.1.0 released)

## Next
- [x] **Rule lists (v0.2.0)**: `[[lists]]` of symbols sharing a set of rules, `match = "each"` or `"all"`, one digest alert per list, plus a once-a-day history cache.
- [x] **Alert types**: `alert = "buy" | "sell" | "warn"` per list and rule (title, emoji, webhook field), plus the `macd_hist_change` rule kind for SELL.
- [ ] **Settings window** (`--settings`, built with egui): a rules table, add/delete/enable, live price/RSI/MACD next to each rule, and saving with `toml_edit` so comments are kept
- [ ] **Reload the config in `--watch`** when `config.toml` changes, so no restart is needed
- [ ] **CI on push/PR**: `cargo test`, `cargo clippy -D warnings`, `cargo fmt --check`
- [ ] **Code-sign the exe**: unsigned downloads trigger Windows SmartScreen warnings

## Ideas
### Rules and data
- [ ] Rule for % change since the previous close (for example "MU down 5% today")
- [ ] Moving-average rules: price crossing SMA 50/200, and the golden/death cross
- [ ] Volume spike rule (today's volume compared with its N-day average)
- [ ] Configurable indicator periods and intraday intervals (1h, 15m)
- [ ] Combined conditions (for example RSI < 30 AND price below SMA 200)
- [ ] US market holiday calendar
- [ ] `--stream` mode using yfinance-rs WebSocket ticks, with reconnect and backoff

### Notifications
- [ ] Native Telegram, Discord and Slack channels (each needs its own payload format)
- [ ] Custom toast app ID so toasts say "TickWatch" instead of "Windows PowerShell"
- [ ] `${ENV_VAR}` expansion in config values, but only if someone asks (for example to keep secrets out of shared configs)

### Distribution and runtime
- [ ] winget and/or Scoop manifest
- [ ] Linux/Raspberry Pi build without toasts (behind a feature flag), for alerts that keep running while the PC is off
- [ ] `tokio` `current_thread` runtime: 1–2 threads instead of about 21 (cosmetic)

## Known limitations
- Yahoo Finance's API is unofficial: it can break, rate-limit or return delayed quotes
- Alerts only run while the PC is on and awake
- On the first run, any rule that is already true fires immediately
- RSI and MACD values can differ slightly from other charting tools, because of how the moving averages are started
