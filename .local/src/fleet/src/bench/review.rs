//! fleet-bench review: the CI history of merged PRs, over what native/review.rs's reads gather
//! (gh, Forgejo, the PR store, the run ledger, git); the open PRs are classed in prs.rs.
//! `merged` picks the PRs a review counts, `keep_newest` keeps one pr-ci.jsonl row per PR, `row`
//! builds a PR's row, `sections` and `sections_table` cost the sections. Each prints what the jq it replaced printed, byte for byte, except that
//! `keep_newest` keeps each line as written where `jq -c` re-wrote it: the same bytes for a line
//! `jq -c` or this crate wrote, the only kind pr-ci.jsonl holds.

use super::vals::{each, n};
use crate::clock;
use crate::json::{self, Value};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::Path;

/// The JQ_LIB `key` of a PR row: `"\(.repo)#\(.number)"`; a value that is no object fails, as jq
/// fails to index it.
fn key(v: &Value) -> Result<String, String> {
    match v {
        Value::Obj(_) => Ok(format!("{}#{}", v.at("repo").text(), v.at("number").text())),
        v => Err(format!("{} is no PR row", v.to_json())),
    }
}

/// A PR row's key under one canonical slug: `key` lowercased, its repo mapped by `moved`
/// (ci_moved: lowercase old slug -> the slug GitHub answers), so a PR recorded under two slugs of
/// a moved repo is one key, as kpi.sh's `canon` joins it (ar-9451).
fn canon_key(v: &Value, moved: &Value) -> Result<String, String> {
    Ok(super::items::canon(&key(v)?, moved))
}

/// JQ_LIB `claimed`: `(.session_id // "") != ""`.
fn claimed(v: &Value) -> bool {
    let s = v.at("session_id");
    s.truthy() && s.as_str() != Some("")
}

pub(super) fn number(v: &Value) -> Result<f64, String> {
    v.as_f64()
        .ok_or_else(|| format!("{} is no number", v.to_json()))
}

/// `fromdateiso8601`.
fn date(v: &Value) -> Result<i64, String> {
    v.as_str()
        .and_then(|s| clock::from_utc_iso(s).ok())
        .ok_or_else(|| format!("{} is no %Y-%m-%dT%H:%M:%SZ date", v.to_json()))
}

/// prs_json's `epoch`: the first `\.[0-9]+` cut (a fraction of a second), then `fromdateiso8601`.
pub(super) fn epoch(v: &Value) -> Result<i64, String> {
    let s = v
        .as_str()
        .ok_or_else(|| format!("{} is no date", v.to_json()))?;
    let b = s.as_bytes();
    let cut = (0..b.len()).find(|&i| b[i] == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit));
    let s = match cut {
        Some(i) => {
            let end = (i + 1..b.len())
                .find(|&j| !b[j].is_ascii_digit())
                .unwrap_or(b.len());
            format!("{}{}", &s[..i], &s[end..])
        }
        None => s.to_owned(),
    };
    date(&Value::Str(s))
}

/// jq's `split("/")`: none for the empty string.
pub(super) fn split(s: &str, by: char) -> Vec<&str> {
    if s.is_empty() {
        Vec::new()
    } else {
        s.split(by).collect()
    }
}

/// `unique` (or `unique_by`'s first of each group): sorted by `cmp`, one of each equal run.
pub(super) fn unique_vals(mut v: Vec<Value>) -> Vec<Value> {
    v.sort_by(json::cmp);
    v.dedup_by(|a, b| json::cmp(a, b) == Ordering::Equal);
    v
}

fn merge_row(repo: Value, number: Value, sid: Value, merged: i64) -> Value {
    Value::obj(vec![
        ("repo", repo),
        ("number", number),
        ("session_id", sid),
        ("merged", n(merged as f64)),
    ])
}

/// merged_new's candidates: each PR an outcome row says merged since `since`, with its session,
/// then each PR a sections repo's store says merged since then, with none.
fn merged_candidates(
    since: i64,
    stores: &[(String, Value)],
    outcomes: &[Value],
) -> Result<Vec<Value>, String> {
    let (mut out, none) = (Vec::new(), Value::Arr(Vec::new()));
    for o in outcomes {
        for pr in each(o.or("prs", &none))? {
            if pr.at("state").as_str() != Some("MERGED") || *pr.at("merged_at") == Value::Null {
                continue;
            }
            let m = date(pr.at("merged_at"))?;
            if m >= since {
                let (repo, num) = (pr.at("repo").clone(), pr.at("number").clone());
                out.push(merge_row(repo, num, o.at("session_id").clone(), m));
            }
        }
    }
    for (repo, prs) in stores {
        for pr in each(prs)? {
            if !pr.at("merged_at").truthy() {
                continue;
            }
            let m = date(pr.at("merged_at"))?;
            if m >= since {
                let (repo, num) = (Value::Str(repo.clone()), pr.at("number").clone());
                out.push(merge_row(repo, num, Value::Str(String::new()), m));
            }
        }
    }
    Ok(out)
}

/// merged_new: `repo, number, merge epoch, session_id` (tab-separated) for every PR a review
/// counts, by key. `stores` holds each sections repo's merged PRs from the PR store, `cfg` the
/// sections config by repo, `ci` the pr-ci.jsonl rows. A PR is counted once: a row from before
/// its repo had sections, or one no session claimed that a session claims now, counts again (and
/// keep_newest drops the old one); a recount keeps the session an older row had. So does a row
/// with a red and no `ci_pending`, counted before its runs carried `pending_only` (ar-8879). PRs
/// meet under `canon_key` by `moved`, so a moved repo's PR is one PR under either slug.
pub fn merged(
    since: i64,
    cfg: &Value,
    stores: &[(String, Value)],
    outcomes: &[Value],
    ci: &[Value],
    moved: &Value,
) -> Result<String, String> {
    let (mut old, mut have) = (HashMap::new(), HashMap::new());
    for row in ci {
        let k = canon_key(row, moved)?;
        let repo = row.at("repo").as_str().ok_or("a pr-ci row with no repo")?;
        let no_red = row.at("ci_red").as_f64().unwrap_or(0.0) == 0.0;
        let pending_read = no_red || *row.at("ci_pending") != Value::Null;
        if pending_read && (*cfg.at(repo) == Value::Null || *row.at("sections") != Value::Null) {
            have.insert(k.clone(), row);
        }
        old.insert(k, row);
    }
    let mut rows = merged_candidates(since, stores, outcomes)?
        .into_iter()
        .map(|r| canon_key(&r, moved).map(|k| (k, r)))
        .collect::<Result<Vec<_>, _>>()?;
    rows.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    rows.dedup_by(|a, b| a.0 == b.0);
    let mut out = String::new();
    for (k, mut r) in rows {
        if !claimed(&r) {
            let sid = old.get(&k).map_or(&Value::Null, |o| o.at("session_id"));
            let sid = Some(sid).filter(|s| s.truthy()).cloned();
            r.put("session_id", sid.unwrap_or(Value::Str(String::new())));
        }
        if have.get(&k).is_some_and(|row| claimed(row) || !claimed(&r)) {
            continue;
        }
        let cells = ["repo", "number", "merged", "session_id"].map(|f| json::tsv_cell(r.at(f)));
        out.push_str(&cells.into_iter().collect::<Result<Vec<_>, _>>()?.join("\t"));
        out.push('\n');
    }
    Ok(out)
}

/// ci_keep_newest: the newest line per PR (by `canon_key` under `moved`) stays (the last one
/// written), ordered by merge epoch, each as it was written; the file is replaced by rename. An
/// empty or missing file is left be.
pub fn keep_newest(f: &Path, moved: &Value) -> Result<(), String> {
    let text = match std::fs::read(f) {
        Ok(b) if b.is_empty() => return Ok(()),
        Ok(b) => String::from_utf8(b)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{}: {e}", f.display())),
    };
    let mut rows = Vec::new();
    for r in json::stream(&text) {
        let (v, span) = r.map_err(|_| format!("{}: not JSON", f.display()))?;
        rows.push((canon_key(&v, moved)?, v, span));
    }
    rows.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut kept: Vec<(String, Value, std::ops::Range<usize>)> = Vec::new();
    for r in rows {
        match kept.last_mut() {
            Some(last) if last.0 == r.0 => *last = r,
            _ => kept.push(r),
        }
    }
    kept.sort_by(|a, b| json::cmp(a.1.at("merged_epoch"), b.1.at("merged_epoch")));
    let body: String = kept
        .iter()
        .map(|(_, _, s)| format!("{}\n", &text[s.clone()]))
        .collect();
    let tmp = format!("{}.tmp", f.display());
    std::fs::write(&tmp, body)
        .and_then(|()| std::fs::rename(&tmp, f))
        .map_err(|e| format!("{tmp}: {e}"))
}

/// A PR's identity on its row, and what its row reads besides the PR and its runs.
pub struct RowIn<'a> {
    pub repo: &'a str,
    pub number: Value,
    pub session: &'a str,
    pub cfg: &'a Value,
    pub paths: &'a str,
}

/// A run ledger row (schedules-sync runs) as pr_ci read it: created, started, updated, red.
fn run_created(r: &Value) -> &Value {
    r.at("created_at")
}

fn run_started(r: &Value) -> &Value {
    r.or("started_at", run_created(r))
}

fn run_updated(r: &Value) -> &Value {
    r.or("ended_at", run_started(r))
}

fn failed(r: &Value) -> bool {
    matches!(
        r.at("conclusion").as_str(),
        Some("failure" | "timed_out" | "startup_failure")
    )
}

/// A red run: failed, and not one the ledger stamps `pending_only`, red only on a step that waits
/// for another run (run-classes.toml [pending], the list ci-failures.py's pending bucket reads).
fn red(r: &Value) -> bool {
    failed(r) && *r.at("pending_only") != Value::Bool(true)
}

/// pr_ci's `section`: the first root whose parts (`*` any) prefix the path's, cut to that root's
/// depth; `other` when no root does.
fn section(path: &str, roots: &Value) -> Result<String, String> {
    let c = split(path, '/');
    for root in each(roots)? {
        let r = split(
            root.as_str().ok_or("a section root that is no string")?,
            '/',
        );
        if c.len() > r.len() && r.iter().zip(&c).all(|(r, c)| *r == "*" || r == c) {
            return Ok(c[..r.len()].join("/"));
        }
    }
    Ok("other".into())
}

/// A sections repo's part of a row: its sections from `paths`, and its gate workflow's runs.
fn gate_part(
    s: &Value,
    runs: &[&Value],
    paths: &str,
) -> Result<Vec<(&'static str, Value)>, String> {
    let g: Vec<&Value> = runs
        .iter()
        .copied()
        .filter(|r| r.at("path") == s.at("gate"))
        .collect();
    let secs = paths
        .split('\n')
        .filter(|p| !p.is_empty())
        .map(|p| section(p, s.at("roots")).map(Value::Str))
        .collect::<Result<Vec<_>, _>>()?;
    let mut mins = 0.0;
    for r in &g {
        mins += (date(run_updated(r))? - date(run_started(r))?) as f64;
    }
    let greens: Vec<Value> = g
        .iter()
        .filter(|r| r.at("conclusion").as_str() == Some("success"))
        .map(|r| r.at("sha").clone())
        .collect();
    Ok(vec![
        ("sections", Value::Arr(unique_vals(secs))),
        ("gate_runs", n(g.len() as f64)),
        ("gate_red", n(g.iter().filter(|r| red(r)).count() as f64)),
        ("gate_min", n((mins / 60.0).round())),
        (
            "green_lost",
            n((unique_vals(greens).len() as f64 - 1.0).max(0.0)),
        ),
    ])
}

/// pr_ci's row: the PR's size and the CI runs on its branch from its first commit (or its
/// opening, if earlier) to merge; a repo with sections adds its sections and gate runs.
pub fn row(pr: &Value, runs: &Value, id: &RowIn) -> Result<Value, String> {
    let mut start = date(pr.at("createdAt"))?;
    for c in each(pr.or("commits", &Value::Arr(Vec::new())))? {
        start = start.min(date(c.at("committedDate"))?);
    }
    let merged = date(pr.at("mergedAt"))?;
    let mut r = Vec::new();
    for run in each(runs)? {
        let c = date(run_created(run))?;
        if c >= start && c <= merged {
            r.push(run);
        }
    }
    let mut kv = vec![
        ("repo", Value::Str(id.repo.into())),
        ("number", id.number.clone()),
        ("session_id", Value::Str(id.session.into())),
        ("merged_epoch", n(merged as f64)),
        ("merged_at", Value::Str(clock::local_iso(merged))),
        ("additions", pr.at("additions").clone()),
        ("deletions", pr.at("deletions").clone()),
        ("ci_runs", n(r.len() as f64)),
        ("ci_red", n(r.iter().filter(|x| red(x)).count() as f64)),
    ];
    // ci_pending only once every failed run carries pending_only: a row without it is recounted (merged)
    let f: Vec<&&Value> = r.iter().filter(|x| failed(x)).collect();
    if f.iter().all(|x| *x.at("pending_only") != Value::Null) {
        let p = f.iter().filter(|x| !red(x)).count();
        kv.push(("ci_pending", n(p as f64)));
    }
    let s = id.cfg.at(id.repo);
    if *s != Value::Null {
        kv.extend(gate_part(s, &r, id.paths)?);
    }
    Ok(Value::obj(kv))
}

/// `a / b` to 3 places, null over none.
fn ratio(a: f64, b: f64) -> Value {
    if b == 0.0 {
        Value::Null
    } else {
        n((a / b * 1000.0).round() / 1000.0)
    }
}

/// The sum of `k` over the rows, a missing value 0.
fn total(rows: &[&Value], k: &str) -> Result<f64, String> {
    rows.iter()
        .map(|r| match r.at(k) {
            Value::Null | Value::Bool(false) => Ok(0.0),
            v => number(v),
        })
        .sum()
}

/// sections_json's `mean(.share.k)`: over the rows whose share has a number there.
fn mean(rows: &[&Value], k: &str) -> Value {
    let v: Vec<f64> = rows
        .iter()
        .filter_map(|r| r.at("share").at(k).as_f64())
        .collect();
    ratio(v.iter().sum(), v.len() as f64)
}

/// sections_json's `stats` over a set of rows: the gate columns over those that ran a gate.
fn stats(rows: &[&Value]) -> Result<Vec<(&'static str, Value)>, String> {
    let g: Vec<&Value> = rows
        .iter()
        .copied()
        .filter(|r| json::cmp(r.or("gate_runs", &n(0.0)), &n(0.0)) == Ordering::Greater)
        .collect();
    let gl = g.len() as f64;
    let first = g.iter().filter(|r| *r.at("gate_red") == n(0.0)).count();
    let gate_min = total(&g, "gate_min")?;
    let tokens = mean(rows, "tokens");
    let tokens = tokens.as_f64().map_or(tokens, |x| n(x.round()));
    Ok(vec![
        ("prs", n(rows.len() as f64)),
        ("gated", n(gl)),
        (
            "with_session",
            n(rows.iter().filter(|r| r.at("share").truthy()).count() as f64),
        ),
        ("first_try", ratio(first as f64, gl)),
        ("reds_per_pr", ratio(total(&g, "gate_red")?, gl)),
        ("gate_min_per_pr", ratio(gate_min, gl)),
        ("gate_h", n((gate_min / 60.0).round())),
        ("green_lost", n(total(rows, "green_lost")?)),
        ("cost_per_pr", mean(rows, "cost")),
        ("tokens_per_pr", tokens),
        ("work_min_per_pr", mean(rows, "work")),
    ])
}

/// sections_json's `per($n)`: a session's figure split over its merged PRs, null for none.
fn per(v: &Value, of: f64) -> Result<Value, String> {
    Ok(if v.truthy() {
        n(number(v)? / of)
    } else {
        Value::Null
    })
}

/// Each merged PR an outcome row claims, keyed, with its equal share of the session's cost,
/// tokens and work minutes; the first session (by id) to claim a PR keeps it.
fn shares(outcomes: &[Value]) -> Result<HashMap<String, Value>, String> {
    let (mut out, none) = (HashMap::new(), Value::Arr(Vec::new()));
    for s in outcomes {
        let m: Vec<&Value> = each(s.or("prs", &none))?
            .into_iter()
            .filter(|p| p.at("state").as_str() == Some("MERGED"))
            .collect();
        let of = m.len() as f64;
        for pr in m {
            let share = Value::obj(vec![
                ("cost", per(s.at("cost_usd"), of)?),
                ("tokens", per(s.at("tokens_total"), of)?),
                ("work", per(s.at("time_use").at("work_min"), of)?),
            ]);
            // built for every PR, as jq builds it, so a bad figure fails even on a PR already claimed
            out.entry(key(pr)?).or_insert(share);
        }
    }
    Ok(out)
}

/// sections_json: what each section cost over the `days` before `t`. A row is a merged PR with
/// sections, joined to the session that claims it in `outcomes` now.
pub fn sections(outcomes: &[Value], ci: &[Value], t: i64, days: i64) -> Result<Value, String> {
    let claims = shares(outcomes)?;
    let (lo, hi) = (n((t - days * 86_400) as f64), n(t as f64));
    let mut rows = Vec::new();
    for c in ci {
        let e = c.at("merged_epoch");
        if *c.at("sections") != Value::Null
            && json::cmp(e, &lo) == Ordering::Greater
            && json::cmp(e, &hi) != Ordering::Greater
        {
            let mut r = c.clone();
            r.put(
                "share",
                claims.get(&key(c)?).cloned().unwrap_or(Value::Null),
            );
            rows.push(r);
        }
    }
    let mut by: Vec<(&Value, &Value)> = Vec::new();
    for r in &rows {
        by.extend(each(r.at("sections"))?.into_iter().map(|s| (s, r)));
    }
    by.sort_by(|a, b| json::cmp(a.0, b.0));
    let mut secs = Vec::new();
    for g in by.chunk_by(|a, b| json::cmp(a.0, b.0) == Ordering::Equal) {
        let set: Vec<&Value> = g.iter().map(|(_, r)| *r).collect();
        let mut kv = vec![("section", g[0].0.clone())];
        kv.extend(stats(&set)?);
        secs.push(Value::obj(kv));
    }
    // sort_by(-.gate_h, -.prs): both are numbers, so descending json order is the same sort
    secs.sort_by(|a, b| {
        json::cmp(b.at("gate_h"), a.at("gate_h")).then_with(|| json::cmp(b.at("prs"), a.at("prs")))
    });
    let all: Vec<&Value> = rows.iter().collect();
    Ok(Value::obj(vec![
        ("days", n(days as f64)),
        ("all", Value::obj(stats(&all)?)),
        ("sections", Value::Arr(secs)),
    ]))
}

/// sections_table's cells: `d`, `mins`, `usd` and `mtok`, `-` for null.
fn cell(v: &Value, f: fn(f64) -> String) -> String {
    match v {
        Value::Null => "-".into(),
        v => v.as_f64().map_or_else(|| v.text(), f),
    }
}

fn table_row(name: &str, s: &Value) -> String {
    let d = |k: &str| cell(s.at(k), json::num);
    let mins = |k: &str| cell(s.at(k), |x| json::num(x.round()));
    format!(
        "| {name} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
        s.at("prs").text(),
        d("first_try"),
        d("reds_per_pr"),
        mins("gate_min_per_pr"),
        s.at("gate_h").text(),
        s.at("green_lost").text(),
        cell(s.at("cost_per_pr"), |x| format!(
            "${}",
            json::num((x * 100.0).round() / 100.0)
        )),
        cell(s.at("tokens_per_pr"), |x| format!(
            "{}M",
            json::num((x / 1e6 * 10.0).round() / 10.0)
        )),
        mins("work_min_per_pr"),
    )
}

/// sections_table: the sections report as markdown, the first `top` sections (0 or less: all).
pub fn sections_table(j: &Value, top: i64) -> String {
    let all = j.at("all");
    let secs = j.at("sections").items();
    let top = usize::try_from(top).unwrap_or(0);
    let shown = if top > 0 {
        &secs[..top.min(secs.len())]
    } else {
        secs
    };
    let mut out = vec![
        "| Section | PRs | First try | Gate reds per PR | Gate min per PR | Gate h | Greens lost | Cost per PR | Tokens per PR | Work min per PR |".to_string(),
        "|---|---|---|---|---|---|---|---|---|---|".into(),
        table_row("All PRs", all),
    ];
    out.extend(shown.iter().map(|s| table_row(&s.at("section").text(), s)));
    out.push(String::new());
    out.push(format!("- A PR counts in every section it touches, so sections sum past All PRs. Greens lost is a green head a later commit replaced, for any reason. Gate columns cover the {} PRs that ran a gate, and cost, tokens and work the {} of {} a session claims.", all.at("gated").text(), all.at("with_session").text(), all.at("prs").text()));
    if top > 0 && secs.len() > top {
        out.push(format!(
            "- {} more: `fleet-bench sections`.",
            secs.len() - top
        ));
    }
    out.iter().map(|l| format!("{l}\n")).collect()
}

/// The project map's sections config (native/review.rs section_cfg): `[.trackers[] | objects | .sections // empty] | INDEX(.repo)`.
pub fn section_cfg(map: &Value) -> Result<Value, String> {
    let trackers = each(map.at("trackers")).map_err(|e| format!("project map: {e}"))?;
    let mut out = Value::Obj(Vec::new());
    for s in trackers.into_iter().filter(|t| matches!(t, Value::Obj(_))) {
        let s = s.at("sections");
        if s.truthy() {
            out.put(&s.at("repo").text(), s.clone());
        }
    }
    Ok(out)
}

/// The review window's start (native/review.rs window): `win` hours back from `t`, or the epoch on the pass file's first line
/// when that is earlier, but never more than `days` back.
pub fn review_start(t: i64, win: i64, days: i64, pass: &str) -> i64 {
    let (s, floor) = (t - win * 3600, t - days * 86400);
    let first = pass.split('\n').next().unwrap_or_default();
    let digits = !first.is_empty() && first.bytes().all(|b| b.is_ascii_digit());
    match first.parse::<i64>() {
        Ok(c) if digits => c.max(floor).min(s),
        _ => s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn vals(s: &str) -> Vec<Value> {
        json::stream(s).map(|r| r.unwrap().0).collect()
    }

    fn one(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn a_number_written_with_a_fraction_is_a_number_to_number_and_cell() {
        assert_eq!(number(&one("12.0")), Ok(12.0));
        assert_eq!(cell(&one("12.0"), json::num), "12");
    }

    // Each expected output below is what the deleted lib/review.sh's jq printed for the same input.
    const OUTCOMES: &str = r#"{"session_id":"s\t2","cost_usd":null,"tokens_total":1000000,"prs":[{"repo":"o/x","number":8,"state":"MERGED","merged_at":"2026-12-05T00:00:00Z"},{"repo":"o/s","number":4,"state":"MERGED","merged_at":"2026-12-02T00:00:00Z"}]}
{"session_id":"s1","cost_usd":3,"tokens_total":3000000,"time_use":{"work_min":9},"prs":[{"repo":"o/s","number":4,"state":"MERGED","merged_at":"2026-12-02T00:00:00Z"},{"repo":"o/x","number":9,"state":"OPEN","merged_at":null},{"repo":"o/x","number":7,"state":"MERGED","merged_at":"2026-12-04T00:00:00Z"},{"repo":"o/s","number":6,"state":"MERGED","merged_at":"2026-12-04T12:00:00Z"}]}"#;
    const CI: &str = r#"{"repo":"o/s","number":1,"session_id":"old","merged_epoch":1764547200}
{"repo":"o/s","number":5,"session_id":"","sections":["src/a"],"merged_epoch":1764720000,"gate_runs":2,"gate_red":1,"gate_min":30,"green_lost":1}
{"repo":"o/s","number":4,"session_id":"","sections":["src/a","docs"],"merged_epoch":1764633600,"gate_runs":1,"gate_red":0,"gate_min":95,"green_lost":0}
{"repo":"o/x","number":7,"session_id":"s1","merged_epoch":1764806400}
{"repo":"o/s","number":6,"session_id":"s1","sections":["docs"],"merged_epoch":1764849600,"gate_runs":0,"gate_red":0,"gate_min":0,"green_lost":0}
{"repo":"o/s","number":2,"session_id":"","sections":["other"],"merged_epoch":1762000000,"gate_runs":1,"gate_red":0,"gate_min":10,"green_lost":0}"#;
    const CFG: &str = r#"{"o/s":{"repo":"o/s","gate":"g.yml","roots":["src/*","docs"]}}"#;

    #[test]
    fn merged_counts_each_pr_once_and_recounts_a_newly_claimed_one() {
        let store = one(
            r#"[{"number":1,"merged_at":"2026-12-01T00:00:00Z"},{"number":2,"merged_at":"2026-11-01T00:00:00Z"},{"number":3,"merged_at":null},{"number":4,"merged_at":"2026-12-02T00:00:00Z"},{"number":5,"merged_at":"2026-12-03T00:00:00Z"}]"#,
        );
        let since = 1_794_700_800; // 2026-11-15
        let out = merged(
            since,
            &one(CFG),
            &[("o/s".into(), store)],
            &vals(OUTCOMES),
            &vals(CI),
            &Value::Null,
        );
        // #1: a row from before sections, its old session kept; #4: claimed now; #5 and #7: counted
        assert_eq!(
            out.unwrap(),
            "o/s\t1\t1796083200\told\no/s\t4\t1796169600\ts\\t2\no/x\t8\t1796428800\ts\\t2\n"
        );
        let bad = one(r#"[{"number":1,"merged_at":"2026-12-01"}]"#);
        assert!(merged(0, &one(CFG), &[("o/s".into(), bad)], &[], &[], &Value::Null).is_err());
        assert!(merged(
            0,
            &one(CFG),
            &[("o/s".into(), Value::Null)],
            &[],
            &[],
            &Value::Null
        )
        .is_err());
    }

    #[test]
    fn merged_recounts_a_red_row_counted_before_pending_only() {
        let ci = vals(
            r#"{"repo":"o/x","number":7,"session_id":"s1","merged_epoch":1764806400,"ci_red":2}
{"repo":"o/x","number":8,"session_id":"s\t2","merged_epoch":1764892800,"ci_red":1,"ci_pending":0}"#,
        );
        let out = merged(0, &one(CFG), &[], &vals(OUTCOMES), &ci, &Value::Null).unwrap();
        let x: Vec<&str> = out.lines().filter(|l| l.starts_with("o/x")).collect();
        assert_eq!(
            x,
            ["o/x\t7\t1796342400\ts1"],
            "#7 has a red and no ci_pending; #8 has both"
        );
        let ci = vals(
            r#"{"repo":"o/x","number":7,"session_id":"s1","merged_epoch":1764806400,"ci_red":0}"#,
        );
        let out = merged(0, &one(CFG), &[], &vals(OUTCOMES), &ci, &Value::Null).unwrap();
        assert!(
            !out.contains("o/x\t7"),
            "negative control: no red, nothing to recount: {out}"
        );
    }

    #[test]
    fn keep_newest_keeps_the_last_line_per_pr_by_merge_time() {
        let s = Scratch::new("review-keep");
        let f = s.0.join("pr-ci.jsonl");
        keep_newest(&f, &Value::Null).unwrap();
        assert!(!f.exists(), "a missing file stays missing");
        write(&f, "");
        keep_newest(&f, &Value::Null).unwrap();
        write(
            &f,
            "{\"repo\":\"o/s\",\"number\":2,\"merged_epoch\":9, \"v\":1}\n{\"repo\":\"o/s\",\"number\":1,\"merged_epoch\":5}\n{\"repo\":\"o/s\",\"number\":2,\"merged_epoch\":3,\"v\":2}\n",
        );
        keep_newest(&f, &Value::Null).unwrap();
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            "{\"repo\":\"o/s\",\"number\":2,\"merged_epoch\":3,\"v\":2}\n{\"repo\":\"o/s\",\"number\":1,\"merged_epoch\":5}\n"
        );
        write(&f, "{\"repo\":\"o/s\"\n");
        assert!(keep_newest(&f, &Value::Null).is_err());
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            "{\"repo\":\"o/s\"\n",
            "left as it was"
        );
    }

    // BlackNBrownStudios/.dotfiles#4974 had a row under each slug of the moved repo (ar-9451)
    const MOVED: &str = r#"{"kblack0610/.dotfiles":"BlackNBrownStudios/.dotfiles"}"#;

    #[test]
    fn keep_newest_keeps_one_line_per_pr_across_the_slugs_of_a_moved_repo() {
        let s = Scratch::new("review-keep-moved");
        let f = s.0.join("pr-ci.jsonl");
        let both = "{\"repo\":\"BlackNBrownStudios/.dotfiles\",\"number\":4974,\"merged_epoch\":5,\"session_id\":\"a\"}\n{\"repo\":\"Kblack0610/.dotfiles\",\"number\":4974,\"merged_epoch\":5,\"session_id\":\"b\"}\n";
        write(&f, both);
        keep_newest(&f, &Value::Null).unwrap();
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            both,
            "negative control: no move known, two PRs"
        );
        keep_newest(&f, &one(MOVED)).unwrap();
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            "{\"repo\":\"Kblack0610/.dotfiles\",\"number\":4974,\"merged_epoch\":5,\"session_id\":\"b\"}\n",
            "the last line written stays, under the slug it was written with"
        );
    }

    #[test]
    fn merged_counts_a_pr_once_across_the_slugs_of_a_moved_repo() {
        let outcomes = vals(
            r#"{"session_id":"b","prs":[{"repo":"Kblack0610/.dotfiles","number":4974,"state":"MERGED","merged_at":"2026-12-02T00:00:00Z"},{"repo":"BlackNBrownStudios/.dotfiles","number":4974,"state":"MERGED","merged_at":"2026-12-02T00:00:00Z"}]}"#,
        );
        let ci = vals(
            r#"{"repo":"BlackNBrownStudios/.dotfiles","number":4974,"session_id":"a","merged_epoch":1764633600,"ci_red":4,"ci_pending":0}"#,
        );
        let out = merged(0, &Value::Null, &[], &outcomes, &ci, &one(MOVED)).unwrap();
        assert_eq!(out, "", "counted under the slug it moved to");
        let out = merged(0, &Value::Null, &[], &outcomes, &[], &one(MOVED)).unwrap();
        assert_eq!(
            out.lines().count(),
            1,
            "one candidate across both slugs: {out}"
        );
        let out = merged(0, &Value::Null, &[], &outcomes, &ci, &Value::Null).unwrap();
        assert!(
            out.starts_with("Kblack0610/.dotfiles\t4974\t"),
            "negative control: no move known, the old slug counts again: {out}"
        );
    }

    const PR: &str = r#"{"headRefName":"b","createdAt":"2026-12-01T10:00:00Z","mergedAt":"2026-12-01T12:00:00Z","additions":10,"deletions":2,"commits":[{"committedDate":"2026-12-01T09:00:00Z"},{"committedDate":"2026-12-01T11:00:00Z"}],"mergeCommit":{"oid":"abc"}}"#;
    const RUNS: &str = r#"[{"conclusion":"failure","workflow":"T","path":"g.yml","sha":"a1","created_at":"2026-12-01T08:59:59Z"},
 {"conclusion":"failure","workflow":"T","path":"g.yml","sha":"a1","created_at":"2026-12-01T09:00:00Z","started_at":"2026-12-01T09:01:00Z","ended_at":"2026-12-01T09:31:30Z"},
 {"conclusion":"success","workflow":"T","path":"g.yml","sha":"a1","created_at":"2026-12-01T09:40:00Z","ended_at":"2026-12-01T09:50:00Z"},
 {"conclusion":"success","workflow":"T","path":"g.yml","sha":"a2","created_at":"2026-12-01T11:00:00Z","started_at":"2026-12-01T11:00:00Z"},
 {"conclusion":"timed_out","workflow":"L","path":"l.yml","sha":"a2","created_at":"2026-12-01T11:05:00Z"},
 {"conclusion":"cancelled","workflow":"T","path":"g.yml","sha":"a3","created_at":"2026-12-01T12:00:00Z"},
 {"conclusion":"startup_failure","workflow":"T","path":"g.yml","sha":"a3","created_at":"2026-12-01T12:00:01Z"}]"#;

    #[test]
    fn row_counts_the_runs_from_the_first_commit_to_merge() {
        let paths = "src/a/x.rs\nsrc/b\ndocs/r.md\nREADME.md\n\nsrc/a/y/z\n";
        let cfg = one(CFG);
        let id = RowIn {
            repo: "o/s",
            number: n(12.0),
            session: "s1",
            cfg: &cfg,
            paths,
        };
        let r = row(&one(PR), &one(RUNS), &id).unwrap();
        let iso = clock::local_iso(1_796_126_400);
        assert_eq!(
            r.to_json(),
            format!("{{\"repo\":\"o/s\",\"number\":12,\"session_id\":\"s1\",\"merged_epoch\":1796126400,\"merged_at\":\"{iso}\",\"additions\":10,\"deletions\":2,\"ci_runs\":5,\"ci_red\":2,\"sections\":[\"docs\",\"other\",\"src/a\"],\"gate_runs\":4,\"gate_red\":1,\"gate_min\":41,\"green_lost\":1}}")
        );
        let plain = one("{}");
        let id = RowIn { cfg: &plain, ..id };
        let r = row(&one(PR), &one(RUNS), &id).unwrap();
        assert_eq!(*r.at("ci_red"), n(2.0));
        assert_eq!(
            *r.at("sections"),
            Value::Null,
            "no sections block, no gate columns"
        );
        assert!(
            row(&one(PR), &Value::Null, &id).is_err(),
            "no ledger rows is a failed read"
        );
    }

    #[test]
    fn a_run_red_only_on_a_pending_step_is_not_a_red() {
        let plain = one("{}");
        let id = RowIn {
            repo: "o/r",
            number: n(3.0),
            session: "s1",
            cfg: &plain,
            paths: "",
        };
        let runs = r#"[{"conclusion":"failure","pending_only":true,"workflow":"Checks","path":"checks.yml","sha":"a1","created_at":"2026-12-01T09:10:00Z"},
 {"conclusion":"failure","pending_only":false,"workflow":"Tests","path":"g.yml","sha":"a1","created_at":"2026-12-01T09:20:00Z"},
 {"conclusion":"success","pending_only":false,"workflow":"Checks","path":"checks.yml","sha":"a2","created_at":"2026-12-01T11:10:00Z"}]"#;
        let r = row(&one(PR), &one(runs), &id).unwrap();
        // the Merge gate line wait counts 0, the PlayMode shard red 1
        assert_eq!(
            (r.at("ci_runs"), r.at("ci_red"), r.at("ci_pending")),
            (&n(3.0), &n(1.0), &n(1.0))
        );
        let unstamped = runs.replacen(r#""pending_only":false,"#, "", 1);
        let r = row(&one(PR), &one(&unstamped), &id).unwrap();
        assert_eq!(*r.at("ci_red"), n(1.0));
        assert_eq!(
            *r.at("ci_pending"),
            Value::Null,
            "a failed run the ledger has not stamped: no ci_pending, so merged recounts it"
        );
        let r = row(&one(PR), &one(&runs.replace("true", "false")), &id).unwrap();
        assert_eq!(
            (r.at("ci_red"), r.at("ci_pending")),
            (&n(2.0), &n(0.0)),
            "negative control: the same run unstamped by [pending] is a red"
        );
    }

    #[test]
    fn sections_split_a_session_over_its_merged_prs() {
        let j = sections(&vals(OUTCOMES), &vals(CI), 1_764_900_000, 5).unwrap();
        assert_eq!(
            j.to_json(),
            r#"{"days":5,"all":{"prs":3,"gated":2,"with_session":2,"first_try":0.5,"reds_per_pr":0.5,"gate_min_per_pr":62.5,"gate_h":2,"green_lost":1,"cost_per_pr":1,"tokens_per_pr":750000,"work_min_per_pr":3},"sections":[{"section":"docs","prs":2,"gated":1,"with_session":2,"first_try":1,"reds_per_pr":0,"gate_min_per_pr":95,"gate_h":2,"green_lost":0,"cost_per_pr":1,"tokens_per_pr":750000,"work_min_per_pr":3},{"section":"src/a","prs":2,"gated":2,"with_session":1,"first_try":0.5,"reds_per_pr":0.5,"gate_min_per_pr":62.5,"gate_h":2,"green_lost":1,"cost_per_pr":null,"tokens_per_pr":500000,"work_min_per_pr":null}]}"#
        );
        let table = sections_table(&j, 1);
        let want = r#"| Section | PRs | First try | Gate reds per PR | Gate min per PR | Gate h | Greens lost | Cost per PR | Tokens per PR | Work min per PR |
|---|---|---|---|---|---|---|---|---|---|
| All PRs | 3 | 0.5 | 0.5 | 63 | 2 | 1 | $1 | 0.8M | 3 |
| docs | 2 | 1 | 0 | 95 | 2 | 0 | $1 | 0.8M | 3 |

- A PR counts in every section it touches, so sections sum past All PRs. Greens lost is a green head a later commit replaced, for any reason. Gate columns cover the 2 PRs that ran a gate, and cost, tokens and work the 2 of 3 a session claims.
- 1 more: `fleet-bench sections`."#;
        assert_eq!(table, format!("{want}\n"));
        assert_eq!(
            sections_table(&j, 0).lines().count(),
            7,
            "0: every section, no more line"
        );
    }

    #[test]
    fn epoch_drops_a_fraction_of_a_second() {
        assert_eq!(
            epoch(&one(r#""2026-12-07T00:00:00.123Z""#)),
            Ok(1_796_601_600)
        );
        assert_eq!(epoch(&one(r#""2026-12-07T00:00:00Z""#)), Ok(1_796_601_600));
        assert!(epoch(&Value::Null).is_err());
        assert!(epoch(&one(r#""2026-12-07T00:00:00+00:00""#)).is_err());
    }

    #[test]
    fn section_cfg_indexes_sections_by_repo() {
        let m = one(
            r#"{"trackers":{"x":{"sections":{"repo":"o/a","gate":"g"}},"y":"skip","z":{"sections":null},"w":{"sections":{"repo":"o/a","gate":"h"}}}}"#,
        );
        assert_eq!(
            section_cfg(&m).ok().map(|v| v.to_json()).as_deref(),
            Some(r#"{"o/a":{"repo":"o/a","gate":"h"}}"#)
        );
        assert!(section_cfg(&one("{}")).is_err());
    }

    #[test]
    fn review_start_clamps_the_pass() {
        let (t, win, days) = (1_000_000, 24, 7);
        assert_eq!(review_start(t, win, days, ""), t - 86400);
        assert_eq!(review_start(t, win, days, "900000\n"), 900000);
        assert_eq!(review_start(t, win, days, "1\n"), t - 7 * 86400);
        assert_eq!(review_start(t, win, days, "999999\n"), t - 86400);
        assert_eq!(review_start(t, win, days, "9x\n900000\n"), t - 86400);
    }
}
