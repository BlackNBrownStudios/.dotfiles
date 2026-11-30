//! The Alerts tab, both surfaces: what is firing, who owns its fix, what fired lately and every
//! watch. It joins readers that already exist and keeps no store of its own:
//!
//! - `infra::gather` (the caller's, already cached): the health chips, `cc:red_now` and the
//!   machinery's own reds (down runners, stuck runs, the exporter and GitHub);
//! - `fleet::runner::watches`: every Sentinel watch and its state files;
//! - `reds::read` (`fleet-bench reds --json`, the caller's, cached): the fix item queued for
//!   each red;
//! - the agent-notify ledger (`actions::parse_notify`): the pages the alert senders wrote;
//! - `alertmanager::read` (asked inside `infra::gather`, so cached with it): what the cluster's
//!   rules have firing, one row per alert;
//! - `holds::read`: each standing hold (`holds::Hold::standing`), one red row, in place of the
//!   `hold-age` watch's one row that pages for them all.
//!
//! A source that cannot be read is an error line on the tab, never an empty (green) section.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::actions::{self, Action};
use crate::alertmanager::Firing;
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
    pub what: String,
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
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fixing_by: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    /// What a row opens to: the watch's `what:`, `where:`, `action:` and last probe output.
    pub about: String,
    pub place: String,
    pub action: String,
    pub evidence: String,
    /// Why a watch is red in one line (`Watch::reason`); empty for any other row. The health
    /// hover prints it beside the watch's name (`hub alerts --reasons`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// An Alertmanager rule's row: each place it fires in (`am_row`), worst first; empty for any
    /// other row. `Alerts::pages` lists them flat.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<Alert>,
}

impl Alert {
    /// A state word's hue where `vocab::tone` has none or another: no owner and unfixed are
    /// broken, a fix in hand needs a look.
    const TONES: &'static [(&'static str, Tone)] = &[
        ("no owner", Tone::Bad),
        ("unfixed", Tone::Bad),
        ("fixing", Tone::Warn),
        ("queued", Tone::Warn),
    ];

    /// Fill the hues of this row and each alert under it, once its state is final.
    fn settle(&mut self) {
        self.sev_level = if matches!(self.sev.as_str(), "urgent" | "high") {
            Tone::Bad
        } else {
            Tone::Neutral
        };
        self.state_level = vocab::tone(Self::TONES, &self.state).unwrap_or(Tone::Ok);
        self.pages.iter_mut().for_each(Alert::settle);
    }

    fn error(&self) -> bool {
        self.state == "error"
    }

    /// The hue this row gives the tab (rule 5). A watch that cannot check is amber and any other
    /// red row is red, but an Alertmanager rule says its own: critical is broken, a warning
    /// needs a look and info is neither.
    pub(crate) fn hue(&self) -> Level {
        if self.error() {
            return Level::Warn;
        }
        if self.source != ALERTMANAGER {
            return Level::Red;
        }
        match self.sev.as_str() {
            "urgent" | "high" => Level::Red,
            "normal" => Level::Warn,
            _ => Level::Ok,
        }
    }

    /// True when the overview (Home's Alerts card, and the phone widget's with it) shows this
    /// row to the human: it has a hue and nobody is fixing it on time. A row with an owner in
    /// hand reads "being fixed by <fixing_by>" there instead; the Alerts tab lists every row.
    pub fn unfixed(&self) -> bool {
        self.hue() != Level::Ok && self.fixing_by.is_empty()
    }
}

impl Row for Alert {
    const COLUMNS: &'static [&'static str] = &[
        "sev", "what", "project", "system", "source", "since", "owner", "state",
    ];
    const STATES: &'static [&'static str] = &["all", "trip", "error", "no owner", ALERTMANAGER];
    const FACETS: &'static [&'static str] = &["sev", "project", "system", "source", "state"];
    const LEAD: &'static str = "what";
    const GLANCE: &'static [&'static str] = &["sev", "since", "state"];
    const TONES: &'static [(&'static str, Tone)] = Alert::TONES;

    fn val(&self, col: &str) -> Val {
        let text = |s: &str| match s {
            "" | "-" => Val::None,
            s => Val::Text(s.to_string()),
        };
        match col {
            "sev" => text(&self.sev),
            "what" => text(&self.what),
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
            &self.sev,
            &self.what,
            &self.project,
            &self.system,
            &self.source,
            &self.owner,
            &self.state,
            &self.about,
            &self.place,
        ]
        .map(String::as_str)
        .into_iter()
        .chain(
            self.pages
                .iter()
                .flat_map(|p| [p.what.as_str(), p.place.as_str(), p.about.as_str()]),
        )
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase()
    }
}

/// Watches, the Alerts tab's table of every one. The reader's order (tripped and failing first)
/// is the default; the state tiles split it, so no fold hides the ok ones.
impl Row for Watch {
    const COLUMNS: &'static [&'static str] = &[
        "name", "state", "severity", "project", "system", "since", "lastrun", "place",
    ];
    // Each a word `vocab::tone` hues: trip and error red, ok green, new plain.
    const STATES: &'static [&'static str] = &["all", "trip", "error", "new", "ok"];
    const FACETS: &'static [&'static str] = &["severity", "project", "system"];
    const LEAD: &'static str = "name";
    const GLANCE: &'static [&'static str] = &["state", "since"];

    fn val(&self, col: &str) -> Val {
        let text = |s: &str| match s {
            "" | "-" => Val::None,
            s => Val::Text(s.to_string()),
        };
        let num = |t: Option<i64>| t.map_or(Val::None, |t| Val::Num(t as f64));
        match col {
            "name" => text(&self.name),
            "state" => text(&self.state),
            "severity" => text(&self.severity),
            "project" => text(&self.project),
            "system" => text(&self.system),
            "since" => num(self.since),
            "lastrun" => num(self.lastrun),
            "place" => text(&self.place),
            _ => Val::None,
        }
    }

    /// The state file says TRIP, OK, ERROR, or `new`; a chip is its word.
    fn in_state(&self, state: &str) -> bool {
        self.state.eq_ignore_ascii_case(state)
    }

    fn rank(&self, col: &str) -> Val {
        match col {
            "severity" => Val::Num(sev_rank(&self.severity) as f64),
            _ => self.val(col),
        }
    }

    fn text(&self) -> String {
        [
            self.name.as_str(),
            &self.project,
            &self.system,
            &self.place,
            &self.severity,
            self.what.full(),
        ]
        .join("\n")
        .to_lowercase()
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
    pub watches_ok: usize,
    pub watches_new: usize,
    /// Alertmanager's rows, one a rule, and the alerts under them, one a place a rule fires in.
    pub alertmanager: usize,
    pub alertmanager_alerts: usize,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Alerts {
    /// When it was read, epoch seconds.
    pub at: i64,
    /// The tab's hue: red while anything trips (an Alertmanager row only at critical), amber
    /// when only errors or Alertmanager warnings fire, no data when nothing does but a firing
    /// source could not be read, else ok.
    pub level: Level,
    /// `cc:domain_status`, in Home's strip order.
    pub health: Vec<Chip>,
    /// Tripped and error watches first, then `cc:red_now`, the machinery and Alertmanager;
    /// see `order`.
    pub firing: Vec<Alert>,
    /// The fix items of the last `DAYS`, open worst first and settled newest first.
    pub fixes: Reds,
    /// The alert senders' pages of the last `DAYS`, newest first, the first `FOLD_ROWS`.
    pub history: Vec<Action>,
    /// Every watch, tripped and errors first.
    pub watches: Vec<Watch>,
    pub counts: Counts,
    /// The count each inner tab's label carries (`layout`'s Alerts strip), from `counts`: every
    /// alert firing, the open fixes, the watches tripped or failing. History carries none.
    pub strip: BTreeMap<&'static str, usize>,
    /// One line per source that could not be read, `<source>: <why>`.
    pub errors: Vec<String>,
}

impl Alerts {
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
    items.extend(infra.ci.red.iter().cloned());
    items.extend(stuck_runs(infra).iter().map(StuckRun::line));
    if let Some(why) = infra.feed() {
        items.insert(0, why.into());
    } else if infra.get("runners").is_empty() {
        items.push("no runner series from the exporter".into());
    }
    items
}

/// One repo with runs waiting and stuck (`waiting{stuck="true"}`): its branches, its oldest age and
/// its runs' workflows. The exporter has a series per workflow run and a push starts several, so one
/// row each read as one run listed 2-4 times (ar-4358); one row per branch still listed a repo's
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
            .map_or("-".into(), |v| crate::display::fmt::age(v as i64))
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
    let o = fix_owner(fixes, |r| key == Some(r.red.as_str()), now);
    a.owner = o.owner;
    a.fixing_by = o.fixing_by;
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
        a.what.clone(),
    )
}

/// An Alertmanager rule's `severity` in the watches' words: `critical` pages (ntfy-critical)
/// as a high watch does. Any other or no severity is a warning, so a rule nobody labelled still
/// raises the tab.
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
    let about = [f.name.as_str(), f.description.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(": ");
    let place = f
        .labels
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut action: Vec<String> = Vec::new();
    if !f.runbook.is_empty() {
        action.push(format!("runbook {}", f.runbook));
    }
    if !f.receivers.is_empty() {
        action.push(format!("routed to {}", f.receivers.join(", ")));
    }
    action.push("silence it in Alertmanager once someone owns it".into());
    Alert {
        sev: am_sev(&f.severity).into(),
        what: if f.summary.is_empty() {
            f.name.clone()
        } else {
            f.summary.clone()
        },
        source: ALERTMANAGER.into(),
        since: f.since,
        about,
        place,
        action: action.join("; "),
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
        rules.entry(f.name.as_str()).or_default().push(am_row(f));
    }
    rules
        .into_iter()
        .map(|(name, mut pages)| {
            pages.sort_by_cached_key(order);
            let shared = |text: fn(&Alert) -> &String| {
                let first = text(&pages[0]);
                if pages.iter().all(|p| text(p) == first) {
                    first.clone()
                } else {
                    String::new()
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
                what: name.to_string(),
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
                sev: "high".into(),
                what: item,
                source: "infra".into(),
                ..Default::default()
            };
            owner(&mut a, None, open, now);
            a
        })
        .collect()
}

/// One red row per standing hold, oldest first: only the human releases one, so it is red until
/// they do (ar-4645). Its owner is the `hold-age` watch's fix item, when one is filed; a row opens
/// to the hold's reason and to `agent-hold show`.
fn hold_rows(list: Vec<Hold>, open: Option<&[Red]>, now: i64) -> Vec<Alert> {
    holds::standing(list, now)
        .into_iter()
        .map(|h| {
            let mut a = Alert {
                sev: "high".into(),
                what: format!("hold {}", h.resource),
                source: HOLD.into(),
                since: h.since,
                about: h.reason.clone(),
                place: format!("~/.agent/holds/{} ({})", h.resource, h.show()),
                action: format!(
                    "{}; release it once its work is done (agent-hold release {}), or ask its setter. Nothing releases a hold on its age.",
                    h.show(),
                    h.resource
                ),
                evidence: h.held(now),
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
            "sentinel" => a.error() || a.what != HOLD_WATCH,
            "red_now" => a.what.replace('_', "-") != watch,
            _ => true,
        });
    }
    firing.extend(rows);
    Ok(())
}

/// The counts of the firing rows, the fixes and the watches; the history's are the caller's.
fn counted(firing: &[Alert], fixes: Option<&Reds>, watches: &[Watch]) -> Counts {
    let n = |s: &str| watches.iter().filter(|w| w.state == s).count();
    let am = || firing.iter().filter(|a| a.in_state(ALERTMANAGER));
    Counts {
        firing: firing.len(),
        tripped: firing.iter().filter(|a| a.in_state("trip")).count(),
        errors: firing.iter().filter(|a| a.error()).count(),
        no_owner: firing.iter().filter(|a| a.in_state("no owner")).count(),
        unfixed: firing.iter().filter(|a| a.unfixed()).count(),
        being_fixed: firing.iter().filter(|a| !a.fixing_by.is_empty()).count(),
        fixes_open: fixes.map_or(0, |r| r.open.len()),
        fixes_settled: fixes.map_or(0, |r| r.settled.len()),
        watches: watches.len(),
        watches_tripped: runner::tripped(watches),
        watches_error: n("ERROR"),
        watches_ok: n("OK"),
        watches_new: n("new"),
        alertmanager: am().count(),
        alertmanager_alerts: am().map(|a| a.pages.len()).sum(),
        ..Default::default()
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
            infra.error.as_deref().unwrap_or("no answer")
        ));
    }
    let watches = watches
        .map_err(|e| errors.push(format!("watches: {e}")))
        .ok();
    let fixes = fixes.map_err(|e| errors.push(e)).ok();
    let open = fixes.as_ref().map(|r| r.open.as_slice());

    let mut firing: Vec<Alert> = vec![];
    for w in watches.iter().flatten() {
        let error = match w.state.as_str() {
            "TRIP" => false,
            "ERROR" => true,
            _ => continue,
        };
        let mut a = Alert {
            sev: label(&w.severity).to_string(),
            what: w.name.clone(),
            project: w.project.clone(),
            system: w.system.clone(),
            source: "sentinel".into(),
            since: w.since,
            state: if error { "error".into() } else { String::new() },
            about: w.what.full().to_string(),
            place: w.place.clone(),
            action: w.action.clone(),
            evidence: w.evidence.clone(),
            reason: w.reason(),
            ..Default::default()
        };
        owner(
            &mut a,
            Some(&format!("watch {}", w.name.replace('_', "-"))),
            open,
            now,
        );
        firing.push(a);
    }
    if infra_ok {
        let items = red_now(infra);
        for item in &items {
            // A watch red in Prometheus is the same red as its own state file's row above.
            let watch = item
                .strip_prefix("watch ")
                .map(|n| n.replace('_', "-"))
                .filter(|n| {
                    firing
                        .iter()
                        .any(|a| a.source == "sentinel" && a.what.replace('_', "-") == *n)
                });
            if watch.is_some() {
                continue;
            }
            let mut a = Alert {
                sev: "high".into(),
                what: item.clone(),
                source: "red_now".into(),
                ..Default::default()
            };
            owner(&mut a, red_key(item, &items).as_deref(), open, now);
            firing.push(a);
        }
        firing.extend(machinery_rows(infra, open, now));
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

    let mut history: Vec<Action> = match notify {
        Ok(text) => actions::parse_notify(&text)
            .0
            .into_iter()
            .filter(|a| ALERT_SENDERS.contains(&a.actor.as_str()) && a.at >= now - DAYS * 86400)
            .collect(),
        Err(e) => {
            errors.push(format!("agent-notify ledger: {e}"));
            vec![]
        }
    };
    history.sort_by_key(|a| std::cmp::Reverse(a.at));
    let history_older = history.len().saturating_sub(FOLD_ROWS);
    history.truncate(FOLD_ROWS);

    let watches = watches.unwrap_or_default();
    let counts = Counts {
        history: history.len(),
        history_older,
        red_now: if infra_ok { red_now(infra).len() } else { 0 },
        ..counted(&firing, fixes.as_ref(), &watches)
    };
    let strip = BTreeMap::from([
        ("firing", counts.firing),
        ("fixes", counts.fixes_open),
        (
            "watches",
            counts.watches_tripped + counts.watches_error + counts.watches_new,
        ),
    ]);
    let hue = |l: Level| firing.iter().any(|a| a.hue() == l);
    let level = if hue(Level::Red) {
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
    };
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
        errors,
    }
}

/// The tab over the caller's `infra` and `fixes` (`reds::read`, about 6s: each surface keeps
/// both cached), with the watches and the agent-notify ledger read now, since a file read is
/// cheap and a trip must show on the push that announced it.
pub fn read(infra: &Infra, fixes: Result<Reds, String>, now: i64) -> Alerts {
    let (dir, state) = watch_dirs();
    let watches = runner::watches(&dir, &state);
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
        .map(|w| (w.name.replace('-', "_"), w.reason()))
        .collect()
}

/// A project card's count line over `watches`: how many carry `project:` and how many of them
/// are tripped or failing. None when no watch names the project, so a project nothing watches
/// shows no line rather than "0 watches".
pub fn project_badge(watches: &[Watch], project: &str) -> Option<crate::releases::Badge> {
    let mine: Vec<&Watch> = watches.iter().filter(|w| w.project == project).collect();
    let n = |s: &str| mine.iter().filter(|w| w.state == s).count();
    let (trip, error) = (n("TRIP"), n("ERROR"));
    (!mine.is_empty()).then(|| {
        crate::releases::Badge {
            says: format!(
                "{} watch{}, {} firing",
                mine.len(),
                if mine.len() == 1 { "" } else { "es" },
                trip + error
            ),
            level: if trip > 0 {
                crate::releases::Level::Bad
            } else if error > 0 {
                crate::releases::Level::Warn
            } else {
                crate::releases::Level::Ok
            },
            link: None,
        }
        .linked(crate::links::Kind::ProjectAlerts, project)
    })
}

/// `project_badge` over the watches this process's environment names; an unreadable watch
/// directory shows no line (the Alerts tab is the one that says why).
pub fn project_badge_here(project: &str) -> Option<crate::releases::Badge> {
    let (dir, state) = watch_dirs();
    project_badge(&runner::watches(&dir, &state).ok()?, project)
}

/// Sentinel's watch and state directories as this process's environment says.
pub fn watch_dirs() -> (std::path::PathBuf, std::path::PathBuf) {
    let home = std::env::var("HOME").unwrap_or_default();
    runner::watch_dirs(&home, |k| std::env::var(k).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prom::Series;

    const NOW: i64 = 1_762_200_000;

    fn series(labels: &[(&str, &str)], v: f64) -> Series {
        Series {
            labels: labels
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            value: Some(v),
            points: vec![],
        }
    }

    /// Prometheus answering, the exporter and GitHub fine, one runner up, `red` items red.
    fn infra(red: &[&str]) -> Infra {
        let mut i = Infra {
            ok: true,
            ..Default::default()
        };
        i.instant.insert("exporter_up", vec![series(&[], 1.0)]);
        i.instant.insert("api", vec![series(&[], 1.0)]);
        i.instant.insert("rate_left", vec![series(&[], 4000.0)]);
        i.instant.insert(
            "runners",
            vec![series(&[("name", "mini-1"), ("state", "online")], 1.0)],
        );
        i.instant.insert(
            "red",
            red.iter().map(|r| series(&[("item", r)], 1.0)).collect(),
        );
        i.instant.insert(
            "cc",
            vec![
                series(&[("__name__", "cc:domain_status"), ("domain", "ci")], 0.0),
                series(
                    &[
                        ("__name__", "cc:component_status"),
                        ("domain", "ci"),
                        ("component", "pool"),
                    ],
                    0.0,
                ),
            ],
        );
        i
    }

    fn watch(name: &str, state: &str, sev: &str, since: Option<i64>) -> Watch {
        Watch {
            name: name.into(),
            state: state.into(),
            severity: sev.into(),
            since,
            ..Default::default()
        }
    }

    fn red(slug: &str, key: &str, outcome: &str) -> Red {
        Red {
            slug: slug.into(),
            red: key.into(),
            outcome: outcome.into(),
            ..Default::default()
        }
    }

    fn ok_watches() -> Vec<Watch> {
        vec![
            watch("alpha", "OK", "normal", None),
            watch("bravo", "OK", "high", None),
            watch("charlie", "new", "low", None),
        ]
    }

    #[test]
    fn a_standing_hold_is_a_red_row_in_place_of_the_hold_age_watch_and_a_load_hold_is_none() {
        let hold = |resource: &str, kind: &str, by: &str, age: i64| Hold {
            resource: resource.into(),
            kind: kind.into(),
            by: by.into(),
            since: Some(NOW - age),
            ends: false,
            reason: format!("why {resource}"),
        };
        let mut ws = ok_watches();
        ws.push(watch(HOLD_WATCH, "TRIP", "high", Some(NOW - 600)));
        let a = join(
            &infra(&["watch hold_age"]),
            Ok(ws.clone()),
            Ok(Reds::default()),
            Ok(String::new()),
            Ok(vec![
                hold("critical", "resource", "human", 2 * 86400),
                hold("unity", "load", "fleet-pace", 9 * 86400),
                hold("mac-desktop", "claim", "agent-7", 9 * 86400),
                hold("fresh", "resource", "human", 3600),
            ]),
            NOW,
        );
        let rows: Vec<(&str, &str)> = a
            .firing
            .iter()
            .map(|r| (r.what.as_str(), r.source.as_str()))
            .collect();
        // One row a hold: neither the watch's row nor its Prometheus twin stands beside it.
        assert_eq!(rows, [("hold critical", HOLD)]);
        let r = &a.firing[0];
        assert_eq!(r.hue(), Level::Red);
        assert!(r.unfixed());
        assert_eq!(r.since, Some(NOW - 2 * 86400));
        assert!(r.place.contains("agent-hold show critical"), "{}", r.place);
        assert_eq!(r.evidence, "held 2d by human");
        assert_eq!(a.level, Level::Red);
        // Negative control: with no standing hold the watch's own row stays, and a hold read
        // that fails is an error line, never a green tab.
        let a = join(
            &infra(&[]),
            Ok(ws),
            Ok(Reds::default()),
            Ok(String::new()),
            Err("denied".into()),
            NOW,
        );
        assert_eq!(a.firing.len(), 1);
        assert_eq!(a.firing[0].what, HOLD_WATCH);
        assert!(a.errors.contains(&"holds: denied".to_string()));
    }

    #[test]
    fn a_watch_reason_is_its_first_probe_line_past_the_status_header() {
        let probe = |state: &str, out: &str| Watch {
            evidence: out.into(),
            ..watch("chain-lag", state, "high", Some(NOW))
        };
        let w = probe(
            "TRIP",
            "TRIP exit 1 (want 0)\nchain handoff p90 113m, bound 60m\nsecond line",
        );
        assert_eq!(w.reason(), "chain handoff p90 113m, bound 60m");
        // The header alone, or no output, is no reason: the hover says so.
        assert_eq!(probe("TRIP", "TRIP exit 1 (want 0)").reason(), "");
        assert_eq!(probe("OK", "").reason(), "");
        // A blank line between the header and the output is skipped.
        assert_eq!(
            probe("TRIP", "TRIP exit 1 (want 0)\n\n  RED steam.yml: failure").reason(),
            "RED steam.yml: failure"
        );
        // Output with no header is read from its first line, and a long line is cut.
        assert_eq!(
            probe("TRIP", "aws $1,011 ahead of pace").reason(),
            "aws $1,011 ahead of pace"
        );
        let long = probe(
            "TRIP",
            &format!("TRIP exit 1 (want 0)\n{}", "x".repeat(300)),
        )
        .reason();
        assert_eq!(long.chars().count(), crate::fleet::runner::REASON_CHARS + 3);
        assert!(long.ends_with("..."));
        // The reason rides the firing row and the by-name map keys a hyphen as `_`, never ok watches.
        let a = join(
            &infra(&[]),
            Ok(vec![w.clone(), watch("fine", "OK", "low", None)]),
            Ok(Reds::default()),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        assert_eq!(a.firing[0].reason, "chain handoff p90 113m, bound 60m");
        let map = reasons(&a.watches);
        assert_eq!(
            map.into_iter().collect::<Vec<_>>(),
            [(
                "chain_lag".to_string(),
                "chain handoff p90 113m, bound 60m".to_string()
            )]
        );
    }

    #[test]
    fn nothing_tripped_and_nothing_red_is_zero_firing_ok_and_only_the_new_watch_counted() {
        // The negative control: with every watch ok and cc:red_now empty, nothing fires and the
        // tab is ok, so a red one below is the join's doing and not the fixture's.
        let a = join(
            &infra(&[]),
            Ok(ok_watches()),
            Ok(Reds::default()),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        assert_eq!(a.counts.firing, 0, "{:?}", a.firing);
        assert!(a.firing.is_empty());
        assert_eq!(a.level, Level::Ok);
        assert_eq!(
            a.strip["watches"], 1,
            "nothing tripped or failing: the new watch to look at"
        );
        assert_eq!(
            (a.counts.watches, a.counts.watches_ok, a.counts.watches_new),
            (3, 2, 1)
        );
        assert!(a.errors.is_empty(), "{:?}", a.errors);
        assert_eq!(a.health.len(), infra(&[]).health().len());
    }

    #[test]
    fn one_trip_sorts_first_and_turns_the_tab_red() {
        let mut ws = ok_watches();
        ws.push(watch("delta", "TRIP", "low", Some(NOW - 600)));
        ws.push(watch("echo", "ERROR", "high", Some(NOW - 60)));
        let a = join(
            &infra(&["node n1 NotReady"]),
            Ok(ws),
            Ok(Reds::default()),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        let got: Vec<(&str, &str, &str)> = a
            .firing
            .iter()
            .map(|r| (r.what.as_str(), r.source.as_str(), r.state.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("delta", "sentinel", "no owner"),
                ("echo", "sentinel", "error"),
                ("node n1 NotReady", "red_now", "no owner"),
            ]
        );
        assert_eq!(a.level, Level::Red);
        assert_eq!(
            a.strip["watches"], 3,
            "the tripped, failing and new watches"
        );
        assert_eq!(
            (a.counts.firing, a.counts.tripped, a.counts.errors),
            (3, 2, 1)
        );
    }

    #[test]
    fn an_error_alone_is_amber() {
        let mut ws = ok_watches();
        ws.push(watch("echo", "ERROR", "high", None));
        let a = join(
            &infra(&[]),
            Ok(ws),
            Ok(Reds::default()),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        assert_eq!((a.counts.firing, a.level), (1, Level::Warn));
    }

    #[test]
    fn a_fix_that_did_not_hold_is_unfixed_and_an_underscore_watch_is_one_row() {
        let ws = vec![watch("dot_drift", "TRIP", "normal", Some(NOW - 60))];
        let fixes = reds::split(vec![red("ar-5", "watch dot-drift", "came back")]);
        let a = join(
            &infra(&["watch dot_drift"]),
            Ok(ws),
            Ok(fixes),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        let got: Vec<(&str, &str, &str)> = a
            .firing
            .iter()
            .map(|r| (r.what.as_str(), r.owner.as_str(), r.state.as_str()))
            .collect();
        assert_eq!(got, [("dot_drift", "ar-5 came back", "unfixed")]);
        assert_eq!(a.counts.no_owner, 0);
    }

    #[test]
    fn the_owner_is_the_open_fix_filed_under_the_red() {
        let ws = vec![
            watch("playground-nightly", "TRIP", "high", Some(NOW - 3600)),
            watch("queue-starved", "TRIP", "normal", Some(NOW - 60)),
        ];
        let fixes = reds::split(vec![
            red("ar-1", "watch playground-nightly", "fixing"),
            red("ar-2", "runner fleet-dispatch", "queued"),
            red("ar-3", "red agent", "needs merge"),
            red("ar-4", "watch queue-starved", "fixed"),
        ]);
        let a = join(
            // The tripped watch is in cc:red_now too: one row, the watch's.
            &infra(&[
                "watch playground_nightly",
                "runner fleet_dispatch",
                "agent feed frozen",
                "node n1 NotReady",
                "node n2 NotReady",
            ]),
            Ok(ws),
            Ok(fixes),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        let got: Vec<(&str, &str, &str)> = a
            .firing
            .iter()
            .map(|r| (r.what.as_str(), r.owner.as_str(), r.state.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("playground-nightly", "ar-1 fixing", "fixing"),
                // Its only fix settled: nobody holds it now.
                ("queue-starved", "-", "no owner"),
                ("agent feed frozen", "ar-3 needs merge", "fixing"),
                // Two items share `node`: `red node` names neither, so no owner is claimed.
                ("node n1 NotReady", "-", "no owner"),
                ("node n2 NotReady", "-", "no owner"),
                ("runner fleet_dispatch", "ar-2 queued", "queued"),
            ]
        );
        assert_eq!(a.firing[0].slug, "ar-1");
        assert_eq!(a.firing[0].owner_href, "#queue/ar-1");
        assert_eq!((a.counts.fixes_open, a.counts.fixes_settled), (3, 1));
        assert_eq!(a.counts.no_owner, 3);
    }

    #[test]
    fn a_red_is_being_fixed_only_while_its_fix_is_in_hand_and_on_time() {
        let fix = |slug: &str,
                   w: &str,
                   outcome: &str,
                   state: &str,
                   session: Option<&str>,
                   due: Option<i64>| Red {
            state: state.into(),
            session: session.map(String::from),
            due,
            ..red(slug, &format!("watch {w}"), outcome)
        };
        let names = [
            "on-time", "queued", "no-due", "waits", "late", "unheld", "retried", "orphan",
        ];
        let ws = names
            .iter()
            .map(|n| watch(n, "TRIP", "high", Some(NOW - 60)))
            .collect();
        let fixes = reds::split(vec![
            fix(
                "ar-1",
                "on-time",
                "fixing",
                "running",
                Some("lab:dotfiles-agent-7"),
                Some(NOW + 60),
            ),
            // Queued with no session yet: its slug holds it.
            fix("ar-8", "queued", "queued", "queued", None, Some(NOW + 60)),
            // Too few merged fixes for a due time: nothing says it is on time.
            fix("ar-2", "no-due", "queued", "queued", None, None),
            // Waiting on an ask or another item: the human may be what it waits on.
            fix(
                "ar-3",
                "waits",
                "fixing",
                "waiting",
                Some("lab:dotfiles-agent-8"),
                Some(NOW + 60),
            ),
            fix(
                "ar-4",
                "late",
                "fixing",
                "running",
                Some("lab:dotfiles-agent-9"),
                Some(NOW - 1),
            ),
            fix("ar-5", "unheld", "came back", "done", None, None),
            // A fix that did not hold and the new one in hand: the new one owns it.
            fix("ar-6", "retried", "still red", "done", None, None),
            fix(
                "ar-7",
                "retried",
                "fixing",
                "running",
                Some("lab:dotfiles-agent-10"),
                Some(NOW + 60),
            ),
        ]);
        let a = join(
            &infra(&[]),
            Ok(ws),
            Ok(fixes),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        let by = |w: &str| {
            let r = a.firing.iter().find(|r| r.what == w).unwrap();
            (r.fixing_by.as_str(), r.unfixed())
        };
        assert_eq!(by("on-time"), ("dotfiles-agent-7", false));
        assert_eq!(by("queued"), ("ar-8", false));
        assert_eq!(by("no-due"), ("", true));
        assert_eq!(by("waits"), ("", true));
        assert_eq!(by("late"), ("", true));
        assert_eq!(by("unheld"), ("", true));
        assert_eq!(by("retried"), ("dotfiles-agent-10", false));
        assert_eq!(by("orphan"), ("", true));
        assert_eq!(
            a.firing.iter().find(|r| r.what == "retried").unwrap().owner,
            "ar-7 fixing"
        );
        assert_eq!((a.counts.unfixed, a.counts.being_fixed), (5, 3));
        // The tab still lists and hues every one: only the overviews read `unfixed`.
        assert_eq!((a.counts.tripped, a.level), (8, Level::Red));
    }

    #[test]
    fn the_machinery_reds_fire_last_with_the_likeliest_cause_first() {
        let mut i = infra(&[]);
        i.instant.insert("api", vec![series(&[], 0.0)]);
        i.instant.insert(
            "waiting",
            vec![series(
                &[("repo", "app"), ("branch", "main"), ("stuck", "true")],
                7200.0,
            )],
        );
        let a = join(
            &i,
            Ok(vec![watch("delta", "TRIP", "low", None)]),
            Ok(Reds::default()),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        let got: Vec<(&str, &str)> = a
            .firing
            .iter()
            .map(|r| (r.what.as_str(), r.source.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("delta", "sentinel"),
                (
                    "GitHub not answering the exporter: runner rows may be missing",
                    "infra"
                ),
                ("stuck run: app main, 2h, no jobs", "infra"),
            ]
        );
    }

    #[test]
    fn a_repo_with_several_stuck_runs_is_one_row_with_its_oldest_age_and_run_count() {
        let mut i = infra(&[]);
        let run = |repo, branch, wf, age| {
            series(
                &[
                    ("repo", repo),
                    ("branch", branch),
                    ("workflow", wf),
                    ("stuck", "true"),
                ],
                age,
            )
        };
        i.instant.insert(
            "waiting",
            vec![
                run("app", "main", "CI", 3600.0),
                run("app", "feat", "CI", 600.0),
                run("app", "main", "Checks", 7200.0),
                run("web", "main", "CI", 1800.0),
                run("web", "main", "Checks", 600.0),
                run("api", "dev", "E2E", 60.0),
            ],
        );
        let stuck: Vec<String> = machinery(&i)
            .into_iter()
            .filter(|l| l.starts_with("stuck run"))
            .collect();
        assert_eq!(
            stuck,
            [
                "stuck runs: app, 2h, no jobs (3 runs on 2 branches)",
                "stuck run: web main, 30m, no jobs (2 runs: CI, Checks)",
                "stuck run: api dev, 1m, no jobs",
            ]
        );
    }

    #[test]
    fn a_queued_job_no_runner_can_take_is_a_machinery_red_beside_the_down_runners() {
        let mut i = Infra {
            ok: true,
            ..Default::default()
        };
        i.ci.red = vec!["Tests (web) needs [gpu]: no online runner holds gpu".into()];
        assert!(machinery(&i)
            .iter()
            .any(|l| l == "Tests (web) needs [gpu]: no online runner holds gpu"));
    }

    #[test]
    fn a_source_that_fails_is_an_error_line_never_an_empty_green() {
        let down = Infra {
            ok: false,
            error: Some("connection refused".into()),
            ..Default::default()
        };
        let a = join(
            &down,
            Err("no such dir".into()),
            Err("fleet-bench reds: exit 1".into()),
            Err("permission denied".into()),
            Ok(vec![]),
            NOW,
        );
        assert_eq!(
            a.errors,
            [
                "prometheus: connection refused",
                "watches: no such dir",
                "fleet-bench reds: exit 1",
                "agent-notify ledger: permission denied",
            ]
        );
        assert_eq!(
            a.level,
            Level::Nodata,
            "nothing firing that was read is not ok"
        );
        assert!(a.health.is_empty());
        // Unread fixes: a trip's owner is unknown, not "no owner".
        let a = join(
            &infra(&[]),
            Ok(vec![watch("delta", "TRIP", "low", None)]),
            Err("exit 1".into()),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        assert_eq!(a.firing[0].state, crate::reading::NOT_READ);
    }

    #[test]
    fn history_is_the_alert_senders_pages_of_the_window_newest_first_capped() {
        let stamp = |ago: i64| {
            chrono::DateTime::from_timestamp(NOW - ago, 0)
                .unwrap()
                .to_rfc3339()
        };
        let mut log = String::new();
        for i in 0..(FOLD_ROWS as i64 + 3) {
            log += &format!(
                "{}\tlow\tSentinel: w{i}\tw{i} back to normal after 4m.\n",
                stamp(60 + i)
            );
        }
        log += &format!("{}\thigh\tNeeds you\t1 new needs you\n", stamp(10));
        log += &format!(
            "{}\thigh\tSentinel: old\told TRIPPED\n",
            stamp(DAYS * 86400 + 60)
        );
        let a = join(
            &infra(&[]),
            Ok(ok_watches()),
            Ok(Reds::default()),
            Ok(log),
            Ok(vec![]),
            NOW,
        );
        assert_eq!(
            (a.history.len(), a.counts.history, a.counts.history_older),
            (FOLD_ROWS, FOLD_ROWS, 3)
        );
        assert!(a.history.iter().all(|h| h.actor == "sentinel"));
        assert_eq!(a.history[0].text, "w0 back to normal after 4m.");
        assert!(a.history.windows(2).all(|p| p[0].at >= p[1].at));
    }

    fn am(name: &str, sev: &str, summary: &str) -> Firing {
        Firing {
            name: name.into(),
            severity: sev.into(),
            since: Some(NOW - 120),
            summary: summary.into(),
            labels: [("namespace".to_string(), "freqtrade".to_string())].into(),
            receivers: vec!["ntfy".into()],
            ..Default::default()
        }
    }

    #[test]
    fn alertmanager_rows_fire_last_and_take_their_rules_hue() {
        // Info alone gives the tab no hue: the negative control for the two below.
        let mut i = infra(&[]);
        i.alertmanager = Some(Ok(vec![am("CPUThrottlingHigh", "info", "")]));
        let a = join(
            &i,
            Ok(ok_watches()),
            Ok(Reds::default()),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        assert_eq!(
            (a.counts.firing, a.counts.alertmanager, a.level),
            (1, 1, Level::Ok)
        );
        assert_eq!(
            (
                a.firing[0].what.as_str(),
                a.firing[0].sev.as_str(),
                a.firing[0].state.as_str()
            ),
            ("CPUThrottlingHigh", "low", "firing"),
            "a row is its rule"
        );

        i.alertmanager = Some(Ok(vec![
            am("CPUThrottlingHigh", "info", ""),
            am("NodeOomKill", "warning", "n1 killed 2 processes"),
        ]));
        let a = join(
            &i,
            Ok(ok_watches()),
            Ok(Reds::default()),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        assert_eq!(a.level, Level::Warn, "a warning needs a look");

        i.alertmanager = Some(Ok(vec![
            am("NodeOomKill", "warning", "n1 killed 2 processes"),
            am(
                "HomelabBackupStale",
                "critical",
                "Backup stale: freqtrade/lab",
            ),
        ]));
        let mut ws = ok_watches();
        ws.push(watch("delta", "TRIP", "low", Some(NOW - 60)));
        let a = join(
            &i,
            Ok(ws),
            Ok(Reds::default()),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        assert_eq!(a.level, Level::Red);
        let got: Vec<(&str, &str, &str)> = a
            .firing
            .iter()
            .map(|r| (r.what.as_str(), r.source.as_str(), r.sev.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("delta", "sentinel", "low"),
                ("HomelabBackupStale", "alertmanager", "high"),
                ("NodeOomKill", "alertmanager", "normal"),
            ]
        );
        let r = &a.firing[1];
        assert_eq!(r.about, "HomelabBackupStale");
        assert!(r.action.contains("routed to ntfy"), "{}", r.action);
        let page = &r.pages[0];
        assert_eq!(page.what, "Backup stale: freqtrade/lab");
        assert_eq!(page.place, "namespace=freqtrade");
        assert_eq!(
            (a.counts.tripped, a.counts.no_owner),
            (1, 1),
            "a rule is neither a tripped watch nor a red with no owner"
        );
    }

    #[test]
    fn a_rule_firing_in_many_places_is_one_row_with_its_alerts_and_counts_each() {
        let mut i = infra(&[]);
        let cve = |sev: &str, img: &str, ago: i64| Firing {
            since: Some(NOW - ago),
            labels: [("image".to_string(), img.to_string())].into(),
            ..am(
                "HomelabCriticalVulnerability",
                sev,
                &format!("CVEs in {img}"),
            )
        };
        i.alertmanager = Some(Ok(vec![
            cve("warning", "alpine", 60),
            am(
                "HomelabBackupStale",
                "critical",
                "Backup stale: freqtrade/lab",
            ),
            cve("critical", "postgres", 30),
            cve("warning", "nginx", 600),
        ]));
        let a = join(
            &i,
            Ok(ok_watches()),
            Ok(Reds::default()),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        let got: Vec<(&str, &str, usize)> = a
            .firing
            .iter()
            .map(|r| (r.what.as_str(), r.sev.as_str(), r.pages.len()))
            .collect();
        assert_eq!(
            got,
            [
                ("HomelabCriticalVulnerability", "high", 3),
                ("HomelabBackupStale", "high", 1),
            ],
            "the rule takes its worst alert's severity"
        );
        let rule = &a.firing[0];
        assert_eq!(rule.since, Some(NOW - 600), "its oldest start");
        let places: Vec<&str> = rule.pages.iter().map(|p| p.place.as_str()).collect();
        assert_eq!(places, ["image=postgres", "image=nginx", "image=alpine"]);
        assert!(
            rule.text().contains("image=nginx"),
            "a search finds a place"
        );
        assert!(rule.action.contains("routed to ntfy"), "shared: on the row");
        // The counts are rows, the alerts under them their own count.
        let c = &a.counts;
        assert_eq!((c.firing, c.alertmanager, c.alertmanager_alerts), (2, 2, 4));
        assert_eq!(a.strip["firing"], 2);
        assert_eq!((a.strip["fixes"], a.strip["watches"]), (0, 1));
        assert_eq!(a.pages().count(), 4, "a machine page matches each alert");

        // A rule going from one place to two keeps its row: the same what and place.
        let key = |a: &Alerts| (a.firing[0].what.clone(), a.firing[0].place.clone());
        i.alertmanager = Some(Ok(vec![cve("warning", "alpine", 60)]));
        let one = join(
            &i,
            Ok(vec![]),
            Ok(Reds::default()),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        let mut other = cve("warning", "nginx", 600);
        other.description = "nginx has 3".into();
        i.alertmanager = Some(Ok(vec![cve("warning", "alpine", 60), other]));
        let two = join(
            &i,
            Ok(vec![]),
            Ok(Reds::default()),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        assert_eq!(key(&one), key(&two));
        // Text the alerts do not share is each alert's, never one alert's on the row.
        let rule = &two.firing[0];
        assert_eq!(rule.about, "", "the descriptions differ");
        let abouts: Vec<&str> = rule.pages.iter().map(|p| p.about.as_str()).collect();
        assert_eq!(
            abouts,
            [
                "HomelabCriticalVulnerability: nginx has 3",
                "HomelabCriticalVulnerability"
            ]
        );
        assert_eq!(one.firing[0].about, "HomelabCriticalVulnerability");
    }

    #[test]
    fn alertmanager_unread_is_an_error_line_and_not_all_clear() {
        let mut i = infra(&[]);
        i.alertmanager = Some(Err("cannot read https://am".into()));
        let a = join(
            &i,
            Ok(ok_watches()),
            Ok(Reds::default()),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        assert_eq!(a.errors, ["alertmanager: cannot read https://am"]);
        assert_eq!(a.level, Level::Nodata);
    }

    #[test]
    fn the_chips_filter_the_firing_rows() {
        let mut ws = ok_watches();
        ws.push(watch("delta", "TRIP", "low", None));
        ws.push(watch("echo", "ERROR", "high", None));
        let a = join(
            &infra(&[]),
            Ok(ws),
            Ok(Reds::default()),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        let v = crate::table::View::new::<Alert>("", "error", "", "");
        let (rows, s) = v.summary(&a.firing);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].what, "echo");
        assert!(
            s.states.iter().any(|c| c.name == "trip" && c.n == 1),
            "{:?}",
            s.states
        );
    }

    #[test]
    fn a_firing_row_takes_its_watchs_project_else_its_fix_items_and_the_facet_filters_on_it() {
        let mut ws = ok_watches();
        let mut tagged = watch("ucp-nightly", "TRIP", "high", None);
        tagged.project = "unity-core-playground".into();
        ws.push(tagged);
        ws.push(watch("fleet-drain", "TRIP", "normal", None));
        ws.push(watch("untracked", "TRIP", "normal", None));
        let mut fix = red("ar-5", "watch fleet-drain", "fixing");
        fix.project = "agent-runtime".into();
        let mut other = red("ar-6", "watch ucp-nightly", "queued");
        other.project = "dotfiles".into();
        let fixes = Reds {
            open: vec![fix, other],
            ..Default::default()
        };
        let a = join(
            &infra(&[]),
            Ok(ws),
            Ok(fixes),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        let project = |what: &str| {
            a.firing
                .iter()
                .find(|r| r.what == what)
                .map(|r| r.project.clone())
        };
        assert_eq!(
            project("ucp-nightly").as_deref(),
            Some("unity-core-playground")
        );
        assert_eq!(project("fleet-drain").as_deref(), Some("agent-runtime"));
        assert_eq!(project("untracked").as_deref(), Some(""));
        let v = crate::table::View::new::<Alert>("project:unity-core-playground", "", "", "");
        let (rows, s) = v.summary(&a.firing);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].what, "ucp-nightly");
        let facet = s
            .facets
            .iter()
            .find(|f| f.key == "project")
            .expect("a project facet");
        assert!(
            facet.values.iter().any(|x| x.value == "agent-runtime"),
            "{:?}",
            facet.values
        );
    }

    #[test]
    fn a_firing_row_takes_its_watchs_system_and_the_facet_filters_on_it() {
        let mut ws = ok_watches();
        for (name, system) in [
            ("ucp-nightly", "unity"),
            ("fleet-drain", "fleet"),
            ("bare", ""),
        ] {
            let mut w = watch(name, "TRIP", "normal", None);
            w.system = system.into();
            ws.push(w);
        }
        let a = join(
            &infra(&[]),
            Ok(ws),
            Ok(Reds::default()),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        let system = |what: &str| {
            a.firing
                .iter()
                .find(|r| r.what == what)
                .map(|r| r.system.clone())
        };
        assert_eq!(system("ucp-nightly").as_deref(), Some("unity"));
        assert_eq!(system("bare").as_deref(), Some(""));
        let v = crate::table::View::new::<Alert>("system:unity", "", "", "");
        let (rows, s) = v.summary(&a.firing);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].what, "ucp-nightly");
        let facet = s
            .facets
            .iter()
            .find(|f| f.key == "system")
            .expect("a system facet");
        let values: Vec<&str> = facet.values.iter().map(|x| x.value.as_str()).collect();
        assert!(
            values.contains(&"unity") && values.contains(&"fleet"),
            "{values:?}"
        );
        assert!(!values.contains(&""), "{values:?}");
    }

    #[test]
    fn a_project_card_counts_its_watches_and_the_ones_firing_and_a_fleet_wide_watch_is_nobodys() {
        let mut ws = vec![
            watch("a", "OK", "high", None),
            watch("b", "TRIP", "high", None),
            watch("c", "ERROR", "high", None),
            watch("d", "OK", "high", None),
            watch("fleet", "TRIP", "high", None),
        ];
        for w in &mut ws[..3] {
            w.project = "dotfiles".into();
        }
        ws[3].project = "home-config".into();
        let b = project_badge(&ws, "dotfiles").expect("three watches name it");
        assert_eq!(b.says, "3 watches, 2 firing");
        assert_eq!(b.level, crate::releases::Level::Bad);
        let one = project_badge(&ws, "home-config").unwrap();
        assert_eq!(
            (one.says.as_str(), one.level),
            ("1 watch, 0 firing", crate::releases::Level::Ok)
        );
        assert!(project_badge(&ws, "trader").is_none(), "no watch, no line");
        ws[1].state = "OK".into();
        assert_eq!(
            project_badge(&ws, "dotfiles").unwrap().level,
            crate::releases::Level::Warn,
            "an error alone is amber"
        );
    }

    #[test]
    fn a_watch_table_tiles_its_states_in_their_hue_and_searches_name_project_place_and_severity() {
        use crate::table::View;
        use crate::vocab::Level;
        let mut ws = vec![
            watch("board-open", "TRIP", "high", None),
            watch("dream", "ERROR", "normal", None),
            watch("fresh", "new", "low", None),
            watch("disk", "OK", "normal", None),
        ];
        ws[0].project = "dotfiles".into();
        ws[3].place = "nas:/mnt".into();
        let n = |q: &str, s: &str| View::new::<Watch>(q, s, "", "").apply(&ws).len();
        for (s, want) in [("trip", 1), ("error", 1), ("new", 1), ("ok", 1), ("all", 4)] {
            assert_eq!(n("", s), want, "{s}");
        }
        assert_eq!(n("dotfiles", ""), 1, "project");
        assert_eq!(n("nas", ""), 1, "place");
        assert_eq!(n("severity:normal", ""), 2);
        assert_eq!(n("board", ""), 1, "name");
        // Negative control: a word no watch carries keeps none.
        assert_eq!(n("zzz", ""), 0);
        let (rows, s) = View::new::<Watch>("", "", "", "").summary(&ws);
        assert_eq!(
            rows[0].name, "board-open",
            "no sort keeps the reader's order, worst first"
        );
        let tone = |name: &str| s.states.iter().find(|c| c.name == name).unwrap().tone;
        assert_eq!(
            (tone("trip"), tone("error"), tone("ok"), tone("new")),
            (Some(Level::Bad), Some(Level::Bad), Some(Level::Ok), None)
        );
        let by_sev = View::new::<Watch>("", "", "severity", "asc").apply(&ws);
        assert_eq!(
            by_sev
                .iter()
                .map(|w| w.severity.as_str())
                .collect::<Vec<_>>(),
            ["high", "normal", "normal", "low"],
            "severity sorts by rank as Firing's does, not by spelling"
        );
    }
}
