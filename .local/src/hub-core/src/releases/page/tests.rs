use super::super::tests::{read, row as snap_row, snapshot, Fake};
use super::super::Level;
use super::*;
use crate::links::{Kind, Link};

/// The snapshot's epoch is 100: a minute later it is fresh, two hours later stale.
const FRESH: i64 = 160;
const OLD: i64 = 100 + 2 * STALE_SECS;

fn sample() -> Releases {
    read(&snapshot(vec![
        snap_row("a", "a-prod", "ok"),
        snap_row("d", "d-prod", "drift"),
    ]))
}

fn opts(now: i64) -> Opts<'static> {
    Opts {
        apps: View::default(),
        runs: None,
        now,
    }
}

fn texts(s: &Section) -> Vec<String> {
    s.parts
        .iter()
        .flat_map(|p| match p {
            Part::Line { runs } => vec![runs
                .iter()
                .map(|r| r.text.full())
                .collect::<Vec<_>>()
                .join(" ")],
            Part::Tiles { tiles } => tiles
                .iter()
                .filter(|t| !t.sub.is_empty())
                .map(|t| {
                    t.sub
                        .iter()
                        .map(|r| r.text.full())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect(),
            _ => vec![],
        })
        .collect()
}

/// Each tile row's tiles as `(label, value, tone)`.
fn tiles(s: &Section) -> Vec<Vec<(String, String, Tone)>> {
    s.parts
        .iter()
        .filter_map(|p| match p {
            Part::Tiles { tiles } => Some(
                tiles
                    .iter()
                    .map(|t| {
                        (
                            t.label.full().to_string(),
                            t.value.full().to_string(),
                            t.tone,
                        )
                    })
                    .collect(),
            ),
            _ => None,
        })
        .collect()
}

fn table(s: &Section) -> &Table {
    s.parts
        .iter()
        .find_map(|p| match p {
            Part::Table(t) => Some(&**t),
            _ => None,
        })
        .expect("no apps table")
}

fn only(p: Vec<Section>) -> Section {
    assert_eq!(p.len(), 1);
    p.into_iter().next().unwrap()
}

#[test]
fn the_head_counts_the_apps_and_the_lead_tiles_each_status_over_its_age() {
    let s = only(page(&sample(), &opts(FRESH)));
    assert_eq!(s.id, "table");
    let h = s.head.as_ref().unwrap();
    assert_eq!(
        (h.name.full(), h.count.as_deref(), h.tone),
        ("Apps", Some("2"), Tone::Plain)
    );
    assert_eq!(
        h.says.as_ref().map(|q| q.full()),
        Some("What is deployed where, and which builds made it?")
    );
    let t = |l: &str, v: &str, tone| (l.to_string(), v.to_string(), tone);
    assert_eq!(
        tiles(&s)[0],
        [
            t("apps", "2", Tone::Plain),
            t("drift", "1", Tone::Bad),
            t("ok", "1", Tone::Ok)
        ]
    );
    let lines = texts(&s);
    assert!(
        lines[0].starts_with("refreshed") && lines[0].ends_with("(1m ago)"),
        "{lines:?}"
    );
    assert!(!lines.iter().any(|l| l.starts_with("Snapshot taken")));
}

#[test]
fn the_lead_carries_the_queue_build_form_over_the_table() {
    let s = only(page(&sample(), &opts(FRESH)));
    let at = |f: fn(&Part) -> bool| s.parts.iter().position(f).unwrap();
    let form = at(|p| matches!(p, Part::Form(f) if f.action == "build-queue"));
    assert!(form < at(|p| matches!(p, Part::Table(_))));
}

#[test]
fn a_stale_snapshot_turns_the_head_amber_and_says_how_old_it_is() {
    let s = only(page(&sample(), &opts(OLD)));
    assert_eq!(s.head.as_ref().unwrap().tone, Tone::Warn);
    assert!(tiles(&s)
        .iter()
        .flatten()
        .any(|(label, value, tone)| label == "Release snapshot"
            && value == "Stale"
            && *tone == Tone::Warn));
    assert!(
        texts(&s)
            .iter()
            .any(|l| l.starts_with("Snapshot taken 2h ago")),
        "{:?}",
        texts(&s)
    );
}

#[test]
fn a_failed_read_says_unread_and_the_table_says_no_apps() {
    let r = read(&Fake(Err("release-state: no snapshot yet".into())));
    let s = only(page(&r, &opts(FRESH)));
    assert_eq!(
        tiles(&s)[0],
        [("apps".to_string(), "-".to_string(), Tone::Plain)]
    );
    assert!(
        texts(&s).iter().any(|l| l.starts_with("unread: ")),
        "{:?}",
        texts(&s)
    );
    let t = table(&s);
    assert!(t.rows.is_empty());
    assert_eq!(t.empty.as_ref().unwrap().full(), "No apps.");
}

#[test]
fn a_query_that_hides_every_app_counts_shown_of_total_and_says_no_match() {
    let o = Opts {
        apps: View::new::<App>("nothing-matches", "", "", ""),
        ..opts(FRESH)
    };
    let s = only(page(&sample(), &o));
    assert_eq!(s.head.as_ref().unwrap().count.as_deref(), Some("0 of 2"));
    let t = table(&s);
    assert!(t.rows.is_empty());
    assert_eq!(t.empty.as_ref().unwrap().full(), "No app matches.");
}

#[test]
fn a_row_opens_its_app_and_its_name_links_to_its_project_card() {
    let s = only(page(&sample(), &opts(FRESH)));
    let t = table(&s);
    assert_eq!((t.id, t.hint, t.cols.len()), ("rel", HINT, 8));
    let d = &t.rows[0];
    let go = d.go.as_ref().unwrap();
    assert_eq!((go.key, go.pick.as_str()), (OPEN, "d"));
    assert_eq!(d.cells[0].href.as_deref(), Some("#projects/d"));
    let ok = &t.rows[1];
    assert_eq!(ok.cells[3].tone, Tone::Ok, "an ok app's status is green");
}

#[test]
fn the_page_ends_in_the_release_runs_tile_or_says_it_is_reading() {
    let s = only(page(&sample(), &opts(FRESH)));
    assert_eq!(
        texts(&s).last().map(String::as_str),
        Some("Release runs: reading...")
    );
    let c = CountLine::new(
        "Release runs",
        3,
        "in 7d, 1 failed",
        Level::Warn,
        Link::to(Kind::ReleaseRuns, ""),
    );
    let o = Opts {
        runs: Some(&c),
        ..opts(FRESH)
    };
    let s = only(page(&sample(), &o));
    let Some(Part::Tiles { tiles }) = s.parts.last() else {
        panic!("no release runs tile")
    };
    let t = &tiles[0];
    assert_eq!(
        (t.label.full(), t.value.full(), t.tone),
        ("Release runs", "3", Tone::Warn)
    );
    assert_eq!(t.sub[0].text.full(), "in 7d, 1 failed");
    assert_eq!(t.href.as_deref(), Some(c.href.as_str()));
}

#[test]
fn the_columns_are_the_apps_own_less_the_two_that_only_filter() {
    use crate::table::Row as _;
    let keys: Vec<&str> = cols().iter().map(|c| c.key).collect();
    assert_eq!(keys, App::COLUMNS[..keys.len()]);
    assert_eq!(App::COLUMNS[keys.len()..], ["channel", "id"]);
}

#[test]
fn a_cell_is_tinted_only_where_it_says_trouble() {
    let s = sample();
    let mut a = s.apps.iter().find(|a| a.project == "a").unwrap().clone();
    a.unread = 1;
    a.checks = super::super::Badge::new("not read", Level::Warn);
    let c = row(&a).cells;
    assert_eq!(c[5].tone, Tone::Warn, "a channel not read tints CHANNELS");
    assert_eq!(c[4].tone, Tone::Warn, "checks not read keeps its amber");
    a.checks.says = Shown::note("no check");
    assert_eq!(row(&a).cells[4].tone, Tone::Dim, "no check is the blank");
    a.stage = String::new();
    let c = row(&a).cells;
    assert_eq!((c[1].value.as_str(), c[1].tone), ("-", Tone::Dim));
    let d = s.apps.iter().find(|a| a.project == "d").unwrap();
    let c = row(d).cells;
    assert_eq!(c[3].tone, Tone::Bad, "drift is red");
    assert_eq!(c[5].tone, Tone::Plain);
}

fn run(workflow: &str, state: &str) -> Action {
    Action {
        workflow: workflow.into(),
        state: state.into(),
        href: format!("#runs/{workflow}"),
        ..Action::default()
    }
}

/// The stage the tag started: release builds (linux red, mac green) and a deploy.
fn tag_stage() -> release_page::Stage {
    release_page::Stage {
        label: Shown::note("Started by the tag"),
        actions: vec![
            Action {
                jobs: vec![
                    crate::run_page::StageJob {
                        job: "linux".into(),
                        state: "red".into(),
                        step: "Build".into(),
                        ..Default::default()
                    },
                    crate::run_page::StageJob {
                        job: "mac".into(),
                        state: "green".into(),
                        ..Default::default()
                    },
                ],
                ..run("Release builds", "red")
            },
            run("Deploy", "green"),
        ],
    }
}

fn sample_channels() -> Vec<release_page::Channel> {
    vec![
        release_page::Channel {
            id: "steam-beta".into(),
            channel: "beta".into(),
            reached: true,
            text: Shown::note("deploy green"),
        },
        release_page::Channel {
            id: "steam".into(),
            channel: "default".into(),
            reached: false,
            text: Shown::default(),
        },
    ]
}

/// A release's page with a cut stage, a tag stage, two channels and two cuts of 0.5.4.
fn release_sample() -> release_page::Page {
    let cut = |tag: &str, state: &str, level: Level, wall_vs: &str| Cut {
        app: "game".into(),
        tag: tag.into(),
        state: state.into(),
        level,
        states: vec!["green".into(), state.into()],
        times: vec![Default::default(), Default::default()],
        wall_text: Shown::note("12m10"),
        wall_vs_text: Shown::note(wall_vs),
        href: format!("#releases/apps/game%2F{tag}"),
        ..Cut::default()
    };
    release_page::Page {
        project: "game".into(),
        version: "0.5.4".into(),
        tag: "v0.5.4-game2".into(),
        sha: "0123456789abcdef".into(),
        at_text: Shown::note("t10"),
        cut: Some(release_page::Stage {
            label: Shown::note("The cut"),
            actions: vec![run("Cut", "green")],
        }),
        stages: vec![tag_stage()],
        channels: sample_channels(),
        workflows: vec!["Cut".into(), "Release builds".into()],
        cuts: vec![
            cut("v0.5.4-game2", "red", Level::Bad, "+2m10"),
            cut("v0.5.4-game1", "green", Level::Ok, "-30s"),
        ],
        before_version: "0.5.3".into(),
        app_href: "#releases/apps/game".into(),
        version_href: "#releases/versions/game/0.5.4".into(),
        ..Default::default()
    }
}

fn cells(t: &Table, row: usize) -> Vec<String> {
    t.rows[row].cells.iter().map(|c| c.value.clone()).collect()
}

#[test]
fn a_release_page_draws_the_cut_as_a_pipeline_stage_by_stage() {
    let p = release(&release_sample(), &HashMap::new());
    let ids: Vec<&str> = p.iter().map(|s| s.id).collect();
    assert_eq!(ids, ["release", "cuts"]);
    let h = p[0].head.as_ref().unwrap();
    assert_eq!(h.name.full(), "Release game 0.5.4");
    assert_eq!(h.tone, Tone::Bad, "the cut on show is red");
    assert_eq!(
        h.says.as_ref().unwrap().full(),
        "red, v0.5.4-game2 tagged t10"
    );
    let t = table(&p[0]);
    let stages: Vec<String> = (0..t.rows.len()).map(|i| cells(t, i)[0].clone()).collect();
    assert_eq!(
        stages,
        ["The cut", "Tag", "Started by the tag", "", "Channels", ""],
        "the cut is drawn before the tag, a stage named on its first row"
    );
    assert_eq!(
        cells(t, 1)[5],
        "012345678",
        "the tag row shows the short sha"
    );
    let builds = cells(t, 2);
    assert_eq!(builds[1], "Release builds");
    assert_eq!(builds[5], "linux red at Build, 1 job green");
    assert_eq!(
        t.rows[2].cells[1].href.as_deref(),
        Some("#runs/Release builds")
    );
    assert_eq!(cells(t, 4)[2], "reached");
    assert_eq!(cells(t, 5)[2], "not yet");
    assert!(
        t.rows.iter().all(|r| r.cells.len() == t.cols.len()),
        "every row has a cell a column"
    );
}

#[test]
fn a_release_pages_cuts_mark_the_one_on_show_and_a_slower_wall_red() {
    let p = release(&release_sample(), &HashMap::new());
    let t = table(&p[1]);
    assert_eq!((t.pre, t.id), ("rk", "rel-rk"));
    let h = t.head.as_ref().unwrap();
    assert_eq!(h.count.as_deref(), Some("2"));
    assert_eq!(
        h.says.as_ref().unwrap().full(),
        "the first timed against 0.5.3"
    );
    assert!(
        t.cols.iter().all(|c| c.key != "app"),
        "one app's cuts need no app column"
    );
    assert_eq!(t.rows[0].kind, crate::view::Kind::Sel);
    assert_eq!(t.rows[1].kind, crate::view::Kind::Plain);
    let wall = |r: usize| {
        let c = &t.rows[r].cells[4];
        (c.value.clone(), c.more[0].tone)
    };
    assert_eq!(wall(0), ("12m10".into(), Tone::Bad));
    assert_eq!(wall(1), ("12m10".into(), Tone::Dim));
    assert_eq!(cells(t, 0)[3], "Cut green, Release builds red");
}

#[test]
fn the_cuts_table_takes_its_own_view_keys() {
    let q = HashMap::from([("rkq".to_string(), "game1".to_string())]);
    let p = release(&release_sample(), &q);
    let t = table(&p[1]);
    assert_eq!(t.rows.len(), 1);
    assert_eq!(t.head.as_ref().unwrap().count.as_deref(), Some("1 of 2"));
}

/// tool's release of the same version: one cut, whose one workflow is its own.
fn tool_release() -> release_page::Page {
    release_page::Page {
        project: "tool".into(),
        tag: "v0.5.4-tool1".into(),
        workflows: vec!["Publish".into()],
        cuts: vec![Cut {
            app: "tool".into(),
            tag: "v0.5.4-tool1".into(),
            state: "green".into(),
            states: vec!["green".into()],
            times: vec![Default::default()],
            ..Cut::default()
        }],
        ..Default::default()
    }
}

/// Version 0.5.4 of game: one done row with a merged PR, game red with two cuts, tool with one.
fn version_sample() -> version_page::Page {
    version_page::Page {
        project: "game".into(),
        version: "0.5.4".into(),
        status: "cut".into(),
        level: Level::Ok,
        cut_text: Shown::note("v0.5.4-game2 t10"),
        bar: version_page::Bar {
            done: 1,
            doing: 1,
            open: 1,
            dropped: 0,
        },
        rows: vec![version_page::Row {
            id: "game-1".into(),
            title: Shown::title("ship menu"),
            state: "done".into(),
            prs: vec![version_page::PrCell {
                pr_ref: "#12".into(),
                state: "merged".into(),
                url: "https://github.com/o/game/pull/12".into(),
            }],
            ..Default::default()
        }],
        apps: vec![
            AppRelease {
                app: "game".into(),
                tag: "v0.5.4-game2".into(),
                state: "red".into(),
                level: Level::Bad,
                page: Some(release_sample()),
                ..Default::default()
            },
            AppRelease {
                app: "tool".into(),
                tag: "v0.5.4-tool1".into(),
                page: Some(tool_release()),
                ..Default::default()
            },
        ],
        errors: vec![Shown::note("feed unreadable")],
        ..Default::default()
    }
}

#[test]
fn a_version_page_says_its_rows_apps_cuts_and_pipelines() {
    let v = version_sample();
    let p = version(&v, &HashMap::new());
    let ids: Vec<&str> = p.iter().map(|s| s.id).collect();
    assert_eq!(ids, ["version", "rows", "apps", "cuts", "pipelines"]);
    let h = p[0].head.as_ref().unwrap();
    assert_eq!(h.name.full(), "Version game 0.5.4");
    assert_eq!(h.says.as_ref().unwrap().full(), "cut, v0.5.4-game2 t10");
    assert_eq!(h.tone, Tone::Ok);
    assert_eq!(
        tiles(&p[0])[0][0],
        ("done".to_string(), "1".to_string(), Tone::Plain)
    );
    assert_eq!(texts(&p[0]), ["feed unreadable"]);
    assert_eq!(cells(table(&p[1]), 0)[..2], ["game-1", "ship menu"]);
    let pr = &table(&p[1]).rows[0].cells[5].more[0];
    assert_eq!(pr.text.full(), "#12 merged");
    assert_eq!(
        pr.href.as_deref(),
        Some("https://github.com/o/game/pull/12"),
        "each PR links to itself"
    );
    assert_eq!(cells(table(&p[2]), 0)[..3], ["game", "v0.5.4-game2", "red"]);
    assert_eq!(cells(table(&p[2]), 1)[5], "1", "each app counts its cuts");
    let cuts = table(&p[3]);
    let named: Vec<Vec<String>> = (0..3).map(|i| cells(cuts, i)[..2].to_vec()).collect();
    assert_eq!(
        named,
        [
            ["game", "v0.5.4-game2"],
            ["game", "v0.5.4-game1"],
            ["tool", "v0.5.4-tool1"]
        ],
        "every cut of every app"
    );
    assert_eq!(
        cells(cuts, 2)[4],
        "Publish green",
        "a cut names its own app's workflows"
    );
    let heads: Vec<&str> = p[4]
        .parts
        .iter()
        .filter_map(|x| match x {
            Part::Table(t) => t.head.as_ref().map(|h| h.name.full()),
            _ => None,
        })
        .collect();
    assert_eq!(heads, ["game v0.5.4-game2", "tool v0.5.4-tool1"]);
    let none = version(&version_page::Page::default(), &HashMap::new());
    assert_eq!(
        none.len(),
        3,
        "no app has a cut of it: no cuts, no pipeline"
    );
}

#[test]
fn a_version_pages_apps_are_found_by_name() {
    let q = HashMap::from([("raq".to_string(), "tool".to_string())]);
    let p = version(&version_sample(), &q);
    let apps = table(&p[2]);
    assert_eq!(apps.rows.len(), 1, "the search reads each app's name");
    assert_eq!(cells(apps, 0)[0], "tool");
}

#[test]
fn every_releases_table_has_its_own_prefix() {
    let mut pre: Vec<&str> = TABLES.iter().map(|(_, p)| *p).collect();
    pre.push("");
    let n = pre.len();
    pre.sort();
    pre.dedup();
    assert_eq!(pre.len(), n, "{TABLES:?}");
}

/// Every Field, Line and Tile of a part list, folds opened, as `label text` lines.
fn said_all(parts: &[Part]) -> Vec<String> {
    let runs = |r: &[Run]| {
        r.iter()
            .map(|r| r.text.full())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut out = vec![];
    for p in parts {
        match p {
            Part::Line { runs: r } => out.push(runs(r)),
            Part::Field { label, runs: r } => out.push(format!("{label} {}", runs(r))),
            Part::Tiles { tiles } => out.extend(
                tiles
                    .iter()
                    .map(|t| format!("{} {} {}", t.label.full(), t.value.full(), runs(&t.sub))),
            ),
            Part::Fold { parts, .. } => out.extend(said_all(parts)),
            _ => {}
        }
    }
    out
}

/// App d with a drifted channel, two deploys, a tripped watch, one shipment and a live build.
fn app_sample() -> App {
    use super::super::{AppBuild, Deploy, Deploys, Watch};
    use crate::release_graph::Shipment;
    let s = sample();
    let mut a = s.apps.iter().find(|a| a.project == "d").unwrap().clone();
    let r = &mut a.channels[0];
    r.drift_since = Some(100);
    let d = |version: &str, state: &str| Deploy {
        version: version.into(),
        state: state.into(),
        at: 100,
        url: Some("https://forge.test/run/7".into()),
        ..Default::default()
    };
    r.deploys = Deploys {
        source: "o/r".into(),
        prev: Some("v1".into()),
        history: vec![d("v3", "fail"), d("v2", "ok")],
        ..Default::default()
    };
    r.telemetry = vec![Watch {
        watch: "pmp-probe".into(),
        state: "TRIP".into(),
        level: Level::Bad,
        ..Default::default()
    }];
    a.history = vec![Shipment {
        tag: "v3".into(),
        href: "#releases/apps/d/v3".into(),
        reached_text: Shown::note_kept("not recorded"),
        ..Default::default()
    }];
    a.builds = vec![AppBuild {
        tag: "v3".into(),
        workflow: "Release builds".into(),
        live: true,
        url: "https://forge.test/run/8".into(),
        ..Default::default()
    }];
    a
}

/// Every link a part list's Fields and Lines carry, folds opened.
fn hrefs(parts: &[Part]) -> Vec<&str> {
    let mut out = vec![];
    for p in parts {
        match p {
            Part::Line { runs } | Part::Field { runs, .. } => {
                out.extend(runs.iter().filter_map(|r| r.href.as_deref()))
            }
            Part::Fold { parts, .. } => out.extend(hrefs(parts)),
            _ => {}
        }
    }
    out
}

#[test]
fn an_app_page_says_its_channels_sides_deploys_watches_releases_and_builds() {
    let a = app_sample();
    let p = app(&a, &HashMap::new(), 160);
    let ids: Vec<&str> = p.iter().map(|s| s.id).collect();
    assert_eq!(ids, ["app", "channels", "history", "builds"]);
    assert_eq!(p[1].parts.len(), 2, "the table, then each channel's detail");
    let said = said_all(&p[1].parts).join("\n");
    for fact in [
        "drift since",
        "Prev v1",
        "v3 fail run",
        "Watch pmp-probe TRIP",
    ] {
        assert!(said.contains(fact), "{fact}: {said}");
    }
    assert!(
        hrefs(&p[1].parts).contains(&"https://forge.test/run/7"),
        "a deploy links its run"
    );
    assert_eq!(
        table(&p[1]).rows[0].cells[2].tone,
        Tone::Bad,
        "a drift is red"
    );
    let history = table(&p[2]);
    assert_eq!(
        history.rows[0].cells[0].href.as_deref(),
        Some("#releases/apps/d/v3")
    );
    assert_eq!(
        history.rows[0].cells[3].tone,
        Tone::Dim,
        "a blank reach is muted"
    );
    let builds = table(&p[3]);
    assert_eq!(
        builds.rows[0].cells[0].href.as_deref(),
        Some("https://forge.test/run/8")
    );
    assert_eq!(p[3].parts.len(), 1);
    let head = builds.head.as_ref().unwrap();
    assert_eq!(head.says.as_ref().map(Shown::full), Some("1 in progress"));
}

fn day(at: i64, ok: u64, fail: u64) -> Day {
    Day {
        at,
        ok,
        fail,
        text: Shown::note_kept(&crate::app_status::uptime(ok, fail)),
    }
}

fn app_status(checks: Vec<Check>, incidents: Vec<Incident>) -> AppStatus {
    AppStatus {
        app: "pmp".into(),
        groups: vec!["pmp".into(), "pmp-beta".into()],
        unchecked: vec!["pmp-beta".into()],
        banner: Shown::note_kept("Partial outage: api"),
        level: Level::Bad,
        newest: Some(FRESH - 30),
        context: vec![],
        checks,
        incidents,
        monitor: None,
        errors: vec![],
        at: FRESH,
    }
}

fn charts(s: &Section) -> Vec<&Chart> {
    s.parts
        .iter()
        .filter_map(|p| match p {
            Part::Chart(c) => Some(c),
            _ => None,
        })
        .collect()
}

#[test]
fn a_status_page_says_its_banner_then_its_checks_then_its_incidents() {
    let p = status(&app_status(vec![], vec![]), &HashMap::new(), FRESH);
    let ids: Vec<_> = p.iter().map(|s| s.id).collect();
    assert_eq!(ids, ["app-status", "app-checks", "incidents"]);
    let head = p[0].head.as_ref().unwrap();
    assert_eq!(head.tone, Tone::Bad);
    assert_eq!(
        head.says.as_ref().map(Shown::full),
        Some("Partial outage: api")
    );
    assert_eq!(texts(&p[1]), ["No check reports for pmp or pmp-beta yet."]);
    assert_eq!(table(&p[2]).pre, "ri");
}

#[test]
fn a_day_bar_is_grey_with_no_result_green_with_no_failure_and_amber_or_red_by_how_many_failed() {
    let tones: Vec<_> = [day(0, 0, 0), day(0, 288, 0), day(0, 287, 1), day(0, 90, 10)]
        .iter()
        .map(|d| (day_bar(d).tone, day_bar(d).segs[0].hue))
        .collect();
    let want = [
        (Tone::Dim, "c-other"),
        (Tone::Ok, "idle"),
        (Tone::Warn, "busy"),
        (Tone::Bad, "wait"),
    ];
    assert_eq!(tones, want);
    assert!(day_bar(&day(0, 287, 1))
        .tip
        .full()
        .ends_with(": 99.65%, 1 failed of 288"));
}

#[test]
fn a_checks_latency_is_24_hourly_bars_with_an_hour_of_no_result_marked_none() {
    let at = 100 * 3600 + 120;
    let c = Check {
        check_name: "api".into(),
        gatus_group: "pmp".into(),
        state: "Operational".into(),
        days: vec![day(at, 288, 0); 90],
        latency: vec![(at - 3 * 3600, 180.0)],
        ..Default::default()
    };
    let mut s = app_status(vec![c.clone()], vec![]);
    s.at = at;
    let p = status(&s, &HashMap::new(), at);
    assert_eq!(p[1].head.as_ref().unwrap().count.as_deref(), Some("1"));
    assert_eq!(texts(&p[1])[0], "No Gatus check yet: pmp-beta");
    let cs = charts(&p[1]);
    assert_eq!(
        (cs[0].bars.len(), cs[0].unit, cs[0].phone),
        (90, Unit::None, 30)
    );
    let hours = &cs[1].bars;
    assert_eq!((hours.len(), cs[1].unit), (24, Unit::Ms));
    let had: Vec<_> = hours
        .iter()
        .filter(|b| !b.none)
        .map(|b| b.segs[0].v)
        .collect();
    assert_eq!(had, [180.0], "only the hour with a result has a bar");
    assert!(
        !hours[21].none,
        "the last bar is the hour before the read, so 3 hours back is 2 before it"
    );
    assert_eq!(
        hours[21].bar_label.len(),
        5,
        "an hour's label is its time, no date"
    );
    let quiet = Check {
        latency: vec![],
        ..c
    };
    let p = status(&app_status(vec![quiet], vec![]), &HashMap::new(), at);
    assert_eq!(charts(&p[1]).len(), 1);
    assert!(texts(&p[1]).contains(&"No response times in 24 hours.".to_string()));
}

#[test]
fn one_check_name_in_two_groups_draws_two_charts_each() {
    let c = Check {
        check_name: "api".into(),
        gatus_group: "pmp".into(),
        latency: vec![(0, 180.0)],
        ..Default::default()
    };
    let beta = Check {
        gatus_group: "pmp-beta".into(),
        ..c.clone()
    };
    let p = status(
        &app_status(vec![c.clone(), beta], vec![]),
        &HashMap::new(),
        FRESH,
    );
    let ids: Vec<_> = charts(&p[1]).iter().map(|c| c.id.clone()).collect();
    let want = [
        "rel-days-pmp-api",
        "rel-latency-pmp-api",
        "rel-days-pmp-beta-api",
        "rel-latency-pmp-beta-api",
    ];
    assert_eq!(ids, want, "one name in two groups is two charts");
}

#[test]
fn an_ongoing_incident_says_so_in_red() {
    let i = Incident {
        check_name: "api".into(),
        from: FRESH - 600,
        to: None,
        fails: 3,
    };
    let p = status(&app_status(vec![], vec![i]), &HashMap::new(), FRESH);
    let t = table(&p[2]);
    assert_eq!(cells(t, 0)[0], "api");
    assert_eq!(
        (t.rows[0].cells[2].value.as_str(), t.rows[0].cells[2].tone),
        ("ongoing", Tone::Bad)
    );
    assert_eq!(cells(t, 0)[3], "3");
}
