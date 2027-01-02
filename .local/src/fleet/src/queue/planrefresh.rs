//! `agent-queue plan-refresh`: a plan phase's board row says what its plan line says now. The plan line owns the
//! phase's words and the row's brief is made from it, so an edited line leaves the row wrong until its brief
//! is made again (ar-12921: a plan cut to 5 functions whose row still said 23). `add --plan` runs [`refresh`]
//! on the plan it adds; the verb runs it on one plan, or on every plan an open row names (`--all`).
//!
//! Only an open row is rewritten, and only when the add wrote its goal: a started row's session reads the
//! plan, and a goal written by hand is that hand's.
//!
//! A phase that waits on a deferred one, which `add --plan` refuses its whole plan for, is set aside and named;
//! the plan's other rows are still refreshed (ar-12980).

use super::addops::die;
use super::owners;
use super::plan;
use super::planhold::{self, base};
use super::planrun::{self, Row, R};
use super::planscan;
use super::setverbs;
use super::story::{self, Notes, Real};
use fleet_base::json::Value;
use std::collections::{BTreeSet, HashSet};
use std::path::Path;

const USAGE: &str = "usage: agent-queue plan-refresh (<plan.md> | --all) [--dry-run]";

/// What one pass did: rows rewritten (or that would be), and rows or plans it could not do.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Done {
    pub changed: usize,
    pub failed: usize,
}

/// The goal line a plan add wrote in the phase brief of a row's `lines`.
fn goal_of(lines: &[String]) -> Option<&str> {
    let (_, brief) = planscan::split_taken(lines);
    brief
        .iter()
        .flat_map(|l| l.lines())
        .find(|l| l.starts_with("goal: ") && plan::goal_check_line(l))
}

/// The goal an add wrote among a row's `details`, and the one its phases' item `it` gives now.
fn goals(details: &Value, it: &Row) -> Option<(String, String)> {
    let task = it.task();
    let want = task.lines().find(|l| l.starts_with("goal: "));
    let lines = planscan::detail_lines(details);
    Some((
        goal_of(&lines)?.to_string(),
        want.unwrap_or_default().to_string(),
    ))
}

/// The two [`goals`] when they differ, which `where` reports. `refresh` compares the whole brief, so it also
/// repairs a row whose goal has the right words in the wrong place.
pub(super) fn stale_goal(details: &Value, it: &Row) -> Option<(String, String)> {
    goals(details, it).filter(|(was, want)| was != want)
}

/// Each open row of `board` whose generated brief differs in words or ordering, briefed again. A row
/// in `skip` was briefed by this same add. A row filed under other phase numbers is left to `add --plan`,
/// which moves its P label with its brief.
pub(super) fn refresh(
    n: &dyn Notes,
    board: &Value,
    planf: &str,
    items: &[Row],
    skip: &HashSet<String>,
    dry: bool,
) -> Done {
    let mut done = Done::default();
    for pr in planscan::phase_rows(board, planf, "") {
        if pr.state != "open" || !pr.placed || pr.filed != pr.phases || skip.contains(&pr.id) {
            continue;
        }
        let rows = board.at("rows").items();
        let (Some(it), Some(row)) = (
            items.iter().find(|i| i.phases == pr.phases),
            rows.iter().find(|r| r.at("id").text() == pr.id),
        ) else {
            continue;
        };
        let details = row.at("details");
        let Some((was, want)) = goals(details, it) else {
            continue;
        };
        let Some(brief) = planhold::narrowed(details, &base(planf), &it.task())
            .filter(|b| *b != planscan::detail_lines(details).join("\n"))
        else {
            continue;
        };
        let id = &pr.id;
        if dry {
            println!(
                "would rewrite row {id} (phase {}) of {planf}\n  was: {was}\n  now: {want}",
                pr.phases
            );
            done.changed += 1;
            continue;
        }
        let (rc, out) = planhold::brief_row(n, &planhold::place_of(row), id, &brief);
        if rc == 0 {
            println!(
                "rewrote row {id} (phase {}) as its plan line reads now",
                pr.phases
            );
            done.changed += 1;
        } else {
            eprintln!(
                "agent-queue: row {id} still has the old words of phase {} of {planf}: {}",
                pr.phases,
                story::last_line(&out)
            );
            done.failed += 1;
        }
    }
    done
}

/// The plans the open rows of `board` with a goal an add wrote name, each by its realpath.
fn plans_named(board: &Value) -> BTreeSet<String> {
    board
        .at("rows")
        .items()
        .iter()
        .filter(|r| r.at("state").as_str() == Some("open"))
        .map(|r| planscan::detail_lines(r.at("details")))
        .filter(|lines| goal_of(lines).is_some())
        .flat_map(|lines| owners::task_plan_phases(&lines.join("\n")))
        .map(|(p, _)| planscan::realpath_m(&planscan::expand_home(&p)))
        .collect()
}

/// The whole board, or the refusal.
fn board_now(n: &dyn Notes) -> R<Value> {
    story::board_of_plans(n)
        .ok_or_else(|| die("the board could not be read (nothing more was changed)"))
}

fn run(n: &dyn Notes, args: &[String]) -> R<i32> {
    let (mut all, mut dry, mut file) = (false, false, None);
    for a in args {
        match a.as_str() {
            "--all" => all = true,
            "--dry-run" => dry = true,
            f if !f.starts_with('-') && file.is_none() => file = Some(f),
            _ => return Err(die(USAGE)),
        }
    }
    let first = match (file, all) {
        (Some(f), false) if !Path::new(f).is_file() => {
            return Err(die(format!("plan-refresh {f}: no such file")))
        }
        (Some(_), false) | (None, true) => board_now(n)?,
        _ => return Err(die(USAGE)),
    };
    let plans = file.map_or_else(
        || plans_named(&first),
        |f| BTreeSet::from([planscan::realpath_m(f)]),
    );
    let (mut sum, mut unread) = (Done::default(), 0);
    let mut board = first;
    for p in &plans {
        let Ok((items, aside)) = planrun::items(p) else {
            sum.failed += 1; // its why is said
            continue;
        };
        for (ph, k) in &aside {
            eprintln!("agent-queue: phase {ph} of {p} waits on phase {k}, which is deferred or waits on one, so its row keeps the words it has; undefer {k} or drop the marker");
        }
        unread += aside.len();
        let d = refresh(n, &board, p, &items, &HashSet::new(), dry);
        sum.changed += d.changed;
        sum.failed += d.failed;
        // An edit replaces a row's whole details, so the next plan's come from a read taken after this one's.
        if !dry && d != Done::default() {
            board = board_now(n)?;
        }
    }
    println!(
        "{} {} of {} plan(s); {} could not be done{}",
        if dry {
            "rows to rewrite:"
        } else {
            "rows rewritten:"
        },
        sum.changed,
        plans.len(),
        sum.failed,
        if unread > 0 {
            format!("; {unread} phase(s) wait on a deferred one and were not read")
        } else {
            String::new()
        }
    );
    Ok(i32::from(sum.failed > 0))
}

/// `agent-queue plan-refresh (<plan.md> | --all) [--dry-run]`: exit 1 when a row or a plan could not be done.
pub fn verb(args: &[String]) -> i32 {
    setverbs::synced(|_| run(&Real, args).unwrap_or_else(|rc| rc))
}

#[cfg(test)]
mod tests {
    use super::super::storytest::Fake;
    use super::*;
    use fleet_base::test_util::Scratch;

    const LONG: &str = "the rest of the tool never writes back a file it could not read, in the 11 places left, each with a bad-byte test that names the file";

    /// A plan of one open phase that reads `words`, and the board with its row as an add of `filed` wrote it.
    fn world(s: &Scratch, words: &str, filed: &str, state: &str) -> (String, Value) {
        world_after(s, "", 1, words, filed, state)
    }

    /// [`world`] with the checklist lines `head` above the row's line, phase `n`.
    fn world_after(
        s: &Scratch,
        head: &str,
        n: usize,
        words: &str,
        filed: &str,
        state: &str,
    ) -> (String, Value) {
        let f = s.0.join("plan.md");
        let plan =
            |w: &str| format!("# a plan\n\n## Phases\n\n{head}- [ ] P{n} {w} <!-- row:ar-9 -->\n");
        std::fs::write(&f, plan(filed)).unwrap();
        let planf = planscan::realpath_m(&f.display().to_string());
        let (items, _) = planrun::items(&planf).unwrap();
        let task = items
            .iter()
            .find(|i| i.phases == n.to_string())
            .unwrap()
            .task();
        std::fs::write(&f, plan(words)).unwrap();
        let mut details: Vec<Value> = vec![Value::Str("why: asked".into())];
        details.extend(task.lines().map(|l| Value::Str(l.into())));
        let row = Value::obj(vec![
            ("id", Value::Str("ar-9".into())),
            ("state", Value::Str(state.into())),
            ("project", Value::Str("agame".into())),
            ("owner", Value::Str("agent".into())),
            ("details", Value::Arr(details)),
        ]);
        (planf, Value::obj(vec![("rows", Value::Arr(vec![row]))]))
    }

    fn pass(n: &Fake, planf: &str, board: &Value, dry: bool) -> Done {
        let (items, _) = planrun::items(planf).unwrap();
        refresh(n, board, planf, &items, &HashSet::new(), dry)
    }

    #[test]
    fn an_edited_line_rewrites_its_open_row_with_every_word() {
        let s = Scratch::new("planrefresh-edited");
        let (planf, board) = world(&s, LONG, "the 12 functions", "open");
        let n = Fake::new(&[("edit", 0, "")]);
        assert_eq!(pass(&n, &planf, &board, true).changed, 1);
        assert_eq!(n.count("edit"), 0, "a dry run writes nothing");
        assert_eq!(
            pass(&n, &planf, &board, false),
            Done {
                changed: 1,
                failed: 0
            }
        );
        assert!(n.saw("ptask agame --owner agent edit ar-9 --allow-unbriefed --brief=why: asked"));
        assert!(
            n.saw(&format!("goal: {LONG}, merged as the plan lays out")),
            "{:?}",
            n.calls
        );
        assert!(!n.saw("12 functions"), "{:?}", n.calls);
    }

    #[test]
    fn an_unchanged_goal_after_instructions_is_moved_before_the_judges_cut() {
        let s = Scratch::new("planrefresh-order");
        let (planf, mut board) = world(&s, LONG, LONG, "open");
        let item = planrun::items(&planf).unwrap().0.remove(0);
        let old = format!(
            "{}\n{}",
            item.text,
            plan::goal_check(&item.phases, &item.title)
        );
        assert!(old.find("goal: ").unwrap() > crate::dispatch_constants::DISPATCH_DETAIL_CHARS);
        let mut row = board.at("rows").items()[0].clone();
        row.put(
            "details",
            Value::Arr(old.lines().map(|l| Value::Str(l.into())).collect()),
        );
        board.put("rows", Value::Arr(vec![row.clone()]));
        let n = Fake::new(&[("edit", 0, "")]);
        assert_eq!(pass(&n, &planf, &board, true).changed, 1);
        assert_eq!(n.count("edit"), 0);
        assert_eq!(pass(&n, &planf, &board, false).changed, 1);
        assert!(n.saw(&format!("--brief={}", item.task())), "{:?}", n.calls);
        for details in [
            Value::Str(item.task()),
            Value::Arr(item.task().lines().map(|l| Value::Str(l.into())).collect()),
        ] {
            row.put("details", details);
            board.put("rows", Value::Arr(vec![row.clone()]));
            assert_eq!(pass(&n, &planf, &board, false), Done::default());
        }
        assert_eq!(n.count("edit"), 1);
    }

    #[test]
    fn a_row_that_agrees_a_started_one_and_a_goal_by_hand_are_left() {
        let s = Scratch::new("planrefresh-left");
        let n = Fake::new(&[("edit", 0, "")]);
        let (planf, board) = world(&s, LONG, LONG, "open");
        assert_eq!(pass(&n, &planf, &board, false), Done::default());
        let (planf, board) = world(&s, LONG, "the 12 functions", "doing");
        assert_eq!(pass(&n, &planf, &board, false), Done::default());
        let (planf, board) = world(&s, LONG, "the 12 functions", "open");
        let hand = board.to_json().replace(
            "goal: the 12 functions, merged as the plan lays out",
            "goal: mine",
        );
        let board = fleet_base::json::parse(&hand).unwrap();
        assert_eq!(pass(&n, &planf, &board, false), Done::default());
        assert_eq!(n.count("edit"), 0);
    }

    #[test]
    fn the_verb_takes_one_plan_or_all_and_refuses_a_file_that_is_gone() {
        let s = Scratch::new("planrefresh-verb");
        let (planf, board) = world(&s, LONG, "the 12 functions", "open");
        let n = Fake::new(&[("edit", 0, ""), ("board", 0, &board.to_json())]);
        let args = |a: &[&str]| a.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        assert_eq!(run(&n, &args(&["--all", "--dry-run"])), Ok(0));
        assert_eq!(n.count("edit ar-9"), 0);
        assert_eq!(run(&n, &args(&[&planf])), Ok(0));
        assert_eq!(n.count("edit ar-9"), 1);
        assert!(run(&n, &args(&["/none.md"])).is_err());
        assert!(run(&n, &args(&[&planf, "--all"])).is_err());
        assert!(run(&n, &args(&[])).is_err());
    }

    #[test]
    fn a_sub_phase_follows_its_line_too() {
        let s = Scratch::new("planrefresh-sub");
        let (planf, _) = world(&s, LONG, "the 12 functions", "open");
        let relabel = |t: &str| t.replace("P1 ", "P1b ").replace("Phase 1 ", "Phase 1b ");
        let text = std::fs::read_to_string(&planf).unwrap();
        let (_, board) = world(&s, LONG, "the 12 functions", "open");
        std::fs::write(&planf, relabel(&text)).unwrap();
        let board = fleet_base::json::parse(&relabel(&board.to_json())).unwrap();
        assert_eq!(plans_named(&board), BTreeSet::from([planf.clone()]));
        let n = Fake::new(&[("edit", 0, "")]);
        assert_eq!(pass(&n, &planf, &board, false).changed, 1);
        assert!(n.saw("Phase 1b of the plan"), "{:?}", n.calls);
        assert!(!n.saw("12 functions"), "{:?}", n.calls);
    }

    #[test]
    fn a_taken_row_keeps_its_own_words_above_the_mark() {
        let s = Scratch::new("planrefresh-taken");
        let (planf, board) = world(&s, LONG, "the 12 functions", "open");
        let own = [
            "Phase 13b of the plan /p/first.md: move it",
            "goal: its first goal, merged as the plan lays out",
            "check: the plan's Phases checklist ticks phase 13b with the PR that landed it, and its checks ran green",
            "goal: written by hand",
        ];
        let mark = planscan::taken_mark(&[]);
        let taken = |b: &Value| {
            let mut v: Vec<Value> = own.iter().map(|l| Value::Str(l.to_string())).collect();
            v.push(Value::Str(mark.clone()));
            v.extend(
                b.at("rows").items()[0]
                    .at("details")
                    .items()
                    .iter()
                    .cloned(),
            );
            let was = b.at("rows").items()[0].at("details").to_json();
            let json = b.to_json().replace(&was, &Value::Arr(v).to_json());
            fleet_base::json::parse(&json).unwrap()
        };
        let n = Fake::new(&[("edit", 0, "")]);
        assert_eq!(pass(&n, &planf, &taken(&board), false).changed, 1);
        for l in own {
            assert!(n.saw(l), "{l}: {:?}", n.calls);
        }
        assert!(n.saw(&format!("goal: {LONG}, merged as the plan lays out")));
        assert!(!n.saw("goal: the 12 functions"), "{:?}", n.calls);
        // NEGATIVE CONTROL: with its brief as the plan reads, the goal above the mark is no difference.
        let (planf, board) = world(&s, LONG, LONG, "open");
        assert_eq!(pass(&n, &planf, &taken(&board), false), Done::default());
    }

    #[test]
    fn a_refused_edit_is_counted() {
        let s = Scratch::new("planrefresh-refused");
        let (planf, board) = world(&s, LONG, "the 12 functions", "open");
        let n = Fake::new(&[("edit", 1, "locked")]);
        assert_eq!(
            pass(&n, &planf, &board, false),
            Done {
                changed: 0,
                failed: 1
            }
        );
    }

    #[test]
    fn a_phase_that_waits_on_a_deferred_one_is_named_and_the_rest_still_refresh() {
        let s = Scratch::new("planrefresh-deferred");
        let head =
            "- [-] P1 later: deferred, ar-1\n- [ ] P2 the next one (after 1; needs its parser)\n";
        let (planf, board) = world_after(&s, head, 3, LONG, "the 12 functions", "open");
        let (items, aside) = planrun::items(&planf).unwrap();
        assert_eq!(aside.len(), 1, "{aside:?}");
        assert_eq!((aside[0].0.n, aside[0].1.n), (2, 1));
        assert!(items.iter().all(|i| i.phases != "2"), "{items:?}");
        let n = Fake::new(&[("edit", 0, ""), ("board", 0, &board.to_json())]);
        let args = |a: &[&str]| a.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        assert_eq!(
            run(&n, &args(&["--all"])),
            Ok(0),
            "set aside is named, not a failure"
        );
        assert_eq!(n.count("edit ar-9"), 1, "{:?}", n.calls);
        assert!(n.saw("Phase 3 of the plan"), "{:?}", n.calls);
        assert!(!n.saw("12 functions"), "{:?}", n.calls);
    }

    #[test]
    fn all_finds_the_plan_of_each_open_row_an_add_wrote() {
        let s = Scratch::new("planrefresh-all");
        let (planf, board) = world(&s, LONG, LONG, "open");
        assert_eq!(plans_named(&board), BTreeSet::from([planf]));
        let (_, board) = world(&s, LONG, LONG, "doing");
        assert!(plans_named(&board).is_empty());
    }
}
