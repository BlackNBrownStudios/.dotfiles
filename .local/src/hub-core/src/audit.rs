//! The past tense of the verbs the surfaces audit (`<noun>.<verb>`), over the one audit log writer
//! in `agent_core::audit`, re-exported here so hub, agent-web and kblab keep one path.

pub use agent_core::audit::*;

/// The past tense of a verb the surfaces use (session actions, board verbs), for `<noun>.<verb>`.
/// A hyphenated action name (`outbox-drop`) keeps its head and puts its last word in the past.
pub fn past(verb: &str) -> String {
    match verb {
        "approve-plan" => "plan-approved".into(),
        "park-cancel-ci" => "parked-ci-canceled".into(),
        "spin-down" => "spun-down".into(),
        "spin-up" => "spun-up".into(),
        // A row's owner change (`ptask owner`, the web's `lane` action): `board.lane-moved`, not "laned".
        "lane" => "lane-moved".into(),
        // A `<thing>-run` row's noun is the thing: `sentinel.ran`.
        v if v == "run" || v.ends_with("-run") => "ran".into(),
        v => match v.rsplit_once('-') {
            Some((head, last)) => format!("{head}-{}", past_word(last)),
            None => past_word(v),
        },
    }
}

fn past_word(verb: &str) -> String {
    match verb {
        "done" => "done".into(),
        "stop" | "drop" | "skip" => format!("{verb}ped"),
        "tag" => "tagged".into(),
        "cancel" => "canceled".into(),
        "set" => "set".into(),
        "take" => "taken".into(),
        "hold" => "held".into(),
        v if v.ends_with('e') => format!("{v}d"),
        v if v.ends_with('y') && !v[..v.len() - 1].ends_with(['a', 'e', 'o', 'u']) => {
            format!("{}ied", &v[..v.len() - 1])
        }
        v => format!("{v}ed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_verb_in_use_has_a_past_tense() {
        let cases = [
            ("interrupt", "interrupted"),
            ("park", "parked"),
            ("unpark", "unparked"),
            ("move", "moved"),
            ("stop", "stopped"),
            ("cancel", "canceled"),
            ("approve-plan", "plan-approved"),
            ("add", "added"),
            ("done", "done"),
            ("start", "started"),
            ("drop", "dropped"),
            ("skip", "skipped"),
            ("reload", "reloaded"),
            ("nudge", "nudged"),
            ("promote", "promoted"),
            ("demote", "demoted"),
            ("edit", "edited"),
            ("tag", "tagged"),
            ("set", "set"),
            ("release", "released"),
            ("raise", "raised"),
            ("take", "taken"),
            ("recheck", "rechecked"),
            ("resolve", "resolved"),
            ("sentinel-run", "ran"),
            ("flush", "flushed"),
            ("outbox-drop", "outbox-dropped"),
            ("intake-apply", "intake-applied"),
            ("retry", "retried"),
            ("replay", "replayed"),
            ("intake-propose", "intake-proposed"),
            ("focus-move", "focus-moved"),
        ];
        for (v, p) in cases {
            assert_eq!(past(v), p, "{v}");
        }
        for d in crate::action_table::table() {
            assert!(!past(d.name).contains("eed"), "{}", d.name);
        }
    }
}
