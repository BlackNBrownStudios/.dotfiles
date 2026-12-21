//! The chain ops read what chain.sh gathered:
//!
//! - `chain-links --now EPOCH --days N --fix EPOCH --grace SECONDS [--items FILE] [--done FILE]
//!   [--feed FILE] [--projects FILE] [--ci FILE] [--reopens FILE] [--orphans FILE] [--epics FILE]
//!   [--canary FILE]`: chain_links' ten `key=value` lines over the reads it gathered; a source with
//!   no flag is one it could not read, so its KPIs print `?`. `--orphans`, `--epics` and `--canary`
//!   are the answers of the shared links_rules and runtypes readers.
//! - `chain-release`: release_kpis' `{overdue, drift}` on stdin as chain_release's two lines.
//! - `row-last --ingest FILE --actions A|B`: `{"<from>:<id>": <epoch of its newest event>}`, compact,
//!   over the record's events of those actions (literal words); `{}` when the record cannot be read.
//! - `orphan-held --dir DIR --now EPOCH --gap SECS --grace SECS --rows JSON [--wait SECS] [--count]`:
//!   the rows of the JSON array first seen orphaned `grace` or more before now, one a line, or with
//!   `--count` how many, from `DIR/chain.orphans.tsv`; with `--wait` the file is rewritten to hold just
//!   these rows, under its lock, waiting that long for it. Exits 1 when it cannot be. With no
//!   `--rows`, chain-links' lines on stdin go through with the `board_orphan_started=`
//!   array turned into that count, `?` when the sightings cannot be kept (chain_links). With
//!   `--sync-probe CMD [--read-cache DIR]` a count of 1 or more is `?` while a store sync is behind.
//! - `stores-behind --sync-probe CMD [--read-cache DIR]`: nothing while every store sync is current,
//!   else the probe's first red line (orphans.rs `stores_behind`; CMD is BENCH_SYNC_CMD, DIR the
//!   pass's read cache).
//! - `chain-notes --days N --lead-days N --ingest-path FILE [--orphans FILE] [--behind TEXT]
//!   [--oldest FILE] [--links FILE] [--plans-old FILE] [--loose FILE] [--prio FILE] [--release FILE]
//!   [--held TEXT] [--lead FILE] [--stats FILE]`: the lines under the chain table; a source with no
//!   flag is one that could not be read.
//! - `pipeline --check ask-hold`'s check over the queue items on stdin (pipeline/holds.rs): `ask-hold
//!   --asks FILE` (FILE: `agent-ask list --all`), the check's line, or nothing.
//! - `epic-idle --now EPOCH [--items FILE] [--feed FILE] [--asks FILE] [--ingest FILE] [--text |
//!   --count | --reds BOUND]`: epics_json's object on stdin with each epic's idle fields
//!   (bench/epic_idle.rs), compact; with `--text` fleet-bench epics' view of it (epics_view.rs),
//!   with `--count` the epic_idle_h line (`?` when a source could not be read), with
//!   `--reds` its RED lines past BOUND hours. A source with no flag is one that could not be
//!   read: `--items` the queue items as one array, `--feed` the board feed, `--asks` `agent-ask list
//!   --all`, `--ingest` the chain record.
//! - `ready-unstarted --dir DIR --now EPOCH --gap SECS [--state FILE] [--room FILE] [--candidates
//!   FILE] (--wait SECS --count | --reds BOUND)`: with `--count` the ready_unstarted_h line, keeping
//!   the sightings in `DIR/chain.ready.tsv` under their lock; with `--reds` the RED lines of the ready
//!   rows past BOUND hours (bench/ready.rs). `--state` is fleet-dispatch's row-state.json, `--room`
//!   its room.jsonl (the last line is read), `--candidates` its candidates.jsonl; a source with no
//!   flag or no readable file is one that could not be read.

use super::{flags_only, need, print, stdin_value, stdin_values, text_of, whole, Fail};
use crate::bench::pipeline::holds;
use crate::bench::{board, chain, epic_idle, epics_view, notes, orphans, outcomes, ready};
use crate::call::Call;
use crate::json;
use std::path::Path;

/// The chain ops (orphans.rs, notes.rs, pipeline/holds.rs); false for an op that is none of them.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    if let Some(answer) = crate::links_rules::op(c) {
        answer.map_err(Fail::Read)?;
        return Ok(true);
    }
    match c.op.as_str() {
        "chain-links" => links_cmd(c)?,
        "chain-release" => {
            flags_only(c, &[])?;
            print_strs(&chain::release_lines(&stdin_value()?))?;
        }
        "row-last" => row_last_cmd(c)?,
        "orphan-held" => orphan_cmd(c)?,
        "stores-behind" => {
            flags_only(c, &["--sync-probe", "--read-cache"])?;
            print(&behind(c)?)?;
        }
        "chain-notes" => notes_cmd(c)?,
        "epic-idle" => epic_idle_cmd(c)?,
        "ready-unstarted" => ready_cmd(c)?,
        "ask-hold" => {
            flags_only(c, &["--asks"])?;
            let asks = outcomes::read(Path::new(need(c, "--asks")?)).map_err(Fail::Read)?;
            let l = holds::ask_unheld(&stdin_values()?, &asks).map_err(Fail::Read)?;
            print_strs(&Vec::from_iter(l))?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// epic-idle: the epics with their idle fields, as JSON or text, or the epic_idle_h line, or its
/// RED lines.
fn epic_idle_cmd(c: &Call) -> Result<(), Fail> {
    flags_only(
        c,
        &[
            "--now", "--items", "--feed", "--asks", "--ingest", "--count", "--reds", "--text",
        ],
    )?;
    let at = |f: &str| c.flag(f).map(Path::new);
    let read = |f: &str| at(f).map(board::first).transpose().map_err(Fail::Read);
    let inp = epic_idle::Inputs {
        t: whole(c, "--now")?,
        items: read("--items")?.map(|v| v.items().to_vec()),
        feed: read("--feed")?,
        asks: at("--asks")
            .map(outcomes::read)
            .transpose()
            .map_err(Fail::Read)?
            .map(|t| epic_idle::asks(&t)),
        moves: at("--ingest").and_then(epic_idle::moves),
    };
    let count = c.flag("--count").is_some();
    let ej = json::stream(&super::text_of(None)?)
        .next()
        .and_then(Result::ok);
    let Some((mut ej, _)) = ej else {
        return Err(Fail::Read("epic-idle: stdin holds no JSON".into()));
    };
    epic_idle::annotate(&mut ej, &inp);
    match c.flag("--reds") {
        _ if count => print(&epic_idle::chain_line(&ej)),
        _ if c.flag("--text").is_some() => print(&epics_view::text(&ej)),
        Some(b) => print(&epic_idle::reds(
            &ej,
            b.parse()
                .map_err(|_| Fail::Usage("epic-idle: --reds is a number".into()))?,
        )),
        None => print(&(ej.to_json() + "\n")),
    }
}

fn print_strs(lines: &[String]) -> Result<(), Fail> {
    print(&lines.iter().map(|l| format!("{l}\n")).collect::<String>())
}

/// chain-links: the link KPIs over the reads chain_links gathered, one `key=value` line each.
fn links_cmd(c: &Call) -> Result<(), Fail> {
    flags_only(
        c,
        &[
            "--now",
            "--days",
            "--fix",
            "--grace",
            "--items",
            "--done",
            "--feed",
            "--projects",
            "--ci",
            "--reopens",
            "--orphans",
            "--epics",
            "--canary",
        ],
    )?;
    let read = |f: &str| -> Result<Option<json::Value>, Fail> {
        c.flag(f)
            .map(|p| board::first(Path::new(p)).map_err(Fail::Read))
            .transpose()
    };
    let l = chain::Links {
        t: whole(c, "--now")?,
        days: whole(c, "--days")?,
        fix: whole(c, "--fix")?,
        grace: whole(c, "--grace")?,
        items: read("--items")?,
        done: read("--done")?,
        feed: read("--feed")?,
        projects: read("--projects")?,
        ci: read("--ci")?,
        reopens: read("--reopens")?.unwrap_or(json::Value::Obj(vec![])),
        orphans: read("--orphans")?,
        epics: read("--epics")?,
        canary: read("--canary")?
            .iter()
            .flat_map(|v| v.items())
            .filter_map(|v| v.as_f64().map(|n| n as usize))
            .collect(),
    };
    print_strs(&chain::lines(&l).map_err(Fail::Read)?)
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
            "--dir",
            "--now",
            "--gap",
            "--grace",
            "--rows",
            "--wait",
            "--count",
            "--sync-probe",
            "--read-cache",
        ],
    )?;
    let s = orphans::Sight {
        dir: Path::new(need(c, "--dir")?),
        name: "orphans",
        now: whole(c, "--now")?,
        gap: whole(c, "--gap")?,
        grace: whole(c, "--grace")?,
    };
    let wait = match c.flag("--wait") {
        Some(_) => Some(whole::<u64>(c, "--wait")?),
        None => None,
    };
    if c.flag("--rows").is_none() {
        let held = |rows: &str| -> Result<usize, String> {
            Ok(orphans::held(&s, &orphan_rows(rows)?, wait)?.len())
        };
        let out = orphan_lines(&text_of(None)?, held);
        if c.flag("--sync-probe").is_none() || !counted(&out) {
            return print(&out);
        }
        return print(&match behind(c)?.as_str() {
            "" => out,
            _ => unless_behind(&out),
        });
    }
    let held = orphans::held(&s, &orphan_rows(need(c, "--rows")?)?, wait).map_err(Fail::Read)?;
    if c.flag("--count").is_some() {
        return print(&format!("{}\n", held.len()));
    }
    print(&held.iter().map(|r| format!("{r}\n")).collect::<String>())
}

/// chain-links' line whose JSON array of rows `orphan-held` with no `--rows` turns into their held count.
const ORPHAN_KEY: &str = "board_orphan_started=";

/// chain-links' lines with the `board_orphan_started=` array replaced by `held`'s count of it, `?` on its error.
fn orphan_lines(text: &str, held: impl Fn(&str) -> Result<usize, String>) -> String {
    text.lines()
        .map(|l| match l.strip_prefix(ORPHAN_KEY) {
            Some(rows) if rows.starts_with('[') => match held(rows) {
                Ok(n) => format!("{ORPHAN_KEY}{n}\n"),
                Err(_) => format!("{ORPHAN_KEY}?\n"),
            },
            _ => format!("{l}\n"),
        })
        .collect()
}

/// orphans::stores_behind over the call's `--sync-probe` and `--read-cache`.
fn behind(c: &Call) -> Result<String, Fail> {
    let cache = c
        .flag("--read-cache")
        .filter(|d| !d.is_empty())
        .map(Path::new);
    Ok(orphans::stores_behind(need(c, "--sync-probe")?, cache))
}

/// Whether the lines count one orphaned row or more: only then is the store sync asked.
fn counted(lines: &str) -> bool {
    lines.lines().any(|l| {
        l.strip_prefix(ORPHAN_KEY)
            .and_then(|n| n.chars().next())
            .is_some_and(|d| matches!(d, '1'..='9'))
    })
}

/// The lines with the `board_orphan_started=` count unreadable, while a store sync is behind.
fn unless_behind(lines: &str) -> String {
    lines
        .lines()
        .map(|l| {
            if l.starts_with(ORPHAN_KEY) {
                format!("{ORPHAN_KEY}?\n")
            } else {
                format!("{l}\n")
            }
        })
        .collect()
}

/// The "<project>:<id>" rows of a JSON array of strings.
fn orphan_rows(text: &str) -> Result<Vec<String>, String> {
    let rows = json::parse(text)
        .filter(|r| matches!(r, json::Value::Arr(_)))
        .ok_or_else(|| "orphan-held: --rows is a JSON array".to_string())?;
    rows.items()
        .iter()
        .map(|r| r.as_str().map(String::from))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| "orphan-held: --rows holds strings".to_string())
}

/// ready-unstarted: the ready_unstarted_h line, or its RED lines past a bound.
fn ready_cmd(c: &Call) -> Result<(), Fail> {
    flags_only(
        c,
        &[
            "--dir",
            "--now",
            "--gap",
            "--state",
            "--room",
            "--candidates",
            "--wait",
            "--count",
            "--reds",
        ],
    )?;
    let at = |f: &str| c.flag(f).map(Path::new);
    let (now, gap) = (whole(c, "--now")?, whole(c, "--gap")?);
    let i = ready::Inputs {
        dir: Path::new(need(c, "--dir")?),
        now,
        gap,
        state: at("--state")
            .filter(|p| ready::written_within(p, now, gap))
            .and_then(|p| board::first(p).ok()),
        room: at("--room").and_then(ready::last_line),
        candidates: at("--candidates")
            .and_then(|p| board::values(p).ok())
            .unwrap_or_default(),
    };
    let out = match c.flag("--reds") {
        Some(b) => {
            let bound = b
                .parse()
                .map_err(|_| Fail::Usage("ready-unstarted: --reds is a number".into()))?;
            ready::reds(&i, bound)
        }
        None if c.flag("--count").is_some() => ready::chain_line(&i, whole(c, "--wait")?),
        None => return Err("ready-unstarted: --count or --reds".to_string().into()),
    };
    print(&out.map_err(Fail::Read)?)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orphan_lines_count_the_array_and_pass_the_rest() {
        let held = |r: &str| Ok(orphan_rows(r)?.len());
        let text =
            "ledger_coverage=1\nboard_orphan_started=[\"a:1\",\"b:2\"]\nmerged_open_rows=0\n";
        assert_eq!(
            orphan_lines(text, held),
            "ledger_coverage=1\nboard_orphan_started=2\nmerged_open_rows=0\n"
        );
        assert_eq!(
            orphan_lines("board_orphan_started=?\n", held),
            "board_orphan_started=?\n"
        );
        assert_eq!(
            orphan_lines("board_orphan_started=[1]\n", held),
            "board_orphan_started=?\n"
        );
        assert!(orphan_rows("{}").is_err());
    }

    #[test]
    fn a_count_of_one_or_more_asks_the_sync_and_reads_unreadable_while_behind() {
        let lines = "ledger_coverage=1\nboard_orphan_started=12\nmerged_open_rows=0\n";
        assert!(counted(lines));
        for none in [
            "board_orphan_started=0\n",
            "board_orphan_started=?\n",
            "x_board_orphan_started=3\n",
            "",
        ] {
            assert!(!counted(none), "{none}");
        }
        assert_eq!(
            unless_behind(lines),
            "ledger_coverage=1\nboard_orphan_started=?\nmerged_open_rows=0\n"
        );
    }
}
