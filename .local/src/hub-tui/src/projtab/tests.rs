use super::*;
use crate::fit::plain;
use hub_core::display::Shown;
use hub_core::projects::Progress;

pub fn fixture() -> Projects {
    let card = |name: &str, done: u32, open: u32| Card {
        profile: "personal".into(),
        project: name.into(),
        stage: "alpha".into(),
        version: Some("v0.0.1".into()),
        goal: Shown::note("the human can see where each project is"),
        progress: Progress {
            open,
            done,
            open_weight: open,
            done_weight: done,
            closed_7d: 2,
            closed_28d: 4,
            closed_weight_7d: 2,
            closed_weight_28d: 4,
            filed_weight_28d: 0,
            last_closed: Some("2026-11-04".into()),
        },
        state: if done > 0 {
            projects::ON_TRACK
        } else {
            projects::FLOW
        }
        .into(),
        // A window committing what the version holds, due in 7 days; `demo` has none.
        window: (done > 0).then(|| projects::Window {
            due: Some("2026-11-12".into()),
            committed: done + open,
            delivered: done,
            open,
            days_left: Some(7),
            ..Default::default()
        }),
        status: projects::Status::of(
            "landed the cards",
            &serde_json::from_str(r#"{"done":"the arena (#9).","needs":"nothing."}"#).unwrap(),
        ),
        status_date: "2026-11-05".into(),
        // `garden` grew by 120 points this week; `demo` has no day-log reading.
        board_7d: (done > 0).then_some(hub_core::board_flow::BoardFlow {
            opened: 150,
            done: 20,
            dropped: 10,
            net: 120,
        }),
        ..Default::default()
    };
    Projects {
        cards: vec![card("garden", 3, 1), card("demo", 0, 2)],
        unlinked: vec![Shown::note("dotfiles: fix the hook")],
        errors: vec![],
        board_open: Some(4),
        board_7d: None,
        ..Default::default()
    }
}

fn a_page() -> Page {
    Page {
        project: "garden".into(),
        space: None,
        releases: None,
        sprint_past: vec![],
        alerts: None,
        checks: None,
        check_groups: vec![],
        flow_line: Some(Shown::note(
            "ideas 3 | briefs 1 | plans 1 | epics 2 | rows 5 | landed 1 | verified 0",
        )),
        systems: vec![
            hub_core::page::System {
                id: "ui".into(),
                head: Shown::sub("ui  25%  1 feature, 0 done  criteria 5 of 7"),
                percent: Some(25),
                epics: vec![hub_core::page::EpicLine {
                    id: "gm-1".into(),
                    line: Shown::note("Menus 25% [rows] brief yes plan 1 of 3 rows 2 of 4 behind"),
                    behind: true,
                }],
                closed: "+1 closed, 1 verified".into(),
                wave: None,
                ..Default::default()
            },
            hub_core::page::System {
                id: "ci".into(),
                head: Shown::sub("ci  criteria 1 of 2"),
                ..Default::default()
            },
        ],
        systems_says: Shown::sub("2 systems, 1 open epics (2 rows with no epic)"),
        next_says: Shown::sub("beta  4 of 12 met, 1 failing, 1 human, 6 not checkable yet"),
        gate: None,
        next_rows: vec![hub_core::page::Requirement {
            stage: "beta".into(),
            result: "FAIL".into(),
            requirement: Shown::note("a soak test"),
        }],
        shipped_says: Shown::sub("none yet"),
        shipped: vec![],
        need_groups: vec![hub_core::page::NeedGroup {
            kind: "verify".into(),
            says: Shown::note("1 epic landed with no live proof"),
            items: vec![Shown::note("Saves (4 of 4 rows landed)")],
        }],
        need_count: 1,
        timeline: Some(hub_core::timeline::Timeline {
            says: Shown::note("7d: 1 commit (1 red on CI)"),
            lines: vec![hub_core::timeline::Line {
                line: Shown::note_lines("14:02  commit  fix(web): keep the cart (#12)  CI red"),
                level: hub_core::releases::Level::Bad,
                url: String::new(),
            }],
            older: 3,
            notes: vec![Shown::note("PRs: the origin is not GitHub")],
        }),
        errors: vec![Shown::note("project-stage-check --systems: exited 2")],
        ..Default::default()
    }
}

fn draw(c: &Card, pg: Option<&Page>, pv: &ProjView) -> Vec<String> {
    open_lines(c, pg, None, None, pv, Palette { no_color: true }, 200)
        .0
        .iter()
        .map(plain)
        .collect()
}

/// IN FLIGHT carries the agent board and epic counts once the feed joined them in.
#[test]
fn in_flight_carries_the_board_and_epic_counts_once_the_feed_joined_them() {
    let pr = fixture();
    let mut pg = a_page();
    pg.build.rows = vec![deliverable("garden", "gm-1", "Menus", "ui", "behind")];
    let mut tiered = pr.cards[0].clone();
    tiered.agent_tiers = Some(hub_core::tasks::Tiers {
        words: Some(Shown::note(
            "Sprint 12/71 | Today 75 | Release epics 2 | Epic backlog 5",
        )),
        ..Default::default()
    });
    let t = draw(&tiered, Some(&pg), &ProjView::default()).join("\n");
    assert!(
            t.contains("IN FLIGHT  0 running, 0 waiting, 0 queued; 0 rows #requested, 0 in the inbox; Sprint 12/71 | Today 75 | Release epics 2 | Epic backlog 5"),
            "{t}"
        );
}

#[test]
fn the_opened_card_is_a_header_an_inner_strip_and_overview_with_needs_you_first() {
    let pr = fixture();
    let mut pg = a_page();
    pg.build.rows = vec![deliverable("garden", "gm-1", "Menus", "ui", "behind")];
    let pv = ProjView::default();
    let l = draw(&pr.cards[0], Some(&pg), &pv);
    assert_eq!(l[0], "Projects > garden  on track  personal, alpha");
    assert_eq!(l[2], "  goal     the human can see where each project is");
    assert!(l[3].starts_with("  flow     ideas 3 | briefs 1"), "{l:?}");
    assert!(l[4].starts_with("  next     beta 4 of 12 met"), "{l:?}");
    assert_eq!(l[5], "  project-stage-check --systems: exited 2");
    // An untyped project has no department tabs, so its strip has no break.
    assert_eq!(
            l[7],
            "[Overview 1] Sprint  Board  Deliverables  Releases  Stage  Activity  Knowledge   <- -> switch"
        );
    let body = l[9..].join("\n");
    assert!(
        body.starts_with("NEEDS YOU  1  F lists them\n  1 epic landed with no live proof\n"),
        "{body}"
    );
    // Nor does it wait on departments it does not have.
    assert!(!body.contains("departments"), "{body}");
    assert!(
        !body.contains("Saves (4 of 4"),
        "F lists the items:\n{body}"
    );
    assert!(body.contains("SYSTEMS  2 systems, 1 open epics"), "{body}");
    // IN FLIGHT carries the agent board and epic counts once the feed joined them in.
    assert!(!body.contains("Epic backlog"), "no feed, no tiers:\n{body}");
    // In flight is a linked count to the Queue filtered to the project, never a table.
    let mut busy = pr.cards[0].clone();
    busy.running = vec![hub_core::home::Running {
        slug: "s1".into(),
        title: Shown::name("wire the bar"),
        project: busy.project.clone(),
        ..Default::default()
    }];
    let flight = draw(&busy, Some(&pg), &pv).join("\n");
    assert!(
        flight.contains(&format!(
            "In flight: 1 running -> Flow (project:{0})  (hub --tab flow --q 'project:{0}')",
            busy.project
        )),
        "{flight}"
    );
    assert!(
        !flight.contains("wire the bar") && !flight.contains("PHASE"),
        "the running table is the Queue's: {flight}"
    );
    assert!(
        !body.contains("Menus"),
        "no epic or task lines on Overview:\n{body}"
    );
    let open = draw(
        &pr.cards[0],
        Some(&pg),
        &ProjView {
            needs: true,
            ..Default::default()
        },
    );
    assert!(
        open.iter().any(|l| l == "      Saves (4 of 4 rows landed)"),
        "{open:?}"
    );

    let mut watched = a_page();
    watched.alerts = Some(hub_core::releases::Badge::new(
        "2 watches, 1 firing",
        hub_core::releases::Level::Bad,
    ));
    assert!(
        draw(&pr.cards[0], Some(&watched), &pv)
            .iter()
            .any(|l| l == "  alerts   2 watches, 1 firing (A opens)"),
        "the count line leads to Alerts"
    );
    watched.checks = Some(hub_core::releases::Badge::new(
        "Partial outage: api",
        hub_core::releases::Level::Bad,
    ));
    let lines = draw(&pr.cards[0], Some(&watched), &pv);
    let at = |want: &str| lines.iter().position(|l| l.starts_with(want));
    assert!(
        lines
            .iter()
            .any(|l| l == "  checks   Partial outage: api (R opens)"),
        "the checks line leads to the app's page under Releases: {lines:?}"
    );
    assert!(at("  checks").unwrap() < at("  alerts").unwrap());
    let reading = draw(&pr.cards[0], None, &pv);
    assert!(reading.contains(&"  reading the page...".to_string()));
    assert!(
        reading
            .last()
            .unwrap()
            .starts_with("  Agent note (model-written, 2026-11-05)"),
        "{reading:?}"
    );
    let mut c = pr.cards[0].clone();
    c.goal = Shown::default();
    assert_eq!(draw(&c, None, &pv)[2], "  goal     no goal set");
    c.versions = vec![projects::VersionEpics {
        version: "v0.3.0".into(),
        epics: 2,
        done_weight: 5,
        total_weight: 20,
    }];
    let l = draw(&c, None, &pv);
    assert_eq!(l[3], "  epics    v0.3.0: 2 open epics, 5 of 20 points done");
    assert!(l[1].ends_with(", no target"), "{l:?}");
}

#[test]
fn each_inner_tab_draws_its_own_part_and_rows_leaves_the_body_to_the_rows() {
    let pr = fixture();
    let mut pg = a_page();
    pg.build.rows = vec![deliverable("garden", "gm-1", "Menus", "ui", "behind")];
    let at = |inner| {
        draw(
            &pr.cards[0],
            Some(&pg),
            &ProjView {
                inner,
                ..Default::default()
            },
        )
        .join("\n")
    };
    let rows = at(ROWS);
    assert!(rows.ends_with("<- -> switch\n"), "{rows}");
    let build = at(DELIVERABLES);
    assert!(
        build.contains("Menus") && !build.contains("NEEDS YOU"),
        "{build}"
    );
    let stage = at("stage");
    assert!(
        stage.contains("NEXT STAGE  beta") && stage.contains("  FAIL   a soak test (beta)"),
        "{stage}"
    );
    let act = at("activity");
    for s in [
            "SHIPPED  none yet",
            "TIMELINE  7d: 1 commit (1 red on CI)\n  PRs: the origin is not GitHub\n  14:02  commit  fix(web): keep the cart (#12)  CI red\n  +3 older",
            "AGENT NOTE  model-written, 2026-11-05\n  landed the cards\n  Done       the arena (#9).\n  Needs you  nothing.",
        ] {
            assert!(act.contains(s), "{s} in {act}");
        }
    // The Overview (the Prefix+p preview) folds the note to its one labelled line, last.
    let over = at(OVERVIEW);
    assert!(
        over.trim_end()
            .ends_with("\n  Agent note (model-written, 2026-11-05)  landed the cards"),
        "{over}"
    );
    assert!(!over.contains("Needs you  nothing"), "{over}");
    assert!(!over.contains("AGENT NOTE"), "{over}");
    // No note: the line still says so.
    let mut bare = pr.cards[0].clone();
    bare.status = projects::Status::default();
    let none = draw(&bare, Some(&pg), &ProjView::default()).join("\n");
    assert!(none.trim_end().ends_with("\n  Agent note none"), "{none}");
}

#[test]
fn knowledge_lists_the_projects_docs_asks_and_queue_and_says_so_when_unread() {
    let pr = fixture();
    let mut pg = a_page();
    let at = |pg: &Page| {
        draw(
            &pr.cards[0],
            Some(pg),
            &ProjView {
                inner: "knowledge",
                ..Default::default()
            },
        )
        .join("\n")
    };
    let none = at(&pg);
    assert!(
        none.contains("the knowledge space could not be read"),
        "{none}"
    );
    pg.space = Some(
            serde_json::from_value(serde_json::json!({
                "project": "garden",
                "status": {"headline": "beta next", "date": "2026-11-20"},
                "cadence": {"target_days": 14, "measured_days": 16, "cuts": 8, "due_on": "2026-12-02"},
                "tracker": {"system": "github", "urls": ["https://example.test/garden"]},
                "lab": {"docs": [{"path": "docs/briefs/menu.md", "title": "Menu brief", "modified": "2026-11-01"}]},
                "repo": {"repo": "garden", "docs": [], "adrs": [{"path": "docs/adr/0001.md", "title": "Use SQLite"}]},
                "agent": {"plans": [{"path": "garden/plan.md", "title": "Plan"}], "lessons": {"path": "garden.md", "count": 3}},
                "knowledge": [{"path": "projects/garden.md", "title": "Garden", "why": "frontmatter"}]
            }))
            .unwrap(),
        );
    let k = at(&pg);
    for s in [
        "STATUS  2026-11-20\n  beta next",
        "CADENCE  every 14 days promised, 16 measured over 8 cuts, due 2026-12-02",
        "  docs/briefs/menu.md  Menu brief  2026-11-01",
        "ADRS  1",
        "  docs/adr/0001.md  Use SQLite",
        "LESSONS  3  garden.md",
        "frontmatter projects/garden.md  Garden",
        "OPEN ASKS  0",
        "QUEUE  0",
    ] {
        assert!(k.contains(s), "{s} in {k}");
    }
    // Home's Needs you is the one list of asks: the space counts them and lists none.
    pg.space.as_mut().unwrap().asks = vec![hub_core::boards::Ask {
        id: "a1".into(),
        title: Shown::name("Which menu ships first?"),
        ..Default::default()
    }];
    let k = at(&pg);
    assert!(k.contains("OPEN ASKS  1  on Home's Needs you"), "{k}");
    assert!(!k.contains("Which menu ships first?"), "{k}");
}

#[test]
fn left_right_step_the_inner_tabs_and_enter_walks_overview_to_deliverables_to_rows() {
    let pr = fixture();
    let mut pg = a_page();
    pg.build.rows = vec![
        deliverable("garden", "gm-1", "Menus", "ui", "behind"),
        deliverable("garden", "gm-2", "Pipelines", "ci", ""),
    ];
    let (mut pv, mut tv) = (ProjView::default(), TaskView::default());
    pv.open(&mut tv, &pr.cards[0]);
    assert_eq!(pv.inner, OVERVIEW);
    assert!(
        !pv.rows_shown(&tv),
        "the rows are an inner tab of an opened project"
    );
    let k = |c| KeyEvent::from(c);
    assert!(pv.page_key(&mut tv, k(KeyCode::Right), Some(&pg), None, 10));
    assert_eq!(pv.inner, SPRINT, "Sprint follows Overview");
    assert!(pv.page_key(&mut tv, k(KeyCode::Right), Some(&pg), None, 10));
    assert!(pv.rows_shown(&tv));
    assert!(pv.page_key(&mut tv, k(KeyCode::Left), Some(&pg), None, 10));
    assert!(pv.page_key(&mut tv, k(KeyCode::Left), Some(&pg), None, 10));
    assert!(pv.page_key(&mut tv, k(KeyCode::Left), Some(&pg), None, 10));
    assert_eq!(
        pv.inner, "knowledge",
        "Left from the first wraps to the last"
    );
    pv.inner = OVERVIEW;

    // j picks the second system; Enter opens Deliverables filtered to it.
    assert!(pv.page_key(&mut tv, k(KeyCode::Char('j')), Some(&pg), None, 10));
    assert!(pv.page_key(&mut tv, k(KeyCode::Char('j')), Some(&pg), None, 10));
    assert_eq!(pv.sys, 1, "j stops at the last system");
    let (_, sel) = open_lines(
        &pr.cards[0],
        Some(&pg),
        None,
        None,
        &pv,
        Palette { no_color: true },
        200,
    );
    let l = draw(&pr.cards[0], Some(&pg), &pv);
    assert!(l[sel.unwrap()].starts_with("ci "), "{l:?}");
    assert!(pv.page_key(&mut tv, k(KeyCode::Enter), Some(&pg), None, 10));
    assert_eq!((pv.inner, pv.bv.view.q.as_str()), (DELIVERABLES, "sys:ci"));
    assert!(
        pv.dv.is_default(),
        "the list's Deliverables keep their own view"
    );
    let s = draw(&pr.cards[0], Some(&pg), &pv).join("\n");
    assert!(s.contains("Pipelines") && !s.contains("Menus"), "{s}");

    // Esc clears Deliverables' filter; Enter on an epic opens Rows searched to it.
    assert!(pv.page_key(&mut tv, k(KeyCode::Esc), Some(&pg), None, 10));
    assert!(pv.bv.is_default());
    assert!(
        !pv.page_key(&mut tv, k(KeyCode::Esc), Some(&pg), None, 10),
        "then Esc goes back"
    );
    assert!(pv.page_key(&mut tv, k(KeyCode::Enter), Some(&pg), None, 10));
    assert_eq!((pv.inner, tv.table.view.q.as_str()), (ROWS, "tag:=of/gm-1"));

    // F lists Needs you's items on Overview; with no page read the keys wait.
    pv.inner = OVERVIEW;
    assert!(pv.page_key(&mut tv, k(KeyCode::Char('F')), Some(&pg), None, 10));
    assert!(pv.needs);
    assert!(!pv.page_key(&mut tv, k(KeyCode::Char('F')), None, None, 10));
    pv.open(&mut tv, &pr.cards[1]);
    assert_eq!((pv.inner, pv.needs, pv.sys), (OVERVIEW, false, 0));
    pv.go(&mut tv, &pr.cards, "garden/stage");
    assert_eq!(pv.inner, "stage");
}

#[test]
fn releases_draws_the_line_first_and_f_lists_the_legacy_fold() {
    use hub_core::project_releases::{AppLine, Version};
    let pr = fixture();
    let mut pg = a_page();
    let v = |n: &str, line: &str| Version {
        version: n.into(),
        status: "released".into(),
        line_text: Shown::sub(line),
        ..Default::default()
    };
    let a = |n: &str, line: &str| AppLine {
        app: n.into(),
        status_text: Shown::chip("live"),
        line_text: Shown::sub(line),
        ..Default::default()
    };
    pg.release_tab.versions = vec![
        v("v0.6.0", "on the line"),
        v("v0.5.9", "cut outside the release flow"),
    ];
    pg.release_tab.apps = vec![a("garden-web", "from v0.5.0")];
    pg.release_tab.legacy_versions = vec![v("v0.1.0", "before the line")];
    pg.release_tab.legacy_apps = vec![a("garden-old", "no line")];
    pg.release_tab.legacy_says = Shown::note("1 versions, 1 apps");
    pg.release_tab.line_text = Shown::sub("line from v0.5.0");
    let (mut pv, mut tv) = (ProjView::default(), TaskView::default());
    pv.open(&mut tv, &pr.cards[0]);
    pv.go(&mut tv, &pr.cards, "garden/releases");
    assert_eq!(pv.inner, "releases");
    let s = draw(&pr.cards[0], Some(&pg), &pv).join("\n");
    let at = |t: &str| s.find(t).unwrap_or_else(|| panic!("{t} in {s}"));
    assert!(at("v0.6.0") < at("v0.5.9") && at("v0.5.9") < at("APPS"));
    assert!(s.contains("cut outside the release flow") && s.contains("line from v0.5.0"));
    assert!(at("APPS") < at("garden-web") && at("garden-web") < at("LEGACY"));
    assert!(s.contains("F lists them"), "{s}");
    assert!(
        !s.contains("v0.1.0") && !s.contains("garden-old"),
        "the fold is shut: {s}"
    );

    let k = |c| KeyEvent::from(c);
    assert!(pv.page_key(&mut tv, k(KeyCode::Char('F')), Some(&pg), None, 10));
    let s = draw(&pr.cards[0], Some(&pg), &pv).join("\n");
    assert!(s.contains("v0.1.0") && s.contains("garden-old") && s.contains("F folds them"));
    pv.open(&mut tv, &pr.cards[0]);
    assert!(!pv.legacy, "a project opens with its fold shut");

    // Nothing legacy: no fold at all.
    pg.release_tab.legacy_versions.clear();
    pg.release_tab.legacy_apps.clear();
    pv.go(&mut tv, &pr.cards, "garden/releases");
    let s = draw(&pr.cards[0], Some(&pg), &pv).join("\n");
    assert!(!s.contains("LEGACY"), "{s}");
}

fn key(c: char) -> KeyEvent {
    KeyEvent::from(KeyCode::Char(c))
}

fn enter() -> KeyEvent {
    KeyEvent::from(KeyCode::Enter)
}

#[test]
fn enter_opens_the_selected_project_a_search_opens_every_row_and_a_name_opens_its_project() {
    let pr = fixture();
    let (mut pv, mut tv) = (ProjView::default(), TaskView::default());
    for _ in 0..3 {
        assert!(pv.key(&mut tv, key('j'), &pr.cards, 10));
    }
    assert_eq!(pv.table.sel, 1, "j stops at the last row");
    pv.key(&mut tv, enter(), &pr.cards, 10);
    assert!(pv.open);
    assert_eq!(tv.project, Some(("personal".into(), "demo".into())));
    pv.close(&mut tv);
    assert!(!pv.open);
    assert_eq!(pv.table.sel, 1, "back on the row it opened");
    assert!(
        !pv.key(&mut tv, key('a'), &pr.cards, 10),
        "every row is Tasks'"
    );
    pv.open_rows(&mut tv, "table");
    assert!(!pv.open, "the bare tab is no search");
    pv.open_rows(&mut tv, "id:=ar-1");
    assert!(pv.open && tv.project.is_none());
    assert_eq!(
        (tv.table.view.state.as_str(), tv.table.view.q.as_str()),
        ("", "id:=ar-1")
    );
    assert_eq!(
        pv.table.sel, 1,
        "every row leaves the selection where it was"
    );
    pv.open_rows(&mut tv, "Agents");
    assert_eq!(
        (tv.table.view.state.as_str(), tv.table.view.q.as_str()),
        ("agents", "")
    );
    pv.open_rows(&mut tv, "water");
    assert_eq!(
        (tv.table.view.state.as_str(), tv.table.view.q.as_str()),
        ("all", "water")
    );
    pv.close(&mut tv);
    assert!(!pv.key(&mut tv, key('z'), &pr.cards, 10));

    pv.go(&mut tv, &pr.cards, "personal/Garden");
    assert_eq!(
        (pv.table.sel, tv.project.clone()),
        (0, Some(("personal".into(), "garden".into())))
    );
    pv.go(&mut tv, &pr.cards, "menu");
    assert_eq!(
        (tv.project.clone(), tv.table.view.q.as_str()),
        (None, "menu")
    );
}

#[test]
fn the_header_is_cards_columns_in_order() {
    use hub_core::table::Row as _;
    assert_eq!(HEADER.len(), Card::COLUMNS.len());
    for (h, c) in HEADER.iter().zip(Card::COLUMNS) {
        assert!(h.to_lowercase().starts_with(c), "{h} is not {c}");
    }
}

#[test]
fn a_re_read_that_shrinks_the_view_leaves_the_last_row_selected() {
    let pr = fixture();
    let (mut pv, mut tv) = (
        ProjView {
            table: DataTable {
                sel: 5,
                ..Default::default()
            },
            ..Default::default()
        },
        TaskView::default(),
    );
    assert_eq!(pv.selected(&pr.cards).unwrap().project, "demo");
    let (l, at) = page(
        &pr,
        None,
        None,
        None,
        None,
        &pv,
        Palette { no_color: true },
        200,
    );
    assert!(plain(&l[at.unwrap()]).starts_with("demo"));
    pv.key(&mut tv, key('k'), &pr.cards, 10);
    assert_eq!(pv.table.sel, 0, "k moves from the row on screen");
}

#[test]
fn the_shared_keys_narrow_the_list_and_enter_opens_the_row_on_screen() {
    let pr = fixture();
    let (mut pv, mut tv) = (ProjView::default(), TaskView::default());
    pv.key(&mut tv, key('j'), &pr.cards, 10);
    for c in "/demo".chars() {
        assert!(pv.key(&mut tv, key(c), &pr.cards, 10), "{c} is typed");
    }
    assert!(pv.table.typing.is_some());
    assert_eq!(pv.shown(&pr.cards).len(), 2, "nothing applies until Enter");
    pv.key(&mut tv, enter(), &pr.cards, 10);
    assert!(!pv.open, "Enter ends the search, it opens nothing");
    assert_eq!(
        pv.table.sel, 0,
        "the view changed, so the selection is back on top"
    );
    assert_eq!(pv.shown(&pr.cards).len(), 1);
    pv.key(&mut tv, enter(), &pr.cards, 10);
    assert_eq!(tv.project, Some(("personal".into(), "demo".into())));
    pv.close(&mut tv);

    // A project the view hides still opens by name, and Back keeps the selection.
    pv.go(&mut tv, &pr.cards, "garden");
    assert_eq!(pv.table.sel, 0);
    pv.close(&mut tv);

    assert!(pv.key(&mut tv, KeyEvent::from(KeyCode::Esc), &pr.cards, 10));
    assert!(pv.table.is_default(), "Esc clears the view");
    assert!(!pv.key(&mut tv, KeyEvent::from(KeyCode::Esc), &pr.cards, 10));

    pv.key(&mut tv, key('s'), &pr.cards, 10);
    assert_eq!(pv.table.view.sort, "project");
    let (l, _) = page(
        &pr,
        None,
        None,
        None,
        None,
        &pv,
        Palette { no_color: true },
        200,
    );
    let s: Vec<String> = l.iter().map(plain).collect();
    assert!(s.iter().any(|l| l.starts_with("PROJECT v")), "{s:?}");
    pv.key(&mut tv, key('f'), &pr.cards, 10);
    assert_eq!(pv.shown(&pr.cards).len(), 0, "none is in flight");
    let (l, at) = page(
        &pr,
        None,
        None,
        None,
        None,
        &pv,
        Palette { no_color: true },
        200,
    );
    let s = l.iter().map(plain).collect::<Vec<_>>().join("\n");
    assert!(s.contains("0 of 2 projects"), "{s}");
    assert!(s.contains("No project matches."), "{s}");
    assert_eq!(at, None);
}

#[test]
fn the_list_is_one_row_a_project_and_names_what_no_card_claims() {
    let mut pr = fixture();
    pr.cards[0].prio = "focus".into();
    pr.cards[0].waiting = 1;
    pr.cards[1].version = None;
    let pv = ProjView {
        table: DataTable {
            sel: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    let (l, at) = page(
        &pr,
        None,
        None,
        None,
        None,
        &pv,
        Palette { no_color: true },
        200,
    );
    let s: Vec<String> = l.iter().map(plain).collect();
    // The strip is on top, nothing counted before its read; the list follows it.
    assert_eq!(
        s[0],
        "[Projects] Sprints  Deliverables  Ladder   <- -> switch"
    );
    let s = s[2..].to_vec();
    assert!(
        s[0].starts_with("PROJECTS  2 projects, 1 in flight"),
        "{s:?}"
    );
    assert_eq!(s[1], "projects 2  in flight 1  waiting 1  drafts 0  all 2");
    assert_eq!(s[3].split_whitespace().collect::<Vec<_>>(), HEADER.to_vec());
    assert_eq!(
        s[4].split_whitespace().collect::<Vec<_>>(),
        [
            "garden", "on", "track", "personal", "alpha", "v0.0.1", "focus", "-", "1", "+120", "0",
            "0", "3", "2", "3", "2", "3/4", "7d", "1.0", "0", "1", "0", "0", "-"
        ]
    );
    assert_eq!(
        s[at.unwrap() - 2].split_whitespace().collect::<Vec<_>>(),
        [
            "demo", "flow", "personal", "alpha", "-", "-", "-", "2", "-", "0", "0", "0", "2", "0",
            "2", "no", "window", "-", "1.0", "0", "0", "0", "0", "-"
        ]
    );
    let tail = s.join("\n");
    assert!(
        tail.contains("NOT ON A CARD  1 active queue items"),
        "{tail}"
    );
    assert!(tail.ends_with("  dotfiles: fix the hook"), "{tail}");

    let narrow = page(
        &pr,
        None,
        None,
        None,
        None,
        &pv,
        Palette { no_color: true },
        40,
    )
    .0;
    assert!(narrow.iter().all(|l| plain(l).len() <= 40));
    let head = narrow.iter().map(plain).find(|l| l.starts_with("PROJECT "));
    let head = head.expect("the header stays");
    assert!(head.contains("WINDOW"), "{head}");
}

fn deliverable(project: &str, id: &str, title: &str, system: &str, track: &str) -> Deliverable {
    Deliverable {
        project: project.into(),
        profile: "personal".into(),
        id: id.into(),
        title: Shown::title(title),
        system: system.into(),
        done: 8,
        total: 19,
        percent: Some(60),
        done_says: Shown::chip("60% 8/19"),
        chain_step: "rows".into(),
        brief_says: Shown::chip("yes"),
        plan_says: Shown::chip("2/7"),
        plan_share: Some(2.0 / 7.0),
        prs: 3,
        eta: Some(1),
        eta_day: "11-13".into(),
        track: track.into(),
    }
}

fn delivs() -> Result<Deliverables, String> {
    Ok(Deliverables {
        rows: vec![
            deliverable("garden", "g-1", "school days", "gameplay", "behind"),
            deliverable("demo", "d-1", "Lobby", "netcode", "on track"),
        ],
        says: Shown::note("Deliverables (2 open, 0 ready to verify, 1 on track, 1 behind)"),
        coverage_says: Shown::note("Coverage: 4 linked / 9 open rows (44%)"),
        legend: hub_core::deliverables::LEGEND,
        ..Default::default()
    })
}

fn lines(l: &[Line<'static>]) -> Vec<String> {
    l.iter().map(plain).collect()
}

#[test]
fn deliverables_is_its_own_inner_tab_with_the_webs_words() {
    let pr = fixture();
    let d = delivs();
    let pv = ProjView {
        dfocus: true,
        ..Default::default()
    };
    let (l, at) = page(
        &pr,
        None,
        Some(&d),
        None,
        None,
        &pv,
        Palette { no_color: true },
        120,
    );
    let s = lines(&l);
    assert_eq!(
        s[0], " Projects  Sprints [Deliverables 2] Ladder   <- -> switch",
        "{s:?}"
    );
    let s = s[2..].to_vec();
    assert!(
        s[0].starts_with("Deliverables (2 open, 0 ready to verify, 1 on track, 1 behind)"),
        "{s:?}"
    );
    assert_eq!(s[1], "all 2  behind 1  on track 1  verify 0");
    assert_eq!(
        s[2].split_whitespace().collect::<Vec<_>>(),
        ["PROJECT", "EPIC", "SYS", "STEP", "BRIEF", "PLAN", "DONE", "PRS", "ETA", "TRACK"]
    );
    // worst first, the web's cell words: percent, then done/all
    assert_eq!(
        s[3].split_whitespace().collect::<Vec<_>>(),
        [
            "garden", "school", "days", "gameplay", "rows", "yes", "2/7", "60%", "8/19", "3",
            "11-13", "behind"
        ]
    );
    assert!(
        s[5].starts_with("Coverage: 4 linked / 9 open rows (44%); percent is"),
        "{s:?}"
    );
    assert!(
        !s.iter().any(|l| l.starts_with("PROJECTS ")),
        "the list is its own inner tab: {s:?}"
    );
    assert_eq!(at, Some(5), "the table's first row, under the strip");
}

#[test]
fn a_failed_read_says_so_and_a_missing_one_says_reading() {
    let pr = fixture();
    let pv = ProjView {
        dfocus: true,
        ..Default::default()
    };
    let p = Palette { no_color: true };
    let s = lines(&page(&pr, None, None, None, None, &pv, p, 120).0);
    assert_eq!(s[2], "Deliverables  reading fleet-bench epics");
    let bad: Result<Deliverables, String> = Err("fleet-bench epics: exit 2".into());
    let s = lines(&page(&pr, None, Some(&bad), None, None, &pv, p, 120).0);
    assert_eq!(s[2], "Deliverables");
    assert_eq!(s[3], "fleet-bench epics: exit 2");
    assert!(
        !s.iter()
            .any(|l| l.starts_with("PROJECT ") && l.contains("EPIC")),
        "{s:?}"
    );
    let none = Ok(Deliverables::default());
    let s = lines(&page(&pr, None, Some(&none), None, None, &pv, p, 120).0);
    assert!(s.iter().any(|l| l == "No open feature epics."), "{s:?}");
}

#[test]
fn d_gives_the_table_the_keys_and_enter_opens_the_epics_project_on_deliverables() {
    let pr = fixture();
    let d = delivs();
    let mut tv = TaskView::default();
    let mut pv = ProjView::default();
    let key = |c| KeyEvent::from(c);
    assert!(pv.key(&mut tv, key(KeyCode::Char('d')), &pr.cards, 20));
    assert!(pv.dfocus);
    let (l, at) = page(
        &pr,
        None,
        Some(&d),
        None,
        None,
        &pv,
        Palette { no_color: true },
        120,
    );
    let s = lines(&l);
    assert_eq!(s[at.unwrap()].split_whitespace().next(), Some("garden"));
    // j moves in the table, not the project list
    assert!(pv.dkey(
        &mut tv,
        key(KeyCode::Char('j')),
        &pr.cards,
        d.as_ref().unwrap(),
        20
    ));
    assert_eq!((pv.dv.sel, pv.table.sel), (1, 0));
    // the shared keys work: f steps the chip
    assert!(pv.dkey(
        &mut tv,
        key(KeyCode::Char('f')),
        &pr.cards,
        d.as_ref().unwrap(),
        20
    ));
    assert_eq!(pv.dv.view.state, "behind");
    assert!(pv.dkey(
        &mut tv,
        key(KeyCode::Char('x')),
        &pr.cards,
        d.as_ref().unwrap(),
        20
    ));
    pv.dv.sel = 0;
    // Enter: the project opens on Deliverables with the epic selected by id; g-10, which a search
    // for g-1 also matches, stays a row of its own
    assert!(pv.dkey(
        &mut tv,
        key(KeyCode::Enter),
        &pr.cards,
        d.as_ref().unwrap(),
        20
    ));
    assert!(pv.open && !pv.dfocus);
    assert_eq!(tv.project, Some(("personal".into(), "garden".into())));
    assert_eq!(
        (pv.inner, pv.bv.view.q.as_str(), pv.bv.sel),
        (DELIVERABLES, "", 0)
    );
    let mut d10 = d.clone().unwrap();
    let g10 = deliverable("garden", "g-10", "after g-1", "gameplay", "behind");
    d10.rows.insert(0, g10);
    pv.close(&mut tv);
    pv.dfocus = true;
    pv.dv.sel = 0;
    assert!(pv.dkey(&mut tv, key(KeyCode::Char('f')), &pr.cards, &d10, 20));
    assert!(pv.dkey(&mut tv, key(KeyCode::Char('j')), &pr.cards, &d10, 20));
    assert_eq!(pv.dshown(&d10)[pv.dv.sel].id, "g-1");
    assert!(pv.dkey(&mut tv, key(KeyCode::Enter), &pr.cards, &d10, 20));
    assert_eq!(
        (pv.inner, pv.bv.sel),
        (DELIVERABLES, 1),
        "g-1 is garden's second row"
    );
    pv.dv.clear();
    // Esc from the table: clear the view first, then back to the list
    pv.close(&mut tv);
    pv.dfocus = true;
    pv.dv.view.q = "zzz".into();
    assert!(pv.dkey(
        &mut tv,
        key(KeyCode::Esc),
        &pr.cards,
        d.as_ref().unwrap(),
        20
    ));
    assert!(pv.dfocus && pv.dv.is_default());
    assert!(pv.dkey(
        &mut tv,
        key(KeyCode::Esc),
        &pr.cards,
        d.as_ref().unwrap(),
        20
    ));
    assert!(!pv.dfocus);
}

#[test]
fn an_epic_whose_project_has_no_card_opens_nothing() {
    let pr = fixture();
    let d: Result<Deliverables, String> = Ok(Deliverables {
        rows: vec![deliverable("ghost", "x-1", "Lost", "ui", "behind")],
        ..Default::default()
    });
    let mut tv = TaskView::default();
    let mut pv = ProjView {
        dfocus: true,
        ..Default::default()
    };
    pv.dkey(
        &mut tv,
        KeyEvent::from(KeyCode::Enter),
        &pr.cards,
        d.as_ref().unwrap(),
        20,
    );
    assert!(!pv.open);
}

#[test]
fn a_long_table_shows_a_window_that_follows_the_selection() {
    let pr = fixture();
    let rows: Vec<Deliverable> = (0..30)
        .map(|i| {
            deliverable(
                "garden",
                &format!("g-{i}"),
                &format!("epic {i:02}"),
                "ui",
                "on track",
            )
        })
        .collect();
    let d = Ok(Deliverables {
        rows,
        says: Shown::note("Deliverables (30 open)"),
        ..Default::default()
    });
    let p = Palette { no_color: true };
    let mut pv = ProjView {
        dfocus: true,
        ..Default::default()
    };
    let s = lines(&page(&pr, None, Some(&d), None, None, &pv, p, 120).0);
    assert!(s.iter().any(|l| l.contains("epic 00")) && !s.iter().any(|l| l.contains("epic 20")));
    assert!(s.iter().any(|l| l.contains("0 above, 18 below")), "{s:?}");
    pv.dv.sel = 25;
    let (l, at) = page(&pr, None, Some(&d), None, None, &pv, p, 120);
    let s = lines(&l);
    assert!(s[at.unwrap()].contains("epic 25"), "{:?}", s[at.unwrap()]);
    assert!(!s.iter().any(|l| l.contains("epic 00")));
}

#[test]
fn a_game_shows_nine_department_tabs_infra_two_and_an_untyped_project_none_at_80_columns() {
    let p = Palette { no_color: true };
    let mut pr = fixture();
    pr.cards[0].dept_tabs = projects::card_tabs(Some("game"));
    pr.cards[1].dept_tabs = projects::card_tabs(Some("infra"));
    let (mut pv, mut tv) = (ProjView::default(), TaskView::default());
    pv.open(&mut tv, &pr.cards[0]);
    assert_eq!(pv.tabs.len(), 9);
    let (l, _) = open_lines(&pr.cards[0], None, None, None, &pv, p, 80);
    let t = lines(&l);
    assert!(t.iter().all(|s| crate::fit::len(s) <= 80), "{t:#?}");
    let s = t.iter().position(|s| s.starts_with("[Overview]")).unwrap();
    // Departments, the last tab, starts the second line; its chips show only when it is open.
    assert_eq!(
        t[s],
        "[Overview] Sprint  Board  Deliverables  Releases  Stage  Activity  Knowledge "
    );
    assert!(t[s + 1].starts_with(" Departments"), "{t:#?}");
    let titles = layout::project_page(&pv.tabs);
    assert_eq!(titles.len(), 9);
    assert_eq!(layout::project_depts(&pv.tabs).len(), 9);
    assert!(!t.iter().any(|s| s.contains("Engineering")), "{t:#?}");

    // Right walks to the work first; a department shows "reading" until Coverage arrives,
    // then its parts.
    assert!(pv.page_key(&mut tv, KeyEvent::from(KeyCode::Right), None, None, 10));
    assert_eq!((pv.inner, pv.dept()), (SPRINT, None));
    assert!(pv.page_key(&mut tv, KeyEvent::from(KeyCode::Right), None, None, 10));
    assert_eq!((pv.inner, pv.dept()), (ROWS, None));
    // An old `garden/legal` link and the new `garden/departments/legal` both land on the
    // Legal chip of the Departments tab.
    pv.go(&mut tv, &pr.cards, "garden/departments/design");
    assert_eq!((pv.inner, pv.dept()), (layout::DEPT_TAB, Some("design")));
    pv.go(&mut tv, &pr.cards, "garden/legal");
    assert_eq!((pv.inner, pv.dept()), (layout::DEPT_TAB, Some("legal")));
    let t = lines(&open_lines(&pr.cards[0], None, None, None, &pv, p, 80).0);
    assert!(t.iter().all(|s| crate::fit::len(s) <= 80), "{t:#?}");
    let s = t
        .iter()
        .position(|s| s.contains("[Departments]"))
        .unwrap_or_else(|| panic!("{t:#?}"));
    assert!(t[s].contains("[Departments]"), "{t:#?}");
    let chips = t[s + 1..].join("");
    assert!(
        [
            "Product",
            "Engineering",
            "Ops",
            "Design",
            "Analytics",
            "Marketing",
            "Legal",
            "Support",
            "Money"
        ]
        .iter()
        .all(|c| chips.contains(c)),
        "{t:#?}"
    );
    assert!(chips.contains("[Legal]"), "{t:#?}");
    // `]` steps to the next chip, `[` back; neither leaves Departments.
    assert!(pv.page_key(&mut tv, KeyEvent::from(KeyCode::Char(']')), None, None, 10));
    assert_eq!((pv.inner, pv.dept()), (layout::DEPT_TAB, Some("support")));
    assert!(pv.page_key(&mut tv, KeyEvent::from(KeyCode::Char('[')), None, None, 10));
    assert_eq!(pv.dept(), Some("legal"));
    let t = lines(&open_lines(&pr.cards[0], None, None, None, &pv, p, 80).0);
    assert!(
        t.contains(&"  reading the departments...".to_string()),
        "{t:#?}"
    );
    let c = crate::coveragetab::tests::coverage();
    let t = lines(&open_lines(&pr.cards[0], None, Some(&c), None, &pv, p, 80).0);
    assert!(
        t.iter().any(|s| s == "LEGAL  red  required from beta"),
        "{t:#?}"
    );
    assert!(t.iter().any(|s| s.starts_with("CHECKLIST")), "{t:#?}");
    // Overview lists each department's needs after the work's, naming the tab that acts.
    pv.inner = OVERVIEW;
    let pg = Page::default();
    let t = lines(&open_lines(&pr.cards[0], Some(&pg), Some(&c), None, &pv, p, 80).0);
    assert!(
        t.iter()
            .any(|s| s.starts_with("  Legal: ") && s.ends_with("(Departments > Legal)")),
        "{t:#?}"
    );
    assert!(!t.iter().any(|s| s.contains("departments")), "{t:#?}");
    // A typed Overview reads Coverage, and until it arrives says so instead of a clean list.
    assert!(pv.coverage_shown());
    let t = lines(&open_lines(&pr.cards[0], Some(&pg), None, None, &pv, p, 80).0);
    assert!(
        t.iter().any(|s| s.starts_with("NEEDS YOU  nothing")),
        "{t:#?}"
    );
    assert!(
        t.contains(&"  departments: reading...".to_string()),
        "{t:#?}"
    );
    // A Coverage read without this product says why, too.
    let none = Coverage {
        says: vec![Shown::note("catalog not read")],
        ..Default::default()
    };
    let t = lines(&open_lines(&pr.cards[0], Some(&pg), Some(&none), None, &pv, p, 80).0);
    assert!(
        t.contains(&"  departments not read: catalog not read".to_string()),
        "{t:#?}"
    );
    // Negative control: Rows does not read Coverage.
    pv.inner = ROWS;
    assert!(!pv.coverage_shown());

    // An infra project: only engineering and ops; a department word it lacks opens the first chip, as the web does.
    let (mut pv, mut tv) = (ProjView::default(), TaskView::default());
    pv.open(&mut tv, &pr.cards[1]);
    assert_eq!(pv.tabs, ["engineering", "ops"]);
    let t = lines(&open_lines(&pr.cards[1], None, None, None, &pv, p, 80).0);
    let s = t.iter().position(|s| s.starts_with("[Overview]")).unwrap();
    assert_eq!(
        t[s..s + 2],
        [
            "[Overview] Sprint  Board  Deliverables  Releases  Stage  Activity  Knowledge ",
            " Departments   <- -> switch"
        ]
    );
    assert_eq!(pv.page_tabs().len(), 9);
    assert_eq!(layout::project_depts(&pv.tabs).len(), 2);
    pv.go(&mut tv, &pr.cards, "demo/legal");
    assert_eq!(
        (pv.inner, pv.dept()),
        (layout::DEPT_TAB, Some("engineering"))
    );

    // A project named like a chip is the project: `bnb/ops` is not chip `ops` of `bnb`.
    let mut ops = pr.cards[1].clone();
    (ops.profile, ops.project) = ("bnb".into(), "ops".into());
    let cards = [pr.cards[0].clone(), ops];
    pv.go(&mut tv, &cards, "bnb/ops");
    assert!(
        pv.open && tv.table.view.q.is_empty(),
        "bnb/ops opens the project, not a search"
    );
    pv.go(&mut tv, &pr.cards, "demo/build");

    // The retired `build` opens Deliverables, as an old `#projects/<p>/build` link does.
    pv.go(&mut tv, &pr.cards, "demo/build");
    assert_eq!(pv.inner, DELIVERABLES);
    let t = lines(&open_lines(&pr.cards[1], None, None, None, &pv, p, 80).0);
    assert!(t.iter().any(|s| s.contains("[Deliverables]")), "{t:#?}");
}

/// A feed with `garden`'s open window and the next one queued behind it, and `demo`'s own
/// window.
fn windowed() -> Feed {
    use hub_core::tasks::SprintLine;
    let line = |project: &str, version: &str, queued: bool| SprintLine {
        profile: "personal".into(),
        project: project.into(),
        version: version.into(),
        done: 1,
        committed: 2,
        opened: "2026-01-01".into(),
        locked: Some("2026-01-01T09:30".into()),
        cut: Some("2026-01-01T14:00".into()),
        build: "held".into(),
        queued,
        ..Default::default()
    };
    Feed {
        sprints: vec![
            line("garden", "v0.3.0", false),
            line("garden", "v0.4.0", true),
            line("demo", "v1.0.0", false),
        ],
        ..Default::default()
    }
}

#[test]
fn the_sprints_tab_lists_every_open_and_queued_window_then_each_projects_last_score() {
    let mut pr = fixture();
    pr.cards[0].last_window = Some(projects::LastWindow {
        version: "v0.2.0".into(),
        line: Shown::note("delivered 3 of 4"),
    });
    let pv = ProjView {
        sfocus: true,
        ..Default::default()
    };
    assert_eq!(pv.top(), Some(SPRINTS));
    let p = Palette { no_color: true };
    let f = windowed();
    let t = lines(&page(&pr, Some(&f), None, None, None, &pv, p, 100).0).join("\n");
    for want in [
        "Sprints 3",
        "SPRINTS  3",
        "v0.3.0",
        "v0.4.0",
        "v1.0.0",
        "queued",
        "01-01 09:30",
        "FINISH (7d rate)",
        "LAST SCORE  1",
        "garden",
        "v0.2.0",
        "delivered 3 of 4",
    ] {
        assert!(t.contains(want), "{want:?} in:\n{t}");
    }
    let t = lines(&page(&pr, None, None, None, None, &pv, p, 100).0).join("\n");
    assert!(t.contains("reading the board"), "{t}");
}

fn past_pg() -> Page {
    use agent_core::board_feed;
    use hub_core::project_sprints::Past;
    let mut pg = a_page();
    pg.sprint_past = vec![
        Past {
            window: board_feed::Past {
                version: "v0.2.0".into(),
                committed: 5,
                delivered: 4,
                carried: 1,
                timing: Some("1d late".into()),
                line: "delivered 4 of 5".into(),
                ..Default::default()
            },
            link: None,
        },
        Past {
            window: board_feed::Past {
                version: "v0.1.0".into(),
                committed: 3,
                delivered: 3,
                ..Default::default()
            },
            link: None,
        },
    ];
    pg
}

#[test]
fn a_projects_sprint_tab_has_its_open_window_the_queued_one_and_the_scored_past() {
    let pr = fixture();
    let pg = past_pg();
    let pv = ProjView {
        inner: SPRINT,
        ..Default::default()
    };
    let p = Palette { no_color: true };
    let f = windowed();
    let t = lines(&open_lines(&pr.cards[0], Some(&pg), None, Some(&f), &pv, p, 120).0);
    let at = |w: &str| {
        t.iter()
            .position(|l| l.starts_with(w))
            .unwrap_or_else(|| panic!("{w:?} in {t:#?}"))
    };
    let (open, queued, past) = (at("SPRINT  1"), at("QUEUED  1"), at("PAST  2"));
    assert!(open < queued && queued < past, "{t:#?}");
    assert!(
        t[open..queued].iter().any(|l| l.contains("v0.3.0"))
            && !t[open..queued].iter().any(|l| l.contains("v0.4.0")),
        "the open window is not the queued one:\n{t:#?}"
    );
    assert!(
        t[queued..past]
            .iter()
            .any(|l| l.contains("v0.4.0") && l.contains("queued")),
        "{t:#?}"
    );
    let past_rows = &t[past..];
    let (a, b) = (
        past_rows.iter().position(|l| l.contains("v0.2.0")),
        past_rows.iter().position(|l| l.contains("v0.1.0")),
    );
    assert!(a < b && a.is_some(), "newest first:\n{t:#?}");
    assert!(
        !t.iter().any(|l| l.contains("v1.0.0") || l.contains("db-1")),
        "another project's window, or a folded task:\n{t:#?}"
    );
    let t = lines(&open_lines(&pr.cards[0], Some(&pg), None, None, &pv, p, 120).0);
    assert!(t.iter().any(|l| l.contains("reading the board")), "{t:#?}");
}

#[test]
fn the_sprint_tab_ends_on_by_area_across_sprints_oldest_first() {
    let pr = fixture();
    let pg = past_pg();
    let mut pv = ProjView {
        inner: SPRINT,
        across: Some(AcrossRead {
            scope: "home/garden".into(),
            table: None,
        }),
        ..Default::default()
    };
    let p = Palette { no_color: true };
    let f = windowed();
    let draw =
        |pv: &ProjView| lines(&open_lines(&pr.cards[0], Some(&pg), None, Some(&f), pv, p, 120).0);
    let t = draw(&pv);
    let at = t
        .iter()
        .position(|l| l.starts_with("BY AREA ACROSS SPRINTS"))
        .unwrap_or_else(|| panic!("{t:#?}"));
    assert!(t[at + 1].contains("reading the sprints"), "{t:#?}");
    let page = |v: &str, area: &str| {
        let json = format!(
            r#"{{"version":"{v}","state":"closed","opened":"2026-01-01","rows":[
                {{"id":"g-1","type":"fix","area":"{area}","title":"x","pts":3,"state":"done","outcome":"delivered","interrupt":false}}]}}"#
        );
        let areas = hub_core::areas::Areas::parse("ci  Tests, CI and benches\ngameplay  Engine\n");
        sprint_page::build(&json, &areas, "personal", "garden", vec![]).unwrap()
    };
    let mut a = sprint_page::across(
        &[page("v0.1.0", "ci"), page("v0.2.0", "gameplay")],
        "personal",
        "garden",
    );
    a.errors.push(Shown::note("v0.0.9: no sprints/v0.0.9.md"));
    pv.across.as_mut().unwrap().table = Some(a);
    let t = draw(&pv);
    let at = t
        .iter()
        .position(|l| l.starts_with("BY AREA ACROSS SPRINTS  2"))
        .unwrap_or_else(|| panic!("{t:#?}"));
    let body: Vec<String> = t[at + 1..]
        .iter()
        .take(4)
        .map(|l| agent_core::lines::one_line(l))
        .collect();
    assert_eq!(
            body,
            [
                "v0.0.9: no sprints/v0.0.9.md",
                "AREA v0.1.0 v0.2.0",
                "Engine - 3/3",
                "Tests, CI and benches 3/3 -",
            ],
            "a lost window is said, the heads are the versions oldest first, a window with no row of the area says -"
        );
}

fn built_sprint() -> sprint_page::Page {
    let json = r#"{"version":"v0.2.0","state":"closed","opened":"2026-01-01","committed":2,
            "delivered":1,"open":1,"dropped":0,"interrupted":0,
            "rows":[{"id":"g-1","type":"fix","area":"ci","title":"red main","pts":3,"state":"done","outcome":"delivered","interrupt":false},
                    {"id":"g-2","type":"feat","area":"gameplay","title":"dash","pts":5,"state":"open","outcome":"carried","interrupt":false}]}"#;
    let areas = hub_core::areas::Areas::parse("ci  Tests, CI and benches\ngameplay  Engine\n");
    sprint_page::build(json, &areas, "personal", "garden", vec!["v0.3.0".into()]).unwrap()
}

/// j/k pick a window across the open, queued and scored ones, Enter opens the picked one's
/// page, which says its rows and its By area table; Esc clears the table's view and then
/// closes the page.
#[test]
fn enter_on_a_window_opens_its_page_with_the_rollup_and_every_row() {
    let pr = fixture();
    let pg = past_pg();
    let f = windowed();
    let (mut pv, mut tv) = (ProjView::default(), TaskView::default());
    pv.open(&mut tv, &pr.cards[0]);
    tv.project = Some(("personal".into(), "garden".into()));
    pv.inner = SPRINT;
    let k = |c| KeyEvent::from(c);
    for _ in 0..3 {
        assert!(pv.page_key(&mut tv, k(KeyCode::Char('j')), Some(&pg), Some(&f), 10));
    }
    assert_eq!(pv.ssel, 3, "open, queued, v0.2.0, v0.1.0");
    assert!(pv.page_key(&mut tv, k(KeyCode::Char('j')), Some(&pg), Some(&f), 10));
    assert_eq!(pv.ssel, 3, "j stops at the last window");
    assert!(pv.page_key(&mut tv, k(KeyCode::Char('k')), Some(&pg), Some(&f), 10));
    assert!(pv.page_key(&mut tv, k(KeyCode::Enter), Some(&pg), Some(&f), 10));
    let so = pv.sprint.as_mut().unwrap();
    assert_eq!(so.version, "v0.2.0");
    let p = Palette { no_color: true };
    let t = lines(&open_lines(&pr.cards[0], Some(&pg), None, Some(&f), &pv, p, 120).0).join("\n");
    assert!(t.contains("reading the sprint"), "{t}");
    pv.sprint.as_mut().unwrap().page = Some(Ok(built_sprint()));
    let t = lines(&open_lines(&pr.cards[0], Some(&pg), None, Some(&f), &pv, p, 120).0).join("\n");
    for want in [
        "SPRINT v0.2.0",
        "BY AREA  2",
        "Tests, CI and benches",
        "Engine",
        "CARRIED",
        "ROWS  2",
        "red main",
        "carried",
    ] {
        assert!(t.contains(want), "{want:?} in:\n{t}");
    }
    assert!(pv.page_key(&mut tv, k(KeyCode::Char('f')), Some(&pg), Some(&f), 10));
    assert!(pv.sprint.is_some(), "a chip does not close the page");
    assert!(pv.page_key(&mut tv, k(KeyCode::Esc), Some(&pg), Some(&f), 10));
    assert!(pv.sprint.is_some(), "Esc clears the view first");
    assert!(pv.page_key(&mut tv, k(KeyCode::Esc), Some(&pg), Some(&f), 10));
    assert!(pv.sprint.is_none());
}

#[test]
fn a_sprint_link_opens_that_projects_sprint_page() {
    let pr = fixture();
    let (mut pv, mut tv) = (ProjView::default(), TaskView::default());
    pv.go(&mut tv, &pr.cards, "personal/garden/sprint/v0.2.0");
    assert_eq!(pv.inner, SPRINT);
    assert_eq!(
        pv.sprint.as_ref().map(|s| s.version.as_str()),
        Some("v0.2.0")
    );
    assert_eq!(tv.project.as_ref().map(|(_, n)| n.as_str()), Some("garden"));
}

/// A real window's row (a board id, an area) at 80 and 120 columns, its title from 4 to 60
/// letters: the title always shows whole, so INTERRUPT, the last column kept, gives way before
/// it squeezes TITLE (`Table::layout` asks the title's text plus `flexmin`), and with a short
/// title at 120 every column shows.
#[test]
fn the_sprint_rows_never_squeeze_the_title_for_interrupt() {
    let page = |title: &str| {
        let json = format!(
            r#"{{"version":"v0.2.0","state":"closed","opened":"2026-01-01","committed":1,
            "delivered":1,"open":0,"dropped":0,"interrupted":0,
            "rows":[{{"id":"ar-7921","type":"fix","area":"gameplay","title":"{title}","pts":3,"state":"done","outcome":"delivered","interrupt":false}}]}}"#
        );
        let areas = hub_core::areas::Areas::parse("gameplay  Engine\n");
        sprint_page::build(&json, &areas, "personal", "garden", vec![]).unwrap()
    };
    let p = Palette { no_color: true };
    let table = |title: &str, w: usize| {
        let so = SprintOpen {
            version: "v0.2.0".into(),
            page: Some(Ok(page(title))),
            ..Default::default()
        };
        let t = lines(&sprint_open(&so, p, w).0);
        let at = t.iter().position(|l| l.contains("TITLE")).unwrap();
        (t[at].clone(), t[at + 1].clone())
    };
    let words = "the dispatch pass serves the wakes its shut window turned";
    for n in (4..=words.len()).step_by(4) {
        let title = words[..n].trim_end();
        for w in [80, 120] {
            let (head, row) = table(title, w);
            assert!(row.contains(title), "TITLE whole at {w}:\n{head}\n{row}");
        }
    }
    let (head, _) = table("red main", 120);
    assert!(head.contains("INTERRUPT") && head.contains("ID"), "{head}");
}

fn a_changelog(tag: &str, tags: &[&str], text: &str) -> Changelog {
    Changelog {
        project: "garden".into(),
        tag: tag.into(),
        source: "board rows".into(),
        tag_range: tag.into(),
        changelog_md: text.into(),
        tags: tags.iter().map(|t| t.to_string()).collect(),
        ..Default::default()
    }
}

/// The Changelog tab draws without the page's read: reading, the version with its place, an empty
/// project and a refused read each say so.
#[test]
fn the_changelog_tab_draws_its_version_or_says_why_not() {
    let pr = fixture();
    let mut pv = ProjView {
        inner: CHANGELOG,
        ..Default::default()
    };
    let shows = |pv: &ProjView, want: &str| {
        let t = draw(&pr.cards[0], None, pv).join("\n");
        assert!(t.contains(want), "{want:?} in:\n{t}");
        assert!(!t.contains("reading the page"), "{t}");
    };
    shows(&pv, "reading...");
    pv.cl.read = Some(Ok(a_changelog(
        "v0.2.0",
        &["v0.2.0", "v0.1.0"],
        "- a gate (#3)",
    )));
    shows(&pv, "v0.2.0 (v0.2.0, from board rows, 1 of 2)");
    shows(&pv, "- a gate (#3)");
    let none = "release-state: garden has no release tags and no shipped board version";
    pv.cl.read = Some(Err(none.into()));
    shows(&pv, none);
}

/// A refused version has no neighbours, so either key goes back to the newest.
#[test]
fn a_refused_version_steps_back_to_the_newest() {
    for c in ['[', ']'] {
        let mut pv = ProjView {
            inner: CHANGELOG,
            cl_tag: Some("v0.1.0".into()),
            ..Default::default()
        };
        pv.cl.read = Some(Err("release-state: gone".into()));
        let mut tv = TaskView::default();
        let k = KeyEvent::from(KeyCode::Char(c));
        assert!(pv.page_key(&mut tv, k, None, None, 10));
        assert_eq!(pv.cl_tag, None, "{c}");
        assert!(pv.cl.read.is_none(), "{c}: read again");
    }
}
