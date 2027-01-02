//! The plans step of the reap (P231 of the switch-over, P295): each approved plan no session holds has
//! the phases its taken rows already closed ticked, its loose rows filed a phase each, and, approved since
//! the cutover with open phases nothing carries, its chain filed (`agent-queue add --plan`). A plan whose
//! checklist agent-queue refuses gets one fix(plan) row, closed again once the plan is no orphan.
//!
//! Before those, each `add --plan` the epic gate held is run again (fleet_store::queue::planheld), approved or not.
//!
//! The plans reconcile_plans may write to are fleet_store::planlinks' reads (unheld, orphaned, loose, carried),
//! which fleet-bench counts with too; the tick is fleet_store::queue::plantick.
//!
//! Its `fleet-dispatch store` op (cli.rs routes each call to this table):
//! reconcile-plans   the plans step of the reap, what it did a journal line each (reconcile_plans)

use super::op::Ops;
use super::sys::{self, TOOL};
use agent_core::names::basename;
use fleet_base::call::{emit, say};
use fleet_base::json::{text_at, Value};
use fleet_store::planlinks::{self, epoch_field as epoch, Commands, Feeds, Plans};
use fleet_store::queue::{
    addrun::{EX_FINISHED, EX_PLACED},
    admit::EX_HELD,
    planheld,
};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::Write;
use std::time::Duration;

pub(super) const OPS: &Ops = &[("reconcile-plans", &[], 0, |_| {
    reconcile_plans();
    Ok(0)
})];

/// `jq 'sort_by(-(.epoch // 0))'`: the newest approval first, ties as they came.
fn newest_first(mut v: Vec<Value>) -> Vec<Value> {
    v.sort_by(|a, b| epoch(b).total_cmp(&epoch(a)));
    v
}

/// The numbers of the plan's open phases, joined by commas: the record plan_carried reads.
fn open_phases(plan: &str) -> String {
    fleet_store::plans::phase_list(plan)
        .iter()
        .filter(|p| p.at("state").as_str() == Some("open"))
        .map(|p| p.at("n").text())
        .collect::<Vec<_>>()
        .join(",")
}

/// project_board: the notes board a project's rows go on, empty when it has none.
fn project_board(project: &str) -> String {
    project_map::Registry::from_path(&sys::map_path())
        .and_then(|r| r.board(project))
        .unwrap_or_default()
}

/// `AGENT_QUEUE_START=0 agent-queue add --plan <plan> --project <project> --from auto:plans 2>&1`.
fn add_plan(plan: &str, project: &str) -> (i32, String) {
    run_add(&[
        "add",
        "--plan",
        plan,
        "--project",
        project,
        "--from",
        "auto:plans",
    ])
}

fn run_add(words: &[&str]) -> (i32, String) {
    let r = sys::queue(words).env("AGENT_QUEUE_START", "0").run_both();
    (r.rc, r.out)
}

/// How long a held add whose epic is filed may fail before it becomes a fix(plan) row: a lock, the board or a
/// plan still on its way here by store-sync clears well inside it.
const RETRY_FOR: Duration = Duration::from_secs(24 * 3600);

/// What a held add's new run means for its record.
#[derive(Debug, PartialEq)]
enum Retried {
    /// The phases are filed, queued already or landed.
    Filed,
    /// The epic still waits in triage.
    Waits,
    /// The gate refused the epic, and dropped the record itself.
    Refused,
    /// It fails for some other reason, within [`RETRY_FOR`] of the last hold.
    Failing,
    /// It failed past [`RETRY_FOR`].
    Stuck,
}

fn retried(rc: i32, out: &str, stands: bool, since_held: Duration) -> Retried {
    if filed(rc, out) || rc == EX_FINISHED || rc == EX_PLACED {
        Retried::Filed
    } else if rc == EX_HELD {
        Retried::Waits
    } else if !stands {
        Retried::Refused
    } else if since_held < RETRY_FOR {
        Retried::Failing
    } else {
        Retried::Stuck
    }
}

/// retry_held: each `add --plan` the epic gate held, run again with its own words, so a plan's phases are
/// queued on the first pass after triage files its epic, whoever added it and whether its session still runs
/// (ar-13267). Its record goes once the phases are filed or a fix(plan) row owns the failure; the gate itself
/// drops it when the epic was refused. Answers the plans still waiting, by file name.
fn retry_held() -> HashSet<String> {
    let mut waiting = HashSet::new();
    for h in planheld::all() {
        let name = basename(&h.plan).to_string();
        let since = h.since_held();
        let words: Vec<&str> = h.words.iter().map(String::as_str).collect();
        let (rc, out) = run_add(&words);
        let why = last(&out);
        let owned = match retried(rc, &out, h.stands(), since) {
            Retried::Filed => {
                unfiled_clear(&h.plan);
                sys::logline(&format!("queued the held add of {name}: its epic is filed"));
                true
            }
            Retried::Refused => {
                sys::logline(&format!("dropped the held add of {name}: {why}"));
                true
            }
            Retried::Waits => {
                unfiled_mark(&h.plan, &format!("held: {why}"));
                false
            }
            Retried::Failing => plan_fix_row(&h.plan, &h.project, &out),
            Retried::Stuck => {
                plan_fix_row(&h.plan, &h.project, &out)
                    || fix_row(&h.plan, &h.project, "refuses its held add", &row_text(why))
            }
        };
        if owned {
            h.forget();
            continue;
        }
        if rc != EX_HELD {
            say(
                TOOL,
                &format!("could not queue the held add of {}: {out}", h.plan),
            );
            let why = format!("agent-queue add --plan exited {rc}: {why}");
            unfiled_mark(&h.plan, &why);
        }
        waiting.insert(name);
    }
    waiting
}

/// The add filed it: done, or the board took it (a `held ` line; exit 5 alone is a hold for next pass).
fn filed(rc: i32, out: &str) -> bool {
    rc == 0 || (rc == EX_HELD && out.lines().any(|l| l.starts_with("held ")))
}

/// `${out##*$'\n'}`: the last line of what the add printed.
fn last(out: &str) -> &str {
    out.strip_suffix('\n')
        .unwrap_or(out)
        .rsplit('\n')
        .next()
        .unwrap_or("")
}

/// reconcile_plans settles the phases whose rows other work closed or the human dropped, then files, every pass and with
/// no daily cap, the loose rows (reconcile_loose) and then each orphan of every approved plan, of any age, that
/// no session holds, the newest first. plan-approved files a chain at approval, so the orphans that reach this
/// are a plan approved in a session the hook could not file from. An add the epic gate held is run again first
/// ([`retry_held`]), and a plan still waiting there is not added a second time. A filing that fails or is held
/// writes its reason to plans-unfiled/<plan name>, which fleet-bench's plans_unqueued names beside the plan
/// (ar-12392).
pub fn reconcile_plans() {
    let waiting = retry_held();
    let home = fleet_base::env_set("HOME").unwrap_or_default();
    let recent = planlinks::recent_transcripts(&home, planlinks::QUIET_MIN);
    let ledger = planlinks::approvals();
    let Some(unheld) = planlinks::unheld(&ledger, &Commands, &recent) else {
        return;
    };
    tick(&unheld);
    // The orphans are read before the loose rows are filed, and a plan reconcile_loose handed on is skipped
    // below: its add ran this pass, and one that failed is filed by the next pass, not twice in this one. With no
    // plan unheld there is no orphan, but a held plan's loose rows still go to reconcile_loose (ar-12660).
    let orphans = if unheld.is_empty() {
        None
    } else {
        planlinks::orphaned(unheld.clone(), &Commands)
    };
    if let Some(o) = &orphans {
        plan_fix_retire(&unheld, o);
    }
    let loose_filed = reconcile_loose(&unheld, &ledger, &home);
    let Some(orphans) = orphans.filter(|o| !o.is_empty()) else {
        return;
    };
    // Blind when the board cannot be read: every orphan would look uncarried and be filed twice. A row in a
    // sheet's ## Waiting or aimed at a later release carries its plan too (planlinks::CARRY_FLAGS).
    let Some(board) = Commands
        .board(&planlinks::CARRY_FLAGS.map(String::from))
        .filter(|b| !b.is_empty())
    else {
        return;
    };
    let Some(rows) = planlinks::board_rows(&board) else {
        return;
    };
    let record = planlinks::filed();
    for c in newest_first(orphans) {
        let plan = text_at(&c, "plan");
        if !waiting.contains(basename(&plan))
            && !loose_filed.contains(&plan)
            && !planlinks::carried(&plan, &rows, &record)
        {
            file_orphan(&plan, &text_at(&c, "project"));
        }
    }
}

/// One orphan nothing carries: its open phases filed (agent-queue add --plan), the try recorded and said.
fn file_orphan(plan: &str, project: &str) {
    let open = open_phases(plan);
    let (rc, out) = add_plan(plan, project);
    let name = basename(plan);
    if filed(rc, &out) {
        plan_filed_mark(plan, &open);
        sys::logline(&format!(
            "filed {name} to run its open phases ({open}): nothing carries them"
        ));
    } else if rc == EX_FINISHED {
        // every open phase already landed on an item that left its box unticked: nothing to carry, so it
        // is recorded like a filing and not retried each pass; a phase opened later is filed (ar-6523)
        plan_filed_mark(plan, &open);
        sys::logline(&format!(
            "left {name}: its open phases ({open}) already landed on items; tick its boxes"
        ));
    } else if rc == EX_HELD {
        sys::logline(&format!("left {name} for next pass: {}", last(&out)));
        unfiled_mark(plan, &format!("held: {}", last(&out)));
    } else if plan_fix_row(plan, project, &out) {
        plan_filed_mark(plan, &open);
    } else {
        say(TOOL, &format!("could not file the phases of {plan}: {out}"));
        unfiled_mark(
            plan,
            &format!("agent-queue add --plan exited {rc}: {}", last(&out)),
        );
    }
}

/// plan_tick_taken over the orphans of `unheld`: each phase ticked or deferred, a journal line and a stdout
/// line each. Nothing when the orphans cannot be read.
fn tick(unheld: &[Value]) {
    let Some(orphans) = planlinks::orphaned(unheld.to_vec(), &Commands) else {
        return;
    };
    let plans: Vec<String> = orphans
        .iter()
        .map(|o| text_at(o, "plan"))
        .filter(|p| !p.is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    for line in fleet_store::queue::plantick::tick_synced(&plans, &Commands) {
        sys::logline(&line);
        emit(line);
    }
}

/// reconcile_loose: hand every approved plan its loose rows (plans_loose, read once) to plan_file_loose, an open
/// plan or a finished one, its chain in flight or not, held by a session or not, in plans_loose's order (the
/// newest approval first): a row a plan's epic or items found is that plan's work until a phase takes it
/// (ar-9122; hc-2394 sat loose under a plan its session held, ar-12660). plans_loose names only plans with a
/// `## Phases` section to add to. A plan not among the unheld gets its phases but no add. Loose rows that cannot
/// be read file nothing. Answers the unheld plans handed on.
fn reconcile_loose(unheld: &[Value], ledger: &planlinks::Ledger, home: &str) -> HashSet<String> {
    let mut handed = HashSet::new();
    let Some(loose) = planlinks::loose(Plans::Approved(ledger), &Commands, home) else {
        return handed;
    };
    let mut by: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for l in &loose {
        by.entry(basename(&text_at(l, "plan")).to_string())
            .or_default()
            .push((text_at(l, "row"), text_at(l, "title")));
    }
    let unheld_by: BTreeMap<String, String> = unheld
        .iter()
        .map(|u| {
            (
                basename(&text_at(u, "plan")).to_string(),
                text_at(u, "project"),
            )
        })
        .collect();
    let mut plans: Vec<String> = Vec::new();
    for l in &loose {
        let plan = text_at(l, "plan");
        if !plans.contains(&plan) {
            plans.push(plan);
        }
    }
    for plan in plans {
        let Some(rows) = by.get(basename(&plan)) else {
            continue;
        };
        let project = unheld_by.get(basename(&plan));
        plan_file_loose(&plan, project.map(String::as_str), rows);
        if project.is_some() {
            handed.insert(plan);
        }
    }
    handed
}

/// `<epoch>\t<why>` in plans-unfiled/<plan name>: the last filing of the plan that failed or was held.
fn unfiled_mark(plan: &str, why: &str) {
    let dir = planlinks::unfiled_dir();
    let now = agent_core::now_secs();
    let _ = std::fs::create_dir_all(&dir).and_then(|()| {
        std::fs::write(
            format!("{dir}/{}", basename(plan)),
            format!("{now}\t{why}\n"),
        )
    });
}

/// plan_filed_mark: add reconcile_plans' filing record, `<plan><TAB><n,n>`, the phases open then
/// (plan_carried). A record from before P9 carries two more fields, which nothing reads now.
fn plan_filed_mark(plan: &str, open: &str) {
    let path = planlinks::filed();
    if let Some(dir) = std::path::Path::new(&path).parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let wrote = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| f.write_all(format!("{plan}\t{open}\n").as_bytes()));
    if let Err(e) = wrote {
        say(
            TOOL,
            &format!("could not record the filing of {plan} in {path}: {e}"),
        );
    }
    unfiled_clear(plan);
}

fn unfiled_clear(plan: &str) {
    let _ = std::fs::remove_file(format!("{}/{}", planlinks::unfiled_dir(), basename(plan)));
}

/// plan_file_loose: one unchecked `P<n> close out <row>: <title> (takes <row>) (independent)` phase appended to
/// the plan's checklist for each loose row `(row, title)`, then filed: agent-queue add --plan files a new phase
/// on a chain in flight, and the whole chain of a plan whose phases all landed. The lines are written before
/// the add, so a failed add leaves an open phase the next pass files (plan_carried).
fn plan_file_loose(plan: &str, project: Option<&str>, rows: &[(String, String)]) {
    let mut took = Vec::new();
    for (row, title) in rows {
        let n = fleet_store::planphase::next_label(&fleet_store::plans::phase_list(plan));
        let text = fleet_store::planphase::loose_phase_text(n, row, title);
        if fleet_store::queue::planfile::append_phase(plan, &text).is_err() {
            say(
                TOOL,
                &format!("could not add the phase for loose row {row} to {plan}"),
            );
            return;
        }
        took.push(row.as_str());
    }
    let (took, name) = (took.join(" "), basename(plan));
    // A held plan gets the lines and no add: an add on it would queue its holder's own phases a second time
    // (planlinks::unheld), so its holder builds them or, once it lets go, the orphan pass files them.
    let Some(project) = project else {
        sys::logline(&format!(
            "added a phase for each loose row ({took}) to {name}; its session holds it, so none is filed"
        ));
        return;
    };
    let open = open_phases(plan);
    let (rc, out) = add_plan(plan, project);
    if filed(rc, &out) {
        plan_filed_mark(plan, &open);
        sys::logline(&format!(
            "filed {name} a phase for each loose row ({took}): no phase took them"
        ));
    } else {
        sys::logline(&format!(
            "added a phase for each loose row ({took}) to {name}; filing them left for next pass: {}",
            last(&out)
        ));
    }
}

/// plan_cause: its fix(plan) row's cause, `plan:<file name, .md off, each byte notes takes no cause of as -,
/// a run of - as one>`, cut to 120 bytes.
fn plan_cause(plan: &str) -> String {
    let b = basename(plan);
    let b = b.strip_suffix(".md").unwrap_or(b);
    let mut s = String::new();
    for byte in b.bytes() {
        let c = match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' => byte as char,
            _ => '-',
        };
        if !(c == '-' && s.ends_with('-')) {
            s.push(c);
        }
    }
    s.truncate(120);
    format!("plan:{s}")
}

/// `notes ptask <board> --owner agent retire --origin fleet-dispatch --within plan: --keep <keep...>`, stderr
/// dropped; a dry run when `dry`.
fn retire(board: &str, keep: &[String], dry: bool) -> crate::ask::sys::Ran {
    sys::read(&sys::retire_words(board, "plan:", keep, dry), Some(""))
}

/// The cause a `would retire ... (cause X)` line of a dry run names.
fn would_retire(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("would retire ")?;
    let rest = rest.strip_suffix(')')?;
    let at = rest.rfind(" (cause ")?;
    Some(&rest[at + " (cause ".len()..])
}

/// plan_fix_retire: on each board of a project with an unheld plan, closes the fix(plan) rows whose plan this
/// pass judged and found no orphan: fixed and filed (an item names it) or finished. A row whose plan the pass
/// did not judge (a live session holds it, or it left the ledger window) stays: a dry run lists the open
/// causes, and only an unheld plan's leaves the keep list. Called only on a complete orphan read: a blind one
/// would close every row.
fn plan_fix_retire(unheld: &[Value], orphans: &[Value]) {
    let projects: BTreeSet<String> = unheld
        .iter()
        .map(|u| text_at(u, "project"))
        .filter(|p| !p.is_empty())
        .collect();
    let causes = |of: &[Value], project: &str| -> Vec<String> {
        of.iter()
            .filter(|v| text_at(v, "project") == project)
            .map(|v| plan_cause(&text_at(v, "plan")))
            .collect()
    };
    for project in projects {
        let board = project_board(&project);
        if board.is_empty() {
            continue;
        }
        let mut keep = causes(orphans, &project);
        let dry = retire(&board, &keep, true);
        if !dry.ok() {
            say(
                TOOL,
                &format!("could not read the fix(plan) rows on {board}"),
            );
            continue;
        }
        let open: Vec<&str> = dry.out.lines().filter_map(would_retire).collect();
        let cleared: HashSet<String> = causes(unheld, &project).into_iter().collect();
        let held: Vec<&str> = open
            .iter()
            .copied()
            .filter(|c| !cleared.contains(*c))
            .collect();
        if held.len() == open.len() {
            continue;
        }
        keep.extend(held.into_iter().map(String::from));
        if !retire(&board, &keep, false).ok() {
            say(
                TOOL,
                &format!("could not retire the cleared fix(plan) rows on {board}"),
            );
        }
    }
}

/// The refusal a failed add's last line carries when agent-queue cannot read the plan's checklist, as
/// [`row_text`]; None for any other failure.
fn refusal(out: &str) -> Option<String> {
    let why = last(out);
    let why = why.strip_prefix("agent-queue: ").unwrap_or(why);
    let why = match why
        .strip_prefix("--plan ")
        .and_then(|r| r.find(": ").map(|i| &r[i + 2..]))
    {
        Some(rest) => rest,
        None => why,
    };
    let why = why.strip_prefix("could not read its Phases checklist: ")?;
    Some(row_text(why))
}

/// `why` as a board row's title takes it: its printable ASCII alone, `#` cut, at most 160 bytes.
fn row_text(why: &str) -> String {
    let mut s: String = why
        .chars()
        .filter(|c| matches!(c, ' '..='~') && *c != '#')
        .collect();
    s.truncate(160);
    s
}

/// plan_fix_row: when agent-queue refused the plan's Phases checklist, file one fix(plan) row on the project's
/// board with the plan's cause (plan_fix_retire closes it once the plan is no orphan), so the plan is fixed once
/// rather than retried every pass; false when the refusal is anything else or the row could not be filed.
fn plan_fix_row(plan: &str, project: &str, out: &str) -> bool {
    refusal(out).is_some_and(|why| fix_row(plan, project, "refuses its Phases checklist", &why))
}

/// Files the plan's fix(plan) row, which says agent-queue `refuses` it and why; false when it could not be.
fn fix_row(plan: &str, project: &str, refuses: &str, why: &str) -> bool {
    let board = project_board(project);
    if board.is_empty() {
        return false;
    }
    let name = basename(plan);
    let name = name.strip_suffix(".md").unwrap_or(name);
    let title = format!(
        "fix(plan): {name}: agent-queue {refuses} ({why}); fix it, then agent-queue add --plan {plan} #size/s"
    );
    let cause = plan_cause(plan);
    let r = sys::read(
        &[
            "notes",
            "ptask",
            &board,
            "--owner",
            "agent",
            "add",
            "--why",
            "fault",
            &title,
            "--origin",
            "fleet-dispatch",
            "--cause",
            &cause,
        ],
        None,
    );
    // 3: an open twin, or the item that owns its cause holds it; 4: the outbox took it, where inbox-triage joins a later twin.
    match r.code {
        0 | 3 | 4 => {
            sys::logline(&format!(
                "filed a fix row for {}: agent-queue {refuses}",
                basename(plan)
            ));
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cause_keeps_what_notes_takes_and_squeezes_the_rest() {
        assert_eq!(plan_cause("/p/my plan--x!.md"), "plan:my-plan-x-");
        assert_eq!(plan_cause("a.b_c.md"), "plan:a.b_c");
        assert_eq!(plan_cause(&format!("{}.md", "a".repeat(130))).len(), 125);
    }

    #[test]
    fn only_a_checklist_refusal_is_a_fix_row() {
        let out =
            "x\nagent-queue: --plan /p/o.md: could not read its Phases checklist: no  Phases #3\n";
        assert_eq!(refusal(out).as_deref(), Some("no  Phases 3"));
        assert_eq!(
            refusal("agent-queue: game has no board row to file this on"),
            None
        );
    }

    #[test]
    fn a_held_add_is_kept_while_it_waits_and_ends_filed_refused_or_stuck() {
        let (soon, late) = (Duration::from_secs(60), RETRY_FOR);
        let held = "agent-queue: /p/a.md waits on its epic: new proposal in inbox-triage";
        assert_eq!(retried(0, "queued a-p1", true, late), Retried::Filed);
        assert_eq!(
            retried(EX_HELD, "held a-p2 -> level:lv-2", true, soon),
            Retried::Filed
        );
        assert_eq!(retried(EX_FINISHED, "", true, soon), Retried::Filed);
        // every phase is on the board or in the queue already, however long the add was held
        assert_eq!(retried(EX_PLACED, "", true, late), Retried::Filed);
        // an epic may wait in triage for any time
        assert_eq!(retried(EX_HELD, held, true, late), Retried::Waits);
        assert_eq!(retried(1, "was dropped", false, late), Retried::Refused);
        // a lock timeout is tried again, a failure that lasts gets an owner
        assert_eq!(retried(75, "lock", true, soon), Retried::Failing);
        assert_eq!(retried(1, "no such file", true, late), Retried::Stuck);
    }

    #[test]
    fn a_dry_run_line_names_its_cause() {
        assert_eq!(
            would_retire("would retire ar-1 fix(plan): x (y) (cause plan:x)"),
            Some("plan:x")
        );
        assert_eq!(would_retire("kept ar-2"), None);
    }

    #[test]
    fn the_newest_approval_goes_first_and_ties_keep_their_order() {
        let v = fleet_base::json::values(
            r#"{"plan":"a","epoch":1}
{"plan":"b","epoch":3}
{"plan":"c"}
{"plan":"d","epoch":3}"#,
        );
        let got: Vec<String> = newest_first(v).iter().map(|v| text_at(v, "plan")).collect();
        assert_eq!(got, ["b", "d", "a", "c"]);
    }
}
