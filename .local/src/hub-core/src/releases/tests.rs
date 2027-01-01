use super::*;

#[test]
fn a_snapshot_reads_as_a_state_not_a_bare_flag() {
    let r = Releases {
        at: 100,
        ..Releases::default()
    };
    assert_eq!(r.state(100 + STALE_SECS), State::Live);
    assert_eq!(r.state(100 + STALE_SECS + 1), State::Stale(100));
    assert_eq!(Releases::default().state(1_000_000), State::Never);
}
use crate::table::View;

/// The tab with no queue items: the joins these tests pin need none.
pub(super) fn read(runner: &dyn Runner) -> Releases {
    super::read(runner, &[])
}

pub(super) struct Fake(pub(super) Result<String, String>);
impl Runner for Fake {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        assert_eq!(argv[..3], ["release-state", "show", "--json"]);
        self.0.clone()
    }
}

struct Asked(std::cell::RefCell<Vec<String>>);
impl Runner for Asked {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        *self.0.borrow_mut() = argv.to_vec();
        Ok(
            r#"{"project":"p","tag":"p-v2","prev":"p-v1","source":"merged PRs",
                "range":"p-v1..p-v2","text":"- a (#1)","tags":["p-v3","p-v2","p-v1"]}"#
                .into(),
        )
    }
}

#[test]
fn a_changelog_asks_the_collector_for_the_tag_and_walks_the_picker() {
    let a = Asked(Default::default());
    let c = changelog(&a, "p", Some("p-v2")).unwrap();
    assert_eq!(
        *a.0.borrow(),
        ["release-state", "changelog", "--json", "p", "p-v2"]
    );
    assert_eq!(
        (c.source.as_str(), c.prev.as_deref()),
        ("merged PRs", Some("p-v1"))
    );
    assert_eq!(c.neighbour(-1), Some("p-v3"));
    assert_eq!(c.neighbour(1), Some("p-v1"));
    assert_eq!(c.neighbour(2), None);
    assert_eq!(c.neighbour(-2), None);
    changelog(&a, "p", None).unwrap();
    assert_eq!(a.0.borrow().len(), 4, "no tag asks for the newest release");
}

#[test]
fn a_name_that_reads_as_an_option_never_reaches_the_collector() {
    let a = Asked(Default::default());
    assert!(changelog(&a, "-h", None).is_err());
    assert!(changelog(&a, "p", Some("--list")).is_err());
    assert!(a.0.borrow().is_empty());
    struct Down;
    impl Runner for Down {
        fn run(&self, _: &[String]) -> Result<String, String> {
            Err("release-state: p has no release tags".into())
        }
    }
    assert_eq!(
        changelog(&Down, "p", None).unwrap_err(),
        "release-state: p has no release tags"
    );
}

#[test]
fn a_host_with_no_snapshot_has_no_badge_and_a_broken_read_still_says_so() {
    let none = Fake(Err(
        "release-state: no snapshot yet; run: release-state refresh".into(),
    ));
    assert_eq!(channels(&none, "game"), Ok(vec![]));
    let broken = Fake(Err("jq: not found".into()));
    assert!(channels(&broken, "game").unwrap_err().contains("jq"));
}

pub(super) fn row(project: &str, id: &str, status: &str) -> serde_json::Value {
    serde_json::json!({
        "project": project, "id": id, "channel": "prod", "where": null, "implicit": false,
        "tag": null, "pinned": {"value": "v2", "source": "m"},
        "live": {"value": "v1", "source": "k8s"}, "status": status, "drift_since": null,
        "telemetry": [], "deps": [], "probed_at": 5,
    })
}

pub(super) fn snapshot(rows: Vec<serde_json::Value>) -> Fake {
    Fake(Ok(
        serde_json::json!({ "generated_epoch": 100, "rows": rows }).to_string(),
    ))
}

#[test]
fn exceptions_lead_worst_first_and_the_summary_counts_every_status() {
    let r = read(&snapshot(vec![
        row("a", "a-prod", "ok"),
        row("b", "b-prod", "unreleased"),
        row("c", "c-prod", "floating"),
        row("d", "d-prod", "drift"),
        row("e", "e-prod", "unknown"),
    ]));
    let ids: Vec<&str> = r.rows.iter().map(|x| x.id.as_str()).collect();
    assert_eq!(ids, ["d-prod", "e-prod", "c-prod", "a-prod", "b-prod"]);
    assert_eq!(
        tally(r.apps.iter().map(|a| a.status.as_str())),
        [
            ("drift", 1, Level::Bad),
            ("not read", 1, Level::Warn),
            ("floating", 1, Level::Warn),
            ("ok", 1, Level::Ok),
            ("unreleased", 1, Level::Ok)
        ]
    );
    assert_eq!(
        r.says(),
        "5 apps: 1 drift, 1 not read, 1 floating, 1 ok, 1 unreleased"
    );
    let apps: Vec<&str> = r.apps.iter().map(|x| x.project.as_str()).collect();
    assert_eq!(apps, ["d", "e", "c", "a", "b"]);
    assert_eq!(r.at, 100);
    assert_eq!(
        r.question,
        "What is deployed where, and which builds made it?"
    );
}

#[test]
fn a_status_the_reader_does_not_know_is_amber_never_folded_as_green() {
    let r = read(&snapshot(vec![row("a", "a", "melting")]));
    assert_eq!(r.rows[0].level, Level::Warn);
    assert!(!r.rows[0].green());
}

#[test]
fn a_legacy_drift_is_grey_and_calm_and_one_off_the_flow_is_at_least_amber() {
    let marked = |project: &str, status: &str, provenance: &str| {
        let mut v = row(project, project, status);
        v["provenance"] = provenance.into();
        v
    };
    let r = read(&snapshot(vec![
        marked("old", "drift", "legacy"),
        marked("hand", "ok", "outside"),
        marked("handdrift", "drift", "outside"),
        marked("cut", "drift", "flow"),
        row("snap", "snap", "drift"),
    ]));
    let level = |id: &str| r.rows.iter().find(|x| x.id == id).unwrap();
    let old = level("old");
    assert_eq!(
        (old.level, old.status_level, old.deploy_level),
        (Level::Neutral, Level::Neutral, Level::Neutral)
    );
    assert!(old.green(), "a grey row never asks for attention");
    // Made by hand after the line starts: amber though every fact agrees, red when they do not.
    assert_eq!(level("hand").level, Level::Warn);
    assert_eq!(level("handdrift").level, Level::Bad);
    // Negative controls: the flow's own drift, and a row from before provenance, stay red.
    assert_eq!(level("cut").level, Level::Bad);
    assert_eq!(level("snap").level, Level::Bad);
    let card = crate::cards::releases(&r);
    assert_eq!(
        card.parts
            .iter()
            .map(|p| (p.label.full(), p.value.full()))
            .collect::<Vec<_>>(),
        [
            ("Drift", "3"),
            ("To check", "1"),
            ("Unread", "0"),
            ("Legacy", "1")
        ]
    );
    assert!(
        card.lists[0].rows.iter().all(|f| f.text != "old"),
        "{:?}",
        card.lists[0].rows
    );
    // A tripped watch on a legacy channel is a fault in what runs: it still shows.
    let mut tripped = marked("old", "drift", "legacy");
    tripped["telemetry"] =
        serde_json::json!([{"watch": "w", "state": "TRIP", "since": 3, "severity": "urgent"}]);
    let r = read(&snapshot(vec![tripped]));
    assert_eq!(r.rows[0].level, Level::Bad);
}

#[test]
fn a_watch_raises_a_green_channel_and_pending_does_not() {
    let tel = |state: &str| {
        let mut v = row("a", "a", "ok");
        v["telemetry"] =
            serde_json::json!([{"watch": "w", "state": state, "since": 3, "severity": "urgent"}]);
        v
    };
    let level = |state: &str| read(&snapshot(vec![tel(state)])).rows[0].level;
    assert_eq!(level("TRIP"), Level::Bad);
    let mut normal = tel("TRIP");
    normal["telemetry"][0]["severity"] = "normal".into();
    assert_eq!(read(&snapshot(vec![normal])).rows[0].level, Level::Warn);
    assert_eq!(level("missing"), Level::Warn);
    assert_eq!(level("pending"), Level::Ok);
    assert_eq!(level("paused"), Level::Ok);
    let r = read(&snapshot(vec![tel("OK")]));
    assert_eq!(r.rows[0].telemetry_text, "1/1");
    let r = read(&snapshot(vec![tel("paused")]));
    assert_eq!(r.rows[0].telemetry_text, "0/1, 1 paused");
}

#[test]
fn a_blank_says_its_cause() {
    let side =
        |v: serde_json::Value, none: &str| serde_json::from_value::<Side>(v).unwrap().text(none);
    assert_eq!(
        side(
            serde_json::json!({"value": "v1", "source": "x"}),
            "none declared"
        ),
        "v1"
    );
    // A pin nothing recorded yet, and a live side nothing probes.
    assert_eq!(
        side(
            serde_json::json!({"value": null, "source": "none"}),
            "not recorded"
        ),
        "not recorded"
    );
    assert_eq!(
        side(
            serde_json::json!({"value": null, "source": "none"}),
            "none declared"
        ),
        "none declared"
    );
    assert_eq!(
        side(
            serde_json::json!({"source": "tag", "error": "no release tag"}),
            "none declared"
        ),
        "not recorded"
    );
    assert_eq!(
        side(
            serde_json::json!({"source": "k8s", "error": "timeout"}),
            "none declared"
        ),
        "not read"
    );
    // A channel moved by hand says so instead of a blank.
    assert_eq!(
        side(
            serde_json::json!({"value": null, "source": "manual", "reason": "set in Steamworks"}),
            "not recorded"
        ),
        "manual"
    );
}

#[test]
fn a_channel_with_no_history_says_why() {
    let with = |d: serde_json::Value| {
        let mut v = row("a", "a", "ok");
        v["deploys"] = d;
        read(&snapshot(vec![v])).rows.remove(0)
    };
    let none = with(serde_json::json!({"source": "none", "history": []}));
    assert_eq!(
        (none.prev_text.full(), none.last_deploy_text.full()),
        ("none declared", "none declared")
    );
    assert!(none.green());
    let empty = with(serde_json::json!({"source": "o/r", "history": []}));
    assert_eq!(
        (empty.prev_text.full(), empty.last_deploy_text.full()),
        ("not recorded", "not recorded")
    );
    let broken = with(serde_json::json!({"source": "o/r", "error": "gh api failed"}));
    assert_eq!(
        (broken.prev_text.full(), broken.last_deploy_text.full()),
        ("not read", "not read")
    );
    assert!(
        broken.green(),
        "an unread history says nothing about the channel"
    );
}

#[test]
fn a_failed_last_deploy_is_amber_and_stops_the_row_folding() {
    let with = |state: &str| {
        let mut v = row("a", "a", "ok");
        v["deploys"] = serde_json::json!({
            "source": "o/r", "prev": "v1",
            "last": {"version": "v2", "state": state, "at": 1_794_002_400, "url": "https://x/1"},
        });
        read(&snapshot(vec![v])).rows.remove(0)
    };
    let at = 1_794_002_400;
    let now = chrono::Local::now().timestamp();
    let ok = with("ok");
    assert_eq!(ok.prev_text, "v1");
    assert_eq!(ok.last_deploy_text.full(), format!("{} ok", stamp(at, now)));
    assert!(ok.green());
    let failed = with("fail");
    assert_eq!(
        failed.last_deploy_text.full(),
        format!("{} fail", stamp(at, now))
    );
    assert_eq!(
        (failed.deploy_level, failed.level),
        (Level::Warn, Level::Warn)
    );
    assert!(!failed.green());
}

#[test]
fn a_dependency_names_its_prod_pin_and_an_unlisted_one_stands_alone() {
    let mut app = row("app", "app-prod", "ok");
    app["deps"] = serde_json::json!(["lib", "other"]);
    let mut preview = row("lib", "lib-preview", "ok");
    preview["channel"] = "preview".into();
    preview["pinned"]["value"] = "p9".into();
    let r = read(&snapshot(vec![preview, app, row("lib", "lib-prod", "ok")]));
    let a = r.rows.iter().find(|x| x.project == "app").unwrap();
    assert_eq!(a.deps_text, "lib v2, other");
}

#[test]
fn an_implicit_row_labels_only_its_channel() {
    let mut v = row("a", "a", "released");
    v["implicit"] = true.into();
    v["channel"] = "release".into();
    let r = read(&snapshot(vec![v, row("b", "b-prod", "ok")]));
    let labels: Vec<&str> = r.rows.iter().map(|x| x.label.full()).collect();
    assert_eq!(labels, ["prod b-prod", "release"]);
}

/// One channel as the collector writes it: `live` None is a store it could not read.
fn chan(project: &str, id: &str, env: &str, live: Option<&str>, status: &str) -> serde_json::Value {
    let mut v = row(project, id, status);
    v["channel"] = env.into();
    v["pinned"] = serde_json::json!({"value": live, "source": "m"});
    v["live"] = match live {
        Some(l) => serde_json::json!({"value": l, "source": "k8s"}),
        None => {
            serde_json::json!({"value": null, "source": "store", "error": format!("{id} key missing")})
        }
    };
    v
}

/// The 2026-11-10 shape that hid prod: an app whose prod reads fine beside store channels the
/// collector could not read, and an app with nothing read at all.
fn shipped() -> Releases {
    let mut a = chan("app", "app-android-prod", "prod", None, "unknown");
    a["live"]["error"] = "no rbw entry".into();
    let mut b = chan("app", "app-android-internal", "internal", None, "unknown");
    b["live"]["error"] = "no rbw entry".into();
    let mut g1 = chan("game", "game-steam-beta", "beta", None, "unknown");
    g1["live"]["error"] = "steam 403".into();
    let mut g2 = chan("game", "game-steam-default", "prod", None, "unknown");
    g2["live"]["error"] = "steam 403".into();
    let mut ios = chan("app", "app-ios", "beta", Some("1.19.0 (7)"), "released");
    ios["pinned"] = serde_json::json!({"value": null, "source": "none"});
    read(&snapshot(vec![
        a,
        chan("app", "app-web-prod", "prod", Some("v1.19.0"), "ok"),
        chan("app", "app-api-prod", "prod", Some("v1.19.0"), "ok"),
        chan("app", "app-web-preview", "preview", Some("pre-1"), "ok"),
        b,
        ios,
        g1,
        g2,
    ]))
}

#[test]
fn an_app_is_one_row_and_a_channel_it_could_not_read_does_not_hide_its_prod() {
    let r = shipped();
    let app = r.apps.iter().find(|a| a.project == "app").unwrap();
    assert_eq!(app.live_text, "v1.19.0 prod");
    assert_eq!((app.status_text.full(), app.level), ("ok", Level::Ok));
    assert_eq!(app.channels_text, "2 not read, 3 ok, 1 released");
    assert_eq!(app.unread, 2);
    let ids: Vec<&str> = app.channels.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "app-api-prod",
            "app-web-prod",
            "app-android-prod",
            "app-ios",
            "app-android-internal",
            "app-web-preview"
        ],
        "the headline env first, read before unread, then the envs in order"
    );
    assert_eq!(app.lead, 3);
    assert_eq!(
        app.others_text,
        "beta 1 released; internal 1 not read; preview 1 ok"
    );
    // Negative control: before, the plain view folded every green channel, so the only rows
    // left were the four unread ones and no row said v1.19.0.
    let drawn: Vec<&Release> = r.rows.iter().filter(|c| !c.green()).collect();
    assert!(drawn.iter().all(|c| c.unread()) && drawn.len() == 4);
    assert!(drawn.iter().all(|c| c.live_text != "v1.19.0"));
}

#[test]
fn an_app_with_nothing_read_is_amber_and_leads() {
    let r = shipped();
    let game = &r.apps[0];
    assert_eq!(game.project, "game");
    assert_eq!(
        (game.status_text.full(), game.level),
        ("not read", Level::Warn)
    );
    assert_eq!((game.live_text.full(), game.unread), ("not read", 2));
    assert_eq!(
        tally(r.apps.iter().map(|a| a.status.as_str())),
        [("not read", 1, Level::Warn), ("ok", 1, Level::Ok)]
    );
}

#[test]
fn the_gap_line_names_each_cause_once_biggest_first() {
    let r = shipped();
    assert_eq!(
        r.gaps.full(),
        format!(
            "4 channels not read: {} (2), steam 403 (2)",
            crate::reading::NO_CREDENTIAL
        )
    );
    let none = read(&snapshot(vec![row("a", "a", "ok")]));
    assert_eq!(none.gaps, "");
}

#[test]
fn a_read_drift_still_makes_its_app_red_and_first() {
    let mut v = shipped().apps;
    assert!(v.iter().all(|a| a.level != Level::Bad));
    let r = read(&snapshot(vec![
        chan("app", "app-web-prod", "prod", Some("v1"), "ok"),
        chan("app", "app-api-prod", "prod", Some("v2"), "drift"),
        chan("zed", "zed-prod", "prod", None, "unknown"),
    ]));
    // A bad app is what puts a count on the Apps inner tab; unread and floating ones do not.
    assert!(r.needs_look() && !shipped().needs_look());
    v = r.apps;
    assert_eq!((v[0].project.as_str(), v[0].level), ("app", Level::Bad));
    assert_eq!(v[0].status_text, "drift");
    assert_eq!(
        v[0].live_text, "v2, v1 prod",
        "every prod version read shows, the worst channel's first"
    );
}

#[test]
fn an_unread_channels_pin_does_not_speak_for_what_is_live() {
    let mut pinned = chan("app", "app-web-prod", "prod", None, "unknown");
    pinned["pinned"] = serde_json::json!({"value": "v1.19.0", "source": "manifest"});
    let beta = chan("app", "app-ios", "beta", Some("1.19.0 (7)"), "released");
    let a = &read(&snapshot(vec![pinned.clone(), beta])).apps[0];
    assert_eq!(a.live_text, "1.19.0 (7) beta");
    let a = &read(&snapshot(vec![pinned])).apps[0];
    assert_eq!(
        (a.live_text.full(), a.status_text.full()),
        ("not read", "not read")
    );
}

#[test]
fn a_tripped_watch_on_an_app_with_nothing_read_is_red_not_amber() {
    let mut c = chan("game", "game-steam-default", "prod", None, "unknown");
    c["telemetry"] = serde_json::json!([{"watch": "game-probe", "state": "TRIP", "since": 1, "severity": "urgent"}]);
    let a = &read(&snapshot(vec![c])).apps[0];
    assert_eq!((a.status_text.full(), a.level), ("not read", Level::Bad));
}

#[test]
fn a_bare_word_finds_an_app_by_what_only_its_channels_say() {
    let mut c = chan("app", "app-web-prod", "prod", Some("v1.2.2"), "ok");
    c["deps"] = serde_json::json!(["unity-core"]);
    c["telemetry"] = serde_json::json!([{"watch": "app-probe", "state": "OK"}]);
    let beta = chan("app", "app-api-beta", "beta", Some("v9.9.9"), "ok");
    let r = read(&snapshot(vec![c, beta]));
    for word in ["unity-core", "app-probe", "v9.9.9", "unknown-word"] {
        let q = View {
            q: word.into(),
            state: "all".into(),
            ..Default::default()
        };
        let n = q.apply(&r.apps).len();
        assert_eq!(n, usize::from(word != "unknown-word"), "{word}");
    }
}

#[test]
fn an_implicit_app_says_its_tag_with_no_env() {
    let mut v = row("t", "t", "released");
    v["implicit"] = true.into();
    v["channel"] = "release".into();
    v["pinned"] = serde_json::json!({"value": "t-v1.0.1", "source": "newest release tag"});
    v["live"] = serde_json::json!({"value": null, "source": "none"});
    let a = &read(&snapshot(vec![v])).apps[0];
    assert_eq!(
        (a.live_text.full(), a.status_text.full()),
        ("t-v1.0.1", "released")
    );
}

#[test]
fn a_query_finds_apps_by_any_channel_and_status_by_either_word() {
    let r = shipped();
    let find = |q: &str| -> Vec<String> {
        View::new::<App>(q, "", "", "")
            .apply(&r.apps)
            .iter()
            .map(|a| a.project.clone())
            .collect()
    };
    assert_eq!(find("project:app"), ["app"]);
    assert_eq!(find("channel:preview"), ["app"]);
    assert_eq!(find("channel:prod"), ["game", "app"]);
    assert_eq!(find("status:unknown"), ["game"]);
    assert_eq!(find("status:\"not read\""), ["game"]);
    assert_eq!(find("game-steam-beta"), ["game"]);
    let ok = View::new::<App>("", "ok", "", "");
    assert_eq!(ok.apply(&r.apps).len(), 1);
    let attention = View::new::<App>("", "attention", "", "");
    assert_eq!(attention.apply(&r.apps)[0].project, "game");
}

#[test]
fn the_status_column_sorts_worst_first_on_the_first_click() {
    let r = read(&snapshot(vec![row("a", "a", "ok"), row("b", "b", "drift")]));
    let v = View::new::<App>("", "", "status", "desc");
    assert_eq!(v.apply(&r.apps)[0].status, "drift");
}

#[test]
fn a_failed_read_says_so_and_keeps_no_rows() {
    let r = read(&Fake(Err("no snapshot yet".into())));
    assert_eq!(r.errors, ["release-state show: no snapshot yet"]);
    assert!(r.rows.is_empty());
    assert_eq!(r.at, 0);
    assert!(!r.stale(1_000_000), "no snapshot is an error, not stale");
}

#[test]
fn a_snapshot_past_the_collectors_cadence_is_stale() {
    let r = read(&snapshot(vec![]));
    assert!(!r.stale(100 + STALE_SECS));
    assert!(r.stale(100 + STALE_SECS + 1));
}

#[test]
fn a_badge_counts_the_projects_channels_at_its_worst_level() {
    let rows = channels(
        &snapshot(vec![row("a", "x", "ok"), row("a", "y", "drift")]),
        "a",
    )
    .unwrap();
    let b = badge(&rows).unwrap();
    assert_eq!(b.says, "v1 prod, drift; channels 1 drift, 1 ok");
    assert_eq!(b.level, Level::Bad);
    assert_eq!(badge(&channels(&snapshot(vec![]), "a").unwrap()), None);
}

#[test]
fn the_real_row_shape_reads() {
    let raw = r#"{"generated_epoch": 7, "rows": [{"project": "freelance", "id": "freelance",
          "channel": "release", "where": null, "implicit": true, "tag": null,
          "pinned": {"value": null, "source": "newest release tag", "error": "no release tag"},
          "live": {"value": null, "source": "none"}, "status": "unreleased", "drift_since": null,
          "telemetry": [], "deps": [], "probed_at": 9}]}"#;
    let r = read(&Fake(Ok(raw.into())));
    assert!(r.errors.is_empty());
    assert_eq!(r.rows[0].pinned_text, "not recorded");
    assert_eq!(r.rows[0].live_text, "none declared");
    assert_eq!(
        (r.apps[0].tag_line.as_str(), r.apps[0].released_text.full()),
        ("none", "none declared")
    );
}

/// The human, 2026-12-07: bnb-studios had merged work past v1.1.1 and Releases said only `v1.1.1
/// prod ok`. RELEASED now ends with what the branch holds past the newest tag.
#[test]
fn released_says_what_waits_to_be_cut_past_the_newest_tag() {
    let snap = |ahead: &str| {
        format!(
            r#"{{"generated_epoch": 7, "rows": [{{"project": "site", "id": "site-prod",
              "channel": "prod", "live": {{"value": "v1.1.1", "source": "k8s"}}, "status": "ok"}}],
              "releases": {{"site": {{"line": "release", "glob": "site-v*", "tags": [
                {{"tag": "site-v1.1.1", "version": "1.1.1", "sha": "fc99", "at": 1793081423}}],
                "ahead": {ahead}}}}}}}"#
        )
    };
    let released = |ahead: &str| {
        let r = read(&Fake(Ok(snap(ahead))));
        assert!(r.errors.is_empty());
        (
            r.apps[0].released_text.full().to_string(),
            r.apps[0].waiting_text.full().to_string(),
        )
    };
    let (text, waiting) = released(
        r#"{"ref": "origin/develop", "head": "ab12", "commits": 3,
            "cut_workflow": "cut-site.yml", "version": "v1.1.2"}"#,
    );
    assert_eq!(waiting, "v1.1.2 waiting to cut (3 commits)");
    assert!(
        text.starts_with("v1.1.1 ") && text.ends_with("; v1.1.2 waiting to cut (3 commits)"),
        "{text}"
    );
    // The roll has not opened the next version yet: the version is not named twice.
    let (_, waiting) =
        released(r#"{"head": "ab12", "commits": 1, "cut_workflow": "c.yml", "version": "v1.1.1"}"#);
    assert_eq!(waiting, "1 commit waiting to cut");
    // No lane cuts it: said, so a project nobody cuts shows its pile.
    let (_, waiting) =
        released(r#"{"head": "ab12", "commits": 2, "cut_workflow": null, "version": "v1.1.2"}"#);
    assert_eq!(waiting, "2 commits not cut, no cut workflow");
    // A count that failed says so: a shallow clone read as "v1.1.1 prod ok" for days (2026-12-18).
    let (text, waiting) = released(
        r#"{"ref": "origin/develop", "error": "/srv/tools/blacknbrown is a shallow clone"}"#,
    );
    assert_eq!(
        waiting,
        "next cut not counted: /srv/tools/blacknbrown is a shallow clone"
    );
    assert!(
        text.ends_with("; next cut not counted: /srv/tools/blacknbrown is a shallow clone"),
        "{text}"
    );
    // Nothing past the tag, or a snapshot from before `ahead`: the cell is as it was.
    for ahead in [
        r#"{"head": "ab12", "commits": 0, "cut_workflow": "c.yml"}"#,
        "null",
    ] {
        let (text, waiting) = released(ahead);
        assert_eq!(
            (waiting.as_str(), text.contains(';')),
            ("", false),
            "{ahead}: {text}"
        );
    }
}

/// A running build is the cut that ships what waited: the stale count is not shown beside it.
#[test]
fn released_drops_the_waiting_count_while_the_cut_builds() {
    let build = AppBuild {
        tag: "site-v1.1.2".into(),
        workflow: "deploy".into(),
        state_text: crate::display::Shown::note("in progress 2m"),
        live: true,
        ..AppBuild::default()
    };
    let text = released_text(
        Some("release"),
        &[],
        &[build],
        "none",
        "v1.1.2 waiting to cut (3 commits)",
    );
    assert_eq!(text, "building site-v1.1.2 (deploy 2m)");
}

#[test]
fn an_app_reads_its_tag_history_joined_to_its_channels() {
    let raw = r#"{"generated_epoch": 7, "rows": [{"project": "pmp", "id": "pmp-web-prod",
          "channel": "prod", "pinned": {"value": "v1.19.0", "source": "repo:origin/main:f.yaml",
          "at": 1793111939, "prev": "v1.18.0"}, "live": {"value": "v1.19.0", "source": "k8s"},
          "status": "ok", "deploys": {"source": "none", "history": []}}],
          "releases": {"pmp": {"line": "release", "glob": "pmp-v*", "error": null, "tags": [
            {"tag": "pmp-v1.19.0", "version": "1.19.0", "sha": "fc99", "at": 1793081423, "prev": "pmp-v1.18.0"},
            {"tag": "pmp-v1.18.0", "version": "1.18.0", "sha": "ab12", "at": 1792000000, "prev": null}]}}}"#;
    let r = read(&Fake(Ok(raw.into())));
    let a = &r.apps[0];
    assert_eq!(a.tag_line, "release");
    assert_eq!(a.history.len(), 2);
    assert!(
        a.released_text.full().starts_with("v1.19.0 "),
        "{}",
        a.released_text
    );
    assert_eq!(a.history[0].prev.as_deref(), Some("pmp-v1.18.0"));
    // The prod pin names v1.19.0, so the newest release reached it; the older one did not.
    assert_eq!(a.history[0].reached[0].kind, "pin");
    assert_eq!(a.history[1].reached_text, "not recorded");
    assert_eq!(r.rows[0].pinned.prev.as_deref(), Some("v1.18.0"));
    // Each column counted, the undeployed channel with its cause; a tag that merged no PR
    // has no row to count.
    assert_eq!(
        a.coverage_text,
        "prev 2/2, deployed 0/1 (1 none declared), reached 1/2"
    );
    assert_eq!(r.coverage, "prev 2/2, deployed 0/1, reached 1/2");
    assert_eq!(a.history[1].prs_text, "none merged");
}

#[test]
fn an_app_lists_its_build_runs_newest_first_and_its_row_says_one_is_running() {
    let dir = std::env::temp_dir().join(format!("hub-rel-builds-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let paths = builds::Paths {
        ledger: dir.join("runs.jsonl"),
        sync: dir.join("sync.json"),
        fleet: dir.join("state.json"),
        prs: dir.join("prs"),
        jobs: dir.join("jobs.jsonl").into(),
        quarantine: dir.join("quarantine.json"),
        run_tags: dir.join("run-tags.jsonl"),
    };
    let now = chrono::Utc::now();
    let iso = |ago: i64| (now - chrono::Duration::seconds(ago)).to_rfc3339();
    let run = |id: u64,
               attempt: u32,
               name: &str,
               status: &str,
               concl: Option<&str>,
               ago: i64,
               end: Option<i64>| {
        serde_json::json!({"forge": "github", "repo": "Acme/game", "id": id, "attempt": attempt,
                "workflow": name, "path": ".github/workflows/release.yml", "title": name,
                "branch": "main", "event": "workflow_dispatch", "status": status,
                "conclusion": concl, "created_at": iso(ago), "started_at": iso(ago),
                "ended_at": end.map(iso), "url": format!("https://github.com/Acme/game/actions/runs/{id}")})
            .to_string()
    };
    let ledger = [
        run(
            10,
            1,
            "Release builds",
            "completed",
            Some("success"),
            9000,
            Some(8000),
        ),
        run(
            11,
            1,
            "Steam",
            "completed",
            Some("cancelled"),
            7000,
            Some(6900),
        ),
        run(
            11,
            2,
            "Steam",
            "completed",
            Some("success"),
            6000,
            Some(5000),
        ),
        run(
            12,
            1,
            "Release builds of v0.5.0-game8",
            "in_progress",
            None,
            600,
            None,
        ),
        run(13, 1, "Tests", "completed", Some("failure"), 500, Some(400)),
    ];
    std::fs::write(&paths.ledger, ledger.join("\n")).unwrap();
    std::fs::write(
            &paths.run_tags,
            "{\"repo\":\"Acme/game\",\"id\":10,\"tag\":\"v0.5.0-game7\"}\n{\"repo\":\"Acme/game\",\"id\":11,\"of\":10}\n",
        )
        .unwrap();
    let raw = r#"{"generated_epoch": 7, "rows": [{"project": "game", "id": "game-steam",
          "channel": "prod", "status": "ok", "live": {"value": "v0.5.0-game7"}}],
          "releases": {"game": {"line": "build", "repo": "Acme/game", "tags": [
            {"tag": "v0.5.0-game8", "version": "0.5.0-game8", "at": 1794000000},
            {"tag": "v0.5.0-game7", "version": "0.5.0-game7", "at": 1793990000}]}}}"#;
    let fake = Fake(Ok(raw.into()));
    let join = || builds::Join {
        snapshot: super::snapshot(&fake),
        items: &[],
    };
    let b = builds::read(&paths, Some(join()), now.timestamp());
    let mut r = read(&fake);
    r.with_builds(&b.rows);
    assert!(r.errors.is_empty());
    let a = &r.apps[0];
    let got: Vec<(&str, &str, &str)> = a
        .builds
        .iter()
        .map(|b| (b.tag.as_str(), b.workflow.as_str(), b.state_text.full()))
        .collect();
    // The running one's elapsed time is read against the clock: 10m, or 10m01 a second on.
    assert!(got[0].2.starts_with("in progress 10m"), "{}", got[0].2);
    let got: Vec<_> = got
        .into_iter()
        .map(|(t, w, s)| {
            (
                t,
                w,
                if s.starts_with("in progress") {
                    "in progress"
                } else {
                    s
                },
            )
        })
        .collect();
    // The newest attempt of each run; the Tests run names no tag and lists nowhere.
    assert_eq!(
        got,
        vec![
            ("v0.5.0-game8", "Release builds", "in progress"),
            ("v0.5.0-game7", "Steam", "success"),
            ("v0.5.0-game7", "Release builds", "success"),
        ]
    );
    assert_eq!(a.builds[0].ended_text, "-");
    assert_eq!(a.builds[2].started_text.full().len(), "11-11 00:16".len());
    assert!(a.builds[2].url.ends_with("/runs/10"));
    let said = a.released_text.full();
    assert!(
        said.contains("; building v0.5.0-game8 (Release builds 10m"),
        "{said}"
    );
    // A newer builds read replaces the runs rather than adding to them.
    r.with_builds(&b.rows);
    assert_eq!(r.apps[0].builds.len(), 3);
    let said = r.apps[0].released_text.full();
    assert_eq!(said.matches("building").count(), 1);
    // negative control: no ledger is no builds, and the cell names no build.
    std::fs::remove_dir_all(&dir).unwrap();
    let b = builds::read(&paths, Some(join()), now.timestamp());
    r.with_builds(&b.rows);
    assert_eq!(r.apps[0].builds.len(), 0);
    assert!(!r.apps[0].released_text.full().contains("building"));
}

/// Answers `release-state show` with `.1` and counts it; refuses every other call (git, gh).
struct Counted(std::cell::Cell<usize>, String);
impl Runner for Counted {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        if argv.first().map(String::as_str) != Some("release-state") {
            return Err(format!("no io in this test: {}", argv.join(" ")));
        }
        self.0.set(self.0.get() + 1);
        Ok(self.1.clone())
    }
}

/// A ledger in `dir` of one Acme/game release run, #10, tagged `v0.5.0-game7`.
fn one_release_run(dir: &std::path::Path) -> builds::Paths {
    std::fs::create_dir_all(dir).unwrap();
    let paths = builds::Paths {
        ledger: dir.join("runs.jsonl"),
        sync: dir.join("sync.json"),
        fleet: dir.join("state.json"),
        prs: dir.join("prs"),
        jobs: dir.join("jobs.jsonl").into(),
        quarantine: dir.join("quarantine.json"),
        run_tags: dir.join("run-tags.jsonl"),
    };
    let now = chrono::Utc::now();
    let iso = |ago: i64| (now - chrono::Duration::seconds(ago)).to_rfc3339();
    let run = serde_json::json!({"forge": "github", "repo": "Acme/game", "id": 10, "attempt": 1,
        "workflow": "Release builds", "path": ".github/workflows/release.yml",
        "title": "Release builds", "branch": "main", "event": "workflow_dispatch",
        "status": "completed", "conclusion": "success", "created_at": iso(900),
        "started_at": iso(900), "ended_at": iso(800),
        "url": "https://github.com/Acme/game/actions/runs/10"});
    std::fs::write(&paths.ledger, run.to_string()).unwrap();
    std::fs::write(
        &paths.run_tags,
        "{\"repo\":\"Acme/game\",\"id\":10,\"tag\":\"v0.5.0-game7\"}\n",
    )
    .unwrap();
    paths
}

#[test]
fn a_page_of_releases_and_runs_reads_release_state_once() {
    let dir = std::env::temp_dir().join(format!("hub-rel-once-{}", std::process::id()));
    let paths = one_release_run(&dir);
    let now = chrono::Utc::now();
    let raw = r#"{"generated_epoch": 7, "rows": [{"project": "game", "id": "game-steam",
          "channel": "prod", "status": "ok", "live": {"value": "v0.5.0-game7"}}],
          "releases": {"game": {"line": "build", "repo": "Acme/game", "tags": [
            {"tag": "v0.5.0-game7", "version": "0.5.0-game7", "at": 1793990000}]}}}"#;
    let count = Counted(Default::default(), raw.into());
    let snap = super::snapshot(&count);
    let mut r = from(&snap, &[]);
    let join = |snapshot| builds::Join {
        snapshot,
        items: &[],
    };
    let b = builds::read(&paths, Some(join(snap)), now.timestamp());
    r.with_builds(&b.rows);
    // One read: the releases and the runs' join are both drawn from it.
    assert_eq!(count.0.get(), 1);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    // The fixture has no sync, fleet or PR files; only the release join's own error counts here.
    assert!(
        b.errors.iter().all(|e| !e.full().contains("run release")),
        "{:?}",
        b.errors
    );
    assert_eq!(
        b.rows[0].release.as_ref().map(|x| x.tag.as_str()),
        Some("v0.5.0-game7")
    );
    assert_eq!(r.apps[0].builds.len(), 1);
    // negative control: the join reads the snapshot it is handed, so a failed one ties no run
    // to a release and says why, asking nothing again.
    let b = builds::read(
        &paths,
        Some(join(Err("release-state show: boom".into()))),
        now.timestamp(),
    );
    assert_eq!(b.rows[0].release, None);
    assert!(b
        .errors
        .iter()
        .any(|e| e.full().contains("run release: release-state show: boom")));
    assert_eq!(count.0.get(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn each_app_says_what_its_stage_asks_of_its_deploys() {
    let row = |p: &str| {
        format!(
            r#"{{"project": "{p}", "id": "{p}-prod", "channel": "prod", "status": "ok",
                  "pinned": {{"value": "v1"}}, "live": {{"value": "v1"}}}}"#
        )
    };
    let raw = format!(
        r#"{{"generated_epoch": 7, "rows": [{}, {}, {}, {}, {}],
              "stages": {{"site": {{"stage": "draft", "rungs": ["prod"], "needs": []}},
                "tool": {{"stage": "draft", "rungs": [], "needs": []}},
                "new": {{"stage": null, "rungs": ["prod"], "needs": []}},
                "game": {{"stage": "prod", "rungs": ["prod"],
                  "needs": ["alpha", "beta"]}}}}}}"#,
        row("site"),
        row("tool"),
        row("game"),
        row("new"),
        row("lone")
    );
    let r = read(&Fake(Ok(raw)));
    let says = |p: &str| {
        let a = r.apps.iter().find(|a| a.project == p).unwrap();
        (a.stage.as_str(), a.stage_text.full(), a.stage_level)
    };
    // A draft deployed to prod is fine: a deploy is not the app being live.
    assert_eq!(
        says("site"),
        ("draft", "draft: no deploy needed", Level::Ok)
    );
    assert_eq!(
        says("tool"),
        ("draft", "draft: no deploy needed", Level::Ok)
    );
    assert_eq!(
        says("game"),
        (
            "prod",
            "prod: no alpha or beta target deployed",
            Level::Warn
        )
    );
    assert_eq!(says("new"), ("", "none on the lab sheet", Level::Ok));
    // No facts at all is a read that failed, never a quiet blank.
    assert_eq!(says("lone"), ("", "not read", Level::Warn));
    assert!(r.errors.is_empty());
}

#[test]
fn a_stage_the_collector_could_not_read_is_an_error_not_a_blank() {
    let raw = r#"{"generated_epoch": 7, "rows": [], "stages": {},
          "stages_error": "notes projects --stages printed nothing"}"#;
    let r = read(&Fake(Ok(raw.into())));
    assert_eq!(
        r.errors,
        ["release-state stages: notes projects --stages printed nothing"]
    );
}

#[test]
fn an_app_without_a_badge_says_no_check_and_a_failed_read_says_not_read() {
    let app = |p: &str| App {
        project: p.into(),
        ..App::default()
    };
    let mut r = Releases {
        apps: vec![app("pmp"), app("shop")],
        ..Releases::default()
    };
    let up = Badge::new("Operational", Level::Ok);
    r.with_checks(&Ok(HashMap::from([("pmp".to_string(), up.clone())])));
    assert_eq!(r.apps[0].checks, up.linked(crate::links::Kind::App, "pmp"));
    assert_eq!(r.apps[1].checks.says, "no check");
    assert!(blank(r.apps[1].checks.says.text()));
    r.with_checks(&Err("vm: refused".into()));
    assert!(r
        .apps
        .iter()
        .all(|a| a.checks.says == "not read" && a.checks.level == Level::Warn));
    assert_eq!(r.errors, ["app checks: vm: refused"]);
}

#[test]
fn deploys_today_counts_the_ok_ones_since_midnight_per_app_busiest_first() {
    let dep = |state: &str, at: i64| Deploy {
        state: state.into(),
        at,
        ..Deploy::default()
    };
    let chan = |history: Vec<Deploy>| Release {
        deploys: Deploys {
            history,
            ..Deploys::default()
        },
        ..Release::default()
    };
    let app = |project: &str, channels: Vec<Release>| App {
        project: project.into(),
        channels,
        ..App::default()
    };
    let r = Releases {
        apps: vec![
            app("b", vec![chan(vec![dep("ok", 150), dep("ok", 99)])]),
            // Two channels sum; a failed or unfinished one and one before midnight count for none.
            app(
                "a",
                vec![
                    chan(vec![dep("ok", 100), dep("fail", 200), dep("pending", 200)]),
                    chan(vec![dep("ok", 300)]),
                ],
            ),
            app("none", vec![chan(vec![dep("ok", 10)])]),
        ],
        ..Releases::default()
    };
    assert_eq!(
        r.deploys_today(100),
        [("a".to_string(), 2), ("b".to_string(), 1)]
    );
    assert!(Releases::default().deploys_today(0).is_empty());
}

#[test]
fn a_whole_commit_hash_is_said_short_and_a_tag_whole() {
    let sha = "62a8865007df8fa75e07d00ce3315ea5e7a4554b";
    assert_eq!(short_version(sha), "62a8865");
    assert_eq!(short_version("v0.6.3-apociseum1"), "v0.6.3-apociseum1");
    assert_eq!(short_version("sha256:f6140a7b8e4f"), "sha256:f6140a7b8e4f");
    let side = Side {
        version: Some(sha.into()),
        ..Side::default()
    };
    assert_eq!(side.text("none"), "62a8865");
}

#[test]
fn a_status_word_has_one_level_whatever_sits_beside_it() {
    assert_eq!(word_level("ok"), Level::Ok);
    assert_eq!(word_level("drift"), Level::Bad);
    assert_eq!(word_level("brand-new"), Level::Warn);
}
