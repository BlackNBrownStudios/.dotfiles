//! Whether agent work flows: the last dispatch pass's facts turned into exceptions, each with its
//! level and its Do (the command or skill that shows or fixes its cause). The one home for this
//! verdict: the Queue card carries it (`cards::queue`), and the hub and web Queue tabs draw the same
//! lines (dashboards.md rule 8).
//!
//! The facts are the live topics the fleet lease holder's agent-mqtt-publish sends, read back from
//! Prometheus in one instant query (`QUERY`): summary/dispatch (`fleet-dispatch stats`), the
//! fleet_dispatch runner, the queue-starved watch and summary/shepherd, plus the accounts' room
//! reasons from the claude-acct textfile. Prometheus is where every host sees the same numbers,
//! and the host whose pass ran last is the source: only the lease holder runs a pass, and a peer
//! with a frozen store clone once sent 622 queued (ar-4306), so its series are dropped.
//!
//! The holder's last pass itself comes from the synced dispatch store (`pass_health`), not the
//! broker: a holder that never publishes still writes it. A pass its unit stopped is raised on the
//! dispatch node, amber for one and red for two or more in a row, and until it is older than
//! PASS_LATE_SECS no Run now is offered, since a pass started by hand would stop the same way
//! (ar-10155).

use std::collections::{BTreeMap, BTreeSet};

use crate::display::Shown;
use crate::home::Level;
use crate::pass_health::{Held, Pass};
use crate::prom::Series;
use agent_core::fmt::{dur_min, dur_secs};

/// fleet-dispatch runs every 15 minutes; three missed passes is a stopped timer, not a slow one, and
/// a stopped pass no newer line followed in that time is stale (`Pass::at`).
pub(crate) const PASS_LATE_SECS: i64 = 2700;
/// claude-acct-usage.timer writes the accounts' textfile every 15 minutes; three missed is stale.
const ROOM_LATE_SECS: i64 = 2700;

/// The topics read, by the kind each fact is filed under (`dispatch.runnable`, `watch.tripped`).
const KINDS: &[(&str, &str)] = &[
    ("summary_dispatch", "dispatch"),
    ("runner_fleet_dispatch", "runner"),
    ("watch_queue_starved", "watch"),
    ("summary_shepherd", "shepherd"),
];

/// The feed's 0/1 per gate that held the whole pass, `room_held_<id>` in gates.tsv ids
/// (`fleet-dispatch stats`, headroom's `held_kind`): the one gate vocabulary, read as published.
const HELD_FACT: &str = "dispatch.room_held_";

/// A load or cap as published, to one decimal with a whole number bare: 25.2, 30. Floored, a
/// load just over its cap would read as equal to it.
fn one_dp(x: f64) -> String {
    let s = format!("{x:.1}");
    s.strip_suffix(".0").map_or(s.clone(), str::to_string)
}

/// The line for a gate that paused a pass nothing else held: `from_series` raises it, and `lines`
/// finds it again by these words to put the waiting item on it.
fn gate_pause(gate: &str) -> String {
    format!("Dispatch paused: {gate}")
}

/// The exceptions with the waiting item put on the gate line, and whether it was.
fn fold_item(exceptions: &[Line], gate: Option<&str>, item: Option<&str>) -> (Vec<Line>, bool) {
    let (Some(g), Some(i)) = (gate, item) else {
        return (exceptions.to_vec(), false);
    };
    let (gate, mut folded) = (Shown::note(g), false);
    let shown = exceptions
        .iter()
        .map(|e| match e.text.full() == gate.full() {
            true => {
                folded = true;
                Line {
                    text: Shown::note(&format!("{g}. {i}")),
                    ..e.clone()
                }
            }
            false => e.clone(),
        })
        .collect();
    (shown, folded)
}

/// The queue-starved probe's branches as `fleet-dispatch stats` publishes them (`starve_<branch>`,
/// the record `fleet-dispatch starved` writes), in the order their lines are raised. Hold and item
/// are dispatch's (queued -> running); unowned rows, unjudged rows, low water and a held fill are
/// promote's (backlog -> queued), which a dispatch pass cannot clear. A twin (one slug in two active
/// queue files) rides its own line too: no pass or gate clears it, only deleting the extra copy. So
/// does a row-state record that fails to write every pass (`rowstate`), which leaves rows unnamed. Failing
/// (`failing`: run passes failed more starts than they made) is dispatch's and leads its line: it is
/// the cause an item or hold trip would otherwise only show the effect of. Stalled (`stalled`: at the
/// pace target with most live dispatch sessions STALLED) rides its own line on the running sessions,
/// beside the slots pause it explains: only closing those sessions frees the slots.
const TRIPS: &[&str] = &[
    "failing", "stalled", "hold", "item", "twin", "rows", "rowstate", "unjudged", "low", "fill",
];

/// A branch whose line rides dispatch's starve sentence; the rest each say their own line. `unnamed`
/// is a trip the feed names no branch for.
fn on_dispatch(trip: &str) -> bool {
    matches!(trip, "failing" | "hold" | "item" | "unnamed")
}

/// How a dispatch starve is said: the gate that paused the pass when one did (its Do is the fix,
/// and the starve's own cannot help while a gate holds), else the branch that tripped. The line's
/// key follows.
fn starve_says<'a>(paused: &Option<String>, gate: &'a str, trips: &[&str]) -> (String, &'a str) {
    match paused {
        Some(p) => (gate_pause(p), gate),
        None if trips.contains(&"failing") => (
            "Dispatch starts are failing: more failed than started in the window".into(),
            "failing",
        ),
        None if trips.contains(&"item") => (
            "An urgent or high item sat ready too long, and nothing started it".into(),
            "starved",
        ),
        None if trips.contains(&"hold") => (
            "Dispatch stopped over an hour, and nothing started it".into(),
            "starved",
        ),
        None => (
            "The queue-starved watch tripped, and the feed does not say on what".into(),
            "unnamed",
        ),
    }
}

/// The words of a starve off dispatch's sentence (promote's, a twin, stalled sessions), from its
/// branch and the rows it counts.
fn promote_says(trip: &str, rows: i64) -> String {
    match trip {
        "stalled" => "Dispatch is at its pace target with most of its live sessions STALLED, holding the slots".into(),
        "rows" => format!(
            "{rows} board row(s) stuck: unowned two passes with no route move, or on a gate that never clears"
        ),
        "unjudged" => "Board rows sat unjudged, and no pass judged any for an hour".into(),
        "twin" => "A queue item sits in two active files, so no pass can start it".into(),
        "rowstate" => "The row-state record failed to write on every pass, so no stuck row can be named".into(),
        "fill" => "The fill held pass after pass on a board behind origin, with rows to pick".into(),
        _ => "Up next ran low with rows to pick and no start".into(),
    }
}

/// The line for passes systemd stopped having started nothing, in red (2026-12-17: four on
/// ctl-hel1, cut in reap). What the passes that ended held is the pass's own count by cause
/// (`Verdict::held_by`), never a count of room left unstarted.
// mechanism: the cut line's wording, which with_pass drops when the store's stopped pass says it
const CUT_SAYS: &str = "pass(es) were stopped before starting anything";

fn cut_line(cut: Option<i64>, runnable: Option<i64>) -> Option<(Level, String, &'static str)> {
    let cut = cut.unwrap_or(0);
    // A stopped pass with no runnable work held no start back, so it says nothing here.
    (cut > 0 && runnable.unwrap_or(0) > 0)
        .then(|| (Level::Red, format!("The last {cut} {CUT_SAYS}"), "cut"))
}

/// The Do for each exception: what shows or fixes its cause, said after the point. Content, so
/// a renamed command is one edit here.
fn act(key: &str) -> &'static str {
    match key {
        "pace" | "units" | "state" | "low" => "Run fleet-dispatch headroom",
        "rows" | "rowstate" => "Run fleet-dispatch row-state --dry-run",
        "unjudged" => "Run agentctl logs fleet-dispatch",
        "fill" => "Run store-sync, which says why the store cannot reach origin",
        "unnamed" | "twin" => "Run fleet-dispatch starved",
        "machine" => "See the fleet-pace skill",
        "github" => "Run fleet-assess --github",
        "room" | "usage" => "Run claude-acct status",
        "hold" => "Run agent-hold list",
        "restore" => "Run systemctl --user status fleet-restore.service",
        "blocked" | "starved" => "Run agentctl start fleet-dispatch, then read its verdicts",
        "flapping" | "failed" | "failing" | "cut" | "stopped" => "Run agentctl logs fleet-dispatch",
        "late" => "Run systemctl --user status agentctl-fleet-dispatch.timer",
        "shepherd" => "Use the shepherd skill, triage",
        "stalled" => "Run fleet-sessions close",
        "nofeed" => "Run systemctl --user status agent-mqtt-publish.timer",
        "noexporter" => {
            "Run kubectl -n mqtt2prom get pods, then see home-config apps/monitoring/README.md for how its series reach Prometheus"
        }
        "norule" => {
            "Load home-config apps/monitoring/prometheus-rules-command-center.yaml on Prometheus"
        }
        _ => "",
    }
}

/// The runner whose Run now (the action table's `runner-run`) is the exception's Do, for the
/// Queue banner's button; empty for none. Content, like `act`.
fn run(key: &str) -> &'static str {
    match key {
        "blocked" | "starved" => "fleet-dispatch",
        _ => "",
    }
}

/// The held work: the Flow tab's one table on up next's chip.
pub const UP_NEXT: &str = "#flow/state?s=ready";

/// The agent backlog: the Flow tab's candidates table, the rows promote moves to up next.
pub const BACKLOG: &str = "#flow/candidates";

/// Where each exception's cause shows, for the Queue tab's banner link: the held work, the backlog
/// promote did not move, the runner that failed, the shepherd. Content, like `act`.
fn to(key: &str) -> &'static str {
    match key {
        "pace" | "units" | "machine" | "room" | "usage" | "github" | "hold" | "restore"
        | "state" | "cut" | "blocked" | "starved" | "unnamed" | "twin" => UP_NEXT,
        "rows" | "rowstate" | "unjudged" | "low" | "fill" => BACKLOG,
        "flapping" | "failed" | "failing" | "stopped" | "late" | "nofeed" => "#sessions/runners",
        "shepherd" | "stalled" => "#sessions/shepherd",
        _ => "",
    }
}

/// The rail node each exception is drawn under (`flow.json` state or arrow id): the pass and its gates
/// are dispatch's, a backlog that did not move is promote's, the shepherd's triage is the running
/// sessions'. Content, like `act`.
fn node(key: &str) -> &'static str {
    match key {
        "shepherd" | "stalled" => "running",
        "rows" | "rowstate" | "unjudged" | "low" | "fill" => "promote",
        _ => "dispatch",
    }
}

/// Each link of the feed's chain into Prometheus as a count, 0 when the link is down, so a missing
/// summary names the link that broke (ar-10348): `mqtt`, the series mqtt2prom exports; `fresh`, the
/// agents topics that changed in 20 min (`cc:agents_topic_live`'s own expression); `live`, that
/// rule's series. Content, so a renamed series is one edit here.
const PROBES: &[(&str, &str)] = &[
    ("mqtt", "count(mqtt_message_total)"),
    (
        "fresh",
        "count(changes(mqtt_message_total{topic=~\"agents_.+\"}[20m]) > 0)",
    ),
    ("live", "count(cc:agents_topic_live)"),
];

/// The one instant query: the live topics' series, the accounts' room reasons from a textfile
/// written in the last `ROOM_LATE_SECS`, and each `PROBES` count labelled `probe`.
pub fn query() -> String {
    let topics = KINDS.iter().map(|(t, _)| *t).collect::<Vec<_>>().join("|");
    let probes: String = PROBES
        .iter()
        .map(|(id, q)| {
            format!(" or label_replace({q} or vector(0), \"probe\", \"{id}\", \"\", \"\")")
        })
        .collect();
    format!(
        "({{__name__=~\"mqtt_.+\", topic=~\"agents_.+_({topics})\"}} and on (topic) cc:agents_topic_live) \
         or (claude_account_room_reason and on (instance) \
         (time() - node_textfile_mtime_seconds{{file=~\".*/claude_acct.prom\"}} < {ROOM_LATE_SECS})){probes}"
    )
}

/// The probe `id`'s count from the query's answer; None when the answer carries none.
fn probe(series: &[Series], id: &str) -> Option<f64> {
    series
        .iter()
        .find(|s| s.label("probe") == id && s.label("__name__").is_empty())
        .and_then(|s| s.value)
}

/// Why the feed carries no dispatch summary, as the first `PROBES` link that reads 0: its words
/// and the key whose Do fixes it. With every link up, the lease holder sent none.
fn nofeed_says(series: &[Series]) -> (String, &'static str) {
    let down = |id| probe(series, id) == Some(0.0);
    let (why, key) = if down("mqtt") {
        ("Prometheus holds no mqtt_* series", "noexporter")
    } else if down("fresh") {
        ("no agents topic reached Prometheus in 20 min", "nofeed")
    } else if down("live") {
        (
            "Prometheus records no cc:agents_topic_live, so its rule is not loaded",
            "norule",
        )
    } else {
        ("no host sent summary_dispatch in 20 min", "nofeed")
    };
    (format!("No dispatch numbers on the feed: {why}"), key)
}

/// The verdict of one read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Verdict {
    /// Every exception in the order raised; `head` is the worst of them.
    pub exceptions: Vec<Line>,
    /// The gate that held the last pass in words, when one did.
    pub paused: Option<Shown>,
    /// Each account with no room and why, when the account gate held the pass.
    pub accounts: Vec<(String, String)>,
    /// The source host's facts by `<kind>.<key>`: counts, 0/1s and epochs, and the load and its cap.
    pub facts: BTreeMap<String, f64>,
    /// Why Prometheus could not be read; the verdict is then that line and the pass's.
    pub error: Option<Shown>,
    /// What the newest pass that ended held, by gate id and cause, most first (`with_pass`, from
    /// the store's steps line): the up-next node's sublines and the panel's held list.
    pub held_by: Vec<Held>,
    /// The lease holder's last pass when it is not an exception (`with_pass`): a finished pass's Ok
    /// line, or why the pass could not be read. None when none is recorded or it stopped.
    pub pass: Option<Line>,
}

/// A line of the verdict as a surface draws it, an exception among them: the text, its Do (empty
/// for none), its level.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub level: Level,
    pub text: Shown,
    /// Its Do, as a next; empty for none.
    pub act: Shown,
    /// The page that shows the cause, a `#tab/section` link; empty for none.
    pub to: String,
    /// The runner whose Run now answers the line ([`run`]); empty for none.
    pub run: &'static str,
    /// The rail node (a `flow.json` state or arrow id) the Flow tab draws the line under; empty for
    /// a line about the verdict itself (it could not be read, or nothing is wrong).
    pub node: &'static str,
}

/// Red over amber over the rest, for picking the worst of some levels.
pub(crate) fn rank(l: Level) -> u8 {
    match l {
        Level::Red => 2,
        Level::Warn => 1,
        _ => 0,
    }
}

impl Line {
    /// An exception's line: its words and the Do, link and button its key gives.
    fn of(level: Level, text: String, key: &str) -> Line {
        Line {
            level,
            text: Shown::note(&text),
            act: Shown::next(act(key)),
            to: to(key).into(),
            run: run(key),
            node: node(key),
        }
    }

    /// A line with no Do.
    fn plain(level: Level, text: String) -> Line {
        Line {
            level,
            text: Shown::note(&text),
            act: Shown::default(),
            to: String::new(),
            run: "",
            node: "",
        }
    }

    /// The line as one sentence with its Do after it, as the Queue tabs draw it.
    pub fn said(&self) -> String {
        match self.act.full() {
            "" => format!("{}.", self.text.full()),
            act => format!("{}. {act}.", self.text.full()),
        }
    }
}

impl Verdict {
    /// Read the facts and the holder's last pass now and judge them at `now`.
    pub fn read(now: i64) -> Verdict {
        let v = match crate::prom::base().and_then(|b| crate::prom::instant(&b, &query())) {
            Ok(s) => Verdict::from_series(&s, now),
            Err(e) => Verdict {
                error: Some(Shown::note(&e)),
                ..Verdict::default()
            },
        };
        v.with_pass(
            crate::pass_health::read(&crate::pass_health::path(), now),
            now,
        )
    }

    /// The verdict with the holder's last pass judged at `now` (pass_health::says): a stopped pass is an
    /// exception that replaces the feed's cut line (cut_line) and takes the Run now off every
    /// line, since a pass started by hand stops the same way; a finished pass, or a stale stop (Pass::at), is the dispatch
    /// node's own line.
    pub fn with_pass(mut self, pass: Result<Option<Pass>, String>, now: i64) -> Verdict {
        let p = match pass {
            Ok(Some(p)) => p,
            Ok(None) => return self,
            Err(e) => {
                self.pass = Some(Line {
                    node: "dispatch",
                    ..Line::plain(Level::Warn, format!("No pass health: {e}"))
                });
                return self;
            }
        };
        self.held_by = p.held.clone();
        let (level, what) = crate::pass_health::says(&p, now);
        if !p.stopped || p.stale {
            self.pass = Some(Line {
                node: "dispatch",
                ..Line::plain(level, what)
            });
            return self;
        }
        let cannot = format!(
            "{} cannot finish a pass, so a Run now would stop the same way",
            p.host
        );
        for e in self.exceptions.iter_mut().filter(|e| !e.run.is_empty()) {
            e.run = "";
            e.act = Shown::next(&cannot);
        }
        self.exceptions
            .retain(|e| !e.text.full().ends_with(CUT_SAYS));
        self.exceptions.push(Line::of(level, what, "stopped"));
        self
    }

    /// A fact of the source host floored, None when the feed lacks it.
    pub fn get(&self, key: &str) -> Option<i64> {
        self.fact(key).map(|v| v.floor() as i64)
    }

    /// A fact of the source host as published (the load and its cap carry fractions).
    pub fn fact(&self, key: &str) -> Option<f64> {
        self.facts.get(key).copied()
    }

    /// How long dispatch has been held, 0 when it is not.
    fn held(&self) -> i64 {
        self.get("dispatch.held_s").unwrap_or(0)
    }

    /// The queue-starved watch tripped, on any branch.
    fn starved(&self) -> bool {
        self.get("watch.tripped") == Some(1)
    }

    /// The branches the queue-starved watch tripped on (`TRIPS`), `unnamed` when it tripped and the
    /// feed names none; empty when it did not trip.
    fn trips(&self) -> Vec<&'static str> {
        if !self.starved() {
            return vec![];
        }
        let t: Vec<_> = TRIPS
            .iter()
            .copied()
            .filter(|b| self.get(&format!("dispatch.starve_{b}")).unwrap_or(0) > 0)
            .collect();
        if t.is_empty() {
            vec!["unnamed"]
        } else {
            t
        }
    }

    /// The watch tripped on a dispatch branch: ready work sat with no start (or the feed does not
    /// say), so the waiting item and the gate are the starve's.
    fn starved_dispatch(&self) -> bool {
        self.trips().into_iter().any(on_dispatch)
    }

    /// The lines of the branches off dispatch's starve sentence (promote's, and a twin), in `TRIPS`
    /// order, each with its key.
    fn promote_starves(&self) -> Vec<(String, &'static str)> {
        let rows = self.get("dispatch.starve_rows").unwrap_or(0);
        self.trips()
            .into_iter()
            .filter(|t| !on_dispatch(t))
            .map(|t| (promote_says(t, rows), t))
            .collect()
    }

    /// The gate id (gates.tsv) that held the whole last pass, from the feed's `room_held_<id>`.
    fn held_gate(&self) -> Option<String> {
        self.facts
            .iter()
            .filter(|(k, v)| k.starts_with(HELD_FACT) && **v == 1.0)
            .map(|(k, _)| k[HELD_FACT.len()..].to_string())
            .next()
    }

    /// The words of the gate `k` (a gates.tsv id) that paused the last pass, with its numbers.
    fn paused_by(&self, k: &str) -> String {
        let d = |n: &str| self.get(&format!("dispatch.{n}"));
        match k {
            "pace" => format!(
                "the fleet is at its session target of {}",
                d("room_max_live").map_or("-".to_string(), |n| n.to_string())
            ),
            "units" => "every run unit here and on the workers is in use".into(),
            // The load the gate judged on the pass it held (with its recent starts), never
            // the live reading, which can sit under the cap beside the hold. A machine hold
            // with no load at hold is fleet-assess's or this machine's own check.
            "machine" => match (
                self.fact("dispatch.room_load_at_hold"),
                self.fact("dispatch.room_load_cap"),
            ) {
                (Some(l), Some(c)) => {
                    format!("load {} is over its cap of {}", one_dp(l), one_dp(c))
                }
                (Some(l), None) => format!("load {} is over its cap", one_dp(l)),
                (None, _) => "the machine check says this machine is too busy".into(),
            },
            "room" => "no account has room".into(),
            "usage" => "account usage cannot be read".into(),
            "github" => "the GitHub API budget is low or unreadable".into(),
            "hold" => "dispatch is held (agent-hold dispatch)".into(),
            "restore" => "a restore walk is reopening sessions".into(),
            "state" => {
                "the fleet state document is missing or stale, so live sessions cannot be counted"
                    .into()
            }
            _ => "a gate holds it".into(),
        }
    }

    /// The last pass ended BLOCKED: it started nothing.
    fn blocked(&self) -> bool {
        self.get("runner.blocked") == Some(1)
    }

    /// The verdict over the query's answer, judged at `now`.
    pub fn from_series(series: &[Series], now: i64) -> Verdict {
        let v = Verdict {
            facts: source_facts(series),
            ..Verdict::default()
        };
        let get = |k: &str| v.get(k);
        let d = |k: &str| get(&format!("dispatch.{k}"));
        let (mut paused, mut accounts_of) = (None, vec![]);
        let mut ex: Vec<Line> = vec![];
        let mut flag = |level: Level, what: String, key: &str| ex.push(Line::of(level, what, key));
        let (starved, blocked, held) = (v.starved_dispatch(), v.blocked(), v.held());
        let mut gate = None;
        if d("runnable").is_none() {
            let (what, key) = nofeed_says(series);
            flag(Level::Warn, what, key);
        } else {
            // The gate that stopped the last pass, in words with its numbers.
            if let Some(k) = v.held_gate() {
                paused = Some(v.paused_by(&k));
                gate = Some(k);
            }
            if gate.as_deref() == Some("room") {
                accounts_of = accounts(series);
            }
            let held_key = gate.as_deref().unwrap_or("blocked");
            // A hold is the head: how long and what it blocks. queue-starved trips on a hold (its
            // watch reads the runner's held_since), so while one stands the starve is the same
            // cause: one red sentence.
            if held > 0 {
                let p = paused
                    .clone()
                    .unwrap_or_else(|| "the last pass left ready work waiting".into());
                let level = if starved { Level::Red } else { Level::Warn };
                flag(
                    level,
                    format!("Dispatch paused {}: {p}", dur_secs(held as f64)),
                    held_key,
                );
            } else if starved {
                let (what, key) = starve_says(&paused, held_key, &v.trips());
                flag(Level::Red, what, key);
            } else if blocked {
                let p = paused.as_ref().map_or(String::new(), |p| format!(": {p}"));
                flag(
                    Level::Warn,
                    format!("The last pass started nothing{p}"),
                    held_key,
                );
            }
            v.promote_starves()
                .into_iter()
                .for_each(|(what, key)| flag(Level::Red, what, key));
            if get("runner.failed") == Some(1) {
                flag(
                    Level::Red,
                    "The fleet-dispatch runner failed".into(),
                    "failed",
                );
            }
            match d("last_pass_epoch") {
                None => flag(Level::Red, "No dispatch pass on record".into(), "late"),
                Some(p) if now - p > PASS_LATE_SECS => flag(
                    Level::Red,
                    format!("No dispatch pass in {}", dur_secs((now - p) as f64)),
                    "late",
                ),
                Some(_) => {}
            }
            let flapping = d("flapping_items").unwrap_or(0);
            if flapping > 0 {
                flag(
                    Level::Warn,
                    format!("{flapping} item(s) flapping: a writer undoes reap's moves"),
                    "flapping",
                );
            }
            if let Some((level, what, key)) = cut_line(d("passes_cut"), d("runnable")) {
                flag(level, what, key);
            }
        }
        let unhandled = get("shepherd.unhandled").unwrap_or(0);
        if unhandled > 0 {
            flag(
                Level::Warn,
                format!("{unhandled} shepherd due line(s) unhandled"),
                "shepherd",
            );
        }
        Verdict {
            exceptions: ex,
            paused: paused.map(|p| Shown::note(&p)),
            accounts: accounts_of,
            ..v
        }
    }

    /// The worst exception's index, the first of the worst level.
    pub fn head(&self) -> Option<usize> {
        let top = self.exceptions.iter().map(|e| rank(e.level)).max()?;
        self.exceptions.iter().position(|e| rank(e.level) == top)
    }

    /// The level the queue wears: the worst exception's, ok with none, amber with no read unless a
    /// stopped pass is red.
    pub fn level(&self) -> Level {
        let worst = self.head().map(|i| self.exceptions[i].level);
        match (worst, self.error.is_some()) {
            (Some(Level::Red), _) => Level::Red,
            (_, true) => Level::Warn,
            (w, false) => w.unwrap_or(Level::Ok),
        }
    }

    /// The lines every surface draws, each a sentence, in order: the head (the worst exception, or
    /// "Flowing"), the item a hold or starve keeps waiting (from `ready`, the start order, built only
    /// when something waits), each other exception, the gate that paused a pass nothing else names,
    /// each account with no room, and the holder's finished pass. A gate pause that starved the queue
    /// is one line: the gate, then the item.
    pub fn lines<R: std::borrow::Borrow<crate::bar::Ready>>(
        &self,
        ready: impl FnOnce() -> R,
    ) -> Vec<Line> {
        if let Some(e) = &self.error {
            // The pass is read from the store, so it still stands when Prometheus does not.
            let mut out = vec![Line::plain(
                Level::Warn,
                format!("No flow verdict: {}", e.full()),
            )];
            out.extend(self.exceptions.iter().cloned());
            out.extend(self.pass.clone());
            return out;
        }
        let head = self.head();
        let starved = self.starved_dispatch();
        let gate_line = self.gate_starve();
        let item = self.stalled_item(ready, gate_line.is_some());
        let (shown, folded) = fold_item(&self.exceptions, gate_line.as_deref(), item.as_deref());
        let mut out = vec![head.map_or(Line::plain(Level::Ok, "Flowing".into()), |i| {
            shown[i].clone()
        })];
        if let Some(text) = item.filter(|_| !folded) {
            let level = if starved { Level::Red } else { Level::Warn };
            out.push(Line {
                to: UP_NEXT.into(),
                node: "dispatch",
                ..Line::plain(level, text)
            });
        }
        out.extend(
            shown
                .into_iter()
                .enumerate()
                .filter(|(i, _)| Some(*i) != head)
                .map(|(_, e)| e),
        );
        if let Some(p) = &self.paused {
            // A hold, a BLOCKED pass or a starve already said its gate.
            if self.held() == 0 && !self.blocked() && !starved {
                out.push(Line {
                    to: UP_NEXT.into(),
                    node: "dispatch",
                    ..Line::plain(Level::Warn, format!("Paused: {}", p.full()))
                });
            }
        }
        // An account name stays as it is written: a clean takes a lead like `max-2:` for an id.
        out.extend(self.accounts.iter().map(|(a, why)| Line {
            text: Shown::note_led(a, Shown::note(&format!("no room, {why}")).full()),
            to: "#costs/limits".into(),
            node: "dispatch",
            ..Line::plain(Level::Nodata, String::new())
        }));
        out.extend(self.pass.clone());
        out
    }

    /// The line `from_series` raised for a gate pause that starved the queue (no hold), when one did.
    fn gate_starve(&self) -> Option<String> {
        let gate = self.paused.as_ref().map(Shown::full);
        gate.filter(|_| self.starved_dispatch() && self.held() == 0)
            .map(gate_pause)
    }

    /// The item a hold, a starve or a BLOCKED pass keeps waiting, named only then; `fold` words it
    /// "ready", for the gate line it joins.
    fn stalled_item<R: std::borrow::Borrow<crate::bar::Ready>>(
        &self,
        ready: impl FnOnce() -> R,
        fold: bool,
    ) -> Option<String> {
        let starved = self.starved_dispatch();
        let stalled = self.held() > 0 || starved || self.blocked();
        if self.get("dispatch.runnable").is_none() || !stalled {
            return None;
        }
        let verb = if fold { "ready" } else { "waiting" };
        self.waiting(ready().borrow(), starved, verb)
    }

    /// The urgent item kept waiting (or with a starve, the oldest high one when no urgent item
    /// is ready), by name from the start order, else by the feed's oldest urgent age.
    fn waiting(&self, ready: &crate::bar::Ready, starved: bool, verb: &str) -> Option<String> {
        let pick = ready
            .items
            .iter()
            .find(|i| i.priority == "urgent")
            .or_else(|| {
                starved
                    .then(|| ready.items.iter().find(|i| i.priority == "high"))
                    .flatten()
            });
        if let Some(i) = pick {
            let p = if i.priority == "urgent" {
                "Urgent"
            } else {
                "High"
            };
            let what = match (i.kind.as_str(), i.area.as_str()) {
                ("", _) => i.title.full().to_string(),
                (k, "") => format!("{k}: {}", i.title.full()),
                (k, a) => format!("{k}({a}): {}", i.title.full()),
            };
            return Some(format!("{p} item {verb} {}: {what}", dur_min(i.ready_min)));
        }
        self.get("dispatch.oldest_urgent_s")
            .map(|s| format!("Urgent item {verb} {}", dur_secs(s as f64)))
    }
}

/// The facts by `<kind>.<key>` of the host whose pass ran last; with no pass on record anywhere,
/// every host's, by their max. A second scrape of one host counts once (the max).
fn source_facts(series: &[Series]) -> BTreeMap<String, f64> {
    let mut all: Vec<(String, String, f64)> = vec![];
    for s in series {
        let (Some(t), Some(name), Some(v)) = (
            s.labels.get("topic"),
            s.labels
                .get("__name__")
                .and_then(|n| n.strip_prefix("mqtt_")),
            s.value,
        ) else {
            continue;
        };
        let Some(rest) = t.strip_prefix("agents_") else {
            continue;
        };
        let Some((host, kind)) = KINDS.iter().find_map(|(topic, kind)| {
            rest.strip_suffix(topic)
                .and_then(|h| h.strip_suffix('_'))
                .filter(|h| !h.is_empty())
                .map(|h| (h, *kind))
        }) else {
            continue;
        };
        all.push((host.to_string(), format!("{kind}.{name}"), v));
    }
    let src = all
        .iter()
        .filter(|(_, k, _)| k == "dispatch.last_pass_epoch")
        .max_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(h, _, _)| h.clone());
    let mut out = BTreeMap::new();
    for (h, k, v) in all {
        if src.as_ref().is_some_and(|s| *s != h) {
            continue;
        }
        let e = out.entry(k).or_insert(v);
        *e = (*e).max(v);
    }
    out
}

/// Each claude account with no room and its reasons (`a+b`), from the textfile's series.
fn accounts(series: &[Series]) -> Vec<(String, String)> {
    let mut by: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for s in series.iter().filter(|s| {
        s.label("__name__") == "claude_account_room_reason"
            && matches!(s.label("kind"), "" | "claude")
    }) {
        by.entry(s.label("account").to_string())
            .or_default()
            .insert(s.label("reason").to_string());
    }
    by.into_iter()
        .map(|(a, r)| (a, r.into_iter().collect::<Vec<_>>().join("+")))
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::bar::{BarItem, Ready};

    const NOW: i64 = 100_000;

    /// A healthy queue on h1 (39 ready, last pass 3m ago), with `kv` applied: `topic.key=value`,
    /// a `<host>:` prefix for another host, `dup:` for a second scrape of h1, `-` drops it, and
    /// `acct:<name>.<reason>` an account's room reason, `probe:<id>` a `PROBES` count.
    fn feed(kv: &[&str]) -> Vec<Series> {
        let mut m: BTreeMap<String, f64> = [
            ("summary_dispatch.runnable", 39.0),
            ("summary_dispatch.runnable_urgent", 32.0),
            ("summary_dispatch.oldest_urgent_s", 46758.0),
            ("summary_dispatch.last_pass_epoch", (NOW - 180) as f64),
            ("summary_dispatch.room_max_live", 24.0),
            ("summary_dispatch.room_load", 27.4),
            ("summary_dispatch.room_load_cap", 36.0),
            ("runner_fleet_dispatch.failed", 0.0),
            ("runner_fleet_dispatch.blocked", 0.0),
            ("watch_queue_starved.tripped", 0.0),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
        for a in kv {
            let (k, v) = a.split_once('=').unwrap();
            if v == "-" {
                m.remove(k);
            } else {
                m.insert(k.into(), v.parse().unwrap());
            }
        }
        m.into_iter()
            .map(|(k, v)| {
                let mut l = BTreeMap::new();
                if let Some(acct) = k.strip_prefix("acct:") {
                    let (name, reason) = acct.split_once('.').unwrap();
                    l.insert("__name__".into(), "claude_account_room_reason".into());
                    l.insert("account".into(), name.into());
                    l.insert("reason".into(), reason.into());
                    return Series {
                        labels: l,
                        value: Some(v),
                        points: vec![],
                    };
                }
                if let Some(id) = k.strip_prefix("probe:") {
                    l.insert("probe".into(), id.into());
                    return Series {
                        labels: l,
                        value: Some(v),
                        points: vec![],
                    };
                }
                let (host, k) = match k.split_once(':') {
                    Some(("dup", k)) => ("h1", k),
                    Some((h, k)) => (h, k),
                    None => ("h1", k.as_str()),
                };
                let (topic, name) = k.split_once('.').unwrap();
                l.insert("__name__".into(), format!("mqtt_{name}"));
                l.insert("topic".into(), format!("agents_{host}_main_{topic}"));
                Series {
                    labels: l,
                    value: Some(v),
                    points: vec![],
                }
            })
            .collect()
    }

    pub(crate) fn judge(kv: &[&str]) -> Verdict {
        Verdict::from_series(&feed(kv), NOW)
    }

    fn texts(v: &Verdict, ready: &Ready) -> Vec<String> {
        v.lines(|| ready)
            .iter()
            .map(|l| {
                if l.act.is_empty() {
                    l.text.full().to_string()
                } else {
                    format!("{} | {}", l.text.full(), l.act.full())
                }
            })
            .collect()
    }

    fn ready(items: &[(&str, &str, i64)]) -> Ready {
        Ready {
            total: items.len(),
            urgent: 0,
            high: 0,
            items: items
                .iter()
                .map(|(p, t, m)| BarItem {
                    priority: p.to_string(),
                    kind: "fix".into(),
                    area: "waybar".into(),
                    title: crate::display::Shown::name(t),
                    ready_min: Some(*m),
                    ..BarItem::default()
                })
                .collect(),
        }
    }

    #[test]
    fn a_moving_queue_is_flowing_and_ok() {
        let v = judge(&[]);
        assert_eq!(v.level(), Level::Ok);
        assert_eq!(texts(&v, &Ready::default()), ["Flowing"]);
    }

    #[test]
    fn a_hold_heads_with_how_long_and_its_gate_said_once_with_the_urgent_item_waiting() {
        let v = judge(&[
            "summary_dispatch.held_s=7200",
            "summary_dispatch.room_held_machine=1",
            "summary_dispatch.room_load_at_hold=37.6",
        ]);
        assert_eq!(v.level(), Level::Warn);
        assert_eq!(
            texts(&v, &ready(&[("high", "art", 5), ("urgent", "hovers", 20)])),
            [
                "Dispatch paused 2h00m: load 37.6 is over its cap of 36 | See the fleet-pace skill",
                "Urgent item waiting 20m: fix(waybar): hovers",
            ]
        );
    }

    #[test]
    fn a_machine_hold_with_no_judged_load_on_the_feed_prints_no_live_reading_beside_it() {
        // 2026-11-23: "load 11 is over its cap of 25", the live reading beside a hold on 11 plus
        // the recent starts' load. The feed carries the judged load only when the machine gate
        // held on load; without it the hold is the machine check's (fleet-assess, memory).
        let v = judge(&[
            "summary_dispatch.held_s=600",
            "summary_dispatch.room_held_machine=1",
            "summary_dispatch.room_load=11",
            "summary_dispatch.room_load_cap=25.2",
        ]);
        assert_eq!(
            texts(&v, &Ready::default())[0],
            "Dispatch paused 10m: the machine check says this machine is too busy | See the fleet-pace skill"
        );
    }

    #[test]
    fn a_hold_that_trips_queue_starved_is_one_red_line_and_names_a_high_item_with_no_urgent() {
        let v = judge(&[
            "summary_dispatch.held_s=600",
            "watch_queue_starved.tripped=1",
        ]);
        assert_eq!(v.level(), Level::Red);
        let l = v.lines(|| ready(&[("high", "art", 135)]));
        assert_eq!(l.len(), 2);
        assert_eq!(
            l[0].text,
            "Dispatch paused 10m: the last pass left ready work waiting"
        );
        assert_eq!(
            l[0].act,
            "Run agentctl start fleet-dispatch, then read its verdicts"
        );
        assert_eq!(
            (l[1].level, l[1].text.full()),
            (Level::Red, "High item waiting 2h15m: fix(waybar): art")
        );
    }

    #[test]
    fn a_gate_pause_that_starved_the_queue_is_one_line_with_the_gates_do_and_no_paused_line() {
        // 2026-12-02 live: load 26.5 over a cap of 19.8, no hold, queue-starved tripped. It read
        // three lines (the starve, the item, "Paused: load"), and the starve's Do (run
        // fleet-dispatch) cannot help while a gate holds.
        let kv = [
            "summary_dispatch.room_held_machine=1",
            "summary_dispatch.room_load_at_hold=26.5",
            "summary_dispatch.room_load_cap=19.8",
            "watch_queue_starved.tripped=1",
        ];
        let v = judge(&kv);
        assert_eq!(v.level(), Level::Red);
        let l = v.lines(|| ready(&[("high", "lab room with nerds", 977)]));
        assert_eq!(l.len(), 1, "{l:?}");
        assert_eq!(
            l[0].text,
            "Dispatch paused: load 26.5 is over its cap of 19.8. High item ready 16h17m: fix(waybar): lab room with nerds"
        );
        assert_eq!(l[0].act, "See the fleet-pace skill");
        assert_eq!(
            (l[0].level, l[0].run, l[0].node),
            (Level::Red, "", "dispatch")
        );
        // with no item to name, the gate alone is still the one line
        assert_eq!(
            texts(&v, &Ready::default()),
            ["Dispatch paused: load 26.5 is over its cap of 19.8. Urgent item ready 12h59m | See the fleet-pace skill"]
        );
        // NEGATIVE CONTROL: with no gate the starve keeps its own words, Do and Run now
        let none = judge(&[
            "watch_queue_starved.tripped=1",
            "summary_dispatch.starve_item=1",
        ]);
        let l = none.lines(|| ready(&[("high", "art", 135)]));
        assert_eq!(l.len(), 2);
        assert_eq!(
            l[0].text,
            "An urgent or high item sat ready too long, and nothing started it"
        );
        assert_eq!(l[0].run, "fleet-dispatch");
        assert_eq!(l[1].text, "High item waiting 2h15m: fix(waybar): art");
    }

    #[test]
    fn a_rows_trip_is_promotes_line_with_its_count_and_do_and_names_no_waiting_item() {
        // 2026-12-07 09:02 PT: queue-starved tripped on 13 unowned board rows while dispatch
        // started 15 items, and the hub said an urgent or high item sat ready, with a dispatch
        // pass as its Do.
        let kv = [
            "watch_queue_starved.tripped=1",
            "summary_dispatch.starve_rows=13",
        ];
        let v = judge(&kv);
        assert_eq!(v.level(), Level::Red);
        let l = v.lines(|| ready(&[("high", "art", 135)]));
        assert_eq!(l.len(), 1, "{l:?}");
        assert_eq!(
            l[0].said(),
            "13 board row(s) stuck: unowned two passes with no route move, or on a gate that never clears. Run fleet-dispatch row-state --dry-run."
        );
        assert_eq!(
            (l[0].node, l[0].to.as_str(), l[0].run),
            ("promote", BACKLOG, "")
        );
        // A gate that paused the pass is no cause of a rows trip: it stays its own amber line.
        let paused = judge(&[kv[0], kv[1], "summary_dispatch.room_held_pace=1"]);
        assert_eq!(
            texts(&paused, &Ready::default()),
            [
                "13 board row(s) stuck: unowned two passes with no route move, or on a gate that never clears | Run fleet-dispatch row-state --dry-run",
                "Paused: the fleet is at its session target of 24",
            ]
        );
    }

    #[test]
    fn a_twin_trip_is_its_own_red_dispatch_line_past_a_gate() {
        // A twin (fix-queue-twin-item-write) is named on its own red dispatch line, never as
        // "unnamed", and a gate that paused the pass does not swallow it.
        let twin = judge(&[
            "watch_queue_starved.tripped=1",
            "summary_dispatch.starve_twin=1",
            "summary_dispatch.room_held_pace=1",
        ]);
        let l = twin.lines(Ready::default);
        let t = l
            .iter()
            .find(|l| l.text.full().contains("two active files"))
            .unwrap_or_else(|| panic!("{l:?}"));
        assert_eq!(
            (t.level, t.act.full(), t.node, t.to.as_str()),
            (
                Level::Red,
                "Run fleet-dispatch starved",
                "dispatch",
                UP_NEXT
            )
        );
        assert!(
            !l.iter()
                .any(|l| l.text.full().contains("does not say on what")),
            "{l:?}"
        );
    }

    #[test]
    fn a_held_fill_trip_is_promotes_line_never_unnamed() {
        // 2026-12-08: 33 passes held their fill on a board behind origin while the queue drained.
        let fill = judge(&[
            "watch_queue_starved.tripped=1",
            "summary_dispatch.starve_fill=1",
        ]);
        let l = fill.lines(Ready::default);
        assert_eq!(
            (l[0].text.full(), l[0].act.full(), l[0].node),
            (
                "The fill held pass after pass on a board behind origin, with rows to pick",
                "Run store-sync, which says why the store cannot reach origin",
                "promote"
            )
        );
    }

    #[test]
    fn a_failing_starts_trip_leads_dispatchs_line_never_unnamed() {
        // 2026-12-12: a guessed 90 s deadline failed 264 starts while some still went.
        let f = judge(&[
            "watch_queue_starved.tripped=1",
            "summary_dispatch.starve_failing=1",
            "summary_dispatch.starve_item=1",
        ]);
        let l = f.lines(Ready::default);
        assert_eq!(
            (l[0].text.full(), l[0].act.full(), l[0].node),
            (
                "Dispatch starts are failing: more failed than started in the window",
                "Run agentctl logs fleet-dispatch",
                "dispatch"
            )
        );
    }

    #[test]
    fn a_stalled_trip_is_its_own_line_beside_the_slots_pause() {
        // 2026-12-15: idle landers held about 30 of 39 slots and dispatch at its target started nothing.
        let s = judge(&[
            "watch_queue_starved.tripped=1",
            "summary_dispatch.starve_stalled=1",
            "summary_dispatch.room_held_pace=1",
        ]);
        let l = s.lines(Ready::default);
        let t = l
            .iter()
            .find(|l| l.text.full().contains("STALLED"))
            .unwrap_or_else(|| panic!("{l:?}"));
        assert_eq!(
            (t.level, t.act.full(), t.node, t.to.as_str()),
            (
                Level::Red,
                "Run fleet-sessions close",
                "running",
                "#sessions/shepherd"
            )
        );
        assert!(
            !l.iter()
                .any(|l| l.text.full().contains("does not say on what")),
            "{l:?}"
        );
    }

    #[test]
    fn a_failing_row_state_write_is_promotes_line_never_unnamed() {
        // ar-9357: a write that fails every pass leaves starved no record to name rows from.
        let rs = judge(&[
            "watch_queue_starved.tripped=1",
            "summary_dispatch.starve_rowstate=1",
        ]);
        let l = rs.lines(Ready::default);
        assert_eq!(
            (l[0].text.full(), l[0].act.full(), l[0].node),
            (
                "The row-state record failed to write on every pass, so no stuck row can be named",
                "Run fleet-dispatch row-state --dry-run",
                "promote"
            )
        );
    }

    #[test]
    fn each_promote_branch_rides_promote_and_an_item_trip_leads_on_dispatch() {
        let kv = [
            "watch_queue_starved.tripped=1",
            "summary_dispatch.starve_rows=13",
        ];
        // Low water and unjudged rows are promote's too.
        let low = judge(&[kv[0], "summary_dispatch.starve_low=1"]);
        let l = low.lines(Ready::default);
        assert_eq!(
            (l[0].text.full(), l[0].act.full(), l[0].node),
            (
                "Up next ran low with rows to pick and no start",
                "Run fleet-dispatch headroom",
                "promote"
            )
        );
        let unjudged = judge(&[kv[0], "summary_dispatch.starve_unjudged=1"]);
        assert_eq!(unjudged.lines(Ready::default)[0].node, "promote");
        // An item trip beside a rows trip: dispatch's line leads, promote's follows.
        let both = judge(&[kv[0], kv[1], "summary_dispatch.starve_item=1"]);
        let l = both.lines(Ready::default);
        assert_eq!(
            l.iter().map(|l| (l.level, l.node)).collect::<Vec<_>>(),
            [
                (Level::Red, "dispatch"),
                (Level::Red, "dispatch"),
                (Level::Red, "promote")
            ],
            "{l:?}"
        );
        assert_eq!(
            l[0].text,
            "An urgent or high item sat ready too long, and nothing started it"
        );
        // NEGATIVE CONTROL: a record that says nothing tripped is the watch's word against the
        // feed: said as such on dispatch, never as an urgent item.
        let unnamed = judge(&[kv[0]]);
        assert_eq!(
            texts(&unnamed, &Ready::default())[0],
            "The queue-starved watch tripped, and the feed does not say on what | Run fleet-dispatch starved"
        );
        // and no trip, no starve line, whatever the stale record says
        assert_eq!(
            texts(
                &judge(&["summary_dispatch.starve_rows=13"]),
                &Ready::default()
            ),
            ["Flowing"]
        );
    }

    #[test]
    fn with_no_ready_item_by_name_the_wait_is_the_feeds_oldest_urgent_age() {
        let v = judge(&["runner_fleet_dispatch.blocked=1"]);
        assert_eq!(
            texts(&v, &Ready::default()),
            [
                "The last pass started nothing | Run agentctl start fleet-dispatch, then read its verdicts",
                "Urgent item waiting 12h59m",
            ]
        );
    }

    #[test]
    fn the_worst_exception_leads_and_the_rest_follow_in_raise_order() {
        let v = judge(&[
            "summary_dispatch.flapping_items=2",
            "summary_dispatch.passes_cut=3",
            "summary_dispatch.runnable=5",
            "runner_fleet_dispatch.failed=1",
            "summary_shepherd.unhandled=1",
        ]);
        assert_eq!(
            texts(&v, &Ready::default()),
            [
                "The fleet-dispatch runner failed | Run agentctl logs fleet-dispatch",
                "2 item(s) flapping: a writer undoes reap's moves | Run agentctl logs fleet-dispatch",
                "The last 3 pass(es) were stopped before starting anything | Run agentctl logs fleet-dispatch",
                "1 shepherd due line(s) unhandled | Use the shepherd skill, triage",
            ]
        );
    }

    #[test]
    fn passes_cut_before_their_start_step_are_red_and_replace_the_cut_line() {
        let v = judge(&[
            "summary_dispatch.passes_cut=4",
            "summary_dispatch.could_start=11",
            "summary_dispatch.runnable=12",
        ]);
        assert_eq!(
            texts(&v, &Ready::default()),
            [
                "The last 4 pass(es) were stopped before starting anything | Run agentctl logs fleet-dispatch",
            ]
        );
        assert_eq!(v.exceptions[0].level, Level::Red);
        // NEGATIVE CONTROL: with no pass cut, a could_start count raises no line: it is what the next pass starts (ar-10156).
        let room = judge(&[
            "summary_dispatch.passes_cut=0",
            "summary_dispatch.could_start=11",
            "summary_dispatch.runnable=12",
        ]);
        assert_eq!(texts(&room, &Ready::default()), ["Flowing"]);
        // NEGATIVE CONTROL: cut passes with no runnable work held no start back, so say nothing.
        let idle = judge(&[
            "summary_dispatch.passes_cut=2",
            "summary_dispatch.runnable=0",
        ]);
        assert_eq!(texts(&idle, &Ready::default()), ["Flowing"]);
    }

    #[test]
    fn a_late_or_missing_pass_is_red() {
        let late = judge(&[&format!(
            "summary_dispatch.last_pass_epoch={}",
            NOW - 3 * 3600
        )]);
        assert_eq!(late.exceptions[0].text, "No dispatch pass in 3h00m");
        assert_eq!(late.level(), Level::Red);
        let none = judge(&["summary_dispatch.last_pass_epoch=-"]);
        assert_eq!(none.exceptions[0].text, "No dispatch pass on record");
    }

    #[test]
    fn a_gate_with_work_still_flowing_is_an_amber_paused_line_and_names_each_account() {
        let v = judge(&[
            "summary_dispatch.room_held_room=1",
            "acct:work.weekly=1",
            "acct:work.five_hour=1",
            "acct:home.weekly=1",
        ]);
        assert_eq!(v.level(), Level::Ok);
        assert_eq!(
            texts(&v, &Ready::default()),
            [
                "Flowing",
                "Paused: no account has room",
                "home: no room, weekly",
                "work: no room, five_hour+weekly",
            ]
        );
    }

    #[test]
    fn no_dispatch_numbers_with_every_link_up_is_one_amber_line_with_the_publisher_to_check() {
        let v = judge(&[
            "summary_dispatch.runnable=-",
            "probe:mqtt=900",
            "probe:fresh=40",
            "probe:live=40",
        ]);
        assert_eq!(
            texts(&v, &Ready::default()),
            ["No dispatch numbers on the feed: no host sent summary_dispatch in 20 min | Run systemctl --user status agent-mqtt-publish.timer"]
        );
        assert_eq!(v.level(), Level::Warn);
    }

    /// 2026-12-18 00:50 (ar-10348): Prometheus held no mqtt_* series while agent-mqtt-publish sent
    /// 381 messages, and the line sent the reader to the healthy publisher. Each broken link of the
    /// chain is named instead, the first one down winning.
    #[test]
    fn no_dispatch_numbers_names_the_first_link_into_prometheus_that_is_down() {
        let said = |kv: &[&str]| {
            let v = judge(&[&["summary_dispatch.runnable=-"], kv].concat());
            assert_eq!(v.exceptions.len(), 1, "{:?}", v.exceptions);
            texts(&v, &Ready::default()).remove(0)
        };
        let exporter = said(&["probe:mqtt=0", "probe:fresh=0", "probe:live=0"]);
        assert_eq!(
            exporter,
            "No dispatch numbers on the feed: Prometheus holds no mqtt_* series | Run kubectl -n mqtt2prom get pods, then see home-config apps/monitoring/README.md for how its series reach Prometheus"
        );
        assert!(!exporter.contains("agent-mqtt-publish"), "{exporter}");
        let publisher = said(&["probe:mqtt=900", "probe:fresh=0", "probe:live=0"]);
        assert!(
            publisher.starts_with("No dispatch numbers on the feed: no agents topic reached Prometheus in 20 min | Run systemctl --user status agent-mqtt-publish.timer"),
            "{publisher}"
        );
        let rule = said(&["probe:mqtt=900", "probe:fresh=40", "probe:live=0"]);
        assert!(
            rule.contains("no cc:agents_topic_live")
                && rule.contains("prometheus-rules-command-center.yaml"),
            "{rule}"
        );
        // NEGATIVE CONTROL: with the numbers on the feed no probe is read, even one that is down.
        let v = judge(&["probe:mqtt=0"]);
        assert!(
            v.exceptions
                .iter()
                .all(|e| !e.text.full().starts_with("No dispatch numbers")),
            "{:?}",
            v.exceptions
        );
    }

    #[test]
    fn prometheus_unread_is_one_amber_line_never_flowing() {
        let v = Verdict {
            error: Some(Shown::note("CC_PROM_URL is not set")),
            ..Verdict::default()
        };
        assert_eq!(v.level(), Level::Warn);
        assert_eq!(
            texts(&v, &Ready::default()),
            ["No flow verdict: CC_PROM_URL is not set"]
        );
    }

    #[test]
    fn the_host_whose_pass_ran_last_is_the_source_and_a_stale_hosts_series_are_dropped() {
        let v = judge(&[
            "h2:summary_dispatch.runnable=622",
            "h2:summary_dispatch.last_pass_epoch=1000",
            "h2:runner_fleet_dispatch.failed=1",
            "h2:summary_dispatch.flapping_items=4",
            "dup:summary_dispatch.runnable=39",
        ]);
        assert_eq!(v.get("dispatch.runnable"), Some(39));
        assert_eq!(v.level(), Level::Ok, "{:?}", v.exceptions);
        // Negative control: the newer pass wins even with the smaller queue.
        let w = judge(&[
            "h2:summary_dispatch.runnable=5",
            &format!("h2:summary_dispatch.last_pass_epoch={}", NOW - 10),
        ]);
        assert_eq!(w.get("dispatch.runnable"), Some(5));
        assert_eq!(w.get("dispatch.room_max_live"), None);
    }

    #[test]
    fn with_no_pass_on_record_anywhere_every_host_counts_by_the_max() {
        let v = judge(&[
            "summary_dispatch.last_pass_epoch=-",
            "h2:summary_dispatch.runnable=50",
        ]);
        assert_eq!(v.get("dispatch.runnable"), Some(50));
        assert_eq!(v.exceptions[0].text, "No dispatch pass on record");
    }

    #[test]
    fn the_query_reads_the_four_topics_and_fresh_account_reasons() {
        let q = query();
        for t in [
            "summary_dispatch",
            "runner_fleet_dispatch",
            "watch_queue_starved",
            "summary_shepherd",
            "cc:agents_topic_live",
            "claude_account_room_reason",
            "< 2700",
            "count(mqtt_message_total) or vector(0), \"probe\", \"mqtt\"",
            "\"probe\", \"fresh\"",
            "count(cc:agents_topic_live) or vector(0), \"probe\", \"live\"",
        ] {
            assert!(q.contains(t), "{t} not in {q}");
        }
    }

    #[test]
    fn each_line_names_the_rail_node_it_is_drawn_under_and_a_verdict_about_itself_names_none() {
        let v = judge(&[
            "summary_dispatch.held_s=600",
            "watch_queue_starved.tripped=1",
        ]);
        let l = v.lines(|| ready(&[("high", "art", 135)]));
        assert!(l.len() > 1);
        assert!(l.iter().all(|l| l.node == "dispatch"), "{l:?}");
        // NEGATIVE CONTROL: the shepherd's triage is the running sessions', and an unread or
        // quiet verdict belongs to no node.
        assert_eq!(node("shepherd"), "running");
        assert_eq!(judge(&[]).lines(Ready::default)[0].node, "");
        let unread = Verdict {
            error: Some(Shown::note("down")),
            ..Verdict::default()
        };
        assert_eq!(unread.lines(Ready::default)[0].node, "");
    }

    /// The verdict over `kv` with the holder's last pass read from `steps`, judged at that pass's
    /// end plus `after` seconds.
    fn with_steps(kv: &[&str], steps: &str, after: i64) -> Verdict {
        let p = crate::pass_health::last(steps).unwrap();
        let now = p.epoch.unwrap() + after;
        judge(kv).with_pass(Ok(Some(p.at(now))), now)
    }

    #[test]
    fn a_holder_whose_passes_stop_in_a_row_is_red_and_its_run_now_is_withdrawn() {
        let stops = crate::pass_health::tests::STOPPED_ON_HEL1;
        let cut = [
            "runner_fleet_dispatch.blocked=1",
            "summary_dispatch.passes_cut=4",
            "summary_dispatch.could_start=11",
            "summary_dispatch.runnable=12",
        ];
        let v = with_steps(&cut, stops, 60);
        assert_eq!(v.level(), Level::Red);
        // The store's stopped line says what the feed's cut line says, with its step, so only it shows.
        assert!(!texts(&v, &Ready::default())
            .iter()
            .any(|t| t.contains(CUT_SAYS)));
        let l = v.lines(Ready::default);
        assert_eq!(
            l[0].text.full(),
            "ctl-hel1's last 4 dispatch passes were stopped before they ended: the last ran 30m, 1m ago, slowest step reap sessions 12m"
        );
        assert_eq!((l[0].node, l[0].run), ("dispatch", ""));
        assert_eq!(l[0].to, "#sessions/runners");
        let blocked = l
            .iter()
            .find(|l| l.text.full() == "The last pass started nothing")
            .unwrap();
        assert_eq!(blocked.run, "");
        assert_eq!(
            blocked.act.full(),
            "ctl-hel1 cannot finish a pass, so a Run now would stop the same way"
        );
        // NEGATIVE CONTROL: with no pass read, the same blocked line keeps its Run now.
        let alone = judge(&["runner_fleet_dispatch.blocked=1"]).with_pass(Ok(None), NOW);
        assert_eq!(alone.lines(Ready::default)[0].run, "fleet-dispatch");
        assert!(alone.pass.is_none());
    }

    #[test]
    fn one_stopped_pass_is_amber_with_its_age() {
        let one: Vec<_> = crate::pass_health::tests::STOPPED_ON_HEL1
            .lines()
            .take(2)
            .collect();
        let v = with_steps(&[], &one.join("\n"), 300);
        assert_eq!(v.level(), Level::Warn);
        assert_eq!(
            texts(&v, &Ready::default()),
            ["ctl-hel1's last dispatch pass was stopped at 30m, 5m ago, slowest step reap settle-after 9m | Run agentctl logs fleet-dispatch"]
        );
    }

    #[test]
    fn a_stop_older_than_the_pass_cadence_is_amber_and_keeps_run_now() {
        let stops = crate::pass_health::tests::STOPPED_ON_HEL1;
        let v = with_steps(
            &["runner_fleet_dispatch.blocked=1"],
            stops,
            PASS_LATE_SECS + 60,
        );
        let l = v.lines(Ready::default);
        assert_eq!(l[0].text.full(), "The last pass started nothing");
        assert_eq!(l[0].run, "fleet-dispatch");
        let p = v.pass.as_ref().unwrap();
        assert_eq!((p.level, p.node), (Level::Warn, "dispatch"));
        assert_eq!(
            p.text.full(),
            "ctl-hel1's last dispatch pass, 46m ago, was stopped at 30m, slowest step reap sessions 12m; no pass has ended since"
        );
        // NEGATIVE CONTROL: the same stops inside the cadence withdraw the Run now.
        let fresh = with_steps(&["runner_fleet_dispatch.blocked=1"], stops, PASS_LATE_SECS);
        assert_eq!(fresh.lines(Ready::default)[1].run, "");
    }

    #[test]
    fn a_finished_pass_is_an_ok_line_after_flowing() {
        let fin = r#"{"ts":"2026-12-17T13:30:00-08:00","host":"razer-laptop","secs":257,"stopped":false,"steps":"reap rows 1s","open":0,"outcome":"NOOP","gate":"at the pace target","started":3}"#;
        let v = with_steps(&[], fin, 180);
        assert_eq!(v.level(), Level::Ok);
        assert_eq!(
            texts(&v, &Ready::default()),
            [
                "Flowing",
                "Last pass on razer-laptop 3m ago: ran 4m, NOOP (at the pace target), 3 started"
            ]
        );
        assert_eq!(v.lines(Ready::default)[1].node, "dispatch");
    }

    #[test]
    fn the_pass_still_stands_and_a_stop_stays_red_when_prometheus_is_unread() {
        let unread = Verdict {
            error: Some(Shown::note("down")),
            ..Verdict::default()
        };
        let stops = crate::pass_health::tests::STOPPED_ON_HEL1;
        let p = crate::pass_health::last(stops).unwrap();
        let now = p.epoch.unwrap() + 60;
        let v = unread.clone().with_pass(Ok(Some(p.at(now))), now);
        assert_eq!(v.level(), Level::Red);
        let l = v.lines(Ready::default);
        assert_eq!(l[0].text.full(), "No flow verdict: down");
        assert!(l[1]
            .text
            .full()
            .starts_with("ctl-hel1's last 4 dispatch passes"));
        // An unreadable file is an amber line of its own, never a silent gap.
        let v = unread.with_pass(Err("pass-steps.jsonl: denied".into()), NOW);
        assert_eq!(v.level(), Level::Warn);
        assert_eq!(
            v.lines(Ready::default)[1].text.full(),
            "No pass health: pass-steps.jsonl: denied"
        );
    }
}
