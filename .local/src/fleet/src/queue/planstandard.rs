//! `agent-queue plan-standard`: the Claude hook holding plans to planning.md, read at the two moments
//! a plan forms and at every later edit of a plan file (settings.json runs it on each):
//!   UserPromptSubmit in plan mode: the rules, and the board's rows closest to the prompt.
//!   PreToolUse on ExitPlanMode: deny, naming each gap, before the human sees the plan.
//!   PreToolUse on Edit, Write or MultiEdit of a plan file: deny an edit that breaks its Phases
//!   checklist, or leaves open a phase already ticked there (a new plan on a used path gets a fresh name).
//! The rules themselves are crate::planrules. Fails open: a tool or file it cannot read allows.

use super::{planrun, planseq};
use crate::planrules as rules;
use crate::plans;
use crate::store::text::cut;
use fleet_base::json::{self, Value};
use project_map::Registry;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The outside the hook reads: files under `home`, the project registry and the tools it asks.
pub struct World<'a> {
    pub home: String,
    pub reg: Option<Registry>,
    /// The done items' directory, whose items name the plan paths they landed.
    pub done: PathBuf,
    /// A tool's stdout when it exits 0.
    pub run: &'a dyn Fn(&[&str]) -> Option<String>,
}

/// What the hook answers: a deny with its reason, or context for the session.
#[derive(Debug, PartialEq)]
pub enum Said {
    Deny(String),
    Context(&'static str, String),
}

const SIMILAR_TIMEOUT: &str = "5"; // seconds: a stuck notes must not hold the prompt

/// `agent-queue plan-standard`: the hook JSON on stdin, its answer on stdout.
pub fn main(_args: &[String]) -> i32 {
    let input = std::io::read_to_string(std::io::stdin()).unwrap_or_default();
    let w = World {
        home: crate::env_set("HOME").unwrap_or_default(),
        reg: Registry::load(),
        done: agent_core::store::path("queue").join("done"),
        run: &run,
    };
    let hook = json::parse(&input).unwrap_or(Value::Null);
    match decide(&hook, &w) {
        Some(Said::Deny(r)) => {
            // gate: hook-plan-standard
            println!(
                "{}",
                hook_out(
                    "PreToolUse",
                    &[
                        ("permissionDecision", "deny"),
                        ("permissionDecisionReason", &r)
                    ]
                )
            );
            record(&w.home, &r, &input);
        }
        Some(Said::Context(ev, c)) => println!("{}", hook_out(ev, &[("additionalContext", &c)])),
        None if hook.at("tool_name").as_str() == Some("ExitPlanMode") => {
            let cwd = hook.at("cwd").as_str().unwrap_or("");
            plans::show(&hook, &project_map::project_for_path(cwd));
        }
        None => {}
    }
    0
}

/// A tool's stdout when it exits 0: the [`World::run`] of a real hook.
pub fn run(a: &[&str]) -> Option<String> {
    let o = fleet_base::output(Command::new(a[0]).args(&a[1..])).ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// The hookSpecificOutput document a Claude hook prints.
pub fn hook_out(event: &str, kv: &[(&str, &str)]) -> String {
    let mut o = vec![("hookEventName", Value::Str(event.into()))];
    o.extend(kv.iter().map(|(k, v)| (*k, Value::Str(v.to_string()))));
    Value::obj(vec![("hookSpecificOutput", Value::obj(o))]).to_json()
}

/// The one denial record every hook appends to (hooklib.py record), fail-open. The hooklib is this
/// binary's checkout's, else the stowed one under `home`.
pub(crate) fn record(home: &str, reason: &str, input: &str) {
    use std::io::Write;
    let hooklib = fleet_base::checkout::local()
        .ok()
        .and_then(|l| l.parent().map(|c| c.join(".claude/hooks/hooklib.py")))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(format!("{home}/.claude/hooks/hooklib.py")));
    let child = fleet_base::spawn(
        Command::new("python3")
            .arg(&hooklib)
            .args(["record", reason])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    );
    if let Ok(mut c) = child {
        if let Some(mut i) = c.stdin.take() {
            let _ = i.write_all(input.as_bytes());
        }
        let _ = c.wait();
    }
}

/// The hook's answer to one event, None to allow it silently.
pub fn decide(input: &Value, w: &World) -> Option<Said> {
    let s = |k: &str| input.at(k).as_str().unwrap_or("").to_string();
    let tool = input.at("tool_name").as_str().unwrap_or("");
    if matches!(tool, "Edit" | "Write" | "MultiEdit") {
        return edit(input, tool, w);
    }
    let event = s("hook_event_name");
    match event.as_str() {
        "UserPromptSubmit" if s("permission_mode") == "plan" => {}
        "PreToolUse" => {}
        _ => return None,
    }
    let doc = format!("{}/.local/src/docs/planning.md", w.home);
    let doc_text = std::fs::read_to_string(&doc).ok()?;
    let reg = w.reg.as_ref()?;
    let cwd = Some(s("cwd"))
        .filter(|c| !c.is_empty())
        .or_else(|| crate::env_set("PWD"))
        .unwrap_or_default();
    let project = reg.project_for_path(&cwd);
    if event == "UserPromptSubmit" {
        return prompt(input, w, reg, &project, &doc, &doc_text);
    }
    let plan = input
        .at("tool_input")
        .at("plan")
        .as_str()
        .filter(|p| !p.is_empty())?;
    let target = plan_project(plan, reg, w.run);
    let mine = target.is_none();
    let project = target.unwrap_or(project);
    let gaps = gaps(plan, w, reg, &project, mine);
    (!gaps.is_empty()).then(|| {
        let n = gaps.len();
        let list: String = gaps.iter().map(|g| format!("\n- {g}")).collect();
        Said::Deny(format!("plan-standard: {n} gap(s) for {project}. Fix the plan file and call ExitPlanMode again.{list}\nStandard: {doc}"))
    })
}

/// The Epic: rule applies only to a project with a board (client work is tracked elsewhere) on a
/// machine with lab sheets to check the id against (not a fleet worker).
fn epic_board(w: &World, reg: &Registry, project: &str) -> Option<String> {
    reg.board(project)
        .filter(|b| !b.is_empty() && Path::new(&w.home).join(".notes/lab").is_dir())
}

/// The board's rows, epics and plans nearest the prompt (notes ptask similar), the top 8, a line each.
fn near(input: &Value, w: &World, board: &str) -> Vec<String> {
    let words: Vec<&str> = input
        .at("prompt")
        .as_str()
        .unwrap_or("")
        .split_whitespace()
        .collect();
    let q = cut(&words.join(" "), 300);
    if q.is_empty() {
        return Vec::new();
    }
    let argv = [
        "timeout",
        SIMILAR_TIMEOUT,
        "notes",
        "ptask",
        board,
        "similar",
        "--epic",
        "--json",
        "--",
        &q,
    ];
    (w.run)(&argv)
        .and_then(|o| json::parse(&o))
        .map_or(Vec::new(), |v| {
            v.items()
                .iter()
                .filter(|h| h.at("id").as_str().is_some_and(|i| !i.is_empty()))
                .take(8)
                .map(|h| format!("- {}", rules::hit_line(h, false)))
                .collect()
        })
}

/// UserPromptSubmit in plan mode: the rules once per session, and the rows nearest the prompt.
fn prompt(
    input: &Value,
    w: &World,
    reg: &Registry,
    project: &str,
    doc: &str,
    doc_text: &str,
) -> Option<Said> {
    let head = format!("Plan standard for {project}.");
    let tp = input.at("transcript_path").as_str().unwrap_or("");
    if !tp.is_empty() && std::fs::read_to_string(tp).is_ok_and(|t| t.contains(&head)) {
        return None;
    }
    let board = epic_board(w, reg, project);
    let rule = |l: &&str| {
        [
            "Chain: ",
            "Phases: ",
            "Merges: ",
            "Owners: ",
            "Removes: ",
            "Rejected: ",
        ]
        .iter()
        .any(|p| l.starts_with(p))
    };
    let pick = |f: &dyn Fn(&&str) -> bool| -> Vec<String> {
        doc_text
            .lines()
            .filter(f)
            .map(|l| l.split(" Why: ").next().unwrap_or(l).to_string())
            .collect()
    };
    let mut lines = pick(&rule);
    if let Some(b) = &board {
        lines.extend(pick(&|l| l.starts_with("Epic: ")));
        let near = near(input, w, b);
        if !near.is_empty() {
            lines.push(format!("The {b} rows, epics and plans closest to this prompt (the top 8; the check names every id of the shortlist for your epic title, on the board your plan's rows name, so for an epic: new run notes ptask <board> similar --epic -- \"<your epic title>\" first):\n{}", near.join("\n")));
        }
    }
    Some(Said::Context("UserPromptSubmit", format!("{head} ExitPlanMode is denied unless the plan meets these rules:\n{}\nFull text and where to look: {doc}", lines.join("\n"))))
}

/// The project whose rows the plan names: the id on its `epic:` line, else, for an `epic: new`
/// proposal, the ids on its Overlap: line, each read by the board `notes board --json --id` finds
/// it on, else by its code. None when it names no known id, or ids of more than one project: the
/// session's cwd then stands. Why: a dotfiles session planning another project's work was checked
/// on the wrong board; and an id keeps the code of the board it was filed on, so ar-5278 on the
/// home-config sheet sent a home-config plan to agent-runtime (ar-12952).
pub fn plan_project(
    text: &str,
    reg: &Registry,
    run: &dyn Fn(&[&str]) -> Option<String>,
) -> Option<String> {
    let ids: Vec<String> = match plans::epic_id(text) {
        Some(id) => vec![id],
        None if plans::epic_new(text).is_some() => rules::overlap_ids(text).into_iter().collect(),
        None => Vec::new(),
    };
    if ids.is_empty() {
        return None;
    }
    let mut argv = vec!["timeout", SIMILAR_TIMEOUT, "notes", "board", "--json"];
    argv.extend(ids.iter().flat_map(|i| ["--id", i.as_str()]));
    let feed = run(&argv)
        .and_then(|o| json::parse(&o))
        .unwrap_or(Value::Null);
    // The feed lists every copy of an id (a dropped `moved:` row beside the live one): a live copy
    // decides, else every copy, and only when they agree on one project.
    let on_board = |id: &str| {
        let copies: Vec<&Value> = feed
            .at("rows")
            .items()
            .iter()
            .filter(|r| r.at("id").as_str() == Some(id))
            .collect();
        let live: Vec<&Value> = copies
            .iter()
            .copied()
            .filter(|r| matches!(r.at("state").as_str(), Some("open" | "doing")))
            .collect();
        let pick = if live.is_empty() { copies } else { live };
        let ps: std::collections::BTreeSet<String> = pick
            .iter()
            .filter_map(|r| r.at("project").as_str().filter(|p| !p.is_empty()))
            .map(|p| reg.canonical(p))
            .collect();
        (ps.len() == 1).then(|| ps.into_iter().next().unwrap_or_default())
    };
    let by_code = |id: &str| {
        id.rsplit_once('-')
            .and_then(|(c, _)| reg.of_code(c))
            .map(str::to_string)
    };
    let ps: std::collections::BTreeSet<String> = ids
        .iter()
        .filter_map(|i| on_board(i).or_else(|| by_code(i)))
        .collect();
    (ps.len() == 1).then(|| ps.into_iter().next().unwrap_or_default())
}

/// The Phases checklist error add --plan would refuse the plan text with, if any.
fn marker_error(text: &str) -> Option<String> {
    planseq::declares_sequence(text)
        .and_then(|seq| planrun::checklist(&plans::phase_list_text(text), seq))
        .err()
}

/// Each gap of the plan in ExitPlanMode against planning.md's rules, in the doc's order.
/// `mine`: the project is the session's own, no row of the plan naming another.
fn gaps(plan: &str, w: &World, reg: &Registry, project: &str, mine: bool) -> Vec<String> {
    let unfenced = rules::unfenced(plan);
    let list = plans::phase_list_text(&unfenced);
    let open: Vec<String> = list
        .iter()
        .filter(|p| p.at("state").as_str() == Some("open"))
        .filter_map(|p| p.at("name").as_str().map(String::from))
        .collect();
    let mut gaps = open_gaps(&unfenced, &open, reg, project);
    gaps.extend(rules::merges_gap(&unfenced, &open));
    let changes = rules::section(plan, "Changes");
    gaps.extend(rules::removes_gap(&changes));
    let touched = rules::touched(&changes);
    if let Some(code) =
        rules::code_named(&changes, &touched).filter(|_| !rules::rejected_named(plan))
    {
        gaps.push(format!("## Changes names {code} but ## Approach has no filled Rejected: line: name the easiest fix and what it leaves broken, or, when this plan is the smaller option, the fuller design and why not"));
    }
    gaps.extend(open.iter().filter_map(|ph| rules::kept_path_gap(ph, &open)));
    if rules::phased(plan) {
        gaps.extend(marker_error(&unfenced).map(|m| format!("Phases checklist: {m}")));
    }
    gaps.extend(owners_gaps(plan, w, touched.first().map(String::as_str)));
    if let Some(board) = epic_board(w, reg, project) {
        gaps.extend(epic_gaps(plan, w, &board, list.len() > 1, mine));
    }
    gaps
}

/// The gaps of the open phases: one session for a chain, a phase on another board, a size past M.
fn open_gaps(unfenced: &str, open: &[String], reg: &Registry, project: &str) -> Vec<String> {
    let mut gaps = Vec::new();
    if open.len() > 1 {
        if let Some(one) = rules::one_session(unfenced) {
            gaps.push(format!("{} open phases run as a chain, a fresh session per phase: file them with agent-queue add --plan and stop, never \"{}\"", open.len(), cut(&one, 200)));
        }
    }
    let own = reg.board(project).unwrap_or_default();
    for ph in open.iter().filter(|_| !own.is_empty()) {
        let Some(p) = rules::phase_project(ph).filter(|p| reg.known(p)) else {
            continue;
        };
        if let Some(b) = reg.board(&p).filter(|b| !b.is_empty() && *b != own) {
            gaps.push(format!("phase \"{}\" changes {p}: split it into its own plan on the {b} board, under an epic there; a plan files every phase on one board ({own})", cut(ph, 80)));
        }
    }
    for ph in open {
        let size = crate::row_tags::size(ph);
        if matches!(size, "L" | "XL") {
            gaps.push(format!("phase \"{}\" is sized {size}: split it into phases sized S or M (planning.md Phases)", cut(ph, 80)));
        }
    }
    gaps
}

/// The Owners line of the plan against the names `fact-owners names` prints (owners.json's rows and the
/// stores). A home with no fact-owners leaves the check off; one whose fact-owners prints nothing (a broken
/// or missing owners.json) is a gap for a plan the check applies to, never a silent pass.
fn owners_gaps(plan: &str, w: &World, first: Option<&str>) -> Option<String> {
    let fo = format!("{}/.local/bin/fact-owners", w.home);
    let known: Vec<String> = (w.run)(&[&fo, "names"]).map_or(Vec::new(), |o| {
        o.lines()
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect()
    });
    let line = rules::owners_line(plan);
    if known.is_empty() {
        let needs =
            first.is_some() || matches!(&line, Some(rules::Owners::Names(v)) if !v.is_empty());
        return (needs && Path::new(&fo).exists()).then(|| {
            format!("{fo} names printed no names: fix .config/fact-owners/owners.json (run `fact-owners names` to see why), so the Owners: line can be checked")
        });
    }
    rules::owners_gap(line, &known, first)
}

/// The Epic: rule: the plan names an epic row on some lab sheet, never a standing "to standard" one
/// for a feature, or proposes a well-formed new one whose shortlist its Overlap: line answers.
fn epic_gaps(plan: &str, w: &World, board: &str, multi: bool, mine: bool) -> Vec<String> {
    let Some(epic) = plans::epic_id(plan) else {
        return match plans::epic_new(plan) {
            Some(t) => new_epic_gaps(plan, w, board, &t, mine),
            None => vec!["No epic: <id> line: name the epic this plan serves, or its system's standing \"epic(<system>): <system> to standard\" row, or propose a new one as epic: new epic(<system>): <outcome>".into()],
        };
    };
    let Some(row) = lab_row(&w.home, &epic) else {
        return vec![format!(
            "epic: {epic} is not an epic( row on any sheet under ~/.notes/lab"
        )];
    };
    let standing = fleet_base::ere::Ere::new(
        "epic\\([^)]*\\):[[:space:]]*[^[:space:]]+ to standard([[:space:]]|$)",
    );
    (multi && standing.is_match(&row)).then(|| format!("epic: {epic} is a standing \"to standard\" epic, and a plan with more than one phase is a feature: propose its own as epic: new epic(<system>): <outcome>")).into_iter().collect()
}

/// The first lab sheet line that carries `id:<id>` and an `epic(` title.
fn lab_row(home: &str, id: &str) -> Option<String> {
    let mut files = Vec::new();
    agent_core::paths::walk(
        &Path::new(home).join(".notes/lab"),
        &|n| n.ends_with(".md"),
        &mut files,
    )
    .ok()?;
    let re = fleet_base::ere::Ere::new(&format!(
        "[[:space:]]id:{}([[:space:]]|-->)",
        fleet_base::ere::re_quote(id)
    ));
    files.sort();
    files
        .iter()
        .filter_map(|f| std::fs::read_to_string(f).ok())
        .find_map(|t| {
            t.lines()
                .find(|l| re.is_match(l) && l.contains("epic("))
                .map(String::from)
        })
}

/// An `epic: new` title's gaps: its form, its system among the board's, and its shortlist named.
fn new_epic_gaps(plan: &str, w: &World, board: &str, t: &str, mine: bool) -> Vec<String> {
    let (sys, mut gaps) = rules::epic_title_gaps(t);
    let Some(sys) = sys else { return gaps };
    let ids: Vec<String> = (w.run)(&["project-stage-check", board, "--list", "--json"])
        .and_then(|o| json::parse(&o))
        .map_or(Vec::new(), |v| {
            v.items()
                .iter()
                .map(|s| rules::interp(s.at("id")))
                .collect()
        });
    if ids.is_empty() {
        gaps.push(format!("epic: new: project-stage-check {board} --list --json printed no system list, so epic({sys}) cannot be checked"));
    } else if !ids.contains(&sys) {
        let whose = if mine {
            format!("; {board} is this session's board, so a plan for another project names only that project's rows on Overlap:")
        } else {
            String::new()
        };
        gaps.push(format!(
            "epic: new names epic({sys}), no system of {board}: one of {}{whose}",
            ids.join(",")
        ));
    }
    let sim = (w.run)(&[
        "notes", "ptask", board, "similar", "--epic", "--json", "--", t,
    ])
    .and_then(|o| json::parse(&o))
    .filter(|v| matches!(v, Value::Arr(_)));
    match sim {
        None => gaps.push(format!("epic: new: notes ptask {board} similar --epic --json printed no shortlist, so Overlap: cannot be checked against it")),
        Some(v) => gaps.extend(rules::overlap_gap(v.items(), plan, board)),
    }
    gaps
}

/// PreToolUse on an Edit, Write or MultiEdit of a plan file: the text the edit leaves is checked, so a
/// phase deferred or a marker changed after approval cannot break the chain at dispatch (ar-9988).
/// Only an edit that turns a passing checklist into a failing one is denied: a plan already failing is
/// fixed an edit at a time. Fails open: an edit that does not apply (the tool refuses it anyway) allows.
fn edit(input: &Value, tool: &str, w: &World) -> Option<Said> {
    let ti = input.at("tool_input");
    let p = ti.at("file_path").as_str().unwrap_or("");
    if !(fleet_base::ere::glob("*/.agent/plans/*.md", p)
        || fleet_base::ere::glob("*/.claude*/plans/*.md", p))
    {
        return None;
    }
    if input
        .at("hook_event_name")
        .as_str()
        .is_some_and(|e| e != "PreToolUse")
    {
        return None;
    }
    let stem = p.strip_suffix(".md").unwrap_or(p);
    let fresh = (2..)
        .map(|n| format!("{stem}-{n}.md"))
        .find(|f| !Path::new(f).exists())
        .unwrap_or_default();
    let Ok(cur) = std::fs::read_to_string(p) else {
        // A Write at a path done items still name (an archived plan) would have dispatch read the new
        // text's phases by the numbers those items landed (planscan::plan_landed).
        let tilde = p
            .strip_prefix(&format!("{}/", w.home))
            .map(|r| format!("~/{r}"));
        let named = tool == "Write" && dir_names(&w.done, p, tilde.as_deref());
        return named.then(|| Said::Deny(format!("plan-standard: done items still name the plan path {p}, so dispatch would read a new plan written there as landing their phases (ar-10607). Write it to {fresh}.")));
    };
    let after = applied(&cur, tool, ti)?;
    let reopened = rules::reopened(&cur, &after);
    if !reopened.is_empty() {
        return Some(Said::Deny(format!("plan-standard: the plan at {p} has {} ticked as landed, and this write leaves those boxes open, so dispatch would read the new text's phases there as landed (ar-10607). If this is a new plan, write it to {fresh}. In plan mode, ExitPlanMode shows only this file, so either add the new work as new phases after the landed ones and keep their boxes ticked, or ask the human to start a fresh session (it gets a new plan file). If this is the same plan, keep each landed phase's box ticked, and its number when it has no row mark.", reopened.join(", "))));
    }
    if !rules::phased(&after) || marker_error(&cur).is_some() {
        return None;
    }
    marker_error(&after).map(|broke| Said::Deny(format!("plan-standard: this edit leaves the Phases checklist of {p} one agent-queue add --plan refuses, so its chain would stop at dispatch: {broke}. Edit it so the checklist still parses; agent-queue add --plan <file> --check is the test.")))
}

/// Whether any file under `dir` names `path` or its `~/` form.
fn dir_names(dir: &Path, path: &str, tilde: Option<&str>) -> bool {
    let mut files = Vec::new();
    if agent_core::paths::walk(dir, &|_| true, &mut files).is_err() {
        return false;
    }
    files
        .iter()
        .filter_map(|f| std::fs::read_to_string(f).ok())
        .any(|t| t.contains(path) || tilde.is_some_and(|x| t.contains(x)))
}

/// The text after the edit: Write's content, or Edit's and MultiEdit's replacements applied in order,
/// matched as literal strings as the tools match them; None for one that does not apply.
fn applied(cur: &str, tool: &str, ti: &Value) -> Option<String> {
    if tool == "Write" {
        return ti.at("content").as_str().map(String::from);
    }
    let one = [ti.clone()];
    let edits = if tool == "MultiEdit" {
        ti.at("edits").items()
    } else {
        &one[..]
    };
    edits.iter().try_fold(cur.to_string(), |t, e| {
        let (old, new) = (
            e.at("old_string").as_str()?,
            e.at("new_string").as_str().unwrap_or(""),
        );
        if old.is_empty() || !t.contains(old) {
            return None;
        }
        Some(match e.at("replace_all") {
            Value::Bool(true) => t.replace(old, new),
            _ => t.replacen(old, new, 1),
        })
    })
}

#[cfg(test)]
#[path = "planstandard_tests.rs"]
mod tests;
