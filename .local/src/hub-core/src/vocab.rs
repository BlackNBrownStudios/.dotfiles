//! The words the hub uses for state. The bucket vocabulary of state.json lives in agent-panel
//! (`agent_core::vocab`); hub-core re-exports it. The waiting states are worded here, one line
//! per state, and each table under them carries its own as its legend (`Row::LEGEND`). Three
//! things wait to start, each under its own word: a queue item is `ready`, a job and a
//! CI job are `waiting`. The KPI tile labels both surfaces draw are here too ([`TILES`]).

pub use agent_core::vocab::Vocab;
use serde::{Deserialize, Serialize};

/// The words two or more tables print the same way: the state filter that keeps every row, the
/// human (a hold's owner, a check that only a person signs off), a source that is not there, and a
/// check that does not exist yet (a TODO, never a failure: rule 6).
pub const ALL: &str = "all";
pub const HUMAN: &str = "human";
pub const MISSING: &str = "missing";
pub const NOT_YET: &str = "not yet";

/// The Queue table's STATE words that need saying: an item not started (`queue::State::Queued`),
/// and a running or review item that is stuck (`queue::QueueRow::state_word`).
pub const QUEUE: &[(&str, &str)] = &[
    (
        "ready",
        "starts when dispatch has a slot for it; # is agent-queue's order, which dispatch may pass over for load, a lane's tier or a host in use",
    ),
    (
        "held",
        "cannot start yet: a date, another item, an ask or a hold comes first; the HOLD cell names it",
    ),
    (
        "cancelled",
        "closed without running to an end; hover the state for who and why; the done chip counts these too",
    ),
    ("stalled", "its session is STALLED"),
    ("no session", "running 10m+, and no session works it"),
    ("PR red", "its fix-ci tries are spent; it waits on your answer to one ask: retry or close"),
    ("PR green", "its land tries are spent; it waits on your answer to one ask: retry or close"),
];

/// A job that has not started (`jobs::State::Queued`), the Jobs table's STATE.
pub const JOBS: &[(&str, &str)] = &[(
    "waiting",
    "the job has not started; TOOK says how long it has waited",
)];

/// A GitHub Actions job no runner has taken yet (`ci::Queued`), the CI Waiting table's rows.
pub const CI: &[(&str, &str)] = &[
    (
        "waiting",
        "a CI job waiting for a runner with every label in NEEDS; CAN RUN ON is who holds them",
    ),
    (
        "stuck",
        "the chip for a job no online runner holds those labels for",
    ),
];

/// The KPI tile labels a page types no copy of, `(key, label)` (ui.md rules 6 and 16). agent-web
/// mirrors them in lower case for CSS to uppercase (ui.js `TILE_WORD`, keyed by key, written by
/// its `the_mirrored_declarations_are_what_hub_core_writes` test), and the TUI says them through
/// [`tile`]. A tile whose label the server sends beside its figure (a verdict kind, Infra's
/// kpis, a report's tiles) is not here.
pub const TILES: &[(&str, &str)] = &[
    // The dispatch judge's session and queue counts, and the answer judge's (Fleet).
    ("started", "STARTED"),
    ("reaped", "REAPED"),
    ("filled", "FILLED"),
    ("agree", "AGREE"),
    ("disagree", "DISAGREE"),
    ("deferred", "DEFERRED"),
    ("pending", "PENDING"),
    ("unscored", "UNSCORED"),
    // A runner's page.
    ("state", "STATE"),
    ("next", "NEXT"),
    ("runs_14d", "RUNS 14D"),
    ("calls_24h", "CALLS 24H"),
    // Infra's CI day.
    ("ci_runs", "CI RUNS"),
    ("failed_main", "FAILED ON MAIN"),
    ("failed_branch", "FAILED ON BRANCHES"),
    ("cancelled", "CANCELLED"),
    ("local_gates", "LOCAL GATES"),
    // Log's day, and the way to Costs from Infra and Log.
    ("merged", "MERGED"),
    ("open", "OPEN"),
    ("waiting", "WAITING"),
    ("sessions", "SESSIONS"),
    ("spend", "SPEND"),
    // Costs' totals.
    ("fleet_24h", "FLEET 24H"),
    ("lazer_direct", "LAZER DIRECT"),
    // CI's tests over every lane.
    ("tests", "TESTS"),
    // Queue's running and on-a-PR picks.
    ("all", "ALL"),
    ("stuck", "STUCK"),
    // Reports' unread past the stream's week.
    ("moved", "MOVED TO ARCHIVE"),
    // Projects' Ladder: the stage gate, the filer and the kinds it files.
    ("gate", "GATE"),
    ("filer", "FILER"),
    ("kinds", "KINDS"),
    // Runners' sentinel watches that tripped.
    ("tripped", "TRIPPED"),
    // An opened project: its releases, checks and alerts states, merges today, the chain's
    // counts, the next stage's gate and the release cadence.
    ("releases", "RELEASES"),
    ("checks", "CHECKS"),
    ("alerts", "ALERTS"),
    ("merged_today", "MERGED TODAY"),
    ("ideas", "IDEAS"),
    ("briefs", "BRIEFS"),
    ("plans", "PLANS"),
    ("epics", "EPICS"),
    ("rows", "ROWS"),
    ("landed", "LANDED"),
    ("verified", "VERIFIED"),
    ("next_stage", "NEXT STAGE"),
    ("cadence", "CADENCE"),
    ("measured", "MEASURED"),
    ("due", "DUE"),
    // A sprint's page: its counts (`open` above, or carried once it is cut).
    ("committed", "COMMITTED"),
    ("delivered", "DELIVERED"),
    ("carried", "CARRIED"),
    ("dropped", "DROPPED"),
    ("interrupts", "INTERRUPTS"),
];

/// The label of the [`TILES`] entry `key`. A key that is not there is a typo in the caller, so
/// it panics, and the caller's render test finds it.
pub fn tile(key: &str) -> &'static str {
    TILES
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, label)| *label)
        .unwrap_or_else(|| panic!("no tile label {key} in vocab::TILES"))
}

/// What one row's state means, for its colour (docs/dashboards.md rule 5).
#[derive(Serialize, Deserialize, Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Bad,
    Warn,
    #[default]
    Ok,
    /// Grey: a fact with no verdict to give, such as a release from before its project's line
    /// starts (docs/operations/release-state.md, Provenance). Ordered after Ok, so `min` over a
    /// set reads Neutral only when every member is, and never needs attention.
    Neutral,
}

impl Level {
    /// Nothing to look at: green, or grey with no verdict. The test a "needs a look" filter uses,
    /// so a neutral row never counts as one.
    pub fn calm(self) -> bool {
        matches!(self, Level::Ok | Level::Neutral)
    }
}

/// Each state word with a hue on a chip or tile (dashboards.md rule 5: green ok, amber needs
/// attention, red broken), matched without case. A word not here is plain. Both surfaces read it
/// from `table::Chip::tone`.
const TONES: &[(&str, Level)] = &[
    ("ok", Level::Ok),
    ("green", Level::Ok),
    ("success", Level::Ok),
    ("passed", Level::Ok),
    ("on track", Level::Ok),
    ("done", Level::Ok),
    ("ended today", Level::Ok),
    ("ended 7d", Level::Ok),
    ("attention", Level::Warn),
    ("needs you", Level::Warn),
    ("stalled", Level::Warn),
    ("held", Level::Warn),
    ("behind", Level::Warn),
    ("mismatch", Level::Warn),
    ("no owner", Level::Warn),
    ("blocked", Level::Warn),
    (crate::reading::NO_DATA, Level::Warn),
    ("no session", Level::Warn),
    ("nostart", Level::Warn),
    ("late", Level::Warn),
    ("red", Level::Bad),
    ("failed", Level::Bad),
    ("failure", Level::Bad),
    ("fail", Level::Bad),
    ("failing", Level::Bad),
    ("ci failing", Level::Bad),
    ("error", Level::Bad),
    ("trip", Level::Bad),
    ("stuck", Level::Bad),
    ("overdue", Level::Bad),
];

/// The hue of one state word: the caller's own `overrides` first (a project's states, a held
/// runner), then [`TONES`]; `None` is plain.
pub fn tone(overrides: &[(&str, Level)], word: &str) -> Option<Level> {
    let find = |t: &[(&str, Level)]| {
        t.iter()
            .find(|(w, _)| w.eq_ignore_ascii_case(word))
            .map(|(_, l)| *l)
    };
    find(overrides).or_else(|| find(TONES))
}

/// A pass rate's hue, on both surfaces: red under 70%, amber under 90% (the whole percent, as it
/// prints), plain at or above; grey when nothing finished to judge.
pub fn pass_level(ratio: Option<f64>) -> Level {
    match ratio.map(|r| (r * 100.0).round()) {
        Some(p) if p < 70.0 => Level::Bad,
        Some(p) if p < 90.0 => Level::Warn,
        Some(_) => Level::Ok,
        None => Level::Neutral,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_tile_label_is_one_upper_case_entry_per_key() {
        let mut keys: Vec<&str> = super::TILES.iter().map(|(k, _)| *k).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), super::TILES.len(), "a key twice");
        for (k, label) in super::TILES {
            assert!(
                k.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
                "{k}"
            );
            assert_eq!(
                *label,
                label.to_uppercase(),
                "{k}: a label is upper case, as a TUI header is"
            );
        }
        assert_eq!(super::tile("fleet_24h"), "FLEET 24H");
    }

    use crate::ci::{Queued, Slot};
    use crate::jobs::{Job, Source, State as JobState};
    use crate::queue::{Item, Queue, State};
    use crate::table::{Row, View};

    /// Each word a legend defines is one its table's rows show, so the legend cannot drift from
    /// the cells it explains.
    fn defines<R: Row>(rows: &[R], col: &str) {
        let (_, s) = View::new::<R>("", "", "", "").summary(rows);
        let legend = s.legend.expect("the table carries its legend");
        let legend = legend.full();
        for (word, _) in R::LEGEND {
            assert!(legend.contains(&format!("{word}: ")), "{legend}");
            // A word that is also a chip is read on that chip: the default view drops a finished row.
            let chip = if R::STATES.contains(word) { word } else { "" };
            let n = View::new::<R>(&format!("{col}:\"{word}\""), chip, "", "")
                .apply(rows)
                .len();
            assert_eq!(n, 1, "`{col}:{word}` finds its one row");
        }
    }

    #[test]
    fn a_queue_item_not_started_is_ready_a_stuck_one_says_so_and_its_legend_says_which() {
        let item = |slug: &str, state: State| Item {
            slug: slug.into(),
            state,
            started: Some("2026-11-06T10:00:00Z".into()),
            ..Item::default()
        };
        let mut red = item("pr", State::Review);
        red.extra.insert("fix_human".into(), "abc".into());
        let mut green = item("pg", State::Review);
        green.extra.insert("fix_human".into(), "abc land".into());
        green.extra.insert("pr_owner".into(), "land".into());
        let stalled = crate::queue::Health {
            bucket: "STALLED".into(),
            ..Default::default()
        };
        let mut cancelled = item("x", State::Done);
        cancelled.status = Some("cancelled".into());
        let mut held = item("h", State::Queued);
        held.extra.insert("hold".into(), "after r".into());
        let q = Queue {
            items: vec![
                cancelled,
                held,
                item("r", State::Queued),
                item("s", State::Running),
                item("n", State::Running),
                red,
                green,
            ],
            sessions: Some([("s".to_string(), stalled)].into()),
            ..Queue::default()
        };
        let rows = q.rows(chrono::Utc::now());
        // Each word the Flow tab's legend defines is the state cell of its one row.
        for (word, _) in crate::flow::items::LEGEND {
            let n = rows.iter().filter(|r| r.state_word() == *word).count();
            assert_eq!(n, 1, "`{word}` is one row's state cell");
        }
        // NEGATIVE CONTROL: a queued item's cell says ready or held, never the store's word.
        assert!(rows.iter().all(|r| r.state_word() != "queued"));
    }

    #[test]
    fn a_job_not_started_is_waiting_under_its_own_chip() {
        let rows = vec![Job::new(Source::Unity, "gate", JobState::Queued)];
        defines(&rows, "state");
        assert!(rows[0].in_state("waiting"));
        let (_, s) = View::new::<Job>("", "", "", "").summary(&rows);
        assert!(s.states.iter().all(|c| c.state != "queued"));
    }

    #[test]
    fn a_ci_job_waits_for_a_runner_and_a_table_without_words_sends_no_legend() {
        let rows = vec![Queued::default()];
        let (_, s) = View::new::<Queued>("", "", "", "").summary(&rows);
        assert!(s
            .legend
            .unwrap()
            .full()
            .starts_with("waiting: a CI job waiting for a runner"));
        // Negative control: the runners table defines no state word and sends no `legend` key.
        let (_, s) = View::new::<Slot>("", "", "", "").summary(&[Slot::default()]);
        assert_eq!(s.legend, None);
        let json = serde_json::to_value(&s).unwrap();
        assert!(json.get("legend").is_none(), "{json}");
    }

    #[test]
    fn a_state_chip_wears_its_words_hue_only_while_it_holds_a_row_and_says_what_it_means() {
        use super::{tone, Level};
        assert_eq!(tone(&[], "red"), Some(Level::Bad));
        assert_eq!(tone(&[], "CI failing"), Some(Level::Bad));
        assert_eq!(tone(&[], "needs you"), Some(Level::Warn));
        assert_eq!(tone(&[], "ok"), Some(Level::Ok));
        assert_eq!(tone(&[], "running"), None);
        assert_eq!(
            tone(&[("Held", Level::Bad)], "held"),
            Some(Level::Bad),
            "a table's own hue wins, matched without case"
        );
        let rows = vec![Queued {
            stuck: true,
            ..Queued::default()
        }];
        let (_, s) = View::new::<Queued>("", "", "", "").summary(&rows);
        let chip = |n: &str| s.states.iter().find(|c| c.state == n).unwrap();
        // `all` is plain; `stuck` holds the one row with no runner, so it is red and carries its
        // legend line; `free` holds none, so it is plain whatever its word.
        assert_eq!((chip("all").tone, chip("all").means.as_ref()), (None, None));
        assert_eq!((chip("stuck").n, chip("stuck").tone), (1, Some(Level::Bad)));
        assert!(chip("stuck")
            .means
            .as_ref()
            .unwrap()
            .full()
            .starts_with("the chip for a job"));
        assert_eq!(chip("free").tone, None);
        // On the wire a plain chip sends neither key.
        let json = serde_json::to_value(chip("all")).unwrap();
        assert!(
            json.get("tone").is_none() && json.get("means").is_none(),
            "{json}"
        );
    }

    #[test]
    fn a_pass_rate_is_red_under_70_and_amber_under_90() {
        use super::{pass_level, Level};
        assert_eq!(pass_level(Some(0.70)), Level::Warn);
        assert_eq!(pass_level(Some(0.69)), Level::Bad);
        assert_eq!(pass_level(Some(0.90)), Level::Ok);
        assert_eq!(pass_level(Some(0.89)), Level::Warn);
        assert_eq!(pass_level(Some(1.0)), Level::Ok);
        assert_eq!(pass_level(None), Level::Neutral);
    }
}
