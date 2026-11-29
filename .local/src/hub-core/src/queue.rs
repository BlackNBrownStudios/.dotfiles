//! The agent queue as `agent-queue` lists it, for agent-web's Queue tab, the hub TUI's and the
//! session actions. agent-queue is the store's only reader and writer (design:
//! `~/.config/agentctl/QUEUE.md`): this module runs `agent-queue list --json` and
//! `agent-queue stats --json` through a `Runner` and types what they print, and opens no item.
//! It stats the store's file names, sizes and mtimes, the key of `Memo`, which keeps the `all`
//! list and the stats until the store or a board sheet moves, so every view in a process shares
//! one run of each. Cancel and bump are argv for agent-queue too. `candidates` types the ranked
//! board rows of the snapshot `fleet-dispatch suggest --write` keeps, for the tabs' Candidates
//! section.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use crate::display::fmt::{dur_min, usd};
use agent_core::account::GATEWAY;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::links::{Kind, Link};
use crate::release_graph::pr_ref;
use crate::session_actions::{argv, Runner};
use crate::text::{cap, headline, TITLE_MAX};

/// A queue item's priorities, as `agent-queue` takes them. A board row's are `tasks::PRIORITIES`.
pub const PRIORITIES: [&str; 4] = ["urgent", "high", "normal", "low"];

/// The harness of an item, or a session, that names none.
pub const HARNESS_DEFAULT: &str = "claude";

/// The harness of a session on the Lazer gateway (`agent_core::account::GATEWAY`) whose item
/// names no other: claude-lazer's launcher sets `ANTHROPIC_BASE_URL`.
pub const HARNESS_GATEWAY: &str = "claude-lazer";

/// The harness a session ran on, for every reader (Sessions rows, the Costs cuts): what its item
/// or outcomes row says, where empty or blank is claude (rows written before #1125 carry none),
/// except that a session on the gateway account that says claude, or nothing, ran claude-lazer.
pub fn harness_of(said: &str, account: &str) -> String {
    match said.trim() {
        "" | HARNESS_DEFAULT if account == GATEWAY => HARNESS_GATEWAY,
        "" => HARNESS_DEFAULT,
        h => h,
    }
    .to_string()
}

/// The store's states, in the order every surface shows them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// The session needs the human: a plan, a dialog or an ask.
    Waiting,
    Running,
    /// Parked on its open PR, its session ended or stopped there; reap closes it on the merge.
    Review,
    #[default]
    Queued,
    Done,
}

/// The old section ids (`#queue/running`, `hub --tab "queue running"`) and the state chip each
/// one opens the table on, so a link made before the table still lands on that view.
pub const SECTION_ALIASES: [(&str, &str); 5] = [
    ("waiting", "needs you"),
    ("running", "running"),
    ("review", "on a PR"),
    ("queued", "ready"),
    ("done", "done"),
];

/// The state chip an old section id opens, or None for any other word.
pub fn section_chip(section: &str) -> Option<&'static str> {
    let s = section.trim().to_ascii_lowercase();
    SECTION_ALIASES
        .iter()
        .find(|(old, _)| *old == s)
        .map(|(_, chip)| *chip)
}

/// The Queue tab's sections on agent-web, worst first (`hub_core::layout`'s `queue/<id>` page
/// sizes): what waits on the human, what is stuck, then the states as the work moves. Finished
/// work is not one: Log owns it, and the tab shows only its count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Needs,
    Stuck,
    Running,
    Pr,
    Next,
}

impl Section {
    pub const ALL: [Section; 5] = [
        Section::Needs,
        Section::Stuck,
        Section::Running,
        Section::Pr,
        Section::Next,
    ];

    /// The section id: the `#queue/<id>` word and the `layout` section.
    pub fn id(self) -> &'static str {
        match self {
            Section::Needs => "needs",
            Section::Stuck => "stuck",
            Section::Running => "running",
            Section::Pr => "pr",
            Section::Next => "next",
        }
    }

    /// The prefix of the section's view keys (`nxsort`, `nxdir`, `nxpg`) in the page URL and the
    /// API: the shared `q` and `s` stay bare, each section sorts and pages on its own.
    pub fn pre(self) -> &'static str {
        match self {
            Section::Needs => "nd",
            Section::Stuck => "sk",
            Section::Running => "rn",
            Section::Pr => "pr",
            Section::Next => "nx",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Section::Needs => "Needs you",
            Section::Stuck => "Stuck",
            Section::Running => "Running",
            Section::Pr => "On a PR",
            Section::Next => "Up next",
        }
    }

    /// The state chip the hub TUI's one table opens on for this section; Stuck has none (it is a
    /// state word within running and on a PR), so it opens the page as it is.
    pub fn chip(self) -> Option<&'static str> {
        match self {
            Section::Needs => Some("needs you"),
            Section::Stuck => None,
            Section::Running => Some("running"),
            Section::Pr => Some("on a PR"),
            Section::Next => Some("ready"),
        }
    }

    /// The section a table state chip (`QueueRow::STATES`, a flow chip's target) lands on.
    pub fn of_chip(chip: &str) -> Option<Section> {
        match chip.trim().to_ascii_lowercase().as_str() {
            "needs you" => Some(Section::Needs),
            "running" => Some(Section::Running),
            "on a pr" => Some(Section::Pr),
            "ready" => Some(Section::Next),
            _ => None,
        }
    }

    /// The section a word names: its id, an old section id (`waiting`, `review`, `queued`) or a
    /// state chip.
    pub fn of_word(word: &str) -> Option<Section> {
        let w = word.trim().to_ascii_lowercase();
        Section::ALL
            .into_iter()
            .find(|s| s.id() == w)
            .or_else(|| section_chip(&w).and_then(Section::of_chip))
            .or_else(|| Section::of_chip(&w))
    }
}

/// One item: its header keys as agent-queue prints them, plus `state` and `task`. A key this
/// does not name is kept in `extra` (an old item's `hold` line too), so a caller that hands the
/// item on as JSON loses nothing agent-queue said.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub slug: String,
    pub state: State,
    /// What the item is, in a few words: the `title:` header when it has one, else `parse` fills
    /// it from the task (`title()`), so every view shows the same words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub priority: String,
    #[serde(default)]
    pub mode: String,
    /// Space-separated, as the store writes them; `tag_list` splits them.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tags: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// `human`, `shepherd` or `board:<project>:<key>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// `<project>:<id>`: the board row this item works, the ledger's one link to the backlog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<String>,
    /// `<server>:<tmux session>`, or a bare tmux session on agent-queue's server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The `@N` window a hand-started item runs in, on the session's server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<String>,
    /// `ok`, `failed` or `cancelled`, once done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// The landing verdict agent-queue stamps at close (`OUTCOME_JQ`): `landed`, `no-pr`,
    /// `unrated`, `failed` or `cancelled`. Every reader of whether an item landed reads this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    /// Who cancelled it: a session id, or the slug of the item the caller works; agent-queue's
    /// `cancel_stamp` writes it. None for a cancel from before it did, or one a human made at
    /// a terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancelled_by: Option<String>,
    /// The reason that cancel gave (`--why`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_why: Option<String>,
    /// `yes` while an item that landed one PR still has its final landing to make.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished: Option<String>,
    #[serde(default)]
    pub task: String,
    /// The `type` of a `type(area): title` task (feat, fix, chore), the Queue table's KIND.
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<String>,
    /// The Claude account (or a gateway harness's) it ran on, written at start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The model alias it ran on, written at start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// `s`, `m` or `l`: the task's `#size/` tag, which `fleet-dispatch start` writes as `size:`.
    /// None for an item added by hand or started before it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    /// The effort points of the board row the item works (`#pts/<n>`), which `agent-queue list` joins in; None when the row is unscored or the item has no row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<u32>,
    /// `heavy` or `light`: the run units it holds; agent-queue derives one when the item has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<String>,
    /// When it moved to `waiting/`, the human's turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<String>,
    /// When it moved to `review/`, parked on its open PR.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
    /// The merge commit `agent-land` proved, beside `pr`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged: Option<String>,
    /// When it could first start: queued, or its `after:` item's finish when later; None while
    /// that still holds it (agent-queue's one rule, the one `stats` medians its wait by).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready: Option<String>,
    /// Dollars the nightly outcomes pass summed over its sessions; a header is text, so this
    /// reads text or a number and drops junk rather than the item.
    #[serde(
        default,
        deserialize_with = "lenient_num",
        skip_serializing_if = "Option::is_none"
    )]
    pub cost_usd: Option<f64>,
    /// Dollars the gateway metered, for a gateway harness; wins over `cost_usd`.
    #[serde(
        default,
        deserialize_with = "lenient_num",
        skip_serializing_if = "Option::is_none"
    )]
    pub gateway_cost_usd: Option<f64>,
    /// Working minutes over its sessions, from the same pass.
    #[serde(
        default,
        deserialize_with = "lenient_num",
        skip_serializing_if = "Option::is_none"
    )]
    pub work_min: Option<f64>,
    /// `<plan name> P5`: a plan item's plan and phase, the column beside its title (`parse`
    /// sets it); None for any other item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_label: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// A number from a header: agent-queue prints every header as text, a test or an older reader a
/// number; anything that is neither is None, so one bad header never drops its item.
fn lenient_num<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Number(n) => n.as_f64(),
        Value::String(t) => t.trim().parse().ok(),
        _ => None,
    })
}

/// A header's text, trimmed, or None when it is blank.
fn said(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|v| !v.is_empty())
}

/// One of the ledger's UTC stamps (`2026-11-03T10:00:00Z`, or an older `2026-11-03T10:00`).
fn stamp(s: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(s.trim())
        .map(|t| t.with_timezone(&chrono::Utc))
        .or_else(|_| {
            chrono::NaiveDateTime::parse_from_str(s.trim(), "%Y-%m-%dT%H:%M").map(|t| t.and_utc())
        })
        .ok()
}

/// How long an item took at each stage, in whole minutes, from its stamps and an injected `now`
/// (the one place a view's durations come from). None where the item has not reached the stage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Timing {
    /// In its current state: queued since `queued`, running since `started`, waiting since
    /// `waiting`; None once done.
    pub in_state: Option<i64>,
    /// From ready to started: the time it could have run and did not.
    pub wait: Option<i64>,
    /// From started to finished, or to now while it runs; a waiting item's run stops at `waiting`.
    pub run: Option<i64>,
    /// From queued to finished, or to now while it is active.
    pub lead: Option<i64>,
}

/// One stage of an item's life as the detail view lists it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Step {
    /// queued, ready, started, waiting, finished or merged.
    pub step: &'static str,
    /// The stamp as the ledger wrote it; None for `merged`, which records a commit.
    pub at: Option<String>,
    /// Minutes since the step before that had a readable stamp.
    pub gap_min: Option<i64>,
    /// The merge commit, on `merged` only.
    pub sha: Option<String>,
}

/// The prefix of an opencode session id, which a trainee run appends to an item's `sessions`.
pub const TRAINEE_SESSION_PREFIX: &str = "ses_";

impl Item {
    pub fn tag_list(&self) -> impl Iterator<Item = &str> {
        self.tags.split_whitespace()
    }

    /// The session ids it ran in, oldest first (its `sessions:` header, space- or comma-separated):
    /// a Claude asker's `claude_session` ties the ask to this item after that session ends, and a
    /// trainee run adds its opencode id (`TRAINEE_SESSION_PREFIX`), which is no asker.
    pub fn session_ids(&self) -> impl Iterator<Item = &str> {
        self.extra_str("sessions")
            .unwrap_or("")
            .split([',', ' '])
            .filter(|s| !s.is_empty())
    }

    /// The Claude session it ran in last: the one whose end left it waiting. A trainee run's
    /// session is skipped, so an ask filed by the Claude session before it still finds the item.
    pub fn last_session(&self) -> Option<&str> {
        self.session_ids()
            .filter(|s| !s.starts_with(TRAINEE_SESSION_PREFIX))
            .last()
    }

    /// Whether it was started as a trainee run (its `trainee:` header, harness:model). The header
    /// stays after a rejection, when Claude takes the item over.
    pub fn is_trainee(&self) -> bool {
        self.extra_str("trainee").is_some()
    }

    /// Whether a trainee run ended it: the header, and the last session it ran in is the trainee's.
    /// The fleet answers that wait (the gate, then a Claude retry); a Claude retry's wait is its own.
    pub fn ended_as_trainee(&self) -> bool {
        self.is_trainee()
            && self
                .session_ids()
                .last()
                .is_some_and(|s| s.starts_with(TRAINEE_SESSION_PREFIX))
    }

    /// Whether it is held on ask `id` (an `ask:<id>` or `ask:<id>=<options>` tag, agent-queue's hold).
    pub fn held_on(&self, id: &str) -> bool {
        !id.is_empty()
            && self.tag_list().any(|t| {
                t.strip_prefix("ask:")
                    .is_some_and(|a| a.split('=').next() == Some(id))
            })
    }

    /// The item's stages in order, each with the minutes since the one before it: queued, ready,
    /// started, waiting, finished, then `merged` (the ledger keeps a sha, so no time or gap).
    /// A stage the item has not reached is left out. The one reader of this for both surfaces.
    pub fn timeline(&self) -> Vec<Step> {
        let mut out = vec![];
        let mut prev: Option<chrono::DateTime<chrono::Utc>> = None;
        for (step, v) in [
            ("queued", &self.queued),
            ("ready", &self.ready),
            ("started", &self.started),
            ("waiting", &self.waiting),
            ("review", &self.review),
            ("finished", &self.finished),
        ] {
            let Some(at) = said(v) else { continue };
            let when = stamp(at);
            let gap_min = prev.zip(when).map(|(p, w)| (w - p).num_minutes().max(0));
            out.push(Step {
                step,
                at: Some(at.to_string()),
                gap_min,
                sha: None,
            });
            prev = when.or(prev);
        }
        if let Some(sha) = said(&self.merged) {
            out.push(Step {
                step: "merged",
                at: None,
                gap_min: None,
                sha: Some(sha.to_string()),
            });
        }
        out
    }

    /// When it finished, read by the same stamp rule as `timing` (the older minute stamps too).
    pub fn finished_at(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        said(&self.finished).and_then(stamp)
    }

    /// What a finished ok item counts as: shipped when its outcome is landed, a check otherwise (a
    /// watch or alert that cleared); failed, cancelled or unfinished is None.
    pub fn closed_as(&self) -> Option<Closed> {
        if self.state != State::Done || said(&self.status) != Some("ok") {
            return None;
        }
        Some(if self.landed() {
            Closed::Shipped
        } else {
            Closed::Check
        })
    }

    /// Whether its outcome is landed: done ok with a PR, by agent-queue's one rule.
    pub fn landed(&self) -> bool {
        said(&self.outcome) == Some("landed")
    }

    /// Minutes it has been ready at `now`: from `ready` (its hold's release), else `queued`,
    /// the start `timing`'s wait measures from. None for an item with neither stamp.
    pub fn ready_min(&self, now: chrono::DateTime<chrono::Utc>) -> Option<i64> {
        let from = said(&self.ready).or(said(&self.queued)).and_then(stamp)?;
        Some((now - from).num_minutes().max(0))
    }

    /// The words of its `pr:` field, each a PR ref (`owner/repo#N`, `#N` or `N`), split on
    /// spaces or commas.
    pub fn pr_refs(&self) -> impl Iterator<Item = &str> {
        self.pr
            .as_deref()
            .unwrap_or("")
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|w| !w.is_empty())
    }

    /// The board row the item works as (project, id): its `row:`, else the row it was promoted
    /// from (`from: board:<project>:<id>`), the same order as agent-queue's `item_row`.
    pub fn board_row(&self) -> Option<(&str, &str)> {
        let row = self
            .row
            .as_deref()
            .filter(|r| !r.is_empty())
            .or_else(|| self.from.as_deref()?.strip_prefix("board:"))?;
        row.split_once(':')
            .filter(|(p, id)| !p.is_empty() && !id.is_empty())
    }

    /// Who queued it, the first word of `from`: `human`, `session`, `board`, `shepherd`, `auto`, `canary`, `item`, `ask`.
    pub fn source(&self) -> Option<&str> {
        said(&self.from).and_then(|f| f.split(':').next())
    }

    /// What the item is in a few words: the `title:` header, else the task's first sentence
    /// with each file path shortened to its name; either one [`crate::text::clean`] (no
    /// `type(area):`, id or `#tag`) and capped at `TITLE_MAX` chars.
    pub fn title(&self) -> String {
        let own = crate::text::clean(&self.title).text;
        if own.is_empty() {
            headline(&self.task).0
        } else {
            cap(&own, TITLE_MAX)
        }
    }

    /// The plan file and phase numbers (`4 5`) of an item `agent-queue add --plan` queued.
    pub fn plan(&self) -> Option<(&str, &str)> {
        Some((self.extra_str("plan")?, self.extra_str("phases")?))
    }

    /// The stage times at `now` (see [`Timing`]). A stamp before the one it is measured from
    /// (a clock step, a re-run predecessor) counts 0, never a negative span.
    pub fn timing(&self, now: chrono::DateTime<chrono::Utc>) -> Timing {
        let at = |v: &Option<String>| said(v).and_then(stamp);
        type At = Option<chrono::DateTime<chrono::Utc>>;
        let mins = |a: At, b: At| Some((b? - a?).num_minutes().max(0));
        let (queued, started, finished) = (at(&self.queued), at(&self.started), at(&self.finished));
        let waiting = at(&self.waiting);
        let done = self.state == State::Done;
        let end = if done { finished } else { Some(now) };
        Timing {
            in_state: match self.state {
                State::Done => None,
                State::Queued => mins(queued, Some(now)),
                State::Running => mins(started, Some(now)),
                State::Waiting => mins(waiting.or(started), Some(now)),
                State::Review => mins(at(&self.review).or(waiting).or(started), Some(now)),
            },
            wait: mins(at(&self.ready).or(queued), started),
            run: match self.state {
                State::Waiting => mins(started, waiting.filter(|w| Some(*w) >= started).or(end)),
                State::Review => {
                    let parked = at(&self.review).or(waiting);
                    mins(started, parked.filter(|w| Some(*w) >= started).or(end))
                }
                _ => mins(started, end),
            },
            lead: mins(queued, end),
        }
    }

    fn extra_str(&self, key: &str) -> Option<&str> {
        self.extra
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
    }

    /// The harness the item runs on: its `agent` (claude, claude-lazer, lazer-reserve, opencode,
    /// codex), else claude, the rule `agentctl-session-outcomes` stamps a session's harness by.
    pub fn harness(&self) -> &str {
        self.extra_str("agent").unwrap_or(HARNESS_DEFAULT)
    }

    /// The harness and, when the item names one, its model alias: `codex sol`, `opencode-go glm`.
    pub fn harness_label(&self) -> String {
        match said(&self.model) {
            Some(m) => format!("{} {m}", self.harness()),
            None => self.harness().to_string(),
        }
    }

    /// What the item cost, in dollars: the metered gateway cost when it has one, else the
    /// nightly outcomes pass's `cost_usd`. None for an item neither priced: a ledger `0` is
    /// "no session row had a cost" (the pass sums a missing cost as 0), never a claim of free.
    pub fn cost(&self) -> Option<f64> {
        [self.gateway_cost_usd, self.cost_usd]
            .into_iter()
            .flatten()
            .find(|c| *c > 0.0)
    }

    /// The PR as `agent-land` records it (`owner/repo#N`; older items carry a bare number or a
    /// URL): the label a row prints and the page it links to, when the ledger names the repo.
    /// An item that landed one PR per repo names the first, `home-config#875 +2`; the opened
    /// item's `links` lists each.
    pub fn pr_link(&self) -> Option<(String, Option<String>)> {
        let mut refs = self.pr_refs();
        let first = refs.next()?;
        let (label, url) = pr_link_of(first)?;
        let mut more: Vec<&str> = refs.filter(|r| *r != first).collect();
        more.sort_unstable();
        more.dedup();
        match more.len() {
            0 => Some((label, url)),
            more => Some((format!("{label} +{more}"), url)),
        }
    }

    /// What the item names, each to its one page (`links`), which both surfaces list on the
    /// opened item: its session, project and board row, then each PR and that PR's CI runs.
    pub fn links(&self) -> Vec<ItemLink> {
        let mut out = vec![];
        let mut add = |what, text: &str, link| {
            out.push(ItemLink {
                what,
                text: text.to_string(),
                link,
            })
        };
        // A session page is found by the item it worked (`session_page::find`), live or ended.
        if let Some(s) = self.session.as_deref().filter(|s| !s.is_empty()) {
            add("session", s, Link::to(Kind::Session, self.slug.clone()));
        }
        if !self.project.trim().is_empty() {
            add(
                "project",
                self.project.trim(),
                Link::to(Kind::Project, self.project.trim()),
            );
        }
        if let Some((_, id)) = self.board_row() {
            add("row", id, Link::to(Kind::Row, id));
        }
        out.extend(pr_links(self.pr_refs()));
        out
    }

    /// A done row's PR in words, the same on both surfaces: `PR r#7 merged`, or `merge not
    /// recorded` when `agent-land` wrote no merge commit beside it.
    pub fn pr_words(&self) -> Option<String> {
        let (label, _) = self.pr_link()?;
        let merge = if self.merged() {
            "merged"
        } else {
            "merge not recorded"
        };
        Some(format!("PR {label} {merge}"))
    }

    /// Whether the ledger recorded the merge: `agent-land` writes `merged` (the merge commit)
    /// beside `pr`, so a PR without it is one nobody proved landed.
    pub fn merged(&self) -> bool {
        said(&self.merged).is_some()
    }

    /// True for a finished item that was cancelled, not run to an end.
    pub fn cancelled(&self) -> bool {
        self.state == State::Done && self.status.as_deref() == Some("cancelled")
    }

    /// Who cancelled it; a cancel from before agent-queue recorded that says so, never a blank.
    pub fn canceller(&self) -> &str {
        said(&self.cancelled_by).unwrap_or("an unrecorded canceller")
    }

    /// The reason it was cancelled with, when one was recorded.
    pub fn recorded_reason(&self) -> Option<&str> {
        said(&self.cancel_why)
    }

    /// Its reason, or that none was recorded.
    pub fn cancel_reason(&self) -> &str {
        self.recorded_reason().unwrap_or("no reason recorded")
    }

    /// Who cancelled it and why, in words.
    pub fn cancel_words(&self) -> String {
        format!(
            "cancelled by {}: {}",
            self.canceller(),
            self.cancel_reason()
        )
    }

    /// Why an item in review or waiting sits there, in the words of what its headers record:
    /// review is a PR to merge; waiting is the human's turn, by an ask, a report, a note or the
    /// question its live session shows. None in any other state.
    pub fn waits_on(&self) -> Option<Wait> {
        Some(match self.state {
            State::Review if self.partial.as_deref() == Some("yes") => Wait::Landing,
            State::Review => Wait::Merge,
            State::Waiting if self.extra_str("ask").is_some() => Wait::Ask,
            State::Waiting if self.extra_str("report").is_some() => Wait::Report,
            State::Waiting if said(&self.note).is_some() => Wait::Parked,
            State::Waiting => Wait::Question,
            _ => return None,
        })
    }

    /// The HOLD cell: what a waiting or review item waits on, its `Wait`, an ask with its id
    /// (`ask PGpGsi`). A queued item waits on nothing: work with a gate is a board row.
    pub fn waits_for(&self) -> Option<String> {
        let w = self.waits_on()?;
        let id = self
            .extra_str("ask")
            .map(|a| a.split('=').next().unwrap_or(a));
        Some(match (w, id) {
            (Wait::Ask, Some(id)) => format!("ask {id}"),
            _ => w.word().to_string(),
        })
    }

    /// A finished item that shows nothing for its work: outcome no-pr (ok with no PR on a kind
    /// that exits with one) and no `report` (the url or path of what it made instead of one).
    pub fn unproven(&self) -> bool {
        self.state == State::Done
            && said(&self.outcome) == Some("no-pr")
            && self.extra_str("report").is_none()
    }

    /// The priority one step up (`up`) or down, or None at the end of the scale or for a
    /// priority agent-queue does not know.
    pub fn bumped(&self, up: bool) -> Option<&'static str> {
        let i = PRIORITIES.iter().position(|p| *p == self.priority)?;
        let j = if up { i.checked_sub(1)? } else { i + 1 };
        PRIORITIES.get(j).copied()
    }
}

/// What a waiting or review item waits on (`Item::waits_on`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// A partial landing's last PR (`partial: yes`).
    Landing,
    /// Its PR's merge.
    Merge,
    /// The human's answer to its ask (`ask`).
    Ask,
    /// The human's read of its report (`report`).
    Report,
    /// Parked with a note, which says what for.
    Parked,
    /// The question its live session shows.
    Question,
}

impl Wait {
    /// The HOLD cell's word, which is also its facet value.
    pub fn word(self) -> &'static str {
        match self {
            Wait::Landing => "landing",
            Wait::Merge => "merge",
            Wait::Ask => "ask",
            Wait::Report => "report",
            Wait::Parked => "parked",
            Wait::Question => "question",
        }
    }

    /// The pipeline line's words: `3 on its merge`.
    pub fn phrase(self) -> &'static str {
        match self {
            Wait::Landing => "on a final landing",
            Wait::Merge => "on its merge",
            Wait::Ask => "on an ask",
            Wait::Report => "on a report",
            Wait::Parked => "parked with a note",
            Wait::Question => "on its session's question",
        }
    }
}

/// One group of `stats.by_project` or `stats.by_source`: the done items in it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Outcomes {
    pub done: u64,
    pub ok: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub prs: u64,
    pub wait_minutes_median: Option<i64>,
    pub to_pr_minutes_median: Option<i64>,
}

/// A queued item that could start now, and how long it has sat.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Waiter {
    pub slug: String,
    pub project: String,
    pub minutes: i64,
}

/// `stats.sitting`: what is queued right now and how long it has sat.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sitting {
    pub queued: u64,
    /// Queued items nothing holds (agent-queue's `hold` rule): on deck.
    pub runnable: u64,
    pub runnable_age_minutes_median: Option<i64>,
    /// The three runnable items that have sat longest, oldest first.
    pub oldest_runnable: Vec<Waiter>,
}

/// `agent-queue stats --json`: active counts and what sits now, and the items finished since `since`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stats {
    pub since: String,
    pub active: BTreeMap<String, u64>,
    /// Done items by status.
    pub done: BTreeMap<String, u64>,
    /// Queued to started, over the items that waited; `started_at_once` counts the rest.
    pub wait_minutes_median: Option<i64>,
    pub wait_minutes_p90: Option<i64>,
    pub started_at_once: u64,
    pub run_minutes_median: Option<i64>,
    pub to_pr_minutes_median: Option<i64>,
    /// None from an agent-queue older than the field, so a view says nothing rather than "empty".
    pub sitting: Option<Sitting>,
    /// Items added per day (inflow); `per_day` is items finished per day.
    pub added_per_day: BTreeMap<String, u64>,
    pub per_day: BTreeMap<String, u64>,
    pub by_project: BTreeMap<String, Outcomes>,
    pub by_source: BTreeMap<String, Outcomes>,
    pub done_by_tag: BTreeMap<String, u64>,
    /// What moved in the last 1, 6 and 24 hours; None from an agent-queue older than the field.
    pub recent: Option<Recent>,
}

/// `stats.recent`: items added (by `queued`), started, done and failed (by `finished`) in the
/// last 1, 6 and 24 hours, and the items shipped and the checks closed since local midnight (`DoneToday`). Added against done over a
/// window is the drain: whether the queue shrinks or grows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recent {
    pub added_1h: u64,
    pub started_1h: u64,
    pub done_1h: u64,
    pub failed_1h: u64,
    pub added_6h: u64,
    pub started_6h: u64,
    pub done_6h: u64,
    pub failed_6h: u64,
    pub added_24h: u64,
    pub started_24h: u64,
    pub done_24h: u64,
    pub failed_24h: u64,
    pub shipped_today: u64,
    pub checks_today: u64,
}

impl Stats {
    /// The window as one line, what the Pipeline head carries: how many finished since it began
    /// and the typical wait and time to a PR.
    pub fn line(&self) -> String {
        let done: u64 = self.done.values().sum();
        format!(
            "{done} done since {}, wait median {}, to PR median {}",
            self.since,
            dur_min(self.wait_minutes_median),
            dur_min(self.to_pr_minutes_median)
        )
    }
}

/// One day's finished items: how many, how many failed, and the dollars of those priced.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DayTotal {
    pub done: usize,
    pub failed: usize,
    pub cost: f64,
    /// Items that ran but have no cost, left out of `cost`, so a total never reads as complete when it is not.
    pub unpriced: usize,
}

impl DayTotal {
    pub fn of<'a>(items: impl IntoIterator<Item = &'a Item>) -> DayTotal {
        let mut t = DayTotal::default();
        for i in items {
            t.done += 1;
            t.failed += usize::from(i.status.as_deref() == Some("failed"));
            match i.cost() {
                Some(c) => t.cost += c,
                // A cancelled item never ran, so it has no price to miss.
                None if i.status.as_deref() != Some("cancelled") => t.unpriced += 1,
                None => {}
            }
        }
        t
    }

    /// What follows the count: `2 failed, $214, 3 unpriced`, each only when it applies.
    pub fn detail(&self) -> String {
        let mut out = Vec::new();
        if self.failed > 0 {
            out.push(format!("{} failed", self.failed));
        }
        if self.cost > 0.0 {
            out.push(usd(self.cost));
        }
        if self.unpriced > 0 {
            out.push(format!("{} unpriced", self.unpriced));
        }
        out.join(", ")
    }

    /// `31 done, 2 failed, $214, 3 unpriced`.
    pub fn line(&self) -> String {
        match self.detail() {
            d if d.is_empty() => format!("{} done", self.done),
            d => format!("{} done, {d}", self.done),
        }
    }
}

/// The local date (`YYYY-MM-DD`) of one of the ledger's UTC stamps, the day an item counts on.
pub fn day_of(at: &str) -> Option<String> {
    Some(
        stamp(at)?
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d")
            .to_string(),
    )
}

/// What a finished item counts as, by [`Item::closed_as`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closed {
    Shipped,
    Check,
}

/// The items closed since a local midnight, one count per slug: a slug that shipped once is
/// shipped however many runs it took. `agent-queue stats` .recent `shipped_today` and
/// `checks_today` count by the same rule, for the waybar chip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DoneToday {
    pub shipped: usize,
    pub checks: usize,
}

/// [`DoneToday`] over `items`, counting the ones that finished at or after `midnight` (epoch seconds).
pub fn done_today<'a>(items: impl IntoIterator<Item = &'a Item>, midnight: i64) -> DoneToday {
    let mut shipped: HashMap<&str, bool> = HashMap::new();
    for i in items {
        if i.finished_at().is_none_or(|f| f.timestamp() < midnight) {
            continue;
        }
        if let Some(c) = i.closed_as() {
            *shipped.entry(i.slug.as_str()).or_default() |= c == Closed::Shipped;
        }
    }
    let n = shipped.values().filter(|s| **s).count();
    DoneToday {
        shipped: n,
        checks: shipped.len() - n,
    }
}

/// A day (`YYYY-MM-DD`) as the Queue headings word it, by the same clock `day_of` uses: Today,
/// Yesterday, else `Thu 6 Nov`.
pub fn day_label(day: &str) -> String {
    let today = chrono::Local::now().date_naive();
    let Ok(d) = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d") else {
        return day.into();
    };
    if d == today {
        "Today".into()
    } else if Some(d) == today.pred_opt() {
        "Yesterday".into()
    } else {
        d.format("%a %-d %b").to_string()
    }
}

/// Each day's finished items totalled, by the day they finished. An item with no readable
/// `finished` counts on no day.
pub fn done_days(items: &[Item]) -> BTreeMap<String, DayTotal> {
    let mut by: BTreeMap<String, Vec<&Item>> = BTreeMap::new();
    for i in items.iter().filter(|i| i.state == State::Done) {
        if let Some(d) = i.finished.as_deref().and_then(day_of) {
            by.entry(d).or_default().push(i);
        }
    }
    by.into_iter().map(|(d, v)| (d, DayTotal::of(v))).collect()
}

/// The CLI this module reads and writes through.
const CLI: &str = "agent-queue";

/// One record an item names and where it opens (`Item::links`); the web gets the link as its href.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ItemLink {
    /// session, project, row, item (a fix's queue item, `Red::links`), pr or ci.
    pub what: &'static str,
    pub text: String,
    #[serde(rename = "href")]
    pub link: Link,
}

/// Each PR a record names, then that PR's CI runs: the tail of `Item::links` and `Red::links`.
pub fn pr_links<'a>(prs: impl Iterator<Item = &'a str>) -> Vec<ItemLink> {
    let mut out = vec![];
    for pr in prs {
        if let Some((label, Some(url))) = pr_link_of(pr) {
            out.push(ItemLink {
                what: "pr",
                text: label,
                link: Link::Url(url),
            });
        }
        // A PR's CI runs are found by `owner/repo#N` (`builds::Run::pr_refs`); a bare number has none.
        if let Some((Some(repo), n)) =
            pr_ref(pr).filter(|(r, _)| r.as_deref().is_some_and(|r| r.contains('/')))
        {
            let r = format!("{repo}#{n}");
            out.push(ItemLink {
                what: "ci",
                text: format!("CI runs of {r}"),
                link: Link::to(Kind::PrRuns, r),
            });
        }
    }
    out
}

/// One PR as the ledger writes it: the label a row prints and its page, when the repo is named.
pub fn pr_link_of(pr: &str) -> Option<(String, Option<String>)> {
    let pr = pr.trim();
    if pr.is_empty() {
        return None;
    }
    if pr.starts_with("https://") || pr.starts_with("http://") {
        let n = pr.trim_end_matches('/').rsplit('/').next().unwrap_or(pr);
        return Some((format!("#{n}"), Some(pr.into())));
    }
    match pr.split_once('#') {
        Some((repo, n))
            if !repo.is_empty() && !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) =>
        {
            let short = repo.rsplit('/').next().unwrap_or(repo);
            Some((
                format!("{short}#{n}"),
                Some(format!("https://github.com/{repo}/pull/{n}")),
            ))
        }
        _ => Some((format!("#{}", pr.trim_start_matches('#')), None)),
    }
}

/// `agent-queue list --json --points` prints one object per line (`points` and the board row's `size` joined in); a line that does not parse is skipped.
/// Each item's `title` becomes the one every view shows: a plan item's phase words, with its
/// plan and phase in `plan_label` ([`crate::plans::split_title`]; an item with no `title:`
/// header is worded by its task, as `title()` words it), else `title()`.
pub fn parse(jsonl: &str) -> Vec<Item> {
    let home = crate::plans::home();
    jsonl
        .lines()
        .filter_map(|l| serde_json::from_str::<Item>(l).ok())
        .map(|mut i| {
            let head = i.title.trim().is_empty().then(|| headline(&i.task).0);
            let title = head.as_deref().unwrap_or(i.title.trim());
            match crate::plans::split_title(&home, title, i.plan()) {
                Some((label, words)) => (i.plan_label, i.title) = (Some(label), words),
                None => i.title = i.title(),
            }
            i
        })
        .collect()
}

/// One item by its slug, whatever its state.
pub fn show(runner: &dyn Runner, slug: &str) -> Result<Item, String> {
    parse(&runner.run(&argv(&[CLI, "show", slug, "--json"]))?)
        .pop()
        .ok_or_else(|| format!("{slug}: agent-queue show printed no item"))
}

/// The items in `state` (`active`, `all`, or one state), in agent-queue's order: priority, then
/// queued time. `all` is every active item plus today's finished ones. `all` and `active` come
/// from the runner's `Memo` when it has one.
pub fn list(runner: &dyn Runner, state: &str) -> Result<Vec<Item>, String> {
    if let Some(memo) = runner.memo() {
        match state {
            "all" => return memo.items(runner).map(|a| done_since(&a, &days_ago(0))),
            "active" => return memo.items(runner).map(|a| active(&a)),
            _ => {}
        }
    }
    run_list(runner, &["--state", state])
}

/// The items in `state` with the done ones finished on `since` (`YYYY-MM-DD`) or later. An `all`
/// or `done` list from a day inside the memo's window comes from the `Memo`, not a run of its own.
pub fn list_since(runner: &dyn Runner, state: &str, since: &str) -> Result<Vec<Item>, String> {
    if since.len() != 10 || !since.chars().all(|c| c.is_ascii_digit() || c == '-') {
        return Err(format!("bad date: {since}"));
    }
    if let Some(memo) = runner.memo() {
        if matches!(state, "all" | "done") && since >= days_ago(DONE_DAYS - 1).as_str() {
            return memo.items(runner).map(|a| {
                let mut items = done_since(&a, since);
                if state == "done" {
                    items.retain(|i| i.state == State::Done);
                }
                items
            });
        }
    }
    run_list(runner, &["--state", state, "--since", since])
}

/// `agent-queue list --json --points` with `args`, typed. The only run of it.
fn run_list(runner: &dyn Runner, args: &[&str]) -> Result<Vec<Item>, String> {
    let mut a = vec![CLI, "list", "--json", "--points"];
    a.extend_from_slice(args);
    runner.run(&argv(&a)).map(|out| parse(&out))
}

/// The local day (`YYYY-MM-DD`) a done item moved to done: the `done/<day>/` directory its
/// `file` is in. None for an item that is not done or has no `file` (`finished` is UTC, which is
/// not the day agent-queue filed it under).
pub fn done_day(item: &Item) -> Option<&str> {
    if item.state != State::Done {
        return None;
    }
    item.extra
        .get("file")
        .and_then(Value::as_str)
        .and_then(|f| f.rsplit_once("/done/").map(|(_, rest)| rest))
        .and_then(|rest| rest.split('/').next())
        .filter(|d| d.len() == 10)
}

/// The items `list_since(runner, "all", since)` returns, picked from a list made with `since` or
/// earlier: every item not done, and the done ones that moved to done on `since` or later, in
/// `list`'s order. A done item with no known day is dropped. So one read serves `list_since` and
/// `list(runner, "all")` (today's) both.
pub fn done_since(items: &[Item], since: &str) -> Vec<Item> {
    items
        .iter()
        .filter(|i| i.state != State::Done || done_day(i).is_some_and(|d| d >= since))
        .cloned()
        .collect()
}

/// The items `list(runner, "active")` returns, picked from a list that holds them.
pub fn active(items: &[Item]) -> Vec<Item> {
    items
        .iter()
        .filter(|i| i.state != State::Done)
        .cloned()
        .collect()
}

/// The local date `days` before today, as `list_since` takes it.
pub fn days_ago(days: i64) -> String {
    (chrono::Local::now().date_naive() - chrono::Days::new(days.max(0) as u64))
        .format("%Y-%m-%d")
        .to_string()
}

/// `agent-queue stats --json`, from the runner's `Memo` when it has one.
pub fn stats(runner: &dyn Runner) -> Result<Stats, String> {
    match runner.memo() {
        Some(memo) => memo.stats(runner).map(|s| (*s).clone()),
        None => run_stats(runner),
    }
}

/// The only run of `agent-queue stats --json`.
fn run_stats(runner: &dyn Runner) -> Result<Stats, String> {
    let out = runner.run(&argv(&[CLI, "stats", "--json"]))?;
    serde_json::from_str(&out).map_err(|e| format!("agent-queue stats: {e}"))
}

/// `list(runner, "all")` and `stats(runner)` together, the two run side by side when the memo
/// misses: each is seconds of CPU on a loaded machine, and the waybar chip wants both.
pub fn list_and_stats<R: Runner + Sync>(
    runner: &R,
) -> (Result<Vec<Item>, String>, Result<Stats, String>) {
    std::thread::scope(|s| {
        let stats = s.spawn(|| stats(runner));
        (
            list(runner, "all"),
            stats
                .join()
                .unwrap_or_else(|_| Err("agent-queue stats: panicked".into())),
        )
    })
}

/// How many days back, today included, the memo's list reads finished items: the window a
/// `list_since` or `list(.., "all")` is picked from, and the one `agent-queue stats` covers.
pub const DONE_DAYS: i64 = 7;

/// How long a kept read stands while the store and the boards are unchanged. `stats` carries
/// ages and rates that move with the clock, a hold that lifts (a PR merged, a time reached)
/// changes no item file, and the board sheets a size is joined from are watched only in the two
/// roots below, so this bounds how stale any of those reads.
pub const MEMO_SECS: u64 = 60;

/// The files under a path: how many, their total size, and the newest mtime of any file or
/// directory, so a rewrite inside one clock tick that changes the size is still seen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Stamp {
    files: u64,
    bytes: u64,
    newest: Option<SystemTime>,
}

impl Stamp {
    fn note(&mut self, m: &std::fs::Metadata) {
        if let Ok(t) = m.modified() {
            self.newest = self.newest.max(Some(t));
        }
    }

    /// Fold in `dir` and what is under it down to `depth` levels. A directory that is not there
    /// adds nothing; one that cannot be read is Err, so no key is made for it.
    fn walk(&mut self, dir: &Path, depth: u32) -> Result<(), ()> {
        let rd = match std::fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err(()),
        };
        if let Ok(m) = std::fs::metadata(dir) {
            self.note(&m);
        }
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                if depth > 0 {
                    self.walk(&e.path(), depth - 1)?;
                }
            } else {
                self.files += 1;
                self.bytes += m.len();
                self.note(&m);
            }
        }
        Ok(())
    }
}

/// What a kept read is keyed by: the queue store's items (the states' files and the last
/// `DONE_DAYS` done days) and the board sheets a size and points are joined from.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    store: Stamp,
    boards: Stamp,
    /// The oldest day the list reads, so a new day reads again.
    since: String,
}

/// One kept read, held under its lock while it runs, so two views asking at once run it once.
struct Slot<T> {
    kept: Mutex<Option<(Key, Instant, Arc<T>)>>,
}

impl<T> Slot<T> {
    fn new() -> Self {
        Slot {
            kept: Mutex::new(None),
        }
    }

    /// The kept value when its key is `key()` now and it is under `ttl` old, else `read`'s. The
    /// key is made after the lock is taken and before the read, so a store that changes during
    /// the read is a miss next time. No key (a store that cannot be read) and a failed read keep
    /// nothing, so the view shows agent-queue's own error, never an older list.
    fn get(
        &self,
        ttl: Duration,
        key: impl FnOnce() -> Option<Key>,
        read: impl FnOnce() -> Result<T, String>,
    ) -> Result<Arc<T>, String> {
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        let key = key();
        if let (Some(key), Some((k, at, v))) = (&key, &*kept) {
            if k == key && at.elapsed() < ttl {
                return Ok(Arc::clone(v));
            }
        }
        *kept = None;
        let v = Arc::new(read()?);
        if let Some(key) = key {
            *kept = Some((key, Instant::now(), Arc::clone(&v)));
        }
        Ok(v)
    }
}

/// The `all` list and the stats `agent-queue` printed, kept until the store or a board sheet
/// moves (`Key`) or `MEMO_SECS` pass. Every view in the process reads these two, so a change to
/// the store costs one list and one stats run, not one per view per refresh.
pub struct Memo {
    store: PathBuf,
    boards: Vec<PathBuf>,
    ttl: Duration,
    items: Slot<Vec<Item>>,
    stats: Slot<Stats>,
}

impl Memo {
    pub fn new(store: PathBuf, boards: Vec<PathBuf>, ttl: Duration) -> Self {
        Memo {
            store,
            boards,
            ttl,
            items: Slot::new(),
            stats: Slot::new(),
        }
    }

    /// The process's memo, over the store agent-queue uses (`AGENT_QUEUE_DIR`, else
    /// `~/.agent/queue`) and the project boards of the notes vault.
    pub fn system() -> &'static Memo {
        static MEMO: OnceLock<Memo> = OnceLock::new();
        MEMO.get_or_init(|| {
            let home = PathBuf::from(crate::plans::home());
            let store = std::env::var_os("AGENT_QUEUE_DIR")
                .filter(|v| !v.is_empty())
                .map_or_else(|| home.join(".agent").join("queue"), PathBuf::from);
            let notes = home.join(".notes");
            let boards = ["lab/projects/current", "lab/bnb/projects/current"]
                .iter()
                .map(|r| notes.join(r))
                .collect();
            Memo::new(store, boards, Duration::from_secs(MEMO_SECS))
        })
    }

    /// None when the store cannot be read: the read then runs, and says why.
    fn key(&self) -> Option<Key> {
        let since = days_ago(DONE_DAYS - 1);
        let mut store = Stamp::default();
        // Every state directory agent-queue keeps, and from `done` only the window's days; the
        // loose files beside them (its logs) are written on every pass and are not items.
        for e in std::fs::read_dir(&self.store).ok()?.flatten() {
            let path = e.path();
            if !path.is_dir() {
                continue;
            }
            if e.file_name() != "done" {
                store.walk(&path, 0).ok()?;
                continue;
            }
            store.note(&e.metadata().ok()?);
            for d in std::fs::read_dir(&path).ok()?.flatten() {
                if d.file_name().to_str().is_some_and(|n| n >= since.as_str()) {
                    store.walk(&d.path(), 0).ok()?;
                }
            }
        }
        let mut boards = Stamp::default();
        for root in &self.boards {
            // <root>/<project>/<lane>/<sheet>, and <lane>/versions/<sheet>
            boards.walk(root, 3).ok()?;
        }
        Some(Key {
            store,
            boards,
            since,
        })
    }

    /// `agent-queue list --state all --since <DONE_DAYS - 1 days ago>`: every active item and
    /// each finished in the window, which `list` and `list_since` pick from.
    fn items(&self, runner: &dyn Runner) -> Result<Arc<Vec<Item>>, String> {
        self.items.get(
            self.ttl,
            || self.key(),
            || {
                run_list(
                    runner,
                    &["--state", "all", "--since", &days_ago(DONE_DAYS - 1)],
                )
            },
        )
    }

    fn stats(&self, runner: &dyn Runner) -> Result<Arc<Stats>, String> {
        self.stats
            .get(self.ttl, || self.key(), || run_stats(runner))
    }
}

/// What a Queue view shows: the items (`all`), the week's stats, whether work flows
/// (`queue_verdict`, the lines over the table), and what could not be read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Queue {
    pub items: Vec<Item>,
    pub stats: Option<Stats>,
    pub verdict: Option<crate::queue_verdict::Verdict>,
    pub errors: Vec<String>,
    /// Each item's own session as fleet-sessions last saw it (`sessions`), None when that state
    /// was not read fresh, so a running row then says only `running`.
    pub sessions: Option<HashMap<String, Health>>,
}

/// A running item's own session in fleet-sessions' state: its bucket, idle minutes and why.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Health {
    pub bucket: String,
    pub idle_min: Option<i64>,
    pub reason: String,
}

impl Health {
    /// `STALLED 42m idle: PR #2487 CI red`, the state cell's hover.
    pub fn line(&self) -> String {
        let idle = self
            .idle_min
            .map_or(String::new(), |m| format!(" {m}m idle"));
        format!("{}{idle}: {}", self.bucket, self.reason)
    }
}

/// How long a running item may have no session in the fleet state before its row says so: an
/// item started since the last fleet pass, or before its window registered, has none yet.
/// Provisional (2026-11-13): fleet-state.timer writes every minute, and the one sessionless
/// running item that day was 8 minutes old; revisit when a live row reads `no session` wrongly.
pub const NO_SESSION_GRACE_MIN: i64 = 10;

/// Each item slug's own session (`item.is` is `own`, its `slug` and every `also` slug) in the
/// fleet state document at `path`. None when the document is missing, unreadable, older than
/// `FLEET_STATE_STALE_SECS` at `now` (epoch seconds), names a silent worker, or holds no own
/// session at all, so no row reads `no session` for want of a full read. Of two own sessions on
/// one slug, one that is not STALLED wins: the item is being worked.
pub fn sessions(path: &std::path::Path, now: i64) -> Option<HashMap<String, Health>> {
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let at = doc["generated_epoch"].as_i64()?;
    let silent = doc["silent"].as_array().is_some_and(|a| !a.is_empty());
    if now - at > crate::home::FLEET_STATE_STALE_SECS || silent {
        return None;
    }
    let mut out: HashMap<String, Health> = HashMap::new();
    for s in doc["sessions"].as_array()? {
        if s["item"]["is"].as_str() != Some("own") {
            continue;
        }
        let also = s["item"]["also"].as_array().into_iter().flatten();
        let slugs = std::iter::once(&s["item"]["slug"]).chain(also);
        let h = Health {
            bucket: s["bucket"].as_str().unwrap_or_default().to_string(),
            idle_min: s["idle_min"].as_i64(),
            reason: s["reason"].as_str().unwrap_or_default().to_string(),
        };
        for slug in slugs.filter_map(Value::as_str).filter(|s| !s.is_empty()) {
            match out.get(slug) {
                Some(old) if old.bucket != "STALLED" || h.bucket == "STALLED" => {}
                _ => {
                    out.insert(slug.to_string(), h.clone());
                }
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

/// What `Queue::read` prefixes a failed `agent-queue list` with.
pub(crate) const LIST_FAILED: &str = "agent-queue list";

impl Queue {
    /// False when `agent-queue list` failed, so `items` is empty for want of a read, not for want of items.
    pub fn list_read(&self) -> bool {
        !self.errors.iter().any(|e| e.starts_with(LIST_FAILED))
    }

    /// The items shipped and the checks closed since local midnight at `now` (epoch seconds), over
    /// every done item: the one figure the Done today card, the phone's Done head and the waybar
    /// D: read (`phone::Done`). None when the list was not read, which is not none done.
    pub fn done_today(&self, now: i64) -> Option<DoneToday> {
        self.list_read().then(|| {
            done_today(
                self.items.iter().filter(|i| i.state == State::Done),
                crate::text::local_day_start(now),
            )
        })
    }

    pub fn read(runner: &dyn Runner) -> Queue {
        let now = chrono::Utc::now().timestamp();
        // The verdict is a Prometheus call, so it runs beside agent-queue's two reads.
        std::thread::scope(|s| {
            let verdict = s.spawn(|| crate::queue_verdict::Verdict::read(now));
            let q = Queue::from_reads(list(runner, "all"), stats(runner));
            Queue {
                verdict: Some(
                    verdict
                        .join()
                        .unwrap_or_else(|e| std::panic::resume_unwind(e)),
                ),
                sessions: sessions(&crate::boards::fleet_state(), now),
                ..q
            }
        })
    }

    /// The view over a `list` and a `stats` read made elsewhere (agent-web keeps both), each
    /// failure named as `read` names it.
    pub fn from_reads(items: Result<Vec<Item>, String>, stats: Result<Stats, String>) -> Queue {
        let mut q = Queue::default();
        match items {
            Ok(items) => q.items = items,
            Err(e) => q.errors.push(format!("{LIST_FAILED}: {e}")),
        }
        match stats {
            Ok(s) => q.stats = Some(s),
            Err(e) => q.errors.push(e),
        }
        q
    }

    pub fn in_state(&self, s: State) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(move |i| i.state == s)
    }

    pub fn count(&self, s: State) -> usize {
        self.in_state(s).count()
    }

    /// The queued items that could start now, agent-queue's own count (`stats.sitting.runnable`);
    /// None from an agent-queue older than the field, so a caller says nothing, not zero.
    pub fn on_deck(&self) -> Option<u64> {
        Some(self.stats.as_ref()?.sitting.as_ref()?.runnable)
    }

    /// The queued items a gate holds (`queued - runnable`), the part of the queue that is not on deck.
    pub fn held(&self) -> Option<u64> {
        let s = self.stats.as_ref()?.sitting.as_ref()?;
        Some(s.queued.saturating_sub(s.runnable))
    }

    /// `1 running, 2 on deck`: the phone widget's queue line, on deck as the Queue card counts it.
    /// Without the stats it says `queued` and the item count, so the label never claims a runnable count.
    pub fn counts_line(&self) -> String {
        let running = self.count(State::Running);
        match self.on_deck() {
            Some(n) => format!("{running} running, {n} on deck"),
            None => format!("{running} running, {} queued", self.count(State::Queued)),
        }
    }
}

/// One Queue table row: an item and its stage times at the `now` the view was read at, so the
/// table filters, sorts and draws one set of numbers (P1's `table::Row`; there is no
/// queue-only filter).
#[derive(Clone, Copy, Debug)]
pub struct QueueRow<'a> {
    pub item: &'a Item,
    pub timing: Timing,
    /// Its place among the queued items in agent-queue's start order (1 starts next); None for
    /// every other row.
    pub start: Option<usize>,
    /// Its own session in the fleet state: `Seen::NotRead` when that state was not read fresh.
    pub session: Seen<'a>,
    /// What its state cell says is stuck, if anything (`stuck_on`, set by `Queue::rows`).
    pub stuck: Option<Stuck>,
}

/// A running or review row that needs a look: the state cell's amber words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stuck {
    /// Its own session is STALLED.
    Stalled,
    /// No session of a fresh, full fleet pass works it, `NO_SESSION_GRACE_MIN` after it started.
    NoSession,
    /// fleet-dispatch spent its fix-ci tries on the PR and filed an agent row (#red #escalate) for it
    /// (`fix_human`, a name from when the row went to the human).
    PrRed,
    /// As `PrRed`, but the tries were a lander's (`pr_owner: land`): green, and not merging.
    PrGreen,
}

impl Stuck {
    pub fn word(self) -> &'static str {
        match self {
            Stuck::Stalled => "stalled",
            Stuck::NoSession => "no session",
            Stuck::PrRed => "PR red, escalated",
            Stuck::PrGreen => "PR green, escalated",
        }
    }
}

/// What is stuck about `item` with its fleet `session` and stage `timing`, if anything.
pub fn stuck_on(item: &Item, session: Seen<'_>, timing: &Timing) -> Option<Stuck> {
    match item.state {
        State::Running => match session {
            Seen::Own(h) if h.bucket == "STALLED" => Some(Stuck::Stalled),
            Seen::Missing if timing.run.unwrap_or(0) >= NO_SESSION_GRACE_MIN => {
                Some(Stuck::NoSession)
            }
            _ => None,
        },
        // The hub reads no PR head: the stamp's own stands for it, and dispatch clears a stamp
        // whose head a push moved.
        State::Review => {
            let owner = item.extra_str("pr_owner").unwrap_or("fix");
            if !fix_human_escalated(item.extra_str("fix_human").unwrap_or(""), owner, None) {
                return None;
            }
            match owner {
                "land" => Some(Stuck::PrGreen),
                _ => Some(Stuck::PrRed),
            }
        }
        _ => None,
    }
}

/// Whether the `fix_human: <head> <owner>...` stamp (fleet-dispatch writes it when an owner's tries
/// are spent) quiets `owner` (fix or land) at PR `head`, None meaning the stamp's own head. A stamp
/// naming others (fix-ci's row, then a green head's lander) is still dispatch's to work, and one
/// from before it named its owners (the head alone) was a fix-ci row. fleet-dispatch's
/// fix_human_escalated is the same rule; tests/fixtures/fix-human-stamp.tsv is the case table both
/// read.
pub fn fix_human_escalated(stamp: &str, owner: &str, head: Option<&str>) -> bool {
    let mut words = stamp.split_whitespace();
    let Some(at) = words.next() else {
        return false;
    };
    if head.is_some_and(|h| h != at) {
        return false;
    }
    let mut owners = words.peekable();
    if owners.peek().is_none() {
        return owner == "fix";
    }
    owners.any(|o| o == owner)
}

/// Whether a row's item has its own session in the fleet state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seen<'a> {
    NotRead,
    Missing,
    Own(&'a Health),
}

impl Queue {
    /// Every item as a table row, timed at `now`, in the table's own order: what needs the human,
    /// then running by the longest run, then the queued (agent-queue's order), then done, the
    /// newest finish first.
    pub fn rows(&self, now: chrono::DateTime<chrono::Utc>) -> Vec<QueueRow<'_>> {
        let mut rows: Vec<QueueRow<'_>> = self
            .items
            .iter()
            .map(|item| {
                let timing = item.timing(now);
                let session = match &self.sessions {
                    None => Seen::NotRead,
                    Some(m) => m.get(&item.slug).map_or(Seen::Missing, Seen::Own),
                };
                QueueRow {
                    item,
                    timing,
                    start: None,
                    session,
                    stuck: stuck_on(item, session, &timing),
                }
            })
            .collect();
        rows.sort_by(|a, b| a.rank().cmp(&b.rank()).then_with(|| a.within(b)));
        // The sort keeps agent-queue's order among the ready (`within`), the order `next` starts from.
        for (n, r) in rows.iter_mut().filter(|r| r.rank() == 3).enumerate() {
            r.start = Some(n + 1);
        }
        rows
    }
}

impl QueueRow<'_> {
    /// The state cell: the item's state, or what is stuck about a running or review row
    /// (`Stuck`).
    pub fn state_word(&self) -> &'static str {
        if let Some(st) = self.stuck {
            return st.word();
        }
        if self.item.cancelled() {
            return "cancelled";
        }
        match self.item.state {
            State::Waiting => "needs",
            State::Running => "running",
            State::Review => "on a PR",
            State::Queued => "ready",
            State::Done => "done",
        }
    }

    /// True when the state cell names something stuck, which the table draws amber and sorts
    /// first within its state.
    pub fn stuck(&self) -> bool {
        self.stuck.is_some()
    }

    /// Why the state cell says what it does, its hover: a running row's session bucket, idle and
    /// reason; a sessionless run's recorded session; a handed-back PR's note.
    pub fn state_why(&self) -> Option<String> {
        match (self.stuck, self.session) {
            (_, Seen::Own(h)) if self.item.state == State::Running => Some(h.line()),
            (Some(Stuck::NoSession), _) => Some(format!(
                "no session of fleet-sessions' last pass works this item (session: {})",
                self.item.session.as_deref().unwrap_or("none recorded")
            )),
            (Some(Stuck::PrRed | Stuck::PrGreen), _) => self.item.note.clone(),
            _ if self.item.cancelled() => Some(self.item.cancel_words()),
            _ => None,
        }
    }

    /// The section the row sits in on agent-web, None for a finished item. A running or review
    /// row that is stuck leaves its state for Stuck, so the exceptions read together.
    pub fn section(&self) -> Option<Section> {
        match self.item.state {
            State::Waiting => Some(Section::Needs),
            State::Running | State::Review if self.stuck() => Some(Section::Stuck),
            State::Running => Some(Section::Running),
            State::Review => Some(Section::Pr),
            State::Queued => Some(Section::Next),
            State::Done => None,
        }
    }

    /// Where the row sits in the table's own order.
    fn rank(&self) -> u8 {
        match self.item.state {
            State::Waiting => 0,
            State::Running => 1,
            State::Review => 2,
            State::Queued => 3,
            State::Done => 4,
        }
    }

    /// The order inside one rank; equal rows keep agent-queue's order (the sort is stable).
    fn within(&self, o: &QueueRow<'_>) -> std::cmp::Ordering {
        // Stuck first: a stalled or sessionless run, a PR handed back to the human.
        o.stuck()
            .cmp(&self.stuck())
            .then_with(|| self.within_state(o))
    }

    fn within_state(&self, o: &QueueRow<'_>) -> std::cmp::Ordering {
        use std::cmp::Ordering::Equal;
        match self.item.state {
            State::Waiting | State::Review => o.timing.in_state.cmp(&self.timing.in_state),
            State::Running => o.timing.run.cmp(&self.timing.run),
            State::Done => {
                // Newest finish first; a stamp that does not parse sorts last.
                let at = |r: &QueueRow<'_>| r.item.finished.as_deref().and_then(stamp);
                match (at(o), at(self)) {
                    (Some(a), Some(b)) => a.cmp(&b),
                    (Some(_), None) => std::cmp::Ordering::Greater,
                    (None, Some(_)) => std::cmp::Ordering::Less,
                    (None, None) => Equal,
                }
            }
            State::Queued => Equal,
        }
    }
}

impl crate::table::Row for QueueRow<'_> {
    /// The title leads; `#` is the start order, so a sort on it reads what starts next.
    const COLUMNS: &'static [&'static str] = &[
        "#", "title", "project", "priority", "state", "hold", "from", "in", "wait", "run", "pr",
        "row", "kind", "size", "pts", "acct", "mode", "plan",
    ];
    /// `active` first, the view the table opens on: every item not done. Then the states in the
    /// table's own order, done, and `all`.
    const STATES: &'static [&'static str] = &[
        "active",
        "needs you",
        "running",
        "on a PR",
        "ready",
        "done",
        "cancelled",
        "all",
    ];
    const FACETS: &'static [&'static str] = &[
        "project", "priority", "state", "hold", "from", "kind", "acct", "plan",
    ];
    const LEAD: &'static str = "title";
    const GLANCE: &'static [&'static str] = &["project", "state", "hold"];
    const LEGEND: &'static [(&'static str, &'static str)] = crate::vocab::QUEUE;

    fn val(&self, col: &str) -> crate::table::Val {
        use crate::table::Val;
        let text = |s: Option<&str>| s.map_or(Val::None, |s| Val::Text(s.to_string()));
        let num = |m: Option<i64>| m.map_or(Val::None, |m| Val::Num(m as f64));
        let i = self.item;
        match col {
            "#" => self.start.map_or(Val::None, |n| Val::Num(n as f64)),
            "state" => Val::Text(self.state_word().into()),
            "in" => num(self.timing.in_state),
            "wait" => num(self.timing.wait),
            "run" => num(self.timing.run),
            "project" => text(Some(i.project.trim()).filter(|p| !p.is_empty())),
            "priority" => text(Some(i.priority.trim()).filter(|p| !p.is_empty())),
            "hold" => text(i.waits_for().as_deref()),
            "from" => text(i.source()),
            "row" => text(i.board_row().map(|(_, id)| id)),
            "kind" => text(said(&i.kind)),
            "size" => text(said(&i.size)),
            "pts" => i.points.map_or(Val::None, |n| Val::Num(f64::from(n))),
            "acct" => text(said(&i.account)),
            "mode" => text(Some(i.mode.trim()).filter(|m| !m.is_empty())),
            "pr" => text(said(&i.pr)),
            "plan" => text(i.plan_label.as_deref()),
            "title" => Val::Text(i.title()),
            _ => Val::None,
        }
    }

    /// A hold filters by its kind (`hold:ask`), so the dropdown lists the few kinds, not each
    /// blocking item; the cell still has the whole of it.
    fn vals(&self, col: &str) -> Vec<crate::table::Val> {
        match col {
            "hold" => vec![self
                .item
                .waits_for()
                .and_then(|h| h.split_whitespace().next().map(str::to_string))
                .map_or(crate::table::Val::None, crate::table::Val::Text)],
            _ => vec![self.val(col)],
        }
    }

    /// `#` sorts 1 first on the first click, and priority urgent first, not by spelling.
    fn rank(&self, col: &str) -> crate::table::Val {
        use crate::table::Val;
        match col {
            "#" => self.start.map_or(Val::None, |n| Val::Num(-(n as f64))),
            "priority" => match self.item.priority.trim() {
                "urgent" => Val::Num(3.0),
                "high" => Val::Num(2.0),
                "normal" => Val::Num(1.0),
                "" => Val::None,
                "low" => Val::Num(0.0),
                _ => Val::Num(0.5),
            },
            c => self.val(c),
        }
    }

    /// The project opens its page and the row its board row (queue.js draws the PR cell from
    /// the item's own link).
    fn link(&self, col: &str) -> Option<Link> {
        match col {
            "project" => Some(self.item.project.trim())
                .filter(|p| !p.is_empty())
                .map(|p| Link::to(Kind::Project, p)),
            "row" => self.item.board_row().map(|(_, id)| Link::to(Kind::Row, id)),
            _ => None,
        }
    }

    fn in_default(&self) -> bool {
        self.item.state != State::Done
    }

    fn in_state(&self, s: &str) -> bool {
        let i = self.item;
        match s {
            "needs you" => i.state == State::Waiting,
            "running" => i.state == State::Running,
            "on a PR" => i.state == State::Review,
            "ready" => i.state == State::Queued,
            "done" => i.state == State::Done,
            "cancelled" => i.cancelled(),
            "all" => true,
            _ => false,
        }
    }

    /// A bare word also finds the slug, the tags and the task the title was cut from.
    fn text(&self) -> String {
        let i = self.item;
        [i.title.as_str(), &i.slug, &i.project, &i.tags, &i.task]
            .join("\n")
            .to_lowercase()
    }
}

/// How many candidates a view lists before "+N more"; its heading counts them all.
pub const CANDIDATES_SHOWN: usize = 30;

/// One open board row `fleet-dispatch suggest --json` ranks: what the Queue tab's Candidates
/// section shows. fleet-dispatch ranks and stores it (`suggest --write`); this only types it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Candidate {
    /// Its place in fleet-dispatch's ranking, from 1: the line it is on (`parse_candidates`).
    #[serde(skip_deserializing)]
    pub rank: usize,
    pub profile: String,
    pub project: String,
    /// `agent` or `human`.
    pub lane: String,
    /// The row's id (`ucp-408`), or its text when it has none.
    pub key: String,
    /// The board line as it stands, what a promote passes back.
    pub text: String,
    pub stage: String,
    pub priority: String,
    /// Why it ranks where it does, e.g. "due today, #high, beta".
    pub why: String,
    /// A dispatch worker takes it.
    pub auto: bool,
    /// The judge's cached verdict, or `unjudged`.
    pub verdict: String,
    /// An active queue item holds its area.
    pub held: bool,
    pub area: String,
    /// Row priority as fleet-dispatch ranks it: 0 is `#urgent`, 3 is `#low`.
    pub prio: Option<u8>,
    /// Each reason no worker would start it, as fleet-dispatch words it ("no worker covers
    /// trader", "judge: skip, <reason>"); empty when one would.
    pub blocked: Vec<String>,
    /// No worker covers it and its repo has a commit in the last day: a gap in cover.
    pub active: bool,
}

impl Candidate {
    /// The row's words, [`crate::text::clean`] and capped.
    pub fn title(&self) -> String {
        cap(&crate::text::clean(&self.text).shown(), TITLE_MAX)
    }

    /// Each blocked reason as a chip names it: the judge's own reason cut off, so every skip
    /// is one chip.
    pub fn reasons(&self) -> Vec<String> {
        self.blocked
            .iter()
            .map(|b| b.split(", ").next().unwrap_or(b).to_string())
            .collect()
    }

    /// The why, then what blocks it: the WHY cell of both views.
    pub fn why_line(&self) -> String {
        if self.blocked.is_empty() {
            self.why.clone()
        } else {
            format!("{}; blocked: {}", self.why, self.blocked.join("; "))
        }
    }

    /// How it would start: auto or man, the judge's verdict once it has one, and held.
    pub fn start_label(&self) -> String {
        let mut l = vec![if self.auto { "auto" } else { "man" }];
        if !self.verdict.is_empty() && self.verdict != "unjudged" {
            l.push(&self.verdict);
        }
        if self.held {
            l.push("held");
        }
        l.join(" ")
    }

    /// The board write that starts it: `fleet-dispatch promote`, the Projects tab's Start.
    pub fn start(&self) -> crate::tasks::Write {
        crate::tasks::Write {
            profile: self.profile.clone(),
            project: self.project.clone(),
            lane: self.lane.clone(),
            verb: crate::tasks::Verb::Start {
                raw: self.text.clone(),
            },
        }
    }
}

impl crate::table::Row for Candidate {
    /// `blocked` is each reason as `Candidate::reasons` words it, one row holding several.
    const COLUMNS: &'static [&'static str] =
        &["rank", "project", "key", "task", "start", "why", "blocked"];
    const STATES: &'static [&'static str] = &["all", "clear", "blocked"];
    const FACETS: &'static [&'static str] = &["project", "blocked"];
    const LEAD: &'static str = "task";
    const GLANCE: &'static [&'static str] = &["project", "start"];
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        (
            "clear",
            "a worker takes it and no judge, size or held area stops it",
        ),
        ("blocked", "no worker would start it; BLOCKED says why"),
    ];

    fn val(&self, col: &str) -> crate::table::Val {
        use crate::table::Val;
        let text = |s: &str| match s {
            "" => Val::None,
            s => Val::Text(s.to_string()),
        };
        match col {
            "rank" => Val::Num(self.rank as f64),
            "project" => text(&self.project),
            "key" => text(&self.key),
            "task" => Val::Text(self.title()),
            "start" => Val::Text(self.start_label()),
            "why" => text(&self.why),
            "blocked" => self.reasons().first().map_or(Val::None, |r| text(r)),
            _ => Val::None,
        }
    }

    fn vals(&self, col: &str) -> Vec<crate::table::Val> {
        match col {
            "blocked" => self
                .reasons()
                .into_iter()
                .map(crate::table::Val::Text)
                .collect(),
            _ => vec![self.val(col)],
        }
    }

    fn in_state(&self, s: &str) -> bool {
        match s {
            "clear" => self.blocked.is_empty(),
            "blocked" => !self.blocked.is_empty(),
            _ => true,
        }
    }

    /// A bare word finds the title, project, key, why and each reason in full.
    fn text(&self) -> String {
        [
            self.title(),
            self.project.clone(),
            self.key.clone(),
            self.why.clone(),
        ]
        .into_iter()
        .chain(self.blocked.iter().cloned())
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase()
    }

    fn link(&self, col: &str) -> Option<Link> {
        match col {
            "project" if !self.project.is_empty() => Some(Link::to(Kind::Project, &self.project)),
            _ => None,
        }
    }
}

/// The ranked list, every row in rank order, with what its head says about all of them.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Candidates {
    pub rows: Vec<Candidate>,
    pub auto: usize,
    /// `#urgent` rows something blocks: a view opens its Candidates by itself while any are.
    pub urgent_blocked: usize,
    /// Projects worked on in the last day that have a row no worker covers, sorted.
    pub uncovered: Vec<String>,
    /// When the snapshot file was written (its mtime), None when the rows came from no file. Kept
    /// raw so a reader that keeps the parse words it at serve time (`as_of`).
    #[serde(skip)]
    pub written: Option<std::time::SystemTime>,
}

impl Candidates {
    /// The first `CANDIDATES_SHOWN`, what the TUI's fold lists.
    pub fn shown(&self) -> &[Candidate] {
        &self.rows[..self.rows.len().min(CANDIDATES_SHOWN)]
    }

    /// When the snapshot was written, `HH:MM` (the day in front once it is not today's); empty
    /// when the rows came from no file.
    pub fn as_of(&self, now: chrono::DateTime<chrono::Local>) -> String {
        self.written.map_or(String::new(), |t| as_of(t.into(), now))
    }

    pub fn more(&self) -> usize {
        self.rows.len() - self.shown().len()
    }

    /// When the snapshot was written, unix seconds; None when the rows came from no file.
    pub fn written_epoch(&self) -> Option<i64> {
        let t = self.written?.duration_since(std::time::UNIX_EPOCH).ok()?;
        i64::try_from(t.as_secs()).ok()
    }

    /// Each blocked reason and how many rows it blocks, most first: the `blocked` facet's counts,
    /// a row counted once per reason as the facet counts it, without scanning every other facet.
    pub fn reasons(&self) -> Vec<(String, usize)> {
        let mut counts = BTreeMap::<String, usize>::new();
        for r in &self.rows {
            let mut seen = std::collections::BTreeSet::new();
            for x in r.reasons() {
                if !x.is_empty() && seen.insert(x.clone()) {
                    *counts.entry(x).or_default() += 1;
                }
            }
        }
        let mut by: Vec<(String, usize)> = counts.into_iter().collect();
        by.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        by
    }
}

/// A row no worker covers: what `uncovered` counts.
fn uncovered_reason(r: &str) -> bool {
    r.starts_with("no worker covers ") || r.starts_with("night only: ")
}

/// `fleet-dispatch suggest --json` prints one object per line, in rank order, and nothing when
/// there is no row; a line that does not parse is skipped.
pub fn parse_candidates(jsonl: &str) -> Candidates {
    let mut c = Candidates::default();
    for mut row in jsonl
        .lines()
        .filter_map(|l| serde_json::from_str::<Candidate>(l).ok())
    {
        row.rank = c.rows.len() + 1;
        c.auto += usize::from(row.auto);
        if !row.blocked.is_empty() && row.prio == Some(0) {
            c.urgent_blocked += 1;
        }
        if row.active
            && row.blocked.iter().any(|r| uncovered_reason(r))
            && !c.uncovered.contains(&row.project)
        {
            c.uncovered.push(row.project.clone());
        }
        c.rows.push(row);
    }
    c.uncovered.sort();
    c
}

/// The ranked candidates, from the snapshot each real `fleet-dispatch run` writes (`suggest
/// --write`, at `boards::candidates_file`): a file read, never a live suggest, which reads every
/// board (55s on 1,600 rows, 2026-11-09). Stamped with the file's age, since it is up to a pass old.
pub fn candidates(path: &std::path::Path) -> Result<Candidates, String> {
    let body = std::fs::read_to_string(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            format!(
                "no snapshot yet at {}, the next dispatch pass writes one",
                path.display()
            )
        }
        _ => format!("{}: {e}", path.display()),
    })?;
    let mut c = parse_candidates(&body);
    c.written = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    Ok(c)
}

/// The snapshot file's mtime and inode, what a kept read of it is keyed by. fleet-dispatch
/// replaces the file by a rename on every write, so the inode is new each time; a promote drops
/// its row and keeps the pass's mtime (`candidates_drop`, `touch -r`), which the mtime alone
/// would miss.
pub fn snapshot_key(path: &std::path::Path) -> Option<(std::time::SystemTime, u64)> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.ino()))
}

/// `HH:MM`, with the day in front once it is not today's.
fn as_of(t: chrono::DateTime<chrono::Local>, now: chrono::DateTime<chrono::Local>) -> String {
    let f = if t.date_naive() == now.date_naive() {
        "%H:%M"
    } else {
        "%b %-d %H:%M"
    };
    t.format(f).to_string()
}

/// A slug or a project name as agent-queue writes it, so nothing else reaches its argv.
pub fn is_slug(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// `agent-queue cancel <slug>`: a running item's session is killed with it. Its output, or why
/// it was refused.
pub fn cancel(runner: &dyn Runner, slug: &str) -> Result<String, String> {
    if !is_slug(slug) {
        return Err("bad slug".into());
    }
    runner.run(&argv(&[CLI, "cancel", slug]))
}

/// `agent-queue bump <slug> <priority>`.
pub fn bump(runner: &dyn Runner, slug: &str, priority: &str) -> Result<String, String> {
    if !is_slug(slug) {
        return Err("bad slug".into());
    }
    if !PRIORITIES.contains(&priority) {
        return Err("priority is urgent, high, normal or low".into());
    }
    runner.run(&argv(&[CLI, "bump", slug, priority]))
}

/// The modes `agent-queue add` takes from the human's Add: a session's task, a plan, or a `job`
/// (an agentctl runner with no model, `Add::run`).
pub const MODES: [&str; 3] = ["oneshot", "plan", "job"];

/// A task to queue from the human (agent-web's Add and both Homes' "Queue a fix"): an empty
/// mode or priority is a high oneshot.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Add {
    pub project: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub priority: String,
    #[serde(default)]
    pub tags: String,
    /// What a `job` item runs, as `agent-queue add --run` takes it: an agentctl runner and its
    /// arguments. Empty for any other mode, and refused there.
    #[serde(default)]
    pub run: String,
    /// The task's words. A `job` item may leave it empty: agent-queue titles it from its `run`.
    #[serde(default)]
    pub task: String,
}

/// A job's `run`: words of the characters a runner name, a version, a tag, a sha or a player
/// has (the runner checks its own grammar when it starts), the first a runner name.
fn is_run(s: &str) -> bool {
    let mut words = s.split_whitespace();
    words.next().is_some_and(is_slug)
        && s.split_whitespace().all(|w| {
            !w.starts_with('-')
                && w.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
}

/// Tags are free words plus `at:HH:MM`; agent-queue checks the time, this only keeps them words.
fn is_tags(s: &str) -> bool {
    s.split([' ', ',']).filter(|t| !t.is_empty()).all(|t| {
        !t.starts_with('-')
            && t.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'))
    })
}

/// The argv for `agent-queue add`, or why the task is refused. The task goes after `--`, so
/// nothing in it reaches agent-queue as an option.
pub fn add_argv(a: &Add) -> Result<Vec<String>, &'static str> {
    let mode = if a.mode.is_empty() {
        "oneshot"
    } else {
        &a.mode
    };
    let priority = if a.priority.is_empty() {
        "high"
    } else {
        &a.priority
    };
    if !is_slug(&a.project) {
        return Err("pick a project");
    }
    if !MODES.contains(&mode) {
        return Err("mode is oneshot, plan or job");
    }
    let job = mode == "job";
    if job == a.run.trim().is_empty() {
        return Err(if job {
            "a job needs its run"
        } else {
            "only a job has a run"
        });
    }
    if job && !is_run(&a.run) {
        return Err("a job's run is a runner and its arguments, as words");
    }
    if !PRIORITIES.contains(&priority) {
        return Err("priority is urgent, high, normal or low");
    }
    if !is_tags(&a.tags) {
        return Err("tags are words, or at:HH:MM");
    }
    let task = a.task.trim();
    if task.is_empty() && !job {
        return Err("type the task");
    }
    let mut args = argv(&[CLI, "add", "--from", "human", "--project", &a.project]);
    args.extend(["--mode", mode, "--priority", priority].map(String::from));
    if job {
        args.extend([
            "--run".into(),
            a.run.split_whitespace().collect::<Vec<_>>().join(" "),
        ]);
    }
    if !a.tags.trim().is_empty() {
        args.extend(["--tags".into(), a.tags.trim().into()]);
    }
    if !task.is_empty() {
        args.extend(["--".into(), task.into()]);
    }
    Ok(args)
}

/// `agent-queue add`: what it printed (the new slug), or why it was refused.
pub fn add(runner: &dyn Runner, a: &Add) -> Result<String, String> {
    runner.run(&add_argv(a)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Serves canned output per verb and records every argv.
    #[derive(Default)]
    struct Fake {
        list: Option<&'static str>,
        stats: Option<&'static str>,
        calls: RefCell<Vec<String>>,
    }

    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.calls.borrow_mut().push(argv.join(" "));
            let out = match argv.get(1).map(String::as_str) {
                Some("list") => self.list,
                Some("stats") => self.stats,
                _ => Some(""),
            };
            out.map(String::from)
                .ok_or_else(|| "agent-queue: no".into())
        }
    }

    const LIST: &str = concat!(
        r#"{"slug":"w","project":"game","mode":"plan","priority":"high","from":"human","agent":"claude","queued":"2026-11-03T10:00:00Z","session":"lab:game-agent-2","state":"waiting","file":"/q/waiting/w.md","task":"Pick a side\nthen more"}"#,
        "\n",
        "not json\n",
        r#"{"slug":"q","project":"dotfiles","mode":"oneshot","priority":"high","tags":"night at:02:30","after":"w","queued":"2026-11-03T11:00:00Z","state":"queued","task":"later","hold":"after w"}"#,
        "\n",
        r#"{"slug":"nostate","task":"x"}"#,
        "\n",
        r#"{"slug":"d","project":"game","priority":"low","state":"done","status":"cancelled","finished":"2026-11-03T12:00:00Z","pr":"812","task":"t"}"#,
        "\n",
    );

    fn add_of(project: &str, mode: &str, priority: &str, tags: &str, task: &str) -> Add {
        Add {
            project: project.into(),
            mode: mode.into(),
            priority: priority.into(),
            tags: tags.into(),
            task: task.into(),
            ..Add::default()
        }
    }

    /// A `list --state all --since 2026-11-16` made of every kind: active items, done ones on
    /// three days, and one done item with no `file`.
    const SNAPSHOT: &str = concat!(
        r#"{"slug":"r","state":"running","file":"/q/running/r.md"}"#,
        "\n",
        r#"{"slug":"q","state":"queued","file":"/q/queued/q.md"}"#,
        "\n",
        r#"{"slug":"d22","state":"done","file":"/q/done/2026-11-22/a-d22.md"}"#,
        "\n",
        r#"{"slug":"d21","state":"done","file":"/q/done/2026-11-21/a-d21.md"}"#,
        "\n",
        r#"{"slug":"d16","state":"done","file":"/q/done/2026-11-16/a-d16.md"}"#,
        "\n",
        r#"{"slug":"nofile","state":"done","finished":"2026-11-22T01:02:03Z"}"#,
    );

    fn slugs(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.slug.as_str()).collect()
    }

    #[test]
    fn a_done_item_is_dated_by_its_done_directory() {
        let items = parse(SNAPSHOT);
        let days: Vec<_> = items.iter().map(done_day).collect();
        assert_eq!(
            days,
            [
                None,
                None,
                Some("2026-11-22"),
                Some("2026-11-21"),
                Some("2026-11-16"),
                None
            ]
        );
        let under_done =
            parse(r#"{"slug":"x","state":"done","file":"/srv/done/q/done/2026-11-22/x.md"}"#);
        assert_eq!(
            done_day(&under_done[0]),
            Some("2026-11-22"),
            "a queue root under a done dir"
        );
    }

    #[test]
    fn one_since_read_serves_today_the_tab_and_the_active_items() {
        let items = parse(SNAPSHOT);
        // `list --state all`: every active item and today's done ones.
        assert_eq!(slugs(&done_since(&items, "2026-11-22")), ["r", "q", "d22"]);
        // The tab's week.
        assert_eq!(
            slugs(&done_since(&items, "2026-11-16")),
            ["r", "q", "d22", "d21", "d16"]
        );
        // `list --state active`.
        assert_eq!(slugs(&active(&items)), ["r", "q"]);
    }

    #[test]
    fn add_defaults_to_a_high_oneshot_from_the_human_with_the_task_after_dashes() {
        let args = add_argv(&add_of("dotfiles", "", "", "", " --slug x\n")).unwrap();
        assert_eq!(
            args.join(" "),
            "agent-queue add --from human --project dotfiles --mode oneshot --priority high -- --slug x"
        );
        let args = add_argv(&add_of("dotfiles", "plan", "high", "night at:02:30", "x")).unwrap();
        assert_eq!(
            args[args.len() - 4..],
            ["--tags", "night at:02:30", "--", "x"]
        );
        let fake = Fake::default();
        add(&fake, &add_of("dotfiles", "", "", "", "do it")).unwrap();
        assert!(fake.calls.borrow()[0].ends_with("-- do it"));
    }

    #[test]
    fn a_job_add_carries_its_run_and_needs_no_task() {
        let job = |run: &str, task: &str| Add {
            project: "unity-core-playground".into(),
            mode: "job".into(),
            priority: "normal".into(),
            tags: "night".into(),
            run: run.into(),
            task: task.into(),
        };
        let args = add_argv(&job("game-build  cut 0.5.6 abc1234", "")).unwrap();
        assert_eq!(
            args.join(" "),
            "agent-queue add --from human --project unity-core-playground --mode job --priority normal --run game-build cut 0.5.6 abc1234 --tags night"
        );
        assert_eq!(
            args[args.iter().position(|a| a == "--run").unwrap() + 1],
            "game-build cut 0.5.6 abc1234"
        );
        assert!(add_argv(&job("game-build cut 0.5.6", "a note"))
            .unwrap()
            .ends_with(&["--".into(), "a note".into()]));
        assert!(add_argv(&job("", "")).is_err(), "a job with no run");
        assert!(add_argv(&job("--x", "")).is_err(), "the runner is a name");
        assert!(add_argv(&job("game-build cut 0.5.6; rm", "")).is_err());
        assert!(add_argv(&job("game-build --untested", "")).is_err());
        let mut task = add_of("dotfiles", "oneshot", "", "", "x");
        task.run = "game-build cut 0.5.6".into();
        assert!(add_argv(&task).is_err(), "a run is only a job's");
    }

    #[test]
    fn a_slug_is_one_word() {
        assert!(is_slug("20261103-fix-the-menu"));
        assert!(!is_slug("-rf"));
        assert!(!is_slug("a b"));
        assert!(!is_slug("../x"));
        assert!(!is_slug(""));
    }

    #[test]
    fn add_refuses_what_would_reach_argv_as_an_option() {
        assert!(add_argv(&add_of("--slug", "", "", "", "x")).is_err());
        assert!(add_argv(&add_of("", "", "", "", "x")).is_err());
        assert!(add_argv(&add_of("dotfiles", "wave", "", "", "x")).is_err());
        assert!(add_argv(&add_of("dotfiles", "", "now", "", "x")).is_err());
        assert!(add_argv(&add_of("dotfiles", "", "", "--after x", "x")).is_err());
        assert!(add_argv(&add_of("dotfiles", "", "", "a;b", "x")).is_err());
        assert!(add_argv(&add_of("dotfiles", "", "", "", "  \n")).is_err());
        let fake = Fake::default();
        assert!(add(&fake, &add_of("", "", "", "", "x")).is_err());
        assert!(
            fake.calls.borrow().is_empty(),
            "a refused task runs nothing"
        );
    }

    #[test]
    fn list_types_each_item_and_skips_a_line_that_is_not_one() {
        let fake = Fake {
            list: Some(LIST),
            ..Fake::default()
        };
        let items = list(&fake, "all").unwrap();
        assert_eq!(
            fake.calls.borrow()[0],
            "agent-queue list --json --points --state all"
        );
        let slugs: Vec<&str> = items.iter().map(|i| i.slug.as_str()).collect();
        assert_eq!(slugs, ["w", "q", "d"], "no state is not an item");
        let (w, q, d) = (&items[0], &items[1], &items[2]);
        assert_eq!(w.state, State::Waiting);
        assert_eq!(w.session.as_deref(), Some("lab:game-agent-2"));
        assert_eq!(w.title(), "Pick a side");
        assert_eq!(q.tag_list().collect::<Vec<_>>(), ["night", "at:02:30"]);
        assert_eq!(
            q.extra["hold"], "after w",
            "an old hold line is kept, unread"
        );
        assert_eq!(d.status.as_deref(), Some("cancelled"));
        assert_eq!(d.pr.as_deref(), Some("812"));
    }

    #[test]
    fn an_item_links_its_session_project_row_and_each_prs_page_and_ci_runs() {
        let i = Item {
            slug: "ops-center-p6".into(),
            project: "dotfiles".into(),
            row: Some("agent-runtime:ar-1726".into()),
            session: Some("lab:dotfiles-agent-21".into()),
            pr: Some("Kblack0610/.dotfiles#1930 https://github.com/o/r/pull/7 812".into()),
            ..Item::default()
        };
        let got: Vec<(&str, String, String)> = i
            .links()
            .into_iter()
            .map(|l| (l.what, l.text, l.link.href()))
            .collect();
        let want = |w, t: &str, h: &str| (w, t.to_string(), h.to_string());
        assert_eq!(
            got,
            [
                want(
                    "session",
                    "lab:dotfiles-agent-21",
                    "#sessions/sessions/ops-center-p6"
                ),
                want("project", "dotfiles", "#projects/dotfiles"),
                want("row", "ar-1726", "#projects/all?q=id:=ar-1726"),
                want(
                    "pr",
                    ".dotfiles#1930",
                    "https://github.com/Kblack0610/.dotfiles/pull/1930"
                ),
                want(
                    "ci",
                    "CI runs of kblack0610/.dotfiles#1930",
                    "#infra/runs?bq=pr:=kblack0610%2F.dotfiles%231930"
                ),
                want("pr", "#7", "https://github.com/o/r/pull/7"),
                want("ci", "CI runs of o/r#7", "#infra/runs?bq=pr:=o%2Fr%237"),
            ],
            "a bare 812 names no repo: no page, no runs"
        );
        let row = QueueRow {
            item: &i,
            timing: Timing::default(),
            start: None,
            session: Seen::NotRead,
            stuck: None,
        };
        use crate::table::Row;
        assert_eq!(
            row.link("project"),
            Some(Link::to(Kind::Project, "dotfiles"))
        );
        assert_eq!(
            row.link("pr"),
            None,
            "queue.js draws the PR cell from the item"
        );
        assert!(Item::default().links().is_empty());
    }

    #[test]
    fn the_harness_is_the_items_agent_else_claude_with_its_model_alias() {
        let item = |kv: &[(&str, &str)]| Item {
            model: kv
                .iter()
                .find(|(k, _)| *k == "model")
                .map(|(_, v)| v.to_string()),
            extra: kv
                .iter()
                .filter(|(k, _)| *k != "model")
                .map(|(k, v)| (k.to_string(), Value::from(*v)))
                .collect(),
            ..Item::default()
        };
        assert_eq!(
            item(&[]).harness(),
            "claude",
            "an item naming no agent ran claude"
        );
        assert_eq!(item(&[("agent", " ")]).harness_label(), "claude");
        assert_eq!(
            item(&[("agent", "codex"), ("model", "sol")]).harness_label(),
            "codex sol"
        );
        let lazer = item(&[("agent", "claude-lazer"), ("model", "")]);
        assert_eq!(
            (lazer.harness(), lazer.harness_label().as_str()),
            ("claude-lazer", "claude-lazer"),
            "an empty model adds nothing"
        );
    }

    #[test]
    fn a_title_is_the_header_or_the_tasks_first_sentence_with_paths_as_names() {
        let item = |title: &str, task: &str| Item {
            title: title.into(),
            task: task.into(),
            ..Item::default()
        };
        assert_eq!(item("Fix the page", "long task").title(), "Fix the page");
        assert_eq!(
            item(
                "",
                "\nDodginBalls epic, P4 (game: verified join). The plan is /a/b.md: read it."
            )
            .title(),
            "DodginBalls epic, P4 (game: verified join)"
        );
        assert_eq!(
            item(
                "",
                "Phase 4 of the plan /home/k/.agent/plans/x/rewards-admin.md: Game. Read it"
            )
            .title(),
            "Phase 4 of the plan rewards-admin: Game"
        );
        assert_eq!(item("", "is ~/x/y.sh ok? yes").title(), "is y ok?");
        let long = item(&"word ".repeat(40), "").title();
        assert!(
            long.ends_with("word...") && long.chars().count() <= TITLE_MAX + 3,
            "{long}"
        );
        let parsed = parse(r#"{"slug":"s","state":"queued","title":"From the header","task":"x"}"#);
        assert_eq!(parsed[0].title, "From the header");
    }

    #[test]
    fn a_parsed_plan_items_title_is_capped_and_an_untitled_one_uses_its_task() {
        let dir = std::env::temp_dir().join(format!("queue-plan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plan = dir.join("snuggly-bachman.md");
        std::fs::write(&plan, "# Systems you can see, every task\n").unwrap();
        // worklog's plan test covers the shapes; these are the cap and the untitled item.
        let bare = serde_json::json!({"slug": "p6", "state": "queued", "phases": "6",
            "plan": plan.to_str().unwrap(), "task": "Sixth thing. Read the plan."});
        let bare = parse(&bare.to_string()).remove(0);
        assert_eq!(
            (bare.title(), bare.plan_label.as_deref()),
            ("Sixth thing".into(), Some("Systems you can see P6")),
            "an item with no title header is titled by its task, its plan and phase beside it"
        );
        let long = serde_json::json!({"slug": "p5", "state": "queued", "phases": "5",
            "plan": plan.to_str().unwrap(), "title": "word ".repeat(40)});
        let long = parse(&long.to_string()).remove(0);
        assert_eq!(long.plan_label.as_deref(), Some("Systems you can see P5"));
        let long = long.title();
        assert!(
            long.starts_with("word") && long.chars().count() <= TITLE_MAX + 3,
            "a plan title is capped like any other, its label not in it: {long}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn list_since_passes_a_date_and_refuses_anything_else() {
        let fake = Fake {
            list: Some(LIST),
            ..Fake::default()
        };
        assert_eq!(list_since(&fake, "all", "2026-10-30").unwrap().len(), 3);
        assert_eq!(
            fake.calls.borrow()[0],
            "agent-queue list --json --points --state all --since 2026-10-30"
        );
        assert!(list_since(&fake, "all", "--state").is_err());
        assert_eq!(days_ago(0).len(), 10);
    }

    #[test]
    fn an_item_hands_on_every_key_agent_queue_printed() {
        let items = parse(LIST);
        let back = serde_json::to_value(&items[0]).unwrap();
        let mut orig: Value = serde_json::from_str(LIST.lines().next().unwrap()).unwrap();
        orig["title"] = "Pick a side".into();
        assert_eq!(
            back, orig,
            "agent and file ride in extra; parse adds the title"
        );
        let q = serde_json::to_value(&items[1]).unwrap();
        assert_eq!(
            q["tags"], "night at:02:30",
            "tags stay one string for the page"
        );
        assert!(
            q.get("session").is_none(),
            "an absent key is not written as null"
        );
    }

    #[test]
    fn read_keeps_what_it_could_and_says_what_it_could_not() {
        let fake = Fake {
            list: Some(LIST),
            stats: Some(
                r#"{"since":"2026-10-27","active":{"queued":1},"done":{"ok":3},"wait_minutes_median":12,"wait_minutes_p90":130,"started_at_once":4,"run_minutes_median":null,"to_pr_minutes_median":95,"sitting":{"queued":3,"runnable":1,"held":2,"held_by":{"after":1,"pr":1},"runnable_age_minutes_median":200,"oldest_runnable":[{"slug":"q1","project":"game","minutes":200}]},"added_per_day":{"2026-11-03":4},"per_day":{"2026-11-03":3},"by_project":{"game":{"done":3,"ok":3,"failed":0,"cancelled":0,"prs":2,"wait_minutes_median":12,"to_pr_minutes_median":95}},"by_source":{},"done_by_tag":{}}"#,
            ),
            ..Fake::default()
        };
        let q = Queue::read(&fake);
        assert!(q.errors.is_empty(), "{:?}", q.errors);
        assert_eq!(q.count(State::Queued), 1);
        let s = q.stats.unwrap();
        assert_eq!(s.to_pr_minutes_median, Some(95));
        assert_eq!(s.run_minutes_median, None);
        assert_eq!(s.by_project["game"].prs, 2);
        assert_eq!(
            s.line(),
            "3 done since 2026-10-27, wait median 12m, to PR median 1h35m"
        );

        let q = Queue::read(&Fake::default());
        assert!(q.items.is_empty() && q.stats.is_none());
        assert_eq!(q.errors.len(), 2, "{:?}", q.errors);
    }

    #[test]
    fn cancel_and_bump_are_agent_queue_argv_and_refuse_an_option() {
        let fake = Fake::default();
        cancel(&fake, "w").unwrap();
        bump(&fake, "q", "urgent").unwrap();
        assert!(cancel(&fake, "--all").is_err());
        assert!(cancel(&fake, "a b").is_err());
        assert!(bump(&fake, "q", "now").is_err());
        assert_eq!(
            *fake.calls.borrow(),
            ["agent-queue cancel w", "agent-queue bump q urgent"]
        );
    }

    const SUGGEST: &str = concat!(
        r##"{"profile":"bnb","project":"shape-city","stage":"beta","lane":"agent","key":"bar-17","text":"- [ ] fix the jump arc #high #size/s <!-- id:bar-17 -->","repo":"/r","prio":1,"priority":"high","tier":2,"line":"f508","worker":"requested","wrank":0,"due":0,"due_in":0,"age":5,"why":"due today, #high, beta","auto":true,"area":"","verdict":"dispatch","held":false}"##,
        "\n",
        "not json\n",
        r##"{"profile":"personal","project":"trader","stage":"alpha","lane":"human","key":"backtest report","text":"- [ ] backtest report","why":"#high, alpha, 9d old","auto":false,"verdict":"unjudged","held":true,"area":"unity"}"##,
        "\n",
    );

    #[test]
    fn a_promote_that_keeps_the_mtime_is_a_new_snapshot() {
        let dir = std::env::temp_dir().join(format!("hc-cands-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("candidates.jsonl");
        std::fs::write(&f, "a\n").unwrap();
        let before = snapshot_key(&f).unwrap();
        let t = dir.join("candidates.jsonl.1");
        std::fs::write(&t, "").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&t)
            .unwrap()
            .set_modified(before.0)
            .unwrap();
        std::fs::rename(&t, &f).unwrap();
        let after = snapshot_key(&f).unwrap();
        assert_eq!(after.0, before.0, "touch -r kept the pass's mtime");
        assert_ne!(after, before, "the rename is still a new key");
        assert_eq!(snapshot_key(&dir.join("none")), None);
        std::fs::remove_file(&f).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn candidates_type_the_snapshot_lines_in_rank_order() {
        let dir = std::env::temp_dir().join(format!("hub-cands-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("candidates.jsonl");
        let e = candidates(&f).unwrap_err();
        assert!(e.contains("next dispatch pass"), "no file yet: {e}");
        std::fs::write(&f, SUGGEST).unwrap();
        let c = candidates(&f).unwrap();
        let now = chrono::Local::now();
        assert_eq!(
            c.as_of(now).len(),
            5,
            "stamped HH:MM today: {}",
            c.as_of(now)
        );
        let day = now + chrono::Duration::days(1);
        assert!(
            c.as_of(day).contains(' '),
            "worded when served, so a kept parse names the day once it is old: {}",
            c.as_of(day)
        );
        assert_eq!((c.rows.len(), c.auto, c.more()), (2, 1, 0));
        let c = c.rows;
        assert_eq!((c[0].rank, c[1].rank), (1, 2), "a bad line takes no rank");
        let keys: Vec<&str> = c.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, ["bar-17", "backtest report"], "a bad line is skipped");
        assert!(c[1].lane == "human");
        assert_eq!(c[0].title(), "fix the jump arc");
        assert_eq!(c[1].title(), "backtest report");
        assert_eq!(c[0].start_label(), "auto dispatch");
        assert_eq!(c[1].start_label(), "man held", "unjudged is not shown");
        std::fs::write(&f, "").unwrap();
        let c = candidates(&f).unwrap();
        assert!(c.rows.is_empty(), "an empty snapshot is no rows");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn as_of_names_the_day_once_it_is_not_today() {
        use chrono::TimeZone;
        let at = |d, h| {
            chrono::Local
                .with_ymd_and_hms(2026, 11, d, h, 7, 0)
                .unwrap()
        };
        assert_eq!(as_of(at(9, 8), at(9, 9)), "08:07");
        assert_eq!(as_of(at(8, 23), at(9, 9)), "Nov 8 23:07");
    }

    #[test]
    fn candidates_count_each_blocked_reason_over_every_row() {
        let row = |key: &str, prio: u8, blocked: &str, active: bool, project: &str| {
            let b: Vec<&str> = blocked.split('|').filter(|s| !s.is_empty()).collect();
            serde_json::json!({"key": key, "project": project, "prio": prio, "blocked": b,
                "active": active, "why": "alpha"})
            .to_string()
        };
        let mut lines: Vec<String> = (0..CANDIDATES_SHOWN)
            .map(|i| row(&format!("top-{i}"), 2, "", false, "game"))
            .collect();
        lines.push(row("skip-a", 2, "judge: skip, too vague", false, "game"));
        lines.push(row(
            "skip-b",
            0,
            "judge: skip, a dupe|size/l: too big for a pick",
            false,
            "game",
        ));
        lines.push(row(
            "gap",
            2,
            "night only: no day worker covers ar",
            true,
            "ar",
        ));
        lines.push(row(
            "gap-old",
            2,
            "no worker covers trader",
            false,
            "trader",
        ));
        lines.push(row("taken", 0, "", false, "game"));
        let c = parse_candidates(&lines.join("\n"));
        assert_eq!(
            (c.rows.len(), c.shown().len(), c.more()),
            (CANDIDATES_SHOWN + 5, CANDIDATES_SHOWN, 5),
            "every row is kept; the TUI lists the first"
        );
        assert_eq!(
            c.reasons()[0],
            ("judge: skip".to_string(), 2),
            "a judge's reason is one chip"
        );
        assert_eq!(c.reasons().len(), 4);
        let mut facet: Vec<(String, usize)> = crate::table::View::default()
            .facets(&c.rows)
            .into_iter()
            .filter(|f| f.key == "blocked")
            .flat_map(|f| f.values)
            .map(|v| (v.value, v.n))
            .collect();
        facet.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        assert_eq!(
            c.reasons(),
            facet,
            "the TUI's chips count what the blocked facet counts"
        );
        assert_eq!(
            c.urgent_blocked, 1,
            "an urgent row a worker takes is not counted"
        );
        assert_eq!(
            c.uncovered,
            ["ar"],
            "a gap with no commit in a day is not a gap in cover"
        );
        assert_eq!(
            c.rows[CANDIDATES_SHOWN + 1].why_line(),
            "alpha; blocked: judge: skip, a dupe; size/l: too big for a pick"
        );
        assert_eq!(c.rows[0].why_line(), "alpha");
    }

    #[test]
    fn the_candidates_table_searches_every_row_and_facets_each_reason() {
        use crate::table::View;
        let mut lines: Vec<String> = (0..3 * CANDIDATES_SHOWN)
            .map(|i| format!(r#"{{"key":"k-{i}","project":"game","text":"- [ ] row {i}"}}"#))
            .collect();
        lines.push(
            r#"{"key":"deep","project":"trader","text":"- [ ] the far one","why":"alpha","blocked":["judge: skip, a dupe","size/l: too big"]}"#
                .into(),
        );
        let c = parse_candidates(&lines.join("\n"));
        let keys = |q: &str, s: &str| -> Vec<String> {
            View::new::<Candidate>(q, s, "", "")
                .apply(&c.rows)
                .iter()
                .map(|r| r.key.clone())
                .collect()
        };
        assert_eq!(
            keys("far", ""),
            ["deep"],
            "a word finds a row past the first page"
        );
        assert_eq!(
            keys("dupe", ""),
            ["deep"],
            "the search reads each reason in full"
        );
        assert_eq!(keys("project:trader", ""), ["deep"]);
        assert_eq!(keys("", "blocked"), ["deep"]);
        assert_eq!(keys("", "clear").len(), 3 * CANDIDATES_SHOWN);
        assert_eq!(
            keys(r#"blocked:"size/l: too big""#, ""),
            ["deep"],
            "a row is under each of its reasons"
        );
        assert_eq!(keys(r#"blocked:"judge: skip""#, ""), ["deep"]);
        assert!(keys("-project:game", "clear").is_empty(), "the control");
        let (_, s) = View::new::<Candidate>("", "", "", "").summary(&c.rows);
        let reasons = s.facets.iter().find(|f| f.key == "blocked").unwrap();
        let values: Vec<(&str, usize)> = reasons
            .values
            .iter()
            .map(|v| (v.value.as_str(), v.n))
            .collect();
        assert_eq!(values, [("judge: skip", 1), ("size/l: too big", 1)]);
        assert_eq!(
            s.states.iter().map(|c| (c.name, c.n)).collect::<Vec<_>>(),
            [("all", 91), ("clear", 90), ("blocked", 1)]
        );
        assert_eq!(s.links[90]["project"], "#projects/trader");
    }

    #[test]
    fn candidates_count_every_row_and_list_the_first_shown() {
        let line = r#"{"key":"k","auto":true,"blocked":["tier 3: past the ceiling"]}"#;
        let c = parse_candidates(&vec![line; CANDIDATES_SHOWN + 8].join("\n"));
        assert_eq!(
            (c.rows.len(), c.auto, c.shown().len()),
            (38, 38, CANDIDATES_SHOWN)
        );
        assert_eq!(c.more(), 8);
        assert_eq!(
            c.reasons(),
            [("tier 3: past the ceiling".to_string(), CANDIDATES_SHOWN + 8)]
        );
        assert_eq!(c.urgent_blocked, 0, "a row with no prio is not urgent");
    }

    #[test]
    fn a_candidate_starts_through_the_boards_start() {
        let c = parse_candidates(SUGGEST).rows;
        assert_eq!(
            crate::tasks::argv(&c[0].start()).unwrap(),
            [
                "fleet-dispatch",
                "promote",
                "--project",
                "shape-city",
                "--profile",
                "bnb",
                "--agent",
                "--raw",
                "- [ ] fix the jump arc #high #size/s <!-- id:bar-17 -->"
            ]
        );
        // NEGATIVE CONTROL: a human-lane row is promoted without --agent.
        let human = crate::tasks::argv(&c[1].start()).unwrap();
        assert!(!human.contains(&"--agent".to_string()), "{human:?}");
        assert_eq!(
            human.last().map(String::as_str),
            Some("- [ ] backtest report")
        );
    }

    #[test]
    fn a_done_item_shows_its_pr_its_cost_and_whether_anything_proves_it() {
        let item = |j: &str| parse(j).remove(0);
        let landed = item(
            r#"{"slug":"a","state":"done","status":"ok","outcome":"landed","pr":"Kblack0610/.dotfiles#1225","merged":"abc","cost_usd":"6.1","task":"t"}"#,
        );
        assert_eq!(
            landed.pr_link(),
            Some((
                ".dotfiles#1225".into(),
                Some("https://github.com/Kblack0610/.dotfiles/pull/1225".into())
            ))
        );
        assert!(landed.merged() && landed.landed() && !landed.unproven());
        assert_eq!(landed.cost(), Some(6.1));
        // An older item carries a bare number: a label, no link, and no merge recorded.
        let bare = item(
            r#"{"slug":"b","state":"done","status":"ok","outcome":"landed","pr":"1796","task":"t"}"#,
        );
        assert_eq!(bare.pr_link(), Some(("#1796".into(), None)));
        // One PR per repo: the first one's label and page, and how many more.
        let many = Item {
            pr: Some("kblack0610/home-config#875 Kblack0610/.dotfiles-private#844, o/r#7".into()),
            ..Default::default()
        };
        assert_eq!(
            many.pr_link(),
            Some((
                "home-config#875 +2".into(),
                Some("https://github.com/kblack0610/home-config/pull/875".into())
            ))
        );
        // A ref written twice is one PR, not a second.
        let twice = Item {
            pr: Some("o/r#7, o/r#7 o/r#7".into()),
            ..Default::default()
        };
        assert_eq!(
            twice.pr_link(),
            Some(("r#7".into(), Some("https://github.com/o/r/pull/7".into())))
        );
        assert!(!bare.merged() && !bare.unproven());
        assert_eq!(bare.pr_words().unwrap(), "PR #1796 merge not recorded");
        assert_eq!(landed.pr_words().unwrap(), "PR .dotfiles#1225 merged");
        // Nothing odd reaches a link: no number is a bare label, a slash is trimmed.
        let odd = |pr: &str| {
            item(&format!(
                r#"{{"slug":"x","state":"done","pr":"{pr}","task":"t"}}"#
            ))
            .pr_link()
        };
        assert_eq!(odd("o/r#"), Some(("#o/r#".into(), None)));
        assert_eq!(
            odd("https://h/o/r/pull/7/"),
            Some(("#7".into(), Some("https://h/o/r/pull/7/".into())))
        );
        assert_eq!(
            odd("javascript:alert(1)"),
            Some(("#javascript:alert(1)".into(), None))
        );
        // Outcome no-pr with no report is flagged; a report, an unrated close (a canary, a check
        // that cleared) or a failure is not.
        let flagged =
            item(r#"{"slug":"c","state":"done","status":"ok","outcome":"no-pr","task":"t"}"#);
        assert!(flagged.unproven());
        let reported = item(
            r#"{"slug":"c","state":"done","status":"ok","outcome":"no-pr","report":"https://x/y","task":"t"}"#,
        );
        assert!(!reported.unproven());
        let canary = item(
            r#"{"slug":"c","state":"done","status":"ok","outcome":"unrated","from":"canary","task":"t"}"#,
        );
        assert!(!canary.unproven());
        assert!(!item(
            r#"{"slug":"d","state":"done","status":"failed","outcome":"failed","task":"t"}"#
        )
        .unproven());
        assert!(!item(r#"{"slug":"e","state":"running","task":"t"}"#).unproven());
    }

    #[test]
    fn the_board_row_is_the_items_row_else_the_row_it_was_promoted_from() {
        let mut i = Item {
            from: Some("board:trader:tr-9".into()),
            ..Default::default()
        };
        assert_eq!(i.board_row(), Some(("trader", "tr-9")));
        i.row = Some("agent-runtime:ar-1".into());
        assert_eq!(i.board_row(), Some(("agent-runtime", "ar-1")));
        // An empty row falls back; a promotion from anything but a board row is no row.
        i.row = Some(String::new());
        i.from = Some("ask:abc".into());
        assert_eq!(i.board_row(), None);
        i.from = Some("board:tr-9".into());
        assert_eq!(i.board_row(), None, "a row names its project");
    }

    #[test]
    fn a_cost_of_zero_or_none_is_unknown_and_a_gateway_cost_wins() {
        let item = |j: &str| parse(j).remove(0);
        assert_eq!(
            item(r#"{"slug":"a","state":"done","cost_usd":"0","task":"t"}"#).cost(),
            None
        );
        assert_eq!(
            item(r#"{"slug":"a","state":"done","task":"t"}"#).cost(),
            None
        );
        assert_eq!(
            item(r#"{"slug":"a","state":"done","cost_usd":"junk","task":"t"}"#).cost(),
            None
        );
        assert_eq!(
            item(r#"{"slug":"a","state":"done","cost_usd":2.5,"task":"t"}"#).cost(),
            Some(2.5)
        );
        assert_eq!(
            item(r#"{"slug":"a","state":"done","cost_usd":"2.5","gateway_cost_usd":"9.1","task":"t"}"#).cost(),
            Some(9.1)
        );
    }

    #[test]
    fn a_day_totals_what_finished_what_failed_and_what_is_priced() {
        let items = parse(concat!(
            r#"{"slug":"a","state":"done","status":"ok","cost_usd":"6.10","task":"t"}"#,
            "\n",
            r#"{"slug":"b","state":"done","status":"failed","cost_usd":"3.02","task":"t"}"#,
            "\n",
            r#"{"slug":"c","state":"done","status":"ok","cost_usd":"0","task":"t"}"#,
            "\n",
        ));
        let t = DayTotal::of(&items);
        assert_eq!((t.done, t.failed, t.unpriced), (3, 1, 1));
        assert!((t.cost - 9.12).abs() < 1e-9);
        assert_eq!(t.line(), "3 done, 1 failed, $9.12, 1 unpriced");
        assert_eq!(
            DayTotal::of(&items[..0]).line(),
            "0 done",
            "no cost is never $0"
        );
    }

    #[test]
    fn done_days_total_each_local_day_by_when_the_item_finished() {
        let items = parse(concat!(
            r#"{"slug":"a","state":"done","status":"ok","cost_usd":"1","finished":"2026-11-06T12:00:00Z","task":"t"}"#,
            "\n",
            r#"{"slug":"b","state":"done","status":"failed","cost_usd":"2","finished":"2026-11-06T12:30:00Z","task":"t"}"#,
            "\n",
            r#"{"slug":"c","state":"done","status":"ok","cost_usd":"4","finished":"2026-11-04T12:00:00Z","task":"t"}"#,
            "\n",
            r#"{"slug":"d","state":"done","status":"ok","cost_usd":"8","task":"t"}"#,
            "\n",
            r#"{"slug":"e","state":"running","cost_usd":"16","task":"t"}"#,
            "\n",
        ));
        let days = done_days(&items);
        assert_eq!(
            days.len(),
            2,
            "no finished stamp, no day; a running item is no day's"
        );
        let d = &days[&day_of("2026-11-06T12:00:00Z").unwrap()];
        assert_eq!((d.done, d.failed, d.cost), (2, 1, 3.0));
        assert_eq!(day_of("not a time"), None);
        assert_eq!(day_label(&days_ago(0)), "Today");
        assert_eq!(day_label(&days_ago(1)), "Yesterday");
        assert_eq!(day_label("2026-11-04"), "Wed 4 Nov");
    }

    #[test]
    fn bump_steps_along_the_scale_and_stops_at_its_ends() {
        let mut i = Item {
            priority: "high".into(),
            ..Item::default()
        };
        assert_eq!(i.bumped(true), Some("urgent"));
        assert_eq!(i.bumped(false), Some("normal"));
        i.priority = "normal".into();
        assert_eq!(i.bumped(true), Some("high"));
        assert_eq!(i.bumped(false), Some("low"));
        i.priority = "urgent".into();
        assert_eq!(i.bumped(true), None);
        i.priority = "low".into();
        assert_eq!(i.bumped(false), None);
        // NEGATIVE CONTROL: a word agent-queue does not take (the retired medium) does not step.
        i.priority = "medium".into();
        assert_eq!(i.bumped(true), None);
        i.priority = "asap".into();
        assert_eq!(i.bumped(true), None);
    }
    fn at(s: &str) -> chrono::DateTime<chrono::Utc> {
        stamp(s).unwrap()
    }

    fn timed(json: &str) -> Timing {
        parse(json)[0].timing(at("2026-11-06T12:00:00Z"))
    }

    #[test]
    fn timing_reads_each_stage_from_the_stamps_at_an_injected_now() {
        let none = Timing::default();
        assert_eq!(
            timed(
                r#"{"slug":"r","state":"running","queued":"2026-11-06T09:00:00Z","ready":"2026-11-06T10:00:00Z","started":"2026-11-06T10:30:00Z","task":"t"}"#
            ),
            Timing {
                in_state: Some(90),
                wait: Some(30),
                run: Some(90),
                lead: Some(180)
            },
            "running: wait from ready, not queued; run and lead to now"
        );
        assert_eq!(
            timed(r#"{"slug":"q","state":"queued","queued":"2026-11-06T11:15:00Z","task":"t"}"#),
            Timing {
                in_state: Some(45),
                lead: Some(45),
                ..none
            },
            "queued: no wait or run until it starts"
        );
        assert_eq!(
            timed(
                r#"{"slug":"d","state":"done","queued":"2026-11-06T08:00","started":"2026-11-06T08:20","finished":"2026-11-06T09:00","task":"t"}"#
            ),
            Timing {
                in_state: None,
                wait: Some(20),
                run: Some(40),
                lead: Some(60)
            },
            "done: spans end at finished, the older minute stamps read too"
        );
        assert_eq!(
            timed(
                r#"{"slug":"w","state":"waiting","queued":"2026-11-06T09:00:00Z","started":"2026-11-06T09:10:00Z","waiting":"2026-11-06T11:00:00Z","task":"t"}"#
            ),
            Timing {
                in_state: Some(60),
                wait: Some(10),
                run: Some(110),
                lead: Some(180)
            },
            "waiting: its run stops when it went to the human"
        );
        assert_eq!(
            timed(
                r#"{"slug":"p","state":"review","queued":"2026-11-06T09:00:00Z","started":"2026-11-06T09:10:00Z","review":"2026-11-06T11:00:00Z","task":"t"}"#
            ),
            Timing {
                in_state: Some(60),
                wait: Some(10),
                run: Some(110),
                lead: Some(180)
            },
            "review: its run stops when it parked on its PR"
        );
        assert_eq!(
            timed(
                r#"{"slug":"c","state":"done","status":"cancelled","queued":"2026-11-06T09:00:00Z","finished":"2026-11-06T09:05:00Z","task":"t"}"#
            ),
            Timing {
                lead: Some(5),
                ..none
            },
            "a requeued then cancelled item with no started has no wait or run"
        );
        assert_eq!(
            timed(
                r#"{"slug":"s","state":"running","queued":"2026-11-06T12:30:00Z","started":"junk","task":"t"}"#
            ),
            Timing {
                lead: Some(0),
                ..none
            },
            "a stamp after now counts 0, never negative, and a bad one counts nothing"
        );
    }

    #[test]
    fn typed_headers_parse_from_the_ledgers_keys() {
        let i = &parse(
            r#"{"slug":"a","state":"running","type":"feat","area":"hub","account":"k2","model":"sol","size":"m","weight":"heavy","merged":"abc","ready":"2026-11-06T10:00:00Z","work_min":"42","cost_usd":"junk","other":"kept","task":"t"}"#,
        )[0];
        assert_eq!(
            (
                i.kind.as_deref(),
                i.area.as_deref(),
                i.account.as_deref(),
                i.size.as_deref()
            ),
            (Some("feat"), Some("hub"), Some("k2"), Some("m"))
        );
        assert_eq!(
            (i.work_min, i.cost_usd),
            (Some(42.0), None),
            "junk drops the field, not the item"
        );
        assert!(i.merged() && !i.extra.contains_key("type"));
        assert_eq!(i.extra.get("other"), Some(&Value::from("kept")));
        let back = serde_json::to_value(i).unwrap();
        assert_eq!(
            back["type"], "feat",
            "it serializes under the ledger's own key"
        );
    }

    #[test]
    fn points_come_from_the_joined_board_row_and_a_missing_one_is_a_dash_column() {
        let items = parse(
            r#"{"slug":"a","state":"queued","size":"m","points":5,"task":"t"}
{"slug":"b","state":"queued","size":"s","points":null,"task":"t"}
{"slug":"c","state":"queued","task":"t"}"#,
        );
        let q = Queue {
            items,
            ..Queue::default()
        };
        let rows = q.rows(at("2026-11-06T12:00:00Z"));
        let pts = |slug: &str| {
            use crate::table::Row;
            rows.iter()
                .find(|r| r.item.slug == slug)
                .map(|r| r.val("pts").shown())
                .unwrap()
        };
        assert_eq!(pts("a").as_deref(), Some("5"));
        assert_eq!(pts("b"), None);
        assert_eq!(pts("c"), None);
        assert_eq!(serde_json::to_value(&q.items[0]).unwrap()["points"], 5);
    }

    #[test]
    fn stats_reads_recent_and_an_older_agent_queue_without_it() {
        let s: Stats = serde_json::from_str(
            r#"{"since":"2026-10-30","recent":{"added_6h":80,"done_6h":84,"failed_24h":5,"shipped_today":126,"checks_today":125}}"#,
        )
        .unwrap();
        let r = s.recent.unwrap();
        assert_eq!(
            (
                r.added_6h,
                r.done_6h,
                r.failed_24h,
                r.shipped_today,
                r.checks_today
            ),
            (80, 84, 5, 126, 125)
        );
        let old: Stats = serde_json::from_str(r#"{"since":"2026-10-30"}"#).unwrap();
        assert_eq!(old.recent, None);
    }

    fn table() -> Queue {
        Queue {
            items: parse(concat!(
                r#"{"slug":"a","state":"running","project":"dotfiles","type":"fix","size":"s","account":"k1","started":"2026-11-06T11:00:00Z","task":"fix(hub): sort the queue"}"#,
                "\n",
                r#"{"slug":"b","state":"queued","project":"playground","type":"feat","queued":"2026-11-06T09:00:00Z","task":"feat(ci): nightly table"}"#,
                "\n",
                r#"{"slug":"c","state":"done","project":"dotfiles","type":"feat","size":"m","account":"k2","started":"2026-11-06T08:00:00Z","finished":"2026-11-06T10:00:00Z","task":"feat(hub): timing"}"#,
                "\n",
                r#"{"slug":"d","state":"waiting","project":"dotfiles","type":"fix","started":"2026-11-06T10:00:00Z","task":"fix(ask): pick one"}"#,
            )),
            ..Queue::default()
        }
    }

    /// Four running items and two on a PR, each a case of the state cell.
    fn stuck_queue() -> Queue {
        let item = |slug: &str, state: &str, extra: &str| {
            format!(
                r#"{{"slug":"{slug}","state":"{state}","started":"2026-11-06T10:00:00Z","task":"t {slug}"{extra}}}"#
            )
        };
        let items = [
            item("ok", "running", ""),
            item("stuck", "running", ""),
            item("gone", "running", r#","session":"lab:x-agent-1""#),
            item("fresh", "running", "").replace("10:00", "11:55"),
            item(
                "red",
                "review",
                r#","fix_human":"abc","fix_tries":"2 abc","note":"PR #7 red after 2 fix-ci tries""#,
            ),
            item(
                "green",
                "review",
                r#","fix_human":"abc land","pr_owner":"land""#,
            ),
            item(
                "landing",
                "review",
                r#","fix_human":"abc fix","pr_owner":"land""#,
            ),
            item(
                "handed",
                "review",
                r#","fix_human":"abc fix land","pr_owner":"land""#,
            ),
            item("plain", "review", ""),
        ]
        .join("\n");
        let health = |bucket: &str| Health {
            bucket: bucket.into(),
            idle_min: Some(42),
            reason: "PR #7 CI red".into(),
        };
        Queue {
            items: parse(&items),
            sessions: Some(HashMap::from([
                ("ok".to_string(), health("WORKING")),
                ("stuck".to_string(), health("STALLED")),
            ])),
            ..Queue::default()
        }
    }

    #[test]
    fn a_stuck_run_or_pr_leaves_its_state_for_stuck_and_a_finished_item_has_no_section() {
        let q = stuck_queue();
        let rows = q.rows(at("2026-11-06T12:00:00Z"));
        let sec = |slug: &str| {
            rows.iter()
                .find(|r| r.item.slug == slug)
                .unwrap()
                .section()
                .map(Section::id)
        };
        assert_eq!(sec("stuck"), Some("stuck"));
        assert_eq!(sec("gone"), Some("stuck"));
        assert_eq!(sec("red"), Some("stuck"));
        // NEGATIVE CONTROLS: a working run, a plain PR and a run inside the grace stay put.
        assert_eq!(sec("ok"), Some("running"));
        assert_eq!(sec("fresh"), Some("running"));
        assert_eq!(sec("plain"), Some("pr"));
        let done = parse(r#"{"slug":"d","state":"done","task":"t"}"#);
        let q = Queue {
            items: done,
            ..Queue::default()
        };
        assert_eq!(q.rows(chrono::Utc::now())[0].section(), None);
    }

    #[test]
    fn a_section_word_is_its_id_an_old_section_id_or_a_state_chip() {
        for (word, want) in [
            ("needs", Some("needs")),
            ("waiting", Some("needs")),
            ("needs you", Some("needs")),
            ("running", Some("running")),
            ("review", Some("pr")),
            ("On a PR", Some("pr")),
            ("queued", Some("next")),
            ("ready", Some("next")),
            ("stuck", Some("stuck")),
            ("done", None),
            ("table", None),
        ] {
            assert_eq!(Section::of_word(word).map(Section::id), want, "{word}");
        }
    }

    #[test]
    fn the_stats_line_is_one_line_with_the_window_and_the_typical_times() {
        let s = Stats {
            since: "11-16".into(),
            done: BTreeMap::from([("ok".to_string(), 3u64), ("failed".to_string(), 1)]),
            wait_minutes_median: Some(5),
            to_pr_minutes_median: Some(71),
            ..Stats::default()
        };
        let l = s.line();
        assert!(l.starts_with("4 done since 11-16"), "{l}");
        assert!(!l.contains('\n'));
    }

    #[test]
    fn the_state_cell_says_a_run_is_stalled_or_sessionless_and_a_pr_is_handed_back() {
        let q = stuck_queue();
        let rows = q.rows(at("2026-11-06T12:00:00Z"));
        let word = |slug: &str| {
            rows.iter()
                .find(|r| r.item.slug == slug)
                .unwrap()
                .state_word()
        };
        assert_eq!(word("stuck"), "stalled");
        assert_eq!(word("gone"), "no session");
        assert_eq!(word("red"), "PR red, escalated");
        assert_eq!(word("green"), "PR green, escalated");
        assert_eq!(word("handed"), "PR green, escalated");
        // a green head after fix-ci was escalated: its lander is dispatch's own try
        assert_eq!(word("landing"), "on a PR");
        // NEGATIVE CONTROLS: a WORKING session, a run younger than the grace, a plain PR.
        assert_eq!(word("ok"), "running");
        assert_eq!(word("fresh"), "running", "started 5m ago, inside the grace");
        assert_eq!(word("plain"), "on a PR");
        let order: Vec<&str> = rows.iter().map(|r| r.item.slug.as_str()).collect();
        assert_eq!(
            order,
            ["stuck", "gone", "ok", "fresh", "red", "green", "handed", "landing", "plain"],
            "stuck rows first within running and within review"
        );
        let stuck = rows.iter().find(|r| r.item.slug == "stuck").unwrap();
        assert_eq!(
            stuck.state_why().as_deref(),
            Some("STALLED 42m idle: PR #7 CI red")
        );
        let gone = rows.iter().find(|r| r.item.slug == "gone").unwrap();
        assert!(gone.state_why().unwrap().contains("lab:x-agent-1"));
        let red = rows.iter().find(|r| r.item.slug == "red").unwrap();
        assert_eq!(
            red.state_why().as_deref(),
            Some("PR #7 red after 2 fix-ci tries")
        );
        // The running chip still finds every running row, whatever its cell says.
        use crate::table::Row;
        assert_eq!(rows.iter().filter(|r| r.in_state("running")).count(), 4);
    }

    /// Every row of the case table fleet-dispatch's fix_human_escalated reads too
    /// (tests/unit/fleet_dispatch_reap.bats), so dispatch and the hub cannot diverge.
    #[test]
    fn a_fix_human_stamp_quiets_the_owners_it_names_at_its_head_as_dispatch_reads_it() {
        let table = include_str!("../../../../tests/fixtures/fix-human-stamp.tsv");
        let mut n = 0;
        for line in table
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let cols: Vec<&str> = line.split('\t').collect();
            let [stamp, owner, head, want, case] = cols[..] else {
                panic!("five columns: {line}");
            };
            let stamp = if stamp == "-" { "" } else { stamp };
            assert_eq!(
                fix_human_escalated(stamp, owner, Some(head)),
                want == "yes",
                "{stamp:?} {owner} at {head}: {case}"
            );
            // the hub reads the stamp's own head: a row at that head reads the same through stuck_on
            if stamp.split_whitespace().next() == Some(head) || stamp.is_empty() {
                let mut it = Item {
                    state: State::Review,
                    ..Item::default()
                };
                it.extra.insert("fix_human".into(), stamp.into());
                it.extra.insert("pr_owner".into(), owner.into());
                let t = it.timing(at("2026-11-06T12:00:00Z"));
                assert_eq!(
                    stuck_on(&it, Seen::NotRead, &t).is_some(),
                    want == "yes",
                    "stuck_on {stamp:?} {owner}: {case}"
                );
            }
            n += 1;
        }
        assert!(n >= 14, "the fixture lost its rows: {n}");
    }

    #[test]
    fn an_unread_fleet_state_never_says_no_session() {
        let mut q = stuck_queue();
        q.sessions = None;
        let rows = q.rows(at("2026-11-06T12:00:00Z"));
        assert!(rows
            .iter()
            .filter(|r| r.item.state == State::Running)
            .all(|r| r.state_word() == "running" && r.state_why().is_none()));
    }

    #[test]
    fn sessions_reads_each_items_own_session_from_a_fresh_fleet_state() {
        let dir = std::env::temp_dir().join(format!("hub-queue-sessions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");
        let doc = |at: i64| {
            serde_json::json!({"generated_epoch": at, "sessions": [
                {"bucket": "STALLED", "idle_min": 61, "reason": "idle", "item": {"slug": "a", "is": "own"}},
                {"bucket": "DONE", "idle_min": 5, "reason": "done", "item": {"slug": "b", "is": "moved"}},
                {"bucket": "CHAT", "item": null},
                {"bucket": "STALLED", "idle_min": 30, "reason": "idle", "item": {"slug": "c", "is": "own"}},
                {"bucket": "WORKING", "idle_min": 1, "reason": "busy", "item": {"slug": "d", "is": "own", "also": ["c"]}},
            ]})
            .to_string()
        };
        std::fs::write(&path, doc(1000)).unwrap();
        let m = sessions(&path, 1100).expect("fresh");
        assert_eq!(
            m.len(),
            3,
            "only own sessions join, `also` slugs too: {m:?}"
        );
        assert_eq!(m["a"].bucket, "STALLED");
        assert_eq!(m["a"].idle_min, Some(61));
        assert_eq!(m["c"].bucket, "WORKING", "the session working it wins");
        // NEGATIVE CONTROLS: a silent worker, or no own session at all, reads as not read.
        let silent = serde_json::json!({"generated_epoch": 1000, "silent": [{"host": "mini", "why": "ssh"}],
            "sessions": [{"bucket": "WORKING", "item": {"slug": "a", "is": "own"}}]});
        std::fs::write(&path, silent.to_string()).unwrap();
        assert_eq!(sessions(&path, 1100), None);
        std::fs::write(&path, r#"{"generated_epoch": 1000, "sessions": []}"#).unwrap();
        assert_eq!(sessions(&path, 1100), None);
        std::fs::write(&path, doc(1000)).unwrap();
        // NEGATIVE CONTROLS: stale, missing and unparseable read as not read.
        assert_eq!(
            sessions(&path, 1000 + crate::home::FLEET_STATE_STALE_SECS + 1),
            None
        );
        assert_eq!(sessions(&dir.join("none.json"), 1100), None);
        std::fs::write(&path, "{").unwrap();
        assert_eq!(sessions(&path, 1100), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_hold_cell_says_what_every_waiting_or_review_row_waits_on() {
        let item = |state: State, f: &dyn Fn(&mut Item)| {
            let mut i = Item {
                state,
                ..Item::default()
            };
            f(&mut i);
            i
        };
        let cell = |i: &Item| i.waits_for();
        let waiting = |f: &dyn Fn(&mut Item)| cell(&item(State::Waiting, f));
        assert_eq!(
            waiting(&|i| {
                i.extra.insert("ask".into(), "OBAJTo=a".into());
            })
            .as_deref(),
            Some("ask OBAJTo")
        );
        assert_eq!(
            waiting(&|i| {
                i.extra.insert("report".into(), "docs/x.md".into());
            })
            .as_deref(),
            Some("report")
        );
        assert_eq!(
            waiting(&|i| i.note = Some("no hardware arrived".into())).as_deref(),
            Some("parked")
        );
        assert_eq!(waiting(&|_| {}).as_deref(), Some("question"));
        assert_eq!(
            cell(&item(State::Review, &|_| {})).as_deref(),
            Some("merge")
        );
        assert_eq!(
            cell(&item(State::Review, &|i| i.partial = Some("yes".into()))).as_deref(),
            Some("landing")
        );
        // NEGATIVE CONTROLS: a hold line left from an older agent-queue neither hides a review
        // item's wait nor gives a queued item one: work with a gate is a board row.
        let old_hold = |i: &mut Item| {
            i.extra.insert("hold".into(), "after a b".into());
        };
        assert_eq!(
            cell(&item(State::Review, &old_hold)).as_deref(),
            Some("merge")
        );
        assert_eq!(cell(&item(State::Queued, &old_hold)), None);
        // NEGATIVE CONTROLS: a ready, a running and a done item wait on nothing.
        for st in [State::Queued, State::Running, State::Done] {
            assert_eq!(cell(&item(st, &|_| {})), None, "{st:?}");
        }
    }

    #[test]
    fn the_queue_filters_sorts_and_counts_on_the_shared_table() {
        use crate::table::View;
        let q = table();
        let rows = q.rows(at("2026-11-06T12:00:00Z"));
        let slugs = |v: View| {
            v.apply(&rows)
                .iter()
                .map(|r| r.item.slug.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            slugs(View::new::<QueueRow>(
                "project:dotfiles kind:fix",
                "",
                "",
                ""
            )),
            ["d", "a"],
            "what needs the human comes first"
        );
        assert_eq!(
            slugs(View::new::<QueueRow>("-acct:k1 hub", "all", "", "")),
            ["c"],
            "a bare word finds the task"
        );
        assert_eq!(
            slugs(View::new::<QueueRow>("", "", "run", "")),
            ["d", "a", "b"],
            "run sorts biggest first (a tie keeps the table order), none last; done is a chip away"
        );
        assert_eq!(
            slugs(View::new::<QueueRow>("", "all", "run", "")),
            ["d", "c", "a", "b"]
        );
        assert_eq!(slugs(View::new::<QueueRow>("", "ready", "", "")), ["b"]);
        let chips: Vec<(&str, usize)> = View::new::<QueueRow>("project:dotfiles", "", "", "")
            .states(&rows)
            .iter()
            .map(|c| (c.name, c.n))
            .collect();
        assert_eq!(
            chips,
            [
                ("active", 2),
                ("needs you", 1),
                ("running", 1),
                ("on a PR", 0),
                ("ready", 0),
                ("done", 1),
                ("cancelled", 0),
                ("all", 3)
            ]
        );
        let kinds = View::new::<QueueRow>("project:dotfiles", "", "", "").facets(&rows);
        let kind = kinds.iter().find(|f| f.key == "kind").unwrap();
        let counts: Vec<(&str, usize)> = kind
            .values
            .iter()
            .map(|v| (v.value.as_str(), v.n))
            .collect();
        assert_eq!(
            counts,
            [("fix", 2)],
            "the done feat is a chip away, so it counts there"
        );
    }
    #[test]
    fn the_table_opens_in_exceptions_first_order() {
        use crate::table::View;
        let q = Queue {
            items: parse(concat!(
                r#"{"slug":"old","state":"done","finished":"2026-11-05T10:00:00Z","task":"t"}"#,
                "\n",
                r#"{"slug":"q1","state":"queued","queued":"2026-11-06T08:00:00Z","task":"t"}"#,
                "\n",
                r#"{"slug":"short","state":"running","started":"2026-11-06T11:30:00Z","task":"t"}"#,
                "\n",
                r#"{"slug":"q2","state":"queued","queued":"2026-11-06T09:00:00Z","task":"t"}"#,
                "\n",
                r#"{"slug":"long","state":"running","started":"2026-11-06T09:00:00Z","task":"t"}"#,
                "\n",
                r#"{"slug":"new","state":"done","finished":"2026-11-06T11:00:00Z","task":"t"}"#,
                "\n",
                r#"{"slug":"need","state":"waiting","waiting":"2026-11-06T10:00:00Z","started":"2026-11-06T09:30:00Z","task":"t"}"#,
            )),
            ..Queue::default()
        };
        let rows = q.rows(at("2026-11-06T12:00:00Z"));
        let order: Vec<&str> = View::new::<QueueRow>("", "all", "", "")
            .apply(&rows)
            .iter()
            .map(|r| r.item.slug.as_str())
            .collect();
        assert_eq!(
            order,
            ["need", "long", "short", "q1", "q2", "new", "old"],
            "needs you, longest run, queued as agent-queue ordered them, newest done"
        );
    }

    #[test]
    fn hash_is_the_start_order_of_the_queued_items_and_every_field_filters() {
        use crate::table::{Row, Val, View};
        let q = Queue {
            items: parse(concat!(
                // An older agent-queue's hold line rides along unread: the item has a place.
                r#"{"slug":"old","state":"queued","priority":"urgent","hold":"ask:pHqQtl=repro+location (pending)","from":"human","task":"t"}"#,
                "\n",
                r#"{"slug":"first","state":"queued","priority":"urgent","from":"board:apociseum:apo-120","row":"apociseum:apo-120","task":"apo-120: base UI screens"}"#,
                "\n",
                r#"{"slug":"second","state":"queued","priority":"low","from":"human","task":"Diversity p5"}"#,
                "\n",
                r#"{"slug":"ask","state":"waiting","priority":"high","ask":"pHqQtl=a","from":"item:x","task":"t"}"#,
                "\n",
                r#"{"slug":"run","state":"running","priority":"urgent","from":"human","task":"t"}"#,
            )),
            ..Queue::default()
        };
        let rows = q.rows(at("2026-11-06T12:00:00Z"));
        let get = |slug: &str, col: &str| {
            let r = rows.iter().find(|r| r.item.slug == slug).unwrap();
            match r.val(col) {
                Val::Text(t) => t,
                Val::Num(n) => n.to_string(),
                Val::None => "-".into(),
            }
        };
        let starts: Vec<(&str, Option<usize>)> = rows
            .iter()
            .map(|r| (r.item.slug.as_str(), r.start))
            .filter(|(_, n)| n.is_some())
            .collect();
        assert_eq!(
            starts,
            [("old", Some(1)), ("first", Some(2)), ("second", Some(3))]
        );
        assert_eq!(get("old", "state"), "ready");
        assert_eq!(get("run", "#"), "-");
        let by_hash: Vec<&str> = View::new::<QueueRow>("", "", "#", "")
            .apply(&rows)
            .iter()
            .take(2)
            .map(|r| r.item.slug.as_str())
            .collect();
        assert_eq!(
            by_hash,
            ["old", "first"],
            "the first click on # reads what starts next"
        );
        let holds: Vec<String> = ["ask", "old", "first"]
            .iter()
            .map(|s| get(s, "hold"))
            .collect();
        assert_eq!(
            holds,
            ["ask pHqQtl", "-", "-"],
            "a queued item waits on nothing"
        );
        assert_eq!(get("first", "from"), "board");
        assert_eq!(get("ask", "from"), "item");
        assert_eq!(get("first", "row"), "apo-120");
        assert_eq!(get("first", "title"), "base UI screens");
        let first = rows.iter().find(|r| r.item.slug == "first").unwrap();
        assert_eq!(first.link("row"), Some(Link::to(Kind::Row, "apo-120")));
        let by_prio: Vec<&str> = View::new::<QueueRow>("", "", "priority", "")
            .apply(&rows)
            .iter()
            .map(|r| r.item.priority.as_str())
            .collect();
        assert_eq!(by_prio.first(), Some(&"urgent"));
        assert_eq!(by_prio.last(), Some(&"low"));
        let slugs = |q: &str, s: &str| -> Vec<String> {
            View::new::<QueueRow>(q, s, "", "")
                .apply(&rows)
                .iter()
                .map(|r| r.item.slug.clone())
                .collect()
        };
        assert_eq!(slugs("hold:ask", ""), ["ask"]);
        assert_eq!(slugs("from:board priority:urgent", ""), ["first"]);
        assert_eq!(slugs("", "ready"), ["old", "first", "second"]);
        // NEGATIVE CONTROL: `held` is no chip; a saved `?s=held` opens the default, every active item.
        assert_eq!(slugs("", "held"), slugs("", ""));
        assert_eq!(
            slugs("pHqQtl", ""),
            Vec::<String>::new(),
            "a bare word does not read an old hold line"
        );
        let facets = View::default().facets(&rows);
        let keys: Vec<&str> = facets.iter().map(|f| f.key).collect();
        assert_eq!(
            keys,
            ["project", "priority", "state", "hold", "from", "kind", "acct", "plan"]
        );
        let hold: Vec<&str> = facets[3].values.iter().map(|v| v.value.as_str()).collect();
        assert_eq!(hold, ["ask"], "the kinds, not each object");
    }

    #[test]
    fn an_old_section_id_opens_its_state_chip() {
        assert_eq!(section_chip("Waiting"), Some("needs you"));
        assert_eq!(section_chip("queued"), Some("ready"));
        assert_eq!(section_chip("table"), None, "a live section is no alias");
        for (_, chip) in SECTION_ALIASES {
            assert!(<QueueRow as crate::table::Row>::STATES.contains(&chip));
        }
    }
    #[test]
    fn the_timeline_lists_each_stamp_with_minutes_since_the_one_before() {
        let items = parse(concat!(
            r#"{"slug":"a","state":"done","queued":"2026-11-06T09:00:00Z","ready":"2026-11-06T09:00:00Z","started":"2026-11-06T09:14:00Z","finished":"2026-11-06T10:00:00Z","merged":"abc123","task":"t"}"#,
            "\n",
            r#"{"slug":"b","state":"queued","task":"t"}"#,
        ));
        let t = items[0].timeline();
        let got: Vec<(&str, Option<i64>)> = t.iter().map(|s| (s.step, s.gap_min)).collect();
        assert_eq!(
            got,
            [
                ("queued", None),
                ("ready", Some(0)),
                ("started", Some(14)),
                ("finished", Some(46)),
                ("merged", None)
            ]
        );
        assert_eq!(t[4].sha.as_deref(), Some("abc123"));
        assert!(items[1].timeline().is_empty(), "no stamp, no step");
    }

    #[test]
    fn a_cancelled_chip_lists_cancels_and_the_state_hover_says_who_and_why() {
        use crate::table::{Row, View};
        let q = Queue {
            items: parse(concat!(
                r#"{"slug":"a","state":"done","status":"cancelled","cancelled_by":"9fd0d2fd","cancel_why":"dead chain","finished":"2026-11-12T10:00:00Z","task":"t"}"#,
                "\n",
                r#"{"slug":"b","state":"done","status":"cancelled","finished":"2026-11-12T11:00:00Z","task":"t"}"#,
                "\n",
                r#"{"slug":"c","state":"done","status":"ok","finished":"2026-11-12T12:00:00Z","task":"t"}"#,
                "\n",
                r#"{"slug":"d","state":"queued","task":"t"}"#,
            )),
            ..Default::default()
        };
        let rows = q.rows(chrono::Utc::now());
        let slugs = |v: View| -> Vec<String> {
            v.summary(&rows)
                .0
                .iter()
                .map(|r| r.item.slug.clone())
                .collect()
        };
        assert_eq!(
            slugs(View::new::<QueueRow>("", "cancelled", "", "")),
            ["b", "a"],
            "newest first, and only the cancelled"
        );
        assert_eq!(slugs(View::new::<QueueRow>("", "done", "", "")).len(), 3);
        let why = |slug: &str| {
            rows.iter()
                .find(|r| r.item.slug == slug)
                .and_then(|r| r.state_why())
        };
        assert_eq!(
            why("a").as_deref(),
            Some("cancelled by 9fd0d2fd: dead chain")
        );
        assert_eq!(
            why("b").as_deref(),
            Some("cancelled by an unrecorded canceller: no reason recorded"),
            "an old cancel says it is unrecorded, never a blank"
        );
        assert_eq!(why("c"), None, "a finish that ran says nothing");
        assert!(!rows
            .iter()
            .find(|r| r.item.slug == "c")
            .unwrap()
            .item
            .cancelled());
        assert!(<QueueRow as Row>::STATES.contains(&"cancelled"));
    }

    /// A store and a board root on disk (`root/queue/{queued,..}`, `root/boards/<project>`), a
    /// runner that counts what it runs, and the `Memo` over them.
    struct Rig {
        root: PathBuf,
        memo: Memo,
        runs: std::sync::atomic::AtomicUsize,
        fail: std::sync::atomic::AtomicBool,
        with_memo: bool,
    }

    impl Rig {
        fn new(tag: &str, with_memo: bool) -> Rig {
            let root =
                std::env::temp_dir().join(format!("hubcore-memo-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            for d in [
                "queue/queued",
                "queue/running",
                "queue/waiting",
                "queue/review",
                "queue/done",
            ] {
                std::fs::create_dir_all(root.join(d)).unwrap();
            }
            std::fs::create_dir_all(root.join("boards/game/agent")).unwrap();
            let memo = Memo::new(
                root.join("queue"),
                vec![root.join("boards")],
                Duration::from_secs(3600),
            );
            Rig {
                root,
                memo,
                runs: Default::default(),
                fail: Default::default(),
                with_memo,
            }
        }

        fn runs(&self) -> usize {
            self.runs.load(std::sync::atomic::Ordering::SeqCst)
        }

        /// A change in the store or on a board: a file written, its mtime moved, so a key made
        /// of mtimes sees it however fast the test runs.
        fn touch(&self, rel: &str, body: &str, secs: u64) {
            let p = self.root.join(rel);
            std::fs::write(&p, body).unwrap();
            let t = SystemTime::now() + Duration::from_secs(secs);
            std::fs::File::options()
                .write(true)
                .open(&p)
                .unwrap()
                .set_modified(t)
                .unwrap();
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    const ONE: &str = r#"{"slug":"q","project":"dotfiles","state":"queued","task":"t"}"#;
    const STATS: &str = r#"{"since":"2026-11-21"}"#;

    impl Runner for Rig {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
                return Err("agent-queue: store unreadable".into());
            }
            match argv.get(1).map(String::as_str) {
                Some("list") => Ok(format!("{ONE}\n")),
                Some("stats") => Ok(STATS.into()),
                _ => Ok(String::new()),
            }
        }

        fn memo(&self) -> Option<&Memo> {
            self.with_memo.then_some(&self.memo)
        }
    }

    #[test]
    fn an_unchanged_store_runs_list_and_stats_once_for_every_view() {
        let r = Rig::new("hit", true);
        r.touch("queue/queued/q.md", "x", 0);
        for _ in 0..3 {
            assert_eq!(list(&r, "all").unwrap().len(), 1);
            assert_eq!(list(&r, "active").unwrap().len(), 1);
            assert_eq!(list_since(&r, "all", &days_ago(2)).unwrap().len(), 1);
            assert_eq!(stats(&r).unwrap().since, "2026-11-21");
        }
        assert_eq!(r.runs(), 2, "one list and one stats run, not one per read");
    }

    #[test]
    fn the_same_reads_with_no_memo_run_every_time() {
        let r = Rig::new("control", false);
        r.touch("queue/queued/q.md", "x", 0);
        for _ in 0..3 {
            list(&r, "all").unwrap();
            stats(&r).unwrap();
        }
        assert_eq!(r.runs(), 6, "the negative control: no memo, a run per read");
    }

    #[test]
    fn a_store_change_reads_again() {
        let r = Rig::new("store", true);
        r.touch("queue/queued/q.md", "x", 0);
        list(&r, "all").unwrap();
        stats(&r).unwrap();
        assert_eq!(r.runs(), 2);
        r.touch("queue/running/q.md", "y", 10);
        list(&r, "all").unwrap();
        stats(&r).unwrap();
        assert_eq!(
            r.runs(),
            4,
            "an item that moved state is a new list and stats"
        );
    }

    #[test]
    fn an_item_finished_today_reads_again() {
        let r = Rig::new("done", true);
        list(&r, "all").unwrap();
        assert_eq!(r.runs(), 1);
        let day = r.root.join("queue/done").join(days_ago(0));
        std::fs::create_dir_all(&day).unwrap();
        r.touch(&format!("queue/done/{}/d.md", days_ago(0)), "z", 5);
        list(&r, "all").unwrap();
        assert_eq!(r.runs(), 2);
    }

    #[test]
    fn a_board_change_reads_again_because_the_sizes_come_from_it() {
        let r = Rig::new("board", true);
        list(&r, "all").unwrap();
        assert_eq!(r.runs(), 1);
        r.touch("boards/game/agent/README.md", "- [ ] row", 10);
        list(&r, "all").unwrap();
        assert_eq!(r.runs(), 2, "a new sheet is a miss");
        r.touch("boards/game/agent/README.md", "- [x] row", 20);
        list(&r, "all").unwrap();
        assert_eq!(r.runs(), 3, "an edited sheet is a miss");
        list(&r, "all").unwrap();
        assert_eq!(r.runs(), 3);
    }

    #[test]
    fn a_failed_read_is_shown_every_time_and_not_kept() {
        let r = Rig::new("err", true);
        r.fail.store(true, std::sync::atomic::Ordering::SeqCst);
        for n in 1..=2 {
            assert_eq!(
                list(&r, "all").unwrap_err(),
                "agent-queue: store unreadable"
            );
            assert!(stats(&r).is_err());
            assert_eq!(r.runs(), 2 * n, "the error is not cached");
        }
        r.fail.store(false, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            list(&r, "all").unwrap().len(),
            1,
            "the next good read is served"
        );
    }

    #[test]
    fn a_store_that_cannot_be_read_shows_agent_queues_error_not_the_kept_list() {
        let r = Rig::new("broken", true);
        list(&r, "all").unwrap();
        assert_eq!(r.runs(), 1);
        // A file where the store was: its listing fails, whoever runs it.
        std::fs::remove_dir_all(r.root.join("queue")).unwrap();
        std::fs::write(r.root.join("queue"), "").unwrap();
        r.fail.store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            list(&r, "all").unwrap_err(),
            "agent-queue: store unreadable"
        );
        assert_eq!(
            list(&r, "all").unwrap_err(),
            "agent-queue: store unreadable"
        );
        assert_eq!(
            r.runs(),
            3,
            "every read runs while the store cannot be read"
        );
    }

    #[test]
    fn a_list_from_before_the_window_runs_agent_queue() {
        let r = Rig::new("old", true);
        list_since(&r, "all", &days_ago(DONE_DAYS + 3)).unwrap();
        list_since(&r, "all", &days_ago(DONE_DAYS + 3)).unwrap();
        assert_eq!(r.runs(), 2, "the memo holds only the window");
    }

    #[test]
    fn a_done_list_from_the_memo_holds_only_finished_items() {
        let r = Rig::new("done-only", true);
        assert!(list_since(&r, "done", &days_ago(0)).unwrap().is_empty());
    }

    #[test]
    fn list_and_stats_run_one_pair_for_the_hub_and_the_bar() {
        let r = Rig::new("pair", true);
        for _ in 0..4 {
            let (items, st) = list_and_stats(&r);
            assert_eq!((items.unwrap().len(), st.is_ok()), (1, true));
        }
        assert_eq!(r.runs(), 2);
    }
}
