//! Who already holds a piece of work: the one rule and reader of the queue for "is this taken" (the
//! store op `owners`, the native `overlaps` and `owner-check` (tallies) and `row_last_done`, and the
//! plan phase a task names). An add, a set, a plan's queueing, notes' overlap report, dispatch's PR
//! twin and row close, agent-land's row close and fleet-sessions' PR owner all ask it, so one red,
//! one row, one PR and one plan phase each have one live item. It reads the active item files as
//! item-list lists them (the header's last value of a key wins, `row` as items.rs derive_row
//! derives it), under the shared lock the store op takes unless the caller passes `--held`.

use super::{board, store};
use crate::queue_item::refs::land_step_refs;
use crate::queue_item::{ends_ref, maybe, names_row, words, Item, Label};
use agent_core::caller::base;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// The active items in `dir`, in listing order: by state (queued, running, review), then
/// by file name. A file gone or unreadable by the time it is read is no item; one with no `slug:`
/// is none either, and is reported (skip_unslugged).
pub fn active_items(dir: &Path) -> Vec<Item> {
    store::ACTIVE
        .iter()
        .flat_map(|st| {
            store::items_in(&dir.join(st))
                .into_iter()
                .filter_map(move |f| {
                    let it = Item::parse(st, &String::from_utf8_lossy(&fs::read(&f).ok()?));
                    if it.is_none() {
                        skip_unslugged(&f);
                    }
                    it.map(|mut it| {
                        it.file = f.to_string_lossy().into_owned();
                        it.awaits = awaits(dir, &it);
                        it
                    })
                })
        })
        .collect()
}

/// `own_refs` of the item at `file`; empty for no file, or one that is no item.
pub(super) fn own_refs(file: &Path) -> String {
    fs::read(file)
        .ok()
        .and_then(|b| Item::parse("", &String::from_utf8_lossy(&b)))
        .map_or(String::new(), |it| it.own_refs())
}

/// `Item::awaits` of `it`: read only for a queued land step with an `after:`, the one item it bears on.
pub(super) fn awaits(dir: &Path, it: &Item) -> Vec<String> {
    if it.state != "queued" || it.after.is_empty() {
        return Vec::new();
    }
    let head = it.headline();
    if land_step_refs(head, head, "").is_empty() {
        return Vec::new();
    }
    let own = words(&it.own_refs());
    it.after
        .split_whitespace()
        .filter_map(|s| {
            let live = store::active_copies(dir, s).pop();
            live.or_else(|| store::latest_done(dir, s))
        })
        .map(|f| store::reviewed_pr(&f))
        .filter(|r| !r.is_empty() && !own.contains(&r.to_ascii_lowercase()))
        .collect()
}

/// The one answer for an active file with no `slug:` header (here and items.rs): say so on
/// stderr at every read.
pub(crate) fn skip_unslugged(f: &Path) {
    eprintln!(
        "agent-queue: skipping {}: no slug header (not listed)",
        f.display()
    );
}

/// What one owner check asks: the kind, the value it owns, the item not counted (by slug, and by
/// file path), the plan an add --plan is queueing (`AQ_ITEM_PLAN`), whose later phases share a
/// cause with it, whether a land step owns the PR it names, and whether `me` stays parked on the PR
/// beside its owner (`twin`, dispatch's pr_twin_owner: one PR, one lander) rather than leaving it.
#[derive(Default)]
pub struct Ask<'a> {
    pub kind: &'a str,
    pub value: &'a str,
    pub me: &'a str,
    pub me_file: &'a str,
    pub own_plan: &'a str,
    pub steps: bool,
    pub twin: bool,
}

/// The order PR owners rank in: queued and running ones first, as listed, then review ones by
/// `(queued, slug)`, so of two items parked on one PR the first queued owns it; a stand-in last.
pub fn rank(found: &mut [&Item]) {
    found.sort_by_key(|it| rank_key(it));
}

/// An owner's `rank` key: a stand-in after every other owner, and none for a queued or running
/// one, which keeps its listed place first.
pub fn rank_key(it: &Item) -> (bool, Option<(String, String)>) {
    (
        stand_in(it),
        (it.state == "review").then(|| (it.queued.clone(), it.slug.clone())),
    )
}

/// An item adopt-prs filed (`from: auto:adopt`) for a PR no item named, with no session running: it
/// stands in for the PR's own item, so any other owner of the PR outranks it. ar-11167 named
/// .dotfiles#6832 after its adopted item pr-<owner>-dotfiles-6832 was filed, and the
/// earlier-queued adopted item outranked it, so both got authors and validators (ar-11516).
pub fn stand_in(it: &Item) -> bool {
    it.from == "auto:adopt" && it.state != "running"
}

/// live_owner: the items, `me` aside, that own the value. Kinds, by value:
/// `area <project>:<area>`, `cause cause:<id>`, `row <board>:<id>` (`works_row`), `plan
/// <file>[#<phase>]`, and `pr <owner>/<repo>#<N>` (`owns_pr`). With `twin` the PR owners are
/// ranked by `rank`, and for a `me` in the queue a review item owns it only when it was queued
/// before `me` (ucp-486 and ucp-486-finish-landing both parked on #2127 and each got a lander,
/// ar-6427); a `stand_in` owns it over no other item, and any other item owns it over a stand-in.
pub fn owners<'a>(items: &'a [Item], q: &Ask) -> Result<Vec<&'a Item>, String> {
    let lv = q.value.to_ascii_lowercase();
    let mut hash = q.value.split('#');
    let (file, phase) = (hash.next().unwrap_or(""), hash.next());
    // jq's `$lv[:i]`, `$lv[i+1:]`: with no colon, the project is empty and the area drops one char.
    let (area_project, area) = lv.split_once(':').unwrap_or_else(|| {
        let rest = lv.char_indices().nth(1).map_or("", |(j, _)| &lv[j..]);
        ("", rest)
    });
    let owns = |it: &Item| -> Result<bool, String> {
        Ok(match q.kind {
            "area" => {
                it.project.eq_ignore_ascii_case(area_project) && it.area.eq_ignore_ascii_case(area)
            }
            "cause" => it.tagged(q.value) && (q.own_plan.is_empty() || !it.names_plan(q.own_plan)),
            "row" => it.works_row(q.value),
            "pr" => it.owns_pr(&lv, true, q.steps),
            "plan" => it.names_plan(file) && phase.is_none_or(|n| it.holds_phase(file, n)),
            k => return Err(format!("live_owner: no kind {k}")),
        })
    };
    let mine = items.iter().find(|it| it.slug == q.me);
    let before_me = |it: &Item| {
        let Some(m) = mine else { return true };
        match (stand_in(it), stand_in(m)) {
            (true, false) => false,
            (false, true) => true,
            _ => it.state != "review" || (&it.queued, &it.slug) < (&m.queued, &m.slug),
        }
    };
    let mut out = Vec::new();
    for it in items
        .iter()
        .filter(|it| it.slug != q.me && (q.me_file.is_empty() || it.file != q.me_file))
    {
        if owns(it)? && (q.kind != "pr" || !q.twin || before_me(it)) {
            out.push(it);
        }
    }
    if q.kind == "pr" && q.twin {
        rank(&mut out);
    }
    Ok(out)
}

/// The first board row of `mine`, its own or one it `takes:`, that `o` works too and may not share, so a
/// row never has two items at work (ar-11242: a failed item put back after its row was promoted again ran
/// beside the new item). Not another phase of its plan: phases may share a row, run side by side or in
/// after: order, and the phase owner check keeps two items off one phase. None for an ask's resume item,
/// which shares its asking item's row by design.
pub fn shared_row(mine: &Item, o: &Item) -> Option<String> {
    if mine.from.starts_with("ask:") || o.slug == mine.slug {
        return None;
    }
    let row = std::iter::once(mine.row.clone())
        .chain(words(&mine.takes))
        .find(|r| !r.is_empty() && o.works_row(r))?;
    let (phases, theirs) = (words(&mine.phases), words(&o.phases));
    let sibling = !mine.plan.is_empty()
        && base(&o.plan) == base(&mine.plan)
        && !phases.is_empty()
        && !theirs.is_empty()
        && !theirs.iter().any(|p| phases.contains(p));
    (!sibling).then_some(row)
}

/// The item a queued `mine` waits behind, and the row they share: a running or review one, and of two
/// queued ones the newer. Never a queued one that waits on `mine` down its after: chain, which would hold
/// both for ever; a started one waits on nothing, so it always holds.
pub fn row_ahead<'a>(items: &'a [Item], mine: &Item) -> Option<(&'a Item, String)> {
    items.iter().find_map(|o| {
        let row = shared_row(mine, o)?;
        let newer = || (&o.queued, &o.slug) > (&mine.queued, &mine.slug);
        let ahead = o.state != "queued" || (newer() && !waits_on(items, o, mine));
        ahead.then_some((o, row))
    })
}

/// Why the queued `mine` waits on a board row it works: the item ahead of it there (row_ahead).
pub fn row_wait(items: &[Item], mine: &Item) -> Option<String> {
    let (o, row) = row_ahead(items, mine)?;
    Some(format!("row {row}: {} is {} on it", o.slug, o.state))
}

/// `o` waits on `mine`, by its slug or a row it works, directly or down the after: chain of the active
/// items, a name read as waitpath reads it: the item of that slug, else the items working that board row.
fn waits_on(items: &[Item], o: &Item, mine: &Item) -> bool {
    let slugged = |name: &str| items.iter().any(|it| it.slug == name);
    let rows = std::iter::once(mine.row.clone()).chain(words(&mine.takes));
    let ids = rows.filter_map(|r| r.rsplit(':').next().map(String::from));
    let own: Vec<String> = std::iter::once(mine.slug.clone())
        .chain(ids.filter(|id| !id.is_empty() && !slugged(id)))
        .collect();
    let afters = |name: &String| -> Vec<String> {
        let slugged = slugged(name);
        items
            .iter()
            .filter(|it| match slugged {
                true => it.slug == *name,
                false => it.works(name),
            })
            .flat_map(|it| it.after.split_whitespace().map(String::from))
            .collect()
    };
    board::walk(&o.slug, &own, |level| {
        level.iter().map(|n| (n.clone(), afters(n))).collect()
    })
    .is_some()
}

/// overlaps: `<id><TAB><slug><TAB><state><TAB><sessions>` for each row id an item works or
/// takes, none of `me` (the item filing) and none of their plans or `own_plan` (one plan's phases
/// share words by design).
pub fn overlaps(items: &[Item], me: &[&str], own_plan: &str, ids: &[&str]) -> Vec<String> {
    let mut plans: Vec<&str> = items
        .iter()
        .filter(|it| me.contains(&it.slug.as_str()) && !it.plan.is_empty())
        .map(|it| it.plan.as_str())
        .collect();
    if !own_plan.is_empty() {
        plans.push(own_plan);
    }
    // Who may overlap does not hang on the id: decide it, and read each one's takes, once.
    let others: Vec<(&Item, Vec<String>)> = items
        .iter()
        .filter(|it| !me.contains(&it.slug.as_str()) && !plans.iter().any(|p| it.names_plan(p)))
        .map(|it| (it, words(&it.takes)))
        .collect();
    let mut out = Vec::new();
    for id in ids {
        for (it, takes) in &others {
            if names_row(&it.row, id) || takes.iter().any(|t| names_row(t, id)) {
                out.push(format!("{id}\t{}\t{}\t{}", it.slug, it.state, it.sessions));
            }
        }
    }
    out
}

/// task_plan_phase: `(<plan file>, <phase>)` when a task's first line opens "P6 of <plan>" or "Phase
/// 6 of the plan <plan>", or carries "Plan: <plan> phase P3" (plan_landed reads the same two forms).
pub fn task_plan_phase(line: &str) -> Option<(String, String)> {
    let first = ["Phase ", "P"].iter().find_map(|lead| {
        let (n, rest) = super::hold::split_digits(line.strip_prefix(lead)?)?;
        let rest = rest.strip_prefix(" of ")?;
        maybe(rest, "the plan ")
            .find_map(md_path_shortest)
            .map(|p| (p.to_string(), n.to_string()))
    });
    first.or_else(|| {
        line.match_indices("Plan: ").find_map(|(at, m)| {
            let r = &line[at + m.len()..];
            let p = md_path_then(r, |t| phase_after(t).is_some())?;
            let (n, _) = phase_after(&r[p.len()..])?;
            Some((p.to_string(), n.to_string()))
        })
    })
}

/// The shortest start of `s` that ends in `.md` with `[.,;:) ]` or the end after it, so a directory with a
/// space in it still reads (bash `_md_path`).
fn md_path_shortest(s: &str) -> Option<&str> {
    md_path_then(s, ends_ref)
}

/// The shortest start of `s` that ends in `.md` with `ok` true of what follows it (bash `_md_path`).
fn md_path_then(s: &str, ok: impl Fn(&str) -> bool) -> Option<&str> {
    s.match_indices(".md")
        .map(|(i, _)| i + 3)
        .find(|&e| e > 3 && ok(&s[e..]))
        .map(|e| &s[..e])
}

/// The phase number and the rest of `t` when it opens " phase P3" or " phase 3".
fn phase_after(t: &str) -> Option<(&str, &str)> {
    let t = t.strip_prefix(" phase ")?;
    super::hold::split_digits(t.strip_prefix('P').unwrap_or(t))
}

/// task_plan_phases: each `(<plan file>, <phases>)` a task or row brief says it runs: its first line's
/// `task_plan_phase`, else each line opening "Phases 6 and 7 of the plan <plan>" ("6 7"). A path is as
/// written (a leading `~` unexpanded).
pub(crate) fn task_plan_phases(task: &str) -> Vec<(String, String)> {
    let first = task.split('\n').next().unwrap_or("");
    if let Some((p, n)) = task_plan_phase(first) {
        return vec![(p, n)];
    }
    task.split('\n')
        .filter_map(|line| {
            let r = line
                .strip_prefix("Phases ")
                .or_else(|| line.strip_prefix("Phase "))?;
            let (nums, path) = r.split_once(" of the plan ")?;
            Label::joined(nums)?;
            let p = md_path_shortest(path)?;
            Some((p.to_string(), nums.replace(" and ", " ")))
        })
        .collect()
}

/// row_last_done: the newest done item naming the row `<board>:<key>`, by a whole line `row:
/// <row>` or `from: board:<row>` anywhere in the file, any case (as `grep -lixF` matched it).
pub fn row_last_done(dir: &Path, row: &str) -> Option<PathBuf> {
    let want = [format!("from: board:{row}"), format!("row: {row}")];
    let named = store::done_days(dir)
        .into_iter()
        .flat_map(|d| store::items_in(&d))
        .filter(|f| {
            fs::read(f).is_ok_and(|b| {
                String::from_utf8_lossy(&b)
                    .split('\n')
                    .any(|l| want.iter().any(|w| l.eq_ignore_ascii_case(w)))
            })
        });
    store::newest_done(named.collect::<Vec<_>>())
}

/// Whether a returned item holds what a new item filed from its row would lose, so the row's promote
/// reopens it (addrun returned_work): a PR, a pushed branch, a salvage, a reviewed PR (a validate item's
/// work, with its verdict), a command (`run`: a job's, admitted once, which a row cannot carry), or the
/// origin of an item another item filed (`from: item:`, with its `takes`).
pub fn carries_work(field: &dyn Fn(&str) -> String) -> bool {
    ["pr", "branch", "salvage", "review_pr", "run"]
        .iter()
        .any(|k| !field(k).is_empty())
        || field("from").starts_with("item:")
}

/// The rows, `<board>:<key>` lowercased, whose newest done item (newest_done's order) went back to them
/// holding what a new item would lose (carries_work), which the row's promote reopens (addrun returned_work). Read in one pass
/// over the done items: a board walk asks it of every row a file lock holds.
pub fn rows_with_returned_work(dir: &Path) -> HashSet<String> {
    let mut newest = HashMap::new();
    let days = store::done_days(dir);
    for f in days.iter().flat_map(|d| store::items_in(d)) {
        let Ok(text) = fs::read(&f) else { continue };
        let text = String::from_utf8_lossy(&text);
        let field = |k: &str| {
            let head = text.lines().take_while(|l| *l != "---");
            let mut at = head.filter_map(|l| l.strip_prefix(k)?.strip_prefix(':'));
            at.next().unwrap_or("").trim()
        };
        let work = field("end_reason") == "returned" && carries_work(&|k| field(k).to_string());
        let mtime = fs::metadata(&f).and_then(|m| m.modified()).ok();
        let run = (field("finished").to_string(), mtime, f.clone(), work);
        let from = field("from").strip_prefix("board:").unwrap_or("");
        for row in [field("row"), from].into_iter().filter(|r| !r.is_empty()) {
            let kept = newest
                .entry(row.to_ascii_lowercase())
                .or_insert_with(|| run.clone());
            if run > *kept {
                *kept = run.clone();
            }
        }
    }
    let with_work = newest.into_iter().filter(|(_, run)| run.3);
    with_work.map(|(row, _)| row).collect()
}

#[cfg(test)]
mod tests;
