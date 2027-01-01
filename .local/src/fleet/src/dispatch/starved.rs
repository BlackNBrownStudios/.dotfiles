//! The starved probe (P273 of the port plan; the former status.sh cmd_starved and starved_run): what
//! `fleet-dispatch starved` prints and records. The walk's facts that bash alone still holds (the
//! runnable queue, the gate's words, the room read, the free run units) come in as flags; every file
//! the probe reads, and the board rows it counts, it reads here.
//!
//! Its `fleet-dispatch store` op: starved <flags>, the walk's frame on stdin: the probe's text on
//! stdout and its exit (0 nothing starved, 1 starved, 2 unreadable); its record rewritten.

use super::heldrows::held_queued;
use super::marks::human_urgent;
use super::op::Ops;
use super::picks::{open_picks, unjudged_rows};
use super::route::here_checkout_why;
use super::runnow::{runs_now, slurp, starved_items};
use super::starve::{queue_twins, starve_record};
use super::status::{kept, row_state_failing, stalled_most};
use crate::stopped_line::stopped;
use fleet_base::call::{emit, need, Call};
use fleet_base::clock;
use fleet_base::json::{self, Value};
use fleet_base::var;
use std::path::Path;

/// A board read the probe makes only when a branch asks for it: its rows, or Err when it failed.
type Rows<'a> = &'a dyn Fn() -> Result<Vec<String>, ()>;

/// What a probe reads: the walk's facts and the files, each read once up front.
pub struct Facts<'a> {
    pub now: i64,
    /// DISPATCH_STARVED_MIN.
    pub min: i64,
    pub fresh_h: f64,
    pub queue: String,
    pub queue_rc: i32,
    /// `stage_held dispatch` held: the hold's words are the gate's.
    pub dispatch_held: bool,
    pub gate: String,
    pub room: i32,
    pub live_counts: String,
    /// The run units free on every machine at the last pass's end; None when that read is stale or missing.
    pub free: Option<i64>,
    pub started: Option<i64>,
    pub last_pass: String,
    pub promote_held: bool,
    pub stopped: String,
    pub row_state: Option<String>,
    pub row_state_prev: Option<String>,
    pub unowned_log: String,
    pub fill_rec: String,
    pub passes: String,
    pub verdicts_mtime: i64,
    pub store_root: String,
    pub held: Vec<String>,
    /// Queued items held on the `checkout` gate since before the window, a line each.
    pub checkout: Vec<String>,
    pub picks: Rows<'a>,
    pub unjudged: Rows<'a>,
}

impl Facts<'_> {
    /// The live dispatch sessions when they hold every run unit: a working fleet, not a blocked one. None
    /// with a unit free, with either count unread, and with no dispatch session live to hold them.
    fn full(&self) -> Option<i64> {
        let live = json::values(&self.live_counts).into_iter().next()?;
        let n = live.at("dispatch").as_f64()? as i64;
        (self.free? <= 0 && n > 0).then_some(n)
    }
}

/// One probe's output lines and the branches it marked.
#[derive(Default)]
struct Run {
    out: Vec<String>,
    marks: Vec<String>,
}

impl Run {
    fn say(&mut self, s: impl Into<String>) {
        self.out.push(s.into());
    }

    fn indent(&mut self, text: &str) {
        for l in text.lines() {
            self.out.push(format!("  {l}"));
        }
    }

    fn mark(&mut self, branches: &[&str]) {
        self.marks.extend(branches.iter().map(|b| (*b).to_string()));
    }
}

/// `date -d @t '+%Y-%m-%d %H:%M'`.
fn stamp(t: i64) -> String {
    clock::local_minute(t).replacen('T', " ", 1)
}

/// The rows' ids and moves the last pass's record names: `project\tkey` of each row that was not
/// live and had a move.
fn was_moving(prev: &Value) -> Vec<String> {
    prev.at("rows")
        .items()
        .iter()
        .filter(|r| !r.at("live").truthy() && r.at("move") != &Value::Null)
        .map(|r| format!("{}\t{}", r.at("project").text(), r.at("key").text()))
        .collect()
}

/// stuck_rows: one `<id> (<project>, <state>): <why>` line per open agent row the last pass's
/// row-state record reads as unowned that nothing will move.
fn stuck_rows(f: &Facts) -> Vec<String> {
    let Some(rec) = f
        .row_state
        .as_deref()
        .and_then(|t| json::values(t).into_iter().next())
    else {
        return Vec::new();
    };
    let was = f
        .row_state_prev
        .as_deref()
        .and_then(|t| json::values(t).into_iter().next())
        .map(|p| was_moving(&p))
        .unwrap_or_default();
    let room = !f.promote_held;
    rec.at("rows")
        .items()
        .iter()
        .filter(|r| !r.at("live").truthy())
        .filter(|r| {
            let mv = r.at("move");
            r.at("why").text().contains(" never clears: ")
                || (mv != &Value::Null
                    && mv.as_str() != Some("settle")
                    && room
                    && was.contains(&format!(
                        "{}\t{}",
                        r.at("project").text(),
                        r.at("key").text()
                    )))
        })
        .map(|r| {
            format!(
                "{} ({}, {}): {}",
                r.at("key").text(),
                r.at("project").text(),
                r.at("state").text(),
                r.at("why").text()
            )
        })
        .collect()
}

/// The two last records of the unowned log when both read above 0 on a routed pass, the latest
/// under `min` minutes old, and the keys unowned with no move on both of them.
fn unowned_pair(log: &str, now: i64, min: i64) -> Option<(Value, Value, Vec<Value>)> {
    let lines: Vec<&str> = log.lines().collect();
    let tail = &lines[lines.len().saturating_sub(2)..];
    let recs: Option<Vec<Value>> = tail.iter().map(|l| json::parse(l)).collect();
    let (a, b) = match recs?.as_slice() {
        [a, b] => (a.clone(), b.clone()),
        _ => return None,
    };
    let over = |v: &Value| v.at("over") == &Value::Bool(true);
    let ts = b
        .at("ts")
        .as_str()
        .and_then(|t| clock::from_utc_iso(t).ok())
        .unwrap_or(0);
    if !(over(&a) && over(&b) && a.at("routed") == &Value::Bool(true) && ts >= now - min * 60) {
        return None;
    }
    let first = a.at("nomove").items();
    let both: Vec<Value> = b
        .at("nomove")
        .items()
        .iter()
        .filter(|k| first.contains(k))
        .cloned()
        .collect();
    (!both.is_empty()).then_some((a, b, both))
}

/// unowned_streak: two lines when the last two passes both left rows unowned that no route moves.
fn unowned_streak(f: &Facts) -> Vec<String> {
    let Some((a, b, both)) = unowned_pair(&f.unowned_log, f.now, f.min) else {
        return Vec::new();
    };
    let shown: Vec<String> = both.iter().take(20).map(Value::text).collect();
    let more = if both.len() > 20 { ", ..." } else { "" };
    vec![
        format!("rows unowned with no move on two passes in a row: {}{more}", shown.join(", ")),
        format!(
            "board_unowned_rows read {} then {}, above 0, with rows no route moves unowned on both passes (fleet-dispatch row-state --dry-run says why)",
            a.at("board_unowned_rows").text(),
            b.at("board_unowned_rows").text()
        ),
    ]
}

/// starts_failing: one line when the run passes since `cut` failed at least two starts and more
/// than they made.
fn starts_failing(f: &Facts, cut: i64) -> Option<String> {
    let (mut failed, mut made) = (0i64, 0f64);
    for v in f.passes.lines().filter_map(json::parse) {
        if v.at("ts").as_str().and_then(clock::epoch).unwrap_or(0) < cut {
            continue;
        }
        if v.at("outcome").as_str() == Some("FAILED")
            && v.at("gate").as_str() == Some("a start failed")
        {
            failed += 1;
        }
        made += v.at("started").as_f64().unwrap_or(0.0);
    }
    (failed >= 2 && failed as f64 > made).then(|| {
        format!(
            "run passes failed {failed} start(s) and made {} in the last {} min (the failures: agentctl logs fleet-dispatch, grep \"could not start\")",
            json::num(made),
            f.min
        )
    })
}

/// fill_held_streak: one line when every real pass since before `cut` held its fill on a board
/// behind origin and the board has rows a pass would pick; Err when those rows could not be read.
fn fill_held_streak(f: &Facts, cut: i64) -> Result<Option<String>, ()> {
    let mut w = f.fill_rec.split_whitespace();
    let num = |s: Option<&str>| {
        s.filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse::<i64>().ok())
    };
    let (Some(n), Some(first), Some(last)) = (num(w.next()), num(w.next()), num(w.next())) else {
        return Ok(None);
    };
    if n < 1 || !(first < cut && last >= cut) {
        return Ok(None);
    }
    let rows = (f.picks)()?;
    if rows.is_empty() {
        return Ok(None);
    }
    Ok(Some(format!(
        "the fill held on {n} passes in a row since {}: this store could not be brought up to origin, so {} board row(s) a pass would pick wait unpromoted (the fill held lines: agentctl logs fleet-dispatch; the sync's: {}/.sync/sync.log)",
        &clock::local_minute(first)[11..],
        rows.len(),
        f.store_root
    )))
}

/// board_starved: a line naming the unjudged rows when the board has some and no verdict was
/// written since `cut`; Err when the rows could not be read.
fn board_starved(f: &Facts, cut: i64) -> Result<Option<String>, ()> {
    if f.verdicts_mtime >= cut {
        return Ok(None);
    }
    let rows = (f.unjudged)()?;
    if rows.is_empty() {
        return Ok(None);
    }
    let since = if f.verdicts_mtime == 0 {
        "never".to_string()
    } else {
        format!(
            "{}{}",
            clock::local_minute(f.verdicts_mtime),
            clock::offset(f.verdicts_mtime, ":")
        )
    };
    Ok(Some(format!(
        "{} board rows unjudged, none judged since {since}",
        rows.len()
    )))
}

/// starved_side: the stalled, held, failing and fill lines, the stuck rows under their header and
/// the KPI lines; 1 when there is any, else `unread` (2 prints `unreadable:`).
fn side(f: &Facts, r: &mut Run, e: &Side, unread: i32) -> i32 {
    let stalled = f
        .full()
        .and_then(|_| stalled_most(&f.live_counts))
        .unwrap_or_default();
    let held = f.held.join("\n");
    if e.dead.is_empty()
        && e.kpi.is_empty()
        && e.fill.is_empty()
        && e.failing.is_empty()
        && stalled.is_empty()
        && held.is_empty()
        && f.checkout.is_empty()
    {
        if unread != 0 {
            r.say("unreadable: the walk of the open rows failed");
        }
        return unread;
    }
    if !stalled.is_empty() {
        r.mark(&["stalled"]);
        r.say(stalled);
    }
    held_lines(f, r, &held);
    if !e.failing.is_empty() {
        r.mark(&["failing"]);
        r.say(e.failing.clone());
    }
    if !e.fill.is_empty() {
        r.mark(&["fill"]);
        r.say(e.fill.clone());
    }
    for l in e.dead.iter() {
        let key = l.split_whitespace().next().unwrap_or("");
        r.marks.push(format!("row:{key}"));
    }
    if !e.kpi.is_empty() {
        for k in unowned_pair(&f.unowned_log, f.now, f.min)
            .map(|p| p.2)
            .unwrap_or_default()
        {
            r.marks.push(format!("row:{}", k.text()));
        }
    }
    if !e.dead.is_empty() {
        r.say("board rows gated on what can never clear, or that route did not move on two passes in a row: (fleet-dispatch row-state --dry-run says why; a dead gate: notes ptask <project> --owner agent tag --remove <gate> <id>, plus --add the gate that replaced it, or drop the row)");
        r.indent(&e.dead.join("\n"));
    }
    for l in &e.kpi {
        r.say(l.clone());
    }
    1
}

/// The held and checkout branches' lines of starved_side.
fn held_lines(f: &Facts, r: &mut Run, held: &str) {
    if !held.is_empty() {
        r.mark(&["held"]);
        r.say(format!("queue items held over {} min on what their board row could carry (reap returns them, a PR or branch kept on the item its row's promote reopens; agentctl logs fleet-dispatch, grep \"held item\", says why one stayed):", f.min));
        r.indent(held);
    }
    if !f.checkout.is_empty() {
        r.mark(&["checkout"]);
        r.say(format!("queue items held over {} min for a checkout this machine lacks, and no fleet worker with one takes them (clone the repo here, or on a worker that runs the item):", f.min));
        r.indent(&f.checkout.join("\n"));
    }
}

/// The streak and failure reads starved_side prints.
struct Side {
    dead: Vec<String>,
    kpi: Vec<String>,
    fill: String,
    failing: String,
}

/// The human's urgent items, fresh asks and approved plan phases queued before `cut`, one line each.
fn human_waiting(f: &Facts, queued: &[Value], cut: i64) -> String {
    let mine: Vec<&Value> =
        human_urgent(queued, f.now, f.fresh_h, "", fleet_store::plans::superseded)
            .unwrap_or_default()
            .into_iter()
            .filter(|i| {
                i.at("t") != &Value::Null && json::cmp(i.at("t"), &Value::Num(cut as f64)).is_lt()
            })
            .collect();
    let human: Vec<String> = mine
        .iter()
        .map(|i| {
            let why = if i.at("plan").truthy() && !i.at("plan").text().is_empty() {
                "a ready phase of a plan the human approved"
            } else if i.at("priority").as_str() == Some("urgent") {
                "urgent from the human"
            } else {
                "an ask the human made"
            };
            format!(
                "{} ({why}, queued {})",
                i.at("slug").text(),
                i.at("queued").text()
            )
        })
        .collect();
    human.join("\n")
}

/// The closing line of a trip: the last run start and the last pass.
fn last_line(f: &Facts) -> String {
    let last = f
        .started
        .map_or_else(|| "none in the record".to_string(), stamp);
    let pass = if f.last_pass.is_empty() {
        "none recorded"
    } else {
        f.last_pass.as_str()
    };
    format!("last run start: {last}; last pass: {pass}")
}

/// Held by load only when every closed gate is a load gate and an account has room: said, and true when
/// nothing of the human's waits on it (the probe ends there).
fn held_by_load(f: &Facts, r: &mut Run, human: &str) -> bool {
    let why = f.gate.as_str();
    let all_load = !why.is_empty()
        && why
            .split("; ")
            .all(|p| p.starts_with("fleet-assess says HOLD") || p.starts_with("load "));
    if !all_load || f.room != 0 {
        return false;
    }
    if human.is_empty() {
        r.say(format!("held by load ({why}), so nothing is starved"));
        return true;
    }
    r.mark(&["item"]);
    r.say(format!(
        "held by load ({why}), and the human's urgent items wait on it:"
    ));
    r.indent(human);
    false
}

/// The side reads and 2 when the fill streak was unreadable, else 0.
fn side_facts(f: &Facts, cut: i64) -> (Side, i32) {
    let mut unread = 0;
    let fill = fill_held_streak(f, cut).unwrap_or_else(|()| {
        unread = 2;
        None
    });
    let e = Side {
        dead: stuck_rows(f),
        kpi: unowned_streak(f),
        fill: fill.unwrap_or_default(),
        failing: starts_failing(f, cut).unwrap_or_default(),
    };
    (e, unread)
}

/// Whether a full fleet is all that holds the starved items, said when it is. An urgent, red or ask item
/// goes ahead of room, so any of those starves regardless.
fn held_by_full(f: &Facts, r: &mut Run, starved: &str) -> bool {
    let first = ["(urgent, ", ", red, ", ", ask, "];
    let Some(n) = f.full() else { return false };
    if starved.is_empty() || first.iter().any(|w| starved.contains(w)) {
        return false;
    }
    r.say(format!("held by a full fleet ({n} live dispatch sessions, no run unit free), so no queued item is starved"));
    true
}

/// cmd_starved: the probe's lines and its exit.
fn cmd_starved(f: &Facts, r: &mut Run) -> i32 {
    let cut = f.now - f.min * 60;
    let items = slurp(&f.queue);
    let queued: &[Value] = items.as_deref().unwrap_or(&[]);
    let human = human_waiting(f, queued, cut);
    if f.dispatch_held {
        if human.is_empty() {
            r.say("dispatch is held (agent-hold), so nothing is starved");
            return 0;
        }
        r.mark(&["hold", "item"]);
        r.say(format!("dispatch is {}; the human's urgent items wait on it (kblab hold release dispatch clears it):", f.gate));
        r.indent(&human);
        return 1;
    }
    let stopped = f.stopped.as_str();
    let (e, mut unread) = side_facts(f, cut);
    let ask = queued.iter().any(|i| {
        runs_now(i, f.now, f.fresh_h).unwrap_or(false)
            && i.at("t") != &Value::Null
            && json::cmp(i.at("t"), &Value::Num(cut as f64)).is_lt()
    });
    if stopped.is_empty() && f.started.is_some_and(|s| s >= cut) && !ask {
        return side(f, r, &e, unread);
    }
    let unreadable = |r: &mut Run| {
        side(f, r, &e, 0);
        r.say("agent-queue unreadable");
        1
    };
    if f.queue_rc != 0 {
        return unreadable(r);
    }
    let Ok(starved) = starved_items(queued, &Value::Num(cut as f64), f.now, f.fresh_h) else {
        return unreadable(r);
    };
    let mut starved = starved.join("\n");
    let mut board = String::new();
    match board_starved(f, cut) {
        Ok(b) => board = b.unwrap_or_default(),
        Err(()) => unread = 2,
    }
    if stopped.is_empty() && starved.is_empty() && board.is_empty() {
        return side(f, r, &e, unread);
    }
    if held_by_full(f, r, &starved) {
        starved.clear();
        if stopped.is_empty() && board.is_empty() {
            return side(f, r, &e, unread);
        }
    }
    if held_by_load(f, r, &human) {
        return side(f, r, &e, unread);
    }
    side(f, r, &e, 0);
    if !stopped.is_empty() {
        r.mark(&["hold"]);
        r.say(stopped);
    }
    if !starved.is_empty() {
        r.mark(&["item"]);
        r.say(format!("runnable over {} min and not started:", f.min));
        r.indent(&starved);
    }
    if !board.is_empty() {
        r.mark(&["unjudged"]);
        r.say(board);
    }
    r.say(last_line(f));
    1
}

/// starve_reason: the `reason:` line of a trip, its branches in the probe's words.
fn reason(marks: &[String], min: i64) -> Option<String> {
    let has = |b: &str| marks.iter().any(|m| m == b);
    let mut rows: Vec<&String> = marks.iter().filter(|m| m.starts_with("row:")).collect();
    rows.sort();
    rows.dedup();
    let mut why = Vec::new();
    if has("hold") {
        why.push(format!("dispatch stopped over {min} min"));
    }
    if has("item") {
        why.push(format!(
            "urgent or high items sat ready over {min} min with no start"
        ));
    }
    if !rows.is_empty() {
        why.push(format!(
            "{} board row(s) stuck: unowned with no route move, or on a gate that never clears",
            rows.len()
        ));
    }
    if has("unjudged") {
        why.push(format!("board rows unjudged, none judged in {min} min"));
    }
    if has("fill") {
        why.push(format!("the fill held on every pass over {min} min on a board behind origin, with rows to pick"));
    }
    if has("failing") {
        why.push(format!(
            "run passes failed more starts than they made over {min} min"
        ));
    }
    if has("stalled") {
        why.push("no run unit free with most live dispatch sessions STALLED".to_string());
    }
    if has("held") {
        why.push(format!(
            "queue items held over {min} min on a gate their board row could carry"
        ));
    }
    if has("checkout") {
        why.push(format!(
            "queue items held over {min} min for a missing checkout"
        ));
    }
    if has("twin") {
        why.push("a queue item in two active files, which no pass can start".to_string());
    }
    if has("rowstate") {
        why.push(
            "the row-state record failed to write on every pass, so no stuck row can be named"
                .to_string(),
        );
    }
    (!why.is_empty()).then(|| format!("reason: {}", why.join("; ")))
}

/// starved_run: the probe's text and exit, led on a trip by the twin and row-state lines and the
/// `reason:` line, and the marks it leaves for the record; None marks mean a probe that failed, which
/// leaves the last record as it was.
pub fn starved_run(
    f: &Facts,
    queue_dir: &Path,
    fail: Option<&str>,
) -> (i32, String, Option<Vec<String>>) {
    let mut r = Run::default();
    let mut rc = cmd_starved(f, &mut r);
    if rc != 1 {
        r.marks.clear();
    }
    let mut lead = queue_twins(queue_dir);
    if !lead.is_empty() {
        r.mark(&["twin"]);
    }
    let rsf = fail.map(row_state_failing).unwrap_or_default();
    if !rsf.is_empty() {
        r.mark(&["rowstate"]);
        lead.extend(rsf);
    }
    let mut out = r.out;
    if !lead.is_empty() {
        if rc != 1 {
            rc = 1;
            out = lead;
        } else {
            out.splice(0..0, lead);
        }
    }
    if rc == 1 {
        if let Some(l) = reason(&r.marks, f.min) {
            out.insert(0, l);
        }
    }
    let marks = (rc <= 1).then_some(r.marks);
    (rc, out.join("\n"), marks)
}

fn read(path: &str) -> String {
    std::fs::read(path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

fn int_of(c: &Call, flag: &str) -> Option<i64> {
    c.flag(flag).and_then(|v| v.trim().parse().ok())
}

/// The `checkout` stamps of ITEM_SKIPS (`slug TAB gate TAB epoch`, item_skip) set at or before
/// `cut` whose item is still queued, each with what `why` says it lacks now: a stamp of an item no
/// longer queued, or one whose checkout is there now, is dropped.
fn checkout_held(
    skips: &str,
    queued: &[Value],
    cut: i64,
    why: &dyn Fn(&Value) -> Option<String>,
) -> Vec<String> {
    skips
        .lines()
        .filter_map(|l| {
            let mut c = l.split('\t');
            let (slug, gate) = (c.next()?, c.next()?);
            let since: i64 = c.next()?.trim().parse().ok()?;
            if gate != "checkout" || since > cut {
                return None;
            }
            let it = queued
                .iter()
                .find(|i| i.at("slug").as_str() == Some(slug))?;
            let lacks = why(it)?;
            Some(format!("{slug} (held since {}: {lacks})", stamp(since)))
        })
        .collect()
}

/// checkout_held over this machine's ITEM_SKIPS and the runnable `queue`, the repo each lacks read
/// from the project map and the disk.
fn checkout_here(queue: &str, cut: i64) -> Vec<String> {
    let map = super::sys::project_map();
    let queued = slurp(queue).unwrap_or_default();
    checkout_held(&read(&super::sys::item_skips()), &queued, cut, &|it| {
        here_checkout_why(it, &map)
    })
}

/// Rewrite STARVED_REC from the run's marks.
fn write_record(m: &[String], now: i64) {
    let rec = starve_record(&m.join("\n"), now).to_json() + "\n";
    let path = var("STARVED_REC");
    let wrote = Path::new(&path)
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&path, rec));
    if let Err(e) = wrote {
        eprintln!("fleet-dispatch: store: starved: {path}: {e}");
    }
}

/// The last two lines of the unowned log.
fn last_two(t: &str) -> String {
    t.lines()
        .rev()
        .take(2)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("\n")
}

/// Run the probe, rewrite STARVED_REC from its marks and print its lines; its exit.
fn finish(f: &Facts, queue_dir: &Path, fail: Option<&str>) -> i32 {
    let (rc, out, marks) = starved_run(f, queue_dir, fail);
    if let Some(m) = marks {
        write_record(&m, f.now);
    }
    if !out.is_empty() {
        emit(format!("{out}\n"));
    }
    rc
}

/// The board rows a pass would pick, as JSON lines.
fn picks_json(frame: &str) -> Result<Vec<String>, ()> {
    open_picks(frame, 999)
        .map(|r| r.iter().map(Value::to_json).collect())
        .map_err(|_| ())
}

/// The board rows no verdict covers, as JSON lines.
fn unjudged_json(frame: &str) -> Result<Vec<String>, ()> {
    match unjudged_rows(frame, false) {
        Ok((0, rows)) => Ok(rows.iter().map(Value::to_json).collect()),
        _ => Err(()),
    }
}

fn starved_op(c: &Call) -> Result<i32, String> {
    let now = clock::now();
    let min: i64 = fleet_base::call::whole(c, "--min")?;
    let frame = c.stdin_text()?;
    let env = fleet_store::proof::Env::from_env();
    let proof = env.dir("fleet-dispatch");
    let picks = || picks_json(&frame);
    let unjudged = || unjudged_json(&frame);
    let kept_of = |name: &str, m: i64| kept(Path::new(&var(name)), m);
    let cut = now - min * 60;
    let held = fleet_store::proof::held(&env, "fleet-dispatch");
    let queue = read(need(c, "--queue-file")?);
    let checkout = checkout_here(&queue, cut);
    let f = Facts {
        now,
        min,
        fresh_h: fleet_base::call::whole(c, "--fresh-h")?,
        queue,
        queue_rc: int_of(c, "--queue-rc").unwrap_or(1) as i32,
        dispatch_held: c.flag("--held") == Some("1"),
        gate: need(c, "--gate")?.to_string(),
        room: int_of(c, "--room").unwrap_or(1) as i32,
        live_counts: need(c, "--live-counts")?.to_string(),
        free: int_of(c, "--free"),
        started: int_of(c, "--started"),
        last_pass: read(&proof.join("activity.log").to_string_lossy())
            .lines()
            .last()
            .unwrap_or("")
            .to_string(),
        promote_held: c.flag("--promote-held") == Some("1"),
        stopped: stopped(held.as_deref(), now, min, false).unwrap_or_default(),
        row_state: kept_of("ROW_STATE", min),
        row_state_prev: kept_of("ROW_STATE_PREV", min * 2),
        unowned_log: last_two(&read(&var("UNOWNED_LOG"))),
        fill_rec: read(&var("FILL_HELD_REC")),
        passes: read(&proof.join("passes.jsonl").to_string_lossy()),
        verdicts_mtime: crate::acct::fetch::mtime(Path::new(&var("VERDICTS")))
            .parse()
            .unwrap_or(0),
        store_root: need(c, "--store-root")?.to_string(),
        held: held_queued(cut),
        checkout,
        picks: &picks,
        unjudged: &unjudged,
    };
    let fail = kept(Path::new(&var("ROW_STATE_FAIL")), min);
    Ok(finish(
        &f,
        Path::new(need(c, "--queue-dir")?),
        fail.as_deref(),
    ))
}

pub(super) const STARVED_OPS: &Ops = &[(
    "starved",
    &[
        "--min",
        "--fresh-h",
        "--queue-file",
        "--queue-rc",
        "--gate",
        "--room",
        "--live-counts",
        "--free",
        "--started",
        "--promote-held",
        "--store-root",
        "--queue-dir",
        "--held",
    ],
    0,
    starved_op,
)];

#[cfg(test)]
mod hold_tests;
#[cfg(test)]
mod tests {
    use super::*;

    pub(super) const NOW: i64 = 1_800_000_000;

    pub(super) fn none() -> Result<Vec<String>, ()> {
        Ok(Vec::new())
    }

    pub(super) fn facts<'a>(picks: Rows<'a>, unjudged: Rows<'a>) -> Facts<'a> {
        Facts {
            now: NOW,
            min: 30,
            fresh_h: 24.0,
            queue: String::new(),
            queue_rc: 0,
            dispatch_held: false,
            gate: String::new(),
            room: 0,
            live_counts: String::new(),
            free: Some(3),
            started: Some(NOW - 60),
            last_pass: "pass".into(),
            promote_held: false,
            stopped: String::new(),
            row_state: None,
            row_state_prev: None,
            unowned_log: String::new(),
            fill_rec: String::new(),
            passes: String::new(),
            verdicts_mtime: NOW,
            store_root: "/store".into(),
            held: Vec::new(),
            checkout: Vec::new(),
            picks,
            unjudged,
        }
    }

    pub(super) fn run(f: &Facts) -> (i32, String, Vec<String>) {
        let mut r = Run::default();
        let rc = cmd_starved(f, &mut r);
        (rc, r.out.join("\n"), r.marks)
    }

    pub(super) fn item(slug: &str, prio: &str, t: i64) -> String {
        format!(r#"{{"slug":"{slug}","priority":"{prio}","queued":"q-{slug}","t":{t}}}"#)
    }

    #[test]
    fn a_held_dispatch_is_starved_only_for_the_humans_urgent_items() {
        let mut f = facts(&none, &none);
        f.dispatch_held = true;
        f.gate = "held by agent-hold".into();
        assert_eq!(
            run(&f),
            (
                0,
                "dispatch is held (agent-hold), so nothing is starved".into(),
                vec![]
            )
        );
        f.queue = item("ar-1", "urgent", NOW - 7200);
        let (rc, out, marks) = run(&f);
        assert_eq!(rc, 1);
        assert!(
            out.contains("dispatch is held by agent-hold; the human's urgent items wait on it"),
            "{out}"
        );
        assert!(
            out.contains("  ar-1 (urgent from the human, queued q-ar-1)"),
            "{out}"
        );
        assert_eq!(marks, ["hold", "item"]);
        // NEGATIVE CONTROL: an urgent item queued inside the window is no wait yet
        f.queue = item("ar-1", "urgent", NOW - 60);
        assert_eq!(run(&f).0, 0);
    }

    #[test]
    fn a_run_start_in_the_window_clears_a_high_item_and_none_trips_it() {
        let mut f = facts(&none, &none);
        f.queue = item("ar-2", "high", NOW - 7200);
        assert_eq!(run(&f).0, 0, "a start in the window clears it");
        f.started = Some(NOW - 7200);
        let (rc, out, marks) = run(&f);
        assert_eq!(rc, 1);
        assert!(
            out.contains("runnable over 30 min and not started:\n  ar-2 (high, queued q-ar-2)"),
            "{out}"
        );
        assert!(out.ends_with("last pass: pass"), "{out}");
        assert_eq!(marks, ["item"]);
        // a full fleet is working, not blocked; a unit free, an unread count, no dispatch session to
        // hold the units, and an urgent item each still trip
        f.live_counts = r#"{"dispatch":5,"stalled":0}"#.into();
        f.free = Some(0);
        let (rc, out, _) = run(&f);
        assert_eq!((rc, out.as_str()), (0, "held by a full fleet (5 live dispatch sessions, no run unit free), so no queued item is starved"));
        // an approved plan's ready phase is held the same
        f.queue = format!(
            r#"{{"slug":"ar-2","priority":"high","plan":"/nowhere/pa.md","queued":"q-ar-2","t":{}}}"#,
            NOW - 7200
        );
        assert_eq!(run(&f).0, 0);
        for free in [Some(1), None] {
            f.free = free;
            assert_eq!(run(&f).0, 1, "{free:?}");
        }
        f.free = Some(0);
        f.live_counts = r#"{"dispatch":0,"stalled":0}"#.into();
        assert_eq!(run(&f).0, 1);
        f.live_counts = r#"{"dispatch":5,"stalled":0}"#.into();
        f.queue = item("ar-2", "urgent", NOW - 7200);
        assert_eq!(run(&f).0, 1);
    }

    #[test]
    fn a_gate_that_is_only_load_is_no_starvation_and_another_gate_is() {
        let mut f = facts(&none, &none);
        f.queue = item("ar-3", "high", NOW - 7200);
        f.started = None;
        f.gate = "load 9 over 4; fleet-assess says HOLD".into();
        let (rc, out, _) = run(&f);
        assert_eq!(rc, 0);
        assert!(
            out.starts_with(
                "held by load (load 9 over 4; fleet-assess says HOLD), so nothing is starved"
            ),
            "{out}"
        );
        f.gate = "load 9 over 4; no account has room".into();
        assert_eq!(run(&f).0, 1);
        // the human's own items wait on a load hold by name, an approved plan's ready phase among them
        f.gate = "load 9 over 4".into();
        let phase = format!(
            r#"{{"slug":"pa-p1","priority":"high","plan":"/nowhere/pa.md","queued":"q-pa-p1","t":{}}}"#,
            NOW - 7200
        );
        f.queue = format!("{}\n{phase}", item("mine", "urgent", NOW - 7200));
        let (rc, out, _) = run(&f);
        assert_eq!(rc, 1);
        for want in [
            "held by load (load 9 over 4), and the human's urgent items wait on it:",
            "  mine (urgent from the human, queued q-mine)",
            "  pa-p1 (a ready phase of a plan the human approved, queued q-pa-p1)",
        ] {
            assert!(out.contains(want), "{out}");
        }
    }

    #[test]
    fn an_unreadable_queue_trips_with_its_own_line() {
        let mut f = facts(&none, &none);
        f.started = None;
        f.queue_rc = 1;
        let (rc, out, _) = run(&f);
        assert_eq!((rc, out.as_str()), (1, "agent-queue unreadable"));
    }

    #[test]
    fn unjudged_rows_trip_only_while_no_verdict_is_newer_than_the_window() {
        let three = || Ok(vec!["a".to_string(), "b".into(), "c".into()]);
        let mut f = facts(&none, &three);
        f.started = None;
        f.verdicts_mtime = NOW - 7200;
        let (rc, out, marks) = run(&f);
        assert_eq!(rc, 1);
        assert!(
            out.contains("3 board rows unjudged, none judged since "),
            "{out}"
        );
        assert_eq!(marks, ["unjudged"]);
        f.verdicts_mtime = 0;
        assert!(run(&f).1.contains("none judged since never"));
        // NEGATIVE CONTROL: a fresh verdict
        f.verdicts_mtime = NOW;
        assert_eq!(run(&f).0, 0);
        // a failed read is unreadable, never healthy
        let bad = || Err(());
        let mut g = facts(&none, &bad);
        g.started = None;
        g.verdicts_mtime = 0;
        assert_eq!(
            run(&g),
            (
                2,
                "unreadable: the walk of the open rows failed".into(),
                vec![]
            )
        );
    }

    #[test]
    fn stuck_rows_are_dead_gates_and_rows_a_route_failed_to_move_twice() {
        let rec = |moved: bool| {
            format!(
                r#"{{"rows":[{{"key":"k1","project":"p","state":"gated","live":false,"why":"waits, never clears: ask gone","move":null}},{{"key":"k2","project":"p","state":"unowned","live":false,"why":"w2","move":"route"}},{{"key":"k3","project":"p","state":"unowned","live":false,"why":"w3","move":"settle"}},{{"key":"k4","project":"p","state":"x","live":{moved},"why":"w4","move":"route"}}]}}"#
            )
        };
        let mut f = facts(&none, &none);
        f.row_state = Some(rec(false));
        assert_eq!(
            stuck_rows(&f),
            ["k1 (p, gated): waits, never clears: ask gone"],
            "no record before: only the dead gate"
        );
        f.row_state_prev = Some(rec(false));
        let got = stuck_rows(&f);
        assert_eq!(got.len(), 3, "{got:?}");
        assert!(
            got[1].starts_with("k2 (p, unowned)") && got[2].starts_with("k4 "),
            "{got:?}"
        );
        // NEGATIVE CONTROL: a held promote kept route from them, so the move rows are no trip
        f.promote_held = true;
        assert_eq!(stuck_rows(&f).len(), 1);
        f.row_state = None;
        assert!(stuck_rows(&f).is_empty());
    }

    #[test]
    fn the_unowned_streak_wants_two_routed_over_records_with_a_key_on_both() {
        let ts = clock::utc_z(NOW - 60);
        let a = r#"{"ts":"2026-01-01T00:00:00Z","board_unowned_rows":3,"over":true,"routed":true,"nomove":["a","b"]}"#;
        let b = format!(r#"{{"ts":"{ts}","board_unowned_rows":2,"over":true,"nomove":["b","c"]}}"#);
        let mut f = facts(&none, &none);
        f.unowned_log = format!("{a}\n{b}");
        let got = unowned_streak(&f);
        assert_eq!(
            got[0],
            "rows unowned with no move on two passes in a row: b"
        );
        assert!(
            got[1].starts_with("board_unowned_rows read 3 then 2, above 0"),
            "{got:?}"
        );
        // NEGATIVE CONTROL: not routed, a stale latest, a torn line, no shared key
        f.unowned_log = format!("{}\n{b}", a.replace("\"routed\":true", "\"routed\":false"));
        assert!(unowned_streak(&f).is_empty());
        f.unowned_log = format!("{a}\n{}", b.replace(&ts, "2026-01-01T00:00:00Z"));
        assert!(unowned_streak(&f).is_empty());
        f.unowned_log = format!("{a}\n{{\"torn\":");
        assert!(unowned_streak(&f).is_empty());
        f.unowned_log = format!("{a}\n{}", b.replace("[\"b\",\"c\"]", "[\"c\"]"));
        assert!(unowned_streak(&f).is_empty());
    }

    #[test]
    fn failing_starts_are_two_or_more_that_outnumber_the_starts_made() {
        let at = |t: i64| clock::utc_z(t);
        let failed = |t: i64| {
            format!(
                r#"{{"ts":"{}","outcome":"FAILED","gate":"a start failed"}}"#,
                at(t)
            )
        };
        let mut f = facts(&none, &none);
        f.passes = format!("{}\n{}\n{{torn\n", failed(NOW - 60), failed(NOW - 120));
        let got = starts_failing(&f, NOW - 1800).unwrap();
        assert!(
            got.starts_with("run passes failed 2 start(s) and made 0 in the last 30 min"),
            "{got}"
        );
        // NEGATIVE CONTROL: one blip, a failure out of the window, or as many starts as failures
        f.passes = failed(NOW - 60);
        assert!(starts_failing(&f, NOW - 1800).is_none());
        f.passes = format!("{}\n{}", failed(NOW - 60), failed(NOW - 9000));
        assert!(starts_failing(&f, NOW - 1800).is_none());
        f.passes = format!(
            "{}\n{}\n{{\"ts\":\"{}\",\"started\":2}}",
            failed(NOW - 60),
            failed(NOW - 70),
            at(NOW - 80)
        );
        assert!(starts_failing(&f, NOW - 1800).is_none());
    }

    #[test]
    fn a_held_fill_streak_trips_only_with_rows_to_pick() {
        let two = || Ok(vec!["x".to_string(), "y".into()]);
        let bad = || Err(());
        let cut = NOW - 1800;
        let mut f = facts(&two, &none);
        f.fill_rec = format!("4 {} {}", cut - 600, cut + 60);
        let got = fill_held_streak(&f, cut).unwrap().unwrap();
        assert!(
            got.starts_with("the fill held on 4 passes in a row since ")
                && got.contains("so 2 board row(s) a pass would pick"),
            "{got}"
        );
        assert!(got.ends_with("the sync's: /store/.sync/sync.log)"));
        // NEGATIVE CONTROL: a run that began after the cut, a bad record, no rows, a failed read
        f.fill_rec = format!("4 {} {}", cut + 5, cut + 60);
        assert_eq!(fill_held_streak(&f, cut), Ok(None));
        f.fill_rec = "x 1 2".into();
        assert_eq!(fill_held_streak(&f, cut), Ok(None));
        let mut g = facts(&none, &none);
        g.fill_rec = format!("4 {} {}", cut - 600, cut + 60);
        assert_eq!(fill_held_streak(&g, cut), Ok(None));
        let mut h = facts(&bad, &none);
        h.fill_rec = g.fill_rec.clone();
        assert_eq!(fill_held_streak(&h, cut), Err(()));
        h.queue = String::new();
        h.started = Some(NOW);
        assert_eq!(run(&h).0, 2, "a failed walk is unreadable, never healthy");
    }

    #[test]
    fn a_run_leads_a_trip_with_its_reason_and_clears_the_marks_of_a_clean_pass() {
        let q = std::env::temp_dir().join(format!("fleet-starved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&q);
        let mut f = facts(&none, &none);
        f.queue = item("ar-2", "high", NOW - 7200);
        f.started = None;
        let (rc, out, marks) = starved_run(&f, &q, None);
        assert_eq!(rc, 1);
        assert!(out.starts_with("reason: urgent or high items sat ready over 30 min with no start\nrunnable over 30 min"), "{out}");
        assert_eq!(marks.unwrap(), ["item"]);
        // a clean pass records no branch; a failing row-state record leads and marks its own
        f.started = Some(NOW);
        assert_eq!(starved_run(&f, &q, None).2, Some(vec![]));
        let fail = format!(r#"{{"since":{NOW},"n":3,"why":"disk full"}}"#);
        let (rc, out, marks) = starved_run(&f, &q, Some(&fail));
        assert_eq!(rc, 1);
        assert!(
            out.starts_with("reason: the row-state record failed to write on every pass")
                && out.contains("disk full"),
            "{out}"
        );
        assert_eq!(marks.unwrap(), ["rowstate"]);
        // an unreadable probe leaves the last record alone
        f.verdicts_mtime = 0;
        let bad = || Err(());
        let mut g = facts(&none, &bad);
        g.started = None;
        g.verdicts_mtime = 0;
        assert_eq!(starved_run(&g, &q, None).2, None);
    }

    #[test]
    fn a_checkout_hold_over_the_window_trips_while_other_runs_start() {
        // ar-11157: validate-ar-9908 sat 4 days on a missing checkout while other items started.
        let queued: Vec<Value> = [item("ar-1", "low", NOW), item("ar-2", "low", NOW)]
            .iter()
            .filter_map(|t| json::parse(t))
            .collect();
        let cut = NOW - 3600;
        let skips = format!(
            "ar-1\tcheckout\t{}\nar-2\tcheckout\t{}\ngone\tcheckout\t{}\nar-3\tunits\t{}\n",
            cut - 60,
            cut + 60,
            cut - 60,
            cut - 60
        );
        let lacks = |it: &Value| Some(format!("no checkout of /r/{}", it.at("slug").text()));
        let held = checkout_held(&skips, &queued, cut, &lacks);
        assert_eq!(held.len(), 1, "{held:?}");
        assert!(
            held[0].starts_with("ar-1 (held since ")
                && held[0].ends_with(": no checkout of /r/ar-1)")
        );
        assert!(
            checkout_held(&skips, &queued, cut, &|_| None).is_empty(),
            "a checkout there now clears it"
        );
        let mut f = facts(&none, &none);
        f.checkout = held;
        let (rc, out, marks) = run(&f);
        assert_eq!((rc, marks), (1, vec!["checkout".to_string()]));
        assert!(out.contains("  ar-1 (held since "), "{out}");
        let r = reason(&["checkout".into()], 60).unwrap();
        assert_eq!(
            r,
            "reason: queue items held over 60 min for a missing checkout"
        );
    }

    /// The `starve_<branch>` value a run's marks leave in STARVED_REC.
    fn recorded(marks: &[String], branch: &str) -> String {
        starve_record(&marks.join("\n"), NOW)
            .at(&format!("starve_{branch}"))
            .to_json()
    }

    #[test]
    fn a_board_item_counts_from_when_it_was_queued() {
        let mut f = facts(&none, &none);
        f.started = None;
        f.queue = r#"{"slug":"gm-1","priority":"high","from":"board:game:gm-1","queued":"q-gm-1","t":1799992800}"#.into();
        let (rc, out, marks) = run(&f);
        assert_eq!(rc, 1);
        assert!(out.contains("  gm-1 (high, queued q-gm-1)"), "{out}");
        assert_eq!(marks, ["item"]);
        // NEGATIVE CONTROL: the same board item queued inside the window
        f.queue = f.queue.replace("1799992800", "1799999700");
        assert_eq!(run(&f).0, 0);
    }

    #[test]
    fn run_passes_failing_more_starts_than_they_made_trip_it_run_starts_or_not() {
        let q = std::env::temp_dir().join(format!("fleet-starved-fail-{}", std::process::id()));
        let at = clock::utc_iso;
        let failed = |ts: &str| {
            format!(
                r#"{{"ts":"{ts}","outcome":"FAILED","gate":"a start failed","started":0,"floor":false}}"#
            )
        };
        let worked = |ts: &str| {
            format!(r#"{{"ts":"{ts}","outcome":"WORKED","gate":"","started":1,"floor":false}}"#)
        };
        let now = at(NOW);
        let mut f = facts(&none, &none);
        f.started = None;
        // The 2026-12-12 shape: three starts failed and one went in the window, and a torn line is skipped.
        f.passes = format!(
            "{}\n{}\n{}\n{}\n{{\"ts\":\"{now}\",\"outcome\":\"FAI\n",
            worked(&now),
            failed(&now),
            failed(&now),
            failed(&now)
        );
        let (rc, out, marks) = starved_run(&f, &q, None);
        assert_eq!(rc, 1);
        assert!(
            out.starts_with("reason: run passes failed more starts than they made over 30 min"),
            "{out}"
        );
        assert!(out.contains("run passes failed 3 start(s) and made 1 in the last 30 min (the failures: agentctl logs fleet-dispatch, grep \"could not start\")"), "{out}");
        assert_eq!(recorded(&marks.unwrap(), "failing"), "1");
        // A run start in the window does not clear it.
        f.started = Some(NOW - 60);
        assert_eq!(starved_run(&f, &q, None).0, 1);
        // NEGATIVE CONTROLS: one failure alone, and old failures (one written under another offset,
        // which reads as later text than the cut but is still old) beside as many made.
        f.passes = failed(&now);
        assert!(!starved_run(&f, &q, None).1.contains("run passes failed"));
        let old = NOW - 30 * 60 - 60;
        let kiritimati = at(old + 14 * 3600).replace("+00:00", "+14:00");
        f.passes = [
            failed(&at(old)),
            failed(&at(old)),
            failed(&kiritimati),
            worked(&now),
            failed(&now),
        ]
        .join("\n");
        assert!(!starved_run(&f, &q, None).1.contains("run passes failed"));
    }

    #[test]
    fn no_unit_free_with_most_dispatch_sessions_stalled_trips_it() {
        // stalled_at <live> <stalled> <by>: the live sessions all started by <by>, the first <stalled> STALLED.
        let stalled_at = |live: usize, stalled: usize, by: &str| {
            let sessions: Vec<String> = (0..live)
                .map(|i| {
                    let bucket = if i < stalled { "STALLED" } else { "WORKING" };
                    format!(r#"{{"target":"hub/s:{i}","bucket":"{bucket}","by":"{by}"}}"#)
                })
                .collect();
            let doc = format!(
                r#"{{"generated_epoch":1000,"vocab":{{"finished":["DONE"],"idle_min":30}},"sessions":[{}]}}"#,
                sessions.join(",")
            );
            crate::live_sessions::counts(&json::parse(&doc).unwrap())
                .unwrap()
                .to_json()
        };
        let q = std::env::temp_dir().join(format!("fleet-starved-stall-{}", std::process::id()));
        let mut f = facts(&none, &none);
        f.started = None;
        f.room = 1;
        f.free = Some(0);
        f.live_counts = stalled_at(39, 20, "dispatch");
        let (rc, out, marks) = starved_run(&f, &q, None);
        assert_eq!(rc, 1);
        assert!(
            out.starts_with("reason: no run unit free with most live dispatch sessions STALLED"),
            "{out}"
        );
        assert!(out.contains("no run unit is free and 20 of 39 live dispatch sessions are STALLED, holding room others wait for"), "{out}");
        assert_eq!(recorded(&marks.unwrap(), "stalled"), "1");
        // NEGATIVE CONTROLS: 2 of 39 STALLED, the same 20 started by hand, and 20 of 39 with a unit
        // free here or on a worker, or with no headroom read.
        f.live_counts = stalled_at(39, 2, "dispatch");
        let (rc, out, marks) = starved_run(&f, &q, None);
        assert_eq!((rc, out.contains("STALLED")), (0, false), "{out}");
        assert_eq!(recorded(&marks.unwrap(), "stalled"), "0");
        f.live_counts = stalled_at(39, 20, "hand");
        assert_eq!(starved_run(&f, &q, None).0, 0);
        f.live_counts = stalled_at(39, 20, "dispatch");
        for free in [Some(1), None] {
            f.free = free;
            let (rc, out, _) = starved_run(&f, &q, None);
            assert_eq!((rc, out.contains("STALLED")), (0, false), "{free:?}: {out}");
        }
    }
}
