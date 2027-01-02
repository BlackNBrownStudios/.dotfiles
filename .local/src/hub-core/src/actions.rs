//! Everything the fleet's machinery did, as one newest-first list, for Log's Actions section on both hub surfaces
//! and `hub actions` (the briefing's digest). It only reads the ledgers their own tools write,
//! and keeps no copy of any:
//!
//! | source         | written by                         | read for                                  |
//! |----------------|------------------------------------|-------------------------------------------|
//! | `shepherd-log` | `fleet-shepherd log` and `skip`    | nudges, escalations, skips, overdue, ...  |
//! | `notify`       | `agent-notify`                     | every page, with its priority             |
//! | `runs`         | agentctl (`runs.jsonl`)            | runner runs that FAILED or STALLED        |
//! | `queue`        | `agent-queue` (through `queue::list`) | items queued and finished              |
//! | `ingest`       | the notes CLI (`ingest.jsonl`)     | what intake did with each line, and why; dispatch's starts, reaps and skips |
//! | `audit`        | agent-web, the hub TUI, agent-hold, claude-acct park (`crate::audit`) | who changed what, and how it went |
//!
//! Queue starts are not read from the queue: dispatch's `started` events on the record already carry them. Holds, go's
//! and parks are read from the audit log, not from the titles of the pages that announce them.
//!
//! `read` also joins each Sentinel trip to how it was triaged (`triage`): its route from
//! fleet-triage's table (`reds::routes`, in process) and its fix item from `fleet-bench reds`. `gather`
//! and `window` (`hub actions`, the briefing's digest) read the ledgers alone.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use agent_core::day::{self, Day};
use agent_core::seglog::Log;
use fleet_tools::rotated;
use jiff::tz::TimeZone;
use serde::Serialize;

use crate::display::{Notes, Shown};
use crate::jobs::read_or_empty;
use crate::links::{Kind, Link};
use crate::queue::Item;
use crate::reds::{Red, Reds, Route};
use crate::session_actions::Runner;
use crate::table::{Row, Val};

/// Actions sent to a caller, newest first. `Gathered::counts` still counts the whole window.
pub const MAX_ACTIONS: usize = 1000;

/// One thing an actor did.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Action {
    /// Epoch seconds.
    pub at: i64,
    /// `shepherd`, `dispatch`, `sentinel`, `agentctl`, `human`, `board`, ..., or for an audited
    /// change the signed-in login, local user or session that made it.
    pub actor: String,
    /// `nudge`, `escalate`, `skip`, `start`, `reap`, `tripped`, `page`, `failed`, `queue`, ...,
    /// or an audited change's `noun.verb` (`hold.placed`, `queue.bumped`).
    pub verb: String,
    pub text: Shown,
    /// The line as its ledger wrote it, before [`Shown::note`] cleaned it: what `hub actions
    /// --records` sends comms-lint, which grades the writer, not the page ([`Action::record`]).
    #[serde(skip)]
    written: String,
    /// The page's priority, for an agent-notify action.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    /// An audited change whose outcome was not `ok`; it is under the `failed` chip.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    /// Where an agent-notify page points (`tmux:`, `ask:`, `pr:`, `file:`, `url:`), as its
    /// sender wrote it; `agent-notify open` is what resolves it.
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// Which ledger said so (the module table).
    pub source: String,
    /// How a Sentinel trip was triaged (`triage`); none on any other action, and left out of the
    /// JSON until joined, so `hub actions` and Alerts History carry no empty triage.
    #[serde(skip_serializing_if = "unjoined")]
    pub triage: Option<Triage>,
}

/// What `fleet-triage triage` made of one Sentinel trip, so the trip reads trigger -> triage -> fix:
/// the route TRIAGE_ROUTES gives its key, and the fix item `fleet-bench reds` lists for it with the
/// board row it was promoted from. `parse_notify` sets only the key; `triage` fills the rest, so a
/// reader that does not join (Alerts' History) has an empty `word` and shows none.
#[derive(Serialize, Debug, Clone, Default, PartialEq)]
pub struct Triage {
    /// `watch <name>`: the key fleet-bench files a watch's red under.
    pub key: String,
    /// The fix item's queue record and PR link, for the web line's links; none when no item was filed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<Link>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    /// `route agent ci-cost, row agent-runtime ar-1557, item ar-1557 fixed, PR o/r#9`: the line
    /// both surfaces print under the trip, and what a search matches. Empty until joined.
    pub word: Shown,
}

/// A page at one of these priorities is under the `loud` chip; normal and low ones are not.
const LOUD: [&str; 2] = ["high", "urgent"];

impl Row for Action {
    const COLUMNS: &'static [&'static str] = &["when", "actor", "verb", "prio", "source", "text"];
    const STATES: &'static [&'static str] = &["all", "loud", "failed"];
    const FACETS: &'static [&'static str] = &["actor", "verb"];
    const KEY: &'static [&'static str] = &["when", "actor", "text"];
    const LEAD: &'static str = "text";
    const GLANCE: &'static [&'static str] = &["when", "actor", "verb"];

    fn val(&self, col: &str) -> Val {
        let text = |s: &str| Val::Text(s.to_string());
        match col {
            "when" => Val::Num(self.at as f64),
            "actor" => text(&self.actor),
            "verb" => text(&self.verb),
            "prio" => self.priority.as_deref().map_or(Val::None, text),
            "source" => text(&self.source),
            "text" => text(self.text.full()),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "loud" => self.priority.as_deref().is_some_and(|p| LOUD.contains(&p)),
            "failed" => self.verb == "failed" || self.failed,
            _ => true,
        }
    }

    /// The columns' text, the line as written (its ids and tags, which the page's line drops) and
    /// a trip's triage line, so a search for an item id or a trip's fix item finds the row.
    fn text(&self) -> String {
        let cols = Self::COLUMNS.iter().filter_map(|c| match self.val(c) {
            Val::Text(t) => Some(t),
            _ => None,
        });
        cols.chain([self.written.clone()])
            .chain(self.triage.iter().map(|t| t.word.full().to_string()))
            .collect::<Vec<_>>()
            .join("\n")
            .to_lowercase()
    }
}

impl Action {
    pub fn new(at: i64, actor: &str, verb: &str, text: &str, source: &str) -> Action {
        Action {
            at,
            actor: actor.into(),
            verb: verb.into(),
            text: Shown::note(text),
            written: text.into(),
            priority: None,
            failed: false,
            reference: None,
            source: source.into(),
            triage: None,
        }
    }

    /// The action as one `hub actions --records` line: its JSON with `text` the line as written,
    /// for comms-lint's `fleet-log` channel, which grades what the writer wrote.
    pub fn record(&self) -> serde_json::Result<serde_json::Value> {
        let mut v = serde_json::to_value(self)?;
        v["text"] = self.written.clone().into();
        Ok(v)
    }
}

/// A ledger line its parser could not read. It is kept so a lint can count it
/// (comms-lint's `fleet-log` channel) instead of the line vanishing.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Reject {
    /// Epoch seconds of the last line read before it: the line has no readable time of its own.
    pub at: i64,
    /// Which ledger it is in (the module table).
    pub source: String,
    /// The line as written: the ledger's data, which comms-lint grades as it stands.
    #[serde(rename = "text")]
    pub written: String,
    /// Why it was not read, sent as a plain string: comms-lint counts it as a `shape` finding.
    #[serde(serialize_with = "crate::display::as_text")]
    pub reject: Shown,
}

impl Reject {
    fn new(at: i64, source: &str, line: &str, why: &str) -> Reject {
        Reject {
            at,
            source: source.into(),
            written: line.into(),
            reject: Shown::note(why),
        }
    }
}

/// actor -> verb -> how many.
pub type Counts = BTreeMap<String, BTreeMap<String, u64>>;

/// The ledger files, by the same variables their writers resolve. `shepherd_log` and `audit` name
/// segmented logs (`agent_core::seglog`).
#[derive(Clone, Debug)]
pub struct Paths {
    pub shepherd_log: PathBuf,
    pub notify_log: PathBuf,
    pub runs: PathBuf,
    /// The notes ingest record: intake's moves, filings and the reasons for them, and dispatch's steps.
    pub ingest: PathBuf,
    /// The operator audit log (`crate::audit`).
    pub audit: PathBuf,
}

impl Paths {
    pub fn from_env() -> Paths {
        let notify_log = agent_core::paths::home_state_dir("AGENT_NOTIFY_LOG", "agent-notify/log");
        Paths {
            shepherd_log: crate::boards::shepherd_dir().join("log.md"),
            notify_log,
            runs: crate::jobs::Paths::from_env().agentctl.join("runs.jsonl"),
            ingest: crate::fleet::Paths::from_env()
                .notes_state
                .join("ingest.jsonl"),
            audit: crate::audit::path(),
        }
    }
}

#[derive(Serialize, Debug, Default, PartialEq)]
pub struct Gathered {
    /// Newest first, at most `MAX_ACTIONS`.
    pub actions: Vec<Action>,
    /// Every action in the window, not only the ones sent.
    pub counts: Counts,
    /// A ledger that could not be read. A missing one is just empty.
    pub errors: Vec<Shown>,
    /// Lines in a readable ledger that its parser could not read, newest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rejects: Vec<Reject>,
}

/// Every queue item, live from `agent-queue`, for joining the ledgers to; an unread queue is an
/// error line beside an empty list, so the ledgers still show.
pub fn queue_items() -> (Vec<Item>, Option<String>) {
    match crate::queue::list(&crate::session_actions::System, "all") {
        Ok(items) => (items, None),
        Err(e) => (vec![], Some(format!("agent-queue list: {e}"))),
    }
}

/// The queue items a window from `since` joins to: every active one and each finished on the local
/// day of `since` or later. `queue_items` holds only today's finished ones, so a day's window read
/// after midnight lost the evening's.
pub fn items_since(runner: &dyn Runner, since: i64) -> Result<Vec<Item>, String> {
    let day = fleet_base::clock::local_day(since);
    crate::queue::list_since(runner, "all", &day).map_err(|e| format!("agent-queue list: {e}"))
}

/// `gather` over this host's ledgers and live queue, each Sentinel trip triaged: what Log's
/// Actions section shows on both surfaces. `reds` is `fleet-bench reds` (open and settled) when
/// the surface already holds it fresh for its Alerts tab, so it runs once for both; `None` reads it.
pub fn read(since: i64, reds: Option<Result<Vec<Red>, String>>) -> Gathered {
    let got = items_since(&crate::session_actions::System, since);
    let err = got.as_ref().err().map(|e| Shown::note(e));
    let items = got.unwrap_or_default();
    let mut g = gather(&Paths::from_env(), since, &items);
    g.errors.extend(err);
    triaged(&mut g, reds, &items);
    g
}

/// `fleet-bench reds` as one list, open and settled.
pub fn all_reds(r: Result<Reds, String>) -> Result<Vec<Red>, String> {
    r.map(|r| [r.open, r.settled].concat())
}

/// `triage` over `g`'s trips, reading the reds (unless given) and the routes of their keys only
/// when there is a trip; a read that fails is an error line, and its part of each line says so.
pub fn triaged(g: &mut Gathered, reds: Option<Result<Vec<Red>, String>>, items: &[Item]) {
    let keys: Vec<String> = g
        .actions
        .iter()
        .filter_map(|a| a.triage.as_ref().map(|t| t.key.clone()))
        .collect();
    if keys.is_empty() {
        return;
    }
    let runner = &crate::session_actions::System;
    let reds = reds.unwrap_or_else(|| all_reds(crate::reds::read(runner)));
    let routes = crate::reds::routes(keys);
    if let Err(e) = &reds {
        g.errors.note(e);
    }
    if let Err(e) = &routes {
        g.errors.note(format!("triage routes: {e}"));
    }
    triage(
        &mut g.actions,
        reds.as_deref().ok(),
        routes.as_ref().ok(),
        items,
    );
}

/// Join each Sentinel trip (newest first, as gathered) to its route and its fix. `None` for
/// `reds` or `routes` is a read that failed.
pub fn triage(
    actions: &mut [Action],
    reds: Option<&[Red]>,
    routes: Option<&HashMap<String, Route>>,
    items: &[Item],
) {
    let not_read = crate::reading::NOT_READ;
    // The next (newer) trip of each key, walking newest first.
    let mut next: HashMap<String, i64> = HashMap::new();
    for a in actions.iter_mut() {
        let at = a.at;
        let Some(t) = a.triage.as_mut() else {
            continue;
        };
        let before = next.insert(t.key.clone(), at).unwrap_or(i64::MAX);
        let route = routes.map(|r| r.get(&t.key).map_or("-".into(), Route::word));
        let mut parts = vec![format!("route {}", route.as_deref().unwrap_or(not_read))];
        match reds.map(|reds| fix_for(reds, &t.key, at, before)) {
            None => parts.push(format!("fix {not_read}")),
            Some(None) => parts.push("no fix item".into()),
            Some(Some(fix)) => {
                let item = items.iter().find(|i| i.slug == fix.slug);
                if let Some((project, id)) = item.and_then(Item::board_row) {
                    parts.push(format!("row {project} {id}"));
                }
                parts.push(format!("item {} {}", fix.slug, fix.result));
                if let Some(pr) = &fix.pr {
                    parts.push(format!("PR {pr}"));
                }
                t.item = Some(Link::to(Kind::Queue, &fix.slug));
                t.pr_url = fix.pr_url.clone();
            }
        }
        t.word = Shown::note(&parts.join(", "));
    }
}

/// The red item filed under `key` that was open when it tripped at `at`, else the first one queued
/// after it and before that watch's next trip at `before`: triage files one row per key, so a trip
/// while a fix is in hand is that fix's.
fn fix_for<'a>(reds: &'a [Red], key: &str, at: i64, before: i64) -> Option<&'a Red> {
    let mine = || reds.iter().filter(move |r| r.red_key == key);
    mine()
        .filter(|r| {
            r.queued_at().is_some_and(|q| q <= at) && r.finished_at().map_or(r.open(), |f| f >= at)
        })
        .max_by_key(|r| r.queued_at())
        .or_else(|| {
            mine()
                .filter(|r| r.queued_at().is_some_and(|q| q >= at && q < before))
                .min_by_key(|r| r.queued_at())
        })
}

/// A triage `triage` has not worded: what `serde` leaves out of an action's JSON.
fn unjoined(t: &Option<Triage>) -> bool {
    t.as_ref().is_none_or(|t| t.word.is_empty())
}

/// Every action at or after `since` (epoch seconds).
pub fn gather(paths: &Paths, since: i64, items: &[Item]) -> Gathered {
    let mut g = window(paths, since, items);
    g.actions.truncate(MAX_ACTIONS);
    g.rejects.truncate(MAX_ACTIONS);
    g
}

/// A segmented log's text as `read` gives it, empty when there is no log.
fn segments(p: &Path, read: impl Fn(&Path) -> std::io::Result<String>) -> Result<String, String> {
    match read(p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        r => r.map_err(|e| format!("{}: {e}", p.display())),
    }
}

/// Every action and reject at or after `since`, none dropped: what `hub actions --records` streams.
pub fn window(paths: &Paths, since: i64, items: &[Item]) -> Gathered {
    let (runs, unread) = rotated::runs(&paths.runs, since as f64);
    let mut errors: Vec<String> = unread.into_iter().collect();
    let mut said = |r: Result<String, String>| {
        r.unwrap_or_else(|e| {
            errors.push(e);
            String::new()
        })
    };
    let (shepherd, notify, runs, ingest, audit) = (
        said(segments(&paths.shepherd_log, |p| Log::at(p)?.read())),
        said(read_or_empty(&paths.notify_log)),
        runs,
        said(read_or_empty(&paths.ingest)),
        said(segments(&paths.audit, crate::audit::read_at)),
    );
    let (failed, bad) = failed_runs(&runs);
    if bad > 0 {
        errors.push(format!(
            "{bad} unreadable line(s) in {} skipped",
            paths.runs.display()
        ));
    }
    let ((sa, sr), (na, nr), (aa, ar)) = (
        parse_shepherd(&shepherd),
        parse_notify(&notify),
        parse_audit(&audit),
    );
    let mut all: Vec<Action> = [sa, na, aa, failed, from_queue(items), parse_ingest(&ingest)]
        .into_iter()
        .flatten()
        .filter(|a| a.at >= since)
        .collect();
    let mut rejects: Vec<Reject> = [sr, nr, ar]
        .into_iter()
        .flatten()
        .filter(|r| r.at >= since)
        .collect();
    // Within a ledger a later line is the newer one, so reverse first and sort stably.
    all.reverse();
    all.sort_by_key(|a| std::cmp::Reverse(a.at));
    rejects.reverse();
    rejects.sort_by_key(|r| std::cmp::Reverse(r.at));
    let counts = counts(&all);
    Gathered {
        actions: all,
        counts,
        errors: Shown::notes(errors),
        rejects,
    }
}

pub fn counts(actions: &[Action]) -> Counts {
    let mut c = Counts::new();
    for a in actions {
        *c.entry(a.actor.clone())
            .or_default()
            .entry(a.verb.clone())
            .or_default() += 1;
    }
    c
}

/// The per-pass tally: a `counts:` or `buckets:` line (the pass writes it by hand, so its shape
/// varies), or a bare `DONE 1, LANDED 2, WORKING 25` row. A tally, not an action.
fn is_counts(s: &str) -> bool {
    if s.starts_with("counts:") || s.starts_with("buckets:") {
        return true;
    }
    s.split(", ").all(|cell| {
        cell.split_once(' ').is_some_and(|(w, n)| {
            !w.is_empty()
                && w.chars().all(|c| c.is_ascii_uppercase())
                && !n.is_empty()
                && n.chars().all(|c| c.is_ascii_digit())
        })
    })
}

fn shepherd_verb(s: &str) -> &'static str {
    let mut words = s.split_whitespace();
    let (first, rest) = (words.next().unwrap_or(""), words.collect::<Vec<_>>());
    if first.starts_with("nudge") {
        "nudge"
    } else if first.starts_with("escalat") {
        "escalate"
    } else if first.starts_with("skip") {
        "skip"
    } else if s.starts_with("marked overdue") {
        "overdue"
    } else if s.starts_with("rundown:") {
        "rundown"
    } else if first.starts_with("watch") {
        "watch"
    } else if s.starts_with("wound down") || rest.starts_with(&["wound", "down"]) {
        // `wound down ...` or `<session> wound down ...`
        "wind-down"
    } else {
        "note"
    }
}

/// The year of an entry in `month`: the one nearest its heading's. The heading may be another machine's
/// (each has its own segments), so a December entry may be under a January one as well as the reverse.
fn entry_year(month: u32, head: Day) -> i32 {
    let (y, m, _) = day::parts(head);
    y + i32::from(month + 6 < m) - i32::from(month > m + 6)
}

/// `fleet-shepherd`'s `log.md`: `## YYYY-MM-DD HH:MM UTC <what>` headings give the year, and each
/// entry is `- HH:MM UTC MM-DD: <text>`. An entry in another shape under a dated heading is a
/// reject; prose and indented lines between entries belong to the entry above.
pub fn parse_shepherd(text: &str) -> (Vec<Action>, Vec<Reject>) {
    const SHAPE: &str = "a log entry not in the shape - HH:MM UTC MM-DD: <text>";
    let mut head: Option<Day> = None;
    let (mut out, mut rejects, mut last) = (vec![], vec![], 0);
    for line in text.lines() {
        if let Some(h) = line.strip_prefix("## ") {
            if let Some(d) = h.get(..10).and_then(day::parse) {
                head = Some(d);
                last = day::between(day::EPOCH, d) * 86_400;
            }
            continue;
        }
        let Some(e) = line.strip_prefix("- ") else {
            continue;
        };
        let reject = |rejects: &mut Vec<Reject>| {
            if head.is_some() {
                rejects.push(Reject::new(last, "shepherd-log", line, SHAPE));
            }
        };
        let (Some(hm), Some(" UTC "), Some(md), Some(": "), Some(body), Some(head)) = (
            e.get(..5),
            e.get(5..10),
            e.get(10..15),
            e.get(15..17),
            e.get(17..),
            head,
        ) else {
            reject(&mut rejects);
            continue;
        };
        let month: u32 = md.get(..2).and_then(|m| m.parse().ok()).unwrap_or(0);
        let year = entry_year(month, head);
        let Some(t) = crate::fleet::ts(&format!("{year}-{md}T{hm}:00Z")) else {
            reject(&mut rejects);
            continue;
        };
        last = t;
        if is_counts(body) {
            continue;
        }
        // `fleet-shepherd skip` once logged its raw ledger row: key, role, epoch, `key: why`.
        let (lead, body) = match body.rsplit_once('\t') {
            Some((lead, last)) => (lead, last),
            None => (body, body),
        };
        out.push(Action::new(
            last,
            "shepherd",
            shepherd_verb(lead),
            body.strip_prefix("- ").unwrap_or(body), // a list-item note drops its bullet
            "shepherd-log",
        ));
    }
    (out, rejects)
}

/// Each non-blank line through `entry`; a line it cannot read is a reject, dated by the line
/// read before it.
fn read_lines(
    text: &str,
    source: &str,
    why: &str,
    entry: impl Fn(&str) -> Option<Action>,
) -> (Vec<Action>, Vec<Reject>) {
    let (mut out, mut rejects, mut last) = (vec![], vec![], 0);
    for l in text.lines().filter(|l| !l.trim().is_empty()) {
        match entry(l) {
            Some(a) => {
                last = a.at;
                out.push(a);
            }
            None => rejects.push(Reject::new(last, source, l, why)),
        }
    }
    (out, rejects)
}

/// What a Sentinel page reports, from the shapes watch-companion-loop writes: "<subject> back
/// to normal", a reminder ending "for 5d now.", "<subject> watch cannot check (probe error ...)",
/// and anything else is a trip, whose sentence comes from the manifest. Pages from before the
/// plain wording lead with "[name]" and say TRIPPED or RECOVERED.
fn sentinel_verb(msg: &str) -> &'static str {
    if msg.contains("RECOVERED") || msg.contains(" back to normal") {
        "recovered"
    } else if msg.contains("TRIPPED") {
        "tripped"
    } else if msg.starts_with('[')
        || msg.contains("cannot check (probe error")
        || msg.ends_with(" now.")
        || msg.contains(" now. ")
    {
        "page"
    } else {
        "tripped"
    }
}

/// Page titles whose change the audit log records: the page only announces it, so it is not
/// listed twice.
const AUDITED_PAGES: [&str; 3] = ["hold: ", "go: ", "park: "];

/// agent-notify's ledger: `<rfc3339>\t<priority>\t<title>\t<message>[\t<ref>]`. The title says
/// who paged; the ref, when there is one, says where the page points. A hold, go or park page is
/// left to the audit log. Any other non-blank line (a message written with a raw newline) is a
/// reject.
pub fn parse_notify(text: &str) -> (Vec<Action>, Vec<Reject>) {
    let announced = |l: &str| {
        l.split('\t')
            .nth(2)
            .is_some_and(|t| AUDITED_PAGES.iter().any(|p| t.starts_with(p)))
    };
    let text: String = text
        .lines()
        .filter(|l| !announced(l))
        .map(|l| format!("{l}\n"))
        .collect();
    read_lines(
        &text,
        "notify",
        "a line with no ledger fields (a message written with a raw newline)",
        |l| {
            let mut f = l.splitn(5, '\t');
            let (ts, prio, title, msg) = (f.next()?, f.next()?, f.next()?, f.next()?);
            let reference = f.next().filter(|r| !r.is_empty()).map(str::to_string);
            let at = crate::fleet::ts(ts)?;
            let (head, target) = match title.split_once(": ") {
                Some((h, t)) => (h, Some(t)),
                None => (title, None),
            };
            let (actor, verb) = match head {
                "Sentinel" => ("sentinel".to_string(), sentinel_verb(msg)),
                _ => {
                    let w = title.split_whitespace().next().unwrap_or("notify");
                    (w.trim_end_matches(':').to_lowercase(), "page")
                }
            };
            // Sentinel's message names its subject already; anyone else's target leads the text.
            let text = match target {
                Some(t) if head != "Sentinel" => format!("{t}: {msg}"),
                _ => msg.to_string(),
            };
            let mut a = Action::new(at, &actor, verb, &text, "notify");
            a.priority = Some(prio.to_string()).filter(|p| !p.is_empty());
            a.reference = reference;
            // A trip's title names its watch: the key its triage is filed under.
            if let (true, "tripped", Some(name)) = (head == "Sentinel", verb, target) {
                a.triage = Some(Triage {
                    key: format!("watch {name}"),
                    ..Triage::default()
                });
            }
            Some(a)
        },
    )
}

/// The audit log (`crate::audit`): each change under its actor, its `noun.verb` as the verb, and
/// the target with what was asked as the text. A line that is not an entry is a reject.
pub fn parse_audit(text: &str) -> (Vec<Action>, Vec<Reject>) {
    read_lines(text, "audit", "not an audit entry", |l| {
        let e: crate::audit::Entry = serde_json::from_str(l).ok()?;
        let mut text = e.target.clone();
        let change = [("from", &e.from), ("to", &e.to)]
            .into_iter()
            .filter(|(_, v)| !v.is_null())
            .map(|(k, v)| format!("{k} {}", words(v)))
            .collect::<Vec<_>>()
            .join(" ");
        if !change.is_empty() {
            text = format!("{text}: {change}");
        }
        if !e.ok() {
            text = format!("{text} ({})", e.result);
        }
        let mut a = Action::new(e.at, &e.actor, &e.verb, &text, "audit");
        a.failed = !e.ok();
        Some(a)
    })
}

/// A value as a reader says it: an object as `key=value` pairs, a string bare.
fn words(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Object(o) => o
            .iter()
            .map(|(k, v)| format!("{k}={}", words(v)))
            .collect::<Vec<_>>()
            .join(" "),
        v => v.to_string(),
    }
}

/// agentctl's runs that FAILED or STALLED, and how many ledger lines could not be read.
pub fn failed_runs(text: &str) -> (Vec<Action>, usize) {
    let (runs, bad) = crate::jobs::systemd::ledger_lines(text);
    let failed = runs
        .into_iter()
        .filter_map(|r| {
            let verb = match r.verdict.as_str() {
                "FAILED" => "failed",
                "STALLED" => "stalled",
                _ => return None,
            };
            let at = if r.finished > 0 {
                r.finished
            } else {
                r.started?
            };
            let text = format!(
                "{} {}: result {}, exit {}",
                r.runner, r.verdict, r.result, r.exit
            );
            Some(Action::new(at, "agentctl", verb, &text, "runs"))
        })
        .collect();
    (failed, bad)
}

/// Who queued an item: `board` for any `board:<project>:<key>`, else its `from` as written (`human`, `session`, `ask:<id>`, ...).
fn source_of(i: &Item) -> String {
    match i.from.as_deref() {
        None | Some("") => "human".into(),
        Some(f) if f.starts_with("board:") => "board".into(),
        Some(f) => f.into(),
    }
}

/// Queue items queued and finished, from agent-queue's own item headers.
pub fn from_queue(items: &[Item]) -> Vec<Action> {
    let at = |t: &Option<String>| t.as_deref().and_then(crate::fleet::ts);
    let mut out = vec![];
    for i in items {
        if let Some(t) = at(&i.filed) {
            let text = format!("{} ({}): {}", i.slug, i.project, i.title());
            out.push(Action::new(t, &source_of(i), "queue", &text, "queue"));
        }
        if let Some(t) = at(&i.finished) {
            let status = i.status.as_deref().unwrap_or("done");
            let text = format!("{} ({}) {status}: {}", i.slug, i.project, i.title());
            out.push(Action::new(t, "queue", "finish", &text, "queue"));
        }
    }
    out
}

/// An ingest event with its stage and queue item, which Daily's [`crate::outbox::Step`] does not need.
#[derive(serde::Deserialize)]
struct Staged {
    #[serde(flatten)]
    step: crate::outbox::Step,
    stage: Option<String>,
    item: Option<String>,
}

/// Intake's and dispatch's steps from the chain event log. The record is mostly row and queue writes,
/// and the notes CLI writes it compact, so a line of neither stage is passed over before it is parsed;
/// the parsed stage decides.
pub fn parse_ingest(text: &str) -> Vec<Action> {
    text.lines()
        .filter(|l| {
            !l.contains(r#""stage":""#)
                || l.contains(r#""stage":"intake""#)
                || l.contains(r#""stage":"dispatch""#)
        })
        .filter_map(|l| serde_json::from_str::<Staged>(l).ok())
        .filter_map(|e| match e.stage.as_deref() {
            None | Some("intake") => intake_action(e.step),
            Some("dispatch") => dispatch_action(e.step, e.item.as_deref()),
            Some(_) => None,
        })
        .collect()
}

/// An intake step, its writer as the actor (`inbox-triage`, a session, `human`) and its `why` (how
/// the sweep decided, or why a line stayed) in the text.
fn intake_action(e: crate::outbox::Step) -> Option<Action> {
    // Log lists the intake steps and a capture: a row put on the outbox. A row added anywhere
    // else is a row write, and row and queue writes have their own sources.
    let capture = e.verb == "added" && e.from == "outbox";
    if !capture && !agent_core::lines::INTAKE_STEPS.contains(&e.verb.as_str()) {
        return None;
    }
    let at = crate::fleet::ts(&e.ts)?;
    let place = match e.to.as_str() {
        t if t.is_empty() || t == e.from => e.from.clone(),
        t => format!("{} -> {t}", e.from),
    };
    let id = e.id.as_deref().map(|i| format!(" {i}")).unwrap_or_default();
    let row = e
        .row
        .as_ref()
        .map(Shown::full)
        .filter(|r| *r != e.text.full())
        .map(|r| format!(" => {r}"))
        .unwrap_or_default();
    let why = e
        .why
        .as_ref()
        .map(Shown::full)
        .filter(|w| !w.is_empty())
        .map(|w| format!(" (why: {w})"))
        .unwrap_or_default();
    let actor = if e.by.is_empty() { "intake" } else { &e.by };
    let text = format!("{place}{id}: {}{row}{why}", e.text.full());
    Some(Action::new(at, actor, &e.verb, &text, "ingest"))
}

/// A dispatch step (`fleet-dispatch`'s start, reap, requeue, rerun, park or skip) as the `dispatch`
/// actor: `<project>: <item or row>: <text>[ on <session>][ (<why>)]`, a start's verb `start` and a reap's `reap`.
fn dispatch_action(e: crate::outbox::Step, item: Option<&str>) -> Option<Action> {
    let at = crate::fleet::ts(&e.ts)?;
    let verb = match e.verb.as_str() {
        "started" => "start",
        "reaped" => "reap",
        a => a,
    };
    let what = item
        .or(e.id.as_deref())
        .map(|w| format!("{w}: "))
        .unwrap_or_default();
    let on = Some(e.to.as_str())
        .filter(|t| !t.is_empty())
        .map(|t| format!(" on {t}"))
        .unwrap_or_default();
    let why = e
        .why
        .as_ref()
        .map(Shown::full)
        .filter(|w| !w.is_empty())
        .map(|w| format!(" ({w})"))
        .unwrap_or_default();
    // chain_event writes a missing project as "-", which says nothing on a row.
    let from = Some(e.from.as_str())
        .filter(|f| !f.is_empty() && *f != "-")
        .map(|f| format!("{f}: "))
        .unwrap_or_default();
    let text = format!("{from}{what}{}{on}{why}", e.text);
    Some(Action::new(at, "dispatch", verb, &text, "ingest"))
}

/// Verbs a digest lists one by one, not only counts.
const HEADLINE: [&str; 4] = ["escalate", "tripped", "failed", "stalled"];
/// A listed action's text is cut to this many characters.
const DIGEST_TEXT: usize = 160;

/// The briefing's digest: one line per actor with its verb counts, most first, then each
/// escalation, tripped watch and failed run, oldest first, as `- HH:MM <actor> <verb>: <text>`.
pub fn digest(g: &Gathered) -> String {
    digest_in(g, &TimeZone::system())
}

pub fn digest_in(g: &Gathered, tz: &TimeZone) -> String {
    let mut out = String::new();
    if g.counts.is_empty() {
        out.push_str("nothing recorded\n");
    }
    for (actor, verbs) in &g.counts {
        let mut v: Vec<(&String, &u64)> = verbs.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let cells: Vec<String> = v.iter().map(|(verb, n)| format!("{n} {verb}")).collect();
        out.push_str(&format!("{actor}: {}\n", cells.join(", ")));
    }
    for a in g
        .actions
        .iter()
        .rev()
        .filter(|a| HEADLINE.contains(&a.verb.as_str()))
    {
        let hm = crate::text::zone_text(a.at, tz, "%H:%M");
        let full = a.text.full();
        let mut text: String = full.chars().take(DIGEST_TEXT).collect();
        if text.len() < full.len() {
            text.push_str("...");
        }
        out.push_str(&format!("- {hm} {} {}: {text}\n", a.actor, a.verb));
    }
    for e in &g.errors {
        out.push_str(&format!("unread: {}\n", e.full()));
    }
    out
}

pub mod page;
#[cfg(test)]
mod tests;
