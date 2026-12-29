//! `agent-queue add --plan`: the plan's open phases as queue items. The entry reads the call, refuses the
//! flags a plan has no use for, settles the priority, and runs the add (planrun.rs, planhold.rs) again while
//! the queue's lock is busy; then points the session's own plan at the queued one (ar-5445).

use super::add::{self, Args};
use super::addops::die;
use super::admit;
use super::cli::EX_TEMPFAIL;
use super::gate;
use super::hold;
use super::planhold::base;
use super::planrun::Run;
use super::planscan::realpath_m;
use super::store;
use super::story;
use crate::json::Value;
use crate::plans;
use crate::store::caller::Caller;
use std::path::Path;

/// The flags `add --plan` refuses, each one naming a single item's work or a human's channel.
fn flags_ok(a: &Args) -> Result<(), i32> {
    let no = |m: &str| Err(die(m));
    if !a.task.is_empty() {
        return no("--plan writes its own tasks; pass no task with it");
    }
    if !a.want.is_empty() {
        return no("--want names a human's channel; --plan items are agent-made and carry none");
    }
    if !a.row.is_empty() {
        return no("--row links one item; a plan's phases each file a story under its epic: line");
    }
    if !a.pr.is_empty() {
        return no("--pr names the PR one item works; a plan's phases each record their own");
    }
    if a.mode != "oneshot" || a.running {
        return no("--plan items are queued oneshot items: no --mode plan or --running");
    }
    if !a.run.is_empty() {
        return no("--plan items are queued oneshot items: no --run");
    }
    Ok(())
}

/// `--phase P<n>[,P<m>]` as phase labels: the commas spaces, a leading P cut; a sub-phase keeps its letter (P236b).
fn picked(raw: &str) -> Result<Vec<String>, i32> {
    let mut out = Vec::new();
    for w in raw.replace(',', " ").split_whitespace() {
        let n = w.strip_prefix(['P', 'p']).unwrap_or(w);
        let digits = n.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0
            || n.len() - digits > 1
            || !n[digits..].bytes().all(|b| b.is_ascii_lowercase())
        {
            return Err(die(format!(
                "--phase is a phase number, P<N> or <N>, with an optional sub-phase letter, not {w}"
            )));
        }
        out.push(n.to_string());
    }
    Ok(out)
}

/// The calling session's running item file, when it has one.
fn running_item(s: &add::Setting) -> Option<std::path::PathBuf> {
    let item = crate::env_set("AGENT_QUEUE_ITEM")?;
    let f = gate::find_item(&s.dir, &item).ok()??;
    f.to_string_lossy().contains("/running/").then_some(f)
}

/// The session's item is running and its `plan:` is `plan`.
fn own_plan_item(s: &add::Setting, plan: &str) -> bool {
    let Some(f) = running_item(s) else {
        return false;
    };
    let p = store::field(&f, "plan");
    !p.is_empty() && realpath_m(&p) == realpath_m(plan)
}

/// The session's item works a phase of `plan`: its plan: field, else a phase brief in its task naming it.
fn own_phase_session(s: &add::Setting, plan: &str) -> bool {
    if own_plan_item(s, plan) {
        return true;
    }
    let Some(f) = running_item(s) else {
        return false;
    };
    let body = hold::body(&f);
    hold::phase_brief(&body).is_some_and(|p| realpath_m(p) == realpath_m(plan))
}

/// Whether `plan` was modified after `started` (find -newermt).
fn newer_than(plan: &str, started: &str) -> bool {
    crate::output(std::process::Command::new("find").args([plan, "-newermt", started]))
        .map(|o| !o.stdout.is_empty())
        .unwrap_or(false)
}

/// The open numbered phase the stub names: the first of `queued_phases` that reads open; when none does
/// (done since, or numbered another way), the plan's first open phase, so the session's own open phases are
/// still replaced.
fn pointed_phase(phases: Vec<Value>, queued_phases: &[String]) -> Option<Value> {
    let mut open: Vec<Value> = phases
        .into_iter()
        .filter(|p| {
            p.at("state").text() == "open"
                && matches!(p.at("n"), Value::Num(_) | Value::Lit(..) | Value::Str(_))
        })
        .collect();
    let at = open
        .iter()
        .position(|p| queued_phases.contains(&p.at("n").text()))
        .unwrap_or(0);
    (at < open.len()).then(|| open.swap_remove(at))
}

/// Whether `text` has a `Plan: <path>` or `Phase N of <path>` line naming `plan` (a canonical path). A bare
/// mention of the path does not count: a session that only files the plan still gets its stub (ar-5445).
fn names_phase_of(text: &str, plan: &str) -> bool {
    text.lines()
        .map(str::trim_start)
        .filter(|l| l.starts_with("Plan:") || l.starts_with("Phase "))
        .flat_map(str::split_whitespace)
        .map(|w| w.trim_matches(|c| matches!(c, ',' | '.' | ';' | '`' | '<' | '>' | '(' | ')')))
        .any(|w| w.contains('/') && realpath_m(w) == plan)
}

/// A session that queued a plan at another path than its own leaves its own open phases behind, so it reads
/// WORKING and never closes (ar-5445). Its file becomes a pointer at the queued plan and the text it had is
/// kept as `<file>.queued`. The stub names the first open phase this add queued: with `--phase` that is the
/// first of `queued_phases`, not the plan's first open phase (ar-10606: P117 was queued and the stub read Phase 89).
fn own_plan_pointer(s: &add::Setting, plan: &str, queued_phases: &[String]) {
    let Some(item) = crate::env_set("AGENT_QUEUE_ITEM") else {
        return;
    };
    let home = std::env::var("HOME").unwrap_or_default();
    let own = format!("{home}/.claude/plans/{item}.md");
    if !Path::new(&own).is_file() {
        return;
    }
    if std::fs::canonicalize(&own).is_ok_and(|p| p.to_string_lossy() == plan) {
        return;
    }
    // A session whose own plan says it works a phase of the queued plan splits its own phase, with or
    // without --phase: its plan stays its own (ar-12109: a "(P236)" brief left own_phase_session false).
    if std::fs::read_to_string(&own).is_ok_and(|t| names_phase_of(&t, plan)) {
        return;
    }
    let Ok(Some(f)) = gate::find_item(&s.dir, &item) else {
        return;
    };
    let body = hold::body(&f);
    let started = store::field(&f, "started");
    if !body.contains(&base(plan)) && !(!started.is_empty() && newer_than(plan, &started)) {
        return;
    }
    if plans::pointer(&own, &home).is_some() {
        return;
    }
    if !plans::phase_list(&own)
        .iter()
        .any(|p| p.at("state").text() == "open")
    {
        return;
    }
    let Some(first) = pointed_phase(plans::phase_list(plan), queued_phases) else {
        return;
    };
    let (n, name) = (first.at("n").text(), first.at("name").text());
    let kept = format!("{own}.queued");
    if crate::status(std::process::Command::new("cp").args(["-p", "--", &own, &kept]))
        .map(|st| !st.success())
        .unwrap_or(true)
    {
        eprintln!(
            "agent-queue: {own} still lists its own open phases: it could not be kept as {kept}"
        );
        return;
    }
    let stub = format!(
        "# {item}: queued as {}\n\nPhase {n} of {plan}\n\nagent-queue add --plan queued this work there (ar-5445): its phases are queue items or its board row. The plan this session wrote is kept as {}.queued.\n\n## Phases\n- [ ] queued: {name}\n",
        base(plan),
        base(&own)
    );
    if std::fs::write(&own, stub).is_ok() {
        eprintln!("agent-queue: {own} now points at phase {n} of {plan} (its text is in {kept})");
    }
}

/// --from board:<project>:<id> is dispatch's promote of a plan row: that row goes on the plan's
/// `rows:` line, which agent-land closes with the last phase, so no phase item names it.
fn plan_row_of(a: &mut add::Args) -> String {
    let Some(rest) = a.from.strip_prefix("board:") else {
        return String::new();
    };
    match rest.rsplit_once(':') {
        Some((proj, id)) if !proj.is_empty() && !id.is_empty() => {
            let id = id.to_string();
            a.from = "auto:plan-row".into();
            id
        }
        _ => String::new(),
    }
}

/// Run the plan add again while the queue is busy; Err is the exit.
fn run_retries(
    (s, caller, a, aq_by): (&add::Setting, &Caller, &add::Args, &str),
    planf: &str,
    plan_row: &str,
    from: &str,
    picked: &[String],
) -> Result<(), i32> {
    let tries: u32 = crate::env_set("AGENT_QUEUE_PLAN_LOCK_TRIES")
        .and_then(|v| v.parse().ok())
        .filter(|n| *n > 0)
        .unwrap_or(6);
    for try_n in 1..=tries {
        let mut run = Run::new(
            (s, caller, a, aq_by),
            &story::Real,
            planf,
            plan_row,
            from,
            picked,
        );
        match run.run() {
            Ok(()) => return Ok(()),
            Err(EX_TEMPFAIL) => {
                if try_n != tries {
                    eprintln!("agent-queue: the queue is busy; adding the plan again ({try_n} of {tries} tries)");
                }
            }
            Err(rc) => return Err(rc),
        }
    }
    eprintln!(
        "agent-queue: the queue stayed locked for {tries} tries; run the same add again, it keeps what is queued and adds the rest"
    );
    Err(EX_TEMPFAIL)
}

/// `agent-queue add --plan`.
pub(super) fn add_plan(args: &[String], s: &add::Setting) -> i32 {
    if let Err(rc) = add::guard(args, s) {
        return rc;
    }
    let aq_by = add::take_by();
    Run::clear_phase_env();
    let caller = Caller::load();
    let mut a = match add::parse(args, &caller, s.entry()) {
        Ok(a) => a,
        Err(rc) => return rc,
    };
    if a.plan.is_empty() {
        return die("add without --plan is the native verb: agent-queue add");
    }
    if let Err(e) = add::settle_priority(&mut a, &caller, true) {
        return die(e);
    }
    if let Err(rc) = flags_ok(&a) {
        return rc;
    }
    let planf = a.plan.clone();
    if !Path::new(&planf).is_file() {
        return die(format!("--plan {planf}: no such file"));
    }
    if let Err(rc) = super::planrun::groups(&realpath_m(&planf)) {
        return rc;
    }
    if a.check {
        return 0;
    }
    let picked = match picked(&a.phase) {
        Ok(p) => p,
        Err(rc) => return rc,
    };
    let plan_row = plan_row_of(&mut a);
    let from = a.from.clone();
    if !a.dry
        && !plan_row.is_empty()
        && !add::pulls(&a, &caller, &add::Phase::default()).unwrap_or(false)
        && !own_plan_item(s, &planf)
    {
        eprintln!("agent-queue: its row {plan_row} is left where it is: dispatch promotes it");
        return admit::EX_HELD;
    }
    let setup = (s, &caller, &a, aq_by.as_str());
    if let Err(rc) = run_retries(setup, &planf, &plan_row, &from, &picked) {
        return rc;
    }
    // A --phase add from a session that works a phase of this plan is that session splitting its own
    // phase, which it still works: its plan stays its own.
    if !a.dry && !(!picked.is_empty() && own_phase_session(s, &planf)) {
        own_plan_pointer(s, &realpath_m(&planf), &picked);
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(n: i64) -> Value {
        let mut m = Value::Obj(Vec::new());
        if let Value::Obj(o) = &mut m {
            o.push(("state".into(), Value::Str("open".into())));
            o.push(("n".into(), Value::Num(n as f64)));
        }
        m
    }

    #[test]
    fn only_a_plan_or_phase_line_names_the_plan() {
        let t = "# x\n\nPlan: /a/p.md, Phase 236.\n";
        assert!(names_phase_of(t, "/a/p.md"));
        assert!(names_phase_of("Phase 2 of /a/p.md\n", "/a/p.md"));
        assert!(!names_phase_of("queue the rest of /a/p.md\n", "/a/p.md"));
        assert!(!names_phase_of("Plan: /a/p.md.bak\n", "/a/p.md"));
    }

    #[test]
    fn picked_takes_a_lettered_sub_phase() {
        assert_eq!(picked("P236b, 40").unwrap(), ["236b", "40"]);
        assert!(picked("Pb").is_err() && picked("P2B").is_err() && picked("P2bc").is_err());
    }

    #[test]
    fn a_plan_add_refuses_a_channel_and_a_row_of_its_own() {
        let plan = || Args {
            mode: "oneshot".into(),
            ..Args::default()
        };
        assert!(flags_ok(&plan()).is_ok());
        let want = Args {
            want: "voice".into(),
            ..plan()
        };
        assert!(flags_ok(&want).is_err());
        let row = Args {
            row: "lv-2".into(),
            ..plan()
        };
        assert!(flags_ok(&row).is_err());
    }

    #[test]
    fn the_stub_names_the_queued_phase_else_the_first_open_one() {
        let want = |q: &[&str]| {
            let q: Vec<String> = q.iter().map(|s| s.to_string()).collect();
            pointed_phase(vec![open(89), open(117)], &q).map(|p| p.at("n").text())
        };
        assert_eq!(want(&["117"]).as_deref(), Some("117"));
        assert_eq!(want(&[]).as_deref(), Some("89"));
        assert_eq!(want(&["5"]).as_deref(), Some("89"));
    }

    #[test]
    fn phases_are_numbers_with_or_without_a_p() {
        assert_eq!(picked("P4, 5 p6").unwrap(), ["4", "5", "6"]);
        assert_eq!(picked("").unwrap(), Vec::<String>::new());
    }

    #[test]
    fn a_phase_that_is_no_number_is_refused() {
        assert!(picked("PX").is_err());
        assert!(picked("P").is_err());
    }
}
