//! `claude-acct store <op> ...`: the core the bash libs call (the entry's `acct_store`) until the
//! verbs that call it are ported. Not a user verb. Every op prints and exits 0, as the bash
//! function it replaced did when it found nothing, but `read-remote` and `gateway-get`, which exit
//! 1 when they read nothing, as theirs did; EX_USAGE is a call the op does not know.
//!
//! The entry's `acct_store` passes `--proc` (the proc dir) and `--home` to every op, whichever it
//! reads of them; the main account's dir is `--home`'s `.claude`:
//! - `live`: a `pid TAB config-dir` line per claude that spends an account.
//! - `config-dir PID`, `gateway PID`: one process's value, empty for none.
//! - `norm-dir DIR`: DIR as `accounts` spells it.
//! - `email [DIR]`: the address DIR (else home) is logged in as.
//! - `accounts`: `name US dir` a line per account in the accounts file (agent-core's account.rs, the
//!   one reader), dir empty for the main one and `~` made `--home`.
//! - `accounts-file`: that file's path.
//! - `usage-row`, `fold`, `fleet`: the usage row model (usage.rs). `usage-row` takes one reading on
//!   stdin and the strings and settings bash owns as flags, and prints the row; `fold` takes rows
//!   (a stream or an array) and prints them with the parent pool folded in; `fleet --now N` prints
//!   the Claude fleet sum of rows.
//! - The gateway and route probes (route.rs), each told where to read and write by the entry's
//!   `acct_route` flags (`ROUTE_FLAGS`): `source-host NAME` (the host that reads a source, none
//!   for this one), `read-remote HOST NAME` (that host's usage JSON), `gateway-get KEYFILE PATH`,
//!   `gateway-refused KEYFILE MODEL KIND` (the spend a budget refuses at), `route-refused KEYFILE
//!   MODEL`, `route-paced KEYFILE MODEL SOURCE RUN_USD` (why a route takes no start, empty while it
//!   does) and `route-rpd MODEL RPD` (today's requests on it).
//! - The report ops (report.rs), each over the usage rows on stdin (a stream or an array) and
//!   `--now N`, and each printing what the bash verb printed: `status`, `fleet-line` and `allowance`
//!   (`--allow TEXT`, or `--src` and `--pct`), `textfile`, `room [--json]` (the pick's dir on stdout,
//!   its sentence on stderr, exit 0, 2 unread, 1 none), `room-source NAME` (one row on stdin, the
//!   route flags, `--kind --key --model --json`; exit as `room`), `check-usage`, `check-pace` and
//!   `check-underuse [SOURCE...]` (`--hours --gap`; exit 1 trips), `cost` (Prometheus's answer on
//!   stdin; exit 2 when it is not one), `model-ids` (a gateway's /v1/models on stdin; exit 1 when it
//!   is not one) and `gateway-snapshot` (teams, keys, sources and routing as four documents on
//!   stdin, `--url --conf --at`; exit 3 for a second page of keys, 1 for an answer not JSON).
//! - The source readers (read.rs), each printing one source's usage JSON and exiting 1 when it
//!   reads none: `ratelimit-usage` (a Claude response's headers on stdin), `budget-usage [REFUSED]`
//!   (a LiteLLM key or team info object on stdin, REFUSED the spend the gateway refuses at) and
//!   `read-codex DIR` (`--now --week`; a Codex sessions dir), plus `codex-refused-since DIR CACHE`
//!   (exit 0 when a refusal since the cache makes it stale, 1 when it does not).

use super::core;
use super::read;
use super::report::{self, Refused};
use super::route::{self, Probe};
use super::textfile;
use super::usage::{self, Inputs};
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

/// The flags `usage-row` reads, each a string bash built (the sources-file fields, the lives awk's
/// counts, the settings it owns); absent reads empty.
const ROW_FLAGS: [&str; 22] = [
    "--name",
    "--kind",
    "--dir",
    "--email",
    "--state",
    "--parent",
    "--max-live",
    "--alert",
    "--basis",
    "--run-usd",
    "--rpd",
    "--read-at",
    "--live",
    "--working",
    "--cost",
    "--spend",
    "--now",
    "--reserve",
    "--rate",
    "--slack",
    "--room-reserve",
    "--week",
];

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

fn row_inputs(c: &Call) -> Result<Inputs, String> {
    c.flags_in(&ROW_FLAGS)?;
    let text = stdin_text();
    let usage = match json::parse(&text) {
        Some(v @ Value::Obj(_)) => Some(v),
        _ if text.trim().is_empty() => None,
        _ => return Err("usage-row: stdin is not a JSON object".into()),
    };
    let spend = match c.flag("--spend") {
        None | Some("") => Value::Null,
        Some(s) => json::parse(s).ok_or("usage-row: --spend is not JSON")?,
    };
    Ok(Inputs {
        name: c.text("--name"),
        kind: c.text("--kind"),
        dir: c.text("--dir"),
        email: c.text("--email"),
        state: c.text("--state"),
        parent: c.text("--parent"),
        max_live: c.text("--max-live"),
        alert: c.text("--alert"),
        basis: c.text("--basis"),
        run_usd: c.text("--run-usd"),
        rpd: c.text("--rpd"),
        read_at: c.text("--read-at"),
        live: c.number("--live")?,
        working: c.number("--working")?,
        cost: c.number("--cost")?,
        spend,
        now: c.number("--now")? as i64,
        reserve: c.number("--reserve")?,
        rate: c.number("--rate")?,
        slack: c.number("--slack")?,
        room_reserve: c.number("--room-reserve")?,
        week: c.number("--week")? as i64,
        over: usage::over_factor()?,
        usage: usage.unwrap_or(Value::Obj(Vec::new())),
    })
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

/// A route op: its exit code, 1 when `read-remote` or `gateway-get` read nothing.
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
        "read-remote" => {
            let w = c.words_of(&["a host", "a source name"])?;
            let (p, sources) = (c.probe()?, c.need("--sources")?);
            match p.read_remote(w[0], w[1], sources) {
                Some(json) => emit(json.as_bytes()),
                None => return Ok(1),
            }
        }
        "gateway-get" => {
            let w = c.words_of(&["a key file", "a path"])?;
            match c.probe()?.gateway_get(w[0], w[1]) {
                Some(body) => out(&body),
                None => return Ok(1),
            }
        }
        "gateway-refused" => {
            let w = c.words_of(&["a key file", "a model", "a budget kind"])?;
            out(&c.probe()?.gateway_refused(w[0], w[1], w[2]));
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
        "ratelimit-usage" | "budget-usage" | "read-codex" | "codex-refused-since" => {
            return source_op(c)
        }
        _ => return route_op(c),
    }
    Ok(0)
}

/// The source readers (read.rs): what one kind of source answered, in the usage shape. Each exits
/// 1 when it reads nothing, as the bash function it replaced did.
fn source_op(c: &Call) -> Result<i32, String> {
    let line = |v: Value| emit(v.to_json().as_bytes());
    match c.op.as_str() {
        "ratelimit-usage" => {
            c.words_at_most(0)?;
            c.flags_in(&[])?;
            let Some(v) = read::ratelimit(&stdin_text()) else {
                return Ok(1);
            };
            line(v);
        }
        "budget-usage" => {
            c.words_at_most(1)?;
            c.flags_in(&[])?;
            let refused = match c.words.first().map(|w| w.trim()).filter(|w| !w.is_empty()) {
                None => Value::Null,
                Some(w) => {
                    json::parse(w).ok_or_else(|| format!("budget-usage: {w} is not JSON"))?
                }
            };
            let docs = stdin_docs().unwrap_or_default();
            let [info] = docs.as_slice() else {
                return Ok(1);
            };
            let Some(v) = read::budget(info, &refused) else {
                return Ok(1);
            };
            line(v);
        }
        "read-codex" => {
            let w = c.words_of(&["a sessions dir"])?;
            c.flags_in(&["--now", "--week"])?;
            match read::codex(w[0], c.number("--now")?, c.number("--week")?) {
                Ok(v) => line(v),
                Err(e) => {
                    eprintln!("claude-acct: codex: {e}");
                    return Ok(1);
                }
            }
        }
        "codex-refused-since" => {
            let w = c.words_of(&["a sessions dir", "a cache file"])?;
            c.flags_in(&[])?;
            return Ok(i32::from(!read::refused_since(
                Path::new(w[0]),
                Path::new(w[1]),
            )));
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
        "live" => {
            c.words_at_most(0)?;
            let (proc, home) = (c.take("--proc")?, c.take("--home")?);
            let mut out = std::io::stdout().lock();
            for (pid, dir) in core::live(Path::new(proc), Path::new(home)) {
                let _ = writeln!(out, "{pid}\t{dir}");
            }
        }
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
        "usage-row" => usage_row(c)?,
        "fold" => fold(c)?,
        "fleet" => fleet(c)?,
        _ => return report_op(c),
    }
    Ok(0)
}

fn usage_row(c: &Call) -> Result<(), String> {
    c.words_at_most(0)?;
    emit(usage::row(&row_inputs(c)?).to_json().as_bytes());
    Ok(())
}

fn fold(c: &Call) -> Result<(), String> {
    c.words_at_most(0)?;
    c.flags_in(&[])?;
    let mut out = std::io::stdout().lock();
    for r in usage::fold(stdin_rows()?) {
        let _ = writeln!(out, "{}", r.to_json());
    }
    Ok(())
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
    front("claude-acct", args, &["--json"], dispatch)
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
        assert_eq!(
            run_args(&["live", "1", "--proc", "/p", "--home", "/h"]),
            EX_USAGE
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
        assert_eq!(call(&["read-remote", "far", "agy"]), 1);
        assert_eq!(call(&["gateway-refused", "/no/key", "", "team"]), 0);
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
        assert_eq!(run_args(&["live", "--proc", "/no/such", "--home", "/h"]), 0);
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
    fn a_codex_source_that_cannot_be_read_is_unread_and_its_cache_stale() {
        let codex = [
            "read-codex",
            "/no/such/sessions",
            "--now",
            "1",
            "--week",
            "1",
        ];
        assert_eq!(run_args(&codex), 1);
        assert_eq!(
            run_args(&["codex-refused-since", "/no/such", "/no/such.json"]),
            0
        );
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
            &["ratelimit-usage", "x"],
            &["ratelimit-usage", "--now", "1"],
            &["budget-usage", "1", "2"],
            &["budget-usage", "{", "--now", "1"],
            &["read-codex", "--now", "1", "--week", "1"],
            &[
                "read-codex",
                "d",
                "--bogus",
                "1",
                "--now",
                "1",
                "--week",
                "1",
            ],
            &["read-codex", "d", "--now", "x", "--week", "1"],
            &["codex-refused-since", "d"],
            &["codex-refused-since", "d", "c", "--now", "1"],
        ] {
            assert_eq!(run_args(call), EX_USAGE, "{call:?}");
        }
    }
}
