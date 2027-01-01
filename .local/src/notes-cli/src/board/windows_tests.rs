use super::tests::{sheet, write_agent_sheet};
use super::*;

const FOCUS: &str =
    "# demo\nVersion: v0.2.0 #alpha #prio/focus\nFocus until: 2099-01-01 00:00 +0000\n\n## Tasks\n";

/// A focus sheet `name` whose v0.2.0 window is locked from `at` for 4 hours, v0.2.1 queued
/// behind it, then the sheet's header above `## Tasks` set to `readme`'s, its rows kept. A shipped row on `at`'s day gives the lock its
/// capacity ([`crate::window::capacity`]). [`crate::window::runs_sprints`] reads the real clock,
/// so `at` near now runs the lock and `at` 5 hours back has cut it.
fn locked_sheet(name: &str, readme: &str, at: jiff::civil::DateTime) -> std::path::PathBuf {
    let dir = sheet(name, FOCUS);
    write_agent_sheet(
        &dir,
        &format!(
            "- [ ] fix(a): open one #size/s <!-- id:dm-1 -->\n\
                 - [ ] fix(a): next one #size/s #v0.2.1 <!-- id:dm-2 -->\n\
                 ### Done\n\
                 - [x] fix(z): shipped #size/xl <!-- id:dm-3 pr:9 done:{} -->\n",
            day::of(at)
        ),
    );
    let ix = crate::epics::Index::of(&dir, Some((0, 2, 0)));
    crate::window::lock_sprint(&dir, "demo", (0, 2, 0), at, 240, &ix).unwrap();
    crate::window::queue_sprint(&dir, "demo", (0, 2, 0), None, at, 240).unwrap();
    let path = dir.join("README.md");
    let got = std::fs::read_to_string(&path).unwrap();
    let rows = &got[got.find("## Tasks").unwrap()..];
    let head = &readme[..readme.find("## Tasks").unwrap()];
    std::fs::write(&path, format!("{head}{rows}")).unwrap();
    dir
}

/// A project's windows are sprints while it is `#prio/focus` or its lock runs
/// ([`crate::window::runs_sprints`]): its open window and the one queued behind it show, and the
/// Sprint total counts it. A project neither focus nor under a running lock keeps its windows on
/// disk and its tiers line, but shows no sprint.
#[test]
fn a_focus_project_or_a_running_lock_shows_sprints() {
    let lines = |dir: &std::path::Path, at: jiff::civil::DateTime| {
        let (proj, rows) = feed_for_dir("bnb", "demo", dir, day::of(at));
        let t = totals_of(&rows, std::slice::from_ref(&proj));
        let v: Vec<String> = sprint_lines(&[proj], (&rows, &[]), at)
            .into_iter()
            .map(|s| s.wire.version)
            .collect();
        (v, t.sprint.committed)
    };
    let both = ["v0.2.0", "v0.2.1"];
    let now = jiff::ZonedDateTime::now().datetime();
    let dir = locked_sheet("feed-sprints-focus", FOCUS, now);
    let (v, committed) = lines(&dir, now);
    assert_eq!(v, both, "focus: the open sprint, then the queued one");
    assert!(committed > 0, "the Sprint total counts the focus window");
    let plain = FOCUS.replace(" #prio/focus", "");
    std::fs::write(dir.join("README.md"), &plain).unwrap();
    let (v, committed) = lines(&dir, now);
    assert_eq!(v, both, "not focus, its lock running: still a sprint");
    assert!(committed > 0, "and the Sprint total still counts it");
    // NEGATIVE CONTROL: the same windows, not focus, and the lock cut an hour ago.
    let past = now - jiff::SignedDuration::from_hours(5);
    let cut = locked_sheet("feed-sprints-cut", &plain, past);
    assert_eq!(
        lines(&cut, past),
        (Vec::<String>::new(), 0),
        "not focus, no running lock: no sprint"
    );
    // Its own tiers line keeps the window: the sweep still tiers its agent board by it.
    let (proj, _) = feed_for_dir("bnb", "demo", &cut, day::of(past));
    let tiers = proj.wire.tiers.unwrap_or_default();
    assert!(tiers.starts_with("Sprint "), "{tiers}");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&cut);
}

/// `.windows` lists every project's open window, sprint or not, and never a queued one:
/// release-cut cuts the open window on its due day either way. Why: the playground lost
/// `#prio/focus`, dropped out of `.sprints`, and its v0.5.7 window went uncut.
#[test]
fn the_open_window_is_listed_for_the_cut_focus_or_not() {
    // (sprints, windows) as the feed lists them: versions, whether the window holds rows, and
    // how many of the version's closed rows it does not hold (dm-3 closed before the lock).
    let lists = |dir: &std::path::Path, at: jiff::civil::DateTime| {
        let (proj, rows) = feed_for_dir("bnb", "demo", dir, day::of(at));
        let s: Vec<String> = sprint_lines(std::slice::from_ref(&proj), (&rows, &[]), at)
            .into_iter()
            .map(|s| s.wire.version)
            .collect();
        let w: Vec<(String, bool, usize)> = open_window(&proj, (&rows, &[]), at)
            .into_iter()
            .map(|s| (s.wire.version, !s.tasks.is_empty(), s.closed_uncommitted))
            .collect();
        (s, w)
    };
    let open = vec![("v0.2.0".to_string(), true, 1)];
    let now = jiff::ZonedDateTime::now().datetime();
    let dir = locked_sheet("feed-windows", FOCUS, now);
    assert_eq!(
        lists(&dir, now),
        (vec!["v0.2.0".into(), "v0.2.1".into()], open.clone()),
        "focus: both sprints, and the open window for the cut"
    );
    let plain = FOCUS.replace(" #prio/focus", "");
    let past = now - jiff::SignedDuration::from_hours(5);
    let cut = locked_sheet("feed-windows-cut", &plain, past);
    assert_eq!(
        lists(&cut, past),
        (vec![], open),
        "not focus, no running lock: no sprint, but the open window is still listed for the cut"
    );
    // NEGATIVE CONTROL: a version with no window lists none.
    std::fs::write(dir.join("README.md"), plain.replace("v0.2.0", "v0.3.0")).unwrap();
    assert_eq!(
        lists(&dir, now),
        (vec![], vec![]),
        "no window: nothing to cut"
    );
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&cut);
}
