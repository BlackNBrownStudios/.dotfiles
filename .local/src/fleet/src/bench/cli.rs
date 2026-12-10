//! `fleet-bench store <op> ...`: the readers core.sh calls (its `bench_store`) until the verbs that
//! call them are ported. Not a user verb. A call the op does not know exits EX_USAGE; a store the
//! op cannot read exits 1 with nothing printed, as the jq it replaced failed.
//!
//! - `outcomes-newest --dir DIR [--rows FILE]`: the newest outcome line of each session in
//!   `DIR/*/*.jsonl`, one a line, sorted by session id; with `--rows`, only the sessions the JSON
//!   values in FILE name.
//! - `board-json --cache DIR --oldest N --now EPOCH`: board's report over the files board_reads wrote
//!   in DIR, as `jq` prints it.
//! - `board-table --oldest N` and `board-vs --before FILE`: that report, read on stdin, as text.
//! - `board-tree --feed FILE --items FILE --now EPOCH`: every open row of both lanes as epic trees.
//! - The red routes (routes.rs), each taking the settings routes.sh passes (`--routes --watches
//!   --state --skills --system-skills --alert-watch --notes --key-ere --reserved-ere`):
//!   `watch-row W`, `watch-fault W`, `watch-title W SINCE`,
//!   `triage-route` (rows on stdin), `triage-lookup KEY...`, `triage-coverage --agents DIR`; and
//!   with none of them, `watch-key TITLE` and `triage-owned-closed --pairs LINES` (the feed on stdin).
//! - `finding-limits --defaults JSON --overrides JSON`: the defaults with each override that is a number over them.
//! - `finding-facts --now EPOCH --every S --prom FILE --merges FILE --progress FILE`: the facts the
//!   rules read, from the three snapshots, merge_rows' text and the progress samples.
//! - `finding-rows --limits JSON --required JSON`: the rows firing over the facts on stdin.
//! - `finding-stamp --now EPOCH --limits JSON --prior FILE`: the rows on stdin with their episodes.
//! - `finding-blind --scope S --source S --conclusion S`: one unstamped blind row.
//! - `findings-open --now EPOCH --limits JSON --store FILE --pass FILE`: the open findings.
//! - `loop-episodes --now EPOCH --since EPOCH --limits JSON --findings FILE --responses FILE`.
//! - `health-rows --parts FILE --tags FILE`: each part joined to the watches that probe it.
//! - sample.sh's readers, each over the progress, estimates and scores files (a missing estimates
//!   or scores file reads as empty, a missing progress one fails), one JSON line a value: `new-estimates --now EPOCH --default-min M --basis-min N
//!   --cal-min-n N --cal-lo X --cal-hi X --progress F --estimates F --scores F`, `new-scores
//!   --progress F --estimates F --scores F`, `window-stats --since EPOCH --cap SECS --progress F`
//!   and `live --progress F --estimates F [--phases]` (latest_live with `--phases`, else live_now).
//! - The textfile lines: `bench-prom --window-h H --vitals SPEC --pipeline F --kpis F --windows F
//!   --requested F --prio F`, `projects-prom` (hub's projects JSON on stdin) and `after-merge-prom
//!   --since EPOCH` (queue items on stdin); `vitals --spec SPEC` prints BENCH_VITALS as JSON.
//! - `review-merged --since EPOCH --cfg JSON --ci FILE --dir DIR [REPO FILE]...`: the merged PRs a
//!   review counts (TSV), from the outcomes in DIR and each sections REPO's PR store in its FILE.
//! - `review-keep-newest --ci FILE`: one line per PR left in FILE, the newest.
//! - `review-row --repo R --number N --session S --cfg JSON --pr FILE --runs FILE --paths FILE`: a
//!   merged PR's pr-ci.jsonl row from its gh view, its run ledger rows and its changed paths.
//! - `review-sections --dir DIR --ci FILE --now EPOCH --days N`: the sections report; on stdin,
//!   `review-sections-table --top N` renders it.
//! - `review-pr-repos`: the repo names of the PRs on stdin; `review-prs --now EPOCH --prs FILE
//!   --items FILE --branches FILE --lim JSON --off FILE` classes them and the idle branches.
//! - The scorecard's sections and the verbs that print one (`scorecard::OPS`): each op's flags are
//!   in `scorecard::show_op`, its inputs the files scorecard.sh gathers.
//!
//! The kpi ops read the rows kpi_json slurped: `--outcomes`, `--ci`, `--canary` and `--tokens`, each a
//! file of JSON values.
//!
//! - `kpi-json <rows> --at EPOCH --counts FILE --limits FILE --live FILE --live-keys LIST
//!   --owner-keys LIST --counted-keys LIST`: kpi_json's object, as `jq` prints it, from the ledger
//!   counts, the thresholds and the live KPIs, each a JSON object in its file.
//! - `kpi-table --days N`: that object, read on stdin, as kpi's table.
//! - `kpi-trend <rows> <churn> --at EPOCH --days N`: one compact row a day, each ending in the
//!   churn KPIs as of that day's end.
//! - `kpi-effect <rows> --at EPOCH --compare EPOCH --days N --now EPOCH --flat X --ref TEXT
//!   [--text]`: effect's JSON, compact, or with `--text` its table.
//!
//! The finding ops print one compact JSON value a line, as `jq -c`.
//!
//! `<churn>` is `--events FILE`, agent-runtime's chain events (inflow_events), and `--merges FILE`,
//! the dotfiles merge dates; `--no-events` or `--no-merges` says that input could not be read, which
//! leaves its KPIs null.
//!
//! - `kpi-live <churn> --at EPOCH --comms FILE --judge FILE --owners FILE --parity FILE --close FILE
//!   --asks FILE [--no-asks] --starts FILE --calls FILE --pool FILE`: kpi_live's object, compact.
//!   comms, judge, owners, parity and close are what those readers printed, asks `agent-ask list --all`'s
//!   lines, starts the SessionStart log, calls calls.jsonl, pool the 7d then the 28d
//!   VictoriaMetrics answer (nothing with no pool knob).
//! - `startup --now EPOCH --limits FILE --starts FILE [--json|--check]`: startup's line, or its
//!   JSON; `--check` exits 1 past the threshold, 2 stale or blind.
//! - `churn <churn> --now EPOCH --days N --run-days K [--json|--check]`: churn's table, or its rows;
//!   `--check` prints the days and exits 1 when filed exceeded closed K complete days running.
//!
//! The queue ops read `agent-queue stats` on stdin.
//!
//! - `queue-stats`: the answers that have both tables, compact; exits 1 with none, or with output
//!   that is not JSON.
//! - `queue-line --days N` and `queue-section --days N`: the one-line sentence, and the scorecard's
//!   section after its note.
//! - `requests-first --since EPOCH`: the epoch the done items are read from, the items on stdin.
//! - `requests --items FILE [--state FILE] --etas FILE --since EPOCH [--json]`: the human's
//!   requests, as text or, with `--json`, compact. `--items` holds the live then the done items,
//!   `--state` the fleet state document (none: no sessions), `--etas` the cell of each target.
//!
//! The flow ops read the session samples (`--rows`, a file of progress rows, as progress_cat
//! prints them):
//!
//! - `flow --rows FILE --from EPOCH --to EPOCH [--hourly] [--text]`: phases in against phases out
//!   over the window, compact JSON (`hourly` only with `--hourly`), or with `--text` flow's lines.
//! - `vs --rows FILE --baseline FILE --now EPOCH [--text]`: the frozen forecast in FILE against
//!   what the fleet did since, compact JSON or with `--text` its lines.
//! - `forecast-scores --rows FILE --todo FILE --now EPOCH --horizon HOURS`: one compact score a
//!   line for each frozen forecast in FILE that resolved.
//!
//! - `pipeline-json --now EPOCH --registry FILE --limits FILE --profile P --intake-dir DIR
//!   --intake-tail N [--ingest FILE] [--conf-dir DIR] [--stopped FILE] [--items FILE] [--done FILE]
//!   [--feed FILE] [--record FILE] [--verdicts FILE] [--headroom FILE] [--passes FILE]
//!   [--low-water N] [--holder HOST]`: chain.sh's pipeline snapshot, compact, over the reads it
//!   gathered; a source with no flag is one it could not read, so its numbers are null. Exits 1
//!   when the stage registry cannot be read.
//!
//! The chain ops read what chain.sh gathered:
//!
//! - `row-last --ingest FILE --actions A|B`: `{"<from>:<id>": <epoch of its newest event>}`, compact,
//!   over the record's events of those actions (literal words); `{}` when the record cannot be read.
//! - `orphan-held --dir DIR --now EPOCH --gap SECS --grace SECS --rows JSON [--wait SECS] [--count]`:
//!   the rows of the JSON array first seen orphaned `grace` or more before now, one a line, or with
//!   `--count` how many, from `DIR/chain.orphans.tsv`; with `--wait` the file is rewritten to hold just
//!   these rows, under its lock, waiting that long for it. Exits 1 when it cannot be.
//! - `chain-notes --days N --lead-days N --ingest-path FILE [--orphans FILE] [--behind TEXT]
//!   [--oldest FILE] [--links FILE] [--plans-old FILE] [--loose FILE] [--prio FILE] [--release FILE]
//!   [--held TEXT] [--lead FILE] [--stats FILE]`: the lines under the chain table; a source with no
//!   flag is one that could not be read.

use super::{
    board, churn, findings, flow, kpi, live, notes, orphans, outcomes, pipeline, prom, queue,
    requests, review, routes, sample, startup,
};
use crate::call::Call;
use crate::json;
use std::io::{Read, Write};
use std::path::Path;

pub use crate::call::EX_USAGE;

pub(super) enum Fail {
    Usage(String),
    Read(String),
}

impl From<String> for Fail {
    fn from(e: String) -> Self {
        Fail::Usage(e)
    }
}

/// Refuses a word, or a flag outside `known` (a free function: `Call`'s methods are one namespace
/// across every tool's cli).
pub(super) fn flags_only(c: &Call, known: &[&str]) -> Result<(), String> {
    if let Some(w) = c.words.first() {
        return Err(format!("{}: no word {w}", c.op));
    }
    known_flags(c, known)
}

/// Refuses a flag outside `known`.
fn known_flags(c: &Call, known: &[&str]) -> Result<(), String> {
    match c.flags.iter().find(|(k, _)| !known.contains(&k.as_str())) {
        Some((k, _)) => Err(format!("{}: no flag {k}", c.op)),
        None => Ok(()),
    }
}

pub(super) fn need<'a>(c: &'a Call, flag: &str) -> Result<&'a str, String> {
    c.flag(flag).ok_or_else(|| format!("{} needs {flag}", c.op))
}

pub(super) fn whole<T: std::str::FromStr>(c: &Call, flag: &str) -> Result<T, String> {
    need(c, flag)?
        .parse()
        .map_err(|_| format!("{}: {flag} is a whole number", c.op))
}

/// The one JSON value on stdin (a board report).
fn stdin_value() -> Result<json::Value, Fail> {
    json::stream(&text_of(None)?)
        .next()
        .and_then(Result::ok)
        .map(|(v, _)| v)
        .ok_or_else(|| Fail::Read("stdin holds no JSON".into()))
}

/// Every JSON value on stdin, failing on one that does not parse.
fn stdin_values() -> Result<Vec<json::Value>, Fail> {
    board::values_in(&text_of(None)?, "stdin").map_err(Fail::Read)
}

fn real(c: &Call, flag: &str) -> Result<f64, String> {
    need(c, flag)?
        .parse()
        .map_err(|_| format!("{}: {flag} is a number", c.op))
}

/// The JSON values of the file a flag names; none when it does not exist.
fn rows_at(c: &Call, flag: &str) -> Result<Vec<json::Value>, Fail> {
    sample::rows(Path::new(need(c, flag)?)).map_err(Fail::Read)
}

pub(super) fn first_at(c: &Call, flag: &str) -> Result<json::Value, Fail> {
    board::first(Path::new(need(c, flag)?)).map_err(Fail::Read)
}

/// A flag's value parsed as JSON (`--argjson`).
fn json_flag(c: &Call, flag: &str) -> Result<json::Value, Fail> {
    json::parse(need(c, flag)?).ok_or_else(|| Fail::Usage(format!("{}: {flag} is no JSON", c.op)))
}

/// The rows of `--ci`; a missing file holds none, as pr-ci.jsonl before its first row.
fn ci_rows(c: &Call) -> Result<Vec<json::Value>, Fail> {
    if !Path::new(need(c, "--ci")?).exists() {
        return Ok(Vec::new());
    }
    values_of(c, "--ci")
}

/// The newest outcome line of each session under `--dir` (only those in `only`), by session id.
fn newest_rows(
    c: &Call,
    only: Option<&std::collections::BTreeSet<String>>,
) -> Result<std::collections::BTreeMap<String, String>, Fail> {
    let files = outcomes::files(Path::new(need(c, "--dir")?)).map_err(Fail::Read)?;
    outcomes::newest(&files, only).map_err(Fail::Read)
}

/// The newest outcome row of each session under `--dir`, by session id.
fn newest_outcomes(c: &Call) -> Result<Vec<json::Value>, Fail> {
    newest_rows(c, None)?
        .values()
        .map(|t| {
            json::parse(t).ok_or_else(|| Fail::Read(format!("an outcome row is no JSON: {t}")))
        })
        .collect()
}

/// The settings every routes op but watch-key and triage-owned-closed reads.
const ROUTE_FLAGS: [&str; 9] = [
    "--routes",
    "--watches",
    "--state",
    "--skills",
    "--system-skills",
    "--alert-watch",
    "--notes",
    "--key-ere",
    "--reserved-ere",
];

/// A routes op's settings and its words, exactly `n` of them (any number for `None`); `extra` are
/// the op's own flags.
fn routes_ctx<'a>(
    c: &'a Call,
    n: Option<usize>,
    extra: &[&str],
) -> Result<(routes::Ctx, &'a [String]), String> {
    let known: Vec<&str> = ROUTE_FLAGS.iter().chain(extra).copied().collect();
    if let Some((k, _)) = c.flags.iter().find(|(k, _)| !known.contains(&k.as_str())) {
        return Err(format!("{}: no flag {k}", c.op));
    }
    if let Some(n) = n.filter(|&n| n != c.words.len()) {
        return Err(format!("{} takes {n} words", c.op));
    }
    let ctx = routes::Ctx::new(
        need(c, "--routes")?,
        need(c, "--watches")?,
        need(c, "--state")?,
        need(c, "--skills")?,
        whole(c, "--system-skills")?,
        need(c, "--alert-watch")?,
        need(c, "--notes")?,
        need(c, "--key-ere")?,
        need(c, "--reserved-ere")?,
    );
    Ok((ctx, &c.words))
}

/// A line of text, or nothing for none.
fn line(text: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!("{text}\n")
    }
}

pub(super) fn print(text: &str) -> Result<(), Fail> {
    let mut out = std::io::stdout().lock();
    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .map_err(|e| Fail::Read(format!("stdout: {e}")))
}

fn dispatch(c: &Call) -> Result<i32, Fail> {
    match c.op.as_str() {
        "outcomes-newest" => {
            flags_only(c, &["--dir", "--rows"])?;
            let only = match c.flag("--rows") {
                Some(f) => Some(outcomes::ids(Path::new(f)).map_err(Fail::Read)?),
                None => None,
            };
            let rows = newest_rows(c, only.as_ref())?;
            let mut out = std::io::BufWriter::new(std::io::stdout().lock());
            for text in rows.values() {
                let _ = out.write_all(text.as_bytes());
                let _ = out.write_all(b"\n");
            }
        }
        "board-json" => {
            flags_only(c, &["--cache", "--oldest", "--now"])?;
            let (oldest, t) = (whole::<usize>(c, "--oldest")?, whole::<i64>(c, "--now")?);
            let reads = board::Reads::load(Path::new(need(c, "--cache")?)).map_err(Fail::Read)?;
            let r = board::report(&reads, t, oldest).map_err(Fail::Read)?;
            print(&(r.to_pretty() + "\n"))?;
        }
        "board-table" => {
            flags_only(c, &["--oldest"])?;
            let oldest = whole::<usize>(c, "--oldest")?;
            print(&board::table(&stdin_value()?, oldest))?;
        }
        "board-vs" => {
            flags_only(c, &["--before"])?;
            let before = first_at(c, "--before")?;
            print(&board::vs(&before, &stdin_value()?))?;
        }
        "board-tree" => {
            flags_only(c, &["--feed", "--items", "--now"])?;
            let t = whole::<i64>(c, "--now")?;
            print(&board::tree(
                &first_at(c, "--feed")?,
                &first_at(c, "--items")?,
                t,
            ))?;
        }
        "finding-limits" => op_limits(c)?,
        "finding-facts" => op_facts(c)?,
        "finding-rows" => op_rows(c)?,
        "finding-stamp" => op_stamp(c)?,
        "finding-blind" => op_blind(c)?,
        "findings-open" => op_open(c)?,
        "loop-episodes" => op_loop(c)?,
        "health-rows" => op_health(c)?,
        _ if sample_op(c)? => {}
        _ if prom_op(c)? => {}
        op if op.starts_with("review-") => review_op(c)?,
        op if op.starts_with("kpi-") => kpi_op(c)?,
        "startup" => return startup_op(c),
        "churn" => return churn_op(c),
        _ if queue_requests_op(c)? || flow_op(c)? || chain_op(c)? || super::scorecard::op(c)? => {}
        _ => return routes_op(c).map(|()| 0),
    }
    Ok(0)
}

/// The red routes ops (routes.rs). stdin is read as text_of reads it, a bad byte as U+FFFD (as
/// the route table and jq read one), so one bad row does not fail the batch.
fn routes_op(c: &Call) -> Result<(), Fail> {
    match c.op.as_str() {
        "watch-row" => {
            let (ctx, w) = routes_ctx(c, Some(1), &[])?;
            print(&line(&ctx.watch_row(&w[0])))?;
        }
        "watch-fault" => {
            let (ctx, w) = routes_ctx(c, Some(1), &[])?;
            print(&ctx.watch_fault(&w[0]))?;
        }
        "watch-title" => {
            let (ctx, w) = routes_ctx(c, Some(2), &[])?;
            print(&line(&ctx.watch_title(&w[0], &w[1])))?;
        }
        "watch-key" => {
            if c.words.len() != 1 || !c.flags.is_empty() {
                return Err(Fail::Usage("watch-key takes one title".into()));
            }
            print(&format!("{}\n", routes::watch_key(&c.words[0])))?;
        }
        "triage-route" => {
            let (mut ctx, _) = routes_ctx(c, Some(0), &[])?;
            let rows = text_of(None)?;
            print(&ctx.triage_route(&rows))?;
        }
        "triage-lookup" => {
            let (mut ctx, keys) = routes_ctx(c, None, &[])?;
            print(&ctx.triage_lookup(keys))?;
        }
        "triage-coverage" => {
            let (mut ctx, _) = routes_ctx(c, Some(0), &["--agents"])?;
            print(&ctx.triage_coverage(need(c, "--agents")?))?;
        }
        "triage-owned-closed" => {
            flags_only(c, &["--pairs"])?;
            let pairs = need(c, "--pairs")?;
            print(&routes::owned_closed(pairs, &text_of(None)?))?;
        }
        op => return Err(Fail::Usage(format!("no op {op}"))),
    }
    Ok(())
}

/// The whole text of stdin, or of the file a flag names.
/// A bad byte reads as U+FFFD, as jq reads it.
fn text_of(path: Option<&str>) -> Result<String, Fail> {
    match path {
        Some(p) => outcomes::read(Path::new(p)).map_err(Fail::Read),
        None => {
            let mut b = Vec::new();
            std::io::stdin()
                .read_to_end(&mut b)
                .map_err(|e| Fail::Read(format!("stdin: {e}")))?;
            Ok(String::from_utf8_lossy(&b).into_owned())
        }
    }
}

/// Every JSON value in the file a flag names.
fn values_of(c: &Call, flag: &str) -> Result<Vec<json::Value>, Fail> {
    board::values(Path::new(need(c, flag)?)).map_err(Fail::Read)
}

fn limits_of(c: &Call) -> Result<findings::Limits, Fail> {
    findings::Limits::parse(need(c, "--limits")?).map_err(Fail::Read)
}

/// One compact value a line.
fn print_lines(vs: &[json::Value]) -> Result<(), Fail> {
    print(&vs.iter().map(|v| v.to_json() + "\n").collect::<String>())
}

/// finding-limits: the defaults with each override that is a number over them.
fn op_limits(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--defaults", "--overrides"])?;
    let json_of = |flag: &str| -> Result<json::Value, Fail> {
        let text = need(c, flag)?;
        json::parse(text).ok_or_else(|| Fail::Read(format!("finding-limits: {flag} is not JSON")))
    };
    let (d, o) = (json_of("--defaults")?, json_of("--overrides")?);
    print_lines(&[findings::limits(&d, &o).map_err(Fail::Read)?])
}

fn op_facts(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--now", "--every", "--prom", "--merges", "--progress"])?;
    let (t, every) = (whole::<i64>(c, "--now")?, whole::<i64>(c, "--every")?);
    let merges = text_of(Some(need(c, "--merges")?))?;
    let (prom, progress) = (
        values_of(c, "--prom")?,
        text_of(Some(need(c, "--progress")?))?,
    );
    // parsed row by row and dropped unless live: a day of samples is tens of thousands of rows
    let rows = json::stream(&progress).map(|r| {
        r.map(|(v, _)| v)
            .map_err(|_| "--progress: not JSON".to_string())
    });
    let f = findings::facts(t, every as f64, prom, &merges, rows).map_err(Fail::Read)?;
    print_lines(&[f])
}

fn op_rows(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--limits", "--required"])?;
    let req = json::parse(need(c, "--required")?)
        .ok_or("finding-rows: --required is not JSON".to_string())?;
    let l = limits_of(c)?;
    print_lines(&findings::rows(&stdin_value()?, &l, &req))
}

fn op_stamp(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--now", "--limits", "--prior"])?;
    let (t, l) = (whole::<i64>(c, "--now")?, limits_of(c)?);
    let prior = values_of(c, "--prior")?;
    let rows = stdin_values()?;
    print_lines(&findings::stamp(rows, &prior, t, &l))
}

fn op_blind(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--scope", "--source", "--conclusion"])?;
    let (scope, source) = (need(c, "--scope")?, need(c, "--source")?);
    print_lines(&[findings::blind(scope, source, need(c, "--conclusion")?)])
}

fn op_open(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--now", "--limits", "--store", "--pass"])?;
    let t = whole::<i64>(c, "--now")?;
    // findings.last as `$((t - ${last:-0}))` read it: missing or no number is never
    let last = std::fs::read_to_string(need(c, "--pass")?).ok();
    let last = last.and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    let store = values_of(c, "--store")?;
    print_lines(&findings::open(&store, t, last, &limits_of(c)?))
}

fn op_loop(c: &Call) -> Result<(), Fail> {
    flags_only(
        c,
        &["--now", "--since", "--limits", "--findings", "--responses"],
    )?;
    let (t, since) = (whole::<i64>(c, "--now")?, whole::<i64>(c, "--since")?);
    let (f, r) = (values_of(c, "--findings")?, values_of(c, "--responses")?);
    let eps = findings::loop_episodes(&f, &r, t, since, &limits_of(c)?).map_err(Fail::Read)?;
    print_lines(&eps)
}

fn op_health(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--parts", "--tags"])?;
    let (parts, tags) = (need(c, "--parts")?, need(c, "--tags")?);
    let (parts, tags) = (text_of(Some(parts))?, text_of(Some(tags))?);
    print(&findings::health_rows(&parts, &tags))
}

/// sample.sh's readers; false for an op that is not one.
fn sample_op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "new-estimates" => {
            flags_only(
                c,
                &[
                    "--now",
                    "--default-min",
                    "--basis-min",
                    "--cal-min-n",
                    "--cal-lo",
                    "--cal-hi",
                    "--progress",
                    "--estimates",
                    "--scores",
                ],
            )?;
            let pace = sample::Pace {
                default_min: real(c, "--default-min")?,
                basis_min: real(c, "--basis-min")?,
            };
            let cal = sample::Cal {
                min_n: real(c, "--cal-min-n")?,
                lo: real(c, "--cal-lo")?,
                hi: real(c, "--cal-hi")?,
            };
            let t = whole::<i64>(c, "--now")?;
            // a missing flag is a usage error before a missing progress file is a read error
            let (e, s) = (rows_at(c, "--estimates")?, rows_at(c, "--scores")?);
            let p = values_of(c, "--progress")?;
            print_lines(&sample::estimates(t, &pace, &cal, &p, &e, &s).map_err(Fail::Read)?)?;
        }
        "new-scores" => {
            flags_only(c, &["--progress", "--estimates", "--scores"])?;
            // a missing flag is a usage error before a missing progress file is a read error
            let (e, s) = (rows_at(c, "--estimates")?, rows_at(c, "--scores")?);
            let p = values_of(c, "--progress")?;
            print_lines(&sample::scores(&p, &e, &s).map_err(Fail::Read)?)?;
        }
        "window-stats" => {
            flags_only(c, &["--since", "--cap", "--progress"])?;
            let (since, cap) = (real(c, "--since")?, real(c, "--cap")?);
            print_lines(
                &sample::window(since, cap, &values_of(c, "--progress")?).map_err(Fail::Read)?,
            )?;
        }
        "live" => {
            flags_only(c, &["--progress", "--estimates", "--phases"])?;
            let e = rows_at(c, "--estimates")?;
            let p = values_of(c, "--progress")?;
            print_lines(&sample::live(&p, &e, c.flag("--phases").is_some()).map_err(Fail::Read)?)?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// The textfile ops; false for an op that is not one.
fn prom_op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "bench-prom" => {
            let f = [
                "--window-h",
                "--vitals",
                "--pipeline",
                "--kpis",
                "--windows",
                "--requested",
                "--prio",
            ];
            flags_only(c, &f)?;
            let (pipeline, kpis) = (first_at(c, "--pipeline")?, first_at(c, "--kpis")?);
            let (windows, requested, prio) = (
                values_of(c, "--windows")?,
                values_of(c, "--requested")?,
                values_of(c, "--prio")?,
            );
            let b = prom::Bench {
                window_h: need(c, "--window-h")?,
                vitals: need(c, "--vitals")?,
                pipeline: &pipeline,
                kpis: &kpis,
                windows: &windows,
                requested: &requested,
                prio: &prio,
            };
            print(&prom::bench(&b).map_err(Fail::Read)?)?;
        }
        "projects-prom" => {
            flags_only(c, &[])?;
            let hub = stdin_value()?;
            let json::Value::Arr(cards) = hub.at("cards") else {
                return Err(Fail::Read("the hub projects hold no cards array".into()));
            };
            print(&prom::projects(cards))?;
        }
        "after-merge-prom" => {
            flags_only(c, &["--since"])?;
            let since = whole::<i64>(c, "--since")?;
            print(&prom::after_merge(&stdin_values()?, since).map_err(Fail::Read)?)?;
        }
        "vitals" => {
            flags_only(c, &["--spec"])?;
            print(&(prom::vitals(need(c, "--spec")?).to_json() + "\n"))?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// review-merged's words: REPO FILE pairs, each repo's PR store read whole.
fn stores(c: &Call) -> Result<Vec<(String, json::Value)>, Fail> {
    if c.words.len() % 2 == 1 {
        return Err(Fail::Usage(format!("{}: a REPO with no FILE", c.op)));
    }
    known_flags(c, &["--since", "--cfg", "--ci", "--dir"])?;
    c.words
        .chunks(2)
        .map(|p| {
            Ok((
                p[0].clone(),
                board::first(Path::new(&p[1])).map_err(Fail::Read)?,
            ))
        })
        .collect()
}

fn review_row(c: &Call) -> Result<String, Fail> {
    flags_only(
        c,
        &[
            "--repo",
            "--number",
            "--session",
            "--cfg",
            "--pr",
            "--runs",
            "--paths",
        ],
    )?;
    let (cfg, paths) = (json_flag(c, "--cfg")?, text_of(Some(need(c, "--paths")?))?);
    let id = review::RowIn {
        repo: need(c, "--repo")?,
        number: json_flag(c, "--number")?,
        session: need(c, "--session")?,
        cfg: &cfg,
        paths: &paths,
    };
    let pr = first_at(c, "--pr")?;
    let runs = first_at(c, "--runs")?;
    Ok(review::row(&pr, &runs, &id).map_err(Fail::Read)?.to_json() + "\n")
}

fn review_prs(c: &Call) -> Result<String, Fail> {
    flags_only(
        c,
        &["--now", "--prs", "--items", "--branches", "--lim", "--off"],
    )?;
    let t = whole::<i64>(c, "--now")?;
    let off = text_of(Some(need(c, "--off")?))?;
    let r = review::PrsIn {
        prs: values_of(c, "--prs")?,
        items: values_of(c, "--items")?,
        branches: values_of(c, "--branches")?,
        lim: json_flag(c, "--lim")?,
        off: off
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect(),
    };
    Ok(review::prs(t, &r).map_err(Fail::Read)?.to_json() + "\n")
}

/// The review ops: lib/review.sh's jq, its gh, Forgejo and ledger reads left to it.
fn review_op(c: &Call) -> Result<(), Fail> {
    let text = match c.op.as_str() {
        "review-merged" => {
            let s = stores(c)?;
            let (since, cfg) = (whole::<i64>(c, "--since")?, json_flag(c, "--cfg")?);
            let (outs, ci) = (newest_outcomes(c)?, ci_rows(c)?);
            review::merged(since, &cfg, &s, &outs, &ci).map_err(Fail::Read)?
        }
        "review-keep-newest" => {
            flags_only(c, &["--ci"])?;
            review::keep_newest(Path::new(need(c, "--ci")?)).map_err(Fail::Read)?;
            String::new()
        }
        "review-row" => review_row(c)?,
        "review-sections" => {
            flags_only(c, &["--dir", "--ci", "--now", "--days"])?;
            let (t, days) = (whole::<i64>(c, "--now")?, whole::<i64>(c, "--days")?);
            let (outs, ci) = (newest_outcomes(c)?, ci_rows(c)?);
            review::sections(&outs, &ci, t, days)
                .map_err(Fail::Read)?
                .to_json()
                + "\n"
        }
        "review-sections-table" => {
            flags_only(c, &["--top"])?;
            let top = whole::<i64>(c, "--top")?;
            review::sections_table(&stdin_value()?, top)
        }
        "review-pr-repos" => {
            flags_only(c, &[])?;
            let names = review::pr_repos(&stdin_values()?).map_err(Fail::Read)?;
            names.iter().map(|n| format!("{n}\n")).collect()
        }
        "review-prs" => review_prs(c)?,
        op => return Err(Fail::Usage(format!("no op {op}"))),
    };
    print(&text)
}

const ROWS: [&str; 4] = ["--outcomes", "--ci", "--canary", "--tokens"];

/// The kpi ops' rows, after refusing any flag but those and `known`.
fn kpi_rows(c: &Call, known: &[&str]) -> Result<kpi::Rows, Fail> {
    flags_only(c, &[&ROWS[..], known].concat())?;
    let [o, ci, k, tk] = ROWS.map(|f| need(c, f).map(Path::new));
    kpi::Rows::load(o?, ci?, k?, tk?).map_err(Fail::Read)
}

/// kpi-json: the windows graded against the live object, the thresholds and the counted-now keys.
fn kpi_json(c: &Call) -> Result<(), Fail> {
    let keys = ["--live-keys", "--owner-keys", "--counted-keys"];
    let files = ["--counts", "--limits", "--live"];
    flags_only(c, &[&ROWS[..], &files, &keys, &["--at"]].concat())?;
    let t = whole(c, "--at")?;
    let [live_keys, owner_keys, counted_keys] = keys.map(|k| need(c, k).map(String::from));
    let (live_keys, owner_keys, counted_keys) = (live_keys?, owner_keys?, counted_keys?);
    let [counts, limits, live] = files.map(|f| first_at(c, f));
    let g = kpi::Grade {
        live: live?,
        limits: limits?,
        counts: counts?,
        live_keys,
        owner_keys,
        counted_keys,
    };
    let rows = kpi_rows(c, &[&files[..], &keys, &["--at"]].concat())?;
    print(&(kpi::report(&rows, t, &g).to_pretty() + "\n"))
}

/// kpi-effect: one KPI before and after a reference time, as JSON or, with `--text`, a line.
fn kpi_effect(c: &Call) -> Result<(), Fail> {
    let known = [
        "--at",
        "--compare",
        "--days",
        "--now",
        "--flat",
        "--ref",
        "--text",
    ];
    let rows = kpi_rows(c, &known)?;
    let e = kpi::Effect {
        reference: need(c, "--ref")?.into(),
        at: whole(c, "--at")?,
        compare: whole(c, "--compare")?,
        days: whole(c, "--days")?,
        now: whole(c, "--now")?,
        flat: real(c, "--flat")?,
    };
    let r = e.report(&rows);
    let text = match c.flag("--text") {
        Some(_) => kpi::effect_text(&r),
        None => r.to_json() + "\n",
    };
    print(&text)
}

const CHURN: [&str; 4] = ["--events", "--merges", "--no-events", "--no-merges"];

/// A file's text, or `None` when its `--no-` switch says its reader failed.
fn text_flag(c: &Call, flag: &str) -> Result<Option<String>, Fail> {
    if c.flag(&format!("--no-{}", &flag[2..])).is_some() {
        return Ok(None);
    }
    let text = outcomes::read(Path::new(need(c, flag)?)).map_err(Fail::Read)?;
    Ok(Some(text))
}

/// The churn record over the `<churn>` flags; `None` with `--no-events`, or where churn_rows' jq
/// failed on the events.
fn churn_in(c: &Call) -> Result<Option<churn::Churn>, Fail> {
    if c.flag("--no-events").is_some() {
        return Ok(None);
    }
    let Ok(ev) = board::values(Path::new(need(c, "--events")?)) else {
        return Ok(None);
    };
    let merges = text_flag(c, "--merges")?.and_then(|t| churn::merges(&t));
    Ok(churn::rows(&ev, merges))
}

/// The objects a reader printed before its output stopped parsing.
fn objects_flag(c: &Call, flag: &str) -> Result<Vec<json::Value>, Fail> {
    let p = live::prefix(Path::new(need(c, flag)?));
    Ok(p.into_iter()
        .filter(|v| matches!(v, json::Value::Obj(_)))
        .collect())
}

/// kpi-live: kpi_live's object over what its readers gathered.
fn kpi_live(c: &Call) -> Result<(), Fail> {
    let files = [
        "--comms", "--judge", "--owners", "--parity", "--asks", "--starts", "--calls", "--pool",
        "--close",
    ];
    flags_only(c, &[&files[..], &CHURN, &["--at", "--no-asks"]].concat())?;
    let t = whole(c, "--at")?;
    // sandbox_kpi reads no calls from an empty file, nor from one jq cannot read whole
    let calls = Path::new(need(c, "--calls")?);
    let calls = (std::fs::metadata(calls).is_ok_and(|m| m.len() > 0))
        .then(|| board::values(calls).ok())
        .flatten();
    let i = live::Inputs {
        comms: objects_flag(c, "--comms")?,
        judge: objects_flag(c, "--judge")?,
        asks: text_flag(c, "--asks")?,
        starts: objects_flag(c, "--starts")?,
        calls,
        pool: board::values(Path::new(need(c, "--pool")?)).ok(),
        close: objects_flag(c, "--close")?,
        churn: churn_in(c)?,
        owners: objects_flag(c, "--owners")?,
        parity: objects_flag(c, "--parity")?,
    };
    print(&(live::report(&i, t).to_json() + "\n"))
}

/// startup: its line, or with `--json` its JSON; `--check` exits on its status.
fn startup_op(c: &Call) -> Result<i32, Fail> {
    flags_only(c, &["--now", "--limits", "--starts", "--json", "--check"])?;
    let t = whole(c, "--now")?;
    let lim = first_at(c, "--limits")?;
    let j = startup::report(&objects_flag(c, "--starts")?, &lim, t)
        .ok_or_else(|| Fail::Read("startup: a limit or an MCP name is not one jq reads".into()))?;
    if c.flag("--json").is_some() {
        print(&(j.to_json() + "\n"))?;
        return Ok(0);
    }
    match startup::text(&j) {
        Some(line) => print(&line)?,
        None => eprintln!("fleet-bench startup: a hook phase has no p50, so there is no line"),
    }
    Ok(if c.flag("--check").is_some() {
        startup::code(&j)
    } else {
        0
    })
}

/// churn: its table, or with `--json` its rows; `--check` prints only a trip, and exits 1 on one.
fn churn_op(c: &Call) -> Result<i32, Fail> {
    flags_only(
        c,
        &[
            &CHURN[..],
            &["--now", "--days", "--run-days", "--json", "--check"],
        ]
        .concat(),
    )?;
    let (t, days, k) = (
        whole::<i64>(c, "--now")?,
        whole::<i64>(c, "--days")?,
        whole::<usize>(c, "--run-days")?,
    );
    let check = c.flag("--check").is_some();
    let Some(ch) = churn_in(c)? else {
        eprintln!("churn: the chain event log cannot be read");
        return Ok(if check { 2 } else { 1 });
    };
    let rows = churn::table_rows(&ch, t, days);
    if check {
        return match churn::check(&rows, k) {
            None => Ok(0),
            Some(trip) => print(&trip).map(|()| 1),
        };
    }
    let out = match c.flag("--json") {
        Some(_) => rows.iter().map(|r| r.to_json() + "\n").collect(),
        None => churn::table(&rows),
    };
    print(&out).map(|()| 0)
}

fn kpi_op(c: &Call) -> Result<(), Fail> {
    match c.op.as_str() {
        "kpi-json" => kpi_json(c),
        "kpi-table" => {
            flags_only(c, &["--days"])?;
            let days = whole::<i64>(c, "--days")?;
            print(&kpi::table(&stdin_value()?, days))
        }
        "kpi-trend" => {
            let rows = kpi_rows(c, &[&CHURN[..], &["--at", "--days"]].concat())?;
            let (t, days) = (whole(c, "--at")?, whole(c, "--days")?);
            let ch = churn_in(c)?;
            let out: String = (kpi::trend(&rows, t, days, |at| churn::kpis(ch.as_ref(), at, 7))
                .iter())
            .map(|r| r.to_json() + "\n")
            .collect();
            print(&out)
        }
        "kpi-live" => kpi_live(c),
        "kpi-effect" => kpi_effect(c),
        op => Err(Fail::Usage(format!("no op {op}"))),
    }
}

/// The queue ops over `agent-queue stats`.
fn queue_op(c: &Call) -> Result<(), Fail> {
    if c.op == "queue-stats" {
        flags_only(c, &[])?;
        // the one answer agent-queue stats gives: queue-line and queue-section read one value too
        let all = stdin_values()?;
        let Some(stats) = all.iter().find(|v| queue::is_stats(v)) else {
            return Err(Fail::Read("no stats with both tables".into()));
        };
        return print(&(stats.to_json() + "\n"));
    }
    flags_only(c, &["--days"])?;
    let days =
        json::parse(need(c, "--days")?).ok_or_else(|| format!("{}: --days is a number", c.op))?;
    let s = stdin_value()?;
    let text = match c.op.as_str() {
        "queue-line" => queue::line(&s, &days).map(|l| l + "\n"),
        "queue-section" => queue::section(&s, &days),
        op => return Err(Fail::Usage(format!("no op {op}"))),
    };
    print(&text.map_err(Fail::Read)?)
}

/// The queue and requests ops; false for an op that is neither.
fn queue_requests_op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "queue-stats" | "queue-line" | "queue-section" => queue_op(c)?,
        "requests-first" => requests_first(c)?,
        "requests" => requests_op(c)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// requests-first: T, or the oldest queued time of an urgent item that waits on another.
fn requests_first(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--since"])?;
    let since = whole::<i64>(c, "--since")?;
    let first = requests::done_from(&stdin_values()?, since).map_err(Fail::Read)?;
    print(&format!("{first}\n"))
}

/// The state document's session rows as `.sessions // []` leaves them to `.[]`.
fn sessions_of(state: &json::Value) -> Option<Vec<json::Value>> {
    if !matches!(state, json::Value::Obj(_)) {
        return None;
    }
    match state.or("sessions", &json::Value::Arr(Vec::new())) {
        json::Value::Arr(a) => Some(a.clone()),
        json::Value::Obj(kv) => Some(kv.iter().map(|(_, v)| v.clone()).collect()),
        _ => None,
    }
}

/// requests: the rows, as text or JSON.
fn requests_op(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--items", "--state", "--etas", "--since", "--json"])?;
    let since = whole::<i64>(c, "--since")?;
    let items = board::values(Path::new(need(c, "--items")?)).map_err(Fail::Read)?;
    let etas = first_at(c, "--etas")?;
    // no state file: no sessions; one jq cannot read leaves none to join, which fails a live request
    let sessions = match c.flag("--state") {
        None => Some(Vec::new()),
        Some(f) => board::values(Path::new(f))
            .ok()
            .and_then(|v| v.into_iter().next())
            .and_then(|s| sessions_of(&s)),
    };
    let r = requests::Reads {
        items: &items,
        sessions: sessions.as_deref(),
        etas: &etas,
        since,
    };
    let rows = requests::report(&r).map_err(Fail::Read)?;
    match c.flag("--json") {
        Some(_) => print(&(rows.to_json() + "\n")),
        None => print(&requests::text(&rows).map_err(Fail::Read)?),
    }
}

/// A finite number of at least 0, as `--argjson` took it (it refused nan and inf).
fn number(c: &Call, flag: &str) -> Result<f64, String> {
    need(c, flag)?
        .parse()
        .ok()
        .filter(|x: &f64| x.is_finite() && *x >= 0.0)
        .ok_or_else(|| format!("{}: {flag} is a number of at least 0", c.op))
}

/// `v` as compact JSON, or as its text with --text.
fn render(c: &Call, v: &json::Value, text: fn(&json::Value) -> String) -> Result<(), Fail> {
    print(&match c.flag("--text") {
        Some(_) => text(v),
        None => v.to_json() + "\n",
    })
}

/// The flow ops (flow.rs) and pipeline-json (pipeline/); false for an op that is none of them.
fn flow_op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "flow" => flow_cmd(c)?,
        "vs" => vs_cmd(c)?,
        "forecast-scores" => scores_cmd(c)?,
        "pipeline-json" => pipeline_cmd(c)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// The chain ops (orphans.rs, notes.rs); false for an op that is none of them.
fn chain_op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "row-last" => row_last_cmd(c)?,
        "orphan-held" => orphan_cmd(c)?,
        "chain-notes" => notes_cmd(c)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// flow: what came in and went out between --from and --to over the samples in --rows.
fn flow_cmd(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--rows", "--from", "--to", "--hourly", "--text"])?;
    let (a, b) = (whole::<i64>(c, "--from")?, whole::<i64>(c, "--to")?);
    let rows = values_of(c, "--rows")?;
    let mut f = flow::flow(&flow::Log::new(&rows), a as f64, b as f64);
    if c.flag("--hourly").is_none() {
        f.retain(|(k, _)| k != "hourly");
    }
    render(c, &json::Value::Obj(f), flow::flow_text)
}

/// vs: the --baseline forecast against the samples in --rows at --now.
fn vs_cmd(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--rows", "--baseline", "--now", "--text"])?;
    let t = whole::<i64>(c, "--now")?;
    let b = first_at(c, "--baseline")?;
    let rows = values_of(c, "--rows")?;
    let v = flow::vs(&flow::Log::new(&rows), &b, t as f64).map_err(Fail::Read)?;
    render(c, &v, flow::vs_text)
}

/// forecast-scores: one line per baseline in --todo that resolves at --now.
fn scores_cmd(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--rows", "--todo", "--now", "--horizon"])?;
    let (t, hz) = (whole::<i64>(c, "--now")?, number(c, "--horizon")?);
    let todo = values_of(c, "--todo")?;
    let rows = values_of(c, "--rows")?;
    let log = flow::Log::new(&rows);
    let mut out = String::new();
    for b in &todo {
        if let Some(s) = flow::forecast_score(&log, b, t as f64, hz).map_err(Fail::Read)? {
            out += &(s.to_json() + "\n");
        }
    }
    print(&out)
}

/// pipeline-json: the pipeline snapshot over the sources chain.sh gathered.
fn pipeline_cmd(c: &Call) -> Result<(), Fail> {
    const OPTIONAL: [&str; 13] = [
        "--ingest",
        "--conf-dir",
        "--stopped",
        "--items",
        "--done",
        "--feed",
        "--record",
        "--verdicts",
        "--headroom",
        "--passes",
        "--low-water",
        "--holder",
        "--intake-dir",
    ];
    let required = [
        "--now",
        "--registry",
        "--limits",
        "--profile",
        "--intake-tail",
    ];
    flags_only(c, &[&OPTIONAL[..], &required].concat())?;
    let path = |f: &str| c.flag(f).map(Path::new);
    let low_water = match c.flag("--low-water") {
        Some(_) => Some(whole::<f64>(c, "--low-water")?),
        None => None,
    };
    let src = pipeline::Sources {
        t: whole(c, "--now")?,
        registry: Path::new(need(c, "--registry")?),
        limits: Path::new(need(c, "--limits")?),
        profile: need(c, "--profile")?,
        ingest: path("--ingest"),
        conf_dir: path("--conf-dir"),
        intake_dir: c.flag("--intake-dir"),
        intake_tail: whole(c, "--intake-tail")?,
        stopped: path("--stopped"),
        items: path("--items"),
        done: path("--done"),
        feed: path("--feed"),
        record: path("--record"),
        verdicts: path("--verdicts"),
        headroom: path("--headroom"),
        passes: path("--passes"),
        low_water,
        holder: c.flag("--holder").unwrap_or(""),
    };
    print(&(pipeline::json(&src).map_err(Fail::Read)?.to_json() + "\n"))
}

/// row-last: each row's newest event of the actions, over the ingest record.
fn row_last_cmd(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--ingest", "--actions"])?;
    let actions: Vec<&str> = need(c, "--actions")?.split('|').collect();
    print(&(orphans::row_last(Path::new(need(c, "--ingest")?), &actions) + "\n"))
}

/// orphan-held: the orphaned rows held past the reap's grace, and the sightings file behind them.
fn orphan_cmd(c: &Call) -> Result<(), Fail> {
    flags_only(
        c,
        &[
            "--dir", "--now", "--gap", "--grace", "--rows", "--wait", "--count",
        ],
    )?;
    let rows = json::parse(need(c, "--rows")?)
        .ok_or_else(|| "orphan-held: --rows is a JSON array".to_string())?;
    if !matches!(rows, json::Value::Arr(_)) {
        return Err("orphan-held: --rows is a JSON array".to_string().into());
    }
    let rows: Option<Vec<String>> = rows
        .items()
        .iter()
        .map(|r| r.as_str().map(String::from))
        .collect();
    let rows = rows.ok_or_else(|| "orphan-held: --rows holds strings".to_string())?;
    let s = orphans::Sight {
        dir: Path::new(need(c, "--dir")?),
        now: whole(c, "--now")?,
        gap: whole(c, "--gap")?,
        grace: whole(c, "--grace")?,
    };
    let wait = match c.flag("--wait") {
        Some(_) => Some(whole::<u64>(c, "--wait")?),
        None => None,
    };
    let held = orphans::held(&s, &rows, wait).map_err(Fail::Read)?;
    if c.flag("--count").is_some() {
        return print(&format!("{}\n", held.len()));
    }
    print(&held.iter().map(|r| format!("{r}\n")).collect::<String>())
}

/// chain-notes: the lines under the chain table, over the sources chain.sh gathered.
fn notes_cmd(c: &Call) -> Result<(), Fail> {
    const KNOWN: [&str; 14] = [
        "--days",
        "--lead-days",
        "--ingest-path",
        "--orphans",
        "--behind",
        "--oldest",
        "--links",
        "--plans-old",
        "--loose",
        "--prio",
        "--release",
        "--held",
        "--lead",
        "--stats",
    ];
    flags_only(c, &KNOWN)?;
    let text = |f: &str| c.flag(f).and_then(|p| std::fs::read(p).ok());
    let text = |f: &str| text(f).map(|b| String::from_utf8_lossy(&b).into_owned());
    let value = |f: &str| text(f).and_then(|t| json::parse(t.trim()));
    let orphans = text("--orphans");
    let (held_note, loose) = (text("--plans-old"), text("--loose"));
    let loose = loose.and_then(|t| {
        json::stream(&t)
            .map(|r| r.map(|(v, _)| v))
            .collect::<Result<Vec<_>, _>>()
            .ok()
    });
    let n = notes::Notes {
        orphans: orphans.as_deref(),
        behind: c.flag("--behind").unwrap_or(""),
        oldest: value("--oldest"),
        links: value("--links"),
        plans_old: held_note.as_deref().unwrap_or(""),
        loose,
        prio: value("--prio"),
        release: value("--release"),
        held: c.flag("--held").unwrap_or(""),
        lead: value("--lead"),
        stats: value("--stats"),
        ingest: need(c, "--ingest-path")?,
        days: need(c, "--days")?,
        lead_days: need(c, "--lead-days")?,
    };
    print(&notes::lines(&n))
}

const SWITCHES: [&str; 9] = [
    "--phases",
    "--hourly",
    "--text",
    "--json",
    "--check",
    "--no-asks",
    "--no-events",
    "--no-merges",
    "--count",
];

pub fn run(args: &[String]) -> i32 {
    match Call::parse(args, &SWITCHES)
        .map_err(Fail::Usage)
        .and_then(|c| dispatch(&c))
    {
        Ok(code) => code,
        Err(Fail::Usage(e)) => {
            eprintln!("fleet-bench: store: {e}");
            EX_USAGE
        }
        Err(Fail::Read(e)) => {
            eprintln!("fleet-bench: store: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn run_args(a: &[&str]) -> i32 {
        run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_routes_op_without_its_settings_or_words_is_a_usage_error() {
        assert_eq!(run_args(&["watch-key"]), EX_USAGE, "needs a title");
        assert_eq!(run_args(&["watch-key", "a", "--x", "1"]), EX_USAGE);
        assert_eq!(
            run_args(&["watch-row", "w"]),
            EX_USAGE,
            "needs the settings"
        );
        assert_eq!(
            run_args(&["triage-owned-closed"]),
            EX_USAGE,
            "needs --pairs"
        );
        let mut all: Vec<&str> = vec!["watch-row"];
        for f in ROUTE_FLAGS {
            all.extend([f, "1"]);
        }
        assert_eq!(run_args(&all), EX_USAGE, "watch-row takes one word");
        all.push("w");
        assert_eq!(run_args(&all), 0, "a watch with no manifest has no row");
        all.extend(["--agents", "/d"]);
        assert_eq!(run_args(&all), EX_USAGE, "watch-row has no --agents");
    }

    #[test]
    fn a_call_the_op_does_not_know_is_a_usage_error() {
        assert_eq!(run_args(&[]), EX_USAGE);
        assert_eq!(run_args(&["nope"]), EX_USAGE);
        assert_eq!(run_args(&["outcomes-newest"]), EX_USAGE, "needs --dir");
        assert_eq!(run_args(&["outcomes-newest", "--dir"]), EX_USAGE);
        assert_eq!(
            run_args(&["outcomes-newest", "--dir", "/d", "--keep", "."]),
            EX_USAGE
        );
        assert_eq!(run_args(&["outcomes-newest", "x", "--dir", "/d"]), EX_USAGE);
        assert_eq!(
            run_args(&["board-json", "--cache", "/d", "--now", "1"]),
            EX_USAGE,
            "needs --oldest"
        );
        assert_eq!(
            run_args(&["board-json", "--cache", "/d", "--oldest", "x", "--now", "1"]),
            EX_USAGE
        );
        assert_eq!(
            run_args(&["board-tree", "--feed", "/f", "--items", "/i"]),
            EX_USAGE,
            "needs --now"
        );
        assert_eq!(run_args(&["board-vs"]), EX_USAGE);
        assert_eq!(run_args(&["new-scores", "--progress", "/p"]), EX_USAGE);
        assert_eq!(
            run_args(&[
                "window-stats",
                "--since",
                "x",
                "--cap",
                "1",
                "--progress",
                "/p"
            ]),
            EX_USAGE
        );
        assert_eq!(run_args(&["vitals"]), EX_USAGE);
        assert_eq!(run_args(&["after-merge-prom", "--since", "1.5"]), EX_USAGE);
        assert_eq!(run_args(&["kpi-nope"]), EX_USAGE);
        assert_eq!(
            run_args(&["kpi-trend", "--at", "1", "--days", "2"]),
            EX_USAGE,
            "needs the rows"
        );
        assert_eq!(run_args(&["kpi-table"]), EX_USAGE, "needs --days");
        assert_eq!(run_args(&["queue-line"]), EX_USAGE, "needs --days");
        assert_eq!(run_args(&["queue-section", "--days", "x"]), EX_USAGE);
        assert_eq!(run_args(&["queue-stats", "--days", "7"]), EX_USAGE);
        assert_eq!(run_args(&["requests-first"]), EX_USAGE, "needs --since");
        assert_eq!(
            run_args(&["requests", "--since", "1"]),
            EX_USAGE,
            "needs --items"
        );
    }

    #[test]
    fn a_missing_store_reads_empty_and_a_missing_input_exits_1() {
        let none = ["--progress", "/dev/null", "--estimates", "/no/such"];
        assert_eq!(run_args(&[&["live", "--phases"][..], &none].concat()), 0);
        assert_eq!(
            run_args(&[&["new-scores", "--scores", "/no/such"][..], &none].concat()),
            0
        );
        let lost = ["--progress", "/no/such", "--estimates", "/dev/null"];
        assert_eq!(run_args(&[&["live"][..], &lost].concat()), 1);
        let f = [
            "--window-h",
            "24",
            "--vitals",
            "",
            "--pipeline",
            "/no/such",
            "--kpis",
            "/no/such",
        ];
        let rows = [
            "--windows",
            "/no/such",
            "--requested",
            "/no/such",
            "--prio",
            "/no/such",
        ];
        assert_eq!(run_args(&[&["bench-prom"][..], &f, &rows].concat()), 1);
    }

    #[test]
    fn a_review_op_without_its_flags_is_a_usage_error() {
        assert_eq!(run_args(&["review-nope"]), EX_USAGE);
        assert_eq!(
            run_args(&["review-merged", "--since", "1", "o/s"]),
            EX_USAGE,
            "a REPO with no FILE"
        );
        assert_eq!(run_args(&["review-merged", "--keep", "1"]), EX_USAGE);
        assert_eq!(
            run_args(&["review-merged", "--since", "x", "--cfg", "{}"]),
            EX_USAGE
        );
        assert_eq!(run_args(&["review-row", "--repo", "o/s"]), EX_USAGE);
        assert_eq!(
            run_args(&["review-sections-table"]),
            EX_USAGE,
            "needs --top"
        );
        assert_eq!(
            run_args(&["review-keep-newest", "x", "--ci", "/f"]),
            EX_USAGE
        );
        assert_eq!(
            run_args(&["review-prs", "--now", "1", "--lim", "{"]),
            EX_USAGE
        );
    }

    /// A scratch dir with an empty file and a file that is not JSON, and their paths.
    fn kpi_scratch(name: &str) -> (Scratch, String, String) {
        let s = Scratch::new(name);
        write(&s.0.join("empty"), "");
        write(&s.0.join("bad"), "{");
        let path = |f: &str| s.0.join(f).display().to_string();
        let (e, b) = (path("empty"), path("bad"));
        (s, e, b)
    }

    /// A kpi op over `outcomes` and empty CI, canary and token rows, plus `more`.
    fn kpi_call(op: &str, outcomes: &str, empty: &str, more: &[&str]) -> i32 {
        let rows = ["--ci", empty, "--canary", empty, "--tokens", empty];
        let mut a = vec![op, "--outcomes", outcomes];
        a.extend_from_slice(&rows);
        a.extend_from_slice(more);
        run_args(&a)
    }

    #[test]
    fn kpi_trend_and_effect_read_their_rows_and_refuse_a_flag_they_do_not_know() {
        let (_s, e, b) = kpi_scratch("bench-cli-kpi-trend");
        let call = |op: &str, o: &str, more: &[&str]| kpi_call(op, o, &e, more);
        let window = ["--at", "1765000000", "--days", "2", "--no-events"];
        assert_eq!(call("kpi-trend", &e, &window), 0);
        assert_eq!(call("kpi-trend", &b, &window), 1, "not JSON");
        let extra = ["--at", "1", "--days", "2", "--live", "{}"];
        assert_eq!(call("kpi-trend", &e, &extra), EX_USAGE);
        let mut more = vec!["--at", "1765000000", "--compare", "1763790400"];
        more.extend(["--days", "14", "--now", "1765000000", "--flat", "0.1"]);
        more.extend(["--ref", "x", "--text"]);
        assert_eq!(call("kpi-effect", &e, &more), 0);
        more[9] = "lots";
        assert_eq!(
            call("kpi-effect", &e, &more),
            EX_USAGE,
            "--flat is a number"
        );
    }

    #[test]
    fn requests_and_startup_read_their_json_from_files_an_empty_one_reads_null() {
        let (s, e, _) = kpi_scratch("bench-cli-requests-files");
        write(&s.0.join("etas"), "{\"a\":\"1h\"}\n");
        let etas = s.0.join("etas").display().to_string();
        for f in [&e, &etas] {
            let args = ["requests", "--items", &e, "--etas", f, "--since", "1"];
            assert_eq!(run_args(&args), 0, "{f}");
        }
        let a = ["startup", "--now", "1", "--limits", &etas, "--starts", &e];
        assert_eq!(run_args(&a), 0);
    }

    #[test]
    fn kpi_json_needs_its_key_lists_and_reads_its_inputs_as_json_files() {
        let (s, e, b) = kpi_scratch("bench-cli-kpi-json");
        write(&s.0.join("obj"), "{\"a_max\":1}\n");
        let obj = s.0.join("obj").display().to_string();
        let keys = [
            "--live-keys",
            "a",
            "--owner-keys",
            "b",
            "--counted-keys",
            "c",
        ];
        let mut grade = vec!["--at", "1765000000", "--counts", &e];
        grade.extend(["--limits", &obj, "--live", &e]);
        let full = [&grade[..], &keys].concat();
        assert_eq!(kpi_call("kpi-json", &e, &e, &full), 0);
        assert_eq!(
            kpi_call("kpi-json", &e, &e, &grade),
            EX_USAGE,
            "needs the key lists"
        );
        grade[5] = &b;
        let full = [&grade[..], &keys].concat();
        assert_eq!(
            kpi_call("kpi-json", &e, &e, &full),
            1,
            "--limits is not JSON"
        );
    }

    #[test]
    fn the_flow_ops_need_their_flags_and_fail_on_rows_or_a_baseline_they_cannot_read() {
        let (s, empty, bad) = kpi_scratch("bench-cli-flow");
        write(&s.0.join("base"), r#"{"made_epoch":1,"schedule":[]}"#);
        let base = s.0.join("base").display().to_string();
        let flow = |rows: &str, more: &[&str]| {
            let mut a = vec!["flow", "--rows", rows, "--from", "1", "--to", "2"];
            a.extend_from_slice(more);
            run_args(&a)
        };
        assert_eq!(flow(&empty, &[]), 0);
        assert_eq!(flow(&empty, &["--hourly", "--text"]), 0);
        assert_eq!(flow(&bad, &[]), 1, "rows that are not JSON");
        assert_eq!(flow(&empty, &["--keep", "x"]), EX_USAGE);
        assert_eq!(
            run_args(&["flow", "--rows", &empty, "--to", "2"]),
            EX_USAGE,
            "needs --from"
        );
        assert_eq!(
            run_args(&["vs", "--rows", &empty, "--now", "2"]),
            EX_USAGE,
            "needs --baseline"
        );
        assert_eq!(
            run_args(&[
                "vs",
                "--rows",
                &empty,
                "--baseline",
                &base,
                "--now",
                "2",
                "--text"
            ]),
            0
        );
        assert_eq!(
            run_args(&["vs", "--rows", &empty, "--baseline", &empty, "--now", "2"]),
            1,
            "a null baseline has no made_epoch"
        );
        let scores = |hz: &str| {
            run_args(&[
                "forecast-scores",
                "--rows",
                &empty,
                "--todo",
                &base,
                "--now",
                "2",
                "--horizon",
                hz,
            ])
        };
        assert_eq!(scores("0.5"), 0);
        assert_eq!(scores("x"), EX_USAGE);
        for bad in ["nan", "inf", "-1"] {
            assert_eq!(scores(bad), EX_USAGE, "a horizon of {bad}");
        }
    }

    #[test]
    fn an_empty_store_prints_nothing_and_a_bad_one_exits_1() {
        assert_eq!(run_args(&["outcomes-newest", "--dir", "/no/such/dir"]), 0);
        let s = Scratch::new("bench-cli");
        write(&s.0.join("p/1.jsonl"), "{\"session_id\":\n");
        let d = s.0.display().to_string();
        assert_eq!(run_args(&["outcomes-newest", "--dir", &d]), 1);
        write(&s.0.join("p/1.jsonl"), "{}\n");
        let rows = s.0.join("rows").display().to_string();
        assert_eq!(
            run_args(&["outcomes-newest", "--dir", &d, "--rows", &rows]),
            1,
            "no rows file"
        );
        write(&s.0.join("rows"), "");
        assert_eq!(
            run_args(&["outcomes-newest", "--dir", &d, "--rows", &rows]),
            0
        );
    }

    #[test]
    fn a_finding_op_without_its_flags_is_a_usage_error_and_a_bad_file_exits_1() {
        assert_eq!(run_args(&["finding-blind", "--scope", "s"]), EX_USAGE);
        assert_eq!(run_args(&["finding-rows", "--required", "[]"]), EX_USAGE);
        assert_eq!(run_args(&["finding-stamp", "--now", "x"]), EX_USAGE);
        assert_eq!(
            run_args(&["findings-open", "--now", "1", "--extra", "1"]),
            EX_USAGE
        );
        assert_eq!(run_args(&["loop-episodes", "--now", "1"]), EX_USAGE);
        assert_eq!(run_args(&["health-rows", "--parts", "/p"]), EX_USAGE);
        let s = Scratch::new("bench-cli-findings");
        write(&s.0.join("bad.jsonl"), "{\"epoch\":\n");
        let bad = s.0.join("bad.jsonl").display().to_string();
        let lim = r#"{"finding_clear_min":60}"#;
        assert_eq!(
            run_args(&[
                "findings-open",
                "--now",
                "1",
                "--limits",
                lim,
                "--store",
                &bad,
                "--pass",
                &bad
            ]),
            1,
            "a limits object short of a bar"
        );
        let missing = s.0.join("none").display().to_string();
        assert_eq!(
            run_args(&["health-rows", "--parts", &missing, "--tags", &missing]),
            1
        );
        assert_eq!(
            run_args(&[
                "finding-blind",
                "--scope",
                "s",
                "--source",
                "x",
                "--conclusion",
                "c"
            ]),
            0
        );
    }
}
