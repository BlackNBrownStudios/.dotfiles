//! The views over the state document `tick` writes (driver/write.rs): `explain`, the
//! close view, the bare list, the lease holder's row a worker's `close --self` reads, and the
//! document a worker is pushed. Each reads the document once through crate::json, whose key
//! order and number text are the jq outputs these replaced, and returns what it prints with its
//! exit code; verbs.rs prints it. The close verdict on each row is close.rs.

use super::ledger::{names, past_server};
use crate::clock;
use crate::json::{self, Value};
use std::path::Path;

/// What a view prints: its stdout lines, its stderr lines and its exit code.
#[derive(Debug, Default, PartialEq)]
pub struct Shown {
    pub out: Vec<String>,
    pub err: Vec<String>,
    pub code: i32,
}

impl Shown {
    fn fail(code: i32, err: String) -> Shown {
        Shown {
            err: vec![err],
            code,
            ..Shown::default()
        }
    }

    /// One line on stdout and exit 1: holder_row's answer when it has no row to give.
    fn said(line: String) -> Shown {
        Shown {
            out: vec![line],
            code: 1,
            ..Shown::default()
        }
    }

    fn printed(out: Vec<String>) -> Shown {
        Shown {
            out,
            ..Shown::default()
        }
    }
}

/// The document at a path: unreadable, not JSON, or read.
enum Doc {
    Unread,
    NotJson,
    Read(Value),
}

fn read_doc(f: &Path) -> Doc {
    match std::fs::read_to_string(f) {
        Err(_) => Doc::Unread,
        Ok(text) => json::parse(&text).map_or(Doc::NotJson, Doc::Read),
    }
}

/// `now - (.generated_epoch // 0)` in whole seconds.
fn doc_age(doc: &Value, now: i64) -> i64 {
    now - doc.at("generated_epoch").f() as i64
}

fn no_doc(f: &Path) -> String {
    format!("fleet-sessions: no state document at {}", f.display())
}

fn not_doc(f: &Path) -> String {
    format!("fleet-sessions: {} is not a state document", f.display())
}

pub(super) fn str_val(s: &str) -> Value {
    Value::Str(s.into())
}

/// explain's `hrs`: minutes under an hour as written, an hour or more rounded to hours.
fn hours_text(v: &Value) -> String {
    match v.as_f64() {
        Some(0.0) => "0m".into(),
        Some(n) if n >= 60.0 => format!("{}h", json::num((n / 60.0 + 0.5).floor())),
        _ if matches!(v, Value::Null) => "0m".into(),
        _ => format!("{}m", v.text()),
    }
}

/// One `key value` line, the key padded to nine columns.
fn field_line(key: &str, v: &str) -> String {
    format!("{key:<9}{v}")
}

/// explain <who>: one session as the last pass saw it. Exit 2 for no `who` or no match, 1 for
/// no document.
pub fn explain(f: &Path, who: &str, now: i64) -> Shown {
    if who.is_empty() {
        let usage = "usage: fleet-sessions explain <target|session|session id>";
        return Shown::fail(2, usage.into());
    }
    if !f.is_file() {
        return Shown::fail(1, no_doc(f));
    }
    let doc = match read_doc(f) {
        Doc::Read(d) => d,
        _ => Value::Null,
    };
    match doc.at("sessions").items().iter().find(|s| names(s, who)) {
        Some(s) => Shown::printed(explain_lines(s, doc_age(&doc, now))),
        None => Shown::fail(
            2,
            format!("fleet-sessions: no session in the state document matches '{who}'"),
        ),
    }
}

fn explain_lines(s: &Value, age: i64) -> Vec<String> {
    let dash = str_val("-");
    let head = format!(
        "{}  {}  (state {}m old)",
        s.at("target").text(),
        s.at("bucket").text(),
        age.div_euclid(60)
    );
    let mut out = vec![
        head,
        field_line("task", &s.or("topic", &dash).text()),
        field_line("time", &time_line(s)),
        field_line("plan", &plan_line(s)),
        field_line("branch", &branch_line(s)),
    ];
    out.extend(pr_lines(s));
    out.push(field_line("doing", &s.or("doing", &dash).text()));
    out.push(field_line("said", &s.or("said", &dash).text()));
    out.push(field_line("why", &s.at("reason").text()));
    out.extend(critical_line(s));
    let blockers = s.at("blockers").items().iter();
    out.extend(blockers.map(|b| format!("  - {}", b.text())));
    out
}

fn time_line(s: &Value) -> String {
    let t = s.at("time");
    let h = |key: &str| hours_text(t.at(key));
    format!(
        "open {}: {} work, {} gate, {} test, {} jobs, {} you, {} parked; idle {} now; {} compactions",
        hours_text(s.at("age_min")),
        h("work_min"),
        h("gate_min"),
        h("test_min"),
        h("jobs_min"),
        h("human_min"),
        h("parked_min"),
        hours_text(s.at("idle_min")),
        s.or("compactions", &Value::Num(0.0)).text()
    )
}

fn plan_line(s: &Value) -> String {
    if s.at("phases_total").truthy() {
        let next = s.at("next_phase");
        let next = match next.truthy() {
            true => format!(", next: {}", next.text()),
            false => String::new(),
        };
        let (done, total) = (s.at("phases_done").text(), s.at("phases_total").text());
        format!("{done}/{total}{next}")
    } else if s
        .at("reason")
        .as_str()
        .is_some_and(|r| r.contains("plan file is missing"))
    {
        "plan file missing".into()
    } else {
        "no checklist".into()
    }
}

fn branch_line(s: &Value) -> String {
    let pr = s.at("pr");
    let held = match pr.as_str() {
        Some("-") => String::new(),
        _ => format!(" (PR #{})", pr.text()),
    };
    format!("{}{held}", s.at("branch").text())
}

/// The PRs line, then one line a PR: its state, and when it merged in local time.
fn pr_lines(s: &Value) -> Vec<String> {
    let prs = s.at("prs").items();
    let merged = prs
        .iter()
        .filter(|p| p.at("state").as_str() == Some("MERGED"));
    let count = format!("{} merged of {}", merged.count(), prs.len());
    let mut out = vec![field_line("PRs", &count)];
    let unknown = str_val("unknown");
    out.extend(prs.iter().map(|p| {
        let state = p.or("state", &unknown).text().to_ascii_lowercase();
        let when = p
            .at("merged_at")
            .as_str()
            .and_then(|m| clock::from_utc_iso(m).ok());
        let when = when.map_or(String::new(), |t| format!("  {}", clock::local_hm(t)));
        let (repo, number) = (p.at("repo").text(), p.at("number").text());
        format!("  {repo}#{number}  {state}{when}")
    }));
    out
}

fn critical_line(s: &Value) -> Option<String> {
    let c = s.at("critical");
    c.truthy().then(|| {
        let rows: Vec<String> = c.at("rows").items().iter().map(json::join_cell).collect();
        let (pr, place) = (s.at("pr").text(), c.at("place").text());
        let line = format!("PR #{pr} {place}, {} wait on it", rows.join(", "));
        field_line("critical", &line)
    })
}

/// close [--json]: every session but the shepherd's by its close verdict, now first, then after,
/// then keep, each oldest-quiet first. A stale document, or one without verdicts, is named on
/// stderr and still shown.
pub fn close_view(f: &Path, stale: i64, as_json: bool, now: i64) -> Shown {
    let doc = match read_doc(f) {
        Doc::Unread => {
            return Shown::fail(1, no_doc(f));
        }
        Doc::NotJson => Value::Null,
        Doc::Read(d) => d,
    };
    if !matches!(doc.at("sessions"), Value::Arr(_)) {
        return Shown::fail(1, not_doc(f));
    }
    let age = doc_age(&doc, now);
    let mut err = Vec::new();
    if age > stale {
        let old = age / 60;
        err.push(format!(
            "fleet-sessions: the state document is {old}m old: is fleet-state.timer running?"
        ));
    }
    let shepherd = |s: &&Value| {
        s.at("labels")
            .items()
            .iter()
            .any(|l| l.as_str() == Some("shepherd"))
    };
    let rows: Vec<&Value> = doc
        .at("sessions")
        .items()
        .iter()
        .filter(|s| !shepherd(s))
        .collect();
    let (bare, rows): (Vec<&Value>, Vec<&Value>) = rows
        .into_iter()
        .partition(|s| matches!(s.at("close"), Value::Null));
    if !bare.is_empty() {
        let n = bare.len();
        err.push(format!(
            "fleet-sessions: {n} session(s) carry no verdict (a document from before close)"
        ));
    }
    let rows = json::sort_by(rows, |s| {
        let idle = s.or("idle_min", &Value::Num(0.0)).f();
        Value::Arr(vec![Value::Num(verdict_rank(s)), Value::Num(-idle)])
    });
    let mut shown = match as_json {
        true => Shown::printed(rows.iter().map(|r| r.to_json()).collect()),
        false => close_table(&rows),
    };
    err.append(&mut shown.err);
    shown.err = err;
    shown
}

fn verdict_rank(s: &Value) -> f64 {
    match s.at("close").at("verdict").as_str() {
        Some("now") => 0.0,
        Some("after") => 1.0,
        Some("keep") => 2.0,
        _ => 3.0,
    }
}

/// The counts line, then a row a session aligned as `column -t` aligns it. A cell @tsv cannot
/// write ends the rows there, as jq stopped its stream, and fails the view.
fn close_table(rows: &[&Value]) -> Shown {
    let count = |v: &str| {
        let has = |r: &&&Value| r.at("close").at("verdict").as_str() == Some(v);
        rows.iter().filter(has).count()
    };
    let (now, after, keep) = (count("now"), count("after"), count("keep"));
    let mut shown = Shown::printed(vec![format!("now {now}, after {after}, keep {keep}")]);
    let mut cells = Vec::new();
    for r in rows {
        match close_cells(r) {
            Ok(c) => cells.push(c),
            Err(e) => {
                shown.err.push(format!("fleet-sessions: close: {e}"));
                shown.code = 1;
                break;
            }
        }
    }
    shown.out.extend(aligned(&cells));
    shown
}

fn close_cells(r: &Value) -> Result<Vec<String>, String> {
    let target = r.at("target");
    let target = match target.as_str() {
        Some(t) => str_val(past_lowercase_host(t)),
        None => target.clone(),
    };
    let phases = match r.at("phases_total").truthy() {
        true => {
            let (done, total) = (r.at("phases_done").text(), r.at("phases_total").text());
            format!("{done}/{total} {}%", r.at("pct").text())
        }
        false => "-".into(),
    };
    let idle = format!("{}m", r.or("idle_min", &Value::Num(0.0)).text());
    let dash = str_val("-");
    let close = r.at("close");
    let cells = [
        close.at("verdict"),
        &target,
        r.at("bucket"),
        &str_val(&phases),
        &str_val(&idle),
        r.or("eta", &dash),
        close.at("why"),
    ];
    cells.iter().map(|c| json::tsv_cell(c)).collect()
}

/// `sub("^[a-z]+/"; "")`: a target without a lowercase host prefix.
fn past_lowercase_host(t: &str) -> &str {
    match t.split_once('/') {
        Some((host, rest)) if !host.is_empty() && host.bytes().all(|b| b.is_ascii_lowercase()) => {
            rest
        }
        _ => t,
    }
}

/// util-linux `column -t -s $'\t'`: each cell but a row's last padded to its column's widest, in
/// codepoints, the cells joined by two spaces.
fn aligned(rows: &[Vec<String>]) -> Vec<String> {
    let mut widths: Vec<usize> = Vec::new();
    for row in rows {
        for (i, c) in row.iter().enumerate() {
            let n = c.chars().count();
            match widths.get_mut(i) {
                Some(w) => *w = (*w).max(n),
                None => widths.push(n),
            }
        }
    }
    let line = |row: &Vec<String>| {
        let last = row.len().saturating_sub(1);
        let cell = |(i, c): (usize, &String)| match i == last {
            true => c.clone(),
            false => format!("{c:<w$}", w = widths[i]),
        };
        row.iter()
            .enumerate()
            .map(cell)
            .collect::<Vec<_>>()
            .join("  ")
    };
    rows.iter().map(line).collect()
}

/// close --self on a worker, its first read: the lease holder's row for `sid`, compact. A
/// document not sent, stale, or without the session prints why on stdout and exits 1, the line
/// the worker's close answers with.
pub fn holder_row(f: &Path, sid: &str, stale: i64, now: i64) -> Shown {
    let Doc::Read(doc) = read_doc(f) else {
        let place = f.display();
        return Shown::said(format!(
            "after: the lease holder has sent no state to this worker yet ({place}); ask again in a minute"
        ));
    };
    let age = doc_age(&doc, now);
    if age > stale {
        let old = age / 60;
        return Shown::said(format!(
            "after: the lease holder's state is {old}m old; ask again once it is fresh"
        ));
    }
    let row = doc
        .at("sessions")
        .items()
        .iter()
        .find(|s| s.at("session_id").as_str() == Some(sid));
    match row {
        Some(r) => Shown::printed(vec![r.to_json()]),
        None => Shown::said(format!(
            "after: the lease holder has not read session {sid} yet; ask again in a minute"
        )),
    }
}

/// The document as `worker` reads it (driver/publish.rs): `written_by` names the holder, `host`
/// the worker; the worker's own rows lose their host, the holder's gain `me`.
pub fn worker_view(f: &Path, worker: &str, me: &str) -> Shown {
    let doc = match read_doc(f) {
        Doc::Read(d) => d,
        _ => Value::Null,
    };
    let Value::Arr(sessions) = doc.at("sessions").clone() else {
        return Shown::fail(1, not_doc(f));
    };
    let mut doc = doc;
    let by = doc.or("host", &str_val(me)).clone();
    doc.put("written_by", by);
    doc.put("host", str_val(worker));
    let sessions = sessions.into_iter().map(|s| seen_from(s, worker, me));
    doc.put("sessions", Value::Arr(sessions.collect()));
    Shown::printed(vec![doc.to_json()])
}

fn seen_from(mut s: Value, worker: &str, me: &str) -> Value {
    let target = s.at("target").clone();
    if matches!(target, Value::Null) {
        return s;
    }
    let host = s.at("host");
    if host.as_str() == Some(worker) {
        s.put("host", Value::Null);
        if let Some(t) = target.as_str() {
            let own = t.strip_prefix(&format!("{worker}@")).unwrap_or(t);
            s.put("target", str_val(own));
        }
    } else if matches!(host, Value::Null) {
        s.put("host", str_val(me));
        s.put("target", str_val(&format!("{me}@{}", target.text())));
    }
    s
}

/// The bare table: its age, then a group a bucket (the nightly, checkout and shared rows first,
/// then the document's bucket order, else `order`), each by target. A stale document, or none,
/// exits 1 naming `fix`; on a worker the document is the lease holder's push.
pub fn list_view(f: &Path, stale: i64, order: &str, on_worker: bool, now: i64) -> Shown {
    let fix = match on_worker {
        true => "the lease holder pushes this document each minute: ask again shortly, or check fleet-state.timer on the lease holder",
        false => "run `fleet-sessions --fresh` or check fleet-state.timer",
    };
    let place = f.display();
    let doc = match read_doc(f) {
        Doc::Unread => {
            return Shown::fail(1, format!("{}: {fix}", no_doc(f)));
        }
        Doc::NotJson => Value::Null,
        Doc::Read(d) => d,
    };
    let Some(epoch) = doc_epoch(&doc) else {
        return Shown::fail(1, format!("{}: {fix}", not_doc(f)));
    };
    let age = now - epoch;
    if age > stale {
        let old = age / 60;
        let msg = format!("fleet-sessions: the state document {place} is {old}m old: {fix}");
        return Shown::fail(1, msg);
    }
    let pushed = if on_worker {
        " (pushed by the lease holder)"
    } else {
        ""
    };
    let head = format!(
        "state document {}m old{pushed}; `fleet-sessions --fresh` runs a full pass",
        age / 60
    );
    let mut out = vec![head];
    out.extend(bucket_lines(&doc, order));
    Shown::printed(out)
}

/// `.generated_epoch` when it reads as a whole number of seconds.
fn doc_epoch(doc: &Value) -> Option<i64> {
    let e = doc.at("generated_epoch");
    let t = e.truthy().then(|| e.text())?;
    let whole = !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    whole.then(|| t.parse().ok())?
}

fn bucket_lines(doc: &Value, order: &str) -> Vec<String> {
    let vocab = doc.at("vocab").at("buckets");
    let order: Vec<Value> = match vocab.truthy() {
        true => vocab.items().to_vec(),
        // jq's `"" | split(" ")` is no bucket at all, where Rust's is one empty one.
        false if order.is_empty() => Vec::new(),
        false => order.split(' ').map(str_val).collect(),
    };
    grouped(&rows_by_bucket(doc), order)
}

/// The table `--fresh` prints: a pass's rows (collect/, their fields by number), in the bare table's
/// groups and lines.
pub fn fresh_table(rows: &str, order: &str) -> Vec<String> {
    // bucket, target, branch, pr, idle, reason, nudged, dispatch, labels
    const FIELDS: [usize; 9] = [0, 1, 4, 5, 6, 10, 9, 14, 25];
    let cells = |r: &str| {
        let f: Vec<&str> = r.split('\t').collect();
        FIELDS.map(|i| match (i, f.get(i).copied().unwrap_or_default()) {
            (9, n) => Value::Bool(n == "1"),
            (14 | 25, "") => str_val("-"),
            (_, c) => str_val(c),
        })
    };
    let rows: Vec<_> = rows.lines().map(cells).collect();
    grouped(&rows, order.split(' ').map(str_val).collect())
}

/// `rows` by bucket: the nightly, checkout and shared rows first, then `order`, each by target.
fn grouped(rows: &[[Value; 9]], order: Vec<Value>) -> Vec<String> {
    let first = ["NIGHTLY", "CHECKOUT", "SHARED"].map(str_val);
    let mut out = Vec::new();
    for b in first.iter().chain(&order) {
        let g: Vec<&[Value; 9]> = rows.iter().filter(|r| &r[0] == b).collect();
        if g.is_empty() {
            continue;
        }
        out.push(b.text());
        out.extend(
            json::sort_by(g, |r| r[1].clone())
                .into_iter()
                .map(table_line),
        );
    }
    out
}

/// close --self's answer: `<verdict>: <why>`, then the row's blockers, one a line; exit 0 only on now.
pub fn close_report(row: &Value) -> Shown {
    let close = row.at("close");
    let mut out = vec![format!(
        "{}: {}",
        close.at("verdict").text(),
        close.at("why").text()
    )];
    let blockers = row.at("blockers").items().iter();
    out.extend(blockers.map(|b| format!("blocker: {}", b.text())));
    Shown {
        out,
        code: i32::from(close.at("verdict").as_str() != Some("now")),
        ..Shown::default()
    }
}

/// A row a nightly, checkout, shared check and session: bucket, target, branch, pr, idle,
/// reason, nudged, dispatch, labels.
fn rows_by_bucket(doc: &Value) -> Vec<[Value; 9]> {
    let (dash, zero) = (str_val("-"), Value::Num(0.0));
    let mut rows = Vec::new();
    for m in doc.at("main").items() {
        let fact = m.or("fact", &str_val("NIGHTLY")).text();
        let bucket = match fact.is_empty() {
            true => Value::Null,
            false => str_val(fact.split(' ').next().unwrap_or_default()),
        };
        rows.push(flat_row(bucket, m.at("repo"), m));
    }
    for x in doc.at("shared").items() {
        rows.push(flat_row(str_val("SHARED"), x.at("test"), x));
    }
    for s in doc.at("sessions").items() {
        let labels: Vec<String> = s.at("labels").items().iter().map(json::join_cell).collect();
        let labels = match labels.is_empty() {
            true => dash.clone(),
            false => str_val(&labels.join(",")),
        };
        let at = |k: &str| s.at(k).clone();
        let idle = s.or("idle_min", &zero).clone();
        let dispatch = s.or("dispatch", &dash).clone();
        rows.push([
            at("bucket"),
            at("target"),
            at("branch"),
            at("pr"),
            idle,
            at("reason"),
            at("nudged"),
            dispatch,
            labels,
        ]);
    }
    rows
}

/// A nightly or shared-check row: no branch, pr, dispatch or labels, idle 0.
fn flat_row(bucket: Value, target: &Value, x: &Value) -> [Value; 9] {
    let d = || str_val("-");
    let (reason, nudged) = (x.at("reason").clone(), x.at("nudged").clone());
    [
        bucket,
        target.clone(),
        d(),
        d(),
        Value::Num(0.0),
        reason,
        nudged,
        d(),
        d(),
    ]
}

/// One row as the awk printf laid it out: target without its server, branch, pr, idle minutes,
/// reason, then the nudged, dispatch and labels marks.
fn table_line(r: &[Value; 9]) -> String {
    let c: Vec<String> = r[1..].iter().map(one_line).collect();
    let target = past_server(&c[0]);
    let nudged = if c[5] == "true" { "  (nudged)" } else { "" };
    let mark = |name: &str, v: &str| match v {
        "-" => String::new(),
        v => format!("  [{name}: {v}]"),
    };
    let (dispatch, labels) = (mark("dispatch", &c[6]), mark("labels", &c[7]));
    format!(
        "  {target:<44} {:<28} {:<6} {:>4}m  {}{nudged}{dispatch}{labels}",
        c[1], c[2], c[3], c[4]
    )
}

/// A cell on one line: null as nothing, a tab, newline or unit separator as a space.
fn one_line(v: &Value) -> String {
    json::join_cell(v).replace(['\t', '\n', '\x1f'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};
    use std::path::PathBuf;

    const NOW: i64 = 1_800_000_000;

    #[test]
    fn the_fresh_table_reads_a_passs_rows_as_the_bare_one_reads_the_document() {
        let row = |b: &str, t: &str, nudged: &str, labels: &str| {
            let mut f = vec!["-"; 26];
            (f[0], f[1], f[4], f[5], f[6]) = (b, t, "br", "7", "12");
            (f[9], f[10], f[25]) = (nudged, "CI red", labels);
            f.join("\t")
        };
        let rows = [
            row("WORKING", "agent/b:1", "0", "-"),
            row("NEEDS", "agent/z:1", "1", "stay"),
            row("NEEDS", "agent/a:1", "0", ""),
            row("NIGHTLY", "o/r", "0", "-"),
        ];
        let line = |t: &str, marks: &str| {
            format!(
                "  {t:<44} {:<28} {:<6} {:>4}m  CI red{marks}",
                "br", "7", "12"
            )
        };
        assert_eq!(
            fresh_table(&rows.join("\n"), "NEEDS WORKING"),
            [
                "NIGHTLY".to_string(),
                line("r", ""),
                "NEEDS".into(),
                line("a:1", ""),
                line("z:1", "  (nudged)  [labels: stay]"),
                "WORKING".into(),
                line("b:1", ""),
            ]
        );
        assert!(fresh_table("", "NEEDS").is_empty());
    }

    #[test]
    fn a_close_report_leads_with_the_verdict_and_passes_only_on_now() {
        let row = |v: &str| {
            let j = format!(
                r#"{{"close":{{"verdict":"{v}","why":"landed"}},"blockers":["1 open ask"]}}"#
            );
            close_report(&json::parse(&j).unwrap())
        };
        assert_eq!(row("now").out, ["now: landed", "blocker: 1 open ask"]);
        assert_eq!((row("now").code, row("after").code), (0, 1));
    }

    fn doc_at(s: &Scratch, body: &str) -> PathBuf {
        let f = s.0.join("state.json");
        write(&f, body);
        f
    }

    fn explain_doc(s: &Scratch) -> PathBuf {
        let body = r#"{"generated_epoch": 1799999820, "sessions": [
          {"session_id": "sid-1", "target": "agent/dotfiles-a:3", "bucket": "WORKING", "topic": "P15 views",
           "age_min": 125, "idle_min": 4, "time": {"work_min": 59, "gate_min": 0, "jobs_min": 60,
           "human_min": null, "parked_min": 30}, "compactions": 2, "phases_done": 1, "phases_total": 3,
           "next_phase": "P2 wire", "branch": "b1", "pr": "42",
           "prs": [{"repo": "o/r", "number": 42, "state": "OPEN"},
                   {"repo": "o/r", "number": 41, "state": "MERGED", "merged_at": "2026-12-17T10:00:00Z"}],
           "doing": "editing", "reason": "working", "critical": {"place": "2nd in queue", "rows": ["ar-1", "ar-2"]},
           "blockers": ["CI red"]},
          {"session_id": "sid-2", "target": "agent/other:1", "bucket": "IDLE", "pr": "-",
           "reason": "the plan file is missing here"}]}"#;
        doc_at(s, body)
    }

    #[test]
    fn explain_reads_every_line_of_the_session() {
        let s = Scratch::new("explain");
        let f = explain_doc(&s);
        let merged = clock::local_hm(clock::from_utc_iso("2026-12-17T10:00:00Z").unwrap());
        let want = [
            "agent/dotfiles-a:3  WORKING  (state 3m old)".to_string(),
            "task     P15 views".into(),
            "time     open 2h: 59m work, 0m gate, 0m test, 1h jobs, 0m you, 30m parked; idle 4m now; 2 compactions".into(),
            "plan     1/3, next: P2 wire".into(),
            "branch   b1 (PR #42)".into(),
            "PRs      1 merged of 2".into(),
            "  o/r#42  open".into(),
            format!("  o/r#41  merged  {merged}"),
            "doing    editing".into(),
            "said     -".into(),
            "why      working".into(),
            "critical PR #42 2nd in queue, ar-1, ar-2 wait on it".into(),
            "  - CI red".into(),
        ];
        assert_eq!(explain(&f, "sid-1", NOW), Shown::printed(want.to_vec()));
    }

    #[test]
    fn explain_finds_a_session_by_each_of_its_names_and_no_other() {
        let s = Scratch::new("explain-who");
        let f = explain_doc(&s);
        for who in ["sid-1", "agent/dotfiles-a:3", "dotfiles-a:3", "dotfiles-a"] {
            let shown = explain(&f, who, NOW);
            assert_eq!(shown.code, 0, "{who}");
            assert!(shown.out[0].starts_with("agent/dotfiles-a:3 "), "{who}");
        }
        for who in ["dotfiles", "a:3", "agent/dotfiles-a"] {
            let miss = format!("fleet-sessions: no session in the state document matches '{who}'");
            assert_eq!(explain(&f, who, NOW), Shown::fail(2, miss), "{who}");
        }
        let other = explain(&f, "other", NOW).out;
        assert_eq!(other[3], "plan     plan file missing");
        assert_eq!(
            other[4], "branch   null",
            "a missing branch reads as jq's null"
        );
        assert_eq!(other[5], "PRs      0 merged of 0");
    }

    #[test]
    fn explain_refuses_no_name_and_no_document() {
        let s = Scratch::new("explain-none");
        let usage = "usage: fleet-sessions explain <target|session|session id>";
        assert_eq!(
            explain(&s.0.join("x"), "", NOW),
            Shown::fail(2, usage.into())
        );
        let f = s.0.join("absent.json");
        let missing = format!("fleet-sessions: no state document at {}", f.display());
        assert_eq!(explain(&f, "sid-1", NOW), Shown::fail(1, missing));
    }

    #[test]
    fn hours_round_from_the_hour_and_keep_minutes_under_it() {
        let h = |s: &str| hours_text(&json::parse(s).unwrap());
        assert_eq!(
            [h("null"), h("0"), h("59"), h("60"), h("89"), h("90")],
            ["0m", "0m", "59m", "1h", "1h", "2h"]
        );
    }

    fn close_doc(s: &Scratch, epoch: i64) -> PathBuf {
        let body = format!(
            r#"{{"generated_epoch": {epoch}, "sessions": [
          {{"target": "agent/a:1", "bucket": "IDLE", "idle_min": 5, "close": {{"verdict": "keep", "why": "open PR"}}}},
          {{"target": "agent/bb:1", "bucket": "DONE", "idle_min": 10, "phases_done": 2, "phases_total": 2, "pct": 100,
            "eta": "now", "close": {{"verdict": "now", "why": "landed"}}}},
          {{"target": "agent/c:1", "bucket": "DONE", "idle_min": 30, "close": {{"verdict": "now", "why": "landed too"}}}},
          {{"target": "agent/d:1", "labels": ["shepherd"], "close": {{"verdict": "now", "why": "the shepherd"}}}},
          {{"target": "agent/e:1", "bucket": "WORKING"}},
          {{"target": "Agent/f:1", "bucket": "WORKING", "idle_min": 1, "close": {{"verdict": "after", "why": "phase open"}}}}]}}"#
        );
        doc_at(s, &body)
    }

    #[test]
    fn close_view_orders_by_verdict_then_quiet_and_aligns_as_column() {
        let s = Scratch::new("close");
        let f = close_doc(&s, NOW - 60);
        let shown = close_view(&f, 300, false, NOW);
        let bare = "fleet-sessions: 1 session(s) carry no verdict (a document from before close)";
        assert_eq!(shown.err, [bare]);
        assert_eq!(shown.code, 0);
        assert_eq!(
            shown.out,
            [
                "now 2, after 1, keep 1",
                "now    c:1        DONE     -         30m  -    landed too",
                "now    bb:1       DONE     2/2 100%  10m  now  landed",
                "after  Agent/f:1  WORKING  -         1m   -    phase open",
                "keep   a:1        IDLE     -         5m   -    open PR",
            ],
            "the shepherd's row is left out; a host prefix not all lowercase stays"
        );
        let rows = close_view(&f, 300, true, NOW).out;
        assert_eq!(rows.len(), 4);
        assert!(
            rows[0].starts_with(r#"{"target":"agent/c:1","#),
            "{}",
            rows[0]
        );
    }

    #[test]
    fn close_view_names_a_stale_document_and_refuses_a_missing_one() {
        let s = Scratch::new("close-stale");
        let f = close_doc(&s, NOW - 600);
        let err = close_view(&f, 300, false, NOW).err;
        assert_eq!(
            err[0],
            "fleet-sessions: the state document is 10m old: is fleet-state.timer running?"
        );
        assert_eq!(
            close_view(&f, 600, false, NOW).err.len(),
            1,
            "600s old is not past 600"
        );
        let gone = s.0.join("gone.json");
        let missing = format!("fleet-sessions: no state document at {}", gone.display());
        assert_eq!(close_view(&gone, 300, false, NOW), Shown::fail(1, missing));
        let f = doc_at(&s, r#"{"generated_epoch": 1}"#);
        let bad = format!("fleet-sessions: {} is not a state document", f.display());
        assert_eq!(close_view(&f, 300, false, NOW), Shown::fail(1, bad));
    }

    #[test]
    fn close_view_stops_at_a_cell_tsv_cannot_write() {
        let s = Scratch::new("close-tsv");
        let body = format!(
            r#"{{"generated_epoch": {NOW}, "sessions": [
          {{"target": "a/x:1", "bucket": "B", "idle_min": 9, "close": {{"verdict": "now", "why": "w"}}}},
          {{"target": "a/y:1", "bucket": "B", "close": {{"verdict": "keep", "why": ["a list"]}}}}]}}"#
        );
        let shown = close_view(&doc_at(&s, &body), 300, false, NOW);
        assert_eq!(
            shown.out,
            ["now 1, after 0, keep 1", "now  x:1  B  -  9m  -  w"]
        );
        assert_eq!(
            shown.err,
            [r#"fleet-sessions: close: ["a list"] is not valid in a tsv row"#]
        );
        assert_eq!(shown.code, 1);
    }

    #[test]
    fn aligned_keeps_empty_cells_as_util_linux_column_does() {
        let rows = [["a", "", "b"], ["ccc", "d", ""]].map(|r| r.map(String::from).to_vec());
        assert_eq!(aligned(&rows), ["a       b", "ccc  d  "]);
    }

    fn list_doc(s: &Scratch, vocab: &str) -> PathBuf {
        let body = format!(
            r#"{{"generated_epoch": {}, {vocab} "main": [
          {{"repo": "dotfiles", "fact": "CHECKOUT dirty main", "reason": "dirty", "nudged": true}},
          {{"repo": "notes", "reason": "nightly red"}}],
          "shared": [{{"test": "bats", "reason": "flaky", "nudged": false}}],
          "sessions": [
          {{"bucket": "WORKING", "target": "zeta/aa:1", "branch": "b", "pr": "7", "idle_min": 3, "reason": "r\tx",
            "nudged": false, "dispatch": "ar-1", "labels": ["l1", "l2"]}},
          {{"bucket": "WORKING", "target": "agent/zz:1", "branch": "c", "pr": "-", "reason": "ok"}},
          {{"bucket": "IDLE", "target": "agent/bb:1", "branch": "d", "pr": "-", "reason": "quiet"}}]}}"#,
            NOW - 120
        );
        doc_at(s, &body)
    }

    #[test]
    fn list_view_groups_by_bucket_and_sorts_by_the_full_target() {
        let s = Scratch::new("list");
        let f = list_doc(&s, "");
        let row = |t: &str, b: &str, p: &str, i: &str, r: &str| {
            format!("  {t:<44} {b:<28} {p:<6} {i:>4}m  {r}")
        };
        let want = [
            "state document 2m old; `fleet-sessions --fresh` runs a full pass".to_string(),
            "NIGHTLY".into(),
            format!(
                "  notes{} -{} -{}    0m  nightly red",
                " ".repeat(39),
                " ".repeat(27),
                " ".repeat(5)
            ),
            "CHECKOUT".into(),
            row("dotfiles", "-", "-", "0", "dirty  (nudged)"),
            "SHARED".into(),
            row("bats", "-", "-", "0", "flaky"),
            "IDLE".into(),
            row("bb:1", "d", "-", "0", "quiet"),
            "WORKING".into(),
            row("zz:1", "c", "-", "0", "ok"),
            row(
                "aa:1",
                "b",
                "7",
                "3",
                "r x  [dispatch: ar-1]  [labels: l1,l2]",
            ),
        ];
        assert_eq!(
            list_view(&f, 300, "IDLE WORKING", false, NOW),
            Shown::printed(want.to_vec())
        );
        let f = list_doc(&s, r#""vocab": {"buckets": ["WORKING"]},"#);
        let out = list_view(&f, 300, "IDLE WORKING", false, NOW).out;
        assert!(
            !out.contains(&"IDLE".to_string()),
            "the document's buckets win over --order"
        );
        assert!(out.contains(&"WORKING".to_string()));
    }

    #[test]
    fn list_view_refuses_a_stale_missing_or_foreign_document_naming_the_fix() {
        let s = Scratch::new("list-refused");
        let f = list_doc(&s, "");
        let shown = list_view(&f, 300, "", true, NOW);
        assert!(shown.out[0].starts_with("state document 2m old (pushed by the lease holder); "));
        let fix = "the lease holder pushes this document each minute: ask again shortly, or check fleet-state.timer on the lease holder";
        let stale = format!(
            "fleet-sessions: the state document {} is 2m old: {fix}",
            f.display()
        );
        assert_eq!(list_view(&f, 60, "", true, NOW), Shown::fail(1, stale));
        let fix = "run `fleet-sessions --fresh` or check fleet-state.timer";
        let gone = s.0.join("gone.json");
        let missing = format!(
            "fleet-sessions: no state document at {}: {fix}",
            gone.display()
        );
        assert_eq!(
            list_view(&gone, 300, "", false, NOW),
            Shown::fail(1, missing)
        );
        for body in [
            r#"{"generated_epoch": "soon"}"#,
            r#"{"generated_epoch": 1.5}"#,
            "not json",
        ] {
            let f = doc_at(&s, body);
            let bad = format!(
                "fleet-sessions: {} is not a state document: {fix}",
                f.display()
            );
            assert_eq!(
                list_view(&f, 300, "", false, NOW),
                Shown::fail(1, bad),
                "{body}"
            );
        }
    }

    #[test]
    fn holder_row_answers_with_the_row_or_why_not() {
        let s = Scratch::new("holder");
        let gone = s.0.join("gone.json");
        let unsent = format!(
            "after: the lease holder has sent no state to this worker yet ({}); ask again in a minute",
            gone.display()
        );
        assert_eq!(holder_row(&gone, "sid-1", 300, NOW), Shown::said(unsent));
        let body = format!(
            r#"{{"generated_epoch": {}, "sessions": [{{"session_id": "sid-1", "n": 1.50}}]}}"#,
            NOW - 600
        );
        let f = doc_at(&s, &body);
        let stale = "after: the lease holder's state is 10m old; ask again once it is fresh";
        assert_eq!(holder_row(&f, "sid-1", 300, NOW), Shown::said(stale.into()));
        assert_eq!(
            holder_row(&f, "sid-1", 600, NOW),
            Shown::printed(vec![r#"{"session_id":"sid-1","n":1.50}"#.into()])
        );
        let unread =
            "after: the lease holder has not read session sid-2 yet; ask again in a minute";
        assert_eq!(
            holder_row(&f, "sid-2", 600, NOW),
            Shown::said(unread.into())
        );
    }

    #[test]
    fn worker_view_moves_the_host_from_the_workers_rows_to_the_holders() {
        let s = Scratch::new("worker");
        let body = r#"{"host": "holder", "generated_epoch": 1, "sessions": [
          {"target": "w1@agent/a:1", "host": "w1"}, {"target": "agent/b:1"},
          {"target": "w2@agent/c:1", "host": "w2"}, {"bucket": "SHARED"}]}"#;
        let f = doc_at(&s, body);
        let want = concat!(
            r#"{"host":"w1","generated_epoch":1,"sessions":[{"target":"agent/a:1","host":null},"#,
            r#"{"target":"holder@agent/b:1","host":"holder"},{"target":"w2@agent/c:1","host":"w2"},"#,
            r#"{"bucket":"SHARED"}],"written_by":"holder"}"#
        );
        assert_eq!(
            worker_view(&f, "w1", "holder"),
            Shown::printed(vec![want.into()])
        );
        let f = doc_at(&s, r#"{"sessions": []}"#);
        let out = worker_view(&f, "w1", "me").out;
        assert_eq!(out, [r#"{"sessions":[],"written_by":"me","host":"w1"}"#]);
        let f = doc_at(&s, r#"{"host": "h"}"#);
        let bad = format!("fleet-sessions: {} is not a state document", f.display());
        assert_eq!(worker_view(&f, "w1", "me"), Shown::fail(1, bad));
    }
}
