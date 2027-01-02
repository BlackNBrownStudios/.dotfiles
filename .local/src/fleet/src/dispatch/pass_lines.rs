//! The lines a pass or a kick leaves behind, written once each: the outcome it settled
//! (`passes.jsonl`), the room it read (`room.jsonl`), both beside `activity.log`, and its step times
//! (`pass-steps.jsonl` in the synced store), with the page a second stopped pass in a row sends.
//! docs/contract.md says what each field means and who reads it.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! pass-record --outcome O --gate G --started N --floor 0|1 --paced 0|1 WHY   an outcome a pass published (pass.sh settle)
//! room-log --picks N|null|none --kick 0|1 [--held WHY] LINE   a room read, `<epoch> <runnable> <room|null> <live> <free> [<wake|-> [<units>]]`, once its picks are known, with what held them (pass.sh room_flush)
//! pass-steps --file F --host H --stopped 0|1 --settled O --started N --secs S --open S --steps T [HELD]   a pass's step times (pass.sh pass_steps_record)

use super::op::{int, Ops};
use super::rowstate::append;
use super::{pass_log, sys};
use crate::ask::sys::{run, Opt};
use crate::calls::append_locked;
use crate::stopped_line::held_short;
use agent_core::files;
use fleet_base::call::{need, say, Call};
use fleet_base::clock;
use fleet_base::json::{self, text, Value};
use fleet_store::hosts::lease_tool;
use std::path::{Path, PathBuf};

/// The lines `room.jsonl` keeps: 28 days of kick rounds and passes at up to 2000 a day.
const ROOM_KEEP: usize = 60000; // mechanism: a bound on an append-only log, not an operator choice
/// The lines `pass-steps.jsonl` keeps: about two days of passes at the 15-minute timer, some 60 KB.
const STEPS_KEEP: usize = 200; // mechanism: a bound on a synced log, not an operator choice

pub(super) const OPS: &Ops = &[
    (
        "pass-record",
        &["--outcome", "--gate", "--started", "--floor", "--paced"],
        1,
        pass_record,
    ),
    ("room-log", &["--picks", "--kick", "--held"], 1, room_log),
    (
        "pass-steps",
        &[
            "--file",
            "--host",
            "--stopped",
            "--settled",
            "--started",
            "--secs",
            "--open",
            "--steps",
        ],
        1,
        pass_steps,
    ),
];

/// A file of the runner's own state, beside `activity.log`.
fn state_file(name: &str) -> PathBuf {
    let dir = fleet_store::proof::Env::from_env().state_dir;
    dir.join("fleet-dispatch").join(name)
}

/// The exit of a write: a log line that did not land is said and never stops the pass.
fn said(op: &str, file: &Path, wrote: std::io::Result<()>) -> i32 {
    let Err(e) = wrote else { return 0 };
    say(sys::TOOL, &format!("{op}: {}: {e}", file.display()));
    1
}

/// A pass's gate in a few words, the form fleet-bench tallies: the reason without its notes
/// (`held_short`), then its first clause with each number as N. The named gate matches on the
/// whole reason, as `held_short` would cut its parentheses.
pub fn gate(why: &str) -> String {
    if why.contains("held (agent-hold") {
        return "held by agent-hold".into();
    }
    // a reason that is all notes stays whole: an empty gate reads as a start
    let short = Some(held_short(why)).filter(|s| !s.is_empty());
    let short = short.unwrap_or_else(|| why.to_string());
    let waits = short
        .strip_prefix("queue item ")
        .and_then(|r| r.split_once(' '));
    let lead = match waits.and_then(|(_, r)| r.strip_prefix("waits: ")) {
        Some(rest) => rest,
        None => &short,
    };
    let lead = lead.split([';', ':']).next().unwrap_or("");
    // `cluster for <projects>` is one gate, whatever projects it names
    let lead = match lead.strip_prefix("cluster for ") {
        Some(_) => "cluster",
        None => lead,
    };
    let mut out = String::new();
    for ch in lead.chars() {
        match ch.is_ascii_digit() {
            true if out.ends_with('\u{0}') => {}
            true => out.push('\u{0}'),
            false => out.push(ch),
        }
    }
    out.replace('\u{0}', "N").chars().take(60).collect()
}

fn pass_record(c: &Call) -> Result<i32, String> {
    let rec = Settled {
        outcome: need(c, "--outcome")?,
        gate: need(c, "--gate")?,
        started: int(c, "--started")?,
        floor: need(c, "--floor")? == "1",
        paced: need(c, "--paced")? == "1",
    };
    Ok(record_pass(&rec, c.word(0, "a reason")?))
}

/// An outcome a pass published, as `passes.jsonl` keeps it (pass.rs `settle`).
pub(super) struct Settled<'a> {
    pub outcome: &'a str,
    /// The gate the pass named (PASS_GATE), else the one its reason names.
    pub gate: &'a str,
    pub started: i64,
    pub floor: bool,
    pub paced: bool,
}

/// Append `rec` with its reason `why` to `passes.jsonl`; 1 when the line did not land, said.
pub(super) fn record_pass(rec: &Settled, why: &str) -> i32 {
    let gate = match (rec.outcome, rec.gate) {
        ("WORKED", _) => String::new(),
        (_, "") => gate(why),
        (_, named) => named.to_string(),
    };
    let line = Value::obj(vec![
        ("ts", text(&clock::local_is(clock::now()))),
        ("outcome", text(rec.outcome)),
        ("gate", text(&gate)),
        ("started", Value::Num(rec.started as f64)),
        ("floor", Value::Bool(rec.floor)),
        ("paced", Value::Bool(rec.paced)),
    ]);
    let file = state_file("passes.jsonl");
    let wrote = append_locked(&file, &line.to_json());
    said("pass-record", &file, wrote)
}

/// The kinds of hold a read's picks name (pass.sh room_held: pick_stop's why, held.rs `why`'s lead, or
/// start_items' own), each with the word room.jsonl's `held` writes for it; the first a reason holds
/// wins, so the route clause pick_stop leads with comes before the pick's own lead. run_queue's gate
/// marks its reason `gate: `, and pace.rs `gate_id` names it (hold, restore, room, usage, machine).
const HOLDS: &[(&str, &str)] = &[
    ("no source with room", "route"),
    ("source with room it may run on", "route"),
    ("run units", "units"),
    ("no checkout here", "checkout"),
    ("harness login elsewhere", "harness"),
    ("worktree slot", "slot"),
    ("tools lease elsewhere", "login"),
    ("workflow scope", "scope"),
    ("oom-killed here", "oom"),
    ("cluster", "cluster"),
    ("machine pace", "pace"),
    ("a hold set after the pick", "late"),
    ("another start took", "taken"),
    ("still live in a run of their own", "live"),
];

/// The word for what held a read (`HOLDS`): the kind whose words come first in `why`, `other` for a
/// reason none names, none for no reason.
fn hold_word(why: &str) -> Option<&'static str> {
    if why.trim().is_empty() {
        return None;
    }
    if let Some(gate) = why.strip_prefix("gate: ") {
        return Some(super::pace::gate_id(gate));
    }
    let first = HOLDS
        .iter()
        .filter_map(|(at, word)| why.find(*at).map(|i| (i, *word)))
        .min_by_key(|(i, _)| *i);
    Some(first.map_or("other", |(_, w)| w))
}

/// The room.jsonl line of a read, its room capped at `picks`, the items the read's own picks
/// readied. "null" caps nothing: a read a fault or a yield stopped owes what fit. "none" is a kick
/// serve's read that readied nothing beside its round's launches: room above 0 is null there, as a 0
/// would end the closes the round's own read still owes (close_start). `held` names what held the
/// read (`hold_word`) on a line whose room is 0 while an item is runnable, whether the cap took a room
/// that fit a start to 0 (ar-10368) or none fit (`units` with free 0, else `route`, ar-12441), and is
/// null on any other, so close_start counts a close such a line ends as held, not unserved.
fn room_line(read: &str, picks: &str, why: &str) -> Option<Value> {
    let f: Vec<&str> = read.split_whitespace().collect();
    let num = |i: usize| f.get(i)?.parse::<u32>().ok().map(f64::from);
    // A read its launches emptied (room null) is no read of the room, so its free units are null too (ready.rs last_room).
    let free = num(4)?;
    let free = if *f.get(2)? == "null" {
        Value::Null
    } else {
        Value::Num(free)
    };
    let runnable = num(1)?;
    let room = match *f.get(2)? {
        "null" => Value::Null,
        _ => match (num(2)?, picks) {
            (fits, "null") => Value::Num(fits),
            (fits, "none") if fits > 0.0 => Value::Null,
            (_, "none") => Value::Num(0.0),
            (fits, n) => Value::Num(fits.min(f64::from(n.parse::<u32>().ok()?))),
        },
    };
    // none fit: no run units free (free 0, as room_record writes no account room too), else no source takes them
    let none_fit = || {
        (*f.get(2)? == "0").then_some(if matches!(free, Value::Num(u) if u == 0.0) {
            "units"
        } else {
            "route"
        })
    };
    let held = match room {
        Value::Num(r) if r == 0.0 && runnable > 0.0 => hold_word(why).or_else(none_fit),
        _ => None,
    };
    Some(Value::obj(vec![
        ("ts", text(&clock::local_iso(f.first()?.parse().ok()?))),
        ("runnable", Value::Num(runnable)),
        ("room", room),
        ("live", Value::Num(num(3)?)),
        ("free", free),
        ("wake", num(5).map_or(Value::Null, Value::Num)),
        ("held", held.map_or(Value::Null, text)),
        // the run units the runnable items take, a heavy one 2
        ("units", num(6).map_or(Value::Null, Value::Num)),
    ]))
}

fn room_log(c: &Call) -> Result<i32, String> {
    let kick = need(c, "--kick")? == "1";
    let (read, picks) = (c.word(0, "a room read")?, need(c, "--picks")?);
    log_room(read, picks, kick, c.flag("--held").unwrap_or(""))
}

/// Append a room read to `room.jsonl` once its picks are known (pass.rs `room_flush`); Err for a read
/// that does not parse, 1 when the line did not land.
pub(super) fn log_room(read: &str, picks: &str, kick: bool, held: &str) -> Result<i32, String> {
    let line = room_line(read, picks, held)
        .ok_or_else(|| format!("room-log: no room read {read} --picks {picks}"))?;
    let file = state_file("room.jsonl");
    let wrote = match kick {
        // the trim runs on timed passes, off the kick path
        true => append_locked(&file, &line.to_json()),
        false => append(&file, &line.to_json(), ROOM_KEEP),
    };
    Ok(said("room-log", &file, wrote))
}

fn pass_steps(c: &Call) -> Result<i32, String> {
    let steps = Steps {
        file: Path::new(need(c, "--file")?),
        host: need(c, "--host")?,
        stopped: need(c, "--stopped")? == "1",
        settled: need(c, "--settled")?,
        started: int(c, "--started")?,
        secs: int(c, "--secs")?,
        open: int(c, "--open")?,
        steps: need(c, "--steps")?,
    };
    Ok(record_steps(
        &steps,
        c.words.first().map_or("", String::as_str),
    ))
}

/// A pass's step times, as `pass-steps.jsonl` keeps them (pass.rs `pass_steps_record`).
pub(super) struct Steps<'a> {
    pub file: &'a Path,
    pub host: &'a str,
    pub stopped: bool,
    /// The outcome the pass settled, empty for none.
    pub settled: &'a str,
    pub started: i64,
    pub secs: i64,
    /// The seconds since the last mark: the step still running when the pass stopped.
    pub open: i64,
    pub steps: &'a str,
}

/// Write `s` as the newest line of its log, with `held` the headroom's held_by (a JSON array, else
/// none); the second stopped pass in a row pages. 1 when the log was not written, said.
pub(super) fn record_steps(s: &Steps, held: &str) -> i32 {
    // a run is one pass a process, so an outcome settled says this pass wrote the newest line
    let last = match s.stopped || s.settled.is_empty() {
        true => Value::Null,
        false => std::fs::read_to_string(state_file("passes.jsonl"))
            .ok()
            .and_then(|t| json::parse(t.lines().last()?))
            .unwrap_or(Value::Null),
    };
    let line = Value::obj(vec![
        ("ts", text(&clock::local_is(clock::now()))),
        ("host", text(s.host)),
        ("secs", Value::Num(s.secs as f64)),
        ("stopped", Value::Bool(s.stopped)),
        ("steps", text(s.steps)),
        ("open", Value::Num(s.open as f64)),
        ("outcome", last.at("outcome").clone()),
        ("gate", last.at("gate").clone()),
        ("started", Value::Num(s.started as f64)),
        (
            "held",
            json::parse(held)
                .filter(|h| matches!(h, Value::Arr(_)))
                .unwrap_or(Value::Null),
        ),
    ]);
    let Some(old) = fleet_store::store::read_or_set_aside(s.file) else {
        return 1;
    };
    let log = newest(&old, &line.to_json(), STEPS_KEEP);
    let rc = said("pass-steps", s.file, files::replace(s.file, &log));
    // the second in a row only, once a streak: the third and later page nothing
    if rc == 0 && s.stopped && pass_log::steps_cut(&log) == 2 {
        let slow = pass_log::slowest(s.steps, Some(s.open.max(0) as u64));
        let slow = slow.map_or(String::new(), |w| format!("{} {}s", w.name, w.secs));
        cut_page(s.host, &log, &slow, s.secs);
    }
    rc
}

/// `log` and `line` after it, its newest `keep` lines.
fn newest(log: &str, line: &str, keep: usize) -> String {
    let mut all: Vec<&str> = log.lines().collect();
    all.push(line);
    all[all.len().saturating_sub(keep)..].join("\n") + "\n"
}

/// The second pass in a row stopped having started nothing pages the human high: two such passes are
/// about an hour in which the queue did not move, and the hub's red line alone reached nobody
/// (ctl-hel1, 2026-12-17: 205 items queued, 0 started for hours, ar-10187). It names the holder, its
/// slowest step and the pin back to another lease home, the one move only the human makes.
fn cut_page(host: &str, log: &str, slowest: &str, secs: i64) {
    // the first pass of the streak
    let since = log.lines().rev().nth(1).and_then(json::parse);
    let since = since.and_then(|v| clock::iso_epoch(v.str_at("ts")));
    let since = since.map_or(String::new(), |t| {
        format!(" since {}", clock::local_clock(t))
    });
    let homes = sys::read(&[&lease_tool(), "homes"], None).out;
    // the usual pin first, this holder left out
    let home = homes.lines().find(|h| *h != host && !h.is_empty());
    let pin = home.map_or(String::new(), |h| {
        format!(" Move the lease: fleet-lease pin {h}")
    });
    let title = format!("Dispatch is stuck on {host}: 2 passes in a row stopped");
    let body = format!(
        "Nothing has started{since}: each pass hit its deadline. This one ran {secs}s, slowest step {slowest}.{pin}"
    );
    // unbounded here: the record is already written, and the unit's stop timeout ends a hung send
    let page = [
        "agent-notify",
        "-p",
        "high",
        "-d",
        "dispatch-passes-cut",
        "-t",
    ];
    let paged = run(&[&page[..], &[&title, &body]].concat(), &Opt::default());
    if paged.code != 0 {
        say(sys::TOOL, &format!("could not page: {title}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gate_is_the_first_clause_without_its_notes_projects_or_numbers() {
        let long = "cluster for home-config: hc-1 (infra: k3s nodes red, and this is cluster work), no item waits on run units or machine pace";
        for (why, want) in [
            (long, "cluster"),
            (
                "cluster for game, app: fix-game (x), every queue item waits",
                "cluster",
            ),
            ("held (agent-hold dispatch: a reboot)", "held by agent-hold"),
            (
                "queue item a-1 waits: load 91.2 over 64; more",
                "load N.N over N",
            ),
            ("budget: out (until 09:00)", "budget"),
            (
                "at 6 run units held, none free (this machine's memory room 0), starting nothing",
                "at N run units held, none free, starting nothing",
            ),
            ("no account has room", "no account has room"),
            ("", ""),
        ] {
            assert_eq!(gate(why), want, "{why}");
        }
        assert_eq!(gate(&"x".repeat(80)).len(), 60);
        // NEGATIVE CONTROL: a reason that is all notes is never an empty gate, which reads as a start
        assert_eq!(gate("(until late)"), "(until late)");
    }

    #[test]
    fn a_room_read_owes_no_more_than_its_picks_readied() {
        let line = |read: &str, picks| {
            let v = room_line(read, picks, "").unwrap();
            v.fields(&["runnable", "room", "live", "free", "wake"])
                .to_json()
        };
        let want = |room: &str, wake: &str| {
            format!(r#"{{"runnable":4,"room":{room},"live":7,"free":9,"wake":{wake}}}"#)
        };
        assert_eq!(line("1000 4 3 7 9", "1"), want("1", "null"));
        assert_eq!(line("1000 4 3 7 9 990", "5"), want("3", "990"));
        assert_eq!(line("1000 4 3 7 9 990", "0"), want("0", "990"));
        // the units of its runnable items come after the wake, "-" for none
        let units = |read: &str| {
            let v = room_line(read, "1", "").unwrap();
            v.fields(&["wake", "units"]).to_json()
        };
        assert_eq!(units("1000 4 3 7 9 - 6"), r#"{"wake":null,"units":6}"#);
        assert_eq!(units("1000 4 3 7 9 990 6"), r#"{"wake":990,"units":6}"#);
        assert_eq!(units("1000 4 3 7 9"), r#"{"wake":null,"units":null}"#);
        // NEGATIVE CONTROL: a read a fault stopped owes what fit, and one its launches emptied stays null
        assert_eq!(line("1000 4 3 7 9", "null"), want("3", "null"));
        assert_eq!(
            line("1000 4 null 7 9", "0"),
            r#"{"runnable":4,"room":null,"live":7,"free":null,"wake":null}"#
        );
        // a serve that readied nothing beside its launches is no read of the room; one with no room is
        assert_eq!(line("1000 4 3 7 9", "none"), want("null", "null"));
        assert_eq!(line("1000 4 0 7 9", "none"), want("0", "null"));
        for (read, picks) in [
            ("1000 4 x 7 9", "null"),
            ("1000 4 3", "null"),
            ("1000 4 3 7 9", "x"),
        ] {
            assert!(room_line(read, picks, "").is_none(), "{read} {picks}");
        }
    }

    #[test]
    fn a_read_with_room_0_and_work_names_the_hold_and_no_other_read_does() {
        let held =
            |read: &str, picks, why| room_line(read, picks, why).unwrap().at("held").to_json();
        let route = "claude: no account has room, so no source with room takes a-1 (claude: no account); and machine pace: x";
        assert_eq!(held("1000 4 3 7 9", "0", route), r#""route""#);
        assert_eq!(
            held("1000 4 3 7 9", "0", "machine pace: queue item a waits"),
            r#""pace""#
        );
        assert_eq!(
            held("1000 4 3 7 9", "0", "cluster for home-config: hc-1 (x)"),
            r#""cluster""#
        );
        assert_eq!(
            held("1000 4 3 7 9", "0", "no checkout here for web: w-1"),
            r#""checkout""#
        );
        assert_eq!(
            held(
                "1000 4 3 7 9",
                "0",
                "1 queue item(s) this pass picked wait for a free worktree slot"
            ),
            r#""slot""#
        );
        let live = "1 queue item(s) this pass picked are still live in a run of their own, and another start took 1";
        assert_eq!(held("1000 4 3 7 9", "0", live), r#""live""#);
        let taken = "another start took the 1 queue item(s) this pass picked";
        assert_eq!(held("1000 1 1 7 9", "0", taken), r#""taken""#);
        assert_eq!(held("1000 4 3 7 9", "0", "something new"), r#""other""#);
        let gate = "gate: held (agent-hold dispatch); a reboot";
        assert_eq!(held("1000 4 3 7 9", "0", gate), r#""hold""#);
        let gate = "gate: account usage unreadable (x)";
        assert_eq!(held("1000 4 3 7 9", "0", gate), r#""usage""#);
        // a read none fit names units with none free, else route, a fault's or a serve's too; a pick's
        // own why wins (ar-12441)
        assert_eq!(held("1000 4 0 7 0", "0", ""), r#""units""#);
        assert_eq!(held("1000 4 0 7 0", "null", ""), r#""units""#);
        assert_eq!(held("1000 4 0 7 9", "none", ""), r#""route""#);
        assert_eq!(held("1000 4 0 7 0", "0", route), r#""route""#);
        // NEGATIVE CONTROL: no reason, real room, no runnable item, a fault's or a serve's read with room: none
        assert_eq!(held("1000 4 3 7 9", "0", ""), "null");
        assert_eq!(held("1000 4 3 7 9", "1", route), "null");
        assert_eq!(held("1000 0 0 7 0", "0", ""), "null");
        assert_eq!(held("1000 4 3 7 9", "null", route), "null");
        assert_eq!(held("1000 4 3 7 9", "none", route), "null");
        assert_eq!(held("1000 4 null 7 9", "0", route), "null");
    }

    #[test]
    fn the_steps_log_keeps_its_newest_lines_the_new_one_last() {
        assert_eq!(newest("a\nb\nc\n", "d", 3), "b\nc\nd\n");
        assert_eq!(newest("", "d", 3), "d\n");
    }
}
