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
//! `<churn>` is `--events FILE`, agent-runtime's chain events (inflow_events), `--cap FILE`, the
//! board's daily cap counts, and `--merges FILE`, the dotfiles merge dates; `--no-events`,
//! `--no-cap` or `--no-merges` says that input could not be read, which leaves its KPIs null.
//!
//! - `kpi-live <churn> --at EPOCH --comms FILE --judge FILE --owners FILE --parity FILE --asks FILE
//!   [--no-asks] --starts FILE --calls FILE --pool FILE`: kpi_live's object, compact. comms,
//!   judge, owners and parity are what those readers printed, asks `agent-ask list --all`'s
//!   lines, starts the SessionStart log, calls calls.jsonl, pool the 7d then the 28d
//!   VictoriaMetrics answer (nothing with no pool knob).
//! - `startup --now EPOCH --limits FILE --starts FILE [--json|--check]`: startup's line, or its
//!   JSON; `--check` exits 1 past the threshold, 2 stale or blind.
//! - `churn <churn> --now EPOCH --days N --run-days K [--json|--check]`: churn's table, or its rows;
//!   `--check` prints the days and exits 1 when filed exceeded closed K complete days running.
//! - `source-attr --now EPOCH --days N --step MIN --sources FILE --pts FILE --first FILE --usd FILE
//!   --holds FILE --harnesses FILE --outcomes-dir DIR --items FILE`: source_attr's object, compact.
//!   Each of the five reads takes a `--no-` switch (`--no-sources`, `--no-pts`, `--no-first`,
//!   `--no-usd`, `--no-holds`) for one that failed; a source list that did not read leaves the rest
//!   null.
//! - `sources-brief`: that object, read on stdin, without its per-session map; exit 1 when the
//!   sources were unreadable. `sources-table`: the same, as the table.
//! - `sizes --now EPOCH --days N --bands-days N --min N --items FILE --roadmap-cmd CMD
//!   [--json|--check]`: the size table, or its JSON; `--check` prints the band row and exits 1 when
//!   inverted, 2 when it is unreadable. The roadmaps are asked of CMD, once for each project the
//!   items' `row:` names.

use super::{board, churn, kpi, live, outcomes, sizes, sources, startup};
use crate::call::Call;
use crate::json;
use std::io::{Read, Write};
use std::path::Path;

pub use crate::call::EX_USAGE;

enum Fail {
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
fn flags_only(c: &Call, known: &[&str]) -> Result<(), String> {
    if let Some(w) = c.words.first() {
        return Err(format!("{}: no word {w}", c.op));
    }
    match c.flags.iter().find(|(k, _)| !known.contains(&k.as_str())) {
        Some((k, _)) => Err(format!("{}: no flag {k}", c.op)),
        None => Ok(()),
    }
}

fn need<'a>(c: &'a Call, flag: &str) -> Result<&'a str, String> {
    c.flag(flag).ok_or_else(|| format!("{} needs {flag}", c.op))
}

fn whole<T: std::str::FromStr>(c: &Call, flag: &str) -> Result<T, String> {
    need(c, flag)?
        .parse()
        .map_err(|_| format!("{}: {flag} is a whole number", c.op))
}

/// The one JSON value on stdin (a board report).
fn stdin_value() -> Result<json::Value, Fail> {
    let mut s = String::new();
    std::io::stdin()
        .read_to_string(&mut s)
        .map_err(|e| Fail::Read(format!("stdin: {e}")))?;
    json::stream(&s)
        .next()
        .and_then(Result::ok)
        .map(|(v, _)| v)
        .ok_or_else(|| Fail::Read("stdin holds no JSON".into()))
}

fn print(text: &str) -> Result<(), Fail> {
    let mut out = std::io::stdout().lock();
    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .map_err(|e| Fail::Read(format!("stdout: {e}")))
}

fn dispatch(c: &Call) -> Result<i32, Fail> {
    match c.op.as_str() {
        "outcomes-newest" => {
            flags_only(c, &["--dir", "--rows"])?;
            let dir = c
                .flag("--dir")
                .ok_or_else(|| "outcomes-newest needs --dir".to_string())?;
            let only = match c.flag("--rows") {
                Some(f) => Some(outcomes::ids(Path::new(f)).map_err(Fail::Read)?),
                None => None,
            };
            let files = outcomes::files(Path::new(dir)).map_err(Fail::Read)?;
            let rows = outcomes::newest(&files, only.as_ref()).map_err(Fail::Read)?;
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
            let before = board::first(Path::new(need(c, "--before")?)).map_err(Fail::Read)?;
            print(&board::vs(&before, &stdin_value()?))?;
        }
        "board-tree" => {
            flags_only(c, &["--feed", "--items", "--now"])?;
            let t = whole::<i64>(c, "--now")?;
            let feed = board::first(Path::new(need(c, "--feed")?)).map_err(Fail::Read)?;
            let items = board::first(Path::new(need(c, "--items")?)).map_err(Fail::Read)?;
            print(&board::tree(&feed, &items, t))?;
        }
        op if op.starts_with("kpi-") => kpi_op(c)?,
        "startup" => return startup_op(c),
        "churn" => return churn_op(c),
        "source-attr" => source_attr_op(c)?,
        "sources-brief" => return sources_brief(c),
        "sources-table" => {
            flags_only(c, &[])?;
            print(&sources::table(&stdin_value()?).map_err(Fail::Read)?)?;
        }
        "sizes" => return sizes_op(c),
        op => return Err(Fail::Usage(format!("no op {op}"))),
    }
    Ok(0)
}

const ROWS: [&str; 4] = ["--outcomes", "--ci", "--canary", "--tokens"];

/// The kpi ops' rows, after refusing any flag but those and `known`.
fn kpi_rows(c: &Call, known: &[&str]) -> Result<kpi::Rows, Fail> {
    flags_only(c, &[&ROWS[..], known].concat())?;
    let [o, ci, k, tk] = ROWS.map(|f| need(c, f).map(Path::new));
    kpi::Rows::load(o?, ci?, k?, tk?).map_err(Fail::Read)
}

/// The first JSON value of the file a flag names (a value too big for one argv entry).
fn json_flag(c: &Call, flag: &str) -> Result<json::Value, Fail> {
    board::first(Path::new(need(c, flag)?)).map_err(Fail::Read)
}

/// kpi-json: the windows graded against the live object, the thresholds and the counted-now keys.
fn kpi_json(c: &Call) -> Result<(), Fail> {
    let keys = ["--live-keys", "--owner-keys", "--counted-keys"];
    let files = ["--counts", "--limits", "--live"];
    flags_only(c, &[&ROWS[..], &files, &keys, &["--at"]].concat())?;
    let t = whole(c, "--at")?;
    let [live_keys, owner_keys, counted_keys] = keys.map(|k| need(c, k).map(String::from));
    let (live_keys, owner_keys, counted_keys) = (live_keys?, owner_keys?, counted_keys?);
    let [counts, limits, live] = files.map(|f| json_flag(c, f));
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
        flat: (need(c, "--flat")?.parse::<f64>())
            .map_err(|_| format!("{}: --flat is a number", c.op))?,
    };
    let r = e.report(&rows);
    let text = match c.flag("--text") {
        Some(_) => kpi::effect_text(&r),
        None => r.to_json() + "\n",
    };
    print(&text)
}

const CHURN: [&str; 6] = [
    "--events",
    "--cap",
    "--merges",
    "--no-events",
    "--no-cap",
    "--no-merges",
];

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
    let cap = text_flag(c, "--cap")?.and_then(|t| churn::cap(&t));
    let merges = text_flag(c, "--merges")?.and_then(|t| churn::merges(&t));
    Ok(churn::rows(&ev, merges, cap))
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
    let lim = json_flag(c, "--limits")?;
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

/// source-attr: the sources, what each spent and which landed on it, over what bash gathered.
fn source_attr_op(c: &Call) -> Result<(), Fail> {
    let reads = ["--sources", "--pts", "--first", "--usd", "--holds"];
    let mut known = vec![
        "--now",
        "--days",
        "--step",
        "--harnesses",
        "--outcomes-dir",
        "--items",
    ];
    known.extend(reads);
    known.extend([
        "--no-sources",
        "--no-pts",
        "--no-first",
        "--no-usd",
        "--no-holds",
    ]);
    flags_only(c, &known)?;
    let [rows, pts, first, usd, holds] = reads.map(|f| text_flag(c, f));
    let rows = rows?.and_then(|t| sources::arrays(&t));
    let [pts, first, usd, holds] =
        [pts, first, usd, holds].map(|t| t.map(|t| t.and_then(|t| sources::object(&t))));
    // the outcome store the jq read through outcomes_newest: a store it could not read left none
    let outcomes = outcomes::files(Path::new(need(c, "--outcomes-dir")?))
        .and_then(|f| outcomes::newest(&f, None))
        .unwrap_or_default();
    let i = sources::Inputs {
        now: whole(c, "--now")?,
        days: whole(c, "--days")?,
        step: whole(c, "--step")?,
        holds: if rows.is_some() { holds? } else { None },
        rows,
        pts: pts?,
        first: first?,
        usd: usd?,
        harnesses: sources::harnesses(Path::new(need(c, "--harnesses")?)),
        outcomes,
        items: board::values(Path::new(need(c, "--items")?)).map_err(Fail::Read)?,
    };
    print(&(sources::report(&i).map_err(Fail::Read)?.to_json() + "\n"))
}

/// sources-brief: source_attr without its sessions; exit 1, printing nothing, when the sources were
/// unreadable.
fn sources_brief(c: &Call) -> Result<i32, Fail> {
    flags_only(c, &[])?;
    match sources::brief(&stdin_value()?) {
        Some(j) => print(&(j.to_json() + "\n")).map(|()| 0),
        None => Ok(1),
    }
}

/// sizes: the table, or with `--json` the object; `--check` prints the band row and exits on its status.
fn sizes_op(c: &Call) -> Result<i32, Fail> {
    flags_only(
        c,
        &[
            "--now",
            "--days",
            "--bands-days",
            "--min",
            "--items",
            "--roadmap-cmd",
            "--json",
            "--check",
        ],
    )?;
    let check = c.flag("--check").is_some();
    let items = match board::values(Path::new(need(c, "--items")?)) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("fleet-bench: store: sizes: the done queue items are unreadable ({e})");
            return Ok(if check { 2 } else { 1 });
        }
    };
    let rows = sizes::fetch(need(c, "--roadmap-cmd")?, &items);
    let i = sizes::Inputs {
        now: whole(c, "--now")?,
        days: whole(c, "--days")?,
        bdays: whole(c, "--bands-days")?,
        min: whole(c, "--min")?,
        items,
        rows,
    };
    let j = match sizes::report(&i) {
        Ok(j) => j,
        Err(e) => {
            eprintln!("fleet-bench: store: sizes: {e}");
            return Ok(if check { 2 } else { 1 });
        }
    };
    if check {
        print(&sizes::bands_line(&j))?;
        return Ok(sizes::code(&j));
    }
    if c.flag("--json").is_some() {
        print(&(j.to_json() + "\n"))?;
    } else {
        print(&sizes::tables(&j))?;
    }
    Ok(0)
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

const SWITCHES: [&str; 12] = [
    "--text",
    "--json",
    "--check",
    "--no-asks",
    "--no-events",
    "--no-cap",
    "--no-merges",
    "--no-sources",
    "--no-pts",
    "--no-first",
    "--no-usd",
    "--no-holds",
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
        assert_eq!(run_args(&["kpi-nope"]), EX_USAGE);
        assert_eq!(
            run_args(&["kpi-trend", "--at", "1", "--days", "2"]),
            EX_USAGE,
            "needs the rows"
        );
        assert_eq!(run_args(&["kpi-table"]), EX_USAGE, "needs --days");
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
    fn the_source_attr_op_refuses_what_it_does_not_know_and_fails_with_nothing_printed() {
        let s = Scratch::new("bench-cli-sources");
        let (items, out) = (
            s.0.join("items").display().to_string(),
            s.0.join("o").display().to_string(),
        );
        write(&s.0.join("items"), "");
        let base = [
            "source-attr",
            "--now",
            "1800000000",
            "--days",
            "28",
            "--step",
            "15",
            "--harnesses",
            "/no/such",
            "--outcomes-dir",
            &out,
            "--items",
            &items,
        ];
        let reads = [
            "--no-sources",
            "--no-pts",
            "--no-first",
            "--no-usd",
            "--no-holds",
        ];
        assert_eq!(
            run_args(&[&base[..], &reads].concat()),
            0,
            "nothing read is still an object"
        );
        assert_eq!(run_args(&base), EX_USAGE, "no --sources file");
        assert_eq!(
            run_args(&[&base[..], &reads, &["--bogus", "x"]].concat()),
            EX_USAGE
        );
        write(&s.0.join("items"), "{");
        assert_eq!(
            run_args(&[&base[..], &reads].concat()),
            1,
            "items that are not JSON"
        );
        assert_eq!(run_args(&["sources-brief", "x"]), EX_USAGE);
    }

    #[test]
    fn the_sizes_op_fails_on_unreadable_items_and_trips_only_on_a_bad_band() {
        let s = Scratch::new("bench-cli-sizes");
        let items = s.0.join("items").display().to_string();
        write(&s.0.join("items"), "{");
        let sizes = |more: &[&str]| {
            let a = [
                "sizes",
                "--now",
                "1800000000",
                "--days",
                "28",
                "--bands-days",
                "7",
                "--min",
                "2",
            ];
            run_args(&[&a[..], &["--roadmap-cmd", "true", "--items", &items], more].concat())
        };
        assert_eq!(sizes(&[]), 1, "the items are unreadable");
        assert_eq!(sizes(&["--check"]), 2);
        write(&s.0.join("items"), "");
        assert_eq!(sizes(&[]), 0);
        assert_eq!(sizes(&["--json"]), 0);
        assert_eq!(
            sizes(&["--check"]),
            0,
            "no items leaves every band thin, which is not a trip"
        );
        assert_eq!(sizes(&["--bogus"]), EX_USAGE);
    }
}
