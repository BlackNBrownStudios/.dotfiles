use super::*;
use crate::releases::{Deploy, Deploys, Side};
use std::collections::HashMap;

fn tag(t: &str, v: &str, at: i64) -> Tag {
    Tag {
        tag: t.into(),
        version: v.into(),
        at: Some(at),
        ..Default::default()
    }
}

fn channel(id: &str, history: Vec<(&str, &str, i64)>, pin: Option<(&str, i64)>) -> Release {
    Release {
        project: "app".into(),
        id: id.into(),
        channel: "prod".into(),
        deploys: Deploys {
            history: history
                .into_iter()
                .map(|(v, s, at)| Deploy {
                    version: v.into(),
                    state: s.into(),
                    at,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        },
        pinned: Side {
            version: pin.map(|p| p.0.into()),
            at: pin.map(|p| p.1),
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn a_tag_reaches_the_channels_that_deployed_or_pin_it() {
    let t = tag("app-v1.2.0", "1.2.0", 100);
    let chans = vec![
        channel(
            "web",
            vec![("v1.2.0", "ok", 300), ("v1.2.0", "ok", 200)],
            None,
        ),
        channel("api", vec![("v1.2.0", "fail", 150)], None),
        channel("flux", vec![], Some(("v1.2.0", 250))),
        channel("old", vec![("v1.1.0", "ok", 90)], Some(("v1.1.0", 80))),
    ];
    let got = reached(&t, std::slice::from_ref(&t), &chans);
    let ids: Vec<(&str, Option<i64>, &str)> = got
        .iter()
        .map(|x| (x.id.as_str(), x.at, x.kind.as_str()))
        .collect();
    // The earliest ok deploy, a pin with its date; a failed deploy and another version never.
    assert_eq!(
        ids,
        vec![("web", Some(200), "deploy"), ("flux", Some(250), "pin")]
    );
}

#[test]
fn a_tag_nothing_recorded_says_so() {
    let line = Line {
        kind: "build".into(),
        tags: vec![tag("v0.5.0-game3", "0.5.0-game3", 100)],
        ..Default::default()
    };
    let h = history(
        &line,
        &[channel("steam", vec![("v0.5.0-game2", "ok", 50)], None)],
    );
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].reached_text, "not recorded");
    // A store that records the build tag itself joins on the tag.
    let h = history(
        &line,
        &[channel("steam", vec![("v0.5.0-game3", "ok", 150)], None)],
    );
    assert_eq!(h[0].reached[0].id, "steam");
}

#[test]
fn a_deploy_naming_no_tag_joins_by_its_commit_and_a_named_one_never_does() {
    let mut rc = tag("app-v1.2.0-rc1", "1.2.0-rc1", 100);
    let mut rel = tag("app-v1.2.0", "1.2.0", 110);
    rc.sha = Some("abcdef0123456789".into());
    rel.sha = Some("abcdef0123456789".into());
    let line = vec![rel.clone(), rc.clone()];
    let deploy = |v: &str, sha: &str, at| Deploy {
        version: v.into(),
        state: "ok".into(),
        at,
        sha: Some(sha.into()),
        ..Default::default()
    };
    let mut steam = channel("steam", vec![], None);
    // A build id the upload wrote, on the release's commit (abbreviated): joins both tags of
    // that commit, since nothing tells them apart.
    steam.deploys.history = vec![deploy("20834411", "abcdef0", 200)];
    assert_eq!(reached(&rel, &line, std::slice::from_ref(&steam)).len(), 1);
    // One that names the rc stays the rc's, though the release shares its commit.
    steam.deploys.history = vec![deploy("v1.2.0-rc1", "abcdef0123456789", 120)];
    assert!(reached(&rel, &line, std::slice::from_ref(&steam)).is_empty());
    assert_eq!(reached(&rc, &line, std::slice::from_ref(&steam)).len(), 1);
    // Another commit, or a sha too short to trust, never joins.
    steam.deploys.history = vec![deploy("20834411", "1234567", 200)];
    assert!(reached(&rel, &line, std::slice::from_ref(&steam)).is_empty());
    steam.deploys.history = vec![deploy("20834411", "abc", 200)];
    assert!(reached(&rel, &line, &[steam]).is_empty());
}

fn pr(
    repo: &str,
    n: u64,
    branch: &str,
    created: &str,
    closed: Option<&str>,
    merge: Option<&str>,
) -> Pr {
    Pr {
        repo: repo.into(),
        number: n,
        branch: Some(branch.into()),
        created_at: Some(created.into()),
        closed_at: closed.map(String::from),
        merge_sha: merge.map(String::from),
        ..Default::default()
    }
}

fn item(slug: &str, project: &str, pr: &str, session: &str, row: &str) -> Item {
    Item {
        slug: slug.into(),
        project: project.into(),
        pr: Some(pr.into()),
        session: Some(session.into()),
        row_id: Some(row.into()),
        merged: Some("abc".into()),
        finished: Some("2026-11-10T12:00:00Z".into()),
        ..Default::default()
    }
}

fn run(repo: &str, id: u64, branch: &str, sha: &str, created: &str) -> Run {
    Run {
        repo: repo.into(),
        id,
        branch: branch.into(),
        sha: sha.into(),
        created_at: created.into(),
        ..Default::default()
    }
}

fn registry() -> Registry {
    Registry::parse(
        r#"{"trackers": {"app": {"github": "Acme/app"},
                "infra": {"forgejo": "acme/infra"},
                "multi": {"github": "Acme/one", "forgejo": "acme/two"},
                "mirror": {"github": "Acme/mirror", "forgejo": "acme/mirror"}}}"#,
    )
    .unwrap()
}

#[test]
fn refs_and_repos_read_one_key_whatever_the_form() {
    assert_eq!(repo_key("git.example.com/acme/infra"), "acme/infra");
    assert_eq!(
        repo_key("Kblack0610-lab/.dotfiles"),
        "kblack0610-lab/.dotfiles"
    );
    assert_eq!(pr_ref("Acme/app#12"), Some((Some("acme/app".into()), 12)));
    assert_eq!(
        pr_ref("https://git.example.com/acme/infra/pulls/7"),
        Some((Some("acme/infra".into()), 7))
    );
    assert_eq!(pr_ref("pr:#9"), Some((None, 9)));
    // negative control: no number is no ref.
    assert_eq!(pr_ref("Acme/app#x"), None);
    assert_eq!(pr_ref("soon"), None);
    assert_eq!(
        run_of("https://github.com/Acme/app/actions/runs/42/job/1"),
        Some(("acme/app".into(), 42))
    );
    assert_eq!(run_of("https://github.com/Acme/app/pull/42"), None);
}

#[test]
fn a_run_is_its_merge_commits_pr_else_the_open_one_on_its_branch() {
    let prs = vec![
        // The branch was used before: that PR closed before the run, so it is not this run's.
        pr(
            "Acme/app",
            1,
            "feat/a",
            "2026-11-01T00:00:00Z",
            Some("2026-11-02T00:00:00Z"),
            None,
        ),
        pr("Acme/app", 2, "feat/a", "2026-11-05T00:00:00Z", None, None),
        pr(
            "Acme/app",
            3,
            "feat/b",
            "2026-11-05T00:00:00Z",
            Some("2026-11-06T00:00:00Z"),
            Some("m3"),
        ),
        // Same branch name, another repo: never joins.
        pr(
            "Acme/other",
            4,
            "feat/a",
            "2026-11-04T00:00:00Z",
            None,
            None,
        ),
    ];
    let reg = registry();
    let (lines, live) = (HashMap::new(), HashMap::new());
    let g = Graph::new(Inputs {
        lines: &lines,
        channels: &[],
        items: &[],
        prs: &prs,
        live: &live,
        registry: Some(&reg),
        since: 0,
        run_tags: &[],
    });
    let t = "2026-11-05T01:00:00Z";
    assert_eq!(g.run_prs(&run("acme/app", 1, "feat/a", "s1", t)), [2]);
    // A push to main on PR 3's merge commit is PR 3's; any other main run is no PR's.
    assert_eq!(g.run_prs(&run("Acme/app", 2, "main", "m3", t)), [3]);
    assert!(g.run_prs(&run("Acme/app", 3, "main", "m9", t)).is_empty());
    assert!(g
        .run_prs(&run("Acme/app", 4, "feat/none", "s4", t))
        .is_empty());
}

#[test]
fn an_owner_is_the_live_session_else_the_session_whose_item_landed_the_pr() {
    let prs = vec![
        pr(
            "Acme/app",
            7,
            "feat/a",
            "2026-11-05T00:00:00Z",
            None,
            Some("m7"),
        ),
        pr(
            "git.example.com/acme/infra",
            8,
            "fix/x",
            "2026-11-05T00:00:00Z",
            None,
            None,
        ),
    ];
    let items = vec![
        item(
            "a",
            "app",
            "Acme/app#7",
            "lab:app-agent-1",
            "agent-runtime:ar-1",
        ),
        // A bare ref reads through the project's one repo.
        item("b", "infra", "8", "lab:infra-agent-2", "home:h-2"),
    ];
    let reg = registry();
    let lines = HashMap::new();
    let mut live = HashMap::new();
    let g = |live: &HashMap<String, String>| {
        let mut runs = vec![
            run("Acme/app", 1, "main", "m7", "2026-11-06T00:00:00Z"),
            run("acme/infra", 2, "fix/x", "s", "2026-11-06T00:00:00Z"),
            run("Acme/app", 3, "feat/z", "s", "2026-11-06T00:00:00Z"),
        ];
        Graph::new(Inputs {
            lines: &lines,
            channels: &[],
            items: &items,
            prs: &prs,
            live,
            registry: Some(&reg),
            since: 0,
            run_tags: &[],
        })
        .join(&mut runs);
        runs.iter().map(|r| r.owner.clone()).collect::<Vec<_>>()
    };
    assert_eq!(g(&live), ["app-agent-1", "infra-agent-2", ""]);
    // A session sitting on the branch wins over the item.
    live.insert("fix/x".to_string(), "hand-1".to_string());
    assert_eq!(g(&live), ["app-agent-1", "hand-1", ""]);
}

#[test]
fn a_run_is_the_release_its_deploy_names_else_the_tag_it_ran_on() {
    let mut t = tag("app-v1.2.0", "1.2.0", 100);
    t.prs = vec![7];
    let mut lines = HashMap::new();
    lines.insert(
        "app".to_string(),
        Line {
            kind: "release".into(),
            repo: Some("Acme/app".into()),
            tags: vec![t],
            ..Default::default()
        },
    );
    let mut ch = channel("web", vec![("v1.2.0", "ok", 300)], None);
    ch.deploys.history[0].url = Some("https://github.com/Acme/app/actions/runs/55".into());
    let chans = vec![ch];
    let items = vec![item(
        "a",
        "app",
        "Acme/app#7",
        "lab:s",
        "agent-runtime:ar-1",
    )];
    let live = HashMap::new();
    let g = Graph::new(Inputs {
        lines: &lines,
        channels: &chans,
        items: &items,
        prs: &[],
        live: &live,
        registry: None,
        since: 0,
        run_tags: &[],
    });
    let rel = |r: &Run| g.release(r).map(|x| format!("{} {}", x.project, x.tag));
    assert_eq!(
        rel(&run("Acme/app", 55, "main", "x", "")).as_deref(),
        Some("app app-v1.2.0")
    );
    assert_eq!(
        rel(&run("Acme/app", 9, "app-v1.2.0", "x", "")).as_deref(),
        Some("app app-v1.2.0")
    );
    // negative control: the same run id in another repo, and a branch that is no tag.
    assert_eq!(rel(&run("Acme/other", 55, "main", "x", "")), None);
    assert_eq!(rel(&run("Acme/app", 9, "feat/a", "x", "")), None);
    // release -> deploy run, PRs and rows on the history.
    let h = g.history("app", &chans);
    assert_eq!(
        h[0].reached[0].run.as_deref(),
        Some("https://github.com/Acme/app/actions/runs/55")
    );
    assert_eq!(
        (h[0].prs_text.text(), h[0].rows_text.text()),
        ("#7", "ar-1")
    );
}

#[test]
fn a_live_reading_counts_as_reached_and_history_cells_carry_their_date() {
    let t = tag("v0.5.0-game3", "0.5.0-game3", 1_794_000_000);
    let line = Line {
        kind: "build".into(),
        tags: vec![t],
        ..Default::default()
    };
    let mut prod = channel("steam-default", vec![], None);
    prod.status = "ok".into();
    prod.live.version = Some("v0.5.0-game3".into());
    let h = history(&line, std::slice::from_ref(&prod));
    assert_eq!(
        (h[0].reached[0].kind.as_str(), h[0].reached[0].at),
        ("live", None)
    );
    assert_eq!(h[0].reached_text, "steam-default (live)");
    assert_eq!(h[0].at_text, local_md_hm(1_794_000_000).as_str());
    assert_eq!(h[0].at_text.text().len(), "11-11 00:16".len());
    // negative control: an unread channel's reading, and another build live, never reach.
    prod.status = "unknown".into();
    assert_eq!(
        history(&line, std::slice::from_ref(&prod))[0].reached_text,
        "not recorded"
    );
    prod.status = "ok".into();
    prod.live.version = Some("v0.5.0-game2".into());
    assert_eq!(history(&line, &[prod])[0].reached_text, "not recorded");
}

#[test]
fn a_title_names_a_tag_or_the_run_it_uploads() {
    let tg = |s: &str| Some(Named::Tag(s.into()));
    assert_eq!(titled("Release builds of v0.5.0-game7"), tg("v0.5.0-game7"));
    assert_eq!(titled("Phone release of v1.2.0"), tg("v1.2.0"));
    assert_eq!(
        titled("Steam (game of 42961937735)"),
        Some(Named::Run(42961937735))
    );
    assert_eq!(titled("Release builds"), None);
    assert_eq!(titled("Steam"), None);
    assert_eq!(titled("fix: a list of "), None);
    assert_eq!(titled("Phone release of web-v1.1.0"), tg("web-v1.1.0"));
    assert_eq!(titled("Proof of concept"), None, "no digit, no tag");
}

#[test]
fn a_run_joins_the_tag_its_title_or_log_names_and_an_upload_the_run_it_uploads() {
    let mut lines = HashMap::new();
    lines.insert(
        "game".to_string(),
        Line {
            kind: "build".into(),
            repo: Some("Acme/app".into()),
            tags: vec![
                tag("v0.5.0-game7", "0.5.0-game7", 100),
                tag("v0.5.0-game6", "0.5.0-game6", 90),
            ],
            ..Default::default()
        },
    );
    let logged = vec![
        RunTag {
            repo: "Acme/app".into(),
            id: 30,
            tag: Some("v0.5.0-game6".into()),
            of: None,
        },
        RunTag {
            repo: "Acme/app".into(),
            id: 31,
            tag: None,
            of: Some(30),
        },
    ];
    let live = HashMap::new();
    let g = Graph::new(Inputs {
        lines: &lines,
        channels: &[],
        items: &[],
        prs: &[],
        live: &live,
        registry: None,
        since: 0,
        run_tags: &logged,
    });
    let titled_run = |id, name: &str| Run {
        workflow: name.into(),
        ..run("Acme/app", id, "main", "x", "")
    };
    let mut runs = vec![
        titled_run(20, "Release builds of v0.5.0-game7"),
        titled_run(21, "Steam (game of 20)"),
        titled_run(30, "Release builds"),
        titled_run(31, "Steam"),
        // An upload of a tag-push run, joined by its tag ref.
        run("Acme/app", 60, "v0.5.0-game6", "x", ""),
        titled_run(61, "Steam (game of 60)"),
        // negative controls: a tag no line keeps, an upload of a run that names none, and the
        // same run id in another repo.
        titled_run(40, "Release builds of v9.9.9"),
        titled_run(41, "Steam (game of 99)"),
        Run {
            workflow: "Steam".into(),
            ..run("Acme/other", 31, "main", "x", "")
        },
        // A push run's title is its commit message: never read for a tag.
        Run {
            workflow: "Release builds".into(),
            title: crate::display::Shown::name("chore: bump of v0.5.0-game7"),
            ..run("Acme/app", 50, "main", "x", "")
        },
    ];
    g.join(&mut runs);
    let got: Vec<Option<String>> = runs
        .iter()
        .map(|r| {
            r.release
                .as_ref()
                .map(|x| format!("{} {}", x.project, x.tag))
        })
        .collect();
    let want = |s: &str| Some(s.to_string());
    assert_eq!(
        got,
        vec![
            want("game v0.5.0-game7"),
            want("game v0.5.0-game7"),
            want("game v0.5.0-game6"),
            want("game v0.5.0-game6"),
            want("game v0.5.0-game6"),
            want("game v0.5.0-game6"),
            None,
            None,
            None,
            None,
        ]
    );
}

#[test]
fn a_cut_run_name_names_the_tag_the_cut_makes() {
    assert_eq!(cut_version("Cut v0.5.8 at 5ea684e1"), Some("0.5.8"));
    assert_eq!(cut_version("Cut v0.0.0-test"), Some("0.0.0-test"));
    assert_eq!(cut_version("Cut"), None, "a cut from before the run name");
    assert_eq!(cut_version("Cut vv0.5.5"), None, "a version not X.Y.Z");
    assert_eq!(cut_version("Cut views"), None);
    assert_eq!(cut_version("Cut v2 rollout"), None, "a word, not a version");
    assert_eq!(cut_version("Cut v0.5"), None);
}

/// cut.yml's run name (`Cut v<version>[ at <sha>]`) joins the tag the cut made; a cut
/// that made none (it failed) joins that tag of its repo's one release line, and none in a repo
/// with several, where the line is unknown.
#[test]
fn a_cut_run_joins_the_tag_its_name_makes_even_when_it_failed_to_make_it() {
    let line = |p: &str, kind: &str, repo: &str, t: Option<&str>| {
        let tags = t.map(|t| tag(t, &t[1..], 100)).into_iter().collect();
        let l = Line {
            kind: kind.into(),
            repo: Some(repo.into()),
            tags,
            ..Default::default()
        };
        (p.to_string(), l)
    };
    let lines = HashMap::from([
        line("ucp", "release", "Acme/app", Some("v0.5.8")),
        line("game", "build", "Acme/app", Some("v0.5.8-game1")),
        line("web", "release", "Acme/mono", None),
        line("site", "release", "Acme/mono", None),
    ]);
    let live = HashMap::new();
    let g = Graph::new(Inputs {
        lines: &lines,
        channels: &[],
        items: &[],
        prs: &[],
        live: &live,
        registry: None,
        since: 0,
        run_tags: &[],
    });
    let cut = |repo: &str, id, name: &str| Run {
        workflow: name.into(),
        ..run(repo, id, "main", "x", "")
    };
    let mut runs = vec![
        cut(
            "Acme/app",
            1,
            "Cut v0.5.8 at 5ea684e11e97ff430e709e6268ec1169e43f065a",
        ),
        cut("Acme/app", 2, "Cut v0.5.9"),
        cut("Acme/mono", 3, "Cut v1.0.0"),
        cut("Acme/app", 4, "Cut"),
    ];
    g.join(&mut runs);
    let got: Vec<Option<String>> = runs
        .iter()
        .map(|r| {
            r.release
                .as_ref()
                .map(|x| format!("{} {}", x.project, x.tag))
        })
        .collect();
    let want = |s: &str| Some(s.to_string());
    assert_eq!(
        got,
        vec![want("ucp v0.5.8"), want("ucp v0.5.9"), None, None]
    );
}

#[test]
fn the_run_tags_file_reads_what_it_can_and_says_what_it_could_not() {
    let dir = std::env::temp_dir().join(format!("hub-run-tags-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("run-tags.jsonl");
    assert_eq!(read_run_tags(&f), (vec![], vec![]), "not written yet");
    std::fs::write(
            &f,
            "{\"repo\":\"Acme/app\",\"id\":5,\"tag\":\"v1\"}\n{half\n{\"repo\":\"Acme/app\",\"id\":6}\n",
        )
        .unwrap();
    let (tags, errors) = read_run_tags(&f);
    assert_eq!(tags.len(), 1);
    assert_eq!(tags[0].tag.as_deref(), Some("v1"));
    // id 6 is a log that named no tag (kept so it is read once): no tag, and not unreadable
    assert!(errors[0].contains("1 unreadable"), "{errors:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn check_names_each_store_that_disagrees_and_nothing_it_cannot_judge() {
    let now = 2_000_000_000;
    let mut t = tag("app-v1.2.0", "1.2.0", now - 100);
    t.prs = vec![7, 9];
    let mut lines = HashMap::new();
    lines.insert(
        "app".to_string(),
        Line {
            repo: Some("Acme/app".into()),
            tags: vec![t],
            ..Default::default()
        },
    );
    let mut ch = channel(
        "web",
        vec![("v1.2.0", "ok", now - 50), ("v1.1.0", "ok", now - 60)],
        None,
    );
    ch.project = "app".into();
    ch.deploys.history[0].url = Some("https://github.com/Acme/app/actions/runs/55".into());
    ch.deploys.history[1].url = Some("https://github.com/Acme/app/actions/runs/56".into());
    let prs = vec![pr(
        "Acme/app",
        7,
        "feat/a",
        "2026-11-05T00:00:00Z",
        None,
        None,
    )];
    let mut items = vec![
        item("a", "app", "Acme/app#7 Acme/app#8", "lab:s", "r:1"),
        // Two bare refs on one item are one item.
        item("b", "multi", "#3 #4", "lab:s", "r:2"),
        // One repo on two forges reads a bare ref through it.
        item("d", "mirror", "#5", "lab:s", "r:4"),
        // A repo the store does not hold is not judged.
        item("c", "app", "Elsewhere/x#1", "lab:s", "r:3"),
    ];
    for it in &mut items {
        it.finished = Some(fleet_base::clock::utc_iso(now - 10));
    }
    let reg = registry();
    let live = HashMap::new();
    let chans = vec![ch];
    let g = Graph::new(Inputs {
        lines: &lines,
        channels: &chans,
        items: &items,
        prs: &prs,
        live: &live,
        registry: Some(&reg),
        since: 0,
        run_tags: &[],
    });
    let runs = vec![run("Acme/app", 55, "main", "x", "")];
    assert_eq!(
        g.check(
            &Facts {
                runs: Some(&runs),
                ..Default::default()
            },
            now
        ),
        [
            "app app-v1.2.0: acme/app#9 is not in the PR store",
            "app web: deploy v1.1.0 names run acme/app#56 the runs ledger lacks",
            "item a: acme/app#8 is not in the PR store",
            "multi: 1 item(s) name a bare pr:N and multi has several repos to read it in (b)",
        ]
    );
    // With every fact in place, nothing.
    let mut whole = prs.clone();
    whole.push(pr("Acme/app", 8, "x", "2026-11-05T00:00:00Z", None, None));
    whole.push(pr("Acme/app", 9, "y", "2026-11-05T00:00:00Z", None, None));
    let items = &items[..1];
    let g = Graph::new(Inputs {
        lines: &lines,
        channels: &chans,
        items,
        prs: &whole,
        live: &live,
        registry: Some(&reg),
        since: 0,
        run_tags: &[],
    });
    let runs = vec![
        run("Acme/app", 55, "main", "x", ""),
        run("Acme/app", 56, "main", "x", ""),
    ];
    assert!(g
        .check(
            &Facts {
                runs: Some(&runs),
                ..Default::default()
            },
            now
        )
        .is_empty());
}

#[test]
fn a_deploy_naming_a_run_older_than_the_ledger_holds_is_not_a_gap() {
    let now = 1_800_000_000;
    let edge = now - CHECK_SECS;
    let mut ch = channel(
        "web",
        vec![("v1.2.0", "ok", now - 50), ("v1.1.0", "ok", now - 60)],
        None,
    );
    ch.project = "app".into();
    // Recorded inside the window, by a backfill, for a run the ledger has aged out.
    ch.deploys.history[0].url = Some("https://github.com/Acme/app/actions/runs/40".into());
    // Newer than the oldest run the ledger holds: a real gap.
    ch.deploys.history[1].url = Some("https://github.com/Acme/app/actions/runs/60".into());
    let chans = vec![ch];
    let (lines, live) = (HashMap::new(), HashMap::new());
    let g = Graph::new(Inputs {
        lines: &lines,
        channels: &chans,
        items: &[],
        prs: &[],
        live: &live,
        registry: None,
        since: 0,
        run_tags: &[],
    });
    let at = |repo, id, t: i64| {
        let when = fleet_base::clock::utc_iso(t);
        run(repo, id, "main", "x", &when)
    };
    let check = |runs: &[Run]| {
        g.check(
            &Facts {
                runs: Some(runs),
                ..Default::default()
            },
            now,
        )
    };
    let gap = "app web: deploy v1.1.0 names run acme/app#60 the runs ledger lacks";
    let old = "app web: deploy v1.2.0 names run acme/app#40 the runs ledger lacks";
    // The repo's oldest run sits at the window's edge; another repo's lower ids (a Forgejo
    // index counts per repo) set no floor for it.
    let runs = [
        at("Acme/app", 55, edge + 3600),
        at("Acme/app", 70, now - 10),
        at("Acme/new", 3, now - 10),
    ];
    assert_eq!(check(&runs), [gap]);
    // A ledger that starts well inside the window was truncated: both are gaps.
    let runs = [
        at("Acme/app", 55, edge + 5 * 86400),
        at("Acme/app", 70, now),
    ];
    assert_eq!(check(&runs), [gap, old]);
}

#[test]
fn a_tag_ships_by_its_own_or_a_later_release_and_odd_ones_only_by_their_own() {
    for (shipped, rolled, before) in [
        ("1.3.0", "1.4.0", true),
        ("1.3.9", "1.10.0", true),
        ("1.4.0-rc1", "1.4.0", true),
        ("1.4.0", "1.4.0", true),
        ("next", "next", true),
        ("1.5.0", "1.4.0", false),
        ("1.4.0", "1.4.0-rc1", false),
        ("1.4.0-rc1", "1.4.0-rc2", false),
        ("1.3", "1.4.0", false),
        ("1.3.0", "next", false),
        ("99999999999999999999999.0.0", "1.4.0", false),
    ] {
        assert_eq!(shipped_by(shipped, rolled), before, "{shipped} by {rolled}");
    }
}

/// The link facts of `the_link_checks_name_each_gap_from_the_day_they_are_held`'s app and lib.
fn app_links(since: i64) -> Links {
    let v = |version: &str, rolled: i64, prs: Vec<u64>| LabVersion {
        version: version.into(),
        rolled: Some(rolled),
        prs,
        ..Default::default()
    };
    let mut links = Links {
        since,
        ..Default::default()
    };
    links.environments.insert(
        "app".into(),
        Envs {
            slug: "Acme/app".into(),
            names: vec!["app-prod".into(), "production".into()],
            error: None,
        },
    );
    let wf = |p: &str, deploy| Workflow {
        path: format!(".github/workflows/{p}"),
        deploy,
    };
    links.workflows.insert(
        "app".into(),
        Workflows {
            branch: "main".into(),
            files: vec![
                wf("deploy.yml", true),
                wf("deploy-early.yml", true),
                wf("image.yml", true),
                wf("ci.yml", false),
                wf("bad.yml", false),
                wf("odd.yml", false),
            ],
            error: None,
        },
    );
    links.versions.insert(
        "app".into(),
        Versions {
            // v1.1.0 predates the day; v1.4.0's #11 is in the earlier app-v1.3.0, a late close.
            list: vec![
                v("v1.1.0", since - 50, vec![]),
                v("v1.4.0", since + 5, vec![11, 13]),
            ],
            error: None,
        },
    );
    links.versions.insert(
        "lib".into(),
        Versions {
            list: vec![v("v0.1.0", since - 50, vec![])],
            error: None,
        },
    );
    links
}

#[test]
fn the_link_checks_name_each_gap_from_the_day_they_are_held() {
    let since = 1_794_384_000; // 2026-11-11
    let now = since + 5000;
    let ts = |t: i64| fleet_base::clock::utc_iso(t);
    let reg = Registry::parse(
        r#"{"trackers": {
                "app": {"github": "Acme/app", "type": "app", "targets": [
                    {"id": "app-prod", "pinned": {"deployed": true}},
                    {"id": "app-steam", "pinned": {"deployed": "manual"}}],
                  "deployWorkflows": {
                    ".github/workflows/deploy.yml": ["app-prod"],
                    ".github/workflows/gone.yml": "retired",
                    ".github/workflows/bad.yml": ["nope"],
                    ".github/workflows/odd.yml": 3},
                  "deployJobs": {
                    ".github/workflows/deploy.yml": [],
                    ".github/workflows/gone.yml": ["upload"]}},
                "early": {"repo": "app", "type": "app"},
                "lib": {"github": "Acme/lib", "type": "app"}}}"#,
    )
    .unwrap();
    let mut old = tag("app-v1.2.0", "1.2.0", since - 100);
    old.prs = vec![10];
    let mut new = tag("app-v1.3.0", "1.3.0", since + 10);
    // 15 merged before the date: history, so no row is asked of it.
    new.prs = vec![11, 12, 14, 15];
    let mut lines = HashMap::new();
    lines.insert(
        "app".to_string(),
        Line {
            kind: "release".into(),
            repo: Some("Acme/app".into()),
            tags: vec![new.clone(), old],
            ..Default::default()
        },
    );
    lines.insert(
        "early".to_string(),
        Line {
            kind: "build".into(),
            repo: Some("Acme/app".into()),
            tags: vec![new],
            ..Default::default()
        },
    );
    lines.insert(
        "lib".to_string(),
        Line {
            kind: "none".into(),
            glob: Some("lib-v*".into()),
            repo: Some("Acme/lib".into()),
            ..Default::default()
        },
    );
    let mut prod = channel("app-prod", vec![], None);
    prod.pinned.source = "none".into();
    prod.telemetry = vec![crate::releases::Watch {
        watch: "app-errors".into(),
        state: "missing".into(),
        ..Default::default()
    }];
    let mut steam = channel("app-steam", vec![], None);
    steam.pinned.source = "manual".into();
    let chans = vec![prod, steam];
    let human = |n| Pr {
        author: Some("kb".into()),
        ..pr("Acme/app", n, "x", "2026-11-05T00:00:00Z", None, None)
    };
    let prs = vec![
        human(10),
        human(11),
        Pr {
            author: Some("dependabot[bot]".into()),
            ..human(12)
        },
        human(14),
        Pr {
            merged_at: Some(ts(since - 60)),
            ..human(15)
        },
    ];
    let mut items = vec![item(
        "a",
        "app",
        "Acme/app#11",
        "lab:s",
        "agent-runtime:ar-1",
    )];
    items[0].finished = Some(ts(now - 10));
    let links = app_links(since);
    let deploy_run = |id, conclusion: &str| Run {
        path: ".github/workflows/deploy.yml".into(),
        result: Some(conclusion.into()),
        ..run("Acme/app", id, "main", "s", &ts(since + 20))
    };
    let runs = vec![deploy_run(70, "success"), deploy_run(71, "failure")];
    let mut synced = HashMap::new();
    let sync = |at: Option<i64>, error: Option<&str>| Synced {
        synced_at: at.map(ts),
        error: error.map(Shown::note),
    };
    synced.insert("Acme/app".to_string(), sync(Some(now - 60), None));
    synced.insert("Acme/lib".to_string(), sync(Some(now - 4000), None));
    synced.insert("Acme/x".to_string(), sync(None, Some("HTTP 403")));
    let live = HashMap::new();
    let g = Graph::new(Inputs {
        lines: &lines,
        channels: &chans,
        items: &items,
        prs: &prs,
        live: &live,
        registry: Some(&reg),
        since,
        run_tags: &[],
    });
    let facts = Facts {
        runs: Some(&runs),
        jobs: None,
        links: Some(&links),
        synced: Some(&synced),
    };
    assert_eq!(
            g.check(&facts, now),
            [
                "Acme/app run 70 (.github/workflows/deploy.yml) deployed and resolves to no release",
                "Acme/app: environment production holds recorded Deployments and no registry target is named production",
                "PR store: Acme/lib last synced 66m ago (over 30m)",
                "PR store: Acme/x did not sync: HTTP 403",
                "acme/app tag app-v1.3.0 is in the lines of app and early",
                "app .github/workflows/deploy-early.yml: a deploy workflow no registry target maps to (add it to deployWorkflows)",
                "app .github/workflows/image.yml: a deploy workflow no registry target maps to (add it to deployWorkflows)",
                "app app-prod: deployed: true and no Deployment recorded (record one, or declare it manual with a reason)",
                "app app-prod: telemetry watch app-errors does not exist",
                "app app-steam: deployed: manual with no reason",
                "app app-v1.3.0: acme/app#14 has no board row",
                "app app-v1.3.0: no lab version v1.3.0",
                "app deployJobs .github/workflows/deploy.yml: give the names of the jobs that deploy, as the job archive records them",
                "app deployJobs .github/workflows/gone.yml: not a workflow deployWorkflows maps to targets",
                "app deployWorkflows .github/workflows/bad.yml: \"nope\" is no registry target",
                "app deployWorkflows .github/workflows/gone.yml: not a workflow on origin/main",
                "app deployWorkflows .github/workflows/odd.yml: give the targets it deploys, or a reason it deploys none",
                "app lab v1.4.0: no tag of the line",
                "app lab v1.4.0: row PR #13 is in no tag of the line",
                "lib: tag glob lib-v* matches no tag, and the lab has 1 shipped version(s)",
            ]
        );
    // A tag the roll has not had two passes to freeze is not missing its version yet.
    assert!(!g
        .check(&facts, since + 1000)
        .iter()
        .any(|l| l.contains("no lab version")));
    // Without the link facts or the sync record, only the checks over the stores remain.
    let bare = g.check(
        &Facts {
            runs: Some(&runs),
            ..Default::default()
        },
        now,
    );
    assert!(bare
        .iter()
        .all(|l| !l.contains("lab") && !l.starts_with("PR store")));
    // A release before the day with no row is history nothing recorded, never a red.
    let h = g.history("app", &chans);
    assert_eq!(
        h.iter().map(|s| s.rows_text.text()).collect::<Vec<_>>(),
        ["ar-1", "before 2026-11-11"]
    );
    assert_eq!(h[1].prev_text, "first tag");
    assert_eq!(
        link_errors(&Links::default()),
        ["the snapshot has no link facts (run release-state refresh)"]
    );
}

#[test]
fn a_pr_on_no_items_record_reaches_its_item_by_its_body() {
    let since = 1_794_384_000; // 2026-11-11
    let now = since + 5000;
    let mut t = tag("app-v1.3.0", "1.3.0", since + 10);
    // A train merged both: 16's body names item a, which has a row; 17 names one not there.
    t.prs = vec![16, 17];
    let mut lines = HashMap::new();
    lines.insert(
        "app".to_string(),
        Line {
            kind: "release".into(),
            repo: Some("Acme/app".into()),
            tags: vec![t],
            ..Default::default()
        },
    );
    let named = |n, slug: &str| Pr {
        author: Some("kb".into()),
        item_ids: vec![slug.into()],
        ..pr("Acme/app", n, "x", "2026-11-05T00:00:00Z", None, None)
    };
    let prs = vec![named(16, "a"), named(17, "gone")];
    let mut items = vec![item(
        "a",
        "app",
        "Acme/app#11",
        "lab:s",
        "agent-runtime:ar-1",
    )];
    items[0].finished = Some(fleet_base::clock::utc_iso(now - 10));
    let live = HashMap::new();
    let g = Graph::new(Inputs {
        lines: &lines,
        channels: &[],
        items: &items,
        prs: &prs,
        live: &live,
        registry: None,
        since,
        run_tags: &[],
    });
    let mut links = Links {
        since,
        ..Default::default()
    };
    links.versions.insert(
        "app".into(),
        Versions {
            list: vec![],
            error: None,
        },
    );
    let facts = Facts {
        links: Some(&links),
        ..Default::default()
    };
    let rows: Vec<String> = g
        .check(&facts, now)
        .into_iter()
        .filter(|l| l.contains("board row"))
        .collect();
    assert_eq!(rows, ["app app-v1.3.0: acme/app#17 has no board row"]);
}

/// The items of `a_pr_maps_by_any_item_its_takes_its_parent_or_its_trains_members`, one case per PR.
fn mapping_items() -> Vec<Item> {
    let bare = |slug: &str, pr: &str| Item {
        row_id: None,
        ..item(slug, "app", pr, "lab:s", "")
    };
    let promoted = |slug: &str, pr: &str, row: &str| Item {
        from: Some(format!("board:{row}")),
        ..bare(slug, pr)
    };
    let train = |slug: &str, pr: &str, body: &str| Item {
        from: Some("auto:train".into()),
        item_text: body.into(),
        ..bare(slug, pr)
    };
    let spawned = |slug: &str, pr: &str, parent: &str| Item {
        from: Some(format!("item:{parent}")),
        ..bare(slug, pr)
    };
    vec![
        // 20: the human item has no row, the adopt item that also names it does.
        bare("human-20", "Acme/app#20"),
        item("adopt-20", "app", "Acme/app#20", "lab:s", "app:a-20"),
        // 21: a land item carries its rows on takes: and has no row:.
        Item {
            takes: Some("app:a-21 app:a-22".into()),
            ..bare("land-21", "Acme/app#21")
        },
        // 22: a train whose members each have a row; 25: one member (26) has none.
        train("train-22", "Acme/app#22", "land train #22: #23, #24\nwords"),
        promoted("m-23", "Acme/app#23", "app:a-23"),
        promoted("m-24", "Acme/app#24", "app:a-24"),
        train("train-25", "Acme/app#25", "land train #25: #23 #26"),
        bare("m-26", "Acme/app#26"),
        // 27: its members map, but a list read short (#23 alone) is no list to trust.
        train("t-27", "Acme/app#27", "land train #27: #23 (rebased) #24"),
        // 28: a perf round an item queued maps by that item's row; 29's parent has none.
        promoted("round-parent", "", "app:a-28"),
        spawned("round-28", "Acme/app#28", "round-parent"),
        spawned("step-29", "Acme/app#29", "human-20"),
    ]
}

#[test]
fn a_pr_maps_by_any_item_its_takes_its_parent_or_its_trains_members() {
    let since = 1_794_384_000; // 2026-11-11
    let nums = [20, 21, 22, 25, 27, 28, 29];
    let mut t = tag("app-v1.3.0", "1.3.0", since + 10);
    t.prs = nums.to_vec();
    let line = Line {
        kind: "release".into(),
        repo: Some("Acme/app".into()),
        tags: vec![t],
        ..Default::default()
    };
    let lines = HashMap::from([("app".to_string(), line)]);
    let human = |n| Pr {
        author: Some("kb".into()),
        ..pr("Acme/app", n, "x", "2026-11-05T00:00:00Z", None, None)
    };
    let prs: Vec<Pr> = nums.into_iter().map(human).collect();
    let (items, live) = (mapping_items(), HashMap::new());
    let g = Graph::new(Inputs {
        lines: &lines,
        channels: &[],
        items: &items,
        prs: &prs,
        live: &live,
        registry: None,
        since,
        run_tags: &[],
    });
    let mut links = Links {
        since,
        ..Default::default()
    };
    links.versions.insert("app".into(), Versions::default());
    let facts = Facts {
        links: Some(&links),
        ..Default::default()
    };
    let check = g.check(&facts, since + 5000);
    let rows: Vec<&String> = check.iter().filter(|l| l.contains("board row")).collect();
    assert_eq!(
        rows,
        [
            "app app-v1.3.0: acme/app#25 has no board row",
            "app app-v1.3.0: acme/app#27 has no board row",
            "app app-v1.3.0: acme/app#29 has no board row",
        ]
    );
    assert_eq!(g.pr_rows("Acme/app", 20), [("app", "a-20")]);
    assert_eq!(
        g.pr_rows("Acme/app", 21),
        [("app", "a-21"), ("app", "a-22")]
    );
    assert_eq!(
        g.pr_rows("Acme/app", 22),
        [("app", "a-23"), ("app", "a-24")]
    );
}

#[test]
fn the_link_checks_skip_what_came_before_the_line_starts() {
    let since = 1_794_384_000; // 2026-11-11
    let now = since + 5000;
    let mut before = tag("app-v0.9.0", "0.9.0", since + 10);
    before.provenance = "legacy".into();
    let mut hand = tag("app-v1.3.0", "1.3.0", since + 20);
    hand.provenance = "outside".into();
    let mut line = Line {
        kind: "release".into(),
        repo: Some("Acme/app".into()),
        tags: vec![hand, before],
        ..Default::default()
    };
    let v = |version: &str, provenance: &str| LabVersion {
        version: version.into(),
        state: "shipped".into(),
        rolled: Some(since + 5),
        provenance: provenance.into(),
        ..Default::default()
    };
    let links = |list: Vec<LabVersion>| Links {
        since,
        versions: HashMap::from([("app".to_string(), Versions { list, error: None })]),
        ..Default::default()
    };
    let check = |line: &Line, links: &Links| {
        let lines = HashMap::from([("app".to_string(), line.clone())]);
        let live = HashMap::new();
        let g = Graph::new(Inputs {
            lines: &lines,
            channels: &[],
            items: &[],
            prs: &[],
            live: &live,
            registry: None,
            since,
            run_tags: &[],
        });
        let facts = Facts {
            links: Some(links),
            ..Default::default()
        };
        g.check(&facts, now)
            .into_iter()
            .filter(|l| l.starts_with("app "))
            .collect::<Vec<_>>()
    };
    // release-state marked the tag and lab version below the start legacy, so they ask
    // nothing; the tag cut by hand after it is outside, still a release of the line.
    let marked = links(vec![
        v("v0.9.5", "legacy"),
        v("v1.4.0", "outside"),
        v("next", "legacy"),
    ]);
    assert_eq!(
        check(&line, &marked),
        [
            "app app-v1.3.0: no lab version v1.3.0",
            "app lab v1.4.0: no tag of the line",
        ]
    );
    // Negative control: a snapshot from before provenance marks nothing, so all is checked.
    line.tags[1].provenance = String::new();
    let unmarked = links(vec![v("v0.9.5", ""), v("v1.4.0", ""), v("next", "")]);
    assert_eq!(
        check(&line, &unmarked),
        [
            "app app-v0.9.0: no lab version v0.9.0",
            "app app-v1.3.0: no lab version v1.3.0",
            "app lab next: no tag of the line",
            "app lab v0.9.5: no tag of the line",
            "app lab v1.4.0: no tag of the line",
        ]
    );
}

#[test]
fn the_store_keeps_one_row_per_pr_the_newest_updated() {
    // #2's OPEN row after its MERGED one is a peer's, put there by store-sync's union merge:
    // kept as the last line, the merged PR read OPEN.
    let d = std::env::temp_dir().join(format!("hub-prs-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
            d.join("Acme__app.jsonl"),
            [
                r#"{"repo":"Acme/app","number":1,"state":"OPEN"}"#,
                r#"{"repo":"Acme/app","number":1,"state":"MERGED"}"#,
                r#"{"repo":"Acme/app","number":2,"state":"MERGED","updated_at":"2026-11-24T06:31:19Z"}"#,
                r#"{"repo":"Acme/app","number":2,"state":"OPEN","updated_at":"2026-11-24T06:12:59Z"}"#,
                r#"{"repo":"Acme/app","number":3,"state":"OPEN","updated_at":"2026-11-24T06:00:00Z"}"#,
                r#"{"repo":"Acme/app","number":3,"state":"CLOSED","updated_at":"2026-11-24T06:00:00Z"}"#,
                r#"{"repo":"Acme/app","number":3,"state":"OPEN","updated_at":"2026-11-24T06:00:00Z"}"#,
                "not json\n",
            ]
            .join("\n"),
        )
        .unwrap();
    std::fs::write(d.join("sync.json"), "{}").unwrap();
    let (prs, errors) = read_prs(&d);
    let (_, missing) = read_prs(&d.join("nope"));
    std::fs::remove_dir_all(&d).unwrap();
    let states: Vec<_> = prs.iter().map(|p| (p.number, p.state.as_str())).collect();
    assert_eq!(states, [(1, "MERGED"), (2, "MERGED"), (3, "CLOSED")]);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(missing[0].contains("schedules-sync prs writes it"));
}

/// A repo moved from GitHub to a forge that numbers its PRs from 1 again, in the store.
fn moved_repo_prs(name: &str) -> Vec<Pr> {
    let d = std::env::temp_dir().join(format!("hub-moved-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let old = |n: u32, at: &str| {
        format!(
            r#"{{"repo":"Acme/app","number":{n},"state":"MERGED","author":"kb","updated_at":"{at}","merged_at":"{at}"}}"#
        )
    };
    let gh = [
        old(5, "2026-11-06T08:00:00Z"),
        old(6, "2026-11-20T08:00:00Z"),
    ];
    std::fs::write(d.join("Acme__app.jsonl"), gh.join("\n")).unwrap();
    std::fs::write(
        d.join("git.example.com__acme__app.jsonl"),
        [
            r#"{"repo":"git.example.com/acme/app","number":5,"state":"OPEN","author":"kb","updated_at":"2027-01-02T10:49:16Z"}"#,
            r#"{"repo":"git.example.com/acme/app","number":6,"state":"MERGED","author":"kb","updated_at":"2027-01-02T11:00:00Z","merged_at":"2027-01-02T11:00:00Z"}"#,
        ]
        .join("\n"),
    )
    .unwrap();
    let (prs, errors) = read_prs(&d);
    std::fs::remove_dir_all(&d).unwrap();
    assert!(errors.is_empty(), "{errors:?}");
    prs
}

#[test]
fn a_ref_names_the_pr_of_the_forge_it_spells() {
    let prs = moved_repo_prs("ref");
    assert_eq!(prs.len(), 4, "one PR per forge and number");
    let of = |repo: &str| find_pr(&prs, repo, 6).map(|p| p.repo.as_str());
    assert_eq!(of("Acme/app"), Some("Acme/app"));
    assert_eq!(of("acme/app"), Some("git.example.com/acme/app"));
    assert_eq!(
        of("git.example.com/acme/app"),
        Some("git.example.com/acme/app")
    );
    assert_eq!(of("Acme/other"), None);
}

#[test]
fn a_tag_from_before_a_forge_move_holds_the_old_forges_prs() {
    // ar-5591: the new forge's open #5 took the place of the old #5 in a tag cut before the move,
    // and read as a PR shipped with no board row.
    let since = 1_794_384_000; // 2026-11-11
    let at = |s: &str| crate::fleet::ts(s).unwrap();
    let mut before = tag("v0.2.1", "0.2.1", at("2026-12-18T03:24:56Z"));
    before.prs = vec![5, 6];
    let mut after = tag("v0.2.2", "0.2.2", at("2027-01-02T12:00:00Z"));
    after.prs = vec![6];
    let line = Line {
        kind: "release".into(),
        repo: Some("git.example.com/acme/app".into()),
        tags: vec![after, before],
        ..Default::default()
    };
    let lines = HashMap::from([("app".to_string(), line)]);
    let prs = moved_repo_prs("tag");
    let live = HashMap::new();
    let mut links = Links {
        since,
        ..Default::default()
    };
    links.versions.insert("app".into(), Versions::default());
    let facts = Facts {
        links: Some(&links),
        ..Default::default()
    };
    let read = |items: &[Item]| {
        let g = Graph::new(Inputs {
            lines: &lines,
            channels: &[],
            items,
            prs: &prs,
            live: &live,
            registry: None,
            since,
            run_tags: &[],
        });
        let mut reds = g.check(&facts, at("2027-01-02T12:30:00Z"));
        reds.retain(|l| l.contains("board row"));
        let rows: Vec<_> = g
            .history("app", &[])
            .into_iter()
            .map(|s| s.row_ids)
            .collect();
        (reds, rows)
    };
    let gh = item("old-6", "app", "Acme/app#6", "lab:s", "app:a-1");
    let fj = item("new-6", "app", "acme/app#6", "lab:s", "app:a-2");
    let (reds, rows) = read(&[gh.clone(), fj]);
    assert!(reds.is_empty(), "{reds:?}");
    assert_eq!(rows, [["app:a-2"], ["app:a-1"]]);
    // Negative control: the old forge's row is no row of the new forge's #6.
    let (reds, _) = read(&[gh]);
    assert_eq!(reds, ["app v0.2.2: acme/app#6 has no board row"]);
}

#[test]
fn a_train_member_lands_at_its_close_and_a_merge_wins_over_it() {
    let member = pr(
        "Acme/app",
        1,
        "agent-1",
        "2026-11-05T00:00:00Z",
        Some("c"),
        None,
    );
    assert_eq!(member.landed_at(), Some("c"));
    let merged = Pr {
        merged_at: Some("m".into()),
        ..member.clone()
    };
    assert_eq!(merged.landed_at(), Some("m"));
    assert_eq!(Pr::default().landed_at(), None);
}

#[test]
fn a_deploy_run_on_the_proof_tag_that_recorded_no_deployment_is_no_red() {
    let since = 1_794_384_000;
    let ts = fleet_base::clock::utc_iso(since + 20);
    let reg = Registry::parse(
        r#"{"trackers": {"app": {"github": "Acme/app", "type": "app",
                "targets": [{"id": "app-prod", "pinned": {"deployed": true}}],
                "deployWorkflows": {".github/workflows/deploy.yml": ["app-prod"]}}}}"#,
    )
    .unwrap();
    let mut links = Links {
        since,
        ..Default::default()
    };
    links.workflows.insert(
        "app".into(),
        Workflows {
            branch: "main".into(),
            files: vec![Workflow {
                path: ".github/workflows/deploy.yml".into(),
                deploy: true,
            }],
            error: None,
        },
    );
    let deploy_run = |id, branch: &str| Run {
        path: ".github/workflows/deploy.yml".into(),
        result: Some("success".into()),
        ..run("Acme/app", id, branch, "s", &ts)
    };
    let runs = vec![deploy_run(70, "main"), deploy_run(72, "v0.0.0-test")];
    let (lines, live) = (HashMap::new(), HashMap::new());
    let g = Graph::new(Inputs {
        lines: &lines,
        channels: &[],
        items: &[],
        prs: &[],
        live: &live,
        registry: Some(&reg),
        since,
        run_tags: &[],
    });
    let facts = Facts {
        runs: Some(&runs),
        links: Some(&links),
        ..Default::default()
    };
    let reds: Vec<String> = g
        .check(&facts, since + 5000)
        .into_iter()
        .filter(|l| l.contains(" run "))
        .collect();
    assert_eq!(
        reds,
        ["Acme/app run 70 (.github/workflows/deploy.yml) deployed and resolves to no release"]
    );
}

const PLATFORM: &str = "Acme/platform";
const STORE_WF: &str = ".github/workflows/mobile-local-release.yml";

/// The deploy-runs reds of `PLATFORM`'s `STORE_WF` runs `ids`, a workflow whose `deployJobs` are
/// submit-ios and submit-android, read with the job archive at `jobs`.
fn store_deploy_reds(ids: &[u64], jobs: Option<&crate::job_archive::JobArchive>) -> Vec<String> {
    let since = 1_794_384_000;
    let ts = fleet_base::clock::utc_iso(since + 20);
    let reg = Registry::parse(&format!(
        r#"{{"trackers": {{"platform": {{"github": "{PLATFORM}", "type": "app",
                "targets": [{{"id": "pmp-android-internal", "pinned": {{"deployed": true}}}}],
                "deployWorkflows": {{"{STORE_WF}": ["pmp-android-internal"]}},
                "deployJobs": {{"{STORE_WF}": ["submit-ios", "submit-android"]}}}}}}}}"#
    ))
    .unwrap();
    let mut links = Links {
        since,
        ..Default::default()
    };
    let files = vec![Workflow {
        path: STORE_WF.into(),
        deploy: true,
    }];
    let branch = "main".to_string();
    let error = None;
    links.workflows.insert(
        "platform".into(),
        Workflows {
            branch,
            files,
            error,
        },
    );
    let runs: Vec<Run> = ids
        .iter()
        .map(|&id| Run {
            forge: "github".into(),
            attempt: 1,
            path: STORE_WF.into(),
            result: Some("success".into()),
            ..run(PLATFORM, id, "main", "s", &ts)
        })
        .collect();
    let (lines, live) = (HashMap::new(), HashMap::new());
    let g = Graph::new(Inputs {
        lines: &lines,
        channels: &[],
        items: &[],
        prs: &[],
        live: &live,
        registry: Some(&reg),
        since,
        run_tags: &[],
    });
    let facts = Facts {
        runs: Some(&runs),
        jobs,
        links: Some(&links),
        ..Default::default()
    };
    let reds = g.check(&facts, since + 5000).into_iter();
    reds.filter(|l| l.contains(" run ")).collect()
}

/// One job archive line: run `id` of `PLATFORM`, attempt 1, with `jobs` as (name, conclusion).
fn job_record(id: u64, complete: bool, jobs: &[(&str, &str)]) -> String {
    let jobs: Vec<String> = jobs
        .iter()
        .map(|(n, c)| format!(r#"{{"id":1,"name":"{n}","conclusion":"{c}"}}"#))
        .collect();
    format!(
        r#"{{"forge":"github","repo":"{PLATFORM}","run_id":{id},"attempt":1,"complete":{complete},"jobs":[{}]}}"#,
        jobs.join(",")
    )
}

/// The platform monorepo's mobile-local-release.yml: a dispatch with submit=false builds and skips
/// every submit job (run 50408300939, 2026-12-18), so it deployed nothing and resolves to no
/// release by right; run 47725673565's submit-android succeeded and recorded no Deployment, a red.
/// The job archive lacks run 1, holds run 2 only partly read, and holds run 3 without submit-ios,
/// a name that matches no job: each still counts.
#[test]
fn a_deploy_run_counts_only_when_one_of_its_deploy_jobs_succeeded() {
    let skipped = [
        ("build-android", "success"),
        ("submit-ios", "skipped"),
        ("submit-android", "skipped"),
    ];
    let shipped = [("submit-ios", "skipped"), ("submit-android", "success")];
    let lines = [
        job_record(50408300939, true, &skipped),
        job_record(47725673565, true, &shipped),
        job_record(2, false, &skipped[..1]),
        job_record(3, true, &skipped[2..]),
    ];
    let archive = crate::job_archive::Held::new(lines.join("\n"));
    let ids = [50408300939, 47725673565, 1, 2, 3];
    let red =
        |id: u64| format!("{PLATFORM} run {id} ({STORE_WF}) deployed and resolves to no release");
    let counted = store_deploy_reds(&ids, Some(&archive));
    assert_eq!(counted, [red(1), red(2), red(3), red(47725673565)]);
    // With no archive to read, nothing shows a run deployed nothing, so every one counts.
    let unread = store_deploy_reds(&ids, None);
    let all = [1, 2, 3, 47725673565, 50408300939].map(red);
    assert_eq!(unread, all);
}

#[test]
fn the_proof_tag_is_version_0_0_0_only() {
    for t in ["v0.0.0-test", "v0.0.0", "0.0.0-test"] {
        assert!(proof_tag(t), "{t}");
    }
    for t in [
        "v0.0.1",
        "v1.0.0",
        "v10.0.0",
        "v0.5.3-dodginballs5",
        "main",
        "",
    ] {
        assert!(!proof_tag(t), "{t}");
    }
}
