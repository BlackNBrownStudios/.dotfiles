//! A pass's step times (pass.sh's pass_steps_cut and pass_slowest, plan P127): how many passes in
//! a row hit their deadline before any start, and the longest step of this one.

use fleet_base::json::{self, Value};

/// pass_steps_cut: the newest records of PASS_STEPS_LOG, counted back while each is a pass that
/// stopped with nothing started. A log that does not parse whole reads 0, as jq's error did.
pub fn steps_cut(log: &str) -> usize {
    let mut cut = Vec::new();
    for v in json::stream(log) {
        let Ok((v, _)) = v else { return 0 };
        match v {
            Value::Null => {
                cut.push(false);
                continue;
            }
            Value::Obj(_) => {}
            _ => return 0,
        }
        let zero = v.at("started").as_f64() == Some(0.0);
        cut.push(matches!(v.at("stopped"), Value::Bool(true)) && zero);
    }
    cut.iter().rev().take_while(|c| **c).count()
}

/// pass_slowest -> `<step> <N>s`: the longest of PASS_TIMES (`<step> <N>s, ...`) and the step still
/// open when the pass stopped, `open` seconds in; the first of a tie.
pub fn slowest(times: &str, open: i64) -> String {
    let mut steps: Vec<String> = Vec::new();
    if !times.is_empty() {
        let mut rest = times;
        while let Some(i) = step_end(rest) {
            steps.push(rest[..i].to_string());
            rest = &rest[i + 2..];
        }
        steps.push(rest.to_string());
        // the step after the last mark: PASS_TIMES past its last `s, `, its seconds word cut
        let last = times.rfind("s, ").map_or(times, |i| &times[i + 3..]);
        let name = last.rfind(' ').map_or(last, |i| &last[..i]);
        steps.push(format!("the step after {name} {open}s"));
    } else {
        steps.push(format!("the first step {open}s"));
    }
    let secs = |s: &str| lead_num(s.rsplit([' ', '\t']).find(|w| !w.is_empty()).unwrap_or(""));
    let mut best = &steps[0];
    for s in &steps[1..] {
        if secs(s) > secs(best) {
            best = s;
        }
    }
    best.clone()
}

/// The byte index of the first `, ` that follows `<digits>s`, which ends one step.
fn step_end(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    (2..b.len())
        .find(|&i| b[i..].starts_with(b", ") && b[i - 1] == b's' && b[i - 2].is_ascii_digit())
}

/// awk's number of a word: its leading digits, 0 for none.
fn lead_num(w: &str) -> u64 {
    let d: String = w.chars().take_while(char::is_ascii_digit).collect();
    d.parse().unwrap_or(0)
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
    fn slowest_weighs_the_open_step_and_keeps_the_first_of_a_tie() {
        assert_eq!(
            slowest("settle 3s, fill board 40s, queue 40s", 12),
            "fill board 40s"
        );
        assert_eq!(slowest("settle 3s, fill 4s", 90), "the step after fill 90s");
        assert_eq!(slowest("", 7), "the first step 7s");
        // NEGATIVE CONTROL: an open step shorter than the longest does not lead
        assert_eq!(slowest("settle 30s", 2), "settle 30s");
    }
}
