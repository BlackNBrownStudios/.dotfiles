//! The Alerts tab, both surfaces: what is firing, who owns its fix, what fired lately and every
//! watch. It joins readers that already exist and keeps no store of its own:
//!
//! - `infra::gather` (the caller's, already cached): the health chips, `cc:red_now` and the
//!   machinery's own reds (down runners, stuck runs, the exporter and GitHub);
//! - `fleet::runner::every_watch`: every Sentinel watch, its state files, pause and quarantine;
//! - `reds::read` (`fleet-bench reds --json`, the caller's, cached): the fix item queued for
//!   each red;
//! - the agent-notify ledger (`actions::parse_notify`): the pages the alert senders wrote;
//! - `alertmanager::read` (asked inside `infra::gather`, so cached with it): what the cluster's
//!   rules have firing, one row per alert;
//! - `holds::read`: each standing hold (`holds::Hold::standing`), one red row, in place of the
//!   `hold-age` watch's one row that pages for them all.
//!
//! A source that cannot be read is an error line on the tab, never an empty (green) section.

pub mod page;

use std::collections::BTreeMap;

use serde::Serialize;

use crate::actions::{self, Action};
use crate::alertmanager::Firing;
use crate::display::Shown;
use crate::fix_owner::fix_owner;
use crate::fleet::runner::{self, Watch};
use crate::holds::{self, Hold};
use crate::home::{Chip, Level};
use crate::infra::Infra;
use crate::layout::FOLD_ROWS;
use crate::links::{Kind, Link};
use crate::reds::{self, Red, Reds};
use crate::table::{Row, Val};
use crate::vocab::{self, Level as Tone};

/// History's window, the same as the fixes' (`reds::DAYS`).
pub const DAYS: i64 = reds::DAYS as i64;

/// The ledger actors whose pages are alerts. Sentinel's trips, recoveries and pages are; other
/// senders (the nightly report, Needs you) page about work, which Log's Actions keeps.
pub const ALERT_SENDERS: [&str; 1] = ["sentinel"];

/// The source name of a row from Alertmanager.
pub const ALERTMANAGER: &str = "alertmanager";

/// The source name of a standing hold's row, and the watch that pages for every one of them.
pub const HOLD: &str = "hold";
pub const HOLD_WATCH: &str = "hold-age";

/// One thing firing now.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Alert {
    /// The watch's `severity:`; `high` for a `cc:red_now` or machinery row, which the red
    /// table holds only because it is red.
    pub sev: String,
    /// The watch's name, or the red item as Prometheus words it.
    pub what: Shown,
    /// The watch's `project:`, else the project of its fix item's queue item; empty for a
    /// fleet-wide watch or a red nothing files a fix for.
    pub project: String,
    /// The watch's `system:`; empty for a watch that names none and for every row no watch
    /// backs (a red, the machinery, Alertmanager, a hold).
    pub system: String,
    /// `sentinel` (a watch's own state files), `red_now` (`cc:red_now`), `infra` (the
    /// machinery: down runners, stuck runs, the exporter or GitHub not answering),
    /// `alertmanager` (a cluster rule firing) or `hold` (a standing hold, `HOLD`).
    pub source: String,
    /// When it went red, epoch seconds; none for a Prometheus row, which has no start.
    pub since: Option<i64>,
    /// The fix item and its outcome (`ar-1601 fixing`), or `-`.
    pub owner: String,
    /// `fixing`, `queued`, `no owner`, `error` (the watch cannot check), `not read` (the
    /// fixes could not be read) or `firing` (an Alertmanager rule, which no fix item is filed
    /// under).
    pub state: String,
    /// The hues of `sev` and `state`, judged once in `settle` for both surfaces.
    pub sev_level: Tone,
    pub state_level: Tone,
    /// The fix item's slug: the hub's `i` opens it on Queue. The web links `owner_href`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub slug: String,
    /// The fix item's queue page (`hub_core::links`), which the owner cell opens.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub owner_href: String,
    /// Who is fixing it while its fix is in hand and not past its due time: the item's tmux
    /// session, else its slug while it waits to start. Empty when it has no owner, its fix
    /// did not hold, it waits on someone or is late: the rows `unfixed` keeps.
    #[serde(rename = "fixing_by", skip_serializing_if = "String::is_empty")]
    pub fixer: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    /// What a row opens to: the watch's `what:` and `action:`.
    pub about: Shown,
    pub action: Shown,
    /// The watch's `where:` (a host, path or label set): with `source` and `what` it names the
    /// row, so the page's `sel` key (`page::key`) names it by these words exactly.
    #[serde(rename = "place")]
    pub location: String,
    /// The watch's last probe output, its lines as the probe printed them.
    #[serde(rename = "evidence")]
    pub probe_output: String,
    /// Why a watch is red in one line (`Watch::reason`); empty for any other row. The health
    /// hover prints it beside the watch's name (`hub alerts --reasons`).
    #[serde(skip_serializing_if = "Shown::is_empty")]
    pub reason: Shown,
    /// An Alertmanager rule's row: each place it fires in (`am_row`), worst first; empty for any
    /// other row. `Alerts::pages` lists them flat.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<Alert>,
}

impl Alert {
    /// A state word's hue where `vocab::tone` has none or another: no owner and unfixed are
    /// broken, a fix in hand needs a look.
    const STATE_TONES: &'static [(&'static str, Tone)] = &[
        ("no owner", Tone::Bad),
        ("unfixed", Tone::Bad),
        ("fixing", Tone::Warn),
        ("queued", Tone::Warn),
    ];

    /// Fill the hues of this row and each alert under it, once its state is final.
    fn settle(&mut self) {
        self.sev_level = match sev_hue(&self.sev) {
            Level::Red => Tone::Bad,
            Level::Warn => Tone::Warn,
            _ => Tone::Neutral,
        };
        self.state_level = vocab::tone(Self::STATE_TONES, &self.state).unwrap_or(Tone::Ok);
        self.pages.iter_mut().for_each(Alert::settle);
    }

    fn error(&self) -> bool {
        self.state == "error"
    }

    /// The hue this row gives the tab (rule 5): its severity's (`sev_hue`). A firing watch is
    /// never green, so a low or unlabelled one is amber, as is one that cannot check; an
    /// Alertmanager info rule is the only firing row with no hue.
    pub(crate) fn hue(&self) -> Level {
        match sev_hue(&self.sev) {
            Level::Ok if self.source != ALERTMANAGER => Level::Warn,
            _ if self.error() => Level::Warn,
            l => l,
        }
    }

    /// True when the Overview's Alerts card, and the phone widget's with it, shows this
    /// row to the human: it has a hue and nobody is fixing it on time. A row with an owner in
    /// hand reads "being fixed by <fixing_by>" there instead; the Alerts tab lists every row.
    pub fn unfixed(&self) -> bool {
        self.hue() != Level::Ok && self.fixer.is_empty()
    }
}

impl Row for Alert {
    const COLUMNS: &'static [&'static str] = &[
        "sev", "what", "project", "system", "source", "since", "owner", "state",
    ];
    const STATES: &'static [&'static str] = &["all", "trip", "error", "no owner", ALERTMANAGER];
    const FACETS: &'static [&'static str] = &["sev", "project", "system", "source", "state"];
    const KEY: &'static [&'static str] = &["project", "what", "source"];
    const LEAD: &'static str = "what";
    const GLANCE: &'static [&'static str] = &["sev", "since", "state"];
    const STATUS: &'static str = "state";

    fn val(&self, col: &str) -> Val {
        let text = |s: &str| match s {
            "" | "-" => Val::None,
            s => Val::Text(s.to_string()),
        };
        match col {
            "sev" => text(&self.sev),
            "what" => text(self.what.full()),
            "project" => text(&self.project),
            "system" => text(&self.system),
            "source" => text(&self.source),
            "since" => self.since.map_or(Val::None, |t| Val::Num(t as f64)),
            "owner" => text(&self.owner),
            "state" => text(&self.state),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "trip" => !self.error() && self.source != ALERTMANAGER,
            "error" => self.error(),
            "no owner" => self.state == "no owner",
            ALERTMANAGER => self.source == ALERTMANAGER,
            _ => true,
        }
    }

    /// The sort a severity header gives: high above normal above low.
    fn rank(&self, col: &str) -> Val {
        match col {
            "sev" => Val::Num(sev_rank(&self.sev) as f64),
            _ => self.val(col),
        }
    }

    fn text(&self) -> String {
        [
            self.sev.as_str(),
            self.what.full(),
            &self.project,
            &self.system,
            &self.source,
            &self.owner,
            &self.state,
            self.about.full(),
            &self.location,
        ]
        .into_iter()
        .chain(
            self.pages
                .iter()
                .flat_map(|p| [p.what.full(), p.location.as_str(), p.about.full()]),
        )
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase()
    }

    fn tone(&self, chip: &str) -> Option<Tone> {
        vocab::tone(Alert::STATE_TONES, chip)
    }
}

/// Watches, the Alerts tab's table of every one, the paused too. The reader's order (live worst first, then the paused) is the default; the state
/// tiles split it, so no fold hides the ok ones. A paused watch keeps the state it froze at but is
/// under `paused` only, so `trip` counts what still fires.
impl Row for Watch {
    const COLUMNS: &'static [&'static str] = &[
        "name",
        "state",
        "severity",
        "project",
        "system",
        "since",
        "lastrun",
        "place",
        "quarantine",
    ];
    // trip and error red, ok green, new plain (`vocab::tone`); paused and quarantined warn.
    const STATES: &'static [&'static str] =
        &["all", "trip", "error", "new", "ok", "quarantined", "paused"];
    const FACETS: &'static [&'static str] = &["severity", "project", "system"];
    const KEY: &'static [&'static str] = &["name"];
    const LEAD: &'static str = "name";
    const GLANCE: &'static [&'static str] = &["state", "since"];
    const STATUS: &'static str = "state";

    fn val(&self, col: &str) -> Val {
        let text = |s: &str| match s {
            "" | "-" => Val::None,
            s => Val::Text(s.to_string()),
        };
        let num = |t: Option<i64>| t.map_or(Val::None, |t| Val::Num(t as f64));
        match col {
            "name" => text(&self.watch),
            "state" => text(&self.state),
            "severity" => text(&self.severity),
            "project" => text(&self.project),
            "system" => text(&self.system),
            "since" => num(self.since),
            "lastrun" => num(self.lastrun),
            "place" => text(self.place.full()),
            "quarantine" => self
                .quarantine
                .as_ref()
                .map_or(Val::None, |q| text(&q.until)),
            _ => Val::None,
        }
    }

    /// The state file says TRIP, OK, ERROR, or `new`; a chip is its word, for a live watch.
    fn in_state(&self, state: &str) -> bool {
        match state {
            "paused" => self.paused,
            "quarantined" => self.quarantine.is_some(),
            s => self.reads(s),
        }
    }

    fn rank(&self, col: &str) -> Val {
        match col {
            "severity" => Val::Num(sev_rank(&self.severity) as f64),
            _ => self.val(col),
        }
    }

    fn text(&self) -> String {
        [
            self.watch.as_str(),
            &self.project,
            &self.system,
            self.place.full(),
            &self.severity,
            self.what.full(),
            self.quarantine.as_ref().map_or("", |q| q.owner.as_str()),
            self.quarantine.as_ref().map_or("", |q| q.why.full()),
        ]
        .join("\n")
        .to_lowercase()
    }

    fn tone(&self, chip: &str) -> Option<Tone> {
        matches!(chip, "quarantined" | "paused").then_some(Tone::Warn)
    }
}

fn sev_rank(sev: &str) -> usize {
    match sev {
        "urgent" => 0,
        "high" => 1,
        "normal" => 2,
        "low" => 3,
        _ => 4,
    }
}

/// Every number the tab shows, each counted from the rows it heads.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Counts {
    pub firing: usize,
    pub tripped: usize,
    /// Every `cc:red_now` item, a red watch's included though its row is the watch's: the
    /// Red now figure, the count over the phone's RED lines.
    pub red_now: usize,
    pub errors: usize,
    pub no_owner: usize,
    /// Rows the overviews show the human (`Alert::unfixed`), and the rows with a fix in hand
    /// on time that they read as "being fixed by <session>".
    pub unfixed: usize,
    pub being_fixed: usize,
    pub fixes_open: usize,
    pub fixes_settled: usize,
    pub history: usize,
    pub history_older: usize,
    pub watches: usize,
    pub watches_tripped: usize,
    pub watches_error: usize,
    pub watches_new: usize,
    /// Paused watches (their state counts in none of the three above) and quarantined ones.
    pub watches_paused: usize,
    pub watches_quarantined: usize,
    /// Alertmanager's rows, one a rule, and the alerts under them, one a place a rule fires in.
    pub alertmanager: usize,
    pub alertmanager_alerts: usize,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Alerts {
    /// When it was read, epoch seconds.
    pub at: i64,
    /// The tab's hue: the worst row's (`Alert::hue`: a high or urgent row red, a normal one or an
    /// error amber), no data when nothing fires but a firing source could not be read, else ok.
    #[serde(flatten, serialize_with = "crate::home::toned")]
    pub level: Level,
    /// `cc:domain_status`, in Home's strip order.
    pub health: Vec<Chip>,
    /// Tripped and error watches first, then `cc:red_now`, the machinery and Alertmanager;
    /// see `order`. Not on the wire: agent-web sends it once, as the rows its view keeps.
    #[serde(skip_serializing)]
    pub firing: Vec<Alert>,
    /// The fix items of the last `DAYS`, open worst first and settled newest first.
    pub fixes: Reds,
    /// The alert senders' pages of the last `DAYS`, newest first, the first `FOLD_ROWS`.
    pub history: Vec<Action>,
    /// Every watch (`runner::every_watch`), tripped and errors first, the paused last, each with
    /// its pause and quarantine.
    pub watches: Vec<Watch>,
    pub counts: Counts,
    /// The count each inner tab's label carries (`layout`'s Alerts strip), from `counts`: every
    /// alert firing, the open fixes, the watches tripped or failing. History carries none.
    pub strip: BTreeMap<&'static str, usize>,
    /// One line per source that could not be read, `<source>: <why>`.
    pub errors: Vec<Shown>,
    /// The live sessions and their buckets (`Infra::sessions`, fleet-state's document), for the
    /// agents line of `pulse`; none when that document is stale or unread.
    #[serde(skip)]
    pub sessions: Option<crate::session_table::Count>,
}

/// One page or clear waiting in agent-notify's spool for ntfy, as `agent-notify pending` lists it.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Pending {
    /// When it was raised, as agent-notify wrote it (RFC 3339).
    pub at: String,
    /// The page's priority, or `-` for a clear.
    pub priority: String,
    /// The page's title, or `clear <title>` for a delete of its card.
    pub title: Shown,
}

/// The spooled pages on the shared table, oldest first: a page carries its priority, a clear `-`.
impl Row for Pending {
    const COLUMNS: &'static [&'static str] = &["at", "priority", "title"];
    const STATES: &'static [&'static str] = &["all", "page", "clear"];
    const FACETS: &'static [&'static str] = &["priority"];
    const KEY: &'static [&'static str] = &["at", "title"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "title";
    const GLANCE: &'static [&'static str] = &["at", "priority"];

    fn val(&self, col: &str) -> Val {
        match col {
            "at" => crate::fleet::ts(&self.at).map_or(Val::None, |t| Val::Num(t as f64)),
            "priority" if self.clear() => Val::None,
            "priority" => Val::Text(self.priority.clone()),
            "title" => Val::Text(self.title.full().to_string()),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "page" => !self.clear(),
            "clear" => self.clear(),
            _ => true,
        }
    }
}

impl Pending {
    fn clear(&self) -> bool {
        self.priority == "-"
    }
}

/// `agent-notify pending`'s lines, `<at>\t<priority>\t<title>`; a line of another shape is skipped.
pub fn parse_pending(out: &str) -> Vec<Pending> {
    out.lines()
        .filter_map(|l| {
            let mut f = l.splitn(3, '\t');
            let (at, priority, title) = (f.next()?, f.next()?, f.next()?);
            (!at.is_empty()).then(|| Pending {
                at: at.into(),
                priority: priority.into(),
                title: Shown::name(title),
            })
        })
        .collect()
}

/// What `agent-notify pending` lists, the one reader of its spool, so the page can offer
/// `agent-notify flush` beside it.
pub fn pending(r: &dyn crate::session_actions::Runner) -> Result<Vec<Pending>, String> {
    r.run(&crate::session_actions::argv(&["agent-notify", "pending"]))
        .map(|out| parse_pending(&out))
        .map_err(|e| format!("agent-notify pending: {e}"))
}

/// Pages waiting this long or longer turn the ntfy line red: ntfy is not taking them.
// mechanism: Sentinel flushes the spool every 60s tick, so 15 minutes is ~15 failed flushes, not a pass yet to run
pub const PENDING_RED_MIN: i64 = 15;

/// One line of Health's head: a source, its level and the one phrase that says why.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct PulseLine {
    pub name: &'static str,
    #[serde(flatten, serialize_with = "crate::home::toned")]
    pub level: Level,
    pub why: Shown,
}

/// Health's three lines, in this order: ntfy (the pages it has not taken, from `pending`, the
/// caller's `agent-notify pending` read, aged at `now`), agents (the agents chip and the session
/// count) and ci (the ci chip and the machinery reds, the list the CI card counts). Pure over what
/// `a` holds.
pub fn pulse(a: &Alerts, pending: Result<&[Pending], &str>, now: i64) -> Vec<PulseLine> {
    vec![
        ntfy_line(pending, now),
        chip_line(a, "agents", Some(agents_why(a))),
        ci_line(a),
    ]
}

fn pulse_line(name: &'static str, level: Level, why: &str) -> PulseLine {
    PulseLine {
        name,
        level,
        why: Shown::sub(why),
    }
}

/// Ok on an empty spool, amber while the oldest page or clear is younger than `PENDING_RED_MIN`,
/// red at or past it; a failed read is no data with its error.
fn ntfy_line(pending: Result<&[Pending], &str>, now: i64) -> PulseLine {
    let p = match pending {
        Err(e) => return pulse_line("ntfy", Level::Nodata, e),
        Ok([]) => return pulse_line("ntfy", Level::Ok, "no pages waiting"),
        Ok(p) => p,
    };
    let age = p
        .iter()
        .filter_map(|p| crate::fleet::ts(&p.at))
        .min()
        .map(|t| (now - t).max(0));
    let level = match age {
        Some(s) if s >= PENDING_RED_MIN * 60 => Level::Red,
        _ => Level::Warn,
    };
    let clears = p.iter().filter(|p| p.clear()).count();
    let what = [("page", p.len() - clears), ("clear", clears)]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|(w, n)| agent_core::fmt::counted(n, w))
        .collect::<Vec<_>>()
        .join(" and ");
    let when = age.map_or("of unknown age".into(), agent_core::fmt::age);
    let line = format!("{what} waiting, oldest {when}");
    pulse_line("ntfy", level, &line)
}

/// A domain's line: its chip's level and `why`, or no data when it has no chip, saying why and
/// keeping `why` when it comes from a read of its own.
fn chip_line(a: &Alerts, name: &'static str, why: Option<String>) -> PulseLine {
    let missing = match a.health.iter().find(|c| c.domain == name) {
        Some(c) => return pulse_line(name, c.level, why.as_deref().unwrap_or_default()),
        None if a.health.is_empty() => "no status: Prometheus did not answer".to_string(),
        None => format!("no {name} status in Prometheus"),
    };
    let line = [Some(missing), why].into_iter().flatten();
    pulse_line(name, Level::Nodata, &line.collect::<Vec<_>>().join("; "))
}

/// The ci chip's level, raised to red by a machinery red (a runner down, a job no runner takes,
/// a stuck run: `machinery`, which turns the CI card red too), the first named after
/// their count, so a cut keeps it; with none, a chip that is not green names its rollup.
fn ci_line(a: &Alerts) -> PulseLine {
    let reds: Vec<&Alert> = a.firing.iter().filter(|r| r.source == "infra").collect();
    let mut l = chip_line(a, "ci", None);
    if l.level == Level::Nodata {
        return l;
    }
    let why = match reds.as_slice() {
        [] if l.level == Level::Ok => "no runner down or stuck run".to_string(),
        [] => format!(
            "ci rollup {}, no runner down or stuck run",
            l.level.word().to_lowercase()
        ),
        [r] => r.what.full().to_string(),
        [r, ..] => format!("1 of {}: {}", reds.len(), r.what.full()),
    };
    if !reds.is_empty() {
        l.level = Level::Red;
    }
    l.why = Shown::sub(&why);
    l
}

/// The open and stalled sessions, and the hosts the fleet pass could not read.
fn agents_why(a: &Alerts) -> String {
    let Some(c) = &a.sessions else {
        return "sessions unread: fleet state stale or missing".into();
    };
    let mut w = format!("{} open, {} stalled", c.total, c.bucket("STALLED"));
    if !c.unread_hosts.is_empty() {
        w.push_str(&format!(", {} unread", c.unread_hosts.join(", ")));
    }
    w
}

impl Alerts {
    /// The error line that says `source` (by the line's prefix) was not read, if one does.
    pub fn unread(&self, source: &str) -> Option<&Shown> {
        self.errors.iter().find(|e| e.full().starts_with(source))
    }

    /// Every firing alert, one a place: a rule's row is its alerts. A machine's page matches
    /// these, since a rule's row names no one place.
    pub fn pages(&self) -> impl Iterator<Item = &Alert> {
        self.firing.iter().flat_map(|a| {
            if a.pages.is_empty() {
                std::slice::from_ref(a)
            } else {
                a.pages.as_slice()
            }
        })
    }
}

/// The machinery's reds, as Infra's RED NOW line had them: GitHub or the exporter not answering
/// first (the likeliest cause of the rest), then down CI runners and stuck runs.
pub fn machinery(infra: &Infra) -> Vec<String> {
    let mut items = vec![];
    for s in infra.runners_down() {
        items.push(format!(
            "ci runner {} {}",
            label(s.label("name")),
            s.label("state")
        ));
    }
    // A queued job no online runner can take: the Runners head's red line, the same words here.
    items.extend(infra.ci.red.iter().map(|r| r.full().to_string()));
    items.extend(stuck_runs(infra).iter().map(StuckRun::line));
    if let Some(why) = infra.feed() {
        items.insert(0, why);
    } else if infra.get("runners").is_empty() {
        items.push("no runner series from the exporter".into());
    }
    items
}

/// One repo with runs waiting and stuck (`waiting{stuck="true"}`): its branches, its oldest age and
/// its runs' workflows. The exporter has a series per workflow run and a push starts several, so one
/// row each read as one run listed 2-4 times; one row per branch still listed a repo's
/// ghost runs as 11 high rows of one fault. Alerts' rows
/// and the CI card's Stuck count both read this one list.
#[derive(Debug, PartialEq)]
pub struct StuckRun<'a> {
    pub repo: &'a str,
    /// The branches, first seen first, each once.
    pub branches: Vec<&'a str>,
    /// One per run (series).
    pub workflows: Vec<&'a str>,
    pub age: Option<f64>,
}

impl StuckRun<'_> {
    /// The age as a surface says it, `-` when the series had none.
    pub fn age_text(&self) -> String {
        self.age
            .map_or("-".into(), |v| agent_core::fmt::age(v as i64))
    }

    /// `app main` for one branch, `app, 3 branches` for several.
    pub fn name(&self) -> String {
        match self.branches.as_slice() {
            [b] => format!("{} {}", label(self.repo), label(b)),
            bs => format!("{}, {} branches", label(self.repo), bs.len()),
        }
    }

    /// The Alerts row: the repo (and its branch when one), its oldest age and, with several runs,
    /// their workflows on one branch or how many runs on how many branches.
    pub fn line(&self) -> String {
        let n = self.workflows.len();
        if self.branches.len() > 1 {
            return format!(
                "stuck runs: {}, {}, no jobs ({n} runs on {} branches)",
                label(self.repo),
                self.age_text(),
                self.branches.len()
            );
        }
        let runs = if n > 1 {
            let mut names: Vec<&str> = vec![];
            for w in self.workflows.iter().copied().map(label) {
                if !names.contains(&w) {
                    names.push(w);
                }
            }
            format!(" ({n} runs: {})", names.join(", "))
        } else {
            String::new()
        };
        format!(
            "stuck run: {}, {}, no jobs{runs}",
            self.name(),
            self.age_text()
        )
    }
}

/// The stuck runs, one per repo, in the exporter's order.
pub fn stuck_runs(infra: &Infra) -> Vec<StuckRun<'_>> {
    let mut stuck: Vec<StuckRun> = vec![];
    for s in infra.get("waiting") {
        if s.label("stuck") != "true" {
            continue;
        }
        let (repo, branch) = (s.label("repo"), s.label("branch"));
        let age = s.value.filter(|v| v.is_finite());
        match stuck.iter_mut().find(|e| e.repo == repo) {
            Some(e) => {
                if !e.branches.contains(&branch) {
                    e.branches.push(branch);
                }
                e.workflows.push(s.label("workflow"));
                e.age = match (e.age, age) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
            }
            None => stuck.push(StuckRun {
                repo,
                branches: vec![branch],
                workflows: vec![s.label("workflow")],
                age,
            }),
        }
    }
    stuck
}

fn label(v: &str) -> &str {
    if v.is_empty() {
        "-"
    } else {
        v
    }
}

/// The `cc:red_now` items, sorted.
pub fn red_now(infra: &Infra) -> Vec<String> {
    let mut items: Vec<String> = infra
        .get("red")
        .iter()
        .map(|s| s.label("item").to_string())
        .filter(|i| !i.is_empty())
        .collect();
    items.sort();
    items
}

/// The `fleet-bench reds` key a red item's fix is filed under (its `red`, `<area> <name>`).
///
/// `cc:red_now` words a watch `watch <name>` and an agent runner `runner <name>` with `_` for
/// `-` (Prometheus labels); fleet-bench files them as `watch <name>` and `runner <name>`. Any
/// other item (`node n1 NotReady`, `agent feed frozen`) is triaged as `check(red): <item> is
/// red`, which fleet-bench parses to `red <first word>`: that names the item only while no
/// other red item shares the first word, so a shared one has no key and shows no owner rather
/// than another item's fix.
fn red_key(item: &str, items: &[String]) -> Option<String> {
    let (area, rest) = item.split_once(' ').unwrap_or((item, ""));
    match area {
        "watch" | "runner" if !rest.is_empty() => {
            Some(format!("{area} {}", rest.replace('_', "-")))
        }
        _ => {
            let shared = items
                .iter()
                .filter(|i| i.split(' ').next() == Some(area))
                .count();
            (shared == 1).then(|| format!("red {area}"))
        }
    }
}

/// The owner and state of a red from its fix filed under `key` ([`fix_owner`], the shared join);
/// no key (a shared first word) has no owner. It sets `owner`, `fixing_by` and, unless the alert
/// is an error, `state` outright, so an alert's owner fields are this call's alone.
fn owner(a: &mut Alert, key: Option<&str>, fixes: Option<&[Red]>, now: i64) {
    let Some(fixes) = fixes else {
        a.owner = "-".into();
        if !a.error() {
            a.state = crate::reading::NOT_READ.into();
        }
        return;
    };
    let o = fix_owner(fixes, |r| key == Some(r.red_key.as_str()), now);
    a.owner = o.owner;
    a.fixer = o.fixer;
    if let Some(r) = o.fix {
        if a.project.is_empty() {
            a.project = r.project.clone();
        }
        a.slug = r.slug.clone();
        a.owner_href = Link::to(Kind::Queue, &r.slug).href();
        a.pr_url = r.pr_url.clone();
    }
    if !a.error() {
        a.state = o.state.into();
    }
}

/// Firing's order: tripped watches, error watches, `cc:red_now`, the machinery, Alertmanager
/// (the cluster's own rules, which page through ntfy without the fleet); within each the worst
/// severity, then the longest red, then by name.
fn order(a: &Alert) -> (usize, usize, i64, String) {
    let kind = match (a.source.as_str(), a.error()) {
        ("sentinel", false) | (HOLD, _) => 0,
        ("sentinel", true) => 1,
        ("red_now", _) => 2,
        (ALERTMANAGER, _) => 4,
        _ => 3,
    };
    (
        kind,
        sev_rank(&a.sev),
        a.since.unwrap_or(i64::MAX),
        a.what.full().to_string(),
    )
}

/// The hue a severity gives a firing row (rule 5), the one colour rule for every watch and
/// alert: only urgent (critical: prod, the home cluster, the fleet dead) is red; high and normal
/// need a look; low and none are neither (a firing watch still floors at amber, `Alert::hue`).
/// The human's rule: red means critical only.
pub(crate) fn sev_hue(sev: &str) -> Level {
    match sev {
        "urgent" => Level::Red,
        "high" | "normal" => Level::Warn,
        _ => Level::Ok,
    }
}

/// An Alertmanager rule's `severity` in the watches' words: `critical` pages (ntfy-critical)
/// as a high watch does, amber here: the critical systems are the urgent watches. Any other or
/// no severity is a warning, so a rule nobody labelled still raises the tab.
fn am_sev(sev: &str) -> &'static str {
    match sev {
        "critical" => "high",
        "info" => "low",
        _ => "normal",
    }
}

/// One Alertmanager alert as a firing row. Nothing files a fix for one by its name, so it is
/// `firing` and not `no owner`; what it checks, where and what to do come from its rule.
fn am_row(f: &Firing) -> Alert {
    let about = [f.alertname.as_str(), f.description.full()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(": ");
    let location = f
        .labels
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut action: Vec<String> = Vec::new();
    if !f.runbook_url.is_empty() {
        action.push(format!("runbook {}", f.runbook_url));
    }
    if !f.receivers.is_empty() {
        action.push(format!("routed to {}", f.receivers.join(", ")));
    }
    action.push("silence it in Alertmanager once someone owns it".into());
    Alert {
        sev: am_sev(&f.severity).into(),
        what: if f.summary.is_empty() {
            Shown::note(&f.alertname)
        } else {
            Shown::note(f.summary.full())
        },
        source: ALERTMANAGER.into(),
        since: f.since,
        about: Shown::note(&about),
        location,
        action: Shown::next(&action.join("; ")),
        owner: "-".into(),
        state: "firing".into(),
        ..Default::default()
    }
}

/// Alertmanager's alerts as firing rows, one a rule (alertname) however many places it fires in,
/// so its row and a selection on it hold as that count moves: named for the rule, at its worst
/// severity and oldest start, with each alert under it (`Alert::pages`) in `order`. What every
/// alert says alike (what it checks, what to do) stays on the row; text that differs is each
/// alert's own.
fn am_rows(list: &[Firing]) -> Vec<Alert> {
    let mut rules: BTreeMap<&str, Vec<Alert>> = BTreeMap::new();
    for f in list {
        rules
            .entry(f.alertname.as_str())
            .or_default()
            .push(am_row(f));
    }
    rules
        .into_iter()
        .map(|(name, mut pages)| {
            pages.sort_by_cached_key(order);
            let shared = |text: fn(&Alert) -> &Shown| {
                let first = text(&pages[0]);
                if pages.iter().all(|p| text(p) == first) {
                    first.clone()
                } else {
                    Shown::default()
                }
            };
            let (about, action) = (shared(|p| &p.about), shared(|p| &p.action));
            let sev = pages
                .iter()
                .map(|p| p.sev.as_str())
                .min_by_key(|s| sev_rank(s))
                .unwrap_or_default()
                .to_string();
            Alert {
                sev,
                what: Shown::note(name),
                source: ALERTMANAGER.into(),
                since: pages.iter().filter_map(|p| p.since).min(),
                about,
                action,
                owner: "-".into(),
                state: "firing".into(),
                pages,
                ..Default::default()
            }
        })
        .collect()
}

/// One firing row per red of the infra machinery itself (`machinery`), with no owner: nothing
/// files a fix for the machinery's own reds.
fn machinery_rows(infra: &Infra, open: Option<&[Red]>, now: i64) -> Vec<Alert> {
    machinery(infra)
        .into_iter()
        .map(|item| {
            let mut a = Alert {
                sev: "urgent".into(),
                what: Shown::note(&item),
                source: "infra".into(),
                ..Default::default()
            };
            owner(&mut a, None, open, now);
            a
        })
        .collect()
}

/// One amber row per standing hold, oldest first: only the human releases one, so it stands until
/// they do; a hold is not a critical system, so it is never red. Its owner is the `hold-age` watch's fix item, when one is filed; a row opens
/// to the hold's reason and to `agent-hold show`.
fn hold_rows(list: Vec<Hold>, open: Option<&[Red]>, now: i64) -> Vec<Alert> {
    holds::standing(list, now)
        .into_iter()
        .map(|h| {
            let mut a = Alert {
                sev: "high".into(),
                what: Shown::note(&format!("hold {}", h.resource)),
                source: HOLD.into(),
                since: h.since,
                about: h.reason.clone(),
                location: format!(
                    "{} ({})",
                    agent_core::paths::tilde(&crate::holds::dir().join(&h.resource)),
                    h.show()
                ),
                action: Shown::next(&format!(
                    "{}; release it once its work is done (Release, here or in Settings), or ask its setter. Nothing releases a hold on its age.",
                    h.show()
                )),
                probe_output: h.held(now),
                ..Default::default()
            };
            owner(&mut a, Some(&format!("watch {HOLD_WATCH}")), open, now);
            a
        })
        .collect()
}

/// Adds `hold_rows` to `firing`, dropping the `hold-age` watch's row when they stand for it: that
/// row is these holds said once, and each hold is its own row here. A failed read is the error.
fn add_holds(
    firing: &mut Vec<Alert>,
    holds: Result<Vec<Hold>, String>,
    open: Option<&[Red]>,
    now: i64,
) -> Result<(), String> {
    let rows = hold_rows(holds?, open, now);
    if !rows.is_empty() {
        // Its Prometheus twin too: red_now adds it while the watch's own state file lags.
        let watch = format!("watch {HOLD_WATCH}");
        firing.retain(|a| match a.source.as_str() {
            "sentinel" => a.error() || a.what.full() != HOLD_WATCH,
            "red_now" => a.what.full().replace('_', "-") != watch,
            _ => true,
        });
    }
    firing.extend(rows);
    Ok(())
}

/// The counts of the firing rows, the fixes and the watches; the history's are the caller's.
fn counted(firing: &[Alert], fixes: Option<&Reds>, watches: &[Watch]) -> Counts {
    let n = |s: &str| watches.iter().filter(|w| w.reads(s)).count();
    let am = || firing.iter().filter(|a| a.in_state(ALERTMANAGER));
    Counts {
        firing: firing.len(),
        tripped: firing.iter().filter(|a| a.in_state("trip")).count(),
        errors: firing.iter().filter(|a| a.error()).count(),
        no_owner: firing.iter().filter(|a| a.in_state("no owner")).count(),
        unfixed: firing.iter().filter(|a| a.unfixed()).count(),
        being_fixed: firing.iter().filter(|a| !a.fixer.is_empty()).count(),
        fixes_open: fixes.map_or(0, |r| r.open.len()),
        fixes_settled: fixes.map_or(0, |r| r.settled.len()),
        watches: watches.len(),
        watches_tripped: n("TRIP"),
        watches_error: n("ERROR"),
        watches_new: n("new"),
        watches_paused: watches.iter().filter(|w| w.paused).count(),
        watches_quarantined: watches.iter().filter(|w| w.quarantine.is_some()).count(),
        alertmanager: am().count(),
        alertmanager_alerts: am().map(|a| a.pages.len()).sum(),
        ..Default::default()
    }
}

/// A firing row for each watch whose state is TRIP or ERROR.
fn sentinel_rows(watches: Option<&[Watch]>, open: Option<&[Red]>, now: i64) -> Vec<Alert> {
    let mut firing: Vec<Alert> = vec![];
    for w in watches.into_iter().flatten().filter(|w| !w.paused) {
        let error = match w.state.as_str() {
            "TRIP" => false,
            "ERROR" => true,
            _ => continue,
        };
        let mut a = Alert {
            sev: label(&w.severity).to_string(),
            what: Shown::note(&w.watch),
            project: w.project.clone(),
            system: w.system.clone(),
            source: "sentinel".into(),
            since: w.since,
            state: if error { "error".into() } else { String::new() },
            about: Shown::note(w.what.full()),
            location: w.place.full().to_string(),
            action: w.action.clone(),
            probe_output: w.probe_output.clone(),
            reason: Shown::note(&w.reason()),
            ..Default::default()
        };
        owner(
            &mut a,
            Some(&format!("watch {}", w.watch.replace('_', "-"))),
            open,
            now,
        );
        firing.push(a);
    }
    firing
}

/// The red-now rows and the machinery rows, appended to `firing`, which must already hold the
/// sentinel rows: a watch red in Prometheus is the same red as its own state file's row.
fn red_rows(infra: &Infra, firing: &mut Vec<Alert>, open: Option<&[Red]>, now: i64) {
    let items = red_now(infra);
    for item in &items {
        let watch = item
            .strip_prefix("watch ")
            .map(|n| n.replace('_', "-"))
            .filter(|n| {
                firing
                    .iter()
                    .any(|a| a.source == "sentinel" && a.what.full().replace('_', "-") == *n)
            });
        if watch.is_some() {
            continue;
        }
        let mut a = Alert {
            sev: "urgent".into(),
            what: Shown::note(item),
            source: "red_now".into(),
            ..Default::default()
        };
        owner(&mut a, red_key(item, &items).as_deref(), open, now);
        firing.push(a);
    }
    firing.extend(machinery_rows(infra, open, now));
}

/// The agent-notify ledger's alert sends of the last `DAYS` days; a failed read is an error.
fn ledger_rows(notify: Result<String, String>, now: i64, errors: &mut Vec<String>) -> Vec<Action> {
    match notify {
        Ok(text) => actions::parse_notify(&text)
            .0
            .into_iter()
            .filter(|a| ALERT_SENDERS.contains(&a.actor.as_str()) && a.at >= now - DAYS * 86400)
            .collect(),
        Err(e) => {
            errors.push(format!("agent-notify ledger: {e}"));
            vec![]
        }
    }
}

/// The tab's level: red or warn from a firing row, else no data when a source failed.
fn level_of(firing: &[Alert], infra_ok: bool, errors: &[String]) -> Level {
    let hue = |l: Level| firing.iter().any(|a| a.hue() == l);
    if hue(Level::Red) {
        Level::Red
    } else if hue(Level::Warn) {
        Level::Warn
    } else if !infra_ok
        || errors
            .iter()
            .any(|e| e.starts_with("watches:") || e.starts_with("alertmanager:"))
    {
        Level::Nodata
    } else {
        Level::Ok
    }
}

/// The tab from what each source returned; `read` gathers them.
pub fn join(
    infra: &Infra,
    watches: Result<Vec<Watch>, String>,
    fixes: Result<Reds, String>,
    notify: Result<String, String>,
    holds: Result<Vec<Hold>, String>,
    now: i64,
) -> Alerts {
    let mut errors = vec![];
    let infra_ok = infra.ok;
    if !infra_ok {
        errors.push(format!(
            "prometheus: {}",
            infra.error.as_ref().map_or("no answer", |e| e.full())
        ));
    }
    let watches = watches
        .map_err(|e| errors.push(format!("watches: {e}")))
        .ok();
    let fixes = fixes.map_err(|e| errors.push(e)).ok();
    let open = fixes.as_ref().map(|r| r.open.as_slice());
    let firing = firing_rows(infra, watches.as_deref(), open, holds, now, &mut errors);
    let (history, history_older) = history_rows(notify, now, &mut errors);
    let watches = watches.unwrap_or_default();
    let counts = Counts {
        history: history.len(),
        history_older,
        red_now: if infra_ok { red_now(infra).len() } else { 0 },
        ..counted(&firing, fixes.as_ref(), &watches)
    };
    let strip = strip(&counts);
    let level = level_of(&firing, infra_ok, &errors);
    Alerts {
        at: now,
        level,
        health: if infra_ok { infra.health() } else { vec![] },
        firing,
        fixes: fixes.unwrap_or_default(),
        history,
        watches,
        counts,
        strip,
        errors: Shown::notes(errors),
        sessions: infra.sessions.clone(),
    }
}

/// Every firing row, from the sentinel watches, the red series, Alertmanager and the holds,
/// in display order; a source that did not answer becomes an error.
fn firing_rows(
    infra: &Infra,
    watches: Option<&[Watch]>,
    open: Option<&[Red]>,
    holds: Result<Vec<Hold>, String>,
    now: i64,
    errors: &mut Vec<String>,
) -> Vec<Alert> {
    let mut firing = sentinel_rows(watches, open, now);
    if infra.ok {
        red_rows(infra, &mut firing, open, now);
    }
    match &infra.alertmanager {
        Some(Ok(list)) => firing.extend(am_rows(list)),
        Some(Err(e)) => errors.push(format!("alertmanager: {e}")),
        None => {}
    }
    if let Err(e) = add_holds(&mut firing, holds, open, now) {
        errors.push(format!("holds: {e}"));
    }
    firing.sort_by_cached_key(order);
    firing.iter_mut().for_each(Alert::settle);
    firing
}

/// The notify ledger's rows, newest first, folded to `FOLD_ROWS`, with the count folded away.
fn history_rows(
    notify: Result<String, String>,
    now: i64,
    errors: &mut Vec<String>,
) -> (Vec<Action>, usize) {
    let mut history = ledger_rows(notify, now, errors);
    history.sort_by_key(|a| std::cmp::Reverse(a.at));
    let older = history.len().saturating_sub(FOLD_ROWS);
    history.truncate(FOLD_ROWS);
    (history, older)
}

/// Each inner tab's count needing a look, for its label.
fn strip(c: &Counts) -> BTreeMap<&'static str, usize> {
    BTreeMap::from([
        ("firing", c.firing),
        ("fixes", c.fixes_open),
        (
            "watches",
            c.watches_tripped + c.watches_error + c.watches_new,
        ),
    ])
}

/// The tab over the caller's `infra` and `fixes` (`reds::read`, about 6s: each surface keeps
/// both cached), with the watches and the agent-notify ledger read now, since a file read is
/// cheap and a trip must show on the push that announced it.
pub fn read(infra: &Infra, fixes: Result<Reds, String>, now: i64) -> Alerts {
    let watches = crate::settings_live::Paths::from_env().every_watch(now);
    let notify = crate::jobs::read_or_empty(&actions::Paths::from_env().notify_log);
    join(
        infra,
        watches,
        fixes,
        notify,
        holds::read(&holds::dir()),
        now,
    )
}

/// Each red watch's reason by its name with `_` for `-`, the form `cc:watch_state` words an item
/// in: what the health hover prints beside the watch (`hub alerts --reasons`). A watch with
/// nothing past its status header has an empty reason. An unreadable watch directory is the
/// error, which a machine with no watches (the laptop) gets.
pub fn watch_reasons() -> Result<BTreeMap<String, String>, String> {
    let (dir, state) = watch_dirs();
    Ok(reasons(&runner::watches(&dir, &state)?))
}

fn reasons(watches: &[Watch]) -> BTreeMap<String, String> {
    watches
        .iter()
        .filter(|w| matches!(w.state.as_str(), "TRIP" | "ERROR"))
        .map(|w| (w.watch.replace('-', "_"), w.reason()))
        .collect()
}

/// The watches whose `project:` is `project`, the one count every view of a project reads (its
/// card's badge and the app page's Watches line): `.0` of them, `.1` the tripped or failing ones.
pub fn project_watches<'a>(
    watches: &'a [Watch],
    project: &str,
) -> (Vec<&'a Watch>, Vec<&'a Watch>) {
    let mine: Vec<&Watch> = watches.iter().filter(|w| w.project == project).collect();
    let firing = mine
        .iter()
        .copied()
        .filter(|w| matches!(w.state.as_str(), "TRIP" | "ERROR"))
        .collect();
    (mine, firing)
}

/// "3 watches, 2 firing", the words both views of a project's watches say.
pub fn count_says(total: usize, firing: usize) -> String {
    format!(
        "{total} watch{}, {firing} firing",
        if total == 1 { "" } else { "es" }
    )
}

/// A project card's count line over `watches`: how many carry `project:` and how many of them
/// are tripped or failing, red only when a tripped one is urgent (`sev_hue`). None when no watch names the project, so a project nothing watches
/// shows no line rather than "0 watches".
pub fn project_badge(watches: &[Watch], project: &str) -> Option<crate::releases::Badge> {
    let (mine, firing) = project_watches(watches, project);
    (!mine.is_empty()).then(|| {
        crate::releases::Badge {
            says: Shown::note(&count_says(mine.len(), firing.len())),
            level: if mine
                .iter()
                .any(|w| w.state == "TRIP" && sev_hue(&w.severity) == Level::Red)
            {
                crate::releases::Level::Bad
            } else if !firing.is_empty() {
                crate::releases::Level::Warn
            } else {
                crate::releases::Level::Ok
            },
            link: None,
        }
        .linked(crate::links::Kind::ProjectAlerts, project)
    })
}

/// Every watch this process's environment names; unreadable is none (the Alerts tab is the one
/// that says why).
pub fn watches_here() -> Vec<Watch> {
    let (dir, state) = watch_dirs();
    runner::watches(&dir, &state).unwrap_or_default()
}

/// `project_badge` over the watches this process's environment names; an unreadable watch
/// directory shows no line (the Alerts tab is the one that says why).
pub fn project_badge_here(project: &str) -> Option<crate::releases::Badge> {
    let (dir, state) = watch_dirs();
    project_badge(&runner::watches(&dir, &state).ok()?, project)
}

/// The word the tab's head pill says for its level: FIRING when red, NONE FIRING when ok, else
/// the level's own word (`Level::word`). agent-web mirrors it in lower case (alerts.js
/// `ALERT_WORD`, keyed by tone), so the TUI's head and the web's say the same.
pub fn head_word(level: Level) -> String {
    match level {
        Level::Red => "FIRING".into(),
        Level::Ok => "NONE FIRING".into(),
        l => l.word(),
    }
}

/// Sentinel's watch and state directories as this process's environment says.
pub fn watch_dirs() -> (std::path::PathBuf, std::path::PathBuf) {
    let home = crate::plans::home();
    runner::watch_dirs(&home, |k| std::env::var(k).unwrap_or_default())
}

#[cfg(test)]
mod tests;
