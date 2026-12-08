use super::*;
use crate::agent_sheet::{one_sheet, stamp_lane};
use crate::project_tasks::{relane_in, Pick};
use std::path::PathBuf;

const HUMAN: &str = "# demo
Version: v0.4.0
Agents: [[lab/projects/demo/agent/README|agent board]] - [[lab/projects/agent-board|all projects]]

## Inbox
- call the bank

## Tasks
### Epics
- [ ] epic(ci): ci to standard <!-- id:dm-1 -->
- [ ] fix(api): human row #high <!-- id:dm-2 -->
  goal: it works
- [~] fix(api): human row in progress <!-- id:dm-3 -->
- [ ] 

---
### Done
";

const AGENT: &str = "# demo - agent board
Human sheet: [[lab/projects/demo/README|demo]]

## Inbox
- look at the logs
  repro: run it

  see PR
- second ask

## Tasks
### Board
- [ ] fix(ci): child of the epic #high #of/dm-1 <!-- id:dm-5 -->
  goal: green
- [ ] fix(ci): grandchild #high #of/dm-5 <!-- id:dm-6 -->
- [ ] fix(ci): no parent here #high #of/zz-9 <!-- id:dm-7 -->
- [ ] fix(api): owned already #high #owner/human <!-- id:dm-8 -->

---
### Done
- [x] fix(ci): closed one <!-- id:dm-4 done:2026-12-01 -->
";

fn temp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("notes-one-sheet-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("agent")).unwrap();
    dir
}

fn pos(s: &str, needle: &str) -> usize {
    s.find(needle)
        .unwrap_or_else(|| panic!("{needle} not in\n{s}"))
}

/// Every agent row lands on the human sheet owned, under its parent, a tree in order; the inbox
/// joins tagged `#agent`; the head is marked and loses its `Agents:` link.
#[test]
fn merge_stamps_owners_places_each_row_under_its_parent_and_marks_the_head() {
    let (out, r) = merge(HUMAN, AGENT);
    assert!(out.contains("- [ ] fix(api): human row #high #owner/human <!-- id:dm-2 -->"));
    // NEGATIVE CONTROL: an epic is no one's to do, and a row's own owner stays.
    assert!(out.contains("- [ ] epic(ci): ci to standard <!-- id:dm-1 -->"));
    assert!(out.contains("fix(api): owned already #high #owner/human <!-- id:dm-8 -->"));
    assert!(out.contains("child of the epic #high #of/dm-1 #owner/agent <!-- id:dm-5 -->"));
    assert!(out.contains("closed one #owner/agent <!-- id:dm-4 done:2026-12-01 -->"));
    // dm-5 right after the epic's block, dm-6 right after dm-5's brief, dm-7 at the end.
    assert!(pos(&out, "id:dm-1") < pos(&out, "id:dm-5"));
    assert!(pos(&out, "id:dm-5") < pos(&out, "  goal: green"));
    assert!(pos(&out, "  goal: green") < pos(&out, "id:dm-6"));
    assert!(pos(&out, "id:dm-6") < pos(&out, "id:dm-2"));
    assert!(pos(&out, "id:dm-2") < pos(&out, "id:dm-7"));
    assert_eq!(
        r.moves,
        [
            "dm-5 under dm-1",
            "dm-6 under dm-5",
            "dm-7 at the end",
            "dm-8 at the end"
        ]
        .map(String::from)
    );
    assert_eq!(
        (r.human_stamped, r.agent_stamped, r.done, r.inbox),
        (2, 4, 1, 2)
    );
    // NEGATIVE CONTROL: a detail line keeps its words and its paragraph break, untagged.
    assert!(out
        .contains("- look at the logs #agent\n  repro: run it\n\n  see PR\n- second ask #agent\n"));
    assert!(out.contains("- [~] fix(api): human row in progress #owner/human <!-- id:dm-3 -->"));
    assert!(out.contains("- call the bank\n"));
    assert!(out.starts_with("# demo\nVersion: v0.4.0\nSheet: one\n\n## Inbox"));
    assert!(!out.contains("Agents: "));
    assert!(r.leftovers.is_empty() && r.already.is_empty());
}

/// A second merge of the same board adds no row twice: each id already on the sheet is named.
#[test]
fn merge_again_moves_nothing_twice() {
    let (once, _) = merge(HUMAN, AGENT);
    let (twice, r) = merge(&once, AGENT);
    assert_eq!(twice.matches("id:dm-5 ").count(), 1);
    assert_eq!(twice.matches("look at the logs").count(), 1);
    assert_eq!(twice.matches("see PR").count(), 1);
    assert_eq!(twice.matches("Sheet: one").count(), 1);
    assert_eq!(r.already.len(), 5);
    assert!(r.moves.is_empty() && r.inbox == 0);
}

/// A line the agent sheet holds outside its inbox and rows has no home on one sheet: it is
/// reported, and `run` refuses the apply on it.
#[test]
fn merge_reports_agent_lines_with_no_place() {
    let agent = format!("{AGENT}\n## Notes\nkeep me\n");
    let (_, r) = merge(HUMAN, &agent);
    assert_eq!(
        r.leftovers,
        ["## Notes", "keep me"].map(String::from).to_vec()
    );
    // NEGATIVE CONTROL: the scaffold of a plain board is no leftover.
    assert!(merge(HUMAN, AGENT).1.leftovers.is_empty());
}

/// One-sheet mode is the marker and no agent board, both: the agent lane then reads the
/// project's own sheet, a reader of both walks it once, and an add on the agent lane is owned.
#[test]
fn one_sheet_mode_needs_the_marker_and_no_agent_board() {
    let dir = temp("mode");
    fs::write(
        dir.join("README.md"),
        "# demo\nVersion: v0.1.0\n\n## Tasks\n",
    )
    .unwrap();
    fs::write(dir.join("agent/README.md"), AGENT).unwrap();
    assert!(!one_sheet(&dir));
    fs::write(
        dir.join("README.md"),
        "# demo\nVersion: v0.1.0\nSheet: one\n\n## Tasks\n",
    )
    .unwrap();
    // NEGATIVE CONTROL: the marker with the agent board still there reads both sheets.
    assert!(!one_sheet(&dir));
    assert_eq!(Lane::sheets(&dir).len(), 2);
    fs::remove_file(dir.join("agent/README.md")).unwrap();
    assert!(one_sheet(&dir));
    assert_eq!(Lane::Agent.dir(&dir), dir);
    assert_eq!(Lane::sheets(&dir), &[Lane::Human]);
    let block = vec![
        "- [ ] fix(a): b <!-- id:dm-3 -->".to_string(),
        "  goal: g".to_string(),
    ];
    let owned = stamp_lane(block.clone(), Lane::Agent, &dir);
    assert_eq!(owned[0], "- [ ] fix(a): b #owner/agent <!-- id:dm-3 -->");
    assert_eq!(stamp_lane(block.clone(), Lane::Human, &dir), block);
    let _ = fs::remove_dir_all(&dir);
}

/// On one sheet a lane move rewrites the owner in place, its details closing the brief above
/// any child row.
#[test]
fn a_lane_move_on_one_sheet_is_an_owner_change_in_place() {
    let sheet = "# demo\nSheet: one\n\n## Tasks\n- [ ] fix(a): b #owner/human <!-- id:dm-3 -->\n  goal: g\n  - [ ] sub <!-- id:dm-4 -->\n- [ ] other <!-- id:dm-5 -->\n";
    let pick = Pick::new("dm-3", false).unwrap();
    let (out, line) = relane_in(sheet, &pick, Lane::Agent, &["ctx: answered".into()]).unwrap();
    assert_eq!(line, "- [ ] fix(a): b #owner/agent <!-- id:dm-3 -->");
    assert!(out.contains("<!-- id:dm-3 -->\n  goal: g\n  ctx: answered\n  - [ ] sub"));
    assert!(out.ends_with("- [ ] other <!-- id:dm-5 -->\n"));
    // NEGATIVE CONTROL: a row the sheet does not hold changes nothing.
    assert!(relane_in(sheet, &Pick::new("dm-9", false).unwrap(), Lane::Agent, &[]).is_none());
}

/// Words on one sheet pick among the lane's own rows and become that row's line, so a verb never
/// acts on an earlier row of the other owner.
#[test]
fn words_on_one_sheet_pick_the_lanes_own_row() {
    let dir = temp("pick");
    fs::remove_dir_all(dir.join("agent")).unwrap();
    let sheet = dir.join("README.md");
    fs::write(
        &sheet,
        "# demo\nSheet: one\n\n## Tasks\n- [ ] fix(a): flaky test human <!-- id:dm-1 -->\n- [ ] fix(a): flaky test agent #owner/agent <!-- id:dm-2 -->\n",
    )
    .unwrap();
    let words = || Pick::new("flaky test", false).unwrap();
    match words().resolve_owned(&sheet, Lane::Agent).unwrap() {
        Pick::Exact(l) => assert!(l.ends_with("id:dm-2 -->")),
        p => panic!("expected the agent row, got {p}"),
    }
    match words().resolve_owned(&sheet, Lane::Human).unwrap() {
        Pick::Exact(l) => assert!(l.ends_with("id:dm-1 -->")),
        p => panic!("expected the human row, got {p}"),
    }
    // NEGATIVE CONTROL: words only the other owner's row matches are refused, not redirected.
    assert!(Pick::new("agent", false)
        .unwrap()
        .resolve_owned(&sheet, Lane::Human)
        .is_err());
    let _ = fs::remove_dir_all(&dir);
}
