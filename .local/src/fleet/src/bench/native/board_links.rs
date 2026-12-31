//! The rows behind the board chain KPIs (orphan_request_rows, next_up_blocked, done_inline_old):
//! one object, a field null when its source cannot be read; none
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
//! - done_old: closed rows past the Done window the next sweep rolls off (notes-cli
//!   project_sweep::swept_day).

use super::conf;
use super::io::Cache;
use crate::bench::chain::rowkey;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::collections::{HashMap, HashSet};

/// The object as one compact JSON line, or None when the board feed cannot be read.
pub fn read(t: i64, cache: &Cache) -> Option<String> {
    links_value(t, cache).map(|v| v.to_json() + "\n")
}

/// The object `read` prints.
pub fn links_value(t: i64, cache: &Cache) -> Option<Value> {
    let feed = feed(cache)?;
    let later = later(&feed, cache);
    let slurp = |argv: Vec<String>| -> Option<Vec<Value>> {
        let (rc, out) = cache.read(&argv);
        (rc == 0)
            .then(|| json::slurp(&out, "a read").ok())
            .flatten()
    };
    let active = slurp(super::io::words(&conf::get("BENCH_ITEMS_CMD")));
    let days: i64 = conf::get("CHAIN_DAYS").trim().parse().ok()?;
    let mut done_argv = super::io::words(&conf::get("BENCH_DONE_ITEMS_CMD"));
    done_argv.extend(["--since".into(), clock::local_day(t - (days + 1) * 86400)]);
    let done = slurp(done_argv);
    let verdicts = slurp(super::io::words(&conf::get("BENCH_VERDICTS_CMD")));
    Some(links(&Reads {
        t,
        feed: &feed,
        later: later.as_deref(),
        active: active.as_deref(),
        done: done.as_deref(),
        verdicts: verdicts.as_deref(),
    }))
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

struct Reads<'a> {
    t: i64,
    feed: &'a Value,
    later: Option<&'a [Value]>,
    active: Option<&'a [Value]>,
    done: Option<&'a [Value]>,
    verdicts: Option<&'a [Value]>,
}

fn null_or(v: Option<Value>) -> Value {
    v.unwrap_or(Value::Null)
}

fn links(r: &Reads) -> Value {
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
    Value::obj(vec![
        ("orphans", null_or(orphans)),
        ("blocked", null_or(blocked)),
        ("done_old", done_old(r.feed)),
    ])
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
                && !agent_core::rows::is_epic(o.at("type").as_str())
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
            {"project":"p","id":"ar-3","state":"open","owner":"agent"},
            {"project":"q","id":"ar-4","state":"open","owner":"agent"},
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
        let t = clock::from_utc_iso("2026-12-21T00:00:00Z").unwrap();
        let out = links(&Reads {
            t,
            feed: &feed,
            later: Some(&later),
            active: Some(&[]),
            done: Some(&done),
            verdicts: Some(&verdicts),
        });
        assert_eq!(
            out.to_json(),
            r#"{"orphans":[{"project":"p","id":"ar-1","why":"its parent ar-9 is closed"},{"project":"p","id":"ar-3","why":"s1 landed it"}],"blocked":[{"project":"p","id":"ar-3","rule":"split","at":"2026-12-01T00:00:00Z"}],"done_old":5}"#
        );
        // a source that cannot be read leaves its field null
        let out = links(&Reads {
            t,
            feed: &feed,
            later: None,
            active: Some(&[]),
            done: Some(&done),
            verdicts: None,
        });
        assert_eq!(
            out.to_json(),
            r#"{"orphans":null,"blocked":null,"done_old":5}"#
        );
    }
}
