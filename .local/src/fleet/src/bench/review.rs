//! fleet-bench review (lib/review.sh): the CI history of merged PRs and the classing of open ones,
//! over what review.sh's reads gather (gh, Forgejo, the PR store, the run ledger, git). `merged`
//! picks the PRs a review counts, `keep_newest` keeps one pr-ci.jsonl row per PR, `row` builds a
//! PR's row, `sections` and `sections_table` cost the sections, `prs` classes the open PRs and
//! idle branches. Each prints what the jq it replaced printed, byte for byte, except that
//! `keep_newest` keeps each line as written where `jq -c` re-wrote it: the same bytes for a line
//! `jq -c` or this crate wrote, the only kind pr-ci.jsonl holds.

use super::vals::{each, n, str_or_empty};
use crate::clock;
use crate::json::{self, Value};
use crate::queue::admit::land_step_refs;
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

fn number(v: &Value) -> Result<f64, String> {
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
fn epoch(v: &Value) -> Result<i64, String> {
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
fn split(s: &str, by: char) -> Vec<&str> {
    if s.is_empty() {
        Vec::new()
    } else {
        s.split(by).collect()
    }
}

/// `unique` (or `unique_by`'s first of each group): sorted by `cmp`, one of each equal run.
fn unique_vals(mut v: Vec<Value>) -> Vec<Value> {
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

/// JQ_LIB `ratio`: 3 places, null over none.
fn ratio(a: f64, b: f64) -> Value {
    if b == 0.0 {
        Value::Null
    } else {
        n((a / b * 1000.0).round() / 1000.0)
    }
}

/// JQ_LIB `total(.k)`: the sum, a missing value 0.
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

/// A PR's repo name as adopt-prs resolves it: `.ref | split("#")[0] | split("/") | last`; none
/// where jq's is null.
fn repo_name(pr: &Value) -> Result<Option<&str>, String> {
    let r = pr.at("ref").as_str().filter(|r| !r.is_empty());
    let r = r.ok_or_else(|| format!("a PR with no ref: {}", pr.to_json()))?;
    let head = r.split('#').next().unwrap_or("");
    Ok(split(head, '/').last().copied())
}

/// The repo names of `prs`, each once, byte-sorted; jq's null as `null`.
pub fn pr_repos(prs: &[Value]) -> Result<Vec<String>, String> {
    let mut out = prs
        .iter()
        .map(|p| repo_name(p).map(|r| r.unwrap_or("null").to_owned()))
        .collect::<Result<Vec<_>, _>>()?;
    out.sort();
    out.dedup();
    Ok(out)
}

/// What prs_json reads: the open PRs, the live queue items, the pushed branches no PR owns, the
/// KPI limits (`pr_idle_h_max`, `pr_blocked_h_max`, `pr_window_d`), the repos of projects off or
/// hidden on this machine (a client's), the Forgejo repos as `host/owner/repo`, and `ref verdict`
/// lines: each unread PR's own REST read of `mergeable` (true, false or null), which the search never
/// starts GitHub computing (ar-9893).
pub struct PrsIn {
    pub prs: Vec<Value>,
    pub items: Vec<Value>,
    pub branches: Vec<Value>,
    pub lim: Value,
    pub off: Vec<String>,
    pub forgejo: Vec<String>,
    pub mergeable: Vec<String>,
}

/// The PR with the verdict its own REST read gave, when `reads` holds one: true is MERGEABLE, false
/// CONFLICTING, and null (GitHub still computing) or a failed read stays UNKNOWN.
fn reread(p: &Value, reads: &[String]) -> Value {
    let mut x = p.clone();
    let r = p.at("ref").as_str().unwrap_or("");
    if let Some((_, v)) = reads
        .iter()
        .filter_map(|l| l.split_once(' '))
        .find(|(k, _)| *k == r)
    {
        let v = match v.trim() {
            "true" => "MERGEABLE",
            "false" => "CONFLICTING",
            _ => "UNKNOWN",
        };
        x.put("mergeable", Value::Str(v.into()));
    }
    x
}

/// The ref an item's PR ref names among the open PRs: a Forgejo PR's ref keeps its host
/// (`host/owner/repo#N`), while agent-land and the queue record every PR as `owner/repo#N`, so a
/// bare ref of a Forgejo repo names its Forgejo PR, never the GitHub mirror's PR of that number
/// (ar-9023). Any other ref is itself.
fn canon_ref(r: &str, forgejo: &[String]) -> String {
    let Some((repo, n)) = r.split_once('#') else {
        return r.to_owned();
    };
    if repo.matches('/').count() != 1 {
        return r.to_owned();
    }
    forgejo
        .iter()
        .find(|f| {
            f.split_once('/')
                .is_some_and(|(_, fr)| fr.eq_ignore_ascii_case(repo))
        })
        .map_or_else(|| r.to_owned(), |f| format!("{f}#{n}"))
}

/// The PR refs an item names: its `pr:` and `open_pr:`, a validate item's `review_pr:` while it is running,
/// queued or waiting, and the PRs it lands as a land step. A validate item lands the PR it reviews on a pass
/// (agent-land --verdict), so a live one owns the PR its author's agent-land handed over by exit 5 (ar-9842); in
/// any other state its `review_pr:` owns nothing, since nobody will run it.
fn item_refs(i: &Value) -> Vec<String> {
    let live = matches!(
        i.at("state").as_str(),
        Some("running" | "queued" | "waiting")
    );
    let fields: &[&str] = if live {
        &["pr", "open_pr", "review_pr"]
    } else {
        &["pr", "open_pr"]
    };
    let mut refs: Vec<String> = fields
        .iter()
        .flat_map(|f| str_or_empty(i, f).split([' ', ',']))
        .filter(|r| !r.is_empty())
        .map(str::to_owned)
        .collect();
    let head = headline(i);
    refs.extend(land_step_refs(&head, &head, ""));
    refs
}

/// The queue item that owns each PR ref (`item_refs`, by `canon_ref`, lowercased: dispatch's pr_twin_pick matches
/// refs in any case), the one furthest along: running, queued, waiting, then any other; the
/// first of equals. A review item stacked on a live one (`stacked_on`) says so in `stacked`. An item
/// with a ref whose state is no string fails, as jq fails to index `{running: 0, ...}` with it.
fn owners(
    items: &[Value],
    forgejo: &[String],
    open: &[String],
) -> Result<HashMap<String, (u8, Value)>, String> {
    let mut own: HashMap<String, (u8, Value)> = HashMap::new();
    for i in items {
        let refs = item_refs(i);
        if refs.is_empty() {
            continue;
        }
        let rank = match i.at("state") {
            Value::Str(s) => match s.as_str() {
                "running" => 0,
                "queued" => 1,
                "waiting" => 2,
                _ => 3,
            },
            v => return Err(format!("an item's state is no string: {}", v.to_json())),
        };
        let mut who = Value::obj(vec![
            ("slug", i.at("slug").clone()),
            ("state", i.at("state").clone()),
        ]);
        // the human merges it: stamped pr_owner human, or a legal-pr or auth-pr item whatever its pr_owner, as
        // fleet-dispatch's human_merges_pr (adopt.sh) reads it, so no watch asks an agent to land it
        if str_or_empty(i, "pr_owner") == "human"
            || str_or_empty(i, "tags")
                .split_whitespace()
                .any(|t| t == "legal-pr" || t == "auth-pr")
        {
            who.put("human_merges", Value::Bool(true));
        }
        if let Some(on) = stacked_on(i, items, forgejo, open) {
            who.put("stacked", Value::Str(on));
        }
        for r in refs {
            let r = canon_ref(&r, forgejo).to_ascii_lowercase();
            if own.get(&r).is_none_or(|(k, _)| rank < *k) {
                own.insert(r, (rank, who.clone()));
            }
        }
    }
    Ok(own)
}

/// An item's headline as fleet-dispatch item_headline reads it: its title, else the first
/// non-blank line of its task (`agent-queue add "<task>"` stores no title).
fn headline(i: &Value) -> String {
    let title = str_or_empty(i, "title");
    if !title.trim().is_empty() {
        return title.to_owned();
    }
    str_or_empty(i, "task")
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim_start()
        .to_owned()
}

/// The `after:` item a review item waits behind, as fleet-dispatch `stack_held` holds its lander
/// (agent-land exits 4 until that item closes ok): one queued, running or waiting, or in review
/// with a PR (`pr:` or `open_pr:`) still open, which this report classes in its own right. So the red is the stack's head, not
/// each PR stacked on it; a blocker in review with no open PR holds nothing, and the stack reads
/// stranded. None for an item not in review.
fn stacked_on(i: &Value, items: &[Value], forgejo: &[String], open: &[String]) -> Option<String> {
    if i.at("state").as_str() != Some("review") {
        return None;
    }
    str_or_empty(i, "after").split_whitespace().find_map(|a| {
        let b = items.iter().find(|x| x.at("slug").as_str() == Some(a))?;
        let live = match b.at("state").as_str()? {
            "queued" | "running" | "waiting" => true,
            "review" => ["pr", "open_pr"]
                .iter()
                .flat_map(|f| str_or_empty(b, f).split([' ', ',']))
                .filter(|r| !r.is_empty())
                .any(|r| open.contains(&canon_ref(r, forgejo).to_ascii_lowercase())),
            _ => false,
        };
        live.then(|| a.to_owned())
    })
}

fn idle_h(t: i64, at: &Value) -> Result<Value, String> {
    Ok(n(((t - epoch(at)?) as f64 / 3600.0).floor()))
}

/// One open PR with its idle hours, owner and class: mirror, off, aged, stranded, blocked or none.
/// A mirror PR is a GitHub PR of a repo whose canonical forge is Forgejo: no item can name it (a
/// bare ref names the Forgejo PR), and the fleet never lands one, so it is never stranded or
/// blocked, and adopt-prs never takes it.
fn class_pr(
    pr: &Value,
    t: i64,
    b: &Value,
    own: &HashMap<String, (u8, Value)>,
    r: &PrsIn,
) -> Result<Value, String> {
    let mut p = pr.clone();
    p.put("idle_h", idle_h(t, pr.or("commit", pr.at("updated")))?);
    let r_ref = pr.at("ref").as_str().ok_or("a PR with no ref")?;
    p.put(
        "owner",
        own.get(&r_ref.to_ascii_lowercase())
            .map_or(Value::Null, |(_, w)| w.clone()),
    );
    let state = p.at("owner").at("state").as_str().unwrap_or("");
    let enqueued = p.at("merge_queue").truthy();
    let orphan = !enqueued
        && (*p.at("owner") == Value::Null
            || state == "review" && !p.at("owner").at("stacked").truthy());
    let worked = worked(&p);
    let checks = p.at("checks").as_str();
    // A green PR whose running item has not landed it past blocked_h is stuck too: a live item is no
    // proof of progress. On 2026-12-15, 30 such PRs sat 1 to 6 days after a forge outage while every
    // watch read their running item as the owner at work. One the human merges waits on them.
    let unlanded = checks == Some("SUCCESS")
        && state == "running"
        && *p.at("owner").at("human_merges") != Value::Bool(true);
    let stuck = matches!(checks, Some("PENDING" | "EXPECTED"))
        || unlanded
        || !worked
            && (matches!(checks, Some("FAILURE" | "ERROR"))
                || p.at("mergeable").as_str() == Some("CONFLICTING"));
    // `.draft or ...`: a draft reads neither its created time nor the window, as jq's `or` skips them
    let old = p.at("draft").truthy()
        || (t - epoch(p.at("created"))?) as f64 > number(b.at("window_d"))? * 86_400.0;
    let past = |k: &str| json::cmp(p.at("idle_h"), b.at(k)) != Ordering::Less;
    let class = if canon_ref(r_ref, &r.forgejo) != r_ref {
        "mirror"
    } else if repo_name(pr)?.is_some_and(|n| r.off.iter().any(|o| o == n)) {
        "off"
    } else if old {
        if worked {
            "none"
        } else {
            "aged"
        }
    } else if orphan && past("idle_h") {
        "stranded"
    } else if stuck && past("blocked_h") {
        "blocked"
    } else {
        "none"
    };
    p.put("class", Value::Str(class.into()));
    Ok(p)
}

/// A PR someone works: its item runs or is queued, its review item is stacked on a live one, or it sits
/// in GitHub's merge queue, which lands it with no session and reads its mergeable UNKNOWN until then.
fn worked(p: &Value) -> bool {
    let state = p.at("owner").at("state").as_str().unwrap_or("");
    matches!(state, "running" | "queued")
        || p.at("owner").at("stacked").truthy()
        || p.at("merge_queue").truthy()
}

/// A GitHub PR nobody works, idle past blocked_h and classed none, whose mergeable reads UNKNOWN: the
/// search never makes GitHub compute it, so it may conflict (blocked) or not. prs_json reads each one
/// on its own, which computes it, and classes again; one still UNKNOWN makes `--check blocked`
/// unreadable, never clear: on 2026-12-17 a platform main push read two conflicting PRs clear and that
/// one green lifted pr-blocked's quarantine. A Forgejo PR's ref keeps its host and always reads
/// UNKNOWN, so it is left out.
fn unread_conflict(p: &Value, b: &Value) -> bool {
    p.at("class").as_str() == Some("none")
        && !worked(p)
        && json::cmp(p.at("idle_h"), b.at("blocked_h")) != Ordering::Less
        && p.at("mergeable").as_str() == Some("UNKNOWN")
        && p.at("ref")
            .as_str()
            .and_then(|r| r.split_once('#'))
            .is_some_and(|(repo, _)| repo.matches('/').count() == 1)
}

/// prs_json: `{as_of, bounds, prs, branches, unread}`, each open PR classed and each pushed branch idle
/// past `pr_idle_h_max` (the KPI limits, else 24h, 4h and 30 days).
pub fn prs(t: i64, r: &PrsIn) -> Result<Value, String> {
    let b = Value::obj(vec![
        ("idle_h", r.lim.or("pr_idle_h_max", &n(24.0)).clone()),
        ("blocked_h", r.lim.or("pr_blocked_h_max", &n(4.0)).clone()),
        ("window_d", r.lim.or("pr_window_d", &n(30.0)).clone()),
    ]);
    let open = r
        .prs
        .iter()
        .filter_map(|p| p.at("ref").as_str().map(str::to_ascii_lowercase))
        .collect::<Vec<_>>();
    let own = owners(&r.items, &r.forgejo, &open)?;
    let prs = r
        .prs
        .iter()
        .map(|p| class_pr(&reread(p, &r.mergeable), t, &b, &own, r))
        .collect::<Result<Vec<_>, _>>()?;
    let mut branches = Vec::new();
    for br in &r.branches {
        let mut x = br.clone();
        x.put("idle_h", idle_h(t, br.at("commit"))?);
        if json::cmp(x.at("idle_h"), b.at("idle_h")) != Ordering::Less {
            branches.push(x);
        }
    }
    let unread = prs
        .iter()
        .filter(|p| unread_conflict(p, &b))
        .map(|p| p.at("ref").clone())
        .collect();
    Ok(Value::obj(vec![
        ("as_of", n(t as f64)),
        ("bounds", b),
        ("prs", Value::Arr(prs)),
        ("branches", Value::Arr(branches)),
        ("unread", Value::Arr(unread)),
    ]))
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

    // Each expected output below is what lib/review.sh's jq printed for the same input.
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

    const PRS: &str = r#"{"ref":"o/off#1","branch":"x","draft":false,"created":"2026-12-07T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":null,"mergeable":"MERGEABLE","checks":"PENDING"}
{"ref":"o/a#2","branch":"x","draft":true,"created":"2026-12-07T00:00:00Z","updated":"2026-12-07T00:00:00.123Z","commit":"2026-12-07T00:00:00Z","mergeable":"MERGEABLE","checks":"SUCCESS"}
{"ref":"o/a#3","branch":"x","draft":false,"created":"2026-10-01T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T00:00:00Z","mergeable":"MERGEABLE","checks":"SUCCESS"}
{"ref":"o/a#4","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-06T23:00:00.5Z","mergeable":"MERGEABLE","checks":"SUCCESS"}
{"ref":"o/a#5","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"CONFLICTING","checks":"SUCCESS"}
{"ref":"o/a#6","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"CONFLICTING","checks":"FAILURE"}
{"ref":"o/a#7","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T23:00:00Z","mergeable":"MERGEABLE","checks":"PENDING"}
{"ref":"o/a#8","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-06T00:00:00Z","mergeable":"MERGEABLE","checks":"SUCCESS"}
{"ref":"o/a#9","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"MERGEABLE","checks":"FAILURE"}
{"ref":"o/a#10","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"MERGEABLE","checks":"EXPECTED"}"#;
    const ITEMS: &str = r#"{"slug":"i1","state":"waiting","pr":"o/a#4","open_pr":null}
{"slug":"i2","state":"queued","pr":null,"open_pr":"o/a#4, o/a#3"}
{"slug":"i3","state":"running","pr":"o/a#5"}
{"slug":"i4","state":"review","open_pr":"o/a#6"}
{"slug":"i5","state":"queued","pr":"o/a#6,,o/a#7"}
{"slug":"i6","state":"done"}
{"slug":"i7","state":"queued","pr":"o/a#7"}
{"slug":"i8","state":"review","pr":"o/a#9"}
{"slug":"i9","state":"running","pr":"o/a#10"}"#;
    const BRANCHES: &str = r#"{"repo":"o/a","branch":"old","sha":"s","commit":"2026-12-06T00:00:00Z","kind":"pushed"}
{"repo":"o/a","branch":"new","sha":"t","commit":"2026-12-07T23:00:00Z","kind":"salvage"}"#;

    #[test]
    fn a_green_pr_its_running_item_never_lands_is_blocked_unless_the_human_merges_it() {
        let pr = r#"{"ref":"o/a#1","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"MERGEABLE","checks":"SUCCESS"}"#;
        let class = |items: &str, at: i64| {
            let r = PrsIn {
                prs: vals(pr),
                items: vals(items),
                branches: Vec::new(),
                lim: one("{}"),
                off: Vec::new(),
                forgejo: Vec::new(),
                mergeable: Vec::new(),
            };
            prs(at, &r).unwrap().at("prs").items()[0]
                .at("class")
                .clone()
        };
        let running = r#"{"slug":"i","state":"running","pr":"o/a#1"}"#;
        // idle 5h, past blocked_h: a live item is no proof anyone lands it
        assert_eq!(class(running, 1_796_688_000), Value::Str("blocked".into()));
        // NEGATIVE CONTROLS: idle 3h is under the bound, a queued item waits its turn, and the human merges a pr_owner: human or legal-pr PR
        assert_eq!(
            class(running, 1_796_688_000 - 7_200),
            Value::Str("none".into())
        );
        assert_eq!(
            class(
                r#"{"slug":"i","state":"queued","pr":"o/a#1"}"#,
                1_796_688_000
            ),
            Value::Str("none".into())
        );
        assert_eq!(
            class(
                r#"{"slug":"i","state":"running","pr":"o/a#1","pr_owner":"human"}"#,
                1_796_688_000
            ),
            Value::Str("none".into())
        );
        // a legal-pr item's pr_owner reads fix after a fix-ci run: the tag alone says the human merges it
        assert_eq!(
            class(
                r#"{"slug":"i","state":"running","pr":"o/a#1","pr_owner":"fix","tags":"legal-pr agent"}"#,
                1_796_688_000
            ),
            Value::Str("none".into())
        );
        // so does an auth-pr item's (hc-2205)
        assert_eq!(
            class(
                r#"{"slug":"i","state":"running","pr":"o/a#1","pr_owner":"fix","tags":"agent auth-pr"}"#,
                1_796_688_000
            ),
            Value::Str("none".into())
        );
    }

    #[test]
    fn a_github_pr_nobody_works_whose_mergeable_reads_unknown_is_unread_not_clear() {
        let unread = |r: &str, items: &str, at: i64| {
            let pr = format!(
                r#"{{"ref":"{r}","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"UNKNOWN","checks":"SUCCESS"}}"#
            );
            let r = PrsIn {
                prs: vals(&pr),
                items: vals(items),
                branches: Vec::new(),
                lim: one("{}"),
                off: Vec::new(),
                forgejo: Vec::new(),
                mergeable: Vec::new(),
            };
            let out = prs(at, &r).unwrap();
            assert_eq!(
                out.at("prs").items()[0].at("class"),
                &Value::Str("none".into())
            );
            !out.at("unread").items().is_empty()
        };
        let review = r#"{"slug":"i","state":"review","pr":"o/a#1"}"#;
        // idle 5h, its review item's session gone: blocked if it conflicts, so unknown is unread
        assert!(unread("o/a#1", review, 1_796_688_000));
        // NEGATIVE CONTROLS: under blocked_h, a queued fix, and a Forgejo PR (always UNKNOWN) are not
        assert!(!unread("o/a#1", review, 1_796_688_000 - 7_200));
        assert!(!unread(
            "o/a#1",
            r#"{"slug":"i","state":"queued","pr":"o/a#1"}"#,
            1_796_688_000
        ));
        assert!(!unread(
            "git.example/o/a#1",
            r#"{"slug":"i","state":"review","pr":"git.example/o/a#1"}"#,
            1_796_688_000
        ));
    }

    #[test]
    fn a_pr_in_the_merge_queue_is_worked_never_stranded_blocked_or_unread() {
        // (class, unread) of an ownerless PR idle 5h past its commit
        let class = |mergeable: &str, queue: bool, at: i64| {
            let pr = format!(
                r#"{{"ref":"o/a#1","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"{mergeable}","merge_queue":{queue},"checks":"SUCCESS"}}"#
            );
            let r = PrsIn {
                prs: vals(&pr),
                items: Vec::new(),
                branches: Vec::new(),
                lim: one("{}"),
                off: Vec::new(),
                forgejo: Vec::new(),
                mergeable: Vec::new(),
            };
            let out = prs(at, &r).unwrap();
            let c = out.at("prs").items()[0]
                .at("class")
                .as_str()
                .unwrap()
                .to_string();
            (c, !out.at("unread").items().is_empty())
        };
        let (h5, h30) = (1_796_688_000, 1_796_688_000 + 25 * 3_600);
        assert_eq!(class("UNKNOWN", true, h5), ("none".into(), false));
        assert_eq!(class("UNKNOWN", true, h30), ("none".into(), false));
        assert_eq!(class("CONFLICTING", true, h5), ("none".into(), false));
        // NEGATIVE CONTROLS: the same PR out of the queue is unread, blocked or stranded
        assert_eq!(class("UNKNOWN", false, h5), ("none".into(), true));
        assert_eq!(class("CONFLICTING", false, h5), ("blocked".into(), false));
        assert_eq!(class("MERGEABLE", false, h30), ("stranded".into(), false));
    }

    #[test]
    fn an_unread_prs_own_read_replaces_the_searchs_unknown_ar9893() {
        // (mergeable, class, unread) of an ownerless PR the search read UNKNOWN, idle 5h, after `read`
        let class = |read: &str| {
            let pr = r#"{"ref":"o/a#1","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"UNKNOWN","checks":"SUCCESS"}"#;
            let r = PrsIn {
                prs: vals(pr),
                items: Vec::new(),
                branches: Vec::new(),
                lim: one("{}"),
                off: Vec::new(),
                forgejo: Vec::new(),
                mergeable: vec!["o/b#1 false".into(), read.into()],
            };
            let out = prs(1_796_688_000, &r).unwrap();
            let p = &out.at("prs").items()[0];
            let s = |k: &str| p.at(k).as_str().unwrap().to_string();
            (
                s("mergeable"),
                s("class"),
                !out.at("unread").items().is_empty(),
            )
        };
        assert_eq!(
            class("o/a#1 false"),
            ("CONFLICTING".into(), "blocked".into(), false)
        );
        assert_eq!(
            class("o/a#1 true"),
            ("MERGEABLE".into(), "none".into(), false)
        );
        // still computing, or a read that failed: stays unread, so --check blocked says unreadable
        assert_eq!(class("o/a#1 null"), ("UNKNOWN".into(), "none".into(), true));
        assert_eq!(class("o/a#1 "), ("UNKNOWN".into(), "none".into(), true));
        // NEGATIVE CONTROL: a read of another PR leaves this one as the search read it
        assert_eq!(
            class("o/a#12 false"),
            ("UNKNOWN".into(), "none".into(), true)
        );
    }

    #[test]
    fn prs_class_each_open_pr_and_keep_the_idle_branches() {
        let r = PrsIn {
            prs: vals(PRS),
            items: vals(ITEMS),
            branches: vals(BRANCHES),
            lim: one("{}"),
            off: vec!["off".into()],
            forgejo: Vec::new(),
            mergeable: Vec::new(),
        };
        assert_eq!(
            prs(1_796_688_000, &r).unwrap().to_json(),
            r#"{"as_of":1796688000,"bounds":{"idle_h":24,"blocked_h":4,"window_d":30},"prs":[{"ref":"o/off#1","branch":"x","draft":false,"created":"2026-12-07T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":null,"mergeable":"MERGEABLE","checks":"PENDING","idle_h":24,"owner":null,"class":"off"},{"ref":"o/a#2","branch":"x","draft":true,"created":"2026-12-07T00:00:00Z","updated":"2026-12-07T00:00:00.123Z","commit":"2026-12-07T00:00:00Z","mergeable":"MERGEABLE","checks":"SUCCESS","idle_h":24,"owner":null,"class":"aged"},{"ref":"o/a#3","branch":"x","draft":false,"created":"2026-10-01T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T00:00:00Z","mergeable":"MERGEABLE","checks":"SUCCESS","idle_h":24,"owner":{"slug":"i2","state":"queued"},"class":"none"},{"ref":"o/a#4","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-06T23:00:00.5Z","mergeable":"MERGEABLE","checks":"SUCCESS","idle_h":25,"owner":{"slug":"i2","state":"queued"},"class":"none"},{"ref":"o/a#5","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"CONFLICTING","checks":"SUCCESS","idle_h":5,"owner":{"slug":"i3","state":"running"},"class":"blocked"},{"ref":"o/a#6","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"CONFLICTING","checks":"FAILURE","idle_h":5,"owner":{"slug":"i5","state":"queued"},"class":"none"},{"ref":"o/a#7","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T23:00:00Z","mergeable":"MERGEABLE","checks":"PENDING","idle_h":1,"owner":{"slug":"i5","state":"queued"},"class":"none"},{"ref":"o/a#8","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-06T00:00:00Z","mergeable":"MERGEABLE","checks":"SUCCESS","idle_h":48,"owner":null,"class":"stranded"},{"ref":"o/a#9","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"MERGEABLE","checks":"FAILURE","idle_h":5,"owner":{"slug":"i8","state":"review"},"class":"blocked"},{"ref":"o/a#10","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"MERGEABLE","checks":"EXPECTED","idle_h":5,"owner":{"slug":"i9","state":"running"},"class":"blocked"}],"branches":[{"repo":"o/a","branch":"old","sha":"s","commit":"2026-12-06T00:00:00Z","kind":"pushed","idle_h":48}],"unread":[]}"#
        );
        assert_eq!(pr_repos(&r.prs).unwrap(), ["a", "off"]);
        assert_eq!(pr_repos(&vals(r##"{"ref":"#1"}"##)).unwrap(), ["null"]);
        // jq fails to index the ranks with a missing state, but only for an item with a ref
        assert!(owners(&vals(r#"{"slug":"i","pr":"o/a#2"}"#), &[], &[]).is_err());
        assert!(
            owners(&vals(r#"{"slug":"i","pr":"","state":null}"#), &[], &[])
                .unwrap()
                .is_empty()
        );
        // a draft never reads the window, so a window that is no number still classes it aged
        let draft = PrsIn {
            prs: vals(
                r#"{"ref":"o/a#2","draft":true,"created":"x","updated":"2026-12-07T00:00:00Z"}"#,
            ),
            items: Vec::new(),
            branches: Vec::new(),
            lim: one(r#"{"pr_window_d":"x"}"#),
            off: Vec::new(),
            forgejo: Vec::new(),
            mergeable: Vec::new(),
        };
        let j = prs(1_796_688_000, &draft).unwrap();
        let Value::Arr(ps) = j.at("prs") else {
            panic!("prs is no array")
        };
        assert_eq!(ps[0].at("class").as_str(), Some("aged"));
        assert!(pr_repos(&vals(r#"{"ref":""}"#)).is_err());
        let lim = one(r#"{"pr_idle_h_max":72,"pr_window_d":null}"#);
        let r = PrsIn { lim, ..r };
        let j = prs(1_796_688_000, &r).unwrap();
        assert_eq!(
            j.at("bounds").to_json(),
            r#"{"idle_h":72,"blocked_h":4,"window_d":30}"#
        );
        assert_eq!(j.at("branches").to_json(), "[]");
    }

    #[test]
    fn a_land_step_and_a_review_item_stacked_on_a_live_one_own_their_prs() {
        // Each PR conflicting and idle 48h, so with no owner it is stranded and with a review
        // owner it is stranded too: the two owners dispatch counts (pr_twin_pick, stack_held).
        let pr = |n: u32| {
            format!(
                r#"{{"ref":"o/a#{n}","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-06T00:00:00Z","commit":"2026-12-06T00:00:00Z","mergeable":"CONFLICTING","checks":"SUCCESS"}}"#
            )
        };
        let items = r#"{"slug":"land-1","state":"queued","title":null,"task":"\n  Land PR O/A#1 (branch b): agent-land 1\nmore","after":"x"}
{"slug":"s2","state":"review","pr":"O/a#2","after":"gone b3"}
{"slug":"b3","state":"running","pr":"o/a#3"}
{"slug":"s4","state":"review","pr":"o/a#4","after":"s2"}
{"slug":"s5","state":"review","pr":"o/a#5","after":"b6"}
{"slug":"b6","state":"review","open_pr":"o/a#99"}
{"slug":"s7","state":"review","pr":"o/a#7","after":"d8"}
{"slug":"d8","state":"done"}
{"slug":"t9","state":"queued","title":"landing o/a#9"}"#;
        let r = PrsIn {
            prs: vals(&(1..=9).map(pr).collect::<Vec<_>>().join("\n")),
            items: vals(items),
            branches: Vec::new(),
            lim: one("{}"),
            off: Vec::new(),
            forgejo: Vec::new(),
            mergeable: Vec::new(),
        };
        let j = prs(1_796_688_000, &r).unwrap();
        let Value::Arr(ps) = j.at("prs") else {
            panic!("prs is no array")
        };
        let got: Vec<String> = ps
            .iter()
            .map(|p| {
                format!(
                    "{} {} {}",
                    p.at("ref").text(),
                    p.at("owner").to_json(),
                    p.at("class").text()
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                r#"o/a#1 {"slug":"land-1","state":"queued"} none"#,
                r#"o/a#2 {"slug":"s2","state":"review","stacked":"b3"} none"#,
                // the stack's head, green and idle past blocked_h with its running item: the one red
                r#"o/a#3 {"slug":"b3","state":"running"} blocked"#,
                // stacked on s2, a review item whose own PR is open: the red is s2's, if any
                r#"o/a#4 {"slug":"s4","state":"review","stacked":"s2"} none"#,
                // NEGATIVE CONTROLS: a blocker in review with no open PR, or closed, holds nothing
                r#"o/a#5 {"slug":"s5","state":"review"} stranded"#,
                "o/a#6 null stranded",
                r#"o/a#7 {"slug":"s7","state":"review"} stranded"#,
                "o/a#8 null stranded",
                // not the word land
                "o/a#9 null stranded",
            ]
        );
    }

    #[test]
    fn a_queued_validate_item_owns_the_pr_it_reviews() {
        // green, idle 48h, its author in review after agent-land exit 5 (ar-9842: Kblack0610/freelance#1)
        let pr = r#"{"ref":"o/a#1","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-06T00:00:00Z","commit":"2026-12-06T00:00:00Z","mergeable":"MERGEABLE","checks":"SUCCESS"}"#;
        let author = r#"{"slug":"a","state":"review","pr":"o/a#1"}"#;
        let class = |items: String| {
            let r = PrsIn {
                prs: vals(pr),
                items: vals(&items),
                branches: Vec::new(),
                lim: one("{}"),
                off: Vec::new(),
                forgejo: Vec::new(),
                mergeable: Vec::new(),
            };
            let p = prs(1_796_688_000, &r).unwrap().at("prs").items()[0].clone();
            format!("{} {}", p.at("owner").to_json(), p.at("class").text())
        };
        let got = |validate: &str| class(format!("{author}\n{validate}"));
        let got_first = |validate: &str| class(format!("{validate}\n{author}"));
        assert_eq!(
            got(r#"{"slug":"v","state":"queued","review_pr":"O/a#1","after":"a"}"#),
            r#"{"slug":"v","state":"queued"} none"#
        );
        // NEGATIVE CONTROLS: a validate item of another PR, or one parked in review or done, owns nothing,
        // listed before its author too (first of equals) and stacked on it by after:
        assert_eq!(
            got(r#"{"slug":"v","state":"queued","review_pr":"o/a#2","after":"a"}"#),
            r#"{"slug":"a","state":"review"} stranded"#
        );
        for st in ["review", "done"] {
            let v = format!(r#"{{"slug":"v","state":"{st}","review_pr":"o/a#1","after":"a"}}"#);
            assert_eq!(got(&v), r#"{"slug":"a","state":"review"} stranded"#);
            assert_eq!(got_first(&v), r#"{"slug":"a","state":"review"} stranded"#);
        }
    }

    #[test]
    fn a_bare_ref_of_a_forgejo_repo_owns_its_forgejo_pr_and_not_the_github_mirrors() {
        // o/a#4 open on Forgejo (host h) and on its GitHub mirror; the item recorded it bare, as
        // agent-land does
        let pr = |r: &str| {
            format!(
                r#"{{"ref":"{r}","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-06T00:00:00Z","mergeable":"MERGEABLE","checks":"SUCCESS"}}"#
            )
        };
        let r = PrsIn {
            prs: vals(&[pr("h/o/a#4"), pr("o/a#4"), pr("o/b#4")].join("\n")),
            items: vals(r#"{"slug":"i","state":"running","pr":"o/a#4"}"#),
            branches: Vec::new(),
            lim: one("{}"),
            off: Vec::new(),
            forgejo: vec!["h/o/a".into()],
            mergeable: Vec::new(),
        };
        let classes = |j: &Value| -> Vec<String> {
            let Value::Arr(ps) = j.at("prs") else {
                panic!("prs is no array")
            };
            ps.iter()
                .map(|p| format!("{} {}", p.at("ref").text(), p.at("class").text()))
                .collect()
        };
        let j = prs(1_796_688_000, &r).unwrap();
        assert_eq!(
            classes(&j),
            ["h/o/a#4 blocked", "o/a#4 mirror", "o/b#4 stranded"]
        );
        assert_eq!(canon_ref("O/A#4", &r.forgejo), "h/o/a#4");
        assert_eq!(canon_ref("h/o/a#4", &r.forgejo), "h/o/a#4");
        assert_eq!(canon_ref("o/b#4", &r.forgejo), "o/b#4");
        // NEGATIVE CONTROL: with o/a not a Forgejo repo, the bare ref owns the GitHub PR again
        let r = PrsIn {
            forgejo: Vec::new(),
            mergeable: Vec::new(),
            ..r
        };
        let j = prs(1_796_688_000, &r).unwrap();
        assert_eq!(
            classes(&j),
            ["h/o/a#4 stranded", "o/a#4 blocked", "o/b#4 stranded"]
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
}
