//! fleet-bench's lead time (`fleet-bench store lead-queries`, `lead-time-json` and
//! `lead-untrusted`): request to live for the items the human asked for, over what chain.sh's
//! `lead_time_json` gathers (the done items, the release graph `hub releases --json` prints and
//! each project's `release-state released` lines), and the gate that holds the KPI at `?` while
//! a ledger KPI it rests on is under its bound. The field rules are documented at
//! `lead_time_json` in chain.sh. Each reads the way the jq it replaced did: a value jq's `.key`
//! refuses (a string, a number) fails the op, `//` takes null and false alike, and a number
//! prints as `json::num` writes it (a -0 as 0).

use crate::clock;
use crate::json::{cmp, Value};
use std::collections::HashMap;
use std::path::Path;

/// jq's `.key`: the value, null for a missing key or a null, an error for any other non-object.
pub(super) fn index<'a>(v: &'a Value, key: &str) -> Result<&'a Value, String> {
    match v {
        Value::Obj(_) | Value::Null => Ok(v.at(key)),
        _ => Err(format!("cannot index {} with \"{key}\"", v.to_json())),
    }
}

/// jq's `ep` (fleet-bench's JQ_LIB, a queue time): null or "" is no time, a string its epoch (none
/// when it is not a date), anything else an error.
fn ep(v: &Value) -> Result<Option<i64>, String> {
    match v {
        Value::Null => Ok(None),
        Value::Str(s) if s.is_empty() => Ok(None),
        Value::Str(s) => Ok(clock::iso_epoch(s)),
        _ => Err(format!("{} is not a time", v.to_json())),
    }
}

/// `.[]`: the items of an array or the values of an object; an error for anything else.
pub(super) fn each(v: &Value) -> Result<Vec<&Value>, String> {
    match v {
        Value::Arr(a) => Ok(a.iter().collect()),
        Value::Obj(kv) => Ok(kv.iter().map(|(_, v)| v).collect()),
        _ => Err(format!("cannot iterate over {}", v.to_json())),
    }
}

/// `.[]?`: `each`, and nothing for a value that is neither.
fn each_or_none(v: &Value) -> Vec<&Value> {
    each(v).unwrap_or_default()
}

/// A done item the human asked for and that has merge proof: queue.sh's `from` and `merged`.
struct Done<'a> {
    project: &'a Value,
    merged: &'a str,
    queued: &'a Value,
    finished: &'a Value,
}

/// The items with `from: human` and a `merged`; the rest are not a request's lead time.
fn done_items(items: &[Value]) -> Result<Vec<Done<'_>>, String> {
    let mut out = Vec::new();
    for v in items {
        let merged = index(v, "merged")?;
        if index(v, "from")?.as_str() != Some("human") || !merged.truthy() {
            continue;
        }
        match merged {
            Value::Str(s) if s.is_empty() => {}
            Value::Str(s) => out.push(Done {
                project: v.at("project"),
                merged: s,
                queued: v.at("queued"),
                finished: v.at("finished"),
            }),
            other => return Err(format!("merged {} is not text", other.to_json())),
        }
    }
    Ok(out)
}

/// The commits an item merged: its `merged` text split on runs of spaces.
fn shas(merged: &str) -> impl Iterator<Item = &str> {
    merged.split(' ').filter(|s| !s.is_empty())
}

/// jq's `from_entries` key: a string; jq 1.8 refuses any other value as an object key.
pub(super) fn entry_key(v: &Value) -> Result<String, String> {
    match v {
        Value::Str(s) => Ok(s.clone()),
        other => Err(format!("cannot use {} as an object key", other.to_json())),
    }
}

/// What the release graph says: the projects that have a release row, and for each project each
/// tag's first recorded deploy (null when none is).
struct Graph {
    rel: Vec<Value>,
    deployed: HashMap<String, HashMap<String, Value>>,
}

/// The graph's projects and deploys. A snapshot with no rows and an error did not read, and is an
/// error here, as hub's own `rows`/`errors` pair says; so is anything but one value.
fn graph(vals: &[Value]) -> Result<Graph, String> {
    let [g] = vals else {
        return Err("the release graph is not one JSON value".into());
    };
    let (rows, errors) = (index(g, "rows")?, index(g, "errors")?);
    if rows.len() == 0.0 && errors.len() > 0.0 {
        return Err("the release graph did not read".into());
    }
    let mut rel = Vec::new();
    for r in each(rows)? {
        rel.push(index(r, "project")?.clone());
    }
    rel.sort_by(cmp);
    rel.dedup();
    let mut deployed = HashMap::new();
    for app in each_or_none(g.at("apps")) {
        let mut tags = HashMap::new();
        for h in each_or_none(index(app, "history")?) {
            let mut at = Vec::new();
            for r in each_or_none(index(h, "reached")?) {
                at.push(index(r, "at")?.clone());
            }
            at.retain(|a| !matches!(a, Value::Null));
            let first = at.into_iter().min_by(cmp).unwrap_or(Value::Null);
            tags.insert(entry_key(index(h, "tag")?)?, first);
        }
        deployed.insert(entry_key(index(app, "project")?)?, tags);
    }
    Ok(Graph { rel, deployed })
}

/// One line per project that has a release row and a done item: the project, then each commit
/// its items merged, for `release-state released <project> <sha>...`. Projects sort as jq's
/// `unique` does; a project that is not text has none.
pub fn queries(items: &[Value], graph_vals: &[Value]) -> Result<Vec<String>, String> {
    let (done, g) = (done_items(items)?, graph(graph_vals)?);
    let mut projects: Vec<&str> = (done.iter())
        .filter_map(|d| d.project.as_str())
        .filter(|p| g.rel.iter().any(|r| r.as_str() == Some(p)))
        .collect();
    projects.sort_unstable();
    projects.dedup();
    Ok(projects
        .into_iter()
        .map(|p| {
            let all = done.iter().filter(|d| d.project.as_str() == Some(p));
            let mut line = vec![p];
            line.extend(all.flat_map(|d| shas(d.merged)));
            line.join(" ")
        })
        .collect())
}

/// Each project's `release-state released` output in `dir`, one file a project in file-name
/// order: its records, `{sha, tag, at}` with an `error` when the commit is not in the checkout.
/// A file that is not JSON throughout is a project that read nothing, as its `jq -sc .` was.
pub fn released(dir: &Path) -> Result<Vec<Value>, String> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    files.sort();
    Ok(files
        .iter()
        .filter_map(|f| super::board::values(f).ok())
        .flatten()
        .collect())
}

/// The record each commit has: `INDEX(.sha)` over the records that name one, the last of a repeat.
fn by_sha(recs: &[Value]) -> Result<HashMap<String, &Value>, String> {
    let mut m = HashMap::new();
    for r in recs {
        let sha = index(r, "sha")?;
        if sha.truthy() {
            m.insert(sha.text(), r);
        }
    }
    Ok(m)
}

#[derive(PartialEq, Clone, Copy)]
enum Kind {
    AtMerge,
    InRelease,
    Unreleased,
    Unknown,
}

/// An item's lead: how it went live and when (a number when it did).
struct Lead {
    kind: Kind,
    at: Option<f64>,
    q: Option<i64>,
}

/// The first deploy of the record's tag in `project`, else the tag's own time (`$d[$p][.tag] // .at`).
fn live_at(rec: &Value, project: &Value, g: &Graph) -> Value {
    let first = (project.as_str().and_then(|p| g.deployed.get(p)))
        .zip(rec.at("tag").as_str())
        .and_then(|(tags, tag)| tags.get(tag));
    match first {
        Some(v) if v.truthy() => v.clone(),
        _ => rec.at("at").clone(),
    }
}

/// How one item went live: at its merge in a project with no release row, else by its commits'
/// tags (unknown when the checkout lacks one, unreleased when one has no tag yet).
fn lead_of(d: &Done, g: &Graph, tags: &HashMap<String, &Value>) -> Result<Lead, String> {
    let q = ep(d.queued)?;
    let recs: Vec<Option<&&Value>> = shas(d.merged).map(|s| tags.get(s)).collect();
    let lead = |kind, at| Lead { kind, at, q };
    if !g.rel.iter().any(|r| r == d.project) {
        return Ok(lead(Kind::AtMerge, ep(d.finished)?.map(|e| e as f64)));
    }
    let unknown = |r: &Option<&&Value>| match r {
        None => Ok(true),
        Some(r) => index(r, "error").map(|e| !matches!(e, Value::Null)),
    };
    for r in &recs {
        if unknown(r)? {
            return Ok(lead(Kind::Unknown, None));
        }
    }
    if recs
        .iter()
        .flatten()
        .any(|r| matches!(r.at("at"), Value::Null))
    {
        return Ok(lead(Kind::Unreleased, None));
    }
    let at = (recs.iter().flatten())
        .map(|r| live_at(r, d.project, g))
        .max_by(cmp);
    Ok(lead(Kind::InRelease, at.and_then(|a| a.as_f64())))
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// jq's `median` of numbers: the middle one, or the mean of the middle two; null for none.
fn median(xs: &[f64]) -> Value {
    let mut s = xs.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    let n = s.len();
    match n {
        0 => Value::Null,
        _ if n % 2 == 1 => Value::Num(round1(s[n / 2])),
        _ => Value::Num(round1((s[n / 2 - 1] + s[n / 2]) / 2.0)),
    }
}

/// The window the lead time reads: `t` now, and `days` back from it for the hours and the p50.
pub struct Window {
    pub t: i64,
    pub days: i64,
}

/// {hours, p50, at_merge, in_release, unreleased, unknown} over the done items, the release
/// graph and the release-state records.
pub fn lead_time(
    items: &[Value],
    graph_vals: &[Value],
    recs: &[Value],
    w: &Window,
) -> Result<Value, String> {
    let (done, g, tags) = (done_items(items)?, graph(graph_vals)?, by_sha(recs)?);
    let leads: Vec<Lead> = (done.iter())
        .map(|d| lead_of(d, &g, &tags))
        .collect::<Result<_, _>>()?;
    let since = (w.t - w.days * 86_400) as f64;
    let live: Vec<(&Lead, f64)> = (leads.iter())
        .filter_map(|l| Some((l, l.at?, l.q?)))
        .filter(|(_, at, _)| *at > since && *at <= w.t as f64)
        .map(|(l, at, q)| (l, round1((at - q as f64) / 3600.0)))
        .collect();
    let live_n = |k| live.iter().filter(|(l, _)| l.kind == k).count() as f64;
    let n = |k| leads.iter().filter(|l| l.kind == k).count() as f64;
    let hours: Vec<f64> = live.iter().map(|(_, h)| *h).collect();
    let field = |k: &str, v: Value| (k.to_string(), v);
    Ok(Value::Obj(vec![
        field(
            "hours",
            Value::Arr(hours.iter().map(|h| Value::Num(*h)).collect()),
        ),
        field("p50", median(&hours)),
        field("at_merge", Value::Num(live_n(Kind::AtMerge))),
        field("in_release", Value::Num(live_n(Kind::InRelease))),
        field("unreleased", Value::Num(n(Kind::Unreleased))),
        field("unknown", Value::Num(n(Kind::Unknown))),
    ]))
}

/// The last `<key>=` value in a `key=value` text (sed's `s/^key=//p` then `tail -1`).
fn last_value<'a>(text: &'a str, k: &str) -> Option<&'a str> {
    let prefix = format!("{k}=");
    text.split('\n')
        .filter_map(|l| l.strip_prefix(&prefix))
        .next_back()
}

/// awk's `x + 0`: the number the text starts with, 0 for none.
fn awk_num(s: &str) -> f64 {
    let b = s.trim_start().as_bytes();
    let digits = |i: usize| b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut end = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let int = digits(end);
    end += int;
    let frac = if b.get(end) == Some(&b'.') {
        digits(end + 1)
    } else {
        0
    };
    if int + frac == 0 {
        return 0.0;
    }
    end += if b.get(end) == Some(&b'.') {
        1 + frac
    } else {
        0
    };
    if matches!(b.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(b.get(end + 1), Some(b'+' | b'-')));
        let exp = digits(end + 1 + sign);
        end += if exp > 0 { 1 + sign + exp } else { 0 };
    }
    let text = std::str::from_utf8(&b[..end]).unwrap_or("0");
    text.parse().unwrap_or(0.0)
}

/// One `<kpi> <value> (min <bound>)` line for each KPI in `trust` that is unread, has no min in
/// `bars`, or sits under it; none when all hold. `kv` is the chain's `key=value` lines and `bars`
/// kpi-thresholds'. A share over nothing (`-`) holds: it misses no merge.
pub fn untrusted(kv: &str, bars: &str, trust: &str) -> Vec<String> {
    let mut out = Vec::new();
    for k in trust.split_whitespace() {
        let v = last_value(kv, k).unwrap_or("");
        if v == "-" {
            continue;
        }
        shown_line(
            k,
            v,
            last_value(bars, &format!("{k}_min")).unwrap_or(""),
            &mut out,
        );
    }
    out
}

/// Adds `k`'s line to `out` when `v` is not a number of at least `min`.
fn shown_line(k: &str, v: &str, min: &str, out: &mut Vec<String>) {
    let shown = if v.is_empty() { "?" } else { v };
    let number = !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit() || c == b'.');
    if min.is_empty() {
        out.push(format!("{k} {shown} (no min)"));
    } else if !(number && awk_num(v) >= awk_num(min)) {
        out.push(format!("{k} {shown} (min {min})"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    fn vals(texts: &[&str]) -> Vec<Value> {
        texts.iter().map(|t| parse(t).expect(t)).collect()
    }

    const T: i64 = 1_765_000_000;

    /// An epoch as the queue writes a time.
    fn z(t: i64) -> String {
        clock::utc_z(t)
    }

    fn item(project: &str, merged: &str, queued: i64, finished: i64) -> String {
        format!(
            r#"{{"from":"human","project":"{project}","merged":"{merged}","queued":"{}","finished":"{}"}}"#,
            z(queued),
            z(finished)
        )
    }

    fn graph_of(project: &str) -> String {
        format!(r#"{{"rows":[{{"project":"{project}"}}],"apps":[],"errors":[]}}"#)
    }

    #[test]
    fn a_project_with_no_release_row_is_live_at_its_merge() {
        let items = vals(&[
            &item("tools", "aaa", T - 3 * 86_400, T - 3600),
            // too old: finished before the window
            &item("tools", "bbb", T - 20 * 86_400, T - 10 * 86_400),
            r#"{"from":"agent","project":"tools","merged":"ccc"}"#,
            r#"{"from":"human","project":"tools","merged":""}"#,
        ]);
        let g = vals(&[&graph_of("web")]);
        let w = Window { t: T, days: 7 };
        let v = lead_time(&items, &g, &[], &w).unwrap();
        assert_eq!(
            v.to_json(),
            r#"{"hours":[71],"p50":71,"at_merge":1,"in_release":0,"unreleased":0,"unknown":0}"#
        );
    }

    #[test]
    fn a_release_project_is_live_at_its_first_deploy_else_its_tag() {
        let items = vals(&[
            &item("web", "c1 c2", T - 5 * 86_400, T),
            &item("web", "c3", T - 4 * 86_400, T),
            &item("web", "c4", T - 4 * 86_400, T),
            &item("web", "c5", T - 4 * 86_400, T),
        ]);
        let g = vals(&[&format!(
            r#"{{"rows":[{{"project":"web"}}],"errors":[],"apps":[{{"project":"web","history":[
                {{"tag":"v1","reached":[{{"at":{}}},{{"at":{}}},{{"at":null}}]}},{{"tag":"v2","reached":[]}}]}}]}}"#,
            T - 86_400,
            T - 2 * 86_400
        )]);
        let recs = vals(&[
            &format!(r#"{{"sha":"c1","tag":"v1","at":{}}}"#, T - 3 * 86_400),
            &format!(r#"{{"sha":"c2","tag":"v1","at":{}}}"#, T - 3 * 86_400),
            &format!(r#"{{"sha":"c3","tag":"v2","at":{}}}"#, T - 3600),
            r#"{"sha":"c4","tag":null,"at":null}"#,
            r#"{"sha":"c5","tag":null,"at":null,"error":"not in the checkout"}"#,
        ]);
        let w = Window { t: T, days: 7 };
        let v = lead_time(&items, &g, &recs, &w).unwrap();
        // c1 c2: the first deploy 2 days ago, 3 days after the request; c3: its tag, 1h ago
        assert_eq!(
            v.to_json(),
            r#"{"hours":[72,95],"p50":83.5,"at_merge":0,"in_release":2,"unreleased":1,"unknown":1}"#
        );
        assert_eq!(
            queries(&items, &g).unwrap(),
            vec!["web c1 c2 c3 c4 c5".to_string()]
        );
    }

    #[test]
    fn a_graph_that_did_not_read_is_an_error() {
        let items = vals(&[&item("web", "c1", T - 100, T)]);
        let w = Window { t: T, days: 7 };
        for bad in [
            r#"{"rows":[],"apps":[],"errors":["no snapshot yet"]}"#,
            r#"{"apps":[]}"#,
            "[]",
            "null",
        ] {
            let g = vals(&[bad]);
            assert!(lead_time(&items, &g, &[], &w).is_err(), "{bad}");
            assert!(queries(&items, &g).is_err(), "{bad}");
        }
        assert!(lead_time(&items, &[], &[], &w).is_err(), "no graph at all");
        let ok = vals(&[r#"{"rows":[],"apps":[],"errors":[]}"#]);
        assert!(lead_time(&items, &ok, &[], &w).is_ok(), "no rows, no error");
        assert!(
            lead_time(&vals(&["1"]), &ok, &[], &w).is_err(),
            "an item that is a number"
        );
    }

    #[test]
    fn the_median_is_the_middle_or_the_mean_of_the_middle_two() {
        assert_eq!(median(&[]).to_json(), "null");
        assert_eq!(median(&[3.0, 1.0, 2.0]).to_json(), "2");
        assert_eq!(median(&[1.0, 2.0, 4.0, 3.0]).to_json(), "2.5");
        assert_eq!(median(&[1.0, 2.0]).to_json(), "1.5");
    }

    #[test]
    fn released_reads_each_projects_file_and_skips_one_that_is_not_json() {
        let s = crate::test_util::Scratch::new("lead-released");
        crate::test_util::write(&s.0.join("0001"), "{\"sha\":\"a\"}\n{\"sha\":\"b\"}\n");
        crate::test_util::write(&s.0.join("0002"), "{\"sha\":\n");
        crate::test_util::write(&s.0.join("0003"), "");
        crate::test_util::write(&s.0.join("0004"), "{\"sha\":\"c\"}\n");
        let r = released(&s.0).unwrap();
        let shas: Vec<_> = r.iter().map(|v| v.at("sha").text()).collect();
        assert_eq!(shas, ["a", "b", "c"]);
        assert!(released(&s.0.join("none")).is_err());
    }

    #[test]
    fn trust_names_each_kpi_unread_without_a_bound_or_under_it() {
        let bars = "ledger_coverage_min=0.95\nepic_linked_share_min=0.8\nother_min=1\n";
        let run = |kv: &str, trust: &str| untrusted(kv, bars, trust);
        let both = "ledger_coverage epic_linked_share";
        assert!(run("ledger_coverage=0.95\nepic_linked_share=1\n", both).is_empty());
        assert_eq!(
            run("ledger_coverage=0.667\nepic_linked_share=0.9\n", both),
            ["ledger_coverage 0.667 (min 0.95)"]
        );
        // unread reads ?, a share over nothing holds, a non-number is under any bound
        assert_eq!(
            run("epic_linked_share=?\nledger_coverage=-\n", both),
            ["epic_linked_share ? (min 0.8)"]
        );
        assert_eq!(run("", "ledger_coverage"), ["ledger_coverage ? (min 0.95)"]);
        assert_eq!(run("x=1\n", "x"), ["x 1 (no min)"]);
        assert_eq!(run("x=\n", "x"), ["x ? (no min)"]);
        // the last of a repeated key wins; no trust KPIs trust nothing to check
        assert!(run(
            "ledger_coverage=0.1\nledger_coverage=1\n",
            "ledger_coverage"
        )
        .is_empty());
        assert!(run("ledger_coverage=0", "").is_empty());
        // 1.2.3 reads as 1.2 in awk, so it holds against a min of 1
        assert!(run("other=1.2.3\n", "other").is_empty());
        assert_eq!(run("other=0.5\n", "other"), ["other 0.5 (min 1)"]);
    }

    #[test]
    fn awk_reads_the_number_a_text_starts_with() {
        for (s, want) in [
            ("0.95", 0.95),
            ("1", 1.0),
            ("1.2.3", 1.2),
            (".5", 0.5),
            ("-3x", -3.0),
            ("1e2", 100.0),
            ("1e", 1.0),
            ("abc", 0.0),
            (".", 0.0),
            ("", 0.0),
        ] {
            assert_eq!(awk_num(s), want, "{s:?}");
        }
    }
}
