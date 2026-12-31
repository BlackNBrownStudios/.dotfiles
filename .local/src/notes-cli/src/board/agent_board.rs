//! [`FeedRow::on_agent_board`]: the agent rows dispatch groups. [`FeedRow::unstarted`]: those the tiers line's
//! Open counts, the hub's OPEN tile.

use super::{totals_of, FeedProject, FeedRow, Totals};
use agent_core::board_count::{count, place, record_file, unstarted, BoardCount, Counted, Record};
use agent_core::board_feed::tiers;
use fleet::holder_file::{Answer, Hop};
use std::path::Path;

impl FeedRow {
    /// Open, and its `#at/` gate is still ahead ([`crate::at_gate::feed_label`]): dispatch cannot
    /// start it before then, and a human row counts from its date. A started row is never held. The one place the feed decides it; hub-core reads it as `tasks::Row::held`.
    pub(super) fn held(&self) -> bool {
        self.wire.state == "open" && self.wire.held_until.is_some()
    }

    /// On the agent board: an agent-lane row, open or doing, never
    /// an epic. A row that cannot start yet, held to a date, parked or in its sheet's `## Waiting`
    /// ([`FeedProject`]'s `waiting`), is on it, and [`sort`] says why it waits. The hub
    /// has the same rule (hub-core `tasks::Row::on_agent_board`); hub-core cannot link this
    /// crate, so `tests/fixtures/agent-board.tsv` pins both rules to one table.
    pub(super) fn on_agent_board(&self) -> bool {
        self.wire.owner.as_deref() == Some("agent")
            && self.wire.state != "done"
            && !agent_core::rows::is_epic(self.wire.r#type.as_deref())
    }

    /// An agent-board row nobody has started, what the tiers line's Open and the hub's OPEN tile count.
    pub(super) fn unstarted(&self) -> bool {
        self.on_agent_board() && unstarted(&self.wire.state, self.wire.group.as_ref())
    }

    /// Counted in the feed's `totals.open`: a human-lane row that is open or doing, never an
    /// epic, held to a date nor in `## Waiting`, or an agent-lane row [`Self::on_agent_board`] passes,
    /// started or not, unless its project is off.
    pub(super) fn on_board(&self) -> bool {
        match self.wire.owner.as_deref() {
            Some("human") => {
                self.wire.state != "done"
                    && !agent_core::rows::is_epic(self.wire.r#type.as_deref())
                    && self.wire.section.as_deref() != Some("waiting")
                    && !self.held()
            }
            Some("agent") => {
                self.on_agent_board() && !self.wire.group.as_ref().is_some_and(|g| g.is_off())
            }
            _ => false,
        }
    }
}

/// The feed's totals, its agent board sorted by the record dispatch last wrote on the fleet lease holder.
pub(super) fn totals(rows: &mut [FeedRow], projects: &mut [FeedProject]) -> Totals {
    let holder = fleet_store::hosts::lease_holder("fleet").filter(|h| !h.is_empty());
    let now = chrono::Local::now().timestamp();
    let record = holders_record(
        holder.as_deref(),
        &record_file(),
        now,
        fleet::holder_file::read,
    );
    let board = sort(rows, projects, record.as_ref());
    recount(rows, projects);
    Totals {
        board: Some(board),
        ..totals_of(rows, projects)
    }
}

/// Dispatch's record as the fleet lease holder has it: `local` when this machine holds the lease or knows
/// no `holder`, else the holder's own file, read by `hop`. Only the holder's passes write it, so another
/// machine's copy is its last tenure's or none; read, it counted rows of a project that went off and
/// printed a total the holder did not (2026-12-30, ar-12720). A failed hop leaves the groups out and
/// says why, never this machine's copy.
fn holders_record(
    holder: Option<&str>,
    local: &Path,
    now: i64,
    hop: impl FnOnce(&str, &Path) -> (Hop, Answer),
) -> Result<Record, String> {
    let Some(holder) = holder else {
        return Record::read(local, now);
    };
    let (h, answer) = hop(holder, local);
    let held = |why: String| format!("the fleet lease holder's row record was not read: {why}");
    match answer {
        Answer::Body(Some(written), text) => Record::parse(&text, written as i64, now),
        Answer::Body(None, _) => Err(held(format!("{} gave no write time", h.source))),
        Answer::Missing => Err(held(format!("{} has none yet", h.source))),
        Answer::Failed(e) => Err(held(e)),
    }
}

/// Each project's Open again, now that its rows have their groups, so the projects add up to the total.
fn recount(rows: &[FeedRow], projects: &mut [FeedProject]) {
    for p in projects {
        let w = &p.wire;
        let own = |r: &&FeedRow| {
            r.wire.profile == w.profile && r.wire.project.as_deref() == Some(w.project.as_str())
        };
        let open = (rows.iter().filter(own).chain(&p.waiting))
            .filter(|r| r.unstarted())
            .count();
        let epics = (w.epic_open, w.epic_backlog);
        let words = tiers(w.sprint.unwrap_or_default(), open, epics);
        p.wire.agent_open = open;
        p.wire.tiers = Some(words);
    }
}

/// Give each row of the agent board, `projects`' waiting rows included, its group from dispatch's
/// record and count them, the feed's `totals.board`.
pub(super) fn sort(
    rows: &mut [FeedRow],
    projects: &mut [FeedProject],
    record: Result<&Record, &String>,
) -> BoardCount {
    let by = record.ok().map(Record::by_row);
    let waiting = projects.iter_mut().flat_map(|p| &mut p.waiting);
    let mut board: Vec<&mut FeedRow> = (rows.iter_mut().chain(waiting))
        .filter(|r| r.on_agent_board())
        .collect();
    for r in &mut board {
        let wire = &mut r.wire;
        let (project, id) = (wire.project.as_deref(), wire.id.as_deref());
        wire.group = place(
            wire.state == "doing",
            project.unwrap_or_default(),
            id.unwrap_or_default(),
            by.as_ref(),
        );
    }
    count(
        board.iter().map(|r| Counted {
            project: r.wire.project.as_deref().unwrap_or_default(),
            id: r.wire.id.as_deref().unwrap_or_default(),
            text: &r.wire.text,
            group: r.wire.group.as_ref(),
        }),
        record.map(|r| r.as_of).map_err(String::clone),
    )
}

#[cfg(test)]
mod tests {
    use super::super::tests::{sheet, write_agent_sheet};
    use super::super::*;
    use super::{holders_record, recount, sort, Answer, Hop};
    use agent_core::board_count::Record;

    // Open is the OPEN tile's count: hub-core cannot link this crate, so both suites read one
    // table (`tests/fixtures/agent-board.tsv`) and pin their rule to it.
    #[test]
    fn on_agent_board_matches_the_shared_agent_board_fixture() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let sheet = std::path::Path::new("README.md");
        let mut n = 0;
        let rows = include_str!("../../../../../tests/fixtures/agent-board.tsv")
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty());
        for l in rows {
            let [owner, state, ty, gate, want] = l.split('\t').collect::<Vec<_>>()[..] else {
                panic!("five columns: {l}")
            };
            let owner = Some(Lane::parse(owner).unwrap_or_else(|| panic!("owner: {l}")));
            let mark = match state {
                "open" => " ",
                "doing" => "/",
                "done" => "x",
                _ => panic!("state: {l}"),
            };
            let gate = if gate == "-" {
                String::new()
            } else {
                format!(" #{gate}")
            };
            let o = Origin {
                profile: "p",
                project: Some("demo"),
                owner,
                version: Some("v0.3.0"),
                sheet,
                sheet_row: true,
                aim: None,
            };
            let line = format!("- [{mark}] {ty}(ui): a row{gate} <!-- id:dm-{n} -->");
            let row = feed_row(&o, (1, line.as_str()), Vec::new(), today);
            assert_eq!(row.on_agent_board(), want == "1", "{l}");
            let t = totals_of(std::slice::from_ref(&row), &[]);
            assert_eq!(
                t.agent,
                usize::from(want == "1" && mark != "/"),
                "Open counts the same, less a row started: {l}"
            );
            n += 1;
        }
        assert!(n >= 8, "the fixture lost its rows");
    }

    // A human row held to a future `#at/` date is open work from its date: the feed lists it (the
    // Held chip) and no total counts it. An agent row held to one is on the board, scheduled.
    #[test]
    fn totals_leave_out_a_human_row_held_to_a_future_date_and_keep_an_agent_one() {
        let dir = sheet(
            "feed-held",
            "# demo\nVersion: v0.3.0\n\n## Tasks\n\
             - [ ] fix(ui): a human row #at/2026-11-20/0900 <!-- id:dm-1 -->\n\
             - [ ] fix(ui): a human row ready #at/2026-11-03/0900 <!-- id:dm-2 -->\n",
        );
        write_agent_sheet(
            &dir,
            "- [ ] fix(ui): an agent row #at/2026-11-20/0900 <!-- id:dm-3 -->\n\
             - [/] fix(ui): started early #at/2026-11-20/0900 <!-- id:dm-4 -->\n\
             - [ ] fix(ui): an agent row ready <!-- id:dm-5 -->\n",
        );
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
        let (proj, rows) = feed_for_dir("bnb", "demo", &dir, today);
        let held: Vec<_> = rows
            .iter()
            .filter(|r| r.held())
            .filter_map(|r| r.wire.id.as_deref())
            .collect();
        assert_eq!(
            held,
            ["dm-1", "dm-3"],
            "open and ahead; a started row is never held"
        );
        let t = totals_of(&rows, std::slice::from_ref(&proj));
        assert_eq!(
            (t.open, t.human, t.agent, t.doing),
            (4, 1, 2, 1),
            "dm-2 to dm-5: the held human row alone is out, and dm-4 is started, so no open agent row"
        );
        // Negative control: the date reached, the row counts again (the gate is read, never stored).
        let later = chrono::NaiveDate::from_ymd_opt(2026, 11, 21).unwrap();
        let (proj, rows) = feed_for_dir("bnb", "demo", &dir, later);
        assert!(rows.iter().all(|r| !r.held()));
        let t = totals_of(&rows, std::slice::from_ref(&proj));
        assert_eq!(
            (t.open, t.human),
            (5, 2),
            "every row counts once its date is here"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A project whose agent sheet has a row for each group, and a `## Waiting` with one row per owner.
    fn sorted_sheet() -> std::path::PathBuf {
        let dir = sheet(
            "feed-sorted",
            "# demo\nVersion: v0.3.0\n\n## Tasks\n- [ ] fix(ui): a human row <!-- id:dm-1 -->\n",
        );
        write_agent_sheet(
            &dir,
            "- [ ] fix(ui): dated and gated #at/2026-11-20/0900 #after/dm-6 <!-- id:dm-2 -->\n\
             - [ ] fix(ui): dated #at/2026-11-20/0900 #low <!-- id:dm-3 -->\n\
             - [/] fix(ui): started since the pass <!-- id:dm-4 -->\n\
             - [ ] fix(ui): filed since the pass <!-- id:dm-5 -->\n\
             - [ ] fix(ui): can start <!-- id:dm-6 -->\n",
        );
        let path = dir.join("README.md");
        let text = std::fs::read_to_string(&path).unwrap();
        let waiting = "## Waiting\n\
             - [ ] fix(ui): behind a cancelled question #ask/k1 #owner/agent <!-- id:dm-7 -->\n\
             - [ ] fix(ui): the human's, waiting #ask/k2 <!-- id:dm-8 -->\n\n## Tasks\n";
        std::fs::write(&path, text.replacen("## Tasks\n", waiting, 1)).unwrap();
        dir
    }

    // The count the bar, the hub and agent-web draw is made here, over the rows the OPEN tile lists.
    #[test]
    fn the_board_is_sorted_by_dispatchs_record_and_adds_up_to_its_open_rows() {
        let dir = sorted_sheet();
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
        let (proj, mut rows) = feed_for_dir("bnb", "demo", &dir, today);
        let mut projects = [proj];
        let record: Record = serde_json::from_str(
            r#"{"as_of":100,"rows":[
                {"project":"demo","key":"dm-2","group":"planned","reason":"row","on":"dm-6"},
                {"project":"demo","key":"dm-3","group":"scheduled","reason":"date","on":"2026-11-20/0900"},
                {"project":"demo","key":"dm-4","group":"next","reason":"","on":""},
                {"project":"demo","key":"dm-6","group":"next","reason":"","on":""},
                {"project":"demo","key":"dm-7","group":"human","reason":"ask","on":"k1"}]}"#,
        )
        .unwrap();
        let b = sort(&mut rows, &mut projects, Ok(&record));
        recount(&rows, &mut projects);
        assert_eq!(
            projects[0].wire.agent_open, 5,
            "a project counts as the total does"
        );
        assert_eq!(b.open, 5, "dm-4 is started");
        assert_eq!(
            b.words().unwrap(),
            "2 next, 1 planned, 1 scheduled, 1 human, 1 started",
            "a row filed since the pass is ready, one behind a cancelled question is blocked"
        );
        let t = totals_of(&rows, &projects);
        assert_eq!(
            (t.agent, t.human),
            (5, 1),
            "a waiting human row is in no count"
        );
        let sorted = b.sorted.unwrap();
        assert_eq!(
            sorted.next + sorted.planned + sorted.scheduled + sorted.human + sorted.stuck,
            t.agent,
            "the open groups add up to the open rows, the waiting one among them"
        );
        assert_eq!(sorted.dates[0].title, "fix(ui): dated");
        let dm7 = |r: &&FeedRow| r.wire.id.as_deref() == Some("dm-7");
        let asked = projects[0].waiting.iter().find(dm7);
        assert_eq!(asked.unwrap().wire.group.as_ref().unwrap().group, "human");
        let by_human = |r: &&FeedRow| r.wire.owner.as_deref() == Some("human");
        let human = rows.iter().find(by_human).unwrap();
        assert_eq!(human.wire.group, None, "a human row is in no group");
        // dm-6's project went off: no open count holds it, and the total loses it too.
        let off: Record = serde_json::from_str(
            r#"{"as_of":100,"rows":[{"project":"demo","key":"dm-6","group":"off","reason":"off","on":""}]}"#,
        )
        .unwrap();
        let b = sort(&mut rows, &mut projects, Ok(&off));
        let without = totals_of(&rows, &projects);
        assert_eq!((b.open, b.sorted.unwrap().off), (4, 1));
        assert_eq!((t.open - without.open, without.agent), (1, 4));
        // Negative control: no record to read is no count, never 0.
        let gone = sort(&mut rows, &mut projects, Err(&"not read".to_string()));
        assert_eq!((gone.open, gone.sorted), (5, None));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The holder's record of `sorted_sheet`: dm-6's project went off.
    const HOLDERS: &str = r#"{"rows":[{"project":"demo","key":"dm-6","group":"off","reason":"off","on":""}],"waiting":[]}"#;
    /// What the hop answers for `local` on razer-laptop.
    fn hop_says(p: &std::path::Path, a: fleet::holder_file::Answer) -> (Hop, Answer) {
        (fleet::holder_file::hop("razer-laptop", p), a)
    }

    // A machine off the lease printed 190 open, sorted null, beside the holder's 183 (2026-12-30): its
    // row-state.json was the 12-12 one or none, and a project gone off since counted as open.
    #[test]
    fn a_machine_off_the_lease_counts_by_the_holders_record_whatever_its_own_copy() {
        let dir = sorted_sheet();
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
        let local = dir.join("row-state.json");
        let count = |record: Result<Record, String>| {
            let (proj, mut rows) = feed_for_dir("bnb", "demo", &dir, today);
            sort(&mut rows, &mut [proj], record.as_ref())
        };
        let groups = |b: &agent_core::board_count::BoardCount| {
            (b.open, b.sorted.as_ref().map(|s| s.groups()))
        };
        let now: i64 = 1_798_656_966;
        let on_holder = count(Record::parse(HOLDERS, now - 60, now));
        assert_eq!(on_holder.sorted.as_ref().map(|s| s.off), Some(1));
        // No copy here, then one 18 days old that still has dm-6 open: both count as the holder does.
        for (case, at) in [("missing", now), ("stale", now + 86_400 * 18)] {
            if case == "stale" {
                let stale = HOLDERS.replace(
                    r#""group":"off","reason":"off""#,
                    r#""group":"next","reason":"""#,
                );
                std::fs::write(&local, stale).unwrap();
            }
            let b = count(holders_record(Some("razer-laptop"), &local, at, |_, p| {
                assert_eq!(p, local, "the holder's file at this machine's path");
                hop_says(p, Answer::Body(Some(at as u64 - 60), HOLDERS.into()))
            }));
            assert_eq!(groups(&b), groups(&on_holder), "{case}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_holder_reads_its_own_record_and_a_failed_hop_is_no_count_never_the_local_copy() {
        let dir = sorted_sheet();
        let local = dir.join("row-state.json");
        std::fs::write(&local, HOLDERS).unwrap();
        let written = std::fs::metadata(&local).unwrap().modified().unwrap();
        let written = written
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let here = holders_record(None, &local, written + 60, |_, _| {
            panic!("the holder never hops")
        });
        assert_eq!(here.unwrap().rows.len(), 1, "the holder's own file");
        let failed = holders_record(Some("razer-laptop"), &local, written + 60, |_, p| {
            let e = "razer-laptop:~/x: the read on the lease holder exited 255".to_string();
            hop_says(p, Answer::Failed(e))
        });
        let e = failed.unwrap_err();
        assert!(
            e.contains("lease holder's row record") && e.contains("exited 255"),
            "{e}"
        );
        let missing = holders_record(Some("razer-laptop"), &local, written + 60, |_, p| {
            hop_says(p, Answer::Missing)
        });
        assert!(missing.unwrap_err().contains("has none yet"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
