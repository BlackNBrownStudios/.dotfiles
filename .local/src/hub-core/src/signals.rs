//! What NEEDS YOU reads beyond fleet-sessions' state: the
//! janitor's live NEEDS YOU posts (its ntfy topic), the runners stopped at their budget
//! today (each runner's activity.log), the standing holds the human set (`holds`) and the asks that
//! hold an idle epic (`fleet-bench sample`'s file). `join` adds them to the state document beside the live asks (`boards::state`), so Home, `hub needs`, the
//! pager and the briefing read one list. A source that cannot be read is named in the document's
//! `unreadable`, never an empty list. A critical mail is not read here: comms files one human-sheet
//! row for it, and that row is its Needs-you row (`home::needs_the_human`), so closing the row
//! clears the need.

use std::path::PathBuf;

use serde_json::{json, Value};

use crate::session_actions::Runner;

/// Where the sources live, by the variables `agentctl-briefing` resolves.
pub struct Paths {
    /// comms' state dir: `stats-summary.txt`.
    pub comms: PathBuf,
    /// agentctl's runner confs (`AGENTCTL_CONF_DIR`).
    pub confs: PathBuf,
    /// agentctl's state dir, each runner's default inbox.
    pub agentctl: PathBuf,
    /// agent-hold's hold files (`AGENT_HOLD_DIR`).
    pub holds: PathBuf,
    /// The asks that hold an idle epic, as `fleet-bench sample` left them.
    pub epic_idle: PathBuf,
    /// The janitor's ntfy topic as a JSON stream (`CC_JANITOR_TOPIC_URL`, `prom::config`), the
    /// same topic `agentctl-infra-digest` drains into the daily note.
    pub janitor_topic: Option<String>,
}

impl Paths {
    pub fn from_env() -> Paths {
        let home = agent_core::paths::home_or_empty();
        let env = |k: &str| {
            std::env::var_os(k)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        Paths {
            comms: agent_core::paths::home_state("notes-comms"),
            confs: env("AGENTCTL_CONF_DIR").unwrap_or_else(|| home.join(".config/agentctl/agents")),
            agentctl: crate::jobs::Paths::from_env().agentctl,
            holds: crate::holds::dir(),
            epic_idle: agent_core::store::epic_idle_file(),
            janitor_topic: crate::prom::config("CC_JANITOR_TOPIC_URL"),
        }
    }
}

/// How long a janitor NEEDS YOU stays live after its newest post: two passes of the
/// cluster-janitor CronJob (`*/15`, home-config `apps/cluster-janitor/cronjob.yaml`). The janitor
/// reposts a NEEDS YOU on every pass its fault persists, so one not posted for two passes has
/// cleared. measured: the gap between reposts of one line, p99 815s, max 815s (120 gaps over 48h
/// of the topic, 2026-12-16). The daily-note digest drains twice a day, so it is no live source:
/// on 2026-12-15 it kept five cleared pods on Home 17h.
pub const JANITOR_LIVE_SECS: i64 = 2 * 15 * 60; // mechanism: follows the janitor schedule, no operator choice

/// The janitor's live NEEDS YOU items from its ntfy topic's JSON stream (one message object per
/// line): `NEEDS YOU: <what>` posts no older than `JANITOR_LIVE_SECS` at `now`. One item per
/// subject, the newest post's: the janitor repeats a line on each pass it persists, with its
/// evidence in parentheses growing each time ("HostSoftLockup x1 (06:20Z)", then "x2 (06:20Z,
/// 06:50Z)"). `key` is the what without its parenthesized groups, whitespace folded; the Needs
/// id is built from it, so a kept item keeps its id across passes. Oldest first.
pub fn janitor(stream: &str, now: i64) -> Vec<Value> {
    let mut newest: std::collections::HashMap<String, Value> = Default::default();
    for m in stream
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
    {
        let (Some(at), Some(msg)) = (m["time"].as_i64(), m["message"].as_str()) else {
            continue;
        };
        let Some(rest) = msg.strip_prefix("NEEDS YOU") else {
            continue;
        };
        if m["event"] != "message" || now - at > JANITOR_LIVE_SECS {
            continue;
        }
        let what = rest.trim_start_matches(':').trim();
        let key = janitor_key(what);
        if newest
            .get(&key)
            .is_some_and(|o| o["at"].as_i64() >= Some(at))
        {
            continue;
        }
        let item = json!({"when": clock(at), "at": at, "who": m["title"].as_str().unwrap_or("?"),
                          "what": what, "key": key});
        newest.insert(key, item);
    }
    let mut out: Vec<Value> = newest.into_values().collect();
    out.sort_by_key(|j| (j["at"].as_i64(), j["key"].as_str().map(String::from)));
    out
}

/// A post's local day and clock, as the digest writes it ("Mon 15:16").
fn clock(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%a %H:%M")
                .to_string()
        })
        .unwrap_or_default()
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
/// `outcome=BLOCKED budget: over its daily budget: <detail>` (budget.rs), at or after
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

/// The cap on the ntfy poll, which runs on the Home read (agent-web's cached `HomeParts`, the
/// TUI's build): a slow ntfy costs a render this long, then reads as unreadable, never all clear.
/// measured: p99 39 ms, max 45 ms over 60 polls of the topic (2026-12-16).
const NTFY_TIMEOUT_SECS: &str = "2";

/// How old the idle epics file may be before its asks read as unreadable: six `fleet-bench sample`
/// passes (`SCHEDULE='*:0/10'`), so a slow pass or a late store sync is not a fault and a stopped
/// sampler is.
const EPIC_IDLE_STALE_SECS: i64 = 6 * 10 * 60; // mechanism: follows the sampler's schedule, no operator choice

/// The `{ask, epic, idle_h}` rows of the idle epics file, None when it is missing, unparsed or stale.
fn epic_holds(file: &std::path::Path, now: i64) -> Option<Value> {
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    let fresh = now - doc["at"].as_i64()? <= EPIC_IDLE_STALE_SECS;
    (fresh && doc["holds"].is_array()).then(|| doc["holds"].take())
}

/// Adds `janitor`, `budget`, `holds` and `epic_holds` to the state document; a source that cannot be
/// read is named in `unreadable` (`ntfy`, `agentctl`, `holds`, `epic-idle`). `holds` is the standing
/// holds `by: human`, oldest first: only the human ends one, so it waits on them. A
/// standing hold an agent set is red on Alerts, where its fix is routed.
pub fn join(state: &mut Value, p: &Paths, r: &dyn Runner, now: i64) {
    // ntfy keeps 48h; the window asks only what can still be live.
    let poll = p
        .janitor_topic
        .as_deref()
        .map(|u| format!("{u}?poll=1&since={JANITOR_LIVE_SECS}s"));
    let read =
        poll.map(|url| r.run(&["curl", "-fsS", "-m", NTFY_TIMEOUT_SECS, &url].map(String::from)));
    match read {
        Some(Ok(stream)) => state["janitor"] = Value::Array(janitor(&stream, now)),
        // No topic set, or ntfy did not answer: never an empty list that reads as all clear.
        _ => {
            state["janitor"] = json!([]);
            unreadable(state, "ntfy");
        }
    }

    let day_start = crate::text::local_day_start(now);
    let (confs, errors) = crate::fleet::read_confs(&p.confs, &p.agentctl, &crate::fleet::layer());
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

    state["epic_holds"] = epic_holds(&p.epic_idle, now).unwrap_or_else(|| {
        unreadable(state, "epic-idle");
        json!([])
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One ntfy JSON line: a janitor post `ago` seconds before `NOW`.
    fn post(ago: i64, title: &str, msg: &str) -> String {
        format!(
            "{}\n",
            json!({"id": format!("m{ago}"), "time": NOW - ago, "event": "message",
                   "topic": "homelab-janitor", "title": title, "message": msg})
        )
    }
    const NOW: i64 = 1_797_400_000;

    #[test]
    fn janitor_items_are_its_live_needs_you_posts() {
        let stream = [
            "{\"id\":\"o\",\"time\":1797399990,\"event\":\"open\",\"topic\":\"homelab-janitor\"}\n"
                .to_string(),
            post(600, "cluster-janitor", "NEEDS YOU: pvc stuck"),
            post(590, "cluster-janitor", "cleaned 3 pods"),
            post(60, "digest", "NEEDS YOU node disk 91%"),
        ]
        .concat();
        let j = janitor(&stream, NOW);
        assert_eq!(j.len(), 2, "{j:?}");
        assert_eq!(j[0]["who"], "cluster-janitor");
        assert_eq!(j[0]["what"], "pvc stuck");
        assert_eq!(j[0]["key"], "pvc stuck");
        assert_eq!(j[0]["at"], NOW - 600);
        assert_eq!(j[1]["what"], "node disk 91%");
        // A line the janitor repeats on a later pass is one item, at its newest time.
        let again = format!(
            "{stream}{}",
            post(30, "cluster-janitor", "NEEDS YOU: pvc stuck")
        );
        let j = janitor(&again, NOW);
        assert_eq!(j.len(), 2);
        assert_eq!(j[1]["what"], "pvc stuck");
        assert_eq!(j[1]["at"], NOW - 30);
    }

    #[test]
    fn a_janitor_post_not_repeated_for_two_passes_has_cleared() {
        // The 2026-12-15 case: the pods recovered, the janitor stopped posting, the line stayed.
        let last = post(
            JANITOR_LIVE_SECS + 1,
            "cluster-janitor",
            "NEEDS YOU: pod x stuck Terminating",
        );
        assert_eq!(janitor(&last, NOW), Vec::<Value>::new());
        // Negative control: a post inside the window is still live.
        let live = post(
            JANITOR_LIVE_SECS - 1,
            "cluster-janitor",
            "NEEDS YOU: pod x stuck Terminating",
        );
        assert_eq!(janitor(&live, NOW).len(), 1);
        // A post with no title still shows who is unknown, not an empty field.
        assert_eq!(
            janitor(
                "{\"time\":1797399999,\"event\":\"message\",\"message\":\"NEEDS YOU: x\"}\n",
                NOW
            )[0]["who"],
            "?"
        );
    }

    #[test]
    fn a_janitor_line_whose_evidence_grows_is_one_item_per_node() {
        let line = |ago: i64, node: &str, ev: &str| {
            post(ago, "janitor", &format!("NEEDS YOU: node {node} meets quarantine (HostSoftLockup {ev}, host-only) but 2 nodes are already or newly quarantined - not tainted; check the trigger queries"))
        };
        let stream = [
            line(1500, "deskslim-1", "x1 (06:20Z)"),
            line(1200, "deskslim-1", "x2 (06:20Z, 06:50Z)"),
            line(900, "msi-b550", "x3 (06:50Z, 07:00Z, 07:10Z)"),
            line(300, "deskslim-1", "x3 (06:20Z, 06:50Z, 10:50Z)"),
        ]
        .concat();
        let j = janitor(&stream, NOW);
        // Negative control: two nodes stay two items.
        assert_eq!(j.len(), 2);
        assert_eq!(j[0]["at"], NOW - 900);
        assert_eq!(j[1]["at"], NOW - 300);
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
        let ns = [
            post(60, "janitor", "NEEDS YOU: pvc stuck (ns-a)"),
            post(50, "janitor", "NEEDS YOU: pvc stuck (ns-b)"),
        ]
        .concat();
        assert_eq!(janitor(&ns, NOW).len(), 2);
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

    struct Ntfy(Result<String, String>);
    impl Runner for Ntfy {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            assert_eq!(
                argv.join(" "),
                format!("curl -fsS -m 2 http://ntfy.test/janitor/json?poll=1&since={JANITOR_LIVE_SECS}s")
            );
            self.0.clone()
        }
    }

    /// A stale, unparsed or missing idle epics file is no answer (`join` names it unreadable),
    /// never an empty list.
    #[test]
    fn the_idle_epics_file_answers_only_while_it_is_fresh_and_whole() {
        let dir = agent_core::scratch::Scratch::new("signals-epic-idle");
        let f = dir.join("epic-idle.json");
        let now = 1_000_000;
        let holds = json!([{"ask": "a2", "epic": "e1", "idle_h": 30}]);
        let read_at = |at: i64| {
            std::fs::write(&f, json!({"at": at, "holds": holds}).to_string()).unwrap();
            epic_holds(&f, now)
        };
        assert_eq!(read_at(now - EPIC_IDLE_STALE_SECS), Some(holds.clone()));
        assert_eq!(read_at(now - EPIC_IDLE_STALE_SECS - 1), None);
        std::fs::write(&f, "{\"at\":").unwrap();
        assert_eq!(epic_holds(&f, now), None);
        std::fs::remove_file(&f).unwrap();
        assert_eq!(epic_holds(&f, now), None);
    }

    /// A hold dir under `dir` with one standing hold of the human's, and two that are not theirs to end.
    fn put_holds(dir: &std::path::Path, now: i64) -> PathBuf {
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
        holds
    }

    #[test]
    fn join_reads_each_source_and_names_the_ones_it_could_not() {
        let dir = std::env::temp_dir().join(format!("hub-core-signals-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (comms, confs, agentctl) = (dir.join("comms"), dir.join("confs"), dir.join("agentctl"));
        for d in [comms.clone(), confs.clone(), agentctl.join("dream")] {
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
        let posted = json!({"time": now - 60, "event": "message", "title": "cluster-janitor",
                            "message": "NEEDS YOU: pvc stuck"});
        let holds = put_holds(&dir, now);
        let p = Paths {
            comms: comms.clone(),
            confs,
            agentctl,
            holds,
            epic_idle: dir.join("epic-idle.json"),
            janitor_topic: Some("http://ntfy.test/janitor/json".into()),
        };
        let idle = json!({"at": now, "holds": [{"ask": "a2"}]}).to_string();
        std::fs::write(&p.epic_idle, idle).unwrap();
        let mut s = json!({"unreadable": []});
        join(&mut s, &p, &Ntfy(Ok(format!("{posted}\n"))), now);
        assert!(s.get("mail").is_none(), "{s}");
        assert_eq!(s["janitor"][0]["what"], "pvc stuck");
        assert_eq!(s["budget"].as_array().unwrap().len(), 1);
        assert_eq!(s["budget"][0]["runner"], "dream");
        assert_eq!(s["holds"].as_array().unwrap().len(), 1, "{}", s["holds"]);
        assert_eq!(s["holds"][0]["resource"], "critical");
        assert_eq!(s["holds"][0]["held"], "held 8d by human");
        assert_eq!(s["epic_holds"][0]["ask"], "a2");
        assert_eq!(s["unreadable"], json!([]));

        // A missing surface dir is no unreadable source either: nothing reads it.
        std::fs::remove_dir_all(comms.join("surface")).unwrap();
        let mut s = json!({"unreadable": []});
        join(&mut s, &p, &Ntfy(Err("curl: (6) no host".into())), now);
        assert_eq!(s["janitor"], json!([]));
        assert_eq!(s["unreadable"], json!(["ntfy"]));
        // No topic configured reads as unreadable too, never as all clear.
        let unset = Paths {
            janitor_topic: None,
            ..p
        };
        let mut s = json!({"unreadable": []});
        join(&mut s, &unset, &Ntfy(Ok(String::new())), now);
        assert_eq!(s["unreadable"], json!(["ntfy"]));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
