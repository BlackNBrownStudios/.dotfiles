//! `fleet-bench requests` and the shepherd's rundown: the human's urgent requests from the queue, a plan
//! chain as one row with its place, session, PR, ETA and report, then what finished since T.
//! An item finds its live session row by the Claude session ids its `sessions:` lists (the ledger
//! join), never by window name: the newest such row when it has several. A request is an urgent
//! item from the human or the shepherd; `<prefix>-pN` items linked by `after:` are one request,
//! and n of m reads their phase numbers, so a plan queued from phase 3 says 3 of 6. The shepherd's
//! own intake leads, each group in queue order: sorted by source alone a morning of human-queued
//! items would bury the ask. Prints what the jq it replaced printed, byte for byte; an item jq
//! could not read (no slug, a time that is not one) fails the whole answer with nothing printed.

use crate::clock;
use crate::json::{self, Value};
use std::cmp::Ordering;
use std::path::Path;

/// The hours a requests answer reaches back when no rundown came before it: BENCH_WINDOW_H's
/// default, which `fleet-bench requests` and the shepherd's first rundown both read.
pub const WINDOW_H: &str = "24";

/// The queue cut of the live items a requests answer reads, as listing flags.
macro_rules! active_cut {
    () => {
        "--state active"
    };
}
/// The queue cut of the done items a requests answer reads, as listing flags.
macro_rules! done_cut {
    () => {
        "--state done --brief"
    };
}
pub(crate) use {active_cut, done_cut};

/// The window in hours: the environment's BENCH_WINDOW_H when set, else WINDOW_H; Err names a
/// value that is no whole number.
pub fn window_h() -> Result<i64, String> {
    let v = std::env::var("BENCH_WINDOW_H")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| WINDOW_H.into());
    v.trim()
        .parse()
        .map_err(|_| format!("BENCH_WINDOW_H is {v:?}, not a whole number"))
}

/// What a caller gathers: every item (the live ones, then the done ones), the state document's
/// session rows (`None` where it could not be read), the ETA cell of each target and T.
pub struct Reads<'a> {
    pub items: &'a [Value],
    pub sessions: Option<&'a [Value]>,
    pub etas: &'a Value,
    pub since: i64,
}

/// The state document's session rows as `.sessions // []` leaves them to `.[]`.
pub fn sessions_of(state: &Value) -> Option<Vec<Value>> {
    if !matches!(state, Value::Obj(_)) {
        return None;
    }
    match state.or("sessions", &Value::Arr(Vec::new())) {
        Value::Arr(a) => Some(a.clone()),
        Value::Obj(kv) => Some(kv.iter().map(|(_, v)| v.clone()).collect()),
        _ => None,
    }
}

/// When the newest rundown under the shepherd's `ledger` was written: where the requests start when no
/// caller names a time, so a finished one is told once.
pub fn last_rundown(ledger: &Path) -> Option<i64> {
    let newest = std::fs::read_dir(ledger.join("rundowns"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
        .filter_map(|e| e.metadata().ok()?.modified().ok())
        .max()?;
    let at = newest.duration_since(std::time::UNIX_EPOCH);
    Some(at.map_or(0, |d| d.as_secs() as i64))
}

fn s_at<'a>(v: &'a Value, k: &str) -> &'a str {
    v.at(k).as_str().unwrap_or("")
}

fn live(i: &Value) -> bool {
    *i.at("state") != Value::Str("done".into())
}

fn asked(i: &Value) -> bool {
    s_at(i, "priority") == "urgent" && matches!(s_at(i, "from"), "human" | "shepherd")
}

/// The slug of an item, which jq's `sub` and `capture` would fail on without a string.
fn slug(i: &Value) -> Result<&str, String> {
    i.at("slug")
        .as_str()
        .ok_or_else(|| format!("an item has no slug: {}", i.to_json()))
}

/// `-p<digits>` at the end of a slug: where the phase number starts.
fn phase_at(s: &str) -> Option<usize> {
    let digits = s.bytes().rev().take_while(u8::is_ascii_digit).count();
    let at = s.len() - digits;
    (digits > 0 && s[..at].ends_with("-p")).then(|| at - 2)
}

/// `prefix`: the slug without its `-pN`.
fn prefix(s: &str) -> &str {
    phase_at(s).map_or(s, |at| &s[..at])
}

/// `pnum`: the N of `-pN`, null with none.
fn pnum(s: &str) -> Value {
    match phase_at(s) {
        Some(at) => Value::Num(s[at + 2..].parse().unwrap_or(f64::NAN)),
        None => Value::Null,
    }
}

/// A space-separated field as jq's `split(" ") | map(select(. != ""))` reads it; the field is
/// `null` or `false` when the item lacks it.
fn words<'a>(i: &'a Value, k: &str) -> Result<Vec<&'a str>, String> {
    match i.at(k) {
        v if !v.truthy() => Ok(Vec::new()),
        Value::Str(s) => Ok(s.split(' ').filter(|w| !w.is_empty()).collect()),
        other => Err(format!("{k} is no string: {}", other.to_json())),
    }
}

/// `report`s and `pr`s: each item's own value where it has one, in the order given.
fn truthy_of<'a>(c: &[&'a Value], k: &str) -> Vec<&'a Value> {
    c.iter().map(|i| i.at(k)).filter(|v| v.truthy()).collect()
}

fn last_of(v: Vec<&Value>) -> Value {
    v.last().map_or(Value::Null, |v| (*v).clone())
}

/// `sort_by(f)`: stable, in jq's order of the key values.
fn sorted(mut v: Vec<&Value>, key: impl Fn(&Value) -> Value) -> Vec<&Value> {
    v.sort_by(|a, b| json::cmp(&key(a), &key(b)));
    v
}

/// One item of each slug: a live one, else the latest finished (`sort_by(live, .finished) | last`).
fn one_per_slug(items: &[Value]) -> Vec<&Value> {
    let mut by_slug: Vec<&Value> = items.iter().collect();
    by_slug.sort_by(|a, b| json::cmp(a.at("slug"), b.at("slug")));
    let rank = |i: &Value| Value::Arr(vec![Value::Bool(live(i)), i.at("finished").clone()]);
    let mut out: Vec<&Value> = Vec::new();
    let mut prev: Option<&Value> = None;
    for i in by_slug {
        let same = prev.is_some_and(|p| json::cmp(p.at("slug"), i.at("slug")) == Ordering::Equal);
        match out.last_mut() {
            // sort_by's last: the greatest key, the later one of equals
            Some(best) if same => {
                if json::cmp(&rank(i), &rank(best)) != Ordering::Less {
                    *best = i;
                }
            }
            _ => out.push(i),
        }
        prev = Some(i);
    }
    out
}

/// `keyed`: the request each item belongs to: its prefix when another item with that prefix is
/// linked to it by `after:` either way, else its own slug.
fn keys(all: &[&Value]) -> Result<Vec<String>, String> {
    let mut afters = Vec::new();
    for i in all {
        slug(i)?;
        afters.push(words(i, "after")?);
    }
    let mut out = Vec::new();
    for (n, i) in all.iter().enumerate() {
        let (me, p) = (slug(i)?, prefix(slug(i)?));
        let linked = all.iter().enumerate().any(|(o, other)| {
            let theirs = slug(other).unwrap_or("");
            (afters[n].contains(&theirs) || afters[o].contains(&me)) && prefix(theirs) == p
        });
        out.push(if linked { p.into() } else { me.into() });
    }
    Ok(out)
}

/// `max` of the phase numbers a chain names: the `-pN` of each slug and each number its `phases`
/// lists; null with none.
fn last_phase(c: &[&Value]) -> Result<Value, String> {
    let mut best = Value::Null;
    let mut see = |v: Value| {
        if json::cmp(&v, &best) == Ordering::Greater {
            best = v;
        }
    };
    for i in c {
        see(pnum(slug(i)?));
        for w in words(i, "phases")? {
            let plain = w
                .bytes()
                .all(|b| b.is_ascii_digit() || b".eE+-".contains(&b));
            if let Some(n) = w.parse::<f64>().ok().filter(|_| plain) {
                see(Value::Num(n));
            }
        }
    }
    Ok(best)
}

fn row(fields: Vec<(&str, Value)>) -> Value {
    Value::Obj(
        fields
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}

/// The ETA cell of a session's target, null with no session or no cells.
fn eta_of(s: &Value, etas: &Value) -> Result<Value, String> {
    Ok(match (s, etas) {
        (Value::Null, _) | (_, Value::Null) => Value::Null,
        (s, Value::Obj(_)) => match s.at("target") {
            Value::Str(t) => etas.at(t).clone(),
            other => return Err(format!("cannot index the ETAs with {}", other.to_json())),
        },
        (_, other) => return Err(format!("the ETAs are no object: {}", other.to_json())),
    })
}

/// What a request waits on: its hold while queued, else why its session is not working.
fn waits_of(cur: &Value, s: &Value) -> Result<Value, String> {
    if s_at(cur, "state") == "queued" {
        return Ok(cur
            .or("hold", &Value::Str("a dispatch slot".into()))
            .clone());
    }
    if *s == Value::Null || s_at(s, "bucket") == "WORKING" {
        return Ok(Value::Null);
    }
    match s.at("reason") {
        Value::Str(t) => Ok(Value::Str(
            t.strip_prefix("waiting on ").unwrap_or(t).into(),
        )),
        other => Err(format!("the reason is no string: {}", other.to_json())),
    }
}

fn active_row(r: &Reads, c: &[&Value], key: &str) -> Result<(Value, Value), String> {
    let c = sorted(c.to_vec(), |i| {
        slug(i).map_or(Value::Null, |s| match pnum(s) {
            Value::Null => Value::Num(0.0),
            n => n,
        })
    });
    let queued = |i: &Value| Value::Bool(*i.at("state") == Value::Str("queued".into()));
    let cur = *sorted(c.iter().copied().filter(|i| live(i)).collect(), queued)
        .first()
        .ok_or("a request has no live item")?;
    let ids = words(cur, "sessions")?;
    let rows = r
        .sessions
        .ok_or("the fleet state has no sessions to read")?;
    let s = rows
        .iter()
        .rfind(|row| {
            row.at("session_id")
                .as_str()
                .is_some_and(|id| ids.contains(&id))
        })
        .unwrap_or(&Value::Null);
    let open_pr = s.at("pr_state").as_str() == Some("OPEN");
    let (eta, waits) = (eta_of(s, r.etas)?, waits_of(cur, s)?);
    let reports = truthy_of(&c, "report");
    let shown = |v: &Value| if open_pr { v.clone() } else { Value::Null };
    let me = slug(cur)?;
    let out = row(vec![
        ("request", Value::Str(key.into())),
        (
            "slugs",
            Value::Arr(c.iter().map(|i| i.at("slug").clone()).collect()),
        ),
        ("project", cur.at("project").clone()),
        ("from", cur.at("from").clone()),
        ("queued", cur.at("queued").clone()),
        ("slug", cur.at("slug").clone()),
        ("n", pnum(me)),
        ("m", last_phase(&c)?),
        ("state", cur.at("state").clone()),
        ("session", cur.at("session").clone()),
        ("bucket", s.at("bucket").clone()),
        ("pr", shown(s.at("pr"))),
        ("ci", shown(s.at("ci"))),
        ("eta", eta),
        ("waits", waits),
        ("report", last_of(reports)),
    ]);
    let order = Value::Arr(vec![
        Value::Bool(s_at(cur, "from") != "shepherd"),
        cur.at("queued").clone(),
    ]);
    Ok((order, out))
}

/// `fromdateiso8601` of an item's `finished`, the epoch for a missing one.
fn finished_at(i: &Value) -> Result<i64, String> {
    let epoch = Value::Str("1970-01-01T00:00:00Z".into());
    let f = i.or("finished", &epoch);
    f.as_str()
        .and_then(|s| clock::from_utc_iso(s).ok())
        .ok_or_else(|| format!("finished is no time: {}", f.to_json()))
}

fn finished_row(c: &[&Value], key: &str) -> Value {
    let c = sorted(c.to_vec(), |i| i.at("finished").clone());
    let (unknown, ok) = (Value::Str("unknown".into()), Value::Str("ok".into()));
    let outcome = c
        .iter()
        .map(|i| i.or("status", &unknown))
        .find(|s| **s != ok)
        .unwrap_or(&ok)
        .clone();
    row(vec![
        ("request", Value::Str(key.into())),
        (
            "slugs",
            Value::Arr(c.iter().map(|i| i.at("slug").clone()).collect()),
        ),
        ("project", c[0].at("project").clone()),
        ("from", c[0].at("from").clone()),
        ("finished", c[c.len() - 1].at("finished").clone()),
        ("outcome", outcome),
        (
            "prs",
            Value::Arr(truthy_of(&c, "pr").into_iter().cloned().collect()),
        ),
        ("report", last_of(truthy_of(&c, "report"))),
    ])
}

/// The requests: `{since, active, finished}`.
pub fn report(r: &Reads) -> Result<Value, String> {
    let all = one_per_slug(r.items);
    let key = keys(&all)?;
    let mut order: Vec<usize> = (0..all.len()).collect();
    order.sort_by(|a, b| key[*a].as_bytes().cmp(key[*b].as_bytes()));
    let mut groups: Vec<(&str, Vec<&Value>)> = Vec::new();
    for n in order {
        match groups.last_mut() {
            Some((k, g)) if *k == key[n] => g.push(all[n]),
            _ => groups.push((&key[n], vec![all[n]])),
        }
    }
    let (mut active, mut finished) = (Vec::new(), Vec::new());
    for (k, g) in &groups {
        if g.iter().any(|i| live(i) && asked(i)) {
            active.push(active_row(r, g, k)?);
            continue;
        }
        let mut done = Vec::new();
        for i in g {
            if !live(i) && asked(i) && finished_at(i)? >= r.since {
                done.push(*i);
            }
        }
        if !done.is_empty() {
            finished.push(finished_row(&done, k));
        }
    }
    active.sort_by(|a, b| json::cmp(&a.0, &b.0));
    finished.sort_by(|a, b| json::cmp(a.at("finished"), b.at("finished")));
    finished.reverse();
    let o = vec![
        ("since".into(), Value::Num(r.since as f64)),
        (
            "active".into(),
            Value::Arr(active.into_iter().map(|a| a.1).collect()),
        ),
        ("finished".into(), Value::Arr(finished)),
    ];
    Ok(Value::Obj(o))
}

/// The epoch the done items are read from: T, or the oldest queued time of an urgent item that
/// waits on another, since an earlier phase holds its report.
pub fn done_from(items: &[Value], since: i64) -> Result<i64, String> {
    let mut first = since;
    for i in items {
        if s_at(i, "priority") == "urgent" && *i.at("after") != Value::Null {
            let q = i.at("queued");
            let t = q
                .as_str()
                .and_then(|s| clock::from_utc_iso(s).ok())
                .ok_or_else(|| format!("queued is no time: {}", q.to_json()))?;
            first = first.min(t);
        }
    }
    Ok(first)
}

fn cell(label: &str, v: &Value) -> Option<String> {
    (!matches!(v, Value::Null)).then(|| format!("{label}{}", v.text()))
}

/// One active request's line.
fn active_line(a: &Value) -> String {
    let mut p = vec![json::join_cell(a.at("request"))];
    if !matches!(a.at("n"), Value::Null) {
        p.push(format!("{} of {}", a.at("n").text(), a.at("m").text()));
    }
    let bucket = match a.at("bucket") {
        Value::Null => String::new(),
        b => format!("/{}", b.text()),
    };
    p.push(format!("{}{bucket}", s_at(a, "state")));
    p.extend(cell("", a.at("session")));
    p.push(match a.at("pr") {
        Value::Null => "no open PR".into(),
        pr => format!(
            "PR #{} CI {}",
            pr.text(),
            a.or("ci", &Value::Str("not read".into())).text()
        ),
    });
    p.push(match a.at("eta") {
        Value::Null => "no ETA".into(),
        eta => format!("ETA {}", eta.text()),
    });
    p.extend(cell("waits on: ", a.at("waits")));
    p.extend(cell("report: ", a.at("report")));
    format!("- {}\n", p.join(", "))
}

/// One finished request's line.
fn finished_line(f: &Value) -> Result<String, String> {
    let prs = f.at("prs").items();
    let at = f
        .at("finished")
        .as_str()
        .and_then(|s| clock::from_utc_iso(s).ok())
        .ok_or_else(|| format!("finished is no time: {}", f.at("finished").to_json()))?;
    let mut p = vec![
        json::join_cell(f.at("request")),
        json::join_cell(f.at("outcome")),
    ];
    p.push(if prs.is_empty() {
        "no PR".into()
    } else {
        prs.iter()
            .map(|x| format!("#{}", x.text()))
            .collect::<Vec<_>>()
            .join(" ")
    });
    p.push(clock::local_hm(at));
    p.extend(cell("report: ", f.at("report")));
    Ok(format!("- {}\n", p.join(", ")))
}

/// The rows as the block that heads a summary. Every fact it cannot read stays out of its row.
pub fn text(r: &Value) -> Result<String, String> {
    let mut out = String::from("## Your requests\n\n");
    let active = r.at("active").items();
    if active.is_empty() {
        out += "No urgent request is active.\n";
    }
    for a in active {
        out += &active_line(a);
    }
    let since = r.at("since").as_f64().ok_or("since is a number")?;
    out += &format!("\nFinished since {}:\n", clock::local_hm(since as i64));
    let finished = r.at("finished").items();
    if finished.is_empty() {
        out += "- nothing\n";
    }
    for f in finished {
        out += &finished_line(f)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(text: &str) -> Vec<Value> {
        json::stream(text).map(|r| r.unwrap().0).collect()
    }

    fn item(slug: &str, state: &str, from: &str, more: &str) -> String {
        let extra = more.trim_matches(|c| c == '{' || c == '}');
        let extra = if extra.is_empty() {
            String::new()
        } else {
            format!(",{extra}")
        };
        format!(
            r#"{{"slug":"{slug}","state":"{state}","priority":"urgent","from":"{from}","queued":"2026-11-04T10:00:00Z"{extra}}}"#
        )
    }

    fn run(list: &[String], sessions: &str, etas: &str, since: i64) -> Value {
        let (items, sessions, etas) = (
            items(&list.join("\n")),
            items(sessions),
            json::parse(etas).unwrap(),
        );
        report(&Reads {
            items: &items,
            sessions: Some(&sessions),
            etas: &etas,
            since,
        })
        .unwrap()
    }

    fn requests(v: &Value) -> Vec<String> {
        v.at("active")
            .items()
            .iter()
            .map(|a| a.at("request").text())
            .collect()
    }

    #[test]
    fn a_slug_reads_its_phase_from_its_last_dash_p() {
        assert_eq!(prefix("ci-p3"), "ci");
        assert_eq!(prefix("a-p1-p2"), "a-p1");
        assert_eq!(pnum("a-p1-p2"), Value::Num(2.0));
        for s in ["ci", "ci-p", "ci-p3x", "cip3", "-p"] {
            assert_eq!(prefix(s), s, "{s}");
            assert_eq!(pnum(s), Value::Null, "{s}");
        }
        assert_eq!(pnum("x-p007"), Value::Num(7.0));
    }

    #[test]
    fn a_chain_is_one_row_at_its_live_phase_with_its_session() {
        let list = [
            item(
                "ci-p1",
                "running",
                "shepherd",
                r#"{"session":"lab:game-agent-28","sessions":"sid-0 sid-28","report":"https://r/1"}"#,
            ),
            item(
                "ci-p2",
                "queued",
                "shepherd",
                r#"{"after":"ci-p1","hold":"after ci-p1"}"#,
            ),
            item("ci-p3", "queued", "shepherd", r#"{"after":"ci-p2"}"#),
        ];
        let sessions = r#"{"target":"lab/game-agent-28:1","session_id":"sid-28","bucket":"NEEDS","pr":"12","pr_state":"OPEN","ci":"PASS","reason":"waiting on a prompt"}"#;
        let r = run(&list, sessions, r#"{"lab/game-agent-28:1":"14:02"}"#, 0);
        assert_eq!(requests(&r), ["ci"]);
        assert_eq!(
            r.at("active").items()[0].to_json(),
            r#"{"request":"ci","slugs":["ci-p1","ci-p2","ci-p3"],"project":null,"from":"shepherd","queued":"2026-11-04T10:00:00Z","slug":"ci-p1","n":1,"m":3,"state":"running","session":"lab:game-agent-28","bucket":"NEEDS","pr":"12","ci":"PASS","eta":"14:02","waits":"a prompt","report":"https://r/1"}"#
        );
        assert!(text(&r).unwrap().contains(
            "- ci, 1 of 3, running/NEEDS, lab:game-agent-28, PR #12 CI PASS, ETA 14:02, waits on: a prompt, report: https://r/1\n"
        ));
    }

    #[test]
    fn a_session_joins_by_its_ids_and_a_queued_item_waits_on_its_hold() {
        let list = [item("ask", "queued", "human", "{}")];
        let sessions = r#"{"target":"t","session_id":"sid-other","bucket":"NEEDS","reason":"x"}"#;
        let r = run(&list, sessions, "{}", 0);
        let a = &r.at("active").items()[0];
        assert_eq!(a.at("bucket"), &Value::Null);
        assert_eq!(a.at("waits").text(), "a dispatch slot");
        assert_eq!(a.at("n"), &Value::Null, "no -pN");
    }

    #[test]
    fn only_urgent_items_from_the_human_or_the_shepherd_count_and_the_shepherd_leads() {
        let mut list = vec![
            item("old-ask", "running", "human", "{}"),
            item(
                "new-ask",
                "queued",
                "human",
                r#"{"queued":"2026-11-04T20:00:00Z"}"#,
            ),
            item(
                "via",
                "queued",
                "shepherd",
                r#"{"queued":"2026-11-04T12:00:00Z"}"#,
            ),
            item(
                "later",
                "queued",
                "shepherd",
                r#"{"queued":"2026-11-04T21:00:00Z"}"#,
            ),
            item("board-row", "running", "board:game:abc", "{}"),
        ];
        list.push(item("routine", "running", "human", "{}").replace("urgent", "high"));
        let r = run(&list, "", "{}", 0);
        assert_eq!(requests(&r), ["via", "later", "old-ask", "new-ask"]);
    }

    #[test]
    fn same_prefix_items_not_linked_by_after_are_their_own_rows_and_phases_widen_m() {
        let list = [
            item("plan-p2", "running", "human", "{}"),
            item("plan-p5", "queued", "human", "{}"),
            item("wide-p5", "running", "human", r#"{"phases":"5 6 7 x"}"#),
            item("blossom-p3", "running", "human", "{}"),
            item("blossom-p4", "queued", "human", r#"{"after":"blossom-p3"}"#)
                .replace("urgent", "high"),
            item("blossom-p6", "queued", "human", r#"{"after":"blossom-p4"}"#)
                .replace("urgent", "high"),
        ];
        let r = run(&list, "", "{}", 0);
        let mut got = requests(&r);
        got.sort();
        assert_eq!(got, ["blossom", "plan-p2", "plan-p5", "wide-p5"]);
        let at = |k: &str| {
            let a = r
                .at("active")
                .items()
                .iter()
                .find(|a| a.at("request").text() == k)
                .unwrap()
                .clone();
            format!("{} of {}", a.at("n").text(), a.at("m").text())
        };
        assert_eq!(at("blossom"), "3 of 6");
        assert_eq!(at("wide-p5"), "5 of 7");
    }

    #[test]
    fn what_finished_since_t_carries_its_outcome_newest_first_and_an_open_chain_is_not_finished() {
        let list = [
            item(
                "shipped",
                "done",
                "human",
                r#"{"status":"ok","pr":"7","finished":"2026-11-04T22:30:00Z"}"#,
            ),
            item(
                "broke",
                "done",
                "shepherd",
                r#"{"status":"failed","finished":"2026-11-04T22:40:00Z","report":"r"}"#,
            ),
            item(
                "told",
                "done",
                "human",
                r#"{"status":"ok","finished":"2026-11-04T20:00:00Z"}"#,
            ),
            item(
                "c-p1",
                "done",
                "human",
                r#"{"status":"ok","finished":"2026-11-04T22:00:00Z","report":"r1"}"#,
            ),
            item("c-p2", "running", "human", r#"{"after":"c-p1"}"#),
        ];
        let since = clock::from_utc_iso("2026-11-04T21:00:00Z").unwrap();
        let r = run(&list, "", "{}", since);
        let f: Vec<String> = r
            .at("finished")
            .items()
            .iter()
            .map(|f| f.at("request").text())
            .collect();
        assert_eq!(f, ["broke", "shipped"]);
        assert_eq!(r.at("active").items()[0].at("report").text(), "r1");
        assert_eq!(r.at("finished").items()[1].at("prs").to_json(), r#"["7"]"#);
        let t = text(&r).unwrap();
        assert!(t.contains("- broke, failed, no PR, "), "{t}");
        assert!(t.contains(", report: r\n"), "{t}");
        assert!(t.contains("- shipped, ok, #7, "), "{t}");
    }

    #[test]
    fn a_live_item_beats_a_done_one_of_its_slug_and_no_request_says_so() {
        let list = [
            item(
                "a",
                "done",
                "human",
                r#"{"finished":"2026-11-04T22:00:00Z"}"#,
            ),
            item("a", "running", "human", "{}"),
        ];
        assert_eq!(requests(&run(&list, "", "{}", 0)), ["a"]);
        let r = run(&[], "", "{}", 0);
        let t = text(&r).unwrap();
        assert!(
            t.starts_with("## Your requests\n\nNo urgent request is active.\n\nFinished since "),
            "{t}"
        );
        assert!(t.ends_with(":\n- nothing\n"), "{t}");
    }

    #[test]
    fn an_item_jq_could_not_read_fails_the_answer() {
        let sessions = [];
        let etas = Value::Null;
        let go = |list: &str| {
            let it = items(list);
            report(&Reads {
                items: &it,
                sessions: Some(&sessions),
                etas: &etas,
                since: 0,
            })
            .is_err()
        };
        assert!(go(r#"{"state":"running"}"#), "no slug");
        assert!(go(
            r#"{"slug":"a","state":"done","priority":"urgent","from":"human","finished":"soon"}"#
        ));
        assert!(go(r#"{"slug":"a","state":"running","after":5}"#));
        let it = items(&item("a", "running", "human", "{}"));
        let r = Reads {
            items: &it,
            sessions: None,
            etas: &etas,
            since: 0,
        };
        assert!(report(&r).is_err(), "no sessions");
    }

    #[test]
    fn done_items_are_read_from_the_oldest_waiting_urgent_item() {
        let it = items(&format!(
            "{}\n{}\n{}",
            item(
                "lone",
                "running",
                "human",
                r#"{"queued":"2026-10-20T10:00:00Z"}"#
            ),
            item(
                "b-p3",
                "running",
                "human",
                r#"{"queued":"2026-11-02T10:00:00Z","after":"b-p2"}"#
            ),
            item(
                "c",
                "running",
                "human",
                r#"{"queued":"2026-10-01T10:00:00Z","after":"z"}"#
            )
            .replace("urgent", "high"),
        ));
        let want = clock::from_utc_iso("2026-11-02T10:00:00Z").unwrap();
        assert_eq!(done_from(&it, want + 99).unwrap(), want);
        assert_eq!(done_from(&it, want - 99).unwrap(), want - 99);
        assert_eq!(done_from(&[], 5).unwrap(), 5);
    }
}
