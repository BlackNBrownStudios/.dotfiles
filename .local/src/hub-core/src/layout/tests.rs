use super::*;

#[test]
fn every_tab_is_on_one_site_and_each_site_is_one_run_of_the_tabs() {
    let mut seen: Vec<&str> = Vec::new();
    for t in &TABS {
        assert!(site(t.site).is_some(), "{} is on no site: {}", t.id, t.site);
        if seen.last() != Some(&t.site) {
            assert!(!seen.contains(&t.site), "{} splits {}", t.id, t.site);
            seen.push(t.site);
        }
    }
    // The runs are the sites, in SITES' order, and none is empty.
    assert_eq!(seen, SITES.iter().map(|s| s.id).collect::<Vec<_>>());
    assert_eq!(
        site_tabs("ops").map(|t| t.id).collect::<Vec<_>>(),
        ["alerts", "infra", "releases", "schedules"]
    );
}

/// Why `groups` (one site's tab groups, in order) is not one unbroken run per group with the
/// ungrouped tabs first, or None when it is.
fn group_runs_fault(groups: &[&str]) -> Option<String> {
    let mut seen: Vec<&str> = Vec::new();
    for (i, g) in groups.iter().enumerate() {
        if seen.last() != Some(g) {
            if seen.contains(g) {
                return Some(format!("tab {i} splits group {g:?}"));
            }
            if g.is_empty() && !seen.is_empty() {
                return Some(format!("tab {i} is ungrouped after a heading"));
            }
            seen.push(g);
        }
    }
    None
}

#[test]
fn each_group_is_one_run_inside_its_site() {
    // dashboards.md Sidebar: a category heading never splits the order or moves a digit, and a
    // site's ungrouped tabs (its root) come before its first heading.
    for s in &SITES {
        let groups: Vec<&str> = site_tabs(s.id).map(|t| t.group).collect();
        assert_eq!(group_runs_fault(&groups), None, "{}", s.id);
    }
    assert!(group_runs_fault(&["Live", "Record", "Live"]).is_some());
    assert!(group_runs_fault(&["", "Live", ""]).is_some());
    assert_eq!(
        site_tabs("agents")
            .map(|t| (t.group, t.id))
            .collect::<Vec<_>>(),
        [
            ("Live", "flow"),
            ("Live", "sessions"),
            ("Record", "log"),
            ("Record", "costs"),
            ("Record", "scorecard"),
            ("Setup", "settings"),
        ]
    );
}

#[test]
fn ids_are_unique_and_a_retired_name_is_never_a_live_id() {
    let mut ids: Vec<&str> = TABS.iter().map(|t| t.id).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), TABS.len());
    for (old, new) in RETIRED {
        assert!(!ids.contains(old), "{old} is retired and live");
        assert!(resolve(new).is_some(), "{old} points at {new}, not a tab");
    }
}

#[test]
fn a_retired_name_or_a_title_resolves_to_its_tab() {
    assert_eq!(resolve("waiting").map(|t| t.id), Some("home"));
    assert_eq!(
        resolve("Overview").map(|t| t.id),
        Some("kblab"),
        "the word names the live Overview, no longer Home"
    );
    assert_eq!(resolve("numbers").map(|t| t.id), Some("home"));
    assert_eq!(
        resolve("QUEUE").map(|t| t.id),
        Some("flow"),
        "the Queue tab is Flow"
    );
    assert_eq!(resolve("Flow").map(|t| t.id), Some("flow"));
    assert_eq!(resolve("focus").map(|t| t.id), Some("daily"));
    assert_eq!(resolve("Outbox").map(|t| t.id), Some("daily"));
    assert_eq!(resolve("Daily").map(|t| t.id), Some("daily"));
    assert_eq!(TABS[0].id, "kblab", "the Overview leads");
    assert_eq!(resolve("board").map(|t| t.id), Some("tasks"));
    assert_eq!(resolve("stack").map(|t| t.id), Some("flow"));
    assert_eq!(resolve("forecast").map(|t| t.id), Some("sessions"));
    assert_eq!(resolve("Watch").map(|t| t.id), Some("sessions"));
    assert_eq!(resolve("shepherd").map(|t| t.id), Some("sessions"));
    assert_eq!(resolve("jobs").map(|t| t.id), Some("infra"));
    assert_eq!(resolve("CI").map(|t| t.id), Some("infra"));
    assert_eq!(resolve("machines").map(|t| t.id), Some("infra"));
    assert_eq!(resolve("Today").map(|t| t.id), Some("log"));
    assert_eq!(resolve("history").map(|t| t.id), Some("log"));
    assert_eq!(resolve("actions").map(|t| t.id), Some("log"));
    assert_eq!(resolve("fleet").map(|t| t.id), Some("sessions"));
    assert_eq!(resolve("Costs").map(|t| t.id), Some("costs"));
    // The Agents and Ops roots are the Overview's sections now.
    assert_eq!(resolve("agents").map(|t| t.id), Some("kblab"));
    assert_eq!(resolve("Ops").map(|t| t.id), Some("kblab"));
    assert_eq!(resolve("nope"), None);
}

#[test]
fn a_moved_section_lands_on_its_new_tab_and_is_gone_from_the_old() {
    for (old_tab, old, new_tab, new) in MOVED {
        let from = resolve(old_tab).unwrap();
        assert!(!from.sections.contains(old), "{old} is still on {old_tab}");
        let to = resolve(new_tab).unwrap();
        assert!(
            to.sections.contains(new),
            "{new} is not a section of {new_tab}"
        );
    }
    assert_eq!(
        moved("Fleet", " Tokens ").map(|(t, s)| (t.id, s)),
        Some(("costs", "tokens"))
    );
    assert_eq!(
        moved("fleet", "accounts").map(|(t, s)| (t.id, s)),
        Some(("costs", "burn"))
    );
    assert_eq!(
        moved("fleet", "langfuse").map(|(t, s)| (t.id, s)),
        Some(("costs", "langfuse"))
    );
    assert_eq!(
        moved("fleet", "workers").map(|(t, s)| (t.id, s)),
        Some(("sessions", "fleet")),
        "Fleet's table is Sessions' Runners"
    );
    assert_eq!(
        moved("fleet", "inbox-triage"),
        None,
        "a runner is no section"
    );
    assert_eq!(moved("costs", "tokens"), None);
    // Each row's old tab is a tab or a retired name, matched as the tab it means: a row whose
    // tab resolves to nothing would never match.
    for m in MOVED {
        assert!(resolve(m.0).is_some(), "{} names no tab", m.0);
    }
    assert_eq!(
        moved(" Fleet ", "Tokens").map(|(t, s)| (t.id, s)),
        Some(("costs", "tokens")),
        "a retired tab's row, any case"
    );
    // Infra's old links (`#infra/red`, `hub tab infra fixes`) land on Alerts.
    for (old, new) in [
        ("red", "firing"),
        ("reds", "fixes"),
        ("fixes", "fixes"),
        ("health", "health"),
    ] {
        assert_eq!(
            moved("infra", old).map(|(t, s)| (t.id, s)),
            Some(("alerts", new)),
            "{old}"
        );
    }
    assert_eq!(moved("infra", "machines"), None, "machines stayed");
    assert_eq!(
        moved("home", "running").map(|(t, s)| (t.id, s)),
        Some(("flow", "state")),
        "Home's Running list is the Flow tab's table"
    );
    assert_eq!(moved_chip("home", "running"), Some(("state", "running")));
    for old in ["governor", "cloud"] {
        assert_eq!(
            moved("infra", old).map(|(t, s)| (t.id, s)),
            Some(("infra", "machines")),
            "{old}"
        );
    }
    // The cloud one opens Machines under its chip, a chip the table has; the governor one
    // plain.
    assert_eq!(moved_chip("Infra", " Governor "), None);
    assert_eq!(moved_chip("infra", " Cloud "), Some(("machines", "cloud")));
    assert_eq!(moved_chip("infra", "machines"), None);
    for (_, old, table, chip) in MOVED_CHIPS {
        assert!(MOVED.iter().any(|m| m.1 == *old && m.3 == *table), "{old}");
        let states = match *table {
            "machines" => <crate::machines::Machine as crate::table::Row>::STATES,
            "state" => <crate::queue::QueueRow as crate::table::Row>::STATES,
            t => panic!("{old}: no table {t}"),
        };
        assert!(states.contains(chip), "{old}: {chip}");
    }
}

#[test]
fn fleet_and_releases_old_links_open_their_inner_tabs() {
    // Fleet is Sessions now: `#fleet` and `hub --tab fleet` open Runners, its `fleet` section.
    let sessions = resolve("fleet").unwrap();
    assert_eq!(sessions.id, "sessions");
    assert_eq!(section("fleet"), Some("fleet"));
    assert_eq!(
        inner_tab(sessions, section("fleet")).map(|i| i.id),
        Some("runners")
    );
    assert_eq!(
        inner_tab(sessions, section("shepherd")).map(|i| i.id),
        Some("shepherd")
    );
    assert_eq!(inner_tab(sessions, None).map(|i| i.id), Some("sessions"));
    // Releases' Builds and Tests links land on Infra's Runs and Tests inner tabs.
    let infra = resolve("infra").unwrap();
    for (old, new) in [("builds", "runs"), ("Tests", "tests")] {
        let (t, s) = moved("releases", old).unwrap();
        assert_eq!((t.id, s), ("infra", new), "{old}");
        assert_eq!(inner_tab(infra, Some(s)).map(|i| i.id), Some(new));
    }
    assert_eq!(
        moved("releases", "runs").map(|(t, s)| (t.id, s)),
        Some(("infra", "runs")),
        "Release runs is Infra's Runs under release:*"
    );
    assert_eq!(moved_query("Releases", " Runs "), Some("release:*"));
    assert_eq!(moved_query("releases", "builds"), None);
    // The search is the one the Releases footer links to, not a second spelling of it.
    for (tab, old, _, q) in MOVED_QUERIES {
        assert!(MOVED.iter().any(|m| m.0 == *tab && m.1 == *old), "{old}");
        assert!(q.ends_with(crate::table::ANY), "{q}");
    }
    assert_eq!(
        crate::links::Link::to(crate::links::Kind::ReleaseRuns, "").href(),
        "#infra/runs?bq=release:*"
    );
}

#[test]
fn every_old_hash_opens_its_new_home() {
    for (old, new) in ALIASES {
        let (tab, sec) = old.trim_start_matches('#').split_once('/').unwrap();
        let (to, section) = moved(tab, sec).unwrap_or_else(|| panic!("{old} is no alias"));
        let (path, query) = new
            .split_once('?')
            .map_or((*new, None), |(p, q)| (p, Some(q)));
        assert_eq!(path, format!("#{}/{section}", to.id), "{old}");
        assert_eq!(
            query.map(|q| q.split_once('=').unwrap().1),
            moved_query(tab, sec),
            "{old}'s search"
        );
        // The new home is a real section, on an inner tab that opens it.
        assert!(to.sections.contains(&section), "{old}");
    }
}

#[test]
fn alerts_leads_ops_with_what_is_firing() {
    // The ops host opens on its first tab: Alerts, then Infra (P4 of
    // after-teh-kblab-refafotdc-cached-teacup.md, the Ops root gone).
    let at = |id: &str| TABS.iter().position(|t| t.id == id).unwrap();
    assert_eq!(at("alerts") + 1, at("infra"));
    assert_eq!(TABS[at("alerts") - 1].site, "agents");
    assert_eq!(site_tabs("ops").next().map(|t| t.id), Some("alerts"));
    assert_eq!(site_tabs("agents").next().map(|t| t.id), Some("flow"));
    let alerts = resolve("alerts").unwrap();
    assert_eq!(
        alerts.sections,
        ["health", "firing", "fixes", "watches", "history"]
    );
    // Health opens with Firing; every old `#alerts/<section>` opens its inner tab.
    let at = |w: Option<&str>| inner_tab(alerts, w).map(|i| i.id);
    assert_eq!(at(None), Some("firing"));
    assert_eq!(at(Some("health")), Some("firing"));
    assert_eq!(at(Some("watches")), Some("watches"));
    assert_eq!(at(Some("history")), Some("history"));
    assert_eq!(section("fixes"), None, "a new section is no retired name");
    // The tenth tab on the number row is 0, Alerts leading ops; the rest of ops is past it.
    assert_eq!(bar_digit("settings"), Some(9));
    assert_eq!(bar_digit("alerts"), Some(0));
    assert_eq!(
        bar_digit("infra"),
        None,
        "the eleventh bar tab has no digit"
    );
}

#[test]
fn the_sites_are_overview_work_agents_ops_one_subject_each() {
    // One subject per site (P1 of i-want-to-fully-distributed-anchor.md): the overview of
    // everything, the human's own work, the agents, and ops, Alerts leading it.
    let tabs = |site| site_tabs(site).map(|t| t.id).collect::<Vec<_>>().join(" ");
    let sites: Vec<String> = SITES
        .iter()
        .map(|s| format!("{}: {}", s.id, tabs(s.id)))
        .collect();
    assert_eq!(
        sites,
        [
            "kblab: kblab",
            "work: home daily reports projects tasks",
            "agents: flow sessions log costs scorecard settings",
            "ops: alerts infra releases schedules",
        ]
    );
    // The number row: Overview 1, Home 2, Reports 3, Projects 4, Flow 5, Sessions 6, Log 7,
    // Costs 8, Settings 9, Alerts 0 (Daily is off the bar); Infra is past the tenth, so Tab reaches it.
    let ids = [
        "kblab",
        "home",
        "reports",
        "projects",
        "flow",
        "sessions",
        "log",
        "costs",
        "settings",
        "alerts",
        "infra",
        "releases",
        "schedules",
    ];
    let digits: Vec<Option<usize>> = ids.iter().map(|id| bar_digit(id)).collect();
    assert_eq!(
        digits,
        [
            Some(1),
            Some(2),
            Some(3),
            Some(4),
            Some(5),
            Some(6),
            Some(7),
            Some(8),
            Some(9),
            Some(0),
            None,
            None,
            None
        ]
    );
}

#[test]
fn a_bar_label_is_the_digit_and_title_or_the_title_alone() {
    assert_eq!(bar_label("sessions"), "6 Sessions");
    assert_eq!(bar_label("costs"), "8 Costs");
    assert_eq!(
        bar_label("scorecard"),
        "Scorecard",
        "off the bar: Tab reaches it"
    );
    assert_eq!(bar_label("settings"), "9 Settings");
    assert_eq!(bar_label("alerts"), "0 Alerts", "the tenth is 0");
    assert_eq!(bar_label("infra"), "Infra", "past the tenth");
    assert_eq!(bar_label("daily"), "Daily", "off the bar");
}

#[test]
fn a_retired_name_that_became_a_section_opens_that_section() {
    assert_eq!(section("ci"), Some("ci"));
    assert_eq!(section("Machines"), Some("machines"));
    assert_eq!(section("jobs"), Some("jobs"));
    assert_eq!(section("shepherd"), Some("shepherd"));
    assert_eq!(section("history"), Some("history"));
    assert_eq!(section("actions"), Some("actions"));
    assert_eq!(
        section("forecast"),
        None,
        "the ETA column is no section of its own"
    );
    assert_eq!(
        section("today"),
        Some("day"),
        "the TUI's Today is Log's Day, not its first inner tab"
    );
    assert_eq!(moved("log", ""), None, "a bare tab moved nowhere");
    assert_eq!(section("outbox"), Some("outbox"));
    assert_eq!(
        section("board"),
        None,
        "the old Board tab is the Tasks table"
    );
    assert_eq!(
        section("agents"),
        Some("agents"),
        "the Agents root is its section"
    );
    assert_eq!(section("ops"), Some("ops"), "the Ops root is its section");
    assert_eq!(section("focus"), None, "Daily has no focus section");
    assert_eq!(section("infra"), None, "a live tab is not a section");
    assert_eq!(section("waiting"), None, "Home has no waiting section");
    assert_eq!(section("nope"), None);
}

#[test]
fn every_section_is_in_exactly_one_inner_tab() {
    for t in &TABS {
        assert_eq!(groups_check(t), Ok(()), "{}", t.id);
    }
    assert_eq!(resolve("costs").unwrap().inner.len(), 4);
    assert_eq!(resolve("infra").unwrap().inner.len(), 7);
}

#[test]
fn a_section_with_its_own_page_size_names_it_and_every_other_pages_at_fold_rows() {
    for (s, n) in PAGE_ROWS {
        let (tab, sec) = s.split_once('/').map_or((None, *s), |(t, x)| (Some(t), x));
        assert!(
            TABS.iter()
                .any(|t| tab.is_none_or(|id| t.id == id) && t.sections.contains(&sec)),
            "{s} is no tab's section"
        );
        assert_ne!(*n, FOLD_ROWS, "{s} restates the default page size");
        assert_eq!(page_rows(s), *n);
    }
    // A shared table scrolls its rows in its panel, so none pages short to fit the screen.
    for s in [
        "actions",
        "table",
        "sessions",
        "work",
        "intake",
        "flow/state",
    ] {
        assert_eq!(page_rows(s), FOLD_ROWS, "{s} pages short");
    }
    assert_eq!(page_rows("jobs"), 200);
    assert_eq!(
        page_rows("candidates"),
        crate::queue::CANDIDATES_SHOWN,
        "the TUI fold"
    );
}

#[test]
fn log_is_one_inner_tab_per_record_and_old_links_open_theirs() {
    let log = resolve("log").unwrap();
    let titles: Vec<&str> = log.inner.iter().map(|i| i.title).collect();
    assert_eq!(titles, ["Work", "Day", "Actions", "Changes"]);
    let at = |w: Option<&str>| inner_tab(log, w).map(|i| i.id);
    assert_eq!(at(None), Some("work"));
    assert_eq!(at(Some("history")), Some("day"));
    assert_eq!(at(Some("actions")), Some("actions"));
    // What left Log: each old link opens its new home.
    for (old, tab, sec) in [
        ("rundowns", "reports", "rundowns"),
        ("intake", "flow", "intake"),
        ("judges", "sessions", "fleet"),
        ("verdicts", "sessions", "fleet"),
        ("ranked", "log", "day"),
    ] {
        assert_eq!(
            moved("log", old).map(|(t, s)| (t.id, s)),
            Some((tab, sec)),
            "{old}"
        );
    }
    let reports = resolve("reports").unwrap();
    assert_eq!(
        inner_tab(reports, Some("rundowns")).map(|i| i.id),
        Some("rundowns")
    );
    // a retired name that is a Log section (`#actions`) lands on the inner tab holding it
    assert_eq!(at(section("actions")), Some("actions"));
}

#[test]
fn a_project_page_has_one_departments_tab_with_the_chips_its_type_gets_and_old_ids_land_there() {
    let ids = |p: Vec<Inner>| p.iter().map(|i| i.id).collect::<Vec<_>>();
    let nine: Vec<&str> = [
        "product",
        "engineering",
        "ops",
        "design",
        "analytics",
        "marketing",
        "legal",
        "support",
        "money",
    ]
    .to_vec();
    assert_eq!(dept_tab_ids().collect::<Vec<_>>(), nine);
    assert_eq!(dept_tabs(Some("app")), nine);
    assert_eq!(dept_tabs(Some("game")), nine);
    assert_eq!(dept_tabs(Some("infra")), ["engineering", "ops"]);
    assert!(dept_tabs(None).is_empty());
    let work = [
        "overview",
        "sprint",
        "rows",
        "deliverables",
        "releases",
        "changelog",
        "stage",
        "activity",
        "knowledge",
    ];
    let page = [&work[..], &["departments"]].concat();
    assert_eq!(ids(project_page(&dept_tabs(Some("app")))), page);
    assert_eq!(ids(project_page(&dept_tabs(Some("infra")))), page);
    assert_eq!(ids(project_page::<&str>(&[])), work);
    assert_eq!(
        ids(project_depts(&dept_tabs(Some("infra")))),
        ["engineering", "ops"]
    );
    // every chip is a stages.md department, titled as it titles it
    let doc = crate::stages::stages_md_departments();
    assert_eq!(doc.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), nine);
    for d in &doc {
        let i = PROJECT_DEPTS.iter().find(|i| i.id == d.id).unwrap();
        assert_eq!(i.title, d.title.text(), "{}", d.id);
        for part in ["needs", "numbers", "pipes"] {
            assert!(i.sections.contains(&format!("p-{}-{part}", d.id).as_str()));
        }
    }
    assert!(
        PROJECT_PAGE.iter().all(|i| !nine.contains(&i.id)),
        "a department is a chip, never an inner tab"
    );
    let at = |w: &str| project_target(w).map(|(i, c)| (i.id, c));
    assert_eq!(at("build"), Some(("deliverables", None)));
    assert_eq!(at("p-build"), Some(("deliverables", None)));
    for old in ["sprints", "past", "p-sprint-past"] {
        assert_eq!(at(old), Some(("sprint", None)), "{old}");
    }
    assert_eq!(at("departments"), Some(("departments", None)));
    assert_eq!(
        at("departments/legal"),
        Some(("departments", Some("legal")))
    );
    assert_eq!(at("Departments/nope"), Some(("departments", None)));
    for d in &nine {
        assert_eq!(at(d), Some(("departments", Some(*d))), "old id {d}");
    }
    assert_eq!(at("p-legal-checks"), Some(("departments", Some("legal"))));
    assert_eq!(
        at("p-marketing-outbound"),
        Some(("departments", Some("marketing")))
    );
    assert_eq!(project_target("legal").map(|t| t.0.id), Some("departments"));
    assert_eq!(at("nope"), None);
    let mut all: Vec<&str> = PROJECT_PAGE
        .iter()
        .chain(PROJECT_DEPTS.iter())
        .flat_map(|i| i.sections.to_vec())
        .collect();
    let n = all.len();
    all.sort();
    all.dedup();
    assert_eq!(all.len(), n, "a section id names one inner tab or chip");
}

#[test]
fn every_projects_rows_are_the_tasks_table_and_the_boards_old_names_land_there() {
    let projects = resolve("projects").unwrap();
    let at = |w: Option<&str>| inner_tab(projects, w).map(|i| i.id);
    assert_eq!(at(None), Some("list"));
    assert_eq!(at(Some("deliverables")), Some("deliverables"));
    assert_eq!(at(Some("sprints")), Some("sprints"));
    assert_eq!(at(Some("requirements")), Some("ladder"));
    assert_eq!(at(Some("ladder")), Some("ladder"));
    let titles: Vec<&str> = projects.inner.iter().map(|i| i.title).collect();
    assert_eq!(titles, ["Projects", "Sprints", "Deliverables", "Ladder"]);
    // `#projects/all` and its board section open the Tasks table, a row link's search kept.
    for sec in ["all", "board"] {
        let (to, section) = moved("projects", sec).unwrap();
        assert_eq!((to.id, section), ("tasks", "table"), "{sec}");
    }
    // Coverage was its own inner tab until 2026-12-18; its old links open the Ladder.
    assert_eq!(at(Some("coverage")), Some("ladder"));
    assert!(!OFF_BAR.contains(&"board"), "no Board tab to leave off");
}

#[test]
fn infra_old_links_open_their_inner_tab() {
    let infra = resolve("infra").unwrap();
    let at = |w: Option<&str>| inner_tab(infra, w).map(|i| i.id);
    assert_eq!(at(None), Some("machines"));
    assert_eq!(at(Some("pools")), Some("machines"));
    // `ci` is the CI runners head's section, so the old CI inner tab's links open CI runners.
    assert_eq!(at(Some("ci")), Some("runners"));
    assert_eq!(at(Some("runners")), Some("runners"));
    assert_eq!(at(Some("waiting")), Some("runners"));
    assert_eq!(at(Some("runs")), Some("runs"));
    assert_eq!(at(Some("pipelines")), Some("pipelines"));
    assert_eq!(at(Some("tests")), Some("tests"));
    assert_eq!(at(Some("quarantine")), Some("tests"));
    assert_eq!(at(Some("jobs")), Some("jobs"));
    assert_eq!(at(Some("providers")), Some("providers"));
    let titles: Vec<&str> = infra.inner.iter().map(|i| i.title).collect();
    assert_eq!(
        titles,
        [
            "Machines",
            "CI runners",
            "Runs",
            "Pipelines",
            "Tests",
            "Jobs",
            "Providers"
        ]
    );
    // a retired tab name that became a section lands on the inner tab holding it
    assert_eq!(at(section("ci")), Some("runners"));
    assert_eq!(at(section("machines")), Some("machines"));
}

#[test]
fn an_unknown_section_in_a_group_fails_the_check() {
    // The negative control: the check is not vacuous.
    let costs = *resolve("costs").unwrap();
    const BAD: &[Inner] = &[Inner {
        id: "limits",
        title: "Limits",
        sections: &["burn", "nope"],
    }];
    assert!(groups_check(&Tab {
        inner: BAD,
        ..costs
    })
    .is_err());
    const DUP: &[Inner] = &[
        Inner {
            id: "a",
            title: "A",
            sections: &["totals", "sessions", "spend", "table"],
        },
        Inner {
            id: "a",
            title: "A",
            sections: &[
                "burn",
                "consumers",
                "tokens",
                "langfuse",
                "sections",
                "budget",
            ],
        },
    ];
    assert!(groups_check(&Tab {
        inner: DUP,
        ..costs
    })
    .is_err());
    // Out of order is not sound either: Limits before Spend, which `sections` lists first.
    const ORDER: &[Inner] = &[
        Inner {
            id: "limits",
            title: "Limits",
            sections: &["burn", "consumers"],
        },
        Inner {
            id: "spend",
            title: "Spend",
            sections: &["totals", "sessions", "spend", "table", "sections"],
        },
        Inner {
            id: "tokens",
            title: "Tokens",
            sections: &["tokens", "langfuse"],
        },
        Inner {
            id: "budget",
            title: "Budget",
            sections: &["budget"],
        },
    ];
    assert!(groups_check(&Tab {
        inner: ORDER,
        ..costs
    })
    .is_err());
}

#[test]
fn the_inner_tab_a_word_opens() {
    let costs = resolve("costs").unwrap();
    let at = |w: Option<&str>| inner_tab(costs, w).map(|i| i.id);
    // the URL's inner tab opens
    assert_eq!(at(Some("tokens")), Some("tokens"));
    assert_eq!(at(Some(" Spend ")), Some("spend"));
    // a missing or unknown word falls to the first, Spend
    assert_eq!(at(None), Some("spend"));
    assert_eq!(at(Some("nope")), Some("spend"));
    // the spend table is Spend's, and the retired #costs/fleet link falls to Spend too
    assert_eq!(at(Some("fleet")), Some("spend"));
    assert_eq!(at(Some("sessions")), Some("spend"));
    // an old section link opens the inner tab now holding it
    assert_eq!(at(Some("burn")), Some("limits"));
    assert_eq!(at(Some("langfuse")), Some("tokens"));
    assert_eq!(at(Some("table")), Some("spend"));
    // a moved section still lands: fleet/tokens is costs/tokens, which Tokens holds, and the
    // inner tab's old name, costs/models, lands there too
    let (tab, sec) = moved("fleet", "tokens").unwrap();
    assert_eq!(inner_tab(tab, Some(sec)).map(|i| i.id), Some("tokens"));
    let (tab, sec) = moved("costs", "models").unwrap();
    assert_eq!(inner_tab(tab, Some(sec)).map(|i| i.id), Some("tokens"));
    // a tab with no inner tabs has none
    assert_eq!(inner_tab(resolve("tasks").unwrap(), Some("table")), None);
}

#[test]
fn flow_opens_on_work_and_its_old_links_still_land_there() {
    // Flow's figures went to Stats (P2 of we-ned-stats-on-composed-thunder.md); every old
    // section link still opens Work, where its panel is.
    let flow = resolve("flow").unwrap();
    let at = |n: Option<&str>| inner_tab(flow, n).map(|i| i.id);
    assert_eq!(at(None), Some("work"));
    for sec in [
        "flow",
        "state",
        "inbox",
        "candidates",
        "gates",
        "intake",
        "controls",
    ] {
        assert_eq!(at(Some(sec)), Some("work"), "{sec}");
    }
    assert_eq!(at(Some("stats")), Some("stats"));
    // an item's slug (`#flow/<slug>`) is no inner tab: it opens Work
    assert_eq!(at(Some("ucp-412")), Some("work"));
}

#[test]
fn the_queue_and_flow_old_ids_land_on_the_one_table_or_home() {
    // the Queue's old table and state ids, and the Flow tab's sections per state, still land:
    // a state on the one table under its chip, what waits on the human on Home
    for (tab0, old, tab, sec, chip) in [
        ("queue", "table", "flow", "state", None),
        ("queue", "waiting", "home", "needs", None),
        ("queue", "review", "flow", "state", Some("on a PR")),
        ("queue", "queued", "flow", "state", Some("ready")),
        ("queue", "done", "log", "work", None),
        ("flow", "needs", "home", "needs", None),
        ("flow", "stuck", "flow", "state", Some("stuck")),
        ("flow", "running", "flow", "state", Some("running")),
        ("flow", "pr", "flow", "state", Some("on a PR")),
        ("flow", "next", "flow", "state", Some("ready")),
    ] {
        assert_eq!(
            moved(tab0, old).map(|(t, s)| (t.id, s)),
            Some((tab, sec)),
            "{old}"
        );
        assert_eq!(moved_chip(tab0, old).map(|m| m.1), chip, "{old}");
    }
}

#[test]
fn releases_and_costs_inner_tabs_and_home_has_no_spend() {
    let costs = resolve("costs").unwrap();
    // Releases: the apps and an opened one, then Flow; its old Release runs tab is Infra's.
    let rel = resolve("releases").unwrap();
    let at = |w: Option<&str>| inner_tab(rel, w).map(|i| i.id);
    assert_eq!(at(None), Some("apps"));
    assert_eq!(at(Some("detail")), Some("apps"));
    assert_eq!(
        at(Some("runs")),
        Some("apps"),
        "no Release runs tab: falls to the first"
    );
    assert_eq!(at(Some("swimlanes")), Some("flow"));
    assert_eq!(at(Some("project:binks")), Some("apps"));
    // Costs' Sections is on Spend, beside the spend it cuts, and Home has no spend or health.
    assert_eq!(
        inner_tab(costs, Some("sections")).map(|i| i.id),
        Some("spend")
    );
    let home = resolve("home").unwrap();
    for gone in ["spend", "health", "vitals"] {
        assert!(!home.sections.contains(&gone), "{gone}");
    }
}

#[test]
fn vitals_head_the_overviews_agents_and_apps_are_releases_flags() {
    let rel = resolve("releases").unwrap();
    let titles: Vec<&str> = rel.inner.iter().map(|i| i.title).collect();
    // Timeline, not Flow: Flow is the agents site's tab.
    assert_eq!(titles, ["Apps", "Timeline", "Flags"]);
    assert_eq!(inner_tab(rel, Some("flags")).map(|i| i.id), Some("flags"));
    // The old words land there.
    assert_eq!(
        resolve("kblab").unwrap().sections,
        ["work", "agents", "ops", "directory"]
    );
    for tab in ["home", "kblab", "agents"] {
        assert_eq!(
            moved(tab, "vitals").map(|(t, s)| (t.id, s)),
            Some(("kblab", "agents")),
            "{tab}"
        );
    }
    for (tab, old) in [
        ("home", "vitals"),
        ("kblab", "vitals"),
        ("settings", "set-apps"),
        ("settings", "apps"),
    ] {
        let (to, sec) = moved(tab, old).unwrap();
        assert!(to.sections.contains(&sec), "{tab}/{old}");
    }
    assert_eq!(
        moved("settings", "settings-apps").map(|(t, s)| (t.id, s)),
        Some(("releases", "flags"))
    );
}

#[test]
fn intakes_gates_are_flows_and_settings_has_no_intake() {
    // The human, 2026-12-07: "dont need anything in settings for this LESS NOISE".
    let set = resolve("settings").unwrap();
    let ids: Vec<&str> = set.inner.iter().map(|i| i.id).collect();
    assert!(!ids.contains(&"intake"), "{ids:?}");
    assert!(!set.sections.contains(&"set-intake"), "{:?}", set.sections);
    assert!(resolve("flow").unwrap().sections.contains(&"gates"));
    for old in ["settings-intake", "set-intake", "intake"] {
        assert_eq!(
            moved("settings", old).map(|(t, s)| (t.id, s)),
            Some(("flow", "gates")),
            "{old}"
        );
    }
}

#[test]
fn dispatchs_controls_are_flows_and_settings_has_no_projects() {
    let set = resolve("settings").unwrap();
    let ids: Vec<&str> = set.inner.iter().map(|i| i.id).collect();
    assert_eq!(ids, ["fleet", "switches"]);
    assert!(
        !set.sections.contains(&"set-projects"),
        "{:?}",
        set.sections
    );
    assert!(resolve("flow").unwrap().sections.contains(&"controls"));
    for old in [
        "settings-projects",
        "set-projects",
        "projects",
        "settings-dispatch",
        "settings-classes",
        "settings-kinds",
    ] {
        assert_eq!(
            moved("settings", old).map(|(t, s)| (t.id, s)),
            Some(("flow", "controls")),
            "{old}"
        );
    }
    // the KPI bars are no settings (ar-11681): their old addresses open the vitals
    for old in ["settings-kpi", "bars"] {
        assert_eq!(
            moved("settings", old).map(|(t, s)| (t.id, s)),
            Some(("kblab", "agents")),
            "{old}"
        );
    }
    // the control: Fleet's other groups stay on Settings
    assert_eq!(moved("settings", "settings-pace"), None);
    assert_eq!(moved("settings", "settings-ci"), None);
}

#[test]
fn watches_have_one_table_alerts_and_settings_has_none() {
    let set = resolve("settings").unwrap();
    assert!(!set.sections.contains(&"watches"));
    assert!(set.inner.iter().all(|i| i.id != "watches"));
    for old in ["watches", "settings-watches"] {
        assert_eq!(
            moved("settings", old).map(|(t, s)| (t.id, s)),
            Some(("alerts", "watches")),
            "{old}"
        );
    }
    // the control: Settings' Switches stays
    assert_eq!(moved("settings", "switches"), None);
}

#[test]
fn a_count_shows_only_for_flagged_sections_of_that_inner_tab() {
    let costs = resolve("costs").unwrap();
    let n = |id: &str, f: &[&str]| inner_count(costs.inner.iter().find(|i| i.id == id).unwrap(), f);
    assert_eq!(n("limits", &[]), 0);
    assert_eq!(n("limits", &["burn"]), 1);
    assert_eq!(n("limits", &["burn", "consumers"]), 2);
    assert_eq!(n("tokens", &["tokens", "langfuse", "burn"]), 2);
    assert_eq!(n("spend", &["burn"]), 0);
}

#[test]
fn web_sites_open_on_home_without_moving_terminal_tabs_or_digits() {
    let tabs: Vec<_> = web_tabs().collect();
    for site in SITES {
        let first = tabs.iter().find(|t| t.site == site.id).unwrap();
        assert_eq!(first.id, site.opening);
        assert_eq!(first.title, "Home");
    }
    assert_eq!(tabs.len(), TABS.len() + 2);
    assert_eq!(site_tabs("agents").next().unwrap().id, "flow");
    assert_eq!(site_tabs("ops").next().unwrap().id, "alerts");
}
