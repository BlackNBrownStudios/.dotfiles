//! Whether the fleet is on: one word from the holds, for the bar's fleet chip, the heart's hover and
//! the Health card. The human's stop is `agent-hold set` on the resources in `RUNS`. Only a hold
//! set on purpose counts (`holds::deliberate`): the fleet's `load` hold is it pacing itself, and a claim
//! is one session's.

use std::path::Path;

use serde::Serialize;

use crate::display::Shown;
use crate::holds::{self, Hold};
use crate::vocab::Level;

/// The resources whose hold stops part of the fleet, in the order the hover names them.
const RUNS: [&str; 4] = ["dispatch", "runners", "promote", "land"];
/// Held together, these start no new work and run no job: the fleet is paused, whatever else is held.
const PAUSE: [&str; 2] = ["dispatch", "runners"];

/// Serialized lowercase, the word every surface shows. `Unknown` is holds that could not be read,
/// never shown as on (dashboards.md rule 6).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    On,
    Partly,
    Paused,
    #[default]
    Unknown,
}

/// One hold that stops part of the fleet.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Held {
    pub resource: String,
    pub by: String,
    /// Epoch seconds; None when its `since:` does not read.
    pub since: Option<i64>,
    /// Epoch seconds it ends by itself; None when it stands until released.
    pub until: Option<i64>,
    #[serde(serialize_with = "crate::display::as_text")]
    pub why: Shown,
}

impl Held {
    fn of(h: &Hold) -> Held {
        Held {
            resource: h.resource.clone(),
            by: h.by.clone(),
            since: h.since,
            until: h.until,
            why: h.reason.clone(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct FleetSwitch {
    pub state: State,
    pub held: Vec<Held>,
    /// The other holds on `RUNS`, the fleet's own `load` ones and a session's claim. They stop their
    /// resource too, so it is not in `runs`, but nobody turned the fleet off: `state` ignores them.
    pub paced: Vec<Held>,
    /// The resources of `RUNS` with no hold; empty when the holds could not be read.
    pub runs: Vec<&'static str>,
    /// When a pause ends by itself: the first of its `PAUSE` holds to run out. None while the
    /// fleet is not paused, or when every one of them stands until released.
    pub until: Option<i64>,
    /// Why the holds could not be read.
    #[serde(serialize_with = "crate::display::as_text_opt")]
    pub error: Option<Shown>,
}

impl FleetSwitch {
    pub fn of(holds: Result<Vec<Hold>, String>, now: i64) -> FleetSwitch {
        let holds = match holds {
            Ok(h) => h,
            Err(e) => {
                return FleetSwitch {
                    error: Some(Shown::note(&e)),
                    ..FleetSwitch::default()
                }
            }
        };
        let on = |r: &str| holds.iter().find(|h| h.resource == r && !h.over(now));
        let stops = |r: &str| on(r).filter(|h| holds::deliberate(&h.kind, &h.by));
        let paused = PAUSE.iter().all(|r| stops(r).is_some());
        let (held, paced): (Vec<&Hold>, Vec<&Hold>) =
            (RUNS.iter().filter_map(|r| on(r))).partition(|h| holds::deliberate(&h.kind, &h.by));
        let rows = |hs: Vec<&Hold>| hs.into_iter().map(Held::of).collect::<Vec<_>>();
        FleetSwitch {
            state: match (paused, held.is_empty()) {
                (true, _) => State::Paused,
                (_, true) => State::On,
                _ => State::Partly,
            },
            runs: RUNS.into_iter().filter(|r| on(r).is_none()).collect(),
            until: PAUSE
                .iter()
                .filter_map(|r| stops(r)?.until)
                .min()
                .filter(|_| paused),
            held: rows(held),
            paced: rows(paced),
            error: None,
        }
    }

    pub fn read(dir: &Path, now: i64) -> FleetSwitch {
        FleetSwitch::of(holds::read(dir), now)
    }

    /// This machine's holds, now.
    pub fn now() -> FleetSwitch {
        FleetSwitch::read(&holds::dir(), chrono::Utc::now().timestamp())
    }

    /// The word a card shows, and its level: a deliberate pause is neutral, never a fault.
    pub fn word(&self) -> (&'static str, Level) {
        match self.state {
            State::On => ("ON", Level::Ok),
            State::Partly => ("PARTLY", Level::Neutral),
            State::Paused => ("PAUSED", Level::Neutral),
            State::Unknown => ("?", Level::Warn),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `kblab fleet hold` sets this group, so the chip must read each resource in it.
    #[test]
    fn the_chip_reads_every_resource_of_the_fleet_group() {
        let conf = include_str!("../../../../.config/agent-hold/groups.conf");
        let line = conf.lines().find_map(|l| l.strip_prefix("fleet:")).unwrap();
        let group: Vec<&str> = line.split_whitespace().collect();
        assert!(PAUSE.iter().all(|r| group.contains(r)), "{group:?}");
        assert!(group.iter().all(|r| RUNS.contains(r)), "{group:?}");
    }

    const NOW: i64 = 1_794_000_000; // mechanism: a fixed clock for the tests

    fn hold(resource: &str, kind: &str, until: Option<i64>) -> Hold {
        Hold {
            resource: resource.into(),
            kind: kind.into(),
            by: "human".into(),
            since: Some(NOW - 60),
            ends: until.is_some(),
            until,
            reason: Shown::note("paused until I confirm"),
        }
    }

    fn state(holds: Vec<Hold>) -> State {
        FleetSwitch::of(Ok(holds), NOW).state
    }

    #[test]
    fn no_hold_is_on_and_dispatch_with_runners_is_paused() {
        let on = FleetSwitch::of(Ok(vec![]), NOW);
        assert_eq!((on.state, on.runs.len()), (State::On, RUNS.len()));
        assert_eq!(on.word(), ("ON", Level::Ok));
        let both = || {
            vec![
                hold("runners", "resource", None),
                hold("dispatch", "resource", None),
            ]
        };
        let p = FleetSwitch::of(Ok(both()), NOW);
        assert_eq!((p.state, p.until), (State::Paused, None));
        assert_eq!(p.runs, ["promote", "land"]);
        assert_eq!(p.held[0].resource, "dispatch");
        assert!(p.word().1.calm(), "a pause is no fault");
    }

    #[test]
    fn one_hold_is_partly_and_names_what_still_runs() {
        for r in RUNS {
            let f = FleetSwitch::of(Ok(vec![hold(r, "resource", Some(NOW + 9))]), NOW);
            assert_eq!((f.state, f.until), (State::Partly, None), "{r}");
            assert!(!f.runs.contains(&r), "{r}");
        }
    }

    #[test]
    fn a_load_hold_a_claim_an_expired_hold_and_another_resource_leave_it_on() {
        let mut load = hold("promote", "load", None);
        // The human's own hold on promote is kind load by default, and is no pacing.
        assert_eq!(state(vec![load.clone()]), State::Partly);
        load.by = "shepherd".into();
        // On, and the hold is named: promote does not run while the fleet paces itself.
        let f = FleetSwitch::of(Ok(vec![load]), NOW);
        assert_eq!((f.state, f.held.len()), (State::On, 0));
        assert_eq!(f.paced[0].resource, "promote");
        assert!(!f.runs.contains(&"promote"));
        assert_eq!(state(vec![hold("land", "claim", None)]), State::On);
        assert_eq!(state(vec![hold("gpu", "resource", None)]), State::On);
        let over = hold("dispatch", "resource", Some(NOW));
        assert_eq!(state(vec![over]), State::On);
    }

    #[test]
    fn a_pause_ends_when_the_first_of_its_two_holds_does() {
        let holds = vec![
            hold("dispatch", "resource", Some(NOW + 900)),
            hold("runners", "resource", Some(NOW + 300)),
            hold("promote", "resource", Some(NOW + 60)),
        ];
        assert_eq!(FleetSwitch::of(Ok(holds), NOW).until, Some(NOW + 300));
    }

    #[test]
    fn unreadable_holds_are_unknown_never_on() {
        let f = FleetSwitch::of(Err("denied".into()), NOW);
        assert_eq!(
            (f.state, f.error.as_ref().map(Shown::full)),
            (State::Unknown, Some("denied"))
        );
        assert_eq!(f.word().1, Level::Warn);
        let v = serde_json::to_value(&f).unwrap();
        assert_eq!(v["state"], "unknown");
    }
}
