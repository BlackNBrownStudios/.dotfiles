//! The factory runner's indexed queue metadata. The literal fields are in setlink::SETTABLE.

/// Stage names and PR heads index the runner's bounded counters and split-item handoffs.
pub(super) fn dynamic(key: &str) -> bool {
    if let Some(stage) = key.strip_prefix("stage_runs_") {
        return crate::word(stage);
    }
    if let Some(rest) = key.strip_prefix("stage_limit_") {
        return ["_ask", "_used"]
            .iter()
            .any(|suffix| rest.strip_suffix(*suffix).is_some_and(crate::word));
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
