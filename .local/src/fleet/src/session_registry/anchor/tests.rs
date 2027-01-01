//! The pure parts of the anchor writer: the splice, the rotation split and the rendered block. The
//! end-to-end runs (scaffold, no-op write, `--all`, the lab pages) are `tests/integ/sessions_anchor.bats`.

use std::path::PathBuf;

use fleet_base::json;

use super::block::{Active, Facts, Lab};
use super::{rotate, splice, END, START};

fn facts(lab: Lab, active: Active) -> Facts {
    let none = PathBuf::from("/nonexistent/anchor-test");
    Facts {
        home: PathBuf::from("/home/u"),
        plans: none.join("plans"),
        lessons: none.join("lessons.md"),
        outcomes: none.join("outcomes"),
        latest_outcomes: None,
        repo: String::new(),
        tracker: String::new(),
        adrs: None,
        lab,
        standards: false,
        today: fleet_base::clock::day_num("2026-12-31").unwrap(),
        active,
    }
}

fn page(stage: &str, date: &str) -> json::Value {
    json::parse(&format!(
        r#"{{"project":"app","profile":"games","stage":"{stage}","version":"v0.2",
        "counts":{{"agent":3}},"status":{{"date":"{date}","headline":"where we are"}},
        "cadence":{{"measured_days":9,"target_days":7}},"knowledge":[1,2],
        "lab":{{"dir":"/home/u/.notes/lab/projects/app"}}}}"#
    ))
    .unwrap()
}

#[test]
fn splice_replaces_only_the_block() {
    let text = "# x\nhand\n<!-- AUTO:START old -->\nold line\n<!-- AUTO:END -->\ntail\n";
    let out = splice(text, "NEW\n").unwrap();
    assert_eq!(out, "# x\nhand\nNEW\ntail\n");
}

#[test]
fn splice_without_an_end_drops_the_rest() {
    let out = splice("a\n<!-- AUTO:START -->\nstale\n", "NEW\n").unwrap();
    assert_eq!(out, "a\nNEW\n");
}

#[test]
fn splice_refuses_no_marker_and_a_second_one() {
    assert!(splice("a\nb\n", "NEW\n")
        .unwrap_err()
        .contains("no AUTO:START"));
    let two = "<!-- AUTO:START -->\n<!-- AUTO:END -->\n<!-- AUTO:START -->\n<!-- AUTO:END -->\n";
    assert!(splice(two, "NEW\n")
        .unwrap_err()
        .contains("second AUTO:START"));
}

#[test]
fn a_rendered_block_splices_to_itself() {
    let auto = facts(Lab::NoCli, Active::NoDir).render();
    assert!(auto.starts_with(START) && auto.ends_with(&format!("{END}\n")));
    let anchor = format!("# p - anchor\n\n## Decisions log\n- x\n\n{auto}");
    assert_eq!(splice(&anchor, &auto).unwrap(), anchor);
}

#[test]
fn render_says_what_is_missing() {
    let auto = facts(Lab::NoProject, Active::Open(vec![])).render();
    assert!(auto.contains("- Plans:   _(none yet)_"));
    assert!(auto.contains("- Lessons: _(none yet)_"));
    assert!(auto.contains("- Outcomes: _(none yet)_"));
    assert!(auto.contains("- Repo docs: _(none)_"));
    assert!(auto.contains("- _(no lab project; `project-map add` scaffolds one)_"));
    assert!(auto.contains("- _(no open plans among the newest 60)_"));
    assert!(!auto.contains("- Repo:") && !auto.contains("- Tracker:"));
}

#[test]
fn lab_row_carries_state_cadence_knowledge_and_status() {
    let cards =
        vec![json::parse(r#"{"name":"app","profile":"games","state_says":"on track"}"#).unwrap()];
    let lab = Lab::Pages {
        pages: vec![page("alpha", "2026-12-01")],
        types: vec![("app".into(), "game".into())],
        cards,
    };
    let auto = facts(lab, Active::NoPlans).render();
    assert!(auto.contains(
        "- **app** (games, game, alpha) v0.2: on track, 3 on the agent board; status 2026-12-01; \
         cuts every 9d against a 7d target; knowledge: 2 notes; `~/.notes/lab/projects/app/`\n  - Status: where we are"
    ));
    assert!(!auto.contains("STALE"));
}

#[test]
fn an_old_status_is_stale_only_once_shipped() {
    let row = |stage: &str, date: &str| {
        let lab = Lab::Pages {
            pages: vec![page(stage, date)],
            types: vec![],
            cards: vec![],
        };
        facts(lab, Active::NoPlans).render()
    };
    assert!(row("prod", "2026-12-01").contains("(STALE, over 14 days at prod)"));
    assert!(row("beta", "").contains("no status (STALE, over 14 days at beta)"));
    assert!(!row("prod", "2026-12-30").contains("STALE"));
    assert!(row("prod", "2026-12-30").contains(": state not read, 3 on the agent board"));
}

#[test]
fn rotation_keeps_the_newest_and_links_the_rest() {
    let log: String = (1..=4).map(|i| format!("- **d{i}** why\n")).collect();
    let text = format!("# p\n## Decisions log\n{log}\n## Blockers\n- none\n");
    let (kept, aged) = rotate::split(&text, 2, "~/a/p.decisions.md").unwrap();
    assert_eq!(aged, "- **d3** why\n- **d4** why\n\n");
    assert!(kept.contains(
        "- **d2** why\n\n_(older entries rotated to `~/a/p.decisions.md`)_\n\n## Blockers"
    ));
    assert!(!kept.contains("d3"));
    // A second rotation of the kept text finds nothing to age and stacks no link.
    assert!(rotate::split(&kept, 2, "~/a/p.decisions.md").is_none());
}

#[test]
fn rotation_counts_only_the_decisions_log() {
    let text = "## Other\n- **a**\n- **b**\n- **c**\n## Decisions log\n- **d1**\n";
    assert!(rotate::split(text, 1, "l").is_none());
}

#[test]
fn a_sidecar_that_cannot_be_read_stops_the_rotation() {
    let d = fleet_base::test_util::Scratch::new("rotate-unread");
    let (anchor, sidecar) = (d.0.join("p.md"), d.0.join("p.decisions.md"));
    // more entries than any keep count the environment of the test sets
    let log: String = (1..=40).map(|i| format!("- **d{i}** why\n")).collect();
    let text = format!("# p\n## Decisions log\n{log}");
    std::fs::write(&anchor, &text).unwrap();
    std::fs::write(&sidecar, b"# p\n\n- **old** \xff\n").unwrap();
    assert!(rotate::run(&anchor, "p").is_err());
    assert_eq!(std::fs::read_to_string(&anchor).unwrap(), text);
    assert_eq!(std::fs::read(&sidecar).unwrap(), b"# p\n\n- **old** \xff\n");
}
