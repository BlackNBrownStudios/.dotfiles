//! The intake trace: every step a line takes, read from the ingest record (`notes log --days N
//! --json`, the one writer's `<state>/ingest.jsonl`). A line enters as an outbox capture or a
//! row an agent files, and the record then says what became of it: the capture, triage's call,
//! the gate (admitted, or refused and why), the board row, dispatch, the queue item, the session
//! and the PR. This reader groups the record's events into one [`Line`] each and says how far it
//! got; it writes nothing, so it is the read-only view `ar-7157`'s review-then-apply builds on.
//!
//! Events join by what they share: an intake event by its words (tags folded away, as the
//! record's chain replay `notes log --steps` folds them), a row's by its id, an item's by its
//! slug. An event that joins two of those (`filed` has the words and the row id, `item-added`
//! the row id and the slug) makes them one line. An event that is no step of the chain (a tag
//! edit, a sweep's tally) joins nothing. The record keeps a week, so a line older than the
//! window shows only the steps inside it.

use crate::links::{Kind, Link};
use crate::session_actions::Runner;
use crate::table::{Row, Val};
use crate::vocab::Level;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::HashMap;

/// The window a read covers, in days: the record keeps a week.
pub const DAYS_MAX: u32 = 7;
pub const DAYS_DEFAULT: u32 = 2;

/// The phases of a line's path, in order. A line's `reached` is the last one it has a step in.
pub const PHASES: [&str; 8] = [
    "inbox", "triage", "gate", "row", "dispatch", "item", "session", "pr",
];

/// The record's states, in the order a line moves through them; the chips of the table.
const STATES: &[&str] = &[
    "all", "refused", "left", "dropped", "filed", "queued", "running", "review", "waiting", "done",
    "landed",
];

/// One event of the record, the fields the trace reads.
#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
struct Ev {
    ts: String,
    action: String,
    from: String,
    to: String,
    lane: String,
    text: String,
    id: Option<String>,
    why: Option<String>,
    by: String,
    stage: Option<String>,
    item: Option<String>,
    session_id: Option<String>,
    pr: Option<String>,
    sha: Option<String>,
}

/// One step of a line's path.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Step {
    pub phase: &'static str,
    /// When it first happened, in epoch seconds.
    pub at: i64,
    /// What happened, in words: `refused`, `admitted`, `queued as ar-12`.
    pub word: String,
    /// Why, when the record says (the gate's reason, how triage decided).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// `ok`, `warn` or `bad` for a step that is good, needs a look or went wrong; plain otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<&'static str>,
    /// Who wrote it: `inbox-triage`, a session, `fleet-dispatch`, `human`.
    pub by: String,
    /// How many times the record says the same thing in a row (a capped line is tried again by
    /// every sweep); `at` is the first.
    pub n: usize,
    /// The newest of those, in epoch seconds.
    pub last: i64,
    /// The record the step names: the row, the item, the session, the PR.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<Link>,
}

/// One line and what became of it.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Line {
    /// The board row's id once it has one, else the line's words folded; what `id:=` names.
    pub id: String,
    /// The line's words without its tags.
    pub line: String,
    pub project: String,
    /// How far it got now: one of the table's chips.
    pub state: &'static str,
    /// The last phase it has a step in.
    pub reached: &'static str,
    /// The newest event, in epoch seconds.
    pub when: i64,
    /// The step that stopped it (a refusal, a line left for the human): its words and why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
    pub steps: Vec<Step>,
}

/// What a read gives: the lines, attention first, and what went wrong reading.
#[derive(Serialize, Debug, Default, PartialEq)]
pub struct Gathered {
    pub lines: Vec<Line>,
    pub errors: Vec<String>,
}

/// `HH:MM`-free epoch seconds of an RFC 3339 stamp; 0 when it does not parse.
fn epoch(ts: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(ts).map_or(0, |t| t.timestamp())
}

/// A line's words with `#tags` cut, the case, spacing and punctuation folded: the key every
/// intake event of one line shares, whatever tags triage put on it between steps.
fn fold(text: &str) -> String {
    let mut words = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '#' {
            while chars
                .next_if(|c| c.is_alphanumeric() || matches!(c, '_' | '/' | ':' | '.' | '-'))
                .is_some()
            {}
        } else if c.is_alphanumeric() {
            words.extend(c.to_lowercase());
        } else if !words.is_empty() && !words.ends_with(' ') {
            words.push(' ');
        }
    }
    words.truncate(words.trim_end().len());
    if words.is_empty() {
        text.trim().to_string()
    } else {
        words
    }
}

/// The words as they read: the whitespace-separated words that are not tags.
fn plain(text: &str) -> String {
    let words: Vec<&str> = text
        .split_whitespace()
        .filter(|w| !w.starts_with('#'))
        .collect();
    if words.is_empty() {
        text.trim().to_string()
    } else {
        words.join(" ")
    }
}

/// How much of a line's words the id and the shown line keep: a check's brief runs to paragraphs.
const ID_MAX: usize = 60;
const LINE_MAX: usize = 200;

fn clip(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}...", s[..i].trim_end()),
        None => s.to_string(),
    }
}

fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

const CAPTURE_FROM: [&str; 2] = ["outbox", "focus"];

fn step(e: &Ev, phase: &'static str, word: impl Into<String>) -> Step {
    let at = epoch(&e.ts);
    Step {
        phase,
        at,
        word: word.into(),
        why: e.why.clone().filter(|w| !w.trim().is_empty()),
        tone: None,
        by: e.by.clone(),
        n: 1,
        last: at,
        link: None,
    }
}

fn toned(mut s: Step, tone: &'static str) -> Step {
    s.tone = Some(tone);
    s
}

fn row_link(e: &Ev) -> Option<Link> {
    e.id.as_deref()
        .filter(|i| !i.is_empty())
        .map(|i| Link::to(Kind::Row, i))
}

fn pr_link(pr: &str) -> Link {
    Link::to(Kind::PrRuns, pr)
}

/// The steps one event is, the action-to-phase table and the only one. An action that is no
/// step of the chain gives none.
fn steps_of(e: &Ev) -> Vec<Step> {
    let id = e.id.clone().filter(|i| !i.is_empty());
    let item = e.item.clone().filter(|i| !i.is_empty());
    let dispatch = e.stage.as_deref() == Some("dispatch");
    let agent = e.lane == "agent";
    let mut v = Vec::new();
    match e.action.as_str() {
        "added" if CAPTURE_FROM.contains(&e.from.as_str()) => {
            v.push(step(e, "inbox", format!("captured from {}", e.from)));
        }
        "split" => v.push(step(e, "inbox", "split into lines")),
        "moved" if CAPTURE_FROM.contains(&e.from.as_str()) => {
            v.push(step(e, "triage", format!("routed to {}", e.to)));
        }
        "filed" => {
            v.push(step(e, "triage", format!("filed in {}", e.to)));
            if agent {
                v.push(toned(admitted(e), "ok"));
            }
            if let Some(i) = &id {
                let mut r = step(e, "row", format!("row {i} opened"));
                r.why = None;
                r.link = row_link(e);
                v.push(r);
            }
        }
        "added" => {
            if agent {
                v.push(toned(admitted(e), "ok"));
            }
            if let Some(i) = &id {
                let mut r = step(e, "row", format!("row {i} opened"));
                r.link = row_link(e);
                v.push(r);
            }
        }
        "dup" => {
            let mut s = step(e, "triage", "duplicate of an open row");
            s.link = row_link(e);
            v.push(s);
        }
        "left" => v.push(toned(step(e, "triage", "left for you"), "warn")),
        "asked" => v.push(toned(step(e, "triage", "asked you"), "warn")),
        "answered" => v.push(step(e, "triage", "answered")),
        "planned" => {
            let mut s = step(e, "triage", "planned");
            s.link = row_link(e);
            v.push(s);
        }
        "dropped" if id.is_none() => v.push(step(e, "triage", "dropped")),
        "refused" => v.push(toned(step(e, "gate", "refused"), "bad")),
        "capped" => v.push(toned(
            step(e, "gate", "turned away by the daily cap"),
            "bad",
        )),
        "dropped" => {
            let mut s = step(e, "row", "dropped");
            s.link = row_link(e);
            v.push(s);
        }
        "done" => {
            let mut s = toned(step(e, "row", "done"), "ok");
            s.link = row_link(e);
            v.push(s);
        }
        "archived" => v.push(step(e, "row", "archived")),
        "reopened" => v.push(toned(step(e, "row", "reopened"), "warn")),
        "rehomed" => v.push(step(e, "row", format!("moved to {}", e.to))),
        "started" if dispatch => {
            let mut s = step(e, "dispatch", format!("started in {}", e.to));
            s.link = item.as_deref().map(|i| Link::to(Kind::Queue, i));
            v.push(s);
            if let Some(sid) = e.session_id.as_deref().filter(|s| !s.is_empty()) {
                let mut s = step(e, "session", format!("session {}", short(sid)));
                s.why = None;
                s.link = Some(Link::to(Kind::Session, sid));
                v.push(s);
            }
        }
        "started" => v.push(step(e, "row", "started")),
        "reaped" => v.push(step(e, "dispatch", "reaped")),
        "settled" => v.push(step(e, "dispatch", "settled")),
        "parked" => v.push(toned(step(e, "session", "parked"), "warn")),
        "unparked" => v.push(step(e, "session", "unparked")),
        "item-added" => {
            if let Some(i) = &item {
                let mut s = step(e, "item", format!("queued as {i}"));
                s.link = Some(Link::to(Kind::Queue, i));
                v.push(s);
            }
        }
        // `why` is "<from> -> <to> (<status>)": it is the whole step.
        "item-moved" => {
            if let Some(i) = &item {
                let w = e
                    .why
                    .clone()
                    .unwrap_or_else(|| format!("moved to {}", e.to));
                let mut s = step(e, "item", format!("{i}: {w}"));
                s.why = None;
                s.link = Some(Link::to(Kind::Queue, i));
                v.push(s);
            }
        }
        "item-cancelled" => {
            if let Some(i) = &item {
                let mut s = toned(step(e, "item", format!("{i} cancelled")), "warn");
                s.link = Some(Link::to(Kind::Queue, i));
                v.push(s);
            }
        }
        "item-claimed" => {
            // `why` holds the claiming session's id.
            if let Some(sid) = e.why.as_deref().filter(|s| !s.is_empty()) {
                let mut s = step(e, "session", format!("claimed by session {}", short(sid)));
                s.why = None;
                s.link = Some(Link::to(Kind::Session, sid));
                v.push(s);
            }
        }
        "merged" => {
            let pr = e.pr.clone().unwrap_or_default();
            let sha = e.sha.as_deref().map(|s| format!(" at {}", short(s)));
            let mut s = toned(
                step(e, "pr", format!("merged {pr}{}", sha.unwrap_or_default())),
                "ok",
            );
            s.link = e.pr.as_deref().map(pr_link);
            v.push(s);
        }
        "land-failed" => {
            let mut s = toned(step(e, "pr", "landing failed"), "bad");
            s.link = e.pr.as_deref().map(pr_link);
            v.push(s);
        }
        "item-set" => {
            if let Some(pr) = e.pr.as_deref().filter(|p| !p.is_empty()) {
                let mut s = step(e, "pr", format!("PR {pr}"));
                s.why = None;
                s.link = Some(pr_link(pr));
                v.push(s);
            }
        }
        _ => {}
    }
    v
}

fn admitted(e: &Ev) -> Step {
    let mut s = step(e, "gate", "admitted");
    s.link = row_link(e);
    s
}

/// Whether the event joins its line by its words: the intake ones. A row's later events carry
/// the row's id and its words as the row now reads, which two rows of one title would share.
fn by_words(e: &Ev) -> bool {
    match e.action.as_str() {
        "added" => CAPTURE_FROM.contains(&e.from.as_str()) || e.id.is_some(),
        "moved" => CAPTURE_FROM.contains(&e.from.as_str()),
        "split" | "filed" | "dup" | "left" | "asked" | "answered" | "planned" | "refused"
        | "capped" => true,
        "dropped" => e.id.is_none(),
        _ => false,
    }
}

/// Union-find over the keys events share.
#[derive(Default)]
struct Joins {
    at: HashMap<String, usize>,
    parent: Vec<usize>,
}

impl Joins {
    fn slot(&mut self, key: String) -> usize {
        if let Some(&i) = self.at.get(&key) {
            return i;
        }
        let i = self.parent.len();
        self.parent.push(i);
        self.at.insert(key, i);
        i
    }
    fn root(&mut self, mut i: usize) -> usize {
        while self.parent[i] != i {
            self.parent[i] = self.parent[self.parent[i]];
            i = self.parent[i];
        }
        i
    }
    /// Joins the keys into one group and gives its root.
    fn join(&mut self, keys: Vec<String>) -> Option<usize> {
        let mut it = keys.into_iter();
        let first = it.next()?;
        let a = self.slot(first);
        let mut ra = self.root(a);
        for k in it {
            let b = self.slot(k);
            let rb = self.root(b);
            if rb != ra {
                self.parent[rb] = ra;
                ra = self.root(ra);
            }
        }
        Some(ra)
    }
}

fn keys(e: &Ev) -> Vec<String> {
    let mut k = Vec::new();
    if by_words(e) && !e.text.trim().is_empty() {
        k.push(format!("line:{}", fold(&e.text)));
    }
    if let Some(i) = e.id.as_deref().filter(|i| !i.is_empty()) {
        k.push(format!("row:{i}"));
    }
    if let Some(i) = e.item.as_deref().filter(|i| !i.is_empty()) {
        k.push(format!("item:{i}"));
    }
    k
}

/// Folds each run of the same step into one with a count.
fn collapse(steps: Vec<Step>) -> Vec<Step> {
    let mut out: Vec<Step> = Vec::new();
    for s in steps {
        match out.last_mut() {
            Some(p) if p.phase == s.phase && p.word == s.word && p.why == s.why && p.by == s.by => {
                p.n += 1;
                p.last = s.at;
            }
            _ => out.push(s),
        }
    }
    out
}

fn phase_index(p: &str) -> usize {
    PHASES.iter().position(|x| *x == p).unwrap_or(0)
}

/// The state of a line from its steps and the queue item's last move (`to` of its newest
/// `item-*` event): the furthest thing that is true of it.
fn state_of(steps: &[Step], item_to: Option<&str>) -> &'static str {
    let has =
        |phase: &str, f: &dyn Fn(&Step) -> bool| steps.iter().any(|s| s.phase == phase && f(s));
    if has("pr", &|s| s.word.starts_with("merged")) {
        return "landed";
    }
    if let Some(to) = item_to {
        // A cancelled or finished item is `done`; the others are where the item is.
        match to {
            "running" => return "running",
            "review" => return "review",
            "waiting" => return "waiting",
            "queued" => return "queued",
            "done" => return "done",
            _ => {}
        }
    }
    let row_opened = has("row", &|s| s.word.ends_with("opened"));
    if has("row", &|s| s.word == "done") {
        return "done";
    }
    if has("row", &|s| s.word == "dropped")
        || has("triage", &|s| {
            s.word == "dropped" || s.word.starts_with("duplicate")
        })
    {
        return "dropped";
    }
    if has("gate", &|s| s.tone == Some("bad")) && !row_opened {
        return "refused";
    }
    if has("triage", &|s| {
        s.word == "left for you" || s.word == "asked you"
    }) && !row_opened
    {
        return "left";
    }
    if has("dispatch", &|_| true) {
        return "running";
    }
    "filed"
}

/// What stopped the line, for the one that did not get through.
fn stopped(steps: &[Step], state: &str) -> Option<String> {
    let s = match state {
        "refused" => steps
            .iter()
            .rev()
            .find(|s| s.phase == "gate" && s.tone == Some("bad")),
        "left" => steps
            .iter()
            .rev()
            .find(|s| s.phase == "triage" && s.tone == Some("warn")),
        _ => None,
    }?;
    Some(match &s.why {
        Some(w) => format!("{}: {w}", s.word),
        None => s.word.clone(),
    })
}

/// The lines of the record's JSON events (a line that does not parse is skipped), refused ones
/// first, then the ones left for the human, then the rest newest first.
pub fn build(log: &str) -> Vec<Line> {
    let events: Vec<(Ev, Vec<Step>)> = log
        .lines()
        .filter_map(|l| serde_json::from_str::<Ev>(l).ok())
        .map(|e| {
            let s = steps_of(&e);
            (e, s)
        })
        .filter(|(_, s)| !s.is_empty())
        .collect();
    let mut joins = Joins::default();
    let roots: Vec<usize> = events
        .iter()
        .filter_map(|(e, _)| joins.join(keys(e)))
        .collect();
    // A join made after an event was placed moves its root: resolve every root at the end.
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for (n, r) in roots.iter().enumerate() {
        groups.entry(joins.root(*r)).or_default().push(n);
    }
    let mut lines: Vec<Line> = groups
        .into_values()
        .map(|members| line(&events, &members))
        .filter(entered)
        .collect();
    lines.sort_by_key(|l| (attention(l.state), Reverse(l.when)));
    lines
}

/// Whether the window holds the line's entry: a capture, triage's call, the gate or the row's
/// opening. The record's other steps (an old row's `done`, a landing) belong to a line that came in
/// before the window, which this view does not trace.
fn entered(l: &Line) -> bool {
    l.steps
        .iter()
        .any(|s| matches!(s.phase, "inbox" | "triage" | "gate") || s.word.ends_with("opened"))
}

fn attention(state: &str) -> u8 {
    match state {
        "refused" => 0,
        "left" => 1,
        _ => 2,
    }
}

fn line(events: &[(Ev, Vec<Step>)], members: &[usize]) -> Line {
    // The record is oldest first, so `members` already is.
    let evs: Vec<&(Ev, Vec<Step>)> = members.iter().map(|&n| &events[n]).collect();
    let steps = collapse(evs.iter().flat_map(|(_, s)| s.iter().cloned()).collect());
    let id = evs
        .iter()
        .find_map(|(e, _)| e.id.clone().filter(|i| !i.is_empty()))
        .unwrap_or_else(|| clip(&fold(&evs[0].0.text), ID_MAX));
    // The words as the row reads, else the first the line was seen as.
    let text = evs
        .iter()
        .find(|(e, _)| matches!(e.action.as_str(), "filed" | "added") && e.id.is_some())
        .or_else(|| evs.first())
        .map_or(String::new(), |(e, _)| clip(&plain(&e.text), LINE_MAX));
    let project = evs
        .iter()
        .find_map(|(e, _)| match e.action.as_str() {
            "filed" | "moved" | "planned" => Some(e.to.clone()).filter(|t| !t.is_empty()),
            "added" => Some(e.from.clone()).filter(|t| !CAPTURE_FROM.contains(&t.as_str())),
            _ => None,
        })
        .or_else(|| {
            evs.iter().find_map(|(e, _)| {
                Some(e.from.clone())
                    .filter(|f| !f.is_empty() && !CAPTURE_FROM.contains(&f.as_str()))
            })
        })
        .unwrap_or_default();
    let item_to = evs
        .iter()
        .rev()
        .find(|(e, _)| {
            matches!(
                e.action.as_str(),
                "item-added" | "item-moved" | "item-cancelled"
            ) && !e.to.is_empty()
        })
        .map(|(e, _)| e.to.as_str());
    let state = state_of(&steps, item_to);
    let reached = steps
        .iter()
        .map(|s| s.phase)
        .max_by_key(|p| phase_index(p))
        .unwrap_or("inbox");
    Line {
        id,
        line: text,
        project,
        state,
        reached,
        when: steps.iter().map(|s| s.last).max().unwrap_or(0),
        stopped: stopped(&steps, state),
        steps,
    }
}

/// The record of the last `days` days (1 to [`DAYS_MAX`]) as lines.
pub fn read(runner: &dyn Runner, days: u32) -> Gathered {
    let days = days.clamp(1, DAYS_MAX).to_string();
    let argv = ["notes", "log", "--days", days.as_str(), "--json"].map(String::from);
    match runner.run(&argv) {
        Ok(log) => Gathered {
            lines: build(&log),
            errors: vec![],
        },
        Err(e) => Gathered {
            lines: vec![],
            errors: vec![format!("notes log --days {days} --json: {e}")],
        },
    }
}

impl Row for Line {
    const COLUMNS: &'static [&'static str] = &["when", "state", "reached", "project", "line"];
    const STATES: &'static [&'static str] = STATES;
    const FACETS: &'static [&'static str] = &["state", "reached", "project"];
    const HIDE_EMPTY: bool = true;
    const PIN: &'static str = "id";
    const LEAD: &'static str = "line";
    const GLANCE: &'static [&'static str] = &["when", "state", "reached"];
    const TONES: &'static [(&'static str, Level)] = &[
        ("refused", Level::Bad),
        ("left", Level::Warn),
        ("waiting", Level::Warn),
    ];

    fn val(&self, col: &str) -> Val {
        let text = |s: &str| Val::Text(s.to_string());
        match col {
            "when" => Val::Num(self.when as f64),
            "state" => text(self.state),
            "reached" => text(self.reached),
            "project" => text(&self.project),
            "line" => text(&self.line),
            "id" => text(&self.id),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        self.state == state
    }

    /// The columns, the id and every step's words and reason, so a search for the cap's reason or
    /// a queue item finds the line.
    fn text(&self) -> String {
        let steps = self
            .steps
            .iter()
            .flat_map(|s| [s.word.as_str(), s.why.as_deref().unwrap_or("")]);
        [
            self.line.as_str(),
            self.id.as_str(),
            self.state,
            self.reached,
            self.project.as_str(),
        ]
        .into_iter()
        .chain(steps)
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(Result<String, String>);
    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            assert_eq!(argv, ["notes", "log", "--days", "2", "--json"]);
            self.0.clone()
        }
    }

    fn ev(ts: &str, json: &str) -> String {
        format!(r#"{{"ts":"2026-11-30T{ts}-08:00",{json}}}"#)
    }

    /// One agent line from capture to merge, one the cap turned away twice, one the triager left.
    fn record() -> String {
        [
            ev("10:00:00", r##""action":"added","from":"outbox","text":"#agent #p:demo fix the door","by":"ar-1","stage":"intake""##),
            ev("10:00:30", r##""action":"moved","from":"outbox","to":"demo","text":"#agent fix the door","why":"#p: tag","by":"inbox-triage","stage":"intake""##),
            ev("10:00:31", r##""action":"filed","from":"demo","to":"demo","lane":"agent","text":"#agent fix the door","id":"de-1","why":"model: a fault","by":"inbox-triage","stage":"intake""##),
            ev("10:01:00", r##""action":"tagged","from":"demo","text":"fix the door #size/s","id":"de-1","by":"x","stage":"backlog""##),
            ev("10:05:00", r##""action":"item-added","from":"demo","to":"queued","text":"fix the door","id":"de-1","item":"de-1","by":"s1","stage":"queue""##),
            ev("10:05:30", r##""action":"started","from":"demo","to":"lab:demo-1","text":"fix the door","why":"sonnet","by":"fleet-dispatch","stage":"dispatch","item":"de-1","session_id":"4eba05fd-ef53-470a-bab8-f8911a8ce3b7""##),
            ev("10:05:31", r##""action":"item-moved","from":"demo","to":"running","text":"fix the door","id":"de-1","why":"queued -> running","by":"s1","stage":"queue","item":"de-1""##),
            ev("10:40:00", r##""action":"merged","from":"demo","text":"fix the door","id":"de-1","by":"s1","stage":"land","item":"de-1","pr":"o/r#9","sha":"0123456789abcdef""##),
            ev("11:00:00", r##""action":"capped","from":"demo","lane":"agent","text":"check(watch): pool tripped","why":"demo has taken its 10 new agent rows for today","by":"fleet-bench","stage":"intake""##),
            ev("11:30:00", r##""action":"capped","from":"demo","lane":"agent","text":"check(watch): pool tripped","why":"demo has taken its 10 new agent rows for today","by":"fleet-bench","stage":"intake""##),
            ev("12:00:00", r##""action":"left","from":"outbox","text":"WHERE IS IT!!","why":"can't tell what it asks","by":"inbox-triage","stage":"intake""##),
            ev("12:00:01", r##""action":"sweep","from":"outbox","text":"inbox sweep","why":"moved 1","by":"inbox-triage","stage":"intake""##),
            "not json".to_string(),
        ]
        .join("\n")
    }

    #[test]
    fn a_line_is_its_steps_from_capture_to_merge_and_the_refused_ones_come_first() {
        let lines = build(&record());
        let got: Vec<(&str, &str, &str)> = lines
            .iter()
            .map(|l| (l.state, l.reached, l.id.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("refused", "gate", "check watch pool tripped"),
                ("left", "triage", "where is it"),
                ("landed", "pr", "de-1"),
            ],
            "refused, then left for the human, then the rest; a sweep tally and a torn line are no line"
        );
    }

    #[test]
    fn the_landed_line_has_every_phase_in_order_with_its_records_linked() {
        let l = &build(&record())[2];
        let path: Vec<(&str, &str)> = l.steps.iter().map(|s| (s.phase, s.word.as_str())).collect();
        assert_eq!(
            path,
            [
                ("inbox", "captured from outbox"),
                ("triage", "routed to demo"),
                ("triage", "filed in demo"),
                ("gate", "admitted"),
                ("row", "row de-1 opened"),
                ("item", "queued as de-1"),
                ("dispatch", "started in lab:demo-1"),
                ("session", "session 4eba05fd"),
                ("item", "de-1: queued -> running"),
                ("pr", "merged o/r#9 at 01234567"),
            ],
            "a tag edit is no step; the item's events join the row by its id"
        );
        assert_eq!(l.project, "demo");
        assert_eq!(l.line, "fix the door");
        let href = |p: &str| {
            l.steps
                .iter()
                .find(|s| s.phase == p)
                .and_then(|s| s.link.as_ref())
                .map(Link::href)
        };
        assert_eq!(href("row").as_deref(), Some("#projects/all?q=id:=de-1"));
        assert_eq!(href("item").as_deref(), Some("#queue/de-1"));
        assert_eq!(href("pr"), Some(Link::to(Kind::PrRuns, "o/r#9").href()));
    }

    #[test]
    fn a_refusal_says_why_and_a_retried_one_is_one_step_with_a_count() {
        let l = &build(&record())[0];
        assert_eq!(l.steps.len(), 1);
        let s = &l.steps[0];
        assert_eq!((s.phase, s.n, s.tone), ("gate", 2, Some("bad")));
        assert_eq!(
            l.stopped.as_deref(),
            Some("turned away by the daily cap: demo has taken its 10 new agent rows for today")
        );
        assert!(s.last > s.at);
    }

    #[test]
    fn a_line_left_for_the_human_names_its_reason_and_tags_never_split_a_line() {
        let l = &build(&record())[1];
        assert_eq!(
            l.stopped.as_deref(),
            Some("left for you: can't tell what it asks")
        );
        // The capture carries tags the filing does not: still one line.
        let two = [
            ev("10:00:00", r##""action":"added","from":"outbox","text":"#agent #p:demo fix the door","stage":"intake""##),
            ev("10:00:31", r##""action":"filed","from":"demo","to":"demo","lane":"agent","text":"#agent fix the door","id":"de-1","stage":"intake""##),
        ]
        .join("\n");
        assert_eq!(build(&two).len(), 1);
    }

    #[test]
    fn a_row_that_came_in_before_the_window_is_no_line() {
        let log = [
            ev("10:00:00", r##""action":"done","from":"demo","text":"old row","id":"de-1","stage":"backlog""##),
            ev("10:01:00", r##""action":"merged","from":"demo","text":"old row","id":"de-1","stage":"land","item":"de-1","pr":"o/r#9""##),
        ]
        .join("\n");
        assert!(
            build(&log).is_empty(),
            "no capture, call, gate or opening in the window"
        );
    }

    #[test]
    fn a_read_asks_the_notes_cli_and_a_failed_one_says_which_command() {
        let g = read(&Fake(Ok(record())), 2);
        assert_eq!(g.lines.len(), 3);
        assert!(g.errors.is_empty());
        let g = read(&Fake(Err("boom".into())), 2);
        assert!(g.lines.is_empty());
        assert_eq!(g.errors, ["notes log --days 2 --json: boom"]);
    }

    #[test]
    fn the_table_searches_a_reason_and_filters_by_state() {
        let lines = build(&record());
        let (rows, s) = crate::table::View::new::<Line>("daily cap", "", "", "").summary(&lines);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].state, "refused");
        assert_eq!(s.total, 3);
        let (rows, _) = crate::table::View::new::<Line>("", "left", "", "").summary(&lines);
        assert_eq!(rows.len(), 1);
    }
}
