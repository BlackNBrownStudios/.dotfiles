//! The headroom verb: the window over the limits, how many more queue items a start could take now
//! (free run units, this machine's plus the workers' as a pass counts them, while every gate is
//! open, else 0 and the gate that holds), and the margin under the load cap. Nothing here raises a
//! limit. Each pass keeps a snapshot of it (HEADROOM), which a read with no `--live` serves while it
//! is younger than `--kept-min`: a read now asks every session's tmux and every worker, 80 s on the
//! lease holder at load 30 (2026-12-08, ar-7988).
//!
//! Its `fleet-dispatch store` ops run through place_store, the pass's machine table on stdin, with
//! the entry's settings as flags (pace.sh headroom_store): the load ops' (load.rs), live-held's
//! (live.rs), `--level`, `--scratch`, `--ingest`, `--headroom` (the snapshot), `--starved-min`, and
//! claude-only-items' `--cache` and `--ttl`.
//! headroom --kept-min M -- [--json] [--live]   the headroom as the lines a human reads, or its JSON
//! headroom-write --held F [--push P]           the pass's end: the headroom read now, F's held items
//!                                              (pass-held) as the items held, into the snapshot,
//!                                              then pushed to every peer as P under its state root;
//!                                              exit 1, the last snapshot kept, when it does not read

use super::active::item_sessions;
use super::gate::{gate_why, hold_why};
use super::held::{claude_only_of, could_start, pass_held};
use super::live::live_lines;
use super::load::{machine_why, pending_load, reading};
use super::op::{flags, int, Ops};
use super::pace::{acct_pick, gate_id, has_tag, num, other_room, units_on, Pick};
use super::place::Table;
use fleet_base::call::{emit, need, say, Call};
use fleet_base::clock;
use fleet_base::json::{self, text, tonumber, Value};
use std::path::Path;

/// The load ops' flags, live-held's, and headroom's own.
const FLAGS: &[&str] = flags!(
    super::load::FLAGS,
    super::live::FLAGS,
    &[
        "--level",
        "--scratch",
        "--ingest",
        "--headroom",
        "--starved-min",
        "--cache",
        "--ttl",
        "--kept-min",
        "--held",
        "--push",
    ],
);

pub(crate) const OPS: &Ops = &[
    ("headroom", FLAGS, 2, headroom_op),
    ("headroom-write", FLAGS, 0, write_op),
];

/// What headroom reads now, each once, for `doc`.
struct Reads {
    level: String,
    could: i64,
    runnable: i64,
    /// The run units this runner's own live sessions hold here, and the sessions started by hand.
    live: i64,
    hand: i64,
    own_free: i64,
    workers_free: i64,
    room_why: String,
    hosts: Value,
    /// The fleet state document's counts ({live, needs, working}), null when it does not read.
    counts: Value,
    cores: f64,
    max: f64,
    /// load, load1, busy, load15 as the pace-load op prints them, `-` for one unread.
    load: [String; 4],
    pending: Option<(i64, String)>,
    /// The gate's hold, empty when every gate is open.
    why: String,
    focus: String,
    focus_runnable: i64,
    starved_min: i64,
    /// The runnable items held, as pass-held answers.
    held: Value,
}

fn round2(x: f64) -> Value {
    Value::Num((x * 100.0).round() / 100.0)
}

/// A reading as a number, null for one unread (`-` or empty).
fn reading_num(s: &str) -> Value {
    match s {
        "" | "-" => Value::Null,
        s => tonumber(s).unwrap_or_default(),
    }
}

/// The headroom JSON over `r`, with held_kind, load_at_hold and held_by.
fn doc(r: &Reads) -> Value {
    let units_max = r.live + r.own_free.max(0);
    let total = r.counts.at("live").clone();
    let fleet_max = match total.as_f64() {
        Some(t) => Value::Num(t + r.own_free.max(0) as f64 + r.workers_free as f64),
        None => Value::Null,
    };
    let (load, starts, pend) = loads(r);
    let load_room = match (load.as_f64(), pend.as_f64()) {
        (Some(l), Some(p)) => round2(r.max * r.cores - l - p),
        _ => Value::Null,
    };
    let held = held_text(r, units_max, total.is_null());
    let kind = held_kind(&r.why, &held);
    let at_hold = match (load.as_f64(), pend.as_f64()) {
        (Some(l), Some(p)) if kind == "machine" && held.starts_with("load ") => round2(l + p),
        _ => Value::Null,
    };
    let num_of = |k: &str| r.counts.at(k).as_f64().map_or(Value::Null, Value::Num);
    let n = |x: i64| Value::Num(x as f64);
    Value::obj(vec![
        ("could_start", n(r.could)),
        ("level", text(&r.level)),
        ("runnable", n(r.runnable)),
        ("live_runs", n(r.live)),
        ("live_hand", n(r.hand)),
        ("units_max", n(units_max)),
        ("slots_free", n(r.own_free)),
        ("room_why", text(&r.room_why)),
        ("workers_free", n(r.workers_free)),
        ("hosts", r.hosts.clone()),
        ("fleet_max", fleet_max),
        ("total_live", num_of("live")),
        ("needs", num_of("needs")),
        ("working", num_of("working")),
        ("load", load),
        ("load1", reading_num(&r.load[1])),
        ("load15", reading_num(&r.load[3])),
        ("cpu_busy", reading_num(&r.load[2])),
        ("starting", starts),
        ("load_pending", pend),
        ("load_cap", round2(r.max * r.cores)),
        ("load_room", load_room),
        (
            "focus",
            Value::Arr(r.focus.split_whitespace().map(text).collect()),
        ),
        ("focus_runnable", n(r.focus_runnable)),
        ("starved_min", n(r.starved_min)),
        ("held", json::str_or_null(&held)),
        ("held_kind", json::str_or_null(kind)),
        ("load_at_hold", at_hold),
        ("held_by", held_by(&r.held, kind, r.runnable - r.could)),
    ])
}

/// The load read (null when the 1-min reading is unread), the starts the reading does not show yet
/// and the load they add (both null when the chain record does not read).
fn loads(r: &Reads) -> (Value, Value, Value) {
    let load = if r.load[1] == "-" {
        Value::Null
    } else {
        reading_num(&r.load[0])
    };
    let (starts, pend) = match &r.pending {
        Some((n, p)) => (Value::Num(*n as f64), tonumber(p).unwrap_or_default()),
        None => (Value::Null, Value::Null),
    };
    (load, starts, pend)
}

/// What holds a start: the gate's why, else unread sessions, full run units or nothing runnable.
fn held_text(r: &Reads, units_max: i64, unread: bool) -> String {
    if !r.why.is_empty() {
        r.why.clone()
    } else if unread {
        "live sessions unreadable: the fleet state document is missing or stale".into()
    } else if r.live >= units_max && r.workers_free <= 0 {
        let mem = if r.room_why.is_empty() {
            String::new()
        } else {
            format!(" (this machine's memory: {})", r.room_why)
        };
        format!("run units: every one of the {units_max} is used{mem}, and no worker has one free")
    } else if r.runnable == 0 {
        "nothing runnable".into()
    } else {
        String::new()
    }
}

/// The gate id of the hold: the gate's own, else `state` or `units` for headroom's holds.
fn held_kind<'a>(why: &'a str, held: &str) -> &'a str {
    match gate_id(why) {
        id if !why.is_empty() && !id.is_empty() => id,
        _ if held.starts_with("live sessions unreadable") => "state",
        _ if held.starts_with("run units") => "units",
        _ => "",
    }
}

/// The runnable items held, by gate id and cause, most first: `rec`'s, and those it does not name
/// (`open`, the runnable less those that could start, less rec's) under the pass-wide hold `kind`.
/// One held row: `n` items held by `kind`, its own cause.
fn held_row(kind: &str, n: i64) -> Value {
    let k = text(kind);
    Value::obj(vec![
        ("kind", k.clone()),
        ("cause", k),
        ("n", json::count(n as usize)),
    ])
}

fn held_by(rec: &Value, kind: &str, open: i64) -> Value {
    let rest = open
        - rec
            .items()
            .iter()
            .map(|r| r.at("n").f() as i64)
            .sum::<i64>();
    let mut all = rec.items().to_vec();
    if !kind.is_empty() && rest > 0 {
        all.push(held_row(kind, rest));
    }
    let groups = json::group_by(all, |r| {
        Value::Arr(vec![r.at("kind").clone(), r.at("cause").clone()])
    });
    let rows = groups.into_iter().map(|g| {
        let mut first = g[0].clone();
        first.put("n", Value::Num(g.iter().map(|r| r.at("n").f()).sum()));
        first
    });
    let key = |r: &Value| {
        Value::Arr(vec![
            Value::Num(-r.at("n").f()),
            r.at("kind").clone(),
            r.at("cause").clone(),
        ])
    };
    Value::Arr(json::sort_by(rows.collect(), key))
}

/// The headroom JSON as the lines a human reads; `settle` is the minutes a start counts.
fn lines(d: &Value, settle: &str) -> String {
    let t = |k: &str| d.at(k).text();
    let or_q = |k: &str| if d.at(k).is_null() { "?".into() } else { t(k) };
    let held = if d.at("held").truthy() {
        format!(", held: {}", t("held"))
    } else {
        String::new()
    };
    let room = match t("room_why") {
        w if w.is_empty() || d.at("room_why").is_null() => "unread".into(),
        w => w,
    };
    let busy = if d.at("cpu_busy").is_null() {
        String::new()
    } else {
        let (a, b, c) = (t("load1"), t("load15"), t("cpu_busy"));
        format!(" (1-min load {a}, 15-min {b}, {c} cores busy; the pace reads the lower while the 15-min load is within it)")
    };
    let plus = if d.at("starting").f() > 0.0 {
        format!(
            " plus {} for {} started in the last {settle} min",
            t("load_pending"),
            t("starting")
        )
    } else {
        String::new()
    };
    let mut out = vec![
        format!("could start now: {} of {} runnable (a pass starts what the gates allow, level {}){held}", t("could_start"), t("runnable"), t("level")),
        format!("  sessions:  {} live Claude sessions, {} more wait on the human", or_q("total_live"), or_q("needs")),
        format!("  run units: {}/{} used (this machine's memory: {room}), {} free (heavy 2, light 1), {} more free on the workers, {} more started by hand", t("live_runs"), t("units_max"), t("slots_free"), t("workers_free"), t("live_hand")),
        format!("  load:      {}{busy}{plus} of a {} cap, {} room", or_q("load"), t("load_cap"), or_q("load_room")),
    ];
    let focus = d.at("focus").items();
    if !focus.is_empty() {
        let words: Vec<String> = focus.iter().map(Value::text).collect();
        let n = t("focus_runnable");
        out.push(format!(
            "  focus:     {}, whose release windows run as sprints; {n} runnable item(s) of it",
            words.join(" ")
        ));
    }
    out.iter().map(|l| format!("{l}\n")).collect()
}

/// acct_room over `rows` (claude-acct room --json) on `floor`: 0 room, 1 none (and why), 2 unread.
fn acct_room(rows: &Value, floor: &str) -> (i32, String) {
    match acct_pick(rows, floor) {
        Pick::Account(..) => (0, String::new()),
        Pick::None(unread, why) => (if unread { 2 } else { 1 }, why),
        Pick::Unread => (2, "claude-acct room --json gave no answer".into()),
    }
}

/// The gate a pass reads (pace.sh gate): the dispatch hold, else every closed gate named; this
/// machine's pace holds nothing while a worker takes a session. For a `review` the hold is none.
fn gate(
    c: &Call,
    t: &Table,
    rows: &Value,
    record: Option<&str>,
    review: bool,
) -> Result<String, String> {
    let held = hold_why(review);
    if !held.is_empty() {
        return Ok(held);
    }
    let (room, acct) = acct_room(rows, "");
    let mut machine = machine_why(c, record)?;
    if !machine.is_empty() && t.remote_open() {
        machine.clear();
    }
    let other = || other_room(rows, &t.harnesses);
    Ok(gate_why(&room.to_string(), &acct, other, &machine))
}

/// As pass-held answers, the items claude alone may run while no account has room now (on the
/// class floor too, a short one: it lifts a pace alone); another source's room leaves them open.
fn room_held(c: &Call, rows: &Value, items: &[Value]) -> Result<Value, String> {
    if acct_room(rows, "").0 != 1 {
        return Ok(Value::Arr(Vec::new()));
    }
    let short = acct_room(rows, "class").0 != 0;
    let n = claude_only_of(items, need(c, "--cache")?, int(c, "--ttl")?, short).len();
    Ok(Value::Arr(if n == 0 {
        Vec::new()
    } else {
        vec![held_row("room", n as i64)]
    }))
}

/// The active queue items (snap.rs active), None when they do not read.
fn active_items(scratch: &str) -> Option<Vec<Value>> {
    let (rc, active) = super::snap::active(scratch);
    json::slurp(&active, "active items")
        .ok()
        .filter(|_| rc == 0)
}

/// The fleet state document's counts, None when it does not read or the run types do not.
fn counts(c: &Call) -> Result<Option<Value>, String> {
    Ok(match need(c, "--profiles")? {
        "ok" => super::live::read(c)?.and_then(|d| crate::live_sessions::counts(&d)),
        _ => None,
    })
}

/// The runnable items held: the pass's record `held` of them (PASS_HELD), else room_held's.
fn held_items(
    c: &Call,
    held: Option<&str>,
    rows: &Value,
    items: &[Value],
) -> Result<Value, String> {
    Ok(match held {
        // an unreadable record is none, as the bash's `cat 2>/dev/null` read it
        Some(f) => pass_held(
            &String::from_utf8_lossy(&std::fs::read(f).unwrap_or_default()),
            items,
        ),
        None => room_held(c, rows, items)?,
    })
}

/// The run units this runner's own live sessions hold here, and the count started by hand.
fn sessions(c: &Call, t: &Table, active: &[Value]) -> Result<(i64, i64), String> {
    let sessions = item_sessions(active, &t.me).join("\n");
    let live = units_on(&live_lines(c, true, &sessions)?.join("\n"), "");
    Ok((live, live_lines(c, false, &sessions)?.len() as i64))
}

/// The run units free here and on the workers, as a pass counts them: the probe filled when the
/// table holds none, this machine's row at its own room with none taken.
fn free(t: &mut Table) -> (i64, i64) {
    if t.probed().next().is_none() {
        super::probe::fill(t);
    }
    let workers_free = t.workers_free();
    let me = t.me.clone();
    let room = t.own_room();
    t.set("room", &me, &room);
    t.set("taken", &me, "0");
    (t.free(&me), workers_free)
}

/// The queue's runnable items, None, said, when the active items or the queue do not read.
fn runnable(active: Option<Vec<Value>>, scratch: &str) -> Option<Vec<Value>> {
    let queue = active
        .ok_or_else(|| "runnable: lock_holders could not read the active items".to_string())
        .and_then(|a| super::locks::runnable_kept(&a, scratch));
    match queue {
        Ok(items) => Some(items),
        Err(why) => {
            say("fleet-dispatch", &why);
            say("headroom", "the queue's runnable items could not be read");
            None
        }
    }
}

/// The projects on `#prio/focus` (`notes projects --prios`), space-separated, and how many of
/// `items` are theirs.
fn focus(items: &[Value]) -> (String, i64) {
    let focus = super::rowfacts::focus_projects(
        &super::sys::read(&["notes", "projects", "--prios"], None).out,
    );
    let mine = |it: &&Value| {
        focus
            .split_whitespace()
            .any(|p| p == it.at("project").text())
    };
    let n = items.iter().filter(mine).count() as i64;
    (focus, n)
}

/// The items the gate's `why` leaves to start: all with none, under the dispatch hold the validate ones once
/// `review`, the gate as they read it, is open too (kickpace.rs review_floor_start), else none.
fn open_items(
    why: &str,
    items: &[Value],
    review: impl FnOnce() -> Result<String, String>,
) -> Result<Vec<Value>, String> {
    if why.is_empty() {
        return Ok(items.to_vec());
    }
    if gate_id(why) != "hold" || !review()?.is_empty() {
        return Ok(Vec::new());
    }
    let reviews = items.iter().filter(|it| has_tag(it, "validate"));
    Ok(reviews.cloned().collect())
}

/// The headroom read now; None, said, when the runnable queue does not read. `held` is the pass's
/// record of the items it held (PASS_HELD), else room_held judges them.
fn now(c: &Call, held: Option<&str>) -> Result<Option<Value>, String> {
    let mut t = Table::load(c)?;
    let rows = json::parse(super::sys::acct(&["room", "--json"]).out.trim()).unwrap_or_default();
    let scratch = c.flag("--scratch").unwrap_or("");
    let active = active_items(scratch);
    let counts = counts(c)?;
    let (live, hand) = sessions(c, &t, active.as_deref().unwrap_or_default())?;
    let (own_free, workers_free) = free(&mut t);
    let me = t.me.clone();
    let slots = if counts.is_some() {
        own_free.max(0) + workers_free
    } else {
        0
    };
    let r = reading(c)?;
    let (rc, log) = super::snap::record(scratch, need(c, "--ingest")?);
    let record = (rc == 0).then_some(log.as_str());
    let pending = pending_load(c, &r, record)?;
    let Some(items) = runnable(active, scratch) else {
        return Ok(None);
    };
    let runnable = items.len() as i64;
    let why = gate(c, &t, &rows, record, false)?;
    let open = open_items(&why, &items, || gate(c, &t, &rows, record, true))?;
    let open_held = held_items(c, held, &rows, &open)?;
    let could = could_start(slots, open.len() as i64, Some(&open_held));
    let held = held_items(c, held, &rows, &items)?;
    let (focus, focus_runnable) = focus(&items);
    Ok(Some(doc(&Reads {
        level: need(c, "--level")?.into(),
        could,
        runnable,
        live,
        hand,
        own_free,
        workers_free,
        room_why: t.room_why(&me).into(),
        hosts: super::hostrows::sizes(&t),
        counts: counts.unwrap_or_default(),
        cores: num(need(c, "--cores")?),
        max: num(need(c, "--max")?),
        load: [r.load(), r.load1(), r.busy(), r.load15()].map(String::from),
        pending,
        why,
        focus_runnable,
        focus,
        starved_min: int(c, "--starved-min")?,
        held,
    })))
}

/// `headroom`: the last pass's snapshot while it is younger than --kept-min, else the headroom read
/// now; the text form of a kept one ends on the line that says which pass it is from.
fn headroom_op(c: &Call) -> Result<i32, String> {
    let has = |w: &str| c.words.iter().any(|x| x == w);
    let file = need(c, "--headroom")?;
    let kept = match has("--live") {
        true => None,
        false => super::status::kept(Path::new(file), int(c, "--kept-min")?)
            .and_then(|t| json::parse(t.trim())),
    };
    let from_kept = kept.is_some();
    let Some(d) = kept.map_or_else(|| now(c, None), |d| Ok(Some(d)))? else {
        return Ok(1);
    };
    if has("--json") {
        emit(d.to_json());
        return Ok(0);
    }
    print!("{}", lines(&d, need(c, "--settle-min")?));
    let at = from_kept
        .then(|| std::fs::metadata(file).and_then(|m| m.modified()).ok())
        .flatten()
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok());
    if let Some(at) = at {
        let at = at.as_secs() as i64;
        let (clock_at, ago) = (clock::local_clock(at), (clock::now() - at) / 60);
        emit(format!(
            "  kept:      from the pass at {clock_at}, {ago} min ago; --live reads now"
        ));
    }
    Ok(0)
}

/// `file` holds `body` whole or is left as it was: the body is read in full before any write, and the temp
/// beside it is renamed into place or removed, so a pass killed in its read leaves no temp in the synced
/// store (ar-10960).
pub(super) fn write_file(file: &str, body: &str) -> bool {
    agent_core::files::replace(std::path::Path::new(file), body).is_ok()
}

/// `headroom-write`: the headroom read now with the pass's held items, written whole beside the
/// snapshot and renamed into place, so a pass killed in the read leaves the last one (ar-10960),
/// then pushed to every peer: off the holder stats --room reads that copy (stats.rs), as the hop
/// back needs a login there that hp-victus has not (ar-8965). A peer that does not answer keeps its
/// last copy, which ages past PASS_STALE_MIN; the pass goes on either way.
fn write_op(c: &Call) -> Result<i32, String> {
    let held = need(c, "--held")?;
    let Some(d) = now(c, Some(held).filter(|f| !f.is_empty()))? else {
        return Ok(1);
    };
    let body = format!("{}\n", d.to_json());
    if !write_file(need(c, "--headroom")?, &body) {
        return Ok(1);
    }
    let push = c.flag("--push").unwrap_or("");
    if !push.is_empty() {
        let roster = fleet_store::hosts::roster_text();
        let peers =
            fleet_store::hosts::but(&json::values(&roster), &fleet_store::hosts::this_host());
        std::thread::scope(|s| {
            for h in &peers {
                let (roster, body) = (&roster, &body);
                s.spawn(move || crate::host_ssh::put(h, push, &[], body, roster));
            }
        });
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    // fleet_dispatch_run_gates_part5.bats "a pass killed in its headroom read leaves no temp in the synced
    // store" (ar-10960), now that the read and the write are one process.
    #[test]
    fn a_write_leaves_the_file_alone_in_the_store_and_a_failed_one_leaves_no_temp() {
        let dir = std::env::temp_dir().join(format!("headroom-write-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("headroom.json");
        let f = file.to_str().unwrap();
        assert!(write_file(f, "{\"units_max\":4}\n"));
        let names = |d: &std::path::Path| {
            std::fs::read_dir(d)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&dir), vec!["headroom.json"]);
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "{\"units_max\":4}\n"
        );
        // NEGATIVE CONTROL: a rename that fails (the target is a directory) removes its temp.
        let sub = dir.join("sub");
        std::fs::create_dir_all(sub.join("headroom.json")).unwrap();
        assert!(!write_file(
            sub.join("headroom.json").to_str().unwrap(),
            "x"
        ));
        assert_eq!(names(&sub), vec!["headroom.json"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn reads() -> Reads {
        Reads {
            level: "normal".into(),
            could: 2,
            runnable: 5,
            live: 3,
            hand: 1,
            own_free: 2,
            workers_free: 1,
            room_why: "its memory".into(),
            hosts: Value::Arr(Vec::new()),
            counts: json::parse(r#"{"live":4,"needs":1,"working":3}"#).unwrap(),
            cores: 16.0,
            max: 0.8,
            load: ["6.5".into(), "7.0".into(), "6.5".into(), "5.0".into()],
            pending: Some((1, "0.5".into())),
            why: String::new(),
            focus: "dotfiles".into(),
            focus_runnable: 1,
            starved_min: 45,
            held: json::parse(r#"[{"kind":"room","cause":"room","n":1}]"#).unwrap(),
        }
    }

    #[test]
    fn the_doc_counts_the_room_and_the_load_margin() {
        let d = doc(&reads());
        assert_eq!(d.at("units_max").f(), 5.0);
        assert_eq!(d.at("fleet_max").f(), 7.0);
        assert_eq!(d.at("load_cap").f(), 12.8);
        assert_eq!(d.at("load_room").f(), 5.8);
        assert_eq!(d.at("cpu_busy").f(), 6.5);
        assert!(d.at("held").is_null() && d.at("held_kind").is_null());
        // NEGATIVE CONTROL: the starts unknown leave the room unknown, never the cap less the load
        let d = doc(&Reads {
            pending: None,
            ..reads()
        });
        assert!(d.at("load_room").is_null() && d.at("starting").is_null());
        // an unread 1-min load is no load, and an unread busy no cpu_busy
        let load = ["".into(), "-".into(), "-".into(), "-".into()];
        let d = doc(&Reads { load, ..reads() });
        assert!(d.at("load").is_null() && d.at("cpu_busy").is_null() && d.at("load1").is_null());
    }

    #[test]
    fn the_hold_is_the_gate_else_the_state_the_units_or_nothing_runnable() {
        let d = doc(&Reads {
            counts: Value::Null,
            ..reads()
        });
        assert_eq!(d.at("held_kind").text(), "state");
        assert!(d.at("fleet_max").is_null() && d.at("total_live").is_null());
        let d = doc(&Reads {
            own_free: 0,
            workers_free: 0,
            ..reads()
        });
        assert_eq!(
            d.at("held").text(),
            "run units: every one of the 3 is used (this machine's memory: its memory), and no worker has one free"
        );
        assert_eq!(d.at("held_kind").text(), "units");
        let d = doc(&Reads {
            runnable: 0,
            could: 0,
            held: Value::Arr(Vec::new()),
            ..reads()
        });
        assert_eq!(d.at("held").text(), "nothing runnable");
        assert!(d.at("held_kind").is_null());
        let why = "load 13.0 on 16 cores is over the 0.8 pace".to_string();
        let d = doc(&Reads {
            why: why.clone(),
            could: 0,
            ..reads()
        });
        assert_eq!(
            (d.at("held").text(), d.at("held_kind").text()),
            (why, "machine".into())
        );
        assert_eq!(d.at("load_at_hold").f(), 7.0);
    }

    #[test]
    fn the_dispatch_hold_leaves_the_validate_items_open_and_any_other_gate_none() {
        let items = json::values(
            r#"{"slug":"a"}
{"slug":"v","tags":"tier3 validate"}"#,
        );
        let hold = "held (agent-hold dispatch) by agent-1: a full line";
        let open = |why: &str, review: &str| -> Vec<String> {
            let left = open_items(why, &items, || Ok(review.into())).unwrap();
            left.iter().map(|i| i.at("slug").text()).collect()
        };
        assert_eq!(open("", "unread"), ["a", "v"]);
        assert_eq!(open(hold, ""), ["v"]);
        // NEGATIVE CONTROL: a gate that holds a review too, or a wait that is not the hold, leaves none.
        assert!(open(hold, "load 30 over 12").is_empty());
        assert!(open("load 30 over 12", "").is_empty());
    }

    #[test]
    fn held_by_groups_the_record_and_counts_the_rest_under_the_pass_wide_hold() {
        let rec = json::parse(r#"[{"kind":"room","cause":"room","n":1},{"kind":"files","cause":"lock","n":2},{"kind":"room","cause":"room","n":2}]"#).unwrap();
        let by = held_by(&rec, "machine", 9);
        assert_eq!(
            by.to_json(),
            r#"[{"kind":"machine","cause":"machine","n":4},{"kind":"room","cause":"room","n":3},{"kind":"files","cause":"lock","n":2}]"#
        );
        // NEGATIVE CONTROL: no pass-wide hold, or nothing left over, adds no row
        assert_eq!(held_by(&rec, "", 9).items().len(), 2);
        assert_eq!(held_by(&rec, "machine", 5).items().len(), 2);
    }

    #[test]
    fn the_text_names_each_limit_and_marks_an_unread_one() {
        let d = doc(&reads());
        let out = lines(&d, "5");
        let l: Vec<&str> = out.lines().collect();
        assert_eq!(
            l[0],
            "could start now: 2 of 5 runnable (a pass starts what the gates allow, level normal)"
        );
        assert_eq!(
            l[1],
            "  sessions:  4 live Claude sessions, 1 more wait on the human"
        );
        assert!(
            l[2].starts_with("  run units: 3/5 used (this machine's memory: its memory), 2 free")
        );
        assert!(l[3].contains(" plus 0.5 for 1 started in the last 5 min of a 12.8 cap, 5.8 room"));
        assert_eq!(
            l[4],
            "  focus:     dotfiles, whose release windows run as sprints; 1 runnable item(s) of it"
        );
        let d = doc(&Reads {
            counts: Value::Null,
            pending: None,
            room_why: String::new(),
            focus: String::new(),
            ..reads()
        });
        let out = lines(&d, "5");
        assert!(out.contains("held: live sessions unreadable"));
        assert!(out.contains("  sessions:  ? live Claude sessions, ? more wait"));
        assert!(out.contains("memory: unread") && out.contains(", ? room"));
        assert_eq!(out.lines().count(), 4);
    }

    #[test]
    fn acct_room_is_room_none_with_its_why_or_unread() {
        let rows = |s: &str| json::parse(s).unwrap();
        let picked = rows(r#"{"pick":"a","accounts":[{"name":"a","dir":"/a"}]}"#);
        assert_eq!(acct_room(&picked, ""), (0, String::new()));
        let spent = rows(
            r#"{"pick":null,"why":"all spent","accounts":[{"name":"a","state":"ok","room":{"reasons":["pace"]}}]}"#,
        );
        assert_eq!(acct_room(&spent, ""), (1, "all spent".into()));
        // the class floor lifts a pace-only refusal: room on it, none without it
        assert_eq!(acct_room(&spent, "class").0, 0);
        let unread = rows(r#"{"pick":null,"accounts":[{"name":"a","state":"unread"}]}"#);
        assert_eq!(acct_room(&unread, "").0, 2);
        assert_eq!(
            acct_room(&Value::Null, ""),
            (2, "claude-acct room --json gave no answer".into())
        );
    }
}
