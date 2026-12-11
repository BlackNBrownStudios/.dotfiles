use super::*;

fn sprint(dir: &Path, cur: V) -> Option<Sprint> {
    tasks(dir, cur).map(|ts| sprint_of(&ts))
}

fn day(d: &str) -> NaiveDate {
    NaiveDate::parse_from_str(d, "%Y-%m-%d").unwrap()
}

fn project(tag: &str, prio: &str, human: &str, board: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("notes-window-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("agent")).unwrap();
    // A focus lasts only to its end, so the fixture's runs far past any test day.
    let until = if prio.contains("focus") {
        "Focus until: 2099-01-01 00:00 +0000\n"
    } else {
        ""
    };
    fs::write(
        dir.join("README.md"),
        format!("# demo\nVersion: v0.2.0 #alpha {prio}\n{until}\n## Tasks\n{human}"),
    )
    .unwrap();
    fs::write(
        dir.join("agent/README.md"),
        format!("# demo - agent board\n\n## Tasks\n{board}"),
    )
    .unwrap();
    dir
}

const HUMAN: &str = "- [ ] feat(ui): menu #urgent <!-- id:db-1 -->\n\
                         - [x] fix(ui): crash <!-- id:db-2 done:2026-11-18 -->\n\
                         - [ ] feat(ui): later #v0.3.0 <!-- id:db-3 -->\n\
                         - [ ] epic(ui): ui to standard <!-- id:db-4 -->\n";
const BOARD: &str = "- [ ] fix(ci): flaky <!-- id:db-5 -->\n\
                         - [ ] chore(docs): no id row\n";

/// The snapshot holds the open version's open rows of both lanes, nothing aimed later and
/// no untagged epic, and a second record is refused.
#[test]
fn a_window_commits_its_open_rows_once() {
    let dir = project("record", "", HUMAN, BOARD);
    let ix = Index::of(&dir, Some((0, 2, 0)));
    let n = record(
        &dir,
        "demo",
        (0, 2, 0),
        day("2026-11-19"),
        Some(day("2026-11-26")),
        &ix,
    )
    .unwrap();
    assert_eq!(n, Some(3));
    let snap = read(&dir, (0, 2, 0)).unwrap();
    assert_eq!(
        (snap.opened, snap.due),
        (day("2026-11-19"), Some(day("2026-11-26")))
    );
    let mut keys: Vec<&String> = snap.keys.iter().collect();
    keys.sort();
    assert_eq!(keys, ["chore(docs): no id row", "db-1", "db-5"]);
    // NEGATIVE CONTROL: a second record keeps the first snapshot.
    fs::write(
        dir.join("agent/README.md"),
        format!("## Tasks\n{BOARD}- [ ] fix(x): new <!-- id:db-9 -->\n"),
    )
    .unwrap();
    assert_eq!(
        record(&dir, "demo", (0, 2, 0), day("2026-11-20"), None, &ix).unwrap(),
        None
    );
    assert_eq!(read(&dir, (0, 2, 0)).unwrap().keys.len(), 3);
    let _ = fs::remove_dir_all(&dir);
}

/// A row still waiting at the window's end is no part of its promise, so the cut never holds
/// on it: a time gate past the due day, one it cannot read, and a row behind an open one stay
/// out, in either lane; a gate that opens inside the window and a row behind a closed one go
/// in. With no due day, a gate from the first day on waits (ar-3833).
#[test]
fn a_window_leaves_out_rows_that_wait_past_its_end() {
    let human = "- [ ] fix(h): human waits #urgent #at/2026-11-30/0900 <!-- id:db-66 -->\n\
                     - [ ] fix(h): human now #urgent <!-- id:db-67 -->\n\
                     - [x] fix(ui): crash <!-- id:db-2 done:2026-11-18 -->\n";
    let board =
        "- [ ] chore(a): re-count in a week #urgent #at/2026-11-27/0900 <!-- id:db-60 -->\n\
                     - [ ] fix(a): bad gate #at/9pm <!-- id:db-61 -->\n\
                     - [ ] fix(a): behind an open row #after/db-63 <!-- id:db-62 -->\n\
                     - [ ] fix(a): the open row <!-- id:db-63 -->\n\
                     - [ ] fix(a): gate inside the window #at/2026-11-21/0900 <!-- id:db-64 -->\n\
                     - [ ] fix(a): behind a closed row #after/db-2 <!-- id:db-65 -->\n";
    let keys = |due: Option<&str>| {
        let dir = project("waits", "", human, board);
        let ix = Index::of(&dir, Some((0, 2, 0)));
        record(
            &dir,
            "demo",
            (0, 2, 0),
            day("2026-11-19"),
            due.map(day),
            &ix,
        )
        .unwrap();
        let mut k: Vec<String> = read(&dir, (0, 2, 0)).unwrap().keys.into_iter().collect();
        k.sort();
        let _ = fs::remove_dir_all(&dir);
        k
    };
    // NEGATIVE CONTROL: with no wait filter the floor's three would be db-60, db-61 and db-62,
    // and the human lane's two #urgent rows would both go in.
    assert_eq!(
        keys(Some("2026-11-26")),
        ["db-63", "db-64", "db-65", "db-67"]
    );
    assert_eq!(keys(None), ["db-63", "db-65", "db-67"]);
}

/// A window commits only what fits one cadence of shipped weight: with nothing shipped the
/// budget is 0, so the pinned row plus the board floor's first rows, not every open row.
#[test]
fn a_window_commits_only_what_fits() {
    let board = "- [ ] fix(a): one <!-- id:db-11 -->\n\
                     - [ ] fix(a): two <!-- id:db-12 -->\n\
                     - [ ] fix(a): three <!-- id:db-13 -->\n\
                     - [ ] fix(a): four <!-- id:db-14 -->\n\
                     - [ ] fix(a): five <!-- id:db-15 -->\n\
                     - [ ] fix(a): six <!-- id:db-16 -->\n\
                     - [ ] fix(a): hot #urgent <!-- id:db-17 -->\n";
    let dir = project("fit", "", "", board);
    let ix = Index::of(&dir, Some((0, 2, 0)));
    let n = record(&dir, "demo", (0, 2, 0), day("2026-11-19"), None, &ix).unwrap();
    // NEGATIVE CONTROL: without the fit all 7 open rows were committed.
    assert_eq!(n, Some(4));
    let mut keys: Vec<String> = read(&dir, (0, 2, 0)).unwrap().keys.into_iter().collect();
    keys.sort();
    assert_eq!(keys, ["db-11", "db-12", "db-13", "db-17"]);
    let _ = fs::remove_dir_all(&dir);
}

/// The board pins every `#requested` row, but a window commits only the asks and faults its
/// capacity (here the board floor) holds, ahead of the rest, in sheet order, so a pile of asks
/// never inflates a sprint. A fault (`fix(area):`) takes a slot as an ask does (hc-1703).
#[test]
fn a_window_commits_only_the_requested_and_fault_rows_that_fit() {
    let board = "- [ ] feat(a): plain <!-- id:db-45 -->\n\
                     - [ ] fix(a): fault <!-- id:db-40 -->\n\
                     - [ ] feat(a): one #requested <!-- id:db-41 -->\n\
                     - [ ] feat(a): two #requested <!-- id:db-42 -->\n\
                     - [ ] feat(a): three #requested <!-- id:db-43 -->\n\
                     - [ ] feat(a): four #requested <!-- id:db-44 -->\n\
                     - [ ] feat(a): hot #urgent <!-- id:db-46 -->\n";
    let dir = project("asks", "", "", board);
    let ix = Index::of(&dir, Some((0, 2, 0)));
    let n = record(&dir, "demo", (0, 2, 0), day("2026-11-19"), None, &ix).unwrap();
    // NEGATIVE CONTROL: with the board's pin all four asks and the floor's row were committed;
    // with asks alone ahead, db-43 took the slot the fault db-40 holds.
    assert_eq!(n, Some(4));
    let mut keys: Vec<String> = read(&dir, (0, 2, 0)).unwrap().keys.into_iter().collect();
    keys.sort();
    assert_eq!(keys, ["db-40", "db-41", "db-42", "db-46"]);
    let _ = fs::remove_dir_all(&dir);
}

/// The agent lane fills the window's span of its shipped weight, skipping a row too heavy
/// for what is left; the human lane commits only its pinned rows; a row on both sheets takes
/// one agent slot.
#[test]
fn a_window_spends_the_agent_capacity_and_takes_only_pinned_human_rows() {
    let today = chrono::Local::now().date_naive();
    let human = "- [ ] feat(a): on both sheets #size/l <!-- id:db-21 -->\n\
                     - [ ] feat(h): unpinned <!-- id:db-31 -->\n\
                     - [ ] feat(h): pinned #urgent <!-- id:db-32 -->\n";
    let board = format!(
        "- [ ] fix(a): one #size/l <!-- id:db-21 -->\n\
             - [ ] fix(a): two #size/l <!-- id:db-22 -->\n\
             - [ ] fix(a): three #size/m <!-- id:db-23 -->\n\
             - [ ] fix(a): too heavy #size/l <!-- id:db-24 -->\n\
             - [ ] fix(a): light #size/s <!-- id:db-25 -->\n\
             - [ ] fix(a): no room #size/m <!-- id:db-26 -->\n\
             ### Done\n\
             - [x] fix(z): shipped #size/xl <!-- id:db-29 pr:9 done:{today} -->\n"
    );
    let dir = project("capacity", "", human, &board);
    let due = today + chrono::Duration::days(7);
    // 21 shipped over the last week is 21 for a week: 8 + 8 + 3 + 1, past 24 and 26 that do not fit.
    assert_eq!(capacity(&dir, today, Some(due)), 21);
    let ix = Index::of(&dir, Some((0, 2, 0)));
    let n = record(&dir, "demo", (0, 2, 0), today, Some(due), &ix).unwrap();
    assert_eq!(n, Some(5));
    let mut keys: Vec<String> = read(&dir, (0, 2, 0)).unwrap().keys.into_iter().collect();
    keys.sort();
    assert_eq!(keys, ["db-21", "db-22", "db-23", "db-25", "db-32"]);
    // A one-day window holds a seventh of it, so the board floor decides.
    assert_eq!(capacity(&dir, today, Some(today)), 3);
    let _ = fs::remove_dir_all(&dir);
}

/// A sprint lock replaces the week's snapshot with what fits its minutes: #urgent first,
/// smallest first, a row too heavy for what is left skipped and counted when pinned, a row
/// still waiting left out, and the cut in the head. A lock that fits nothing is refused.
#[test]
fn a_sprint_lock_replaces_the_snapshot_with_what_fits_its_hours() {
    let today = chrono::Local::now().date_naive();
    let tomorrow = today + chrono::Duration::days(1);
    let board = format!(
        "- [ ] fix(a): behind #urgent #size/s #after/db-41 <!-- id:db-46 -->\n\
             - [ ] release(a): the cut #urgent #size/s #at/{tomorrow}/2100 <!-- id:db-47 -->\n\
             - [ ] fix(a): heavy #urgent #size/l <!-- id:db-41 -->\n\
             - [ ] fix(a): small #size/s <!-- id:db-42 -->\n\
             - [ ] fix(a): late #size/m <!-- id:db-43 -->\n\
             - [ ] fix(a): hot #urgent #size/m <!-- id:db-44 -->\n\
             - [ ] fix(a): gate open #urgent #size/s #at/0900 <!-- id:db-48 -->\n\
             ### Done\n\
             - [x] fix(z): shipped #size/xl <!-- id:db-49 pr:9 done:{today} -->\n"
    );
    let human = "- [ ] an idea in free text\n- [ ] fix(h): hot human #urgent <!-- id:db-45 -->\n";
    let dir = project("lock", "", human, &board);
    let ix = Index::of(&dir, Some((0, 2, 0)));
    record(&dir, "demo", (0, 2, 0), today, None, &ix).unwrap();
    // NEGATIVE CONTROL: a window recorded at a cut has no lock moment.
    assert_eq!(read(&dir, (0, 2, 0)).unwrap().locked, None);
    assert_eq!(open(&dir, (0, 2, 0), &ix).unwrap().locked, None);
    let before = read(&dir, (0, 2, 0)).unwrap().keys.len();
    // 21 shipped over the week is 21 per 168 hours: 32 hours hold 4, and 2.4 hours of 21
    // per week is 0.3, which rounds up to 1 with no float error.
    assert_eq!(sprint_capacity(&dir, 32 * 60), 4);
    assert_eq!(sprint_capacity(&dir, 144), 1);
    let now = today.and_hms_opt(12, 0, 0).unwrap();
    let l = lock_sprint(&dir, "demo", (0, 2, 0), now, 32 * 60, &ix).unwrap();
    assert_eq!((l.rows, l.capacity, l.replaced), (2, 4, before));
    // `heavy` (8) is urgent and did not fit.
    assert_eq!(l.pinned_left_out, 1);
    // NEGATIVE CONTROL: in sheet order `heavy` and `behind` came first; with no wait filter
    // `behind` and the cut row spent 2 of the 4. The 09:00 gate opened before the cut. The
    // human lane, even #urgent, takes none.
    let snap = read(&dir, (0, 2, 0)).unwrap();
    assert_eq!(snap.locked, Some(now), "the lock records when it was taken");
    // The stats JSON says a sprint runs: the open window carries the lock moment.
    assert_eq!(
        open(&dir, (0, 2, 0), &ix).unwrap().locked,
        Some(now.format(CUT_FORMAT).to_string())
    );
    let mut keys: Vec<String> = snap.keys.into_iter().collect();
    keys.sort();
    assert_eq!(keys, ["db-44", "db-48"]);
    let cut = now + chrono::Duration::hours(32);
    assert_eq!(snap.cut, Some(cut));
    let note = fs::read_to_string(sprint_path(&dir, (0, 2, 0))).unwrap();
    assert_eq!(note.matches(&format!("## {COMMITTED}")).count(), 1);
    assert!(
        note.contains(&format!("cut={}", cut.format(CUT_FORMAT))),
        "{note}"
    );
    // A zero-minute or over-long sprint is refused, and the snapshot stays.
    assert!(lock_sprint(&dir, "demo", (0, 2, 0), now, 0, &ix).is_err());
    assert!(lock_sprint(&dir, "demo", (0, 2, 0), now, MAX_SPRINT_MINUTES + 1, &ix).is_err());
    assert_eq!(read(&dir, (0, 2, 0)).unwrap().keys.len(), 2);
    let _ = fs::remove_dir_all(&dir);
    // A project that shipped nothing has no capacity: the lock is refused, the week kept.
    let dir = project(
        "lock-empty",
        "",
        "",
        "- [ ] fix(a): x #size/s <!-- id:db-60 -->\n",
    );
    let ix = Index::of(&dir, Some((0, 2, 0)));
    record(&dir, "demo", (0, 2, 0), today, None, &ix).unwrap();
    let before = read(&dir, (0, 2, 0)).unwrap().keys;
    assert!(lock_sprint(&dir, "demo", (0, 2, 0), now, 120, &ix).is_err());
    assert_eq!(read(&dir, (0, 2, 0)).unwrap().keys, before);
    let _ = fs::remove_dir_all(&dir);
}

/// Any project may lock a sprint: a lock runs it as one until its cut, focus or not. `--slots`
/// writes `slots=N` on the head once, a second set replaces it, and the slots a project holds
/// leave out the version being relocked and a sprint past its cut. Slots past the live target are
/// refused.
#[test]
fn a_lock_runs_any_project_as_a_sprint_and_carries_its_slots() {
    let today = chrono::Local::now().date_naive();
    let board = format!(
        "- [ ] fix(a): small #size/s <!-- id:db-70 -->\n\
             ### Done\n\
             - [x] fix(z): shipped #size/xl <!-- id:db-71 pr:9 done:{today} -->\n"
    );
    let dir = project("slots", "", "", &board);
    let v = (0, 2, 0);
    let ix = Index::of(&dir, Some(v));
    let now = today.and_hms_opt(12, 0, 0).unwrap();
    // NEGATIVE CONTROL: a window recorded at a cut is no sprint on a project off focus.
    record(&dir, "demo", v, today, None, &ix).unwrap();
    assert!(!lock_runs(&dir, now));
    assert!(
        set_slots(&dir, (0, 9, 0), 2).is_err(),
        "no window, no slots"
    );
    let l = lock_sprint(&dir, "demo", v, now, 4 * 60, &ix).unwrap();
    assert!(lock_runs(&dir, now), "a lock runs the project as a sprint");
    assert!(!lock_runs(&dir, l.cut), "and stops at its cut");
    // NEGATIVE CONTROL: a lock without --slots has none, and holds none.
    assert_eq!(read(&dir, v).unwrap().slots, None);
    assert_eq!(slots_held(&dir, None, now), 0);
    assert!(set_slots(&dir, v, 0).is_err());
    set_slots(&dir, v, 3).unwrap();
    set_slots(&dir, v, 2).unwrap();
    let snap = read(&dir, v).unwrap();
    assert_eq!(
        (snap.slots, snap.cut, snap.locked),
        (Some(2), Some(l.cut), Some(now))
    );
    let note = fs::read_to_string(sprint_path(&dir, v)).unwrap();
    assert_eq!(note.matches("slots=").count(), 1, "{note}");
    assert_eq!(frame(&dir, v).unwrap().slots, Some(2));
    assert_eq!(slots_held(&dir, None, now), 2);
    assert_eq!(
        slots_held(&dir, Some(v), now),
        0,
        "a relock does not count itself"
    );
    assert_eq!(
        slots_held(&dir, None, l.cut),
        0,
        "a sprint past its cut holds none"
    );
    // A relock rewrites the head: without --slots it has none.
    lock_sprint(&dir, "demo", v, now, 4 * 60, &ix).unwrap();
    assert_eq!(read(&dir, v).unwrap().slots, None);
    assert!(slots_fit(30, 5, 35).is_ok());
    assert!(slots_fit(31, 5, 35).is_err());
    let _ = fs::remove_dir_all(&dir);
}

/// A sprint lock ranks the release's blockers, rows under an epic aimed at the version at any
/// depth, ahead of `#requested`; rows under an untagged epic or one aimed later rank as the rest.
#[test]
fn a_sprint_lock_ranks_the_cut_epics_rows_before_requested() {
    let today = chrono::Local::now().date_naive();
    let human = "- [ ] epic(a): the release's promise #v0.2.0 <!-- id:db-80 -->\n\
                 - [ ] epic(a): spans releases <!-- id:db-81 -->\n\
                 - [ ] epic(a): a later promise #v0.3.0 <!-- id:db-82 -->\n\
                 - [x] epic(a): a dropped promise #v0.2.0 <!-- id:db-90 dropped: out of scope -->\n";
    let board = format!(
        "- [ ] fix(a): asked for #requested #size/s <!-- id:db-83 -->\n\
             - [ ] fix(a): under the untagged epic #size/s #of/db-81 <!-- id:db-87 -->\n\
             - [ ] fix(a): under the later epic #size/s #of/db-82 <!-- id:db-88 -->\n\
             - [ ] fix(a): owed to the cut #size/s #of/db-80 <!-- id:db-84 -->\n\
             - [ ] fix(a): story owed to the cut #of/db-80 <!-- id:db-85 -->\n\
             - [ ] fix(a): subtask owed to the cut #size/s #of/db-85 <!-- id:db-86 -->\n\
             - [ ] fix(a): left under the dropped epic #size/s #of/db-90 <!-- id:db-91 -->\n\
             ### Done\n\
             - [x] fix(z): shipped #size/xl <!-- id:db-89 pr:9 done:{today} -->\n"
    );
    let dir = project("lock-blockers", "", human, &board);
    let ix = Index::of(&dir, Some((0, 2, 0)));
    let row = |id: &str| board.lines().find(|l| l.contains(id)).unwrap().to_string();
    assert!(
        ix.blocks_release(&row("db-86"), (0, 2, 0)),
        "a subtask under a story under the epic"
    );
    // NEGATIVE CONTROL: an untagged epic is due by no cut, a later one only by its own, and a
    // dropped one by none.
    assert!(!ix.blocks_release(&row("db-91"), (0, 2, 0)));
    assert!(!ix.blocks_release(&row("db-87"), (0, 2, 0)));
    assert!(!ix.blocks_release(&row("db-88"), (0, 2, 0)));
    assert!(ix.blocks_release(&row("db-88"), (0, 3, 0)));
    // 21 shipped over the week: 16 hours hold 2.
    assert_eq!(sprint_capacity(&dir, 16 * 60), 2);
    let now = today.and_hms_opt(12, 0, 0).unwrap();
    let l = lock_sprint(&dir, "demo", (0, 2, 0), now, 16 * 60, &ix).unwrap();
    assert_eq!(l.rows, 2);
    // NEGATIVE CONTROL: ranked as before, `asked for` (#requested) took the first slot.
    let mut keys: Vec<String> = read(&dir, (0, 2, 0)).unwrap().keys.into_iter().collect();
    keys.sort();
    assert_eq!(keys, ["db-84", "db-86"]);
    let _ = fs::remove_dir_all(&dir);
}

/// The next version's sprint queues behind the open one: only rows tagged for it, starting at
/// the open window's cut, a row waiting on one the open window committed not waiting. It is
/// refused with no open window, and a roll opens it as it was locked.
#[test]
fn a_queued_sprint_starts_at_the_open_cut_and_opens_on_the_roll() {
    let today = chrono::Local::now().date_naive();
    let board = format!(
            "- [ ] fix(a): open one #size/s <!-- id:db-70 -->\n\
             - [ ] fix(a): next one #size/s #v0.2.1 <!-- id:db-71 -->\n\
             - [ ] fix(a): next behind the open window #size/s #v0.2.1 #after/db-70 <!-- id:db-72 -->\n\
             - [ ] fix(a): next behind an uncommitted row #size/s #v0.2.1 #after/db-75 <!-- id:db-73 -->\n\
             - [ ] fix(a): much later #size/s #v0.3.0 <!-- id:db-74 -->\n\
             - [ ] fix(a): too heavy for the open sprint #size/xl <!-- id:db-75 -->\n\
             - [ ] fix(a): hot #size/s #interrupt <!-- id:db-76 -->\n\
             ### Done\n\
             - [x] fix(z): shipped #size/xl <!-- id:db-79 pr:9 done:{today} -->\n"
        );
    let dir = project("queue", "", "", &board);
    let (open, next) = ((0, 2, 0), (0, 2, 1));
    let now = today.and_hms_opt(12, 0, 0).unwrap();
    // NEGATIVE CONTROL: nothing to queue behind before the open window is locked.
    assert!(queue_sprint(&dir, "demo", open, None, now, 24 * 60).is_err());
    let o = lock_sprint(
        &dir,
        "demo",
        open,
        now,
        32 * 60,
        &Index::of(&dir, Some(open)),
    )
    .unwrap();
    let q = queue_sprint(&dir, "demo", open, None, now, 24 * 60).unwrap();
    assert_eq!((q.version, q.start), (next, o.cut));
    assert_eq!(q.cut, o.cut + chrono::Duration::hours(24));
    let snap = read(&dir, next).unwrap();
    assert_eq!(
        (snap.start, snap.locked, snap.cut),
        (Some(o.cut), Some(now), Some(q.cut))
    );
    assert_eq!(snap.opened, o.cut.date());
    // Only #v0.2.1 rows, and db-73 still waits on db-75, which the open sprint left out.
    let mut keys: Vec<String> = snap.keys.into_iter().collect();
    keys.sort();
    assert_eq!(keys, ["db-71", "db-72"]);
    // The open window's interrupt is not the queued window's.
    let ids: Vec<String> = tasks(&dir, next)
        .unwrap()
        .into_iter()
        .filter_map(|t| t.id)
        .collect();
    assert_eq!(ids, ["db-71", "db-72"]);
    let f = frame(&dir, next).unwrap();
    assert!(f.queued && f.carried.is_none());
    assert!(!frame(&dir, open).unwrap().queued);
    let s = sprint_of(&tasks(&dir, next).unwrap());
    let line = sprint_line("demo", "v0.2.1", s, (&f, None), today);
    let from = o.cut.format("%H:%M").to_string();
    assert!(
        line.contains(", queued from ") && line.ends_with(&from),
        "{line}"
    );
    // The roll: the sheet opens v0.2.1, and the cut's record keeps the queued snapshot.
    let sheet = fs::read_to_string(dir.join("README.md")).unwrap();
    fs::write(dir.join("README.md"), sheet.replace("v0.2.0", "v0.2.1")).unwrap();
    assert!(!is_queued(&dir, next));
    assert_eq!(
        record(
            &dir,
            "demo",
            next,
            today,
            None,
            &Index::of(&dir, Some(next))
        )
        .unwrap(),
        None
    );
    let f = frame(&dir, next).unwrap();
    assert!(!f.queued);
    assert_eq!((f.start, f.cut), (Some(o.cut), Some(q.cut)));
    // NEGATIVE CONTROL: a roll on time keeps the locked cut.
    assert_eq!(open_queued(&dir, next, o.cut).unwrap(), Some(q.cut));
    // A roll 36 hours late keeps the 24-hour length: start and cut move to the roll.
    let late = o.cut + chrono::Duration::hours(36);
    let moved = late + chrono::Duration::hours(24);
    assert_eq!(open_queued(&dir, next, late).unwrap(), Some(moved));
    let snap = read(&dir, next).unwrap();
    assert_eq!(
        (snap.start, snap.cut, snap.due),
        (Some(late), Some(moved), Some(moved.date()))
    );
    assert_eq!(snap.keys.len(), 2);
    // An open window with no start= is not a queued one.
    assert_eq!(open_queued(&dir, open, late).unwrap(), None);
    let _ = fs::remove_dir_all(&dir);
}

/// Sprints chain: each `--queue` locks the patch after the last one queued, starting at that
/// one's cut; a named version relocks it in place; a version past the chain's end is refused;
/// a row waiting on one an earlier window committed is not waiting.
#[test]
fn queued_sprints_chain_one_behind_another() {
    let today = chrono::Local::now().date_naive();
    let board = format!(
        "- [ ] fix(a): open one #size/s <!-- id:dc-80 -->\n\
             - [ ] fix(a): second #size/s #v0.2.1 <!-- id:dc-81 -->\n\
             - [ ] fix(a): third #size/s #v0.2.2 <!-- id:dc-82 -->\n\
             - [ ] fix(a): third behind the second #size/s #v0.2.2 #after/dc-81 <!-- id:dc-83 -->\n\
             ### Done\n\
             - [x] fix(z): shipped #size/xl <!-- id:dc-89 pr:9 done:{today} -->\n"
    );
    let dir = project("chain", "", "", &board);
    let (open, second, third) = ((0, 2, 0), (0, 2, 1), (0, 2, 2));
    let now = today.and_hms_opt(12, 0, 0).unwrap();
    let o = lock_sprint(
        &dir,
        "demo",
        open,
        now,
        32 * 60,
        &Index::of(&dir, Some(open)),
    )
    .unwrap();
    // NEGATIVE CONTROL: the third cannot queue before the second exists.
    assert!(queue_sprint(&dir, "demo", open, Some(third), now, 24 * 60).is_err());
    let q2 = queue_sprint(&dir, "demo", open, None, now, 24 * 60).unwrap();
    assert_eq!((q2.version, q2.start), (second, o.cut));
    let q3 = queue_sprint(&dir, "demo", open, None, now, 24 * 60).unwrap();
    assert_eq!((q3.version, q3.start), (third, q2.cut));
    assert_eq!(q3.cut, q2.cut + chrono::Duration::hours(24));
    assert_eq!(queued_chain(&dir, open), [second, third]);
    // dc-83 waits on dc-81, which the second window committed, so it is in.
    let mut keys: Vec<String> = read(&dir, third).unwrap().keys.into_iter().collect();
    keys.sort();
    assert_eq!(keys, ["dc-82", "dc-83"]);
    assert!(frame(&dir, third).unwrap().queued);
    // A named version relocks that sprint in place; the chain keeps both.
    let r2 = queue_sprint(&dir, "demo", open, Some(second), now, 20 * 60).unwrap();
    assert_eq!((r2.version, r2.start, r2.replaced), (second, o.cut, 1));
    assert_eq!(queued_chain(&dir, open), [second, third]);
    // The third moves up to the second's new cut, keeping its 24h and its rows.
    let s3 = read(&dir, third).unwrap();
    assert_eq!(
        (s3.start, s3.cut),
        (Some(r2.cut), Some(r2.cut + chrono::Duration::hours(24)))
    );
    assert_eq!(s3.keys.len(), 2);
    // Refused: the open version itself, one past the chain's end, and a patch-0 version.
    assert!(queue_sprint(&dir, "demo", open, Some(open), now, 60).is_err());
    assert!(queue_sprint(&dir, "demo", open, Some((0, 2, 5)), now, 60).is_err());
    let e = queue_sprint(&dir, "demo", open, Some((0, 3, 0)), now, 60).unwrap_err();
    assert!(e.to_string().contains("chain by patch"), "{e}");
    let _ = fs::remove_dir_all(&dir);
}

/// A Target day for the open version brings the due day forward; one for another version, or
/// a later one, does not.
#[test]
fn a_target_for_the_open_version_brings_its_due_day_forward() {
    let cut = day("2026-11-18");
    assert_eq!(
        due_on(Some(cut), 7, (0, 5, 3), None),
        Some(day("2026-11-25"))
    );
    assert_eq!(
        due_on(
            Some(cut),
            7,
            (0, 5, 3),
            Some(((0, 5, 3), day("2026-11-19")))
        ),
        Some(day("2026-11-19"))
    );
    assert_eq!(
        due_on(
            Some(cut),
            7,
            (0, 5, 3),
            Some(((0, 5, 4), day("2026-11-19")))
        ),
        Some(day("2026-11-25"))
    );
    assert_eq!(
        due_on(
            Some(cut),
            7,
            (0, 5, 3),
            Some(((0, 5, 3), day("2026-12-01")))
        ),
        Some(day("2026-11-25"))
    );
    assert_eq!(
        due_on(None, 7, (0, 5, 3), Some(((0, 5, 3), day("2026-11-19")))),
        Some(day("2026-11-19"))
    );
}

/// A bullet added under the snapshot is not committed, a committed row deferred to a later
/// version is carried (and weighed), and an id-less row tagged `#interrupt` by hand keeps its
/// identity.
#[test]
fn a_snapshot_reads_only_its_rows_and_follows_a_row_that_moved() {
    let dir = project("moved", "", HUMAN, BOARD);
    let ix = Index::of(&dir, Some((0, 2, 0)));
    record(&dir, "demo", (0, 2, 0), day("2026-11-19"), None, &ix).unwrap();
    let note = sprint_path(&dir, (0, 2, 0));
    let body = fs::read_to_string(&note).unwrap();
    fs::write(&note, format!("{body}- a note someone added later\n")).unwrap();
    let snap = read(&dir, (0, 2, 0)).unwrap();
    assert_eq!(snap.keys.len(), 3, "{:?}", snap.keys);
    fs::write(
            dir.join("README.md"),
            "# demo\nVersion: v0.2.0\n\n## Tasks\n- [ ] feat(ui): menu #v0.3.0 #size/m <!-- id:db-1 -->\n",
        )
        .unwrap();
    fs::write(
        dir.join("agent/README.md"),
        "## Tasks\n- [x] fix(ci): flaky <!-- id:db-5 done:2026-11-20 -->\n\
             - [ ] chore(docs): no id row #interrupt\n\
             - [ ] feat(ui): menu #v0.3.0 #size/m <!-- id:db-1 -->\n",
    )
    .unwrap();
    let t = tally(&snap, &rows_of(&dir, (0, 2, 0), &ix));
    assert_eq!(
        t,
        Tally {
            committed: 3,
            delivered: 1,
            open: 2,
            // The carried row weighs its size once, though both lanes list it; the unsized 1.
            open_weight: projects::size_weight("#size/m") + 1,
            dropped: 0,
            interrupted: 0
        }
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Delivered, carried, dropped and interrupted are counted against the snapshot, by id or
/// by text for a row with none.
#[test]
fn a_tally_counts_against_the_snapshot() {
    let dir = project("tally", "", HUMAN, BOARD);
    let ix = Index::of(&dir, Some((0, 2, 0)));
    record(
        &dir,
        "demo",
        (0, 2, 0),
        day("2026-11-19"),
        Some(day("2026-11-26")),
        &ix,
    )
    .unwrap();
    // db-1 ships, db-5 is dropped, the no-id row stays open, two interrupts come in (one
    // closed), and an untagged add is not counted as anything.
    fs::write(
        dir.join("README.md"),
        "# demo\nVersion: v0.2.0\n\n## Tasks\n\
             - [x] feat(ui): menu <!-- id:db-1 done:2026-11-20 -->\n\
             - [x] fix(ui): hotfix #interrupt <!-- id:db-7 done:2026-11-21 -->\n",
    )
    .unwrap();
    fs::write(
        dir.join("agent/README.md"),
        "## Tasks\n\
             - [x] fix(ci): flaky <!-- id:db-5 dropped: dup -->\n\
             - [ ] chore(docs): no id row #high\n\
             - [ ] fix(red): main red #interrupt <!-- id:db-8 -->\n\
             - [ ] feat(x): slipped in <!-- id:db-9 -->\n",
    )
    .unwrap();
    let snap = read(&dir, (0, 2, 0)).unwrap();
    let t = tally(&snap, &rows_of(&dir, (0, 2, 0), &ix));
    assert_eq!(
        t,
        Tally {
            committed: 3,
            delivered: 1,
            open: 1,
            open_weight: 1,
            dropped: 1,
            interrupted: 2
        }
    );
    let line = cut_line(
        &snap,
        &t,
        day("2026-11-28"),
        Some(((0, 2, 0), day("2026-11-27"))),
    );
    assert_eq!(
            line,
            "committed 3, delivered 1, carried 1, dropped 1, interrupted 2; opened 2026-11-19, \
             due 2026-11-26, cut 2026-11-28 (late by 2 days); target v0.2.0 2026-11-27 missed by 1 day"
        );
    let on_time = cut_line(&snap, &t, day("2026-11-26"), None);
    assert!(on_time.ends_with("cut 2026-11-26 (on time)"), "{on_time}");
    let shipped_little = Tally {
        committed: 71,
        delivered: 1,
        open: 70,
        ..Tally::default()
    };
    let early = Some(((0, 2, 0), day("2026-11-27")));
    let little = cut_line(&snap, &shipped_little, day("2026-11-26"), early);
    assert!(
        little.ends_with("target v0.2.0 2026-11-27 not shipped"),
        "{little}"
    );
    let none = Tally {
        committed: 3,
        open: 3,
        ..Tally::default()
    };
    let late = cut_line(&snap, &none, day("2026-11-29"), early);
    assert!(late.ends_with("not shipped, missed by 2 days"), "{late}");
    // Negative control: an empty window promised nothing, so only the day is scored.
    let empty = cut_line(&snap, &Tally::default(), day("2026-11-26"), early);
    assert!(empty.ends_with("2026-11-27 met"), "{empty}");
    let most = Tally {
        committed: 4,
        delivered: 3,
        open: 1,
        ..Tally::default()
    };
    let met = cut_line(&snap, &most, day("2026-11-26"), early);
    assert!(met.ends_with("target v0.2.0 2026-11-27 met"), "{met}");
    let _ = fs::remove_dir_all(&dir);
}

/// A sprint page lists every committed row and every interrupt with its outcome, and the
/// committed outcomes sum to the Score line the cut froze. A version with no sprint file is
/// an error, not an empty page.
#[test]
fn a_sprint_page_outcomes_sum_to_its_score() {
    let dir = project("page", "", HUMAN, BOARD);
    let v = (0, 2, 0);
    let ix = Index::of(&dir, Some(v));
    record(
        &dir,
        "demo",
        v,
        day("2026-11-19"),
        Some(day("2026-11-26")),
        &ix,
    )
    .unwrap();
    fs::write(
        dir.join("README.md"),
        "# demo\nVersion: v0.2.0\n\n## Tasks\n\
             - [x] feat(ui): menu #pts/5 <!-- id:db-1 done:2026-11-20 -->\n\
             - [x] fix(ui): hotfix #interrupt <!-- id:db-7 done:2026-11-21 -->\n",
    )
    .unwrap();
    fs::write(
        dir.join("agent/README.md"),
        "## Tasks\n\
             - [x] fix(ci): flaky <!-- id:db-5 dropped: dup -->\n\
             - [ ] chore(docs): no id row #high\n\
             - [ ] fix(red): main red #interrupt <!-- id:db-8 -->\n",
    )
    .unwrap();
    let open = page(&dir, v).unwrap();
    assert_eq!((open.state, open.score.is_none()), ("open", true));
    let line = score(&dir, v, &ix, day("2026-11-28"), None).unwrap();
    write_score(&dir, v, &line).unwrap();
    let p = page(&dir, v).unwrap();
    assert_eq!(p.state, "closed");
    let n = |o: Outcome, interrupt: bool| {
        p.rows
            .iter()
            .filter(|r| r.outcome == o && r.interrupt == interrupt)
            .count()
    };
    let score = p.score.as_ref().unwrap();
    assert_eq!(
        (
            n(Outcome::Delivered, false),
            n(Outcome::Carried, false),
            n(Outcome::Dropped, false),
            p.rows.iter().filter(|r| r.interrupt).count()
        ),
        (
            score.delivered,
            score.carried,
            score.dropped,
            score.interrupted
        ),
        "{p:?}"
    );
    assert_eq!(p.rows.len(), score.committed + score.interrupted);
    let menu = p
        .rows
        .iter()
        .find(|r| r.id.as_deref() == Some("db-1"))
        .unwrap();
    assert_eq!(
        (
            menu.kind.as_deref(),
            menu.area.as_deref(),
            menu.title.as_str(),
            menu.pts
        ),
        (Some("feat"), Some("ui"), "menu", 5)
    );
    // NEGATIVE CONTROL: a version never recorded is an error, not an empty list.
    let err = page(&dir, (0, 2, 1)).unwrap_err().to_string();
    assert!(err.contains("no sprint file for v0.2.1"), "{err}");
    let _ = fs::remove_dir_all(&dir);
}

/// The Sprint count: closing a committed row lowers `open`, an interrupt raises both, and an
/// add outside the window (or no window at all) changes nothing.
#[test]
fn the_sprint_falls_on_a_close_and_rises_only_on_an_interrupt() {
    let dir = project("sprint", "", HUMAN, BOARD);
    assert_eq!(sprint(&dir, (0, 2, 0)), None, "no window, no sprint");
    let ix = Index::of(&dir, Some((0, 2, 0)));
    record(&dir, "demo", (0, 2, 0), day("2026-11-19"), None, &ix).unwrap();
    let at = |board: &str| {
        fs::write(dir.join("agent/README.md"), format!("## Tasks\n{board}")).unwrap();
        let s = sprint(&dir, (0, 2, 0)).unwrap();
        (s.open, s.committed)
    };
    assert_eq!(at(BOARD), (3, 3));
    assert_eq!(
        at("- [x] fix(ci): flaky <!-- id:db-5 done:2026-11-20 -->\n\
                - [ ] chore(docs): no id row\n"),
        (2, 3),
        "a close lowers open"
    );
    // NEGATIVE CONTROL: a plain add is outside the window.
    assert_eq!(
        at(&format!(
            "{BOARD}- [ ] feat(x): slipped in <!-- id:db-9 -->\n"
        )),
        (3, 3)
    );
    assert_eq!(
        at(&format!(
            "{BOARD}- [ ] fix(red): main red #interrupt <!-- id:db-8 -->\n"
        )),
        (4, 4),
        "an interrupt enters the window"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A window's tasks are its snapshot rows in order, each as its live row stands (done,
/// doing, deferred, gone), then the interrupts that entered; the Sprint count is theirs.
#[test]
fn a_window_lists_its_tasks_as_they_stand() {
    let dir = project("tasks", "", HUMAN, BOARD);
    let ix = Index::of(&dir, Some((0, 2, 0)));
    record(&dir, "demo", (0, 2, 0), day("2026-11-19"), None, &ix).unwrap();
    fs::write(
            dir.join("agent/README.md"),
            "## Tasks\n- [x] fix(ci): flaky #size/m <!-- id:db-5 done:2026-11-19 pr:Owner/tools#7 commit:24d818eb99fc -->\n\
             - [/] chore(docs): no id row\n\
             - [ ] fix(red): main red #interrupt <!-- id:db-8 -->\n\
             - [ ] feat(x): slipped in <!-- id:db-9 -->\n",
        )
        .unwrap();
    fs::write(
            dir.join("README.md"),
            "# demo\nVersion: v0.2.0 #alpha\n\n## Tasks\n- [ ] feat(ui): menu #urgent #v0.3.0 <!-- id:db-1 -->\n",
        )
        .unwrap();
    let ts = tasks(&dir, (0, 2, 0)).unwrap();
    let got: Vec<(Option<&str>, &str, bool)> = ts
        .iter()
        .map(|t| (t.id.as_deref(), t.state, t.interrupt))
        .collect();
    assert_eq!(
        got,
        [
            (Some("db-1"), "deferred", false),
            (Some("db-5"), "done", false),
            (None, "doing", false),
            (Some("db-8"), "open", true),
        ]
    );
    assert_eq!(ts[1].weight, projects::size_weight("#size/m"));
    assert_eq!(ts[3].text, "fix(red): main red");
    // A tagged row reads its tag; an untagged one the board's default.
    assert_eq!((ts[0].priority, ts[1].priority), ("urgent", "normal"));
    // A closed row carries its merge commit; a row with none carries none.
    assert_eq!(
        (ts[1].commit.as_deref(), ts[3].commit.as_deref()),
        (Some("24d818eb99fc"), None)
    );
    // It carries the repo its PR names, so release-cut skips another repo's commit.
    assert_eq!(
        (ts[1].pr_repo.as_deref(), ts[3].pr_repo.as_deref()),
        (Some("Owner/tools"), None)
    );
    // NEGATIVE CONTROL: the plain add `db-9` is not in the window, and the count agrees
    // with the list.
    assert_eq!(
        sprint(&dir, (0, 2, 0)),
        Some(Sprint {
            open: 2,
            committed: 4
        })
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A row the window left out because it waited is the open version's still: once its wait
/// clears it lists as uncommitted, with no relock, beside every other unstarted agent row of
/// the version the window does not hold. The score stays the snapshot's.
#[test]
fn a_row_left_out_of_the_window_moves_with_it_uncommitted() {
    let human = "- [ ] fix(h): human row <!-- id:db-70 -->\n";
    let board = "- [ ] fix(a): the open row <!-- id:db-71 -->\n\
                     - [ ] fix(a): behind it #after/db-71 <!-- id:db-72 -->\n";
    let dir = project("uncommitted", "#prio/focus", human, board);
    let v = (0, 2, 0);
    let ix = Index::of(&dir, Some(v));
    record(
        &dir,
        "demo",
        v,
        day("2026-11-19"),
        Some(day("2026-11-26")),
        &ix,
    )
    .unwrap();
    let rest = open_window(&dir, v).unwrap().uncommitted;
    // The wait kept db-72 out of the snapshot; it is the version's row all the same.
    assert_eq!(rest, ["db-72"]);
    fs::write(
        dir.join("agent/README.md"),
        "## Tasks\n- [x] fix(a): the open row <!-- id:db-71 done:2026-11-20 -->\n\
             - [ ] fix(a): behind it #after/db-71 <!-- id:db-72 -->\n\
             - [/] fix(a): started <!-- id:db-73 -->\n\
             - [ ] fix(a): aimed later #v0.3.0 <!-- id:db-75 -->\n\
             - [ ] fix(a): a plain add <!-- id:db-76 -->\n\
             - [ ] fix(a): no id\n",
    )
    .unwrap();
    let w = open_window(&dir, v).unwrap();
    let (ts, rest) = (w.tasks, w.uncommitted);
    // NEGATIVE CONTROL: a started, later or human-lane row is not listed, nor one
    // the window holds.
    assert_eq!(rest, ["db-72", "db-76"]);
    assert_eq!(
        sprint_of(&ts),
        Sprint {
            open: 0,
            committed: 1
        }
    );
    let _ = fs::remove_dir_all(&dir);
}

/// In a frozen focus window an add goes to the next window unless it is an interrupt; a
/// project that is not focus, or has no snapshot, routes nothing.
#[test]
fn a_frozen_window_sends_adds_to_the_next_one() {
    let dir = project("route", "#prio/focus", HUMAN, BOARD);
    let cur = Some((0, 2, 0));
    let row = "- [ ] fix(ui): new bug #high #c1119 <!-- id:db-10 -->";
    // NEGATIVE CONTROL: no snapshot yet, so the window is open to every add.
    assert_eq!(route(frozen_window(&dir, cur), row, false), Route::Open);
    let ix = Index::of(&dir, cur);
    record(&dir, "demo", (0, 2, 0), day("2026-11-19"), None, &ix).unwrap();
    let next = route(frozen_window(&dir, cur), row, false);
    assert_eq!(next, Route::Next((0, 2, 1)));
    assert!(
        apply(row, &next).contains("#v0.2.1"),
        "{}",
        apply(row, &next)
    );
    assert_eq!(
        apply(row, &Route::Interrupt),
        "- [ ] fix(ui): new bug #high #c1119 #interrupt <!-- id:db-10 -->"
    );
    let urgent = "- [ ] fix(ui): main red #urgent";
    assert_eq!(
        route(frozen_window(&dir, cur), urgent, false),
        Route::Interrupt
    );
    let tagged = "- [ ] fix(ui): red #interrupt";
    assert_eq!(
        route(frozen_window(&dir, cur), tagged, false),
        Route::Interrupt
    );
    // A row aimed later and an epic keep their place; one aimed at the open version by
    // hand goes in as an interrupt.
    assert_eq!(
        route(frozen_window(&dir, cur), "- [ ] feat(ui): x #v0.4.0", false,),
        Route::Open
    );
    assert_eq!(
        route(frozen_window(&dir, cur), "- [ ] feat(ui): x #v0.2.0", false,),
        Route::Interrupt
    );
    assert_eq!(
        route(frozen_window(&dir, cur), "- [ ] epic(ui): big", false,),
        Route::Open
    );
    // NEGATIVE CONTROL: the same snapshot on a project that is not focus routes nothing.
    let readme = fs::read_to_string(dir.join("README.md")).unwrap();
    fs::write(dir.join("README.md"), readme.replace(" #prio/focus", "")).unwrap();
    assert_eq!(route(frozen_window(&dir, cur), row, false), Route::Open);
    let _ = fs::remove_dir_all(&dir);
}

/// In a frozen window an urgent add that still waits at the window's end goes to the next
/// window, even from a person, since a wait would only carry it at the cut; one whose gate opens
/// inside the window, or aimed at the open version by hand, still goes in (ar-3833).
#[test]
fn an_urgent_add_that_waits_past_the_window_goes_to_the_next_one() {
    let dir = project("gated", "#prio/focus", HUMAN, BOARD);
    let cur = Some((0, 2, 0));
    let today = chrono::Local::now().date_naive();
    let due = today + chrono::Duration::days(7);
    record(
        &dir,
        "demo",
        (0, 2, 0),
        today,
        Some(due),
        &Index::of(&dir, cur),
    )
    .unwrap();
    let gate = |days| {
        format!(
            "- [ ] chore(a): re-count #urgent #at/{}/0900",
            today + chrono::Duration::days(days)
        )
    };
    let rows = vec![
        gate(30),
        gate(1),
        "- [ ] fix(a): after the flaky one #urgent #after/db-5".to_string(),
        format!("{} #v0.2.0", gate(30)),
        format!("{} #interrupt", gate(30)),
    ];
    let out = admit(&dir, cur, rows);
    // Sent on, a row is neither urgent nor an interrupt, which `holds` would keep here.
    let next = |l: &str| {
        l.contains("#v0.2.1")
            && l.contains("#high")
            && !l.contains("#urgent")
            && !l.contains("#interrupt")
    };
    assert!(next(&out[0]), "{}", out[0]);
    // NEGATIVE CONTROL: the same row with a gate that opens before the due day goes in.
    assert!(
        out[1].contains("#interrupt") && out[1].contains("#urgent"),
        "{}",
        out[1]
    );
    assert!(next(&out[2]), "{}", out[2]);
    assert!(out[3].contains("#interrupt"), "{}", out[3]);
    assert!(next(&out[4]), "{}", out[4]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_sprint_line_reads_project_version_count_cut_build_and_carried() {
    let frame = |due: Option<&str>, carried| Frame {
        opened: day("2026-11-12"),
        due: due.map(day),
        locked: None,
        cut: None,
        start: None,
        slots: None,
        queued: false,
        carried,
    };
    let s = Sprint {
        open: 14,
        committed: 20,
    };
    let cut = |at: &str, build| {
        Some(Cut {
            at: day(&at[..10]).and_hms_opt(14, 0, 0).unwrap(),
            build,
        })
    };
    let today = day("2026-11-19");
    let line =
        |due, carried, c| sprint_line("games", "v0.5.4", s, (&frame(due, carried), c), today);
    assert_eq!(
        line(Some("2026-11-19"), Some(12), cut("2026-11-19", Build::Held)),
        "games v0.5.4 6/20 cut Thu 14:00 build held, carried 12"
    );
    assert_eq!(
        line(Some("2026-11-19"), None, None),
        "games v0.5.4 6/20 cut Thu build -",
        "no cut row: the due day, no build, no carried before a scored cut"
    );
    assert_eq!(
        line(Some("2026-11-13"), None, None),
        "games v0.5.4 6/20 cut 11-13 build -",
        "a day already past is a date, never a weekday that reads as upcoming"
    );
    assert_eq!(
        line(None, Some(0), cut("2026-12-15", Build::Building)),
        "games v0.5.4 6/20 cut 12-15 14:00 build building, carried 0"
    );
    assert_eq!(line(None, None, None), "games v0.5.4 6/20 cut - build -");
}

#[test]
fn carried_reads_the_cut_line_it_was_written_in() {
    let line = cut_line(
        &Snapshot {
            opened: day("2026-11-12"),
            due: Some(day("2026-11-19")),
            cut: None,
            locked: None,
            start: None,
            slots: None,
            keys: HashSet::new(),
            rows: Vec::new(),
        },
        &Tally {
            committed: 20,
            delivered: 8,
            open: 12,
            open_weight: 12,
            dropped: 0,
            interrupted: 1,
        },
        day("2026-11-19"),
        None,
    );
    assert_eq!(count_of(&line, "carried"), Some(12));
    assert_eq!(count_of("no such field", "carried"), None);
}

/// A lock writes `sprints/<v>.md` and leaves the agent note without a window; a cut's score
/// joins it as `## Score`, and `history` lists it. A version with no file has no row.
#[test]
fn a_lock_writes_the_sprint_file_and_a_score_joins_it() {
    let dir = project("file", "", HUMAN, BOARD);
    let ix = Index::of(&dir, Some((0, 2, 0)));
    record(
        &dir,
        "demo",
        (0, 2, 0),
        day("2026-11-19"),
        Some(day("2026-11-20")),
        &ix,
    )
    .unwrap();
    let file = fs::read_to_string(sprint_path(&dir, (0, 2, 0))).unwrap();
    assert!(file.starts_with("# demo v0.2.0 sprint"), "{file}");
    assert!(
        file.contains("## Committed") && file.contains("opened=2026-11-19"),
        "{file}"
    );
    assert!(!projects::agent_note_path(&dir, "v0.2.0").exists());
    // A running window is not a past sprint.
    assert!(history(&dir).is_empty());
    let line = score(&dir, (0, 2, 0), &ix, day("2026-11-21"), None).unwrap();
    write_score(&dir, (0, 2, 0), &line).unwrap();
    write_score(&dir, (0, 2, 0), &line).unwrap();
    let file = fs::read_to_string(sprint_path(&dir, (0, 2, 0))).unwrap();
    assert_eq!(file.matches("## Score").count(), 1, "{file}");
    assert!(
        read(&dir, (0, 2, 0)).is_some(),
        "the score keeps the snapshot"
    );
    let h = history(&dir);
    assert_eq!(h.len(), 1);
    assert_eq!(
        (
            h[0].version.as_str(),
            h[0].committed,
            h[0].delivered,
            h[0].carried
        ),
        ("v0.2.0", 3, 0, 3)
    );
    assert_eq!(h[0].timing.as_deref(), Some("late by 1 day"));
    assert_eq!(h[0].cut.as_deref(), Some("2026-11-21"));
    assert_eq!(last(&dir).unwrap().line, line);
    // NEGATIVE CONTROL: a version never recorded has no file, no score and no row.
    assert!(score(&dir, (0, 2, 1), &ix, day("2026-11-21"), None).is_none());
    assert!(!sprint_path(&dir, (0, 2, 1)).exists());
}

/// Past windows come oldest cut first, whatever their numbers.
#[test]
fn history_orders_by_cut_day_then_version() {
    let dir = project("hist", "", HUMAN, BOARD);
    for (v, cut) in [
        ("v0.2.0", "2026-11-12"),
        ("v0.1.0", "2026-11-19"),
        ("v0.3.0", "2026-11-12"),
    ] {
        let line = format!(
                "committed 4, delivered 3, carried 1, dropped 0, interrupted 2; opened 2026-11-05, due 2026-11-12, cut {cut} (on time)"
            );
        let ver = projects::parse_version(v).unwrap();
        write_score(&dir, ver, &line).unwrap();
    }
    let order: Vec<String> = history(&dir).into_iter().map(|p| p.version).collect();
    assert_eq!(order, ["v0.2.0", "v0.3.0", "v0.1.0"]);
    assert_eq!(last(&dir).unwrap().version, "v0.1.0");
    assert_eq!(history(&dir)[0].interrupted, 2);
}

/// Migration moves a `## Committed` and a `## Window` into the sprint file, keeps the frozen
/// note's other lines, and a second run changes nothing.
#[test]
fn migration_moves_committed_and_window_and_is_idempotent() {
    let dir = project("mig", "", HUMAN, BOARD);
    fs::create_dir_all(dir.join("agent/versions")).unwrap();
    fs::create_dir_all(dir.join("versions")).unwrap();
    let committed = "## Committed\n<!-- window: opened=2026-11-05 due=2026-11-12 -->\n- a row <!-- id:db-5 -->\n<!-- /window -->\n";
    fs::write(
        dir.join("agent/versions/v0.1.0.md"),
        format!("# demo v0.1.0 - agent notes\n\n## Notes\nkept\n\n{committed}"),
    )
    .unwrap();
    let score_line = "committed 1, delivered 1, carried 0, dropped 0, interrupted 0; opened 2026-11-05, due 2026-11-12, cut 2026-11-12 (on time)";
    fs::write(
        dir.join("versions/v0.1.0.md"),
        format!("# demo\n- [x] done\n\n## Window\n{score_line}\n\n<!-- rolled: 1 -->\n"),
    )
    .unwrap();
    let m = migrate_sprints(&dir).unwrap();
    assert_eq!((m.committed, m.scores), (1, 1));
    let agent = fs::read_to_string(dir.join("agent/versions/v0.1.0.md")).unwrap();
    assert!(
        agent.contains("kept") && !agent.contains("Committed"),
        "{agent}"
    );
    let frozen = fs::read_to_string(dir.join("versions/v0.1.0.md")).unwrap();
    assert!(
        frozen.contains("Sprint: [v0.1.0](../sprints/v0.1.0.md)") && !frozen.contains("## Window"),
        "{frozen}"
    );
    assert!(
        frozen.contains("- [x] done") && frozen.contains("<!-- rolled: 1 -->"),
        "{frozen}"
    );
    assert_eq!(read(&dir, (0, 1, 0)).unwrap().keys.len(), 1);
    assert_eq!(history(&dir)[0].line, score_line);
    let before = fs::read_to_string(sprint_path(&dir, (0, 1, 0))).unwrap();
    assert_eq!(migrate_sprints(&dir).unwrap(), Migrated::default());
    assert_eq!(
        fs::read_to_string(sprint_path(&dir, (0, 1, 0))).unwrap(),
        before
    );
    // NEGATIVE CONTROL: a sprint file that already has a window is never overwritten.
    fs::write(
        dir.join("agent/versions/v0.1.0.md"),
        format!("# demo\n\n{}", committed.replace("db-5", "db-6")),
    )
    .unwrap();
    let m = migrate_sprints(&dir).unwrap();
    assert_eq!((m.committed, m.kept.len()), (0, 1));
    assert!(read(&dir, (0, 1, 0)).unwrap().keys.contains("db-5"));
}

/// The version's closed rows the window does not hold are counted for the cut: a row that closed
/// before the lock, on the sheet's Done or swept into the version's agent note, though the
/// snapshot never scores it. Why: black-dev v1.0.3's snapshot was recorded after its 69 rows had
/// closed and swept, so it committed none and release-cut never cut the version (ar-8891).
#[test]
fn the_versions_closed_rows_the_window_does_not_hold_are_counted() {
    let board = "- [ ] fix(a): committed <!-- id:db-94 -->\n\
                 ### Done\n\
                 - [x] fix(a): closed before the lock <!-- id:db-90 done:2026-11-18 -->\n";
    let dir = project("closed-uncommitted", "", "", board);
    let v = (0, 2, 0);
    fs::create_dir_all(dir.join("agent/versions")).unwrap();
    fs::write(
        dir.join("agent/versions/v0.2.0.md"),
        "# demo v0.2.0 - agent notes\n\n## Done rows\n\
         - [x] fix(a): swept before the lock <!-- id:db-92 done:2026-11-17 pr:3 -->\n",
    )
    .unwrap();
    let ix = Index::of(&dir, Some(v));
    record(&dir, "demo", v, day("2026-11-19"), None, &ix).unwrap();
    let w = open_window(&dir, v).unwrap();
    let (ts, closed) = (w.tasks, w.closed_uncommitted);
    assert_eq!(ts.len(), 1, "the snapshot holds the open row alone");
    assert_eq!(closed, 2, "db-90 on the Done, db-92 in the note");
    // NEGATIVE CONTROL: the committed row once closed, a closed interrupt and a dropped row are
    // not counted; the first two are the window's, the last is no delivered work.
    fs::write(
        dir.join("agent/README.md"),
        "# demo - agent board\n\n## Tasks\n### Done\n\
         - [x] fix(a): committed <!-- id:db-94 done:2026-11-20 -->\n\
         - [x] fix(a): hotfix #interrupt <!-- id:db-95 done:2026-11-20 -->\n\
         - [x] fix(a): not doing it <!-- id:db-96 dropped: out of scope -->\n\
         - [x] fix(a): closed before the lock <!-- id:db-90 done:2026-11-18 -->\n",
    )
    .unwrap();
    let w = open_window(&dir, v).unwrap();
    let (ts, closed) = (w.tasks, w.closed_uncommitted);
    assert_eq!(ts.len(), 2, "db-94 and the interrupt db-95: {ts:?}");
    assert_eq!(closed, 2, "still db-90 and db-92 alone");
    let _ = fs::remove_dir_all(&dir);
}

/// A committed row closed and swept into another version's done archive still counts as
/// delivered (ar-3826).
#[test]
fn a_committed_row_swept_to_the_done_archive_is_still_delivered() {
    let dir = project("arch", "", HUMAN, "- [ ] fix(ci): flaky <!-- id:db-5 -->\n");
    let ix = Index::of(&dir, Some((0, 2, 0)));
    record(&dir, "demo", (0, 2, 0), day("2026-11-19"), None, &ix).unwrap();
    let committed = read(&dir, (0, 2, 0)).unwrap();
    // db-5 closed and rolled off the board into v0.0.1's done archive; db-1 stays open.
    fs::write(
        dir.join("agent/README.md"),
        "# demo - agent board\n\n## Tasks\n",
    )
    .unwrap();
    fs::create_dir_all(dir.join("agent/versions")).unwrap();
    fs::write(
            dir.join("agent/versions/v0.0.1.md"),
            "# demo v0.0.1 - agent notes\n\n## Done rows\n- [x] fix(ci): flaky <!-- id:db-5 done:2026-11-20 pr:7 -->\n",
        )
        .unwrap();
    let t = tally(&committed, &rows_for(&dir, (0, 2, 0), &ix, &committed));
    assert_eq!((t.delivered, t.open, t.dropped), (1, 1, 0), "{t:?}");
    let bare = tally(&committed, &rows_of(&dir, (0, 2, 0), &ix));
    assert_eq!(
        bare.delivered, 0,
        "without the archive lookup the row drops out"
    );
}
