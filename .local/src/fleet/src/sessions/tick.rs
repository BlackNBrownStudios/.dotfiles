//! The tick's reads over a pass's rows that call nothing back: what moved since the last tick
//! (`transitions`), the rows a blind source keeps at their last good cells (`keep_blind`), the
//! board's eta cells from fleet-bench's estimates (`eta_cells`), the overdue verdicts
//! (`overdue`) and the state document driver/write.rs renames into place (`state_doc`). The
//! driver (driver/) calls them in process.

use crate::plans::records;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::collections::{HashMap, HashSet};

/// awk's `$i` on a tab-split line: 1-based, empty past the last cell.
pub(super) fn cell<'a>(cells: &[&'a str], i: usize) -> &'a str {
    cells.get(i - 1).copied().unwrap_or("")
}

fn sid(line: &str) -> &str {
    line.split('\t').next().unwrap_or("")
}

/// The board cells' stage columns, 3 to 11, by name.
const STAGES: [&str; 9] = [
    "sync",
    "conflicts",
    "tree",
    "pr",
    "ci",
    "plan",
    "quality",
    "stage",
    "labels",
];

/// The previous rows by session id, the last line of an id winning, in the order ids first came.
fn by_sid(text: &str) -> (Vec<&str>, HashMap<&str, &str>) {
    let (mut order, mut rows) = (Vec::new(), HashMap::new());
    for l in records(text) {
        if rows.insert(sid(l), l).is_none() {
            order.push(sid(l));
        }
    }
    (order, rows)
}

/// What changed between two board-cell files: a new row, a changed stage cell or project, and a
/// row gone, one line each, a gone row in the previous file's order. The new and gone lines end in
/// ` sid=<session id>`: a target like hub/dotfiles:3 is reused within a day, so only the id ties a
/// close to the shepherd nudge that preceded it (ar-2013).
pub fn transitions(prev: &str, cur: &str) -> Vec<String> {
    let (order, rows) = by_sid(prev);
    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    for l in records(cur) {
        let c: Vec<&str> = l.split('\t').collect();
        let f = |i| cell(&c, i);
        seen.insert(f(1));
        let Some(p) = rows.get(f(1)) else {
            out.push(format!("{}  new: {} ({}) sid={}", f(2), f(10), f(14), f(1)));
            out.push(format!("{}  project - -> {}", f(2), f(21)));
            continue;
        };
        let p: Vec<&str> = p.split('\t').collect();
        let mut moved: Vec<String> = (3..=11)
            .filter(|&i| cell(&p, i) != f(i))
            .map(|i| format!("{} {} -> {}", STAGES[i - 3], cell(&p, i), f(i)))
            .collect();
        if cell(&p, 21) != f(21) {
            let was = Some(cell(&p, 21)).filter(|s| !s.is_empty()).unwrap_or("-");
            moved.push(format!("project {was} -> {}", f(21)));
        }
        if !moved.is_empty() {
            let why = if cell(&p, 10) != f(10) {
                format!(" ({})", f(14))
            } else {
                String::new()
            };
            out.push(format!("{}  {}{why}", f(2), moved.join(", ")));
        }
    }
    for s in order.into_iter().filter(|s| !seen.contains(s)) {
        let p: Vec<&str> = rows[s].split('\t').collect();
        out.push(format!("{}  gone sid={s}", cell(&p, 2)));
    }
    out
}

/// The current cells with each row a blind source fed put back to its previous cells: ids, `+`
/// (the previous rows not listed are kept) or `*` (every row is the previous one) in `blind`. So a
/// failed read logs no blink and the next good one is compared with the last good one. An id is a
/// row whose own source failed (the PR store, the run ledger, gh), `+` a remote agent-panel read
/// with a gap, `*` the local agent-panel, which feeds every row. A blind row with no previous cells
/// waits for a good read before it is new. Every other row is logged as read, so one blind source
/// does not hold the whole fleet (ar-1116, 2026-11-08 20:27 to 11-09 03:10).
pub fn keep_blind(prev: &str, cur: &str, blind: &str) -> Vec<String> {
    let blind: HashSet<&str> = records(blind).map(sid).collect();
    let all = blind.contains("*");
    let mut order = Vec::new();
    let mut rows = HashMap::new();
    for l in records(prev) {
        order.push(sid(l));
        rows.insert(sid(l), l);
    }
    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    for l in records(cur).filter(|_| !all) {
        let s = sid(l);
        let kept = if blind.contains(s) {
            rows.get(s).copied()
        } else {
            Some(l)
        };
        if let Some(k) = kept {
            out.push(k.to_string());
            seen.insert(s);
        }
    }
    if all || blind.contains("+") {
        out.extend(
            order
                .into_iter()
                .filter(|s| !seen.contains(s))
                .map(|s| rows[s].to_string()),
        );
    }
    out
}

/// fleet-bench's basis short: `session-median(3)` -> `s3`, its calibration suffix dropped,
/// anything else as it is.
fn short_basis(b: &str) -> String {
    let short = || -> Option<String> {
        let (kind, rest) = b.split_once("-median(")?;
        let first = kind.chars().next()?;
        let (n, tail) = rest.split_once(')')?;
        let digits = !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit());
        let word = kind.bytes().all(|c| c.is_ascii_lowercase());
        (digits && word && (tail.is_empty() || tail.starts_with(' ')))
            .then(|| format!("{first}{n}"))
    };
    short().unwrap_or_else(|| b.to_string())
}

/// One `sid<TAB>when basis<TAB>epoch` line for each unfinished session fleet-bench's `eta --json`
/// lines estimate: `HH:MM` on `today`, `Day HH:MM` on a later day. Where jq would have stopped
/// (text that is not JSON, an epoch or basis of the wrong type), the lines stop.
pub fn eta_cells(raw: &str, today: &str) -> Vec<String> {
    let mut out = Vec::new();
    for v in json::stream(raw) {
        let Ok((v, _)) = v else { break };
        let e = v.at("eta_epoch");
        if !matches!(v, Value::Obj(_)) || *e == Value::Null || v.at("finished").truthy() {
            continue;
        }
        let Some(t) = e.as_f64().map(|t| t as i64) else {
            break;
        };
        let mut when = if clock::local_day(t) == today {
            clock::local_clock(t)
        } else {
            clock::local_hm(t)
        };
        match v.at("basis") {
            Value::Null | Value::Bool(false) => {}
            Value::Str(b) => when = format!("{when} {}", short_basis(b)),
            _ => break,
        }
        let (Ok(s), Ok(at)) = (json::tsv_cell(v.at("session_id")), json::tsv_cell(e)) else {
            break;
        };
        out.push(format!("{s}\t{}\t{at}", json::tsv_escape(&when)));
    }
    out
}

/// A row's tmux session, the part of its target before the first `:`.
fn session_of(row: &Value) -> Value {
    match row.at("target") {
        Value::Str(t) => Value::Str(t.split(':').next().unwrap_or("").to_string()),
        _ => Value::Null,
    }
}

/// jq's `[a, b] | max` of two numbers, the first on a tie.
fn larger(a: Value, b: Value) -> Value {
    if json::cmp(&b, &a).is_ge() {
        b
    } else {
        a
    }
}

/// The row whose plan phase is worked: the plan row itself, or the live row its `phase_runner`
/// names (ar-1497). None when the runner is live but no row of it is found.
fn runner<'a>(o: &'a Value, rows: &'a [Value], live: &[Value]) -> Option<&'a Value> {
    let run = o.or("phase_runner", &Value::Null);
    if *run == Value::Null || *run == session_of(o) || !live.contains(run) {
        return Some(o);
    }
    rows.iter().find(|r| session_of(r) == *run)
}

/// No landing wait holds the row: neither a gate's minutes nor the landing-queue label.
fn unheld(r: &Value) -> bool {
    *r.at("wait_min") == Value::Null && *r.at("landing_queue") == Value::Null
}

/// One overdue verdict as jq built it, or None for a phase not overdue.
fn verdict(
    e: &Value,
    rows: &HashMap<String, &Value>,
    all: &[Value],
    live: &[Value],
    now: f64,
    floor: &Value,
) -> Option<(Value, Value)> {
    let pm = e.at("phase_min");
    let open = json::cmp(e.at("phases_done"), e.at("phases_total")).is_lt();
    if e.at("finished").truthy()
        || *pm == Value::Null
        || *e.at("phase_since_epoch") == Value::Null
        || !open
    {
        return None;
    }
    let o = *rows.get(&e.at("session_id").text())?;
    if !unheld(o) || o.at("phase_queued").truthy() {
        return None;
    }
    let limit = larger(Value::Num(2.0 * pm.f()), floor.clone());
    let wall = ((now - e.at("phase_since_epoch").f()) / 60.0).floor();
    let at = runner(o, all, live).filter(|a| unheld(a) && *a.at("active_min") != Value::Null)?;
    let base = if at == o {
        e.at("phase_active_base").clone()
    } else {
        Value::Num(0.0)
    };
    if wall < limit.f() || base == Value::Null {
        return None;
    }
    let age = (at.at("active_min").f() - base.f()).max(0.0).min(wall);
    if age < limit.f() {
        return None;
    }
    Some((
        at.at("session_id").clone(),
        verdict_doc(e, o, at, age, limit, floor),
    ))
}

/// The open phase's name: the runner's own first open phase when another session runs the row's
/// plan, else the row's next phase.
fn phase_name(o: &Value, at: &Value) -> Value {
    let first_open = o
        .at("phases")
        .items()
        .iter()
        .find(|p| p.at("state").as_str() == Some("open"));
    match first_open.map(|p| p.at("name")) {
        Some(n) if at != o && n.truthy() => n.clone(),
        _ => o.or("next_phase", &Value::Str("-".into())).clone(),
    }
}

/// The verdict's object, keys in jq's order.
fn verdict_doc(e: &Value, o: &Value, at: &Value, age: f64, limit: Value, floor: &Value) -> Value {
    let pm = e.at("phase_min");
    let done = json::num(e.at("phases_done").f() + 1.0);
    Value::obj(vec![
        (
            "phase",
            Value::Str(format!("phase {done}/{}", e.at("phases_total").text())),
        ),
        ("name", phase_name(o, at)),
        ("age_min", Value::Num(age)),
        ("expected_min", pm.clone()),
        ("limit_min", limit),
        ("escalate_min", larger(pm.clone(), floor.clone())),
        ("basis", e.or("basis", &Value::Null).clone()),
        ("plan_target", o.at("target").clone()),
    ])
}

/// The overdue verdicts of fleet-bench's estimates (`eta`) over the rows (`rows`), one a session,
/// the longest open, keyed by session id.
///
/// A plan's open phase is overdue once it has worked twice its estimate (`fleet-bench eta --json`:
/// phase_min, phase_since_epoch) and at least `floor` minutes (FLEET_OVERDUE_MIN, 60: the least a
/// phase runs before it can be overdue, whatever its eta). Its age is work time, never wall clock:
/// on the plan's own row, active_min now less phase_active_base (fleet-bench: active_min when the
/// phase opened), and on a runner, whose session is the phase's, its whole active_min; capped at the
/// wall-clock age. A phase paused overnight on the human or parked does not age (2026-11-06
/// dotfiles:6 read 437m for 7h of human wait, ar-528); with no base sampled yet there is no verdict.
///
/// Not overdue: a finished plan; a phase whose queue item has not started (phase_queued: queued,
/// held by an after: or at: gate, or a gated board row; ar-528), since nothing works it yet; a
/// session in a landing wait (wait_min, or landing_queue: set while its gate is queued or its open
/// PR is in the landing queue, rides a train or was refused by the slot holder, whether or not a
/// gate is live to give it minutes, and 0 is still set; on 2026-11-15 unity-core-playground-agent-3
/// sat 3.5h in the landing queue with #2726 green and was nudged overdue, ar-2525, ar-8854).
///
/// The verdict goes on the session running the phase (phase_runner), not on every session on the
/// plan file (ar-1497); a runner with no row of its own leaves it on the plan row. One verdict a
/// session: {phase ("phase k/n"), name, age_min, expected_min, limit_min, escalate_min (how long a
/// nudge waits before it goes to the human: a phase-length, at least the floor), basis, plan_target
/// (the row whose plan it is)}.
pub fn overdue(now: f64, floor: &Value, rows: &str, eta: &str) -> Result<Value, String> {
    let all = json::slurp(rows, "rows")?;
    let by: HashMap<String, &Value> = all.iter().map(|r| (r.at("session_id").text(), r)).collect();
    let live: Vec<Value> = all.iter().map(session_of).collect();
    let mut found = Vec::new();
    for e in json::slurp(eta, "eta")?
        .iter()
        .filter(|e| matches!(e, Value::Obj(_)))
    {
        found.extend(verdict(e, &by, &all, &live, now, floor));
    }
    let groups = json::group_by(found, |(k, _)| k.clone());
    let mut out = Vec::new();
    for g in groups {
        let best = g.into_iter().reduce(|best, x| {
            if json::cmp(x.1.at("age_min"), best.1.at("age_min")).is_ge() {
                x
            } else {
                best
            }
        });
        out.extend(best.map(|(k, v)| (k.text(), v)));
    }
    Ok(Value::Obj(out))
}

/// What the state document is built from: the pass's settings and the files it wrote.
pub struct Doc<'a> {
    pub now: i64,
    pub host: &'a str,
    pub order: &'a str,
    pub finished: &'a str,
    pub progress: &'a str,
    pub idle_min: &'a str,
    pub unreadable: &'a str,
    pub silent: &'a str,
    pub asks: &'a str,
    pub rows: &'a str,
    pub stopped: &'a str,
    pub eta: &'a str,
    pub overdue: &'a str,
}

/// jq's `split(" ")`: an empty string is no word.
fn split_words(s: &str) -> Vec<Value> {
    if s.is_empty() {
        return Vec::new();
    }
    s.split(' ').map(|w| Value::Str(w.to_string())).collect()
}

/// The non-empty lines of a file.
fn nonempty(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n').filter(|l| !l.is_empty())
}

/// The non-empty lines of a file, sorted and each once (`sort -u`, by bytes).
fn sorted_lines(text: &str) -> Vec<&str> {
    let mut l: Vec<&str> = nonempty(text).collect();
    l.sort_unstable();
    l.dedup();
    l
}

fn lines_json(lines: &[&str], what: &str) -> Result<Vec<Value>, String> {
    lines
        .iter()
        .map(|l| json::parse(l).ok_or(format!("{what}: a line is not JSON: {l}")))
        .collect()
}

/// A string cell, null when missing or empty.
fn cell_or_null(c: &[&str], i: usize) -> Value {
    Some(cell_val(c, i))
        .filter(|v| v.as_str() != Some(""))
        .unwrap_or(Value::Null)
}

/// A cell as jq's `.[i]` reads it: null past the last.
fn cell_val(c: &[&str], i: usize) -> Value {
    c.get(i).map_or(Value::Null, |s| Value::Str(s.to_string()))
}

/// One pending ask as hub Home reads it, from an `agent-ask list` line.
fn ask(line: &str) -> Value {
    let c: Vec<&str> = line.split('\t').collect();
    let q = json::head(c.get(5).copied().unwrap_or(""), 160);
    let mut a = Value::obj(vec![
        ("id", cell_val(&c, 0)),
        ("project", cell_val(&c, 1)),
        ("kind", cell_val(&c, 4)),
        ("question", Value::Str(q.to_string())),
        ("task", cell_or_null(&c, 7)),
        ("created", cell_val(&c, 11)),
        ("session", cell_or_null(&c, 12)),
        ("claude_session", cell_or_null(&c, 15)),
        ("recommend", cell_or_null(&c, 10)),
        ("judge", cell_or_null(&c, 16)),
    ]);
    // audit_of is set only on an audit (hub-core Needs you leaves those out); judge_level is the
    // answer judge's level (self, repo, fleet, critical), and the briefing batches an ask below critical
    // unless its judge_rule is takes-away.
    for (key, i) in [("judge_rule", 21), ("audit_of", 32), ("judge_level", 33)] {
        if let v @ Value::Str(_) = cell_or_null(&c, i) {
            a.put(key, v);
        }
    }
    a
}

/// The eta cells by session id: the cell and its epoch (a number, else null).
fn eta_by_sid(text: &str) -> HashMap<&str, (Value, Value)> {
    let mut out = HashMap::new();
    for l in nonempty(text) {
        let c: Vec<&str> = l.split('\t').collect();
        let at = c.get(2).and_then(|s| json::number(s));
        out.insert(c[0], (cell_val(&c, 1), at.unwrap_or(Value::Null)));
    }
    out
}

fn bucket_in(r: &Value, set: &[&str]) -> bool {
    r.at("bucket").as_str().is_some_and(|b| set.contains(&b))
}

/// The session rows, each with its eta cell and overdue verdict.
fn sessions(rows: &[Value], eta: &str, od: &Value) -> Vec<Value> {
    let eta = eta_by_sid(eta);
    let mut out = Vec::new();
    for r in rows
        .iter()
        .filter(|r| !bucket_in(r, &MAIN_BUCKETS) && !bucket_in(r, &SHARED_BUCKETS))
    {
        let mut r = r.clone();
        let id = r.at("session_id").as_str().map(str::to_string);
        if let Some((cell, at)) = id.as_deref().and_then(|s| eta.get(s)) {
            r.put("eta", cell.clone());
            r.put("eta_epoch", at.clone());
        }
        let v = id.map_or(Value::Null, |s| od.at(&s).clone());
        r.put("overdue", v);
        out.push(r);
    }
    out
}

/// A main-branch row's keys after its target and id; a shared-test row's are the first five.
const MAIN_KEYS: [&str; 6] = [
    "reason",
    "fact",
    "nudged",
    "escalated",
    "owners",
    "wait_until",
];

/// The buckets of the main-branch rows and of the shared-test rows, kept out of `sessions`.
const MAIN_BUCKETS: [&str; 2] = ["NIGHTLY", "CHECKOUT"];
const SHARED_BUCKETS: [&str; 1] = ["SHARED"];

/// The main-branch (NIGHTLY, CHECKOUT) or shared-test (SHARED) rows under their own keys.
fn others(rows: &[Value], set: &[&str], first: &str, keys: &[&str]) -> Vec<Value> {
    let pick = |r: &Value| {
        let mut kv = vec![
            (first, r.at("target").clone()),
            ("id", r.at("session_id").clone()),
        ];
        kv.extend(keys.iter().map(|k| (*k, r.at(k).clone())));
        Value::obj(kv)
    };
    rows.iter()
        .filter(|r| bucket_in(r, set))
        .map(pick)
        .collect()
}

/// Every bucket with its count, zeros included: a reader that keys on the buckets present would
/// keep the last non-zero count of a bucket after it empties (agent-mqtt-publish did). The
/// shepherd pass (label shepherd) is listed but not counted: it is not an agent session.
fn counts(order: &str, sessions: &[Value]) -> Value {
    let shepherd = |r: &&Value| match r.at("labels") {
        Value::Arr(l) => l.contains(&Value::Str("shepherd".into())),
        Value::Str(s) => s.contains("shepherd"),
        _ => false,
    };
    let b: Vec<Value> = sessions
        .iter()
        .filter(|r| !shepherd(r))
        .map(|r| r.at("bucket").clone())
        .collect();
    let mut keys: Vec<Value> = split_words(order)
        .into_iter()
        .chain(b.iter().cloned())
        .collect();
    keys.sort_by(json::cmp);
    keys.dedup_by(|a, b| json::cmp(a, b).is_eq());
    let count = |k: &Value| Value::Num(b.iter().filter(|x| *x == k).count() as f64);
    Value::Obj(keys.iter().map(|k| (k.text(), count(k))).collect())
}

/// The machine that wrote this (fleet-hosts.sh FLEET_HOST): a row with no host runs here.
fn host(h: &str) -> Value {
    Some(h)
        .filter(|h| !h.is_empty())
        .map_or(Value::Null, |h| Value::Str(h.into()))
}

/// The bucket words readers take from the document, and the idle line (FLEET_IDLE_MIN) past which
/// a session reads idle; fleet-dispatch's waits rule reads it (ar-4662).
fn vocab(d: &Doc) -> Value {
    let idle = json::number(d.idle_min).unwrap_or(Value::Null);
    Value::obj(vec![
        ("buckets", Value::Arr(split_words(d.order))),
        ("finished", Value::Arr(split_words(d.finished))),
        ("in_progress", Value::Arr(split_words(d.progress))),
        ("idle_min", idle),
    ])
}

/// The state document driver/write.rs renames into place (schema 2); a row, silent line or
/// overdue file that is not JSON fails it.
pub fn state_doc(d: &Doc) -> Result<Value, String> {
    let rows = lines_json(&nonempty(d.rows).collect::<Vec<_>>(), "rows")?;
    let od = json::slurp(d.overdue, "overdue")?
        .into_iter()
        .next()
        .unwrap_or(Value::Null);
    let unread = sorted_lines(d.unreadable)
        .into_iter()
        .map(|l| Value::Str(l.into()))
        .collect();
    let sessions = sessions(&rows, d.eta, &od);
    let stopped = d
        .stopped
        .split('\n')
        .filter_map(json::parse)
        .filter(|v| matches!(v, Value::Obj(_)));
    let counts = counts(d.order, &sessions);
    Ok(Value::obj(vec![
        ("schema", Value::Num(2.0)),
        ("generated_epoch", Value::Num(d.now as f64)),
        ("generated_at", Value::Str(clock::utc_z(d.now))),
        ("host", host(d.host)),
        ("vocab", vocab(d)),
        ("unreadable", Value::Arr(unread)),
        (
            "silent",
            Value::Arr(lines_json(&sorted_lines(d.silent), "silent")?),
        ),
        ("sessions", Value::Arr(sessions)),
        (
            "main",
            Value::Arr(others(&rows, &MAIN_BUCKETS, "repo", &MAIN_KEYS)),
        ),
        (
            "shared",
            Value::Arr(others(&rows, &SHARED_BUCKETS, "test", &MAIN_KEYS[..5])),
        ),
        ("asks", Value::Arr(nonempty(d.asks).map(ask).collect())),
        ("stopped", Value::Arr(stopped.collect())),
        ("counts", counts),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// common.bash's `cells`: one board-cells line, stage ci, stage, reason and project set.
    fn cells(sid: &str, target: &str, ci: &str, stage: &str, project: &str) -> String {
        format!("{sid}\t{target}\tcurrent\tno\tclean\t#1 open\t{ci}\t1/2\t-\t{stage}\t-\t5m\t1h0m\twhy {stage}\t-\t-\t-\t-\t-\t-\t{project}\n")
    }

    #[test]
    fn transitions_name_what_appeared_left_or_changed_a_stage_cell_and_nothing_else() {
        let prev = [
            cells("a", "s-a", "pending", "WORKING", "proj"),
            cells("b", "s-b", "pass", "DONE", "proj"),
            cells("d", "s-d", "pass", "DONE", "one"),
        ]
        .concat();
        let b = cells("b", "s-b", "pass", "DONE", "proj")
            .replace("5m", "9m")
            .replace("1h0m", "1h4m");
        let cur = [
            cells("a", "s-a", "fail", "STALLED", "proj"),
            b,
            cells("c", "s-c", "-", "LANDED", "proj"),
            cells("d", "s-d", "pass", "DONE", "two"),
        ]
        .concat();
        assert_eq!(
            transitions(&prev, &cur),
            [
                "s-a  ci pending -> fail, stage WORKING -> STALLED (why STALLED)",
                "s-c  new: LANDED (why LANDED) sid=c",
                "s-c  project - -> proj",
                "s-d  project one -> two",
            ]
        );
        assert_eq!(
            transitions(&cur, &prev),
            [
                "s-a  ci fail -> pending, stage STALLED -> WORKING (why WORKING)",
                "s-d  project two -> one",
                "s-c  gone sid=c"
            ]
        );
    }

    #[test]
    fn transitions_skip_a_re_estimated_eta_and_an_old_state_with_no_eta_column() {
        let row = cells("a", "s-a", "pass", "WORKING", "proj");
        let with = |eta: &str| format!("{}\t{eta}\n", row.trim_end());
        assert!(transitions(&with("20:00 default"), &with("21:30 session(2)")).is_empty());
        assert!(transitions(&row, &with("21:30 session(2)")).is_empty());
        // negative control: a project cell missing from an old state reads "-"
        let old: String = row.rsplit_once('\t').unwrap().0.to_string() + "\n";
        assert_eq!(transitions(&old, &row), ["s-a  project - -> proj"]);
    }

    #[test]
    fn keep_blind_keeps_a_blind_rows_cells_plus_keeps_unlisted_rows_star_keeps_all() {
        let prev = "a\ts1:1\told\nb\ts2:1\told\nc\ts3:1\told\n";
        let cur = "a\ts1:1\tnew\nb\ts2:1\tnew\nd\ts4:1\tnew\n";
        let run = |blind| keep_blind(prev, cur, blind).join("\n");
        assert_eq!(run("b\n"), "a\ts1:1\tnew\nb\ts2:1\told\nd\ts4:1\tnew");
        assert_eq!(run("d\n"), "a\ts1:1\tnew\nb\ts2:1\tnew");
        assert_eq!(
            run("+\n"),
            "a\ts1:1\tnew\nb\ts2:1\tnew\nd\ts4:1\tnew\nc\ts3:1\told"
        );
        assert_eq!(run("*\n"), prev.trim_end());
        assert_eq!(run(""), cur.trim_end());
    }

    #[test]
    fn eta_cells_today_as_hh_mm_a_later_day_with_its_weekday_the_basis_short() {
        let t = 1_800_000_000_i64;
        let later = t + 2 * 86400;
        let today = clock::local_day(t);
        let raw = format!(
            "{{\"session_id\":\"a\",\"finished\":false,\"eta_epoch\":{t},\"basis\":\"session-median(3)\"}}\n\
             {{\"session_id\":\"b\",\"finished\":false,\"eta_epoch\":{later},\"basis\":\"default\"}}\n\
             {{\"session_id\":\"c\",\"finished\":false,\"eta_epoch\":null,\"basis\":null}}\n\
             {{\"session_id\":\"d\",\"finished\":true,\"eta_epoch\":{t},\"basis\":\"default\"}}\n\
             {{\"session_id\":\"e\",\"finished\":false,\"eta_epoch\":{t}}}\n\
             {{\"session_id\":\"f\",\"finished\":false,\"eta_epoch\":{t},\"basis\":\"project-median(34) x1.15 (n=70)\"}}\n"
        );
        let at = clock::local_clock(t);
        assert_eq!(
            eta_cells(&raw, &today),
            [
                format!("a\t{at} s3\t{t}"),
                format!("b\t{} default\t{later}", clock::local_hm(later)),
                format!("e\t{at}\t{t}"),
                format!("f\t{at} p34\t{t}"),
            ]
        );
        assert!(eta_cells("", &today).is_empty());
        // where jq stopped, the lines stop: a basis that is not a string, text that is not JSON
        let bad = format!("{{\"session_id\":\"a\",\"eta_epoch\":{t}}}\n{{\"session_id\":\"b\",\"eta_epoch\":{t},\"basis\":3}}\n{{\"session_id\":\"c\",\"eta_epoch\":{t}}}\n");
        assert_eq!(eta_cells(&bad, &today), [format!("a\t{at}\t{t}")]);
        assert_eq!(
            eta_cells(
                &format!("{{\"session_id\":\"a\",\"eta_epoch\":{t}}} nope"),
                &today
            )
            .len(),
            1
        );
    }

    #[test]
    fn short_basis_keeps_anything_not_a_word_median() {
        assert_eq!(short_basis("session-median(3)"), "s3");
        assert_eq!(short_basis("project-median(34) x1.15 (n=70)"), "p34");
        for b in [
            "default",
            "Session-median(3)",
            "session-median()",
            "session-median(3)x",
            "-median(3)",
            "session-median(3a)",
        ] {
            assert_eq!(short_basis(b), b);
        }
    }

    const ROWS: &str = r#"{"session_id":"a","target":"lab/a:1","next_phase":"P2 build","active_min":131}
{"session_id":"young","target":"lab/young:1","next_phase":"P2","active_min":500}
{"session_id":"floor","target":"lab/floor:1","next_phase":"P2","active_min":500}
{"session_id":"done","target":"lab/done:1","next_phase":null,"active_min":500}
{"session_id":"q","target":"lab/q:1","next_phase":"P2","phase_queued":true,"active_min":500}
{"session_id":"w","target":"lab/w:1","next_phase":"P2","wait_min":12,"active_min":500}
{"session_id":"lq","target":"lab/lq:1","next_phase":"P2","landing_queue":2,"active_min":500}
{"session_id":"lq0","target":"lab/lq0:1","next_phase":"P2","landing_queue":0,"active_min":500}
{"session_id":"lqp","target":"lab/lqp:1","next_phase":"P2","phase_runner":"lab/lqrun","active_min":0,"phases":[{"state":"done","name":"P1"},{"state":"open","name":"P2 held item"}]}
{"session_id":"lqrun","target":"lab/lqrun:1","landing_queue":3,"active_min":95}
{"session_id":"night","target":"lab/night:1","next_phase":"P2","active_min":79}
{"session_id":"nobase","target":"lab/nobase:1","next_phase":"P2","active_min":500}
{"session_id":"plan","target":"lab/plan:1","next_phase":"P2","phase_runner":"lab/run","active_min":0,"phases":[{"state":"done","name":"P1"},{"state":"open","name":"P2 held item"}]}
{"session_id":"run","target":"lab/run:1","active_min":95}
"#;

    fn eta_line(
        sid: &str,
        done: u32,
        finished: bool,
        min: u32,
        ago_min: i64,
        base: &str,
    ) -> String {
        let since = 1_800_000_000 - ago_min * 60;
        format!("{{\"session_id\":\"{sid}\",\"phases_done\":{done},\"phases_total\":4,\"finished\":{finished},\"phase_min\":{min},\"phase_since_epoch\":{since},\"phase_active_base\":{base},\"basis\":\"b\"}}\n")
    }

    #[test]
    fn overdue_is_twice_the_estimate_and_the_floor_on_the_session_running_it() {
        let eta = [
            eta_line("a", 1, false, 40, 200, "50"),
            eta_line("young", 1, false, 40, 79, "0"),
            eta_line("floor", 1, false, 20, 59, "0"),
            eta_line("done", 4, true, 40, 500, "0"),
            eta_line("q", 1, false, 40, 500, "0"),
            eta_line("w", 1, false, 40, 500, "0"),
            eta_line("lq", 1, false, 40, 500, "0"),
            eta_line("lq0", 1, false, 40, 500, "0"),
            eta_line("lqp", 1, false, 40, 90, "0"),
            eta_line("night", 1, false, 40, 600, "0"),
            eta_line("nobase", 1, false, 40, 500, "null"),
            eta_line("plan", 1, false, 40, 90, "0"),
        ]
        .concat();
        let floor = Value::Num(60.0);
        let v = overdue(1_800_000_000.0, &floor, ROWS, &eta).unwrap();
        let keys: Vec<&str> = match &v {
            Value::Obj(kv) => kv.iter().map(|(k, _)| k.as_str()).collect(),
            _ => panic!("not an object"),
        };
        assert_eq!(keys, ["a", "run"]);
        assert_eq!(
            v.at("a").to_json(),
            r#"{"phase":"phase 2/4","name":"P2 build","age_min":81,"expected_min":40,"limit_min":80,"escalate_min":60,"basis":"b","plan_target":"lab/a:1"}"#
        );
        let run = v.at("run");
        assert_eq!(
            [
                run.at("name").text(),
                run.at("plan_target").text(),
                run.at("age_min").text()
            ],
            ["P2 held item", "lab/plan:1", "90"]
        );
        assert_eq!(
            overdue(1_800_000_000.0, &floor, ROWS, "")
                .unwrap()
                .to_json(),
            "{}"
        );
        assert!(overdue(1_800_000_000.0, &floor, ROWS, "{nope").is_err());
    }

    #[test]
    fn overdue_keeps_the_longest_open_phase_of_a_session() {
        let rows = r#"{"session_id":"plan","target":"lab/plan:1","phase_runner":"lab/run","active_min":0,"phases":[]}
{"session_id":"plan2","target":"lab/plan2:1","phase_runner":"lab/run","active_min":0}
{"session_id":"run","target":"lab/run:1","active_min":300}
"#;
        let eta = [
            eta_line("plan", 1, false, 40, 100, "0"),
            eta_line("plan2", 1, false, 40, 200, "0"),
        ]
        .concat();
        let v = overdue(1_800_000_000.0, &Value::Num(60.0), rows, &eta).unwrap();
        assert_eq!(v.at("run").at("plan_target").text(), "lab/plan2:1");
        assert_eq!(v.at("run").at("name").text(), "-");
    }

    fn doc<'a>(rows: &'a str, eta: &'a str, od: &'a str) -> Doc<'a> {
        Doc {
            now: 1_800_000_000,
            host: "",
            order: "WORKING DONE",
            finished: "DONE",
            progress: "WORKING",
            idle_min: "15",
            unreadable: "b\na\nb\n",
            silent: "{\"host\":\"mini\",\"why\":\"down\"}\n",
            asks:
                "k1\tlab\t-\t-\tq\tWhich one?\t-\t\t-\t-\tA\t2026-12-18\tdotfiles\t-\t-\tsid-1\t\n",
            rows,
            stopped: "not json\n{\"why\":\"held\"}\n",
            eta,
            overdue: od,
        }
    }

    fn full_doc() -> Value {
        let rows = r#"{"session_id":"s1","target":"lab/a:1","bucket":"WORKING","labels":[]}
{"session_id":"s2","target":"lab/b:1","bucket":"WORKING","labels":["shepherd"]}
{"session_id":"m1","target":"dotfiles","bucket":"NIGHTLY","reason":"red","wait_until":5}
{"session_id":"t1","target":"bats","bucket":"SHARED","owners":["x"]}
"#;
        let od = r#"{"s1":{"phase":"phase 2/4"}}"#;
        state_doc(&doc(rows, "s1\t21:30 s3\t1800003600\n", od)).unwrap()
    }

    #[test]
    fn state_doc_writes_its_keys_in_order_with_the_header_and_vocab() {
        let v = full_doc();
        let keys: Vec<&str> = match &v {
            Value::Obj(kv) => kv.iter().map(|(k, _)| k.as_str()).collect(),
            _ => panic!("not an object"),
        };
        assert_eq!(
            keys,
            [
                "schema",
                "generated_epoch",
                "generated_at",
                "host",
                "vocab",
                "unreadable",
                "silent",
                "sessions",
                "main",
                "shared",
                "asks",
                "stopped",
                "counts"
            ]
        );
        assert_eq!(v.at("generated_at").text(), "2027-01-15T08:00:00Z");
        assert_eq!(*v.at("host"), Value::Null);
        assert_eq!(
            v.at("vocab").to_json(),
            r#"{"buckets":["WORKING","DONE"],"finished":["DONE"],"in_progress":["WORKING"],"idle_min":15}"#
        );
        assert_eq!(v.at("unreadable").to_json(), r#"["a","b"]"#);
        assert_eq!(
            v.at("silent").to_json(),
            r#"[{"host":"mini","why":"down"}]"#
        );
    }

    #[test]
    fn state_doc_carries_each_session_with_its_eta_and_overdue_and_counts_every_bucket() {
        let v = full_doc();
        let s = v.at("sessions").items();
        assert_eq!(s.len(), 2);
        assert_eq!(
            s[0].to_json(),
            r#"{"session_id":"s1","target":"lab/a:1","bucket":"WORKING","labels":[],"eta":"21:30 s3","eta_epoch":1800003600,"overdue":{"phase":"phase 2/4"}}"#
        );
        assert_eq!(
            s[1].to_json(),
            r#"{"session_id":"s2","target":"lab/b:1","bucket":"WORKING","labels":["shepherd"],"overdue":null}"#
        );
        assert_eq!(
            v.at("main").to_json(),
            r#"[{"repo":"dotfiles","id":"m1","reason":"red","fact":null,"nudged":null,"escalated":null,"owners":null,"wait_until":5}]"#
        );
        assert_eq!(
            v.at("shared").to_json(),
            r#"[{"test":"bats","id":"t1","reason":null,"fact":null,"nudged":null,"escalated":null,"owners":["x"]}]"#
        );
        assert_eq!(
            v.at("asks").to_json(),
            r#"[{"id":"k1","project":"lab","kind":"q","question":"Which one?","task":null,"created":"2026-12-18","session":"dotfiles","claude_session":"sid-1","recommend":"A","judge":null}]"#
        );
        assert_eq!(v.at("stopped").to_json(), r#"[{"why":"held"}]"#);
        // the shepherd pass is listed, not counted; a bucket with no session still reads 0
        assert_eq!(v.at("counts").to_json(), r#"{"DONE":0,"WORKING":1}"#);
    }

    #[test]
    fn state_doc_fails_on_a_row_or_silent_line_that_is_not_json() {
        assert!(state_doc(&doc("{nope\n", "", "")).is_err());
        let mut d = doc("", "", "");
        d.silent = "nope\n";
        assert!(state_doc(&d).is_err());
        let d = doc("", "", "");
        let v = state_doc(&d).unwrap();
        assert_eq!(v.at("sessions").to_json(), "[]");
        assert_eq!(v.at("counts").to_json(), r#"{"DONE":0,"WORKING":0}"#);
    }

    #[test]
    fn an_ask_carries_its_rule_audit_of_and_level_only_when_set() {
        let long = "x".repeat(200);
        let mut c = vec![""; 34];
        c[0] = "k";
        c[5] = &long;
        c[21] = "takes-away";
        c[32] = "k0";
        let a = ask(&c.join("\t"));
        assert_eq!(a.at("question").text().len(), 160);
        assert_eq!(a.at("judge_rule").text(), "takes-away");
        assert_eq!(a.at("audit_of").text(), "k0");
        assert_eq!(a.get("judge_level"), None);
    }
}
