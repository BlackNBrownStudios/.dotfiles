//! fleet-triage's native verbs and the store ops its bash calls. `improve` names one KPI past its
//! threshold at a time, with a check written first: improve [--json] | file <kpi> <text> | claim
//! <kpi> <ar-N|item:slug> | list [--json]. The bash entry keeps retro and triage until their phases
//! port them; both read the ledger and file their rows through the ops here:
//!
//! - `improve-live`: the live claims, one JSON array.
//! - `improve-closes`: given the claims on stdin, how each subject closed, one JSON line each; exit 1
//!   when the notes log cannot be read.
//! - `improve-claim <subject>`: given {kpi, value, threshold, bound} on stdin, appends its claim.
//! - `improve-add [--why <reason>] [--cause <cause>] -- <text> <detail>`: files the row and prints its
//!   id; notes' exit 3 (a twin is open, or the owner refused) and 4 (sent to the outbox) pass through.
//! - `board-upsert`: files the rows on stdin (upsert_run::run; TRIAGE_MEMBERS, board_members' lines,
//!   in the environment) and prints what it did, one JSON object; exit 1 when the board cannot be read,
//!   2 when the upsert lock stays held (its why the one failed key).
//! - `upsert-report --rows <rows> [--more <did>] [--part <note>]`: given that object on stdin, says
//!   the pass's line (its count of rows due) and records its outcome; exit 1 when a write failed.
//! - `upsert-why -- <key> <priority>`: the priority reason a triage row takes.
//! - `key-rows -- <key>`: of the board_key_rows lines on stdin, the key's open rows.
//! - `board-members`: of the board_key_rows lines on stdin, "id TAB key" for each member detail line.
//! - `upsert-rowless -- <kind> <raw> <key>`: says a tripped alarm with no row, given the object.
//!
//! A triage pass's causes, rows and red fixes (promote_run.rs; each takes its rows on stdin as
//! routed_rows prints them, and the pass's TRIAGE_MEMBERS, UPSERT_STATE, TRIAGE_LOG_READ and
//! BENCH_READ_CACHE in the environment; with TRIAGE_LOG_READ 1, the pass's log lines are read from
//! the file TRIAGE_LOG_FILE names, fd 3 from triage_promote):
//!
//! - `triage-filed`: the rows the agent board takes.
//! - `triage-group`: one row per cause group, its members joined.
//! - `triage-human`: files each human route's sheet row and pages it; prints how many.
//! - `triage-twins [--filed <keys>]`: drops the twin a row left in its old lane.
//! - `triage-promote`: queues the red fixes and records the spent causes; prints how many.
//! - `triage-reset-gone [--dry 1]`: resets each failed unit with nothing left to fix, one a line.
//! - `triage-backs --cause <c> --before <epoch> [--key <k>]`: "slug TAB fix TAB finished" for each
//!   close of the cause's family before the epoch; exit 1 when the queue cannot be read.
//! - `triage-spent-write --spent <lines>`: records the pass's spent causes and its held asks.
//! - `triage-spent-ask --cause <c> --key <k> [--slugs --capability --final --found --closes
//!   --route]`: given the items on stdin, the spent cause's ask, or none.
//! - `triage-red-family -- <key> <cause>`, `triage-human-key -- <keys>` (exit 1 for none),
//!   `triage-kind -- <key>`, `triage-in-hand -- <raw>` (items on stdin; exit 0 when in hand).

mod asks;
mod family;
mod improve;
mod ledger;
mod promote_run;
#[cfg(test)]
mod tests;
mod upsert;
mod upsert_run;
#[cfg(test)]
mod upsert_tests;

use crate::bench::native::{self, conf};
use fleet_base::call::Call;
use fleet_base::json::{self, Value};
use std::process::{Command, Stdio};

/// The writer fleet-bench's caused rows name (their origin), and the runner name notes must see to
/// take that --origin and to let it retire them.
const WRITER: &str = "fleet-bench"; // mechanism: the runner name notes vouches an origin by, no operator choice

const USAGE: &str = "usage: fleet-triage improve [--json] | file <kpi> <text> | claim <kpi> <ar-N|item:slug> | list [--json]";

/// What `argv` printed and its status (127 when it could not start); its stdin closed, its stderr
/// this process's unless `quiet`. `name` is the AGENTCTL_NAME it runs under, when one is given.
fn run(argv: &[String], name: Option<&str>, quiet: bool) -> (i32, String) {
    let Some((prog, args)) = argv.split_first() else {
        return (127, String::new());
    };
    let mut cmd = Command::new(prog);
    cmd.args(args).stdin(Stdio::null());
    cmd.stderr(if quiet {
        Stdio::null()
    } else {
        Stdio::inherit()
    });
    if let Some(n) = name {
        cmd.env("AGENTCTL_NAME", n);
    }
    match fleet_base::output(&mut cmd) {
        Ok(o) => (
            o.status.code().unwrap_or(1),
            String::from_utf8_lossy(&o.stdout).into_owned(),
        ),
        Err(_) => (127, String::new()),
    }
}

fn notes(args: &[&str]) -> Vec<String> {
    let cmd = crate::triage_files::setting("BENCH_NOTES_CMD", &crate::triage_files::process_env)
        .unwrap_or_else(|_| "notes".into());
    let mut argv = native::words(&cmd);
    argv.extend(args.iter().map(|a| a.to_string()));
    argv
}

/// The KPIs an outbox line waiting for inbox-triage is tagged #kpi/<k> for: that line owns its KPI
/// until it has an id and adopt claims it. None when the outbox cannot be read.
fn waiting() -> Vec<String> {
    improve::waiting(&run(&notes(&["outbox", "list"]), None, true).1)
}

/// How each claim's subject closed (improve::closes); Err when the notes log cannot be read. An
/// unreadable feed adds nothing.
fn closes(claims: &[Value]) -> Result<Vec<Value>, String> {
    let days = improve::close_days(claims, native::now());
    let mut argv = native::words(&conf::get("BENCH_LOG_CMD"));
    argv.extend(["--days".into(), days.to_string()]);
    let (rc, log) = run(&argv, None, false);
    if rc != 0 {
        return Err(format!("the notes log did not read ({rc})"));
    }
    let log = json::slurp(&log, "the notes log")?;
    let ids = improve::close_ids(claims);
    let mut feed = Value::Null;
    if !ids.is_empty() {
        let mut args = vec!["board", "--json"];
        for i in &ids {
            args.extend(["--id", i.as_str()]);
        }
        if let (0, text) = run(&notes(&args), None, true) {
            feed = json::parse(&text).unwrap_or_default();
        }
    }
    Ok(improve::closes(log, &feed))
}

/// The row added to the KPI board with `detail`, by its id. `reason` is a slug of
/// priority-reasons.tsv for the priority the text names; with none the row is filed as the text says,
/// and the priority pass judges it. A `cause` (retro's kpi rows, which retro_retire closes) is filed
/// as fleet-bench's; with none the row is the caller's, as `improve file` from a session is. Err is
/// notes' status: 3 when its twin is open or the queue item that owns its cause refused it, 4 when
/// it went to the outbox.
fn add(text: &str, detail: &str, reason: &str, cause: &str) -> Result<String, i32> {
    let board = conf::get("KPI_BOARD");
    let mut args = vec![
        "ptask", &board, "--owner", "agent", "add", text, "--detail", detail,
    ];
    if !reason.is_empty() {
        args.extend(["--why", reason]);
    }
    args.extend(["--origin", WRITER]);
    if !cause.is_empty() {
        args.extend(["--cause", cause]);
    }
    let caller = std::env::var("AGENTCTL_NAME").unwrap_or_default();
    let name = if cause.is_empty() {
        caller.as_str()
    } else {
        WRITER
    };
    match run(&notes(&args), Some(name), false) {
        (0, out) => improve::added_id(&out).ok_or_else(|| {
            fleet_base::call::say(
                WRITER,
                "improve: the row was added but notes printed no id, so nothing claims it",
            );
            1
        }),
        (rc, _) => Err(rc),
    }
}

fn claim_write(subject: &str, t: &Value) -> Result<(), String> {
    ledger::append(&ledger::claim(subject, t, native::now()))
}

/// The KPI object now, once each row tagged #kpi/<k> is claimed (improve::adopt); Err(2) after
/// saying so when it cannot be read.
fn kpis() -> Result<Value, i32> {
    let Some(k) = native::kpi_now(native::now()) else {
        fleet_base::call::say(WRITER, "improve: kpi unreadable");
        return Err(2);
    };
    adopt(&k)?;
    Ok(k)
}

/// Claims what improve::adopt finds; nothing with no board profile or an unread feed.
fn adopt(k: &Value) -> Result<(), i32> {
    let profile = native::profile();
    if profile.is_empty() {
        return Ok(());
    }
    let (rc, feed) = run(&native::words(&conf::get("BENCH_BOARD_CMD")), None, true);
    let Some(feed) = (rc == 0).then(|| json::parse(&feed)).flatten() else {
        return Ok(());
    };
    let e = effect()?;
    for c in improve::adopt(&feed, k, &e, &conf::get("KPI_BOARD"), &profile) {
        write_claim(&c.at("subject").text(), &c)?;
    }
    Ok(())
}

fn effect() -> Result<Vec<Value>, i32> {
    ledger::read().map_err(|e| {
        fleet_base::call::say(WRITER, &format!("improve: {e}"));
        2
    })
}

fn write_claim(subject: &str, t: &Value) -> Result<(), i32> {
    claim_write(subject, t).map_err(|e| {
        fleet_base::call::say(WRITER, &format!("improve: {e}"));
        1
    })
}

/// The KPI `kpi` as improve::target reads it, after saying why not (exit 1).
fn target(k: &Value, kpi: &str) -> Result<Value, i32> {
    improve::target(k, kpi, &effect()?, &waiting()).map_err(|why| {
        fleet_base::call::say(WRITER, &format!("improve: {why}"));
        1
    })
}

/// improve [--json]: the pick; exit 1 when nothing is due.
fn show(as_json: bool) -> Result<i32, i32> {
    let k = kpis()?;
    let Some(p) = improve::pick(&k, &effect()?, &waiting()) else {
        return Ok(1);
    };
    fleet_base::call::emit(if as_json {
        p.to_json()
    } else {
        improve::pick_line(&p)
    });
    Ok(0)
}

/// improve file <kpi> <text>: add the row tagged #kpi/<kpi> with its check as a detail line, and
/// claim it with the KPI's 7d value now as the baseline. A KPI past its bar is a measured fault, so
/// the row carries --why runtime-fault, one of the reasons the agent-runtime admission gate takes
/// from a session (private .config/agentctl/QUEUE.md, "Admission").
fn file(kpi: &str, text: &str) -> Result<i32, i32> {
    let k = kpis()?;
    let t = target(&k, kpi)?;
    let mut text = format!("{text} #kpi/{kpi}");
    if crate::row_tags::tag_of(&text, "size").is_empty() {
        text.push_str(" #size/s");
    }
    let detail = improve::check_detail(&t, &conf::get("BENCH_EFFECT_DAYS"));
    let id = match add(&text, &detail, "runtime-fault", "") {
        Ok(id) => id,
        Err(3) => {
            fleet_base::call::say(WRITER, &format!("improve: a row with that text is already open; claim it: fleet-triage improve claim {kpi} <its id>"));
            return Err(3);
        }
        Err(4) => {
            fleet_base::call::say(WRITER, &format!("improve: the row went to the outbox for inbox-triage; fleet-triage improve claims it by its #kpi/{kpi} tag once it has an id"));
            return Ok(0);
        }
        Err(rc) => {
            fleet_base::call::say(WRITER, &format!("improve: the add failed ({rc})"));
            return Err(1);
        }
    };
    claimed(&id, kpi, &t)
}

fn claimed(subject: &str, kpi: &str, t: &Value) -> Result<i32, i32> {
    write_claim(subject, t)?;
    fleet_base::call::emit(format!(
        "{subject} claims {kpi} from {}",
        t.at("value").text()
    ));
    Ok(0)
}

/// improve claim <kpi> <ar-N|item:slug>: record a row or queue item that already owns the KPI; the
/// board is not written.
fn claim(kpi: &str, subject: &str) -> Result<i32, i32> {
    if !improve::subject_ok(subject) {
        fleet_base::call::say(
            WRITER,
            &format!("improve: claim takes a row id (ar-N) or item:<slug>, not {subject}"),
        );
        return Err(2);
    }
    let k = kpis()?;
    let t = target(&k, kpi)?;
    claimed(subject, kpi, &t)
}

/// improve list [--json]: the live claims with their age, and the newest verdicts.
fn list(as_json: bool) -> Result<i32, i32> {
    let e = ledger::read().map_err(|_| 1)?;
    let live = ledger::live(&e);
    let c = if live.is_empty() {
        Vec::new()
    } else {
        closes(&live).unwrap_or_default()
    };
    let rows = improve::list_rows(&e, &c, native::now());
    if as_json {
        fleet_base::call::emit(rows.to_json());
    } else {
        fleet_base::call::put(&improve::list_text(&rows));
    }
    Ok(0)
}

/// The `improve` verb.
pub fn verb(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let r = match a.as_slice() {
        [] | ["" | "--json", ..] => show(a.first() == Some(&"--json")),
        ["file", kpi, text] if !text.is_empty() => file(kpi, text),
        ["claim", kpi, subject] => claim(kpi, subject),
        ["list", rest @ ..] => list(rest.first() == Some(&"--json")),
        _ => {
            fleet_base::call::say(WRITER, USAGE);
            Err(2)
        }
    };
    r.unwrap_or_else(|rc| rc)
}

const OPS: [&str; 4] = [
    "improve-live",
    "improve-closes",
    "improve-claim",
    "improve-add",
];

/// The op's exit code, or None for an op that is not one of these.
pub fn op(c: &Call) -> Option<i32> {
    if upsert_run::OPS.contains(&c.op.as_str()) {
        return Some(upsert_run::op(c).unwrap_or_else(|e| {
            eprintln!("fleet-bench: store: {e}");
            1
        }));
    }
    if promote_run::OPS.contains(&c.op.as_str()) {
        return Some(promote_run::op(c).unwrap_or_else(|e| {
            eprintln!("fleet-bench: store: {e}");
            1
        }));
    }
    if !OPS.contains(&c.op.as_str()) {
        return None;
    }
    let r = (|| -> Result<i32, String> {
        match c.op.as_str() {
            "improve-live" => {
                fleet_base::call::emit(Value::Arr(ledger::live(&ledger::read()?)).to_json());
                Ok(0)
            }
            "improve-closes" => {
                let claims = json::parse(&c.stdin_text()?)
                    .ok_or("improve-closes: the claims are not JSON")?;
                let out = closes(claims.items())?;
                fleet_base::call::put(&native::json_lines(&out));
                Ok(0)
            }
            "improve-claim" => {
                let t =
                    json::parse(&c.stdin_text()?).ok_or("improve-claim: the KPI is not JSON")?;
                claim_write(c.word(0, "a subject")?, &t)?;
                Ok(0)
            }
            _ => {
                let (text, detail) = (c.word(0, "a text")?, c.word(1, "a detail")?);
                let why = c.flag("--why").unwrap_or("");
                match add(text, detail, why, c.flag("--cause").unwrap_or("")) {
                    Ok(id) => {
                        fleet_base::call::emit(id);
                        Ok(0)
                    }
                    Err(rc) => Ok(rc),
                }
            }
        }
    })();
    Some(r.unwrap_or_else(|e| {
        eprintln!("fleet-bench: store: {e}");
        1
    }))
}
