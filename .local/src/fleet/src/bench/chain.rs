//! fleet-bench chain's link KPIs (lib/chain.sh chain_links and chain_release), over the reads the
//! bash gathers. The rules that decide who owns a started row (row_owned), which epic has landed
//! (epic_landed) and which done item is a canary (run_mode_is) stay in the shared jq libs
//! fleet-dispatch reads too (.local/lib plan-phases.sh, epic-landed.jq, run-types.sh): chain.sh
//! asks them and hands the answers in (`orphans`, `epics`, `canary`), so no second copy of a
//! rule lives here. A source with no input reads `?`.

use crate::clock;
use crate::json::{self, Value};
use std::collections::{HashMap, HashSet};

/// A KPI the source of which could not be read (a `None` input) prints `?`.
const UNREAD: &str = "?";

/// One chain_links reading: the clock and windows, and each source as the bash read it
/// (`None` where its command did not answer).
pub struct Links {
    pub t: i64,
    pub days: i64,
    pub fix: i64,
    pub grace: i64,
    pub items: Option<Value>,
    pub done: Option<Value>,
    pub feed: Option<Value>,
    pub projects: Option<Value>,
    pub ci: Option<Value>,
    pub reopens: Value,
    /// `<project>:<id>` of each started agent row no owner holds (row_owned), from the jq home.
    pub orphans: Option<Value>,
    /// The epics epic_landed reads as landed (a JSON array of names), from the jq home.
    pub epics: Option<Value>,
    /// The indices of `done` items run_mode_is("canary") accepts, from the jq home.
    pub canary: HashSet<usize>,
}

/// A number as jq interpolates it, `?` for none.
fn shown(v: Option<String>) -> String {
    v.unwrap_or_else(|| UNREAD.into())
}

/// `ratio` (3 places, null over none) read through `// "-"`: the share over nothing is `-`.
fn share(a: usize, b: usize) -> String {
    if b == 0 {
        "-".into()
    } else {
        json::num((a as f64 / b as f64 * 1000.0).round() / 1000.0)
    }
}

/// jq's `fromdateiso8601`: `%Y-%m-%dT%H:%M:%SZ` and nothing else (a fraction fails, where
/// the queue's `ep` cuts it first).
fn fromdate(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if (0..b.len().saturating_sub(1)).any(|i| b[i] == b'.' && b[i + 1].is_ascii_digit()) {
        return None;
    }
    clock::iso_epoch(s)
}

/// `(<field> // "") | fromdateiso8601? // null` of an item.
fn stamp(item: &Value, field: &str) -> Option<i64> {
    item.at(field).as_str().and_then(fromdate)
}

/// The window test of `done` rows: finished after `cut`, an unreadable stamp as 0.
fn finished_after(item: &Value, cut: i64) -> bool {
    stamp(item, "finished").unwrap_or(0) > cut
}

fn landed(item: &Value) -> bool {
    item.at("outcome").as_str() == Some("landed")
}

/// jq's `rowkey`: the `<project>:<id>` board row an item works, its `row` or the `board:` it
/// came from; only a string counts (`rowkey | strings`).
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

/// jq's `prkeys`: every `owner/repo#N` an item names in `pr` and `prs`, owner/repo#N or a pull
/// URL, lowercase.
fn prkeys(item: &Value) -> Vec<String> {
    let text: Vec<&str> = ["pr", "prs"]
        .iter()
        .filter_map(|k| item.at(k).as_str())
        .collect();
    scan_prs(&text.join(" ").to_ascii_lowercase())
}

fn name_byte(c: u8) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'.' | b'-')
}

/// The run of `name_byte`s starting at `i`.
fn run(b: &[u8], i: usize) -> usize {
    b[i..].iter().take_while(|&&c| name_byte(c)).count()
}

/// One `([a-z0-9_.-]+/[a-z0-9_.-]+)(?:#|/pulls?/)([0-9]+)` match at `i`: its key and end.
fn pr_at(b: &[u8], i: usize) -> Option<(String, usize)> {
    let a = run(b, i);
    let j = i + a;
    if a == 0 || b.get(j) != Some(&b'/') {
        return None;
    }
    let r = run(b, j + 1);
    let k = j + 1 + r;
    if r == 0 {
        return None;
    }
    let sep = if b.get(k) == Some(&b'#') {
        1
    } else if b[k..].starts_with(b"/pull/") {
        6
    } else if b[k..].starts_with(b"/pulls/") {
        7
    } else {
        return None;
    };
    let d = k + sep;
    let n = b[d..].iter().take_while(|c| c.is_ascii_digit()).count();
    if n == 0 {
        return None;
    }
    let repo = String::from_utf8_lossy(&b[i..k]).into_owned();
    Some((
        format!("{repo}#{}", String::from_utf8_lossy(&b[d..d + n])),
        d + n,
    ))
}

/// jq's `scan` of that pattern: each leftmost match, the next search starting where it ended.
fn scan_prs(s: &str) -> Vec<String> {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        match pr_at(b, i) {
            Some((key, end)) => {
                out.push(key);
                i = end;
            }
            None => i += 1,
        }
    }
    out
}

/// jq's `itemkey` of a CI row: the lowercase `owner/repo#N` it names.
fn itemkey(row: &Value) -> Result<String, String> {
    let repo = match row.at("repo") {
        v if !v.truthy() => "",
        Value::Str(s) => s.as_str(),
        _ => return Err("chain-links: a CI row's repo is no string".into()),
    };
    let parts: Vec<&str> = repo.split('/').collect();
    let last = &parts[parts.len().saturating_sub(2)..];
    Ok(format!(
        "{}#{}",
        last.join("/").to_ascii_lowercase(),
        row.at("number").text()
    ))
}

/// ledger_coverage and untracked_merged_prs: of the claimed PRs merged in the window (since the
/// later of `days` back and the watermark `fix`), how many an item (active or done) names. `None` while any of the three reads is missing.
fn coverage(l: &Links) -> Result<Option<(usize, usize)>, String> {
    let (Some(a), Some(d), Some(c)) = (&l.items, &l.done, &l.ci) else {
        return Ok(None);
    };
    let refs: HashSet<String> = a.items().iter().chain(d.items()).flat_map(prkeys).collect();
    let lo = (l.t - l.days * 86400).max(l.fix) as f64;
    let (mut hit, mut total) = (0, 0);
    for row in c
        .items()
        .iter()
        .filter(|r| merged_between(r, lo, l.t as f64))
    {
        hit += usize::from(refs.contains(&itemkey(row)?));
        total += 1;
    }
    Ok(Some((hit, total)))
}

/// A claimed merge in the window: a numeric `merged_epoch` after `lo` and at or before `hi`
/// (jq's order puts a string or an object past any number, so only a number passes both bounds).
fn merged_between(row: &Value, lo: f64, hi: f64) -> bool {
    row.at("merged_epoch")
        .as_f64()
        .is_some_and(|m| m > lo && m <= hi)
}

/// jq's `ownerless` on an active item: running, in review or waiting, with no session, and not marked
/// `ask_pending` (items_owned: a waiting item whose `ask:` tag names a pending ask, which is its owner) or
/// `validate_live` (a review item with an active validate item, by its `validate:` or one `after:` it: that review's session lands it, ar-9895).
fn ownerless(item: &Value) -> bool {
    let empty = |k: &str| item.or(k, &Value::Str(String::new())) == &Value::Str(String::new());
    item.at("mode").as_str() != Some("job")
        && item.at("state").as_str() != Some("queued")
        && empty("session")
        && empty("sessions")
        && item.at("ask_pending") != &Value::Bool(true)
        && item.at("validate_live") != &Value::Bool(true)
}

fn agent_rows(feed: &Value) -> Vec<&Value> {
    let rows = feed.at("rows").items();
    rows.iter()
        .filter(|r| r.at("owner").as_str() == Some("agent"))
        .collect()
}

/// A row whose `tags` is missing or null has none, so it carries no `of/` tag (jq's `.tags[]?`).
fn has_of_tag(row: &Value) -> bool {
    row.at("tags")
        .items()
        .iter()
        .filter_map(Value::as_str)
        .any(|t| t.starts_with("of/"))
}

/// epic_linked_share: of the agent rows dispatch can link (automation on, no epic), the share
/// that carry an `of/` tag. A row with null or missing `tags` counts as linkable and unlinked.
fn epic_linked(l: &Links) -> Option<String> {
    let (feed, _) = l.feed.as_ref().zip(l.projects.as_ref())?;
    let linkable: Vec<&Value> = agent_rows(feed)
        .into_iter()
        .filter(|r| {
            r.at("automation") != &Value::Bool(false) && r.at("type").as_str() != Some("epic")
        })
        .collect();
    Some(share(
        linkable.iter().filter(|r| has_of_tag(r)).count(),
        linkable.len(),
    ))
}

/// The newest day a child of each parent was done in the window (the feed's done rows, a dup
/// close took no work), keyed by the lowercase parent id.
fn kid_closed(feed: &Value) -> HashMap<String, Value> {
    let mut out: HashMap<String, Value> = HashMap::new();
    for r in feed.at("done").items() {
        if r.at("state").as_str() != Some("done") || r.at("dup") != &Value::Null {
            continue;
        }
        let closed = r.at("closed");
        for tag in r
            .or("tags", &Value::Arr(vec![]))
            .items()
            .iter()
            .filter_map(Value::as_str)
        {
            let Some(parent) = tag.strip_prefix("of/") else {
                continue;
            };
            let slot = out
                .entry(parent.to_ascii_lowercase())
                .or_insert(Value::Null);
            if json::cmp(slot, closed).is_lt() {
                *slot = closed.clone();
            }
        }
    }
    out
}

/// A row's `reopened:<UTC second>` marker token (notes ptask reopen stamps it in the shared
/// store) as epoch seconds; 0 when it has none or it does not read.
fn reopened_at(row: &Value) -> i64 {
    let mut rest = match row.at("marker") {
        Value::Str(m) => m.as_str(),
        _ => "",
    };
    while let Some(i) = rest.find("reopened:") {
        let tail = &rest[i + "reopened:".len()..];
        let tok: &str = tail.split(' ').next().unwrap_or("");
        if !tok.is_empty() {
            return fromdate(tok).unwrap_or(0);
        }
        rest = tail;
    }
    0
}

/// What merged_open_rows reads of the queue and board: the rows an item works, the open rows
/// by key, the open parents and the day each parent's newest child closed.
struct Open<'a> {
    worked: HashSet<String>,
    open: HashMap<String, &'a Value>,
    parents: &'a Value,
    kids: HashMap<String, Value>,
}

fn open_reads<'a>(items: &Value, feed: &'a Value) -> Result<Option<Open<'a>>, String> {
    let parents = feed.at("open_of");
    if !matches!(parents, Value::Obj(_)) {
        return Ok(None);
    }
    let mut worked = HashSet::new();
    for it in items.items() {
        worked.extend(rowkey(it).map(|k| k.to_ascii_lowercase()));
        let takes = match it.at("takes") {
            t if !t.truthy() => "",
            Value::Str(t) => t.as_str(),
            _ => return Err("chain-links: an item's takes is no string".into()),
        };
        worked.extend(
            takes
                .split(' ')
                .filter(|w| !w.is_empty())
                .map(str::to_ascii_lowercase),
        );
    }
    let open = feed
        .at("rows")
        .items()
        .iter()
        .map(|r| {
            (
                format!("{}:{}", r.at("project").text(), r.at("id").text()),
                r,
            )
        })
        .collect();
    Ok(Some(Open {
        worked,
        open,
        parents,
        kids: kid_closed(feed),
    }))
}

/// Whether the landed item that finished at `f` left its row `key` open by a lost close.
fn lost_close(o: &Open, l: &Links, key: &str, f: Option<i64>) -> bool {
    let Some(row) = o.open.get(key) else {
        return false;
    };
    let id = key.rsplit(':').next().unwrap_or("").to_ascii_lowercase();
    if o.worked.contains(&key.to_ascii_lowercase()) || o.parents.at(&id) != &Value::Null {
        return false;
    }
    let Some(f) = f else { return true };
    let seen = l
        .reopens
        .at(key)
        .as_f64()
        .unwrap_or(0.0)
        .max(reopened_at(row) as f64);
    if seen > f as f64 {
        return false;
    }
    let newest = o.kids.get(&id).unwrap_or(&Value::Null);
    let newest = if newest.truthy() {
        newest.clone()
    } else {
        Value::Str(String::new())
    };
    row.at("requested") != &Value::Bool(true)
        || json::cmp(&newest, &Value::Str(clock::local_day(f))).is_lt()
}

/// merged_open_rows: done items with merge proof whose row is still open, not reopened after the
/// item finished, no item works it, no open row names it parent, outside the reap's grace.
fn merged_open(l: &Links) -> Result<Option<usize>, String> {
    let (Some(a), Some(d), Some(b)) = (&l.items, &l.done, &l.feed) else {
        return Ok(None);
    };
    let Some(o) = open_reads(a, b)? else {
        return Ok(None);
    };
    let mut n = 0;
    for it in d.items().iter().filter(|i| landed(i)) {
        let f = stamp(it, "finished");
        if f.is_some_and(|f| f < l.fix || f > l.t - l.grace) {
            continue;
        }
        n += usize::from(rowkey(it).is_some_and(|k| lost_close(&o, l, &k, f)));
    }
    Ok(Some(n))
}

/// uncaused_close_share: of the items finished in the window, how many failed with no end reason
/// and are no canary (a canary's run is an eval, not work).
fn uncaused(l: &Links) -> Option<String> {
    let d = l.done.as_ref()?;
    let cut = l.t - l.days * 86400;
    let w: Vec<(usize, &Value)> = d
        .items()
        .iter()
        .enumerate()
        .filter(|(_, i)| finished_after(i, cut))
        .collect();
    let bad = w.iter().filter(|(k, i)| {
        i.at("status").as_str() == Some("failed")
            && i.or("end_reason", &Value::Str(String::new())) == &Value::Str(String::new())
            && !l.canary.contains(k)
    });
    Some(share(bad.count(), w.len()))
}

/// requested_unstarted_h: the hours the oldest open `#requested` agent row has waited (0 for none).
fn requested_h(l: &Links) -> Result<Option<String>, String> {
    let Some(feed) = &l.feed else { return Ok(None) };
    let dated = |s: &str| {
        s.len() == 10
            && s.bytes().enumerate().all(|(i, c)| {
                if i == 4 || i == 7 {
                    c == b'-'
                } else {
                    c.is_ascii_digit()
                }
            })
    };
    let oldest = feed
        .at("rows")
        .items()
        .iter()
        .filter(|r| {
            r.at("owner").as_str() == Some("agent")
                && r.at("requested").truthy()
                && r.at("state").as_str() == Some("open")
        })
        .filter(|r| r.at("since").as_str().is_some_and(dated))
        .min_by(|a, b| {
            ["since", "project", "id"]
                .iter()
                .map(|k| json::cmp(a.at(k), b.at(k)))
                .find(|o| o.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    let Some(r) = oldest else {
        return Ok(Some("0".into()));
    };
    let since = r.at("since").text();
    let e = fromdate(&format!("{since}T00:00:00Z"))
        .ok_or(format!("chain-links: {since} is no date"))?;
    Ok(Some(json::num(((l.t - e) as f64 / 3600.0).floor())))
}

/// A cost field as jq's `tonumber?` reads it: a number, or a string in the plain decimal form a
/// cost is written in (Rust's own `parse` would also take `inf`, `nan`, `+1` and `.5`).
fn cost(v: &Value) -> Option<f64> {
    match v {
        Value::Num(n) | Value::Lit(n, _) => Some(*n),
        Value::Str(s) if json::plain_decimal(s) => s.parse::<f64>().ok(),
        _ => None,
    }
}

/// cost_per_merged_item: the mean dollars of the items that landed in the window, cents rounded.
fn cost_per_item(l: &Links) -> Option<String> {
    let d = l.done.as_ref()?;
    let cut = l.t - l.days * 86400;
    let sums: Vec<f64> = d
        .items()
        .iter()
        .filter(|i| landed(i) && finished_after(i, cut))
        .filter_map(|i| {
            let got: Vec<f64> = ["cost_usd", "gateway_cost_usd"]
                .iter()
                .filter_map(|k| cost(i.at(k)))
                .collect();
            (!got.is_empty()).then(|| got.iter().sum())
        })
        .collect();
    if sums.is_empty() {
        return None;
    }
    let mean = sums.iter().sum::<f64>() / sums.len() as f64;
    Some(json::num((mean * 100.0).round() / 100.0))
}

/// The ten link KPIs as `key=value` lines, in the order KPI_CHAIN lists them.
pub fn lines(l: &Links) -> Result<Vec<String>, String> {
    let cov = coverage(l)?;
    let rows = [
        ("ledger_coverage", shown(cov.map(|(h, t)| share(h, t)))),
        (
            "untracked_merged_prs",
            shown(cov.map(|(h, t)| (t - h).to_string())),
        ),
        (
            "board_orphan_started",
            shown(l.orphans.as_ref().map(Value::to_json)),
        ),
        (
            "merged_open_rows",
            shown(merged_open(l)?.map(|n| n.to_string())),
        ),
        (
            "ownerless_running",
            shown(l.items.as_ref().map(|a| {
                a.items()
                    .iter()
                    .filter(|i| ownerless(i))
                    .count()
                    .to_string()
            })),
        ),
        ("epic_linked_share", shown(epic_linked(l))),
        (
            "landed_unverified",
            shown(l.epics.as_ref().map(|e| e.items().len().to_string())),
        ),
        ("uncaused_close_share", shown(uncaused(l))),
        ("requested_unstarted_h", shown(requested_h(l)?)),
        ("cost_per_merged_item", shown(cost_per_item(l))),
    ];
    Ok(rows.iter().map(|(k, v)| format!("{k}={v}")).collect())
}

/// chain_release's two lines from release_kpis' `{overdue, drift}`.
pub fn release_lines(rel: &Value) -> Vec<String> {
    let n = |k: &str| json::num(rel.at(k).len());
    vec![
        format!("release_overdue={}", n("overdue")),
        format!("version_tag_drift={}", n("drift")),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    const T: i64 = 1_800_000_000;

    fn links() -> Links {
        Links {
            t: T,
            days: 7,
            fix: 0,
            grace: 0,
            items: Some(v("[]")),
            done: Some(v("[]")),
            feed: Some(v(r#"{"rows":[],"open_of":{},"done":[]}"#)),
            projects: Some(v("[]")),
            ci: Some(v("[]")),
            reopens: v("{}"),
            orphans: Some(v("[]")),
            epics: Some(v("[]")),
            canary: HashSet::new(),
        }
    }

    fn at(l: &Links, key: &str) -> String {
        let all = lines(l).unwrap();
        all.iter()
            .find_map(|x| x.strip_prefix(&format!("{key}=")))
            .unwrap()
            .to_string()
    }

    #[test]
    fn prkeys_read_a_ref_and_a_pull_url_and_skip_a_bare_number() {
        let it = v(
            r#"{"pr":"Owner/Repo#12","prs":"https://github.com/o/r/pull/7 and 99 and a/b/pulls/3"}"#,
        );
        assert_eq!(prkeys(&it), ["owner/repo#12", "o/r#7", "a/b#3"]);
        assert!(prkeys(&v(r##"{"pr":"#5"}"##)).is_empty());
    }

    #[test]
    fn coverage_counts_the_ci_rows_an_item_names() {
        let mut l = links();
        l.items = Some(v(r#"[{"pr":"o/r#1"}]"#));
        l.done = Some(v(r#"[{"prs":"https://github.com/o/r/pull/2"}]"#));
        l.ci = Some(v(
            r#"[{"repo":"x/O/R","number":1,"merged_epoch":1000},{"repo":"o/r","number":2,"merged_epoch":1000},{"repo":"o/r","number":3,"merged_epoch":1000}]"#,
        ));
        l.t = 1000;
        assert_eq!(at(&l, "ledger_coverage"), "0.667");
        assert_eq!(at(&l, "untracked_merged_prs"), "1");
        // a merge at or before the window's start, after now, or with no epoch is not counted
        l.fix = 1000 - 1;
        l.ci = Some(v(
            r#"[{"repo":"o/r","number":3,"merged_epoch":999},{"repo":"o/r","number":4,"merged_epoch":1001},{"repo":"o/r","number":5},{"repo":"o/r","number":6,"merged_epoch":1000}]"#,
        ));
        assert_eq!(at(&l, "untracked_merged_prs"), "1");
        l.fix = 0;
        l.ci = None;
        assert_eq!(at(&l, "ledger_coverage"), "?");
        l.ci = Some(v("[]"));
        assert_eq!(at(&l, "ledger_coverage"), "-");
    }

    #[test]
    fn an_unread_source_reads_a_question_mark_and_the_orphans_pass_through() {
        let mut l = links();
        l.orphans = Some(v(r#"["dotfiles:ar-1","x:y"]"#));
        assert_eq!(at(&l, "board_orphan_started"), r#"["dotfiles:ar-1","x:y"]"#);
        l.orphans = None;
        assert_eq!(at(&l, "board_orphan_started"), "?");
        l.feed = None;
        assert_eq!(at(&l, "requested_unstarted_h"), "?");
        l.items = None;
        assert_eq!(at(&l, "ownerless_running"), "?");
    }

    #[test]
    fn ownerless_counts_a_running_item_with_no_session() {
        let mut l = links();
        l.items = Some(v(
            r#"[{"state":"running","session":""},{"state":"running","session":"s"},{"state":"queued"},{"mode":"job","state":"running"},{"state":"review","sessions":"a b"}]"#,
        ));
        assert_eq!(at(&l, "ownerless_running"), "1");
    }

    #[test]
    fn ownerless_skips_a_waiting_item_gated_on_a_pending_ask() {
        let mut l = links();
        l.items = Some(v(
            r#"[{"state":"waiting","ask_pending":true},{"state":"waiting","ask_pending":false},{"state":"waiting"}]"#,
        ));
        assert_eq!(at(&l, "ownerless_running"), "2");
    }

    #[test]
    fn ownerless_skips_a_review_item_its_live_validate_item_owns() {
        let mut l = links();
        l.items = Some(v(
            r#"[{"state":"review","validate_live":true},{"state":"review","validate_live":false},{"state":"review"}]"#,
        ));
        assert_eq!(at(&l, "ownerless_running"), "2");
    }

    #[test]
    fn a_landed_item_whose_row_stayed_open_is_a_lost_close() {
        let mut l = links();
        let f = clock::utc_z(T - 3600);
        l.done = Some(v(&format!(
            r#"[{{"outcome":"landed","row":"p:r1","finished":"{f}"}},{{"outcome":"landed","row":"p:r2","finished":"{f}"}},{{"outcome":"cancelled","row":"p:r1","finished":"{f}"}}]"#
        )));
        l.feed = Some(v(
            r#"{"rows":[{"project":"p","id":"r1","owner":"agent","state":"open"},{"project":"p","id":"r2","owner":"agent","state":"open"}],"open_of":{"r2":1},"done":[]}"#,
        ));
        assert_eq!(at(&l, "merged_open_rows"), "1");
        // an item that works the row, or a reopen after the finish, is no lost close
        l.items = Some(v(r#"[{"row":"P:R1"}]"#));
        assert_eq!(at(&l, "merged_open_rows"), "0");
        l.items = Some(v("[]"));
        l.reopens = v(&format!(r#"{{"p:r1":{}}}"#, T - 60));
        assert_eq!(at(&l, "merged_open_rows"), "0");
        // finished inside the reap's grace, or before the fix watermark, is not counted
        l.reopens = v("{}");
        l.grace = 7200;
        assert_eq!(at(&l, "merged_open_rows"), "0");
        l.grace = 0;
        l.fix = T;
        assert_eq!(at(&l, "merged_open_rows"), "0");
        // no open_of in the feed: the parents are unread
        l.fix = 0;
        l.feed = Some(v(r#"{"rows":[]}"#));
        assert_eq!(at(&l, "merged_open_rows"), "?");
    }

    #[test]
    fn a_requested_parent_with_a_child_done_since_is_no_lost_close() {
        let mut l = links();
        let f = clock::utc_z(T - 3600);
        l.done = Some(v(&format!(
            r#"[{{"outcome":"landed","row":"p:r1","finished":"{f}"}}]"#
        )));
        let day = clock::local_day(T - 3600);
        let rows = r#"[{"project":"p","id":"r1","owner":"agent","state":"open","requested":true}]"#;
        l.feed = Some(v(&format!(
            r#"{{"rows":{rows},"open_of":{{}},"done":[{{"state":"done","closed":"{day}","tags":["of/R1"]}}]}}"#
        )));
        assert_eq!(at(&l, "merged_open_rows"), "0");
        l.feed = Some(v(&format!(
            r#"{{"rows":{rows},"open_of":{{}},"done":[{{"state":"done","dup":1,"closed":"{day}","tags":["of/r1"]}}]}}"#
        )));
        assert_eq!(at(&l, "merged_open_rows"), "1");
    }

    #[test]
    fn reopened_at_reads_the_first_marker_token() {
        let t = clock::utc_z(T);
        assert_eq!(
            reopened_at(&v(&format!(r#"{{"marker":"run:1 reopened:{t}"}}"#))),
            T
        );
        assert_eq!(
            reopened_at(&v(r#"{"marker":"reopened: x reopened:nope"}"#)),
            0
        );
        assert_eq!(reopened_at(&v("{}")), 0);
    }

    #[test]
    fn requested_unstarted_h_is_the_oldest_request_in_whole_hours() {
        let mut l = links();
        assert_eq!(at(&l, "requested_unstarted_h"), "0");
        let day = clock::utc_z(T - 90_000)[..10].to_string();
        l.feed = Some(v(&format!(
            r#"{{"rows":[{{"owner":"agent","requested":true,"state":"open","since":"2999-01-01","project":"a","id":"1"}},{{"owner":"agent","requested":true,"state":"open","since":"{day}","project":"b","id":"2"}},{{"owner":"agent","requested":true,"state":"doing","since":"2000-01-01"}},{{"owner":"human","requested":true,"state":"open","since":"2000-01-01"}}]}}"#
        )));
        let e = fromdate(&format!("{day}T00:00:00Z")).unwrap();
        assert_eq!(
            at(&l, "requested_unstarted_h"),
            ((T - e) / 3600).to_string()
        );
    }

    #[test]
    fn the_uncaused_share_leaves_out_a_canary_and_an_item_outside_the_window() {
        let mut l = links();
        let (new, old) = (clock::utc_z(T - 60), clock::utc_z(T - 30 * 86400));
        l.done = Some(v(&format!(
            r#"[{{"status":"failed","finished":"{new}"}},{{"status":"failed","end_reason":"x","finished":"{new}"}},{{"status":"failed","finished":"{new}"}},{{"status":"failed","finished":"{old}"}},{{"status":"ok","finished":"{new}"}}]"#
        )));
        l.canary = HashSet::from([2]);
        assert_eq!(at(&l, "uncaused_close_share"), "0.25");
        l.done = Some(v("[]"));
        assert_eq!(at(&l, "uncaused_close_share"), "-");
    }

    #[test]
    fn a_cost_string_reads_only_as_a_plain_decimal() {
        for (t, want) in [
            ("0.25", Some(0.25)),
            ("3", Some(3.0)),
            ("inf", None),
            ("nan", None),
            ("+1", None),
            (".5", None),
            ("1e2", None),
            ("x", None),
        ] {
            assert_eq!(cost(&Value::Str(t.to_string())), want, "{t}");
        }
    }

    #[test]
    fn the_cost_is_the_mean_of_the_landed_items_that_priced() {
        let mut l = links();
        let new = clock::utc_z(T - 60);
        l.done = Some(v(&format!(
            r#"[{{"outcome":"landed","finished":"{new}","cost_usd":1.5,"gateway_cost_usd":"0.25"}},{{"outcome":"landed","finished":"{new}","cost_usd":"x"}},{{"outcome":"landed","finished":"{new}","cost_usd":2}},{{"outcome":"failed","finished":"{new}","cost_usd":50}}]"#
        )));
        assert_eq!(at(&l, "cost_per_merged_item"), "1.88");
        l.done = Some(v("[]"));
        assert_eq!(at(&l, "cost_per_merged_item"), "?");
    }

    #[test]
    fn the_epic_link_share_and_the_landed_count_come_from_the_feed_and_the_jq_home() {
        let mut l = links();
        l.feed = Some(v(
            r#"{"rows":[{"owner":"agent","tags":["of/e1"]},{"owner":"agent","tags":[]},{"owner":"agent","type":"epic","tags":[]},{"owner":"agent","automation":false,"tags":[]},{"owner":"human","tags":[]}]}"#,
        ));
        assert_eq!(at(&l, "epic_linked_share"), "0.5");
        l.epics = Some(v(r#"["a","b","c"]"#));
        assert_eq!(at(&l, "landed_unverified"), "3");
        l.epics = None;
        assert_eq!(at(&l, "landed_unverified"), "?");
        l.projects = None;
        assert_eq!(at(&l, "epic_linked_share"), "?");
    }

    #[test]
    fn release_lines_count_the_overdue_and_the_drift() {
        let r = v(r#"{"overdue":[{"project":"a"},{"project":"b"}],"drift":[]}"#);
        assert_eq!(
            release_lines(&r),
            ["release_overdue=2", "version_tag_drift=0"]
        );
    }
}
