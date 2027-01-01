//! The Stopped line: what a dispatch hold that has stood too long says. `fleet-dispatch stopped`
//! prints it and the fleet-sessions state document carries it, so it sits under both.

use fleet_base::ere::Ere;
use fleet_base::json::Value;

/// A pass's reason without the notes ahead of its gate (tier-3 and plan counts,
/// a judge that could not judge), the item that waits, the run-out forecast and the parentheses.
pub fn held_short(why: &str) -> String {
    let sed = |re: &str, with: &str, all: bool, t: String| Ere::new(re).substitute(&t, with, all);
    let t = sed(
        r"^(budget: could not judge the new rows[^;]*; )?((tagged [0-9]+ for a plan|could not judge the new rows[^;]*); )+",
        r"\1",
        false,
        why.to_string(),
    );
    let t = sed(
        r",? (queue item [^ ]+|every queue item) waits$",
        "",
        false,
        t,
    );
    let t = sed(
        r", (no item waits on run units or machine pace|[0-9]+ other items? waits? on run units or machine pace)$",
        "",
        false,
        t,
    );
    let t = sed(r", runs out [^,]* at this rate", "", false, t);
    sed(r" \([^)]*\)", "", true, t)
}

/// `held_clears`: what ends the hold, in the words of the gate that holds.
pub fn held_clears(why: &str) -> &'static str {
    let at = |p: &str| why.starts_with(p);
    if at("held") {
        "Clears with kblab hold release dispatch"
    } else if at("no account has room") {
        "Clears when an account is back under its pace"
    } else if at("account usage unreadable") {
        "Clears when claude-acct reads usage again"
    } else if at("cluster") {
        "Clears when fleet-shepherd infra reads the k3s cluster green"
    } else if at("fleet-assess says HOLD") || at("load ") || at("machine pace") {
        "Clears when the machine's load falls"
    } else if at("budget: could not judge") {
        "Clears when dispatch-judge's daily budget resets"
    } else {
        "fleet-dispatch run --dry-run names the gate"
    }
}

/// The Stopped line (or its JSON) for a standing hold (`held`, the
/// `<since> <why>` of held-state) that has stood `min` minutes or more at `now`; None for no hold or a
/// younger one. The line is one of at most 160 characters: the reason is cut at the last clause that
/// fits, and the JSON carries the whole of it.
pub fn stopped(held: Option<&str>, now: i64, min: i64, json: bool) -> Option<String> {
    let held = held?;
    let (since, why) = match held.split_once(char::is_whitespace) {
        Some((s, w)) => (s, w.trim()),
        None => (held, ""),
    };
    let since: i64 = since.parse().ok()?;
    let stood = now - since;
    if stood < min * 60 {
        return None;
    }
    let full = held_short(why);
    let clears = held_clears(&full);
    let head = format!(
        "Dispatch stopped {}: ",
        agent_core::fmt::dur_secs(stood as f64)
    );
    let max =
        (160 - head.chars().count() as i64 - clears.chars().count() as i64 - 3).max(0) as usize;
    let mut why = full.as_str();
    while why.chars().count() > max {
        match [", ", "; "].iter().filter_map(|s| why.rfind(s)).max() {
            Some(i) => why = &why[..i],
            None => break,
        }
    }
    let why: String = why.chars().take(max).collect();
    let line = format!("{head}{why}. {clears}.");
    Some(if json {
        Value::obj(vec![
            ("runner", Value::Str("fleet-dispatch".into())),
            ("since", Value::Num(since as f64)),
            ("line", Value::Str(line)),
            ("why", Value::Str(full)),
            ("clears", Value::Str(clears.into())),
        ])
        .to_json()
    } else {
        line
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json;

    #[test]
    fn held_short_drops_what_the_stopped_line_says_elsewhere() {
        assert_eq!(
            held_short(
                "tagged 3 for a plan; could not judge the new rows (x); no account has room"
            ),
            "no account has room"
        );
        assert_eq!(
            held_short("budget: could not judge the new rows (2); tagged 1 for a plan; rest"),
            "budget: could not judge the new rows; rest"
        );
        assert_eq!(
            held_short("load 9 (limit 8), queue item a-b waits"),
            "load 9"
        );
        assert_eq!(
            held_short("held, 2 other items wait on run units or machine pace"),
            "held"
        );
        assert_eq!(held_short("a, runs out in 3h at this rate, b"), "a, b");
        // a project-scoped hold keeps its projects in the lead (ar-7280)
        for (why, want) in [
            ("cluster for home-config: hc-1 (infra: k3s nodes red, and this is cluster work), no item waits on run units or machine pace", "cluster for home-config: hc-1"),
            ("cluster for game: fix-game (x), 1 other item waits on run units or machine pace", "cluster for game: fix-game"),
        ] {
            assert_eq!(held_short(why), want);
        }
        // NEGATIVE CONTROL: a reason with none of them is as it was
        assert_eq!(held_short("no account has room"), "no account has room");
    }

    #[test]
    fn held_clears_names_the_gate_that_holds() {
        assert_eq!(
            held_clears("held (agent-hold dispatch)"),
            "Clears with kblab hold release dispatch"
        );
        assert_eq!(
            held_clears("load 9"),
            "Clears when the machine's load falls"
        );
        assert_eq!(
            held_clears("budget: could not judge x"),
            "Clears when dispatch-judge's daily budget resets"
        );
        assert_eq!(
            held_clears("other"),
            "fleet-dispatch run --dry-run names the gate"
        );
    }

    #[test]
    fn the_stopped_line_needs_a_hold_that_has_stood_long_enough() {
        let held = "1000 no account has room; main is the closest, 5 points over its weekly pace";
        assert_eq!(stopped(None, 9999, 0, false), None);
        // NEGATIVE CONTROL: a hold under the threshold prints nothing
        assert_eq!(stopped(Some(held), 1000 + 59 * 60, 60, false), None);
        assert_eq!(
            stopped(Some(held), 1000 + 3 * 3600, 60, false).unwrap(),
            "Dispatch stopped 3h00m: no account has room; main is the closest, 5 points over its weekly pace. Clears when an account is back under its pace."
        );
        assert_eq!(stopped(Some("x why"), 9999, 0, false), None);
    }

    #[test]
    fn the_stopped_line_leaves_out_pass_notes_item_causes_and_the_hold_s_own_name() {
        let judged = "could not judge the new rows (stopped at its budget); tagged 1 for a plan; ";
        for (why, want) in [
            ("cluster: hc-7 (infra: k3s nodes red), hc-8 (infra: k3s nodes red), 5 more, every queue item waits",
             "cluster: hc-7, hc-8, 5 more. Clears when fleet-shepherd infra reads the k3s cluster green."),
            ("held (agent-hold dispatch) by dotfiles: human: until the next queue is set up, queue item x waits",
             "held by dotfiles: human: until the next queue is set up. Clears with kblab hold release dispatch."),
            (format!("{judged}no account has room; bnb is the closest, queue item x waits").as_str(),
             "no account has room; bnb is the closest. Clears when an account is back under its pace."),
            ("could not judge the new rows (the retry for 3 left-out row(s) stopped at its budget); no account has room",
             "no account has room. Clears when an account is back under its pace."),
            // a judge budget stop alone is the hold, so it stays and names its reset
            (format!("budget: {judged}no new row to judge").as_str(),
             "budget: could not judge the new rows; no new row to judge. Clears when dispatch-judge's daily budget resets."),
        ] {
            let line = stopped(Some(&format!("1000 {why}")), 1000 + 90 * 60, 60, false).unwrap();
            assert_eq!(line, format!("Dispatch stopped 1h30m: {want}"));
        }
    }

    #[test]
    fn a_long_reason_is_cut_at_the_last_clause_that_fits_and_the_json_keeps_it_whole() {
        let why = format!(
            "no account has room; {}, {}",
            "a".repeat(60),
            "b".repeat(90)
        );
        let held = format!("0 {why}");
        let line = stopped(Some(&held), 3600, 0, false).unwrap();
        assert!(line.chars().count() <= 160, "{line}");
        assert!(line.contains("no account has room; aaaa"), "{line}");
        assert!(!line.contains("bbb"), "{line}");
        let j = json::parse(&stopped(Some(&held), 3600, 0, true).unwrap()).unwrap();
        assert_eq!(j.at("why").as_str(), Some(why.as_str()));
        assert_eq!(j.at("runner").as_str(), Some("fleet-dispatch"));
        assert_eq!(j.at("since").as_f64(), Some(0.0));
        assert_eq!(j.at("line").as_str(), Some(line.as_str()));
        // a single clause too long for the line is cut mid-word
        let one = format!("0 {}", "z".repeat(200));
        assert!(stopped(Some(&one), 3600, 0, false).unwrap().chars().count() <= 160);
    }
}
