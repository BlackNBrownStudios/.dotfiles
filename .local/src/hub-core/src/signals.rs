//! What NEEDS YOU reads beyond fleet-sessions' state: the
//! janitor's NEEDS YOU lines (today's `infra-cleanup.md`), the runners stopped at their budget
//! today (each runner's activity.log) and the standing holds the human set (`holds`). `join` adds
//! them to the state document beside the live asks (`boards::state`), so Home, `hub needs`, the
//! pager and the briefing read one list. A source that cannot be read is named in the document's
//! `unreadable`, never an empty list. A critical mail is not read here: comms files one human-sheet
//! row for it, and that row is its Needs-you row (`home::needs_the_human`), so closing the row
//! clears the need.

use std::path::PathBuf;

use serde_json::{json, Value};

use crate::session_actions::Runner;

/// Where the sources live, by the variables `agentctl-briefing` resolves.
pub struct Paths {
    /// comms' state dir: `stats-summary.txt` (`BRIEFING_COMMS_DIR`).
    pub comms: PathBuf,
    /// agentctl's runner confs (`AGENTCTL_CONF_DIR`).
    pub confs: PathBuf,
    /// agentctl's state dir, each runner's default inbox.
    pub agentctl: PathBuf,
    /// agent-hold's hold files (`AGENT_HOLD_DIR`).
    pub holds: PathBuf,
}

impl Paths {
    pub fn from_env() -> Paths {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let env = |k: &str| {
            std::env::var_os(k)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        Paths {
            comms: agent_core::paths::home_state_dir("BRIEFING_COMMS_DIR", "notes-comms"),
            confs: env("AGENTCTL_CONF_DIR").unwrap_or_else(|| home.join(".config/agentctl/agents")),
            agentctl: crate::jobs::Paths::from_env().agentctl,
            holds: crate::holds::dir(),
        }
    }
}

/// The janitor's NEEDS YOU items in `infra-cleanup.md`: `- <when> [<who>] NEEDS YOU: <what>`.
/// The section header names NEEDS YOU too, but is no item.
/// One item per subject, the newest pass's: the janitor repeats a line on each pass it persists,
/// with its evidence in parentheses growing each time ("HostSoftLockup x1 (06:20Z)", then "x2 (06:20Z,
/// 06:50Z)"). `key` is the what without its parenthesized groups, whitespace folded; the Needs id is
/// built from it, so a kept item keeps its id across passes.
pub fn janitor(md: &str) -> Vec<Value> {
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<Value> = md
        .lines()
        .rev()
        .filter_map(|l| {
            let rest = l.strip_prefix("- ")?;
            let (when, rest) = rest.split_once(" [")?;
            let (who, rest) = rest.split_once("] NEEDS YOU")?;
            let what = rest.trim_start_matches(':').trim();
            let key = janitor_key(what);
            seen.insert(key.clone())
                .then(|| json!({"when": when.trim(), "who": who, "what": what, "key": key}))
        })
        .collect();
    out.reverse();
    out
}

/// A janitor line's subject: its text without the parenthesized groups that carry a clock time
/// (the evidence, "(HostSoftLockup x2 (06:20Z, 06:50Z), host-only)"), whitespace folded. A group
/// with no time ("(ns-a)") names the subject and stays, so two such lines stay two items. A "(" never
/// closed and an unbalanced ")" stay as text; a key left empty falls back to the folded text.
fn janitor_key(what: &str) -> String {
    let fold = |t: &str| agent_core::lines::one_line(t);
    let mut kept = String::with_capacity(what.len());
    let mut group = String::new();
    let mut depth = 0usize;
    for c in what.chars() {
        match c {
            '(' => {
                depth += 1;
                group.push(c);
            }
            ')' if depth > 0 => {
                depth -= 1;
                group.push(c);
                if depth == 0 {
                    if !has_clock(&group) {
                        kept.push_str(&group);
                    }
                    group.clear();
                }
            }
            _ if depth > 0 => group.push(c),
            _ => kept.push(c),
        }
    }
    kept.push_str(&group);
    let key = fold(&kept);
    if key.is_empty() {
        fold(what)
    } else {
        key
    }
}

/// Whether the text holds a clock time: digits, ":", two digits ("06:20Z", "6:05").
fn has_clock(t: &str) -> bool {
    let b = t.as_bytes();
    (1..b.len().saturating_sub(2)).any(|i| {
        b[i] == b':'
            && b[i - 1].is_ascii_digit()
            && b[i + 1].is_ascii_digit()
            && b[i + 2].is_ascii_digit()
    })
}

/// A runner stopped at its day budget today: the newest outcome line of its activity.log is
/// `outcome=BLOCKED budget: over its daily budget: <detail>` (lib/budget.sh), at or after
/// `day_start`. It waits for a raise or for midnight, so it needs the human whatever its kind.
/// The hourly call cap (`budget: rate: ...`) clears itself within the hour, so it is no stop.
pub fn budget_stop(log: &str, day_start: i64) -> Option<(String, Option<i64>)> {
    let (at, word, text) = log
        .lines()
        .rev()
        .find_map(|l| crate::fleet::activity_parts(l.trim()))?;
    let detail = text
        .strip_prefix("budget:")?
        .trim()
        .strip_prefix("over its daily budget:")?
        .trim();
    (word == "BLOCKED" && at.is_some_and(|t| t >= day_start)).then(|| (detail.to_string(), at))
}

fn unreadable(state: &mut Value, what: &str) {
    match state["unreadable"].as_array_mut() {
        Some(u) => u.push(what.into()),
        None => state["unreadable"] = json!([what]),
    }
}

/// Adds `janitor`, `budget` and `holds` to the state document; a source that cannot be
/// read is named in `unreadable` (`notes`, `agentctl`, `holds`). `holds` is the standing
/// holds `by: human`, oldest first: only the human ends one, so it waits on them (ar-4645). A
/// standing hold an agent set is red on Alerts, where its fix is routed.
pub fn join(state: &mut Value, p: &Paths, r: &dyn Runner, now: i64) {
    let refs = r.run(&["notes", "path", "refs-today"].map(String::from));
    match refs {
        Ok(dir) => {
            let f = PathBuf::from(dir.trim()).join("infra-cleanup.md");
            // No file is a morning the janitor found nothing to say.
            let md = std::fs::read_to_string(f).unwrap_or_default();
            state["janitor"] = Value::Array(janitor(&md));
        }
        Err(_) => {
            state["janitor"] = json!([]);
            unreadable(state, "notes");
        }
    }

    let day_start = crate::text::local_day_start(now);
    let (confs, errors) = crate::fleet::read_confs(&p.confs, &p.agentctl);
    let mut stops = vec![];
    for c in &confs {
        let Ok((log, _)) =
            crate::fleet::tail(&c.inbox.join("activity.log"), crate::fleet::ACTIVITY_TAIL)
        else {
            continue;
        };
        if let Some((detail, at)) = budget_stop(&log, day_start) {
            stops.push(json!({"runner": c.runner, "detail": detail, "at": at}));
        }
    }
    stops.sort_by(|a, b| a["runner"].as_str().cmp(&b["runner"].as_str()));
    state["budget"] = Value::Array(stops);
    if !errors.is_empty() {
        unreadable(state, "agentctl");
    }

    match crate::holds::read(&p.holds) {
        Ok(list) => {
            state["holds"] = crate::holds::standing(list, now)
                .iter()
                .filter(|h| h.human())
                .map(|h| h.json(now))
                .collect();
        }
        Err(_) => {
            state["holds"] = json!([]);
            unreadable(state, "holds");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn janitor_items_are_its_needs_you_lines_and_not_the_header() {
        let md = "# Infra cleanup\n\nNEEDS YOU items below.\n\
                  - Thu 06:30 [janitor] NEEDS YOU: pvc stuck\n\
                  - Thu 06:31 [janitor] cleaned 3 pods\n\
                  - Fri 01:00 [digest] NEEDS YOU node disk 91%\n";
        let j = janitor(md);
        assert_eq!(j.len(), 2);
        assert_eq!(
            j[0],
            json!({"when": "Thu 06:30", "who": "janitor", "what": "pvc stuck", "key": "pvc stuck"})
        );
        assert_eq!(j[1]["what"], "node disk 91%");
        // A line the janitor repeats on a later pass is one item, at its newest time.
        let again = format!("{md}- Fri 02:00 [janitor] NEEDS YOU: pvc stuck\n");
        let j = janitor(&again);
        assert_eq!(j.len(), 2);
        assert_eq!(
            j[1],
            json!({"when": "Fri 02:00", "who": "janitor", "what": "pvc stuck", "key": "pvc stuck"})
        );
    }

    #[test]
    fn a_janitor_line_whose_evidence_grows_is_one_item_per_node() {
        let line = |when: &str, node: &str, ev: &str| {
            format!("- {when} [janitor] NEEDS YOU: node {node} meets quarantine (HostSoftLockup {ev}, host-only) but 2 nodes are already or newly quarantined - not tainted; check the trigger queries\n")
        };
        let md = [
            line("06:20", "deskslim-1", "x1 (06:20Z)"),
            line("06:50", "deskslim-1", "x2 (06:20Z, 06:50Z)"),
            line("07:10", "msi-b550", "x3 (06:50Z, 07:00Z, 07:10Z)"),
            line("10:50", "deskslim-1", "x3 (06:20Z, 06:50Z, 10:50Z)"),
        ]
        .concat();
        let j = janitor(&md);
        // Negative control: two nodes stay two items.
        assert_eq!(j.len(), 2);
        assert_eq!(j[0]["when"], "07:10");
        assert_eq!(j[1]["when"], "10:50");
        // The newest pass's full text is shown; the key drops the evidence.
        assert!(j[1]["what"]
            .as_str()
            .unwrap()
            .contains("x3 (06:20Z, 06:50Z, 10:50Z)"));
        assert_eq!(
            j[1]["key"],
            "node deskslim-1 meets quarantine but 2 nodes are already or newly quarantined - not tainted; check the trigger queries"
        );
        // A group with no clock time names the subject: two namespaces stay two items.
        let ns = "- 06:00 [janitor] NEEDS YOU: pvc stuck (ns-a)\n- 06:10 [janitor] NEEDS YOU: pvc stuck (ns-b)\n";
        assert_eq!(janitor(ns).len(), 2);
        // A stray "(" stays as text and the evidence group is still dropped.
        assert_eq!(
            janitor_key("node x quarantine (HostSoftLockup x1 (06:20Z)) :("),
            "node x quarantine :("
        );
        // A line that is all evidence keeps its folded text, never an empty key.
        assert_eq!(janitor_key("(disk  91% at 06:20Z)"), "(disk 91% at 06:20Z)");
    }

    #[test]
    fn a_budget_stop_counts_only_when_it_is_the_newest_outcome_of_today() {
        let day = crate::fleet::ts("2026-11-06T00:00:00-0800").unwrap();
        let log = "[2026-11-06T03:12:00-0800] outcome=BLOCKED budget: over its daily budget: $10.20 of $10 (BUDGET_DAY_USD)\n";
        assert_eq!(
            budget_stop(log, day),
            Some((
                "$10.20 of $10 (BUDGET_DAY_USD)".into(),
                crate::fleet::ts("2026-11-06T03:12:00-0800")
            ))
        );
        // Raised and ran again: the newest outcome is no stop.
        let raised = format!("{log}[2026-11-06T04:00:00-0800] outcome=WORKED did it\n");
        assert_eq!(budget_stop(&raised, day), None);
        // Yesterday's stop ended at midnight.
        let old = "[2026-11-05T23:00:00-0800] outcome=BLOCKED budget: over its daily budget: $10.20 of $10 (BUDGET_DAY_USD)\n";
        assert_eq!(budget_stop(old, day), None);
        // The hourly cap clears itself: no stop.
        let rate = "[2026-11-06T03:12:00-0800] outcome=BLOCKED budget: rate: 20 calls in the last hour, cap 20 (MAX_CALLS_HOUR)\n";
        assert_eq!(budget_stop(rate, day), None);
        // A gate, not a budget.
        let gate = "[2026-11-06T03:12:00-0800] outcome=BLOCKED gate: held\n";
        assert_eq!(budget_stop(gate, day), None);
        // The detail is the line's own words, not the display cleaning (backticks, #tags).
        let raw = "[2026-11-06T03:12:00-0800] outcome=BLOCKED budget: over its daily budget: $11 of $10 `dream` #lane\n";
        assert_eq!(
            budget_stop(raw, day).map(|(d, _)| d),
            Some("$11 of $10 `dream` #lane".into())
        );
    }

    struct Notes(Result<String, String>);
    impl Runner for Notes {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            assert_eq!(argv.join(" "), "notes path refs-today");
            self.0.clone()
        }
    }

    #[test]
    fn join_reads_each_source_and_names_the_ones_it_could_not() {
        let dir = std::env::temp_dir().join(format!("hub-core-signals-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (comms, confs, agentctl, refs) = (
            dir.join("comms"),
            dir.join("confs"),
            dir.join("agentctl"),
            dir.join("refs"),
        );
        for d in [
            comms.clone(),
            confs.clone(),
            agentctl.join("dream"),
            refs.clone(),
        ] {
            std::fs::create_dir_all(d).unwrap();
        }
        // A surfaced critical mail is no source here: its human-sheet row is its need.
        std::fs::create_dir_all(comms.join("surface")).unwrap();
        std::fs::write(
            comms.join("surface/personal.tsv"),
            "CRITICAL\tpersonal\t2026-11-06\tgoogle\tSecurity alert\tRemove it.\t\n",
        )
        .unwrap();
        std::fs::write(confs.join("dream.conf"), "NAME=dream\nSCHEDULE=03:00\n").unwrap();
        std::fs::write(confs.join("tmp-gc.conf"), "NAME=tmp-gc\n").unwrap();
        let now = crate::fleet::ts("2026-11-06T06:45:00-0800").unwrap();
        std::fs::write(
            agentctl.join("dream/activity.log"),
            "[2026-11-06T03:12:00-0800] outcome=BLOCKED budget: over its daily budget: $10.20 of $10 (BUDGET_DAY_USD)\n",
        )
        .unwrap();
        std::fs::write(
            refs.join("infra-cleanup.md"),
            "- Fri 06:30 [janitor] NEEDS YOU: pvc stuck\n",
        )
        .unwrap();
        let holds = dir.join("holds");
        std::fs::create_dir_all(&holds).unwrap();
        let since = |days: i64| {
            chrono::DateTime::from_timestamp(now - days * 86400, 0)
                .unwrap()
                .format("%Y-%m-%dT%H:%M:%S%z")
                .to_string()
        };
        let put = |name: &str, kind: &str, by: &str, days: i64| {
            let text = format!(
                "kind: {kind}\nsince: {}\nby: {by}\nreason: why {name}\n",
                since(days)
            );
            std::fs::write(holds.join(name), text).unwrap();
        };
        put("critical", "resource", "human", 8);
        // Negative controls: an agent's standing hold is Alerts' alone, and a fresh one stands not yet.
        put("row-x-1", "resource", "fleet-dispatch", 3);
        put("fresh", "resource", "human", 0);
        let p = Paths {
            comms: comms.clone(),
            confs,
            agentctl,
            holds,
        };
        let mut s = json!({"unreadable": []});
        join(&mut s, &p, &Notes(Ok(format!("{}\n", refs.display()))), now);
        assert!(s.get("mail").is_none(), "{s}");
        assert_eq!(s["janitor"][0]["what"], "pvc stuck");
        assert_eq!(s["budget"].as_array().unwrap().len(), 1);
        assert_eq!(s["budget"][0]["runner"], "dream");
        assert_eq!(s["holds"].as_array().unwrap().len(), 1, "{}", s["holds"]);
        assert_eq!(s["holds"][0]["resource"], "critical");
        assert_eq!(s["holds"][0]["held"], "held 8d by human");
        assert_eq!(s["unreadable"], json!([]));

        // A missing surface dir is no unreadable source either: nothing reads it.
        std::fs::remove_dir_all(comms.join("surface")).unwrap();
        let mut s = json!({"unreadable": []});
        join(&mut s, &p, &Notes(Err("notes: not found".into())), now);
        assert_eq!(s["janitor"], json!([]));
        assert_eq!(s["unreadable"], json!(["notes"]));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
