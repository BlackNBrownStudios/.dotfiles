//! A triage pass's causes, rows and red fixes: which rows the agent board takes (filed), the human sheet's rows (human), each row's one lane (twins), the red fix
//! items (promote), the failed units reset (reset_gone) and a cause item's earlier closes (backs). The rules of
//! a cause's items are causes.rs's, a family's family.rs's, a spent red's ask asks.rs's.
//!
//! promote: a red fix runs and merges itself at any hour (policy.md Tier-3 gate), so each guard keeps that from
//! running away: a promote hold or an unreadable queue queues nothing, an item in hand stands for its cause, and
//! a cause gets at most TRIAGE_FIX_TRIES items, one escalation (pinned to TRIAGE_ESCALATE_MODEL, fix-red's
//! root-cause pass) and one `final` item in the window, a watch's in its current trip. Only once that closed with
//! the red still here is the cause spent: it gets an ask only when the final item named a human-only action
//! (`capability: <key>`), so Needs you holds a red only for a step an agent cannot take (ask UfRZaR). A red back
//! after TRIAGE_CAUSE_BACKS or more closes of its family in the window is a loop and gets one owner, an item
//! tagged `cause`; once it closed with the red back, the cause is spent and asks the human once (ar-6018).
//! Every rule above reads one cause; the queueing is a group's (family::groups): one item that carries each of
//! its causes, and none while an item or a settling fix stands for any of them (ar-13569).

use super::asks::{self, Set};
use super::family::{self, Back, ALERT};
use super::upsert::{self, Row};
use super::upsert_run;
use super::{notes, run, WRITER};
use crate::bench::causes::{items_of, Cause};
use crate::bench::native::reds::live;
use crate::bench::native::{self, conf};
use crate::bench::{sources_read, triage};
use crate::triage_files::tab_read;
use fleet_base::call::{say, Call, Input};
use fleet_base::json::{self, Value};
use fleet_store::queue::order::strip_nl;
use std::cell::{OnceCell, RefCell};
use std::collections::HashSet;
use std::path::Path;
use std::process::{Command, Stdio};
use std::rc::Rc;

pub const OPS: [&str; 4] = [
    "triage-spent-write",
    "triage-spent-ask",
    "triage-red-family",
    "triage-human-key",
];

/// The keys the older read keeps of each fix still waiting on its CronJob's run (ar-10954).
const PROVES_KEYS: &str =
    "slug,state,status,tags,queued,finished,merged,outcome,proves_at,proves_run";

/// One pass's settings and reads.
pub(super) struct Pass {
    pub(super) set: Set,
    items_cmd: Vec<String>,
    /// TRIAGE_NOTIFY_CMD and TRIAGE_PROMOTE_CMD, split.
    notify: Vec<String>,
    promote: Vec<String>,
    fix_tries: i64,
    after: i64,
    most: i64,
    longest: i64,
    backs_min: usize,
    pub(super) snap: live::Snap,
    firing: OnceCell<Vec<String>>,
    /// The older trips' read: the epoch it reads from and its cause items.
    trip_read: RefCell<Option<(i64, Rc<Value>)>>,
}

impl Pass {
    /// The pass's settings, with `snap` its one log read, which the runner verdicts read: the
    /// triage pass hands the read it made, `--backs` none (each read reads the log).
    pub(super) fn read(snap: live::Snap) -> Result<Pass, String> {
        Ok(Pass {
            set: Set::read()?,
            items_cmd: native::words(&conf::get("TRIAGE_ITEMS_CMD")),
            notify: asks::cmd("TRIAGE_NOTIFY_CMD")?,
            promote: asks::cmd("TRIAGE_PROMOTE_CMD")?,
            fix_tries: conf::whole("TRIAGE_FIX_TRIES")?,
            after: conf::whole("TRIAGE_WATCH_AFTER")?,
            most: conf::whole("TRIAGE_PROVES_MAX")?,
            longest: conf::whole("TRIAGE_PROVES_DAYS")? * 86400,
            backs_min: usize::try_from(conf::whole("TRIAGE_CAUSE_BACKS")?).unwrap_or(0),
            snap,
            firing: OnceCell::new(),
            trip_read: RefCell::new(None),
        })
    }

    pub(super) fn now(&self) -> i64 {
        self.set.now
    }

    fn cause(&self, trip: Option<i64>, owned: bool, verdict: i64) -> Cause {
        Cause {
            trip,
            owned,
            verdict,
            now: self.now(),
            after: self.after,
            most: self.most,
            longest: self.longest,
            window: self.set.window,
        }
    }

    pub(super) fn watch(&self, key: &str) -> Option<String> {
        self.set.routes.key_watch(key)
    }

    /// triage_queues for a row.
    pub(super) fn queues(&self, key: &str, route: &str) -> bool {
        family::queues(self.watch(key).is_some(), route)
    }

    pub(super) fn kind(&self, key: &str) -> &'static str {
        family::kind(self.watch(key).is_some(), key)
    }

    /// Each alert firing now, `<name> <label>`, read once a pass.
    fn firing(&self) -> &[String] {
        self.firing.get_or_init(|| {
            live::alerts()
                .lines()
                .map(|l| {
                    let f: Vec<&str> = l.split('\t').collect();
                    format!("{} {}", f[0], f.get(1).copied().unwrap_or(""))
                })
                .collect()
        })
    }

    /// watch_trip: the epoch a watch row's watch tripped at; None for any other row.
    fn watch_trip(&self, key: &str) -> Option<i64> {
        let w = self.watch(key)?;
        triage::watch_since(Path::new(&self.set.watch_state), &w)
            .ok()
            .flatten()?
            .trim()
            .parse()
            .ok()
    }

    /// runner_verdict_at: the epoch of the newest reading a runner or fix(logs) row rests on, 0 for any other row
    /// or none read; None when it reads as no number, which counts nothing.
    fn verdict(&self, key: &str) -> Option<i64> {
        let sd = live::state_dir();
        if !(key.starts_with("fix(runner): ") || key.starts_with("fix(logs): "))
            || sd.as_os_str().is_empty()
        {
            return Some(0);
        }
        let lines = live::log_lines(self.now(), &self.snap).unwrap_or_default();
        let v = String::from_utf8_lossy(&triage::verdict_at(&sd, key.as_bytes(), &lines))
            .trim()
            .to_string();
        if v.is_empty() {
            Some(0)
        } else {
            v.parse().ok()
        }
    }

    fn read_items(&self, args: &[&str]) -> Result<Vec<Value>, String> {
        let mut argv = self.items_cmd.clone();
        argv.extend(args.iter().map(|a| a.to_string()));
        let (rc, out) = sources_read::read_cached(None, &argv);
        if rc != 0 {
            return Err(format!("{} failed", argv.join(" ")));
        }
        json::slurp(&out, "the queue")
    }

    /// triage_items: the queue items since `from` (the last TRIAGE_FIX_DAYS) as one array, plus each older fix
    /// still waiting on its CronJob's run, or a monthly job's red is queued again before it (ar-10954).
    fn items(&self, from: Option<i64>) -> Result<Value, String> {
        let day = fleet_base::clock::local_day(from.unwrap_or(self.now() - self.set.window));
        let old = fleet_base::clock::local_day(self.now() - self.longest);
        let mut all = self.read_items(&["--since", &day])?;
        if old < day {
            let start = fleet_base::clock::epoch_of(&day).unwrap_or(0);
            let ran = self.now() - self.after;
            let ep = |i: &Value, k: &str| fleet_base::clock::jq_epoch(i.str_at(k)).unwrap_or(0);
            all.extend(
                self.read_items(&["--since", &old, "--keys", PROVES_KEYS])?
                    .into_iter()
                    .filter(|i| {
                        i.str_at("state") == "done"
                            && ep(i, "finished") < start
                            && !json::truthy_text(i.at("proves_run")).is_empty()
                            && ep(i, "proves_at") >= ran
                    }),
            );
        }
        Ok(Value::Arr(all))
    }

    /// trip_items: the items a red counts its trip's tries or owner in: `items` (None), or for an older trip the
    /// cause items of the last TRIAGE_PROVES_DAYS, or since the trip when that is older still. One read serves
    /// the pass's older trips in any order: it was 35 MB and 1.6 s an alert (ar-10954).
    fn trip_items(&self, trip: Option<i64>) -> Result<Option<Rc<Value>>, String> {
        let Some(t) = trip.filter(|t| *t < self.now() - self.set.window) else {
            return Ok(None);
        };
        let from = t.min(self.now() - self.longest);
        let mut read = self.trip_read.borrow_mut();
        if let Some((f, v)) = read.as_ref() {
            if from >= *f {
                return Ok(Some(v.clone()));
            }
        }
        *read = None;
        let items = self.items(Some(from))?;
        let causes = Value::Arr(
            items
                .items()
                .iter()
                .filter(|i| i.str_at("tags").contains("cause:"))
                .cloned()
                .collect(),
        );
        let v = Rc::new(causes);
        *read = Some((from, v.clone()));
        Ok(Some(v))
    }

    /// The promote hold (TRIAGE_HOLD_CMD) is free: `stage_free <stage>` by agent-hold, else the command exits 0.
    fn hold_free(&self) -> bool {
        let words = native::words(&conf::get("TRIAGE_HOLD_CMD"));
        match words.split_first() {
            Some((w, rest)) if w == "stage_free" => {
                let flags: Vec<&str> = rest.iter().skip(1).map(String::as_str).collect();
                fleet_store::stage_hold::stage_line(
                    fleet_store::stage_hold::HOLD_BIN,
                    rest.first().map_or("", String::as_str),
                    &flags,
                )
                .is_none()
            }
            _ => run(&words, None, true).0 == 0,
        }
    }
}

/// triage_reset_gone: each failed user unit with nothing left to fix that reset-failed ran on (or would, `dry`),
/// one a line: one whose unit file is gone, or a hand `systemd-run` service left failed (every fleet caller
/// passes --collect, so only a one-off job keeps its failed state, ar-6975). A failed scope is filed (ar-6516).
/// Only the failed state systemd keeps is cleared; its owner reads the failure in the journal. A reset that
/// fails is not printed, so triage_rows files it.
pub(super) fn reset_gone(dry: bool) -> String {
    let systemctl = native::words(&conf::get("TRIAGE_SYSTEMCTL"));
    let mut out = String::new();
    for l in triage::units_gone(&live::failed_units().unwrap_or_default()).lines() {
        let f = tab_read(l, 3);
        let u = &f[0];
        let mut argv = systemctl.clone();
        argv.extend(["--user".into(), "reset-failed".into(), u.clone()]);
        if dry || run(&argv, None, true).0 == 0 {
            let note = if dry { "; dry run, not reset" } else { "" };
            say(
                WRITER,
                &format!("reset: {u} failed: {}, {}{note}", f[1], f[2]),
            );
            out += &format!("{u}\n");
        } else {
            say(WRITER, &format!("reset: could not reset-failed {u}"));
        }
    }
    out
}

/// triage_filed: the rows for the agent board: each one triage queues, and an unrouted or script row. Any
/// other alert, owned or human red takes no agent row: dispatch would read an open one as work. Neither does an
/// alert route's cause whose recorded ask stands (ar-6100), an owned route's cause with an item closed ok this
/// trip (that close owns the trip, ar-6326), nor a cause whose closed fix still waits on its proves_at
/// (ar-10954). An unreadable queue reads as no ask and no close, so the row is filed.
pub(super) fn filed(p: &Pass, rows: &str) -> String {
    let items: OnceCell<Option<Value>> = OnceCell::new();
    let mut standing: HashSet<String> = HashSet::new();
    let mut out = String::new();
    for line in rows.lines() {
        let f = tab_read(line, 6);
        let (key, route, cause) = (&f[0], f[3].as_str(), &f[4]);
        if route != "-" && route != "script" && !p.queues(key, route) {
            continue;
        }
        let items = if cause == "-" {
            None
        } else {
            items.get_or_init(|| p.items(None).ok()).as_ref()
        };
        if route.strip_prefix("owned:").is_some_and(|o| !o.is_empty())
            && trip_closed(p, items, key, cause)
        {
            say(
                WRITER,
                &format!(
                    "triage: {cause} ({key}) closed ok this trip, {} owns it: no row",
                    &route[6..]
                ),
            );
            continue;
        }
        if route == "alert" {
            if standing.contains(cause) {
                continue;
            }
            if let Some(ask) = items.and_then(|i| stands(p, i, cause)) {
                say(
                    WRITER,
                    &format!("triage: {cause} ({key}) stands on ask {ask}: no row"),
                );
                standing.insert(cause.clone());
                continue;
            }
        }
        if cause != "-"
            && items.is_some_and(|i| {
                items_of(i, cause).is_ok_and(|m| p.cause(None, false, 0).proving(&m))
            })
        {
            say(
                WRITER,
                &format!("triage: {cause} ({key}) has a fix its probe cannot read yet: no row"),
            );
            continue;
        }
        out += line;
        out.push('\n');
    }
    out
}

/// Whether an item of `cause` closed ok since `key`'s trip, read from the trip when it is older than the
/// window, else from the pass's `items`; an unreadable read is no close.
fn trip_closed(p: &Pass, items: Option<&Value>, key: &str, cause: &str) -> bool {
    let trip = p.watch_trip(key);
    let closed = |i: &Value| items_of(i, cause).is_ok_and(|m| p.cause(trip, false, 0).closed(&m));
    match p.trip_items(trip) {
        Ok(Some(c)) => closed(&c),
        Ok(None) => items.is_some_and(closed),
        Err(_) => false,
    }
}

/// triage_ask_stands over the cause's tries in `items`.
fn stands(p: &Pass, items: &Value, cause: &str) -> Option<String> {
    let mine = items_of(items, cause).ok()?;
    asks::stands(&p.set, &p.cause(None, false, 0).tried(&mine))
}

/// The keyed rows of `board`, its stderr dropped unless `shown`.
fn board_rows(board: &str, sheet: bool, shown: bool) -> Option<Vec<Row>> {
    if shown {
        return upsert_run::key_rows(board, sheet);
    }
    let mut args = vec!["ptask", board];
    if !sheet {
        args.extend(["--owner", "agent"]);
    }
    args.extend(["list", "--all"]);
    let (rc, out, _) = upsert_run::call(&args, None);
    (rc == 0).then(|| upsert::rows(&out))
}

/// `notes <args>` with its output dropped, whether it succeeded.
fn notes_ok(args: &[&str]) -> bool {
    run(&notes(args), None, true).0 == 0
}

/// triage_twins: a row lives in exactly one lane, the one its route names, so once the new lane holds it the
/// old lane's twin on KPI_BOARD is dropped: a human route's agent-board twin, then each filed key's sheet twin
/// while the agent board holds that key open (ar-6265). Read every pass, so a twin a failed drop left is retried.
pub(super) fn twins(p: &Pass, rows: &str, filed: &str) {
    let board = &p.set.board;
    let Some(agent) = board_rows(board, false, false) else {
        return;
    };
    for line in rows.lines() {
        let f = tab_read(line, 5);
        let Some(sheet) = f[3].strip_prefix("human:").filter(|s| !s.is_empty()) else {
            continue;
        };
        if f[0].is_empty() {
            continue;
        }
        let Some(have) = board_rows(sheet, true, false) else {
            continue;
        };
        let Some(id) = family::key_row_id(&have, &f[0]).and(family::key_row_id(&agent, &f[0]))
        else {
            continue;
        };
        let why = format!("moved to the {sheet} sheet");
        if !notes_ok(&[
            "ptask", board, "--owner", "agent", "drop", &id, "--why", &why,
        ]) {
            say(
                WRITER,
                &format!("twin: could not drop the agent row for {}", f[0]),
            );
        }
    }
    if filed.is_empty() {
        return;
    }
    let Some(kpi) = board_rows(board, true, false) else {
        return;
    };
    for key in filed.lines().filter(|k| !k.is_empty()) {
        let Some(id) =
            family::key_row_id(&kpi, key).filter(|_| family::key_row_id(&agent, key).is_some())
        else {
            continue;
        };
        if !notes_ok(&[
            "ptask",
            board,
            "drop",
            &id,
            "--why",
            "moved to the agent board",
        ]) {
            say(
                WRITER,
                &format!("twin: could not drop the sheet row for {key}"),
            );
        }
    }
}

/// triage_human: a human route's row on that sheet, filed with its key's cause under the upsert lock (two
/// passes never both file a key), paged once the day it lands, keyed by the row so a watch that trips, clears
/// and trips does not page again. A row that waits in the outbox (notes exit 4) still pages: the red needs them now.
pub(super) fn human(p: &Pass, rows: &str) -> Result<u32, String> {
    if !rows.contains("\thuman:") {
        return Ok(0);
    }
    let wait = u64::try_from(conf::whole("BENCH_UPSERT_LOCK_WAIT")?).unwrap_or(0);
    let _lock = match upsert_run::lock(Path::new(&conf::upsert_lock()), wait) {
        Ok(f) => f,
        Err(why) => {
            say(
                WRITER,
                &format!("triage: {why}: the human sheet rows wait for the next pass"),
            );
            return Ok(0);
        }
    };
    let n = rows.lines().filter(|l| human_row(p, l)).count();
    Ok(u32::try_from(n).unwrap_or(u32::MAX))
}

/// One human route's row filed on its sheet and paged: true when it was.
fn human_row(p: &Pass, line: &str) -> bool {
    let f = tab_read(line, 5);
    let (key, pri) = (&f[0], &f[2]);
    let Some(sheet) = f[3].strip_prefix("human:").filter(|s| !s.is_empty()) else {
        return false;
    };
    let Some(have) = board_rows(sheet, true, false) else {
        return false;
    };
    if family::key_row_id(&have, key).is_some() {
        return false;
    }
    let Some(c) = fleet_store::board_keys::key_cause(key) else {
        say(
            WRITER,
            &format!("{key}: its key is longer than a cause notes takes, so it has no row"),
        );
        return false;
    };
    let mut text = f[1].clone();
    if fleet_store::row_tags::tag_of(&text, "size").is_empty() {
        text += " #size/s";
    }
    let line = format!("{text} {pri}");
    let why = upsert::why(key, pri);
    let mut args = vec!["ptask", sheet, "add", &line];
    if !why.is_empty() {
        args.extend(["--why", why]);
    }
    args.extend(["--origin", WRITER, "--cause", &c]);
    if !matches!(run(&notes(&args), None, true).0, 0 | 4) {
        return false;
    }
    let mut page = p.notify.clone();
    page.extend([
        "-t".into(),
        "Needs you".into(),
        "-d".into(),
        format!("needs:{sheet}:{key}"),
        format!("{sheet} sheet: {key}"),
    ]);
    run(&page, None, true);
    true
}

/// The board line of each fleet-bench row a group is filed on: each of its `keys` in pass order, by its marker
/// or as a member the row records.
fn group_lines(board: &[Row], keys: &[&str], members: &str) -> Vec<String> {
    keys.iter()
        .filter_map(|k| upsert::key_rows(board, k, members).first().copied())
        .map(|r| r.raw.clone())
        .filter(|r| !r.is_empty())
        .collect()
}

/// The pass's spent causes, `cause TAB key TAB ask` each.
type SpentLines = Vec<(String, String, String)>;

fn spent_has(spent: &SpentLines, cause: &str) -> bool {
    spent.iter().any(|(c, _, _)| c == cause)
}

/// cause_loop: the loop rule for one tripped red. Some(backs) to go on (backs the closes it came back after when
/// they make it a loop, else none: a loop with no owner yet queues its cause item); None to queue nothing: its
/// owner is live, or closed with the red back, which spends it with its loop ask. An owner that closed cancelled or failed did no root-cause pass, so the first leaves
/// room for one more; a second spends it too.
fn cause_loop(
    p: &Pass,
    items: &Value,
    cause: &str,
    key: &str,
    trip: i64,
    spent: &mut SpentLines,
) -> Option<Vec<Back>> {
    let firing = Some(p.firing());
    let backs = family::backs(items, cause, key, firing, trip, p.now() - p.set.window);
    if backs.len() < p.backs_min {
        return Some(Vec::new());
    }
    if let Some(last) = family::loop_owner(items, cause, key, firing) {
        if last.status == "ok" || last.n >= 2 || last.state != "done" {
            if last.state == "done" && !spent_has(spent, cause) {
                let slugs: Vec<String> = backs
                    .iter()
                    .map(|b| {
                        if b.fix == "-" {
                            b.slug.clone()
                        } else {
                            format!("{} {}", b.slug, b.fix)
                        }
                    })
                    .collect();
                let closes = backs.len().to_string();
                let a = asks::Spent {
                    cause,
                    key,
                    slugs: &slugs.join(", "),
                    items,
                    capability: "",
                    last: &last.slug,
                    found: &last.found,
                    closes: &closes,
                    route: "",
                };
                spent.push((cause.into(), key.into(), asks::spent_ask(&p.set, &a)));
            }
            return None;
        }
    }
    Some(backs)
}

/// What one row asks of its group's item.
enum Want {
    /// That the group queues none: an item or a settling fix stands for its cause.
    Wait,
    Item(Ask),
}

/// A row's part of its group's item.
#[derive(Clone)]
struct Ask {
    key: String,
    kind: &'static str,
    cause: String,
    /// The row's own tags.
    tags: String,
    tries: i64,
    /// Whether its closes make a loop, so its item is tagged `cause`.
    looped: bool,
    /// Its retry tags, and whether they pin the escalation model (retry_tags).
    more: String,
    model: bool,
}

/// The one item of a group's `asks`: its lead's ask with the group's tags. The lead is a loop first, then the
/// most tried, then the first seen, so its cause tag comes first (a reader that wants one takes that) and the
/// item gets the furthest step any of its causes is at. None for no asks.
fn merged(asks: &[Ask]) -> Option<(Ask, String)> {
    let (at, lead) = asks
        .iter()
        .enumerate()
        .max_by_key(|(n, a)| (a.looped, a.tries, std::cmp::Reverse(*n)))?;
    let rest = || asks.iter().enumerate().filter(move |(n, _)| *n != at);
    let mut tags = format!("red{} cause:{}", lead.kind, lead.cause);
    for (_, a) in rest() {
        tags += &format!(" cause:{}", a.cause);
    }
    tags += &lead.more;
    let mut own: Vec<&str> = Vec::new();
    for a in std::iter::once(lead).chain(rest().map(|(_, a)| a)) {
        for t in a.tags.split_whitespace() {
            if !own.contains(&t) {
                own.push(t);
            }
        }
    }
    for t in own {
        tags += &format!(" {t}");
    }
    Some((lead.clone(), tags))
}

/// One promote pass: its reads, and what its rows so far left: the spent causes, the causes seen and those an
/// ask stands for.
struct Run<'a> {
    p: &'a Pass,
    items: Value,
    board: Vec<Row>,
    state: upsert::State,
    members: String,
    spent: SpentLines,
    seen: HashSet<String>,
    standing: HashSet<String>,
}

/// triage_promote: how many red fixes were queued (see the module doc for the guards), one a group
/// (family::groups). A row its own fix item left started with no live item behind it is queued again with
/// --restart (ar-4654), and a promote that refuses is said with its reason.
pub(super) fn promote(p: &Pass, rows: &str, state: upsert::State, members: String) -> u32 {
    if !p.hold_free() {
        return 0;
    }
    let Ok(items) = p.items(None) else {
        return 0;
    };
    let Some(board) = board_rows(&p.set.board, false, true) else {
        return 0;
    };
    let mut run = Run {
        p,
        items,
        board,
        state,
        members,
        spent: Vec::new(),
        seen: HashSet::new(),
        standing: HashSet::new(),
    };
    let lines: Vec<&str> = rows.lines().collect();
    let of = family::groups(&lines);
    let wants: Vec<Option<Want>> = lines.iter().map(|l| run.want(l)).collect();
    let mut n = 0;
    for g in (0..lines.len()).filter(|g| of[*g] == *g) {
        let mine: Vec<usize> = (g..lines.len()).filter(|i| of[*i] == g).collect();
        if mine.iter().any(|i| matches!(wants[*i], Some(Want::Wait))) {
            continue;
        }
        let asks: Vec<Ask> = mine
            .iter()
            .filter_map(|i| match &wants[*i] {
                Some(Want::Item(a)) => Some(a.clone()),
                _ => None,
            })
            .collect();
        let keys: Vec<&str> = mine
            .iter()
            .map(|i| lines[*i].split('\t').next().unwrap_or(""))
            .collect();
        if run.queue_group(&keys, &asks) {
            n += 1;
        }
    }
    let text: String = run
        .spent
        .iter()
        .map(|(c, k, a)| format!("{c}\t{k}\t{a}\n"))
        .collect();
    asks::spent_write(&p.set, &text, rows);
    n
}

/// Whether a cause past its tries (`tried`) has had its escalation, so it queues nothing more: its final ask is
/// filed here, once, and the cause is spent.
fn final_item(
    p: &Pass,
    items: &Value,
    spent: &mut SpentLines,
    tried: &[&Value],
    cause: &str,
    key: &str,
    route: &str,
) -> bool {
    let Some(fin) = family::final_of(tried) else {
        return false;
    };
    if !spent_has(spent, cause) {
        let id = final_ask(p, items, &fin, cause, key, route, tried);
        spent.push((cause.into(), key.into(), id));
    }
    true
}

impl Run<'_> {
    /// What one row (`key TAB - TAB - TAB route TAB cause TAB tags`) asks of its group's item. None for
    /// nothing: its route queues none, or its cause is spent, seen already or waits on a fix no probe can read yet.
    fn want(&mut self, line: &str) -> Option<Want> {
        let p = self.p;
        let f = tab_read(line, 6);
        let (key, route, cause, tags) =
            (f[0].as_str(), f[3].as_str(), f[4].as_str(), f[5].as_str());
        if !p.queues(key, route) || (route == "alert" && self.asked(key, cause)) {
            return None;
        }
        let kind = p.kind(key);
        let trip = trip_of(p, key, cause)?;
        let owned = fleet_store::board_keys::owned_route(route);
        let trip_read = cause_read(p, key, cause, trip, owned || kind == " alert")?;
        let citems: &Value = trip_read.as_deref().unwrap_or(&self.items);
        let verdict = p.verdict(key)?;
        // An unreadable count is neither spent nor a try.
        let mine = items_of(citems, cause).ok()?;
        let rule = p.cause(trip, owned, verdict);
        let tries = rule.tries(&mine);
        if tries < 0 {
            // a fix its probe cannot read yet says nothing of the alert's other labels; nor does an owned red's
            let first = self.seen.insert(cause.to_string());
            return (first && !owned && !rule.proving(&mine)).then_some(Want::Wait);
        }
        let tried = p.cause(trip, owned, 0).tried(&mine);
        let mut backs = Vec::new();
        // an alert or owned route's merges were beside its red, so none came back
        if let (false, Some(t)) = (owned, trip) {
            match cause_loop(p, &self.items, cause, key, t, &mut self.spent) {
                Some(b) => backs = b,
                None if spent_has(&self.spent, cause) => return None,
                None => return Some(Want::Wait),
            }
        }
        let last_try = tries > p.fix_tries && backs.is_empty();
        // its escalation did not hold: one final item, then spent; a loop's one owner is its cause item instead
        if last_try && final_item(p, &self.items, &mut self.spent, &tried, cause, key, route) {
            return None;
        }
        if !self.seen.insert(cause.to_string()) {
            return None;
        }
        let (more, model) =
            retry_tags(tries, p.fix_tries, &family::slugs(&tried), &backs, last_try);
        Some(Want::Item(Ask {
            key: key.into(),
            kind,
            cause: cause.into(),
            tags: tags.into(),
            tries,
            looped: !backs.is_empty(),
            more,
            model,
        }))
    }

    /// Queues the one item of a group's `asks` on the row its `keys` are filed on: true when it did. A row of the
    /// group an item holds already stands for it.
    fn queue_group(&self, keys: &[&str], asks: &[Ask]) -> bool {
        let Some((lead, tags)) = merged(asks) else {
            return false;
        };
        let lines = group_lines(&self.board, keys, &self.members);
        if lines
            .iter()
            .any(|r| r.starts_with("- [/]") && family::in_hand(&self.items, r))
        {
            return false;
        }
        let raw = lines.into_iter().next().unwrap_or_default();
        let Some(restart) = self.restart(&raw, lead.kind, &lead.key) else {
            return false;
        };
        if let Err(err) = queue(&self.argv(restart, lead.model, tags, &raw)) {
            let head: String = raw.chars().take(5).collect();
            say(
                WRITER,
                &format!("triage: could not queue {} ({head}): {err}", lead.key),
            );
            return false;
        }
        true
    }

    /// An alert's cause an ask stands for this pass: it gets no item.
    fn asked(&mut self, key: &str, cause: &str) -> bool {
        if self.standing.contains(cause) {
            return true;
        }
        let Some(ask) = stands(self.p, &self.items, cause) else {
            return false;
        };
        say(
            WRITER,
            &format!("triage: {cause} ({key}) stands on ask {ask}: no item"),
        );
        self.standing.insert(cause.to_string());
        true
    }

    /// Whether the row queues again with --restart: an open row does not, a started one only when its own item
    /// is done and none is in hand; None for one that queues nothing (no open row says why).
    fn restart(&self, raw: &str, kind: &str, key: &str) -> Option<bool> {
        if raw.starts_with("- [ ]") {
            return Some(false);
        }
        if raw.starts_with("- [/]") {
            let done = agent_core::sheet_rows::row_id(raw).is_some_and(|id| {
                self.items
                    .items()
                    .iter()
                    .any(|i| i.str_at("slug") == id && i.str_at("state") == "done")
            });
            return (done && !family::in_hand(&self.items, raw)).then_some(true);
        }
        if let Some(l) = upsert::rowless(kind, raw, key, &self.state.owned) {
            say(WRITER, &l);
        }
        None
    }

    /// The promote's argv for a row.
    fn argv(&self, restart: bool, model: bool, tags: String, raw: &str) -> Vec<String> {
        let p = self.p;
        let mut argv = p.promote.clone();
        argv.push("--agent".into());
        if restart {
            argv.push("--restart".into());
        }
        argv.extend(["--project".into(), p.set.board.clone()]);
        if model {
            argv.extend(["--model".into(), p.set.model.clone()]);
        }
        argv.extend(["--tags".into(), tags, "--raw".into(), raw.into()]);
        argv
    }
}

/// The one ask of a cause past its final item, which spends it.
fn final_ask(
    p: &Pass,
    items: &Value,
    fin: &family::Final,
    cause: &str,
    key: &str,
    route: &str,
    tried: &[&Value],
) -> String {
    let capability = asks::human_key(&p.set, &fin.keys).unwrap_or_default();
    let a = asks::Spent {
        cause,
        key,
        slugs: &family::slugs(tried),
        items,
        capability: &capability,
        last: &fin.slug,
        found: &fin.found,
        closes: "",
        route,
    };
    asks::spent_ask(&p.set, &a)
}

/// The trip a row's tries count from: Some(None) for a red with no watch trip. An alert counts its tries from
/// its firing; with no firing start it gets no item (None), since counting over the window spends it on
/// earlier firings' fixes and asks the human.
fn trip_of(p: &Pass, key: &str, cause: &str) -> Option<Option<i64>> {
    if !key.starts_with(ALERT) {
        return Some(p.watch_trip(key));
    }
    let trip = live::alert_trip(key);
    if trip.is_none() {
        let watch =
            crate::triage_files::setting("TRIAGE_ALERT_WATCH", &crate::triage_files::process_env)
                .unwrap_or_default();
        say(
            WRITER,
            &format!("triage: {cause} ({key}) has no firing start in {watch}'s evidence: no item"),
        );
        return None;
    }
    Some(trip)
}

/// The items a cause's tries count in: Some(None) for the pass's own read. An alert or owned route's trip
/// stands on an item closed ok since it however long ago, and one alert's firing outlasts the window when its
/// CronJob runs less often, so an older trip reads from the trip (ar-6326); None when that read fails.
fn cause_read(
    p: &Pass,
    key: &str,
    cause: &str,
    trip: Option<i64>,
    from_trip: bool,
) -> Option<Option<Rc<Value>>> {
    if !from_trip {
        return Some(None);
    }
    match p.trip_items(trip) {
        Ok(c) => Some(c),
        Err(_) => {
            say(
                WRITER,
                &format!("triage: {cause} ({key}) cannot read the queue since its trip: no item"),
            );
            None
        }
    }
}

/// The promote's retry tags after `cause:` (` retry:`, ` escalate retry:`, ` cause retry:` once per looped
/// slug, ` final retry:`), and whether the item is pinned to the escalation model.
fn retry_tags(
    tries: i64,
    fix_tries: i64,
    slugs: &str,
    backs: &[Back],
    last_try: bool,
) -> (String, bool) {
    if last_try {
        return (format!(" final retry:{slugs}"), true);
    }
    if !backs.is_empty() {
        let mut once: Vec<&str> = Vec::new();
        for b in backs {
            if !once.contains(&b.slug.as_str()) {
                once.push(&b.slug);
            }
        }
        return (format!(" cause retry:{}", once.join(",")), true);
    }
    let more = if tries == 0 {
        String::new()
    } else {
        format!(" retry:{slugs}")
    };
    if tries >= fix_tries {
        return (format!(" escalate{more}"), true);
    }
    (more, false)
}

/// Runs the promote, its stdout dropped; Err is its stderr's last line.
fn queue(argv: &[String]) -> Result<(), String> {
    let Some((prog, args)) = argv.split_first() else {
        return Err(String::new());
    };
    match fleet_base::output(
        Command::new(prog)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped()),
    ) {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => {
            let e = String::from_utf8_lossy(&o.stderr);
            Err(e
                .trim_end_matches('\n')
                .rsplit('\n')
                .next()
                .unwrap_or("")
                .to_string())
        }
        Err(e) => Err(e.to_string()),
    }
}

/// triage-spent-ask: the spent cause's ask id, from its flags and the queue items on `input`.
fn spent_ask(c: &Call, input: Input) -> Result<String, String> {
    let set = Set::read()?;
    let items = json::parse(&input()?).unwrap_or(Value::Arr(Vec::new()));
    let f = |k: &str| c.flag(k).unwrap_or("");
    let a = asks::Spent {
        cause: fleet_base::call::need(c, "--cause")?,
        key: fleet_base::call::need(c, "--key")?,
        slugs: f("--slugs"),
        items: &items,
        capability: f("--capability"),
        last: f("--final"),
        found: f("--found"),
        closes: f("--closes"),
        route: f("--route"),
    };
    Ok(asks::spent_ask(&set, &a))
}

/// `fleet-triage triage --backs`: a cause's closes it came back after, `slug TAB fix TAB finished`
/// each; 1 when the queue cannot be read.
pub(super) fn backs_of(cause: &str, before: i64, key: &str) -> Result<(i32, String), String> {
    let p = Pass::read(None)?;
    let Ok(items) = p.items(None) else {
        say(
            WRITER,
            &format!(
                "triage --backs: cannot read the queue ({})",
                conf::get("TRIAGE_ITEMS_CMD")
            ),
        );
        return Ok((1, String::new()));
    };
    let backs = family::backs(&items, cause, key, None, before, p.now() - p.set.window);
    Ok((
        0,
        backs
            .iter()
            .map(|b| format!("{}\t{}\t{}\n", b.slug, b.fix, b.finished))
            .collect(),
    ))
}

/// The op's exit code; `c.op` is one of OPS.
pub fn op(c: &Call) -> Result<i32, String> {
    let (code, t) = text(c, &|| c.stdin_text())?;
    fleet_base::call::put(&t);
    Ok(code)
}

/// The op's exit code and the text it prints, `input` its stdin; `c.op` is one of OPS.
pub fn text(c: &Call, input: Input) -> Result<(i32, String), String> {
    let t = match c.op.as_str() {
        "triage-red-family" => {
            asks::red_family(&Set::read()?, c.word(0, "a key")?, c.word(1, "a cause")?)
        }
        "triage-human-key" => match asks::human_key(&Set::read()?, c.word(0, "keys")?) {
            Some(k) => k,
            None => return Ok((1, String::new())),
        },
        "triage-spent-write" => {
            let set = Set::read()?;
            asks::spent_write(&set, c.flag("--spent").unwrap_or(""), strip_nl(&input()?));
            String::new()
        }
        _ => spent_ask(c, input)?,
    };
    Ok((0, t))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn back(slug: &str) -> Back {
        Back {
            slug: slug.into(),
            fix: "-".into(),
            finished: String::new(),
        }
    }

    #[test]
    fn retry_tags_escalate_at_the_tries_and_a_final_or_loop_wins() {
        let none: &[Back] = &[];
        assert_eq!(retry_tags(0, 2, "", none, false), (String::new(), false));
        assert_eq!(
            retry_tags(1, 2, "ar-1", none, false),
            (" retry:ar-1".into(), false)
        );
        assert_eq!(
            retry_tags(2, 2, "ar-1,ar-2", none, false),
            (" escalate retry:ar-1,ar-2".into(), true)
        );
        assert_eq!(
            retry_tags(3, 2, "ar-1,ar-2,ar-3", none, true),
            (" final retry:ar-1,ar-2,ar-3".into(), true)
        );
        let backs = [back("ar-4"), back("ar-5"), back("ar-4")];
        assert_eq!(
            retry_tags(0, 2, "", &backs, false),
            (" cause retry:ar-4,ar-5".into(), true)
        );
    }

    #[test]
    fn a_groups_item_carries_every_cause_and_its_most_tried_ones_step() {
        let ask = |cause: &str, tries: i64, looped: bool, more: &str, tags: &str| Ask {
            key: format!("check(alert): Disk {cause}"),
            kind: " alert",
            cause: cause.into(),
            tags: tags.into(),
            tries,
            looped,
            more: more.into(),
            model: looped,
        };
        let tags = |asks: &[Ask]| merged(asks).map(|(l, t)| (l.cause, t));
        assert_eq!(tags(&[]), None);
        assert_eq!(
            tags(&[ask("a", 0, false, "", "t3"), ask("b", 0, false, "", "t3 x")]),
            Some(("a".into(), "red alert cause:a cause:b t3 x".into()))
        );
        let three = [
            ask("a", 0, false, "", ""),
            ask("b", 2, false, " escalate retry:ar-1", ""),
            ask("c", 0, true, " cause retry:ar-2", ""),
        ];
        assert_eq!(
            tags(&three[..2]),
            Some((
                "b".into(),
                "red alert cause:b cause:a escalate retry:ar-1".into()
            ))
        );
        assert_eq!(
            tags(&three),
            Some((
                "c".into(),
                "red alert cause:c cause:a cause:b cause retry:ar-2".into()
            ))
        );
    }

    #[test]
    fn a_pass_answers_its_log_read_from_the_one_it_is_handed() {
        // the three commands the fleet-bench entry exports
        let s = fleet_base::test_util::calls::Script::new();
        for k in ["TRIAGE_ASK_CMD", "TRIAGE_NOTIFY_CMD", "TRIAGE_PROMOTE_CMD"] {
            s.env(k, "false");
        }
        let p = Pass::read(Some(Some("a run failed\n".into()))).unwrap();
        assert_eq!(
            live::log_lines(p.now(), &p.snap),
            Some(b"a run failed\n".to_vec())
        );
        let failed = Pass::read(Some(None)).unwrap();
        assert_eq!(live::log_lines(failed.now(), &failed.snap), None);
    }
}
