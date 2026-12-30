//! Stage handoffs at the queue-call seam; the queue's own tests enforce allowed metadata fields.

use super::*;
use crate::dispatch::{stage_finish, stage_route};
use crate::json::{self, Value};
use crate::test_util::calls::Script;
use agent_core::factory::{Facts, Route, When, LAND};
use std::path::Path;

const ROOT: &str = "fix-crash";
const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
const REVIEW_ITEM: &str = "validate-fix-crash-01234567";

fn definition() -> Factory {
    factory::load(
        Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/fixtures/factory/factory"
        )),
        None,
    )
    .unwrap()
    .factory
}

fn root() -> Value {
    json::parse(r#"{"slug":"fix-crash","project":"game","type":"fix","state":"running","task":"fix the crash"}"#).unwrap()
}

fn request() -> Ask {
    Ask {
        slug: ROOT.into(),
        pr: "o/game#12".into(),
        head: SHA.into(),
        why: "critical".into(),
        ..Ask::default()
    }
}

fn writes(s: &Script) {
    s.ok("agent-queue set ", "")
        .ok("agent-queue add ", "")
        .ok("agent-queue move ", "")
        .ok("logger ", "");
}

fn child(stage: &str, slug: &str) -> Value {
    let mut value = json::parse(r#"{"state":"queued","factory_root":"fix-crash"}"#).unwrap();
    value.put("slug", Value::Str(slug.into()));
    value.put("factory_stage", Value::Str(stage.into()));
    value.put("factory_head", Value::Str(SHA.into()));
    value
}

fn audit_definition() -> Factory {
    let mut def = definition();
    let mut audit = def.stages["build"].clone();
    audit.outputs = vec!["approved".into()];
    audit.to = vec![Route {
        stage: LAND.into(),
        when: When::default(),
        why: None,
    }];
    def.stages.insert("audit".into(), audit);
    def.stages.get_mut("build").unwrap().to[0].stage = "audit".into();
    def.stages.get_mut(REVIEW).unwrap().to[0].stage = "audit".into();
    def
}

fn completion(source: &str, output: &str, head: &str) -> Vec<String> {
    [ROOT, source, output, "--pr", "o/game#12", "--head", head]
        .into_iter()
        .map(str::to_string)
        .collect()
}

#[test]
fn review_filing_stamps_root_stage_head_and_one_run() {
    let s = Script::new();
    let root = root();
    s.ok("agent-queue show fix-crash --json", &root.to_json());
    s.on(&format!("agent-queue show {REVIEW_ITEM} --json"), 1, "", "");
    writes(&s);
    enqueue_locked(&request(), &definition(), REVIEW).unwrap();
    assert_eq!(s.count("agent-queue set fix-crash stage_runs_review=1"), 1);
    assert_eq!(s.count("agent-queue set fix-crash stage_runs_build=1"), 1);
    assert_eq!(s.count("agent-queue add "), 1);
    assert_eq!(s.count("--after fix-crash --pr o/game#12"), 1);
    assert_eq!(s.count(&format!("agent-queue set {REVIEW_ITEM} factory_stage=review factory_root=fix-crash factory_head={SHA}")), 1);
    assert_eq!(
        s.count(&format!(
            "agent-queue set fix-crash factory_next={REVIEW_ITEM}"
        )),
        1
    );
}

#[test]
fn a_live_review_repairs_missing_metadata_without_another_reservation() {
    let s = Script::new();
    let mut root = root();
    root.put("stage_runs_build", Value::Str("1".into()));
    root.put("stage_runs_review", Value::Str("1".into()));
    s.ok("agent-queue show fix-crash --json", &root.to_json());
    s.ok(
        &format!("agent-queue show {REVIEW_ITEM} --json"),
        r#"{"state":"queued"}"#,
    );
    writes(&s);
    enqueue_locked(&request(), &definition(), REVIEW).unwrap();
    enqueue_locked(&request(), &definition(), REVIEW).unwrap();
    assert_eq!(s.count("agent-queue add "), 0);
    assert_eq!(s.count("stage_runs_review="), 0);
    assert_eq!(s.count(&format!("agent-queue set {REVIEW_ITEM} factory_stage=review factory_root=fix-crash factory_head={SHA}")), 2);
    assert_eq!(
        s.count(&format!(
            "agent-queue set fix-crash factory_next={REVIEW_ITEM}"
        )),
        2
    );
}

#[test]
fn a_configured_audit_worker_files_and_its_output_closes_it_before_land() {
    let def = audit_definition();
    let mut root = root();
    let slug = worker_slug("audit", ROOT, SHA);
    {
        let s = Script::new();
        s.ok("agent-queue show fix-crash --json", &root.to_json());
        s.on(&format!("agent-queue show {slug} --json"), 1, "", "");
        writes(&s);
        let facts = Facts {
            verdict: Some("pr".into()),
            ..Facts::default()
        };
        let route = stage_route::completed(&def, "build", &facts).unwrap();
        assert_eq!(route.stage, "audit");
        enqueue_locked(&request(), &def, &route.stage).unwrap();
        assert_eq!(s.count("stage_runs_audit=1"), 1);
        assert_eq!(s.count("factory_stage=audit factory_root=fix-crash"), 1);
    }
    root.put("factory_next", Value::Str(slug.clone()));
    root.put("pr", Value::Str("o/game#12".into()));
    let s = Script::new();
    s.ok("agent-queue show fix-crash --json", &root.to_json());
    s.ok(
        &format!("agent-queue show {slug} --json"),
        &child("audit", &slug).to_json(),
    );
    writes(&s);
    let line = stage_finish::complete(&completion("audit", "approved", SHA), &root, &def).unwrap();
    assert_eq!(line, "agent-land '12' --repo 'o/game' --item 'fix-crash'");
    assert_eq!(
        s.count(&format!("agent-queue set {slug} factory_output=approved")),
        1
    );
    assert_eq!(
        s.count(&format!("agent-queue move {slug} done --status ok")),
        1
    );
    assert_eq!(s.count("agent-queue move fix-crash"), 0);
}

#[test]
fn unknown_outputs_and_stale_heads_write_nothing() {
    let s = Script::new();
    let def = audit_definition();
    let mut root = root();
    let slug = worker_slug("audit", ROOT, SHA);
    root.put("factory_next", Value::Str(slug.clone()));
    s.ok("agent-queue show fix-crash --json", &root.to_json());
    s.ok(
        &format!("agent-queue show {slug} --json"),
        &child("audit", &slug).to_json(),
    );
    let unknown =
        stage_finish::complete(&completion("build", "invented", SHA), &root, &def).unwrap_err();
    assert!(unknown.contains("stage build has no output"), "{unknown}");
    let stale = stage_finish::complete(
        &completion("audit", "approved", "fedcba9876543210"),
        &root,
        &def,
    )
    .unwrap_err();
    assert!(stale.contains("does not run stage audit"), "{stale}");
    assert_eq!(s.count("agent-queue set "), 0);
    assert_eq!(s.count("agent-queue add "), 0);
    assert_eq!(s.count("agent-queue move "), 0);
}

#[test]
fn review_completion_requires_the_agent_land_verdict_proof() {
    let s = Script::new();
    let error = stage_finish::complete(&completion(REVIEW, "pass", SHA), &root(), &definition())
        .unwrap_err();
    assert!(error.contains("review outputs are posted by agent-land --verdict"));
    assert_eq!(s.count("agent-queue set "), 0);
    assert_eq!(s.count("agent-queue add "), 0);
}
