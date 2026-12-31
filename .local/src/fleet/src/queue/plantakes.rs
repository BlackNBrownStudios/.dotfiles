//! add --plan's takes rank and the pure helpers of its queue loop: what a phase that takes a board row
//! inherits from it, the why and hold of one phase, and what a phase waits on.

use super::addops::die;
use super::owners::Item;
use super::planrun::By;
use super::story::{self, Notes};
use super::waiting::waiting_gate;
use crate::plans;
use agent_core::priority;
use fleet_base::json::Value;
use std::collections::{HashMap, HashSet};

/// One phase item that takes board rows or is marked `(urgent)`: the ids, the priority it carries, the
/// tags it inherits, and the gates that hold any of those rows in Waiting (`held`), which hold the phase
/// too (ar-11151). `rows` is each taken row still open or started, as `<board>:<id>`: the key a live
/// item that works it is found by (ar-11954).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Rank {
    pub slug: String,
    pub ids: String,
    pub rows: Vec<String>,
    pub prio: String,
    pub needs: String,
    pub held: String,
}

/// plan_takes_rank: for each phase item (slug, names) that `takes <row-id>`, the higher of the plan's
/// priority and each taken row's, and the `needs:<x>` of each `#needs/<x>` on a taken row. The board is
/// read once, before anything is written; a read that fails dies, and a taken row that is not open is
/// said and gives no priority and no tag. Err is the exit, its why said.
pub(super) fn rank(
    n: &dyn Notes,
    items: &[(String, String)],
    plan_prio: &str,
    plan: &str,
) -> Result<Vec<Rank>, i32> {
    let taking: Vec<(&str, Vec<String>)> = items
        .iter()
        .filter_map(|(slug, names)| {
            let ids = plans::phase_takes(names);
            (!slug.is_empty() && !ids.is_empty()).then_some((slug.as_str(), ids))
        })
        .collect();
    if taking.is_empty() {
        return Ok(Vec::new());
    }
    let board = story::board_waiting(n).ok_or_else(|| {
        die(format!("--plan {plan}: a phase takes a board row and notes board --json --waiting failed, so its priority is unknown (nothing was added)"))
    })?;
    let rows = board.at("rows").items();
    Ok(taking
        .into_iter()
        .map(|(slug, ids)| inherit(rows, slug, ids, plan_prio))
        .collect())
}

/// One phase's rank: the plan's priority lifted by each open taken row, their `needs/` tags, and the gates
/// of those held in Waiting. A gate on another open row the phase takes is none: its landing closes both.
fn inherit(rows: &[Value], slug: &str, ids: Vec<String>, plan_prio: &str) -> Rank {
    let (mut p0, mut needs) = (plan_prio.to_string(), String::new());
    let mut held: Vec<&str> = Vec::new();
    let mut found = Vec::new();
    // A row someone already works is not the phase's to land, so a gate on it still holds.
    let open = |id: &str| {
        rows.iter()
            .any(|r| r.at("id").as_str() == Some(id) && r.at("state").as_str() == Some("open"))
    };
    for rid in &ids {
        let row = rows.iter().find(|r| {
            r.at("id").as_str() == Some(rid.as_str())
                && matches!(r.at("state").as_str(), Some("open" | "doing"))
        });
        let Some(row) = row else {
            eprintln!("agent-queue: {slug} takes {rid}, which is not an open row on any board: no priority or tag to inherit from it");
            continue;
        };
        found.push(format!("{}:{rid}", row.at("project").text()));
        let tags = match row.at("tags_cased") {
            Value::Null => row.at("tags"),
            t => t,
        };
        for t in tags.items().iter().filter_map(Value::as_str) {
            if let Some(x) = t.strip_prefix("needs/") {
                needs.push_str(&format!(" needs:{x}"));
            }
            let own = t
                .strip_prefix("after/")
                .is_some_and(|a| ids.iter().any(|i| i == a) && open(a));
            if story::in_waiting(row) && waiting_gate(t) && !own && !held.contains(&t) {
                held.push(t);
            }
        }
        raise(&mut p0, row.at("priority").as_str().unwrap_or(""));
    }
    Rank {
        slug: slug.to_string(),
        ids: ids.join(" "),
        rows: found,
        prio: p0,
        needs: needs.trim_start().to_string(),
        held: held.join(" "),
    }
}

/// `prio` lifted to `to` when `to` names a more urgent one.
fn raise(prio: &mut String, to: &str) {
    let rk = |w: &str| priority::rank(w).unwrap_or(9);
    if !to.is_empty() && rk(to) < rk(prio) {
        *prio = to.to_string();
    }
}

/// The ranked line of `slug`, if it has one.
pub(super) fn of<'a>(ranked: &'a [Rank], slug: &str) -> Option<&'a Rank> {
    ranked.iter().find(|r| r.slug == slug)
}

/// takes_field col 2: the row ids the phase takes, empty with none.
pub(super) fn ids<'a>(ranked: &'a [Rank], slug: &str) -> &'a str {
    of(ranked, slug).map_or("", |r| r.ids.as_str())
}

/// The open or started rows the phase takes, as `<board>:<id>`.
pub(super) fn rows<'a>(ranked: &'a [Rank], slug: &str) -> &'a [String] {
    of(ranked, slug).map_or(&[], |r| r.rows.as_slice())
}

/// Who works the rows a phase takes (ar-11954): `Held` by the one live item that works them all, so no
/// second item is filed beside it; `Wait` after the items that work some; `Free` when none works any.
#[derive(Debug, PartialEq)]
pub(super) enum Worked {
    Free,
    Held(String),
    Wait(Vec<String>),
}

/// The live items of `items` that work the taken `rows` (`<board>:<id>`) of the phase `slug` of `plan`. An
/// item is matched by row id, on its `row:` or `takes:`, since its `row:` names the board and the board
/// feed the project; an item of this plan is a sibling phase, not the row's own work.
pub(super) fn worked(rows: &[String], items: &[Item], slug: &str, plan: &str) -> Worked {
    let id_of = |w: &str| w.rsplit(':').next().unwrap_or(w).to_ascii_lowercase();
    let (mut by, mut all): (Vec<String>, bool) = (Vec::new(), !rows.is_empty());
    for id in rows.iter().map(|r| id_of(r)) {
        let own = items.iter().find(|it| {
            it.slug != slug
                && !it.names_plan(plan)
                && std::iter::once(it.row.as_str())
                    .chain(it.takes.split_whitespace())
                    .any(|w| !w.is_empty() && id_of(w) == id)
        });
        match own {
            Some(it) if !by.contains(&it.slug) => by.push(it.slug.clone()),
            Some(_) => {}
            None => all = false,
        }
    }
    match (all, by.len()) {
        (_, 0) => Worked::Free,
        (true, 1) => Worked::Held(by.remove(0)),
        _ => Worked::Wait(by),
    }
}

/// `wait` (a comma list) with each of `by` it lacks added after it.
pub(super) fn wait_also(wait: &str, by: Option<&Vec<String>>) -> String {
    let mut w: Vec<&str> = wait.split(',').filter(|w| !w.is_empty()).collect();
    for b in by.into_iter().flatten() {
        if !w.contains(&b.as_str()) {
            w.push(b);
        }
    }
    w.join(",")
}

/// The gates that hold a row the phase takes in Waiting, space-separated, empty with none.
pub(super) fn held<'a>(ranked: &'a [Rank], slug: &str) -> &'a str {
    of(ranked, slug).map_or("", |r| r.held.as_str())
}

/// takes_field col 3: the phase's priority, `default` with no takes.
pub(super) fn prio(ranked: &[Rank], slug: &str, default: &str) -> String {
    of(ranked, slug)
        .filter(|r| !r.prio.is_empty())
        .map_or_else(|| default.to_string(), |r| r.prio.clone())
}

/// The phase of `slug` marked `(urgent)` goes to `to`, never below a taken row's.
pub(super) fn mark(ranked: &mut Vec<Rank>, slug: &str, to: &str, plan_prio: &str) {
    let i = ranked
        .iter()
        .position(|r| r.slug == slug)
        .unwrap_or_else(|| {
            ranked.push(Rank {
                slug: slug.to_string(),
                ids: String::new(),
                rows: Vec::new(),
                prio: plan_prio.to_string(),
                needs: String::new(),
                held: String::new(),
            });
            ranked.len() - 1
        });
    raise(&mut ranked[i].prio, to);
}

/// takes_suffix: the --dry-run tail of a phase that takes rows, or that its mark raised.
pub(super) fn suffix(ranked: &[Rank], slug: &str, default: &str) -> String {
    let (t, p) = (ids(ranked, slug), prio(ranked, slug, default));
    if !t.is_empty() {
        let g = held(ranked, slug);
        let sep = if g.is_empty() { "" } else { "\theld " };
        format!("\ttakes {t}\tpriority {p}{sep}{g}")
    } else if p != default {
        format!("\tpriority {p}")
    } else {
        String::new()
    }
}

/// takes_raised: a taken row or a mark put some phase at a priority other than the plan's.
pub(super) fn raised(ranked: &[Rank], plan_prio: &str) -> bool {
    ranked.iter().any(|r| r.prio != plan_prio)
}

/// phase_why: the plan's own why on a phase at the plan's priority, else `epic-turn` on a normal one.
pub(super) fn phase_why(pprio: &str, plan_prio: &str, plan_why: &str) -> String {
    if !plan_why.is_empty() && pprio == plan_prio {
        plan_why.to_string()
    } else if pprio == "normal" {
        "epic-turn".to_string()
    } else {
        String::new()
    }
}

/// phase_hold: a phase marked `(at <date> <HH:MM>)` waits on that time, so it is never urgent.
pub(super) fn phase_hold(prio: &str, tags: &str, at: &str) -> (String, String) {
    if at.is_empty() {
        return (prio.to_string(), tags.to_string());
    }
    let t = if tags.is_empty() {
        at.to_string()
    } else {
        format!("{tags} {at}")
    };
    let p = if prio == "urgent" { "high" } else { prio };
    (p.to_string(), t)
}

/// plan_dep_wait: what a phase item waits on, and the earlier items still unfiled (`pend`) that
/// wait cannot name yet. `base` waits on --after alone.
pub(super) struct Waits<'a> {
    /// The slug of the row whose first phase is N (Run::chain_slug).
    pub chain: &'a dyn Fn(&str) -> String,
    pub after: &'a str,
    pub key: &'a HashMap<String, String>,
    pub item_key: &'a HashSet<String>,
    pub holder: &'a HashMap<String, String>,
    pub landed_as: &'a HashMap<String, By>,
    pub filed: &'a [String],
}

impl Waits<'_> {
    pub(super) fn of(&self, dep: &str, takes: &str) -> (String, Vec<String>) {
        if dep == "base" {
            return (self.after.to_string(), Vec::new());
        }
        let (mut wait, mut pend, mut met) = (Vec::new(), Vec::new(), false);
        for d in dep.split(',').filter(|d| !d.is_empty()) {
            let s = (self.chain)(d);
            let landed = match self.landed_as.get(&s) {
                // Its row is closed, so the wait is met; its item may read failed, which never releases one.
                Some(By::Row(_)) => {
                    met = true;
                    continue;
                }
                Some(By::Item(slug)) => slug.clone(),
                None => String::new(),
            };
            let mut k = self.key.get(&s).cloned().unwrap_or_default();
            if !takes.is_empty() && self.item_key.contains(&s) {
                k.clear();
            }
            let by = [k, self.holder.get(&s).cloned().unwrap_or_default(), landed]
                .into_iter()
                .find(|v| !v.is_empty())
                .unwrap_or_else(|| s.clone());
            wait.push(by);
            if self.filed.contains(&s) {
                pend.push(s);
            }
        }
        // With every phase before it met by a row, it is the first of the chain, so it takes --after.
        if met && wait.is_empty() {
            return (self.after.to_string(), pend);
        }
        (wait.join(","), pend)
    }
}

#[cfg(test)]
mod tests {
    use super::super::storytest::Fake;
    use super::*;

    fn items() -> Vec<(String, String)> {
        vec![
            ("p-p1".into(), "build it".into()),
            ("p-p2".into(), "wire it, takes ar-5".into()),
        ]
    }

    #[test]
    fn a_taken_rows_priority_and_needs_raise_the_phase() {
        let board = r#"{"rows":[{"id":"ar-5","project":"ar","state":"open","priority":"urgent","tags":["needs/cluster"]}]}"#;
        let n = Fake::new(&[("board --json", 0, board)]);
        let r = rank(&n, &items(), "normal", "/p.md").unwrap();
        assert_eq!(
            r,
            vec![Rank {
                slug: "p-p2".into(),
                ids: "ar-5".into(),
                rows: vec!["ar:ar-5".into()],
                prio: "urgent".into(),
                needs: "needs:cluster".into(),
                held: String::new()
            }]
        );
        assert!(raised(&r, "normal"));
        assert_eq!(prio(&r, "p-p2", "normal"), "urgent");
        assert_eq!(prio(&r, "p-p1", "normal"), "normal");
        assert_eq!(
            suffix(&r, "p-p2", "normal"),
            "\ttakes ar-5\tpriority urgent"
        );
        assert_eq!(suffix(&r, "p-p1", "normal"), "");
    }

    #[test]
    fn a_closed_taken_row_gives_nothing_and_a_failed_board_read_refuses() {
        let n = Fake::new(&[("board --json", 0, r#"{"rows":[]}"#)]);
        let r = rank(&n, &items(), "high", "/p.md").unwrap();
        assert_eq!((r[0].prio.as_str(), r[0].needs.as_str()), ("high", ""));
        let bad = Fake::new(&[("board --json", 1, "")]);
        assert_eq!(rank(&bad, &items(), "high", "/p.md"), Err(1));
        assert_eq!(rank(&bad, &items()[..1], "high", "/p.md"), Ok(vec![]));
    }

    #[test]
    fn a_taken_row_in_waiting_gives_the_phase_its_gates_but_none_on_a_row_it_also_takes() {
        let board = r#"{"rows":[{"id":"ar-7","state":"open","section":"tasks","tags":["after/ar-3"]}],
            "waiting":[{"id":"ar-5","state":"open","section":"waiting","priority":"urgent","tags":["after/ar-7","after/ar-9","needs/cluster"]},
                       {"id":"ar-6","state":"open","section":"waiting","tags":["after/ar-9","at/2026-12-24T09:00"]}]}"#;
        let n = Fake::new(&[("board --json --waiting", 0, board)]);
        let items = [(
            "p-p2".to_string(),
            "x, takes ar-5, takes ar-6, takes ar-7".to_string(),
        )];
        let r = rank(&n, &items, "normal", "/p.md").unwrap();
        assert_eq!(held(&r, "p-p2"), "after/ar-9 at/2026-12-24T09:00");
        assert_eq!(
            (r[0].prio.as_str(), r[0].needs.as_str()),
            ("urgent", "needs:cluster")
        );
        assert!(suffix(&r, "p-p2", "normal").ends_with("\theld after/ar-9 at/2026-12-24T09:00"));
        // A taken row someone else works is not the phase's to land, so the gate on it holds.
        let worked = board.replacen(r#""state":"open""#, r#""state":"doing""#, 1);
        let w = Fake::new(&[("board --json --waiting", 0, &worked)]);
        let r = rank(&w, &items, "normal", "/p.md").unwrap();
        assert_eq!(
            held(&r, "p-p2"),
            "after/ar-7 after/ar-9 at/2026-12-24T09:00"
        );
        // NEGATIVE CONTROL: a gate tag on a row that is not in Waiting holds nothing.
        let items = [("p-p1".to_string(), "x, takes ar-7".to_string())];
        assert_eq!(
            held(&rank(&n, &items, "normal", "/p.md").unwrap(), "p-p1"),
            ""
        );
    }

    fn it(slug: &str, head: &str) -> Item {
        crate::queue::fixture::parsed("running", &format!("slug: {slug}\n{head}\n"), "t\n")
    }

    #[test]
    fn a_phase_whose_taken_rows_one_live_item_works_is_that_items_and_a_partly_worked_one_waits() {
        let rows = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // A row's `row:` names its board (ar), the board feed its project (dotfiles): one row by its id.
        let items = [
            it("ar-11922", "row: ar:ar-11922"),
            it("other", "takes: dotfiles:ar-7"),
            it("p-p3", "row: ar:ar-9\nplan: /x/plans/p.md"),
        ];
        let w = |r: &[&str], slug: &str| worked(&rows(r), &items, slug, "/x/plans/p.md");
        assert_eq!(
            w(&["dotfiles:ar-11922"], "p-p6"),
            Worked::Held("ar-11922".into())
        );
        assert_eq!(w(&["dotfiles:ar-7"], "p-p6"), Worked::Held("other".into()));
        assert_eq!(
            w(&["dotfiles:ar-11922", "dotfiles:ar-5"], "p-p6"),
            Worked::Wait(vec!["ar-11922".into()])
        );
        assert_eq!(
            w(&["dotfiles:ar-11922", "dotfiles:ar-7"], "p-p6"),
            Worked::Wait(vec!["ar-11922".into(), "other".into()])
        );
        // NEGATIVE CONTROLS: a row nobody works, a sibling phase of the plan, the phase's own item.
        assert_eq!(w(&["dotfiles:ar-5"], "p-p6"), Worked::Free);
        assert_eq!(w(&["dotfiles:ar-9"], "p-p6"), Worked::Free);
        assert_eq!(w(&["dotfiles:ar-11922"], "ar-11922"), Worked::Free);
        assert_eq!(w(&[], "p-p6"), Worked::Free);
    }

    #[test]
    fn a_partly_worked_phase_waits_after_its_owners_once_each() {
        let by = vec!["a".to_string(), "b".to_string()];
        assert_eq!(wait_also("", Some(&by)), "a,b");
        assert_eq!(wait_also("x,a", Some(&by)), "x,a,b");
        assert_eq!(wait_also("x", None), "x");
    }

    #[test]
    fn a_mark_raises_its_phase_and_never_lowers_one() {
        let mut r = Vec::new();
        mark(&mut r, "p-p1", "urgent", "normal");
        assert_eq!(prio(&r, "p-p1", "normal"), "urgent");
        assert_eq!(prio(&r, "p-p2", "normal"), "normal");
        assert_eq!(ids(&r, "p-p1"), "");
        assert_eq!(suffix(&r, "p-p1", "normal"), "\tpriority urgent");
        assert!(raised(&r, "normal"));
        mark(&mut r, "p-p1", "high", "normal");
        assert_eq!(prio(&r, "p-p1", "normal"), "urgent");
        let mut r = Vec::new();
        mark(&mut r, "p-p1", "high", "urgent");
        assert_eq!(prio(&r, "p-p1", "urgent"), "urgent");
        assert_eq!(suffix(&r, "p-p1", "urgent"), "");
        assert!(!raised(&r, "urgent"));
    }

    #[test]
    fn why_and_hold_follow_the_priority() {
        assert_eq!(phase_why("high", "high", "because"), "because");
        assert_eq!(phase_why("normal", "high", "because"), "epic-turn");
        assert_eq!(phase_why("high", "normal", ""), "");
        assert_eq!(
            phase_hold("urgent", "a", "at:2026-12-20T09:00"),
            ("high".into(), "a at:2026-12-20T09:00".into())
        );
        assert_eq!(phase_hold("urgent", "a", ""), ("urgent".into(), "a".into()));
    }

    #[test]
    fn a_dep_waits_on_its_row_key_unless_the_phase_takes_one() {
        let key = HashMap::from([("p-p1".to_string(), "ar-9".to_string())]);
        let item_key: HashSet<String> = HashSet::from(["p-p1".to_string()]);
        let none = HashMap::new();
        let landed_as = HashMap::from([
            ("p-p4".to_string(), By::Row("ar-4".to_string())),
            ("p-p5".to_string(), By::Item("other".to_string())),
        ]);
        let filed = vec!["p-p1".to_string()];
        let chain = |d: &str| {
            if d == "3" {
                "p-p3-2".to_string()
            } else {
                format!("p-p{d}")
            }
        };
        let w = Waits {
            chain: &chain,
            after: "x",
            key: &key,
            item_key: &item_key,
            holder: &none,
            landed_as: &landed_as,
            filed: &filed,
        };
        assert_eq!(w.of("base", ""), ("x".into(), vec![]));
        assert_eq!(w.of("1", ""), ("ar-9".into(), vec!["p-p1".into()]));
        assert_eq!(
            w.of("1,2", "ar-5"),
            ("p-p1,p-p2".into(), vec!["p-p1".into()])
        );
        // A row unclash renamed is waited on by its own slug, not the done item's `<prefix>-p<N>`.
        assert_eq!(w.of("3", ""), ("p-p3-2".into(), vec![]));
        // A phase its done row landed is no wait, so the next one takes --after; one an item landed is
        // waited on by that item.
        assert_eq!(w.of("4", ""), ("x".into(), vec![]));
        assert_eq!(w.of("4,5", ""), ("other".into(), vec![]));
    }
}
