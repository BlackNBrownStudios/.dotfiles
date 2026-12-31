//! A CI run's verdict from its conclusion (GitHub's and Forgejo's words), the one reading every
//! surface asks: the hubs' CI, Builds, run and machine pages and fleet's red streaks.

/// Pass, fail, or neither: `success` passed; `failure`, `timed_out` and `startup_failure` failed;
/// anything else (cancelled, skipped, neutral, stale, `action_required`, which waits on an approval)
/// stopped before saying either, and so does a run with no conclusion yet.
pub fn verdict(conclusion: Option<&str>) -> Option<bool> {
    match conclusion? {
        "success" => Some(true),
        "failure" | "timed_out" | "startup_failure" => Some(false),
        _ => None,
    }
}

/// Did a run with this conclusion fail: `verdict` says fail.
pub fn failed(conclusion: &str) -> bool {
    verdict(Some(conclusion)) == Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_conclusion_reads_one_way() {
        let table = [
            ("success", Some(true)),
            ("failure", Some(false)),
            ("timed_out", Some(false)),
            ("startup_failure", Some(false)),
            ("action_required", None),
            ("cancelled", None),
            ("skipped", None),
            ("neutral", None),
            ("stale", None),
            ("", None),
        ];
        for (c, want) in table {
            assert_eq!(verdict(Some(c)), want, "{c}");
            assert_eq!(failed(c), want == Some(false), "{c}");
        }
        // NEGATIVE CONTROL: a run still going has no verdict.
        assert_eq!(verdict(None), None);
    }
}
