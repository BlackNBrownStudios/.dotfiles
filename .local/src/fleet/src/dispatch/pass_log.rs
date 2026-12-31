//! A pass's step times (pass_lines.rs, stats.rs and hub-core's pass_health read them): how many
//! passes in a row hit their deadline before any start, and the longest step of one.

use crate::json::{self, Value};

/// The newest records of `pass-steps.jsonl`, counted back over the newest line's host while each
/// is a pass that stopped with nothing started (a line older than the `started` field started
/// nothing it recorded); another host's line between two stops ends neither. A log that does not
/// parse whole reads 0, as jq's error did. The one count of stopped passes: the hub's red and
/// fleet-dispatch's page both read it, so they agree.
pub fn steps_cut(log: &str) -> usize {
    let mut passes: Vec<Option<(String, bool)>> = Vec::new();
    for v in json::stream(log) {
        let Ok((v, _)) = v else { return 0 };
        match v {
            Value::Null => {
                passes.push(None);
                continue;
            }
            Value::Obj(_) => {}
            _ => return 0,
        }
        let none = v.at("started").as_f64().unwrap_or(0.0) == 0.0;
        let cut = matches!(v.at("stopped"), Value::Bool(true)) && none;
        passes.push(Some((v.str_at("host").to_string(), cut)));
    }
    let Some(Some((host, _))) = passes.last().cloned() else {
        return 0;
    };
    passes
        .iter()
        .rev()
        .filter(|p| p.as_ref().is_none_or(|(h, _)| *h == host))
        .take_while(|p| matches!(p, Some((_, true))))
        .count()
}

/// One step of a pass: `reap settle-after` and its 483 seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub name: String,
    pub secs: u64,
}

/// The steps of PASS_TIMES, `reap wait 50s, ..., headroom, candidates and hosts 19s`: a step ends
/// at its `<N>s`, so a comma inside a step's name stays in the name.
pub fn steps(times: &str) -> Vec<Step> {
    let (mut out, mut name) = (vec![], String::new());
    for part in times.split(", ") {
        if !name.is_empty() {
            name.push_str(", ");
        }
        name.push_str(part);
        let timed = name.rsplit_once(' ').and_then(|(n, t)| {
            let secs = t.strip_suffix('s')?.parse::<u64>().ok()?;
            Some((n.to_string(), secs))
        });
        if let Some((name_, secs)) = timed {
            out.push(Step { name: name_, secs });
            name.clear();
        }
    }
    out
}

/// The longest step of PASS_TIMES, the first of a tie. A stopped pass passes `open`, the seconds
/// of the step it was in, which counts too, named after the step before it. None for no step.
pub fn slowest(times: &str, open: Option<u64>) -> Option<Step> {
    let mut all = steps(times);
    if let Some(secs) = open {
        let name = all.last().map_or("the first step".into(), |s| {
            format!("the step after {}", s.name)
        });
        all.push(Step { name, secs });
    }
    // max_by_key keeps the last of equals, so reverse first
    all.into_iter().rev().max_by_key(|s| s.secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_cut_counts_back_the_stopped_passes_that_started_nothing() {
        let log = "{\"stopped\":true,\"started\":0}\n{\"stopped\":false,\"started\":0}\n\
                   {\"stopped\":true,\"started\":0}\n{\"stopped\":true,\"started\":0}\n";
        assert_eq!(steps_cut(log), 2);
        assert_eq!(steps_cut("{\"stopped\":true,\"started\":0}\n"), 1);
        // NEGATIVE CONTROL: a pass that started one, an empty log and a torn line each end the count
        assert_eq!(
            steps_cut("{\"stopped\":true,\"started\":0}\n{\"stopped\":true,\"started\":1}\n"),
            0
        );
        assert_eq!(steps_cut(""), 0);
        assert_eq!(steps_cut("{\"stopped\":true,\"started\":0}\n{\"stopp"), 0);
    }

    #[test]
    fn steps_cut_counts_one_hosts_stops_back_and_another_hosts_line_ends_neither() {
        let stop = |h: &str| format!("{{\"host\":\"{h}\",\"stopped\":true,\"started\":0}}\n");
        let log = format!("{}{}{}", stop("a"), stop("b"), stop("a"));
        assert_eq!(steps_cut(&log), 2, "b's stop between a's two ends neither");
        let ended = "{\"host\":\"b\",\"stopped\":false,\"started\":0}\n";
        assert_eq!(steps_cut(&format!("{}{ended}{}", stop("a"), stop("a"))), 2);
        // a line older than the started field started nothing it recorded
        assert_eq!(steps_cut("{\"host\":\"a\",\"stopped\":true}\n"), 1);
        // NEGATIVE CONTROL: the host's own ended pass ends the count
        let a_ended = "{\"host\":\"a\",\"stopped\":false,\"started\":0}\n";
        assert_eq!(
            steps_cut(&format!("{}{a_ended}{}", stop("a"), stop("a"))),
            1
        );
    }

    #[test]
    fn a_step_ends_at_its_seconds_so_a_comma_in_its_name_stays() {
        let s = steps("reap wait 50s, queue (5 started) 140s, headroom, candidates and hosts 19s");
        let names: Vec<_> = s.iter().map(|s| (s.name.as_str(), s.secs)).collect();
        assert_eq!(
            names,
            [
                ("reap wait", 50),
                ("queue (5 started)", 140),
                ("headroom, candidates and hosts", 19)
            ]
        );
        assert_eq!(steps(""), []);
    }

    #[test]
    fn slowest_weighs_the_open_step_and_keeps_the_first_of_a_tie() {
        let said = |t: &str, open| slowest(t, open).map(|s| format!("{} {}s", s.name, s.secs));
        let said = |t: &str, open: Option<u64>| said(t, open).unwrap_or_default();
        assert_eq!(
            said("settle 3s, fill board 40s, queue 40s", Some(12)),
            "fill board 40s"
        );
        assert_eq!(
            said("settle 3s, fill 4s", Some(90)),
            "the step after fill 90s"
        );
        assert_eq!(said("", Some(7)), "the first step 7s");
        // NEGATIVE CONTROL: an open step shorter than the longest does not lead, and a pass that
        // ended has no open step
        assert_eq!(said("settle 30s", Some(2)), "settle 30s");
        assert_eq!(said("settle 3s, fill 4s", None), "fill 4s");
        assert_eq!(slowest("", None), None);
    }
}
