//! `notes ptask <p> one-sheet [--apply]`: move a project's agent board into its own sheet (plan
//! ar-7683-p4, P1). Every open row gets its `#owner/`, each agent row lands under its parent,
//! the agent inbox joins the human one tagged `#agent`, and the head gets the
//! [`crate::agent_sheet::ONE_SHEET`] line. `agent/README.md` goes; `agent/versions/` stays, since
//! it is the closed-row archive of both lanes, not a second board.

use crate::agent_sheet::{self, Lane};
use crate::config::Profile;
use crate::{epics, md, project_tasks, projects, sheet};
use agent_core::cli::Logger;
use anyhow::{bail, Result};
use std::collections::HashSet;
use std::fs;

/// What a merge did, for the dry run to print.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Report {
    /// Open human task rows given `#owner/human`.
    pub human_stamped: usize,
    /// Agent rows given `#owner/agent`, open and closed.
    pub agent_stamped: usize,
    /// Each open agent row moved, as `<id> under <parent>` or `<id> at the end`.
    pub moves: Vec<String>,
    /// Closed agent rows moved.
    pub done: usize,
    /// Agent inbox lines moved.
    pub inbox: usize,
    /// Agent rows left out because their id is already on the human sheet.
    pub already: Vec<String>,
    /// Agent sheet lines that have no place on the human sheet: any refuses `--apply`.
    pub leftovers: Vec<String>,
}

/// The human sheet `human` with the agent board `agent` merged in, and what the merge did. Pure:
/// the caller sweeps and writes it.
pub(crate) fn merge(human: &str, agent: &str) -> (String, Report) {
    let mut r = Report::default();
    let lines: Vec<&str> = agent.lines().collect();
    let inbox = section(&lines, sheet::INBOX);
    let tasks = section(&lines, sheet::TASKS);
    r.leftovers = leftovers(&lines, &[inbox.clone(), tasks.clone()]);
    let body = crate::sweep::task_body(&lines[tasks], false);
    r.leftovers.extend(
        body.prose
            .into_iter()
            .filter(|l| !l.trim().is_empty() && l.trim() != "---"),
    );

    let mut out: Vec<String> = human.lines().map(str::to_string).collect();
    r.human_stamped = stamp_human(&mut out);
    let held: HashSet<String> = out.iter().filter_map(|l| md::row_id(l)).collect();
    let fresh = |b: &Vec<String>, r: &mut Report| match md::row_id(&b[0]) {
        Some(id) if held.contains(&id) => {
            r.already.push(id);
            false
        }
        _ => true,
    };
    let mut open: Vec<Vec<String>> = Vec::new();
    for b in body.open {
        if fresh(&b, &mut r) {
            open.push(stamp_agent(b, &mut r));
        }
    }
    let mut done: Vec<Vec<String>> = Vec::new();
    for b in body.done {
        if fresh(&b, &mut r) {
            done.push(stamp_agent(b, &mut r));
        }
    }
    r.done = done.len();
    place(&mut out, open, &mut r);
    if !done.is_empty() {
        let end = section(&as_strs(&out), sheet::TASKS).end;
        out.splice(end..end, done.into_iter().flatten());
    }

    let (moved, items) = inbox_blocks(&lines[inbox], &out);
    r.inbox = items;
    let mut content = mark(&out).join("\n");
    content.push('\n');
    if !moved.is_empty() {
        content = md::insert_under_heading(&content, sheet::INBOX, &moved);
    }
    (content, r)
}

/// The agent inbox `lines` as blocks for the human inbox, and how many items: each top-level
/// line tagged `#agent` (a comment as it is), with its indented lines and the blanks between them
/// as written. An item whose tagged line `held` has already (a re-run) stays once.
fn inbox_blocks(lines: &[&str], held: &[String]) -> (Vec<String>, usize) {
    let mut blocks: Vec<Vec<String>> = Vec::new();
    for l in lines {
        let top = !l.trim().is_empty() && !l.starts_with([' ', '\t']);
        match blocks.last_mut() {
            Some(b) if !top => b.push(l.to_string()),
            _ if l.trim().is_empty() => {}
            _ if l.trim_start().starts_with("<!--") => blocks.push(vec![l.to_string()]),
            _ => blocks.push(vec![md::add_tag(l, "#agent")]),
        }
    }
    let mut out = Vec::new();
    let mut items = 0;
    for mut b in blocks {
        if held.contains(&b[0]) {
            continue;
        }
        while b.last().is_some_and(|l| l.trim().is_empty()) {
            b.pop();
        }
        items += usize::from(!b[0].trim_start().starts_with("<!--"));
        out.extend(b);
    }
    (out, items)
}

fn as_strs(lines: &[String]) -> Vec<&str> {
    lines.iter().map(String::as_str).collect()
}

/// The body of `## <heading>` without its trailing blanks, empty at the end when it has none.
fn section(lines: &[&str], heading: &str) -> std::ops::Range<usize> {
    let Some(mut span) = md::section_span(lines, heading) else {
        return lines.len()..lines.len();
    };
    while span.end > span.start && lines[span.end - 1].trim().is_empty() {
        span.end -= 1;
    }
    span
}

/// The agent sheet lines outside its inbox and task body that are not its scaffold: the title,
/// the `Human sheet:` link, a `Version:` line, its two headings, blanks.
fn leftovers(lines: &[&str], spans: &[std::ops::Range<usize>]) -> Vec<String> {
    lines
        .iter()
        .enumerate()
        .filter(|(i, _)| !spans.iter().any(|s| s.contains(i)))
        .map(|(_, l)| l.trim())
        .filter(|l| {
            !(l.is_empty()
                || (l.starts_with("# ") && l.ends_with(" - agent board"))
                || l.starts_with("Human sheet:")
                || l.starts_with("Version:")
                || *l == format!("## {}", sheet::INBOX)
                || *l == format!("## {}", sheet::TASKS))
        })
        .map(str::to_string)
        .collect()
}

/// `#owner/human` on each top-level open task row of the human sheet's `## Tasks` that names no
/// owner. An epic is left as it is: its leaves are done, not it.
fn stamp_human(out: &mut [String]) -> usize {
    let span = section(&as_strs(out), sheet::TASKS);
    let mut n = 0;
    for l in &mut out[span] {
        if l.starts_with("- [")
            && md::is_open_task(l)
            && !epics::is_epic(l)
            && agent_sheet::owner_words(l).is_empty()
        {
            *l = md::add_tag(l, &Lane::Human.owner_tag());
            n += 1;
        }
    }
    n
}

/// `block` with `#owner/agent` on its row and each open subtask that names no owner.
fn stamp_agent(block: Vec<String>, r: &mut Report) -> Vec<String> {
    block
        .into_iter()
        .enumerate()
        .map(|(i, l)| {
            let row = i == 0 || md::is_open_task(&l);
            if row && md::is_task(&l) && agent_sheet::owner_words(&l).is_empty() {
                r.agent_stamped += 1;
                md::add_tag(&l, &Lane::Agent.owner_tag())
            } else {
                l
            }
        })
        .collect()
}

/// Put each open agent block right after the block of the row its `#of/` names, an agent row
/// placed earlier included, so a tree reads in order; one with no parent on the sheet, or in a
/// parent cycle, goes at the end of `## Tasks`. The sweep keeps that order within a priority.
fn place(out: &mut Vec<String>, mut pending: Vec<Vec<String>>, r: &mut Report) {
    loop {
        let before = pending.len();
        let mut wait = Vec::new();
        for b in pending {
            let id = md::row_id(&b[0]).unwrap_or_else(|| md::task_text(&b[0]));
            let parent = epics::parent_of(&b[0]).map(|p| p.to_lowercase());
            match parent.as_deref().and_then(|p| after_block(out, p)) {
                Some(at) => {
                    r.moves
                        .push(format!("{id} under {}", parent.unwrap_or_default()));
                    out.splice(at..at, b);
                }
                None => wait.push(b),
            }
        }
        pending = wait;
        if pending.is_empty() || pending.len() == before {
            break;
        }
    }
    for b in pending {
        let id = md::row_id(&b[0]).unwrap_or_else(|| md::task_text(&b[0]));
        r.moves.push(format!("{id} at the end"));
        let at = section(&as_strs(out), sheet::TASKS).end;
        out.splice(at..at, b);
    }
}

/// The line after the top-level block holding the row with id `parent` in `## Tasks`.
fn after_block(out: &[String], parent: &str) -> Option<usize> {
    let lines = as_strs(out);
    let span = section(&lines, sheet::TASKS);
    let hit = span
        .clone()
        .find(|&i| md::is_task(lines[i]) && md::row_id(lines[i]).as_deref() == Some(parent))?;
    let top = (span.start..=hit)
        .rev()
        .find(|&i| lines[i].starts_with("- ["))?;
    Some(md::brief_end(&lines, top))
}

/// The head with the [`agent_sheet::ONE_SHEET`] line under `Version:` (else the title) and no
/// `Agents:` line, which pointed at the board that is gone.
fn mark(out: &[String]) -> Vec<String> {
    let head = out
        .iter()
        .position(|l| l.starts_with("## "))
        .unwrap_or(out.len());
    let mut res: Vec<String> = Vec::new();
    for (i, l) in out.iter().enumerate() {
        if i < head && l.trim_start().starts_with("Agents: ") {
            continue;
        }
        res.push(l.clone());
    }
    if agent_sheet::is_marked(&res.join("\n")) {
        return res;
    }
    let at = res
        .iter()
        .take(head)
        .position(|l| l.trim_start().starts_with("Version:"))
        .or_else(|| res.iter().position(|l| l.starts_with("# ")))
        .map_or(0, |i| i + 1);
    res.insert(at, agent_sheet::ONE_SHEET.to_string());
    res
}

/// `notes ptask <name> one-sheet [--apply]`: print what the move would do, and with `apply` do it.
/// Leftover agent lines refuse the apply (exit 1); a project already on one sheet is a no-op.
pub fn run(p: &Profile, log: &Logger, name: &str, apply: bool) -> Result<i32> {
    let dir = projects::project_dir(p, name)?;
    if agent_sheet::one_sheet(&dir) {
        println!("{name}: already on one sheet");
        return Ok(0);
    }
    let Some(sheet) = project_tasks::task_sheet(&dir) else {
        bail!("'{name}' has no task sheet to move its agent board into");
    };
    let human = fs::read_to_string(&sheet)?;
    let board = agent_sheet::sheet_path(&dir);
    let agent = fs::read_to_string(&board).unwrap_or_default();
    let (merged, r) = merge(&human, &agent);
    let swept = project_tasks::sweep_file(&sheet, &merged, project_tasks::Pass::Write, true)?
        .map_or_else(|| merged.clone(), |t| t.content);
    print_report(name, &r, (&human, &agent, &swept));
    if !r.leftovers.is_empty() {
        eprintln!(
            "{name}: the agent sheet has lines with no place on one sheet, so nothing was moved"
        );
        return Ok(1);
    }
    if !apply {
        println!(
            "dry run: --apply writes {} and removes {}",
            sheet.display(),
            board.display()
        );
        return Ok(0);
    }
    // The board goes aside first, so no reader sees its rows on both sheets, and comes back if
    // the write fails, so a row is never on neither.
    let aside = board.with_extension("md.moving");
    if board.exists() {
        fs::rename(&board, &aside)?;
    }
    if let Err(e) = project_tasks::write_sheet(&sheet, &merged) {
        if aside.exists() {
            fs::rename(&aside, &board)?;
        }
        return Err(e);
    }
    if aside.exists() {
        fs::remove_file(&aside)?;
    }
    log.info(
        "ptask",
        &format!(
            "one-sheet: {name} moved {} into {}",
            board.display(),
            sheet.display()
        ),
    );
    println!("{name}: on one sheet");
    Ok(0)
}

fn print_report(name: &str, r: &Report, (human, agent, swept): (&str, &str, &str)) {
    let count = |s: &str| s.lines().count();
    println!("{name}:");
    println!(
        "  owner stamped: {} human, {} agent",
        r.human_stamped, r.agent_stamped
    );
    println!("  open agent rows moved: {}", r.moves.len());
    for m in &r.moves {
        println!("    {m}");
    }
    println!("  closed agent rows moved: {}", r.done);
    println!("  agent inbox lines moved: {}", r.inbox);
    if !r.already.is_empty() {
        println!("  already on the human sheet: {}", r.already.join(" "));
    }
    for l in &r.leftovers {
        println!("  leftover: {l}");
    }
    println!(
        "  lines: {} human + {} agent -> {} on one sheet",
        count(human),
        count(agent),
        count(swept)
    );
    println!("  agent/versions/ stays: it is the closed-row archive of both lanes");
}

#[cfg(test)]
mod tests;
