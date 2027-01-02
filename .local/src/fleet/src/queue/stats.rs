//! `agent-queue stats [--json] [--flow] [--since <day>] [--fix-since <epoch>]`, native: the queue's
//! counts over the active items and the done ones since a day (7 days back by default), read through the
//! items engine (lists::snap) as the bash cmd_stats read them, and the jq it ran, key for key.
//!
//! Wait runs from ready (items.rs), so a deliberate hold is not read as dispatch latency; an item that
//! started the minute it was added (`--running`, a plan item) is counted apart as started at once. A
//! chain handoff runs from the predecessor's finish (ready) to the start, 0 counted, over `after:` items
//! no event gates (ask, pr, nightly, rbw, hold); a restart's handoff is its first start (ar-4436).
//! The minutes a handoff spent while Claude had no room in dispatch passes (fleet-dispatch's
//! passes.jsonl: a pass held at `no account has room`, or a start it marked `paced`, one routed off
//! Claude while no account had room or past an account's pace) are the weekly pace's, a cap the human
//! keeps (plan floors-obey-load, 2026-12-08), not the chain's: they are taken out of it and counted as
//! `paced` beside it (ask Wq57O8, ar-9852). The minutes a `dispatch` or `runners` hold stood (the
//! audit log's hold.placed to hold.released, or to now while it is still held) are
//! the hold's, not the chain's: a held dispatcher starts nothing, and the hold has its own watch
//! (hold-age). They are taken out and counted as `held` (ar-11821: the human's 4.5 day pause read
//! as a 2589 min urgent handoff).
//! `--fix-since` is a Sentinel watch's fix watermark: chain.h24 counts from the later of it and 24h ago
//! (ar-9864). `--flow` adds the queue flow per local day from the chain record (flow), one `notes log
//! --steps` window a day; day-log reads it.
//!
//! A stamp jq's `fromdateiso8601` could not read fails the command, as the jq's error did; a queued item
//! with no `queued:` stamp is named (ar-1405).

use super::addops::die;
use super::lists::{self, How, Sel};
use super::reads::{print, setting};
use super::store::ACTIVE;
use crate::text::or_none;
use agent_core::{audit, priority};
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::fs;
use std::process::{Command, Stdio};

/// Whether `tag` is a gate on an event, not a predecessor (an ask, PR, nightly, ci, rbw or hold gate):
/// such an item's ready time is not its handoff. A closed item written before ar-12177 still
/// carries the retired colon spelling, so this history reader takes both.
fn event_gate(tag: &str) -> bool {
    use crate::queue::gatetag::Gate;
    matches!(
        Gate::parse(tag),
        Some(
            Gate::Ask(_)
                | Gate::Pr(_)
                | Gate::Nightly(_)
                | Gate::Ci(_)
                | Gate::Rbw(_)
                | Gate::Hold(_)
        )
    ) || ["ask:", "pr:", "nightly:", "ci:", "rbw:", "hold:"]
        .iter()
        .any(|p| tag.starts_with(p))
}

/// The passes.jsonl gate of a pass the weekly pace held: claude-acct's verdict, cut by dispatch/pass_lines.rs
/// to its first clause.
const PACE_GATE: &str = "no account has room";

/// The holds that stop every start: `runners` keeps fleet-dispatch's unit from running at all
/// (agentctl@.service ExecCondition) and `dispatch` is the dispatch stage's own (dispatch/jobs.rs).
const STOP_HOLDS: [&str; 2] = ["dispatch", "runners"];

/// The longest a pass's record speaks for: past it no pass ran, so the gap is a quiet dispatcher's,
/// not the pace's, and stays the chain's for chain-lag to see. measured: p99 1397 s of the 3312 gaps
/// between passes in passes.jsonl, 2026-12-02 to 12-21 (p50 144 s, p90 932 s).
const PACE_SPAN_MAX_S: i64 = 1400; // limit(size): the span one pass record speaks for in a report; no work waits on it

/// The options of `agent-queue stats`: --json, --flow, the day --since names, the --fix-since epoch.
struct Opts {
    json: bool,
    flow: bool,
    since: Option<String>,
    fix: i64,
}

/// The options in `args`, else the exit code of the message that refused them.
fn opts(args: &[String]) -> Result<Opts, i32> {
    let mut o = Opts {
        json: false,
        flow: false,
        since: None,
        fix: 0,
    };
    let mut i = 0;
    while i < args.len() {
        let next = args.get(i + 1).map(String::as_str);
        match args[i].as_str() {
            "--json" => o.json = true,
            "--flow" => o.flow = true,
            "--since" => {
                let v = next.ok_or_else(|| die("--since: parameter null or not set"))?;
                o.since = Some(lists::since_day(v)?);
                i += 1;
            }
            "--fix-since" => {
                match next.filter(|v| fleet_base::ere::digits(v)).map(str::parse) {
                    Some(Ok(n)) => o.fix = n,
                    _ => return Err(die("--fix-since takes an epoch")),
                }
                i += 1;
            }
            a => return Err(die(format!("unknown option: {a}"))),
        }
        i += 1;
    }
    Ok(o)
}

/// `agent-queue stats`.
pub fn stats(args: &[String]) -> i32 {
    let Opts {
        json: json_out,
        flow,
        since,
        fix,
    } = match opts(args) {
        Ok(o) => o,
        Err(rc) => return rc,
    };
    let since = match since.map_or_else(|| lists::since_day("7"), Ok) {
        Ok(d) => d,
        Err(rc) => return rc,
    };
    let flows = if flow {
        match flow_days(&since) {
            Ok(v) => v,
            Err(day) => {
                super::addops::note(format!(
                    "notes log --steps could not be read for {day}, so stats --flow has no figures"
                ));
                return 1;
            }
        }
    } else {
        Value::Null
    };
    let (env, s) = match (lists::env(), setting()) {
        (Ok(e), Ok(s)) => (e, s),
        (Err(rc), _) | (_, Err(rc)) => return rc,
    };
    let sel = Sel {
        states: ACTIVE
            .iter()
            .chain(&["done"])
            .map(|s| s.to_string())
            .collect(),
        date: None,
        since: Some(since.clone()),
    };
    let items = match lists::snap(&s, &env, &sel, &How::Plain) {
        Ok(v) => v,
        Err(rc) => return rc,
    };
    let v = match tally(&items, &since, fix, flows, clock::now_f64(), &off_record()) {
        Ok(v) => v,
        Err(e) => return die(e),
    };
    if json_out {
        print(&[v.to_json()]);
        return 0;
    }
    match lines(&v) {
        Ok(l) => {
            print(&l);
            0
        }
        Err(e) => die(e),
    }
}

/// jq's `fromdateiso8601` on a value: a string's UTC seconds, an error for anything else.
fn ep(v: &Value) -> Result<i64, String> {
    match v {
        Value::Str(s) => clock::from_utc_iso(s),
        v => Err(format!(
            "strptime/1 requires string inputs and arguments, not {}",
            v.to_json()
        )),
    }
}

/// jq's `mins($a; $b)`: whole minutes from a to b, none when either is null or false.
fn minutes_between(a: &Value, b: &Value) -> Result<Option<i64>, String> {
    if !a.truthy() || !b.truthy() {
        return Ok(None);
    }
    Ok(Some((ep(b)? - ep(a)?).div_euclid(60)))
}

/// `agent_core::median` rounded to a whole minute, which the hub reads (`QueueStats`), null for none.
fn median(m: &[i64]) -> Value {
    let m: Vec<f64> = m.iter().map(|m| *m as f64).collect();
    agent_core::median(&m).map_or(Value::Null, |x| Value::Num(x.round()))
}

fn p90(m: Vec<i64>) -> Value {
    json::pct_of(m.into_iter().map(|m| m as f64).collect(), 90)
}

/// `(.k // "")`: the value unless null or false, else "".
fn or_empty<'a>(it: &'a Value, k: &str) -> &'a Value {
    static EMPTY: Value = Value::Str(String::new());
    it.or(k, &EMPTY)
}

/// `(.k // "") != ""`.
fn set(it: &Value, k: &str) -> bool {
    !matches!(or_empty(it, k), Value::Str(s) if s.is_empty())
}

/// jq's `split(sep)[0]`: none for "" (which splits to no part), else the text before the first sep.
fn first_part(s: &str, sep: char) -> Option<&str> {
    (!s.is_empty()).then(|| s.split(sep).next().unwrap_or(""))
}

/// `.[:10]` on a string, null on null; anything else cannot be sliced.
fn day10(v: &Value) -> Result<Value, String> {
    match v {
        Value::Null => Ok(Value::Null),
        Value::Str(s) => Ok(Value::Str(json::head(s, 10).to_string())),
        v => Err(format!("Cannot index {} with object", v.kind())),
    }
}

/// `from_entries`' key: a string as it is, anything else as its JSON.
fn key_text(k: &Value) -> String {
    match k {
        Value::Str(s) => s.clone(),
        k => k.to_json(),
    }
}

/// `group_by(f) | map({key: (.[0] | f), value: g}) | from_entries`.
fn grouped<'a>(
    items: &[&'a Value],
    f: impl Fn(&Value) -> Result<Value, String>,
    g: impl Fn(&[&'a Value]) -> Result<Value, String>,
) -> Result<Value, String> {
    let keyed = items
        .iter()
        .map(|it| Ok((f(it)?, *it)))
        .collect::<Result<Vec<_>, String>>()?;
    let mut out = Value::Obj(Vec::new());
    for grp in json::group_by(keyed, |(k, _)| k.clone()) {
        let k = key_text(&grp[0].0);
        let its: Vec<&Value> = grp.into_iter().map(|(_, it)| it).collect();
        out.put(&k, g(&its)?);
    }
    Ok(out)
}

/// `count_by(f)`.
fn count_by(
    items: &[&Value],
    f: impl Fn(&Value) -> Result<Value, String>,
) -> Result<Value, String> {
    grouped(items, f, |g| Ok(json::count(g.len())))
}

/// `waits`: minutes from ready to started of each item that has both.
fn waits(items: &[&Value]) -> Result<Vec<i64>, String> {
    let mut out = Vec::new();
    for it in items {
        out.extend(minutes_between(it.at("ready"), it.at("started"))?);
    }
    Ok(out)
}

/// `waited`: the waits above 0.
fn waited(items: &[&Value]) -> Result<Vec<i64>, String> {
    Ok(waits(items)?.into_iter().filter(|m| *m > 0).collect())
}

/// `has_pr`: a pr that is set and not "".
fn has_pr(it: &Value) -> bool {
    set(it, "pr")
}

/// `to_pr`: the median minutes from queued to finished of the items with a PR.
fn to_pr(items: &[&Value]) -> Result<Value, String> {
    let mut m = Vec::new();
    for it in items.iter().filter(|it| has_pr(it)) {
        m.extend(minutes_between(it.at("queued"), it.at("finished"))?);
    }
    Ok(median(&m))
}

fn status_is(it: &Value, s: &str) -> bool {
    closed_as(it) == Some(s)
}

/// How a done item closed: its status, but `shaped` for a preparation run that handed back its rewritten row
/// (return_class: shaped), which worked and only keeps status cancelled so its row still starts (ar-12393).
fn closed_as(it: &Value) -> Option<&str> {
    let status = it.at("status").as_str()?;
    Some(match it.at("return_class").as_str() {
        Some("shaped") if status == "cancelled" => "shaped",
        _ => status,
    })
}

/// The key a done item counts under in tally's `done`: how it closed (closed_as), else its status as it is,
/// else unknown.
fn done_as(it: &Value) -> Value {
    match closed_as(it) {
        Some(s) => Value::Str(s.into()),
        None => it.or("status", &Value::Str("unknown".into())).clone(),
    }
}

/// `outcomes`: a group of done items, counted.
fn outcomes(g: &[&Value]) -> Result<Value, String> {
    let n = |s: &str| json::count(g.iter().filter(|it| status_is(it, s)).count());
    Ok(Value::obj(vec![
        ("done", json::count(g.len())),
        ("ok", n("ok")),
        ("failed", n("failed")),
        ("cancelled", n("cancelled")),
        ("shaped", n("shaped")),
        ("prs", json::count(g.iter().filter(|it| has_pr(it)).count())),
        ("wait_minutes_median", median(&waited(g)?)),
        ("to_pr_minutes_median", to_pr(g)?),
    ]))
}

/// `(.tags // "")` as text; a tags value that is no string is jq's error on test or split.
fn tags_of(it: &Value) -> Result<&str, String> {
    match or_empty(it, "tags") {
        Value::Str(s) => Ok(s),
        v => Err(format!(
            "{} cannot be matched, as it is not a string",
            v.to_json()
        )),
    }
}

/// One chain handoff: its priority, its minutes with room, the minutes the weekly pace held it,
/// the minutes a stop hold held it, and the start it ends at.
struct Handoff {
    p: Value,
    m: i64,
    paced: i64,
    held: i64,
    at: Value,
}

/// The spans `[from, to)` a handoff's minutes are not the chain's: the weekly pace's and a stop hold's.
#[derive(Default)]
struct Off {
    paced: Vec<(i64, i64)>,
    held: Vec<(i64, i64)>,
}

/// A record's text, "" when it is missing; one that cannot be read is named, so its minutes stay
/// the chain's.
fn record_text(path: &std::path::Path, text: std::io::Result<String>, what: &str) -> String {
    match text {
        Ok(text) => text,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                super::addops::note(format!(
                    "{} could not be read ({e}), so chain handoffs keep {what}'s minutes",
                    path.display()
                ));
            }
            String::new()
        }
    }
}

/// The pace spans of fleet-dispatch's passes.jsonl (pace_spans) and the stop hold spans of the audit
/// log (hold_spans). A missing record takes nothing out, so every minute counts as the chain's.
fn off_record() -> Off {
    let passes = crate::proof::Env::from_env()
        .state_dir
        .join("fleet-dispatch/passes.jsonl");
    let passes = record_text(&passes, fs::read_to_string(&passes), "the weekly pace");
    let audit = record_text(&audit::path(), audit::read(), "a dispatch hold");
    let now = clock::now_f64() as i64;
    Off {
        paced: pace_spans(&passes, now),
        held: hold_spans(&audit, &live_stop_holds(), now),
    }
}

/// The STOP_HOLDS held now: `agent-hold check <res> --no-caller` exits 1, the test agentctl@.service's
/// ExecCondition makes (an expired --until reads released). One that cannot be asked reads free, so
/// its minutes stay the chain's.
fn live_stop_holds() -> Vec<&'static str> {
    STOP_HOLDS
        .into_iter()
        .filter(|h| {
            fleet_base::status(
                Command::new("agent-hold")
                    .args(["check", h, "--no-caller"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null()),
            )
            .is_ok_and(|st| st.code() == Some(1))
        })
        .collect()
}

/// The spans a STOP_HOLDS hold stood: each from an ok hold.placed line while it was not held to the
/// next ok hold.released line. One with no release runs to `now` while the hold is in `live`; one
/// not live is a hold past its --until, whose end no line records, so it takes nothing out.
/// Overlapping spans are merged.
fn hold_spans(audit: &str, live: &[&str], now: i64) -> Vec<(i64, i64)> {
    let mut spans = Vec::new();
    for hold in STOP_HOLDS {
        let mut ev: Vec<(i64, bool)> = audit
            .lines()
            .filter_map(json::parse)
            .filter(|v| {
                v.at("target").as_str() == Some(hold) && v.at("outcome").as_str() == Some("ok")
            })
            .filter_map(|v| {
                let placed = match v.at("action").as_str()? {
                    "hold.placed" => true,
                    "hold.released" => false,
                    _ => return None,
                };
                Some((v.at("at").as_f64()? as i64, placed))
            })
            .collect();
        ev.sort_by_key(|e| e.0);
        let mut open: Option<i64> = None;
        for (t, placed) in ev {
            match (open, placed) {
                (None, true) => open = Some(t),
                (Some(f), false) => {
                    spans.push((f, t));
                    open = None;
                }
                _ => {}
            }
        }
        if let (Some(f), true) = (open, live.contains(&hold)) {
            spans.push((f, now));
        }
    }
    spans.retain(|(f, t)| t > f);
    merged(&mut spans)
}

/// The spans sorted and merged, so no second counts twice.
fn merged(spans: &mut [(i64, i64)]) -> Vec<(i64, i64)> {
    spans.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for &(f, t) in spans.iter() {
        match out.last_mut() {
            Some(last) if f <= last.1 => last.1 = last.1.max(t),
            _ => out.push((f, t)),
        }
    }
    out
}

/// The spans `[from, to)` the weekly pace held dispatch: each pass whose gate is PACE_GATE or whose
/// start is marked `paced` (dispatch/pass_lines.rs), to the next pass (any outcome) or `now`, at most
/// PACE_SPAN_MAX_S. A line with no readable `ts` is skipped.
fn pace_spans(passes: &str, now: i64) -> Vec<(i64, i64)> {
    let mut at: Vec<(i64, bool)> = passes
        .lines()
        .filter_map(json::parse)
        .filter_map(|v| {
            let t = clock::epoch(v.at("ts").as_str()?)?;
            let held =
                v.at("gate").as_str() == Some(PACE_GATE) || v.at("paced") == &Value::Bool(true);
            Some((t, held))
        })
        .collect();
    at.sort_by_key(|x| x.0);
    let mut out = Vec::new();
    for (i, (t, held)) in at.iter().enumerate() {
        if *held {
            let next = at.get(i + 1).map_or(now, |n| n.0);
            out.push((*t, next.min(t + PACE_SPAN_MAX_S)));
        }
    }
    out
}

/// The seconds of `[a, b)` inside the spans.
fn overlap(spans: &[(i64, i64)], a: i64, b: i64) -> i64 {
    spans
        .iter()
        .map(|&(f, t)| (t.min(b) - f.max(a)).max(0))
        .sum()
}

/// `handoffs`: the after: items no event gates, each from its ready to its start, or a restart's first
/// ready to its first start, less the time inside `off` (a second both a pace and a hold span cover
/// is the hold's); one requeued before first_started was kept is left out.
fn handoffs(items: &[&Value], off: &Off) -> Result<Vec<Handoff>, String> {
    let both = merged(&mut [off.paced.as_slice(), off.held.as_slice()].concat());
    let high = Value::Str("high".into());
    let mut out = Vec::new();
    for it in items {
        if !set(it, "after") {
            continue;
        }
        let tags = tags_of(it)?;
        if tags.split_whitespace().any(event_gate) {
            continue;
        }
        let (ready, start) = if !set(it, "requeued") {
            ("ready", "started")
        } else if set(it, "first_started") {
            ("first_ready", "first_started")
        } else {
            continue;
        };
        if let Some(whole) = minutes_between(it.at(ready), it.at(start))? {
            let (r, s) = (ep(it.at(ready))?, ep(it.at(start))?);
            let m = (s - r - overlap(&both, r, s)).div_euclid(60);
            let held = overlap(&off.held, r, s) / 60;
            out.push(Handoff {
                p: it.or("priority", &high).clone(),
                m,
                paced: (whole - m - held).max(0),
                held,
                at: it.at(start).clone(),
            });
        }
    }
    Ok(out)
}

/// `by_priority`: each priority's handoffs as {n, p50, p90}, plus `paced` and `held`, the minutes
/// the weekly pace and a stop hold held them in all, each when there are any.
fn by_priority(h: &[&Handoff]) -> Value {
    let mut out = Value::Obj(Vec::new());
    for grp in json::group_by(h.to_vec(), |x| x.p.clone()) {
        let m: Vec<i64> = grp.iter().map(|x| x.m).collect();
        let paced: i64 = grp.iter().map(|x| x.paced).sum();
        let held: i64 = grp.iter().map(|x| x.held).sum();
        let mut kv = vec![
            ("n", json::count(m.len())),
            ("p50", median(&m)),
            ("p90", p90(m)),
        ];
        if paced > 0 {
            kv.push(("paced", Value::Num(paced as f64)));
        }
        if held > 0 {
            kv.push(("held", Value::Num(held as f64)));
        }
        out.put(&key_text(&grp[0].p), Value::obj(kv));
    }
    out
}

/// `hold_kind` of a hold line: its first word before any `:` or `/` (a gate quoted in either spelling).
fn hold_kind(v: &Value) -> Result<Value, String> {
    let s = match v {
        Value::Str(s) => s,
        v => return Err(format!("{} cannot be split", v.to_json())),
    };
    let w = first_part(s, ' ').ok_or("null (null) cannot be split")?;
    let kind = first_part(w, ':').map(|k| k.split('/').next().unwrap_or(k));
    Ok(kind.map_or(Value::Null, |k| Value::Str(k.to_string())))
}

/// `source`: the first part of from (human when unset).
fn source(it: &Value) -> Result<Value, String> {
    let human = Value::Str("human".into());
    match it.or("from", &human) {
        Value::Str(s) => Ok(first_part(s, ':').map_or(Value::Null, |k| Value::Str(k.into()))),
        v => Err(format!("{} cannot be split", v.to_json())),
    }
}

/// The items whose stamp `k` is set and at or after `t`.
fn since_t<'a>(items: &[&'a Value], k: &str, t: f64) -> Result<Vec<&'a Value>, String> {
    let mut out = Vec::new();
    for it in items {
        if set(it, k) && ep(it.at(k))? as f64 >= t {
            out.push(*it);
        }
    }
    Ok(out)
}

/// `recent`: added, started, done and failed in the last 1, 6 and 24 hours, then shipped_today and
/// checks_today: the slugs finished ok since local midnight, once each, shipped when its outcome
/// landed (hub-core's queue::done_today is the same rule for the cards).
fn recent(all: &[&Value], done: &[&Value], now: f64) -> Result<Value, String> {
    let mut out = Value::Obj(Vec::new());
    for h in [1, 6, 24] {
        let t = now - f64::from(h) * 3600.0;
        let fin = since_t(done, "finished", t)?;
        out.put(&format!("done_{h}h"), json::count(fin.len()));
        let failed = fin.iter().filter(|it| status_is(it, "failed")).count();
        out.put(&format!("failed_{h}h"), json::count(failed));
        out.put(
            &format!("started_{h}h"),
            json::count(since_t(all, "started", t)?.len()),
        );
        out.put(
            &format!("added_{h}h"),
            json::count(since_t(all, "queued", t)?.len()),
        );
    }
    let today = clock::local_day(now.floor() as i64);
    let mut ok = Vec::new();
    for it in done {
        if status_is(it, "ok")
            && set(it, "finished")
            && clock::local_day(ep(it.at("finished"))?) == today
        {
            ok.push(*it);
        }
    }
    let shipped: Vec<&Value> = ok
        .iter()
        .filter(|it| it.at("outcome").as_str() == Some("landed"))
        .map(|it| it.at("slug"))
        .collect();
    let checks: Vec<&Value> = ok
        .iter()
        .map(|it| it.at("slug"))
        .filter(|s| !shipped.contains(s))
        .collect();
    out.put("shipped_today", json::count(json::distinct(shipped)));
    out.put("checks_today", json::count(json::distinct(checks)));
    Ok(out)
}

/// Whether a queued item can start as soon as there is room: nothing of its own or of another item's holds
/// it. The one rule `list --state queued` and the stats' runnable count both read.
pub(super) fn starts(it: &Value) -> bool {
    matches!(it.at("hold"), Value::Null) && !set(it, "outside_hold")
}

/// One runnable queued item: its slug, project and minutes since queued.
fn runnable(queued: &[&Value], now: f64) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for it in queued {
        if !starts(it) {
            continue;
        }
        let minutes = match it.at("queued") {
            Value::Str(_) => ((now - ep(it.at("queued"))? as f64) / 60.0).floor(),
            _ => {
                let name = match it.at("slug") {
                    Value::Null | Value::Bool(false) => it.at("file"),
                    v => v,
                };
                return Err(format!("queued item {} has no queued: stamp", name.text()));
            }
        };
        out.push(Value::obj(vec![
            ("slug", it.at("slug").clone()),
            ("project", it.at("project").clone()),
            ("minutes", Value::Num(minutes)),
        ]));
    }
    Ok(json::sort_by(out, |r| Value::Num(-r.at("minutes").f())))
}

/// stats' JSON over the listing (`items`) at `now`: see the module doc.
/// `chain`: the handoffs by priority over the window, and over the last 24h or since epoch `fix`,
/// whichever is later (`h24`).
fn chain(all: &[&Value], fix: i64, now: f64, off: &Off) -> Result<Value, String> {
    let h = handoffs(all, off)?;
    let from = (now - 86400.0).max(fix as f64);
    let mut h24 = Vec::new();
    for x in &h {
        if ep(&x.at)? as f64 >= from {
            h24.push(x);
        }
    }
    Ok(Value::obj(vec![
        ("by_priority", by_priority(&h.iter().collect::<Vec<_>>())),
        ("h24", by_priority(&h24)),
    ]))
}

/// `sitting`: the queued items, those that can start now (`run`, oldest first) and the held ones by kind.
fn sitting(queued: &[&Value], run: &[Value]) -> Result<Value, String> {
    let held: Vec<&Value> = queued
        .iter()
        .copied()
        .filter(|it| it.at("hold").truthy() || set(it, "outside_hold"))
        .collect();
    let kind = |it: &Value| {
        hold_kind(if it.at("hold").truthy() {
            it.at("hold")
        } else {
            it.at("outside_hold")
        })
    };
    Ok(Value::obj(vec![
        ("queued", json::count(queued.len())),
        ("runnable", json::count(run.len())),
        ("held", json::count(held.len())),
        ("held_by", count_by(&held, kind)?),
        (
            "runnable_age_minutes_median",
            median(
                &run.iter()
                    .map(|r| r.at("minutes").f() as i64)
                    .collect::<Vec<_>>(),
            ),
        ),
        (
            "oldest_runnable",
            Value::Arr(run.iter().take(3).cloned().collect()),
        ),
    ]))
}

/// `done_by_tag`: the done items counted by each tag they carry.
fn done_by_tag(done: &[&Value]) -> Result<Value, String> {
    let mut tags = Vec::new();
    for it in done {
        tags.extend(
            tags_of(it)?
                .split(' ')
                .filter(|t| !t.is_empty())
                .map(|t| Value::Str(t.into())),
        );
    }
    count_by(&tags.iter().collect::<Vec<_>>(), |t| Ok(t.clone()))
}

/// `added_per_day`: the items queued on or after `since`, by the day they were queued.
fn added_per_day(all: &[&Value], since: &str) -> Result<Value, String> {
    let mut added = Vec::new();
    for it in all {
        if let Value::Str(d) = day10(or_empty(it, "queued"))? {
            if d.as_str() >= since {
                added.push(*it);
            }
        }
    }
    count_by(&added, |it| day10(it.at("queued")))
}

/// `run_minutes_median`: started to finished over the done items.
fn run_minutes(done: &[&Value]) -> Result<Value, String> {
    let mut run_m = Vec::new();
    for it in done {
        run_m.extend(minutes_between(it.at("started"), it.at("finished"))?);
    }
    Ok(median(&run_m))
}

/// `by_end`: the done items with an end reason, counted by it.
fn by_end(done: &[&Value]) -> Result<Value, String> {
    let ended: Vec<&Value> = done
        .iter()
        .copied()
        .filter(|it| set(it, "end_reason"))
        .collect();
    count_by(&ended, |it| Ok(it.at("end_reason").clone()))
}

fn tally(
    items: &[Value],
    since: &str,
    fix: i64,
    flow: Value,
    now: f64,
    off: &Off,
) -> Result<Value, String> {
    let all: Vec<&Value> = items.iter().collect();
    let state = |s: &str| -> Vec<&Value> {
        all.iter()
            .copied()
            .filter(|it| it.at("state").as_str() == Some(s))
            .collect()
    };
    let (done, queued) = (state("done"), state("queued"));
    let run = runnable(&queued, now)?;
    let active: Vec<&Value> = all
        .iter()
        .copied()
        .filter(|it| it.at("state").as_str() != Some("done"))
        .collect();
    let w = waits(&all)?;
    Ok(Value::obj(vec![
        ("since", Value::Str(since.into())),
        (
            "active",
            count_by(&active, |it| Ok(it.at("state").clone()))?,
        ),
        ("done", count_by(&done, |it| Ok(done_as(it)))?),
        ("wait_minutes_median", median(&waited(&all)?)),
        ("wait_minutes_p90", p90(waited(&all)?)),
        (
            "started_at_once",
            json::count(w.iter().filter(|m| **m == 0).count()),
        ),
        ("chain", chain(&all, fix, now, off)?),
        ("sitting", sitting(&queued, &run)?),
        ("added_per_day", added_per_day(&all, since)?),
        ("recent", recent(&all, &done, now)?),
        ("run_minutes_median", run_minutes(&done)?),
        ("to_pr_minutes_median", to_pr(&done)?),
        (
            "per_day",
            count_by(&done, |it| day10(or_empty(it, "finished")))?,
        ),
        ("flow", flow),
        (
            "by_project",
            grouped(&done, |it| Ok(it.at("project").clone()), outcomes)?,
        ),
        ("by_source", grouped(&done, source, outcomes)?),
        ("by_end", by_end(&done)?),
        ("done_by_tag", done_by_tag(&done)?),
    ]))
}

/// An age in minutes as `agent_core::fmt::age` writes it, `-` for none.
fn age_cell(v: &Value) -> String {
    v.as_f64()
        .map_or_else(|| "-".into(), |m| agent_core::fmt::age((m * 60.0) as i64))
}

/// `pairs`: `key value, ...`.
fn pairs(v: &Value) -> String {
    match v {
        Value::Obj(kv) => kv
            .iter()
            .map(|(k, v)| format!("{k} {}", v.text()))
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    }
}

/// `chain_line`: each priority's p50/p90 (n), in priority rank order, or none.
fn chain_line(v: &Value) -> String {
    let Value::Obj(kv) = v else {
        return "none".into();
    };
    if kv.is_empty() {
        return "none".into();
    }
    let n = priority::words().len();
    let mut e: Vec<&(String, Value)> = kv.iter().collect();
    e.sort_by_key(|(k, _)| priority::rank(k).unwrap_or(n));
    e.iter()
        .map(|(k, v)| {
            let paced = match v.at("paced") {
                Value::Null => String::new(),
                p => format!(", {}m on the weekly pace", p.text()),
            };
            let held = match v.at("held") {
                Value::Null => String::new(),
                h => format!(", {}m under a dispatch hold", h.text()),
            };
            format!(
                "{k} {}/{} ({}{paced}{held})",
                v.at("p50").text(),
                v.at("p90").text(),
                v.at("n").text()
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// `<key> <done> (<prs> PR), ...` of a group.
fn groups(v: &Value) -> String {
    match v {
        Value::Obj(kv) => kv
            .iter()
            .map(|(k, g)| format!("{k} {} ({} PR)", g.at("done").text(), g.at("prs").text()))
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    }
}

/// stats' text lines over its JSON.
fn lines(v: &Value) -> Result<Vec<String>, String> {
    let s = v.at("sitting");
    let runnable = s.at("runnable").f();
    let held = s.at("held").f();
    let oldest = s
        .at("oldest_runnable")
        .items()
        .first()
        .cloned()
        .unwrap_or(Value::Null);
    let mut sit = format!(
        "sitting: {} can start, oldest {}",
        s.at("runnable").text(),
        age_cell(oldest.at("minutes"))
    );
    if runnable > 0.0 {
        sit += &format!(
            " ({}), median {}",
            oldest.at("slug").text(),
            age_cell(s.at("runnable_age_minutes_median"))
        );
    }
    sit += &format!("; {} held", s.at("held").text());
    if held > 0.0 {
        sit += &format!(" ({})", pairs(s.at("held_by")));
    }
    let mut out = vec![
        format!("since {}", v.at("since").text()),
        format!("active:  {}", or_none(&pairs(v.at("active")))),
        format!("done:    {}", or_none(&pairs(v.at("done")))),
        format!(
            "wait:    median {} min, p90 {} min from ready to started, {} started at once and not counted",
            json::or_dash(v.at("wait_minutes_median")),
            json::or_dash(v.at("wait_minutes_p90")),
            v.at("started_at_once").text()
        ),
        format!(
            "chain:   handoff p50/p90 min from the predecessor's finish to the start (n): {}; last 24h: {}",
            chain_line(v.at("chain").at("by_priority")),
            chain_line(v.at("chain").at("h24"))
        ),
        sit,
        format!("added:   {}", pairs(v.at("added_per_day"))),
        format!("run:     median {} min from started to finished", json::or_dash(v.at("run_minutes_median"))),
        format!(
            "to PR:   median {} min from queued to finished with a PR",
            json::or_dash(v.at("to_pr_minutes_median"))
        ),
        format!("per day: {}", pairs(v.at("per_day"))),
        format!("project: {}", groups(v.at("by_project"))),
        format!("source:  {}", groups(v.at("by_source"))),
    ];
    if !pairs(v.at("by_end")).is_empty() {
        out.push(format!("ends:    {}", pairs(v.at("by_end"))));
    }
    Ok(out)
}

/// The local days from `since` to today, each with the next day after it.
fn days_to_today(since: &str) -> Vec<(String, String)> {
    let day = |n: i64| clock::utc_z(n * 86400)[..10].to_string();
    let (Some(mut d), Some(today)) = (
        clock::day_num(since),
        clock::day_num(&clock::local_day(clock::now())),
    ) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    while d <= today {
        out.push((day(d), day(d + 1)));
        d += 1;
    }
    out
}

/// The flow per local day from `since` to today (the bash flow_steps): one `notes log --steps` window a
/// day, midnight to midnight (23 or 25 hours when the clocks move), its arrivals per step and done's ok,
/// failed and cancelled split; queued and started count arrivals, so a requeue or restart counts again;
/// wait and run are the dwell of what left queued and running, lead runs from the add. A day that ended
/// before the record saw its first queue item is left out, since the record cannot count it. `Err` names
/// the day notes could not read.
fn flow_days(since: &str) -> Result<Value, String> {
    let mut out = Value::Obj(Vec::new());
    for (d, next) in days_to_today(since) {
        let text = fleet_base::output(
            Command::new("notes")
                .args(["log", "--steps", "--from", &d, "--to", &next, "--json"])
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        )
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
        let end = clock::local_epoch(&format!("{next} 00:00"));
        let day = text
            .as_deref()
            .and_then(json::parse)
            .zip(end)
            .and_then(|(v, end)| flow_day(&v, end));
        match day {
            Some(Some(f)) => out.put(&d, f),
            Some(None) => {}
            None => return Err(d),
        }
    }
    Ok(out)
}

/// One day's flow from its `notes log --steps` answer: none when the day ended (`end`) before the record's
/// first item; `None` (the outer) for an answer jq's mapping would have failed on.
fn flow_day(v: &Value, end: i64) -> Option<Option<Value>> {
    let Value::Arr(steps) = v.at("steps") else {
        return None;
    };
    match v.at("items_since") {
        Value::Null => return Some(None),
        since => {
            if ep(since).ok()? >= end {
                return Some(None);
            }
        }
    }
    let step = |name: &str| -> &Value {
        steps
            .iter()
            .rev()
            .find(|s| s.at("step").text() == name)
            .unwrap_or(&Value::Null)
    };
    let spread = |r: &Value, p: &str| {
        Value::obj(vec![
            ("n", r.at(&format!("{p}_n")).clone()),
            ("p50", r.at(&format!("{p}_p50_min")).clone()),
            ("p90", r.at(&format!("{p}_p90_min")).clone()),
        ])
    };
    let (q, r, rv, dn) = (
        step("queued"),
        step("running"),
        step("review"),
        step("done"),
    );
    Some(Some(Value::obj(vec![
        ("queued", q.at("in_24h").clone()),
        ("started", r.at("in_24h").clone()),
        ("review", rv.at("in_24h").clone()),
        ("done", dn.at("in_24h").clone()),
        ("ok", dn.at("done_ok").clone()),
        ("failed", dn.at("done_failed").clone()),
        ("cancelled", dn.at("done_cancelled").clone()),
        ("lead_minutes", spread(dn, "lead")),
        ("wait_minutes", spread(q, "dwell")),
        ("run_minutes", spread(r, "dwell")),
    ])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shaped_return_counts_as_shaped_not_cancelled() {
        let v = json::parse(
            r#"[{"status":"cancelled","return_class":"shaped"},{"status":"cancelled","return_class":"wait"},{"status":"ok","return_class":"shaped"},{}]"#,
        )
        .unwrap();
        let said: Vec<Option<&str>> = v.items().iter().map(closed_as).collect();
        assert_eq!(said, [Some("shaped"), Some("cancelled"), Some("ok"), None]);
    }

    fn items(text: &str) -> Vec<Value> {
        json::parse(text).unwrap().items().to_vec()
    }

    const NOW: f64 = 1_793_000_000.0; // 2026-10-26T07:33:20Z

    #[test]
    fn an_event_gate_reads_in_either_spelling_and_a_time_is_none() {
        let sha = "0123456789abcdef";
        for t in [
            "ask/A1/go",
            "pr/o/r/7",
            "nightly/game",
            &format!("ci/o/r/tests.yml/{sha}"),
            "rbw/infra/k",
            "hold/gpu",
            "ask:A1=go",
            "pr:o/r#7",
            "nightly:game",
            &format!("ci:o/r/tests.yml/{sha}"),
            "rbw:infra/k",
            "hold:gpu",
        ] {
            assert!(event_gate(t), "{t}");
        }
        for t in ["at/0930", "at:09:30", "cleanup", "askew"] {
            assert!(!event_gate(t), "{t}");
        }
    }

    #[test]
    fn a_hold_kind_is_the_gate_kind_in_either_spelling() {
        let kind = |s: &str| hold_kind(&Value::Str(s.into())).unwrap();
        for (line, k) in [
            ("ask:A1=go (pending)", "ask"),
            ("ask/A1/go (pending)", "ask"),
            ("nightly/game (night set running)", "nightly"),
            ("at/0930", "at"),
            ("after ar-1 (open)", "after"),
        ] {
            assert_eq!(kind(line).as_str(), Some(k), "{line}");
        }
    }

    fn at(mins_ago: i64) -> String {
        clock::utc_z(NOW as i64 - mins_ago * 60)
    }

    #[test]
    fn a_median_is_whole_minutes_for_the_hub() {
        assert_eq!(median(&[]), Value::Null);
        assert_eq!(median(&[3, 1, 2]).to_json(), "2");
        assert_eq!(median(&[10, 20]).to_json(), "15");
        assert_eq!(median(&[10, 15]).to_json(), "13");
    }

    #[test]
    fn counts_waits_holds_and_runnable_as_the_jq_did() {
        let it = items(&format!(
            r#"[
            {{"slug":"a","state":"done","status":"ok","project":"game","from":"board:game:x","ready":"{r}","started":"{s}","finished":"{f}","queued":"{r}","pr":812,"tags":"ui ui2"}},
            {{"slug":"b","state":"done","status":"cancelled","project":"app","from":"shepherd","finished":"{f}","queued":"{r}"}},
            {{"slug":"c","state":"queued","project":"game","queued":"{c}","hold":null}},
            {{"slug":"e","state":"queued","project":"game","queued":"{c}","hold":"after c"}},
            {{"slug":"d","state":"running","project":"game","ready":"{s}","started":"{s}","queued":"{s}"}}
            ]"#,
            r = at(120),
            s = at(90),
            f = at(30),
            c = at(125)
        ));
        let v = tally(&it, "2000-01-01", 0, Value::Null, NOW, &Off::default()).unwrap();
        assert_eq!(v.at("active").to_json(), r#"{"queued":2,"running":1}"#);
        assert_eq!(v.at("done").to_json(), r#"{"cancelled":1,"ok":1}"#);
        assert_eq!(v.at("wait_minutes_median"), &Value::Num(30.0));
        assert_eq!(v.at("started_at_once"), &Value::Num(1.0));
        assert_eq!(
            v.at("sitting").to_json(),
            r#"{"queued":2,"runnable":1,"held":1,"held_by":{"after":1},"runnable_age_minutes_median":125,"oldest_runnable":[{"slug":"c","project":"game","minutes":125}]}"#
        );
        assert_eq!(v.at("run_minutes_median"), &Value::Num(60.0));
        assert_eq!(v.at("to_pr_minutes_median"), &Value::Num(90.0));
        assert_eq!(v.at("by_source").at("board").at("prs"), &Value::Num(1.0));
        assert_eq!(v.at("done_by_tag").to_json(), r#"{"ui":1,"ui2":1}"#);
        assert_eq!(v.at("recent").at("done_1h"), &Value::Num(2.0));
        assert_eq!(v.at("recent").at("added_1h"), &Value::Num(0.0));
        assert_eq!(v.at("recent").at("started_6h"), &Value::Num(2.0));
        let l = lines(&v).unwrap();
        assert!(
            l.contains(
                &"sitting: 1 can start, oldest 2h (c), median 2h; 1 held (after 1)".to_string()
            ),
            "{l:?}"
        );
        assert!(l.contains(&"project: app 1 (0 PR), game 1 (1 PR)".to_string()));
        assert!(!l.iter().any(|x| x.starts_with("ends:")));
    }

    #[test]
    fn done_items_are_counted_by_end_reason_and_those_naming_none_are_left_out() {
        let it = items(&format!(
            r#"[
            {{"slug":"a","state":"done","status":"failed","end_reason":"limit","finished":"{f}","queued":"{q}"}},
            {{"slug":"b","state":"done","status":"failed","end_reason":"limit","finished":"{f}","queued":"{q}"}},
            {{"slug":"c","state":"done","status":"cancelled","finished":"{f}","queued":"{q}"}}
            ]"#,
            f = at(30),
            q = at(120)
        ));
        let v = tally(&it, "2000-01-01", 0, Value::Null, NOW, &Off::default()).unwrap();
        assert_eq!(v.at("by_end").to_json(), r#"{"limit":2}"#);
        assert!(lines(&v).unwrap().contains(&"ends:    limit 2".to_string()));
    }

    #[test]
    fn a_queued_item_with_no_stamp_is_named() {
        let it = items(r#"[{"slug":"a","state":"queued","hold":null}]"#);
        assert_eq!(
            tally(&it, "2000-01-01", 0, Value::Null, NOW, &Off::default()).unwrap_err(),
            "queued item a has no queued: stamp"
        );
    }

    #[test]
    fn chain_handoffs_skip_event_gates_and_take_a_restarts_first_start() {
        let it = items(&format!(
            r#"[
            {{"slug":"a","state":"running","after":"x","ready":"{r}","started":"{s}","priority":"low"}},
            {{"slug":"b","state":"running","after":"x","tags":"pr:o/r#1","ready":"{r}","started":"{s}"}},
            {{"slug":"c","state":"running","after":"x","requeued":"{s}","first_ready":"{r}","first_started":"{r}"}},
            {{"slug":"d","state":"running","after":"x","requeued":"{s}","ready":"{r}","started":"{s}"}},
            {{"slug":"e","state":"running","after":"x","tags":"xpr:1","ready":"{old}","started":"{old}"}},
            {{"slug":"f","state":"running","ready":"{r}","started":"{s}"}}
            ]"#,
            r = at(40),
            s = at(30),
            old = at(3000)
        ));
        let v = tally(&it, "2000-01-01", 0, Value::Null, NOW, &Off::default()).unwrap();
        assert_eq!(
            v.at("chain").at("by_priority").to_json(),
            r#"{"high":{"n":2,"p50":0,"p90":0},"low":{"n":1,"p50":10,"p90":10}}"#
        );
        assert_eq!(v.at("chain").at("h24").at("high").at("n"), &Value::Num(1.0));
        let l = chain_line(v.at("chain").at("by_priority"));
        assert_eq!(l, "high 0/0 (2), low 10/10 (1)");
        let fixed = tally(
            &it,
            "2000-01-01",
            NOW as i64,
            Value::Null,
            NOW,
            &Off::default(),
        )
        .unwrap();
        assert_eq!(fixed.at("chain").at("h24").to_json(), "{}");
        // ar-3263: f has no after:, so it is no handoff above
        assert!(lines(&fixed).unwrap().contains(
            &"chain:   handoff p50/p90 min from the predecessor's finish to the start (n): high 0/0 (2), low 10/10 (1); last 24h: none"
                .to_string()
        ));
    }

    #[test]
    fn a_wait_runs_from_ready_not_from_queued() {
        let it = items(&format!(
            r#"[{{"slug":"f","state":"done","status":"ok","after":"p","queued":"{q}","ready":"{r}","started":"{s}","finished":"{f}"}}]"#,
            q = at(250),
            r = at(40),
            s = at(30),
            f = at(5)
        ));
        let v = tally(&it, "2000-01-01", 0, Value::Null, NOW, &Off::default()).unwrap();
        assert_eq!(v.at("wait_minutes_median"), &Value::Num(10.0));
        assert_eq!(v.at("wait_minutes_p90"), &Value::Num(10.0));
    }

    #[test]
    fn recent_counts_added_by_queued_started_by_started_done_and_failed_by_finished() {
        let it = items(&format!(
            r#"[
            {{"slug":"a","status":"ok","queued":"{h3}","started":"{m30}","finished":"{m30}"}},
            {{"slug":"b","status":"failed","queued":"{h10}","started":"{h5}","finished":"{h5}"}},
            {{"slug":"c","status":"ok","queued":"{h30}","started":"{h20}","finished":"{h20}"}},
            {{"slug":"d","queued":"{now}"}}
            ]"#,
            m30 = at(30),
            h3 = at(180),
            h5 = at(300),
            h10 = at(600),
            h20 = at(1200),
            h30 = at(1800),
            now = at(0)
        ));
        let all: Vec<&Value> = it.iter().collect();
        let v = recent(&all, &all[..3], NOW).unwrap();
        for (key, want) in [
            ("done", [1, 2, 3]),
            ("added", [1, 2, 3]),
            ("failed", [0, 1, 1]),
            ("started", [1, 2, 3]),
        ] {
            for (hours, n) in [1, 6, 24].into_iter().zip(want) {
                let k = format!("{key}_{hours}h");
                assert_eq!(v.at(&k), &Value::Num(f64::from(n)), "{k}");
            }
        }
    }

    #[test]
    fn a_handoff_takes_out_the_minutes_the_weekly_pace_held_dispatch() {
        // ar-9852: a 90 min wait, 60 of it in passes that read no account has room, is a 30 min handoff
        let it = items(&format!(
            r#"[{{"slug":"a","state":"running","after":"x","ready":"{r}","started":"{s}"}}]"#,
            r = at(100),
            s = at(10)
        ));
        // a held pass before the ready, three inside 20 min apart (the first with a local offset, as
        // date -Is writes it), a start
        let local = |m: i64| {
            let z = clock::utc_z(NOW as i64 - m * 60 - 8 * 3600);
            format!("{}-08:00", z.trim_end_matches('Z'))
        };
        let passes = format!(
            "{{\"ts\":\"{}\",\"gate\":\"no account has room\"}}\n{{\"ts\":\"{}\",\"gate\":\"run units\"}}\nnot json\n{{\"ts\":\"{}\",\"gate\":\"no account has room\"}}\n{{\"ts\":\"{}\",\"gate\":\"no account has room\"}}\n{{\"ts\":\"{}\",\"gate\":\"no account has room\"}}\n{{\"ts\":\"{}\",\"gate\":\"\"}}\n",
            at(300),
            at(200),
            local(90),
            at(70),
            at(50),
            at(30)
        );
        let paced = pace_spans(&passes, NOW as i64);
        assert_eq!(paced.len(), 4);
        let off = Off {
            paced,
            held: Vec::new(),
        };
        let v = tally(&it, "2000-01-01", 0, Value::Null, NOW, &off).unwrap();
        assert_eq!(
            v.at("chain").at("h24").to_json(),
            r#"{"high":{"n":1,"p50":30,"p90":30,"paced":60}}"#
        );
        assert_eq!(
            chain_line(v.at("chain").at("h24")),
            "high 30/30 (1, 60m on the weekly pace)"
        );
        // negative control: with no pace record the whole 90 min is the chain's
        let raw = tally(&it, "2000-01-01", 0, Value::Null, NOW, &Off::default()).unwrap();
        assert_eq!(
            raw.at("chain").at("h24").to_json(),
            r#"{"high":{"n":1,"p50":90,"p90":90}}"#
        );
    }

    #[test]
    fn a_pace_span_runs_to_the_next_pass_or_now_at_most_the_pass_gap_bound() {
        // a held last pass runs to now
        assert_eq!(
            pace_spans(
                &format!("{{\"ts\":\"{}\",\"gate\":\"no account has room\"}}", at(5)),
                NOW as i64
            ),
            vec![(NOW as i64 - 300, NOW as i64)]
        );
        // a held pass with no pass after it for 3h speaks for PACE_SPAN_MAX_S, not the quiet gap
        assert_eq!(
            pace_spans(
                &format!(
                    "{{\"ts\":\"{}\",\"gate\":\"no account has room\"}}",
                    at(180)
                ),
                NOW as i64
            ),
            vec![(
                NOW as i64 - 180 * 60,
                NOW as i64 - 180 * 60 + PACE_SPAN_MAX_S
            )]
        );
        // a start routed off Claude while no account had room (paced) holds Claude items too; a start
        // with room (paced false) and an old line with no paced field hold nothing
        let starts = format!(
            "{{\"ts\":\"{}\",\"gate\":\"\",\"paced\":true}}\n{{\"ts\":\"{}\",\"gate\":\"\",\"paced\":false}}\n{{\"ts\":\"{}\",\"gate\":\"\"}}\n",
            at(90),
            at(70),
            at(50)
        );
        assert_eq!(
            pace_spans(&starts, NOW as i64),
            vec![(NOW as i64 - 90 * 60, NOW as i64 - 70 * 60)]
        );
    }

    #[test]
    fn a_handoff_takes_out_the_minutes_a_dispatch_or_runners_hold_stood() {
        // ar-11821: a phase ready inside the human's fleet pause started 10 min after its release,
        // and the whole pause read as the chain's (2589 min)
        let it = items(&format!(
            r#"[{{"slug":"a","state":"running","after":"x","priority":"urgent","ready":"{r}","started":"{s}"}}]"#,
            r = at(2600),
            s = at(1000)
        ));
        let t = |m: i64| NOW as i64 - m * 60;
        let line = |m: i64, action: &str, target: &str| {
            format!(
                "{{\"at\":{},\"actor\":\"human\",\"action\":\"{action}\",\"target\":\"{target}\",\"outcome\":\"ok\"}}\n",
                t(m)
            )
        };
        // runners and dispatch placed before the ready, re-placed while held, released twice; a cpu
        // hold and a grant take nothing out
        let audit = [
            line(3000, "hold.placed", "runners"),
            line(2990, "hold.placed", "dispatch"),
            line(2000, "hold.placed", "dispatch"),
            line(1500, "hold.granted", "dispatch"),
            line(1010, "hold.released", "dispatch"),
            line(1011, "hold.released", "runners"),
            line(1005, "hold.released", "runners"),
            line(1200, "hold.placed", "cpu"),
            "not json\n".into(),
        ]
        .concat();
        let held = hold_spans(&audit, &[], NOW as i64);
        assert_eq!(held, vec![(t(3000), t(1010))]);
        let off = Off {
            paced: Vec::new(),
            held,
        };
        let v = tally(&it, "2000-01-01", 0, Value::Null, NOW, &off).unwrap();
        assert_eq!(
            v.at("chain").at("h24").to_json(),
            r#"{"urgent":{"n":1,"p50":10,"p90":10,"held":1590}}"#
        );
        assert_eq!(
            chain_line(v.at("chain").at("h24")),
            "urgent 10/10 (1, 1590m under a dispatch hold)"
        );
        // negative control: with no hold record the whole wait is the chain's
        let raw = tally(&it, "2000-01-01", 0, Value::Null, NOW, &Off::default()).unwrap();
        assert_eq!(
            raw.at("chain").at("h24").at("urgent").at("p90"),
            &Value::Num(1600.0)
        );
    }

    #[test]
    fn a_hold_span_with_no_release_runs_to_now_only_while_held_and_a_failed_line_is_none() {
        let t = |m: i64| NOW as i64 - m * 60;
        let line = |m: i64, action: &str, outcome: &str| {
            format!(
                "{{\"at\":{},\"action\":\"{action}\",\"target\":\"dispatch\",\"outcome\":\"{outcome}\"}}\n",
                t(m)
            )
        };
        let placed = line(120, "hold.placed", "ok");
        // still held: it runs to now
        assert_eq!(
            hold_spans(&placed, &["dispatch"], NOW as i64),
            vec![(t(120), NOW as i64)]
        );
        // not held now and no release line (a hold past its --until): its end is unknown, so none
        assert_eq!(hold_spans(&placed, &["runners"], NOW as i64), vec![]);
        // a refused placement opens nothing, and a refused release closes nothing
        let failed = [
            line(200, "hold.placed", "failed: held by human"),
            line(120, "hold.placed", "ok"),
            line(90, "hold.released", "failed: a hold by: human"),
            line(60, "hold.released", "ok"),
        ]
        .concat();
        assert_eq!(hold_spans(&failed, &[], NOW as i64), vec![(t(120), t(60))]);
        // a pace span inside a hold span is counted once, as the hold's
        let it = items(&format!(
            r#"[{{"slug":"a","state":"running","after":"x","ready":"{r}","started":"{s}"}}]"#,
            r = at(100),
            s = at(10)
        ));
        let off = Off {
            paced: vec![(t(80), t(40))],
            held: vec![(t(90), t(50))],
        };
        let v = tally(&it, "2000-01-01", 0, Value::Null, NOW, &off).unwrap();
        assert_eq!(
            v.at("chain").at("h24").to_json(),
            r#"{"high":{"n":1,"p50":40,"p90":40,"paced":10,"held":40}}"#
        );
    }

    #[test]
    fn a_flow_day_maps_its_steps_and_leaves_out_a_day_before_the_record() {
        let v = json::parse(
            r#"{"items_since":"2026-11-03T12:00:00Z","steps":[{"step":"queued","in_24h":2,"dwell_n":2,"dwell_p50_min":30,"dwell_p90_min":40},{"step":"done","in_24h":5,"done_ok":2}]}"#,
        )
        .unwrap();
        let end = clock::from_utc_iso("2026-11-04T00:00:00Z").unwrap();
        let day = flow_day(&v, end).unwrap().unwrap();
        assert_eq!(
            day.to_json(),
            r#"{"queued":2,"started":null,"review":null,"done":5,"ok":2,"failed":null,"cancelled":null,"lead_minutes":{"n":null,"p50":null,"p90":null},"wait_minutes":{"n":2,"p50":30,"p90":40},"run_minutes":{"n":null,"p50":null,"p90":null}}"#
        );
        let before = clock::from_utc_iso("2026-11-03T00:00:00Z").unwrap();
        assert!(flow_day(&v, before).unwrap().is_none());
        assert!(flow_day(&json::parse(r#"{"steps":{}}"#).unwrap(), end).is_none());
    }

    #[test]
    fn stats_flags_each_take_their_own_value() {
        let read = |w: &str| {
            let a: Vec<String> = w.split(' ').map(String::from).collect();
            opts(&a)
        };
        let o = read("--since 2026-12-01 --json").ok().unwrap();
        assert!(o.json && o.since.as_deref() == Some("2026-12-01"));
        let o = read("--fix-since 5 --flow").ok().unwrap();
        assert!(o.flow && !o.json && o.fix == 5);
        for bad in ["--fix-since x", "--fix-since", "--since", "--bogus"] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_days_since_one_end_with_today() {
        let today = clock::day_num(&clock::local_day(clock::now())).unwrap();
        let day = |n: i64| clock::utc_z(n * 86400)[..10].to_string();
        assert_eq!(days_to_today(&day(today)), [(day(today), day(today + 1))]);
        assert_eq!(days_to_today(&day(today - 2)).len(), 3);
        assert!(days_to_today(&day(today + 1)).is_empty());
    }

    #[test]
    fn a_landed_close_today_shipped_and_any_other_ok_one_is_a_check() {
        let it = items(&format!(
            r#"[{{"slug":"a","status":"ok","outcome":"landed","finished":"{t}"}},
            {{"slug":"b","status":"ok","finished":"{t}"}},
            {{"slug":"b2","status":"ok","finished":"{t}"}},
            {{"slug":"c","status":"failed","finished":"{t}"}}]"#,
            t = at(1)
        ));
        let all: Vec<&Value> = it.iter().collect();
        let out = recent(&all, &all, NOW).unwrap();
        assert_eq!(out.at("shipped_today").to_json(), "1");
        assert_eq!(out.at("checks_today").to_json(), "2");
    }
}
