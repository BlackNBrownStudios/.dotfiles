//! The rows behind the board chain KPIs (orphan_request_rows, next_up_blocked, stale_urgent_d,
//! urgent_per_board, done_inline_old): one object, a field null when its source cannot be read; none
//! when the board feed (BENCH_BOARD_CMD) cannot be read. Rows of a project with automation off are
//! never counted.
//!
//! - orphans: open rows with an id whose `#of/` parent is no open row in any project (`ptask` keeps
//!   another project's parent as written) or release: the feed holds the open version only, so a
//!   parent it lacks is looked up (BENCH_BOARD_IDS_CMD), and one open in a later release is a link
//!   (ar-6747); or that a done item with merge proof names as its subject while it worked another
//!   row. The subject is agent-queue named_row's ([`subject`]); a first word followed by a phase
//!   (`ucp-2145 P3: ...`) names one phase of that row's plan, and an epic closes on its leaves, so
//!   neither is a row the item landed (ar-6522). A row an active item works is that item's to move.
//! - blocked: open agent rows the dispatch judge's latest verdict (BENCH_VERDICTS_CMD) skipped for a
//!   split (plan: a DISPATCH_PLAN_RULES rule) over 24h ago.
//! - urgent: the oldest triaged #urgent agent row not yet started (open, or Next up: its item queued),
//!   in whole days since it was filed; a row an `#after/` or `#at/` gate still holds (pending in
//!   BENCH_GATE_STATE_CMD, agent-queue gate, the one evaluator) cannot start, so it is left out
//!   (ar-10528).
//! - urgent_boards: those rows counted per board, most first. Both urgent fields are null when the
//!   gates cannot be read.
//! - done_old: closed rows past the Done window the next sweep rolls off (notes-cli
//!   project_sweep::swept_day).

use super::conf;
use super::io::Cache;
use crate::bench::sources_read;
use crate::clock;
use crate::json::{self, Value};
use std::collections::{HashMap, HashSet};

/// The object as one compact JSON line, or None when the board feed cannot be read. A since the
/// board holds that is no date fails it, as jq's fromdate did.
pub fn read(t: i64, cache: &Cache) -> Option<String> {
    let feed = feed(cache)?;
    let later = later(&feed, cache);
    let slurp = |argv: Vec<String>, cached: bool| -> Option<Vec<Value>> {
        let (rc, out) = if cached {
            cache.read(&argv)
        } else {
            sources_read::read_cached(None, &argv)
        };
        (rc == 0)
            .then(|| json::slurp(&out, "a read").ok())
            .flatten()
    };
    let active = slurp(super::io::words(&conf::get("BENCH_ITEMS_CMD")), true);
    let days: i64 = conf::get("CHAIN_DAYS").trim().parse().ok()?;
    let mut done_argv = super::io::words(&conf::get("BENCH_DONE_ITEMS_CMD"));
    done_argv.extend(["--since".into(), clock::local_day(t - (days + 1) * 86400)]);
    let done = slurp(done_argv, true);
    let verdicts = slurp(super::io::words(&conf::get("BENCH_VERDICTS_CMD")), false);
    let gates = gates();
    let v = links(&Reads {
        t,
        feed: &feed,
        later: later.as_deref(),
        active: active.as_deref(),
        done: done.as_deref(),
        verdicts: verdicts.as_deref(),
        gates: gates.as_ref(),
    })
    .ok()?;
    Some(v.to_json() + "\n")
}

/// The board feed: its first value with a rows array.
fn feed(cache: &Cache) -> Option<Value> {
    let (rc, out) = cache.read(&super::io::words(&conf::get("BENCH_BOARD_CMD")));
    if rc != 0 {
        return None;
    }
    json::slurp(&out, "the board feed")
        .ok()?
        .into_iter()
        .find(|v| matches!(v.at("rows"), Value::Arr(_)))
}

fn live(r: &Value) -> bool {
    matches!(r.at("state").as_str(), Some("open" | "doing"))
}

/// The live rows' parents no live row holds, looked up wherever they sit: the ids open in a later
/// release, `[]` with none lost, None when the lookup fails.
fn later(feed: &Value, cache: &Cache) -> Option<Vec<Value>> {
    let rows = feed.at("rows").items();
    let ids: Vec<&Value> = rows
        .iter()
        .filter(|r| live(r) && *r.at("id") != Value::Null)
        .map(|r| r.at("id"))
        .collect();
    let mut lost: Vec<Value> = rows
        .iter()
        .filter(|r| live(r) && *r.at("id") != Value::Null)
        .map(|r| r.at("parent"))
        .filter(|p| p.truthy() && !ids.contains(p))
        .cloned()
        .collect();
    if lost.is_empty() {
        return Some(Vec::new());
    }
    lost = json::sort_by(lost, Clone::clone);
    lost.dedup();
    let mut argv = super::io::words(&conf::get("BENCH_BOARD_IDS_CMD"));
    for p in &lost {
        argv.extend(super::io::words(&format!("--id {}", p.text())));
    }
    let (rc, out) = cache.read(&argv);
    if rc != 0 {
        return None;
    }
    let v = json::slurp(&out, "the board ids")
        .ok()?
        .into_iter()
        .next()?;
    let Value::Arr(rows) = v.at("rows") else {
        return None;
    };
    Some(
        rows.iter()
            .filter(|r| live(r))
            .map(|r| r.at("id").clone())
            .collect(),
    )
}

/// Each gate tag's state (clear or pending), the per-row grant lines left out; exit 3 is a gate
/// not clear, still a read.
fn gates() -> Option<HashMap<String, Value>> {
    let (rc, out) =
        sources_read::read_cached(None, &super::io::words(&conf::get("BENCH_GATE_STATE_CMD")));
    if rc != 0 && rc != 3 {
        return None;
    }
    let lines = json::slurp(&out, "the gates").ok()?;
    Some(
        lines
            .iter()
            .filter(|g| *g.at("row") == Value::Null)
            .map(|g| (g.at("tag").text(), g.at("state").clone()))
            .collect(),
    )
}

struct Reads<'a> {
    t: i64,
    feed: &'a Value,
    later: Option<&'a [Value]>,
    active: Option<&'a [Value]>,
    done: Option<&'a [Value]>,
    verdicts: Option<&'a [Value]>,
    gates: Option<&'a HashMap<String, Value>>,
}

/// fleet-bench's JQ_LIB `rowkey`, kept only when it is a string.
fn rowkey(item: &Value) -> Option<String> {
    let row = item.at("row");
    if row.truthy() {
        return row.as_str().map(String::from);
    }
    item.at("from")
        .as_str()
        .and_then(|f| f.strip_prefix("board:"))
        .map(String::from)
}

fn null_or(v: Option<Value>) -> Value {
    v.unwrap_or(Value::Null)
}

fn links(r: &Reads) -> Result<Value, String> {
    let rows: Vec<&Value> = r
        .feed
        .at("rows")
        .items()
        .iter()
        .filter(|x| *x.at("automation") != Value::Bool(false))
        .collect();
    let mut byid: HashMap<&str, Vec<&Value>> = HashMap::new();
    for x in r.feed.at("rows").items() {
        if live(x) {
            if let Some(id) = x.at("id").as_str() {
                byid.entry(id).or_default().push(x);
            }
        }
    }
    let orphans = orphans(r, &rows, &byid);
    let blocked = r.verdicts.map(|v| blocked(r.t, v, &rows));
    let (urgent, boards) = match r.gates {
        Some(g) => {
            let (u, b) = urgent(r.t, g, &rows)?;
            (Some(u), Some(b))
        }
        None => (None, None),
    };
    Ok(Value::obj(vec![
        ("orphans", null_or(orphans)),
        ("blocked", null_or(blocked)),
        ("urgent", null_or(urgent)),
        ("urgent_boards", null_or(boards)),
        ("done_old", done_old(r.feed)),
    ]))
}

fn orphans(r: &Reads, rows: &[&Value], byid: &HashMap<&str, Vec<&Value>>) -> Option<Value> {
    let (done, active, later) = (r.done?, r.active?, r.later?);
    let worked: HashSet<String> = active.iter().filter_map(rowkey).collect();
    let mut out = Vec::new();
    for x in rows {
        let parent = x.at("parent");
        if *x.at("id") != Value::Null
            && live(x)
            && *parent != Value::Null
            && parent.as_str().is_none_or(|p| !byid.contains_key(p))
            && !later.contains(parent)
        {
            out.push(Value::obj(vec![
                ("project", x.at("project").clone()),
                ("id", x.at("id").clone()),
                (
                    "why",
                    Value::Str(format!("its parent {} is closed", parent.text())),
                ),
            ]));
        }
    }
    for d in done {
        let merged = d.at("merged");
        if !merged.truthy() || merged.as_str() == Some("") {
            continue;
        }
        let Some(s) = subject(&named(d)) else {
            continue;
        };
        let own = rowkey(d);
        for o in byid.get(s.as_str()).into_iter().flatten() {
            let key = format!("{}:{s}", o.at("project").text());
            if *o.at("automation") != Value::Bool(false)
                && o.at("type").as_str() != Some("epic")
                && own.as_deref() != Some(key.as_str())
                && !worked.contains(&key)
            {
                out.push(Value::obj(vec![
                    ("project", o.at("project").clone()),
                    ("id", Value::Str(s.clone())),
                    (
                        "why",
                        Value::Str(format!("{} landed it", d.at("slug").text())),
                    ),
                ]));
            }
        }
    }
    let groups = json::group_by(out, |o| {
        Value::Arr(vec![o.at("project").clone(), o.at("id").clone()])
    });
    Some(Value::Arr(
        groups
            .into_iter()
            .filter_map(|g| g.into_iter().next())
            .collect(),
    ))
}

/// The text an item's subject is read from: its title, else its task's first line.
fn named(d: &Value) -> String {
    match d.at("title").as_str() {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => d
            .at("task")
            .as_str()
            .unwrap_or("")
            .split('\n')
            .next()
            .unwrap_or("")
            .to_string(),
    }
}

/// agent-queue named_row's subject: the first word when it is a row id not followed by a phase
/// (`ar-12 P3:`), or the one id in brackets that ends the text; lowercase, and none when the two
/// name different rows or neither is there.
pub fn subject(s: &str) -> Option<String> {
    let mut found: Vec<String> = [first_id(s), bracket_id(s)]
        .into_iter()
        .flatten()
        .map(|x| x.to_ascii_lowercase())
        .collect();
    found.sort();
    found.dedup();
    (found.len() == 1).then(|| found.remove(0))
}

/// `^\s*(?<i>[a-z]{2,4}-[0-9]+)(?!\s+p[0-9]+:)([:\s]|$)`, case blind.
fn first_id(s: &str) -> Option<&str> {
    let rest = s.trim_start();
    let letters = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
    if !(2..=4).contains(&letters) || rest.as_bytes().get(letters) != Some(&b'-') {
        return None;
    }
    let digits = rest[letters + 1..]
        .bytes()
        .take_while(u8::is_ascii_digit)
        .count();
    if digits == 0 {
        return None;
    }
    let end = letters + 1 + digits;
    let after = &rest[end..];
    let spaced = after.trim_start();
    if spaced.len() < after.len() {
        let b = spaced.as_bytes();
        let n = b[1.min(b.len())..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count();
        if matches!(b.first(), Some(b'p' | b'P')) && n > 0 && b.get(1 + n) == Some(&b':') {
            return None;
        }
    }
    match after.chars().next() {
        None | Some(':') => Some(&rest[..end]),
        Some(c) if c.is_whitespace() => Some(&rest[..end]),
        _ => None,
    }
}

/// `[(\[](?<i>[a-z]{2,4}-[0-9]+)[)\]][\s.]*$`, case blind: only the last bracket group can be
/// followed by nothing but blanks and dots.
fn bracket_id(s: &str) -> Option<&str> {
    let t = s.trim_end_matches(|c: char| c.is_whitespace() || c == '.');
    let inner = t.strip_suffix([')', ']'])?;
    let b = inner.as_bytes();
    let digits = b.iter().rev().take_while(|c| c.is_ascii_digit()).count();
    let dash = b.len().checked_sub(digits + 1)?;
    if digits == 0 || b[dash] != b'-' {
        return None;
    }
    let letters = b[..dash]
        .iter()
        .rev()
        .take_while(|c| c.is_ascii_alphabetic())
        .count();
    let open = dash.checked_sub(letters + 1)?;
    ((2..=4).contains(&letters) && matches!(b[open], b'(' | b'[')).then(|| &inner[open + 1..])
}

fn blocked(t: i64, verdicts: &[Value], rows: &[&Value]) -> Value {
    let mut by: HashMap<String, &Value> = HashMap::new();
    for v in verdicts {
        if v.at("owner").as_str() == Some("agent") && *v.at("plan") == Value::Bool(true) {
            by.insert(
                format!("{}\t{}", v.at("project").text(), v.at("key").text()),
                v,
            );
        }
    }
    Value::Arr(
        rows.iter()
            .filter(|x| {
                x.at("owner").as_str() == Some("agent")
                    && x.at("state").as_str() == Some("open")
                    && *x.at("id") != Value::Null
            })
            .filter_map(|x| {
                let v = by.get(&format!(
                    "{}\t{}",
                    x.at("project").text(),
                    x.at("id").text()
                ))?;
                let at = clock::epoch(v.at("at").as_str()?)?;
                (at < t - 86400).then(|| {
                    Value::obj(vec![
                        ("project", x.at("project").clone()),
                        ("id", x.at("id").clone()),
                        ("rule", v.at("rule").clone()),
                        ("at", v.at("at").clone()),
                    ])
                })
            })
            .collect(),
    )
}

/// A triaged #urgent agent row not yet started that no `#after/` or `#at/` gate still holds.
fn urgent_waiting(x: &Value, g: &HashMap<String, Value>) -> bool {
    let held = x.at("tags").items().iter().any(|tag| {
        tag.as_str().is_some_and(|s| {
            (s.starts_with("after/") || s.starts_with("at/"))
                && g.get(s).and_then(Value::as_str) == Some("pending")
        })
    });
    x.at("owner").as_str() == Some("agent")
        && x.at("priority").as_str() == Some("urgent")
        && *x.at("untriaged") != Value::Bool(true)
        && (x.at("state").as_str() == Some("open") || x.at("section").as_str() == Some("next"))
        && !held
}

fn day_shape(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
}

fn urgent(t: i64, g: &HashMap<String, Value>, rows: &[&Value]) -> Result<(Value, Value), String> {
    let waiting: Vec<&Value> = rows
        .iter()
        .copied()
        .filter(|x| urgent_waiting(x, g))
        .collect();
    let mut dated = Vec::new();
    for x in &waiting {
        let Some(since) = x.at("since").as_str().filter(|s| day_shape(s)) else {
            continue;
        };
        let at = clock::from_utc_iso(&format!("{since}T00:00:00Z"))?;
        dated.push(Value::obj(vec![
            ("project", x.at("project").clone()),
            ("id", x.at("id").clone()),
            ("since", x.at("since").clone()),
            ("days", Value::Num((t - at).div_euclid(86400) as f64)),
        ]));
    }
    let oldest = json::sort_by(dated, |o| Value::Num(-o.at("days").f()))
        .into_iter()
        .next()
        .unwrap_or(Value::Null);
    let boards: Vec<Value> = json::group_by(waiting, |x| x.at("project").clone())
        .into_iter()
        .map(|g| {
            Value::obj(vec![
                ("project", g[0].at("project").clone()),
                ("n", Value::Num(g.len() as f64)),
            ])
        })
        .collect();
    let boards = json::sort_by(boards, |o| Value::Num(-o.at("n").f()));
    Ok((oldest, Value::Arr(boards)))
}

fn done_old(feed: &Value) -> Value {
    let projects = feed.at("projects");
    if !projects.truthy() {
        return Value::Null;
    }
    let mut sum = 0.0;
    for p in projects.items() {
        if *p.at("automation") == Value::Bool(false) {
            continue;
        }
        match p.at("done_old").as_f64() {
            Some(n) => sum += n,
            None => return Value::Null,
        }
    }
    Value::Num(sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subject_is_the_first_word_or_the_last_bracket_id() {
        assert_eq!(subject("ar-12: fix it").as_deref(), Some("ar-12"));
        assert_eq!(subject("  AR-12 fix it").as_deref(), Some("ar-12"));
        assert_eq!(subject("ar-12").as_deref(), Some("ar-12"));
        assert_eq!(subject("fix the thing (ar-7)").as_deref(), Some("ar-7"));
        assert_eq!(subject("fix the thing [Ar-7]. ").as_deref(), Some("ar-7"));
        assert_eq!(subject("ar-7 fix (ar-7)").as_deref(), Some("ar-7"));
        // a phase of a row's plan, two rows, a word too long, a bracket not at the end
        assert_eq!(subject("ucp-2145 P3: phase"), None);
        assert_eq!(
            subject("ucp-2145  p3: phase (ar-9)").as_deref(),
            Some("ar-9")
        );
        assert_eq!(subject("ar-1 fix (ar-2)"), None);
        assert_eq!(subject("abcde-1 fix"), None);
        assert_eq!(subject("ar-1x fix"), None);
        assert_eq!(subject("fix (ar-7) later"), None);
        assert_eq!(subject("fix [abcde-7]"), None);
        assert_eq!(subject("ar-12 p3 not a phase").as_deref(), Some("ar-12"));
    }

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn the_links_name_each_row_behind_its_kpi() {
        let feed = v(r#"{"rows":[
            {"project":"p","id":"ar-1","state":"open","parent":"ar-9"},
            {"project":"p","id":"ar-2","state":"open","parent":"ar-8"},
            {"project":"p","id":"ar-3","state":"open","owner":"agent","priority":"urgent","since":"2026-12-01"},
            {"project":"q","id":"ar-4","state":"open","owner":"agent","priority":"urgent","since":"2026-12-10","tags":["after/ar-1"]},
            {"project":"q","id":"ar-5","state":"open","owner":"agent","automation":false,"parent":"ar-7"}],
            "projects":[{"done_old":2},{"done_old":3},{"automation":false,"done_old":null}]}"#);
        let later = [v(r#""ar-8""#)];
        let done = [
            v(r#"{"slug":"s1","merged":"x#1","title":"ar-3: fix","row":"p:ar-9"}"#),
            v(r#"{"slug":"s2","merged":"","title":"ar-1: fix"}"#),
        ];
        let verdicts = [v(
            r#"{"owner":"agent","plan":true,"project":"p","key":"ar-3","rule":"split","at":"2026-12-01T00:00:00Z"}"#,
        )];
        let gates: HashMap<String, Value> = [("after/ar-1".to_string(), v(r#""pending""#))].into();
        let t = clock::from_utc_iso("2026-12-21T00:00:00Z").unwrap();
        let out = links(&Reads {
            t,
            feed: &feed,
            later: Some(&later),
            active: Some(&[]),
            done: Some(&done),
            verdicts: Some(&verdicts),
            gates: Some(&gates),
        })
        .unwrap();
        assert_eq!(
            out.to_json(),
            r#"{"orphans":[{"project":"p","id":"ar-1","why":"its parent ar-9 is closed"},{"project":"p","id":"ar-3","why":"s1 landed it"}],"blocked":[{"project":"p","id":"ar-3","rule":"split","at":"2026-12-01T00:00:00Z"}],"urgent":{"project":"p","id":"ar-3","since":"2026-12-01","days":20},"urgent_boards":[{"project":"p","n":1}],"done_old":5}"#
        );
        // a source that cannot be read leaves its field null
        let out = links(&Reads {
            t,
            feed: &feed,
            later: None,
            active: Some(&[]),
            done: Some(&done),
            verdicts: None,
            gates: None,
        })
        .unwrap();
        assert_eq!(
            out.to_json(),
            r#"{"orphans":null,"blocked":null,"urgent":null,"urgent_boards":null,"done_old":5}"#
        );
    }
}
