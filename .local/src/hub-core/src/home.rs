//! The Home tab for both surfaces: what needs the human, the vitals and the health chips the
//! briefing reads; the running items are `running`, the Queue's and a project's In flight; the status
//! grid over it is `cards`, one card per tab. It joins what the other readers already read (fleet-sessions'
//! `state.json`, `queue::Queue`, `infra::Infra`, read by `gather`), and `build` reads nothing
//! itself, so it is pure and both surfaces get the same rows in the same order.
//!
//! One row per thing that waits: a session with a pending ask shows the ask, not the session as
//! well, and a queue item waiting on a session already shown adds nothing. A waiting item an ask
//! holds (its `ask:<id>` tag, or the ask's Claude session last among its Claude `sessions`, a
//! trainee's opencode session after it skipped) shows on the ask's row after that session ends, and
//! one whose last session's ask was answered leaves the list. An audit ask (`audit_of`) and a
//! trainee run's wait list nothing: the fleet answers both, no human waits. Sessions are matched
//! to a queue item by their tmux session name, the one name an item and a state row carry; an ask
//! finds its session by `claude_session` alone (the state row's `session_id`), never by name.
//!
//! `needs` is the one ranking of that list: every surface, `hub needs --json`, the briefing's
//! Needs you, fleet-bench's asks digest and the needs pager read its order, and none re-sorts it. A row's `Score` is counted
//! from facts (who can act, whether it stops running work, what it holds, how long it waited, a
//! sheet row's own priority), never a model's number.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::boards;
use crate::fleet::ts;
use crate::infra::Infra;
use crate::proposals::Proposal;
use crate::queue::{Item, Queue, State};
use crate::reading::State as Reading;
use crate::tasks::{Feed, Row};

/// The health chips, in the order the strip shows them (the `cc:domain_status` domains).
pub const DOMAINS: [&str; 12] = [
    "k3s", "machines", "ci", "projects", "prod", "llm", "agents", "spend", "platform", "queue",
    "home", "other",
];
/// Is `kind` a row type only the human can do: its `human_only` in fleet-dispatch's kinds.json,
/// the home of the row kinds (notes-cli README, "The task row"). A human-sheet row of another type
/// is work an agent can take, so it never needs the human.
pub fn human_only(kind: &str) -> bool {
    crate::text::kinds()
        .get(kind)
        .is_some_and(|v| v["human_only"] == Value::Bool(true))
}

/// The priorities a human-sheet row needs before it joins NEEDS YOU; a `#normal`, untagged
/// (notes-cli `md::DEFAULT_PRIORITY`) or `#low` row waits on the sheet. A row that truly blocks
/// the human is triaged to `#high`. Why: `#normal` is the default for new work, so counting it
/// floods NEEDS YOU with to-dos that block nothing.
pub const SHEET_PRIORITIES: [&str; 2] = ["urgent", "high"];
/// The domains shown even when Prometheus has no status for them, so a missing one reads as no data:
/// k3s and ci are the platform, and projects holds the playground and dotfiles CI watches that left ci.
pub(crate) const ALWAYS: [&str; 3] = ["k3s", "ci", "projects"];
/// How much of a question or reason a row keeps.
pub const TEXT_MAX: usize = 160;
/// How many rows of a list Home shows: a glance, not the list. The TUI folds the rest under "+N
/// more"; agent-web sends this many rows a Needs you or Proposals page, and ends Running in a link
/// to all of it on Queue.
pub const SHOWN: usize = 6;
/// fleet-state.timer rewrites `state.json` every minute; past this many seconds without a
/// rewrite Home says the state stopped, instead of showing an old list as if it were now. The
/// number is `FLEET_STATE_STALE_SECS` in `.config/fleet-sessions/state.conf`, which fleet-sessions
/// reads too; a conf that does not carry it as a plain number fails the build.
pub const FLEET_STATE_STALE_SECS: i64 = conf_number(
    include_str!("../../../../.config/fleet-sessions/state.conf"),
    "FLEET_STATE_STALE_SECS",
);

/// The whole number after `key=` on the line that starts with it. A const fn, so a missing or
/// non-numeric value stops the build.
const fn conf_number(conf: &str, key: &str) -> i64 {
    let (c, k) = (conf.as_bytes(), key.as_bytes());
    let mut i = 0;
    while i + k.len() < c.len() {
        let mut m = i == 0 || c[i - 1] == b'\n';
        let mut j = 0;
        while m && j < k.len() {
            m = c[i + j] == k[j];
            j += 1;
        }
        if m && c[i + k.len()] == b'=' {
            let (mut n, mut at, mut digits) = (0i64, i + k.len() + 1, 0);
            while at < c.len() && c[at].is_ascii_digit() {
                n = n * 10 + (c[at] - b'0') as i64;
                at += 1;
                digits += 1;
            }
            assert!(
                digits > 0 && (at == c.len() || c[at] == b'\n' || c[at] == b'\r'),
                "the conf key is not a number alone on its line"
            );
            return n;
        }
        i += 1;
    }
    panic!("the conf key is missing")
}

/// What a row is, and who owns it (`Kind::owner`): `build` keeps the human's kinds in `Home.needs`
/// and moves the agent's to `Home.routed`. Conditions (Hold to Red) list after every scored row,
/// in this order. A condition has no score, so the needs pager never pages it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A hold that has stopped every dispatch pass (`fleet-dispatch stopped`): how long, why and
    /// what clears it, in one line. A condition with no score, so the needs pager leaves it to
    /// the queue-starved watch. Agent work: `build` routes it.
    Stopped,
    /// A pending `agent-ask`, answered by its id.
    Ask,
    /// A session fleet-sessions buckets NEEDS with no ask: a dialog, a permission or a stop.
    Session,
    /// A queue item waiting with no session or ask shown for it.
    Queue,
    /// An open `#urgent` or `#high` row of a project's human sheet that only the human can do
    /// ([`human_only`]), with no ask, session or queue item shown for it.
    Sheet,
    /// A hold the human set that has stood a day (`holds::Hold::standing`): it waits on their
    /// release. Alerts shows it red too, beside the holds an agent set.
    Hold,
    /// A runner stopped at its budget today (`signals::budget_stop`): it waits for a raise.
    Budget,
    /// A `night` queue item that finished failed.
    Night,
    /// A NEEDS YOU line of the home-k3s janitor (`signals::janitor`).
    Janitor,
    /// A repo whose nightly on main is red.
    Nightly,
    /// An item of `cc:red_now`.
    Red,
}

/// What a row asks of the human, the one naming both surfaces filter and draw it by: the
/// serialized slug is what `kind:` matches and the label is its chip and KIND cell. A session
/// takes its open dialog's, read by `boards::state`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NeedKind {
    Plan,
    Ask,
    Perm,
    Turn,
    Blocked,
    Todo,
    Red,
    Stopped,
}

impl NeedKind {
    /// In chip order.
    pub const ALL: [NeedKind; 8] = [
        NeedKind::Plan,
        NeedKind::Ask,
        NeedKind::Perm,
        NeedKind::Turn,
        NeedKind::Blocked,
        NeedKind::Todo,
        NeedKind::Red,
        NeedKind::Stopped,
    ];

    pub fn slug(self) -> &'static str {
        match self {
            NeedKind::Plan => "plan",
            NeedKind::Ask => "ask",
            NeedKind::Perm => "perm",
            NeedKind::Turn => "turn",
            NeedKind::Blocked => "blocked",
            NeedKind::Todo => "todo",
            NeedKind::Red => "red",
            NeedKind::Stopped => "stopped",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            NeedKind::Plan => "Plan to approve",
            NeedKind::Ask => "Question",
            NeedKind::Perm => "Permission",
            NeedKind::Turn => "Your turn",
            NeedKind::Blocked => "Blocked",
            NeedKind::Todo => "To do",
            NeedKind::Red => "Failing",
            NeedKind::Stopped => "Stopped",
        }
    }

    /// A condition row's: a budget stop waits on a raise and a hold on its release, as a blocked
    /// item does; every other condition is a failure.
    fn of_condition(kind: Kind) -> NeedKind {
        match kind {
            Kind::Budget | Kind::Hold => NeedKind::Blocked,
            _ => NeedKind::Red,
        }
    }

    /// A session row's, from its open question (`agent_core::transcript::Question::kind`); a
    /// session with none, or a closing message that asks, waits for its turn.
    pub fn of_dialog(dialog: &str) -> NeedKind {
        match dialog {
            "choice" => NeedKind::Ask,
            "tool" => NeedKind::Perm,
            "plan" => NeedKind::Plan,
            _ => NeedKind::Turn,
        }
    }

    /// This kind with its label, as a dialog outside Home carries it.
    pub fn tag(self) -> NeedTag {
        NeedTag {
            kind: self,
            label: self.label(),
        }
    }
}

/// Who a row's work belongs to: Needs you lists only what the human alone can do (ar-4018); the
/// rest is routed through the agent system and shows on the tab that owns it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    Human,
    Agent,
}

impl Kind {
    /// The one place that says whether a kind of row is the human's or agent work. A match with no
    /// wildcard, so a new kind cannot compile without a verdict. An agent kind's rows land in
    /// `Home::routed`, not `Home::needs`; the tab that shows each is named here.
    pub fn owner(self) -> Owner {
        match self {
            // The human's alone: a wait on them, or a call only they make.
            Kind::Ask | Kind::Session | Kind::Queue | Kind::Sheet => Owner::Human,
            // A raise is their call; the janitor is addressed to them. A critical mail is its
            // human-sheet row (`Kind::Sheet`), not a kind of its own.
            Kind::Budget | Kind::Janitor => Owner::Human,
            // A hold the human set: only their word releases it.
            Kind::Hold => Owner::Human,
            // A failed tier-3 task: the Queue tab, its board row open for dispatch.
            Kind::Night => Owner::Agent,
            // A `cc:red_now` item: Alerts, with its owner and fix.
            Kind::Red => Owner::Agent,
            // A red nightly on main: the Main red card and Alerts.
            Kind::Nightly => Owner::Agent,
            // A dispatch hold: the Queue flow strip and the queue-starved watch.
            Kind::Stopped => Owner::Agent,
        }
    }

    /// What a row of this kind is, for a card with no answer form of its own: an ask and a
    /// session have a card, so they say nothing here.
    pub fn what(self) -> &'static str {
        match self {
            Kind::Stopped => "dispatch",
            Kind::Ask | Kind::Session => "",
            Kind::Queue => "queue item",
            Kind::Sheet => "your sheet",
            Kind::Budget => "budget stop",
            Kind::Hold => "hold",
            Kind::Night => "night task",
            Kind::Janitor => "home cluster",
            Kind::Nightly => "nightly failed",
            Kind::Red => "red now",
        }
    }
}

/// One row of NEEDS YOU.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Need {
    pub kind: Kind,
    /// What it asks of the human.
    pub need: NeedKind,
    /// Its place in `needs`' order, from 1, whatever a view does to the rows.
    pub rank: usize,
    pub project: String,
    pub text: String,
    /// What the row acts on: the ask id, the session's tmux target, the queue slug, the sheet
    /// row's id (its text when it has none), the repo or the red item.
    pub id: String,
    /// The tmux target (`server/session:window`) of the session behind the row, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// When it started waiting, unix seconds, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<i64>,
    /// An ask's recommended option, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recommend: Option<String>,
    /// What the row counted, for an ask, a session, a queue item or a sheet row; a condition
    /// (Stopped, Hold to Red) is not a wait, and has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<Score>,
    /// An ask row's whole record, joined here so a surface draws its answer card from the row
    /// and never finds it again in a second list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ask: Option<boards::Ask>,
    /// The queue item the row stands for (an ask's, a session's, a waiting item's own), so a
    /// surface that lists the item draws this row's card for it (`Home::needs_for`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
}

/// A row as the pages receive it: the row, and the words every surface draws it with, so no page
/// keeps its own table of kind labels or of what a kind of row is.
#[derive(Serialize)]
struct NeedRow<'a> {
    #[serde(flatten)]
    need: &'a Need,
    /// The kind as drawn: the chip, the KIND cell and the card's band lead with it.
    label: &'static str,
    /// Why it sits where it does (`Need::holds`).
    holds: String,
    /// `holds` as a card's band says it, with no column header to name it ("holds session").
    holds_line: String,
    /// What kind of row it is, for a card with no answer form (`Kind::what`).
    what: &'static str,
}

impl<'a> NeedRow<'a> {
    fn of(need: &'a Need) -> NeedRow<'a> {
        NeedRow {
            need,
            label: need.need.label(),
            holds: need.holds(),
            holds_line: need.holds_line(),
            what: need.kind.what(),
        }
    }
}

fn need_rows<S: serde::Serializer>(needs: &[Need], s: S) -> Result<S::Ok, S::Error> {
    s.collect_seq(needs.iter().map(NeedRow::of))
}

/// A session's open dialog as a Needs you kind, for the pane that shows it outside Home.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct NeedTag {
    pub kind: NeedKind,
    pub label: &'static str,
}

impl Need {
    /// Where a tap on the row leads off Home: its session or queue item, else Needs you filtered
    /// to its kind, where its answer card or close button is.
    pub fn link(&self) -> crate::links::Link {
        use crate::links::{Kind as L, Link};
        match self.kind {
            Kind::Session => Link::to(L::Session, self.target.as_deref().unwrap_or(&self.id)),
            Kind::Queue => Link::to(L::Queue, &self.id),
            Kind::Ask => Link::to(L::Ask, &self.id),
            _ => Link::to(L::Needs, self.need.label()),
        }
    }

    /// Whether the daily Decisions batch lists it, and Needs you and the needs pager leave it
    /// out: an ask the judge levelled below critical (`Ask::batchable`), or a session waiting on
    /// a plan approval. What is not a decision waits on the human today.
    pub fn is_decision(&self) -> bool {
        match self.kind {
            Kind::Ask => self.ask.as_ref().is_some_and(boards::Ask::batchable),
            Kind::Session => self.need == NeedKind::Plan,
            _ => false,
        }
    }

    /// Whether the needs pager may page it: an ask that is not a decision and holds a session,
    /// a queue item or later work, or any other row that is not a decision (a session at a
    /// dialog, a queue item). A decision waits for the briefing's daily batch.
    pub fn pages(&self) -> bool {
        match self.kind {
            Kind::Ask => !self.is_decision() && !self.holds().is_empty(),
            _ => !self.is_decision(),
        }
    }

    /// Why it sits where it does: what it holds, or a sheet row's `#priority`.
    pub fn holds(&self) -> String {
        match &self.score {
            Some(s) if !s.holds.is_empty() => s.holds.clone(),
            Some(Score {
                priority: Some(p), ..
            }) => format!("#{p}"),
            _ => String::new(),
        }
    }

    /// `holds` as a card's band says it, with no column header to name it: "holds session, 2 phases"
    /// for what a row holds, a sheet row's `#priority` as it is.
    pub fn holds_line(&self) -> String {
        match &self.score {
            Some(s) if !s.holds.is_empty() => format!("holds {}", s.holds),
            _ => self.holds(),
        }
    }
}

impl crate::table::Row for Need {
    const COLUMNS: &'static [&'static str] =
        &["rank", "kind", "project", "waited", "holds", "what"];
    const STATES: &'static [&'static str] = &[
        "all",
        "Plan to approve",
        "Question",
        "Permission",
        "Your turn",
        "Blocked",
        "To do",
        "Failing",
        "Stopped",
    ];
    const FACETS: &'static [&'static str] = &["project"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "what";
    const GLANCE: &'static [&'static str] = &["kind", "project", "waited"];

    fn val(&self, col: &str) -> crate::table::Val {
        use crate::table::Val;
        match col {
            "rank" => Val::Num(self.rank as f64),
            "kind" => Val::word(self.need.slug()),
            "project" => Val::word(&self.project),
            // Earlier is bigger, so a header's first click puts the longest wait on top.
            "waited" => self.since.map_or(Val::None, |s| Val::Num(-(s as f64))),
            "holds" => Val::word(&self.holds()),
            "what" => Val::word(&self.text),
            _ => Val::None,
        }
    }

    fn in_state(&self, s: &str) -> bool {
        self.need.label() == s
    }

    /// A bare word searches what the row says, its kind as drawn and the id it acts on.
    fn text(&self) -> String {
        [
            self.need.label(),
            &self.project,
            &self.holds(),
            &self.text,
            &self.id,
        ]
        .join("\n")
        .to_lowercase()
    }
}

mod gather_needs;
mod score;
pub use score::Score;

/// An ask the judge said a machine could answer (`take-recommend`, `answer:<text>`). An approval
/// is the human's whatever the verdict says, and a gate is judged like a question; an error or no
/// verdict is the human's.
fn machine_can_answer(kind: &str, judge: &str) -> bool {
    kind != "approval" && (judge == "take-recommend" || judge.starts_with("answer:"))
}

/// One running queue item, with its plan's progress when its session has a checklist, and each
/// thing it links to, joined at read time from the store that owns it (lifecycle.md: nothing
/// stores a link): its board row and that row's epic (`#of/`), its session's PR and CI.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Running {
    pub slug: String,
    #[serde(deserialize_with = "crate::display::read::name")]
    pub title: crate::display::Shown,
    pub project: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phases: Option<boards::Phases>,
    /// The board row's id (`ar-1494`): the item's `row:`, else its `from: board:`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<String>,
    /// The epic the row's `#of/` names, when the board feed was read and has the row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub epic: Option<String>,
    /// That epic's system, the area of its `epic(<system>):` row (`dispatch`, `views`): the
    /// category the Projects chip groups running work by.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area: Option<String>,
    /// The PR as a row prints it (`#1871`) and its page: the session's, else the item's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    /// The session's PR state (`open`, `merged`), lower case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr_state: Option<String>,
    /// The session's CI on that PR as fleet-sessions read it, lower case, and where its checks are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ci: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ci_url: Option<String>,
    /// fleet-sessions' overdue verdict is set on its session row (`overdue`, the shepherd's rule). Read from
    /// the row, not `phases`: the verdict can sit on the session running a phase, which may have no
    /// checklist of its own.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub overdue: bool,
}

impl Running {
    /// `2/4`, or empty with no checklist.
    pub fn phase(&self) -> String {
        self.phases.as_ref().map_or(String::new(), |p| p.shown())
    }

    /// fleet-sessions writes the PR's CI as `PASS`, `FAIL`, `PENDING` or `NONE` (fleet-states.md).
    pub fn ci_failing(&self) -> bool {
        self.ci.as_deref() == Some("fail")
    }
}

impl crate::table::Row for Running {
    const COLUMNS: &'static [&'static str] = &[
        "item", "project", "row", "epic", "phase", "eta", "pr", "ci", "since",
    ];
    const STATES: &'static [&'static str] = &["all", "Overdue", "CI failing", "No session"];
    const FACETS: &'static [&'static str] = &["project", "epic", "ci"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "item";
    const GLANCE: &'static [&'static str] = &["project", "eta", "since"];

    fn val(&self, col: &str) -> crate::table::Val {
        use crate::table::Val;
        let text = |s: Option<&str>| s.map_or(Val::None, Val::word);
        match col {
            "item" => text(Some(self.title.full())),
            "project" => text(Some(&self.project)),
            "row" => text(self.row.as_deref()),
            "epic" => text(self.epic.as_deref()),
            "phase" => text(Some(&self.phase())),
            "eta" => self
                .phases
                .as_ref()
                .and_then(|p| p.eta_epoch)
                .map_or(Val::None, |e| Val::Num(e as f64)),
            "pr" => text(self.pr.as_deref()),
            "ci" => text(self.ci.as_deref()),
            "since" => text(self.started.as_deref()),
            _ => Val::None,
        }
    }

    /// The phase sorts by how far through it is, not by its text (`10/12` after `2/4`).
    fn rank(&self, col: &str) -> crate::table::Val {
        use crate::table::Val;
        match (col, &self.phases) {
            ("phase", Some(p)) if p.total > 0 => Val::Num(p.done as f64 / p.total as f64),
            _ => self.val(col),
        }
    }

    /// The item opens its session, else its queue item; project, row and epic their own homes; PR
    /// and CI their forge pages.
    fn link(&self, col: &str) -> Option<crate::links::Link> {
        use crate::links::{Kind, Link};
        let some = |s: Option<&str>| s.filter(|s| !s.is_empty()).map(String::from);
        match col {
            "item" => Some(match some(self.target.as_deref()) {
                Some(t) => Link::To(Kind::Session, t),
                None => Link::to(Kind::Queue, &self.slug),
            }),
            "project" => some(Some(&self.project)).map(|p| Link::To(Kind::Project, p)),
            "row" => some(self.row.as_deref()).map(|r| Link::To(Kind::Row, r)),
            "epic" => some(self.epic.as_deref()).map(|e| Link::To(Kind::Row, e)),
            "pr" => some(self.pr_url.as_deref()).map(Link::Url),
            "ci" => some(self.ci_url.as_deref()).map(Link::Url),
            _ => None,
        }
    }

    fn in_state(&self, s: &str) -> bool {
        match s {
            "Overdue" => self.overdue,
            "CI failing" => self.ci_failing(),
            "No session" => self.target.is_none(),
            _ => false,
        }
    }

    /// A bare word searches the title, the slug, the project, the row, the epic and the next phase.
    fn text(&self) -> String {
        let next = self.phases.as_ref().and_then(|p| p.next.as_deref());
        [
            Some(self.title.full()),
            Some(self.slug.as_str()),
            Some(self.project.as_str()),
            self.row.as_deref(),
            self.epic.as_deref(),
            next,
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Ok,
    Warn,
    Red,
    #[default]
    Nodata,
}

/// A chip or tile hue on a home row: red, amber, green.
impl From<crate::vocab::Level> for Level {
    fn from(l: crate::vocab::Level) -> Self {
        match l {
            crate::vocab::Level::Bad => Level::Red,
            crate::vocab::Level::Warn => Level::Warn,
            crate::vocab::Level::Ok => Level::Ok,
            crate::vocab::Level::Neutral => Level::Nodata,
        }
    }
}

/// A row's tone, the colour word every surface reads (`vocab::Level`): red is bad, no data neutral.
impl From<Level> for crate::vocab::Level {
    fn from(l: Level) -> Self {
        match l {
            Level::Red => crate::vocab::Level::Bad,
            Level::Warn => crate::vocab::Level::Warn,
            Level::Ok => crate::vocab::Level::Ok,
            Level::Nodata => crate::vocab::Level::Neutral,
        }
    }
}

/// Sends a row's `level` word and, beside it, its `tone` (ok, warn, bad, neutral), the one word
/// agent-web colours a row by. On a field as `#[serde(flatten, serialize_with = "crate::home::toned")]`;
/// a field with no level (`None`) sends a null level and no tone.
pub fn toned<S, L>(level: &L, s: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
    L: Copy + Into<Option<Level>>,
{
    use serde::ser::SerializeMap;
    let level: Option<Level> = (*level).into();
    let mut m = s.serialize_map(None)?;
    m.serialize_entry("level", &level)?;
    if let Some(l) = level {
        m.serialize_entry("tone", &crate::vocab::Level::from(l))?;
    }
    m.end()
}

impl Level {
    /// A `cc:*_status` value: 0 ok, 1 warn, 2 red, anything else or none is no data.
    pub fn of(v: Option<f64>) -> Level {
        match v.map(|v| v as i64) {
            Some(0) => Level::Ok,
            Some(1) => Level::Warn,
            Some(2) => Level::Red,
            _ => Level::Nodata,
        }
    }

    /// Every level, in `of`'s order.
    pub const ALL: [Level; 4] = [Level::Ok, Level::Warn, Level::Red, Level::Nodata];

    /// The word a health pill, chip or rollup says for this level: OK, WARN, RED, NO DATA. Infra's
    /// KPI rollups say it, and agent-web mirrors it in lower case (ui.js `TONE_WORD`, keyed by tone).
    pub fn word(self) -> String {
        match self {
            Level::Ok => "OK".to_string(),
            Level::Warn => "WARN".to_string(),
            Level::Red => "RED".to_string(),
            Level::Nodata => crate::reading::NO_DATA.to_uppercase(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Chip {
    pub name: String,
    #[serde(flatten, serialize_with = "toned")]
    pub level: Level,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Home {
    /// What only the human can do: the one list and the one count every surface shows.
    #[serde(serialize_with = "need_rows")]
    pub needs: Vec<Need>,
    /// Agent work that Needs you used to list (`Kind::owner`): never counted as a need, kept so the
    /// Main red card and the Queue and Alerts tabs can name what they own.
    #[serde(skip)]
    pub routed: Vec<Need>,
    /// The human's rows that can wait a day (`Need::is_decision`): the briefing's daily Decisions
    /// batch lists them, and Needs you, its count and the pager never do (ar-4072).
    #[serde(serialize_with = "need_rows")]
    pub decisions: Vec<Need>,
    /// The asks the human parked until a date (`agent-ask park`), soonest back first: Needs you's
    /// Parked part counts them, and none is a row of `needs` or `decisions`. One that came back
    /// is a pending ask again and is counted there, never here.
    pub parked: Vec<Parked>,
    /// What analysis streams propose, newest first, and their count worded once.
    pub proposals: Vec<Proposal>,
    pub proposals_head: String,
    pub proposals_failed: bool,
    /// No read has answered yet, so nothing can be said about what is open.
    pub proposals_unread: bool,
    /// The fleet's front page, one row per question; None when Prometheus did not answer.
    pub vitals: Option<crate::vitals::Vitals>,
    /// The `cc:domain_status` chips: the briefing's overnight line reads them; the pages show
    /// them on Alerts.
    pub health: Vec<Chip>,
    /// What could not be read, so a short list never reads as an all-clear.
    pub errors: Vec<String>,
    /// The tmux targets of the sessions the Sessions card counts: live (`session_table::is_live`)
    /// and nobody's fleet session (`session_table::is_machine`). `waiting_sessions` keeps only
    /// these, so the Needs you card's Sessions part counts the set the Sessions card does.
    #[serde(skip)]
    pub live_sessions: HashSet<String>,
}

impl Home {
    /// The chips that are not green: the strip shows only these, and one "all green" line when
    /// there are none (dashboards.md rule 4).
    pub fn exceptions(&self) -> impl Iterator<Item = &Chip> {
        self.health.iter().filter(|c| c.level != Level::Ok)
    }

    /// How many rows Needs you lists, and where they are answered: the one count every badge
    /// and line that says "waiting on you" shows, so none can disagree with the list.
    pub fn waiting(&self) -> Waiting {
        Waiting {
            count: self.needs.len(),
            human: self
                .needs
                .iter()
                .filter(|n| n.score.as_ref().is_none_or(|s| s.human))
                .count(),
            sessions: self.waiting_sessions().len(),
            href: crate::links::Link::tab("home").href(),
        }
    }

    /// The sessions the rows stand for, by tmux target: one at a dialog, or one whose pending ask
    /// is a row, of those the Sessions card counts (`live_sessions`). That card's Need you counts
    /// its rows in this set (`cards::sessions`), so it and the Sessions part are one number (ar-8059).
    pub fn waiting_sessions(&self) -> HashSet<&str> {
        (self.needs.iter())
            .filter_map(|n| n.target.as_deref())
            .filter(|t| self.live_sessions.contains(*t))
            .collect()
    }

    /// An empty Home that knows the state document's live sessions (`live_sessions`).
    fn seeing(state: Option<&Value>) -> Home {
        let sessions = state.and_then(|s| s["sessions"].as_array());
        let live_sessions = (sessions.into_iter().flatten())
            .filter(|s| crate::session_table::is_live(s) && !crate::session_table::is_machine(s))
            .filter_map(|s| s["target"].as_str().filter(|t| !t.is_empty()))
            .map(String::from)
            .collect();
        Home {
            live_sessions,
            parked: parked_of(state.unwrap_or(&Value::Null)),
            ..Home::default()
        }
    }

    /// The Needs you rows that stand for queue item `slug` (each of its pending asks, its session's
    /// dialog), in the list's order and as the pages receive a row, for a surface that lists the
    /// item and answers it in place (the Flow tab's waiting part); empty when none does. A
    /// day's decision stands for its item too, listed after the rows to act on now.
    pub fn needs_for(&self, slug: &str) -> Vec<Value> {
        (self.needs.iter().chain(&self.decisions))
            .filter(|n| n.item.as_deref() == Some(slug))
            .filter_map(|n| serde_json::to_value(NeedRow::of(n)).ok())
            .collect()
    }

    /// The kind split of that count, one `(label, rows)` per kind that has rows, in chip order:
    /// the one split every surface words ("33 Question, 6 Blocked").
    pub fn split(&self) -> Vec<(&'static str, usize)> {
        NeedKind::ALL
            .iter()
            .map(|k| {
                (
                    k.label(),
                    self.needs.iter().filter(|n| n.need == *k).count(),
                )
            })
            .filter(|(_, n)| *n > 0)
            .collect()
    }

    /// The Needs you card's parts, one per figure: the kind split, then `ONLY_YOU`, the rows only
    /// the human can answer, counted here once so no reader filters the rows itself (the
    /// shepherd's "N need you", ar-4395). `ONLY_YOU` is always there, 0 included, because a
    /// reader must tell "none" from "not read".
    pub fn parts(&self) -> Vec<(&'static str, usize)> {
        let mut parts = self.split();
        let w = self.waiting();
        parts.push((ONLY_YOU, w.human));
        parts.push((SESSIONS, w.sessions));
        // Every pending ask is in exactly one of Question (the kind split), Decide or Parked
        // (a test fails when one is in none or two), so the parts add up to the open asks.
        parts.push((DECIDE, self.decisions.len()));
        parts.push((PARKED, self.parked.len()));
        parts
    }
}

/// The Needs you part that counts the rows only the human can answer (`Score::human`): the
/// rows the judge left to a machine are in the headline but not here. A row with no score (a
/// condition: a red, a stopped dispatch hold) is counted, since only a judged ask is ever a
/// machine's; the shepherd's old jq filter dropped them (`null` is not true).
pub const ONLY_YOU: &str = "Only you";

/// The Needs you part that counts the sessions its rows stand for (`Waiting::sessions`), the
/// number the Sessions card's Need you reads; always there, 0 included, like `ONLY_YOU`.
pub const SESSIONS: &str = "Sessions";

/// The Needs you part that counts the day's decisions (`Home::decisions`): pending asks the judge
/// levelled below critical and plans waiting on approval. Listed on Home's Decide fold, never in
/// the headline.
pub const DECIDE: &str = "Decide";

/// The Needs you part that counts the asks parked until a date (`Home::parked`), kept out of the
/// headline so a parked ask never pages.
pub const PARKED: &str = "Parked";

/// One parked ask, as Needs you counts it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Parked {
    pub id: String,
    pub project: String,
    /// Until when (UTC, as `agent-ask list` words it).
    pub parked_until: String,
    pub title: crate::display::Shown,
}

impl Home {
    /// When the soonest parked ask comes back, as "Dec 9"; None with none parked.
    pub fn parked_next(&self) -> Option<String> {
        let at = (self.parked.iter())
            .map(|p| p.parked_until.as_str())
            .filter(|u| !u.is_empty())
            .min()?;
        let day = at.get(..10).unwrap_or(at);
        Some(
            chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
                .map_or_else(|_| day.to_string(), |d| d.format("%b %-d").to_string()),
        )
    }
}

/// The parked asks of `state["parked"]` (`boards::state`, split from the pending ones in one
/// read), soonest back first.
fn parked_of(state: &Value) -> Vec<Parked> {
    let mut out: Vec<Parked> = state["parked"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| Parked {
            id: str_of(a, "id").into(),
            project: str_of(a, "project").into(),
            parked_until: str_of(a, "parked_until").into(),
            title: crate::display::Shown::title(str_of(a, "question")),
        })
        .collect();
    out.sort_by(|a, b| a.parked_until.cmp(&b.parked_until));
    out
}

/// The count of Needs you rows and the link that opens them.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Waiting {
    pub count: usize,
    /// How many of those rows only the human can answer (`Score::human`).
    pub human: usize,
    /// How many sessions those rows stand for (`Home::waiting_sessions`): the Sessions card's Need
    /// you, and the Needs you card's Sessions part.
    pub sessions: usize,
    pub href: String,
}

/// The tmux session name in a target (`server/session:window`), a queue item's session
/// (`server:session` or bare) or an ask's (bare).
pub(crate) fn tmux_name(s: &str) -> &str {
    if let Some((_, rest)) = s.split_once('/') {
        return rest.rsplit_once(':').map_or(rest, |(n, _)| n);
    }
    s.split_once(':').map_or(s, |(_, n)| n)
}

/// The board row a queue item works, `<project>:<id>`: its ledger `row`, else its `from:
/// board:<project>:<id>`.
fn item_row(i: &Item) -> Option<&str> {
    i.row
        .as_deref()
        .or_else(|| i.from.as_deref().and_then(|f| f.strip_prefix("board:")))
}

/// The board rows (`<project>:<id>`) every live item works: its own row and each row it `takes`,
/// whatever the row's checkbox says and whether the item is itself a need (a `lane=agent` item can
/// work a human-sheet row that `mark_row` never started).
fn worked_rows(items: &[&Item]) -> HashSet<String> {
    items
        .iter()
        .filter(|i| i.state != State::Done)
        .flat_map(|i| item_row(i).into_iter().chain(i.takes_list()))
        .map(String::from)
        .collect()
}

/// Unix seconds at the local start of a `YYYY-MM-DD` day, a sheet row's `since`.
pub(crate) fn day_start(day: &str) -> Option<i64> {
    use chrono::TimeZone;
    let d = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    chrono::Local
        .from_local_datetime(&d.and_hms_opt(0, 0, 0)?)
        .earliest()
        .map(|t| t.timestamp())
}

/// A tier-3 queue item (tag `tier3`, merging behind the red-fix gate) that finished failed: it ran unattended, so its failure is the human's.
/// A failed one needs the human for a day after it ends; after that the queue holds it.
pub const NIGHT_WINDOW_SECS: i64 = 86_400;

fn pr_item_failed(i: &Item) -> bool {
    i.state == State::Done
        && i.status.as_deref() == Some("failed")
        && i.tag_list().any(|t| t == "tier3")
}

/// A human-sheet row that needs the human: open, `#urgent` or `#high`, of a [`human_only`] type.
fn needs_the_human(r: &Row) -> bool {
    r.lane == "human"
        && r.state == "open"
        && SHEET_PRIORITIES.contains(&r.priority.as_str())
        && r.r#type.as_deref().is_some_and(human_only)
}

pub(crate) fn str_of<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

/// A session row (fleet-sessions state.json) whose every ask the human parked (`parked_asks`, ar-7872):
/// it waits on the human's later step, so it is not a Needs you row, and no live read flips it.
pub(crate) fn waits_on_parked(s: &Value) -> bool {
    let parked = s["parked_asks"].as_i64().unwrap_or(0);
    parked > 0 && parked >= s["asks"].as_i64().unwrap_or(0)
}

/// The first line, whitespace squeezed, capped at `TEXT_MAX` chars.
fn short(s: &str) -> String {
    let line = s.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let t = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() <= TEXT_MAX {
        return t;
    }
    let cut: String = t.chars().take(TEXT_MAX - 3).collect();
    format!("{}...", cut.trim_end())
}

/// The tmux target of session `name` in `sessions`, when exactly one window carries it.
fn target_in(sessions: &[&Value], name: &str) -> Option<String> {
    let mut m = sessions
        .iter()
        .map(|s| str_of(s, "target"))
        .filter(|t| !t.is_empty() && tmux_name(t) == name);
    let first = m.next()?;
    // Two windows of one tmux session: the name alone cannot say which.
    m.next().is_none().then(|| first.to_string())
}

/// The session's PR as (label, page): fleet-sessions writes a bare number for the branch's own PR
/// and `owner/repo#N` for one in another repo. With no session PR, the item's own (`agent-land`'s).
fn pr_of(live: Option<&Value>, item: &Item) -> Option<(String, Option<String>)> {
    let said = live.and_then(|s| match &s["pr"] {
        Value::String(p) if !p.is_empty() && p != "-" => Some(p.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    });
    match said.as_deref().map(|p| p.trim_start_matches('#')) {
        Some(p) if p.contains('#') => crate::queue::pr_link_of(p),
        Some(n) => Some((
            format!("#{n}"),
            crate::session_page::pr_url(n, live, Some(item)),
        )),
        None => item.pr_link(),
    }
}

/// A lower-case session field, None when fleet-sessions could not say (`null`, `-`, `NONE`).
fn said_lower(live: Option<&Value>, k: &str) -> Option<String> {
    let v = live?[k].as_str()?.to_lowercase();
    (!v.is_empty() && v != "-" && v != "none").then_some(v)
}

/// A running item's title as the card reads it: a hand-typed `<slug> P6: <words>` is its words
/// whether or not the slug names a plan file under home, as the board's `Shown::title` reads it
/// (the ui channel forbids a title led by a plan slug and phase). `queue::parse` has already
/// split the ones whose plan file exists.
fn phase_words(title: &str) -> String {
    crate::plans::legacy(title)
        .map_or(title, |(.., w)| w)
        .to_string()
}

/// The running queue items, each with its session's plan progress when it has a checklist and
/// the links a row opens: the Queue's running state and each Projects card's in-flight list. `board`
/// gives each row's epic; without it the epic is left blank, never guessed.
pub fn running(state: &Value, q: &Queue, board: Option<&Feed>) -> Vec<Running> {
    let sessions: Vec<&Value> = state["sessions"]
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    let phases = boards::phases(state);
    q.in_state(State::Running)
        .map(|i| {
            let target = i
                .session
                .as_deref()
                .and_then(|s| target_in(&sessions, tmux_name(s)));
            let live = target
                .as_deref()
                .and_then(|t| sessions.iter().copied().find(|s| str_of(s, "target") == t));
            let phases = target.as_ref().and_then(|t| phases.get(t).cloned());
            let board_row = i.board_row();
            let epic = board_row
                .zip(board)
                .and_then(|((p, id), f)| f.row(p, id)?.parent.clone());
            let area = board_row
                .zip(board)
                .zip(epic.as_deref())
                .and_then(|(((p, _), f), e)| f.row(p, e)?.area.clone());
            let (pr, pr_url) = pr_of(live, i).map_or((None, None), |(l, u)| (Some(l), u));
            let ci = said_lower(live, "ci").filter(|_| pr.is_some());
            Running {
                slug: i.slug.clone(),
                title: crate::display::Shown::name(&phase_words(&i.title())),
                project: i.project.clone(),
                started: i.started.clone(),
                overdue: live.is_some_and(|s| s["overdue"].is_object()),
                phases,
                target,
                row: board_row.map(|(_, id)| id.to_string()),
                epic,
                area,
                ci_url: ci
                    .as_ref()
                    .and(pr_url.as_deref())
                    .and_then(crate::reds::checks_url),
                ci,
                pr_state: said_lower(live, "pr_state").filter(|_| pr.is_some()),
                pr,
                pr_url,
            }
        })
        .collect()
}

/// One pending ask's row: its record rides along as `ask`, the card's source. The waiting queue
/// item it holds (`item`) shows here, first in `holds`, and nowhere else.
fn ask_need(
    a: &Value,
    item: Option<&Item>,
    target: Option<String>,
    since: Option<i64>,
    mut score: Score,
) -> Need {
    if let Some(i) = item.filter(|i| i.state == State::Waiting) {
        score.holding(&i.slug);
    }
    let recommend = str_of(a, "recommend");
    Need {
        item: item.map(|i| i.slug.clone()),
        kind: Kind::Ask,
        need: NeedKind::Ask,
        rank: 0,
        ask: boards::Ask::deserialize(a).ok(),
        project: str_of(a, "project").into(),
        text: short(str_of(a, "question")),
        id: str_of(a, "id").into(),
        score: Some(score),
        recommend: (!recommend.is_empty()).then(|| recommend.into()),
        target,
        since,
    }
}

/// Whether ask `a` waits on a decision. An audit (`audit_of`, posted before ar-4765) reviews an
/// answer and the fleet reads it: it stands for its item in `needs` and lists nothing.
fn has_decision(a: &Value) -> bool {
    str_of(a, "audit_of").is_empty()
}

/// Whether waiting item `i` is a row of its own: no ask stands for it, no shown session owns it,
/// and a trainee run did not end it, a wait the fleet answers.
fn waits_alone(i: &Item, asked: &HashSet<String>, shown: &HashSet<String>) -> bool {
    i.state == State::Waiting
        && !i.ended_as_trainee()
        && !asked.contains(&i.slug)
        && !i
            .session
            .as_deref()
            .is_some_and(|s| shown.contains(tmux_name(s)))
}

/// The waiting item ask `a` holds once its session is gone: the one tagged `ask:<id>`, or the one
/// whose last session is the ask's `claude_session`, unless an ask before it took that item (`asked`).
fn held_item<'a>(items: &[&'a Item], a: &Value, asked: &HashSet<String>) -> Option<&'a Item> {
    let (id, owner) = (str_of(a, "id"), str_of(a, "claude_session"));
    items.iter().copied().find(|i| {
        i.state == State::Waiting
            && !asked.contains(&i.slug)
            && (i.held_on(id) || (!owner.is_empty() && i.last_session() == Some(owner)))
    })
}

/// Each Claude session's latest answer time, from the state's `answered_asks`. An answer whose
/// delivery failed decides nothing yet: a board shows the failed delivery.
fn answered_by_session(state: &Value) -> HashMap<&str, i64> {
    let mut by: HashMap<&str, i64> = HashMap::new();
    for a in state["answered_asks"].as_array().into_iter().flatten() {
        let sid = str_of(a, "claude_session");
        let failed = str_of(a, "delivery") == "failed";
        if let Some(at) = a["answered_at"]
            .as_i64()
            .filter(|_| !sid.is_empty() && !failed)
        {
            by.entry(sid)
                .and_modify(|e| *e = (*e).max(at))
                .or_insert(at);
        }
    }
    by
}

/// The waiting items that have had their decision: each one's last session's ask was answered
/// after its wait began (its `waiting:` stamp, else `started:`), so the resume moves it, not the
/// human. One with no wait start at all is not taken as decided.
fn decided(state: &Value, items: &[&Item]) -> HashSet<String> {
    let answered = answered_by_session(state);
    items
        .iter()
        .filter(|i| i.state == State::Waiting)
        .filter(|i| {
            i.last_session()
                .and_then(|sid| answered.get(sid))
                .is_some_and(|&at| {
                    i.waiting
                        .as_deref()
                        .or(i.started.as_deref())
                        .and_then(ts)
                        .is_some_and(|w| w <= at)
                })
        })
        .map(|i| i.slug.clone())
        .collect()
}

/// NEEDS YOU from fleet-sessions' `state.json` (null when missing), the queue, the board feed and
/// infra (None until read), ranked: the asks, sessions and queue items only the human can act on
/// by what their wait costs (`Score::value`), then the `#urgent` sheet to-dos, then the `#high`
/// ones, each by the same value, then those the judge said a machine could answer, then the conditions:
/// budget stops, failed night items, janitor lines, nightly reds and red-now items. A Stopped row, when dispatch is stopped, comes before all of them.
/// This is every kind, unsplit; `build` partitions it by `Kind::owner`. Ages are by the state's own clock, so the order is pure.
pub fn needs(
    state: &Value,
    queue: Option<&Queue>,
    board: Option<&Feed>,
    infra: Option<&Infra>,
) -> Vec<Need> {
    let items: Vec<&Item> = queue.map(|q| q.items.iter().collect()).unwrap_or_default();
    let ctx = gather_needs::Ctx::new(state, items);
    let mut claimed = gather_needs::Claimed::new(state, ctx.items());
    let mut out = hold_needs(state); // the first conditions: the sort keeps their push order
    out.extend(gather_needs::stopped_needs(state));
    out.extend(gather_needs::ask_needs(&ctx, state, &mut claimed));
    out.extend(gather_needs::session_needs(&ctx, &mut claimed));
    out.extend(gather_needs::queue_needs(&ctx, &claimed));
    out.extend(gather_needs::sheet_needs(&ctx, board, &claimed));
    out.extend(gather_needs::budget_needs(state));
    out.extend(gather_needs::night_needs(&ctx));
    out.extend(gather_needs::janitor_needs(state));
    out.extend(gather_needs::main_needs(state));
    out.extend(gather_needs::red_needs(infra));
    rank_needs(out)
}

/// `needs`' rows in their final order, each ranked from 1. Stable: equal waits keep their read
/// order (asks, sessions, queue items, sheet rows); conditions last, but a Stopped row first.
fn rank_needs(mut out: Vec<Need>) -> Vec<Need> {
    out.sort_by_key(|n| {
        (
            n.kind != Kind::Stopped,
            n.score.is_none(),
            n.score
                .as_ref()
                .map(|s| (!s.human, s.tier(), std::cmp::Reverse(s.value))),
        )
    });
    for (i, n) in out.iter_mut().enumerate() {
        n.rank = i + 1;
    }
    out
}

/// `needs`' rows split by `Kind::owner`: the human's, then the agent work, each ranked from 1 in
/// the order it came, so a view's rank column never shows a gap.
fn by_owner(all: Vec<Need>) -> (Vec<Need>, Vec<Need>) {
    let (mut human, mut agent): (Vec<Need>, Vec<Need>) = all
        .into_iter()
        .partition(|n| n.kind.owner() == Owner::Human);
    for list in [&mut human, &mut agent] {
        for (i, n) in list.iter_mut().enumerate() {
            n.rank = i + 1;
        }
    }
    (human, agent)
}

/// The human's rows split into what needs them now and the day's decisions
/// (`Need::is_decision`), each ranked from 1 like `by_owner`'s lists.
fn by_decision(human: Vec<Need>) -> (Vec<Need>, Vec<Need>) {
    let (mut now, mut day): (Vec<Need>, Vec<Need>) =
        human.into_iter().partition(|n| !n.is_decision());
    for list in [&mut now, &mut day] {
        for (i, n) in list.iter_mut().enumerate() {
            n.rank = i + 1;
        }
    }
    (now, day)
}

impl Home {
    /// The proposals agent-propose holds open; a failed read says so among the errors.
    pub fn set_proposals(&mut self, open: &Result<Vec<Proposal>, String>) {
        match open {
            Ok(p) => {
                self.proposals_head = crate::proposals::heading(p);
                self.proposals = p.clone();
            }
            Err(e) => {
                self.proposals_failed = true;
                self.errors.push(format!("{e}, so no proposals are shown"));
            }
        }
    }
}

/// What Home is built from: fleet-sessions' state with its joins (`boards::state`), the queue,
/// the board feed and, when asked, infra, the slow one, read beside the others.
pub fn gather(with_infra: bool) -> (Value, Queue, Result<Feed, String>, Option<Infra>) {
    use crate::session_actions::System;
    let state = boards::state(&boards::fleet_state(), &System);
    std::thread::scope(|s| {
        let infra = with_infra.then(|| s.spawn(crate::infra::gather));
        let queue = Queue::read(&System);
        let board = crate::tasks::feed(&System);
        (
            state,
            queue,
            board,
            infra.map(|i| i.join().unwrap_or_default()),
        )
    })
}

/// The Hold rows of `state["holds"]` (`signals::join`: the standing holds the human set), one a
/// hold, as conditions with no score.
fn hold_needs(state: &Value) -> Vec<Need> {
    let rows = state["holds"].as_array().into_iter().flatten();
    rows.map(|h| {
        let resource = str_of(h, "resource");
        Need {
            item: None,
            kind: Kind::Hold,
            need: NeedKind::of_condition(Kind::Hold),
            rank: 0,
            ask: None,
            project: String::new(),
            text: short(&format!(
                "Hold {resource}, {}: {}. Release it once its work is done: Release on its card in Home or Settings (agent-web).",
                str_of(h, "held"),
                str_of(h, "reason").trim_end_matches('.')
            )),
            id: format!("hold:{resource}"),
            target: None,
            since: h["since"].as_i64(),
            recommend: None,
            score: None,
        }
    })
    .collect()
}

/// Home from fleet-sessions' `state.json` (null when missing), the queue, the board feed,
/// and infra: NEEDS YOU in `needs` order, the vitals and the chips.
pub fn build(
    state: Option<&Value>,
    queue: Option<&Queue>,
    board: Option<&Result<Feed, String>>,
    infra: Option<&Infra>,
    now: i64,
) -> Home {
    let mut h = Home::seeing(state);
    // None is a read still on its way: that is reading, not "no fleet state yet" (ar-919).
    match state.map(|s| match s {
        Value::Null => Reading::Never,
        _ => Reading::of_age(s["generated_epoch"].as_i64(), now, FLEET_STATE_STALE_SECS),
    }) {
        None => h.errors.push("fleet state: reading".into()),
        Some(Reading::Live) => {}
        Some(r) => h.errors.push(format!(
            "{} (fleet-state.timer writes it every minute)",
            r.words("fleet state")
        )),
    }
    let state = state.unwrap_or(&Value::Null);
    for u in state["unreadable"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let what = match u {
            "agent-ask" => "no asks are shown",
            "notes" => "no janitor lines are shown",
            "agentctl" => "no budget stops are shown",
            "holds" => "no standing holds are shown",
            _ => continue,
        };
        h.errors.push(format!("{u} could not be read, so {what}"));
    }
    if let Some(Err(e)) = board {
        h.errors
            .push(format!("{e}, so no human-sheet rows are shown"));
    }
    let (human, routed) = by_owner(needs(
        state,
        queue,
        board.and_then(|b| b.as_ref().ok()),
        infra,
    ));
    (h.needs, h.decisions) = by_decision(human);
    h.routed = routed;
    if let Some(q) = queue {
        h.errors.extend(q.errors.iter().cloned());
    }

    match infra {
        None => h.errors.push("Prometheus: reading".into()),
        Some(i) if !i.ok => h.errors.push(format!(
            "Prometheus: {}",
            i.error.as_deref().unwrap_or("did not answer")
        )),
        Some(i) => {
            h.health = i.health();
            h.vitals = crate::vitals::read(i);
        }
    }
    h
}

#[cfg(test)]
mod parked_tests;
#[cfg(test)]
mod running_tests;
#[cfg(test)]
mod tests;
