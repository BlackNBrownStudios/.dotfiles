use super::*;
use hub_core::releases::read;
use hub_core::session_actions::Runner;

struct Fake(String);
impl Runner for Fake {
    fn run(&self, _: &[String]) -> Result<String, String> {
        Ok(self.0.clone())
    }
}

const AT: i64 = 1_794_002_400;

/// binks: prod read and ok, its Steam beta not read. The portfolio: one prod channel in
/// drift with a tripped watch.
fn sample() -> Releases {
    let row = |project: &str, id: &str, status: &str| {
        serde_json::json!({
            "project": project, "id": id, "channel": "prod", "implicit": false,
            "pinned": {"value": "v1.2.3", "source": "manifest"},
            "live": {"value": "v1.2.2", "source": "k8s", "image": "reg/app:v1.2.2"},
            "status": status, "probed_at": AT,
            "telemetry": [{"watch": "pmp-probe", "state": "TRIP", "since": AT}],
            "deps": ["unity-core"], "drift_since": AT,
        })
    };
    let mut green = row("binks", "binks-prod", "ok");
    green["telemetry"] = serde_json::json!([]);
    green["drift_since"] = serde_json::Value::Null;
    green["live"]["value"] = "v1.2.3".into();
    let steam = serde_json::json!({
        "project": "binks", "id": "binks-steam-beta", "channel": "beta", "implicit": false,
        "pinned": {"value": null, "source": "tag"},
        "live": {"value": null, "source": "steam", "error": "steam GetAppBetas failed"},
        "status": "unknown",
    });
    let raw = serde_json::json!({
        "generated_epoch": AT,
        "rows": [green, steam, row("kenneth-black-portfolio", "portfolio-preview-eu-west", "drift")],
    });
    read(&Fake(raw.to_string()), &[])
}

fn app<'a>(s: &'a Releases, project: &str) -> &'a App {
    s.apps.iter().find(|a| a.project == project).unwrap()
}

fn text(l: &Line) -> String {
    l.spans.iter().map(|s| s.content.as_ref()).collect()
}

#[test]
fn flow_draws_a_lane_a_workflow_with_its_runs_marked_by_state_and_says_why_release_is_empty() {
    use hub_core::builds::{Builds, Run};
    let run = |id, workflow: &str, state: &str, ago| Run {
        repo: "Org/flowprobe".into(),
        id,
        workflow: workflow.into(),
        state: state.into(),
        started: AT - ago,
        took: Some(600),
        ..Default::default()
    };
    let b = Builds {
        rows: vec![
            run(1, "Checks", "green", 80_000),
            run(2, "Checks", "red", 3_000),
        ],
        ..Default::default()
    };
    let mut v = ReleasesView::default();
    v.flow_ask("flowprobe 24h");
    let f = v.flow(&b, &Releases::default(), AT);
    let narrow = flow_page(f.clone(), Palette { no_color: true }, AT, 80);
    assert!(narrow.iter().all(|l| l.width() <= 80), "fits 80 columns");
    let out: Vec<String> = flow_page(f, Palette { no_color: true }, AT, 100)
        .iter()
        .map(text)
        .collect();
    assert!(out[0].contains("flowprobe, window 24h"), "{out:?}");
    assert!(
        out.iter().any(|l| l.starts_with("X failed")),
        "the legend: {out:?}"
    );
    let lane = out
        .iter()
        .find(|l| l.starts_with("Checks"))
        .expect("a Checks lane");
    assert!(
        lane.contains('=') && lane.contains('X') && lane.find('=') < lane.find('X'),
        "green then red, oldest left: {lane}"
    );
    assert!(out.iter().any(|l| l == "CI (1)"), "{out:?}");
    assert!(out.iter().any(|l| l == "  no release joins"), "{out:?}");
    assert!(
        out.iter().any(|l| l.trim_end().ends_with("now")),
        "an axis: {out:?}"
    );
}

#[test]
fn flow_takes_a_day_pair_says_what_it_clipped_ends_its_axis_there_and_w_leaves_it_for_the_names() {
    let mut v = ReleasesView::default();
    // A word that is a day pair is the window, in either order with the project.
    v.flow_ask("2000-01-01..2000-01-05 flowprobe");
    assert_eq!(
        (v.flow_project.as_str(), v.flow_window.as_str()),
        ("flowprobe", "2000-01-01..2000-01-05")
    );
    let f = v.flow(&Default::default(), &Releases::default(), AT);
    let out: Vec<String> = flow_page(f, Palette { no_color: true }, AT, 100)
        .iter()
        .map(text)
        .collect();
    assert!(
        out.iter().any(|l| l.starts_with(
            "Timeline window Clipped 2000-01-01..2000-01-05 is outside the ledger's 30 days"
        )),
        "{out:?}"
    );
    // An old pair is the default window, so the axis ends now; a pair ending before now ends on its own day.
    let ended = Flow {
        window: "x".into(),
        t0: AT - 3 * 86_400,
        t1: AT - 2 * 86_400,
        ci: vec![hub_core::lanes::Lane {
            label: hub_core::display::Shown::name("Checks"),
            sub: hub_core::display::Shown::sub("1 run"),
            segs: vec![],
        }],
        ..Default::default()
    };
    let t1 = ended.t1;
    let lines: Vec<String> = flow_page(ended, Palette { no_color: true }, AT, 100)
        .iter()
        .map(text)
        .collect();
    assert!(
        lines.iter().all(|l| !l.trim_end().ends_with("now")),
        "{lines:?}"
    );
    // The default (nothing set) is drawn as 7d, so w goes on to 30d; a pair starts the names over.
    let mut d = ReleasesView::default();
    d.flow_next_window();
    assert_eq!(d.flow_window, "30d");
    assert!(
        lines
            .iter()
            .any(|l| l.trim_end().ends_with(&crate::fmt::clock(t1 - 60, AT))),
        "a pair ends its axis on its last minute: {lines:?}"
    );
    v.flow_next_window();
    assert_eq!(v.flow_window, "24h", "from a pair w starts the names over");
    v.flow_next_window();
    v.flow_next_window();
    v.flow_next_window();
    assert_eq!(v.flow_window, "24h", "24h, 7d, 30d, then round");
}

/// The Apps page as `hub --tab releases` prints it: over the table, the table, under it.
fn apps(s: &Releases, w: usize, now: i64) -> [Vec<String>; 3] {
    ReleasesView::default()
        .apps(s, None, Palette::default(), (w, now, false))
        .map(|ls| ls.iter().map(text).collect())
}

// What each line says is hub_core::releases::page's (its tests); these pin where the hub draws it.
#[test]
fn the_head_and_lead_sit_over_the_chips_and_the_runs_count_under_the_table() {
    let [top, _, under] = apps(&sample(), 80, AT + 120);
    assert!(top[0].starts_with("APPS (2)"), "{top:?}");
    assert!(top[1].starts_with("apps 2   drift 1   ok 1"), "{top:?}");
    assert!(
        top.last().unwrap().contains("all"),
        "the view's chips close the top: {top:?}"
    );
    assert_eq!(
        under.last().map(String::as_str),
        Some("Release runs: reading...")
    );
}

#[test]
fn a_view_that_hides_every_app_says_which_keys_bring_them_back() {
    let s = sample();
    let mut v = ReleasesView::default();
    v.table.view.q = "nothing-matches".into();
    let [top, grid, _] = v.apps(&s, None, Palette::default(), (80, AT, true));
    assert!(
        text(&top[0]).starts_with("APPS (0 of 2)"),
        "{}",
        text(&top[0])
    );
    assert_eq!(
        text(&grid[0]),
        "No app matches.  (/ query, f state, x clears)"
    );
}

#[test]
fn each_app_is_one_row_that_fits_eighty_columns_with_what_is_live() {
    let [_, t, _] = apps(&sample(), 80, AT);
    let head = &t[0];
    for col in ["app", "stage", "deployed", "status", "channels"] {
        assert!(head.contains(col), "{head}");
    }
    assert_eq!(t.len(), 3, "a header and one row per app, not per channel");
    assert!(t.iter().all(|l| l.chars().count() <= 80));
    let binks = t.iter().find(|l| l.contains("binks ")).unwrap();
    assert!(
        binks.contains("v1.2.3 prod") && binks.contains("ok") && binks.contains("1 not read, 1 ok"),
        "{binks}"
    );
    assert!(t[1].contains("drift"), "drift first: {}", t[1]);
}

#[test]
fn a_long_value_never_hides_the_app_column_at_eighty_columns() {
    let mut s = sample();
    s.apps[0].project = "an-app-whose-name-is-longer-than-any-column-has-room-for".into();
    s.apps[0].live_text = hub_core::display::Shown::sub(&"v1.2.3-rc.4+build.5678 prod ".repeat(4));
    let [_, t, _] = apps(&s, 80, AT);
    assert!(t[0].starts_with("app"), "{}", t[0]);
    assert!(t.iter().any(|l| l.starts_with("an-app-whose")), "{t:?}");
    assert!(t.iter().any(|l| l.starts_with("binks")), "{t:?}");
    assert!(t.iter().all(|l| l.chars().count() <= 80));
}

#[test]
fn a_wide_table_shows_the_last_deploy() {
    let mut s = sample();
    s.apps[0].last_deploy_text = hub_core::display::Shown::note("11-06 15:00 ok");
    let [_, wide, _] = apps(&s, 160, AT);
    assert!(wide[0].contains("last deploy"), "{}", wide[0]);
    assert!(wide[1].contains("11-06 15:00 ok"), "{}", wide[1]);
}

#[test]
fn the_selected_app_is_marked() {
    let s = sample();
    let mut v = ReleasesView::default();
    v.table.sel = 1;
    let p = Palette::default();
    let [_, grid, _] = v.apps(&s, None, p, (80, AT, true));
    assert_eq!(grid[2].style, p.sel());
}

#[test]
fn a_new_snapshot_keeps_the_selected_app() {
    let s = sample();
    let mut v = ReleasesView::default();
    v.table.view.sort = "project".into();
    v.table.view.dir = hub_core::table::Dir::Asc;
    v.reselect(&s, Some("kenneth-black-portfolio".into()));
    assert_eq!(v.table.sel, 1);
    v.table.sel = 9;
    v.reselect(&s, Some("gone".into()));
    assert_eq!(v.table.sel, 1);
}

#[test]
fn a_query_finds_an_app_by_a_channel_it_folds() {
    let s = sample();
    let mut v = ReleasesView::default();
    v.table.view.q = "binks-steam-beta".into();
    let shown = v.shown(&s);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].project, "binks");
}

fn pane(a: &App, others: bool, cl: Option<&Result<Changelog, String>>, w: usize) -> Vec<String> {
    detail(a, others, Palette::default(), AT, w, cl, None)
        .iter()
        .map(text)
        .collect()
}

/// The app's context lines as `app_status` builds them, each a link, for one tripped watch.
fn firing_context() -> Vec<hub_core::session_page::Part> {
    let w = hub_core::fleet::runner::Watch {
        watch: "alpha-spend".into(),
        project: "alpha".into(),
        state: "TRIP".into(),
        ..Default::default()
    };
    hub_core::app_status::context("alpha", &[w])
}

#[test]
fn the_pane_says_the_apps_checks_as_its_web_page_does() {
    use hub_core::app_status::{AppStatus, Check, Day, Incident};
    let day = |ok, fail| Day {
        at: AT,
        ok,
        fail,
        text: hub_core::display::Shown::default(),
    };
    let st = AppStatus {
        app: "alpha".into(),
        groups: vec!["alpha".into(), "alpha-beta".into()],
        unchecked: vec!["alpha-beta".into()],
        banner: hub_core::display::Shown::note("Partial outage: api"),
        level: Level::Bad,
        newest: Some(AT - 120),
        context: firing_context(),
        checks: vec![Check {
            check_name: "api".into(),
            gatus_group: "alpha".into(),
            state: "Down".into(),
            level: Level::Bad,
            uptime: vec![("24h".into(), "50%".into())],
            days: vec![day(0, 0), day(288, 0), day(280, 8)],
            latency: vec![],
            latency_text: hub_core::display::Shown::note("p50 80ms, p95 120ms"),
        }],
        incidents: vec![Incident {
            check_name: "api".into(),
            from: AT - 600,
            to: None,
            fails: 3,
        }],
        monitor: None,
        errors: vec![],
        at: AT,
    };
    let s = sample();
    let lines: Vec<String> = detail(
        app(&s, "binks"),
        false,
        Palette { no_color: true },
        AT,
        100,
        None,
        Some(&Ok(st)),
    )
    .iter()
    .map(text)
    .collect();
    let all = lines.join("\n");
    for said in [
        "STATUS  Partial outage: api",
        "  Watches        1 watch, 1 firing",
        "  Firing         alpha-spend",
        "CHECKS (1)\nNo Gatus check yet: alpha-beta\napi Down alpha   up 24h 50%",
        "  Latency        p50 80ms, p95 120ms",
        "  Last 3 days\n        . \u{2588} x",
        "No response times in 24 hours.",
        "  ongoing       3",
    ] {
        assert!(all.contains(said), "{said}: {all}");
    }
    assert!(all.find("INCIDENTS") < all.find("CHANNELS"), "{all}");
    let unread: Vec<String> = detail(
        app(&s, "binks"),
        false,
        Palette::default(),
        AT,
        100,
        None,
        Some(&Err("CC_VM_SERVICE is not set".into())),
    )
    .iter()
    .map(text)
    .collect();
    assert!(unread
        .iter()
        .any(|l| l.contains("not read: CC_VM_SERVICE is not set")));
}

#[test]
fn the_pane_draws_the_app_page_then_its_changelog_and_flags_and_folds_each_channel_until_f() {
    let s = sample();
    let binks = app(&s, "binks");
    let shut = pane(binks, false, None, 80);
    assert_eq!(shut[0], "BINKS  v1.2.3 prod, ok");
    assert!(!shut.iter().any(|l| l.contains("Pinned")), "{shut:?}");
    let open = pane(binks, true, None, 80);
    let at = |k: &str| open.iter().position(|l| l.contains(k)).unwrap();
    assert!(at("Status reading") < at("CHANNELS") && at("CHANNELS") < at("Pinned"));
    assert!(at("steam GetAppBetas failed") < at("HISTORY"), "{open:?}");
    assert!(at("HISTORY") < at("BUILDS") && at("BUILDS") < at("Changelog"));
    assert!(
        open[at("Flags")..]
            .concat()
            .contains("#releases/apps/binks"),
        "{open:?}"
    );
}

#[test]
fn a_long_name_never_hides_the_channels_on_an_app_page() {
    let s = sample();
    let mut a = app(&s, "binks").clone();
    a.channels[1].id = "a-channel-id-that-runs-on-".repeat(4);
    for w in [80, 120] {
        let lines = pane(&a, true, None, w);
        let all = lines.join("\n");
        for n in ["binks-prod", "a-channel-id-that-run", "prod", "beta"] {
            assert!(all.contains(n), "at {w} the pane hides {n}: {all}");
        }
        assert!(lines.iter().all(|l| l.chars().count() <= w), "{all}");
    }
}

fn changelog(tag: &str, text: &str) -> Changelog {
    Changelog {
        project: "binks".into(),
        tag: tag.into(),
        prev: Some("v1".into()),
        source: "merged PRs".into(),
        tag_range: format!("v1..{tag}"),
        changelog_md: text.into(),
        tags: ["v3", "v2", "v1"].map(String::from).to_vec(),
    }
}

#[test]
fn the_pane_ends_in_the_changelog_of_the_tag_on_show_and_where_it_sits_in_the_picker() {
    let s = sample();
    let ok = Ok(changelog(
        "v2",
        "- a fix (#1)\n\n### Added\n- a long line that has to wrap at the pane width (#2)",
    ));
    let lines = pane(app(&s, "binks"), false, Some(&ok), 40);
    let at = lines.iter().position(|l| l.contains("Changelog")).unwrap();
    let head = lines[at..at + 2].join(" ");
    assert!(head.contains("v2") && head.contains("2 of 3"), "{lines:?}");
    assert!(lines.iter().any(|l| l.trim() == "- a fix (#1)"));
    assert!(lines.iter().any(|l| l.trim() == "### Added"));
    assert!(lines.iter().any(|l| l.contains("(#2)")), "{lines:?}");
    assert!(lines.iter().all(|l| l.chars().count() <= 40), "{lines:?}");
}

#[test]
fn a_changelog_still_being_read_or_refused_or_empty_says_so() {
    let s = sample();
    let a = app(&s, "binks");
    assert!(pane(a, false, None, 80)
        .iter()
        .any(|l| l.contains("Changelog") && l.contains("reading...")));
    let err = Err("release-state: binks has no release tags".to_string());
    assert!(pane(a, false, Some(&err), 100)
        .iter()
        .any(|l| l.contains("binks has no release tags")));
    let none = Ok(changelog("v2", ""));
    assert!(pane(a, false, Some(&none), 80)
        .iter()
        .any(|l| l.trim() == "no merged PRs in v1..v2"));
}

#[test]
fn the_picker_walks_older_and_newer_and_stops_at_the_ends() {
    let mut v = ReleasesView::default();
    assert_eq!(v.pick(1), None, "nothing read, nothing to pick");
    v.cl.read = Some(Ok(changelog("v2", "")));
    assert_eq!(v.pick(1).as_deref(), Some("v1"));
    assert_eq!(v.pick(-1).as_deref(), Some("v3"));
    v.cl.read = Some(Ok(changelog("v1", "")));
    assert_eq!(v.pick(1), None);
    v.cl.read = Some(Err("gone".into()));
    assert_eq!(v.pick(1), None);
}

/// A version's page with a long row title and a long app name, as the pane draws it at `w`.
fn version_page(w: usize) -> String {
    use hub_core::display::Shown;
    use hub_core::version_page as vp;
    let long = "a-title-that-runs-on-and-on-".repeat(6);
    let v = vp::Page {
        project: "game".into(),
        version: "0.5.4".into(),
        rows: vec![vp::Row {
            id: "game-12".into(),
            title: Shown::title(&long),
            state: "open".into(),
            ..Default::default()
        }],
        apps: vec![vp::AppRelease {
            app: "an-app-with-a-rather-long-name".into(),
            tag: "v0.5.4-an-app-with-a-rather-long-name3".into(),
            state: "green".into(),
            page: Some(hub_core::release_page::Page {
                project: "an-app-with-a-rather-long-name".into(),
                tag: "v0.5.4-an-app-with-a-rather-long-name3".into(),
                cuts: (1..=60)
                    .map(|n| hub_core::release_page::Cut {
                        app: "an-app-with-a-rather-long-name".into(),
                        tag: format!("v0.5.4-t{n}."),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }),
            ..Default::default()
        }],
        ..Default::default()
    };
    version("game/0.5.4", Some(&Ok(v)), Palette::default(), w)
        .iter()
        .map(|l| format!("{}\n", text(l)))
        .collect()
}

#[test]
fn a_long_title_never_hides_the_names_on_a_version_page() {
    for w in [80, 120] {
        let s = version_page(w);
        for n in [
            "game-12",
            "a-title-that-runs",
            "an-app-with-a-rather",
            "v0.5.4-an-app",
            "PIPELINES",
        ] {
            assert!(s.contains(n), "at {w} the page hides {n}: {s}");
        }
        assert!(
            s.lines().all(|l| l.chars().count() <= w),
            "a line runs past {w}: {s}"
        );
        let cuts = (1..=60).filter(|n| s.contains(&format!("v0.5.4-t{n}.")));
        assert_eq!(
            cuts.count(),
            60,
            "the pane has no pager, so none is left out"
        );
    }
}

#[test]
fn a_release_page_still_being_read_or_refused_says_so() {
    let p = Palette::default();
    let reading = release("game/0.5.4", None, p, 80);
    assert_eq!(text(&reading[0]), "> release game/0.5.4: reading...");
    let refused = release("game/0.5.4", Some(&Err("no such cut".into())), p, 80);
    assert_eq!(text(&refused[0]), "> release game/0.5.4: no such cut");
}
