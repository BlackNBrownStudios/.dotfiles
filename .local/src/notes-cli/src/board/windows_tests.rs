use super::tests::{sheet, write_agent_sheet};
use super::*;

/// `.windows` lists every project's open window, focus or not, and never a queued one:
/// release-cut cuts the open window on its due day either way. Why: the playground lost
/// `#prio/focus`, dropped out of `.sprints`, and its v0.5.7 window went uncut (ar-6978).
#[test]
fn the_open_window_is_listed_for_the_cut_focus_or_not() {
    let focus = "# demo\nVersion: v0.2.0 #alpha #prio/focus\nFocus until: 2099-01-01 00:00 +0000\n\n## Tasks\n";
    let dir = sheet("feed-windows", focus);
    // The shipped row today gives the lock its capacity ([`crate::window::capacity`]).
    let today = chrono::Local::now().date_naive();
    write_agent_sheet(
        &dir,
        &format!(
            "# demo - agent board\n\n## Tasks\n\
                 - [ ] fix(a): open one #size/s <!-- id:dm-1 -->\n\
                 - [ ] fix(a): next one #size/s #v0.2.1 <!-- id:dm-2 -->\n\
                 ### Done\n\
                 - [x] fix(z): shipped #size/xl <!-- id:dm-3 pr:9 done:{today} -->\n"
        ),
    );
    let now = today.and_hms_opt(12, 0, 0).unwrap();
    let ix = crate::epics::Index::of(&dir, Some((0, 2, 0)));
    crate::window::lock_sprint(&dir, "demo", (0, 2, 0), now, 240, &ix).unwrap();
    crate::window::queue_sprint(&dir, "demo", (0, 2, 0), None, now, 240).unwrap();
    // (sprints, windows) as the feed lists them: versions, and whether the window holds rows.
    let lists = |dir: &std::path::Path| {
        let (proj, rows) = feed_for_dir("bnb", "demo", dir, today);
        let s: Vec<String> = sprint_lines(std::slice::from_ref(&proj), (&rows, &[]), now)
            .into_iter()
            .map(|s| s.version)
            .collect();
        let w: Vec<(String, bool)> = open_window(&proj, (&rows, &[]), now)
            .into_iter()
            .map(|s| (s.version, !s.tasks.is_empty()))
            .collect();
        (s, w)
    };
    let open = vec![("v0.2.0".to_string(), true)];
    assert_eq!(
        lists(&dir),
        (vec!["v0.2.0".into(), "v0.2.1".into()], open.clone()),
        "focus: both sprints, and the open window for the cut"
    );
    std::fs::write(dir.join("README.md"), focus.replace(" #prio/focus", "")).unwrap();
    assert_eq!(
        lists(&dir),
        (vec![], open),
        "not focus: no sprint, but the open window is still listed for the cut"
    );
    // NEGATIVE CONTROL: a version with no window lists none.
    std::fs::write(
        dir.join("README.md"),
        focus
            .replace("v0.2.0", "v0.3.0")
            .replace(" #prio/focus", ""),
    )
    .unwrap();
    assert_eq!(lists(&dir), (vec![], vec![]), "no window: nothing to cut");
    let _ = std::fs::remove_dir_all(&dir);
}
