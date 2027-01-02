use super::*;
use serde_json::json;

const FIXTURE: &str = include_str!("../../../../../tests/fixtures/factory/factory/factory.json");

fn names() -> Names {
    Names {
        roles: BTreeSet::from(["build".into(), "review".into()]),
        harnesses: BTreeSet::from(["claude".into(), "codex".into()]),
    }
}

/// The fixture with `patch` laid over it, typed and validated.
fn with(patch: Value) -> Result<Factory, String> {
    let mut v: Value = serde_json::from_str(FIXTURE).unwrap();
    lay(
        &mut v,
        patch.as_object().unwrap(),
        "",
        "p",
        &mut BTreeMap::new(),
    )?;
    let f = serde_path(&v)?;
    validate(&f, &names()).map(|()| f)
}

/// `patch` is refused with a line holding `says`.
fn refused(patch: Value, says: &str) {
    let e = with(patch.clone()).expect_err(&format!("{patch} was taken"));
    assert!(e.contains(says), "{patch}: {e:?} does not say {says:?}");
}

fn order_without(gone: &str) -> Value {
    let v: Value = serde_json::from_str(FIXTURE).unwrap();
    let order = v["gates"]["order"].as_array().unwrap();
    let kept: Vec<_> = order.iter().filter(|g| *g != gone).collect();
    json!({"gates": {"order": kept}})
}

#[test]
fn the_base_definition_is_valid() {
    let f = with(json!({})).unwrap();
    assert_eq!(f.gates.order.iter().filter(|g| *g == "hold").count(), 2);
    assert!(f.stages["land"].worker.is_none());
}

#[test]
fn a_required_gate_cannot_be_dropped_moved_before_the_checks_or_made_conditional() {
    for g in REQUIRED {
        refused(order_without(g), &format!("{g} is required after checks"));
        refused(
            json!({"gates": {"when": {*g: {"tier": [3]}}}}),
            "takes no when",
        );
    }
    refused(order_without(CHECKS), "checks must be in the order once");
    refused(
        json!({"gates": {"order": ["hold", "pin", "quarantine", "protected", "redmain", "checks"]}}),
        "hold is required after checks",
    );
}

#[test]
fn an_optional_gate_can_be_dropped_and_two_can_swap() {
    assert!(with(order_without("dups")).is_ok());
    let order = [
        "pin",
        "shape",
        "checks",
        "second-review",
        "redmain",
        "protected",
        "quarantine",
        "pin",
        "hold",
    ];
    let f = with(json!({"gates": {"order": order, "when": {"review-line": null}}})).unwrap();
    assert_eq!(f.gates.order, order);
}

#[test]
fn an_unknown_name_is_refused() {
    refused(json!({"extra": 1}), "extra");
    refused(json!({"stages": {"land": {"workr": "x"}}}), "stages.land");
    refused(
        json!({"stages": {"plan": {"worker": "ghost"}}}),
        "no worker \"ghost\"",
    );
    refused(
        json!({"stages": {"plan": {"prompt": "ghost"}}}),
        "prompt \"ghost\"",
    );
    refused(
        json!({"stages": {"plan": {"to": [{"stage": "ghost"}]}}}),
        "\"ghost\", which is no stage",
    );
    refused(
        json!({"workers": {"builder": {"role": "ghost"}}}),
        "no role",
    );
    refused(
        json!({"workers": {"builder": {"harness": "ghost"}}}),
        "no harness",
    );
    refused(
        json!({"workers": {"builder": {"effort": "ghost"}}}),
        "effort",
    );
    refused(json!({"workers": {"builder": {"floor": "ghost"}}}), "floor");
    refused(
        json!({"gates": {"order": ["ghost", "checks"]}}),
        "no gate \"ghost\"",
    );
    refused(
        json!({"entry": [{"stage": "build", "when": {"mood": ["bad"]}}]}),
        "mood",
    );
    refused(
        json!({"workers": {"spare": {"role": "build", "harness": "auto", "model": "auto", "effort": "auto"}}}),
        "spare works no stage",
    );
    refused(json!({"stages": {"ghost": null}}), "the base does not have");
}

#[test]
fn split_leads_the_order_or_is_left_out() {
    assert!(with(order_without("split")).is_ok());
    let v: Value = serde_json::from_str(FIXTURE).unwrap();
    let mut order: Vec<Value> = v["gates"]["order"].as_array().unwrap().clone();
    order.swap(0, 1);
    refused(
        json!({"gates": {"order": order}}),
        "split runs when the item is owned",
    );
}

#[test]
fn a_gates_when_reads_only_what_agent_land_knows_before_its_first_gate() {
    for when in [
        json!({"paths": [".github/"]}),
        json!({"verdict": ["pass"]}),
        json!({"sample": 4}),
    ] {
        refused(
            json!({"gates": {"when": {"dups": when}}}),
            "reads only project, tier, forge",
        );
    }
    refused(json!({"gates": {"when": {"dups": {}}}}), "names no fact");
    assert!(with(
        json!({"gates": {"when": {"dups": {"project": ["dotfiles"], "forge": ["github"]}}}})
    )
    .is_ok());
}

#[test]
fn a_rule_holds_when_each_fact_it_names_has_a_listed_value() {
    let tier3 = When {
        tier: Some(vec![3]),
        ..When::default()
    };
    let on = |tier| Facts {
        tier,
        ..Facts::default()
    };
    assert!(tier3.holds(&on(Some(3))));
    assert!(!tier3.holds(&on(Some(2))));
    assert!(!tier3.holds(&on(None)), "an unread fact holds for no list");
    assert!(When::default().holds(&on(None)));
    let both = When {
        project: Some(vec!["dotfiles".into()]),
        forge: Some(vec![Forge::Github]),
        ..When::default()
    };
    let f = Facts {
        project: Some("dotfiles".into()),
        forge: Some(Forge::Forgejo),
        ..Facts::default()
    };
    assert!(!both.holds(&f));
    assert!(both.holds(&Facts {
        forge: Some(Forge::Github),
        ..f
    }));
    assert_eq!(both.reads(), ["forge", "project"]);
}

#[test]
fn an_unproven_rule_holds_only_on_a_run_the_item_marks_unproven() {
    let unproven = When {
        unproven: Some(true),
        ..When::default()
    };
    let on = |unproven| Facts {
        unproven,
        ..Facts::default()
    };
    assert!(unproven.holds(&on(Some(true))));
    // NEGATIVE CONTROL: a promoted or Claude run, and an unread fact, are no hit
    assert!(!unproven.holds(&on(Some(false))));
    assert!(!unproven.holds(&on(None)));
    assert_eq!(unproven.reads(), ["unproven"]);
}

#[test]
fn the_definition_sends_an_unproven_run_to_review_until_it_passes() {
    let def = with(json!({})).unwrap();
    let ready = |unproven, reviewed| Facts {
        verdict: Some(LAND_READY.into()),
        reviewed: Some(reviewed),
        work_level: Some(WorkLevel::Repo),
        paths: vec!["README.md".into()],
        forge: Some(Forge::Github),
        gate_label: Some(false),
        unproven: Some(unproven),
        ..Facts::default()
    };
    let stage = |f: &Facts| def.next(LAND, f).map(|r| r.stage.clone());
    assert_eq!(stage(&ready(true, false)).as_deref(), Some(REVIEW));
    assert_eq!(stage(&ready(true, true)).as_deref(), Some(DONE));
    // NEGATIVE CONTROL: a promoted run of the same work lands with no review
    assert_eq!(stage(&ready(false, false)).as_deref(), Some(DONE));
}

#[test]
fn a_stage_nothing_reaches_or_that_never_ends_is_refused() {
    refused(
        json!({"stages": {"orphan": {"outputs": ["x"], "to": [{"stage": "done"}]}}}),
        "orphan is never reached",
    );
    refused(
        json!({
            "stages": {"review": null, "land": {"to": [{"stage": "land"}], "max_runs": 2}},
            "workers": {"reviewer": null},
        }),
        "never reaches done",
    );
}

#[test]
fn a_loop_with_no_limit_is_refused() {
    refused(
        json!({"stages": {"review": {"max_runs": null}}}),
        "a loop through land, review has no limit",
    );
    refused(
        json!({"stages": {"build": {"max_runs": null}}}),
        "has no limit",
    );
    refused(
        json!({"stages": {"build": {"max_runs": 0}}}),
        "stages.build",
    );
}

#[test]
fn every_verdict_is_routed_and_every_rule_can_hold() {
    refused(
        json!({"stages": {"review": {"to": [{"stage": "land", "when": {"verdict": ["pass"]}}]}}}),
        "ends on \"fail\" can match no rule",
    );
    refused(
        json!({"stages": {"review": {"outputs": ["pass"]}}}),
        "verdict \"fail\", which is no output",
    );
    refused(
        json!({"entry": [{"stage": "build", "when": {"size": ["s"]}}]}),
        "an item no rule matches",
    );
    refused(
        json!({"entry": [{"stage": "plan", "when": {"size": []}}, {"stage": "build"}]}),
        "never holds",
    );
    refused(
        json!({"entry": [{"stage": "plan", "when": {"tier": [4]}}, {"stage": "build"}]}),
        "tier 4",
    );
}

#[test]
fn a_rule_the_ones_before_it_always_beat_is_refused() {
    refused(
        json!({"entry": [{"stage": "build"}, {"stage": "plan", "when": {"size": ["l"]}}]}),
        "entry: the rule to plan is never taken",
    );
    refused(
        json!({"stages": {"build": {"to": [{"stage": "build"}, {"stage": "done"}]}}}),
        "the rule to done is never taken",
    );
    let split = json!([
        {"stage": "land", "when": {"verdict": ["pass"]}},
        {"stage": "build", "when": {"verdict": ["fail"]}},
        {"stage": "done", "when": {"verdict": ["pass", "fail"], "tier": [3]}},
    ]);
    refused(
        json!({"stages": {"review": {"to": split}}}),
        "the rule to done is never taken",
    );
}

#[test]
fn a_pipeline_a_view_cannot_draw_is_refused_and_only_the_base_sets_it() {
    let f = with(json!({})).unwrap();
    assert_eq!(
        f.pipeline.states.first().map(|s| s.id.as_str()),
        Some("inbox")
    );
    refused(
        json!({"pipeline": {"states": []}}),
        "pipeline: it lists no states",
    );
    refused(
        json!({"pipeline": {"arrows": [{"id": "land", "from": "review", "to": "dnoe"}]}}),
        "pipeline: arrow \"land\" feeds \"dnoe\"",
    );
    let dir = tree("pipeline", r#"{"pipeline": {"loops": []}}"#);
    assert!(load(&dir, None).is_ok());
    let e = load(&dir, Some("p")).unwrap_err();
    assert!(
        e.contains("projects/p.json") && e.contains("cannot set pipeline"),
        "{e}"
    );
    std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
}

/// A passed head goes on to done before any rule can send it back to the review it passed.
#[test]
fn a_reviewed_head_is_not_reviewed_again() {
    let to = &with(json!({})).unwrap().stages["land"].to;
    let at = |f: &dyn Fn(&Route) -> bool| to.iter().position(f).unwrap();
    let passed = at(&|r| r.stage == DONE && r.when.reviewed == Some(true));
    assert!(at(&|r| r.stage == "build") < passed);
    assert!(passed < at(&|r| r.stage == "review"));
}

/// A ready landing: tier-2 repo work on GitHub, unlabelled, unreviewed, not drawn; `edit` changes it.
fn ready(edit: impl FnOnce(&mut Facts)) -> Facts {
    let mut f = Facts {
        tier: Some(2),
        forge: Some(Forge::Github),
        work_level: Some(WorkLevel::Repo),
        gate_label: Some(false),
        reviewed: Some(false),
        verdict: Some(LAND_READY.into()),
        draw: Some(7),
        ..Facts::default()
    };
    edit(&mut f);
    f
}

/// The base's land rules route as agent-land's hardcoded triggers did: critical work, a GitHub workflow change, the
/// human's label and one tier-3 item in ten wait on a review; a pass, other work and a Forgejo workflow change land.
#[test]
fn the_land_rules_say_which_landing_waits_on_a_review() {
    let f = with(json!({})).unwrap();
    let wf = || vec!["README.md".to_string(), ".github/workflows/ci.yml".into()];
    let cases = [
        ("plain", ready(|_| ()), DONE),
        (
            "critical",
            ready(|f| f.work_level = Some(WorkLevel::Critical)),
            REVIEW,
        ),
        (
            "critical, passed",
            ready(|f| (f.work_level, f.reviewed) = (Some(WorkLevel::Critical), Some(true))),
            DONE,
        ),
        ("workflow", ready(|f| f.paths = wf()), REVIEW),
        (
            "forgejo workflow",
            ready(|f| (f.paths, f.forge) = (wf(), Some(Forge::Forgejo))),
            DONE,
        ),
        (
            "actions",
            ready(|f| f.paths = vec![".github/actions/x.yml".into()]),
            DONE,
        ),
        ("label", ready(|f| f.gate_label = Some(true)), REVIEW),
        (
            "drawn",
            ready(|f| (f.tier, f.draw) = (Some(3), Some(20))),
            REVIEW,
        ),
        (
            "not drawn",
            ready(|f| (f.tier, f.draw) = (Some(3), Some(21))),
            DONE,
        ),
        ("red", ready(|f| f.verdict = Some("red".into())), "build"),
    ];
    for (what, facts, want) in cases {
        let to = f.next(LAND, &facts).map(|r| r.stage.as_str());
        assert_eq!(to, Some(want), "{what}");
    }
}

/// The files that left the protected list for a second agent's review (ar-13100).
const GATE_FILES: [&str; 8] = [
    ".local/src/fleet/src/land/protected.rs",
    ".local/src/fleet/src/ask/consent.rs",
    ".local/src/fleet/src/land/gate/validate.rs",
    ".local/src/agent-core/src/factory",
    "tests/fixtures/factory/",
    ".claude/hooks/release-guard.py",
    ".local/src/hub-tui/src/app/tests/kept_views.rs",
    "tests/unit/hub_kept_views_mod.bats",
];

/// A land rule that sends a change to any of `paths` to review.
fn review_of(paths: &[&str]) -> Value {
    json!({"stage": "review", "when": {"paths": paths}})
}

/// Each of those files needs the rule, on every forge.
#[test]
fn a_definition_that_lands_a_gate_file_unreviewed_is_refused() {
    let land = |own: Value| {
        json!({"stages": {"land": {"to": [
            {"stage": "build", "when": {"verdict": ["red"]}},
            {"stage": "done", "when": {"reviewed": true}},
            {"stage": "review", "when": {"work_level": ["critical"]}},
            review_of(&[".github/workflows/"]),
            own,
            {"stage": "done"},
        ]}}})
    };
    assert!(with(land(review_of(&GATE_FILES))).is_ok());
    for gone in GATE_FILES {
        let rest: Vec<&str> = GATE_FILES.into_iter().filter(|p| *p != gone).collect();
        refused(land(review_of(&rest)), "reaches done with no review");
    }
    let mut one_forge = review_of(&GATE_FILES);
    one_forge["when"]["forge"] = json!(["github"]);
    refused(
        land(one_forge),
        "a change to the protected-file gate reaches done with no review",
    );
}

/// Critical work, a GitHub workflow change and a change to a merge gate cannot reach done unreviewed, and a head the review passed lands;
/// other review rules can go.
#[test]
fn a_definition_that_lands_critical_or_workflow_work_unreviewed_is_refused() {
    let land = |rules: Value| json!({"stages": {"land": {"to": rules}}});
    let red = json!({"stage": "build", "when": {"verdict": ["red"]}});
    let passed = json!({"stage": "done", "when": {"reviewed": true}});
    let crit = json!({"stage": "review", "when": {"work_level": ["critical"]}});
    let wf =
        json!({"stage": "review", "when": {"forge": ["github"], "paths": [".github/workflows/"]}});
    let (own, done) = (review_of(&GATE_FILES), json!({"stage": "done"}));
    assert!(
        with(land(json!([red, passed, crit, wf, own, done]))).is_ok(),
        "the label and the sample may go"
    );
    refused(
        land(json!([red, passed, wf, own, done])),
        "critical work reaches done with no review",
    );
    refused(
        land(json!([red, passed, crit, own, done])),
        "a GitHub .github/workflows change reaches done with no review",
    );
    let small = json!({"stage": "done", "when": {"tier": [1]}});
    refused(
        land(json!([red, passed, small, crit, wf, own, done])),
        "critical work reaches done",
    );
    let narrow = json!({"stage": "review", "when": {"forge": ["github"], "paths": [".github/workflows/ci.yml"]}});
    refused(
        land(json!([red, passed, crit, narrow, own, done])),
        "workflows change reaches done",
    );
    let wide = json!({"stage": "review", "when": {"paths": [".github/"]}});
    assert!(with(land(json!([red, passed, crit, wide, own, done]))).is_ok());
    refused(
        land(json!([red, crit, passed, wf, own, done])),
        "critical work the review passed goes back to review",
    );
    refused(
        land(json!([red, crit, wf, own, done])),
        "critical work the review passed goes back to review",
    );
    let unproven = json!({"stage": "review", "when": {"unproven": true}});
    assert!(with(land(json!([red, passed, crit, wf, unproven, own, done]))).is_ok());
    let sampled = json!({"stage": "review", "when": {"tier": [3], "sample": 10}});
    refused(
        land(json!([red, sampled, passed, crit, wf, own, done])),
        "the review passed goes back to review, by a rule to review",
    );
    refused(
        land(json!([red, passed, {"stage": "done", "when": {"kind": ["fix"]}}, crit, wf, done])),
        "reads kind, which agent-land does not know",
    );
    refused(
        json!({"stages": {"land": {"outputs": ["ok", "red"], "to": [red, passed, crit, wf, {"stage": "done"}]}}}),
        "no output \"ready\"",
    );
}

/// A factory directory with the fixture as its base and `own` as project p's file.
fn tree(name: &str, own: &str) -> PathBuf {
    let top = std::env::temp_dir().join(format!("factory-{name}-{}", std::process::id()));
    let dir = top.join("factory");
    std::fs::create_dir_all(dir.join("projects")).unwrap();
    std::fs::create_dir_all(top.join("roles")).unwrap();
    std::fs::write(top.join("roles/build.role"), "").unwrap();
    std::fs::write(
        top.join("harnesses.json"),
        r#"{"harnesses": {"claude": {}}}"#,
    )
    .unwrap();
    std::fs::write(dir.join("factory.json"), FIXTURE).unwrap();
    std::fs::write(dir.join("projects/p.json"), own).unwrap();
    dir
}

#[test]
fn a_project_file_changes_only_its_own_project_and_is_named_for_what_it_set() {
    let own = r#"{"stages": {"review": {"max_runs": 2}}, "workers": {"reviewer": {"harness": "claude"}}}"#;
    let dir = tree("own", own);
    let (base, p) = (load(&dir, None).unwrap(), load(&dir, Some("p")).unwrap());
    let other = load(&dir, Some("q")).unwrap();
    assert_eq!(other.factory, base.factory);
    let changed: Vec<_> = diff(&base.value, &p.value)
        .into_iter()
        .map(|(k, a, b)| (k, a.unwrap(), b.unwrap()))
        .collect();
    assert_eq!(
        changed,
        [
            ("stages.review.max_runs".to_string(), json!(5), json!(2)),
            (
                "workers.reviewer.harness".into(),
                json!("auto"),
                json!("claude")
            ),
        ]
    );
    let set: Vec<_> = p
        .set_by
        .iter()
        .filter(|(_, f)| *f == "projects/p.json")
        .map(|(k, _)| k.as_str())
        .collect();
    assert_eq!(set, ["stages.review.max_runs", "workers.reviewer.harness"]);
    assert_eq!(
        p.set_by.keys().collect::<Vec<_>>(),
        leaves(&p.value).keys().collect::<Vec<_>>()
    );
    std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
}

#[test]
fn a_bad_project_file_is_an_error_naming_it_and_the_base_still_loads() {
    let dir = tree("bad", r#"{"gates": {"order": ["checks"]}}"#);
    assert!(load(&dir, None).is_ok());
    let e = load(&dir, Some("p")).unwrap_err();
    assert!(
        e.contains("projects/p.json") && e.contains("hold is required"),
        "{e}"
    );
    std::fs::write(dir.join("projects/p.json"), "{").unwrap();
    assert!(load(&dir, Some("p"))
        .unwrap_err()
        .contains("projects/p.json"));
    std::fs::remove_file(dir.join("factory.json")).unwrap();
    assert!(load(&dir, None).unwrap_err().contains("factory.json"));
    std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
}

#[test]
fn check_names_each_bad_project_file_and_passes_a_good_tree() {
    let dir = tree("check", "{}");
    let known = |p: &str| Ok::<_, String>(p.to_string());
    assert!(view::check(&dir, known, false).0);
    let (ok, said) = view::check(&dir, |_| Ok("other".into()), false);
    assert!(
        !ok && said[0].contains("its work runs as other"),
        "{said:?}"
    );
    std::fs::write(dir.join("projects/z.json"), r#"{"nope": 1}"#).unwrap();
    let (ok, said) = view::check(&dir, known, false);
    assert!(
        !ok && said.len() == 1 && said[0].contains("projects/z.json"),
        "{said:?}"
    );
    std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
}

#[test]
fn the_hash_is_the_definition_whatever_its_key_order_and_moves_with_a_project_file() {
    let a = json!({"b": [1, {"y": 1, "x": 2}], "a": "s"});
    let b: Value = serde_json::from_str(r#"{"a": "s", "b": [1, {"x": 2, "y": 1}]}"#).unwrap();
    assert_eq!(hash(&a), hash(&b));
    assert_eq!(hash(&a).len(), 12);
    // printf '%s' '{"a":"s","b":[1,{"x":2,"y":1}]}' | sha256sum | cut -c1-12
    assert_eq!(
        hash(&a),
        crate::sha256::hex(br#"{"a":"s","b":[1,{"x":2,"y":1}]}"#)[..12]
    );
    assert_ne!(
        hash(&a),
        hash(&json!({"a": "s", "b": [{"x": 2, "y": 1}, 1]}))
    );
    let dir = tree("hash", r#"{"stages": {"review": {"max_runs": 2}}}"#);
    let (base, p) = (load(&dir, None).unwrap(), load(&dir, Some("p")).unwrap());
    assert_eq!(load(&dir, Some("q")).unwrap().hash(), base.hash());
    assert_ne!(p.hash(), base.hash());
    std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
}

#[test]
fn a_review_prompt_needs_the_stage_that_can_post_its_proof() {
    refused(
        json!({"stages": {"plan": {"prompt": "review"}}}),
        "review prompt belongs",
    );
}

#[test]
fn a_workerless_stage_needs_an_inline_executor() {
    refused(
        json!({"stages": {"plan": {"worker": null, "prompt": null}}, "workers": {"planner": null}}),
        "only land has an inline executor",
    );
}

#[test]
fn a_harness_but_claude_names_its_model() {
    refused(
        json!({"workers": {"builder": {"harness": "codex"}}}),
        "needs a model",
    );
    // NEGATIVE CONTROL: claude's is model-lane's to pick
    assert!(with(json!({"workers": {"builder": {"harness": "claude"}}})).is_ok());
    assert!(with(
        json!({"workers": {"builder": {"harness": "codex", "model": "sol", "floor": null}}})
    )
    .is_ok());
}

#[test]
fn an_item_enters_at_the_first_rule_that_holds_and_a_stage_names_its_worker() {
    let f = with(json!({})).unwrap();
    let of = |size| Facts {
        size,
        ..Facts::default()
    };
    assert_eq!(f.entry_stage(&of(Some(Size::L))), Some("plan"));
    assert_eq!(f.entry_stage(&of(None)), Some("build"));
    assert_eq!(f.worker("review").unwrap(), &f.workers["reviewer"]);
    assert!(f.worker(LAND).unwrap_err().contains("no worker"));
    assert!(f.worker("nope").unwrap_err().contains("unknown stage nope"));
}
