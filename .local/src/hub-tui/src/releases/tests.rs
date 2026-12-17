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
    let out: Vec<String> = flow_lines(&f, Palette { no_color: true }, AT, 100)
        .iter()
        .map(text)
        .collect();
    assert!(out[0].starts_with("flowprobe  window 24h"), "{out:?}");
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
    let out: Vec<String> = flow_lines(&f, Palette { no_color: true }, AT, 100)
        .iter()
        .map(text)
        .collect();
    assert!(
        out.iter()
            .any(|l| l.starts_with("2000-01-01..2000-01-05 is outside the ledger's 30 days")),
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
    let lines: Vec<String> = flow_lines(&ended, Palette { no_color: true }, AT, 100)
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
        lines.iter().any(|l| l
            .trim_end()
            .ends_with(&crate::fmt::clock(ended.t1 - 60, AT))),
        "a pair ends its axis on its last minute: {lines:?}"
    );
    v.flow_next_window();
    assert_eq!(v.flow_window, "24h", "from a pair w starts the names over");
    v.flow_next_window();
    v.flow_next_window();
    v.flow_next_window();
    assert_eq!(v.flow_window, "24h", "24h, 7d, 30d, then round");
}

#[test]
fn the_header_is_hub_cores_columns() {
    use hub_core::table::Row;
    let lower: Vec<String> = HEADER
        .iter()
        .map(|h| {
            h.to_lowercase()
                .replace(' ', "_")
                .replace("app", "project")
                .replace("deployed", "live")
        })
        .collect();
    let all = App::COLUMNS;
    assert_eq!(lower, all[..HEADER.len()]);
    assert_eq!(all[HEADER.len()..], ["channel", "id"]);
}

#[test]
fn the_status_counts_apps_names_what_it_could_not_read_and_says_the_snapshots_age() {
    let (s, p) = (sample(), Palette::default());
    let st = ReleasesView::default().status(&s, p, AT + 120);
    assert_eq!(
        text(&st[0]),
        "What is deployed where, and which builds made it?"
    );
    assert!(
        text(&st[1]).starts_with("2 apps: 1 drift, 1 ok"),
        "{}",
        text(&st[1])
    );
    assert!(text(&st[1]).contains("(2m ago)"), "{}", text(&st[1]));
    assert!(!text(&st[1]).contains("older than"));
    assert_eq!(
        text(&st[2]),
        "1 channel not read: steam GetAppBetas failed (1)"
    );
    assert_eq!(st[2].style, p.warn());
    assert!(text(&st[3]).ends_with("2 of 2"), "{}", text(&st[3]));
}

#[test]
fn a_stale_snapshot_is_said_in_amber() {
    let (s, p) = (sample(), Palette::default());
    let st = ReleasesView::default().status(&s, p, AT + STALE_SECS + 1);
    assert!(text(&st[1]).contains("older than 1h"), "{}", text(&st[1]));
    assert_eq!(st[1].spans[2].style, p.warn());
}

#[test]
fn a_failed_read_names_the_error_and_draws_no_rows() {
    let s = Releases {
        summary: hub_core::display::Shown::sub("not read"),
        errors: vec![hub_core::display::Shown::note(
            "release-state show: no snapshot yet",
        )],
        ..Default::default()
    };
    let v = ReleasesView::default();
    let st = v.status(&s, Palette::default(), AT);
    assert_eq!(text(&st[3]), "unread: release-state show: no snapshot yet");
    assert_eq!(
        text(&v.table(&s, Palette::default(), 80, false)[0]),
        "no apps"
    );
}

#[test]
fn each_app_is_one_row_that_fits_eighty_columns_with_what_is_live() {
    let s = sample();
    let t = ReleasesView::default().table(&s, Palette::default(), 80, false);
    let head = text(&t[0]);
    for col in ["APP", "STAGE", "DEPLOYED", "STATUS", "CHANNELS"] {
        assert!(head.contains(col), "{head}");
    }
    assert_eq!(t.len(), 3, "a header and one row per app, not per channel");
    assert!(t.iter().all(|l| text(l).chars().count() <= 80));
    let binks = t.iter().map(text).find(|l| l.contains("binks ")).unwrap();
    assert!(
        binks.contains("v1.2.3 prod") && binks.contains("ok") && binks.contains("1 not read, 1 ok"),
        "{binks}"
    );
    assert!(
        text(&t[1]).contains("drift"),
        "drift first: {}",
        text(&t[1])
    );
}

#[test]
fn a_wide_table_shows_the_last_deploy() {
    let mut s = sample();
    s.apps[0].last_deploy_text = hub_core::display::Shown::note("11-06 15:00 ok");
    let wide = ReleasesView::default().table(&s, Palette::default(), 160, false);
    assert!(text(&wide[0]).contains("LAST DEPLOY"), "{}", text(&wide[0]));
    assert!(
        text(&wide[1]).contains("11-06 15:00 ok"),
        "{}",
        text(&wide[1])
    );
}

#[test]
fn a_channel_not_read_tints_the_channels_cell_amber_and_drift_the_status_red() {
    let (s, p) = (sample(), Palette::default());
    let cells = row(app(&s, "binks"), p);
    assert_eq!(cells[5].style, p.warn());
    assert_eq!(cells[3].style, p.good());
    let drift = row(app(&s, "kenneth-black-portfolio"), p);
    assert_eq!(drift[3].style, p.bad());
    assert_eq!(drift[5].style, Style::default());
    // CHECKS not read is amber, never dimmed to look like a blank; `no check` is the blank.
    assert_eq!(cells[4].style, p.warn());
    let mut down = app(&s, "binks").clone();
    down.checks.says = hub_core::display::Shown::note("no check");
    assert_eq!(row(&down, p)[4].style, p.dim());
    down.checks = hub_core::releases::Badge::new("Down", Level::Bad);
    assert_eq!(row(&down, p)[4].style, p.bad());
}

#[test]
fn an_app_with_no_lab_stage_says_a_dim_dash_as_the_web_does() {
    let (s, p) = (sample(), Palette::default());
    let mut a = app(&s, "binks").clone();
    a.stage = String::new();
    let cells = row(&a, p);
    assert_eq!((cells[1].text.as_str(), cells[1].style), ("-", p.dim()));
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
        context: vec![hub_core::session_page::Part::new("Firing", "alpha-spend").warn(true)],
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
            text: hub_core::display::Shown::note("down, ongoing"),
        }],
        monitor: None,
        errors: vec![],
        at: AT,
    };
    let s = sample();
    let lines: Vec<String> = detail(
        app(&s, "binks"),
        false,
        Palette::default(),
        AT,
        100,
        None,
        Some(&Ok(st)),
    )
    .iter()
    .map(text)
    .collect();
    let all = lines.join("\n");
    assert!(
        all.contains("Checks    Partial outage: api, checked"),
        "{all}"
    );
    assert!(
        all.contains("api  Down  24h 50%  p50 80ms, p95 120ms"),
        "{all}"
    );
    assert!(
        all.contains("    .|x"),
        "one mark a day, oldest first: {all}"
    );
    assert!(all.contains("no Gatus check yet: alpha-beta"), "{all}");
    assert!(all.contains("    Firing  alpha-spend"), "{all}");
    assert!(all.contains("api  down, ongoing"), "{all}");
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
fn the_pane_shows_the_headline_env_and_folds_the_others_until_f() {
    let s = sample();
    let binks = app(&s, "binks");
    let shut = pane(binks, false, None, 80);
    assert_eq!(shut[0], "> binks  v1.2.3 prod, ok");
    assert_eq!(shut[1], "  channels 1 not read, 1 ok");
    assert_eq!(shut[2], "  stage not read");
    assert!(
        shut.iter().any(|l| l.starts_with("  prod binks-prod")),
        "{shut:?}"
    );
    let fold = shut
        .iter()
        .find(|l| l.starts_with("+ 1 other channel"))
        .unwrap();
    assert_eq!(fold, "+ 1 other channel (F)  beta 1 not read");
    assert!(
        !shut.iter().any(|l| l.contains("binks-steam-beta")),
        "{shut:?}"
    );
    let open = pane(binks, true, None, 80);
    assert!(
        open.iter().any(|l| l.starts_with("- 1 other channel")),
        "{open:?}"
    );
    let beta = open
        .iter()
        .position(|l| l.contains("binks-steam-beta"))
        .unwrap();
    assert!(open[beta].contains("not read"), "{}", open[beta]);
    assert!(
        open[beta..]
            .iter()
            .any(|l| l.contains("steam GetAppBetas failed")),
        "{open:?}"
    );
}

#[test]
fn the_pane_says_both_sides_every_watch_and_the_deps() {
    let s = sample();
    let lines = pane(app(&s, "kenneth-black-portfolio"), false, None, 60);
    assert!(lines.iter().any(|l| l.contains("drift since")), "{lines:?}");
    assert!(lines
        .iter()
        .any(|l| l.contains("Pinned") && l.contains("v1.2.3 from manifest")));
    assert!(lines
        .iter()
        .any(|l| l.contains("Live") && l.contains("image")));
    assert!(lines
        .iter()
        .any(|l| l.contains("Watch") && l.contains("pmp-probe TRIP")));
    assert!(lines
        .iter()
        .any(|l| l.contains("Deps") && l.contains("unity-core")));
    assert!(
        !lines.iter().any(|l| l.contains("other channel")),
        "one env, no fold"
    );
    assert!(lines.iter().all(|l| l.chars().count() <= 60), "{lines:?}");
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
fn the_pane_lists_the_releases_with_when_the_one_before_and_where_each_reached() {
    use hub_core::display::Shown;
    use hub_core::release_graph::Shipment;
    let s = sample();
    let mut a = app(&s, "binks").clone();
    assert!(pane(&a, false, None, 80)
        .iter()
        .any(|l| l.contains("Releases") && l.contains("no tags read")));
    a.tag_line = "build".into();
    a.history = (0..10)
        .map(|i| Shipment {
            tag: format!("v0.5.0-binks{}", 10 - i),
            at_text: Shown::note("11-10"),
            prev: (i < 9).then(|| format!("v0.5.0-binks{}", 9 - i)),
            prev_text: Shown::sub(&if i < 9 {
                format!("v0.5.0-binks{}", 9 - i)
            } else {
                "first tag".into()
            }),
            reached_text: Shown::note_kept(if i == 0 {
                "binks-steam-beta 11-10"
            } else {
                "not recorded"
            }),
            ..Default::default()
        })
        .collect();
    let lines = pane(&a, false, None, 80);
    assert!(
        lines
            .iter()
            .any(|l| l.contains("10 build tags (no release tag yet)")),
        "{lines:?}"
    );
    assert!(
        lines.iter().any(|l| l
            .contains("v0.5.0-binks10  11-10  prev v0.5.0-binks9  reached binks-steam-beta 11-10")),
        "{lines:?}"
    );
    assert!(lines.iter().any(|l| l.contains("and 2 older")), "{lines:?}");
    let at = |k: &str| lines.iter().position(|l| l.contains(k)).unwrap();
    assert!(
        at("Releases") < at("Changelog"),
        "the history sits above the changelog"
    );
}

#[test]
fn the_pane_lists_the_apps_build_runs_newest_first_and_counts_the_one_running() {
    use hub_core::releases::AppBuild;
    let s = sample();
    let mut a = app(&s, "binks").clone();
    assert!(pane(&a, false, None, 100)
        .iter()
        .any(|l| l.contains("Builds") && l.contains("no build run joined")));
    let b = |tag: &str, state: &str, live: bool| AppBuild {
        tag: tag.into(),
        workflow: "Release builds".into(),
        state_text: hub_core::display::Shown::note(state),
        live,
        started_text: hub_core::display::Shown::note("11-11 00:16"),
        ended_text: hub_core::display::Shown::note(if live { "-" } else { "11-11 02:33" }),
        ..Default::default()
    };
    a.builds = vec![b("v0.5.0-binks8", "in progress 4m", true)];
    a.builds
        .extend((0..7).map(|i| b(&format!("v0.5.0-binks{}", 7 - i), "success", false)));
    let lines = pane(&a, false, None, 100);
    assert!(
        lines.iter().any(|l| l.contains("8 runs, 1 in progress")),
        "{lines:?}"
    );
    assert!(
        lines.iter().any(
            |l| l.contains("v0.5.0-binks7  Release builds  success  11-11 00:16 - 11-11 02:33")
        ),
        "{lines:?}"
    );
    assert!(lines.iter().any(|l| l.contains("and 2 older")), "{lines:?}");
    let at = |k: &str| lines.iter().position(|l| l.contains(k)).unwrap();
    assert!(at("v0.5.0-binks8") < at("v0.5.0-binks7"), "newest first");
    assert!(at("8 runs") < at("Changelog"));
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

#[test]
fn the_pane_lists_the_history_and_its_runs_and_says_a_failed_read() {
    use hub_core::releases::{Deploy, Deploys};
    let mut s = sample();
    let d = |version: &str, state: &str| Deploy {
        version: version.into(),
        state: state.into(),
        at: AT,
        url: Some("https://github.test/run/7".into()),
        ..Default::default()
    };
    let at = s.apps.iter().position(|a| a.project == "binks").unwrap();
    s.apps[at].channels[0].deploys = Deploys {
        source: "o/r".into(),
        prev: Some("v1".into()),
        history: vec![d("v3", "fail"), d("v2", "ok")],
        ..Default::default()
    };
    let p = Palette::default();
    let lines = pane(&s.apps[at], false, None, 200);
    assert!(
        lines.iter().any(|l| l.contains("Prev") && l.contains("v1")),
        "{lines:?}"
    );
    assert!(lines.iter().any(|l| l.contains("v2 ok")), "{lines:?}");
    let failed = detail(&s.apps[at], false, p, AT, 200, None, None)
        .into_iter()
        .find(|l| text(l).contains("v3 fail"))
        .unwrap();
    assert!(
        text(&failed).contains("https://github.test/run/7"),
        "{}",
        text(&failed)
    );
    let flags = detail(&s.apps[at], false, p, AT, 200, None, None)
        .into_iter()
        .map(|l| text(&l))
        .find(|l| l.contains("Flags"))
        .unwrap();
    assert!(
        flags.contains(&format!("#releases/apps/{}", s.apps[at].project)),
        "{flags}"
    );
    s.apps[at].channels[0].deploys = Deploys {
        source: "o/r".into(),
        error: Some(hub_core::display::Shown::note("gh api failed")),
        ..Default::default()
    };
    let lines = pane(&s.apps[at], false, None, 200);
    assert!(
        lines.iter().any(|l| l.contains("gh api failed (o/r)")),
        "{lines:?}"
    );
}
