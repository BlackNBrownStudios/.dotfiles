# fleet-triage: acting on the numbers

`fleet-triage` (a Rust binary, `.local/src/fleet/src/triage/`) is the acting half of fleet-bench: it files board rows and queues fixes, where fleet-bench only counts. It reads every `BENCH_*` and `TRIAGE_*` setting the way fleet-bench does: the environment when set, else the default in `.local/src/fleet/src/bench/native/conf.rs` or `triage/defaults.conf`. Flags: `fleet-triage --help`. `kblab triage run` and `kblab triage list` wrap `triage` and `improve list`.

## improve: one KPI at a time

`fleet-triage improve [--json] | file <kpi> <text> | claim <kpi> <ar-N|item:slug> | list [--json]`

- Bare, it names the KPI furthest past its threshold (by its gap relative to the threshold) that no live claim owns, as `{kpi, value, threshold, bound, last}`, `last` the newest verdict on it; exit 1 when none is past. It never picks `board_days`, `board_open`, `dry_room_h`, `systems_no_skill` or a churn row.
- `file` adds the row `<text> #kpi/<kpi>` with a `check:` detail line (the KPI, its value now, read 14 days after the PR lands) and claims it; exit 3 when its twin is open.
- `claim` records an existing row or queue item as the owner, writing nothing to the board. One row may claim each KPI its lever moves.
- `list` prints the live claims with their age and the 20 newest verdicts. The shepherd's `improve:` due line reads `improve --json` instead.
- The ledger is `~/.agent/bench/effect.jsonl`, append-only, fleet-triage its one writer: a `claim` line and a `verdict` line per subject and KPI. A claim is live while the newest line for its subject and KPI is a claim.

## retro: was the claim right

Run by the Monday briefing. A claim whose row or item closed with a PR `BENCH_EFFECT_DAYS` (14) or more ago gets a verdict: the KPI's 7d value now against the claim's baseline, by the `effect` rule ([kpis](kpis.md)) in the direction the claim's bound gives. The bar in `kpi-thresholds` plays no part, so editing it cannot turn a flat result into a pass.

- `regressed` files one `fix(kpi): revert <pr>, ...` row and claims it.
- `flat` and `unproven` (dropped, dup, cancelled or closed with no PR) end the claim, so `improve` can name the KPI again.
- It also keeps one `guard <hash>:` row per lesson that recurred: its `<!-- sig:... -->` regex matched commands in `BENCH_GUARD_RECUR` (2) sessions after its date, or dream found it again in `BENCH_GUARD_SEEN` (3) sweeps; `#high` at twice that. The row asks for a hook, test or lint, and for the lesson to go once it lands.
- WORKED when it wrote a verdict or a row, NOOP otherwise, FAILED when the ledger, `notes log` or the KPIs are unreadable.

## triage: one row per runtime fault

Every `kblab dispatch run` pass runs `kblab triage run` (`.local/src/fleet/src/dispatch/pass.rs`). `--dry-run` prints the rows and writes nothing; `--route <key>` prints a key's route; `--coverage` lists what no route resolves.

Rows it keeps, one per cause, refreshed in place under `BENCH_UPSERT_LOCK`:

- `fix(runner): <name> is <VERDICT>` for a scheduled runner whose last outcome is FAILED (`#high`) or STALLED (`#low`).
- `fix(unit): <unit> failed` for a failed user unit (`#high`). A unit whose file is gone, or a transient `systemd-run` service, is reset with `systemctl --user reset-failed` instead.
- `check(watch): <name> tripped since <date>` for a Sentinel watch held at TRIP for `TRIAGE_WATCH_AFTER` (30m), or `TRIAGE_WATCH_HIGH_AFTER` (15m) at high or urgent severity.
- `fix(logs): <runner> error <sig>` for a stderr line matching `TRIAGE_ERR_RE` and not `TRIAGE_INFO_RE` that recurs in `BENCH_GUARD_RECUR` runs of the last 24 hours. `<sig>` hashes the line with stamps, paths, slugs, ids and numbers taken out.
- `check(alert): <alertname> <host> firing since <day>` for each alert the aggregate watch `TRIAGE_ALERT_WATCH` (`alertmanager-fleet`) lists. An alert name has one row: each other label it fires on is a symptom line of it, and a label that starts later joins the open row (`family::groups`, `family::joins`). It closes on the third reading in a row without its alert (readings under `TRIAGE_ALERT_SETTLE`, 12m, apart count as one). A blind reading (an alert in `TRIAGE_ALERT_BLIND`, such as `HomeMetricsMissing`) holds every alert row for `TRIAGE_ALERT_BLIND_HOLD` (90m).
- `check(red): <item> is red since <day>` for a `cc:red_now` item red for 6h with no watch or runner here.

A watch or alert row below `#high` goes through the intake gate like any add, so a normal or low one is kept in `improvements.md` and gets no row or item. A `check(watch)` or `check(alert)` row on an `agent`, `alert` or `owned:` route ends `; system <ids>: load fix-red and <skills>`.

## Routes and fix items

`~/.config/agentctl/triage-routes` decides where each key goes; its header defines the routes.

- An `agent` route queues a `red` item with `kblab dispatch promote`; a tripped watch on any route but `human:` queues a `red watch` item. None while a fix for the cause is queued, running or in review, and none during a dispatch hold. The causes of one row share one item, tagged `cause:` for each: one alert name on 16 labels is 16 causes and one item (ar-13569), and a fix for any of them holds the item back, unless it is only waiting on its `proves_at`.
- On an `alert` route, none while the ask the cause's newest item recorded is pending or was answered under `TRIAGE_FIX_DAYS` (7) ago; the pass logs the skip (`triage::asks::stands`).
- A merged fix stands for its cause for `TRIAGE_WATCH_AFTER` after it closed, or until its `proves_at` when the probe reads it later (a CronJob's next run), at most `TRIAGE_PROVES_MAX` (a day) after the close.
- A fix that closed cancelled, failed, or merged with its red still here is retried, tagged `retry:<earlier slugs>`, up to `TRIAGE_FIX_TRIES` (2) per cause. Then one `escalate` item on `TRIAGE_ESCALATE_MODEL` (opus), a fix-red root-cause pass; then one `final` item. After that no more items, and an ask only when the final item named a human-only action (`capability: <key>`), one per family through `--blocker fleet-bench/triage:<family>`.
- A red that came back after 2 closes of its family in `TRIAGE_FIX_DAYS` is a loop: on any route but `alert` or `owned:` it gets one `cause` item on the escalate model, whose brief (dispatch's `brief.rs`) lists every earlier close from `kblab triage run --backs <cause> <epoch> [<watch>]`. While it is open the family queues nothing; if the red is back after it closed, one loop ask goes on the family's blocker.
- An open `check(watch)`, `check(alert)`, `fix(hold)`, `fix(logs)` or `fix(unit)` row nobody works closes itself with a `run:fleet-bench-triage-<date>` proof once a reading says its fault cleared (`src/triage/retire.rs`). A started row a live item holds stays open, but for an alert's whose item no run has started: triage drops the item (`agent-queue drop --as moot --if queued`) and closes the row, so no session opens for a cleared alert.
