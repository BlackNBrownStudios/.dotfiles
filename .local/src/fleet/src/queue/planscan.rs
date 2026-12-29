//! What add --plan reads of the queue's done items and the board: the phases a closed item landed
//! (the bash `landed_phase_rows`, `plan_landed`), the board rows that stand for a plan's phases
//! (`plan_phase_rows`), and the `plan-drift` check that an open box has a landed item.

use super::{closerows, owners, plan, store, story};
use crate::json::Value;
use crate::plans;
use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// `realpath -m`: the absolute path with `.` and `..` folded and the part that exists resolved.
pub(crate) fn realpath_m(p: &str) -> String {
    let abs = if p.starts_with('/') {
        PathBuf::from(p)
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    };
    let mut parts: Vec<std::ffi::OsString> = Vec::new();
    for c in abs.components() {
        match c {
            Component::ParentDir => {
                parts.pop();
            }
            Component::Normal(s) => parts.push(s.to_owned()),
            _ => {}
        }
    }
    let mut cut = parts.len();
    loop {
        let head: PathBuf = std::iter::once(std::ffi::OsString::from("/"))
            .chain(parts[..cut].iter().cloned())
            .collect();
        if let Ok(real) = fs::canonicalize(&head) {
            let mut out = real;
            out.extend(&parts[cut..]);
            return out.to_string_lossy().into_owned();
        }
        if cut == 0 {
            break;
        }
        cut -= 1;
    }
    let out: PathBuf = std::iter::once(std::ffi::OsString::from("/"))
        .chain(parts)
        .collect();
    out.to_string_lossy().into_owned()
}

/// A path with a leading `~` made the home directory.
pub(crate) fn expand_home(p: &str) -> String {
    match p.strip_prefix('~') {
        Some(rest) => format!("{}{rest}", std::env::var("HOME").unwrap_or_default()),
        None => p.to_string(),
    }
}

/// Whether the path `p` a brief or an item's `plan:` names is the plan file `plan` (a realpath), not one of
/// the same name in another project.
pub(super) fn same_plan(p: &str, plan: &str) -> bool {
    p == plan || realpath_m(&expand_home(p)) == plan
}

/// Whether the path `p` is another plan file that is there: one of the same name elsewhere. A path that is
/// gone may be this plan before it moved.
pub(super) fn other_plan(p: &str, plan: &str) -> bool {
    let path = expand_home(p);
    path.starts_with('/') && Path::new(&path).is_file() && !same_plan(&path, plan)
}

/// [`other_plan`] for a brief, `rest` its text after `of the plan `.
fn other_file(rest: &str, plan: &str) -> bool {
    other_plan(rest.split(": ").next().unwrap_or_default(), plan)
}

/// One phase a done item closed ok landed.
#[derive(Debug, PartialEq)]
pub(super) struct Landed {
    pub plan: String,
    pub n: u64,
    pub slug: String,
    /// The plan's lines carry other rows' ids and not its own, so this is the number it was filed with: add --plan
    /// still counts it landed, plan-drift does not read that line's box (row_phases).
    pub kept: bool,
    /// The item's `pr:`, `-` with none.
    pub pr: String,
}

/// A done item as LANDED_ITEMS_AWK read it: the first value of each header key, and the task (its
/// first body line, then each later line opening `Phase N`).
pub(super) struct Rec {
    pub slug: String,
    /// The item's board row, `<board>:<key>` (closerows::row_of).
    pub row: String,
    pub plan: String,
    phases: String,
    pub pr: String,
    /// The `merged:` oids its landing wrote (agent-land, reap of a merged PR).
    pub merged: String,
    /// The rows it takes (`takes:`), space-separated.
    pub takes: String,
    pub task: String,
}

/// The item as a landing, none for one whose close lands no phase.
pub(super) fn record(text: &str) -> Option<Rec> {
    let mut h: HashMap<&str, String> = HashMap::new();
    let (mut body, mut n) = (false, 0);
    let mut task = String::new();
    for line in text.split('\n') {
        if !body {
            if line == "---" {
                body = true;
            } else if let Some((k, v)) = line.split_once(':') {
                h.entry(k)
                    .or_insert_with(|| v.trim_start_matches(' ').to_string());
            }
            continue;
        }
        if n == 0 {
            task = line.to_string();
        } else if line.starts_with("Phase")
            && line
                .trim_start_matches("Phase")
                .trim_start_matches('s')
                .strip_prefix(' ')
                .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
        {
            task.push('\n');
            task.push_str(line);
        }
        n += 1;
    }
    let get = |k: &str| h.get(k).cloned().unwrap_or_default();
    let proof = !get("pr").is_empty() || !get("report").is_empty();
    // A validate item judges another item's PR, so its own close lands no phase.
    if get("tags").split(' ').any(|t| t == "validate")
        || get("status") != "ok"
        || get("partial") == "yes"
        || !(proof || get("end_reason") == "landed_by_other")
    {
        return None;
    }
    Some(Rec {
        slug: get("slug"),
        row: closerows::row_of(&get("row"), &get("from")).to_string(),
        plan: get("plan"),
        phases: get("phases"),
        pr: get("pr"),
        merged: get("merged"),
        takes: get("takes"),
        task,
    })
}

/// Each plan's checklist by its realpath, read once; none for a plan that is gone or unreadable.
type Lists = HashMap<String, Option<Vec<plan::Phase>>>;

fn list_of<'a>(lists: &'a mut Lists, canon: &str) -> Option<&'a [plan::Phase]> {
    lists
        .entry(canon.to_string())
        .or_insert_with(|| {
            Path::new(canon)
                .is_file()
                .then(|| plan::phases(&Value::Arr(plans::phase_list(canon)).to_json()).ok())
                .flatten()
        })
        .as_deref()
}

/// The phases the item that works board row `row` landed in its plan now: the lines that carry the row's
/// id, wherever they sit and however they read, so a phase inserted mid-list after the item closed does not
/// shift it onto another line's box (ar-10542). With only other rows' ids on the lines, the numbers it was
/// filed with, marked kept (true). None when the item works no row, the plan cannot be read or no line of it
/// carries any id, as a plan add --plan never filed: its numbers stand.
pub(super) fn row_phases(
    row: &str,
    list: Option<&[plan::Phase]>,
    filed: &str,
) -> Option<Vec<(String, bool)>> {
    let id = row.rsplit(':').next().filter(|id| !id.is_empty())?;
    let list = list.filter(|l| l.iter().any(|p| p.row.is_some()))?;
    Some(match plan::at_row(list, id) {
        Some(ns) => ns.split(' ').map(|n| (n.to_string(), false)).collect(),
        None => filed
            .split([',', ' '])
            .filter(|p| !p.is_empty())
            .map(|n| (n.to_string(), true))
            .collect(),
    })
}

/// The phases each ok close landed, by the plan's realpath.
fn rows_of(rec: &Rec, lists: &mut Lists) -> Vec<Landed> {
    let srcs = if rec.plan.is_empty() {
        owners::task_plan_phases(&rec.task)
    } else {
        vec![(rec.plan.clone(), rec.phases.clone())]
    };
    let mut out = Vec::new();
    for (path, phases) in srcs {
        let canon = realpath_m(&expand_home(&path));
        let placed = row_phases(&rec.row, list_of(lists, &canon), &phases);
        let phases = placed.unwrap_or_else(|| {
            phases
                .split([',', ' '])
                .filter(|p| !p.is_empty())
                .map(|p| (p.to_string(), false))
                .collect()
        });
        for (p, kept) in phases {
            if !p.bytes().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let Ok(n) = p.parse::<u64>() else { continue };
            out.push(Landed {
                plan: canon.clone(),
                n,
                slug: rec.slug.clone(),
                kept,
                pr: if rec.pr.is_empty() {
                    "-".into()
                } else {
                    rec.pr.clone()
                },
            });
        }
    }
    out
}

/// The boxes one done item's close landed, those plan-drift names while they are open.
pub(super) fn landed_by(text: &str) -> Vec<Landed> {
    record(text)
        .filter(|_| mentions_phase(text))
        .map_or_else(Vec::new, |r| rows_of(&r, &mut Lists::new()))
        .into_iter()
        .filter(|l| !l.kept)
        .collect()
}

/// The done item files, each day dir's `*.md`.
fn done_files(dir: &Path) -> Vec<PathBuf> {
    store::done_days(dir)
        .iter()
        .flat_map(|d| store::items_in(d))
        .collect()
}

/// The phases the done items landed whose file text passes `keep`. A plan path `lists` has a phase list
/// for already has its items placed against that list, not against the file as it reads now.
fn landed_placed(dir: &Path, keep: impl Fn(&str) -> bool, lists: &mut Lists) -> Vec<Landed> {
    done_files(dir)
        .iter()
        .filter_map(|f| fs::read(f).ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .filter(|t| keep(t))
        .filter_map(|t| record(&t))
        .flat_map(|r| rows_of(&r, lists))
        .collect()
}

/// The phases the done items landed on `plan`, by its realpath, oldest file first; with `text`, keyed
/// items are placed against that file's phase list, as if it were the plan.
fn landed_on(dir: &Path, plan: &str, text: Option<&str>) -> Vec<Landed> {
    let canon = realpath_m(plan);
    let base = format!("/{}", plan.rsplit('/').next().unwrap_or(plan));
    let mut lists = Lists::new();
    if let Some(f) = text {
        let list = plan::phases(&Value::Arr(plans::phase_list(f)).to_json()).ok();
        lists.insert(canon.clone(), list);
    }
    landed_placed(dir, |t| t.contains(&base), &mut lists)
        .into_iter()
        .filter(|l| l.plan == canon)
        .collect()
}

/// plan_landed: `(phase, slug)` of each phase another item landed on `plan`, oldest file first.
pub(super) fn plan_landed(dir: &Path, plan: &str) -> Vec<(u64, String)> {
    landed_on(dir, plan, None)
        .into_iter()
        .map(|l| (l.n, l.slug))
        .collect()
}

/// A done item that may land a phase: it closed ok and its text names a plan phase one of four ways.
fn mentions_phase(t: &str) -> bool {
    let ok = t.lines().any(|l| l.starts_with("status: ok"));
    ok && t.lines().any(|l| {
        let phase_of = |s: &str| {
            let r = s.strip_prefix("Phase ").or_else(|| s.strip_prefix('P'));
            r.is_some_and(|r| {
                let rest = r.trim_start_matches(|c: char| c.is_ascii_digit());
                rest.len() < r.len() && rest.starts_with(" of ")
            })
        };
        let phases_of = l
            .strip_prefix("Phase")
            .map(|r| r.strip_prefix('s').unwrap_or(r))
            .and_then(|r| r.strip_prefix(' '))
            .is_some_and(|r| {
                r.starts_with(|c: char| c.is_ascii_digit()) && r.contains(" of the plan ")
            });
        l.strip_prefix("plan: ").is_some_and(|r| !r.is_empty())
            || phase_of(l)
            || phases_of
            || l.contains("Plan: ") && l.contains(".md phase")
    })
}

/// plan-drift: `<plan>\tP<n>\t<slug>\t<pr>` for each landed phase whose box is still open, sorted.
pub(super) fn drift(dir: &Path) -> Result<Vec<String>, String> {
    if !dir.join("done").is_dir() {
        return Ok(Vec::new());
    }
    let mut lists = Lists::new();
    let mut rows: Vec<(String, u64, String, String)> =
        landed_placed(dir, mentions_phase, &mut lists)
            .into_iter()
            .filter(|l| !l.kept)
            .map(|l| (l.plan, l.n, l.slug, l.pr))
            .collect();
    rows.sort_by(|a, b| {
        format!("{}\t{}\t{}\t{}", a.0, a.1, a.2, a.3)
            .cmp(&format!("{}\t{}\t{}\t{}", b.0, b.1, b.2, b.3))
    });
    rows.dedup();
    let mut out = Vec::new();
    for (plan, n, slug, pr) in rows {
        let list = list_of(&mut lists, &plan).unwrap_or_default();
        if list
            .iter()
            .any(|p| p.state == "open" && p.n.as_f64() == Some(n as f64))
        {
            out.push(format!("{plan}\tP{n}\t{slug}\t{pr}"));
        }
    }
    Ok(out)
}

/// The numbers of the open phases of a plan file; none for a file that is gone or has no `- [ ]` box.
fn open_phases(file: &str) -> Vec<u64> {
    let Ok(text) = fs::read_to_string(file) else {
        return Vec::new();
    };
    if !text
        .lines()
        .any(|l| l.starts_with("- [ ] ") || l.starts_with("* [ ] "))
    {
        return Vec::new();
    }
    plans::phase_list(file)
        .iter()
        .filter(|p| p.at("state").as_str() == Some("open"))
        .filter_map(|p| p.at("n").as_f64())
        .map(|n| n as u64)
        .collect()
}

/// plan-drift --plan <P> [--after <F>]: the drift lines of P alone; with `after`, the lines writing F's
/// text over P would add: each phase a done item landed, placed against F (by its row, as drift
/// places them against the plan), open in F, from an item with no drift on P now. A path a session reuses
/// for a new plan (Claude Code keeps one plan file per session) would otherwise point those done items
/// at the new plan's open boxes (ar-10607).
pub(super) fn drift_of(dir: &Path, plan: &str, after: Option<&str>) -> Vec<String> {
    let canon = realpath_m(&expand_home(plan));
    let open_in = |text: Option<&str>| {
        let ph = open_phases(text.unwrap_or(&canon));
        landed_on(dir, &canon, text)
            .into_iter()
            .filter(move |l| !l.kept && ph.contains(&l.n))
    };
    let now: Vec<Landed> = open_in(None).collect();
    let rows = match after {
        Some(f) => open_in(Some(f))
            .filter(|l| !now.iter().any(|d| d.slug == l.slug))
            .collect(),
        None => now,
    };
    let mut rows: Vec<String> = rows
        .into_iter()
        .map(|l| format!("{}\tP{}\t{}\t{}", l.plan, l.n, l.slug, l.pr))
        .collect();
    rows.sort();
    rows.dedup();
    rows
}

/// One board row that stands for phases of a plan.
#[derive(Debug, PartialEq)]
pub(super) struct PhaseRow {
    pub id: String,
    pub state: String,
    pub gated: bool,
    /// Space-joined phase numbers: those of the lines that carry its id, else those its brief or label
    /// names (`filed`); empty for a row that names the plan with no phase number.
    pub phases: String,
    /// The phase numbers its brief or label names, as the plan was numbered when it was filed.
    pub filed: String,
    /// Whether a line of the plan carries its id.
    pub placed: bool,
    pub project: String,
}

/// The start of the detail line between a taken row's own words and the brief of the phase that runs on it
/// ([`taken_mark`]): a brief is read after it.
pub(super) const TAKEN_MARK: &str = "taken by a plan phase, which runs on this row";

/// The mark line of a phase that also closes the rows `closes`, which its promote reads back ([`mark_closes`]).
pub(super) fn taken_mark(closes: &[&str]) -> String {
    match closes {
        [] => format!("{TAKEN_MARK}:"),
        ids => format!("{TAKEN_MARK} and closes {}:", ids.join(" ")),
    }
}

fn is_mark(l: &str) -> bool {
    l.trim().starts_with(TAKEN_MARK)
}

/// The rows (space-separated ids) the last mark line in `task` says its phase closes, empty with none.
pub(super) fn mark_closes(task: &str) -> &str {
    let last = task.lines().rev().find(|l| is_mark(l));
    last.and_then(|l| l.trim().strip_prefix(TAKEN_MARK))
        .and_then(|l| l.strip_prefix(" and closes ")?.strip_suffix(':'))
        .unwrap_or_default()
}

/// The rows a promoted phase closes: those of its mark line ([`mark_closes`]) the lines that carry its row
/// (`row`, `<project>:<id>`) still take, as the plan can be edited while the row waits. All of them when the
/// plan cannot be read or no line carries the row.
pub(super) fn closes_now(task: &str, row: &str) -> String {
    let ids = mark_closes(task).split_whitespace();
    let ids: Vec<&str> = match line_takes(task, row) {
        Some(now) => ids.filter(|id| now.iter().any(|t| t == id)).collect(),
        None => ids.collect(),
    };
    ids.join(" ")
}

/// The rows the plan's lines that carry board row `row` take now, none when no line carries it.
fn line_takes(task: &str, row: &str) -> Option<Vec<String>> {
    let id = row.rsplit(':').next().filter(|id| !id.is_empty())?;
    let (_, rest) = briefed(task).lines().find_map(brief_at)?;
    let (path, _) = rest.split_once(": ")?;
    let mut lists = Lists::new();
    let list = list_of(&mut lists, &realpath_m(&expand_home(path)))?;
    plan::at_row(list, id)?;
    let lines = list.iter().filter(|p| p.row.as_deref() == Some(id));
    Some(lines.flat_map(|p| plans::phase_takes(&p.name)).collect())
}

/// A board row's `details`, a list or one string, as its lines.
pub(super) fn detail_lines(details: &Value) -> Vec<String> {
    match details {
        Value::Arr(v) => v.iter().map(Value::text).collect(),
        Value::Null => Vec::new(),
        o => vec![o.text()],
    }
}

/// Whether a phase left on the board already runs on this row, so no other phase takes it.
pub(super) fn is_taken(row: &Value) -> bool {
    detail_lines(row.at("details")).iter().any(|l| is_mark(l))
}

/// The part of a row's or item's words that holds a phase brief: what follows the last [`TAKEN_MARK`], else all.
fn briefed(d: &str) -> &str {
    d.rsplit_once(TAKEN_MARK).map_or(d, |(_, b)| b)
}

/// The `N( and N)*` after `(^|\s)Phases? ` and before ` of the plan ` in `d`, as "N N", and the text
/// after it.
pub(super) fn brief_at(d: &str) -> Option<(String, &str)> {
    for (i, _) in d.match_indices("Phase") {
        if i > 0 && !d[..i].ends_with(char::is_whitespace) {
            continue;
        }
        let r = &d[i + 5..];
        let r = r.strip_prefix('s').unwrap_or(r);
        let Some(r) = r.strip_prefix(' ') else {
            continue;
        };
        let mut end = 0;
        loop {
            let t = &r[end..];
            let dg = t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len());
            if dg == 0 {
                break;
            }
            end += dg;
            match r[end..].strip_prefix(" and ") {
                Some(n) if n.starts_with(|c: char| c.is_ascii_digit()) => end += 5,
                _ => break,
            }
        }
        if let Some(rest) = r[end..].strip_prefix(" of the plan ").filter(|_| end > 0) {
            return Some((r[..end].replace(" and ", " "), rest));
        }
    }
    None
}

/// The first `(P<n>[+<m>]*, <heading>)` label in a row's text whose heading is `heading`, as "n m".
fn label_phases(text: &str, heading: &str) -> Option<String> {
    let at = text.find("(P")?;
    let r = &text[at + 2..];
    let mut end = 0;
    loop {
        let dg = r[end..]
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(r.len() - end);
        if dg == 0 {
            return None;
        }
        end += dg;
        if r[end..].starts_with('+') && r[end + 1..].starts_with(|c: char| c.is_ascii_digit()) {
            end += 1;
        } else {
            break;
        }
    }
    let h = r[end..].strip_prefix(", ")?;
    let h = &h[..h.find(')')?];
    (!h.is_empty() && h == heading).then(|| r[..end].replace('+', " "))
}

/// A board row's details as one line: the joined list, or its text.
fn details_text(r: &Value) -> String {
    let det = r.at("details");
    let d = if det.items().is_empty() {
        det.text()
    } else {
        det.items()
            .iter()
            .map(|x| x.text())
            .collect::<Vec<_>>()
            .join(" ")
    };
    d.replace(['\t', '\n'], " ")
}

/// Whether a tag holds the row back: after, at, ask, pr, hold, rbw, nightly or outbox.
fn is_gated(tags: &[String]) -> bool {
    tags.iter().any(|t| {
        [
            "after", "at", "ask", "pr", "hold", "rbw", "nightly", "outbox",
        ]
        .iter()
        .any(|g| t.strip_prefix(g).is_some_and(|x| x.starts_with('/')))
    })
}

/// plan_phase_rows: each open or started board row that stands for phases of `plan`.
pub(super) fn phase_rows(board: &Value, plan: &str, epic: &str) -> Vec<PhaseRow> {
    let live = |r: &&Value| matches!(r.at("state").as_str(), Some("open" | "doing"));
    let list = plan::phases(&Value::Arr(plans::phase_list(plan)).to_json()).unwrap_or_default();
    rows_for(
        board.at("rows").items().iter().filter(live),
        plan,
        epic,
        &list,
    )
}

/// `(phase, row id)` of each phase a done board row landed on `plan`, whatever its item says: a peer's
/// `failed` close can stand for an ok one (ar-11112). Only a row of this very file counts, on the lines that
/// carry its id now: a phase skipped by mistake is work nobody does, so a number alone or a plan of the same
/// name lands nothing. Neither does a row closed on an
/// item's word with no PR (ar-10505).
pub(super) fn rows_landed(
    board: &Value,
    plan: &str,
    epic: &str,
    list: &[plan::Phase],
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let landed = |r: &&Value| {
        let on_items_word = r.at("marker").text().contains(" item:");
        r.at("state").as_str() == Some("done")
            && (!r.at("prs").items().is_empty() || !on_items_word)
    };
    for r in rows_for(
        board.at("done").items().iter().filter(landed),
        plan,
        epic,
        list,
    ) {
        for n in r.phases.split_whitespace().filter(|_| r.placed) {
            out.push((n.to_string(), r.id.clone()));
        }
    }
    out
}

/// The rows of `rows` that stand for phases of `plan`, by a brief naming the plan's file or, under the
/// plan's epic, a title label carrying the plan's heading; each placed on the lines of `list` that carry its id.
fn rows_for<'a>(
    rows: impl Iterator<Item = &'a Value>,
    plan: &str,
    epic: &str,
    list: &[plan::Phase],
) -> Vec<PhaseRow> {
    let heading = plans::read(plan)
        .and_then(|t| plans::heading(&t))
        .unwrap_or_default();
    let epic = epic.to_ascii_lowercase();
    let mut out = Vec::new();
    for r in rows {
        let id = r.at("id").text();
        let state = r.at("state").text();
        if id.is_empty() {
            continue;
        }
        let tags: Vec<String> = r.at("tags").items().iter().map(|t| t.text()).collect();
        let holder = owners::Item {
            task: details_text(r),
            ..owners::Item::default()
        };
        let d = &holder.task;
        let filed = if holder.names_plan(plan) {
            match brief_at(briefed(d)) {
                Some((_, rest)) if other_file(rest, plan) => continue,
                Some((p, _)) => p,
                // A row held in Waiting that only cites the plan is other work, not a phase of it.
                None if story::in_waiting(r) && !holder.holds_plan(plan) => continue,
                None => String::new(),
            }
        } else if !epic.is_empty()
            && !heading.is_empty()
            && !d.contains(" of the plan ")
            && tags
                .iter()
                .any(|t| t.to_ascii_lowercase() == format!("of/{epic}"))
        {
            match label_phases(&r.at("text").text(), &heading) {
                Some(p) => p,
                None => continue,
            }
        } else {
            continue;
        };
        let at = plan::at_row(list, &id);
        out.push(PhaseRow {
            placed: at.is_some(),
            phases: at.unwrap_or_else(|| filed.clone()),
            filed,
            id,
            state,
            gated: is_gated(&tags),
            project: r.at("project").text(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;
    use crate::test_util::{write, Scratch};

    fn lines(names: &[&str]) -> Vec<plan::Phase> {
        let line = |(i, name): (usize, &&str)| {
            plan::Phase::new("done".into(), name.to_string(), Value::Num((i + 1) as f64))
        };
        names.iter().enumerate().map(line).collect()
    }

    #[test]
    fn a_brief_names_its_phases() {
        assert_eq!(
            brief_at("x Phases 4 and 5 of the plan /p/a.md"),
            Some(("4 5".into(), "/p/a.md"))
        );
        assert_eq!(
            brief_at("Phase 12 of the plan /p/a.md"),
            Some(("12".into(), "/p/a.md"))
        );
        assert_eq!(brief_at("xPhase 3 of the plan /p/a.md"), None);
        assert_eq!(brief_at("Phase 3 of /p/a.md"), None);
    }

    #[test]
    fn a_taken_rows_mark_names_the_rows_it_closes_and_its_brief_follows_it() {
        let brief = |p: &str| {
            format!("Phase 2 of the plan {p}: Do y. Read the plan whole, then do ONLY this phase, to merged.")
        };
        let (old, new) = (brief("/o.md"), brief("/p.md"));
        let mark = taken_mark(&["ar-5", "ar-6"]);
        assert_eq!(
            mark_closes(&format!("t\n{old}\n{mark}\n{new}")),
            "ar-5 ar-6"
        );
        assert_eq!(mark_closes(&format!("t\n{}\n{new}", taken_mark(&[]))), "");
        assert_eq!(mark_closes(&new), "");
        let one = format!("{old} {mark} Phase 3 of the plan /p.md: new");
        assert_eq!(brief_at(briefed(&one)), Some(("3".into(), "/p.md: new")));
    }

    #[test]
    fn a_promoted_phase_closes_the_rows_of_its_mark_that_its_line_still_takes() {
        let s = Scratch::new("planscan-closes");
        let f = s.0.join("p.md");
        let mark = taken_mark(&["ar-5", "ar-6"]);
        let task = format!("t\n{mark}\nPhase 2 of the plan {}: Port the writer. Read the plan whole, then do ONLY this phase, to merged.", f.display());
        let closes = |checklist: &str| {
            write(&f, &format!("## Phases\n\n{checklist}"));
            closes_now(&task, "p:ar-9")
        };
        let port = "- [ ] Port the writer: takes ar-5 and takes ar-7 <!-- row:ar-9 -->\n";
        // ar-6 is another line's now, and ar-7 is one the row was not held with.
        let flip = "- [ ] Flip the remotes: takes ar-6\n";
        assert_eq!(closes(&format!("- [x] Draw it\n{port}{flip}")), "ar-5");
        // Its line moved and reworded is still its line: the id finds it.
        let moved = "- [ ] Port all of it: takes ar-5 <!-- row:ar-9 -->\n";
        assert_eq!(closes(&format!("{moved}- [x] Draw it\n{flip}")), "ar-5");
        assert_eq!(
            closes("- [x] Draw it\n- [ ] Port the writer <!-- row:ar-9 -->\n"),
            ""
        );
        // NEGATIVE CONTROL: with no line carrying its row, or no plan, every row of the mark stands.
        assert_eq!(
            closes(&format!(
                "- [x] Draw it\n- [ ] Port the writer: takes ar-5\n{flip}"
            )),
            "ar-5 ar-6"
        );
        std::fs::remove_file(&f).unwrap();
        assert_eq!(closes_now(&task, "p:ar-9"), "ar-5 ar-6");
    }

    #[test]
    fn a_title_label_names_phases_of_its_heading() {
        assert_eq!(
            label_phases("do it (P4+5, Fix CI)", "Fix CI").as_deref(),
            Some("4 5")
        );
        assert_eq!(label_phases("do it (P4, Other)", "Fix CI"), None);
        assert_eq!(label_phases("do it (P4)", "Fix CI"), None);
    }

    #[test]
    fn a_done_item_lands_only_with_proof() {
        let ok = "slug: a\nstatus: ok\npr: o/r#1\nplan: /x/p.md\nphases: 1 2\n---\ntask\n";
        let r = rows_of(&record(ok).unwrap(), &mut Lists::new());
        assert_eq!(r.len(), 2);
        assert_eq!((r[1].n, r[1].pr.as_str()), (2, "o/r#1"));
        assert!(record("slug: a\nstatus: ok\nplan: /x/p.md\nphases: 1\n---\nt\n").is_none());
        assert!(record("slug: a\nstatus: ok\nend_reason: landed_by_other\n---\nt\n").is_some());
        assert!(record("slug: a\nstatus: ok\npr: o/r#1\npartial: yes\n---\nt\n").is_none());
        assert!(record("slug: a\nstatus: ok\npr: o/r#1\ntags: red validate\n---\nt\n").is_none());
    }

    #[test]
    fn a_hand_queued_item_lands_the_phase_its_task_names() {
        let t = "slug: a\nstatus: ok\npr: o/r#1\n---\nPhase 3 of the plan /x/p.md: do it\n";
        let r = rows_of(&record(t).unwrap(), &mut Lists::new());
        assert_eq!((r.len(), r[0].n), (1, 3));
    }

    #[test]
    fn a_rows_item_lands_the_lines_that_carry_its_row() {
        let mut list = lines(&["the reader", "a new step", "port the writer"]);
        list[0].row = Some("ar-1".into());
        list[2].row = Some("ar-3".into());
        let at = |row: &str, filed: &str| row_phases(row, Some(&list), filed);
        assert_eq!(at("p:ar-1", "1"), Some(vec![("1".into(), false)]));
        // Filed as phase 2, its line is phase 3 now: it lands 3, not the line inserted at 2.
        assert_eq!(at("p:ar-3", "2"), Some(vec![("3".into(), false)]));
        // Only other rows' ids are on the lines: the number it was filed with, kept.
        assert_eq!(at("p:ar-9", "2"), Some(vec![("2".into(), true)]));
        // No row, or no plan: its phases: stand.
        assert_eq!(at("", "1"), None);
        assert_eq!(row_phases("p:ar-1", None, "1"), None);
        // No line carries any id, so none was lost: phases: set by hand stand, and its close ticks them.
        let bare = lines(&["the reader", "port the writer"]);
        assert_eq!(row_phases("p:ar-1", Some(&bare), "1"), None);
        let ok = "slug: a\nstatus: ok\npr: o/r#1\nplan: /x/p.md\nphases: 2\nfrom: board:p:ar-3\n---\ntask\n";
        assert_eq!(record(ok).unwrap().row, "p:ar-3");
        let row = "slug: a\nstatus: ok\npr: o/r#1\nrow: p:ar-4\nfrom: board:p:ar-3\n---\ntask\n";
        assert_eq!(record(row).unwrap().row, "p:ar-4");
    }

    #[test]
    fn a_waiting_row_that_only_cites_the_plan_is_no_phase_row() {
        let row = |section: &str| {
            let b = format!(
                r#"{{"rows":[{{"id":"ar-1","state":"open","section":"{section}","tags":["after/ar-0"],"details":["see /x/p.md"],"project":"p"}}]}}"#
            );
            phase_rows(&json::parse(&b).unwrap(), "/x/p.md", "").len()
        };
        assert_eq!((row("waiting"), row("backlog")), (0, 1));
    }

    /// The brief add --plan writes for phase `n` of /x/p.md.
    fn brief(n: &str, title: &str) -> String {
        format!(
            "Phase {n} of the plan /x/p.md: {title}. Read the plan whole, then do ONLY this phase"
        )
    }

    /// The phases done row ar-1, in `state` with detail `d`, lands on `list`.
    fn at(list: &[plan::Phase], state: &str, d: &str) -> Vec<(String, String)> {
        let b = format!(
            r#"{{"rows":[],"done":[{{"id":"ar-1","state":"{state}","details":["{d}"]}}]}}"#
        );
        rows_landed(&json::parse(&b).unwrap(), "/x/p.md", "", list)
    }

    fn on(n: &str) -> Vec<(String, String)> {
        vec![(n.to_string(), "ar-1".to_string())]
    }

    /// The reader, a new step and the writer, the reader carrying row ar-1.
    fn landed_list() -> Vec<plan::Phase> {
        let mut list = lines(&["the reader", "a new step", "port the writer"]);
        list[0].row = Some("ar-1".into());
        list
    }

    #[test]
    fn a_done_row_lands_the_lines_that_carry_its_id_now() {
        let mut list = landed_list();
        assert_eq!(at(&list, "done", &brief("1", "the reader")), on("1"));
        // Filed as phase 2 under other words: the line that carries its id is its phase.
        assert_eq!(at(&list, "done", &brief("2", "gone")), on("1"));
        list[0].row = Some("ar-3".into());
        list[2].row = Some("ar-1".into());
        assert_eq!(at(&list, "done", &brief("1", "the reader")), on("3"));
        // NEGATIVE CONTROL: no line carries it, and a number alone says nothing of what the row did.
        list[2].row = None;
        assert_eq!(at(&list, "done", &brief("1", "the reader")), vec![]);
        assert_eq!(
            at(
                &list,
                "done",
                "found in Phase 2 of the plan /x/p.md: a log line"
            ),
            vec![]
        );
        // A brief naming a path that is gone, with no line carrying its id, lands nothing either.
        let gone = brief("1", "the reader").replace("/x/", "/gone/");
        assert_eq!(at(&list, "done", &gone), vec![]);
        // A row id is one row's on the whole board: the line that carries it places it, whatever path it names.
        list[0].row = Some("ar-1".into());
        assert_eq!(at(&list, "done", &gone), on("1"));
    }

    #[test]
    fn a_done_row_lands_only_for_its_mark_and_real_work() {
        let list = landed_list();
        // A row a phase took lands the phase its mark brings, not the one its own words name (ar-11151).
        let mark = taken_mark(&[]);
        let took = format!(
            "{} {mark} {}",
            brief("1", "the reader").replace("/x/", "/gone/"),
            brief("3", "port the writer")
        );
        assert_eq!(at(&list, "done", &took), on("1"));
        // A dropped row lands no phase; one that only cites the plan lands one only on a line that carries its id.
        assert_eq!(at(&list, "dropped", &brief("1", "the reader")), vec![]);
        assert_eq!(at(&list, "done", "see /x/p.md"), on("1"));
        assert_eq!(at(&lines(&["the reader"]), "done", "see /x/p.md"), vec![]);
        // Closed on its item's word alone, with no PR, it did no phase work (ar-10505).
        let closed = |prs: &str| {
            let b = format!(
                r#"{{"done":[{{"id":"ar-1","state":"done","marker":"id:ar-1 done:2026-12-21 item:p-p2","prs":[{prs}],"details":["{}"]}}]}}"#,
                brief("1", "the reader")
            );
            rows_landed(&json::parse(&b).unwrap(), "/x/p.md", "", &list)
        };
        assert_eq!(closed(""), vec![]);
        assert_eq!(closed(r#""o/r#2""#), on("1"));
    }

    #[test]
    fn board_rows_standing_for_phases_are_read() {
        let board = json::parse(
            r#"{"rows":[{"id":"ar-1","state":"open","tags":["after/ar-0"],"details":["Phase 2 of the plan /x/p.md"],"project":"agent-runtime"},
            {"id":"ar-2","state":"done","details":["Phase 2 of the plan /x/p.md"]},
            {"id":"ar-3","state":"doing","details":"Phases 3 and 4 of the plan /x/p.md","tags":[]}]}"#,
        )
        .unwrap();
        let r = phase_rows(&board, "/x/p.md", "");
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].phases.as_str(), r[0].gated), ("2", true));
        // No such plan file: no line carries the id, so the brief's numbers stand, unplaced.
        assert_eq!((r[0].filed.as_str(), r[0].placed), ("2", false));
        assert_eq!((r[1].phases.as_str(), r[1].gated), ("3 4", false));
    }

    /// A plan of three phases and the done items that name it.
    struct Drift {
        s: Scratch,
        path: String,
    }

    impl Drift {
        fn new(name: &str) -> Self {
            let s = Scratch::new(name);
            let path = s.0.join("mp.md").display().to_string();
            Drift { s, path }
        }
        fn put(&self, boxes: &[&str]) {
            let text = format!("# mp\n\n## Phases\n\n{}\n", boxes.join("\n"));
            write(Path::new(&self.path), &text);
        }
        fn done(&self, slug: &str, head: &str, task: &str) {
            let f = format!("done/2026-12-08/20261208-100000-{slug}.md");
            let text = format!("slug: {slug}\nstatus: ok\n{head}\n---\n{task}\n");
            write(&self.s.0.join(f), &text);
        }
        /// A done item add --plan filed for row `slug` at phase `n`, landed by `BNB/x#<pr>`.
        fn rowed(&self, slug: &str, n: u64, pr: u64) {
            let path = &self.path;
            let head = format!("plan: {path}\nphases: {n}\nrow: game:{slug}\npr: BNB/x#{pr}");
            self.done(slug, &head, "t");
        }
        /// P1 landed by its header and P2 by its brief.
        fn two_landed(&self) {
            let filed = format!("plan: {}\nphases: 1\npr: BNB/x#1", self.path);
            self.done("ar-1", &filed, "P1: the reader");
            let task = format!("Phase 2 of the plan {}: the writer", self.path);
            self.done("ar-2", "pr: BNB/x#2", &task);
        }
        fn row(&self, n: u64, slug: &str, pr: &str) -> String {
            format!("{}\tP{n}\t{slug}\t{pr}", realpath_m(&self.path))
        }
        fn read(&self) -> Vec<String> {
            drift(&self.s.0).unwrap()
        }
        fn landed(&self) -> Vec<(u64, String)> {
            plan_landed(&self.s.0, &self.path)
        }
    }

    const P1: &str = "- [x] P1 the reader";
    const P2: &str = "- [x] P2 the writer";
    const P3: &str = "- [ ] P3 docs";

    #[test]
    fn plan_drift_names_each_landed_phase_whose_box_is_open() {
        let d = Drift::new("planscan-drift");
        d.two_landed();
        d.put(&[P1, P2, P3]);
        assert!(d.read().is_empty());
        d.put(&[P1, "- [ ] P2 the writer", P3]);
        assert_eq!(d.read(), [d.row(2, "ar-2", "BNB/x#2")]);
        d.put(&["- [-] P1 the reader", P2, P3]);
        assert!(d.read().is_empty(), "a deferred box is no drift");
        fs::remove_file(&d.path).unwrap();
        assert!(d.read().is_empty(), "nor is a plan that is gone");
    }

    // ar-10505
    #[test]
    fn only_a_close_with_proof_lands_a_phase() {
        let d = Drift::new("planscan-proof");
        d.two_landed();
        d.put(&[P1, P2, P3]);
        let docs = format!("Phase 3 of the plan {}: docs", d.path);
        for head in ["close_why: re-planned", "pr: BNB/x#3\npartial: yes"] {
            d.done("ar-3", head, &docs);
            assert!(d.read().is_empty(), "{head}");
            assert_eq!(d.landed(), [(1, "ar-1".into()), (2, "ar-2".into())]);
        }
        for head in ["end_reason: landed_by_other", "report: r.md"] {
            d.done("ar-3", head, &docs);
            assert_eq!(d.read(), [d.row(3, "ar-3", "-")], "{head}");
        }
    }

    // ar-10542, ar-11368
    #[test]
    fn a_step_inserted_mid_list_moves_an_item_with_the_line_that_carries_its_row() {
        let d = Drift::new("planscan-rows");
        let (reader, step) = ("- [x] the reader", "- [ ] a new step");
        let writer = "- [x] the writer <!-- row:ar-5 -->";
        d.put(&[
            reader,
            step,
            "- [x] the writer <!-- row:ar-5 --> (BNB/x#2)",
            "- [ ] docs <!-- row:ar-6 -->",
        ]);
        d.rowed("ar-5", 2, 2);
        assert!(d.read().is_empty());
        d.rowed("ar-6", 3, 3);
        assert_eq!(d.read(), [d.row(4, "ar-6", "BNB/x#3")]);
        assert_eq!(d.landed(), [(3, "ar-5".into()), (4, "ar-6".into())]);
        // A row no line carries (docs lost its mark) is no drift and keeps the number it was filed with.
        d.put(&[reader, step, writer, "- [ ] docs, renamed"]);
        d.rowed("ar-6", 4, 3);
        assert!(d.read().is_empty());
        assert!(d.landed().contains(&(4, "ar-6".into())));
        let by_hand = format!("plan: {}\nphases: 2\npr: BNB/x#9", d.path);
        d.done("ar-9", &by_hand, "by hand");
        assert_eq!(d.read(), [d.row(2, "ar-9", "BNB/x#9")]);
    }
}
