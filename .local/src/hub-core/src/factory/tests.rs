use super::*;
use std::path::PathBuf;

/// The public fixture copied to a scratch tree, with `projects` laid in as `projects/<name>.json`.
fn tree(tag: &str, projects: &[(&str, &str)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("hub-factory-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let src = agent_core::stages::fixture_dir();
    let up = src.parent().unwrap();
    let dir = root.join("factory");
    std::fs::create_dir_all(dir.join("projects")).unwrap();
    std::fs::create_dir_all(root.join("roles")).unwrap();
    std::fs::copy(src.join("factory.json"), dir.join("factory.json")).unwrap();
    std::fs::copy(up.join("harnesses.json"), root.join("harnesses.json")).unwrap();
    for r in std::fs::read_dir(up.join("roles")).unwrap() {
        let r = r.unwrap().path();
        std::fs::copy(&r, root.join("roles").join(r.file_name().unwrap())).unwrap();
    }
    for (p, body) in projects {
        std::fs::write(dir.join(format!("projects/{p}.json")), body).unwrap();
    }
    dir
}

#[test]
fn the_base_is_one_row_with_its_stages_in_flow_order_and_its_gates_in_landing_order() {
    let dir = tree("base", &[]);
    let f = definitions_in(&dir);
    assert!(f.errors.is_empty(), "{:?}", f.errors);
    assert_eq!(f.rows.len(), 1);
    let b = &f.rows[0];
    assert_eq!(b.project, None);
    assert_eq!(b.file, "factory.json");
    assert_eq!(b.hash, factory::load(&dir, None).unwrap().hash());
    assert!(b.changes.is_empty());
    let order: Vec<_> = b.stages.iter().map(|s| s.stage.as_str()).collect();
    assert_eq!(order[..2], ["plan", "build"], "{order:?}");
    assert_eq!(order.len(), 4, "every stage once: {order:?}");
    let build = &b.stages[1];
    assert!(build.worker.starts_with("builder: "), "{}", build.worker);
    assert!(
        build.routes.contains(&RouteRow {
            to: "land".into(),
            when: "verdict pr".into()
        }),
        "{:?}",
        build.routes
    );
    let land = b.stages.iter().find(|s| s.stage == "land").unwrap();
    assert_eq!(land.worker, "the session before (agent-land)");
    let gates: Vec<_> = b.gates.iter().map(|g| g.gate.as_str()).collect();
    assert_eq!(
        gates,
        factory::load(&dir, None).unwrap().factory.gates.order
    );
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

#[test]
fn a_project_file_is_its_own_row_with_its_changes_and_hash_and_a_bad_one_is_an_error() {
    let dir = tree(
        "proj",
        &[
            ("alpha", r#"{"stages": {"build": {"max_runs": 3}}}"#),
            ("broken", "{not json"),
        ],
    );
    let f = definitions_in(&dir);
    assert_eq!(f.rows.len(), 2, "{:?}", f.rows);
    let a = &f.rows[1];
    assert_eq!(a.project.as_deref(), Some("alpha"));
    assert_eq!(a.file, "projects/alpha.json");
    assert_ne!(a.hash, f.rows[0].hash);
    assert_eq!(
        a.changes,
        vec![Change {
            path: "stages.build.max_runs".into(),
            base: "5".into(),
            value: "3".into(),
        }]
    );
    assert_eq!(
        a.stages
            .iter()
            .find(|s| s.stage == "build")
            .unwrap()
            .max_runs,
        Some(3)
    );
    assert_eq!(f.errors.len(), 1, "{:?}", f.errors);
    assert!(f.errors[0].text().contains("broken"), "{:?}", f.errors);
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

#[test]
fn a_rule_reads_as_its_facts_and_an_empty_one_as_nothing() {
    assert_eq!(when_text(&When::default()), "");
    let w = When {
        tier: Some(vec![3]),
        verdict: Some(vec!["pass".into(), "fail".into()]),
        reviewed: Some(true),
        ..When::default()
    };
    assert_eq!(when_text(&w), "reviewed true, tier 3, verdict pass|fail");
}
