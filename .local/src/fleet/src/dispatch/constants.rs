//! Fixed dispatch policy shared by native readers and the remaining shell readers.
//! constants [--name NAME]    all constants as NAME TAB VALUE, or one value; unknown names refuse

use super::op::Ops;
use crate::call::emit;

// mechanism: fixed canary inventory replenished by each pass.
pub const DISPATCH_CANARY_KEEP: i64 = 5;
// mechanism: fixed grace before escalating stuck items or expiring budget parks.
pub const DISPATCH_ORPHAN_HOURS: i64 = 72;
// mechanism: fixed grace before unstarting a row with no owning item.
pub const DISPATCH_ORPHAN_ROW_HOURS: i64 = 24;
// mechanism: fixed lifetime of a cached judge skip.
pub const DISPATCH_SKIP_TTL_HOURS: i64 = 12;
// mechanism: fixed age that files a partial trainee review batch.
pub const DISPATCH_TRAINEE_REVIEW_HOURS: i64 = 6;
// mechanism: fixed history window for repeated failure causes.
pub const DISPATCH_ROLLUP_DAYS: i64 = 7;
// mechanism: fixed recurrence count before filing a cause.
pub const DISPATCH_ROLLUP_MIN: i64 = 3;
pub const DISPATCH_ROLLUP_BOARD: &str = "agent-runtime";
pub const DISPATCH_ROLLUP_TAGS: &str = "#size/s #of/ar-4724 #low";
// mechanism: fixed recovery interval after a provider refusal.
pub const DISPATCH_PROVIDER_HOLD_MIN: i64 = 60;
// mechanism: fixed age used by the dispatch starvation readers.
pub const DISPATCH_STARVED_MIN: i64 = 60;
// mechanism: fixed repeat-move count that identifies a flapping item.
pub const DISPATCH_FLAP_MOVES: i64 = 3;
// mechanism: fixed grace for a PR waiting only on its re-gate.
pub const DISPATCH_REGATE_HOURS: i64 = 12;
// mechanism: fixed lookback for landed items shown to the judge.
pub const DISPATCH_TWIN_DAYS: i64 = 14;
// mechanism: fixed title-word overlap for a near-item candidate.
pub const DISPATCH_TWIN_MIN: i64 = 20;
// mechanism: fixed bound on near items in a judge prompt.
pub const DISPATCH_TWIN_TOP: i64 = 5;
// mechanism: fixed title width in the near-item prompt.
pub const DISPATCH_TWIN_CHARS: i64 = 200;
// mechanism: fixed detail width in the judge prompt.
pub const DISPATCH_DETAIL_CHARS: usize = 800;
// mechanism: fixed number of route moves per pass.
pub const DISPATCH_EXIT_MAX: i64 = 40;
// mechanism: fixed wait for an already-held start lock.
pub const DISPATCH_START_WAIT: i64 = 120;
// mechanism: fixed start grace before checking a missing session.
pub const DISPATCH_REAP_GRACE: i64 = 600;
// mechanism: fixed separation between two missing-session witnesses.
pub const DISPATCH_REAP_CONFIRM: i64 = 120;
// mechanism: fixed unanswered-worker interval before requeue.
pub const DISPATCH_HOST_DEAD: i64 = 1800;
// mechanism: fixed age for treating a requested item as a fresh human ask.
pub const DISPATCH_ASK_FRESH_H: i64 = 24;
// mechanism: fixed rest interval before preempting a session again.
pub const DISPATCH_PREEMPT_REST: i64 = 60;
pub const DISPATCH_LANE_FLOOR: &str = "sonnet";

const EXPORTS: &[(&str, &dyn std::fmt::Display)] = &[
    (stringify!(DISPATCH_CANARY_KEEP), &DISPATCH_CANARY_KEEP),
    (stringify!(DISPATCH_ORPHAN_HOURS), &DISPATCH_ORPHAN_HOURS),
    (
        stringify!(DISPATCH_ORPHAN_ROW_HOURS),
        &DISPATCH_ORPHAN_ROW_HOURS,
    ),
    (
        stringify!(DISPATCH_SKIP_TTL_HOURS),
        &DISPATCH_SKIP_TTL_HOURS,
    ),
    (
        stringify!(DISPATCH_TRAINEE_REVIEW_HOURS),
        &DISPATCH_TRAINEE_REVIEW_HOURS,
    ),
    (stringify!(DISPATCH_ROLLUP_DAYS), &DISPATCH_ROLLUP_DAYS),
    (stringify!(DISPATCH_ROLLUP_MIN), &DISPATCH_ROLLUP_MIN),
    (stringify!(DISPATCH_ROLLUP_BOARD), &DISPATCH_ROLLUP_BOARD),
    (stringify!(DISPATCH_ROLLUP_TAGS), &DISPATCH_ROLLUP_TAGS),
    (
        stringify!(DISPATCH_PROVIDER_HOLD_MIN),
        &DISPATCH_PROVIDER_HOLD_MIN,
    ),
    (stringify!(DISPATCH_STARVED_MIN), &DISPATCH_STARVED_MIN),
    (stringify!(DISPATCH_FLAP_MOVES), &DISPATCH_FLAP_MOVES),
    (stringify!(DISPATCH_REGATE_HOURS), &DISPATCH_REGATE_HOURS),
    (stringify!(DISPATCH_TWIN_DAYS), &DISPATCH_TWIN_DAYS),
    (stringify!(DISPATCH_TWIN_MIN), &DISPATCH_TWIN_MIN),
    (stringify!(DISPATCH_TWIN_TOP), &DISPATCH_TWIN_TOP),
    (stringify!(DISPATCH_TWIN_CHARS), &DISPATCH_TWIN_CHARS),
    (stringify!(DISPATCH_DETAIL_CHARS), &DISPATCH_DETAIL_CHARS),
    (stringify!(DISPATCH_EXIT_MAX), &DISPATCH_EXIT_MAX),
    (stringify!(DISPATCH_START_WAIT), &DISPATCH_START_WAIT),
    (stringify!(DISPATCH_REAP_GRACE), &DISPATCH_REAP_GRACE),
    (stringify!(DISPATCH_REAP_CONFIRM), &DISPATCH_REAP_CONFIRM),
    (stringify!(DISPATCH_HOST_DEAD), &DISPATCH_HOST_DEAD),
    (stringify!(DISPATCH_ASK_FRESH_H), &DISPATCH_ASK_FRESH_H),
    (stringify!(DISPATCH_PREEMPT_REST), &DISPATCH_PREEMPT_REST),
    (stringify!(DISPATCH_LANE_FLOOR), &DISPATCH_LANE_FLOOR),
];

fn values() -> Vec<(&'static str, String)> {
    EXPORTS
        .iter()
        .map(|(name, value)| (*name, value.to_string()))
        .collect()
}

fn output(name: Option<&str>) -> Result<String, String> {
    let values = values();
    match name {
        Some(name) => values
            .into_iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value)
            .ok_or_else(|| format!("constants: unknown name {name}")),
        None => Ok(values
            .into_iter()
            .map(|(key, value)| format!("{key}\t{value}"))
            .collect::<Vec<_>>()
            .join("\n")),
    }
}

pub(super) const OPS: &Ops = &[("constants", &["--name"], 0, |c| {
    emit(output(c.flag("--name"))?);
    Ok(0)
})];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_export_preserves_string_values_and_refuses_unknown_names() {
        let all = output(None).unwrap();
        assert!(all.lines().all(|line| line.split_once('\t').is_some()));
        assert!(all.contains(&format!("DISPATCH_ROLLUP_TAGS\t{DISPATCH_ROLLUP_TAGS}")));
        assert_eq!(
            output(Some("DISPATCH_ROLLUP_TAGS")).unwrap(),
            DISPATCH_ROLLUP_TAGS
        );
        assert!(output(Some("DISPATCH_UNKNOWN")).is_err());
    }
}
