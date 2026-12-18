//! `claude-acct store <op> ...`: the core the bash libs call (the entry's `acct_store`) until the
//! verbs that call it are ported. Not a user verb. Every op prints and exits 0, as the bash
//! function it replaced did when it found nothing, but `gateway-get`, which exits 1 when it reads
//! nothing, as its did; EX_USAGE is a call the op does not know.
//!
//! The entry's `acct_store` passes `--proc` (the proc dir) and `--home` to every op, whichever it
//! reads of them; the main account's dir is `--home`'s `.claude`:
//! - `config-dir PID`, `gateway PID`: one process's value, empty for none.
//! - `norm-dir DIR`: DIR as `accounts` spells it.
//! - `email [DIR]`: the address DIR (else home) is logged in as.
//! - `accounts`: `name US dir` a line per account in the accounts file (agent-core's account.rs, the
//!   one reader), dir empty for the main one and `~` made `--home`.
//! - `accounts-file`: that file's path.
//! - `fleet --now N`: the Claude fleet sum of the usage rows on stdin (usage.rs).
//! - The gateway and route probes (route.rs), each told where to read and write by the entry's
//!   `acct_route` flags (`ROUTE_FLAGS`): `source-host NAME` (the host that reads a source, none
//!   for this one), `gateway-get KEYFILE PATH`, `route-refused KEYFILE MODEL`, `route-paced KEYFILE
//!   MODEL SOURCE RUN_USD` (why a route takes no start, empty while it does) and `route-rpd MODEL
//!   RPD` (today's requests on it).
//! - The usage readers (fetch.rs), told the route flags and the settings the entry read by its
//!   `acct_usage` (`USAGE_FLAGS`): `usage [--nospend] [--all] [--only NAMES]` (a usage row per
//!   account, and under `--all` per source, folded onto their parents), `sources` (the sources
//!   file's rows, 11 US-separated fields a line), `alert-ready` (exit 1 when source.ALERT was not
//!   read), `fetch-source NAME` (one source's usage JSON; exit 3 for no such source, 1 unread) and
//!   `session-rate [--nospend] [--source NAME]`.
//! - The report ops (report.rs), each over the usage rows on stdin (a stream or an array) and
//!   `--now N`, and each printing what the bash verb printed: `status`, `fleet-line` and `allowance`
//!   (`--allow TEXT`, or `--src` and `--pct`), `textfile`, `room [--json]` (the pick's dir on stdout,
//!   its sentence on stderr, exit 0, 2 unread, 1 none), `room-source NAME` (one row on stdin, the
//!   route flags, `--kind --key --model --json`; exit as `room`), `check-usage`, `check-pace` and
//!   `check-underuse [SOURCE...]` (`--hours --gap`; exit 1 trips), `cost` (Prometheus's answer on
//!   stdin; exit 2 when it is not one), `model-ids` (a gateway's /v1/models on stdin; exit 1 when it
//!   is not one) and `gateway-snapshot` (teams, keys, sources and routing as four documents on
//!   stdin, `--url --conf --at`; exit 3 for a second page of keys, 1 for an answer not JSON).

use super::core;
use super::fetch::Reader;
use super::lives::Weights;
use super::report::{self, Refused};
use super::route::{self, Probe};
use super::textfile;
use super::usage;
use crate::call::{emit, front, Call};
use crate::json::{self, Value};
use std::io::{Read, Write};
use std::path::Path;

pub use crate::call::EX_USAGE;

/// The flags every call carries, whatever the op reads of them.
const COMMON: [&str; 2] = ["--proc", "--home"];

impl Call {
    /// The value of a flag this op reads; a flag outside `COMMON` is a refused call.
    fn take(&self, name: &str) -> Result<&str, String> {
        if let Some((k, _)) = self
            .flags
            .iter()
            .find(|(k, _)| !COMMON.contains(&k.as_str()))
        {
            return Err(format!("{}: no flag {k}", self.op));
        }
        self.flag(name).ok_or(format!("{} needs {name}", self.op))
    }

    fn words_at_most(&self, n: usize) -> Result<(), String> {
        if self.words.len() > n {
            return Err(format!("{}: too many words", self.op));
        }
        Ok(())
    }
}

/// A pid as `/proc` names one: digits alone, so no word walks out of the proc dir.
fn pid_word(c: &Call) -> Result<&str, String> {
    let p = c.word(0, "a pid")?;
    if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("{}: {p} is not a pid", c.op));
    }
    c.words_at_most(1)?;
    Ok(p)
}

impl Call {
    /// Flags beyond `COMMON` this op reads; any other is a refused call.
    fn flags_in(&self, own: &[&str]) -> Result<(), String> {
        self.refuse_unless(|k| COMMON.contains(&k) || own.contains(&k))
    }

    fn text(&self, name: &str) -> String {
        self.flag(name).unwrap_or("").to_string()
    }

    fn number(&self, name: &str) -> Result<f64, String> {
        let v = self.flag(name).ok_or(format!("{} needs {name}", self.op))?;
        v.trim()
            .parse()
            .map_err(|_| format!("{}: {name} is not a number: {v}", self.op))
    }
}

fn stdin_text() -> String {
    let mut s = String::new();
    let _ = std::io::stdin().read_to_string(&mut s);
    s
}

/// The rows on stdin: a stream of objects, or arrays of them (`jq -s .` output) flattened.
fn stdin_rows() -> Result<Vec<Value>, String> {
    let text = stdin_text();
    let mut rows = Vec::new();
    for v in json::stream(&text) {
        match v.map_err(|at| format!("stdin is not JSON at byte {at}"))?.0 {
            Value::Arr(a) => rows.extend(a),
            other => rows.push(other),
        }
    }
    Ok(rows)
}

/// The flags the route ops read, any of them on any op: the verdict cache dir, its TTL,
/// harnesses.json, the bash lib dir, the sources file, this host's name, and the clock.
const ROUTE_FLAGS: [&str; 7] = [
    "--cache",
    "--harnesses",
    "--lib",
    "--me",
    "--now",
    "--sources",
    "--ttl",
];

impl Call {
    /// The op's words, exactly as many as `what` names.
    fn words_of(&self, what: &[&str]) -> Result<Vec<&str>, String> {
        self.words_at_most(what.len())?;
        what.iter()
            .enumerate()
            .map(|(i, w)| self.word(i, w))
            .collect()
    }

    fn probe(&self) -> Result<Probe, String> {
        Ok(Probe {
            cache: self.need("--cache")?.into(),
            ttl: self.number("--ttl")? as i64,
            harnesses: self.need("--harnesses")?.into(),
            lib: self.need("--lib")?.into(),
            now: self.number("--now")? as i64,
        })
    }
}

/// A route op: its exit code, 1 when `gateway-get` read nothing.
fn route_op(c: &Call) -> Result<i32, String> {
    c.flags_in(&ROUTE_FLAGS)?;
    let out = |s: &str| print!("{s}");
    match c.op.as_str() {
        "source-host" => {
            let w = c.words_of(&["a source name"])?;
            let conf = std::fs::read(c.need("--sources")?).unwrap_or_default();
            let conf = String::from_utf8_lossy(&conf);
            if let Some(h) = route::source_host(&conf, c.need("--me")?, w[0]) {
                emit(h.as_bytes());
            }
        }
        "gateway-get" => {
            let w = c.words_of(&["a key file", "a path"])?;
            match c.probe()?.gateway_get(w[0], w[1]) {
                Some(body) => out(&body),
                None => return Ok(1),
            }
        }
        "route-refused" => {
            let w = c.words_of(&["a key file", "a model"])?;
            out(&c.probe()?.route_refused(w[0], w[1]));
        }
        "route-paced" => {
            let w = c.words_of(&["a key file", "a model", "a source", "a run's dollars"])?;
            out(&c
                .probe()?
                .route_paced(w[0], w[1], w[2], w[3])
                .unwrap_or_default());
        }
        "route-rpd" => {
            let w = c.words_of(&["a model", "an rpd"])?;
            out(&c.probe()?.route_rpd(w[0], w[1]));
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

/// The rows on stdin and the clock a report op reads.
fn rows_at(c: &Call) -> Result<(Vec<Value>, i64), String> {
    Ok((stdin_rows()?, c.number("--now")? as i64))
}

/// The documents on stdin, one JSON value each, none flattened.
fn stdin_docs() -> Result<Vec<Value>, String> {
    let text = stdin_text();
    json::stream(&text)
        .map(|v| {
            v.map(|(v, _)| v)
                .map_err(|at| format!("stdin is not JSON at byte {at}"))
        })
        .collect()
}

/// A report op: its exit code, 1 (or 2, 3) as the bash verb it replaced exited.
fn report_op(c: &Call) -> Result<i32, String> {
    let line = |s: &str| emit(s.as_bytes());
    match c.op.as_str() {
        "allowance" => {
            c.words_at_most(0)?;
            c.flags_in(&["--src", "--pct"])?;
            line(&report::allowance_text(&c.text("--src"), &c.text("--pct")));
        }
        "fleet-line" => {
            c.words_at_most(0)?;
            c.flags_in(&["--now", "--allow"])?;
            let (rows, now) = rows_at(c)?;
            let fleet = usage::fleet(&rows, now, usage::over_factor()?);
            line(&report::fleet_line(&fleet, now, &c.text("--allow")));
        }
        "status" => {
            c.words_at_most(0)?;
            c.flags_in(&["--now", "--allow"])?;
            let (rows, now) = rows_at(c)?;
            let table = report::status_table(&rows, now, usage::over_factor()?, &c.text("--allow"));
            print!("{table}");
        }
        "textfile" => {
            c.words_at_most(0)?;
            c.flags_in(&["--now"])?;
            let (rows, now) = rows_at(c)?;
            let fleet = usage::fleet(&rows, now, usage::over_factor()?);
            print!("{}", textfile::textfile(&rows, &fleet));
        }
        "room" | "room-source" => return room_op(c),
        "check-usage" | "check-pace" | "check-underuse" => return check_op(c),
        "cost" | "model-ids" | "gateway-snapshot" => return read_op(c),
        "usage" | "sources" | "alert-ready" | "fetch-source" | "session-rate" => {
            return usage_op(c)
        }
        _ => return route_op(c),
    }
    Ok(0)
}

/// The flags the usage readers read beyond `ROUTE_FLAGS`: the settings the entry read from
/// pace.conf and the live overrides (its `acct_usage`), then the ops' own.
const USAGE_FLAGS: [&str; 14] = [
    "--slack",
    "--reserve",
    "--session-rate",
    "--claude-rate",
    "--weight-sonnet",
    "--weight-haiku",
    "--active-min",
    "--overrides",
    "--alert",
    "--rate-ttl",
    "--only",
    "--source",
    "--nospend",
    "--all",
];

/// The usage readers (fetch.rs): the rows, the sources file, one source's reading, the session rate.
fn usage_op(c: &Call) -> Result<i32, String> {
    c.refuse_unless(|k| {
        COMMON.contains(&k) || ROUTE_FLAGS.contains(&k) || USAGE_FLAGS.contains(&k)
    })?;
    let probe = c.probe()?;
    let r = Reader {
        probe: &probe,
        sources: c.need("--sources")?.into(),
        me: c.need("--me")?.into(),
        proc: c.need("--proc")?.into(),
        home: c.need("--home")?.into(),
        slack: c.need("--slack")?.into(),
        reserve: c.need("--reserve")?.into(),
        session_rate: c.need("--session-rate")?.into(),
        claude_rate: c.need("--claude-rate")?.into(),
        weights: Weights {
            sonnet: c.number("--weight-sonnet")?,
            haiku: c.number("--weight-haiku")?,
            active_min: c.number("--active-min")? as i64,
        },
        overrides: c.text("--overrides"),
        alert: c.text("--alert"),
        rate_ttl: c.number("--rate-ttl")? as i64,
    };
    let on = |s: &str| c.flag(s).is_some();
    let mut out = std::io::stdout().lock();
    match c.op.as_str() {
        "usage" => {
            c.words_at_most(0)?;
            for row in r.usage(on("--nospend"), on("--all"), &c.text("--only"))? {
                let _ = writeln!(out, "{}", row.to_json());
            }
        }
        "sources" => {
            c.words_at_most(0)?;
            let (rows, warn) = r.source_rows();
            warn.iter().for_each(|w| eprintln!("{w}"));
            for s in rows {
                let _ = writeln!(out, "{}", s.line());
            }
        }
        "alert-ready" => {
            c.words_at_most(0)?;
            let (rows, _) = r.source_rows();
            match super::sources::alert_ready(&r.alert, &r.sources, &rows) {
                Ok(warn) => warn.iter().for_each(|w| eprintln!("{w}")),
                Err(why) => {
                    eprintln!("{why}");
                    return Ok(1);
                }
            }
        }
        "fetch-source" => {
            let w = c.words_of(&["a source name"])?;
            let (rows, _) = r.source_rows();
            let Some(s) = rows.iter().find(|s| s.name == w[0]) else {
                eprintln!("claude-acct: no source '{}' in {}", w[0], r.sources);
                return Ok(3);
            };
            match r.fetch_source(s) {
                Some(t) => {
                    let _ = write!(out, "{t}");
                }
                None => return Ok(1),
            }
        }
        "session-rate" => {
            c.words_at_most(0)?;
            let rate = r.session_rate(on("--nospend"), c.flag("--source"));
            let _ = writeln!(out, "{rate}");
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

/// The room ops: where an automatic start may go, and one source row's room.
fn room_op(c: &Call) -> Result<i32, String> {
    let line = |s: &str| emit(s.as_bytes());
    match c.op.as_str() {
        "room" => {
            c.words_at_most(0)?;
            c.flags_in(&["--now", "--json"])?;
            let (rows, now) = rows_at(c)?;
            let pick = report::pick(&rows, now);
            if c.flag("--json").is_some() {
                let answer = report::room_json(&rows, &pick, now, usage::over_factor()?);
                line(&answer.to_pretty());
            } else if pick.name.is_empty() {
                eprintln!("claude-acct: {}", pick.why);
            } else {
                eprintln!("claude-acct: room on {}", pick.line);
                line(&pick.dir);
            }
            Ok(match (pick.name.is_empty(), pick.unread) {
                (false, _) => 0,
                (true, true) => 2,
                (true, false) => 1,
            })
        }
        "room-source" => {
            let w = c.words_of(&["a source name"])?;
            let own = ["--kind", "--key", "--model", "--json"];
            c.refuse_unless(|k| {
                COMMON.contains(&k) || ROUTE_FLAGS.contains(&k) || own.contains(&k)
            })?;
            let mut row = stdin_rows()?
                .into_iter()
                .next()
                .ok_or("room-source: no row on stdin")?;
            report::room_source(
                &mut row,
                &c.probe()?,
                w[0],
                &c.text("--kind"),
                &c.text("--key"),
                &c.text("--model"),
            );
            if c.flag("--json").is_some() {
                line(&row.to_json());
            } else {
                line(&report::room_sentence(&row));
            }
            Ok(report::room_exit(&row))
        }
        _ => route_op(c),
    }
}

/// The check ops: one verdict and its exit code over the usage rows.
fn check_op(c: &Call) -> Result<i32, String> {
    let line = |s: &str| emit(s.as_bytes());
    match c.op.as_str() {
        "check-usage" => {
            c.words_at_most(0)?;
            c.flags_in(&[])?;
            let (msg, rc) = report::check_usage(&stdin_rows()?);
            line(&msg);
            Ok(rc)
        }
        "check-pace" => {
            c.words_at_most(0)?;
            c.flags_in(&["--now"])?;
            let (rows, now) = rows_at(c)?;
            let (msg, rc) = report::check_pace(&rows, now, usage::over_factor()?);
            line(&msg);
            Ok(rc)
        }
        "check-underuse" => {
            c.flags_in(&["--now", "--hours", "--gap"])?;
            let (rows, now) = rows_at(c)?;
            let (hours, gap) = (c.number("--hours")?, c.number("--gap")?);
            let (msg, rc) = report::check_underuse(&rows, now, hours, gap, &c.words);
            line(&msg);
            Ok(rc)
        }
        _ => route_op(c),
    }
}

/// The ops that read what a bash verb fetched: Prometheus, model ids, the gateway's lists.
fn read_op(c: &Call) -> Result<i32, String> {
    let line = |s: &str| emit(s.as_bytes());
    match c.op.as_str() {
        "cost" => {
            c.words_at_most(0)?;
            c.flags_in(&[])?;
            match report::cost(&stdin_text()) {
                Some(by_session) => line(&by_session.to_json()),
                None => {
                    eprintln!("claude-acct: cost: cannot read Prometheus");
                    return Ok(2);
                }
            }
        }
        "model-ids" => {
            c.words_at_most(0)?;
            c.flags_in(&[])?;
            match report::model_ids(&stdin_text()) {
                Some(ids) => ids.iter().for_each(|id| line(id)),
                None => return Ok(1),
            }
        }
        "gateway-snapshot" => {
            c.words_at_most(0)?;
            c.flags_in(&["--url", "--conf", "--at"])?;
            let docs = stdin_docs()?;
            let [teams, keys, sources, routing] = docs.as_slice() else {
                return Err(
                    "gateway-snapshot: stdin is teams, keys, sources and routing, four documents"
                        .into(),
                );
            };
            let at = c.number("--at")?;
            match report::gateway_snapshot(
                teams,
                keys,
                sources,
                routing,
                &c.text("--url"),
                &c.text("--conf"),
                at,
            ) {
                Ok(snapshot) => line(&snapshot.to_pretty()),
                Err(Refused::MoreKeys) => return Ok(3),
                Err(Refused::NotJson) => return Ok(1),
            }
        }
        _ => return route_op(c),
    }
    Ok(0)
}

fn dispatch(c: &Call) -> Result<i32, String> {
    match c.op.as_str() {
        "config-dir" => {
            let (proc, home) = (c.take("--proc")?, c.take("--home")?);
            emit(core::config_dir_of(Path::new(proc), Path::new(home), pid_word(c)?).as_bytes());
        }
        "gateway" => {
            let proc = c.take("--proc")?;
            emit(core::gateway_of(Path::new(proc), pid_word(c)?).as_bytes());
        }
        "norm-dir" => {
            let home = c.take("--home")?;
            c.words_at_most(1)?;
            let dir = c.words.first().map_or("", |d| d.as_str());
            emit(agent_core::account::norm_dir(dir, Path::new(home)).as_bytes());
        }
        "email" => {
            let home = c.take("--home")?;
            c.words_at_most(1)?;
            let dir = c
                .words
                .first()
                .map(String::as_str)
                .filter(|d| !d.is_empty());
            let f = Path::new(dir.unwrap_or(home)).join(".claude.json");
            emit(core::email_of(&f).as_bytes());
        }
        "accounts" => {
            c.words_at_most(0)?;
            let home = Path::new(c.take("--home")?);
            let text = std::fs::read(agent_core::account::accounts_file()).unwrap_or_default();
            let list = agent_core::account::parse(&String::from_utf8_lossy(&text), home);
            print!("{}", super::accounts::accounts_lines(&list));
        }
        "accounts-file" => {
            c.words_at_most(0)?;
            emit(
                agent_core::account::accounts_file()
                    .as_os_str()
                    .as_encoded_bytes(),
            );
        }
        "fleet" => fleet(c)?,
        _ => return report_op(c),
    }
    Ok(0)
}

fn fleet(c: &Call) -> Result<(), String> {
    c.words_at_most(0)?;
    c.flags_in(&["--now"])?;
    let now = c.number("--now")? as i64;
    let pool = usage::fleet(&stdin_rows()?, now, usage::over_factor()?);
    emit(pool.to_json().as_bytes());
    Ok(())
}

pub fn run(args: &[String]) -> i32 {
    front(
        "claude-acct",
        args,
        &["--json", "--nospend", "--all"],
        dispatch,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_args(a: &[&str]) -> i32 {
        run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_call_the_op_does_not_know_is_a_usage_error() {
        assert_eq!(run_args(&[]), EX_USAGE);
        assert_eq!(run_args(&["nope"]), EX_USAGE);
        assert_eq!(
            run_args(&["gateway", "12", "--proc", "/p", "--tmp", "/m"]),
            EX_USAGE
        );
        assert_eq!(run_args(&["gateway", "12"]), EX_USAGE, "needs --proc");
        assert_eq!(
            run_args(&["gateway", "../x", "--proc", "/p"]),
            EX_USAGE,
            "a pid is digits"
        );
        assert_eq!(
            run_args(&["gateway", "--proc"]),
            EX_USAGE,
            "a flag without its value"
        );
        assert_eq!(run_args(&["norm-dir", "a", "b", "--home", "/h"]), EX_USAGE);
        assert_eq!(run_args(&["accounts"]), EX_USAGE, "needs --home");
        assert_eq!(run_args(&["accounts", "x", "--home", "/h"]), EX_USAGE);
        assert_eq!(run_args(&["accounts-file", "x"]), EX_USAGE);
        assert_eq!(
            run_args(&["route-rpd", "m", "--now", "1"]),
            EX_USAGE,
            "needs its rpd"
        );
        assert_eq!(
            run_args(&["route-rpd", "m", "9", "x", "--now", "1"]),
            EX_USAGE
        );
        assert_eq!(
            run_args(&[
                "source-host",
                "go",
                "--sources",
                "/s",
                "--me",
                "h",
                "--x",
                "1"
            ]),
            EX_USAGE
        );
        assert_eq!(
            run_args(&["source-host", "go", "--sources", "/s"]),
            EX_USAGE,
            "needs --me"
        );
    }

    #[test]
    fn a_route_op_that_reads_nothing_exits_one_only_where_bash_did() {
        let probe = [
            "--cache",
            "/no/such/cache",
            "--ttl",
            "300",
            "--harnesses",
            "/no/such/h.json",
            "--lib",
            "/no/such/lib",
            "--sources",
            "/no/such/sources",
            "--me",
            "h",
            "--now",
            "1",
        ];
        let call = |words: &[&str]| {
            let mut a = words.to_vec();
            a.extend(probe);
            run_args(&a)
        };
        assert_eq!(call(&["source-host", "go"]), 0);
        assert_eq!(call(&["gateway-get", "/no/key", "/key/info"]), 1);
        assert_eq!(call(&["route-rpd", "a\"b", "100"]), 0);
        assert_eq!(call(&["route-paced", "/no/key", "go", "go", "1"]), 0);
    }

    #[test]
    fn a_known_call_exits_zero_even_when_it_finds_nothing() {
        assert_eq!(run_args(&["gateway", "12", "--proc", "/no/such/proc"]), 0);
        assert_eq!(
            run_args(&["config-dir", "12", "--proc", "/no/such", "--home", "/h"]),
            0
        );
        assert_eq!(run_args(&["norm-dir", "/h/.claude/", "--home", "/h"]), 0);
        assert_eq!(run_args(&["norm-dir", "", "--home", "/h"]), 0);
        assert_eq!(run_args(&["email", "--home", "/no/such"]), 0);
        assert_eq!(
            run_args(&["email", "/no/such/dir", "--home", "/no/such"]),
            0
        );
        assert_eq!(run_args(&["accounts", "--home", "/no/such"]), 0);
        assert_eq!(run_args(&["accounts-file", "--proc", "/p"]), 0);
    }

    #[test]
    fn a_report_call_the_op_does_not_take_is_a_usage_error_before_it_reads_stdin() {
        for call in [
            &["status", "extra", "--now", "1"][..],
            &["status", "--bogus", "1", "--now", "1"],
            &["fleet-line", "x", "--now", "1"],
            &["textfile", "--out", "f", "--now", "1"],
            &["room", "x"],
            &["room-source"],
            &["room-source", "a", "b"],
            &["room-source", "a", "--bogus", "1"],
            &["check-usage", "x"],
            &["check-pace", "--hours", "1", "--now", "1"],
            &["check-underuse", "--bogus", "1"],
            &["cost", "7d"],
            &["model-ids", "x"],
            &["gateway-snapshot", "x"],
            &["gateway-snapshot", "--bogus", "1"],
            &["allowance", "x"],
            &["usage", "x"],
            &["usage", "--bogus", "1"],
            &["usage", "--nospend"],
            &["sources", "x"],
            &["fetch-source"],
            &["session-rate", "--source"],
        ] {
            assert_eq!(run_args(call), EX_USAGE, "{call:?}");
        }
    }
}
