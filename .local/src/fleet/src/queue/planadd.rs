//! `agent-queue add --plan`: the plan's open phases as queue items. The entry reads the call, refuses the
//! flags a plan has no use for, settles the priority, and runs the add (planrun.rs, planhold.rs) again while
//! the queue's lock is busy; then points the session's own plan at the queued one (ar-5445).

use super::add::{self, Args};
use super::addops::die;
use super::admit;
use super::cli::EX_TEMPFAIL;
use super::gate;
use super::hold;
use super::plan;
use super::planhold::base;
use super::planrun::Run;
use super::planscan::realpath_m;
use super::store;
use super::story;
use crate::plans;
use crate::store::caller::Caller;
use fleet_base::json::Value;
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

/// `--phase P<n>[,P<m>]` as phase labels, a number or a sub-phase's `1b`: the commas spaces, a leading P cut,
/// letters lowercased.
fn picked(raw: &str) -> Result<Vec<String>, i32> {
    let mut out = Vec::new();
    for w in raw.replace(',', " ").split_whitespace() {
        let n = w.strip_prefix(['P', 'p']).unwrap_or(w).to_ascii_lowercase();
        let n = n.as_str();
        if !plan::is_label(n) {
            return Err(die(format!(
                "--phase is a phase label, P<N>, <N>, P<N><letter> or <N><letter>, not {w}"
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

/// The session's running item has an own plan file `~/.claude/plans/<item>.md` whose "Plan: <path>" or
/// "Phase N of <path>" line names `plan`: it builds a phase of that plan though its item has no `plan:`
/// field and no phase brief (ar-12109: a board-row brief "(P236)").
fn own_plan_names(s: &add::Setting, plan: &str) -> bool {
    let Some(item) = crate::env_set("AGENT_QUEUE_ITEM") else {
        return false;
    };
    if running_item(s).is_none() {
        return false;
    }
    let home = agent_core::paths::home_or_empty_string();
    std::fs::read_to_string(format!("{home}/.claude/plans/{item}.md"))
        .is_ok_and(|t| names_plan(&t, &home, plan))
}

/// A "Plan:" line or a line with "Phase" in `text` carries a `.md` path that is `plan` (`~/` expanded,
/// symlinks resolved), as a whole word: a path that only starts with it, or a mention in prose, is not it.
fn names_plan(text: &str, home: &str, plan: &str) -> bool {
    text.lines()
        .filter(|l| l.trim_start().starts_with("Plan:") || l.contains("Phase"))
        .flat_map(|l| l.split(|c: char| c.is_whitespace() || c == ','))
        .map(|w| w.trim_matches(|c| matches!(c, '`' | '"' | '\'' | '(' | ')' | ':' | ';' | '.')))
        .filter(|w| w.contains(".md"))
        .any(|w| {
            let w = w.strip_suffix('.').unwrap_or(w);
            let w = w
                .strip_prefix("~/")
                .map_or(w.to_string(), |r| format!("{home}/{r}"));
            realpath_m(&w) == plan
        })
}

/// Whether `plan` was modified after `started` (find -newermt).
fn newer_than(plan: &str, started: &str) -> bool {
    fleet_base::output(std::process::Command::new("find").args([plan, "-newermt", started]))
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
            p.at("state").text() == "open" && matches!(p.at("n"), Value::Num(_) | Value::Lit(..))
        })
        .collect();
    let at = open
        .iter()
        .position(|p| queued_phases.contains(&p.at("n").text()))
        .unwrap_or(0);
    (at < open.len()).then(|| open.swap_remove(at))
}

/// A session that queued a plan at another path than its own leaves its own open phases behind, so it reads
/// WORKING and never closes (ar-5445); a plan phase's session is left alone, as it still works its phase. Its file becomes a pointer at the queued plan and the text it had is
/// kept as `<file>.queued`. The stub names the first open phase this add queued: with `--phase` that is the
/// first of `queued_phases`, not the plan's first open phase (ar-10606: P117 was queued and the stub read Phase 89).
fn own_plan_pointer(s: &add::Setting, plan: &str, queued_phases: &[String]) {
    let Some(item) = crate::env_set("AGENT_QUEUE_ITEM") else {
        return;
    };
    let home = agent_core::paths::home_or_empty_string();
    let own = format!("{home}/.claude/plans/{item}.md");
    if !Path::new(&own).is_file() {
        return;
    }
    if std::fs::canonicalize(&own).is_ok_and(|p| p.to_string_lossy() == plan) {
        return;
    }
    let Ok(Some(f)) = gate::find_item(&s.dir, &item) else {
        return;
    };
    let body = hold::body(&f);
    // A phase session's own plan carries its later phases, which wind-down reads; whatever plan it queues,
    // that file stays its own (ar-12133: a phase session queuing an unrelated plan lost its phases).
    let phase_item = !store::field(&f, "plan").is_empty() && !store::field(&f, "phases").is_empty();
    if phase_item || hold::phase_brief(&body).is_some() {
        return;
    }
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
    if !fleet_base::succeeds(std::process::Command::new("cp").args(["-p", "--", &own, &kept])) {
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
    // A session that works a phase of this plan and queues more of it is splitting its own phase, which it
    // still works: its plan stays its own. It is that when its item says so (own_plan_pointer) or its own
    // plan file names the queued plan's path, with or without --phase.
    if !a.dry {
        if !own_plan_names(s, &realpath_m(&planf)) {
            own_plan_pointer(s, &realpath_m(&planf), &picked);
        }
        let placed = super::whereis::of_plan(&story::Real, s, &planf);
        print!("{}", placed.text());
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
    fn an_own_plan_names_the_plan_by_its_path_line_only() {
        let plan = "/h/.agent/plans/p/foo.md";
        let names = |t: &str| names_plan(t, "/h", plan);
        assert!(names("# x\n\nPlan: /h/.agent/plans/p/foo.md, Phase 236.\n"));
        assert!(names("Phase 40 of ~/.agent/plans/p/foo.md\n"));
        assert!(!names("Read ~/.agent/plans/p/foo.md for context\n"));
        assert!(!names("Plan: /h/.agent/plans/p/foo.md.queued, Phase 2.\n"));
        assert!(!names("Plan: /h/.agent/plans/p/foo.mdx\n"));
    }

    #[test]
    fn phases_are_numbers_with_or_without_a_p() {
        assert_eq!(picked("P4, 5 p6").unwrap(), ["4", "5", "6"]);
        assert_eq!(picked("").unwrap(), Vec::<String>::new());
    }

    #[test]
    fn a_sub_phase_label_is_a_phase() {
        assert_eq!(picked("P1b, 2 p3c").unwrap(), ["1b", "2", "3c"]);
        assert!(picked("P1bc").is_err());
    }

    #[test]
    fn a_phase_that_is_no_number_is_refused() {
        assert_eq!(picked("P236b, 236c").unwrap(), ["236b", "236c"]);
        assert!(picked("PX").is_err());
        assert_eq!(picked("P236B").unwrap(), ["236b"]);
        assert!(picked("P2-b").is_err());
        assert!(picked("P").is_err());
    }

    #[test]
    fn a_plan_added_from_its_row_takes_the_row_and_any_other_source_stays() {
        let of = |from: &str| {
            let mut a = add::Args {
                from: from.into(),
                ..add::Args::default()
            };
            (plan_row_of(&mut a), a.from)
        };
        let pair = |id: &str, from: &str| (id.to_string(), from.to_string());
        assert_eq!(of("board:ar:ar-9"), pair("ar-9", "auto:plan-row"));
        for from in ["board::ar-9", "board:ar:", "human"] {
            assert_eq!(of(from), pair("", from));
        }
    }
}
