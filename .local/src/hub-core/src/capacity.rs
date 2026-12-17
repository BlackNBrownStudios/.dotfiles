//! The header over Sessions on both surfaces: how many sessions are live and who started them,
//! the run units `fleet-dispatch` has used, and whether the two timers that move work are on.
//! The session counts come from the state document (`fleet-sessions`), the run units from
//! the last dispatch pass's `headroom.json`, the timers from `jobs::timer_starts`, and the shepherd's
//! last pass from `fleet-shepherd stats`. Nothing here judges: a timer that is not on turns its
//! part amber and offers the action table's `runners-reload`, which re-arms an enabled runner's
//! timer (`agentctl reload`; a runner switched off stays off, as Settings says).

use std::collections::HashMap;

use chrono::{Local, TimeZone};
use serde::Serialize;
use serde_json::Value;

use crate::display::{Notes, Shown};
use crate::reading::NOT_READ;
use crate::session_actions::Runner;
use crate::session_table::{is_live, is_machine, is_unlinked, read_state};

/// The timers the header watches: its name in the header, and the service that timer starts.
const TIMERS: [(&str, &str); 2] = [
    ("dispatch", "agentctl@fleet-dispatch.service"),
    ("shepherd", "agentctl@shepherd.service"),
];

/// The action-table row a stopped timer's part offers.
const RELOAD: &str = "runners-reload";

/// One piece of the header, typed: the web draws `name`, `value` and `sub` as a tile, the hub as
/// the one line `text`, which is built from the same three (`Part::live`, `Part::timer`), so the
/// two never say different things. `warn` is amber, `action` names the action-table row this
/// part's button runs, and `confirm` is what its confirm says.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Part {
    pub name: Shown,
    pub value: Shown,
    pub sub: Shown,
    pub text: Shown,
    pub warn: bool,
    pub action: Option<&'static str>,
    pub confirm: Shown,
}

impl Part {
    /// The live sessions: their count, and who started them as the tile's line.
    fn live(count: usize, sub: String) -> Part {
        Part {
            name: Shown::chip("LIVE"),
            value: Shown::chip(&count.to_string()),
            text: Shown::note(&format!("{count} live: {sub}")),
            sub: Shown::sub(&sub),
            ..Part::default()
        }
    }

    /// A timer: `on`, `stopped` or `not read`, then its details (last pass, next start).
    fn timer(name: &str, value: &str, details: Vec<String>) -> Part {
        let mut p = Part {
            name: Shown::chip(&name.to_uppercase()),
            value: Shown::chip(value),
            text: Shown::note(&match value {
                "on" => format!("{name} on"),
                v => format!("{name} timer {v}"),
            }),
            ..Part::default()
        };
        for d in details {
            p.detail(&d);
        }
        p
    }

    /// One more detail on the tile's line and the text's end.
    fn detail(&mut self, d: &str) {
        let sub = match self.sub.full() {
            "" => d.to_string(),
            s => format!("{s}, {d}"),
        };
        self.sub = Shown::sub(&sub);
        self.text = Shown::note(&format!("{}, {d}", self.text.full()));
    }
}

/// What the header says, and how many live sessions have no queue item.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Capacity {
    pub parts: Vec<Part>,
    pub live: usize,
    pub unlinked: usize,
    /// `<source>: <why>` for each source that could not be read.
    pub errors: Vec<Shown>,
    /// The last pass's `headroom.json` as read, for the dispatch block (`dispatch_now`): one read
    /// serves the header and the block. Not part of the header's JSON.
    #[serde(skip)]
    pub headroom: Option<Value>,
}

/// The sources as they were read; a source that failed is `None`, and says so in `errors`.
#[derive(Debug, Default)]
pub struct Sources {
    pub headroom: Option<Value>,
    /// Next start by the unit a timer starts, as `jobs::timer_starts` gives it.
    pub timers: Option<HashMap<String, i64>>,
    pub shepherd: Option<Value>,
    pub errors: Vec<Shown>,
}

/// A clock time as the header prints it.
pub fn clock(epoch: i64) -> String {
    Local
        .timestamp_opt(epoch, 0)
        .single()
        .map_or("?".into(), |t| t.format("%H:%M").to_string())
}

/// The live sessions by who started them (fleet-sessions' `by`): dispatch's runs; the shepherd and
/// the NIGHTLY and SHARED rows are the fleet's own; every other one (hand, resume) is by hand.
fn live_part(sessions: &[Value], h: Option<&Value>) -> (Part, usize, usize) {
    let live: Vec<&Value> = sessions.iter().filter(|s| is_live(s)).collect();
    let other = live.iter().filter(|s| is_machine(s)).count();
    let run = live
        .iter()
        .filter(|s| !is_machine(s) && s["by"].as_str() == Some("dispatch"))
        .count();
    let hand = live.len() - other - run;
    // The machine's own run units stop at what its measured memory holds (`units_max`); an older pass wrote only `max_live`.
    let units = h.and_then(|h| {
        Some((
            h["live_runs"].as_i64()?,
            h["units_max"].as_i64().or_else(|| h["max_live"].as_i64())?,
        ))
    });
    let units = units.map_or("run units unknown".to_string(), |(u, m)| {
        format!("{u}/{m} run units")
    });
    let unlinked = live.iter().filter(|s| is_unlinked(s)).count();
    let sub = format!("{hand} hand, {run} dispatched ({units}), {other} other");
    (Part::live(live.len(), sub), live.len(), unlinked)
}

/// `<name> on, <last>, next HH:MM`, or amber with a Reload when its timer has no next start.
fn timer_part(
    (name, service): (&'static str, &str),
    timers: Option<&HashMap<String, i64>>,
    last: Option<String>,
) -> Part {
    let last: Vec<String> = last.into_iter().collect();
    let Some(timers) = timers else {
        return Part::timer(name, NOT_READ, last);
    };
    match timers.get(service).filter(|n| **n > 0) {
        Some(next) => Part::timer(
            name,
            "on",
            [last, vec![format!("next {}", clock(*next))]].concat(),
        ),
        None => Part {
            warn: true,
            action: Some(RELOAD),
            confirm: Shown::note(&format!(
                "Reload the runners? agentctl reload re-arms the {name} timer, so its passes run on schedule again; if {name} is switched off in Settings it stays off."
            )),
            ..Part::timer(name, "stopped", last)
        },
    }
}

/// `last HH:MM VERDICT` from `fleet-shepherd stats`, or nothing before its first pass.
fn last_pass(stats: Option<&Value>) -> Option<String> {
    let last = stats?["last_pass_epoch"].as_i64().filter(|e| *e > 0)?;
    Some(
        match stats?["last_verdict"].as_str().filter(|v| !v.is_empty()) {
            Some(v) => format!("last {} {v}", clock(last)),
            None => format!("last {}", clock(last)),
        },
    )
}

/// The header from what was read. A stuck shepherd is amber.
pub fn build(sessions: &[Value], src: Sources) -> Capacity {
    let (live_p, live, unlinked) = live_part(sessions, src.headroom.as_ref());
    let timers = src.timers.as_ref();
    let mut dispatch = timer_part(TIMERS[0], timers, None);
    if let Some(h) = src.headroom.as_ref().and_then(|h| h["held"].as_str()) {
        dispatch.detail(&format!("held: {h}"));
    }
    let mut shepherd = timer_part(TIMERS[1], timers, last_pass(src.shepherd.as_ref()));
    if src.shepherd.as_ref().is_some_and(|x| x["stuck"] == true) {
        shepherd.warn = true;
        shepherd.detail("stuck");
    }
    Capacity {
        parts: vec![live_p, dispatch, shepherd],
        live,
        unlinked,
        errors: src.errors,
        headroom: src.headroom,
    }
}

/// A pass older than this is no answer, the age fleet-dispatch itself trusts (`find -mmin -45`).
const HEADROOM_FRESH_SECS: u64 = 45 * 60;

/// The last dispatch pass's `headroom.json`, or why there is none: missing, unparsable, or older
/// than [`HEADROOM_FRESH_SECS`] (dispatch stopped writing it).
pub fn headroom(path: &std::path::Path) -> Result<Value, String> {
    let age = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .map_err(|e| e.to_string())?
        .elapsed()
        .unwrap_or_default()
        .as_secs();
    if age > HEADROOM_FRESH_SECS {
        return Err(format!("stale, last pass {}m ago", age / 60));
    }
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

/// What holds dispatch, from the last pass's `headroom.json` (`held`), only when the pass names a
/// kind of hold: "nothing runnable" is an empty queue, not a hold, and a stale or missing pass
/// holds nothing. The Queue's own verdict is `queue_verdict`.
pub fn held(path: &std::path::Path) -> Option<String> {
    let v = headroom(path).ok()?;
    v["held_kind"]
        .as_str()
        .and(v["held"].as_str())
        .map(String::from)
}

/// Read every source. The run units are the last dispatch pass's `headroom.json`, never a fresh
/// `fleet-dispatch headroom`: that walks the live units and took over a minute on a loaded
/// machine, and the header names the pass's timer beside it.
pub fn read(runner: &dyn Runner, sessions: &[Value], headroom: &std::path::Path) -> Capacity {
    let mut errors = vec![];
    let headroom = self::headroom(headroom)
        .map_err(|e| errors.note(format!("headroom.json: {e}")))
        .ok();
    let shepherd = crate::shepherd::read(runner)
        .map_err(|e| errors.note(format!("fleet-shepherd: {e}")))
        .ok();
    let timers = crate::jobs::timer_starts()
        .map_err(|e| errors.note(format!("systemctl: {e}")))
        .ok();
    build(
        sessions,
        Sources {
            headroom,
            timers,
            shepherd,
            errors,
        },
    )
}

/// [`read`] over the sessions in `fleet-sessions`' state document.
pub fn read_fleet(runner: &dyn Runner) -> Capacity {
    read(
        runner,
        &read_state(&crate::boards::fleet_state()).0,
        &crate::boards::dispatch_dir().join("headroom.json"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fake {
        calls: RefCell<Vec<Vec<String>>>,
        fail: bool,
    }
    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.calls.borrow_mut().push(argv.to_vec());
            match (self.fail, argv[0].as_str()) {
                (true, _) => Err("no such thing".into()),
                (_, "fleet-shepherd") => Ok(r#"{"last_pass_epoch":0,"stuck":false}"#.into()),
                _ => Ok(String::new()),
            }
        }
    }

    fn sessions() -> Vec<Value> {
        vec![
            json!({"bucket":"WORKING","item":{"slug":"a"},"by":"dispatch"}),
            json!({"bucket":"WORKING","item":{"slug":"b"},"by":"hand"}),
            json!({"bucket":"NEEDS","item":null}),
            json!({"bucket":"WORKING","item":null,"labels":["shepherd"]}),
            json!({"bucket":"PARKED","item":null}),
        ]
    }

    fn on() -> HashMap<String, i64> {
        TIMERS
            .iter()
            .map(|(_, s)| (s.to_string(), 1_800_000_000))
            .collect()
    }

    #[test]
    fn counts_who_started_each_live_session() {
        let c = build(
            &sessions(),
            Sources {
                headroom: Some(json!({"live_runs":2,"max_live":40})),
                timers: Some(on()),
                ..Sources::default()
            },
        );
        assert_eq!(c.live, 4);
        assert_eq!(c.unlinked, 1);
        assert_eq!(
            c.parts[0].text,
            "4 live: 2 hand, 1 dispatched (2/40 run units), 1 other"
        );
        assert!(c.parts.iter().all(|p| !p.warn && p.action.is_none()));
        // A memory room under the pace target is the size the header names.
        let c = build(
            &sessions(),
            Sources {
                headroom: Some(json!({"live_runs":2,"max_live":40,"units_max":6})),
                timers: Some(on()),
                ..Sources::default()
            },
        );
        assert_eq!(
            c.parts[0].text,
            "4 live: 2 hand, 1 dispatched (2/6 run units), 1 other"
        );
    }

    #[test]
    fn each_part_is_a_typed_tile_and_its_line_is_built_from_the_same_fields() {
        let c = build(
            &sessions(),
            Sources {
                headroom: Some(json!({"live_runs":2,"max_live":40,"held":"HOLD"})),
                timers: Some(on()),
                ..Sources::default()
            },
        );
        let tile = |p: &Part| {
            (
                p.name.full().to_string(),
                p.value.full().to_string(),
                p.sub.full().to_string(),
            )
        };
        assert_eq!(
            tile(&c.parts[0]),
            (
                "LIVE".to_string(),
                "4".to_string(),
                "2 hand, 1 dispatched (2/40 run units), 1 other".to_string()
            )
        );
        assert_eq!(c.parts[1].name, "DISPATCH");
        assert_eq!(c.parts[1].value, "on");
        assert!(
            c.parts[1].sub.full().starts_with("next ")
                && c.parts[1].sub.full().ends_with(", held: HOLD")
        );
        assert_eq!(
            c.parts[1].text.full(),
            format!("dispatch on, {}", c.parts[1].sub.full())
        );
        let mut timers = on();
        timers.insert("agentctl@shepherd.service".into(), 0);
        let c = build(
            &sessions(),
            Sources {
                timers: Some(timers),
                ..Sources::default()
            },
        );
        assert_eq!(
            tile(&c.parts[2]),
            ("SHEPHERD".to_string(), "stopped".to_string(), String::new())
        );
        assert_eq!(c.parts[2].text, "shepherd timer stopped");
    }

    #[test]
    fn a_stopped_timer_is_amber_and_offers_the_reload_row() {
        let mut timers = on();
        timers.insert("agentctl@shepherd.service".into(), 0);
        let c = build(
            &sessions(),
            Sources {
                timers: Some(timers),
                ..Sources::default()
            },
        );
        assert!(c.parts[1].text.full().starts_with("dispatch on, next "));
        assert_eq!(c.parts[1].action, None);
        assert_eq!(c.parts[2].text, "shepherd timer stopped");
        assert!(c.parts[2].warn);
        assert_eq!(c.parts[2].action, Some(RELOAD));
        assert!(
            crate::action_table::find(RELOAD).is_some(),
            "the row a stopped timer offers is in the action table"
        );
    }

    #[test]
    fn a_timer_systemd_does_not_list_is_stopped_too() {
        let c = build(
            &[],
            Sources {
                timers: Some(HashMap::new()),
                ..Sources::default()
            },
        );
        assert_eq!(c.parts[1].action, Some(RELOAD));
        assert_eq!(c.parts[2].action, Some(RELOAD));
    }

    #[test]
    fn timers_that_could_not_be_read_offer_nothing() {
        let c = build(&[], Sources::default());
        assert_eq!(c.parts[1].text, "dispatch timer not read");
        assert!(c.parts.iter().all(|p| !p.warn && p.action.is_none()));
    }

    #[test]
    fn the_shepherd_part_carries_its_last_pass_and_verdict() {
        let at = Local
            .with_ymd_and_hms(2026, 11, 6, 12, 49, 0)
            .unwrap()
            .timestamp();
        let next = Local
            .with_ymd_and_hms(2026, 11, 6, 13, 4, 0)
            .unwrap()
            .timestamp();
        let mut timers = on();
        timers.insert("agentctl@shepherd.service".into(), next);
        let c = build(
            &[],
            Sources {
                timers: Some(timers),
                shepherd: Some(json!({"last_pass_epoch":at,"last_verdict":"WORKED","stuck":false})),
                ..Sources::default()
            },
        );
        assert_eq!(
            c.parts[2].text,
            "shepherd on, last 12:49 WORKED, next 13:04"
        );
        assert!(!c.parts[2].warn);
    }

    #[test]
    fn a_stuck_shepherd_is_amber_but_its_timer_needs_no_start() {
        let c = build(
            &[],
            Sources {
                timers: Some(on()),
                shepherd: Some(json!({"stuck":true})),
                ..Sources::default()
            },
        );
        assert!(c.parts[2].warn);
        assert!(c.parts[2].text.full().ends_with(", stuck"));
        assert_eq!(c.parts[2].action, None);
    }

    #[test]
    fn the_hold_is_named_on_the_dispatch_part() {
        let c = build(
            &[],
            Sources {
                headroom: Some(
                    json!({"live_runs":0,"max_live":40,"held":"fleet-assess says HOLD"}),
                ),
                timers: Some(on()),
                ..Sources::default()
            },
        );
        assert!(c.parts[1]
            .text
            .full()
            .ends_with(", held: fleet-assess says HOLD"));
    }

    #[test]
    fn read_parses_headroom_and_names_what_failed() {
        let d = std::env::temp_dir().join(format!("hub-capacity-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let h = d.join("headroom.json");
        std::fs::write(&h, r#"{"live_runs":2,"max_live":40,"held":null}"#).unwrap();
        let f = Fake::default();
        let c = read(&f, &sessions(), &h);
        assert!(c.parts[0].text.full().contains("2/40 run units"));
        assert!(
            f.calls.borrow().iter().all(|a| a[0] != "fleet-dispatch"),
            "the slow headroom walk is never run"
        );
        let old =
            std::time::SystemTime::now() - std::time::Duration::from_secs(HEADROOM_FRESH_SECS + 60);
        std::fs::File::options()
            .write(true)
            .open(&h)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let stale = headroom(&h).unwrap_err();
        assert!(stale.starts_with("stale, last pass 4"), "{stale}");
        assert!(read(&f, &sessions(), &h).parts[0]
            .text
            .full()
            .contains("run units unknown"));
        let c = read(
            &Fake {
                fail: true,
                ..Fake::default()
            },
            &sessions(),
            &d.join("none.json"),
        );
        std::fs::remove_dir_all(&d).unwrap();
        assert!(c.parts[0].text.full().contains("run units unknown"));
        assert!(c
            .errors
            .iter()
            .any(|e| e.full().starts_with("headroom.json: ")));
        assert!(c
            .errors
            .iter()
            .any(|e| e.full().starts_with("fleet-shepherd: ")));
    }
}
