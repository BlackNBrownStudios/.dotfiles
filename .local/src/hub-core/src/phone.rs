//! The phone widget's rows: `hub phone --json`, published by `agent-mqtt-publish` and laid out by
//! home-config's `phone_widget.jinja`. Plain text and a level, no markup, so the layout lives in
//! one place. Needs come from `home::Home`, so the phone and the hub count the same rows and word
//! the same kind split (`Home::waiting`, `Home::parts`); the phone keeps no count of its own.
//!
//! The System block is not here: it is read in the cluster, so it still shows with this machine off.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde::Serialize;
use serde_json::Value;

use crate::home::{Home, Kind, Level};
use crate::infra::Infra;
use crate::projects::{Card, Projects};
use crate::queue::{done_today, DoneToday, Item, Queue};
use crate::text::cap;
use crate::vocab::Vocab;
use agent_core::fmt::{age, plural};

/// How much of an ask the oldest row keeps: "oldest 13h: " plus this fills one line at 4x4.
const ASK_MAX: usize = 44; // limit(size): bounds one ask shown on the widget
/// One whole widget line at 4x4: the oldest-ask row's "oldest 13h: " plus `ASK_MAX`.
const LINE_MAX: usize = 12 + ASK_MAX; // limit(size): bounds one widget line
/// How many projects the needs row names before the rest fold under "+N more".
const PROJECTS: usize = 3;
/// How many projects the Done section lists, busiest first, before the last folds the rest under "+N more": the widget is full
/// at 4x5, so Done is a head and these rows (`widget-preview.sh --check` in home-config says).
const DONE_PROJECTS: usize = 2;
/// How many in-flight projects the projects section lists under its head; the widget is full at
/// 4x4, so the rest fold into the head's count.
const CARDS: usize = 2;
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Row {
    pub level: Level,
    /// The section: red, error, needs, done, agents, queue, ci or projects. A section's first row is its head line,
    /// `Title: value`, and the widget bolds what is before the colon.
    pub head: &'static str,
    /// A line the widget shows as is: a string in the JSON, its words cleaned as a note's.
    #[serde(serialize_with = "crate::display::as_text")]
    pub text: crate::display::Shown,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Phone {
    /// The worst row: ok, warn or critical.
    pub state: &'static str,
    pub rows: Vec<Row>,
    /// When the fleet state these figures were counted from was written (its `generated_epoch`),
    /// None when it could not be read. Every host with `hub` publishes this document, so a reader
    /// takes the newest: a host off the fleet lease counts from a state file that stopped.
    pub as_of: Option<i64>,
    /// Home's Needs you card (`cards::needs`) for a chip that lays out figures, not rows: the
    /// waybar board chip's `H:`. None when the fleet state could not be read, as the rows.
    pub needs: Option<crate::cards::Card>,
}

/// What `build` reads besides Home, all gathered by the caller.
pub struct Inputs<'a> {
    pub state: &'a Value,
    pub queue: Option<&'a Queue>,
    pub infra: Option<&'a Infra>,
    /// The project cards (`projects::gather`), the ones the waybar chip and the hub draw.
    pub projects: Option<&'a Projects>,
    /// The project of each PR merged today, from the day-log record (`merged_today`).
    pub merged: Option<Vec<String>>,
    /// The work chain's six counts (`chain::Chain::live`): the Queue section's first line. None
    /// reads "not read", never a made-up zero.
    pub chain: Option<&'a crate::chain::Chain>,
    pub now: i64,
}

fn row(level: Level, head: &'static str, text: impl Into<String>) -> Row {
    Row {
        level,
        head,
        text: crate::display::Shown::note(&text.into()),
    }
}

/// `n word` for each count above zero, joined: "22 asks, 6 sessions".
fn counted(parts: &[(usize, &str, &str)]) -> String {
    let said: Vec<String> = parts
        .iter()
        .filter(|(n, _, _)| *n > 0)
        .map(|(n, one, many)| format!("{n} {}", if *n == 1 { one } else { many }))
        .collect();
    said.join(", ")
}

/// A repo's name as read aloud: `.dotfiles` is dotfiles.
fn repo(name: &str) -> &str {
    name.trim_start_matches('.')
}

/// The repos whose nightly on main is red: agent work Home routes off Needs you (`Kind::owner`),
/// so the Main red card and the phone's red row name it.
pub fn red_repos(home: &Home) -> Vec<&str> {
    home.routed
        .iter()
        .filter(|n| n.kind == Kind::Nightly)
        .map(|n| repo(&n.project))
        .collect()
}

/// The Needs you rows: Home's one count and its one kind split (`Home::waiting`, `Home::parts`),
/// then where the rows sit and the oldest wait.
fn needs(home: &Home, now: i64) -> Vec<Row> {
    let count = home.waiting().count;
    if count == 0 {
        return vec![row(Level::Ok, "needs", "Needs you: nothing")];
    }
    let split: Vec<String> = home
        .parts()
        .iter()
        .map(|(label, n)| format!("{label} {n}"))
        .collect();
    let mut out = vec![row(
        Level::Warn,
        "needs",
        format!("Needs you: {count} ({})", split.join(", ")),
    )];

    let mut by: BTreeMap<&str, usize> = BTreeMap::new();
    for n in &home.needs {
        let p = if n.project.is_empty() {
            "other"
        } else {
            repo(&n.project)
        };
        *by.entry(p).or_default() += 1;
    }
    let mut by: Vec<(&str, usize)> = by.into_iter().collect();
    by.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let mut named: Vec<String> = by
        .iter()
        .take(PROJECTS)
        .map(|(p, n)| format!("{p} {n}"))
        .collect();
    if by.len() > PROJECTS {
        named.push(format!("+{} more", by.len() - PROJECTS));
    }
    out.push(row(Level::Ok, "needs", named.join(", ")));

    if let Some((since, n)) = home
        .needs
        .iter()
        .filter_map(|n| n.since.map(|s| (s, n)))
        .min_by_key(|(s, _)| *s)
    {
        let line = format!(
            "oldest {}: {}",
            age(now - since),
            cap(n.text.full(), ASK_MAX)
        );
        out.push(row(Level::Ok, "needs", line));
    }
    out
}

/// "14 overdue (longest phase open 21h), next done 10:12", from the sessions still live: overdue
/// is fleet-sessions' verdict on each (`overdue`, the shepherd's rule), never a past ETA.
fn etas(state: &Value, now: i64) -> Option<String> {
    let vocab = Vocab::from_state(state);
    let live: Vec<&Value> = state["sessions"]
        .as_array()?
        .iter()
        .filter(|s| vocab.in_progress(s["bucket"].as_str().unwrap_or("")))
        .collect();
    let late: Vec<i64> = live
        .iter()
        .filter_map(|s| s["overdue"]["age_min"].as_i64())
        .collect();
    let mut said = vec![];
    if let Some(longest) = late.iter().max() {
        said.push(format!(
            "{} overdue (longest phase open {})",
            late.len(),
            age(longest * 60)
        ));
    }
    if let Some(next) = live
        .iter()
        .filter_map(|s| s["eta_epoch"].as_i64())
        .filter(|e| *e >= now)
        .min()
    {
        let at = chrono::DateTime::from_timestamp(next, 0)?.with_timezone(&chrono::Local);
        said.push(format!("next done {}", at.format("%H:%M")));
    }
    (!said.is_empty()).then(|| said.join(", "))
}

/// The value of `name` for `kpi` (and `window`, when it has one) in the bench series.
pub(crate) fn kpi(infra: &Infra, name: &str, kpi: &str, window: &str) -> Option<f64> {
    infra
        .get("bench")
        .iter()
        .find(|s| {
            s.label("__name__") == name && s.label("kpi") == kpi && s.label("window") == window
        })
        .and_then(|s| s.value)
}

fn agents(i: &Inputs) -> Vec<Row> {
    let Some(c) = i.state["counts"].as_object() else {
        return vec![];
    };
    let n = |k: &str| c.get(k).and_then(Value::as_u64).unwrap_or(0) as usize;
    let mut head = format!("Agents: {} working", n("WORKING"));
    // CHAT (the human's own conversation) and PARKED are not attention, so the phone leaves them out.
    let rest = counted(&[(n("STALLED"), "stalled", "stalled")]);
    if !rest.is_empty() {
        head += &format!(", {rest}");
    }
    let level = if n("STALLED") > 0 {
        Level::Warn
    } else {
        Level::Ok
    };
    let mut out = vec![row(level, "agents", head)];

    let infra = i.infra.filter(|x| x.ok);
    if let Some(line) = etas(i.state, i.now) {
        out.push(row(Level::Ok, "agents", line));
    }
    // One line; the rows are on Home (dashboards rule 2). fleet-bench judges, vitals words it. With
    // no gauges there is nothing to flag here: Home says it has no reading.
    let vitals = infra.and_then(crate::vitals::read);
    if let Some(v) = vitals.filter(|v| !v.all_ok && !v.rows.is_empty()) {
        out.push(row(Level::Warn, "agents", format!("Vitals: {}", v.line)));
    }
    out
}

/// What got done today, by project: the queue items closed since local midnight
/// (`queue::done_today`, the rule the waybar chip counts by) and the PRs merged (the day-log
/// record). The one count the phone's Done section and the Done today card (`cards::done`) show,
/// so the two cannot disagree. Each source counts only when it was read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Done {
    /// The items closed today over every project (`Queue::done_today`); None when `agent-queue
    /// list` could not be read, which is not the same as none done.
    pub items: Option<DoneToday>,
    /// The PRs merged today; None with no day-log record.
    pub prs: Option<usize>,
    /// Each project with something done, busiest first: its items and its PRs.
    pub by: Vec<(String, DoneToday, usize)>,
}

impl Done {
    /// None when neither source could be read.
    pub fn read(queue: Option<&Queue>, merged: Option<&[String]>, now: i64) -> Option<Done> {
        let midnight = crate::text::local_day_start(now);
        let items: Option<BTreeMap<&str, DoneToday>> = queue.filter(|q| q.list_read()).map(|q| {
            let mut by: BTreeMap<&str, Vec<&Item>> = BTreeMap::new();
            for x in &q.items {
                let p = if x.project.is_empty() {
                    "other"
                } else {
                    repo(&x.project)
                };
                by.entry(p).or_default().push(x);
            }
            by.into_iter()
                .map(|(p, v)| (p, done_today(v, midnight)))
                .filter(|(_, d)| d.shipped + d.checks > 0)
                .collect()
        });
        if items.is_none() && merged.is_none() {
            return None;
        }
        let mut by: BTreeMap<&str, (DoneToday, usize)> = BTreeMap::new();
        for (p, d) in items.iter().flatten() {
            by.entry(p).or_default().0 = *d;
        }
        for p in merged.into_iter().flatten() {
            by.entry(repo(p)).or_default().1 += 1;
        }
        let mut by: Vec<(String, DoneToday, usize)> = by
            .into_iter()
            .map(|(p, (d, m))| (p.to_string(), d, m))
            .collect();
        by.sort_by_key(|(name, d, m)| (std::cmp::Reverse(d.shipped + d.checks + m), name.clone()));
        Some(Done {
            // The whole queue's one figure, not a sum of the projects: a slug closed under two
            // project names counts once.
            items: queue.and_then(|q| q.done_today(now)),
            prs: merged.map(<[String]>::len),
            by,
        })
    }

    /// One project's counts as its row says them: "30 shipped, 2 checks, 25 PRs".
    pub fn said(d: &DoneToday, prs: usize) -> String {
        counted(&[
            (d.shipped, "shipped", "shipped"),
            (d.checks, "check", "checks"),
            (prs, "PR", "PRs"),
        ])
    }
}

/// "Done today: 40 shipped, 12 checks, 33 PRs merged", then one line per project, busiest first:
/// "unity-core-playground 30 shipped, 2 checks, 25 PRs", the last ending ", +3 more" when there are
/// others. The head's shipped and checks are `Queue::done_today`, the one figure the Done today
/// card and the waybar chip show; each project's line applies the same rule to that project's
/// items alone, so a slug closed under two project names counts once in the head and once in each
/// line. All of it is `Done`'s; with neither of its sources read there is no section.
fn done(i: &Inputs) -> Vec<Row> {
    let Some(d) = Done::read(i.queue, i.merged.as_deref(), i.now) else {
        return vec![];
    };
    let mut head = vec![];
    if let Some(t) = d.items {
        head.push(format!("{} shipped", t.shipped));
        head.push(plural(t.checks, "check", "checks"));
    }
    if let Some(n) = d.prs {
        head.push(plural(n, "PR merged", "PRs merged"));
    }
    let mut out = vec![row(
        Level::Ok,
        "done",
        format!("Done today: {}", head.join(", ")),
    )];
    let shown = d.by.len().min(DONE_PROJECTS);
    for (k, (name, t, m)) in d.by.iter().take(shown).enumerate() {
        // The fold rides on the last row, so the section stays a head and `DONE_PROJECTS` lines.
        let fold = if k + 1 == shown && d.by.len() > shown {
            format!(", +{} more", d.by.len() - shown)
        } else {
            String::new()
        };
        let tail = format!(" {}{fold}", Done::said(t, *m));
        let room = LINE_MAX.saturating_sub(tail.chars().count());
        out.push(row(Level::Ok, "done", format!("{}{tail}", cap(name, room))));
    }
    out
}

/// "Chain: Inbox 1448 Board 13 Up next 49 Running 27 On a PR 18 Done today 10", the six counts of the Home head
/// (`chain::Chain`, no icon font on the phone), then one detail line: the oldest queued item's
/// wait and what a PR costs, "oldest waited 37h, $4.24 per PR (28d $5.90)". What the queue
/// delivered today is the Done section's. The cost stands without the queue.
fn queue(i: &Inputs) -> Vec<Row> {
    let mut out = vec![];
    let mut said = vec![];
    match i.chain {
        Some(c) if !c.nodes.is_empty() => {
            let level = if c.nodes.iter().any(|n| n.tone == crate::vocab::Level::Bad) {
                Level::Warn
            } else {
                Level::Ok
            };
            out.push(row(level, "queue", format!("Chain: {}", c.joined(true))));
        }
        // A queue that was read with no chain beside it is a chain that could not be.
        _ if i.queue.is_some() => out.push(row(Level::Nodata, "queue", "Chain: not read")),
        _ => {}
    }
    if let Some(q) = i.queue {
        let sitting = q.stats.as_ref().and_then(|s| s.sitting.as_ref());
        if let Some(o) = sitting.and_then(|s| s.oldest_runnable.first()) {
            said.push(format!("oldest waited {}", age(o.minutes * 60)));
        }
    }
    if let Some(inf) = i.infra.filter(|x| x.ok) {
        if let Some(w) = kpi(inf, "agent_bench_kpi", "cost_per_pr", "7d") {
            let month = kpi(inf, "agent_bench_kpi", "cost_per_pr", "28d")
                .map_or(String::new(), |m| format!(" (28d ${m:.2})"));
            said.push(format!("${w:.2} per PR{month}"));
        }
    }
    if !said.is_empty() {
        out.push(row(Level::Ok, "queue", said.join(", ")));
    }
    out
}

/// One card as the widget says it: "agent-runtime at risk, 21/84 due 11-22, 4 running", its
/// state first (`projects::state`), the window after it when there is one. Past
/// `LINE_MAX` the counts shorten to "11 run, 1 wait", and then only the name is capped, so the
/// state, window and counts always show.
fn project(c: &Card) -> String {
    let lead = crate::projects::state_says(c);
    let rest = |run: &str, wait: &str| {
        let mut s = format!(" {lead}");
        if !c.running.is_empty() {
            s += &format!(", {} {run}", c.running.len());
        }
        if c.waiting > 0 {
            s += &format!(", {} {wait}", c.waiting);
        }
        s
    };
    let mut tail = rest("running", "waiting");
    if c.project.chars().count() + tail.chars().count() > LINE_MAX {
        tail = rest("run", "wait");
    }
    let room = LINE_MAX.saturating_sub(tail.chars().count());
    format!("{}{tail}", cap(&c.project, room))
}

/// "Projects: 4 in flight of 25", then the first `CARDS` in flight, one line each, in the
/// cards' own order (in flight first); the head's count says how many more there are. Nothing in
/// flight is the head line alone, since a green section is one line.
fn projects(p: &Projects) -> Vec<Row> {
    let flying: Vec<&Card> = p.cards.iter().filter(|c| c.in_flight()).collect();
    if p.cards.is_empty() {
        return vec![];
    }
    let mut out = vec![row(
        Level::Ok,
        "projects",
        if flying.is_empty() {
            format!("Projects: nothing in flight of {}", p.cards.len())
        } else {
            format!("Projects: {} in flight of {}", flying.len(), p.cards.len())
        },
    )];
    out.extend(flying.iter().take(CARDS).map(|c| {
        let hue = crate::projects::state_level(&c.state).map_or(Level::Ok, Level::from);
        row(hue, "projects", project(c))
    }));
    out
}

/// "CI: 4 running, 3 queued, 12/12 up, aws-burst-1 offline, 1 no runner": the glance the bar and the Infra
/// tab read, red only while a runner is down or a queued job has no runner (`Glance::alert`),
/// naming what is down. With no runner read it still says what runs and waits, at no verdict
/// (`-/- up`); no row only when there is nothing to say. With GitHub's reads failed
/// (`Glance::unread`) the count is its words, "CI: GitHub rate-limited until 16:35", at warn.
fn ci(infra: &Infra) -> Option<Row> {
    let g = &infra.ci.glance;
    if g.alert == Level::Nodata && g.busy == 0 && g.queued == 0 && g.unread.is_none() {
        return None;
    }
    // A failed GitHub read leaves no job count: say why in the counts' place, never "0 running".
    let mut said = match &g.unread {
        Some(why) => vec![format!("CI: {why}")],
        None => vec![format!("CI: {} running", g.busy)],
    };
    if g.unread.is_none() && g.queued > 0 {
        said.push(format!("{} queued", g.queued));
    }
    said.push(format!("{} up", g.up_line()));
    let mut down: Vec<&str> = g
        .down
        .iter()
        .map(|d| d.host.as_str())
        .filter(|h| !h.is_empty())
        .collect();
    down.dedup();
    if !down.is_empty() {
        said.push(format!("{} offline", down.join(", ")));
    }
    // The other red: a queued kind no online runner holds the label for (`Ci::red`).
    if !infra.ci.red.is_empty() {
        said.push(format!("{} no runner", infra.ci.red.len()));
    }
    let level = match (&g.unread, g.alert) {
        (Some(_), Level::Ok | Level::Nodata) => Level::Warn,
        (_, l) => l,
    };
    Some(row(level, "ci", said.join(", ")))
}

/// The rows, most urgent first. A section with nothing to say is one line or none, and what could
/// not be read is a row of its own, so a short view never reads as an all-clear.
pub fn build(home: &Home, i: &Inputs) -> Phone {
    let mut rows = vec![];
    let nightly = red_repos(home);
    if !nightly.is_empty() {
        rows.push(row(
            Level::Red,
            "red",
            format!("main red: {}", nightly.join(", ")),
        ));
    }
    rows.extend(
        home.errors
            .iter()
            .map(|e| row(Level::Warn, "error", cap(e.full(), ASK_MAX))),
    );
    if !i.state.is_null() {
        rows.extend(needs(home, i.now));
    }
    rows.extend(done(i));
    rows.extend(agents(i));
    rows.extend(queue(i));
    rows.extend(i.infra.filter(|x| x.ok).and_then(ci));
    rows.extend(i.projects.map(projects).unwrap_or_default());
    let worst = |l: Level| rows.iter().any(|r| r.level == l);
    let state = if worst(Level::Red) {
        "critical"
    } else if worst(Level::Warn) {
        "warn"
    } else {
        "ok"
    };
    Phone {
        state,
        rows,
        as_of: i.state["generated_epoch"].as_i64(),
        needs: (!i.state.is_null()).then(|| crate::cards::needs(home)),
    }
}

/// The project of each PR merged today, from the day-log record (`DAYLOG_DIR`); None when there
/// is no record yet.
pub fn merged_today() -> Option<Vec<String>> {
    let day = chrono::Local::now().format("%F");
    merged_in(&crate::boards::daylog_dir().join(format!("{day}.json")))
}

/// The last record read, by path and modification time: the Done card reads it on every
/// `/widget.json` hit (about every 30 s) and the record is rewritten far less often, so a hit
/// with no new record costs one stat, not a parse of the day's PRs.
type Kept = Option<(PathBuf, SystemTime, Option<Vec<String>>)>;
static MERGED: Mutex<Kept> = Mutex::new(None);

fn merged_in(path: &Path) -> Option<Vec<String>> {
    let at = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
    let mut kept = MERGED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((p, t, v)) = kept.as_ref() {
        if p == path && *t == at {
            return v.clone();
        }
    }
    let read = || -> Option<Vec<String>> {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
        Some(
            v["merged"]
                .as_array()?
                .iter()
                .map(crate::boards::pr_project)
                .collect(),
        )
    };
    let v = read();
    *kept = Some((path.to_path_buf(), at, v.clone()));
    v
}

#[cfg(test)]
mod tests;
