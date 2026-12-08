//! The dispatch picture on Flow's dispatch link ("Dispatch now"): the last pass (time, outcome,
//! reason), each limit the pass judges with the binding one marked, the queue's runnable, gated and
//! waiting-on-ask counts, and the projects dispatch leaves off or takes last. Nothing here runs
//! `fleet-dispatch`: the pass is the tail of `passes.jsonl` and `activity.log`, the limits are the
//! last pass's `headroom.json` (the one `capacity` already reads and agent-web caches), the counts
//! are the Queue read the rail shares (`Queue::queued_counts`), and the projects are the rows of
//! the dispatch switch table. Every figure is counted; a source that could not be read says so in
//! its own `*_error`, never as a zero (dashboards rule 6).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use chrono::DateTime;
use serde::Serialize;
use serde_json::Value;

use crate::display::Shown;
use crate::queue::{Queue, State, Wait};
use crate::settings_page::ProjectRow;

/// How much of the end of a log is read: a pass writes a line or two, so the last pass is in the
/// last few kilobytes however long the log has grown.
const TAIL_BYTES: u64 = 64 * 1024; // mechanism: a read bound, no operator choice; a pass is a line or two

/// A pass's `activity.log` line may be stamped this many seconds after its `passes.jsonl` line
/// (both are written when the pass settles).
const SAME_PASS_SECS: i64 = 5; // mechanism: the gap between two writes of one pass, no operator choice

/// The last pass: `outcome` (WORKED, NOOP, BLOCKED, ...), what it gave as its `reason` (the log's
/// words), the gate it stopped at and how many items it started.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LastPass {
    /// When it settled, as `passes.jsonl` stamps it.
    pub at: String,
    pub epoch: Option<i64>,
    pub outcome: String,
    pub reason: String,
    pub gate: String,
    pub started: u64,
}

/// One limit the pass judges. `now` and `cap` are its words (`6`, `6`; `12`, `12.6`), `room` what
/// is left under it when it has one, and `binding` marks the limit that held the last pass.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Limit {
    pub key: String,
    pub label: String,
    pub now: String,
    pub cap: String,
    pub room: Option<String>,
    pub binding: bool,
    pub note: Shown,
}

/// The queue counted once, as the rail counts it: items ready to start, items a gate holds, and
/// items waiting on the human's answer to an ask. `ready` and `held` are None from an agent-queue
/// older than the stats field, so the page says `-`, never zero.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Counts {
    pub ready: Option<u64>,
    pub held: Option<u64>,
    pub asks: usize,
}

/// A project dispatch does not take now: `off` starts none of its rows, `backfill` only once no
/// other board has one. `open` is its open row count.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Waiting {
    pub project: String,
    pub dispatch: String,
    pub open: u32,
}

/// What the block draws. Each source's error is its own, so one failed read leaves the rest.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct DispatchNow {
    pub last_pass: Option<LastPass>,
    pub pass_error: Option<String>,
    /// What held the last pass's starts, in the pass's words; None when nothing did.
    pub held: Option<String>,
    pub limits: Vec<Limit>,
    pub limits_error: Option<String>,
    pub counts: Option<Counts>,
    pub counts_error: Option<String>,
    pub waiting: Vec<Waiting>,
    pub waiting_error: Option<String>,
}

/// The directory `fleet-dispatch` keeps `passes.jsonl` and `activity.log` in.
pub fn state_dir() -> PathBuf {
    agent_core::paths::home_state_dir("AGENTCTL_STATE_DIR", "agentctl").join("fleet-dispatch")
}

/// The last `TAIL_BYTES` of a file as text, from the start of its first whole line.
fn tail(path: &Path) -> Result<String, String> {
    let mut f = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let from = len.saturating_sub(TAIL_BYTES);
    f.seek(SeekFrom::Start(from)).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Ok(if from > 0 {
        text.split_once('\n')
            .map_or(String::new(), |(_, r)| r.to_string())
    } else {
        text
    })
}

fn epoch(stamp: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(stamp)
        .ok()
        .map(|t| t.timestamp())
}

/// The newest `[<stamp>] outcome=<WORD> <reason>` line of `activity.log`: (epoch, outcome, reason).
fn last_outcome(log: &str) -> Option<(i64, String, String)> {
    log.lines().rev().find_map(|l| {
        let (stamp, rest) = l.strip_prefix('[')?.split_once("] outcome=")?;
        let (word, why) = rest.split_once(' ').unwrap_or((rest, ""));
        Some((epoch(stamp)?, word.to_string(), why.trim().to_string()))
    })
}

/// The last pass from the tails of `passes.jsonl` (its outcome, gate and starts) and
/// `activity.log` (its reason: the log's newest outcome line, when it is the same pass's).
pub fn last_pass(passes: &str, log: &str) -> Option<LastPass> {
    let v: Value = passes
        .lines()
        .rev()
        .find_map(|l| serde_json::from_str::<Value>(l).ok())?;
    let at = v["ts"].as_str().unwrap_or_default().to_string();
    let at_epoch = epoch(&at);
    let outcome = v["outcome"].as_str().unwrap_or_default().to_string();
    let reason = last_outcome(log)
        .filter(|(e, o, _)| {
            *o == outcome && at_epoch.is_some_and(|a| (e - a).abs() <= SAME_PASS_SECS)
        })
        .map(|(_, _, why)| why)
        .unwrap_or_default();
    Some(LastPass {
        at,
        epoch: at_epoch,
        outcome,
        reason,
        gate: v["gate"].as_str().unwrap_or_default().to_string(),
        started: v["started"].as_u64().unwrap_or(0),
    })
}

/// The last pass read from `dir` (`state_dir`), or why it could not be.
pub fn read_pass(dir: &Path) -> Result<Option<LastPass>, String> {
    let passes = match tail(&dir.join("passes.jsonl")) {
        Ok(t) => t,
        Err(_) if !dir.join("passes.jsonl").exists() => return Ok(None),
        Err(e) => return Err(e),
    };
    // A log that cannot be read leaves the reason empty: the pass line stands on its own.
    let log = tail(&dir.join("activity.log")).unwrap_or_default();
    Ok(last_pass(&passes, &log))
}

/// A figure as words: whole numbers bare, others to at most two decimals (so a load just over its
/// cap never reads as equal to it), null as `?`.
fn num(v: &Value) -> String {
    match v.as_f64() {
        Some(f) => format!("{f:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string(),
        None => "?".into(),
    }
}

/// Which limit held the pass, from the words `fleet-dispatch headroom` gives `held` and its
/// `held_kind`: `pace`, `units`, `load`, or `gate` for any other hold (an account, fleet-assess,
/// an unreadable fleet state). None when nothing held it.
fn binding_of(h: &Value) -> Option<&'static str> {
    let held = h["held"].as_str().filter(|s| !s.is_empty())?;
    match h["held_kind"].as_str() {
        None => None,
        Some("slots") if held.starts_with("pace target") => Some("pace"),
        Some("slots") => Some("units"),
        Some("load") => Some("load"),
        Some(_) => Some("gate"),
    }
}

fn row(
    key: &str,
    label: &str,
    now: String,
    cap: String,
    room: Option<String>,
    note: &str,
) -> Limit {
    Limit {
        key: key.into(),
        label: label.into(),
        now,
        cap,
        room,
        binding: false,
        note: Shown::note(note),
    }
}

/// The red floor as `fleet-dispatch headroom` words it: the floor plus the tripped watches, and
/// no floor at all while the floor is 0.
fn red_cap(h: &Value) -> i64 {
    match h["red_floor"].as_i64().unwrap_or(0) {
        0 => 0,
        floor => floor + h["red_watch"].as_i64().unwrap_or(0),
    }
}

/// The limits every pass judges.
fn fixed_limits(h: &Value) -> Vec<Limit> {
    vec![
        row(
            "pace",
            "Pace",
            format!("{} live", num(&h["total_live"])),
            format!(
                "{} ({} target)",
                num(&h["target"]),
                h["target_when"].as_str().unwrap_or("?")
            ),
            None,
            "live Claude sessions against the target",
        ),
        row(
            "units",
            "Run units",
            num(&h["live_runs"]),
            num(&h["units_max"]),
            h["slots_free"].as_i64().map(|n| n.to_string()),
            "heavy 2, light 1",
        ),
        row(
            "load",
            "Load",
            num(&h["load"]),
            num(&h["load_cap"]),
            h["load_room"].as_f64().map(|_| num(&h["load_room"])),
            "the pace reads the lower of the 1-minute load and the busy cores",
        ),
        row(
            "floor",
            "Run floor",
            num(&h["floor_live"]),
            num(&h["run_floor"]),
            None,
            "under it a start passes the weekly pace",
        ),
        row(
            "red",
            "Red floor",
            num(&h["red_live"]),
            red_cap(h).to_string(),
            None,
            "under it a red passes the pace, load and fleet-assess",
        ),
    ]
}

/// The per-pass cap, when the conf sets one (0 is none).
fn per_pass_limit(h: &Value) -> Option<Limit> {
    let cap = h["per_pass"].as_i64().filter(|n| *n > 0)?;
    // headroom works out what could start only while nothing holds the pass.
    let held = h["held"].as_str().is_some_and(|s| !s.is_empty());
    let now = if held {
        "-".to_string()
    } else {
        num(&h["could_start"])
    };
    let mut l = row(
        "per_pass",
        "Per pass",
        now,
        cap.to_string(),
        None,
        "starts one pass may take",
    );
    l.binding = h["per_pass_limited"] == true;
    Some(l)
}

/// One row per project the share cap counts.
fn share_limits(h: &Value) -> Vec<Limit> {
    let Some(projects) = h["project_share"]["projects"].as_object() else {
        return Vec::new();
    };
    let hours = num(&h["project_share"]["hours"]);
    let total = num(&h["project_share"]["total"]);
    let mut names: Vec<_> = projects.keys().collect();
    names.sort();
    names
        .into_iter()
        .map(|name| {
            let p = &projects[name];
            let mut l = row(
                "share",
                &format!("Share: {name}"),
                format!("{} of {total}", num(&p["n"])),
                format!("{}%", num(&p["cap"])),
                None,
                &format!("items started in {hours}h"),
            );
            l.binding = p["full"] == true;
            l
        })
        .collect()
}

/// Every limit the last pass judged, from its `headroom.json`, the one that held it marked. A hold
/// that is no limit (an account, fleet-assess) is a row of its own.
pub fn limits(h: &Value) -> Vec<Limit> {
    let bound = binding_of(h);
    let mut out = fixed_limits(h);
    for l in &mut out {
        l.binding = bound == Some(l.key.as_str());
    }
    out.extend(per_pass_limit(h));
    out.extend(share_limits(h));
    if bound == Some("gate") {
        let mut l = row(
            "gate",
            "Gate",
            h["held"].as_str().unwrap_or_default().into(),
            String::new(),
            None,
            "",
        );
        l.binding = true;
        out.push(l);
    }
    out
}

/// The queue counted: ready, gated and waiting on an ask.
pub fn counts(q: &Queue) -> Counts {
    let queued = q.queued_counts();
    Counts {
        ready: queued.ready,
        held: queued.held,
        asks: q
            .items
            .iter()
            .filter(|i| i.state == State::Waiting && i.waits_on() == Some(Wait::Ask))
            .count(),
    }
}

/// The projects dispatch does not take now, the most open rows first.
pub fn waiting(rows: &[ProjectRow]) -> Vec<Waiting> {
    let mut out: Vec<Waiting> = rows
        .iter()
        .filter(|r| r.dispatch != "on")
        .map(|r| Waiting {
            project: r.label(),
            dispatch: r.dispatch.to_string(),
            open: r.open,
        })
        .collect();
    out.sort_by(|a, b| b.open.cmp(&a.open).then_with(|| a.project.cmp(&b.project)));
    out
}

/// The block from what was read; each source that failed is its own error.
pub fn build(
    pass: Result<Option<LastPass>, String>,
    headroom: Result<&Value, String>,
    queue: Result<&Queue, String>,
    projects: Result<&[ProjectRow], String>,
) -> DispatchNow {
    let mut out = DispatchNow::default();
    match projects {
        Ok(rows) => out.waiting = waiting(rows),
        Err(e) => out.waiting_error = Some(e),
    }
    match pass {
        Ok(p) => out.last_pass = p,
        Err(e) => out.pass_error = Some(e),
    }
    match headroom {
        Ok(h) => {
            out.limits = limits(h);
            out.held = h["held"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from);
        }
        Err(e) => out.limits_error = Some(e),
    }
    match queue {
        Ok(q) => out.counts = Some(counts(q)),
        Err(e) => out.counts_error = Some(e),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn headroom(held: Value, kind: Value) -> Value {
        json!({"total_live":28,"target":50,"target_when":"away","live_runs":6,"units_max":6,"slots_free":0,
            "load":12.0,"load_cap":12.6,"load_room":0.6,"floor_live":45,"run_floor":50,"red_live":0,"red_floor":2,
            "red_watch":0,"per_pass":0,"could_start":0,"per_pass_limited":false,
            "project_share":{"total":738,"hours":24,"projects":{"home-config":{"cap":30,"n":91,"full":false}}},
            "held":held,"held_kind":kind})
    }

    #[test]
    fn the_run_units_bind_when_the_pass_says_every_one_is_used() {
        let l = limits(&headroom(
            json!("run units: every one of the 6 is used"),
            json!("slots"),
        ));
        let bound: Vec<_> = l
            .iter()
            .filter(|l| l.binding)
            .map(|l| l.key.as_str())
            .collect();
        assert_eq!(bound, ["units"]);
        let units = l.iter().find(|l| l.key == "units").unwrap();
        assert_eq!(
            (
                units.now.as_str(),
                units.cap.as_str(),
                units.room.as_deref()
            ),
            ("6", "6", Some("0"))
        );
    }

    #[test]
    fn the_pace_target_and_the_load_bind_apart() {
        let pace = limits(&headroom(
            json!("pace target: 50 live sessions, the away target is 50"),
            json!("slots"),
        ));
        assert_eq!(
            pace.iter()
                .filter(|l| l.binding)
                .map(|l| l.key.as_str())
                .collect::<Vec<_>>(),
            ["pace"]
        );
        let load = limits(&headroom(
            json!("load 19.4 over the 12.6 cap"),
            json!("load"),
        ));
        assert_eq!(
            load.iter()
                .filter(|l| l.binding)
                .map(|l| l.key.as_str())
                .collect::<Vec<_>>(),
            ["load"]
        );
        assert_eq!(load.iter().find(|l| l.key == "load").unwrap().now, "12");
    }

    #[test]
    fn a_hold_that_is_no_limit_is_a_gate_row_and_nothing_held_binds_none() {
        let gate = limits(&headroom(
            json!("account claude: weekly pace"),
            json!("account"),
        ));
        let g = gate.iter().find(|l| l.binding).unwrap();
        assert_eq!(
            (g.key.as_str(), g.now.as_str()),
            ("gate", "account claude: weekly pace")
        );
        let free = limits(&headroom(Value::Null, Value::Null));
        assert!(free.iter().all(|l| !l.binding), "no hold, no binding limit");
        let empty = limits(&headroom(json!("nothing runnable"), Value::Null));
        assert!(
            empty.iter().all(|l| !l.binding),
            "an empty queue is no limit"
        );
    }

    #[test]
    fn a_full_share_and_a_capped_pass_are_marked_without_a_hold() {
        let mut h = headroom(Value::Null, Value::Null);
        h["project_share"]["projects"]["home-config"]["full"] = json!(true);
        h["per_pass"] = json!(3);
        h["per_pass_limited"] = json!(true);
        h["could_start"] = json!(5);
        let l = limits(&h);
        let bound: Vec<_> = l
            .iter()
            .filter(|l| l.binding)
            .map(|l| l.key.as_str())
            .collect();
        assert_eq!(bound, ["per_pass", "share"]);
    }

    #[test]
    fn the_pass_is_the_last_line_and_takes_the_log_reason_of_the_same_pass() {
        let passes = concat!(
            r#"{"ts":"2026-12-05T12:07:20-08:00","outcome":"WORKED","gate":"","started":1,"floor":false}"#,
            "\n",
            r#"{"ts":"2026-12-05T12:09:00-08:00","outcome":"NOOP","gate":"load","started":0,"floor":false}"#,
            "\n",
        );
        let log = concat!(
            "[2026-12-05T12:07:20-08:00] outcome=WORKED started queue item a\n",
            "[2026-12-05T12:08:00-08:00] hold-age TRIP -> TRIP\n",
            "[2026-12-05T12:09:01-08:00] outcome=NOOP no row qualifies this pass\n",
        );
        let p = last_pass(passes, log).unwrap();
        assert_eq!(
            (p.outcome.as_str(), p.gate.as_str(), p.started),
            ("NOOP", "load", 0)
        );
        assert_eq!(p.reason, "no row qualifies this pass");
        let other = last_pass(passes, "[2026-12-05T11:00:00-08:00] outcome=NOOP old\n").unwrap();
        assert_eq!(other.reason, "", "another pass's reason is not this one's");
        assert_eq!(last_pass("", log), None);
    }

    #[test]
    fn the_tail_drops_the_cut_first_line_and_a_missing_log_is_none() {
        let d = std::env::temp_dir().join(format!("dispatch-now-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(
            read_pass(&d),
            Ok(None),
            "no pass recorded yet is not an error"
        );
        let line = r#"{"ts":"2026-12-05T12:09:00-08:00","outcome":"WORKED","gate":"","started":1,"floor":false}"#;
        let mut body = "x".repeat(TAIL_BYTES as usize);
        body.push('\n');
        body.push_str(line);
        body.push('\n');
        std::fs::write(d.join("passes.jsonl"), body).unwrap();
        let p = read_pass(&d).unwrap().unwrap();
        assert_eq!((p.outcome.as_str(), p.started), ("WORKED", 1));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn waiting_lists_off_and_backfill_projects_most_open_first() {
        let row = |name: &str, dispatch: &'static str, open: u32| ProjectRow {
            profile: "bnb".into(),
            name: name.into(),
            dispatch: dispatch.into(),
            open,
            ..ProjectRow::default()
        };
        let w = waiting(&[
            row("a", "on", 9),
            row("b", "off", 29),
            row("c", "backfill", 209),
            row("d", "off", 29),
        ]);
        let got: Vec<_> = w
            .iter()
            .map(|w| (w.project.as_str(), w.dispatch.as_str(), w.open))
            .collect();
        assert_eq!(
            got,
            [
                ("bnb/c", "backfill", 209),
                ("bnb/b", "off", 29),
                ("bnb/d", "off", 29)
            ]
        );
    }

    #[test]
    fn the_red_cap_is_zero_without_a_floor_and_a_held_pass_has_no_per_pass_figure() {
        let mut h = headroom(Value::Null, Value::Null);
        h["red_floor"] = json!(0);
        h["red_watch"] = json!(2);
        let red = limits(&h).into_iter().find(|l| l.key == "red").unwrap();
        assert_eq!(
            red.cap, "0",
            "headroom words the cap 0 while the floor is 0"
        );
        h["red_floor"] = json!(2);
        let red = limits(&h).into_iter().find(|l| l.key == "red").unwrap();
        assert_eq!(red.cap, "4");
        h["per_pass"] = json!(3);
        h["held"] = json!("load 19.4 over the 12.6 cap");
        h["held_kind"] = json!("load");
        let per = limits(&h)
            .into_iter()
            .find(|l| l.key == "per_pass")
            .unwrap();
        assert_eq!((per.now.as_str(), per.cap.as_str()), ("-", "3"));
    }

    #[test]
    fn a_load_just_over_its_cap_does_not_read_as_equal_to_it() {
        assert_eq!(num(&json!(12.62)), "12.62");
        assert_eq!(num(&json!(12.6)), "12.6");
        assert_eq!(num(&json!(12.0)), "12");
        assert_eq!(num(&Value::Null), "?");
    }

    #[test]
    fn each_source_fails_alone() {
        let q = Queue::default();
        let d = build(
            Err("no state".into()),
            Err("stale".into()),
            Ok(&q),
            Err("no rows".into()),
        );
        assert_eq!(d.waiting_error.as_deref(), Some("no rows"));
        assert_eq!(d.pass_error.as_deref(), Some("no state"));
        assert_eq!(d.limits_error.as_deref(), Some("stale"));
        assert_eq!(
            d.counts,
            Some(Counts::default()),
            "no stats reads as none, never zero"
        );
    }
}
