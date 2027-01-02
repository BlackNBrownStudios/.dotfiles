//! The intake trace: every step a line takes, read from the chain event log (`notes log --days N
//! --json`, the one writer's `<state>/ingest.jsonl`). A line enters as an outbox capture or a
//! row an agent files, and the record then says what became of it: the capture, triage's call,
//! the gate (admitted, or refused and why), the board row, dispatch, the queue item, the session
//! and the PR. This reader groups the record's events into one [`Line`] each and says how far it
//! got; it writes nothing, so a review-then-apply step can build on it.
//!
//! Events join by what they share: an intake event by its words (tags folded away, as the
//! record's chain replay `notes log --steps` folds them), a row's by its id, an item's by its
//! slug. An event that joins two of those (`filed` has the words and the row id, `item-added`
//! the row id and the slug) makes them one line. An event that is no step of the chain (a tag
//! edit, a sweep's tally) joins nothing. The record keeps a week, so a line older than the
//! window shows only the steps inside it.

use crate::display::Shown;
use crate::links::{Kind, Link};
use crate::session_actions::Runner;
use crate::table::{Row, Val};
use crate::vocab::Level;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::HashMap;

/// The window a read covers, in days: the record keeps a week.
pub const DAYS_MAX: u32 = 7; // limit(fact): the record keeps a week, so a read covers no more
pub const DAYS_DEFAULT: u32 = 2;

/// The phases of a line's path, in order. A line's `reached` is the last one it has a step in.
const PHASES: [&str; 8] = [
    "inbox", "triage", "gate", "row", "dispatch", "item", "session", "pr",
];

/// The record's states, in the order a line moves through them; the chips of the table.
const STATES: &[&str] = &[
    "all", "refused", "left", "dropped", "filed", "queued", "running", "review", "done", "landed",
];

/// One event of the record: the fields Daily's [`crate::outbox::Step`] reads (it derefs to
/// them) plus the ones only the later stages carry.
#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
struct Ev {
    #[serde(flatten)]
    base: crate::outbox::Step,
    stage: Option<String>,
    item: Option<String>,
    session_id: Option<String>,
    pr: Option<String>,
    sha: Option<String>,
    /// The intake join key notes stamps on write (`Event::key`, the words folded).
    key: Option<String>,
}

impl Ev {
    /// The key this event's line joins by, empty on a chain step, which joins by its row id or item.
    fn line(&self) -> &str {
        self.key.as_deref().unwrap_or_default()
    }
}

impl std::ops::Deref for Ev {
    type Target = crate::outbox::Step;
    fn deref(&self) -> &Self::Target {
        &self.base
    }
}

/// One step of a line's path.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Step {
    pub phase: &'static str,
    /// When it first happened, in epoch seconds.
    pub at: i64,
    /// What happened, in words: `refused`, `admitted`, `queued as ar-12`.
    pub word: Shown,
    /// Why, when the record says (the gate's reason, how triage decided).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<Shown>,
    /// `ok`, `warn` or `bad` for a step that is good, needs a look or went wrong; plain otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<&'static str>,
    /// Who wrote it: `inbox-triage`, a session, `fleet-dispatch`, `human`.
    pub by: String,
    /// How many times the record says the same thing in a row (a refused line is tried again by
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
    pub line: Shown,
    pub project: String,
    /// How far it got now: one of the table's chips.
    pub state: &'static str,
    /// The last phase it has a step in.
    pub reached: &'static str,
    /// The newest event, in epoch seconds.
    pub when: i64,
    /// The step that stopped it (a refusal, a line left for the human): its words and why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped: Option<Shown>,
    pub steps: Vec<Step>,
    /// The join keys its events carry (`Ev::line`), the words a waiting line finds it by
    /// (`intake_review`); not shown.
    #[serde(skip)]
    pub fold_keys: Vec<String>,
}

/// What a read gives: the lines, attention first, and what went wrong reading.
#[derive(Serialize, Debug, Default, PartialEq)]
pub struct Gathered {
    pub lines: Vec<Line>,
    pub errors: Vec<Shown>,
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
const ID_MAX: usize = 60; // limit(size): bounds the id one line yields
const LINE_MAX: usize = 200; // limit(size): bounds one shown line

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
    let at = crate::fleet::ts(&e.ts).unwrap_or(0);
    Step {
        phase,
        at,
        word: Shown::note(&word.into()),
        why: e
            .why
            .as_ref()
            .map(Shown::full)
            .filter(|w| !w.trim().is_empty())
            .map(Shown::note),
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
    id_of(e).map(|i| Link::to(Kind::Row, i))
}

fn pr_link(pr: &str) -> Link {
    Link::to(Kind::PrRuns, pr)
}

fn id_of(e: &Ev) -> Option<&str> {
    e.id.as_deref().filter(|i| !i.is_empty())
}

fn item_of(e: &Ev) -> Option<&str> {
    e.item.as_deref().filter(|i| !i.is_empty())
}

fn linked(mut s: Step, link: Option<Link>) -> Step {
    s.link = link;
    s
}

/// A step whose `why` is already in its word.
fn quiet(mut s: Step) -> Step {
    s.why = None;
    s
}

fn queue_link(item: &str) -> Link {
    Link::to(Kind::Queue, item)
}

fn session_link(id: &str) -> Link {
    Link::to(Kind::Session, id)
}

/// The steps one event is: its action maps to a phase in `intake_steps`, `row_steps`,
/// `run_steps` or `item_steps`, the one table between them. An action that is no step of the
/// chain gives none.
fn steps_of(e: &Ev) -> Vec<Step> {
    intake_steps(e)
        .or_else(|| row_steps(e))
        .or_else(|| run_steps(e))
        .or_else(|| item_steps(e))
        .unwrap_or_default()
}

/// The gate's admission, for a row an agent filed.
fn admission(e: &Ev) -> Option<Step> {
    (e.lane == "agent").then(|| linked(toned(step(e, "gate", "admitted"), "ok"), row_link(e)))
}

fn opened(e: &Ev, id: &str) -> Step {
    linked(step(e, "row", format!("row {id} opened")), row_link(e))
}

/// Inbox and triage: a line captured, split, routed, filed, left or answered.
fn intake_steps(e: &Ev) -> Option<Vec<Step>> {
    let s = match e.verb.as_str() {
        "added" if CAPTURE_FROM.contains(&e.from.as_str()) => {
            step(e, "inbox", format!("captured from {}", e.from))
        }
        "split" => step(e, "inbox", "split into lines"),
        "joined" => step(e, "inbox", "a repeat joined it"),
        "moved" if CAPTURE_FROM.contains(&e.from.as_str()) => {
            step(e, "triage", format!("routed to {}", e.to))
        }
        "filed" => {
            let mut v = vec![step(e, "triage", format!("filed in {}", e.to))];
            v.extend(admission(e));
            v.extend(id_of(e).map(|i| quiet(opened(e, i))));
            return Some(v);
        }
        "dup" => linked(step(e, "triage", "duplicate of an open row"), row_link(e)),
        "left" => toned(step(e, "triage", "left for you"), "warn"),
        "asked" => toned(step(e, "triage", "asked you"), "warn"),
        "answered" => step(e, "triage", "answered"),
        "planned" => linked(step(e, "triage", "planned"), row_link(e)),
        "dropped" if id_of(e).is_none() => step(e, "triage", "dropped"),
        _ => return None,
    };
    Some(vec![s])
}

/// The gate and the board row: a row admitted, refused, opened, dropped, done or reopened.
fn row_steps(e: &Ev) -> Option<Vec<Step>> {
    let s = match e.verb.as_str() {
        "added" => {
            let mut v: Vec<Step> = admission(e).into_iter().collect();
            v.extend(id_of(e).map(|i| opened(e, i)));
            return Some(v);
        }
        "refused" if e.stage.as_deref() == Some("promote") => {
            toned(step(e, "row", "not promoted"), "warn")
        }
        "refused" => toned(step(e, "gate", "refused"), "bad"),
        "dropped" => linked(step(e, "row", "dropped"), row_link(e)),
        "done" => linked(toned(step(e, "row", "done"), "ok"), row_link(e)),
        "archived" => step(e, "row", "archived"),
        "reopened" => toned(step(e, "row", "reopened"), "warn"),
        "rehomed" => step(e, "row", format!("moved to {}", e.to)),
        "started" if e.stage.as_deref() != Some("dispatch") => step(e, "row", "started"),
        _ => return None,
    };
    Some(vec![s])
}

/// Dispatch and the session.
fn run_steps(e: &Ev) -> Option<Vec<Step>> {
    let s = match e.verb.as_str() {
        "started" => {
            let to_item = item_of(e).map(queue_link);
            let mut v = vec![linked(
                step(e, "dispatch", format!("started in {}", e.to)),
                to_item,
            )];
            if let Some(sid) = e.session_id.as_deref().filter(|s| !s.is_empty()) {
                let word = format!("session {}", short(sid));
                v.push(linked(
                    quiet(step(e, "session", word)),
                    Some(session_link(sid)),
                ));
            }
            return Some(v);
        }
        "reaped" => step(e, "dispatch", "reaped"),
        "settled" => step(e, "dispatch", "settled"),
        "parked" => toned(step(e, "session", "parked"), "warn"),
        "unparked" => step(e, "session", "unparked"),
        // `why` holds the claiming session's id.
        "item-claimed" => {
            let sid = e.why.as_ref().map(Shown::full).filter(|s| !s.is_empty())?;
            let word = format!("claimed by session {}", short(sid));
            linked(quiet(step(e, "session", word)), Some(session_link(sid)))
        }
        _ => return None,
    };
    Some(vec![s])
}

/// The queue item and its PR.
fn item_steps(e: &Ev) -> Option<Vec<Step>> {
    let s = match e.verb.as_str() {
        "item-added" => {
            let i = item_of(e)?;
            linked(
                step(e, "item", format!("queued as {i}")),
                Some(queue_link(i)),
            )
        }
        // `why` is "<from> -> <to> (<status>)": it is the whole step.
        "item-moved" => {
            let i = item_of(e)?;
            let w = e
                .why
                .as_ref()
                .map_or_else(|| format!("moved to {}", e.to), |w| w.full().to_string());
            linked(
                quiet(step(e, "item", format!("{i} {w}"))),
                Some(queue_link(i)),
            )
        }
        "item-cancelled" => {
            let i = item_of(e)?;
            let s = toned(step(e, "item", format!("{i} cancelled")), "warn");
            linked(s, Some(queue_link(i)))
        }
        "merged" => {
            let pr = e.pr.clone().unwrap_or_default();
            let sha = e.sha.as_deref().map(|s| format!(" at {}", short(s)));
            let word = format!("merged {pr}{}", sha.unwrap_or_default());
            linked(
                toned(step(e, "pr", word), "ok"),
                e.pr.as_deref().map(pr_link),
            )
        }
        "land-failed" => linked(
            toned(step(e, "pr", "landing failed"), "bad"),
            e.pr.as_deref().map(pr_link),
        ),
        "item-set" => {
            let pr = e.pr.as_deref().filter(|p| !p.is_empty())?;
            linked(quiet(step(e, "pr", format!("PR {pr}"))), Some(pr_link(pr)))
        }
        _ => return None,
    };
    Some(vec![s])
}

/// Whether the event joins its line by its words: the intake ones. A row's later events carry
/// the row's id and its words as the row now reads, which two rows of one title would share.
fn by_words(e: &Ev) -> bool {
    match e.verb.as_str() {
        "added" => CAPTURE_FROM.contains(&e.from.as_str()) || e.id.is_some(),
        "moved" => CAPTURE_FROM.contains(&e.from.as_str()),
        // A promote `refused` is a row's later event: it joins by the row's id.
        "refused" => e.stage.as_deref() != Some("promote"),
        "split" | "joined" | "filed" | "dup" | "left" | "asked" | "answered" | "planned" => true,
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
    if by_words(e) && !e.line().is_empty() {
        k.push(format!("line:{}", e.line()));
    }
    if let Some(i) = id_of(e) {
        k.push(format!("row:{i}"));
    }
    if let Some(i) = item_of(e) {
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
                p.n += s.n;
                p.last = p.last.max(s.last);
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
    if has("pr", &|s| s.word.full().starts_with("merged")) {
        return "landed";
    }
    if let Some(to) = item_to {
        // Where the item is; a finished one is `done`.
        match to {
            "running" => return "running",
            "review" => return "review",
            // An older host's move to `waiting` is a queued item an ask holds now.
            "queued" | "waiting" => return "queued",
            "done" => return "done",
            _ => {}
        }
    }
    if has("item", &|s| s.word.full().ends_with("cancelled")) {
        return "dropped";
    }
    let row_opened = has("row", &|s| s.word.full().ends_with("opened"));
    if has("row", &|s| s.word.full() == "done") {
        return "done";
    }
    if has("row", &|s| s.word.full() == "dropped")
        || has("triage", &|s| {
            s.word.full() == "dropped" || s.word.full().starts_with("duplicate")
        })
    {
        return "dropped";
    }
    if has("gate", &|s| s.tone == Some("bad")) && !row_opened {
        return "refused";
    }
    if has("triage", &|s| {
        s.word.full() == "left for you" || s.word.full() == "asked you"
    }) && !row_opened
    {
        return "left";
    }
    // The newest dispatch step says whether a session is still on it: reaped and settled end one.
    let live = steps
        .iter()
        .rev()
        .find(|s| s.phase == "dispatch")
        .is_some_and(|s| s.word.full().starts_with("started"));
    if live {
        return "running";
    }
    "filed"
}

/// What stopped the line, for the one that did not get through.
fn stopped(steps: &[Step], state: &str) -> Option<Shown> {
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
        Some(w) => Shown::note(&format!("{}: {}", s.word.full(), w.full())),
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
    // An event with no key (no words, id or item) joins nothing and is left out; the pairs keep
    // each root beside its event's index.
    let roots: Vec<(usize, usize)> = events
        .iter()
        .enumerate()
        .filter_map(|(n, (e, _))| joins.join(keys(e)).map(|r| (n, r)))
        .collect();
    // A join made after an event was placed moves its root: resolve every root at the end.
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for (n, r) in roots {
        groups.entry(joins.root(r)).or_default().push(n);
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
    l.steps.iter().any(|s| {
        matches!(s.phase, "inbox" | "triage" | "gate") || s.word.full().ends_with("opened")
    })
}

fn attention(state: &str) -> u8 {
    match state {
        "refused" => 0,
        "left" => 1,
        _ => 2,
    }
}

/// The id of a line with no board row: its folded words (`Ev::line`), cut to `ID_MAX` with a
/// short hash of the whole when cut, so two long briefs that share a start stay two ids.
fn words_id(folded: &str) -> String {
    use std::hash::{Hash, Hasher};
    if folded.chars().count() <= ID_MAX {
        return folded.to_string();
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    folded.hash(&mut h);
    format!("{}~{:04x}", clip(folded, ID_MAX), h.finish() as u16)
}

/// The join keys the events carry, oldest first; a chain step has none.
fn join_keys(evs: &[&(Ev, Vec<Step>)]) -> Vec<String> {
    (evs.iter().map(|(e, _)| e.line()))
        .filter(|k| !k.is_empty())
        .map(str::to_string)
        .collect()
}

fn line(events: &[(Ev, Vec<Step>)], members: &[usize]) -> Line {
    // The record is oldest first, so `members` already is.
    let evs: Vec<&(Ev, Vec<Step>)> = members.iter().map(|&n| &events[n]).collect();
    let fold_keys = join_keys(&evs);
    let steps = collapse(evs.iter().flat_map(|(_, s)| s.iter().cloned()).collect());
    let id = evs
        .iter()
        .find_map(|(e, _)| id_of(e).map(str::to_string))
        .unwrap_or_else(|| words_id(fold_keys.first().map_or("", String::as_str)));
    // The words as the row reads, else the first the line was seen as.
    let text = evs
        .iter()
        .find(|(e, _)| matches!(e.verb.as_str(), "filed" | "added") && e.id.is_some())
        .or_else(|| evs.first())
        .map_or(String::new(), |(e, _)| {
            clip(&plain(e.text.full()), LINE_MAX)
        });
    let project = evs
        .iter()
        .find_map(|(e, _)| match e.verb.as_str() {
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
                e.verb.as_str(),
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
        line: Shown::note(&text),
        project,
        state,
        reached,
        when: steps.iter().map(|s| s.last).max().unwrap_or(0),
        stopped: stopped(&steps, state),
        steps,
        fold_keys,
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
            errors: vec![Shown::note(&format!("notes log --days {days} --json: {e}"))],
        },
    }
}

/// The hours Flow's intake panel counts back from now.
pub const HOURS: usize = 12; // mechanism: the panel's height, a half day the table shows in one screen

/// One hour of intake: the lines that came in, what the gate did with them, and how many were
/// started and finished. Each line counts once per column, in the hour its first such step fell.
#[derive(Serialize, Debug, Clone, Default, PartialEq)]
pub struct Hour {
    /// Its start, in epoch seconds.
    pub at: i64,
    pub came_in: usize,
    pub admitted: usize,
    pub refused: usize,
    pub started: usize,
    pub done: usize,
}

/// Which steps a column counts, and the count it bumps.
type Mark = (fn(&Step) -> bool, fn(&mut Hour));

/// The last `n` hours up to `now`, newest first. A line came in at its capture, its gate step or
/// its row's opening (a line from before the window has none, and a sweep dropping old lines is
/// none, so neither is counted as new); it is done at its row's done or its PR's merge, whichever came first.
pub fn hours(lines: &[Line], now: i64, n: usize) -> Vec<Hour> {
    let top = now - now.rem_euclid(3600);
    let mut out: Vec<Hour> = (0..n as i64)
        .map(|i| Hour {
            at: top - i * 3600,
            ..Hour::default()
        })
        .collect();
    let marks: [Mark; 5] = [
        (
            |s| {
                (s.phase == "inbox" && s.word.full().starts_with("captured"))
                    || s.phase == "gate"
                    || (s.phase == "row" && s.word.full().ends_with("opened"))
            },
            |h| h.came_in += 1,
        ),
        (
            |s| s.phase == "gate" && s.word.full() == "admitted",
            |h| h.admitted += 1,
        ),
        (
            |s| s.phase == "gate" && s.tone == Some("bad"),
            |h| h.refused += 1,
        ),
        (
            |s| s.phase == "dispatch" && s.word.full().starts_with("started"),
            |h| h.started += 1,
        ),
        (
            |s| {
                (s.phase == "row" && s.word.full() == "done")
                    || (s.phase == "pr" && s.word.full().starts_with("merged"))
            },
            |h| h.done += 1,
        ),
    ];
    for l in lines {
        for (is, bump) in &marks {
            let Some(at) = l.steps.iter().filter(|s| is(s)).map(|s| s.at).min() else {
                continue;
            };
            let back = (top - (at - at.rem_euclid(3600))) / 3600;
            if let Some(h) = usize::try_from(back).ok().and_then(|i| out.get_mut(i)) {
                bump(h);
            }
        }
    }
    out
}

impl Row for Line {
    const COLUMNS: &'static [&'static str] = &["when", "state", "reached", "project", "line"];
    const STATES: &'static [&'static str] = STATES;
    const FACETS: &'static [&'static str] = &["state", "reached", "project"];
    const KEY: &'static [&'static str] = &["id"];
    const HIDE_EMPTY: bool = true;
    const PIN: &'static str = "id";
    const LEAD: &'static str = "line";
    const GLANCE: &'static [&'static str] = &["when", "state", "reached"];
    const STATUS: &'static str = "state";

    fn val(&self, col: &str) -> Val {
        let text = |s: &str| Val::Text(s.to_string());
        match col {
            "when" => Val::Num(self.when as f64),
            "state" => text(self.state),
            "reached" => text(self.reached),
            "project" => text(&self.project),
            "line" => text(self.line.full()),
            "id" => text(&self.id),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        self.state == state
    }

    /// The columns, the id and every step's words and reason, so a search for a refusal's reason or
    /// a queue item finds the line.
    fn text(&self) -> String {
        let steps = self
            .steps
            .iter()
            .flat_map(|s| [s.word.full(), s.why.as_ref().map_or("", Shown::full)]);
        [
            self.line.full(),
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

    fn tone(&self, chip: &str) -> Option<Level> {
        match chip {
            "refused" => Some(Level::Bad),
            "left" => Some(Level::Warn),
            _ => None,
        }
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

    /// One event as notes writes it: an intake or row write with no key gets it stamped.
    fn ev(ts: &str, json: &str) -> String {
        let line = format!(r#"{{"ts":"2026-11-30T{ts}-08:00",{json}}}"#);
        let mut v: serde_json::Value = serde_json::from_str(&line).unwrap();
        let keyed = matches!(v["stage"].as_str(), None | Some("intake" | "backlog"));
        if keyed && v.get("key").is_none() {
            v["key"] = agent_core::lines::fold_line(v["text"].as_str().unwrap()).into();
        }
        v.to_string()
    }

    /// One agent line from capture to merge, one the gate refused twice, one the triager left.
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
            ev("11:00:00", r##""action":"refused","from":"demo","lane":"agent","text":"check(watch): pool tripped","why":"demo is paused for intake","by":"fleet-bench","stage":"intake""##),
            ev("11:30:00", r##""action":"refused","from":"demo","lane":"agent","text":"check(watch): pool tripped","why":"demo is paused for intake","by":"fleet-bench","stage":"intake""##),
            ev("12:00:00", r##""action":"left","from":"outbox","text":"WHERE IS IT!!","why":"can't tell what it asks","by":"inbox-triage","stage":"intake""##),
            ev("12:00:01", r##""action":"sweep","from":"outbox","text":"inbox sweep","why":"moved 1","by":"inbox-triage","stage":"intake""##),
            "not json".to_string(),
        ]
        .join("\n")
    }

    #[test]
    fn each_hour_counts_what_came_in_what_the_gate_did_and_what_started_and_finished() {
        // The control: a line the sweep only dropped did not come in.
        let swept = ev(
            "12:10:00",
            r##""action":"dropped","from":"demo","text":"#agent an old flake line","why":"human: no flake lines","by":"human","stage":"intake""##,
        );
        let lines = build(&format!("{}\n{swept}", record()));
        assert!(lines.iter().any(|l| l.line.full().contains("old flake")));
        let door = lines.iter().find(|l| l.id == "de-1").unwrap();
        // 12:30 the same day: the record's lines fall in the 10:00, 11:00 and 12:00 hours.
        let now = door.steps[0].at + 9000;
        let got: Vec<[usize; 5]> = hours(&lines, now, 4)
            .iter()
            .map(|h| [h.came_in, h.admitted, h.refused, h.started, h.done])
            .collect();
        assert_eq!(
            got,
            [[0; 5], [1, 0, 1, 0, 0], [1, 1, 0, 1, 1], [0; 5]],
            "newest first; the refused line counts once though the gate refused it twice, and a line left or dropped with no capture in the window did not come in"
        );
        assert_eq!(hours(&lines, now, 4)[0].at % 3600, 0);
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
    fn a_keyed_capture_joins_its_filing_by_the_key_not_by_refolding_its_text() {
        let log = [
            ev("10:00:00", r##""action":"added","from":"outbox","text":"#agent repair the gate latch","key":"fix the door","by":"ar-1","stage":"intake""##),
            ev("10:00:31", r##""action":"filed","from":"demo","to":"demo","lane":"agent","text":"#agent fix the door","key":"fix the door","id":"de-1","by":"inbox-triage","stage":"intake""##),
        ]
        .join("\n");
        let lines = build(&log);
        assert_eq!(lines.len(), 1, "one line: {lines:?}");
        assert_eq!(lines[0].id, "de-1");
    }

    #[test]
    fn the_landed_line_has_every_phase_in_order_with_its_records_linked() {
        let l = &build(&record())[2];
        let path: Vec<(&str, &str)> = l.steps.iter().map(|s| (s.phase, s.word.full())).collect();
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
                ("item", "de-1 queued -> running"),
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
        assert_eq!(href("row").as_deref(), Some("#projects/rows/de-1"));
        assert_eq!(href("item").as_deref(), Some("#flow/de-1"));
        assert_eq!(href("pr"), Some(Link::to(Kind::PrRuns, "o/r#9").href()));
    }

    #[test]
    fn a_refusal_says_why_and_a_retried_one_is_one_step_with_a_count() {
        let l = &build(&record())[0];
        assert_eq!(l.steps.len(), 1);
        let s = &l.steps[0];
        assert_eq!((s.phase, s.n, s.tone), ("gate", 2, Some("bad")));
        assert_eq!(
            l.stopped.as_ref().map(Shown::full),
            Some("refused: demo is paused for intake")
        );
        assert!(s.last > s.at);
    }

    #[test]
    fn a_line_left_for_the_human_names_its_reason_and_tags_never_split_a_line() {
        let l = &build(&record())[1];
        assert_eq!(
            l.stopped.as_ref().map(Shown::full),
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
        let (rows, s) =
            crate::table::View::new::<Line>("paused for intake", "", "", "").summary(&lines);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].state, "refused");
        assert_eq!(s.total, 3);
        let (rows, _) = crate::table::View::new::<Line>("", "left", "", "").summary(&lines);
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn an_event_with_no_key_joins_no_line_and_shifts_no_other() {
        let log = [
            ev(
                "09:00:00",
                r##""action":"unparked","text":"","stage":"dispatch""##,
            ),
            record(),
        ]
        .join("\n");
        assert_eq!(build(&log), build(&record()));
    }

    #[test]
    fn two_long_briefs_that_share_a_start_get_two_ids() {
        let brief = "check(watch): ".to_string() + &"the pool tripped ".repeat(8);
        let a = words_id(&agent_core::lines::fold_line(&format!("{brief}on a")));
        let b = words_id(&agent_core::lines::fold_line(&format!("{brief}on b")));
        assert_ne!(a, b);
        assert_eq!(words_id("short one"), "short one");
    }

    #[test]
    fn a_settled_session_is_not_running_and_a_cancelled_item_is_dropped() {
        let head = [
            ev(
                "10:00:00",
                r##""action":"added","from":"outbox","text":"#agent fix it","stage":"intake""##,
            ),
            ev(
                "10:00:31",
                r##""action":"filed","from":"demo","to":"demo","lane":"agent","text":"#agent fix it","id":"de-9","by":"inbox-triage","stage":"intake""##,
            ),
            ev(
                "10:05:30",
                r##""action":"started","from":"demo","to":"lab:demo-1","text":"fix it","id":"de-9","stage":"dispatch","item":"de-9""##,
            ),
        ];
        let state = |tail: String| {
            let log = [head.join("\n"), tail].join("\n");
            build(&log)[0].state
        };
        assert_eq!(state(String::new()), "running");
        let settled = ev(
            "10:30:00",
            r##""action":"settled","text":"fix it","stage":"dispatch","item":"de-9""##,
        );
        assert_eq!(state(settled), "filed");
        let cancelled = ev(
            "10:30:00",
            r##""action":"item-cancelled","text":"fix it","stage":"queue","item":"de-9""##,
        );
        assert_eq!(state(cancelled), "dropped");
    }
}
