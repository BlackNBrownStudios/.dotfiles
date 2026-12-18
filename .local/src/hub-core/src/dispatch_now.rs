//! The dispatch picture on Flow's dispatch link ("Dispatch now"): the lease holder's last pass
//! (host, time, run time, outcome or stop), each limit the pass judges with the binding one marked,
//! the queue's runnable, gated and waiting-on-ask counts, and the projects dispatch leaves off or
//! takes last. Nothing here runs `fleet-dispatch`: the pass is `pass_health`'s read of the synced
//! `pass-steps.jsonl`, the same on every machine; the limits are the last pass's `headroom.json` (the one `capacity` already reads and agent-web caches), the counts
//! are the Queue read the rail shares (`Queue::queued_counts`), and the projects are the rows of
//! the dispatch switch table. Every figure is counted; a source that could not be read says so in
//! its own `*_error`, never as a zero (dashboards rule 6).

use serde::Serialize;
use serde_json::Value;

use crate::display::Shown;
use crate::pass_health::Pass;
use crate::queue::{Queue, State, Wait};
use crate::settings_page::ProjectRow;

/// One limit the pass judges. `now` and `cap` are its figures (`6`, `6`; `12`, `12.6`; a gate's
/// `now` is its hold in the pass's words), `room` what is left under it when it has one, and
/// `binding` marks the limit that held the last pass.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Limit {
    pub key: String,
    pub label: Shown,
    pub now: Shown,
    pub cap: Shown,
    pub room: Option<Shown>,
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

/// A project dispatch does not take now: `off` starts none of its rows, `core` only its core rows,
/// `backfill` only once no other board has one. `open` is its open row count.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Waiting {
    pub project: String,
    pub dispatch: String,
    pub open: u32,
}

/// What the block draws. Each source's error is its own, so one failed read leaves the rest.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct DispatchNow {
    pub last_pass: Option<Pass>,
    pub pass_error: Option<Shown>,
    /// What held the last pass's starts, in the pass's words; None when nothing did.
    pub held: Option<Shown>,
    pub limits: Vec<Limit>,
    pub limits_error: Option<Shown>,
    pub counts: Option<Counts>,
    pub counts_error: Option<Shown>,
    pub waiting: Vec<Waiting>,
    pub waiting_error: Option<Shown>,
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

/// Which limit held the pass, from `fleet-dispatch headroom`'s `held` and its `held_kind`, a
/// gates.tsv id: `pace`, `units`, the machine gate when it held on load, or `gate` for any other
/// hold (an account, fleet-assess, an unreadable fleet state). None when nothing held it.
fn binding_of(h: &Value) -> Option<&'static str> {
    let held = h["held"].as_str().filter(|s| !s.is_empty())?;
    match h["held_kind"].as_str() {
        None => None,
        Some("pace") => Some("pace"),
        Some("units") => Some("units"),
        Some("machine") if held.starts_with("load ") => Some("load"),
        Some(_) => Some("gate"),
    }
}

fn row(key: &str, label: &str, now: &str, cap: &str, room: Option<String>, note: &str) -> Limit {
    Limit {
        key: key.into(),
        label: Shown::name(label),
        now: Shown::chip(now),
        cap: Shown::chip(cap),
        room: room.map(|r| Shown::chip(&r)),
        binding: false,
        note: Shown::note(note),
    }
}

/// The limits every pass judges.
fn fixed_limits(h: &Value) -> Vec<Limit> {
    vec![
        row(
            "pace",
            "Pace",
            &format!("{} live", num(&h["total_live"])),
            &num(&h["target"]),
            None,
            "live Claude sessions against the target",
        ),
        row(
            "units",
            "Run units",
            &num(&h["live_runs"]),
            &num(&h["units_max"]),
            h["slots_free"].as_i64().map(|n| n.to_string()),
            "heavy 2, light 1",
        ),
        row(
            "load",
            "Load",
            &num(&h["load"]),
            &num(&h["load_cap"]),
            h["load_room"].as_f64().map(|_| num(&h["load_room"])),
            "the pace reads the lower of the 1-minute load and the busy cores",
        ),
    ]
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
                &format!("{}/{total}", num(&p["n"])),
                &format!("{}%", num(&p["cap"])),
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
    out.extend(share_limits(h));
    if bound == Some("gate") {
        let mut l = row("gate", "Gate", "", "", None, "");
        // A gate's figure is its hold, in the pass's words.
        l.now = Shown::note(h["held"].as_str().unwrap_or_default());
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
    pass: Result<Option<Pass>, String>,
    headroom: Result<&Value, String>,
    queue: Result<&Queue, String>,
    projects: Result<&[ProjectRow], String>,
) -> DispatchNow {
    let mut out = DispatchNow::default();
    match projects {
        Ok(rows) => out.waiting = waiting(rows),
        Err(e) => out.waiting_error = Some(Shown::note(&e)),
    }
    match pass {
        Ok(p) => out.last_pass = p,
        Err(e) => out.pass_error = Some(Shown::note(&e)),
    }
    match headroom {
        Ok(h) => {
            out.limits = limits(h);
            out.held = h["held"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(Shown::note);
        }
        Err(e) => out.limits_error = Some(Shown::note(&e)),
    }
    match queue {
        Ok(q) => out.counts = Some(counts(q)),
        Err(e) => out.counts_error = Some(Shown::note(&e)),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn headroom(held: Value, kind: Value) -> Value {
        json!({"total_live":28,"target":50,"live_runs":6,"units_max":6,"slots_free":0,
            "load":12.0,"load_cap":12.6,"load_room":0.6,"could_start":0,
            "project_share":{"total":738,"hours":24,"projects":{"home-config":{"cap":30,"n":91,"full":false}}},
            "held":held,"held_kind":kind})
    }

    #[test]
    fn the_run_units_bind_when_the_pass_says_every_one_is_used() {
        let l = limits(&headroom(
            json!("run units: every one of the 6 is used"),
            json!("units"),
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
                units.now.text(),
                units.cap.text(),
                units.room.as_ref().map(Shown::text)
            ),
            ("6", "6", Some("0"))
        );
    }

    #[test]
    fn the_pace_target_and_the_load_bind_apart() {
        let pace = limits(&headroom(
            json!("pace target: 50 live sessions, the pace target is 50"),
            json!("pace"),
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
            json!("machine"),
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
            json!("room"),
        ));
        let g = gate.iter().find(|l| l.binding).unwrap();
        assert_eq!(
            (g.key.as_str(), g.now.text()),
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
    fn a_full_share_is_marked_without_a_hold() {
        let mut h = headroom(Value::Null, Value::Null);
        h["project_share"]["projects"]["home-config"]["full"] = json!(true);
        h["could_start"] = json!(5);
        let l = limits(&h);
        let bound: Vec<_> = l
            .iter()
            .filter(|l| l.binding)
            .map(|l| l.key.as_str())
            .collect();
        assert_eq!(bound, ["share"]);
    }

    #[test]
    fn waiting_lists_off_and_backfill_projects_most_open_first() {
        let row = |name: &str, dispatch: &'static str, open: u32| ProjectRow {
            profile: "bnb".into(),
            project: name.into(),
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
    fn no_red_floor_row() {
        let h = headroom(Value::Null, Value::Null);
        assert!(
            limits(&h).iter().all(|l| l.key != "red"),
            "no floor starts a red past the gates, so there is no red floor to show"
        );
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
        assert_eq!(d.waiting_error.as_ref().map(Shown::text), Some("no rows"));
        assert_eq!(d.pass_error.as_ref().map(Shown::text), Some("no state"));
        assert_eq!(d.limits_error.as_ref().map(Shown::text), Some("stale"));
        assert_eq!(
            d.counts,
            Some(Counts::default()),
            "no stats reads as none, never zero"
        );
    }
}
