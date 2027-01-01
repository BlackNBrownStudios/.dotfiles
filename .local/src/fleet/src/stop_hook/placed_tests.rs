use super::*;
use crate::stop_hook::tests::stop_at;
use fleet_base::test_util::calls::Script;
use fleet_base::test_util::{write, Scratch};
use std::cell::Cell;

const FAULT: &str = "ar-7 a later fix: its size is s, the plan line says m";

fn attended() -> Script {
    let s = Script::new();
    s.env("CLAUDE_CODE_SESSION_ATTENDED", "1")
        .env("AGENT_QUEUE_ITEM", "");
    s
}

/// The event log of a session that filed `ids`, each a board row.
fn filed(s: &Scratch, sid: &str, ids: &[&str]) {
    let lines: String = ids
        .iter()
        .map(|id| {
            format!(r#"{{"stage":"backlog","action":"added","id":"{id}","session_id":"{sid}"}}"#)
                + "\n"
        })
        .collect();
    write(&s.0.join("ingest.jsonl"), &lines);
}

/// A check that answers `wrong` on plan `dir/plan.md`.
fn found(s: &Scratch, wrong: &[&str]) -> Check {
    Check {
        plans: vec![s.0.join("plan.md").display().to_string()],
        stale: Vec::new(),
        wrong: wrong.iter().map(|f| f.to_string()).collect(),
    }
}

#[test]
fn a_badly_filed_row_blocks_once_and_passes_on_the_next_stop() {
    let s = Scratch::new("placed-once");
    let _sc = attended();
    filed(&s, "sid-1", &["ar-7"]);
    write(&s.0.join("plan.md"), "## Phases\n- [ ] P1 one\n");
    let reads = Cell::new(0);
    let check = |names: &[String]| {
        reads.set(reads.get() + 1);
        assert_eq!(names[0], "ar-7");
        Ok(found(&s, &[FAULT]))
    };
    let r = step(&mut stop_at(&s.0, ""), &check).unwrap();
    assert!(r.starts_with("placed: "), "{r}");
    assert!(r.contains(&format!("\n- {FAULT}\n")), "{r}");
    assert!(step(&mut stop_at(&s.0, ""), &check).is_none());
    assert_eq!(reads.get(), 1, "nothing new: the board is not read again");

    let noted = "## Phases\n- [ ] P1 one\n\n## Results\n\nIt ran.\n";
    write(&s.0.join("plan.md"), noted);
    assert!(step(&mut stop_at(&s.0, ""), &check).is_none());
    assert_eq!(
        reads.get(),
        1,
        "a Results line changes nothing the check reads"
    );

    write(&s.0.join("plan.md"), "## Phases\n- [ ] P1 one, more\n");
    assert!(
        step(&mut stop_at(&s.0, ""), &check).is_none(),
        "a fault it was told is not told again"
    );
    assert_eq!(reads.get(), 2, "a phase changed, so it is checked again");

    filed(&s, "sid-1", &["ar-7", "ar-8"]);
    let r = step(&mut stop_at(&s.0, ""), &|_| {
        Ok(found(&s, &[FAULT, "ar-8 new: no row"]))
    })
    .unwrap();
    assert!(r.contains("ar-8 new: no row") && !r.contains(FAULT), "{r}");
}

#[test]
fn work_filed_right_and_a_session_that_filed_nothing_never_block() {
    let s = Scratch::new("placed-clean");
    let _sc = attended();
    filed(&s, "sid-1", &["ar-7"]);
    assert!(step(&mut stop_at(&s.0, ""), &|_| Ok(found(&s, &[]))).is_none());
    filed(&s, "sid-2", &["ar-9"]);
    let none = |_: &[String]| -> Result<Check, String> { panic!("read for another session's row") };
    assert!(step(&mut stop_at(&s.0, ""), &none).is_none());
}

#[test]
fn a_held_stop_plan_mode_an_unattended_session_and_an_unread_board_leave_it_untold() {
    let s = Scratch::new("placed-untold");
    let sc = attended();
    filed(&s, "sid-1", &["ar-7"]);
    let bad = |_: &[String]| Ok(found(&s, &[FAULT]));
    let mut held = stop_at(&s.0, "");
    held.held = true;
    assert!(step(&mut held, &bad).is_none());
    let plan = r#","permission_mode":"plan""#;
    assert!(step(&mut stop_at(&s.0, plan), &bad).is_none());
    assert!(step(&mut stop_at(&s.0, ""), &|_| Err("no board".into())).is_none());
    sc.env("CLAUDE_CODE_SESSION_ATTENDED", "0");
    assert!(step(&mut stop_at(&s.0, ""), &bad).is_none());
    sc.env("CLAUDE_CODE_SESSION_ATTENDED", "1");
    assert!(
        step(&mut stop_at(&s.0, ""), &bad).is_some(),
        "the next Stop that can tell it does"
    );
}

#[test]
fn an_old_goal_is_rewritten_here_and_not_told() {
    let s = Scratch::new("placed-refresh");
    let sc = attended();
    sc.ok("timeout 60 agent-queue plan-refresh", "rewrote row ar-7\n");
    filed(&s, "sid-1", &["ar-7"]);
    let reads = Cell::new(0);
    let check = |_: &[String]| {
        reads.set(reads.get() + 1);
        let mut c = found(&s, if reads.get() == 1 { &[FAULT] } else { &[] });
        let plan = c.plans[0].clone();
        c.plans.push(s.0.join("other.md").display().to_string());
        if reads.get() == 1 {
            c.stale.push(plan);
        }
        Ok(c)
    };
    assert!(step(&mut stop_at(&s.0, ""), &check).is_none());
    assert_eq!(reads.get(), 2);
    let plan = s.0.join("plan.md");
    assert_eq!(
        sc.count("agent-queue plan-refresh"),
        1,
        "a plan with no old goal is left alone"
    );
    assert_eq!(
        sc.count(&format!("agent-queue plan-refresh {}", plan.display())),
        1
    );
}

#[test]
fn a_fault_whose_mark_cannot_be_written_does_not_block() {
    let s = Scratch::new("placed-unmarked");
    let _sc = attended();
    filed(&s, "sid-1", &["ar-7"]);
    write(&s.0.join("placed"), "a file where the marks' dir goes");
    let bad = |_: &[String]| Ok(found(&s, &[FAULT]));
    assert!(step(&mut stop_at(&s.0, ""), &bad).is_none());
    fs::remove_file(s.0.join("placed")).unwrap();
    assert!(
        step(&mut stop_at(&s.0, ""), &bad).is_some(),
        "told once it can be marked"
    );
}

#[test]
fn a_mark_reads_back_as_it_was_written() {
    let m = Mark {
        filed: 3,
        plans: vec![("/a b/plan.md".into(), "17".into())],
        told: vec![FAULT.into()],
    };
    assert_eq!(Mark::parse(&m.text()), m);
}
