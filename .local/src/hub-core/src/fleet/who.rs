//! Sessions' Runners table: every agentctl runner with no timer of its own, plus the leads (a
//! scheduled runner is a Schedules row, which opens its runner page), what each is doing and why
//! it is deployed (what each runner spent is `crate::costs`). Each row has a KIND: `lead` for the supervisors (a
//! runner whose conf says `TIER=1`, tier 1), the conf's `LANE` for every other runner (tier 2).
//! FOR is why it is there, the conf's `DESCRIPTION`. The legend above the table is agentctl's
//! `lanes.tsv` (`legend`), so no meaning is written here. It is a [`Row`], so both surfaces get
//! the shared table's search, chips and sort, and a row opens its runner's page. Live sessions
//! are the Sessions table's rows, not this one's: a lead row's UNDER counts the ones it oversees
//! (`OVERSEES=` in its conf).

use std::path::Path;

use chrono::{Local, TimeZone};
use serde::Serialize;
use serde_json::Value;

use super::Worker;
use crate::display::Shown;
use crate::links::{Kind, Link};
use crate::table::{Row, Sum, Val};

/// `OVERSEES=` values: every live session, or only the ones the dispatcher started.
const ALL_SESSIONS: &str = "sessions";
const DISPATCHED: &str = "dispatched";
/// The KIND of a tier 1 runner; any other runner's is its conf `LANE`.
pub const LEAD: &str = "lead";

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Who {
    /// 1 a lead, 2 another runner: the table's own order.
    pub tier: u8,
    /// `lead` or the runner's lane.
    pub kind: String,
    /// The runner's name, which its page is keyed by.
    pub who: String,
    /// failed, held, stalled, working, idle, off ...
    pub state: String,
    /// When it started its present state, unix seconds.
    pub since: Option<i64>,
    /// Its cost over the last 24h (`Worker::cost_24h`).
    pub cost_24h: Option<f64>,
    /// Part of `cost_24h` is estimated from tokens: drawn as `~` (`fleet_cost::FLEET_LEGEND`).
    pub cost_estimated: bool,
    /// Why it is deployed: its conf `DESCRIPTION`.
    #[serde(rename = "for")]
    pub purpose: Shown,
    /// What it is doing, or its last run; `(N failed 24h)` when a run before its last one failed in the day.
    pub doing: Shown,
    /// `called by <caller>`, or for a lead `N sessions`, the live sessions it oversees.
    pub under: Shown,
}

impl Row for Who {
    const COLUMNS: &'static [&'static str] = &[
        "kind", "who", "state", "cost", "since", "for", "doing", "under",
    ];
    /// The kind chips, then the state chips.
    const STATES: &'static [&'static str] = &[
        "all", LEAD, "deliver", "observe", "learn", "maintain", "held", "failed", "working",
        "stalled",
    ];
    const FACETS: &'static [&'static str] = &["kind", "state"];
    const KEY: &'static [&'static str] = &["kind", "who"];
    const SUMS: &'static [(&'static str, Sum)] = &[("cost", Sum::Usd)];
    const LEAD: &'static str = "doing";
    const GLANCE: &'static [&'static str] = &["who", "state", "for"];
    const STATUS: &'static str = "state";

    fn val(&self, col: &str) -> Val {
        match col {
            "kind" => Val::word(&self.kind),
            "who" => Val::Text(self.who.clone()),
            "state" => Val::Text(self.state.clone()),
            "since" => self.since.map_or(Val::None, |t| Val::Num(t as f64)),
            "cost" => self.cost_24h.map_or(Val::None, Val::Num),
            "for" => Val::word(self.purpose.full()),
            "doing" => Val::word(self.doing.full()),
            "under" => Val::word(self.under.full()),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        self.state == state || self.kind == state
    }

    /// A held runner is stopped until its budget or hold lifts, so its tile reads red like its
    /// pill (agent-web `WHO_LEVEL`), where the word elsewhere only waits (amber); any other
    /// state reads `vocab::tone`. Its STATE is the chip that names it.
    fn tone(&self, chip: &str) -> Option<crate::vocab::Level> {
        let held = [("held", crate::vocab::Level::Bad)];
        if !self.state.eq_ignore_ascii_case(chip) {
            return None;
        }
        crate::vocab::tone(&held, &self.state)
    }

    /// The name opens the runner's page.
    fn link(&self, col: &str) -> Option<Link> {
        (col == "who").then(|| Link::to(Kind::Runner, &self.who))
    }
}

/// How urgent a state is: the table's own order puts these first within a tier.
fn rank(state: &str) -> u8 {
    match state {
        "failed" => 0,
        "held" => 1,
        "stalled" => 2,
        _ => 3,
    }
}

fn runner(w: &Worker, at: i64) -> Who {
    // Failed is the last run; an older failure in the day is a count on DOING.
    let state = if w.last.as_ref().is_some_and(|o| o.ok == Some(false)) {
        "failed"
    } else if w.held_since.is_some() {
        "held"
    } else if w.overdue {
        "stalled"
    } else if w.state == "running" {
        "working"
    } else {
        &w.state
    };
    // A called runner's outcomes are its calls: its newest, when newer than its last run and its
    // activity line, is its last outcome. A call that succeeds writes no line, so the line would
    // otherwise stand for every call after it.
    let calls = &w.registry.calls;
    let newest = [&w.why, &w.last]
        .into_iter()
        .filter_map(|o| o.as_ref().and_then(|o| o.at))
        .max();
    let call = w
        .called_by
        .as_ref()
        .and(calls.recent.first())
        .filter(|c| newest.is_none_or(|t| c.at > t));
    let doing = match (&w.why, w.running_since, w.next) {
        // The hold's own line says what holds it, and its amount; held_why is its short reason.
        _ if w.held_since.is_some() => match &w.why {
            Some(o) if o.verdict == "BLOCKED" && !o.text.is_empty() => o.text.full().to_string(),
            _ => w.held_why.full().to_string(),
        },
        // Its dollars are the COST 24H column's.
        _ if call.is_some() => format!(
            "called {}: {} calls 24h",
            call.map_or("", |c| if c.ok { "ok" } else { "error" }),
            calls.n_24h,
        ),
        (_, Some(_), _) if w.why.is_none() => "running".to_string(),
        (Some(o), ..) => format!("{} {}", o.verdict, o.text.full()).trim().into(),
        (None, None, Some(n)) if n > at => format!("next {}", clock(n)),
        _ => String::new(),
    };
    // A failed activity line is one of the day's failures and DOING already says FAILED, so the
    // count rides along only when an older failure exists. A hold, a call or a running line shows
    // no run word, so there the count stays.
    let shows_failed = w.held_since.is_none()
        && call.is_none()
        && w.why.as_ref().is_some_and(|o| o.ok == Some(false));
    let failed = if w.failed_24h > u32::from(shows_failed) {
        format!("({} failed 24h)", w.failed_24h)
    } else {
        String::new()
    };
    let tier = if w.tier == 0 { 2 } else { w.tier };
    Who {
        tier,
        kind: if tier == 1 {
            LEAD.into()
        } else {
            w.lane.clone()
        },
        who: w.runner.clone(),
        state: state.into(),
        since: w
            .held_since
            .or(w.running_since)
            .or(call.map(|c| c.at))
            .or(w.last.as_ref().and_then(|o| o.at)),
        cost_24h: w.cost_24h,
        cost_estimated: w.cost_estimated,
        purpose: w.description.clone(),
        doing: Shown::note_ending(&doing, &failed),
        under: w
            .called_by
            .as_deref()
            .map_or_else(Shown::default, called_by),
    }
}

/// HH:MM local.
fn clock(t: i64) -> String {
    Local
        .timestamp_opt(t, 0)
        .single()
        .map_or_else(String::new, |d| d.format("%H:%M").to_string())
}

/// Whether a runner is a row here. A runner with a timer is a Schedules row and shows only
/// there (its page stays one link away); a lead stays, because its UNDER counts the live
/// sessions it oversees, which Schedules has no column for.
fn listed(w: &Worker) -> bool {
    w.tier == 1 || w.schedule.is_empty()
}

/// Every runner not on Schedules, as one list, in the table's own order: tier, then the
/// states that need a look, then name. `state` is `state.json` (null when unreadable, which leaves the leads' counts
/// out). A tier 1 runner whose conf says `OVERSEES=dispatched` counts the live sessions
/// fleet-dispatch started and one with `OVERSEES=sessions` counts the rest (all of them when no
/// lead takes the dispatched ones).
pub fn build(workers: &[Worker], state: &Value, at: i64) -> Vec<Who> {
    let mut rows: Vec<Who> = workers
        .iter()
        .filter(|w| listed(w))
        .map(|w| runner(w, at))
        .collect();
    let (counts, _) = leads(workers, state);
    for r in &mut rows {
        if let Some((_, n)) = counts.iter().find(|(n, _)| *n == r.who) {
            r.under = Shown::sub(&sessions(*n));
        }
    }
    rows.sort_by(|a, b| {
        a.tier
            .cmp(&b.tier)
            .then(rank(&a.state).cmp(&rank(&b.state)))
            .then_with(|| a.who.cmp(&b.who))
    });
    rows
}

/// `1 session`, `N sessions`.
fn sessions(n: usize) -> String {
    agent_core::fmt::counted(n, "session")
}

/// `called by <caller>`, the Under cell of a runner another one calls.
fn called_by(caller: &str) -> Shown {
    Shown::sub(&format!("called by {caller}"))
}

/// The line over the Runners table when some live sessions have no lead (a hand-started one
/// while only `OVERSEES=dispatched` is configured): they are counted nowhere else on Runners
/// since its session rows went to the Sessions table. Empty when every one has a lead.
pub fn unled(workers: &[Worker], state: &Value) -> Shown {
    match leads(workers, state).1 {
        0 => Shown::default(),
        n => Shown::note(&format!(
            "{} no lead oversees (no tier 1 runner has OVERSEES={ALL_SESSIONS}); the Sessions table lists them",
            sessions(n)
        )),
    }
}

/// Each lead's count of the live sessions it oversees, and how many sessions no lead takes.
fn leads<'a>(workers: &'a [Worker], state: &Value) -> (Vec<(&'a str, usize)>, usize) {
    let boss = |what: &str| {
        workers
            .iter()
            .find(|w| w.tier == 1 && w.oversees == what)
            .map(|w| w.runner.as_str())
    };
    let (all, dispatched) = (boss(ALL_SESSIONS), boss(DISPATCHED));
    let (mut counts, mut unled): (Vec<(&str, usize)>, usize) = (vec![], 0);
    for x in state["sessions"].as_array().into_iter().flatten() {
        if x["target"].as_str().unwrap_or_default().is_empty() {
            continue;
        }
        let lead = if x["by"].as_str() == Some("dispatch") {
            dispatched.or(all)
        } else {
            all
        };
        match lead {
            Some(lead) => match counts.iter_mut().find(|(n, _)| *n == lead) {
                Some((_, n)) => *n += 1,
                None => counts.push((lead, 1)),
            },
            None => unled += 1,
        }
    }
    (counts, unled)
}

/// The legend above the table: `kind meaning` for each row of agentctl's `lanes.tsv`
/// (`kind<TAB>meaning`, more columns and `#` lines ignored). A file that cannot be read is
/// `-` and why, so the table still shows.
pub fn legend(path: &Path) -> Vec<Shown> {
    let rows = match std::fs::read_to_string(path) {
        Ok(text) => {
            let rows: Vec<String> = text
                .lines()
                .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
                .map(|l| {
                    let mut f = l.split('\t').map(str::trim);
                    let kind = f.next().unwrap_or_default();
                    format!("{kind} {}", f.next().unwrap_or_default())
                        .trim()
                        .to_string()
                })
                .collect();
            if rows.is_empty() {
                vec![format!("- ({} lists no kind)", path.display())]
            } else {
                rows
            }
        }
        Err(e) => vec![format!("- ({}: {e})", path.display())],
    };
    Shown::notes(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    use crate::table::View;

    use crate::fleet::Outcome;

    fn worker(name: &str, tier: u8, oversees: &str) -> Worker {
        Worker {
            runner: name.into(),
            lane: "ops".into(),
            tier,
            oversees: oversees.into(),
            enabled: true,
            state: "idle".into(),
            ..Default::default()
        }
    }

    fn state() -> Value {
        json!({"sessions": [
            {"target": "lab/dotfiles-agent-3:1", "bucket": "WORKING", "age_min": 21,
             "doing": "Bash: tests", "topic": "moonlit P3", "activity_line": "red on CI",
             "dispatch": "agent-runtime: moonlit-p3", "item": {"slug": "moonlit-p3"}, "by": "dispatch"},
            {"target": "hub/dotfiles:2", "bucket": "CHAT", "age_min": 4, "doing": "", "topic": "fleet tab plan",
             "item": null},
            {"target": "lab/ucp-agent-9:1", "bucket": "NEEDS", "age_min": 90, "doing": "asks",
             "item": {"slug": "x"}, "by": "hand", "project": "unity-core-playground"},
        ]})
    }

    fn rows() -> Vec<Who> {
        let mut failed = worker("ask-judge", 0, "");
        failed.failed_24h = 2;
        failed.last = Some(Outcome {
            verdict: "FAILED".into(),
            ok: Some(false),
            at: Some(500),
            ..Default::default()
        });
        build(
            &[
                worker("shepherd", 1, "sessions"),
                worker("fleet-dispatch", 1, "dispatched"),
                worker("zeta", 0, ""),
                failed,
            ],
            &state(),
            1000,
        )
    }

    #[test]
    fn a_scheduled_runner_is_a_schedules_row_not_a_runners_one_but_a_lead_stays() {
        let mut timed = worker("nightly", 0, "");
        timed.schedule = "*-*-* 03:00:00".into();
        let mut lead = worker("shepherd", 1, "sessions");
        lead.schedule = "*:0/15".into();
        let r = build(&[timed, lead, worker("on-demand", 0, "")], &state(), 1000);
        let names: Vec<&str> = r.iter().map(|r| r.who.as_str()).collect();
        assert_eq!(names, ["shepherd", "on-demand"]);
        assert_eq!(r[0].under, "3 sessions", "a lead still counts its sessions");
    }

    #[test]
    fn a_runner_links_its_page_on_sessions_runners() {
        let r = rows();
        let (_, t) = View::default().summary(&r);
        let at = |who: &str, c: &str| {
            let i = r.iter().position(|x| x.who == who).unwrap();
            t.links[i].get(c).cloned()
        };
        assert_eq!(
            at("shepherd", "who").as_deref(),
            Some("#sessions/runners/shepherd")
        );
        assert_eq!(at("shepherd", "state"), None);
    }

    #[test]
    fn tiers_come_first_and_the_states_that_need_a_look_lead_each_tier() {
        let r = rows();
        let order: Vec<(u8, &str)> = r.iter().map(|r| (r.tier, r.who.as_str())).collect();
        assert_eq!(
            order,
            [
                (1, "fleet-dispatch"),
                (1, "shepherd"),
                (2, "ask-judge"),
                (2, "zeta"),
            ],
            "no live session is a row here: they are the Sessions table's"
        );
    }

    fn ran(name: &str, word: &str, ok: bool, failed_24h: u32) -> Worker {
        let mut w = worker(name, 2, "");
        w.failed_24h = failed_24h;
        w.last = Some(Outcome {
            verdict: word.into(),
            ok: Some(ok),
            at: Some(900),
            ..Default::default()
        });
        w.why = Some(Outcome {
            verdict: word.into(),
            ok: Some(ok),
            at: Some(900),
            text: Shown::note("6 need you"),
        });
        w
    }

    #[test]
    fn failed_is_the_last_run_and_an_older_failure_is_a_count_on_doing() {
        // The negative control: an old failure under a WORKED last run is not failed.
        let r = build(&[ran("briefing", "WORKED", true, 1)], &json!({}), 1000);
        assert_eq!(r[0].state, "idle");
        assert!(!r[0].in_state("failed"));
        assert_eq!(r[0].doing, "WORKED 6 need you (1 failed 24h)");
        let r = build(&[ran("briefing", "FAILED", false, 3)], &json!({}), 1000);
        assert_eq!(r[0].state, "failed");
        assert_eq!(r[0].doing, "FAILED 6 need you (3 failed 24h)");
        // A last run that is the day's only failure is not counted again.
        let r = build(&[ran("briefing", "FAILED", false, 1)], &json!({}), 1000);
        assert_eq!(r[0].state, "failed");
        assert_eq!(r[0].doing, "FAILED 6 need you");
        // Held: DOING is the hold's text, which names no failure, so the count stays.
        let mut held = ran("briefing", "FAILED", false, 1);
        held.held_since = Some(800);
        held.held_why = Shown::note("over budget");
        held.why = None;
        let r = build(&[held], &json!({}), 1000);
        assert_eq!(r[0].doing, "over budget (1 failed 24h)");
        // A day with no failure adds nothing.
        let r = build(&[ran("briefing", "WORKED", true, 0)], &json!({}), 1000);
        assert_eq!(r[0].doing, "WORKED 6 need you");
        // A text past the note cap is cut before the count, never the count itself.
        let mut long = ran("briefing", "WORKED", true, 2);
        long.why.as_mut().unwrap().text = Shown::note(&"word ".repeat(60));
        let r = build(&[long], &json!({}), 1000);
        assert!(
            r[0].doing.text().ends_with("... (2 failed 24h)"),
            "{:?}",
            r[0].doing
        );
        assert!(r[0].doing.full().ends_with("word (2 failed 24h)"));
    }

    #[test]
    fn kind_is_lead_or_the_lane_and_for_says_why_it_is_deployed() {
        let mut lead = worker("shepherd", 1, "sessions");
        lead.lane = "deliver".into();
        lead.description = Shown::note("Moves every session through its plan");
        let mut brief = worker("briefing", 2, "");
        brief.lane = "observe".into();
        brief.description = Shown::note("Morning and evening briefing");
        let r = build(&[lead, brief], &state(), 1000);
        let row = |n: &str| r.iter().find(|x| x.who == n).unwrap();
        let kf = |n: &str| (row(n).kind.as_str(), row(n).purpose.full());
        assert_eq!(
            kf("shepherd"),
            ("lead", "Moves every session through its plan")
        );
        assert_eq!(kf("briefing"), ("observe", "Morning and evening briefing"));
        let chips = View::default().states(&r);
        let n = |s: &str| chips.iter().find(|c| c.state == s).map(|c| c.n);
        assert_eq!(
            (n("lead"), n("observe"), n("deliver"), n("session")),
            (Some(1), Some(1), Some(0), None)
        );
        let picked = View::new::<Who>("", "lead", "", "").apply(&r);
        assert!(picked.len() == 1 && picked[0].who == "shepherd");
    }

    #[test]
    fn the_legend_is_lanes_tsv_and_a_missing_file_says_so() {
        let dir = std::env::temp_dir().join(format!("who-legend-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("lanes.tsv");
        std::fs::write(
            &p,
            "# kind\tmeaning\twrites\nlead\truns the sessions\t-\n\nobserve\treports\n",
        )
        .unwrap();
        assert_eq!(legend(&p), ["lead runs the sessions", "observe reports"]);
        std::fs::remove_file(&p).unwrap();
        let gone = legend(&p);
        assert!(
            gone.len() == 1 && gone[0].full().starts_with("- ("),
            "{gone:?}"
        );
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn a_runner_with_a_failure_reads_failed() {
        let r = rows();
        let st = |n: &str| r.iter().find(|x| x.who == n).unwrap().state.clone();
        assert_eq!(st("ask-judge"), "failed");
        assert_eq!(st("zeta"), "idle");
    }

    fn held(name: &str) -> Worker {
        let mut w = worker(name, 2, "");
        w.held_since = Some(400);
        w.held_why = Shown::note("at its budget cap");
        w.why = Some(Outcome {
            verdict: "BLOCKED".into(),
            at: Some(900),
            text: Shown::note("budget: over its daily budget: $5.03 of $5 (BUDGET_DAY_USD)"),
            ..Default::default()
        });
        w
    }

    #[test]
    fn a_held_runner_reads_held_since_its_first_block_and_leads_its_tier_after_failed() {
        let mut failed = worker("alpha", 2, "");
        failed.lane = "deliver".into();
        failed.failed_24h = 1;
        failed.last = Some(Outcome {
            ok: Some(false),
            ..Default::default()
        });
        let r = build(
            &[worker("aaa", 2, ""), held("ask-judge"), failed],
            &json!({}),
            1000,
        );
        let order: Vec<&str> = r.iter().map(|r| r.who.as_str()).collect();
        assert_eq!(order, ["alpha", "ask-judge", "aaa"]);
        let h = &r[1];
        assert_eq!((h.state.as_str(), h.since), ("held", Some(400)));
        assert_eq!(
            h.doing,
            "budget: over its daily budget: $5.03 of $5 (BUDGET_DAY_USD)"
        );
        assert!(h.in_state("held") && !r[2].in_state("held"));
        let chips = View::default().states(&r);
        let n = |s: &str| chips.iter().find(|c| c.state == s).map(|c| c.n);
        assert_eq!((n("held"), n("failed")), (Some(1), Some(1)));
        let tone = |s: &str| chips.iter().find(|c| c.state == s).map(|c| c.tone);
        // A held runner is stopped, so its row and its tile are red where Queue's held item is
        // amber: the chip reads the row's tone.
        assert_eq!(h.tone("held"), Some(crate::vocab::Level::Bad));
        assert_eq!(
            h.tone("failed"),
            None,
            "a row gives a hue only on the chip naming it"
        );
        assert_eq!(tone("held"), Some(Some(crate::vocab::Level::Bad)));
        assert_eq!(
            crate::vocab::tone(&[], "held"),
            Some(crate::vocab::Level::Warn)
        );
        // A chip that groups rows names no row's state, so it stays plain over a failed one.
        assert_eq!(
            (n("deliver"), tone("failed")),
            (Some(1), Some(Some(crate::vocab::Level::Bad)))
        );
        assert_eq!((tone("all"), tone("deliver")), (Some(None), Some(None)));
    }

    #[test]
    fn a_hold_with_no_blocked_line_says_its_held_why() {
        let mut w = held("ask-judge");
        w.why = None;
        assert_eq!(build(&[w], &json!({}), 1000)[0].doing, "at its budget cap");
    }

    #[test]
    fn a_called_runner_past_its_last_line_reads_its_calls_not_the_old_block() {
        let mut w = worker("ask-judge", 2, "");
        w.called_by = Some("agent-ask".into());
        w.why = held("x").why;
        w.registry.calls.n_24h = 103;
        w.registry.calls.cost_24h = Some(9.85);
        w.registry.calls.recent = vec![crate::fleet::Call {
            at: 950,
            ok: true,
            ..Default::default()
        }];
        w.cost_24h = Some(4.5);
        let r = build(std::slice::from_ref(&w), &json!({}), 1000);
        // Its dollars are the live series' in COST 24H, not the ledger's in the text.
        assert_eq!(r[0].doing, "called ok: 103 calls 24h");
        assert_eq!(r[0].cost_24h, Some(4.5));
        assert_eq!(r[0].since, Some(950));
        // A runner nobody calls keeps its own line.
        let mut own = w.clone();
        own.called_by = None;
        let r = build(&[own], &json!({}), 1000);
        assert!(
            r[0].doing.full().starts_with("BLOCKED budget:"),
            "{}",
            r[0].doing
        );
        // The negative control: a call older than the line leaves the line.
        w.registry.calls.recent[0].at = 800;
        let r = build(&[w], &json!({}), 1000);
        assert!(
            r[0].doing.full().starts_with("BLOCKED budget:"),
            "{}",
            r[0].doing
        );
    }

    #[test]
    fn a_running_runner_is_working_so_the_working_chip_finds_it() {
        let mut w = worker("dream", 2, "");
        w.state = "running".into();
        w.running_since = Some(100);
        let r = build(&[w], &json!({}), 200);
        assert_eq!(r[0].state, "working");
        assert!(r[0].in_state("working"));
    }

    #[test]
    fn a_lead_counts_the_sessions_it_oversees() {
        let r = rows();
        let under = |n: &str| r.iter().find(|x| x.who == n).unwrap().under.clone();
        // One session the dispatcher started; the hand one and the one with no item are the rest.
        assert_eq!(under("fleet-dispatch"), "1 session");
        assert_eq!(under("shepherd"), "2 sessions");
        assert_eq!(
            under("zeta"),
            "",
            "a runner that oversees nothing counts nothing"
        );
        // With no lead for the dispatched ones, the all-sessions lead counts every one.
        let r = build(&[worker("shepherd", 1, "sessions")], &state(), 1000);
        assert_eq!(r[0].under, "3 sessions");
    }

    #[test]
    fn a_session_no_lead_takes_is_counted_over_the_table() {
        // Only a dispatched lead: the hand-started session and the one with no item have none.
        let only = [worker("fleet-dispatch", 1, "dispatched")];
        assert_eq!(build(&only, &state(), 1000)[0].under, "1 session");
        assert_eq!(
            unled(&only, &state()),
            "2 sessions no lead oversees (no tier 1 runner has OVERSEES=sessions); the Sessions table lists them"
        );
        // An all-sessions lead takes every one, so nothing is left over.
        let both = [
            worker("fleet-dispatch", 1, "dispatched"),
            worker("shepherd", 1, "sessions"),
        ];
        assert_eq!(unled(&both, &state()), "");
        assert_eq!(
            unled(&only, &Value::Null),
            "",
            "an unreadable state counts none"
        );
    }

    #[test]
    fn an_unreadable_state_leaves_the_runners() {
        let r = build(
            &[worker("a", 0, ""), worker("s", 1, "sessions")],
            &Value::Null,
            0,
        );
        assert_eq!(r.len(), 2);
        assert_eq!((r[1].tier, r[1].under.text()), (2, ""));
    }

    #[test]
    fn the_columns_are_searchable_by_key() {
        let r = rows();
        let v = View::new::<Who>("kind:ops state:failed", "", "", "");
        let got = v.apply(&r);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].who, "ask-judge");
    }
}
