//! A finished factory stage's route and the next run allowed by its root item's record.

use agent_core::factory::{Factory, Facts, Forge, Route, Size};

use fleet_base::json::Value;

/// The first matching route for an output this stage can produce.
pub fn completed<'a>(def: &'a Factory, stage: &str, facts: &Facts) -> Result<&'a Route, String> {
    let source = def
        .stages
        .get(stage)
        .ok_or_else(|| format!("the factory definition has no stage {stage:?}"))?;
    let verdict = facts
        .verdict
        .as_ref()
        .ok_or_else(|| format!("stage {stage} finished with no verdict"))?;
    if !source.outputs.contains(verdict) {
        return Err(format!("stage {stage} has no output {verdict:?}"));
    }
    def.next(stage, facts)
        .ok_or_else(|| format!("no route from stage {stage} takes output {verdict:?}"))
}

/// The root record's field for how many times this stage has been filed.
pub fn runs_key(stage: &str) -> String {
    format!("stage_runs_{stage}")
}

/// The next run, refusing a malformed record or a stage whose configured limit has been reached.
pub fn next_run(def: &Factory, stage: &str, root: &Value) -> Result<u32, String> {
    let target = def
        .stages
        .get(stage)
        .ok_or_else(|| format!("the factory definition has no stage {stage:?}"))?;
    let key = runs_key(stage);
    let prior = match root.get(&key) {
        None => 0,
        Some(value) => fleet_base::json::shell_text(value)
            .parse::<u32>()
            .map_err(|_| format!("{key} must be an unsigned whole number"))?,
    };
    let next = prior
        .checked_add(1)
        .ok_or_else(|| format!("{key} cannot count another run"))?;
    if let Some(limit) = target.max_runs.filter(|limit| next > limit.get()) {
        return Err(format!(
            "stage {stage} has reached max_runs {limit} after {prior} runs"
        ));
    }
    Ok(next)
}

/// Routing facts already recorded on the root item; missing fields stay unknown.
pub fn item_facts(root: &Value) -> Facts {
    let field = |key| fleet_base::json::key_text(root, key);
    let known = |key| Some(field(key)).filter(|s| !s.is_empty());
    let size = known("size").unwrap_or_else(|| crate::row_tags::size(&field("task")).into());
    Facts {
        project: known("project"),
        kind: known("type"),
        size: read_size(&size),
        tier: field("tier").parse().ok().filter(|n| (1..=3).contains(n)),
        forge: read_forge(&field("pr_forge")),
        ..Facts::default()
    }
}

/// Explicit routing facts: unknown keys, invalid values and wrong JSON types are refused.
pub fn facts_from_json(value: &Value) -> Result<Facts, String> {
    agent_core::factory::read_facts(&value.to_json())
}

fn read_size(word: &str) -> Option<Size> {
    match crate::row_tags::size_word(word) {
        "S" => Some(Size::S),
        "M" => Some(Size::M),
        "L" => Some(Size::L),
        "XL" => Some(Size::Xl),
        _ => None,
    }
}

fn read_forge(word: &str) -> Option<Forge> {
    match word {
        "github" => Some(Forge::Github),
        "forgejo" => Some(Forge::Forgejo),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::factory::{self, Stage, When, WorkLevel, DONE, LAND, REVIEW};
    use std::path::Path;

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

    fn verdict(output: &str) -> Facts {
        Facts {
            verdict: Some(output.into()),
            ..Facts::default()
        }
    }

    #[test]
    fn completion_follows_configured_review_outputs() {
        let def = definition();
        assert_eq!(
            completed(&def, REVIEW, &verdict("pass")).unwrap().stage,
            LAND
        );
        assert_eq!(
            completed(&def, REVIEW, &verdict("fail")).unwrap().stage,
            "build"
        );
    }

    #[test]
    fn an_added_worker_stage_and_a_changed_route_need_no_new_branch() {
        let mut def = definition();
        let mut audit: Stage = def.stages[REVIEW].clone();
        audit.prompt = Some("item".into());
        audit.to = vec![Route {
            stage: DONE.into(),
            when: When::default(),
            why: Some("the extra review finished".into()),
        }];
        def.stages.insert("audit".into(), audit);
        def.stages.get_mut(REVIEW).unwrap().to[0].stage = "audit".into();
        assert_eq!(
            completed(&def, REVIEW, &verdict("pass")).unwrap().stage,
            "audit"
        );
        assert_eq!(
            completed(&def, "audit", &verdict("pass")).unwrap().stage,
            DONE
        );
    }

    #[test]
    fn completion_refuses_unknown_stage_missing_or_unknown_output_and_no_matching_route() {
        let mut def = definition();
        assert!(completed(&def, "unknown", &verdict("pass")).is_err());
        assert!(completed(&def, REVIEW, &Facts::default()).is_err());
        assert!(completed(&def, REVIEW, &verdict("invented")).is_err());
        def.stages.get_mut(REVIEW).unwrap().to.clear();
        assert!(completed(&def, REVIEW, &verdict("pass")).is_err());
    }

    #[test]
    fn run_limit_is_read_from_the_definition_and_root_record() {
        let mut def = definition();
        let root = fleet_base::json::parse(r#"{"stage_runs_review":"4"}"#).unwrap();
        assert_eq!(next_run(&def, REVIEW, &Value::Null).unwrap(), 1);
        assert_eq!(next_run(&def, REVIEW, &root).unwrap(), 5);
        let full = fleet_base::json::parse(r#"{"stage_runs_review":"5"}"#).unwrap();
        assert!(next_run(&def, REVIEW, &full)
            .unwrap_err()
            .contains("max_runs 5"));
        def.stages.get_mut(REVIEW).unwrap().max_runs = None;
        assert_eq!(next_run(&def, REVIEW, &full).unwrap(), 6);
    }

    #[test]
    fn malformed_counts_and_overflow_are_refused() {
        let def = definition();
        for count in ["", "-1", "1.5", "false", "4294967296"] {
            let root = Value::Obj(vec![(runs_key(REVIEW), Value::Str(count.into()))]);
            assert!(next_run(&def, REVIEW, &root).is_err(), "{count}");
        }
        let root = Value::Obj(vec![(runs_key(REVIEW), Value::Str(u32::MAX.to_string()))]);
        assert!(next_run(&def, REVIEW, &root)
            .unwrap_err()
            .contains("another run"));
        assert!(next_run(&def, "unknown", &Value::Null).is_err());
    }

    #[test]
    fn root_facts_read_known_fields_and_task_size_without_inventing_missing_facts() {
        let root = fleet_base::json::parse(
            r##"{"project":"dotfiles","type":"feat","task":"change #size/m","tier":"3","pr_forge":"github"}"##,
        ).unwrap();
        let facts = item_facts(&root);
        assert_eq!(facts.project.as_deref(), Some("dotfiles"));
        assert_eq!(facts.kind.as_deref(), Some("feat"));
        assert_eq!(facts.size, Some(Size::M));
        assert_eq!(facts.tier, Some(3));
        assert_eq!(facts.forge, Some(Forge::Github));
        assert!(facts.reviewed.is_none());
        assert!(facts.verdict.is_none());
        let missing = item_facts(&Value::Null);
        assert!(missing.project.is_none() && missing.size.is_none());
        assert!(missing.tier.is_none() && missing.forge.is_none());
    }

    #[test]
    fn explicit_facts_accept_the_closed_typed_fact_set() {
        let value = fleet_base::json::parse(
            r#"{"project":"game","kind":"fix","size":"xl","tier":2,"forge":"forgejo","work_level":"critical","paths":["Assets/Game.cs"],"gate_label":false,"reviewed":true,"verdict":"pass","draw":10,"unproven":false}"#,
        ).unwrap();
        let facts = facts_from_json(&value).unwrap();
        assert_eq!(facts.project.as_deref(), Some("game"));
        assert_eq!(facts.kind.as_deref(), Some("fix"));
        assert_eq!(facts.size, Some(Size::Xl));
        assert_eq!(facts.tier, Some(2));
        assert_eq!(facts.forge, Some(Forge::Forgejo));
        assert_eq!(facts.work_level, Some(WorkLevel::Critical));
        assert_eq!(facts.paths, ["Assets/Game.cs"]);
        assert_eq!(facts.gate_label, Some(false));
        assert_eq!(facts.reviewed, Some(true));
        assert_eq!(facts.verdict.as_deref(), Some("pass"));
        assert_eq!(facts.draw, Some(10));
        assert_eq!(facts.unproven, Some(false));
    }

    #[test]
    fn persisted_facts_round_trip_known_values_and_omit_unknown_optional_fields() {
        let facts = Facts {
            project: Some("dotfiles".into()),
            paths: vec![".github/workflows/tests.yml".into()],
            reviewed: Some(false),
            draw: Some(0),
            ..Facts::default()
        };
        let encoded = facts.json().unwrap();
        let value = fleet_base::json::parse(&encoded).unwrap();
        assert!(value.get("tier").is_none());
        assert!(value.get("kind").is_none());
        let restored = facts_from_json(&value).unwrap();
        assert_eq!(restored.project, facts.project);
        assert_eq!(restored.paths, facts.paths);
        assert_eq!(restored.reviewed, Some(false));
        assert_eq!(restored.draw, Some(0));
        let unknown = factory::read_facts(r#"{"project":null}"#).unwrap();
        assert!(unknown.project.is_none());
    }

    #[test]
    fn explicit_facts_refuse_unknown_keys_wrong_types_and_invalid_values() {
        for text in [
            "[]",
            r#"{"sample":10}"#,
            r#"{"project":4}"#,
            r#"{"kind":""}"#,
            r#"{"size":"huge"}"#,
            r#"{"tier":0}"#,
            r#"{"tier":4}"#,
            r#"{"tier":"2"}"#,
            r#"{"forge":"unknown"}"#,
            r#"{"work_level":"all"}"#,
            r#"{"paths":"a"}"#,
            r#"{"paths":[4]}"#,
            r#"{"reviewed":"true"}"#,
            r#"{"draw":-1}"#,
            r#"{"draw":1.5}"#,
            r#"{"draw":4294967296}"#,
        ] {
            let value = fleet_base::json::parse(text).unwrap();
            assert!(facts_from_json(&value).is_err(), "{text}");
        }
    }
}
