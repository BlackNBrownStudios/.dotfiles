use super::*;

#[test]
fn a_row_offers_the_actions_its_owner_and_state_take() {
    let row = |owner: &str, state: &str| Row {
        owner: Some(owner.into()),
        state: state.into(),
        ..Row::default()
    };
    assert_eq!(
        row("agent", "open").actions(),
        ["start", "done", "promote", "demote", "move", "edit", "prio", "tag", "drop"]
    );
    assert_eq!(
        row("agent", "doing").actions()[0],
        "done",
        "a started row is not started again"
    );
    assert!(
        row("agent", "done").actions().is_empty(),
        "a closed row with no id cannot be named to reopen"
    );
    let closed = |owner: &str| Row {
        id: Some("ar-142".into()),
        ..row(owner, "done")
    };
    assert_eq!(
        closed("agent").actions(),
        ["reopen"],
        "a closed row only reopens"
    );
    assert_eq!(closed("human").actions(), ["reopen"]);
    let queue_shaped = Row {
        id: Some("ucp-819-hurt-grunts".into()),
        ..row("agent", "done")
    };
    assert!(
        queue_shaped.actions().is_empty(),
        "no Reopen button for an id the write would refuse"
    );
}

#[test]
fn a_row_its_at_gate_holds_is_held_not_open_and_cannot_be_started() {
    use crate::table::{Row as _, View};
    let held = Row {
        owner: Some("agent".into()),
        state: "open".into(),
        held_until: Some("2026-12-01T02:00".into()),
        ..Row::default()
    };
    let open = Row {
        owner: Some("agent".into()),
        state: "open".into(),
        ..Row::default()
    };
    assert!(held.held() && !open.held());
    assert!(
        !held.actions().contains(&"start"),
        "dispatch holds it, so no start"
    );
    assert!(open.actions().contains(&"start"), "negative control");
    assert_eq!(held.held_words().as_deref(), Some("held to 12-01 02:00"));
    assert!(held.when().starts_with("held to 12-01 02:00"));
    assert_eq!(held.val("state"), crate::table::Val::Text("held".into()));
    let rows = vec![held.clone(), open];
    let shown = |s: &str| View::new::<Row>("", s, "", "").apply(&rows).len();
    assert_eq!(
        shown("agents"),
        2,
        "the agent board lists every open row, one that cannot start yet too"
    );
    assert_eq!(shown("all"), 2, "every owner's tasks list a held row too");
    // A started or closed row is not held, whatever its tag says.
    let doing = Row {
        state: "doing".into(),
        ..held
    };
    assert!(!doing.held() && doing.held_words().is_none());
}

#[test]
fn the_inbox_count_is_the_scope_s_or_every_projects() {
    let p = |project: &str, inbox| Project {
        profile: "bnb".into(),
        project: project.into(),
        inbox,
        ..Project::default()
    };
    let f = Feed {
        projects: vec![p("a", 2), p("b", 3)],
        ..Feed::default()
    };
    assert_eq!(f.inbox(None), 5);
    assert_eq!(f.inbox(Some(("bnb", "b"))), 3);
    assert_eq!(f.inbox(Some(("bnb", "none"))), 0);
    // the feed's own total (the outbox too) is the fleet-wide count; a scope still reads its project
    let f = Feed {
        waiting: Some(waiting::Waiting {
            total: 9,
            outbox: 4,
            sheets: 5,
        }),
        ..f
    };
    assert_eq!(f.inbox(None), 9);
    assert_eq!(f.inbox(Some(("bnb", "b"))), 3);
}
use std::cell::RefCell;

#[test]
fn the_version_column_sorts_by_release_number_with_games_after() {
    assert!(release_order("v0.9.0") < release_order("v0.10.0"));
    assert!(release_order("v1.0.0") < release_order("demo"));
    assert_eq!(release_order("v1.x"), "v1.x");
}

struct Fake {
    out: Result<&'static str, &'static str>,
    calls: RefCell<Vec<Vec<String>>>,
}

impl Runner for Fake {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        self.calls.borrow_mut().push(argv.to_vec());
        self.out.map(String::from).map_err(String::from)
    }
}

pub(super) fn w(owner: &str, verb: Verb) -> Write {
    Write {
        profile: "bnb".into(),
        project: "demo".into(),
        owner: owner.into(),
        verb,
    }
}

fn rows() -> Feed {
    let row = |project: &str, priority: &str, text: &str| Row {
        profile: "bnb".into(),
        project: Some(project.into()),
        owner: Some("agent".into()),
        state: "open".into(),
        priority: priority.into(),
        row_text: text.into(),
        raw_line: format!("- [ ] {text}"),
        ..Default::default()
    };
    let mut f = Feed {
        rows: vec![
            row("demo", "low", "tidy"),
            row("demo", "high", "wire the bar #size/m"),
            row("garden", "urgent", "water"),
            row("demo", "high", "ship"),
        ],
        ..Default::default()
    };
    f.rows[1].tags = vec!["ai".into(), "size/m".into()];
    f.rows[1].size = Some("m".into());
    f.rows[1].state = "doing".into();
    f.rows[2].size = Some("xl".into());
    f.rows[3].size = Some("s".into());
    f.rows[3].requested = true;
    f.rows[3].filed_today = true;
    for (r, (section, rank)) in
        f.rows
            .iter_mut()
            .zip([("backlog", 1), ("now", 9), ("next", 1), ("next", 5)])
    {
        r.section_id = Some(section.into());
        r.rank = rank;
    }
    f
}

fn texts<'a>(rows: &[&&'a Row]) -> Vec<&'a str> {
    rows.iter().map(|r| r.row_text.as_str()).collect()
}

#[test]
fn a_row_shows_the_state_of_the_active_item_that_names_it() {
    let mut f = rows();
    f.rows[0].id = Some("de-1".into());
    f.rows[1].id = Some("de-2".into());
    f.rows[2].id = Some("de-1".into());
    let item = |row: &str, state| crate::queue::Item {
        row_id: Some(row.into()),
        state,
        ..Default::default()
    };
    f.queue_states(&[
        item("demo:de-1", crate::queue::State::Running),
        item("demo:de-2", crate::queue::State::Done),
    ]);
    let got: Vec<Option<&str>> = f.rows.iter().map(|r| r.queue.as_deref()).collect();
    // A done item says nothing, and the same id in another project is another row.
    assert_eq!(got, [Some("running"), None, None, None]);
}

fn sprint(cut: Option<&str>, remaining: u32, rate: f64) -> SprintLine {
    SprintLine {
        profile: "bnb".into(),
        project: "demo".into(),
        opened: "2026-11-19".into(),
        due: Some("2026-11-19".into()),
        cut: cut.map(str::to_string),
        committed: remaining as usize,
        remaining_weight: remaining,
        rate_per_hour: rate,
        ..Default::default()
    }
}

fn at(s: &str) -> chrono::NaiveDateTime {
    chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap()
}

/// A queued sprint starts at the open one's cut, reads `queued` until a roll opens it, and
/// projects its finish from its start.
#[test]
fn a_queued_sprint_reads_its_start_and_queued() {
    let now = at("2026-11-19T15:10");
    let mut s = sprint(Some("2026-11-20T21:59"), 2, 4.0);
    s.locked = Some("2026-11-19T15:00".into());
    s.start = Some("2026-11-19T21:59".into());
    s.queued = true;
    let t = s.times(now);
    assert_eq!(
        (t.started.as_str(), t.left.text(), t.finish.text()),
        ("11-19 21:59", "queued", "~22:29")
    );
    // NEGATIVE CONTROL: once it opens it counts down from now like any sprint.
    s.queued = false;
    let t = s.times(now);
    assert_eq!(
        (t.started.as_str(), t.left.text(), t.finish.text()),
        ("11-19 21:59", "30h 49m", "~15:40")
    );
}

/// The windows table splits open from queued by its chips, narrows by project, and finds a
/// window by its version.
#[test]
fn the_windows_table_splits_open_from_queued_and_narrows_by_project() {
    use crate::table::View;
    let mut open = sprint(Some("2026-11-20T21:59"), 2, 4.0);
    open.version = "v0.3.0".into();
    let mut queued = open.clone();
    queued.version = "v0.3.1".into();
    queued.queued = true;
    let mut other = open.clone();
    other.project = "garden".into();
    other.version = "v1.2.0".into();
    let f = Feed {
        sprints: vec![open, queued, other],
        ..Default::default()
    };
    let rows = f.sprint_rows(None, at("2026-11-19T15:10"));
    let versions = |v: View| -> Vec<String> {
        v.summary(&rows)
            .0
            .iter()
            .map(|r| r.version.clone())
            .collect()
    };
    assert_eq!(
        versions(View::new::<SprintRow>("", "queued", "", "")),
        ["v0.3.1"]
    );
    assert_eq!(
        versions(View::new::<SprintRow>("", "open", "", "")),
        ["v0.3.0", "v1.2.0"]
    );
    assert_eq!(
        versions(View::new::<SprintRow>("project:garden", "", "", "")),
        ["v1.2.0"]
    );
    assert_eq!(
        versions(View::new::<SprintRow>("v0.3.1", "", "", "")),
        ["v0.3.1"]
    );
}

#[test]
fn a_sprint_reads_its_time_left_and_projected_finish() {
    let now = at("2026-11-19T15:10");
    // 2 weight at 4 per hour is 30 minutes: on time for a 15:59 cut.
    let mut s = sprint(Some("2026-11-19T15:59"), 2, 4.0);
    s.locked = Some("2026-11-19T14:25".into());
    let t = s.times(now);
    assert_eq!(
        (
            t.started.as_str(),
            t.cut_at.as_str(),
            t.left.text(),
            t.finish.text(),
            t.late
        ),
        ("11-19 14:25", "11-19 15:59", "49m", "~15:40", false)
    );
    // 20 weight at 1 per hour lands tomorrow, after a cut that has passed.
    let t = sprint(Some("2026-11-19T14:00"), 20, 1.0).times(now);
    assert_eq!(
        (t.started.as_str(), t.left.text(), t.finish.text(), t.late),
        ("11-19", "over", "~11-20 11:10", true)
    );
    // With no cut the due day's end is the sprint's end.
    let t = sprint(None, 1, 1.0).times(now);
    assert_eq!((t.cut_at.as_str(), t.left.text()), ("11-19", "8h 50m"));
    // NEGATIVE CONTROL: no shipping history is no estimate, never a guess; nothing open is done.
    let t = sprint(Some("2026-11-19T15:59"), 3, 0.0).times(now);
    assert_eq!((t.finish.text(), t.late), (crate::reading::NO_DATA, false));
    assert_eq!(sprint(None, 0, 0.0).times(now).finish, "done");
    // A feed from a notes that predates the weights: rows open, no weight, no opened day.
    let old = SprintLine {
        done: 0,
        committed: 5,
        cut: Some("2026-11-19T17:00".into()),
        ..Default::default()
    };
    let t = old.times(now);
    assert_eq!(
        (t.started.as_str(), t.finish.text()),
        ("-", crate::reading::NO_DATA),
        "unknown, never done"
    );
    // The last seconds before the cut are under a minute, not over.
    let s = sprint(Some("2026-11-19T15:59"), 1, 1.0);
    let t = s.times(at("2026-11-19T15:58") + chrono::Duration::seconds(30));
    assert_eq!(t.left, "<1m");
    assert_eq!(s.times(at("2026-11-19T15:59")).left, "over");
}

#[test]
fn open_rows_follow_the_sheet_sections_then_rank_and_leave_out_done() {
    let mut f = rows();
    let all: Vec<&str> = f
        .open_rows(None)
        .iter()
        .map(|r| r.row_text.as_str())
        .collect();
    // Now before Next up before Backlog, then the feed's rank; the old priority sort put the
    // urgent "water" first.
    assert_eq!(all, ["wire the bar #size/m", "water", "ship", "tidy"]);
    assert_eq!(f.open_rows(Some(("bnb", "garden"))).len(), 1);
    assert!(f.open_rows(Some(("personal", "garden"))).is_empty());
    // A row in the Backlog section sorts after Board, whatever its rank.
    for (text, section) in [("water", "backlog"), ("tidy", "board")] {
        let r = f.rows.iter_mut().find(|r| r.row_text == text).unwrap();
        r.section_id = Some(section.into());
        r.rank = 0;
    }
    let all: Vec<&str> = f
        .open_rows(None)
        .iter()
        .map(|r| r.row_text.as_str())
        .collect();
    assert_eq!(all, ["wire the bar #size/m", "ship", "tidy", "water"]);
    let labels = section_labels(&f.open_rows(None), false);
    assert_eq!(
        labels,
        ["NOW (1)", "NEXT UP (1)", "BOARD (1)", "BACKLOG (1)"]
    );
    // The tiers line in the CLI's words: the whole feed's, a project's from its entry, else none.
    assert_eq!(f.agent_tiers(None), None, "an older notes: no line");
    f.tiers = Some("Sprint 2/5 | Today 3 | Release epics 4 | Epic backlog 6".into());
    f.projects = vec![Project {
        profile: "bnb".into(),
        project: "demo".into(),
        tiers: Some("Today 2 | Release epics 1 | Epic backlog 2".into()),
        ..Default::default()
    }];
    assert_eq!(
        f.agent_tiers(None).as_deref(),
        Some("Sprint 2/5 | Today 3 | Release epics 4 | Epic backlog 6")
    );
    assert_eq!(
        f.agent_tiers(Some(("bnb", "demo"))).as_deref(),
        Some("Today 2 | Release epics 1 | Epic backlog 2"),
        "a project's own line"
    );
    assert_eq!(f.agent_tiers(Some(("bnb", "garden"))), None);
    f.rows[0].state = "done".into();
    assert_eq!(f.open_rows(None).len(), 3);
}

#[test]
fn the_rows_table_filters_on_any_tag_and_each_chip() {
    use crate::table::View;
    let f = rows();
    let open = f.open_rows(None);
    // Every owner's tasks: the default chip is the human sheet's alone (`mine`).
    let shown = |q: &str, s: &str| View::new::<Row>(q, s, "", "").apply(&open).len();
    assert_eq!(shown("tag:size/", "all"), 1, "any tag, not only the first");
    assert_eq!(shown("-tag:ai", "all"), 3);
    assert_eq!(shown("size:m project:demo", "all"), 1);
    assert_eq!(shown("#size/m", "all"), 1, "a bare word reads the raw line");
    assert_eq!(shown("bnb/garden", "all"), 1, "and where the row lives");
    assert_eq!(shown("", "in progress"), 1);
    assert_eq!(shown("", "filed today"), 1);
    assert_eq!(shown("", "urgent"), 1);
    assert_eq!(shown("", "requested"), 1);
    // A closed row is Done's: the ask chips count open work only.
    let closed: Vec<Row> = open
        .iter()
        .map(|r| Row {
            state: "done".into(),
            ..(*r).clone()
        })
        .collect();
    let closed: Vec<&Row> = closed.iter().collect();
    let on = |s: &str| View::new::<Row>("", s, "", "").apply(&closed).len();
    assert_eq!((on("urgent"), on("requested")), (0, 0));
    // The Done chip is the reverse: closed rows only.
    assert_eq!((shown("", "done"), on("done")), (0, 4));
}

#[test]
fn closed_rows_run_by_the_day_they_closed_then_by_project() {
    let done = |project: &str, closed: Option<&str>| Row {
        state: "done".into(),
        section_id: Some("done".into()),
        project: Some(project.into()),
        closed: closed.map(Into::into),
        row_text: project.into(),
        ..Default::default()
    };
    let f = Feed {
        rows: rows().rows,
        done: vec![
            done("old", None),
            done("garden", Some("2026-11-05")),
            done("demo", Some("2026-11-07")),
            done("arena", Some("2026-11-07")),
        ],
        ..Default::default()
    };
    let all = f.board_rows(None);
    let closed = &all[all.len() - 4..];
    let names: Vec<&str> = closed.iter().map(|r| r.row_text.as_str()).collect();
    assert_eq!(names, ["arena", "demo", "garden", "old"]);
    assert_eq!(
        section_labels(closed, false),
        ["DONE 11-07 (2)", "", "DONE 11-05 (1)", "DONE no day (1)"]
    );
    // Under another sort each row names its own section and day, with no count.
    assert_eq!(
        section_labels(&[closed[0], closed[3]], true),
        ["DONE 11-07", "DONE no day"]
    );
}

#[test]
fn priority_and_size_sort_by_rank_not_by_spelling() {
    use crate::table::View;
    let mut f = rows();
    // The weight notes gives each row's size: unsized 1, m 3, xl 21, s 1.
    for (r, w) in f.rows.iter_mut().zip([1, 3, 21, 1]) {
        r.weight = w;
    }
    let open = f.open_rows(None);
    let by = |col: &str, dir: &str| View::new::<Row>("", "all", col, dir).apply(&open);
    assert_eq!(texts(&by("priority", "desc"))[0], "water");
    assert_eq!(texts(&by("priority", "asc"))[0], "tidy");
    assert_eq!(
        texts(&by("size", "desc")),
        ["water", "wire the bar #size/m", "ship", "tidy"],
        "xl over m over s, a row with no size last"
    );
}

#[test]
fn the_feed_marks_what_was_filed_today() {
    let fake = Fake {
        out: Ok(r#"{"today":"2026-11-06","rows":[
                {"owner":"agent","filed":"2026-11-06"},{"owner":"agent","filed":"2026-11-05"}]}"#),
        calls: RefCell::default(),
    };
    let f = feed(&fake).unwrap();
    assert!(f.rows[0].filed_today && !f.rows[1].filed_today);
}

#[test]
fn a_title_is_the_few_words_before_the_first_clause() {
    // notes sets `type` on exactly these `type(area): ` rows.
    let title = |t: &str| crate::text::title(t).split();
    // The board rows as they stand on unity-core-playground (2026-11-12).
    for (text, want) in [
        (
            "epic(gameplay): Apociseum coliseum mode: rounds with a red end #new",
            "Apociseum coliseum mode",
        ),
        (
            "epic(ci): Golden CI for tests: one owner, one checklist",
            "Golden CI for tests",
        ),
        ("epic(gameplay): Space Raiders (v0.3.2)", "Space Raiders"),
        (
            "epic(save): Home: the player room, plus saves for every game",
            "Home: the player room",
        ),
        (
            "BrainMush: press X: the squad holds, and X frees it",
            "BrainMush: press X",
        ),
        (
            "feat(net): bot mode for testing networking, bots plus a real client",
            "bot mode for testing networking",
        ),
        ("epic(ui): ui to standard", "ui to standard"),
        (
            "perf(perf): run scenes with 1000s of objects on pools and one tick for all",
            "run scenes with 1000s of objects on pools...",
        ),
        // No prefix: a sentence keeps its own head, a colon in prose is not a prefix.
        (
            "Ship the trailer for DodginBalls",
            "Ship the trailer for DodginBalls",
        ),
        ("the two sheets: merge them", "the two sheets"),
        (
            "bump the slot #urgent past #1980",
            "bump the slot past #1980",
        ),
        // A bare head is its own word, not a type.
        (
            "headset: menu text readable at 1.5 m, quests list Active",
            "headset: menu text readable at 1.5 m",
        ),
        ("", ""),
    ] {
        assert_eq!(title(text).0, want, "{text}");
    }
    // The summary is what the title leaves out, never the title again.
    for (text, rest) in [
        (
            "epic(ci): Golden CI for tests: one owner, one checklist",
            "one owner, one checklist",
        ),
        ("epic(gameplay): Space Raiders (v0.3.2)", "v0.3.2"),
        (
            "feat(net): bot mode for testing networking, bots plus a client #low",
            "bots plus a client",
        ),
        ("epic(ui): ui to standard", ""),
        (
            "feat(ui): end-of-run victory/defeat panel (UITK) now that round text is debug-only",
            "(UITK) now that round text is debug-only",
        ),
        (
            "perf(perf): run scenes with 1000s of objects on pools and one tick for all",
            "...and one tick for all",
        ),
    ] {
        assert_eq!(title(text).1, rest, "{text}");
    }
}

#[test]
fn a_plan_phase_row_is_titled_by_its_words_and_no_board_text_carries_its_brief() {
    let home = std::env::temp_dir().join(format!("tasks-plan-{}", std::process::id()));
    let plans = home.join(".claude/plans");
    std::fs::create_dir_all(&plans).unwrap();
    std::fs::write(
        plans.join("can-we-add-more-jaunty-moonbeam.md"),
        "# Structured UI text by default, on every surface\n",
    )
    .unwrap();
    std::fs::write(plans.join("ucp-145.md"), "# Look pass\n").unwrap();
    // The row `agent-queue add --plan` filed for ar-4379 and its brief, as notes sends them.
    let phase = "feat(agent-runtime): can-we-add-more-jaunty-moonbeam P2: Board titles vs agent briefs, and sprint #of/ar-4377";
    let brief = "Phase 2 of the plan /x/can-we-add-more-jaunty-moonbeam.md: Board titles vs agent briefs, and sprint rows. Read the plan whole, then do ONLY this phase, to merged. When it lands, tick its box in the plan's Phases checklist with the PR number and add a Results line.";
    let row = |id: &str, text: &str| serde_json::json!({"project": "agent-runtime", "owner": "agent", "id": id, "text": text, "details": [brief]});
    let mut f: Feed = serde_json::from_value(serde_json::json!({
            "today": "2026-11-21",
            "rows": [
                row("ar-4379", phase),
                row("ar-4380", "feat(hub): can-we-add-more-jaunty-moonbeam P4+5: Briefing, then STATUS (ar-3865)"),
                row("ar-4381", "feat(hub): no-such-plan-file P3: Words, then more"),
                row("ar-4382", "feat(look): ucp-145 P2: Menus, then maps"),
                row("ar-4383", "feat(hub): can-we-add-more-jaunty-moonbeam P3: #size/s"),
            ]
        }))
        .unwrap();
    f.titles(home.to_str().unwrap());
    fn got(r: &Row) -> (&str, &str) {
        (r.title.text(), r.summary.text())
    }
    assert_eq!(
        got(&f.rows[0]),
        (
            "Board titles vs agent briefs, and sprint",
            "Structured UI text by default P2"
        ),
        "the phase's words are the title, its plan and phase the second line"
    );
    assert_eq!(
        got(&f.rows[1]),
        (
            "Briefing, then STATUS",
            "Structured UI text by default P4+5, ar-3865"
        ),
        "a joined phase keeps both numbers and the ids the words named"
    );
    // NEGATIVE CONTROL: a slug with no plan file is not read as a plan.
    assert_eq!(
        got(&f.rows[2]),
        ("no-such-plan-file P3", "Words, then more")
    );
    assert_eq!(
        got(&f.rows[3]),
        ("Menus, then maps", "Look pass P2"),
        "a plan named like an id is still a plan, not an id the cleaner drops"
    );
    assert_eq!(
        got(&f.rows[4]).0,
        "can-we-add-more-jaunty-moonbeam P3",
        "a phase with no words is never a blank title"
    );
    let sent = serde_json::to_string(&f).unwrap();
    for said in [
        "of the plan",
        "Read the plan",
        "do ONLY",
        "tick its box",
        "Results line",
    ] {
        assert!(
            !sent.contains(said),
            "the brief stays off the board: {said}"
        );
    }
    std::fs::remove_dir_all(&home).ok();
}

#[test]
fn a_row_under_an_epic_carries_its_title_and_links_it() {
    let fake = Fake {
        out: Ok(r#"{"today":"2026-11-12","rows":[
                {"project":"ucp","owner":"human","id":"ucp-1","type":"epic","section":"epics","text":"epic(net): netcode to standard"},
                {"project":"ucp","owner":"human","id":"ucp-2","type":"feat","text":"feat(net): bot mode, bots plus a client","parent":"ucp-1"},
                {"project":"other","owner":"human","id":"ucp-3","text":"x","parent":"ucp-1"},
                {"project":"ucp","owner":"human","id":"ucp-4","text":"y","parent":"ucp-99"},
                {"project":"ucp","owner":"human","id":"ucp-5","text":"z","parent":"ucp-7"}],
                "done":[
                {"project":"ucp","owner":"human","id":"ucp-7","type":"epic","section":"done","state":"done","text":"epic(old): shipped"}]}"#),
        calls: RefCell::default(),
    };
    let f = feed(&fake).unwrap();
    assert_eq!(f.rows[1].title, "bot mode");
    assert_eq!(f.rows[1].epic.as_deref(), Some("netcode to standard"));
    assert_eq!(f.rows[0].epic, None, "an epic is under nothing");
    assert_eq!(f.rows[2].epic, None, "an id is the project's own");
    assert_eq!(
        f.rows[3].epic, None,
        "a parent not on the board names nothing"
    );
    use crate::table::Row as _;
    assert_eq!(
        f.rows[1].val("epic"),
        Val::Text("netcode to standard".into())
    );
    assert_eq!(
        f.rows[1].link("epic").map(|l| l.href()),
        Some("#tasks?q=id:=ucp-1".to_string()),
        "an open epic's link is a row link: the default chip pins the id it names"
    );
    assert!(f.rows[0].link("epic").is_none());
    assert_eq!(
        f.rows[4].link("epic").map(|l| l.href()),
        Some("#tasks?q=id:=ucp-7".to_string()),
        "a closed epic's link is the same row link"
    );
}

// The done sheet is a window, so a long-running epic's closed rows mostly sit outside it:
// the count reads the feed's `closed_of`, and falls back to the window for an older notes.
#[test]
fn an_epic_counts_closed_rows_from_closed_of_not_the_done_window() {
    let json = |closed_of: &str| {
        format!(
            r#"{{"today":"2026-11-12","rows":[
                {{"project":"ucp","owner":"human","id":"ucp-1","type":"epic","section":"epics","text":"epic(net): netcode"}},
                {{"project":"ucp","owner":"agent","id":"ucp-2","section":"next","text":"feat(net): one","tags":["of/ucp-1"]}}],
                "done":[
                {{"project":"ucp","owner":"agent","id":"ucp-6","section":"done","state":"done","text":"feat(net): shipped","tags":["of/ucp-1"]}}]{closed_of}}}"#
        )
    };
    let read = |closed_of: &str| {
        let fake = Fake {
            out: Ok(Box::leak(json(closed_of).into_boxed_str())),
            calls: RefCell::default(),
        };
        feed(&fake).unwrap().rows[0].children
    };
    assert_eq!(
        read(r#","closed_of":{"ucp-1":372}"#),
        Some(Children { open: 1, done: 372 })
    );
    assert_eq!(
        read(""),
        Some(Children { open: 1, done: 1 }),
        "a notes with no closed_of leaves the window's count"
    );
    assert_eq!(
        read(r#","closed_of":{}"#),
        Some(Children { open: 1, done: 0 }),
        "closed_of is the truth when present: an epic it does not name has none closed"
    );
}

/// A board with an epic, its sub-epic, open and closed children, and a namesake in another
/// project.
fn epic_board() -> Fake {
    Fake {
        out: Ok(r#"{"today":"2026-11-12","rows":[
                {"project":"ucp","owner":"human","id":"ucp-1","type":"epic","section":"epics","text":"epic(net): netcode","priority":"high"},
                {"project":"ucp","owner":"human","id":"ucp-5","type":"epic","section":"epics","text":"epic(ui): empty one"},
                {"project":"ucp","owner":"agent","id":"ucp-2","section":"now","state":"doing","text":"feat(net): one","parent":"ucp-1","tags":["of/ucp-1"]},
                {"project":"ucp","owner":"agent","id":"ucp-3","section":"next","text":"feat(net): two","parent":"ucp-1","tags":["of/ucp-1","of/ucp-7"]},
                {"project":"other","owner":"agent","id":"ucp-1","section":"next","text":"x","parent":"ucp-1","tags":["of/ucp-1"]},
                {"project":"ucp","owner":"agent","id":"ucp-4","section":"next","text":"fix(ui): loose"},
                {"project":"ucp","owner":"human","id":"ucp-7","type":"epic","section":"epics","text":"epic(net): sub","parent":"ucp-1"}],
                "done":[
                {"project":"ucp","owner":"agent","id":"ucp-6","section":"done","state":"done","text":"feat(net): shipped","parent":"ucp-1","tags":["of/ucp-1"]}]}"#),
        calls: RefCell::default(),
    }
}

#[test]
fn an_epic_counts_its_open_and_closed_rows_and_lists_only_on_its_chip() {
    use crate::table::{Row as _, View};
    let fake = epic_board();
    let f = feed(&fake).unwrap();
    let kids = |i: usize| f.rows[i].children;
    assert_eq!(
            kids(0),
            Some(Children { open: 3, done: 1 }),
            "a sub-epic lists on the epics chip, so it is not one of the rows; another project's row is"
        );
    assert_eq!(
        kids(6),
        Some(Children { open: 1, done: 0 }),
        "a row with a second #of tag counts under that epic too"
    );
    assert_eq!(f.rows[0].val("rows"), Val::Text("3 open / 1 done".into()));
    assert_eq!(
        kids(1),
        Some(Children { open: 0, done: 0 }),
        "an epic with no rows reads 0 / 0, not a blank"
    );
    assert_eq!(kids(2), None, "a task has no count");
    assert_eq!(
        f.rows[0].link("rows").map(|l| l.href()),
        Some("#tasks?q=tag:=of/ucp-1&s=all".to_string())
    );
    assert!(f.rows[2].link("rows").is_none());
    let rows = f.board_rows(None);
    // The count and the link select the same rows: the link is the tag filter.
    let linked = |i: usize| -> Children {
        let href = f.rows[i].link("rows").unwrap().href();
        let (q, s) = href.split_once("?q=").unwrap().1.split_once("&s=").unwrap();
        let hit = View::new::<Row>(q, s, "", "").apply(&rows);
        Children {
            open: hit.iter().filter(|r| r.state != "done").count(),
            done: hit.iter().filter(|r| r.state == "done").count(),
        }
    };
    assert_eq!(
        Some(linked(0)),
        kids(0),
        "ucp-1's link lists what its count says"
    );
    assert_eq!(Some(linked(6)), kids(6), "and so does the sub-epic's");
    let on = |s: &str| -> Vec<String> {
        View::new::<Row>("", s, "", "")
            .apply(&rows)
            .iter()
            .filter_map(|r| r.id.clone())
            .collect()
    };
    // NEGATIVE CONTROL: the default chip held both epics before this chip.
    assert_eq!(on("all"), ["ucp-2", "ucp-3", "ucp-1", "ucp-4", "ucp-6"]);
    assert_eq!(on("epics"), ["ucp-1", "ucp-5", "ucp-7"]);
    assert_eq!(on("in progress"), ["ucp-2"]);
    // A row link to an open epic (`links::Kind::Row`, `id:=<id>`) opens it on the default chip.
    let found = |q: &str, s: &str| -> Vec<(String, String)> {
        let mut got: Vec<_> = View::new::<Row>(q, s, "", "")
            .apply(&rows)
            .iter()
            .filter_map(|r| Some((r.project.clone()?, r.id.clone()?)))
            .collect();
        got.sort();
        got
    };
    let both = |p: &str, id: &str| (p.to_string(), id.to_string());
    assert_eq!(
        found("id:=ucp-5", ""),
        [both("ucp", "ucp-5")],
        "the id an exact term names is pinned past the chip"
    );
    assert_eq!(
        found("id:=ucp-1", ""),
        [both("other", "ucp-1"), both("ucp", "ucp-1")],
        "the epic and the other project's task of that id"
    );
    let chips = View::new::<Row>("id:=ucp-5", "", "", "").states(&rows);
    assert_eq!(
        (&*chips[0].state, chips[0].n),
        ("mine", 1),
        "the default chip counts what it lists"
    );
    // NEGATIVE CONTROL: only a positive exact id term pins; a prefix, another column or an
    // exclusion leaves the epics on their own chip.
    assert!(
        found("id:ucp-5", "").is_empty(),
        "a prefix id term pins nothing"
    );
    assert!(
        found("type:=epic", "").is_empty(),
        "an exact term on another column pins nothing"
    );
    assert!(
        !found("-id:=ucp-1", "").contains(&both("ucp", "ucp-5")),
        "an exclusion pins nothing"
    );
    assert!(
        found("id:=ucp-2", "epics").is_empty(),
        "a chip past the first still lists only its own rows"
    );
}

/// agent-web keeps the feed across a restart: titles, children and tree places read back.
#[test]
fn the_board_feed_reads_back_with_its_tree() {
    let f = feed(&epic_board()).unwrap();
    assert!(f.rows.iter().any(|r| r.depth > 0 && !r.tree.is_empty()));
    crate::assert_reads_back(&f);
}

fn add(text: &str, priority: &str, to: Option<&str>) -> Verb {
    Verb::Add {
        text: text.into(),
        priority: priority.into(),
        to: to.map(String::from),
    }
}

const RAW: &str = "- [ ] ship it #urgent <!-- pr:3 -->";

/// An agent row's argv after the binary and project: `--owner agent`, then `rest`.
fn owned<'a>(rest: &[&'a str]) -> Vec<&'a str> {
    [&["--owner", "agent"][..], rest].concat()
}

fn drop(why: Option<&str>, dup: Option<&str>) -> Verb {
    Verb::Drop {
        raw: RAW.into(),
        why: why.map(Into::into),
        dup: dup.map(Into::into),
    }
}

#[test]
fn the_feed_parses_and_focus_rows_become_a_count() {
    let f = Fake {
        out: Ok(
            r#"{"today":"2026-11-04","projects":[{"profile":"bnb","project":"demo","dir":"/d","version":"v1.0.0","open":1,"agent_open":0,"inbox":2}],
                "rows":[{"profile":"personal","project":null,"owner":null,"state":"open","priority":"high","text":"x","tags":[],"sheet":"/n","line":4,"raw":"- [ ] x","later":"kept out"},
                {"profile":"personal","project":null,"owner":null,"state":"doing","priority":"low","text":"z","sheet":"/n","line":5,"raw":"- [/] z"},
                {"profile":"bnb","project":"demo","owner":"human","state":"open","priority":"low","id":"de-3","text":"y","filed":"2026-11-04","sheet":"/s","line":9,"raw":"- [ ] y"}]}"#,
        ),
        calls: RefCell::default(),
    };
    let feed = feed(&f).unwrap();
    assert_eq!(feed.projects[0].version.as_deref(), Some("v1.0.0"));
    assert_eq!(
        feed.focus,
        [FocusOpen {
            profile: "personal".into(),
            open: 2
        }]
    );
    assert_eq!(feed.rows.len(), 1, "no focus row is left among the rows");
    // what the Filed today card reads
    assert_eq!(feed.day, "2026-11-04");
    assert_eq!(feed.projects[0].inbox, 2);
    assert_eq!(feed.rows[0].id.as_deref(), Some("de-3"));
    assert_eq!(feed.rows[0].filed.as_deref(), Some("2026-11-04"));
    assert_eq!(f.calls.borrow()[0], ["notes", "board", "--json"]);
    let bad = Fake {
        out: Ok("not json"),
        calls: RefCell::default(),
    };
    assert!(feed_err(&bad).contains("notes board --json"));
}

fn feed_err(f: &Fake) -> String {
    feed(f).unwrap_err()
}

#[test]
fn writes_name_the_owner_and_pass_the_row_after_the_separator() {
    assert_eq!(
        argv(&w("human", add("fix the menu", "urgent", Some("v1.2.0")))).unwrap(),
        [
            "notes",
            "ptask",
            "demo",
            "--profile",
            "bnb",
            "add",
            "--to",
            "v1.2.0",
            "--",
            "fix the menu #urgent"
        ]
    );
    assert_eq!(
        argv(&w("agent", add("-lead dash", "normal", None))).unwrap()[5..],
        owned(&["add", "--", "-lead dash"]),
        "normal is no tag"
    );
    assert_eq!(
        argv(&w("agent", add("ship it", "high", None))).unwrap()[5..],
        owned(&["add", "--", "ship it #high"]),
        "high is a tag now that an untagged row is normal"
    );
    // the playtest lane is gone (2026-12-01): no surface writes it
    assert!(argv(&w("playtest", add("ball clips", "low", None)))
        .unwrap_err()
        .contains("human or agent"));
    let done = Verb::Done {
        raw: RAW.into(),
        proof: Some("pr:12".into()),
        unverified: None,
    };
    assert_eq!(
        argv(&w("agent", done)).unwrap()[5..],
        owned(&["--exact", "done", "--proof=pr:12", "--", RAW])
    );
    let done = Verb::Done {
        raw: RAW.into(),
        proof: Some(" ".into()),
        unverified: Some("played it".into()),
    };
    assert_eq!(
        argv(&w("human", done)).unwrap()[5..],
        ["--exact", "done", "--unverified=played it", "--", RAW]
    );
    assert_eq!(
        argv(&w("human", drop(Some("stale"), None))).unwrap()[5..],
        ["--exact", "drop", "--why=stale", "--", RAW]
    );
    assert_eq!(
        argv(&w("human", drop(Some(" "), Some("ar-142")))).unwrap()[5..],
        ["--exact", "drop", "--dup=ar-142", "--", RAW]
    );
}

// Start is the queue's door, not a checkbox: a row started here gets an item, as a fill's does.
#[test]
fn start_goes_through_fleet_dispatch_promote() {
    assert_eq!(
        argv(&w("agent", Verb::Start { raw: RAW.into() })).unwrap(),
        [
            "fleet-dispatch",
            "promote",
            "--project",
            "demo",
            "--profile",
            "bnb",
            "--agent",
            "--raw",
            RAW
        ]
    );
    assert!(!argv(&w("human", Verb::Start { raw: RAW.into() }))
        .unwrap()
        .contains(&"--agent".to_string()));
}

#[test]
fn move_version_and_edit_pass_the_row_after_the_separator() {
    let mv = |project: Option<&str>, to: Option<&str>| {
        Verb::moved(RAW, project.map(String::from), to.map(String::from))
    };
    assert_eq!(
        argv(&w("human", mv(Some("other"), None))).unwrap()[5..],
        ["--exact", "move", "--project", "other", "--", RAW]
    );
    assert_eq!(
        argv(&w("agent", mv(Some("other"), Some("v2.0.0")))).unwrap()[5..],
        owned(&[
            "--exact",
            "move",
            "--project",
            "other",
            "--to",
            "v2.0.0",
            "--",
            RAW
        ])
    );
    assert_eq!(
        argv(&w("human", mv(Some(" "), Some("v1.3.0")))).unwrap()[5..],
        ["--exact", "move", "--to", "v1.3.0", "--", RAW],
        "a blank project is no project"
    );
    assert_eq!(
        argv(&w("human", Verb::Promote { raw: RAW.into() })).unwrap()[5..],
        ["--exact", "promote", "--", RAW]
    );
    assert_eq!(
        argv(&w("agent", Verb::Demote { raw: RAW.into() })).unwrap()[5..],
        owned(&["--exact", "demote", "--", RAW])
    );
    let edit = Verb::new_text(RAW, " -ship it today ");
    assert_eq!(
        argv(&w("human", edit)).unwrap()[5..],
        ["--exact", "edit", "--text=-ship it today", "--", RAW]
    );
}

fn moving(project: Option<&str>, to: Option<&str>, children: &str) -> Verb {
    Verb::Move {
        raw: RAW.into(),
        project: project.map(String::from),
        to: to.map(String::from),
        children: Some(children.into()),
    }
}

#[test]
fn a_move_to_a_project_says_where_its_open_children_go() {
    assert_eq!(
        argv(&w("agent", moving(Some("other"), None, " ar-142 "))).unwrap()[5..],
        owned(&[
            "--exact",
            "move",
            "--project",
            "other",
            "--children",
            "ar-142",
            "--",
            RAW
        ])
    );
    assert_eq!(
        argv(&w("human", moving(Some("other"), None, "drop"))).unwrap()[9..11],
        ["--children", "drop"]
    );
    for bad in [
        moving(None, Some("v1.0.0"), "drop"),
        moving(Some("other"), None, "--all"),
        moving(Some("other"), None, "AR 1"),
        moving(Some("other"), None, "ucp-819-hurt-grunts"),
    ] {
        assert!(argv(&w("human", bad)).is_err());
    }
}

fn editing(text: Option<&str>, append: Option<&str>, detail: &[&str]) -> Verb {
    Verb::Edit {
        raw: RAW.into(),
        text: text.map(String::from),
        append: append.map(String::from),
        detail: detail.iter().map(|d| d.to_string()).collect(),
    }
}

#[test]
fn an_edit_appends_words_or_adds_detail_lines_alone() {
    assert_eq!(
        argv(&w(
            "human",
            editing(None, Some(" -today "), &["see pr:4", " "])
        ))
        .unwrap()[5..],
        [
            "--exact",
            "edit",
            "--append=-today",
            "--detail=see pr:4",
            "--",
            RAW
        ],
        "a blank detail line is none"
    );
    assert_eq!(
        argv(&w("agent", editing(Some(""), None, &["-why: x"]))).unwrap()[5..],
        owned(&["--exact", "edit", "--detail=-why: x", "--", RAW]),
        "a detail line alone is an edit, and a blank text is none"
    );
    for bad in [
        editing(Some("x"), Some("y"), &[]),
        editing(None, None, &[" "]),
        editing(None, None, &["two\nlines"]),
        editing(None, Some("two\nlines"), &[]),
    ] {
        assert!(argv(&w("human", bad)).is_err());
    }
}

#[test]
fn a_reopen_names_the_closed_row_by_its_id_and_why() {
    let reopen = |id: &str, why: &str| Verb::Reopen {
        id: id.into(),
        why: why.into(),
    };
    assert_eq!(
        argv(&w("agent", reopen(" ar-142 ", " -PR was reverted "))).unwrap()[5..],
        owned(&["reopen", "--why=-PR was reverted", "--", "ar-142"])
    );
    for bad in [
        reopen("", "x"),
        reopen("--all", "x"),
        reopen("ucp-819-hurt-grunts", "x"),
        reopen("abcde-1", "x"),
        reopen("ar-142", " "),
        reopen("ar-142", "two\nlines"),
    ] {
        assert!(argv(&w("human", bad)).is_err());
    }
    assert!(argv(&w("playtest", reopen("ar-142", "x"))).is_err());
    let audit = w("agent", reopen("ar-142", "reverted")).audit_entry("me", "web");
    assert_eq!(audit.verb, "board.reopened");
}

#[test]
fn priority_is_a_tag_add_of_one_level_and_refuses_any_other_word() {
    let verb = |p: &str| set_priority(RAW, p).unwrap();
    assert_eq!(
        argv(&w("agent", verb(" #urgent "))).unwrap()[5..],
        owned(&["--exact", "tag", "--add=urgent", "--", RAW])
    );
    assert_eq!(
        argv(&w("human", verb("low"))).unwrap()[5..],
        ["--exact", "tag", "--add=low", "--", RAW]
    );
    for bad in ["", "medium", "p0", "size/s", "high low", "-high"] {
        assert!(set_priority(RAW, bad).is_none(), "{bad}");
    }
}

#[test]
fn tag_passes_each_tag_as_a_glued_flag_and_refuses_what_is_not_one() {
    let tag = |add: &[&str], remove: &[&str]| Verb::Tag {
        raw: RAW.into(),
        add: add.iter().map(|t| t.to_string()).collect(),
        remove: remove.iter().map(|t| t.to_string()).collect(),
    };
    assert_eq!(
        argv(&w("agent", tag(&["#size/m", "requested"], &["ai"]))).unwrap()[5..],
        owned(&[
            "--exact",
            "tag",
            "--add=size/m",
            "--add=requested",
            "--remove=ai",
            "--",
            RAW
        ])
    );
    for bad in [
        tag(&[], &[]),
        tag(&["two words"], &[]),
        tag(&["-x"], &[]),
        tag(&["v1.2.0"], &[]),
        tag(&[""], &[]),
    ] {
        assert!(argv(&w("human", bad)).is_err());
    }
}

#[test]
fn writes_refuse_what_notes_would_misread() {
    let gone = |raw: &str| Verb::Drop {
        raw: raw.into(),
        why: Some("stale".into()),
        dup: None,
    };
    let bad = [
        w("human", drop(None, None)),
        w("human", drop(Some("x"), Some("ar-1"))),
        w("human", drop(Some("two\nlines"), None)),
        w("focus", gone(RAW)),
        w("human", gone("not a row")),
        w("human", gone("- [ ] two\n- [ ] lines")),
        w(
            "human",
            Verb::Start {
                raw: "not a row".into(),
            },
        ),
        w("human", add("x", "medium", None)),
        w("human", add("  ", "high", None)),
        w("human", add("x", "high", Some("next"))),
        w("human", Verb::moved(RAW, None, Some(" ".into()))),
        w("human", Verb::moved(RAW, Some("a b".into()), None)),
        w("human", Verb::moved(RAW, None, Some("next".into()))),
        w("human", Verb::new_text(RAW, "two\nlines")),
        w("human", Verb::new_text("not a row", "x")),
        w(
            "human",
            Verb::Done {
                raw: RAW.into(),
                proof: None,
                unverified: None,
            },
        ),
        w(
            "human",
            Verb::Done {
                raw: RAW.into(),
                proof: Some("pr:1".into()),
                unverified: Some("both".into()),
            },
        ),
        Write {
            project: "--all".into(),
            ..w("human", gone(RAW))
        },
        Write {
            profile: "a b".into(),
            ..w("human", gone(RAW))
        },
    ];
    for b in bad {
        assert!(argv(&b).is_err(), "{b:?}");
    }
}

#[test]
fn a_stale_row_comes_back_as_the_error_and_nothing_else_runs() {
    let f = Fake {
        out: Err("no open task matches"),
        calls: RefCell::default(),
    };
    let e = crate::action_table::run_named(
        "board-write",
        &w("human", drop(Some("stale"), None)).action_args(),
        false,
        &crate::action_table::Ctx::new(&f),
    )
    .unwrap_err();
    assert_eq!(e.to_string(), "no open task matches");
    assert_eq!(f.calls.borrow().len(), 1);
    let none = Fake {
        out: Ok(""),
        calls: RefCell::default(),
    };
    assert!(crate::action_table::run_named(
        "board-write",
        &w("focus", drop(Some("stale"), None)).action_args(),
        false,
        &crate::action_table::Ctx::new(&none)
    )
    .is_err());
    assert!(
        none.calls.borrow().is_empty(),
        "a refused write runs nothing"
    );
}

// The three boards: `mine` (the view Board opens on) is the human sheet's open tasks, `agents` the
// agent board's open rows, `epics` the epics; a row link still finds any row on `mine` (`PIN`).
#[test]
fn board_opens_on_mine_and_agents_and_epics_are_one_chip_each() {
    use crate::table::{Row as _, View};
    let fake = Fake {
        out: Ok(r#"{"today":"2026-11-30","rows":[
                {"project":"ar","owner":"human","id":"ar-1","type":"epic","section":"epics","text":"epic(views): three boards"},
                {"project":"ar","owner":"human","id":"ar-2","section":"backlog","text":"feat(views): mine","parent":"ar-1","tags":["of/ar-1"]},
                {"project":"ar","owner":"human","id":"ar-3","section":"now","state":"doing","text":"fix(notes): started"},
                {"project":"ar","owner":"agent","id":"ar-4","section":"next","text":"feat(views): theirs","parent":"ar-1","tags":["of/ar-1"]},
                {"project":"ar","owner":"agent","id":"ar-5","section":"now","state":"doing","text":"fix(views): running"}],
                "done":[
                {"project":"ar","owner":"human","id":"ar-6","section":"done","state":"done","text":"fix(views): closed"},
                {"project":"ar","owner":"agent","id":"ar-7","section":"done","state":"done","text":"fix(views): shipped"}]}"#),
        calls: RefCell::default(),
    };
    let f = feed(&fake).unwrap();
    let rows = f.board_rows(None);
    let on = |q: &str, s: &str| -> Vec<String> {
        let mut ids: Vec<_> = View::new::<Row>(q, s, "", "")
            .apply(&rows)
            .iter()
            .filter_map(|r| r.id.clone())
            .collect();
        ids.sort();
        ids
    };
    assert_eq!(
        Row::STATES[..8],
        [
            "mine",
            "agents",
            "ready",
            "blocked",
            "scheduled",
            "epics",
            "tree",
            "all"
        ]
    );
    // NEGATIVE CONTROL: at HEAD the first chip was `all`, every owner's tasks open and closed.
    assert_eq!(on("", ""), ["ar-2", "ar-3"], "your open tasks, no epic");
    assert_eq!(
        on("", "mine"),
        on("", ""),
        "the chip by name is the default"
    );
    assert_eq!(
        on("", "agents"),
        ["ar-4", "ar-5"],
        "the agent board's open rows"
    );
    assert_eq!(on("", "epics"), ["ar-1"]);
    assert_eq!(
        on("", "all"),
        ["ar-2", "ar-3", "ar-4", "ar-5", "ar-6", "ar-7"]
    );
    assert_eq!(
        on("id:=ar-4", ""),
        ["ar-4"],
        "a row link finds an agent row"
    );
    assert_eq!(on("id:=ar-1", ""), ["ar-1"], "and an epic");
}

// The AGENTS chip is the tiers line's Today: notes-cli counts it (`board::FeedRow::on_agent_board`)
// and this crate cannot link that one, so both suites read one table and pin their rule to it.
#[test]
fn the_agents_chip_matches_the_shared_agent_board_fixture() {
    use crate::table::View;
    let mut n = 0;
    let rows = include_str!("../../../../../tests/fixtures/agent-board.tsv")
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty());
    for l in rows {
        let [owner, state, ty, gate, want] = l.split('\t').collect::<Vec<_>>()[..] else {
            panic!("five columns: {l}")
        };
        // The feed as notes-cli writes it: an epic's section is `epics`, and a gate is labelled
        // only on a row still open or started.
        let section = match (ty, state) {
            (_, "done") => "done",
            ("epic", _) => "epics",
            _ => "board",
        };
        let row = Row {
            owner: Some(owner.into()),
            state: state.into(),
            r#type: Some(ty.into()),
            section_id: Some(section.into()),
            held_until: (gate.starts_with("at/") && state != "done")
                .then(|| "2099-12-31T00:00".into()),
            parked: gate.starts_with("hold/row-") && state == "open",
            ..Row::default()
        };
        let on = View::new::<Row>("", "agents", "", "").apply(std::slice::from_ref(&row));
        assert_eq!(on.len(), usize::from(want == "1"), "{l}");
        // The Flow backlog is `totals.board.not_started`: the open rows no item picked up, so
        // an open row counts there exactly when the chip counts it. A started row is running's.
        let listed = Row {
            stage: if state == "done" { "done" } else { "backlog" }.into(),
            ..row.clone()
        };
        let q = preset("backlog", "2026-12-08").unwrap();
        let backlog = View::new::<Row>(&q, "", "", "").apply(std::slice::from_ref(&listed));
        assert_eq!(
            backlog.len(),
            usize::from(want == "1" && state == "open"),
            "backlog: {l}"
        );
        // Dispatch started it and the sheet still says open: in no count of rows to start.
        let begun = Row {
            group: Some(RowGroup {
                group: STARTED.into(),
                ..RowGroup::default()
            }),
            ..listed
        };
        let still = View::new::<Row>(&q, "", "", "").apply(std::slice::from_ref(&begun));
        assert_eq!(still.len(), 0, "started: {l}");
        n += 1;
    }
    assert!(n >= 8, "the fixture lost its rows");
}

// notes-cli writes `parked` on each feed row; this crate reads it by that name.
#[test]
fn a_feed_rows_parked_field_is_read_and_defaults_off() {
    let on: Row = serde_json::from_str(r#"{"parked":true}"#).unwrap();
    let off: Row = serde_json::from_str("{}").unwrap();
    assert!(on.parked && !off.parked);
}

// Who does a row is its `owner` (its `#owner/` tag, else the human's; ar-7683 P7): the `mine` and
// `agents` chips, the OWNER column and the `owner:` query key read that one field.
#[test]
fn the_owner_decides_mine_and_agents() {
    use crate::table::{Row as _, View};
    let fake = Fake {
        out: Ok(r#"{"today":"2026-12-07","rows":[
                {"project":"ar","id":"ar-1","section":"next","text":"fix(a): agent owner","owner":"agent"},
                {"project":"ar","id":"ar-2","section":"next","text":"fix(a): human owner","owner":"human"},
                {"project":"ar","id":"ar-3","section":"next","text":"fix(a): human owner","owner":"human"},
                {"project":"ar","id":"ar-4","section":"next","text":"fix(a): agent owner","owner":"agent"}]}"#),
        calls: RefCell::default(),
    };
    let f = feed(&fake).unwrap();
    let rows = f.board_rows(None);
    let on = |q: &str, s: &str| -> Vec<String> {
        let mut ids: Vec<_> = View::new::<Row>(q, s, "", "")
            .apply(&rows)
            .iter()
            .filter_map(|r| r.id.clone())
            .collect();
        ids.sort();
        ids
    };
    assert_eq!(on("", "mine"), ["ar-2", "ar-3"]);
    assert_eq!(on("", "agents"), ["ar-1", "ar-4"]);
    assert_eq!(on("owner:agent", "all"), ["ar-1", "ar-4"], "the query key");
    assert_eq!(on("-owner:agent", "all"), ["ar-2", "ar-3"]);
    assert_eq!(f.rows[0].val("owner"), Val::Text("agent".into()));
    assert!(f.rows[0].on_board() && f.rows[3].on_board());
    // NEGATIVE CONTROL: no row names a sheet any more, so `lane` is no column.
    assert_eq!(f.rows[0].val("lane"), Val::None);
    assert!(Row::FACETS.contains(&"owner") && !Row::FACETS.contains(&"lane"));
}

// The tree chip: per project, each epic then the rows under it, a story's subtasks under the
// story, siblings in sheet order, then the rows under no epic; done rows and other projects'
// parents never place an open row.
/// Two epics with a story and a subtask, loose rows, a row under a closed epic, one under a
/// parent on no sheet, one under a plain row, a cycle of `#of/` links and another project's row.
fn tree_feed() -> Feed {
    let fake = Fake {
        out: Ok(r#"{"today":"2026-12-07","rows":[
                {"project":"ar","owner":"agent","id":"ar-9","section":"next","rank":1,"text":"fix(x): loose"},
                {"project":"ar","owner":"agent","id":"ar-5","section":"next","rank":2,"text":"feat(x): subtask","parent":"ar-3"},
                {"project":"ar","owner":"human","id":"ar-1","type":"epic","section":"epics","rank":5,"text":"epic(x): one"},
                {"project":"ar","owner":"human","id":"ar-2","type":"epic","section":"epics","rank":3,"text":"epic(y): two"},
                {"project":"ar","owner":"agent","id":"ar-3","section":"now","rank":9,"text":"feat(x): story","parent":"ar-1"},
                {"project":"ar","owner":"human","id":"ar-4","section":"next","rank":1,"text":"feat(x): second story","parent":"ar-1"},
                {"project":"ar","owner":"agent","id":"ar-6","section":"next","rank":4,"text":"feat(y): under two","parent":"ar-2"},
                {"project":"ar","owner":"agent","id":"ar-8","section":"next","rank":3,"text":"feat(x): elsewhere","parent":"zz-1"},
                {"project":"ar","owner":"agent","id":"ar-11","section":"next","rank":6,"text":"feat(z): under a closed epic","parent":"ar-10"},
                {"project":"ar","owner":"agent","id":"ar-12","section":"next","rank":7,"text":"fix(c): loop a","parent":"ar-13"},
                {"project":"ar","owner":"agent","id":"ar-13","section":"next","rank":8,"text":"fix(c): loop b","parent":"ar-12"},
                {"project":"ar","owner":"agent","id":"ar-14","section":"next","rank":5,"text":"fix(d): plain root"},
                {"project":"ar","owner":"agent","id":"ar-15","section":"next","rank":2,"text":"fix(d): under a plain root","parent":"ar-14"},
                {"project":"ab","owner":"agent","id":"ab-1","section":"next","rank":1,"text":"fix(o): another project"}],
                "done":[
                {"project":"ar","owner":"human","id":"ar-10","type":"epic","section":"done","state":"done","text":"epic(z): shipped"},
                {"project":"ar","owner":"agent","id":"ar-7","section":"done","state":"done","text":"feat(x): closed","parent":"ar-1"}]}"#),
        calls: RefCell::default(),
    };
    feed(&fake).unwrap()
}

#[test]
fn the_tree_chip_lists_each_projects_open_rows_epic_story_subtask() {
    use crate::table::View;
    let f = tree_feed();
    let rows = f.board_rows(None);
    let view = View::new::<Row>("", "tree", "", "");
    assert!(view.sorted::<Row>(), "Board names each row's section");
    let tree: Vec<(String, usize)> = view
        .apply(&rows)
        .iter()
        .map(|r| (r.id.clone().unwrap(), r.depth))
        .collect();
    let want = [
        ("ab-1", 0),
        ("ar-2", 0),
        ("ar-6", 1),
        ("ar-1", 0),
        ("ar-3", 1),
        ("ar-5", 2),
        ("ar-4", 1),
        ("ar-11", 1),
        ("ar-9", 0),
        ("ar-8", 0),
        ("ar-14", 0),
        ("ar-15", 1),
        ("ar-12", 0),
        ("ar-13", 0),
    ];
    let got: Vec<(&str, usize)> = tree.iter().map(|(i, d)| (i.as_str(), *d)).collect();
    // A closed epic is not on the chip, but its open row still hangs one level under it; a parent
    // in no sheet or a cycle of #of/ links leaves a row loose, and a row under a loose row lists
    // with it, not in the epics' run.
    assert_eq!(got, want);
    // NEGATIVE CONTROL: a sort the human picks wins over the tree's own order.
    let by_id: Vec<String> = View::new::<Row>("", "tree", "id", "asc")
        .apply(&rows)
        .iter()
        .filter_map(|r| r.id.clone())
        .collect();
    assert_eq!(by_id[0], "ab-1");
    assert_eq!(by_id[1], "ar-1");
    assert!(!View::new::<Row>("", "all", "", "").sorted::<Row>());
    // The owner query narrows the tree like any chip.
    let human: Vec<String> = View::new::<Row>("owner:human", "tree", "", "")
        .apply(&rows)
        .iter()
        .filter_map(|r| r.id.clone())
        .collect();
    assert_eq!(human, ["ar-2", "ar-1", "ar-4"]);
}

/// An open row no pass has placed.
fn sheet_row(owner: &str) -> Row {
    Row {
        owner: Some(owner.into()),
        state: "open".into(),
        ..Row::default()
    }
}

/// An open agent row dispatch put in `group`, for `reason` over `on`.
fn grouped(group: &str, reason: &str, on: &str) -> Row {
    Row {
        group: Some(RowGroup {
            group: group.into(),
            reason: reason.into(),
            on: on.into(),
        }),
        ..sheet_row("agent")
    }
}

#[test]
fn each_group_s_chip_lists_the_rows_its_count_shows_and_each_row_says_why() {
    use crate::table::{Row as _, Val, View};
    let rows = vec![
        grouped(READY, "", ""),
        grouped(BLOCKED, "row", "ar-12"),
        grouped(BLOCKED, "ask", ""),
        grouped(SCHEDULED, "date", "2026-12-31/0900"),
        grouped(STARTED, "", ""),
        grouped("unsorted", "", ""),
        // A group on a human's row, a closed row or an epic counts nowhere, as in the total.
        Row {
            owner: Some("human".into()),
            ..grouped(BLOCKED, "row", "ar-12")
        },
        Row {
            state: "done".into(),
            ..grouped(READY, "", "")
        },
        Row {
            section_id: Some("epics".into()),
            ..grouped(READY, "", "")
        },
    ];
    let chips = View::new::<Row>("", "", "", "").states(&rows);
    for (chip, n) in [(READY, 1), (BLOCKED, 2), (SCHEDULED, 1)] {
        let counted = chips.iter().find(|c| c.state == chip).map(|c| c.n);
        let listed = View::new::<Row>("", chip, "", "").apply(&rows);
        assert_eq!((counted, listed.len()), (Some(n), n), "{chip}");
        assert!(listed
            .iter()
            .all(|r| r.val("state") == Val::Text(chip.into())));
    }
    let when: Vec<String> = rows[..5].iter().map(Row::when).collect();
    assert_eq!(
        when,
        [
            "",
            "waiting on another row: ar-12",
            "waiting on your answer",
            "starts 12-31 09:00",
            ""
        ]
    );
    assert_eq!(rows[4].state_word(), "doing", "its queue item is live");
}

#[test]
fn a_group_dispatch_could_not_give_has_no_chip_and_says_why_but_a_true_0_shows() {
    use crate::table::View;
    let chips = |rows: &[Row]| {
        let all = View::new::<Row>("", "", "", "").states(rows);
        (all.iter().map(|c| c.state.to_string()))
            .filter(|c| [READY, BLOCKED, SCHEDULED].contains(&c.as_str()))
            .count()
    };
    assert_eq!(chips(&[sheet_row("agent")]), 0, "no record: never a 0");
    assert_eq!(chips(&[grouped(STARTED, "", "")]), 3);
    assert_eq!(chips(&[grouped(READY, "", ""), sheet_row("agent")]), 3);
    assert_eq!(chips(&[sheet_row("human")]), 3);

    let feed = |board: serde_json::Value| -> Feed {
        serde_json::from_value(serde_json::json!({
            "errors": ["the stats: no file"],
            "totals": {"board": board},
        }))
        .unwrap()
    };
    let says = |f: Feed| -> Vec<String> { f.unread().iter().map(|e| e.full().into()).collect() };
    let stats = "no forecast or queue state: the stats: no file";
    let why = "ready, blocked and scheduled are not counted: the record is 70 minutes old";
    assert_eq!(
        says(feed(
            serde_json::json!({"why": "the record is 70 minutes old"})
        )),
        [stats, why]
    );
    assert_eq!(says(feed(serde_json::json!({"sorted": {}}))), [stats]);
}
