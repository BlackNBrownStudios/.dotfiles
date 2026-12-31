//! fleet-bench prs: the classing of the open PRs and the idle branches no
//! PR owns, over what native/prs.rs gathers (the PR search, the queue items, the pushed branches, the
//! KPI limits, the off and Forgejo repos, and each unread PR's own read of `mergeable`). Each prints
//! what the jq it replaced printed, byte for byte.

use super::review::{epoch, number, split};
use super::rollup;
use super::vals::n;
use crate::queue::admit::land_step_refs;
use crate::queue::returned::returned;
use crate::queue::store::headline;
use fleet_base::json::{self, Value};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// A PR's repo name as adopt-prs resolves it: `.ref | split("#")[0] | split("/") | last`; none
/// where jq's is null.
pub(super) fn repo_name(pr: &Value) -> Result<Option<&str>, String> {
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

/// What prs_json reads: the open PRs, the live queue items and the returned ones, the pushed branches no PR owns, the
/// KPI limits (`pr_idle_h_max`, `pr_blocked_h_max`, `pr_window_d`, `pr_queued_h_max`), the repos of projects off or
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
pub(super) fn canon_ref(r: &str, forgejo: &[String]) -> String {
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

/// An item a session works or will start on.
fn live(i: &Value) -> bool {
    matches!(i.at("state").as_str(), Some("running" | "queued"))
}

/// The refs of the open PRs whose body names the live item `i` on an `Item:` line. An item records its
/// PR only once agent-land starts on it, so between the PR's opening and its landing the body is the only
/// tie: ar-11238 ran, waiting on a CI rerun of .dotfiles#6858, while its `pr:` held only the PR it had
/// landed, and adopt-prs gave #6858 a second session whose push cancelled the rerun (ar-11358). An item
/// in any other state has no session to work it, so it owns only the PRs it records.
fn body_refs<'a>(i: &Value, prs: &'a [Value]) -> impl Iterator<Item = &'a str> {
    let slug =
        Some(fleet_base::json::field(i, "slug").to_owned()).filter(|s| live(i) && !s.is_empty());
    prs.iter()
        .filter(move |p| {
            slug.as_deref()
                .is_some_and(|s| p.at("items").items().iter().any(|x| x.as_str() == Some(s)))
        })
        .filter_map(|p| p.at("ref").as_str())
}

/// The PR refs an item names: its `pr:` and `open_pr:`, a validate item's `review_pr:` while it is running
/// or queued, and the PRs it lands as a land step, but for those it only waits for the merge of (`awaits`). A validate item lands the PR it reviews on a pass
/// (agent-land --verdict), so a live one owns the PR its author's agent-land handed over by exit 5 (ar-9842); in
/// any other state its `review_pr:` owns nothing, since nobody will run it.
pub(crate) fn item_refs(i: &Value) -> Vec<String> {
    let fields: &[&str] = if live(i) {
        &["pr", "open_pr", "review_pr"]
    } else {
        &["pr", "open_pr"]
    };
    let mut refs: Vec<String> = fields
        .iter()
        .flat_map(|f| fleet_base::json::field(i, f).split([' ', ',']))
        .filter(|r| !r.is_empty())
        .map(str::to_owned)
        .collect();
    let head = headline(i);
    let waits = fleet_base::json::field(i, "awaits").to_ascii_lowercase();
    refs.extend(
        land_step_refs(&head, &head, "")
            .into_iter()
            .filter(|r| !waits.split(' ').any(|w| r.eq_ignore_ascii_case(w))),
    );
    refs
}

/// The queue item that owns each PR ref (`item_refs` by `canon_ref`, and `body_refs`, lowercased: dispatch's pr_twin_pick matches
/// refs in any case), the one furthest along: running, queued, then any other; the
/// first of equals. An item with a ref whose state is no string fails, as jq fails to index `{running: 0, ...}` with it.
fn owners(
    items: &[Value],
    prs: &[Value],
    forgejo: &[String],
) -> Result<HashMap<String, (u8, Value)>, String> {
    let mut own: HashMap<String, (u8, Value)> = HashMap::new();
    let back: HashSet<&str> = items
        .iter()
        .filter(|i| returned(i))
        .filter_map(|i| i.at("slug").as_str())
        .collect();
    for i in items
        .iter()
        .filter(|i| i.at("state").as_str() != Some("done") || returned(i))
    {
        let refs: Vec<String> = item_refs(i)
            .iter()
            .map(|r| canon_ref(r, forgejo))
            .chain(body_refs(i, prs).map(str::to_owned))
            .map(|r| r.to_ascii_lowercase())
            .collect();
        if refs.is_empty() {
            continue;
        }
        let rank = match i.at("state") {
            Value::Str(s) => match s.as_str() {
                "running" => 0,
                "queued" => 1,
                _ => 2,
            },
            v => return Err(format!("an item's state is no string: {}", v.to_json())),
        };
        let mut who = Value::obj(vec![
            ("slug", i.at("slug").clone()),
            ("state", i.at("state").clone()),
        ]);
        if let Value::Str(_) = i.at("started") {
            who.put("started", i.at("started").clone());
        }
        if returned(i) {
            who.put("returned", i.at("row").clone());
        }
        if human_merges(i) {
            who.put("human_merges", Value::Bool(true));
        }
        waits_on(i, &back, &mut who);
        for r in refs {
            if own.get(&r).is_none_or(|(k, _)| rank < *k) {
                own.insert(r, (rank, who.clone()));
            }
        }
    }
    Ok(own)
}

/// The human merges it: stamped pr_owner human, a PR held on the human's no (held_prs, which a fix-ci
/// restamp of pr_owner leaves), or a legal-pr or auth-pr item whatever its pr_owner, as fleet-dispatch's
/// human_merges_pr (dispatch/mergeask.rs) reads it, so no watch asks an agent to land it.
fn human_merges(i: &Value) -> bool {
    fleet_base::json::field(i, "pr_owner") == "human"
        || !fleet_base::json::field(i, "held_prs").trim().is_empty()
        || crate::row_tags::human_approves(fleet_base::json::field(i, "tags"))
}

/// What a parked item waits on besides an agent, onto its owner: the approval ask dispatch files for it
/// (merge_ask in fleet-dispatch's asks.sh, `<id> <head>`), the pending approval ask filed for a review
/// or running item (native/prs.rs approval_asks: `approval_ask`), the agent-hold in force a hold: tag of one names (native/prs.rs held), and
/// the returned item a keeper keeps the PR mergeable for (`keeps`, fleet-dispatch adopt.rs).
fn waits_on(i: &Value, back: &HashSet<&str>, who: &mut Value) {
    if !fleet_base::json::field(i, "merge_ask").is_empty() {
        who.put("merge_ask", i.at("merge_ask").clone());
    }
    if back.contains(fleet_base::json::field(i, "keeps")) {
        who.put("keeps", i.at("keeps").clone());
    }
    for k in ["approval_ask", "held"] {
        if let Value::Str(_) = i.at(k) {
            who.put(k, i.at(k).clone());
        }
    }
}

fn idle_h(t: i64, at: &Value) -> Result<Value, String> {
    Ok(n(((t - epoch(at)?) as f64 / 3600.0).floor()))
}

/// The hours a running owner has held a PR without landing it: from the later of the PR's last commit
/// and the item's start. The hours before the item ran are pr-stranded's, and a lander started minutes
/// ago is no stall (ar-10910: adopted bnb-game-servers#67, idle 350h, read blocked 6 minutes into its
/// lander's run). A start that does not parse (empty, an offset epoch rejects) keeps the commit clock
/// rather than failing every PR's class.
fn ran_h(p: &Value, t: i64) -> Value {
    let idle = p.at("idle_h").clone();
    let running = p.at("owner").at("state").as_str() == Some("running");
    match p.at("owner").at("started") {
        s @ Value::Str(_) if running => match idle_h(t, s) {
            Ok(r) if json::cmp(&r, &idle) == Ordering::Less => r,
            _ => idle,
        },
        _ => idle,
    }
}

/// Whether a PR's owner leaves it with nobody to land it: no item names it, or a review item does. A review
/// item the human merges, with the merge ask dispatch filed for it (`merge_ask: <id> <head>`, fleet-dispatch
/// asks.sh), waits on the human, not an agent (ar-11823: #6855, auth-pr, read stranded 9 days while ask
/// lJByYs sat parked with them); with no ask recorded nobody was asked, so it stays stranded. So does a
/// review item a pending approval ask was filed for (`approval_ask`, as agent-land's protected-file gate files one: ar-11823,
/// home-config#2736 waiting on ask HXlnO2). So does a review item a hold: tag holds (`held`): dispatch
/// leaves its PR parked until the hold frees (ar-12197). So does a keeper (`keeps`): its green PR waits
/// for the returned item it keeps to land it from its row (ar-12812).
fn orphan(p: &Value) -> bool {
    let o = p.at("owner");
    let merges = *o.at("human_merges") == Value::Bool(true) && *o.at("merge_ask") != Value::Null;
    let asked = merges
        || ["approval_ask", "held", "keeps"]
            .iter()
            .any(|k| *o.at(k) != Value::Null);
    *o == Value::Null || o.at("state").as_str() == Some("review") && !asked
}

/// A green PR whose running item has not landed it past blocked_h is stuck too: a live item is no
/// proof of progress. On 2026-12-15, 30 such PRs sat 1 to 6 days after a forge outage while every
/// watch read their running item as the owner at work. One the human merges waits on them, and so
/// does one whose merge waits on a pending approval ask (ar-12281: .dotfiles#7521 and
/// .dotfiles-private#884 read blocked while asks N0xMTG and HGfflO waited on the human).
fn unlanded(p: &Value, checks: Option<&str>, state: &str, t: i64, b: &Value) -> bool {
    checks == Some("SUCCESS")
        && state == "running"
        && *p.at("owner").at("human_merges") != Value::Bool(true)
        && *p.at("owner").at("approval_ask") == Value::Null
        && json::cmp(&ran_h(p, t), b.at("blocked_h")) != Ordering::Less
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
    let orphan = !enqueued && orphan(&p);
    let worked = worked(&p);
    let checks = p.at("checks").as_str();
    let unlanded = unlanded(&p, checks, state, t, b);
    // A PR in GitHub's merge queue is landing with no session, whatever its item or head's rollup
    // reads: #6074 sat at queue position 1 with its running item's session ended and was classed
    // blocked (ar-10350).
    let stuck = !enqueued && (matches!(checks, Some("PENDING" | "EXPECTED")) || unlanded)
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

/// The class bounds from the KPI limits, each with its default: idle_h, blocked_h, window_d, queued_h.
pub fn bounds(lim: &Value) -> Value {
    Value::obj(vec![
        ("idle_h", lim.or("pr_idle_h_max", &n(24.0)).clone()),
        ("blocked_h", lim.or("pr_blocked_h_max", &n(4.0)).clone()),
        ("window_d", lim.or("pr_window_d", &n(30.0)).clone()),
        ("queued_h", lim.or("pr_queued_h_max", &n(4.0)).clone()),
    ])
}

/// The PR with `queued_h`, the hours since GitHub's merge queue took it, and classed queued at
/// queued_h or more. A PR in the queue is worked, so class_pr classes it mirror, off or none: none
/// is the one this can stall, as #6074 sat behind a lint-red merge group for hours with no watch
/// naming it (ar-10559). The entry can read null for a moment after the enqueue, as isInMergeQueue
/// leads it: no age then, until a later probe reads it.
fn queued(mut p: Value, t: i64, b: &Value) -> Result<Value, String> {
    let at = p.at("enqueued").clone();
    if !p.at("merge_queue").truthy() || !matches!(at, Value::Str(_)) {
        return Ok(p);
    }
    let h = idle_h(t, &at)?;
    if p.at("class").as_str() == Some("none") && json::cmp(&h, b.at("queued_h")) != Ordering::Less {
        p.put("class", Value::Str("queued".into()));
    }
    p.put("queued_h", h);
    Ok(p)
}

/// A PR someone works: its item runs or is queued, or it sits
/// in GitHub's merge queue, which lands it with no session and reads its mergeable UNKNOWN until then.
fn worked(p: &Value) -> bool {
    let state = p.at("owner").at("state").as_str().unwrap_or("");
    matches!(state, "running" | "queued") || p.at("merge_queue").truthy()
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
/// past `pr_idle_h_max` (the KPI limits, else 24h, 4h, 30 days and 4h). The 4h queued bound: the
/// last 100 dotfiles PRs the merge queue landed took p50 11 min, p90 2.0h, p99 3.0h and at most
/// 3.07h from enqueue to merge (measured: 2026-12-21).
pub fn prs(t: i64, r: &PrsIn) -> Result<Value, String> {
    let b = bounds(&r.lim);
    let own = owners(&r.items, &r.prs, &r.forgejo)?;
    let prs = r
        .prs
        .iter()
        .map(|p| {
            let p = rollup::settle(&reread(p, &r.mergeable));
            queued(class_pr(&p, t, &b, &own, r)?, t, &b)
        })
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

    fn vals(s: &str) -> Vec<Value> {
        json::stream(s).map(|r| r.unwrap().0).collect()
    }

    fn one(s: &str) -> Value {
        json::parse(s).unwrap()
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
    const ITEMS: &str = r#"{"slug":"i1","state":"review","pr":"o/a#4","open_pr":null}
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
    fn a_running_items_unlanded_clock_starts_at_the_later_of_commit_and_start() {
        // the PR's last commit is 5h old at 1_796_688_000
        let class = |started: &str| {
            let r = PrsIn {
                prs: vals(
                    r#"{"ref":"o/a#1","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"MERGEABLE","checks":"SUCCESS"}"#,
                ),
                items: vals(&format!(
                    r#"{{"slug":"i","state":"running","pr":"o/a#1","started":"{started}"}}"#
                )),
                branches: Vec::new(),
                lim: one("{}"),
                off: Vec::new(),
                forgejo: Vec::new(),
                mergeable: Vec::new(),
            };
            prs(1_796_688_000, &r).unwrap().at("prs").items()[0]
                .at("class")
                .clone()
        };
        // its item started 4.5h ago: past the bound
        assert_eq!(class("2026-12-07T19:30:00Z"), Value::Str("blocked".into()));
        // started before the commit: the commit clock
        assert_eq!(class("2026-12-01T00:00:00Z"), Value::Str("blocked".into()));
        // a start that does not parse keeps the commit clock, never failing the read
        assert_eq!(class(""), Value::Str("blocked".into()));
        // NEGATIVE CONTROL (ar-10910): idle 5h, but its item started 1h ago, so the lander has not stalled
        assert_eq!(class("2026-12-07T23:00:00Z"), Value::Str("none".into()));
    }

    #[test]
    fn a_held_protected_file_pr_stays_the_humans_after_a_fix_ci_restamp() {
        let pr = r#"{"ref":"o/a#1","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"MERGEABLE","checks":"SUCCESS"}"#;
        let item =
            r#"{"slug":"i","state":"running","pr":"o/a#1","pr_owner":"fix","held_prs":"o/a#1"}"#;
        let r = PrsIn {
            prs: vals(pr),
            items: vals(item),
            branches: Vec::new(),
            lim: one("{}"),
            off: Vec::new(),
            forgejo: Vec::new(),
            mergeable: Vec::new(),
        };
        // ar-11496: held_prs alone says the human merges it, so a green PR idle past blocked_h is no stuck lander
        let got = prs(1_796_688_000, &r).unwrap();
        assert_eq!(
            got.at("prs").items()[0].at("class"),
            &Value::Str("none".into())
        );
    }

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
    fn a_green_pr_its_running_item_holds_on_an_approval_ask_is_not_blocked() {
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
        // a running item whose merge waits on a pending approval ask waits on the human (ar-12281)
        assert_eq!(
            class(
                r#"{"slug":"i","state":"running","pr":"o/a#1","approval_ask":"HGfflO"}"#,
                1_796_688_000
            ),
            Value::Str("none".into())
        );
        // the item's own asked: (the day a human asked for its row) is no pending ask
        assert_eq!(
            class(
                r#"{"slug":"i","state":"running","pr":"o/a#1","asked":"2026-12-31"}"#,
                1_796_688_000
            ),
            Value::Str("blocked".into())
        );
    }

    #[test]
    fn a_returned_item_owns_its_pr_while_its_row_waits() {
        // idle 48h at as_of, green: past idle_h
        let pr = r#"{"ref":"o/a#1","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-06T00:00:00Z","commit":"2026-12-06T00:00:00Z","mergeable":"MERGEABLE","checks":"SUCCESS"}"#;
        let first = |items: &str| {
            let r = PrsIn {
                prs: vals(pr),
                items: vals(items),
                branches: Vec::new(),
                lim: one("{}"),
                off: Vec::new(),
                forgejo: Vec::new(),
                mergeable: Vec::new(),
            };
            prs(1_796_688_000, &r).unwrap().at("prs").items()[0].clone()
        };
        // ar-12038: #7086's item went back to its row behind ask XIurjr, and the PR read stranded
        let p = first(
            r#"{"slug":"i","state":"done","status":"cancelled","end_reason":"returned","pr":"o/a#1","row":"agent-runtime:ar-1"}"#,
        );
        assert_eq!(p.at("class"), &Value::Str("none".into()));
        assert_eq!(
            p.at("owner").at("returned"),
            &Value::Str("agent-runtime:ar-1".into())
        );
        // NEGATIVE CONTROLS: a done item that landed, failed or was dropped owns nothing
        for end in [
            r#""status":"ok""#,
            r#""status":"failed""#,
            r#""status":"cancelled","end_reason":"dropped""#,
        ] {
            let p = first(&format!(
                r#"{{"slug":"i","state":"done",{end},"pr":"o/a#1"}}"#
            ));
            assert_eq!(p.at("class"), &Value::Str("stranded".into()), "{end}");
            assert_eq!(p.at("owner"), &Value::Null, "{end}");
        }
        // a live item still outranks the returned one
        let p = first(
            r#"{"slug":"r","state":"done","status":"cancelled","end_reason":"returned","pr":"o/a#1","row":"x:1"}
{"slug":"q","state":"queued","pr":"o/a#1"}"#,
        );
        assert_eq!(p.at("owner").at("slug"), &Value::Str("q".into()));
    }

    /// The class of green PR o/a#1, idle 48h at as_of (past idle_h), under these items.
    fn green_class(items: &str) -> Value {
        let pr = r#"{"ref":"o/a#1","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-06T00:00:00Z","commit":"2026-12-06T00:00:00Z","mergeable":"MERGEABLE","checks":"SUCCESS"}"#;
        let r = PrsIn {
            prs: vals(pr),
            items: vals(items),
            branches: Vec::new(),
            lim: one("{}"),
            off: Vec::new(),
            forgejo: Vec::new(),
            mergeable: Vec::new(),
        };
        prs(1_796_688_000, &r).unwrap().at("prs").items()[0]
            .at("class")
            .clone()
    }

    #[test]
    fn a_review_item_strands_its_pr_unless_the_human_merges_it() {
        let class = green_class;
        assert_eq!(
            class(r#"{"slug":"i","state":"review","pr":"o/a#1"}"#),
            Value::Str("stranded".into())
        );
        // a human-merge item nobody filed the merge ask for has nobody asked
        assert_eq!(
            class(
                r#"{"slug":"i","state":"review","pr":"o/a#1","pr_owner":"human","tags":"auth-pr"}"#
            ),
            Value::Str("stranded".into())
        );
        // NEGATIVE CONTROLS (ar-11823): an auth-pr item, or one stamped pr_owner human, waits on the merge ask it records
        assert_eq!(
            class(
                r#"{"slug":"i","state":"review","pr":"o/a#1","pr_owner":"fix","tags":"tier3 auth-pr","merge_ask":"lJByYs 4324825"}"#
            ),
            Value::Str("none".into())
        );
        assert_eq!(
            class(
                r#"{"slug":"i","state":"review","pr":"o/a#1","pr_owner":"human","merge_ask":"x h"}"#
            ),
            Value::Str("none".into())
        );
        // a review item a pending approval ask was filed for (agent-land's protected-file gate) waits on its answer
        assert_eq!(
            class(r#"{"slug":"i","state":"review","pr":"o/a#1","approval_ask":"HXlnO2"}"#),
            Value::Str("none".into())
        );
        // NEGATIVE CONTROL (ar-12281): an item's own asked: is the day a human asked for the row, no ask
        assert_eq!(
            class(r#"{"slug":"i","state":"review","pr":"o/a#1","asked":"2026-12-31"}"#),
            Value::Str("stranded".into())
        );
        assert_eq!(
            class(
                r#"{"slug":"i","state":"review","pr":"o/a#1","asked":"2026-12-31","approval_ask":"N0xMTG"}"#
            ),
            Value::Str("none".into())
        );
        // a review item a hold tag holds waits on that hold, which dispatch's parked-PR owner honours (ar-12197)
        assert_eq!(
            class(
                r#"{"slug":"i","state":"review","pr":"o/a#1","held":"hold:rewrites (since x by human: paused)"}"#
            ),
            Value::Str("none".into())
        );
    }

    #[test]
    fn a_keeper_waits_on_the_item_it_keeps_only_while_that_item_owns_the_pr() {
        // a keeper waits on the returned item it keeps, which lands the PR from its row (ar-12812)
        assert_eq!(
            green_class(
                r#"{"slug":"i","state":"review","pr":"o/a#1","keeps":"ar-1"}
{"slug":"ar-1","state":"done","status":"cancelled","end_reason":"returned","pr":"o/a#1","row":"x:1"}"#
            ),
            Value::Str("none".into())
        );
        // but not once that item is no returned owner (its row closed, so returned_items left it out)
        assert_eq!(
            green_class(r#"{"slug":"i","state":"review","pr":"o/a#1","keeps":"ar-1"}"#),
            Value::Str("stranded".into())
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
        // (class, unread) of the PR with its checks and items (one per line)
        let owned = |mergeable: &str, queue: bool, at: i64, checks: &str, items: &str| {
            let pr = format!(
                r#"{{"ref":"o/a#1","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"{mergeable}","merge_queue":{queue},"checks":"{checks}"}}"#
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
            let c = out.at("prs").items()[0]
                .at("class")
                .as_str()
                .unwrap()
                .to_string();
            (c, !out.at("unread").items().is_empty())
        };
        let class =
            |mergeable: &str, queue: bool, at: i64| owned(mergeable, queue, at, "SUCCESS", "");
        let (h5, h30) = (1_796_688_000, 1_796_688_000 + 25 * 3_600);
        assert_eq!(class("UNKNOWN", true, h5), ("none".into(), false));
        assert_eq!(class("UNKNOWN", true, h30), ("none".into(), false));
        assert_eq!(class("CONFLICTING", true, h5), ("none".into(), false));
        // ar-10350: #6074 at queue position 1, its running item's session ended, read green and then
        // pending, and was classed blocked
        let running = r#"{"slug":"i","state":"running","pr":"o/a#1"}"#;
        assert_eq!(
            owned("UNKNOWN", true, h30, "SUCCESS", running),
            ("none".into(), false)
        );
        assert_eq!(
            owned("UNKNOWN", true, h30, "PENDING", running),
            ("none".into(), false)
        );
        assert_eq!(
            owned("UNKNOWN", true, h30, "PENDING", ""),
            ("none".into(), false)
        );
        // NEGATIVE CONTROLS: the same PR out of the queue is unread, blocked or stranded
        assert_eq!(class("UNKNOWN", false, h5), ("none".into(), true));
        assert_eq!(class("CONFLICTING", false, h5), ("blocked".into(), false));
        assert_eq!(class("MERGEABLE", false, h30), ("stranded".into(), false));
        assert_eq!(
            owned("MERGEABLE", false, h30, "SUCCESS", running),
            ("blocked".into(), false)
        );
        assert_eq!(
            owned("MERGEABLE", false, h30, "PENDING", running),
            ("blocked".into(), false)
        );
    }

    #[test]
    fn a_pr_in_the_merge_queue_past_queued_h_since_its_enqueue_is_queued_ar10559() {
        // (class, queued_h) at 2026-12-08T00:00Z of an ownerless PR whose last commit is 5h old
        let read = |queue: bool, enqueued: &str, lim: &str| {
            let pr = format!(
                r#"{{"ref":"o/a#1","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"UNKNOWN","merge_queue":{queue},"enqueued":{enqueued},"checks":"PENDING"}}"#
            );
            let r = PrsIn {
                prs: vals(&pr),
                items: Vec::new(),
                branches: Vec::new(),
                lim: one(lim),
                off: Vec::new(),
                forgejo: Vec::new(),
                mergeable: Vec::new(),
            };
            let out = prs(1_796_688_000, &r).unwrap();
            let p = &out.at("prs").items()[0];
            (p.at("class").text(), p.at("queued_h").clone())
        };
        // #6074: in the queue 5h behind a red merge group, past the 4h default
        assert_eq!(
            read(true, r#""2026-12-07T19:00:00Z""#, "{}"),
            ("queued".into(), n(5.0))
        );
        // the bound comes from pr_queued_h_max
        assert_eq!(
            read(
                true,
                r#""2026-12-07T19:00:00Z""#,
                r#"{"pr_queued_h_max":6}"#
            ),
            ("none".into(), n(5.0))
        );
        // NEGATIVE CONTROLS: 3h in the queue; in the queue with its entry not yet read (isInMergeQueue
        // leads it); a stale entry on a PR out of the queue, which is classed as any other
        assert_eq!(
            read(true, r#""2026-12-07T21:00:00Z""#, "{}"),
            ("none".into(), n(3.0))
        );
        assert_eq!(read(true, "null", "{}"), ("none".into(), Value::Null));
        assert_eq!(
            read(false, r#""2026-12-07T19:00:00Z""#, "{}"),
            ("blocked".into(), Value::Null)
        );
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
            r#"{"as_of":1796688000,"bounds":{"idle_h":24,"blocked_h":4,"window_d":30,"queued_h":4},"prs":[{"ref":"o/off#1","branch":"x","draft":false,"created":"2026-12-07T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":null,"mergeable":"MERGEABLE","checks":"PENDING","idle_h":24,"owner":null,"class":"off"},{"ref":"o/a#2","branch":"x","draft":true,"created":"2026-12-07T00:00:00Z","updated":"2026-12-07T00:00:00.123Z","commit":"2026-12-07T00:00:00Z","mergeable":"MERGEABLE","checks":"SUCCESS","idle_h":24,"owner":null,"class":"aged"},{"ref":"o/a#3","branch":"x","draft":false,"created":"2026-10-01T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T00:00:00Z","mergeable":"MERGEABLE","checks":"SUCCESS","idle_h":24,"owner":{"slug":"i2","state":"queued"},"class":"none"},{"ref":"o/a#4","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-06T23:00:00.5Z","mergeable":"MERGEABLE","checks":"SUCCESS","idle_h":25,"owner":{"slug":"i2","state":"queued"},"class":"none"},{"ref":"o/a#5","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"CONFLICTING","checks":"SUCCESS","idle_h":5,"owner":{"slug":"i3","state":"running"},"class":"blocked"},{"ref":"o/a#6","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"CONFLICTING","checks":"FAILURE","idle_h":5,"owner":{"slug":"i5","state":"queued"},"class":"none"},{"ref":"o/a#7","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T23:00:00Z","mergeable":"MERGEABLE","checks":"PENDING","idle_h":1,"owner":{"slug":"i5","state":"queued"},"class":"none"},{"ref":"o/a#8","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-06T00:00:00Z","mergeable":"MERGEABLE","checks":"SUCCESS","idle_h":48,"owner":null,"class":"stranded"},{"ref":"o/a#9","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"MERGEABLE","checks":"FAILURE","idle_h":5,"owner":{"slug":"i8","state":"review"},"class":"blocked"},{"ref":"o/a#10","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"MERGEABLE","checks":"EXPECTED","idle_h":5,"owner":{"slug":"i9","state":"running"},"class":"blocked"}],"branches":[{"repo":"o/a","branch":"old","sha":"s","commit":"2026-12-06T00:00:00Z","kind":"pushed","idle_h":48}],"unread":[]}"#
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
            r#"{"idle_h":72,"blocked_h":4,"window_d":30,"queued_h":4}"#
        );
        assert_eq!(j.at("branches").to_json(), "[]");
    }

    #[test]
    fn a_land_step_owns_its_pr_and_an_after_on_a_live_item_works_no_review_pr() {
        // Each PR conflicting and idle 48h, so with no owner it is stranded and with a review
        // owner it is stranded too: a review item after a live one no longer waits on it to land
        // (agent-land has no stacked refusal since ar-10427), so its PR is the review item's red.
        let pr = |n: u32| {
            format!(
                r#"{{"ref":"o/a#{n}","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-06T00:00:00Z","commit":"2026-12-06T00:00:00Z","mergeable":"CONFLICTING","checks":"SUCCESS"}}"#
            )
        };
        let items = r#"{"slug":"land-1","state":"queued","title":null,"task":"\n  Land PR O/A#1 (branch b): agent-land 1\nmore","after":"x"}
{"slug":"s2","state":"review","pr":"O/a#2","after":"b3"}
{"slug":"b3","state":"running","pr":"o/a#3"}
{"slug":"t4","state":"queued","title":"landing o/a#4"}
{"slug":"s5","state":"queued","title":"land o/b#9 once o/a#5 merges","after":"v","awaits":"O/a#5"}
{"slug":"a5","state":"review","pr":"o/a#5"}"#;
        let r = PrsIn {
            prs: vals(&(1..=5).map(pr).collect::<Vec<_>>().join("\n")),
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
                r#"o/a#2 {"slug":"s2","state":"review"} stranded"#,
                // green and idle past blocked_h with its running item
                r#"o/a#3 {"slug":"b3","state":"running"} blocked"#,
                // NEGATIVE CONTROL: not the word land
                "o/a#4 null stranded",
                // a queued land step that only waits for the merge leaves the PR to its author (ar-11105)
                r#"o/a#5 {"slug":"a5","state":"review"} stranded"#,
            ]
        );
    }

    #[test]
    fn a_live_item_owns_the_pr_whose_body_names_it_before_it_records_it_ar11358() {
        // .dotfiles#6858 as adopt-prs read it at 2026-12-22T15:06:18Z: red, last commit 11:02:03Z
        let read = |body_items: &str, item: &str| {
            let r = PrsIn {
                prs: vals(&format!(
                    r#"{{"ref":"O/.dotfiles#6858","items":{body_items},"draft":false,"created":"2026-12-22T11:03:44Z","updated":"2026-12-22T11:03:44Z","commit":"2026-12-22T11:02:03Z","mergeable":"MERGEABLE","checks":"FAILURE"}}"#
                )),
                items: vals(item),
                branches: Vec::new(),
                lim: one("{}"),
                off: Vec::new(),
                forgejo: Vec::new(),
                mergeable: Vec::new(),
            };
            let p = prs(1_797_951_978, &r).unwrap().at("prs").items()[0].clone();
            format!(
                "{} {}",
                p.at("owner").at("slug").text(),
                p.at("class").text()
            )
        };
        let named = r#"["ar-11238"]"#;
        // its pr: held only the PR it had landed (partial)
        let running = r#"{"slug":"ar-11238","state":"running","pr":"O/ucp#4081"}"#;
        assert_eq!(read(named, running), "ar-11238 none");
        let queued = r#"{"slug":"ar-11238","state":"queued"}"#;
        assert_eq!(read(named, queued), "ar-11238 none");
        // a running item the body names outranks a parked one that records the PR
        let parked = r#"{"slug":"pr-6858","state":"review","pr":"O/.dotfiles#6858"}"#;
        assert_eq!(
            read(named, &format!("{parked}\n{running}")),
            "ar-11238 none"
        );
        // NEGATIVE CONTROLS: an item nobody works, another item, and a body that names none
        for (body, item) in [
            (named, r#"{"slug":"ar-11238","state":"review"}"#),
            (named, r#"{"slug":"ar-1123","state":"running"}"#),
            ("[]", running),
            ("null", running),
        ] {
            assert_eq!(read(body, item), "null blocked", "{body} {item}");
        }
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
}
