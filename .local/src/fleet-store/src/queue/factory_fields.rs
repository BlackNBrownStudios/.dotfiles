//! The factory runner's queue metadata: the keys `agent-queue set` takes for it, beyond setlink::SETTABLE.

/// The factory runner's fixed keys.
const FIELDS: &[&str] = &[
    "factory_stage",
    "factory_root",
    "factory_head",
    "factory_next",
    "factory_facts",
    "factory_output",
    "factory_partial",
    "factory_forgejo",
];

/// A factory key: a fixed one, or a stage name or PR head indexing the runner's bounded counters and split-item handoffs.
pub(super) fn settable(key: &str) -> bool {
    if FIELDS.contains(&key) {
        return true;
    }
    if let Some(stage) = key.strip_prefix("stage_runs_") {
        return fleet_base::word(stage);
    }
    if let Some(rest) = key.strip_prefix("stage_limit_") {
        return ["_ask", "_used"]
            .iter()
            .any(|suffix| rest.strip_suffix(*suffix).is_some_and(fleet_base::word));
    }
    ["factory_next_", "factory_facts_"].iter().any(|prefix| {
        key.strip_prefix(*prefix)
            .is_some_and(|head| head.len() <= 40 && agent_core::forge::is_sha(head))
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn factory_stage_metadata_is_settable_but_arbitrary_fields_are_not() {
        let fields = [
            "factory_stage",
            "factory_root",
            "factory_head",
            "factory_next",
            "factory_facts",
            "factory_output",
            "factory_partial",
            "factory_forgejo",
            "stage_runs_build",
            "stage_runs_audit",
            "stage_limit_review_ask",
            "stage_limit_review_used",
            "factory_next_0123456789abcdef",
            "factory_facts_0123456789abcdef",
        ];
        for field in fields {
            assert!(
                super::super::settable(&[format!("{field}=value")]).is_ok(),
                "{field}"
            );
        }
        for field in [
            "factory_unknown",
            "stage_runs_",
            "stage_limit__ask",
            "stage_limit_review_unrecognized",
            "factory_next_not-a-head",
            "factory_facts_",
            "stage_runs_bad:name",
            "slug",
        ] {
            assert!(
                super::super::settable(&[format!("{field}=value")]).is_err(),
                "{field}"
            );
        }
    }
}
