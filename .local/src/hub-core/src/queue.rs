//! The agent queue as `agent-queue` lists it, for agent-web's Queue tab, the hub TUI's and the
//! session actions. agent-queue is the store's only reader and writer (design:
//! `~/.config/agentctl/QUEUE.md`): this module runs `agent-queue list --json` and
//! `agent-queue stats --json` through a `Runner` and types what they print. The real runner runs
//! them in this process through fleet's queue module (`session_actions::native`'s reader table), a fake runner serves canned
//! output; either way hub-core opens no item file itself.
//! It stats the store's file names, sizes and mtimes, the key of `Memo`, which keeps today's
//! list (every active item and today's finished ones), the window's earlier finished days and the
//! stats until the store or a board sheet moves, so every view in a process shares one run of
//! each. Cancel and bump are argv for agent-queue too. `candidates` types the ranked
//! board rows of the snapshot `fleet-dispatch suggest --write` keeps, for the tabs' Candidates
//! section.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use agent_core::account::GATEWAY;
use agent_core::fmt::usd;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::display::{Notes, Shown};
use crate::links::{Kind, Link};
use crate::release_graph::pr_ref;
use crate::session_actions::{argv, Runner};
use crate::text::{cap, headline, TITLE_MAX};

pub mod pr_live;

mod sessions;

mod memo;
pub use memo::*;

mod rows;
pub use rows::*;

mod write;
pub use write::*;

mod candidates;
pub use candidates::*;

pub use sessions::{sessions, Health};

/// agent-queue's store, as agent-queue finds it: `AGENT_QUEUE_DIR`, else the `queue` store.
pub fn store_dir() -> PathBuf {
    agent_core::store::env_dir("AGENT_QUEUE_DIR", "queue")
}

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
    Running,
    /// Parked on its open PR, its session ended or stopped there; reap closes it on the merge.
    Review,
    /// Not started yet, or held: an item that waits on the human is queued with an `ask:<id>` tag.
    /// `waiting` is the retired state's word, read as queued so one legacy item from a host not yet
    /// migrated cannot fail a whole list.
    #[default]
    #[serde(alias = "waiting")]
    Queued,
    Done,
}

/// The old section ids whose state chip only the TUI's table still lists (agent-web sends them to
/// Home's Needs you and to Log): what waited on the human and what finished. The rest of the old
/// ids are layout's `MOVED_CHIPS`, the one table both surfaces read.
pub const SECTION_ALIASES: [(&str, &str); 3] = [
    ("waiting", "needs you"),
    ("needs", "needs you"),
    ("done", "done"),
];

/// The state chip an old section id opens (`#queue/running`, `hub --tab "queue running"`, the
/// Flow tab's `next`), so a link made before the one table still lands on that view; None for any
/// other word.
pub fn section_chip(section: &str) -> Option<&'static str> {
    let s = section.trim().to_ascii_lowercase();
    crate::layout::moved_chip("flow", &s)
        .filter(|(table, _)| *table == crate::flow::STATE_TABLE)
        .map(|(_, chip)| chip)
        .or_else(|| {
            SECTION_ALIASES
                .iter()
                .find(|(old, _)| *old == s)
                .map(|(_, chip)| *chip)
        })
}

/// One item: its header keys as agent-queue prints them, plus `state` and `task`. A key this
/// does not name is kept in `extra` (an old item's `hold` line too), so a caller that hands the
/// item on as JSON loses nothing agent-queue said.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub slug: String,
    pub state: State,
    /// The `title:` header as agent-queue prints it (its `title` key, which `parse` reads in as
    /// `header`), empty when the item has none: the source `parse` words `title` from, kept as
    /// written, since `plans::split_title` reads its `<plan> P4:` lead. Sent as `header`.
    #[serde(rename = "header", default, skip_serializing_if = "String::is_empty")]
    pub header_text: String,
    /// What the item is, in a few words: the `title:` header when it has one, else the task's
    /// (`title()`), so every view shows the same words; set by `parse`, and read back from what
    /// an item wrote (agent-web keeps its list across a restart).
    #[serde(
        default,
        deserialize_with = "crate::display::read::name",
        skip_serializing_if = "crate::display::Shown::is_empty"
    )]
    pub title: crate::display::Shown,
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub priority: String,
    #[serde(default)]
    pub mode: String,
    /// Space-separated, as the store writes them; `tag_list` splits them.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tags: String,
    /// The items or board rows it is held after, as `--after` took them; sent as `after`.
    #[serde(rename = "after", default, skip_serializing_if = "Option::is_none")]
    pub deps: Option<String>,
    /// `human`, `shepherd` or `board:<project>:<key>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// `<project>:<id>`: the board row this item works, the ledger's one link to the backlog;
    /// sent as `row`.
    #[serde(rename = "row", default, skip_serializing_if = "Option::is_none")]
    pub row_id: Option<String>,
    /// `<project>:<id>`, space-separated as the store writes them: the further board rows the
    /// item works and its landing closes (`takes:`); `takes_list` splits them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takes: Option<String>,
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
    /// The landing verdict agent-queue stamps at close (fleet `src/queue/outcome.rs`): `landed`, `no-pr`,
    /// `unrated`, `failed` or `cancelled`. Every reader of whether an item landed reads this.
    /// Sent as `outcome`.
    #[serde(rename = "outcome", default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    /// Who cancelled it: a session id, or the slug of the item the caller works; agent-queue's
    /// `close-stamp` store op writes it. None for a cancel from before it did, or one a human made at
    /// a terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancelled_by: Option<String>,
    /// The reason that cancel gave (`--why`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::display::read::note_opt"
    )]
    pub cancel_why: Option<crate::display::Shown>,
    /// `yes` while an item that landed one PR still has its final landing to make; sent as
    /// `partial`.
    #[serde(rename = "partial", default, skip_serializing_if = "Option::is_none")]
    pub partial_flag: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::display::read::note_opt"
    )]
    pub note: Option<crate::display::Shown>,
    /// When it was queued, the ledger's stamp; sent as `queued`.
    #[serde(rename = "queued", default, skip_serializing_if = "Option::is_none")]
    pub filed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished: Option<String>,
    /// The words the item was filed with, tags and all, as agent-queue holds them: its tags,
    /// title and prompt are read from them. Sent as `task`.
    #[serde(rename = "task", default)]
    pub item_text: String,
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
    /// `s`, `m` or `l`: the task's `#size/` tag, which `fleet-dispatch start` writes as `size:`, or
    /// its board row's band now in a process that joins sizes ([`join_sizes`]). None for an item
    /// added by hand or started before it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    /// `heavy` or `light`: the run units it holds; agent-queue derives one when the item has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<String>,
    /// When it moved to the retired `waiting/` state: read only for an old item's timeline.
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
    /// When it should land, as `agent-queue list` gives an open item: its project's 85% time as a
    /// UTC stamp, or `no estimate` (fleet-bench `landing`). None for a done item or before any
    /// night has scored; [`Item::lands_word`] words it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lands: Option<String>,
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
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::display::read::sub_opt"
    )]
    pub plan_label: Option<crate::display::Shown>,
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

/// The words of a header that lists values, split on spaces or commas.
fn words(v: Option<&str>) -> impl Iterator<Item = &str> {
    v.unwrap_or("")
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
}

/// A header's text, trimmed, or None when it is blank.
pub(crate) fn said(v: &Option<String>) -> Option<&str> {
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

/// The queued state counted once (`Queue::queued_counts`): the items that can start now, and the
/// ones something holds (`Item::held_by`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Queued {
    pub ready: usize,
    pub held: usize,
}

/// How long an item took at each stage, in whole minutes, from its stamps and an injected `now`
/// (the one place a view's durations come from). None where the item has not reached the stage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Timing {
    /// In its current state: queued since `queued`, running since `started`, review since
    /// `review`; None once done.
    pub in_state: Option<i64>,
    /// From ready to started: the time it could have run and did not.
    pub wait: Option<i64>,
    /// From started to finished, or to now while it runs; a review item's run stops at `review`.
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

/// The `#why/` reasons of a security fix, the sec kind of `priority-reasons.tsv` (notes-cli
/// `triage/priority.rs` `closest_reason`): an open access hole, or one exposed live now.
pub const SECURITY_REASONS: [&str; 2] = ["why/access-hole", "why/live-exposure"];

/// The prefix of an opencode session id, which a trainee run appends to an item's `sessions`.
pub const TRAINEE_SESSION_PREFIX: &str = "ses_";

impl Item {
    pub fn tag_list(&self) -> impl Iterator<Item = &str> {
        self.tags.split_whitespace()
    }

    /// The rows it takes (`<project>:<id>`, its `takes:` header, space- or comma-separated).
    pub fn takes_list(&self) -> impl Iterator<Item = &str> {
        words(self.takes.as_deref())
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

    /// The ids of the asks it is held on: its ask gates in either spelling (`ask/<id>[/<option>]`,
    /// the older `ask:<id>[=<options>]`), agent-queue's hold.
    pub fn ask_holds(&self) -> impl Iterator<Item = String> + '_ {
        self.tag_list()
            .filter_map(fleet_tools::queue::gatetag::ask_id)
    }

    /// The id of its merge ask (`merge_ask: <id> <head>`, fleet `dispatch/mergeask.rs`): the
    /// approval dispatch files for its green PR, which names the item nowhere else.
    pub fn merge_ask(&self) -> Option<&str> {
        self.extra_str("merge_ask")?.split_whitespace().next()
    }

    /// Whether the row it works is a security fix: its task's `#why/` reason is one of
    /// `SECURITY_REASONS`.
    pub fn works_security_row(&self) -> bool {
        crate::spend_work::row_tags(&self.item_text)
            .iter()
            .any(|t| SECURITY_REASONS.contains(&t.as_str()))
    }

    /// Whether it is held on ask `id`.
    pub fn held_on(&self, id: &str) -> bool {
        !id.is_empty() && self.ask_holds().any(|a| a == id)
    }

    /// The item's stages in order, each with the minutes since the one before it: queued, ready,
    /// started, waiting, finished, then `merged` (the ledger keeps a sha, so no time or gap).
    /// A stage the item has not reached is left out. The one reader of this for both surfaces.
    pub fn timeline(&self) -> Vec<Step> {
        let mut out = vec![];
        let mut prev: Option<chrono::DateTime<chrono::Utc>> = None;
        for (step, v) in [
            ("queued", &self.filed),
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
        said(&self.result) == Some("landed")
    }

    /// What its `lands` field reads at `now` (epoch seconds): `lands ~14:20`, `late`, `no
    /// estimate` (`landing::word`); None for a done item or one with no field.
    pub fn lands_word(&self, now: i64) -> Option<String> {
        let f = said(&self.lands).filter(|_| self.state != State::Done)?;
        Some(fleet_tools::queue::landing::word(f, now))
    }

    /// Minutes it has been ready at `now`: from `ready` (its hold's release), else `queued`,
    /// the start `timing`'s wait measures from. None for an item with neither stamp.
    pub fn ready_min(&self, now: chrono::DateTime<chrono::Utc>) -> Option<i64> {
        let from = said(&self.ready).or(said(&self.filed)).and_then(stamp)?;
        Some((now - from).num_minutes().max(0))
    }

    /// The slugs its `after:` names, split on spaces or commas as `--after` takes them.
    pub fn after_slugs(&self) -> impl Iterator<Item = &str> {
        words(self.deps.as_deref())
    }

    /// The words of its `pr:` field, each a PR ref (`owner/repo#N`, `#N` or `N`), split on
    /// spaces or commas.
    pub fn pr_refs(&self) -> impl Iterator<Item = &str> {
        words(self.pr.as_deref())
    }

    /// The board row the item works as (project, id): its `row:`, else the row it was promoted
    /// from (`from: board:<project>:<id>`), the same order as agent-queue's `item_row`.
    pub fn board_row(&self) -> Option<(&str, &str)> {
        let row = self
            .row_id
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

    /// What the item is in a few words: its `title` as `parse` set it (else its `title:` header),
    /// else the task's first sentence with each file path shortened to its name; either one
    /// [`crate::text::clean`] (no `type(area):`, id or `#tag`) and capped at `TITLE_MAX` chars.
    pub fn title(&self) -> String {
        let own = if self.title.is_empty() {
            &self.header_text
        } else {
            self.title.full()
        };
        worded(own, &self.item_text)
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
        let (queued, started, finished) = (at(&self.filed), at(&self.started), at(&self.finished));
        let waiting = at(&self.waiting);
        let done = self.state == State::Done;
        let end = if done { finished } else { Some(now) };
        Timing {
            in_state: match self.state {
                State::Done => None,
                State::Queued => mins(queued, Some(now)),
                State::Running => mins(started, Some(now)),
                State::Review => mins(at(&self.review).or(waiting).or(started), Some(now)),
            },
            wait: mins(at(&self.ready).or(queued), started),
            run: match self.state {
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

    /// The forge repo of the item's first PR that names one (`repo` of `owner/repo#N` or of a PR
    /// page), the name a repo hold scopes (`agent-hold set --scope`); None for a bare number.
    pub fn repo(&self) -> Option<&str> {
        self.pr_refs().find_map(|r| {
            let r = r.trim_start_matches("pr:");
            let path = if r.starts_with("https://") || r.starts_with("http://") {
                &r[..r.find("/pull")?]
            } else {
                r.split_once('#')?.0
            };
            let (_, name) = path.rsplit_once('/')?;
            (!name.is_empty()).then_some(name)
        })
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
        let mut add = |what, text: &str, link| out.push(ItemLink::new(what, text, link));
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
        self.cancel_why
            .as_ref()
            .filter(|s| !s.is_empty())
            .map(Shown::full)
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

    /// What keeps a queued item from starting, in agent-queue's words: its `hold`, else the
    /// `outside_hold` dispatch wrote. None for one that starts as soon as there is room, and for an
    /// item in any other state. The one rule for ready against held: a tag (an answered `ask:`)
    /// holds nothing by itself.
    pub fn held_by(&self) -> Option<&str> {
        (self.state == State::Queued)
            .then(|| self.extra_str("hold").or(self.extra_str("outside_hold")))
            .flatten()
    }

    /// The ask its hold names, the one the human still has to answer. An answered ask keeps its
    /// tag, so a tag alone names none.
    fn held_ask(&self) -> Option<String> {
        let held = self.held_by()?;
        self.ask_holds().find(|id| {
            held.split_whitespace()
                .any(|w| fleet_tools::queue::gatetag::ask_id(w).as_deref() == Some(id.as_str()))
        })
    }

    /// Why an item in review or held in queued sits there: review is a PR to merge; an item its
    /// hold keeps on an ask waits on the human's answer, any other on what its hold names. None
    /// in any other case.
    pub fn waits_on(&self) -> Option<Wait> {
        Some(match self.state {
            State::Review if self.partial_flag.as_deref() == Some("yes") => Wait::Landing,
            State::Review => Wait::Merge,
            State::Queued if self.held_ask().is_some() => Wait::Ask,
            State::Queued => self.held_by().map(|_| Wait::Hold)?,
            _ => return None,
        })
    }

    /// The HOLD cell: what a held or review item waits on, its `Wait`, an ask with its id
    /// (`ask PGpGsi`), any other hold in agent-queue's words.
    pub fn waits_for(&self) -> Option<String> {
        let w = self.waits_on()?;
        Some(match (w, self.held_ask()) {
            (Wait::Ask, Some(id)) => format!("ask {id}"),
            (Wait::Hold, _) => self.held_by()?.to_string(),
            _ => w.word().to_string(),
        })
    }

    /// A finished item that shows nothing for its work: outcome no-pr (ok with no PR on a kind
    /// that exits with one) and no `report` (the url or path of what it made instead of one).
    pub fn unproven(&self) -> bool {
        self.state == State::Done
            && said(&self.result) == Some("no-pr")
            && self.extra_str("report").is_none()
    }

    /// The priority one step up (`up`) or down, or None at the end of the scale or for a
    /// priority agent-queue does not know.
    pub fn bumped(&self, up: bool) -> Option<&'static str> {
        let i = agent_core::priority::rank(&self.priority)?;
        let j = if up { i.checked_sub(1)? } else { i + 1 };
        agent_core::priority::words().get(j).copied()
    }
}

/// What a held or review item waits on (`Item::waits_on`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// A partial landing's last PR (`partial: yes`).
    Landing,
    /// Its PR's merge.
    Merge,
    /// The human's answer to the ask its `ask:` tag holds it on.
    Ask,
    /// Anything else that holds it: a date, another item, a hold on its area, a red.
    Hold,
}

impl Wait {
    /// The HOLD cell's word, which is also its facet value.
    pub fn word(self) -> &'static str {
        match self {
            Wait::Landing => "landing",
            Wait::Merge => "merge",
            Wait::Ask => "ask",
            Wait::Hold => "hold",
        }
    }

    /// The pipeline line's words: `3 on its merge`.
    pub fn phrase(self) -> &'static str {
        match self {
            Wait::Landing => "on a final landing",
            Wait::Merge => "on its merge",
            Wait::Ask => "on an ask",
            Wait::Hold => "on a hold",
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

/// `stats.sitting`: how long what can start has sat. How many there are is `Queue::queued_counts`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sitting {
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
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
pub(crate) const CLI: &str = "agent-queue";

/// One record an item names and where it opens (`Item::links`); the web gets the link as its href.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ItemLink {
    /// session, project, row, item (a fix's queue item, `Red::links`), pr or ci.
    pub what: &'static str,
    /// The link's words: the id, name or PR label it opens, as a sub.
    pub text: crate::display::Shown,
    #[serde(rename = "href")]
    pub link: Link,
}

impl ItemLink {
    pub fn new(what: &'static str, text: &str, link: Link) -> ItemLink {
        ItemLink {
            what,
            text: crate::display::Shown::sub(text),
            link,
        }
    }
}

/// Each PR a record names, then that PR's CI runs: the tail of `Item::links` and `Red::links`.
pub fn pr_links<'a>(prs: impl Iterator<Item = &'a str>) -> Vec<ItemLink> {
    let mut out = vec![];
    for pr in prs {
        if let Some((label, Some(url))) = pr_link_of(pr) {
            out.push(ItemLink {
                what: "pr",
                text: crate::display::Shown::sub(&label),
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
                text: crate::display::Shown::sub(&format!("CI runs of {r}")),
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

/// `agent-queue list --json` prints one object per line (with `--sizes`, the board row's `size` joined in); a line that does not parse is skipped.
/// Each item's `title` becomes the one every view shows: a plan item's phase words, with its
/// plan and phase in `plan_label` ([`crate::plans::split_title`]; an item with no `title:`
/// header is worded by its task, as `title()` words it), else `title()`.
pub fn parse(jsonl: &str) -> Vec<Item> {
    let home = crate::plans::home();
    jsonl
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| serde_json::from_value::<Item>(as_header(v)).ok())
        .map(|mut i| {
            let head = i
                .header_text
                .trim()
                .is_empty()
                .then(|| headline(&i.item_text).0);
            let title = head.as_deref().unwrap_or(i.header_text.trim());
            let words = match crate::plans::split_title(&home, title, i.plan()) {
                Some((label, words)) => {
                    i.plan_label = Some(Shown::sub(&label));
                    words
                }
                None => worded(&i.header_text, &i.item_text),
            };
            i.title = crate::display::Shown::name(&words);
            i
        })
        .collect()
}

/// agent-queue's `title` key is the item's `header`: `title` is the words `parse` makes of it.
fn as_header(mut v: Value) -> Value {
    if let Some(head) = v.as_object_mut().and_then(|o| o.remove("title")) {
        v["header"] = head;
    }
    v
}

/// `own` [`crate::text::clean`] and capped at `TITLE_MAX` chars, else the task's first sentence
/// with each file path shortened to its name.
fn worded(own: &str, task: &str) -> String {
    let own = crate::text::clean(own).words().to_string();
    if own.is_empty() {
        headline(task).0
    } else {
        cap(&own, TITLE_MAX)
    }
}

/// One item by its slug, whatever its state.
pub fn show(runner: &dyn Runner, slug: &str) -> Result<Item, String> {
    parse(&runner.run(&argv(&[CLI, "show", slug, "--json"]))?)
        .pop()
        .ok_or_else(|| format!("{slug}: agent-queue show printed no item"))
}

/// The items in `state` (`active`, `all`, or one state), in agent-queue's order: priority, then
/// queued time. `all` is every active item plus today's finished ones. Every state but `done`
/// comes from the runner's `Memo` when it has one, and reads only its `today` half, which holds
/// every active item and today's finished ones: a cold read neither waits on the earlier days'
/// (ar-8853) nor runs a second `agent-queue list` for them (ar-9438).
pub fn list(runner: &dyn Runner, state: &str) -> Result<Vec<Item>, String> {
    if let Some(memo) = runner.memo() {
        match state {
            "all" => return memo.today(runner).map(|a| done_since(&a, &days_ago(0))),
            "active" => return memo.today(runner).map(|a| active(&a)),
            "running" => return memo.today(runner).map(|a| in_state(&a, State::Running)),
            "review" => return memo.today(runner).map(|a| in_state(&a, State::Review)),
            "queued" => return memo.today(runner).map(|a| in_state(&a, State::Queued)),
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

/// Whether this process's lists join each item's board row ([`join_sizes`]).
static SIZES: AtomicBool = AtomicBool::new(false);

/// From now on every list this process runs joins each item's board row (`agent-queue list
/// --sizes`: its current `size`). Only a process that draws them calls it, first
/// thing: the hub TUI and agent-web, whose queue table has a `size` column. The join is a board
/// read on every list, 1.7 CPU-s on the week's (5.5 against 3.8, 2026-12-05), and `hub bar`, `phone`, `cards` and
/// `projects` ran it on every call for nothing (ar-7707). The memo keeps what its reads joined, so
/// a call after the first read takes effect only once that read lapses.
pub fn join_sizes() {
    SIZES.store(true, Ordering::Relaxed);
}

/// The argv of `agent-queue list --json --cached` with `args`, `--sizes` when `sizes`. `--cached`: a
/// view never waits on gh for a stale open-PR list, it reads the one it has and the refresh runs
/// behind it (ar-9980).
fn list_argv<'a>(sizes: bool, args: &[&'a str]) -> Vec<&'a str> {
    let mut a = vec![CLI, "list", "--json", "--cached"];
    if sizes {
        a.push("--sizes");
    }
    a.extend_from_slice(args);
    a
}

/// `agent-queue list --json --cached` with `args`, typed, joining sizes when the process asked
/// ([`join_sizes`]). The only run of it.
fn run_list(runner: &dyn Runner, args: &[&str]) -> Result<Vec<Item>, String> {
    let a = list_argv(SIZES.load(Ordering::Relaxed), args);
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

/// The items `list(runner, <state>)` returns for one active state, picked from a list that holds
/// them: agent-queue's `--state` filters the same collect, in the same order.
pub fn in_state(items: &[Item], state: State) -> Vec<Item> {
    items.iter().filter(|i| i.state == state).cloned().collect()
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

/// What a Queue view shows: the items (`all`), the week's stats, whether work flows
/// (`queue_verdict`, the lines over the table), and what could not be read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Queue {
    pub items: Vec<Item>,
    pub stats: Option<Stats>,
    pub verdict: Option<crate::queue_verdict::Verdict>,
    pub errors: Vec<crate::display::Shown>,
    /// Each item's own session as fleet-sessions last saw it (`sessions`), None when that state
    /// was not read fresh, so a running row then says only `running`.
    pub sessions: Option<HashMap<String, Health>>,
    /// The PR store's answer for the review items' PRs (`pr_live::kept`), None when it was not
    /// read or failed (the failure is in `errors`), so a review row then says only its session's CI.
    pub prs: Option<std::sync::Arc<pr_live::Prs>>,
}

/// How long a running item may have no session in the fleet state before its row says so: an
/// item started since the last fleet pass, or before its window registered, has none yet.
/// Provisional (2026-11-13): fleet-state.timer writes every minute, and the one sessionless
/// running item that day was 8 minutes old; revisit when a live row reads `no session` wrongly.
pub const NO_SESSION_GRACE_MIN: i64 = 10;

/// What `Queue::read` prefixes a failed `agent-queue list` with.
pub(crate) const LIST_FAILED: &str = "agent-queue list";

impl Queue {
    /// False when `agent-queue list` failed, so `items` is empty for want of a read, not for want of items.
    pub fn list_read(&self) -> bool {
        !self
            .errors
            .iter()
            .any(|e| e.full().starts_with(LIST_FAILED))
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
            let mut q = Queue::from_reads(list(runner, "all"), stats(runner));
            q.read_prs(runner);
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
            Err(e) => q.errors.note(format!("{LIST_FAILED}: {e}")),
        }
        match stats {
            Ok(s) => q.stats = Some(s),
            Err(e) => q.errors.note(e),
        }
        q
    }

    /// Reads its review items' PRs from the PR store into `prs` (`pr_live::kept`, a minute old at
    /// most), a failed read named in `errors`. Nothing runs when no review item names a PR.
    pub fn read_prs(&mut self, runner: &dyn Runner) {
        match pr_live::kept(runner, &self.items) {
            Some(Ok(p)) => self.prs = Some(p),
            Some(Err(e)) => self.errors.note(format!("PR store: {e}")),
            None => {}
        }
    }

    pub fn in_state(&self, s: State) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(move |i| i.state == s)
    }

    pub fn count(&self, s: State) -> usize {
        self.in_state(s).count()
    }

    /// The queued state's one count, over the items the table lists: the ones that can start now
    /// and the held ones. The rail's queued box, the Queue card (its On deck and Held parts and so
    /// waybar's Q:) and the dispatch block all read this, so no surface counts the queue its own
    /// way. None for a list that was not read, which is not none queued.
    pub fn queued_counts(&self) -> Option<Queued> {
        let all = self.count(State::Queued);
        let held = (self.items.iter())
            .filter(|i| i.held_by().is_some())
            .count();
        self.list_read().then(|| Queued {
            ready: all - held,
            held,
        })
    }

    /// The running items a stuck state word marks (`rows`), the sub-count of the running state:
    /// the running count includes them, and the Stuck section lists them.
    pub fn stuck_running(&self, at: chrono::DateTime<chrono::Utc>) -> usize {
        self.rows(at)
            .iter()
            .filter(|r| r.item.state == State::Running && r.stuck.is_some())
            .count()
    }
}

#[cfg(test)]
mod tests;
