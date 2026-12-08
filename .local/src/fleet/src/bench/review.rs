//! fleet-bench review (lib/review.sh): the CI rows of merged PRs and the open-PR report. `merged`
//! lists the PRs a review counts, `keep_newest` drops a recounted PR's older row, `ci_row` folds one
//! PR's ledger runs into its row, `sections` and `sections_table` sum those rows by repo section, and
//! `open_prs` classes the open PRs and idle branches. review.sh keeps the gh, Forgejo and ledger
//! reads and hands their output here; each prints what the jq it replaced printed.

use crate::clock;
use crate::json::{self, Value};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt::Write as _;

type R<T> = Result<T, String>;

fn obj(kv: Vec<(&str, Value)>) -> Value {
    Value::Obj(kv.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

fn count(x: usize) -> Value {
    Value::Num(x as f64)
}

fn epoch_num(t: i64) -> Value {
    Value::Num(t as f64)
}

/// `.k` where jq can take it: on an object, or null (every key null); anything else fails.
fn idx<'a>(v: &'a Value, k: &str) -> R<&'a Value> {
    match v {
        Value::Obj(_) | Value::Null => Ok(v.at(k)),
        _ => Err(format!("cannot index {} with {k}", v.to_json())),
    }
}

/// `.[]` (and `map`): an array's items, an object's values; anything else fails.
fn each(v: &Value) -> R<Vec<&Value>> {
    match v {
        Value::Arr(a) => Ok(a.iter().collect()),
        Value::Obj(kv) => Ok(kv.iter().map(|(_, v)| v).collect()),
        _ => Err(format!("cannot iterate over {}", v.to_json())),
    }
}

/// `. + {k: v}`: the key's value replaced where it stands, else added last.
fn put(o: &mut Value, k: &str, v: Value) -> R<()> {
    match o {
        Value::Obj(kv) => {
            match kv.iter_mut().rev().find(|(x, _)| x == k) {
                Some(e) => e.1 = v,
                None => kv.push((k.to_owned(), v)),
            }
            Ok(())
        }
        Value::Null => {
            *o = obj(vec![(k, v)]);
            Ok(())
        }
        _ => Err(format!("cannot add an object to {}", o.to_json())),
    }
}

/// jq's `split(sep)` on a string: the empty string splits to nothing.
fn split(s: &str, sep: char) -> Vec<&str> {
    if s.is_empty() {
        Vec::new()
    } else {
        s.split(sep).collect()
    }
}

/// JQ_LIB's `key`: `"\(.repo)#\(.number)"`.
fn key(v: &Value) -> R<String> {
    Ok(format!(
        "{}#{}",
        idx(v, "repo")?.text(),
        idx(v, "number")?.text()
    ))
}

/// JQ_LIB's `claimed`: `(.session_id // "") != ""`.
fn claimed(v: &Value) -> bool {
    let s = v.at("session_id");
    s.truthy() && s.as_str() != Some("")
}

/// `fromdateiso8601` on a value: a string clock::fromdate reads, else it fails.
fn date(v: &Value) -> R<i64> {
    v.as_str()
        .and_then(clock::fromdate)
        .ok_or_else(|| format!("{} is not a time fromdateiso8601 reads", v.to_json()))
}

/// prs_json's `epoch`: a gh time with its fraction cut (clock::iso_epoch).
fn epoch(v: &Value) -> R<i64> {
    v.as_str()
        .and_then(clock::iso_epoch)
        .ok_or_else(|| format!("{} is not a time epoch reads", v.to_json()))
}

/// One `@tsv` cell: a string with `\`, tab, newline and return escaped, null empty.
fn tsv(v: &Value) -> R<String> {
    Ok(match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Num(n) => json::num(*n),
        Value::Str(s) => s
            .replace('\\', "\\\\")
            .replace('\t', "\\t")
            .replace('\n', "\\n")
            .replace('\r', "\\r"),
        _ => return Err(format!("{} is not valid in a tsv row", v.to_json())),
    })
}

/// The PRs one outcome row says merged at `since` or later: `{repo, number, session_id, merged}`.
fn outcome_merges(row: &Value, since: i64, out: &mut Vec<Value>) -> R<()> {
    let none = Value::Arr(Vec::new());
    for pr in each(row.or("prs", &none))? {
        if idx(pr, "state")?.as_str() != Some("MERGED") || pr.at("merged_at") == &Value::Null {
            continue;
        }
        let m = date(pr.at("merged_at"))?;
        if m >= since {
            out.push(obj(vec![
                ("repo", pr.at("repo").clone()),
                ("number", pr.at("number").clone()),
                ("session_id", row.at("session_id").clone()),
                ("merged", epoch_num(m)),
            ]));
        }
    }
    Ok(())
}

/// The PRs a repo's PR store lists as merged at `since` or later, claimed by no session.
fn listed_merges(repo: &str, prs: &Value, since: i64, out: &mut Vec<Value>) -> R<()> {
    for pr in each(prs)? {
        let at = idx(pr, "merged_at")?;
        if !at.truthy() {
            continue;
        }
        let m = date(at)?;
        if m >= since {
            out.push(obj(vec![
                ("repo", Value::Str(repo.to_owned())),
                ("number", pr.at("number").clone()),
                ("session_id", Value::Str(String::new())),
                ("merged", epoch_num(m)),
            ]));
        }
    }
    Ok(())
}

/// merged_new's list: each PR merged at `since` or later that outcome `rows` or the PR stores
/// `listed` (repo, its store's array) name, once each (the first by key), that the CI rows `ci`
/// have no row for yet, or only an unclaimed one it now has a session for, or an old one from
/// before its repo in `cfg` had sections. An unclaimed PR keeps the session its old row had.
/// Lines of `repo, number, merged, session_id`, tab-separated.
pub fn merged(
    since: i64,
    cfg: &Value,
    ci: &[Value],
    rows: &[Value],
    listed: &[(String, Value)],
) -> R<String> {
    let mut prs = Vec::new();
    for row in rows {
        outcome_merges(row, since, &mut prs)?;
    }
    for (repo, list) in listed {
        listed_merges(repo, list, since, &mut prs)?;
    }
    let mut keyed = prs
        .into_iter()
        .map(|p| Ok((key(&p)?, p)))
        .collect::<R<Vec<_>>>()?;
    keyed.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    keyed.dedup_by(|later, first| later.0 == first.0);
    let (mut old, mut have) = (BTreeMap::new(), BTreeMap::new());
    for c in ci {
        let k = key(c)?;
        let Value::Str(repo) = c.at("repo") else {
            return Err(format!(
                "a CI row's repo {} is not a string",
                c.at("repo").to_json()
            ));
        };
        if idx(cfg, repo)? == &Value::Null || c.at("sections") != &Value::Null {
            have.insert(k.clone(), c);
        }
        old.insert(k, c);
    }
    let mut out = String::new();
    for (k, mut p) in keyed {
        if !claimed(&p) {
            let s = old.get(&k).map_or(&Value::Null, |c| c.at("session_id"));
            let s = if s.truthy() {
                s.clone()
            } else {
                Value::Str(String::new())
            };
            put(&mut p, "session_id", s)?;
        }
        if have.get(&k).is_some_and(|row| claimed(row) || !claimed(&p)) {
            continue;
        }
        let cells = ["repo", "number", "merged", "session_id"].map(|f| tsv(p.at(f)));
        let [a, b, c, d] = cells;
        let _ = writeln!(out, "{}\t{}\t{}\t{}", a?, b?, c?, d?);
    }
    Ok(out)
}

/// ci_keep_newest: the last row of each PR, by key, then all by merged_epoch, one a line.
pub fn keep_newest(ci: Vec<Value>) -> R<String> {
    let mut keyed = ci
        .into_iter()
        .map(|c| Ok((key(&c)?, c)))
        .collect::<R<Vec<_>>>()?;
    keyed.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    // group_by then last: a later row of the same key takes the kept slot
    keyed.dedup_by(|later, kept| {
        let same = later.0 == kept.0;
        if same {
            std::mem::swap(later, kept);
        }
        same
    });
    keyed.sort_by(|a, b| json::cmp(a.1.at("merged_epoch"), b.1.at("merged_epoch")));
    Ok(keyed.iter().map(|(_, c)| c.to_json() + "\n").collect())
}

const RED: [&str; 3] = ["failure", "timed_out", "startup_failure"];

fn red(conclusion: &Value) -> bool {
    conclusion.as_str().is_some_and(|c| RED.contains(&c))
}

/// One ledger run as pr_ci reads it: started falls back to created, updated to started.
struct Run<'a> {
    conclusion: &'a Value,
    path: &'a Value,
    sha: &'a Value,
    started: &'a Value,
    updated: &'a Value,
}

/// The runs of `runs` (schedules-sync runs) created from `start` to `merged`.
fn window(runs: &Value, start: i64, merged: i64) -> R<Vec<Run<'_>>> {
    let mut out = Vec::new();
    for r in each(runs)? {
        let created = idx(r, "created_at")?;
        let started = r.or("started_at", created);
        let run = Run {
            conclusion: r.at("conclusion"),
            path: r.at("path"),
            sha: r.at("sha"),
            started,
            updated: r.or("ended_at", started),
        };
        let c = date(created)?;
        if c >= start && c <= merged {
            out.push(run);
        }
    }
    Ok(out)
}

/// pr_ci's `section($roots)`: the first root whose parts (`*` matches any) lead `path`'s with more
/// after, as deep as that root; `other` when none does.
fn section_of(path: &str, roots: &Value) -> R<String> {
    let c = split(path, '/');
    for root in each(roots)? {
        let Value::Str(root) = root else {
            return Err(format!(
                "a sections root {} is not a string",
                root.to_json()
            ));
        };
        let r = split(root, '/');
        if c.len() > r.len() && r.iter().zip(&c).all(|(a, b)| *a == "*" || a == b) {
            return Ok(c[..r.len()].join("/"));
        }
    }
    Ok("other".into())
}

/// What a repo with sections `s` adds to a CI row: the sections `paths` touch, and its gate
/// workflow's runs, reds, minutes and green heads a later commit replaced.
fn gate_fields(s: &Value, runs: &[Run], paths: &str) -> R<Vec<(&'static str, Value)>> {
    let gate = idx(s, "gate")?;
    let g: Vec<&Run> = runs.iter().filter(|r| r.path == gate).collect();
    let mut sections = Vec::new();
    for p in paths.split('\n').filter(|p| !p.is_empty()) {
        sections.push(section_of(p, idx(s, "roots")?)?);
    }
    sections.sort();
    sections.dedup();
    let mut secs = 0;
    for r in &g {
        secs += date(r.updated)? - date(r.started)?;
    }
    let mut green: Vec<&Value> = g
        .iter()
        .filter(|r| r.conclusion.as_str() == Some("success"))
        .map(|r| r.sha)
        .collect();
    green.sort_by(|a, b| json::cmp(a, b));
    green.dedup_by(|a, b| json::cmp(a, b).is_eq());
    Ok(vec![
        (
            "sections",
            Value::Arr(sections.into_iter().map(Value::Str).collect()),
        ),
        ("gate_runs", count(g.len())),
        (
            "gate_red",
            count(g.iter().filter(|r| red(r.conclusion)).count()),
        ),
        ("gate_min", Value::Num((secs as f64 / 60.0).round())),
        ("green_lost", count(green.len().saturating_sub(1))),
    ])
}

/// What pr_ci reads of one PR besides its JSON: its repo, number and claiming session.
pub struct Pr<'a> {
    pub repo: &'a str,
    pub number: Value,
    pub sid: &'a str,
}

/// pr_ci's row for PR `p` (`pr` its gh or Forgejo JSON): its size and the ledger `runs` on its
/// branch from its first commit to merge; a repo with sections in `cfg` adds `gate_fields` over
/// the changed `paths`, one a line.
pub fn ci_row(p: Pr, cfg: &Value, pr: &Value, runs: &Value, paths: &str) -> R<Value> {
    let none = Value::Arr(Vec::new());
    let mut start = date(idx(pr, "createdAt")?)?;
    for c in each(pr.or("commits", &none))? {
        start = start.min(date(idx(c, "committedDate")?)?);
    }
    let merged = date(pr.at("mergedAt"))?;
    let r = window(runs, start, merged)?;
    let mut row = obj(vec![
        ("repo", Value::Str(p.repo.to_owned())),
        ("number", p.number),
        ("session_id", Value::Str(p.sid.to_owned())),
        ("merged_epoch", epoch_num(merged)),
        ("merged_at", Value::Str(clock::local_iso(merged))),
        ("additions", pr.at("additions").clone()),
        ("deletions", pr.at("deletions").clone()),
        ("ci_runs", count(r.len())),
        (
            "ci_red",
            count(r.iter().filter(|r| red(r.conclusion)).count()),
        ),
    ]);
    let s = idx(cfg, p.repo)?;
    if s != &Value::Null {
        for (k, v) in gate_fields(s, &r, paths)? {
            put(&mut row, k, v)?;
        }
    }
    Ok(row)
}

/// sections_json's per-PR share of the session that claims it: its cost, tokens and work minutes
/// split evenly over the PRs it merged, by PR key; of two sessions, the first.
fn shares(sessions: &[Value]) -> R<BTreeMap<String, Value>> {
    let none = Value::Arr(Vec::new());
    let per = |v: &Value, n: usize| match v {
        Value::Num(x) => Ok(Value::Num(x / n as f64)),
        v if !v.truthy() => Ok(Value::Null),
        v => Err(format!("{} cannot be divided", v.to_json())),
    };
    let mut out = BTreeMap::new();
    for s in sessions {
        let work = idx(idx(s, "time_use")?, "work_min")?;
        let mut m = Vec::new();
        for pr in each(s.or("prs", &none))? {
            if idx(pr, "state")?.as_str() == Some("MERGED") {
                m.push(pr);
            }
        }
        if m.is_empty() {
            continue;
        }
        let share = obj(vec![
            ("cost", per(s.at("cost_usd"), m.len())?),
            ("tokens", per(s.at("tokens_total"), m.len())?),
            ("work", per(work, m.len())?),
        ]);
        for pr in m {
            out.entry(key(pr)?).or_insert_with(|| share.clone());
        }
    }
    Ok(out)
}

/// A CI row in the sections window and the share of its session, if one claims it.
struct Row<'a> {
    pr: &'a Value,
    share: Option<&'a Value>,
}

/// JQ_LIB's `ratio($a; $b)`: null for no `b`, else to three places.
fn ratio(a: f64, b: usize) -> Value {
    if b == 0 {
        Value::Null
    } else {
        Value::Num((a / b as f64 * 1000.0).round() / 1000.0)
    }
}

/// JQ_LIB's `total(.k)`: the sum of `k` over `rows`, a missing one 0.
fn total(rows: &[&Row], k: &str) -> R<f64> {
    rows.iter().try_fold(0.0, |sum, r| match r.pr.at(k) {
        Value::Num(x) => Ok(sum + x),
        v if !v.truthy() => Ok(sum),
        v => Err(format!("{k} {} is not a number", v.to_json())),
    })
}

/// sections_json's `mean(.share.k)`: over the rows a session claims with a number there.
fn mean(rows: &[&Row], k: &str) -> Value {
    let xs: Vec<f64> = rows
        .iter()
        .filter_map(|r| match r.share?.at(k) {
            Value::Num(x) => Some(*x),
            _ => None,
        })
        .collect();
    ratio(xs.iter().sum(), xs.len())
}

/// sections_json's `stats` over `rows`.
fn stats(rows: &[&Row]) -> R<Vec<(String, Value)>> {
    let zero = Value::Num(0.0);
    let g: Vec<&Row> = rows
        .iter()
        .copied()
        .filter(|r| json::cmp(r.pr.or("gate_runs", &zero), &zero).is_gt())
        .collect();
    let first_try = g.iter().filter(|r| r.pr.at("gate_red") == &zero).count();
    let tokens = match mean(rows, "tokens") {
        Value::Num(x) => Value::Num(x.round()),
        v => v,
    };
    let kv = vec![
        ("prs", count(rows.len())),
        ("gated", count(g.len())),
        (
            "with_session",
            count(rows.iter().filter(|r| r.share.is_some()).count()),
        ),
        ("first_try", ratio(first_try as f64, g.len())),
        ("reds_per_pr", ratio(total(&g, "gate_red")?, g.len())),
        ("gate_min_per_pr", ratio(total(&g, "gate_min")?, g.len())),
        (
            "gate_h",
            Value::Num((total(&g, "gate_min")? / 60.0).round()),
        ),
        ("green_lost", Value::Num(total(rows, "green_lost")?)),
        ("cost_per_pr", mean(rows, "cost")),
        ("tokens_per_pr", tokens),
        ("work_min_per_pr", mean(rows, "work")),
    ];
    Ok(kv.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

/// sections_json's `sections`: `stats` per section a row names, the most gate hours first, then
/// the most PRs.
fn by_section(rows: &[Row]) -> R<Vec<Value>> {
    let mut pairs: Vec<(&Value, &Row)> = Vec::new();
    for r in rows {
        for s in each(idx(r.pr, "sections")?)? {
            pairs.push((s, r));
        }
    }
    pairs.sort_by(|a, b| json::cmp(a.0, b.0));
    let mut groups: Vec<(&Value, Vec<&Row>)> = Vec::new();
    for (s, r) in pairs {
        match groups.last_mut() {
            Some((g, rs)) if json::cmp(g, s).is_eq() => rs.push(r),
            _ => groups.push((s, vec![r])),
        }
    }
    let mut out = Vec::new();
    for (s, rs) in groups {
        let mut kv = vec![("section".to_owned(), s.clone())];
        kv.extend(stats(&rs)?);
        out.push(Value::Obj(kv));
    }
    // sort_by(-.gate_h, -.prs); both are numbers stats wrote
    let rank = |v: &Value| match (v.at("gate_h"), v.at("prs")) {
        (Value::Num(h), Value::Num(n)) => (*h, *n),
        _ => (0.0, 0.0),
    };
    out.sort_by(|a, b| rank(b).partial_cmp(&rank(a)).unwrap_or(Ordering::Equal));
    Ok(out)
}

/// sections_json: what each section cost over the `days` up to `t`, from the CI rows `ci` with
/// sections and the outcome `sessions` that claim them.
pub fn sections(t: i64, days: i64, sessions: &[Value], ci: &[Value]) -> R<Value> {
    let claim = shares(sessions)?;
    let (lo, hi) = (epoch_num(t - days * 86_400), epoch_num(t));
    let mut rows = Vec::new();
    for c in ci {
        if idx(c, "sections")? == &Value::Null {
            continue;
        }
        let e = c.at("merged_epoch");
        if json::cmp(e, &lo).is_gt() && json::cmp(e, &hi).is_le() {
            rows.push(Row {
                pr: c,
                share: claim.get(&key(c)?),
            });
        }
    }
    let all: Vec<&Row> = rows.iter().collect();
    Ok(obj(vec![
        ("days", epoch_num(days)),
        ("all", Value::Obj(stats(&all)?)),
        ("sections", Value::Arr(by_section(&rows)?)),
    ]))
}

/// sections_table's cells: `-` for null; minutes whole, dollars to cents, tokens in millions.
fn dash(v: &Value, f: impl Fn(f64) -> String) -> String {
    match v {
        Value::Null => "-".into(),
        Value::Num(x) => f(*x),
        v => v.text(),
    }
}

fn table_line(name: &str, s: &Value) -> String {
    let mins = |x: f64| json::num(x.round());
    format!(
        "| {name} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
        s.at("prs").text(),
        dash(s.at("first_try"), json::num),
        dash(s.at("reds_per_pr"), json::num),
        dash(s.at("gate_min_per_pr"), mins),
        s.at("gate_h").text(),
        s.at("green_lost").text(),
        dash(s.at("cost_per_pr"), |x| format!(
            "${}",
            json::num((x * 100.0).round() / 100.0)
        )),
        dash(s.at("tokens_per_pr"), |x| format!(
            "{}M",
            json::num((x / 1_000_000.0 * 10.0).round() / 10.0)
        )),
        dash(s.at("work_min_per_pr"), mins),
    )
}

/// sections_table: the sections report `r` as a table, the first `top` sections (all for 0).
pub fn sections_table(r: &Value, top: i64) -> String {
    let mut out = String::from("| Section | PRs | First try | Gate reds per PR | Gate min per PR | Gate h | Greens lost | Cost per PR | Tokens per PR | Work min per PR |\n|---|---|---|---|---|---|---|---|---|---|\n");
    out += &table_line("All PRs", r.at("all"));
    let secs = r.at("sections").items();
    let shown = match usize::try_from(top) {
        Ok(n) if n > 0 => &secs[..secs.len().min(n)],
        _ => secs,
    };
    for s in shown {
        out += &table_line(&s.at("section").text(), s);
    }
    let all = r.at("all");
    let _ = writeln!(
        out,
        "\n- A PR counts in every section it touches, so sections sum past All PRs. Greens lost is a green head a later commit replaced, for any reason. Gate columns cover the {} PRs that ran a gate, and cost, tokens and work the {} of {} a session claims.",
        all.at("gated").text(),
        all.at("with_session").text(),
        all.at("prs").text()
    );
    if top > 0 && secs.len() as i64 > top {
        let _ = writeln!(
            out,
            "- {} more: `fleet-bench sections`.",
            secs.len() as i64 - top
        );
    }
    out
}

/// prs_json's owners: per PR ref, the live item naming it in pr: or open_pr: that is furthest
/// along (running, queued, waiting, then the rest; the first of a tie), as `{slug, state}`.
fn owners(items: &[Value]) -> R<BTreeMap<String, (u8, Value)>> {
    let shown = |v: &Value| if v.truthy() { v.text() } else { String::new() };
    let mut own: BTreeMap<String, (u8, Value)> = BTreeMap::new();
    for i in items {
        let (pr, open) = (idx(i, "pr")?, idx(i, "open_pr")?);
        if !pr.truthy() && !open.truthy() {
            continue;
        }
        let refs = format!("{} {}", shown(pr), shown(open));
        let state = i.at("state");
        for r in refs.split([' ', ',']).filter(|r| !r.is_empty()) {
            let rank = match state.as_str() {
                Some("running") => 0,
                Some("queued") => 1,
                Some("waiting") => 2,
                Some(_) => 3,
                None => {
                    return Err(format!(
                        "an item's state {} is not a string",
                        state.to_json()
                    ))
                }
            };
            if own.get(r).is_none_or(|(k, _)| rank < *k) {
                let o = obj(vec![
                    ("slug", i.at("slug").clone()),
                    ("state", state.clone()),
                ]);
                own.insert(r.to_owned(), (rank, o));
            }
        }
    }
    Ok(own)
}

/// The bounds prs_json classes by: KPI_THRESHOLDS' pr_idle_h_max, pr_blocked_h_max and
/// pr_window_d, or 24, 4 and 30.
fn bounds(lim: &Value) -> R<Value> {
    let mut kv = Vec::new();
    for (k, from, d) in [
        ("idle_h", "pr_idle_h_max", 24.0),
        ("blocked_h", "pr_blocked_h_max", 4.0),
        ("window_d", "pr_window_d", 30.0),
    ] {
        let v = idx(lim, from)?;
        kv.push((k, if v.truthy() { v.clone() } else { Value::Num(d) }));
    }
    Ok(obj(kv))
}

/// The repo name of a PR ref as adopt-prs resolves it: the last part of owner/repo.
fn repo_name(rf: &str) -> R<Value> {
    let head = split(rf, '#')
        .into_iter()
        .next()
        .ok_or("a PR ref is empty")?;
    Ok(split(head, '/')
        .last()
        .map_or(Value::Null, |n| Value::Str((*n).to_owned())))
}

/// One open PR with idle_h, owner and class added (prs_json says what each class means).
fn class_pr(
    p: &Value,
    t: i64,
    b: &Value,
    own: &BTreeMap<String, (u8, Value)>,
    off: &[&Value],
) -> R<Value> {
    let mut p = p.clone();
    let idle = (t - epoch(p.or("commit", idx(&p, "updated")?))?).div_euclid(3600);
    let Value::Str(rf) = idx(&p, "ref")? else {
        return Err(format!(
            "a PR ref {} is not a string",
            p.at("ref").to_json()
        ));
    };
    let owner = own.get(rf).map_or(Value::Null, |(_, o)| o.clone());
    let name = repo_name(rf)?;
    put(&mut p, "idle_h", epoch_num(idle))?;
    put(&mut p, "owner", owner.clone())?;
    let ostate = owner.at("state").as_str();
    let orphan = owner == Value::Null || ostate == Some("review");
    let worked = matches!(ostate, Some("running" | "queued"));
    let checks = p.at("checks").as_str();
    let stuck = matches!(checks, Some("PENDING" | "EXPECTED"))
        || !worked
            && (matches!(checks, Some("FAILURE" | "ERROR"))
                || p.at("mergeable").as_str() == Some("CONFLICTING"));
    let old = p.at("draft").truthy() || {
        let Value::Num(w) = b.at("window_d") else {
            return Err(format!(
                "pr_window_d {} is not a number",
                b.at("window_d").to_json()
            ));
        };
        (t - epoch(p.at("created"))?) as f64 > w * 86_400.0
    };
    let past = |k: &str| json::cmp(&epoch_num(idle), b.at(k)).is_ge();
    let class = if off.contains(&&name) {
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
    put(&mut p, "class", Value::Str(class.into()))?;
    Ok(p)
}

/// prs_json: the open PRs `prs` classed at `t`, owned by the queue `items`, with the bounds from
/// `lim` and the repo names whose project is off in `off`; and the pushed `branches` idle past the
/// idle bound.
pub fn open_prs(
    t: i64,
    lim: &Value,
    off: &Value,
    prs: &[Value],
    items: &[Value],
    branches: &[Value],
) -> R<Value> {
    let b = bounds(lim)?;
    let own = owners(items)?;
    let off = each(off)?;
    let classed = prs
        .iter()
        .map(|p| class_pr(p, t, &b, &own, &off))
        .collect::<R<Vec<_>>>()?;
    let mut idle_branches = Vec::new();
    for br in branches {
        let mut br = br.clone();
        let idle = (t - epoch(idx(&br, "commit")?)?).div_euclid(3600);
        put(&mut br, "idle_h", epoch_num(idle))?;
        if json::cmp(&epoch_num(idle), b.at("idle_h")).is_ge() {
            idle_branches.push(br);
        }
    }
    Ok(obj(vec![
        ("as_of", epoch_num(t)),
        ("bounds", b),
        ("prs", Value::Arr(classed)),
        ("branches", Value::Arr(idle_branches)),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap_or_else(|| panic!("not JSON: {s}"))
    }

    fn vs(s: &str) -> Vec<Value> {
        json::stream(s).map(|r| r.unwrap().0).collect()
    }

    #[test]
    fn merged_counts_each_pr_once_and_recounts_a_claim() {
        let since = clock::fromdate("2026-12-01T00:00:00Z").unwrap();
        let cfg = v(r#"{"o/s":{"repo":"o/s","gate":"g","roots":["src/*"]}}"#);
        let rows = vs(concat!(
            r#"{"session_id":"s1","prs":[{"repo":"o/a","number":1,"state":"MERGED","merged_at":"2026-12-02T00:00:00Z"},"#,
            r#"{"repo":"o/a","number":2,"state":"OPEN","merged_at":null},{"repo":"o/s","number":7,"state":"MERGED","merged_at":"2026-12-03T00:00:00Z"},"#,
            r#"{"repo":"o/a","number":3,"state":"MERGED","merged_at":"2026-11-01T00:00:00Z"}]}"#
        ));
        let listed = vec![(
            "o/s".to_string(),
            v(
                r#"[{"number":7,"merged_at":"2026-12-03T00:00:00Z"},{"number":8,"merged_at":"2026-12-04T00:00:00Z"},{"number":9,"merged_at":null}]"#,
            ),
        )];
        let ci = vs(concat!(
            r#"{"repo":"o/s","number":7,"session_id":"","sections":["src/x"]}"#,
            "\n",
            r#"{"repo":"o/s","number":8,"session_id":"old","sections":["src/x"]}"#,
            "\n",
            r#"{"repo":"o/a","number":1,"session_id":"s1"}"#
        ));
        let got = merged(since, &cfg, &ci, &rows, &listed).unwrap();
        assert_eq!(got, "o/s\t7\t1796256000\ts1\n");
        let got = merged(since, &cfg, &[], &rows, &listed).unwrap();
        assert_eq!(
            got,
            "o/a\t1\t1796169600\ts1\no/s\t7\t1796256000\ts1\no/s\t8\t1796342400\t\n"
        );
        assert!(merged(since, &cfg, &vs(r#"{"repo":1,"number":2}"#), &rows, &listed).is_err());
    }

    #[test]
    fn keep_newest_keeps_the_last_row_of_each_pr_by_merge() {
        let ci = vs(concat!(
            r#"{"repo":"o/a","number":2,"merged_epoch":5,"n":"old"}"#,
            r#"{"repo":"o/a","number":1,"merged_epoch":9}"#,
            r#"{"repo":"o/a","number":2,"merged_epoch":5,"n":"new"}"#
        ));
        assert_eq!(
            keep_newest(ci).unwrap(),
            "{\"repo\":\"o/a\",\"number\":2,\"merged_epoch\":5,\"n\":\"new\"}\n{\"repo\":\"o/a\",\"number\":1,\"merged_epoch\":9}\n"
        );
    }

    #[test]
    fn section_of_takes_the_first_root_a_path_runs_past() {
        let roots = v(r#"["src/*", "docs", ""]"#);
        assert_eq!(section_of("src/a/b.rs", &roots).unwrap(), "src/a");
        assert_eq!(section_of("src/a", &roots).unwrap(), "");
        assert_eq!(section_of("docs/x.md", &roots).unwrap(), "docs");
        assert_eq!(section_of("x", &v(r#"["docs"]"#)).unwrap(), "other");
        assert!(section_of("x", &v("[1]")).is_err());
        assert!(section_of("x", &Value::Null).is_err());
    }

    #[test]
    fn ci_row_counts_the_runs_from_first_commit_to_merge() {
        let cfg = v(r#"{"o/s":{"gate":".github/workflows/t.yml","roots":["src/*"]}}"#);
        let pr = v(concat!(
            r#"{"createdAt":"2026-12-01T01:00:00Z","mergedAt":"2026-12-01T05:00:00Z","additions":3,"deletions":1,"#,
            r#""commits":[{"committedDate":"2026-12-01T00:30:00Z"}]}"#
        ));
        let runs = v(concat!(
            r#"[{"conclusion":"failure","path":".github/workflows/t.yml","sha":"a","created_at":"2026-12-01T01:00:00Z","started_at":"2026-12-01T01:00:00Z","ended_at":"2026-12-01T01:10:00Z"},"#,
            r#"{"conclusion":"success","path":".github/workflows/t.yml","sha":"a","created_at":"2026-12-01T02:00:00Z","ended_at":"2026-12-01T02:20:00Z"},"#,
            r#"{"conclusion":"success","path":".github/workflows/t.yml","sha":"b","created_at":"2026-12-01T03:00:00Z"},"#,
            r#"{"conclusion":"timed_out","path":"other.yml","sha":"b","created_at":"2026-12-01T04:00:00Z"},"#,
            r#"{"conclusion":"failure","path":"other.yml","sha":"z","created_at":"2026-11-30T00:00:00Z"}]"#
        ));
        let p = Pr {
            repo: "o/s",
            number: v("4"),
            sid: "s",
        };
        let row = ci_row(p, &cfg, &pr, &runs, "src/a/x\nsrc/a/y\nREADME\n").unwrap();
        let mut want = obj(vec![
            ("repo", v(r#""o/s""#)),
            ("number", v("4")),
            ("session_id", v(r#""s""#)),
            ("merged_epoch", v("1796101200")),
        ]);
        let merged_at = Value::Str(clock::local_iso(1_796_101_200));
        for (k, x) in [
            ("merged_at", merged_at),
            ("additions", v("3")),
            ("deletions", v("1")),
            ("ci_runs", v("4")),
            ("ci_red", v("2")),
            ("sections", v(r#"["other","src/a"]"#)),
            ("gate_runs", v("3")),
            ("gate_red", v("1")),
            ("gate_min", v("30")),
            ("green_lost", v("1")),
        ] {
            put(&mut want, k, x).unwrap();
        }
        assert_eq!(row, want);
        let p = Pr {
            repo: "o/a",
            number: v("4"),
            sid: "",
        };
        let row = ci_row(p, &cfg, &pr, &runs, "").unwrap();
        assert_eq!(row.at("sections"), &Value::Null, "no sections repo");
        let p = Pr {
            repo: "o/a",
            number: v("4"),
            sid: "",
        };
        assert!(ci_row(p, &cfg, &v(r#"{"createdAt":"x"}"#), &runs, "").is_err());
    }

    #[test]
    fn sections_share_a_sessions_cost_over_the_prs_it_merged() {
        let t = 10_000_000;
        let sessions = vs(concat!(
            r#"{"cost_usd":3,"tokens_total":3000001,"time_use":{"work_min":null},"prs":[{"repo":"o/s","number":1,"state":"MERGED"},{"repo":"o/s","number":2,"state":"MERGED"},{"repo":"o/s","number":3,"state":"MERGED"}]}"#,
            r#"{"cost_usd":100,"tokens_total":null,"time_use":null,"prs":[{"repo":"o/s","number":1,"state":"MERGED"}]}"#
        ));
        let ci = vs(concat!(
            r#"{"repo":"o/s","number":1,"merged_epoch":9999999,"sections":["a","b"],"gate_runs":2,"gate_red":0,"gate_min":90,"green_lost":1}"#,
            r#"{"repo":"o/s","number":2,"merged_epoch":9999998,"sections":["b"],"gate_runs":1,"gate_red":2,"gate_min":30,"green_lost":0}"#,
            r#"{"repo":"o/s","number":4,"merged_epoch":9999997,"sections":["b"],"gate_runs":0}"#,
            r#"{"repo":"o/s","number":5,"merged_epoch":1,"sections":["b"],"gate_runs":1}"#,
            r#"{"repo":"o/a","number":6,"merged_epoch":9999999,"gate_runs":1}"#
        ));
        let got = sections(t, 7, &sessions, &ci).unwrap().to_json();
        assert_eq!(
            got,
            concat!(
                r#"{"days":7,"all":{"prs":3,"gated":2,"with_session":2,"first_try":0.5,"reds_per_pr":1,"gate_min_per_pr":60,"gate_h":2,"green_lost":1,"cost_per_pr":1,"tokens_per_pr":1000000,"work_min_per_pr":null},"#,
                r#""sections":[{"section":"b","prs":3,"gated":2,"with_session":2,"first_try":0.5,"reds_per_pr":1,"gate_min_per_pr":60,"gate_h":2,"green_lost":1,"cost_per_pr":1,"tokens_per_pr":1000000,"work_min_per_pr":null},"#,
                r#"{"section":"a","prs":1,"gated":1,"with_session":1,"first_try":1,"reds_per_pr":0,"gate_min_per_pr":90,"gate_h":2,"green_lost":1,"cost_per_pr":1,"tokens_per_pr":1000000,"work_min_per_pr":null}]}"#
            )
        );
    }

    #[test]
    fn sections_table_cuts_to_top_and_counts_the_rest() {
        let r = v(concat!(
            r#"{"days":7,"all":{"prs":3,"gated":2,"with_session":1,"first_try":0.5,"reds_per_pr":null,"gate_min_per_pr":12.6,"gate_h":2,"green_lost":0,"cost_per_pr":1.005,"tokens_per_pr":1250000,"work_min_per_pr":null},"#,
            r#""sections":[{"section":"a","prs":1,"gate_h":1,"green_lost":0},{"section":"b","prs":1,"gate_h":0,"green_lost":0}]}"#
        ));
        let t = sections_table(&r, 1);
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(
            lines[2],
            "| All PRs | 3 | 0.5 | - | 13 | 2 | 0 | $1 | 1.3M | - |"
        );
        assert_eq!(lines[3], "| a | 1 | - | - | - | 1 | 0 | - | - | - |");
        assert_eq!(lines[4], "");
        assert!(lines[5].contains("cover the 2 PRs that ran a gate, and cost, tokens and work the 1 of 3 a session claims."));
        assert_eq!(lines[6], "- 1 more: `fleet-bench sections`.");
        assert_eq!(
            sections_table(&r, 0).lines().count(),
            7,
            "all sections, no more line"
        );
    }

    /// Six open PRs, one per class `open_prs` gives, for the test below.
    fn open_pr_sample() -> Vec<Value> {
        let pr = |rf: &str, extra: &str| {
            v(&format!(
                r#"{{"ref":"{rf}","draft":false,"created":"2026-12-07T00:00:00Z","updated":"2026-12-06T00:00:00.5Z","checks":"SUCCESS","mergeable":"MERGEABLE"{extra}}}"#
            ))
        };
        vec![
            pr("o/a#1", ""),
            pr(
                "o/a#2",
                r#","checks":"FAILURE","commit":"2026-12-07T18:00:00Z""#,
            ),
            pr(
                "o/a#3",
                r#","checks":"PENDING","commit":"2026-12-07T18:00:00Z""#,
            ),
            pr("o/a#4", r#","draft":true"#),
            pr("o/off#5", ""),
            pr(
                "o/a#6",
                r#","commit":"2026-12-07T23:00:00Z","created":"2026-10-01T00:00:00Z""#,
            ),
        ]
    }

    #[test]
    fn open_prs_class_by_owner_idle_and_age() {
        let t = clock::fromdate("2026-12-08T00:00:00Z").unwrap();
        let items = vs(concat!(
            r#"{"slug":"q","state":"queued","pr":"o/a#2, o/a#3"}"#,
            r#"{"slug":"r","state":"running","open_pr":"o/a#3"}"#,
            r#"{"slug":"v","state":"review","pr":"o/a#4"}"#,
            r#"{"slug":"x","state":"done"}"#
        ));
        let prs = open_pr_sample();
        let branches = vs(
            r#"{"branch":"a","commit":"2026-12-07T23:00:00Z"}{"branch":"b","commit":"2026-12-01T00:00:00Z"}"#,
        );
        let r = open_prs(
            t,
            &v(r#"{"pr_idle_h_max":null}"#),
            &v(r#"["off"]"#),
            &prs,
            &items,
            &branches,
        )
        .unwrap();
        let class: Vec<String> = r
            .at("prs")
            .items()
            .iter()
            .map(|p| p.at("class").text())
            .collect();
        assert_eq!(
            class,
            ["stranded", "none", "blocked", "aged", "off", "aged"]
        );
        let p = &r.at("prs").items()[2];
        assert_eq!(p.at("owner").to_json(), r#"{"slug":"r","state":"running"}"#);
        assert_eq!(p.at("idle_h"), &v("6"));
        assert_eq!(
            r.at("bounds").to_json(),
            r#"{"idle_h":24,"blocked_h":4,"window_d":30}"#
        );
        assert_eq!(
            r.at("branches").to_json(),
            r#"[{"branch":"b","commit":"2026-12-01T00:00:00Z","idle_h":168}]"#
        );
        let bad = vs(r#"{"slug":"s","state":null,"pr":"o/a#1"}"#);
        assert!(open_prs(t, &Value::Null, &v("[]"), &prs, &bad, &[]).is_err());
    }
}
