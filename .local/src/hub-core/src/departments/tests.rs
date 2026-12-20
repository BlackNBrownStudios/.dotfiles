use super::*;

#[test]
fn need_groups_put_each_departments_needs_on_overview_red_first() {
    let need = |level, says: &str| Need {
        level,
        says: Shown::note(says),
    };
    let dept = |id: &str, title: &str, needs| Dept {
        id: id.into(),
        title: Shown::title(title),
        needs,
        ..Default::default()
    };
    let p = Product {
        depts: vec![
            dept("product", "Product", vec![]),
            dept(
                "marketing",
                "Marketing",
                vec![need(Level::Warn, "post waited 9 days")],
            ),
            dept(
                "legal",
                "Legal",
                vec![
                    need(Level::Warn, "no terms"),
                    need(Level::Bad, "no privacyUrl"),
                ],
            ),
            dept(
                "support",
                "Support",
                vec![need(Level::Ok, "intake is set up")],
            ),
        ],
        ..Default::default()
    };
    let got: Vec<_> = p
        .need_groups()
        .into_iter()
        .map(|g| (g.kind, g.says, g.items))
        .collect();
    assert_eq!(
        got,
        [
            (
                "dept:legal".into(),
                crate::display::Shown::note("Legal: 2"),
                Shown::notes(["no privacyUrl", "no terms"])
            ),
            (
                "dept:marketing".into(),
                crate::display::Shown::note("Marketing: 1"),
                Shown::notes(["post waited 9 days"])
            ),
        ],
        "red before amber, worst need first; an ok need and an empty department add no group"
    );
    assert!(Product::default().need_groups().is_empty());
}

#[test]
fn a_departments_tab_count_is_its_needs_that_are_not_ok_and_overview_adds_them_to_the_works() {
    let need = |level| Need {
        level,
        says: Shown::note("x"),
    };
    let p = Product {
        depts: vec![
            Dept {
                id: "legal".into(),
                needs: vec![need(Level::Warn), need(Level::Bad), need(Level::Ok)],
                ..Default::default()
            },
            Dept {
                id: "product".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    assert_eq!(p.open_needs()["legal"], 2);
    assert_eq!(p.open_needs()["product"], 0);
    let mut page = crate::page::Page {
        need_groups: vec![crate::page::NeedGroup {
            kind: "verify".into(),
            says: crate::display::Shown::default(),
            items: crate::display::Shown::notes(["a", "b", "c"]),
        }],
        ..Default::default()
    };
    assert_eq!(page.overview_needs(None), 3);
    page.with_department_needs(Some(&p));
    assert_eq!(page.need_count, 5, "three of the work, two of Legal");
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hub-departments-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn paths(root: &Path) -> Paths {
    Paths {
        catalog: root.join("departments.tsv"),
        agents: root.join("agents"),
        state: root.join("state"),
        skills: root.join("skills"),
        bin: root.join("bin"),
        home: root.join("home"),
        ci: root.join("ci.json"),
        outbound: root.join("outbound"),
    }
}

fn req(dept: &str, stage: &str, applies: &[&str], text: &str) -> Requirement {
    Requirement {
        dept: dept.into(),
        stage: stage.into(),
        applies: applies.iter().map(|a| a.to_string()).collect(),
        requirement: crate::display::Shown::note(text),
        ..Default::default()
    }
}

/// The Departments table of the shipped stages.md, with these Requirements rows.
fn reqs() -> Reqs {
    Reqs {
        departments: crate::stages::stages_md_departments(),
        requirements: vec![
            req(
                "analytics",
                "alpha",
                &["game", "app"],
                "An event catalogue: each event",
            ),
            req("legal", "beta", &["game"], "Content rating done: answers"),
            req(
                "legal",
                "beta",
                &["app"],
                "A privacy and compliance check when",
            ),
            req(
                "money",
                "beta",
                &["game", "app"],
                "Costs recorded per product: hosting",
            ),
            req(
                "engineering",
                "dev",
                &["base"],
                "CI green on the default branch",
            ),
            req("ops", "alpha", &["base"], "A deploy workflow green"),
        ],
        ..Default::default()
    }
}

fn registry(mono: &Path) -> Registry {
    Registry::parse(&format!(
        r#"{{"paths": {{"{}": "mono"}},
                 "trackers": {{
                   "quiet": {{"type": "app"}},
                   "listed": {{"type": "app", "repo": "mono", "path": "apps/listed"}},
                   "plumbing": {{"type": "infra"}},
                   "untyped": {{}}
                 }}}}"#,
        mono.display()
    ))
    .unwrap()
}

fn inputs<'a>(reg: &'a Registry, cards: &[(&str, &str)], catalog: &str) -> Inputs<'a> {
    Inputs {
        registry: Some(reg),
        cards: Ok(cards
            .iter()
            .map(|(n, s)| ("bnb".to_string(), n.to_string(), s.to_string()))
            .collect()),
        catalog: Ok(catalog.into()),
        requirements: Ok(reqs()),
        numbers: Ok(vec![]),
        ci: None,
        grafana: Some("https://grafana.test".into()),
        doctor: Ok(vec![]),
        now: 1_794_787_200,
    }
}

const SHARED: &str = "marketing\tstore-console\tskill\t*\tthe listing\n";

#[test]
fn a_product_with_no_sources_is_off_in_every_cell_and_infra_has_only_engineering_and_ops() {
    let root = tmp("quiet");
    let reg = registry(&root.join("mono"));
    let cov = build(
        &inputs(
            &reg,
            &[("quiet", "draft"), ("plumbing", "dev"), ("untyped", "dev")],
            SHARED,
        ),
        &paths(&root),
        &|_| panic!("nothing to probe"),
    );
    assert_eq!(cov.products.len(), 2, "a project with no type has no row");
    assert_eq!(cov.departments.len(), 9);
    let p = cov.product("quiet").unwrap();
    assert_eq!(p.depts.len(), 9, "a product has every department");
    for d in &p.depts {
        assert_eq!(d.cell, Cell::Off, "{}", d.id);
        assert!(d.needs.is_empty(), "{}", d.id);
        assert_eq!(d.numbers_says, reading::NO_DATA);
    }
    // A `*` row is listed, missing or not, and never counts as the product's feed.
    let m = p.dept("marketing").unwrap();
    assert_eq!(m.pipes.len(), 1);
    assert!(m.pipes[0].shared);
    assert_eq!(
        m.grafana.as_deref(),
        Some("https://grafana.test/d/kb-project?var-project=quiet")
    );
    // Infra has engineering and ops only; its base `dev` row makes Engineering due and red.
    let i = cov.product("plumbing").unwrap();
    let ids: Vec<&str> = i.depts.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, ["engineering", "ops"]);
    assert_eq!(i.dept("engineering").unwrap().cell, Cell::Red);
    assert_eq!(i.dept("ops").unwrap().cell, Cell::Off);
    assert!(i.dept("legal").is_none());
    assert_eq!((cov.red, cov.amber, cov.off), (1, 0, 10));
    assert_eq!(cov.head(), "1 red cell  |  10 off cells");
    let _ = std::fs::remove_dir_all(&root);
}
#[test]
fn requirements_with_no_departments_table_say_so_and_never_draw_a_blank_grid() {
    let root = tmp("nodepts");
    let reg = registry(&root.join("mono"));
    let mut i = inputs(&reg, &[("quiet", "beta")], "");
    i.requirements = Ok(Reqs {
        requirements: reqs().requirements,
        ..Default::default()
    });
    let cov = build(&i, &paths(&root), &|_| Ok(200));
    assert!(
        cov.says
            .iter()
            .any(|s| s.text().contains("no Departments table")),
        "{:?}",
        cov.says
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_reworded_requirement_keeps_its_department_and_a_wrong_dept_does_not_count() {
    let root = tmp("reworded");
    let reg = registry(&root.join("mono"));
    let build_with = |reqs: Reqs| {
        let mut i = inputs(&reg, &[("quiet", "beta")], "");
        i.requirements = Ok(reqs);
        build(&i, &paths(&root), &|_| panic!("nothing to probe"))
    };
    let due = |cov: &Coverage, id: &str| cov.products[0].dept(id).unwrap().due_at.clone();
    // The Legal row's words start with nothing the old prefix list knew: its Dept cell is all.
    let mut r = reqs();
    r.requirements
        .iter_mut()
        .find(|r| r.requirement.full().starts_with("A privacy and compliance"))
        .unwrap()
        .requirement = crate::display::Shown::note("Rewritten from scratch");
    assert_eq!(due(&build_with(r), "legal").as_deref(), Some("beta"));
    // NEGATIVE CONTROL: the same row under another Dept makes that one due, not Legal.
    let mut r = reqs();
    r.requirements
        .iter_mut()
        .find(|r| r.requirement.full().starts_with("A privacy and compliance"))
        .unwrap()
        .dept = "support".into();
    let cov = build_with(r);
    assert_eq!(due(&cov, "legal"), None);
    assert_eq!(due(&cov, "support").as_deref(), Some("beta"));
    // A base row reaches an app (engineering, `dev`), and a row of another type does not.
    assert_eq!(due(&cov, "engineering").as_deref(), Some("dev"));
    assert_eq!(due(&cov, "product"), None, "no product row in the fixture");
    let _ = std::fs::remove_dir_all(&root);
}
#[test]
fn the_ledger_feeds_marketing_and_a_review_waiting_a_week_turns_it_amber() {
    let root = tmp("ledger");
    let reg = registry(&root.join("mono"));
    let book = root.join("outbound/quiet");
    std::fs::create_dir_all(&book).unwrap();
    let ev = |ts: &str, id: &str, ev: &str, rest: &str| {
        format!("{{\"ts\":\"{ts}\",\"id\":\"{id}\",\"event\":\"{ev}\"{rest}}}\n")
    };
    let draft = |ts: &str, id: &str, title: &str| {
        ev(ts, id, "draft", &format!(",\"project\":\"quiet\",\"channel\":\"reddit\",\"kind\":\"post\",\"title\":\"{title}\""))
    };
    let write = |text: &str| std::fs::write(book.join("2026-11.jsonl"), text).unwrap();
    let marketing = || {
        let cov = build(
            &inputs(&reg, &[("quiet", "draft")], ""),
            &paths(&root),
            &|_| panic!("nothing to probe"),
        );
        let p = &cov.products[0];
        assert_eq!(
            p.dept("analytics").unwrap().cell,
            Cell::Off,
            "only Marketing reads it"
        );
        p.dept("marketing").unwrap().clone()
    };
    let fresh = draft("2026-11-15T10:00:00Z", "261115-aaaaaa", "devlog")
        + &ev(
            "2026-11-15T10:00:01Z",
            "261115-aaaaaa",
            "review",
            ",\"ask\":\"Ab12Cd\"",
        );
    write(&fresh);
    let m = marketing();
    assert_eq!(
        m.cell,
        Cell::Ok,
        "a fresh review feeds Marketing and is not a gap"
    );
    assert!(m.needs.is_empty());
    assert_eq!(m.outbound.len(), 1);

    let stale = draft("2026-11-05T10:00:00Z", "261105-bbbbbb", "clip")
        + &ev(
            "2026-11-05T10:00:01Z",
            "261105-bbbbbb",
            "review",
            ",\"ask\":\"Ef34Gh\"",
        )
        + &draft("2026-11-14T10:00:00Z", "261114-cccccc", "page")
        + &ev(
            "2026-11-14T10:00:01Z",
            "261114-cccccc",
            "verdict",
            ",\"verdict\":\"hand\"",
        );
    write(&(fresh + &stale));
    let m = marketing();
    assert_eq!(m.cell, Cell::Amber);
    let says: Vec<&str> = m.needs.iter().map(|n| n.says.full()).collect();
    assert!(
        says.contains(&"post \"clip\" on reddit has waited 10 days on your review (ask Ef34Gh)"),
        "{says:?}"
    );
    assert!(
            says.contains(
                &"post \"page\" on reddit is approved: post it by hand, then: mkt log 261114-cccccc <url>"
            ),
            "{says:?}"
        );

    // negative control: an unreadable ledger is said, never a silent empty list
    std::fs::remove_dir_all(&book).unwrap();
    std::fs::write(&book, "not a dir").unwrap();
    let m = marketing();
    assert!(
        m.outbound_says.full().contains("outbound/quiet"),
        "{}",
        m.outbound_says
    );
    assert_eq!(m.cell, Cell::Off);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn marketing_shows_the_doctor_lines_of_its_product_and_the_lab_as_amber_needs() {
    let root = tmp("doctor");
    let reg = registry(&root.join("mono"));
    let marketing = |doctor: Result<Vec<String>, String>| {
        let mut i = inputs(&reg, &[("quiet", "draft")], "");
        i.doctor = doctor;
        let cov = build(&i, &paths(&root), &|_| panic!("nothing to probe"));
        let p = &cov.products[0];
        assert!(
            p.dept("analytics").unwrap().doctor_says.is_empty(),
            "only Marketing says it"
        );
        p.dept("marketing").unwrap().clone()
    };
    let m = marketing(Ok(vec![]));
    assert_eq!(m.doctor_says.full(), "mkt doctor: 0 problems");
    assert!(m.needs.is_empty());
    assert_eq!(m.cell, Cell::Off, "a clean lab feeds nothing by itself");

    let lines = [
        "products/quiet/messaging.yaml: pitch cites c9, which claims.yaml does not have",
        "products/quieter/claims.yaml: c1 is used twice",
        "products/listed: no entry in channels.yaml",
        "studio/brand.md: missing",
    ];
    let m = marketing(Ok(lines.iter().map(|l| l.to_string()).collect()));
    assert_eq!(m.doctor_says.full(), "mkt doctor: 2 problems");
    let says: Vec<&str> = m.needs.iter().map(|n| n.says.full()).collect();
    assert_eq!(
        says,
        [
            "mkt doctor: products/quiet/messaging.yaml: pitch cites c9, which claims.yaml does not have",
            "mkt doctor: studio/brand.md: missing",
        ],
        "its own and the lab-wide lines, never another product's"
    );
    assert_eq!(m.cell, Cell::Amber);

    // negative control: a doctor that did not answer is said, never a clean 0
    let m = marketing(Err("unreadable: marketing docs dir /gone".into()));
    assert!(m.doctor_says.full().contains("/gone"), "{}", m.doctor_says);
    assert!(m.needs.is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_doctor_answer_is_its_problem_lines_and_exit_2_is_not_read() {
    assert_eq!(
        doctor_answer(0, "0 problems in /d (1 products, 0 strategies)\n"),
        Ok(vec![])
    );
    assert_eq!(
        doctor_answer(
            1,
            "studio/brand.md: missing\n1 problems in /d (1 products, 0 strategies)\n"
        ),
        Ok(vec!["studio/brand.md: missing".to_string()])
    );
    assert_eq!(
        doctor_answer(2, "unreadable: marketing docs dir /gone\n"),
        Err("unreadable: marketing docs dir /gone".to_string())
    );
    assert_eq!(
        doctor_answer(127, ""),
        Err("mkt doctor exited 127".to_string())
    );
}

#[test]
fn a_missing_privacy_url_turns_legal_red_once_its_stage_requires_it() {
    let root = tmp("privacy");
    let mono = root.join("mono");
    let meta = mono.join("apps/listed/mobile");
    std::fs::create_dir_all(&meta).unwrap();
    std::fs::write(
        meta.join("metadata.yaml"),
        "name: 'Listed'\nsupportUrl: 'https://listed.test/support'\n",
    )
    .unwrap();
    let reg = registry(&mono);
    let probe = |u: &str| {
        assert_eq!(u, "https://listed.test/support", "only a set URL is probed");
        Ok(200)
    };
    let at = |stage: &str| {
        let cov = build(
            &inputs(&reg, &[("listed", stage)], ""),
            &paths(&root),
            &probe,
        );
        crate::assert_reads_back(&cov);
        cov.products[0].dept("legal").unwrap().clone()
    };
    let beta = at("beta");
    assert_eq!(beta.cell, Cell::Red);
    assert!(beta.required);
    assert_eq!(beta.due_at.as_deref(), Some("beta"));
    let items: Vec<(&str, &str)> = beta
        .checks
        .iter()
        .map(|c| (c.item.text(), c.state.as_ref()))
        .collect();
    assert_eq!(
        items,
        [
            ("privacy", GAP),
            ("support", MET),
            ("terms", GAP),
            ("licences", NOT_YET)
        ]
    );
    assert_eq!(beta.needs[0].level, Level::Bad);
    assert!(
        beta.needs[0].says.full().contains("no privacyUrl"),
        "{:?}",
        beta.needs
    );
    // The same gap before beta is amber: nothing is due yet.
    assert_eq!(at("alpha").cell, Cell::Amber);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_due_department_with_nothing_of_its_own_is_red_and_numbers_feed_it() {
    let root = tmp("due");
    let reg = registry(&root.join("mono"));
    let mut i = inputs(&reg, &[("quiet", "beta")], "");
    let cov = build(&i, &paths(&root), &|_| Ok(200));
    let p = &cov.products[0];
    assert_eq!(p.dept("analytics").unwrap().cell, Cell::Red, "due at alpha");
    assert_eq!(
        p.dept("money").unwrap().cell,
        Cell::Red,
        "costs due at beta"
    );
    assert_eq!(
        p.dept("support").unwrap().cell,
        Cell::Off,
        "no row requires it here"
    );
    assert_eq!(
        cov.head(),
        "5 red cells  |  4 off cells",
        "analytics, money, legal, engineering and ops are due; the other four have no row"
    );
    let series = |dept: &str, metric: &str, v: f64| Series {
        labels: [("project", "quiet"), ("dept", dept), ("metric", metric)]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        value: Some(v),
        points: vec![],
    };
    i.numbers = Ok(vec![series("analytics", "players_now", 3.0)]);
    let cov = build(&i, &paths(&root), &|_| Ok(200));
    crate::assert_reads_back(&cov);
    let a = cov.products[0].dept("analytics").unwrap();
    assert_eq!(a.cell, Cell::Ok);
    assert_eq!(a.numbers[0].says, "3");
    i.numbers = Err("VictoriaMetrics down".into());
    let cov = build(&i, &paths(&root), &|_| Ok(200));
    assert_eq!(
        cov.products[0].dept("analytics").unwrap().numbers_says,
        reading::NOT_READ
    );
    assert!(cov
        .says
        .iter()
        .any(|s| s.text().contains("VictoriaMetrics down")));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_own_source_feeds_its_department_and_a_missing_one_is_a_gap() {
    let root = tmp("own");
    let mono = root.join("mono");
    std::fs::create_dir_all(mono.join("docs")).unwrap();
    std::fs::write(mono.join("docs/events.ts"), "export const E = 1;\n").unwrap();
    std::fs::create_dir_all(root.join("agents")).unwrap();
    std::fs::write(root.join("agents/perf.conf"), "").unwrap();
    std::fs::create_dir_all(root.join("state/perf")).unwrap();
    std::fs::write(root.join("state/perf/last-outcome"), "WORKED\n").unwrap();
    let reg = registry(&mono);
    let cat = "analytics\tmono:docs/events.ts\tfile\tlisted\tevents\n\
                   analytics\tperf\trunner\tmono\tperf numbers\n\
                   support\tmono:docs/none-*.md\tfile\tlisted\tfeedback\n";
    let cov = build(
        &inputs(&reg, &[("listed", "draft")], cat),
        &paths(&root),
        &|_| Ok(200),
    );
    crate::assert_reads_back(&cov);
    let p = &cov.products[0];
    let a = p.dept("analytics").unwrap();
    assert_eq!(a.cell, Cell::Ok);
    assert_eq!(a.pipes.len(), 2, "its own row and its repo's row");
    let runner = a.pipes.iter().find(|x| x.kind == "runner").unwrap();
    assert_eq!(runner.verdict, "WORKED");
    assert!(
        runner.last_says.text().starts_with("ran "),
        "{}",
        runner.last_says
    );
    let s = p.dept("support").unwrap();
    assert_eq!(s.cell, Cell::Amber, "a missing own source, nothing due");
    assert_eq!(s.pipes[0].found, MISSING);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_coverage_table_sorts_worst_first_and_links_each_cell_to_its_tab() {
    use crate::table::View;
    let root = tmp("table");
    let reg = registry(&root.join("mono"));
    let cov = build(
        &inputs(&reg, &[("quiet", "draft"), ("listed", "beta")], ""),
        &paths(&root),
        &|_| Ok(200),
    );
    assert_eq!(cov.products[0].project, "listed", "red rows lead");
    let (rows, _) = View::new::<Product>("", "red", "", "").summary(&cov.products);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        cov.products[0].link("legal").unwrap().href(),
        "#projects/bnb%2Flisted%2Fdepartments%2Flegal"
    );
    assert_eq!(
        cov.product("listed").map(|p| p.key()),
        Some("bnb/listed".into())
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_coverage_columns_are_the_departments_of_stages_md() {
    let ids: Vec<String> = crate::stages::stages_md_departments()
        .into_iter()
        .map(|d| d.id)
        .collect();
    let cols: Vec<&str> = Product::COLUMNS[3..].to_vec();
    assert_eq!(cols, ids, "a Departments row needs a Coverage column");
    // Every department an infra project has is one of them.
    for id in INFRA_DEPARTMENTS {
        assert!(
            ids.iter().any(|i| i == id),
            "{id} is no stages.md department"
        );
    }
}

#[test]
fn a_yaml_url_drops_its_comment_and_only_a_web_url_is_probed() {
    let text = "privacyUrl: 'https://x.test/p'  # moved in May\ntermsUrl: https://x.test/t#top\n";
    assert_eq!(
        yaml_scalar(text, "privacyUrl").as_deref(),
        Some("https://x.test/p")
    );
    assert_eq!(
        yaml_scalar(text, "termsUrl").as_deref(),
        Some("https://x.test/t#top")
    );
    let probed = |u: &str| {
        matches!(
            url_item("privacy", "privacyUrl", Some(u.into()), "f"),
            Pending::Probe { .. }
        )
    };
    assert!(probed("https://x.test/p"));
    assert!(!probed("httpx://x.test/p"));
}

#[test]
fn a_glob_matches_within_a_segment() {
    assert!(wild("*.json", "game.json"));
    assert!(wild("a?c*", "abcdef"));
    assert!(!wild("*.json", "game.yaml"));
    let root = tmp("glob");
    for g in ["one", "two"] {
        std::fs::create_dir_all(root.join(g)).unwrap();
        std::fs::write(root.join(g).join("game.json"), "{}").unwrap();
    }
    assert_eq!(glob(&root.join("*").join("game.json")).len(), 2);
    assert!(glob(&root.join("*").join("nope.json")).is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_metadata_scalar_drops_its_quotes() {
    let t = "name: 'X'\nprivacyUrl: 'https://x.test/privacy'\nsupportUrl: \"https://x\"\n";
    assert_eq!(
        yaml_scalar(t, "privacyUrl").as_deref(),
        Some("https://x.test/privacy")
    );
    assert_eq!(yaml_scalar(t, "supportUrl").as_deref(), Some("https://x"));
    assert_eq!(yaml_scalar(t, "termsUrl"), None);
}

/// A cell's tone: red bad, amber warn, ok ok, and off grey (neutral) though its level is ok.
#[test]
fn a_cell_tones_off_neutral_and_amber_warn() {
    for (cell, tone) in [
        (Cell::Red, "bad"),
        (Cell::Amber, "warn"),
        (Cell::Ok, "ok"),
        (Cell::Off, "neutral"),
    ] {
        assert_eq!(serde_json::to_value(cell.tone()).unwrap(), tone, "{cell:?}");
    }
    assert_eq!(
        Cell::Off.level(),
        Level::Ok,
        "an off cell still never fails a product"
    );
}
