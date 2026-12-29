//! One session's page on both surfaces: everything joined to it, each part read from the store
//! that owns it, as label and text so a surface only draws. The session comes from a
//! `session_table` row; on top of that the queue item (`agent-queue show`), its board row (`notes
//! board`), its budget (the shepherd's, `shepherd::size_of`, in process), the asks its session filed (agent-ask's store,
//! by `claude_session`), the shepherd's ledger file for it and, once it has ended, its outcome
//! card, and for a canary run its grade (`fleet-bench canary verdict <run> --json`, so the scoring
//! stays in fleet-bench). The transcript is not part of the read (dashboards rule 10): it loads when it is opened,
//! and only its model and skill counts are taken here, for the Model and Skills parts, on the host
//! that wrote it when the file is not on this disk.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Serialize;
use serde_json::Value;

use crate::boards;
use crate::display::Shown;
use crate::home::str_of;
use crate::links::{Kind, Link};
use crate::outcomes;
use crate::queue::{self, Item};
use crate::reading;
use crate::reds;
use crate::session_actions::{argv, Runner};
use crate::session_table::{self, SessionRow, Source};
use crate::shepherd::Reader;
use crate::tasks;
use crate::text::{cap, headline, TITLE_MAX};
use crate::transcript::GONE_EXIT;
use agent_core::transcript::{self, Uses};

/// What a page says when its outcome card has not been written, for a session that has ended.
pub const NO_CARD: &str = "No outcome card yet: the nightly run writes it.";
/// What `agentctl-session-outcomes card` says, on exit 1, for a session with no card yet.
const NO_ROW: &str = "no outcome row";
/// How many skills or models a part names before it says how many more.
const COUNTED: usize = 4;
/// What `fleet-bench canary verdict` says, on exit 1, for a run with no score row yet.
const NO_SCORE: [&str; 2] = ["has no score", "no run is scored yet"];
/// How much of the oracle's reason a Canary part shows, scrubbed; the whole log is fleet-bench's.
const CANARY_REASON_MAX: usize = 200; // mechanism: one line of the page, the log keeps the rest

/// One labelled line of the page.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Part {
    pub label: &'static str,
    /// The fact, kept as written: it names ids and paths a reader acts on.
    pub text: Shown,
    /// Where the fact has its home, drawn as its href (`hub_core::links`).
    pub link: Option<Link>,
    /// It needs attention, so it shows amber.
    pub warn: bool,
}

impl Part {
    pub fn new(label: &'static str, text: impl AsRef<str>) -> Part {
        Part {
            label,
            text: Shown::note_lines(text.as_ref()),
            ..Part::default()
        }
    }

    pub fn link(self, to: Link) -> Part {
        Part {
            link: Some(to),
            ..self
        }
    }

    pub fn warn(self, warn: bool) -> Part {
        Part { warn, ..self }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SessionPage {
    /// The session's name on its head: its target, else a short id or its item.
    #[serde(rename = "name")]
    pub head_id: String,
    pub session_id: String,
    pub target: String,
    pub bucket: String,
    pub task: Shown,
    /// `3m idle` while it lives, else how it ended.
    pub idle: Shown,
    pub parts: Vec<Part>,
    /// The outcome card as written (markdown, drawn whole), or `NO_CARD`; empty while the
    /// session lives.
    #[serde(rename = "outcome")]
    pub card_md: String,
    /// `<source>: <why>` for each source that could not be read.
    pub errors: Vec<Shown>,
    /// What the page's session actions read from the fleet state, flat beside the rest.
    #[serde(flatten)]
    pub now: Now,
}

/// A session as the fleet state document has it now.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Now {
    /// Whether it is live (in the state document), and so takes the session rows of the action
    /// table; an ended one takes only a resume.
    pub live: bool,
    /// Its fact, which a mark or an escalation is checked against: a page sends it back as is.
    #[serde(rename = "fact")]
    pub state_fact: String,
    /// Its labels (`fleet-sessions label`), in the order set.
    pub labels: Vec<String>,
}

impl Now {
    /// Read off its state row, or the empty Now of a session with none.
    pub fn of(live: Option<&Value>) -> Now {
        let Some(s) = live else {
            return Now::default();
        };
        Now {
            live: true,
            state_fact: known(&s["fact"]).unwrap_or("").to_string(),
            labels: s["labels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect(),
        }
    }
}

/// The page's outcome text: the card, why it could not be read, or that none is written yet.
fn outcome_text(
    card: Option<Result<String, String>>,
    ended: bool,
    fail: &mut impl FnMut(&str, String),
) -> String {
    match card {
        Some(Ok(c)) => c,
        Some(Err(e)) if !e.contains(NO_ROW) => {
            fail("outcome card", e);
            "could not be read".to_string()
        }
        _ if ended => NO_CARD.to_string(),
        _ => String::new(),
    }
}

/// The row a page id names: a session id, a live row's target or an ended row's item.
pub fn find<'a>(rows: &'a [SessionRow], id: &str) -> Option<&'a SessionRow> {
    if id.is_empty() {
        return None;
    }
    rows.iter()
        .find(|r| r.session_id == id || r.key == id)
        .or_else(|| rows.iter().find(|r| r.target == id || r.slug == id))
}

/// A session past the table's window has no row, but its outcome card still names it.
fn old_row(id: &str, card: &str) -> SessionRow {
    SessionRow {
        key: id.to_string(),
        bucket: "DONE".into(),
        task: Shown::name(&headline(card).0),
        session_id: id.to_string(),
        ended: "ended".into(),
        source: Source::Outcome,
        done: true,
        ..SessionRow::default()
    }
}

/// The page for `id`, or None when nothing names it. `shepherd` reads the shepherd's ledger. A source that fails leaves its part saying so and its reason in `errors`.
pub fn read(
    runner: &dyn Runner,
    shepherd: &Reader,
    id: &str,
    rows: &[SessionRow],
    state: &[Value],
    registry: &Path,
) -> Option<SessionPage> {
    let row = find(rows, id);
    let sid = row.map_or(id, |r| r.session_id.as_str());
    let ended = row.is_none_or(|r| r.source != Source::Live);
    let card = (ended && !sid.is_empty()).then(|| outcomes::card(runner, sid));
    let row = match row {
        Some(r) => r.clone(),
        None => old_row(id, card.as_ref()?.as_ref().ok()?),
    };
    let live = state.iter().find(|s| {
        row.source == Source::Live
            && (s["target"] == row.target.as_str()
                || (!sid.is_empty() && s["session_id"] == row.session_id.as_str()))
    });
    let mut errors = vec![];
    let mut fail = |source: &str, why: String| errors.push(format!("{source}: {why}"));
    let item = item_of(runner, &row.slug, &mut fail);
    let words = item.as_ref().map(|i| i.item_text.as_str());
    let budget = words.map(budget);
    let board = item
        .as_ref()
        .and_then(|i| i.board_row())
        .map(|(p, id)| board_parts(runner, p, id, &mut fail));
    let (board, epic) = board.map_or((None, None), |(b, e)| (Some(b), e));
    let project = item
        .as_ref()
        .map(|i| i.project.as_str())
        .filter(|p| !p.is_empty())
        .or_else(|| known(&live?["project"]));
    let asks = if row.session_id.is_empty() {
        Some(vec![])
    } else {
        asks(runner, &row.session_id)
    };
    let uses = uses_of(runner, registry, &row.session_id);
    let canary = item
        .as_ref()
        .and_then(|i| canary_part(runner, i, &mut fail));
    let mut parts = vec![
        item_part(&row, item.as_ref(), live),
        match project {
            Some(p) => Part::new("Project", p).link(Link::to(Kind::Project, p)),
            None => Part::new("Project", "-"),
        },
        board.unwrap_or_else(|| match &item {
            None if !row.slug.is_empty() => Part::new("Board row", "could not be read").warn(true),
            _ => Part::new("Board row", "no board row"),
        }),
        epic.unwrap_or_else(|| Part::new("Epic", "no epic")),
    ];
    parts.extend(work_parts(&row, live, item.as_ref(), canary));
    parts.extend([
        spend_part(&row, budget.as_ref()),
        account_part(&row),
        model_part(&uses),
        lane_part(&row),
        skills_part(&uses),
        asks_part(asks.as_deref()),
        shepherd_part(&Ledger::read(shepherd.ledger(), &row.session_id), live),
    ]);
    if let Err(e) = &uses {
        fail("transcript", e.why.clone());
    }
    let outcome = outcome_text(card, ended, &mut fail);
    Some(SessionPage {
        head_id: name(&row),
        session_id: row.session_id.clone(),
        target: row.target.clone(),
        bucket: row.bucket.clone(),
        task: row.task.clone(),
        idle: Shown::sub(&idle(&row)),
        parts,
        card_md: outcome,
        errors: Shown::notes(errors),
        now: Now::of(live),
    })
}

/// The row's queue item, None for a row with none or one that could not be read (said in `fail`).
fn item_of(runner: &dyn Runner, slug: &str, fail: &mut dyn FnMut(&str, String)) -> Option<Item> {
    if slug.is_empty() {
        return None;
    }
    queue::show(runner, slug)
        .map_err(|e| fail("agent-queue", e))
        .ok()
}

fn name(r: &SessionRow) -> String {
    if !r.target.is_empty() {
        r.target.clone()
    } else if !r.slug.is_empty() {
        r.slug.clone()
    } else {
        r.session_id.chars().take(8).collect()
    }
}

fn idle(r: &SessionRow) -> String {
    if r.ended.is_empty() {
        r.idle_min.map_or(String::new(), |m| {
            format!("{} idle", agent_core::fmt::dur_min(Some(m)))
        })
    } else {
        r.ended.clone()
    }
}

fn item_part(r: &SessionRow, item: Option<&Item>, live: Option<&Value>) -> Part {
    let label = "Queue item";
    let Some(i) = item else {
        return if r.slug.is_empty() {
            Part::new(label, "no queue item")
        } else {
            Part::new(label, format!("{} (could not be read)", r.slug)).warn(true)
        };
    };
    let state = serde_json::to_value(i.state).ok();
    let mut said = vec![state.as_ref().and_then(Value::as_str).unwrap_or("-")];
    said.extend(Some(i.priority.as_str()).filter(|p| !p.is_empty()));
    said.extend(i.status.as_deref().filter(|s| *s != "ok"));
    if live.is_some_and(|s| s["item"]["is"] == "moved") {
        said.push("moved on from this session");
    }
    Part::new(label, format!("{} ({})", i.slug, said.join(", ")))
        .link(Link::to(Kind::Queue, &i.slug))
}

/// `<project>:<id>`'s row, open or closed, and the epic its `#of/` tag names.
fn board_parts(
    runner: &dyn Runner,
    project: &str,
    id: &str,
    fail: &mut dyn FnMut(&str, String),
) -> (Part, Option<Part>) {
    let label = "Board row";
    let named = format!("{project} {id}");
    let (part, epic) = match tasks::feed(runner) {
        Ok(f) => match f.row(project, id) {
            Some(r) => {
                let epic = r.parent.as_deref().map(|e| {
                    let title = f
                        .row(project, e)
                        .map(|x| format!(" \"{}\"", cap(&x.row_text, TITLE_MAX)))
                        .unwrap_or_default();
                    Part::new("Epic", format!("{e}{title}")).link(Link::to(Kind::Row, e))
                });
                let text = format!("{named} \"{}\" ({})", cap(&r.row_text, TITLE_MAX), r.state);
                (Part::new(label, text), epic)
            }
            None => (
                Part::new(label, format!("{named} (not on the board)")),
                None,
            ),
        },
        Err(e) => {
            fail("notes board", e);
            (
                Part::new(label, format!("{named} (could not be read)")).warn(true),
                None,
            )
        }
    };
    (part.link(Link::to(Kind::Row, id)), epic)
}

fn known(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty() && *s != "-")
}

/// The session's plan file: the one fleet-sessions names, else its item's.
fn plan_file<'a>(live: Option<&'a Value>, item: Option<&'a Item>) -> Option<&'a str> {
    live.and_then(|s| known(&s["plan_file"]))
        .or_else(|| item.and_then(|i| i.extra.get("plan")).and_then(known))
}

/// The parts of the work itself, in reading order: the plan and each open phase, the worktree, the
/// PR and CI, then the canary verdict when the item has one.
fn work_parts(
    r: &SessionRow,
    live: Option<&Value>,
    item: Option<&Item>,
    canary: Option<Part>,
) -> Vec<Part> {
    let mut parts = vec![plan_part(live, item)];
    parts.extend(phase_parts(live, item));
    parts.extend([
        worktree_part(live, item),
        pr_part(r, live, item),
        ci_part(r, live, item),
    ]);
    parts.extend(canary);
    parts
}

fn plan_part(live: Option<&Value>, item: Option<&Item>) -> Part {
    let label = "Plan";
    let file = plan_file(live, item);
    let mut text = file.map_or_else(
        || "no plan file".to_string(),
        |f| agent_core::paths::tilde(Path::new(f)),
    );
    if let Some(s) = live {
        if let (Some(d), Some(t)) = (s["phases_done"].as_i64(), s["phases_total"].as_i64()) {
            text += &format!("  phases {d}/{t}");
        }
        if let Some(n) = known(&s["next_phase"]) {
            let name = n.split_once(": ").map_or(n, |(name, _)| name);
            text += &format!(", next: {name}");
        }
    }
    Part::new(label, text)
}

/// A live session's open phases, one part each, read from its plan by the one checklist parser
/// (`fleet::plans`), with no times: nothing guesses when a phase lands.
fn phase_parts(live: Option<&Value>, item: Option<&Item>) -> Vec<Part> {
    let Some(file) = live.and(plan_file(live, item)) else {
        return vec![];
    };
    fleet_tools::plans::phases(file, true)
        .into_iter()
        .filter(|ph| ph.state == "open" && !ph.name.is_empty())
        .map(|ph| Part::new("Open phase", ph.name))
        .collect()
}

fn worktree_part(live: Option<&Value>, item: Option<&Item>) -> Part {
    let label = "Worktree";
    let Some(s) = live else {
        return match item.and_then(|i| i.session.as_deref()) {
            Some(t) => Part::new(label, format!("not recorded, it ran in tmux {t}")),
            None => Part::new(label, "not recorded"),
        };
    };
    let mut text = agent_core::paths::tilde(Path::new(str_of(s, "cwd")));
    if let Some(b) = known(&s["branch"]) {
        text += &format!("  branch {b}");
    }
    let count = |k: &str| s[k].as_i64().filter(|n| *n > 0);
    let mut git = vec![];
    git.extend(count("ahead").map(|n| format!("{n} ahead")));
    git.extend(count("behind").map(|n| format!("{n} behind")));
    git.extend(count("dirty").map(|n| format!("{n} dirty")));
    let conflicts = s["conflicts"].as_bool().unwrap_or(false);
    if conflicts {
        git.push("conflicts".into());
    }
    if !git.is_empty() {
        text += &format!(", {}", git.join(", "));
    }
    Part::new(label, text).warn(conflicts)
}

/// The PR's URL: the repo fleet-sessions read it from, else the queue item's `<repo>#<n>`.
pub(crate) fn pr_url(number: &str, live: Option<&Value>, item: Option<&Item>) -> Option<String> {
    let listed = live
        .and_then(|s| s["prs"].as_array())
        .into_iter()
        .flatten()
        .find(|p| {
            p["number"]
                .as_i64()
                .is_some_and(|n| n.to_string() == number)
        })
        .map(|p| format!("{}#{number}", str_of(p, "repo")));
    let pr = listed.or_else(|| item?.pr.clone())?;
    reds::pr_url(&pr).filter(|u| u.ends_with(&format!("/pull/{number}")))
}

fn pr_part(r: &SessionRow, live: Option<&Value>, item: Option<&Item>) -> Part {
    let label = "PR";
    let Some(n) = &r.pr else {
        return Part::new(
            label,
            if r.pr_state.is_empty() {
                "-"
            } else {
                &r.pr_state
            },
        );
    };
    let mut text = format!("#{n} {}", r.pr_state).trim_end().to_string();
    let prs = live.and_then(|s| s["prs"].as_array());
    if let Some(p) = prs.filter(|p| p.len() > 1) {
        let merged = p.iter().filter(|x| x["state"] == "MERGED").count();
        text += &format!(", {merged} of {} PRs merged", p.len());
    }
    let part = Part::new(label, text);
    match pr_url(n, live, item) {
        Some(u) => part.link(Link::Url(u)),
        None => part,
    }
}

/// The PR's CI, linked to its checks when the forge has a page for them (reds::checks_url).
fn ci_part(r: &SessionRow, live: Option<&Value>, item: Option<&Item>) -> Part {
    let label = "CI";
    let ci = r.ci.to_lowercase();
    let (Some(n), false) = (&r.pr, ci.is_empty() || ci == "none") else {
        return Part::new(label, "-");
    };
    let part = Part::new(label, ci.as_str()).warn(ci == "fail");
    match pr_url(n, live, item).as_deref().and_then(reds::checks_url) {
        Some(u) => part.link(Link::Url(u)),
        None => part,
    }
}

/// A canary run's grade: its task, verdict and the oracle's reason, from `fleet-bench canary
/// verdict <run> --json` (the item's slug is the run). None for an item no canary queued.
fn canary_part(runner: &dyn Runner, i: &Item, fail: &mut dyn FnMut(&str, String)) -> Option<Part> {
    if i.source() != Some("canary") {
        return None;
    }
    let label = "Canary";
    let task = i.extra.get("canary").and_then(known).unwrap_or("-");
    let out = runner.run(&argv(&[
        "fleet-bench",
        "canary",
        "verdict",
        &i.slug,
        "--json",
    ]));
    let row = match out.map(|o| serde_json::from_str::<Value>(o.trim()).map_err(|e| e.to_string()))
    {
        Ok(Ok(v)) => v,
        Err(e) if NO_SCORE.iter().any(|n| e.contains(n)) => {
            return Some(Part::new(label, format!("{task}: not scored yet")))
        }
        Ok(Err(e)) | Err(e) => {
            fail("fleet-bench canary", e);
            return Some(Part::new(label, format!("{task}: could not be read")).warn(true));
        }
    };
    let task = known(&row["id"]).unwrap_or(task);
    let verdict = known(&row["verdict"]).map_or("-".into(), |v| v.replace('-', " "));
    let text = match known(&row["reason"]) {
        // a log line can carry a remote's token or a home path, so it is scrubbed as a failure is
        Some(why) => format!(
            "{task}: {verdict}, {}",
            cap(&reading::failure(why), CANARY_REASON_MAX)
        ),
        None => format!("{task}: {verdict}"),
    };
    Some(Part::new(label, text))
}

/// The item's size and its dollars, from the shepherd, which owns the sizes and their numbers.
fn budget(task: &str) -> (String, f64) {
    let (size, usd) = crate::shepherd::size_of(task);
    (size.to_string(), f64::from(usd))
}

fn spend_part(r: &SessionRow, budget: Option<&(String, f64)>) -> Part {
    let from = match r.source {
        Source::Live => "session registry",
        Source::Queue => "queue item",
        Source::Outcome => "outcome row",
    };
    let cap = budget.map(|(size, usd)| match size.as_str() {
        "unsized" => format!("${usd} budget, unsized"),
        size => format!("${usd} budget, size {size}"),
    });
    let spent = r.item_cost_usd.or(r.cost_usd);
    let text = match (spent, cap) {
        (Some(c), Some(cap)) => format!("${c:.2} of the {cap}, from the {from}"),
        (Some(c), None) => format!("${c:.2}, from the {from}"),
        (None, Some(cap)) => format!("none recorded yet, {cap}"),
        (None, None) => "none recorded yet".to_string(),
    };
    let over = matches!((spent, budget), (Some(c), Some((_, b))) if c > *b);
    let part = Part::new("Spend", text).warn(over);
    // The per-session cost lives in Costs' Spend table, by session; this is the row's way there.
    if r.session_id.is_empty() {
        part
    } else {
        part.link(Link::to(Kind::SessionCost, &r.session_id))
    }
}

/// Why a session's counts could not be read, and the host that was asked for them, when one was.
struct Unread {
    host: Option<String>,
    why: String,
}

/// The transcript's counts, `Ok(None)` when the registry names no transcript for the session or
/// the file it names is gone from the host that wrote it (Claude Code purges old ones, which is
/// not a fault).
fn uses_of(runner: &dyn Runner, registry: &Path, session: &str) -> Result<Option<Uses>, Unread> {
    if session.is_empty() {
        return Ok(None);
    }
    let Some(session_table::Recorded { path, host }) = session_table::transcript(registry, session)
    else {
        return Ok(None);
    };
    match transcript::uses(&path) {
        Ok(u) => Ok(Some(u)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => match host {
            Some(host) => uses_on(runner, &host, &path).map_err(|why| Unread {
                why: format!("{host}: {why}"),
                host: Some(host),
            }),
            None => Ok(None),
        },
        Err(e) => Err(Unread {
            host: None,
            why: format!("{}: {e}", path.display()),
        }),
    }
}

// mechanism: the bound agent-web gives the same host's page of the same file (remote::CALL_TIMEOUT)
const HOST_READ_SECS: u64 = 30;

/// The counts `host` reads with its own `hub transcript PATH --uses`, over the one ssh path, which
/// runs it here when `host` is this machine. The ssh has a deadline: a host that answers and then
/// hangs would hold the page, and every page opened after it, for as long as the runner waits.
fn uses_on(runner: &dyn Runner, host: &str, path: &Path) -> Result<Option<Uses>, String> {
    let path = path.to_string_lossy();
    let deadline = format!("FLEET_SSH_DEADLINE={HOST_READ_SECS}");
    let call = argv(&[
        "env",
        &deadline,
        "fleet-host-run",
        host,
        "hub",
        "transcript",
        &path,
        "--uses",
    ]);
    // The first line only: a `hub` without the flag answers with its whole usage.
    let said = runner
        .run_ok(&call, &[GONE_EXIT])
        .map_err(|e| e.lines().next().unwrap_or_default().to_string())?;
    // The gone exit prints no counts, and counts are never empty text.
    if said.trim().is_empty() {
        return Ok(None);
    }
    serde_json::from_str(&said)
        .map(Some)
        .map_err(|e| format!("hub transcript --uses: {e}"))
}

/// `a x3, b x1` for the first few names, most used first.
fn counted(by: &BTreeMap<String, u64>) -> String {
    let mut all: Vec<_> = by.iter().collect();
    all.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let mut text: Vec<String> = all
        .iter()
        .take(COUNTED)
        .map(|(n, c)| format!("{n} x{c}"))
        .collect();
    if all.len() > COUNTED {
        text.push(format!("+{} more", all.len() - COUNTED));
    }
    text.join(", ")
}

fn account_part(r: &SessionRow) -> Part {
    match (r.account.as_str(), r.harness.as_str()) {
        ("", _) => Part::new("Account", "-"),
        (a, "") => Part::new("Account", a),
        (a, h) => Part::new("Account", format!("{a}, {h}")),
    }
}

fn model_part(uses: &Result<Option<Uses>, Unread>) -> Part {
    uses_part("Model", uses, |u| &u.models, "none answered yet")
}

/// Who started it: `dispatch`, `hand` or `resume`.
fn lane_part(r: &SessionRow) -> Part {
    Part::new("Lane", if r.by.is_empty() { "-" } else { &r.by })
}

/// The skills it called, linking to that skill's spend on Costs when there is exactly one.
fn skills_part(uses: &Result<Option<Uses>, Unread>) -> Part {
    let part = uses_part("Skills", uses, |u| &u.skills, "none called");
    match uses {
        Ok(Some(u)) if u.skills.len() == 1 => {
            let only = u.skills.keys().next().map_or("", String::as_str);
            part.link(Link::to(Kind::SkillCost, only))
        }
        _ => part,
    }
}

/// One part of the transcript's counts: its words, or why there are none.
fn uses_part(
    label: &'static str,
    uses: &Result<Option<Uses>, Unread>,
    by: impl Fn(&Uses) -> &BTreeMap<String, u64>,
    none: &str,
) -> Part {
    match uses {
        Err(Unread { host: Some(h), .. }) => {
            Part::new(label, format!("could not be read from {h}")).warn(true)
        }
        Err(_) => Part::new(label, "could not be read").warn(true),
        Ok(None) => Part::new(label, "no transcript"),
        Ok(Some(u)) if by(u).is_empty() => Part::new(label, none),
        Ok(Some(u)) => Part::new(label, counted(by(u))),
    }
}

/// The asks `session` filed, as `boards::ask_list` reads them.
/// None for a runner with no store (`Runner::asks`), so the page says they could not be read.
fn asks(runner: &dyn Runner, session: &str) -> Option<Vec<boards::Ask>> {
    runner.asks()?;
    let mut all = boards::ask_list(runner, boards::AskSet::All);
    all.retain(|a| a.claude_session == session);
    Some(all)
}

fn asks_part(asks: Option<&[boards::Ask]>) -> Part {
    let label = "Asks";
    let Some(all) = asks else {
        return Part::new(label, "could not be read").warn(true);
    };
    let open: Vec<&boards::Ask> = all.iter().filter(|a| a.status == "pending").collect();
    let closed = all.len() - open.len();
    let was = if closed > 0 {
        format!(", {closed} closed")
    } else {
        String::new()
    };
    match open.first() {
        Some(a) if open.len() == 1 => Part::new(
            label,
            format!(
                "1 open: {} ({}){was}",
                cap(a.question.full(), TITLE_MAX),
                a.id
            ),
        )
        .link(Link::tab("home"))
        .warn(true),
        Some(_) => Part::new(label, format!("{} open{was}", open.len()))
            .link(Link::tab("home"))
            .warn(true),
        None => Part::new(label, format!("none open{was}")),
    }
}

/// The shepherd's file for one session: the fact it last nudged on, when, and what it escalated.
/// The file holds one fact, so a session's earlier nudges are in its outcome card.
#[derive(Clone, Debug, Default, PartialEq)]
struct Ledger {
    fact: String,
    at: String,
    escalated: String,
}

impl Ledger {
    fn read(dir: &Path, session: &str) -> Ledger {
        let mut l = Ledger::default();
        if session.is_empty() {
            return l;
        }
        let text = std::fs::read_to_string(dir.join(session)).unwrap_or_default();
        for line in text.lines() {
            match line.split_once(": ") {
                Some(("fact", v)) => l.fact = v.to_string(),
                Some(("at", v)) => l.at = v.chars().take(16).collect::<String>().replace('T', " "),
                Some(("escalated", v)) => l.escalated = v.to_string(),
                _ => {}
            }
        }
        l
    }
}

fn shepherd_part(l: &Ledger, live: Option<&Value>) -> Part {
    let mut said = vec![];
    said.extend(
        live.and_then(|s| known(&s["fact"]))
            .map(|f| format!("now \"{f}\"")),
    );
    said.push(if l.fact.is_empty() {
        "no nudge".to_string()
    } else {
        format!("last nudge {} on \"{}\"", l.at, l.fact)
    });
    if !l.escalated.is_empty() {
        said.push(format!("escalated \"{}\"", l.escalated));
    }
    Part::new("Shepherd", said.join(", ")).warn(!l.escalated.is_empty() && live.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    /// Whether any of the page's errors starts with `prefix`.
    fn said(p: &SessionPage, prefix: &str) -> bool {
        p.errors.iter().any(|e| e.full().starts_with(prefix))
    }

    /// Answers by the argv's first words; anything else fails, as a missing tool does. Its asks
    /// are the store at `.1`; None reads as a store that could not be read.
    struct Fake(
        Vec<(&'static str, Result<String, String>)>,
        Option<crate::boards::TestAsks>,
    );

    /// A store with no asks in it.
    fn no_asks() -> Option<crate::boards::TestAsks> {
        Some(crate::boards::TestAsks::new("page", ""))
    }

    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            let line = argv.join(" ");
            self.0
                .iter()
                .find(|(k, _)| line.starts_with(k))
                .map_or_else(|| Err(format!("{line}: not found")), |(_, r)| r.clone())
        }
        fn asks(&self) -> Option<std::path::PathBuf> {
            self.1.as_ref().map(|s| s.0.clone())
        }
    }

    const SID: &str = "6f296b73-b7a5-4f30-8046-5d583d1f7c61";

    fn tsv(id: &str, status: &str, question: &str, sid: &str) -> String {
        let mut f = vec![""; 20];
        (f[0], f[3], f[5], f[15]) = (id, status, question, sid);
        f.join("\t") + "\n"
    }

    fn tools() -> Fake {
        let board = json!({"rows": [{"profile": "p", "project": "agent-runtime", "owner": "agent",
            "state": "doing", "priority": "", "id": "ar-455", "text": "notice and close", "parent": "ar-400",
            "tags": [], "sheet": "s", "line": 1, "raw": "x", "requested": false}],
            "done": [{"profile": "p", "project": "agent-runtime", "owner": "agent",
            "state": "done", "priority": "", "id": "ar-400", "text": "the epic",
            "tags": [], "sheet": "s", "line": 2, "raw": "y", "requested": false}]});
        let asks = tsv("Aa", "pending", "ship it?", SID)
            + &tsv("Bb", "answered", "which?", SID)
            + &tsv("Cc", "pending", "someone else's", "other");
        let item = json!({"slug": "the-item", "state": "running", "priority": "high",
            "project": "agent-runtime", "row": "agent-runtime:ar-455", "task": "do it #size/m", "plan": "/p/from-item.md"});
        Fake(
            vec![
                ("agent-queue show the-item --json", Ok(item.to_string())),
                ("notes board --json", Ok(board.to_string())),
                // Only the session it keeps has a card, as the tool answers.
                (
                    "agentctl-session-outcomes card 6f296b73",
                    Ok("Its title (6f296b73)\n  Time  1h".into()),
                ),
            ],
            Some(crate::boards::TestAsks::new("page", &asks)),
        )
    }

    fn live_row() -> SessionRow {
        SessionRow {
            key: "lab/dotfiles-agent-6:1".into(),
            bucket: "WORKING".into(),
            task: Shown::name("the task"),
            slug: "the-item".into(),
            target: "lab/dotfiles-agent-6:1".into(),
            session_id: SID.into(),
            pr: Some("12".into()),
            pr_state: "open".into(),
            ci: "PASS".into(),
            idle_min: Some(3),
            cost_usd: Some(1.2),
            ..SessionRow::default()
        }
    }

    fn state() -> Value {
        json!({"target": "lab/dotfiles-agent-6:1", "session_id": SID, "cwd": "/w/dotfiles-agent-6",
            "branch": "feat/x", "plan_file": "/p/plan.md", "phases_done": 2, "phases_total": 4,
            "next_phase": "P3 the page: the long text", "fact": "WORKING idle 3m", "ahead": 2, "dirty": 0, "conflicts": false,
            "item": {"slug": "the-item", "is": "own"},
            "prs": [{"repo": "o/r", "number": 12, "state": "OPEN"}, {"repo": "o/r", "number": 9, "state": "MERGED"}]})
    }

    fn text<'a>(p: &'a SessionPage, label: &str) -> &'a str {
        let found = p.parts.iter().find(|x| x.label == label);
        found.map_or("", |x| x.text.full())
    }

    /// The shepherd over `ledger`; the page asks it for no setting.
    fn reader(ledger: PathBuf) -> Reader {
        Reader::new(std::env::temp_dir(), ledger)
    }

    /// A ledger directory of its own for each test, which run in parallel.
    fn ledger(test: &str, body: &str) -> Reader {
        let d = std::env::temp_dir().join(format!("hub-page-{test}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(SID), body).unwrap();
        reader(d)
    }

    /// No shepherd file for any session.
    fn no_ledger() -> Reader {
        let d = std::env::temp_dir().join(format!("hub-page-none-{}", std::process::id()));
        reader(d)
    }

    /// A registry with no session in it, so no transcript is named.
    fn no_registry() -> PathBuf {
        std::env::temp_dir().join(format!("hub-page-noreg-{}", std::process::id()))
    }

    /// A registry naming a transcript with `body` for SID, one directory for each test.
    fn registry_of(test: &str, body: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hub-page-reg-{test}-{}", std::process::id()));
        std::fs::create_dir_all(d.join("dotfiles")).unwrap();
        let t = d.join("t.jsonl");
        std::fs::write(&t, body).unwrap();
        let row = json!({"session_id": SID, "transcript": t});
        std::fs::write(d.join("dotfiles/sessions.jsonl"), format!("{row}\n")).unwrap();
        d
    }

    /// `registry_of` whose row names host `far` and a transcript that is not on this disk.
    fn registry_far(test: &str) -> PathBuf {
        let d = registry_of(test, "");
        std::fs::remove_file(d.join("t.jsonl")).unwrap();
        let row = json!({"session_id": SID, "transcript": d.join("t.jsonl"), "host": "far"});
        std::fs::write(d.join("dotfiles/sessions.jsonl"), format!("{row}\n")).unwrap();
        d
    }

    #[test]
    fn a_transcript_on_another_host_is_counted_there() {
        let reg = registry_far("far");
        // Only this call answers: the counts verb, on the row's host, for the row's path.
        let path = reg.join("t.jsonl");
        let call: &'static str = format!(
            "env FLEET_SSH_DEADLINE=30 fleet-host-run far hub transcript {} --uses",
            path.display()
        )
        .leak();
        let page = |said: Result<String, String>| {
            let mut tools = tools();
            tools.0.push((call, said));
            read(&tools, &no_ledger(), SID, &[live_row()], &[], &reg).unwrap()
        };

        let p = page(Ok(
            r#"{"skills":{"shepherd":2},"models":{"claude-opus-5-5":2}}"#.into(),
        ));
        assert_eq!(text(&p, "Model"), "claude-opus-5-5 x2");
        assert_eq!(text(&p, "Skills"), "shepherd x2");
        assert!(p.errors.is_empty(), "{:?}", p.errors);

        // The gone exit prints nothing: purged on its own host.
        let p = page(Ok(String::new()));
        assert_eq!(text(&p, "Model"), "no transcript");
        assert!(p.errors.is_empty(), "{:?}", p.errors);

        // A host that does not answer is not a purged file, and only its first line is shown.
        let p = page(Err("far did not answer\nusage: hub".into()));
        assert_eq!(text(&p, "Model"), "could not be read from far");
        assert_eq!(text(&p, "Skills"), "could not be read from far");
        assert!(
            said(&p, "transcript: far: far did not answer"),
            "{:?}",
            p.errors
        );
        assert!(!p.errors.iter().any(|e| e.full().contains("usage")));
    }

    const USES: &str = concat!(
        r#"{"type":"assistant","message":{"id":"m1","model":"claude-opus-5-5","content":[{"type":"tool_use","id":"t1","name":"Skill","input":{"skill":"shepherd"}}]}}"#,
        "\n",
        r#"{"type":"assistant","message":{"id":"m2","model":"claude-opus-5-5","content":[{"type":"tool_use","id":"t2","name":"Skill","input":{"skill":"shepherd"}}]}}"#,
        "\n",
    );

    #[test]
    fn the_page_names_account_model_lane_and_skills_from_the_transcript() {
        let reg = registry_of("uses", USES);
        let row = SessionRow {
            account: "bnb".into(),
            harness: "claude".into(),
            by: "dispatch".into(),
            ..live_row()
        };
        let p = read(
            &tools(),
            &no_ledger(),
            SID,
            std::slice::from_ref(&row),
            &[],
            &reg,
        )
        .unwrap();
        assert_eq!(text(&p, "Account"), "bnb, claude");
        assert_eq!(text(&p, "Model"), "claude-opus-5-5 x2");
        assert_eq!(text(&p, "Lane"), "dispatch");
        assert_eq!(text(&p, "Skills"), "shepherd x2");
        let skills = p.parts.iter().find(|x| x.label == "Skills").unwrap();
        assert_eq!(skills.link, Some(Link::to(Kind::SkillCost, "shepherd")));
        assert!(p.errors.is_empty(), "{:?}", p.errors);

        // No transcript named: the parts say so, and it is not an error.
        let p = read(
            &tools(),
            &no_ledger(),
            SID,
            std::slice::from_ref(&row),
            &[],
            &no_registry(),
        )
        .unwrap();
        assert_eq!(text(&p, "Model"), "no transcript");
        assert_eq!(text(&p, "Skills"), "no transcript");
        assert!(p.errors.is_empty(), "{:?}", p.errors);

        // A named transcript that was purged is no transcript, not an error.
        let gone = registry_of("gone", USES);
        std::fs::remove_file(gone.join("t.jsonl")).unwrap();
        let p = read(
            &tools(),
            &no_ledger(),
            SID,
            std::slice::from_ref(&row),
            &[],
            &gone,
        )
        .unwrap();
        assert_eq!(text(&p, "Skills"), "no transcript");
        assert!(p.errors.is_empty(), "{:?}", p.errors);

        // One that cannot be read is an error, shown amber.
        let gone = registry_of("unreadable", USES);
        std::fs::remove_file(gone.join("t.jsonl")).unwrap();
        std::fs::create_dir(gone.join("t.jsonl")).unwrap();
        let p = read(&tools(), &no_ledger(), SID, &[row], &[], &gone).unwrap();
        assert_eq!(text(&p, "Skills"), "could not be read");
        assert!(p.parts.iter().any(|x| x.label == "Model" && x.warn));
        assert!(said(&p, "transcript: "));

        // A session with no lane or account reads as a dash.
        let p = read(
            &tools(),
            &no_ledger(),
            SID,
            &[live_row()],
            &[],
            &no_registry(),
        )
        .unwrap();
        assert_eq!((text(&p, "Account"), text(&p, "Lane")), ("-", "-"));
    }

    #[test]
    fn a_session_joins_its_item_row_plan_worktree_pr_spend_asks_and_shepherd() {
        let d = ledger(
            "joins",
            "fact: STALLED idle 40m\nat: 2026-11-06T12:49:03-08:00\n",
        );
        let p = read(&tools(), &d, SID, &[live_row()], &[state()], &no_registry()).unwrap();
        let labels: Vec<&str> = p.parts.iter().map(|x| x.label).collect();
        assert_eq!(
            labels,
            [
                "Queue item",
                "Project",
                "Board row",
                "Epic",
                "Plan",
                "Worktree",
                "PR",
                "CI",
                "Spend",
                "Account",
                "Model",
                "Lane",
                "Skills",
                "Asks",
                "Shepherd"
            ]
        );
        assert_eq!(
            (p.head_id.as_str(), p.idle.text()),
            ("lab/dotfiles-agent-6:1", "3m idle")
        );
        assert_eq!(text(&p, "Queue item"), "the-item (running, high)");
        assert_eq!(
            text(&p, "Board row"),
            "agent-runtime ar-455 \"notice and close\" (doing)"
        );
        assert_eq!(
            text(&p, "Plan"),
            "/p/plan.md  phases 2/4, next: P3 the page"
        );
        assert_eq!(
            text(&p, "Worktree"),
            "/w/dotfiles-agent-6  branch feat/x, 2 ahead"
        );
        assert_eq!(text(&p, "PR"), "#12 open, 1 of 2 PRs merged");
        assert_eq!(text(&p, "Epic"), "ar-400 \"the epic\"");
        assert_eq!(
            text(&p, "Spend"),
            "$1.20 of the $25 budget, size m, from the session registry"
        );
        assert_eq!(text(&p, "Asks"), "1 open: ship it? (Aa), 1 closed");
        assert_eq!(
            text(&p, "Shepherd"),
            "now \"WORKING idle 3m\", last nudge 2026-11-06 12:49 on \"STALLED idle 40m\""
        );
        let link = |l: &str| {
            p.parts
                .iter()
                .find(|x| x.label == l)
                .unwrap()
                .link
                .as_ref()
                .map(Link::href)
        };
        let some = |s: &str| Some(s.to_string());
        assert_eq!(link("Queue item"), some("#flow/the-item"));
        assert_eq!(link("Project"), some("#projects/agent-runtime"));
        assert_eq!(link("Board row"), some("#tasks?q=id:=ar-455"));
        assert_eq!(link("Epic"), some("#tasks?q=id:=ar-400"));
        assert_eq!(link("PR"), some("https://github.com/o/r/pull/12"));
        assert_eq!(
            (text(&p, "CI"), link("CI")),
            ("pass", some("https://github.com/o/r/pull/12/checks"))
        );
        // The page gets each link as the href it draws, the shape it had as a string.
        let json = serde_json::to_value(&p).unwrap();
        assert!(json["parts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["link"] == "#flow/the-item"));
        assert_eq!(p.card_md, "", "a live session has no card to show");
        assert!(p.errors.is_empty(), "{:?}", p.errors);
    }

    /// A canary run's item, and the verdict fleet-bench gives it.
    fn canary(verdict: Result<String, String>) -> Fake {
        let item = json!({"slug": "canary-greet-2026w51-codex-sol", "state": "done", "priority": "low",
            "project": "agent-runtime", "from": "canary", "canary": "greet", "task": "check(canary): greet #size/s"});
        Fake(
            vec![
                (
                    "agent-queue show canary-greet-2026w51-codex-sol --json",
                    Ok(item.to_string()),
                ),
                (
                    "fleet-bench canary verdict canary-greet-2026w51-codex-sol --json",
                    verdict,
                ),
            ],
            no_asks(),
        )
    }

    /// A canary session's page, read through `t`.
    fn canary_page(t: Fake) -> SessionPage {
        let row = SessionRow {
            slug: "canary-greet-2026w51-codex-sol".into(),
            ..live_row()
        };
        read(&t, &no_ledger(), SID, &[row], &[], &no_registry()).unwrap()
    }

    #[test]
    fn a_canary_session_shows_its_task_grade_and_the_oracles_reason_after_ci() {
        let fail = json!({"run": "canary-greet-2026w51-codex-sol", "id": "greet", "harness": "codex",
            "model": "sol", "effort": null, "end_reason": null, "verdict": "fail",
            "reason": "not ok 1 the greeting says hello"});
        let p = canary_page(canary(Ok(fail.to_string() + "\n")));
        assert_eq!(
            text(&p, "Canary"),
            "greet: fail, not ok 1 the greeting says hello"
        );
        let labels: Vec<&str> = p.parts.iter().map(|x| x.label).collect();
        assert_eq!(labels[7..10], ["CI", "Canary", "Spend"]);
        assert!(p.errors.is_empty(), "{:?}", p.errors);

        // A pass has no reason; not-run reads as words.
        let pass = json!({"id": "greet", "verdict": "pass", "reason": ""});
        assert_eq!(
            text(&canary_page(canary(Ok(pass.to_string()))), "Canary"),
            "greet: pass"
        );
        let cut = json!({"id": "greet", "verdict": "not-run", "reason": "the session ended outside the model (limit)"});
        assert_eq!(
            text(&canary_page(canary(Ok(cut.to_string()))), "Canary"),
            "greet: not run, the session ended outside the model (limit)"
        );

        // A log line that carries a remote's token shows scrubbed.
        let leak = json!({"id": "greet", "verdict": "fail",
            "reason": "error: failed to fetch https://bot:s3cr3t@github.com/o/r.git"});
        let shown = text(&canary_page(canary(Ok(leak.to_string()))), "Canary").to_string();
        assert!(shown.starts_with("greet: fail, "), "{shown}");
        assert!(!shown.contains("s3cr3t"), "{shown}");
    }

    #[test]
    fn a_canary_part_says_a_run_not_scored_yet_an_unreadable_verdict_and_nothing_for_other_items() {
        // A run still going has no score yet, which is no fault.
        let p = canary_page(canary(Err(
            "fleet-bench: canary verdict: canary-greet-2026w51-codex-sol has no score".into(),
        )));
        assert_eq!(text(&p, "Canary"), "greet: not scored yet");
        assert!(p.errors.is_empty(), "{:?}", p.errors);

        // fleet-bench that cannot answer says so, amber, and names why.
        let p = canary_page(canary(Err("fleet-bench: not found".into())));
        let part = p.parts.iter().find(|x| x.label == "Canary").unwrap();
        assert_eq!(
            (part.text.full(), part.warn),
            ("greet: could not be read", true)
        );
        assert!(said(&p, "fleet-bench canary: "));

        // Negative control: a session whose item no canary queued has no Canary part and asks
        // fleet-bench nothing (tools() would fail the call).
        let p = read(
            &tools(),
            &no_ledger(),
            SID,
            &[live_row()],
            &[],
            &no_registry(),
        )
        .unwrap();
        assert!(p.parts.iter().all(|x| x.label != "Canary"));
        assert!(p.errors.is_empty(), "{:?}", p.errors);
    }

    #[test]
    fn a_session_with_no_item_says_so_and_reads_no_item_tools() {
        let row = SessionRow {
            slug: String::new(),
            pr: None,
            pr_state: String::new(),
            ..live_row()
        };
        let s = json!({"target": row.target, "session_id": SID, "cwd": "/w/x"});
        let only_asks = Fake(vec![], no_asks());
        let d = no_ledger();
        let p = read(&only_asks, &d, SID, &[row], &[s], &no_registry()).unwrap();
        assert_eq!(text(&p, "Queue item"), "no queue item");
        assert_eq!(text(&p, "Board row"), "no board row");
        assert_eq!(text(&p, "Epic"), "no epic");
        assert_eq!(text(&p, "Plan"), "no plan file");
        assert_eq!(text(&p, "PR"), "-");
        assert_eq!(text(&p, "CI"), "-");
        assert_eq!(text(&p, "Spend"), "$1.20, from the session registry");
        assert_eq!(text(&p, "Asks"), "none open");
        assert_eq!(text(&p, "Shepherd"), "no nudge");
        assert!(p.errors.is_empty(), "{:?}", p.errors);
    }

    #[test]
    fn an_ended_session_shows_its_card_and_the_items_plan_and_pr() {
        let row = SessionRow {
            key: "the-item".into(),
            bucket: "DONE".into(),
            target: String::new(),
            pr: Some("12".into()),
            pr_state: "merged".into(),
            ci: String::new(),
            ended: "ended".into(),
            idle_min: None,
            source: Source::Queue,
            ..live_row()
        };
        let mut t = tools();
        let done = json!({"slug": "the-item", "state": "done", "priority": "high", "status": "ok",
            "row": "agent-runtime:ar-999", "plan": "/p/from-item.md", "pr": "o/r#12",
            "session": "lab:dotfiles-agent-6", "task": "do it #size/m"});
        t.0[0].1 = Ok(done.to_string());
        let d = no_ledger();
        let p = read(&t, &d, "the-item", &[row], &[], &no_registry()).unwrap();
        assert_eq!(p.head_id, "the-item");
        assert_eq!(p.idle, "ended");
        assert_eq!(p.card_md, "Its title (6f296b73)\n  Time  1h");
        assert_eq!(text(&p, "Queue item"), "the-item (done, high)");
        assert_eq!(
            text(&p, "Board row"),
            "agent-runtime ar-999 (not on the board)"
        );
        assert_eq!(text(&p, "Plan"), "/p/from-item.md");
        assert_eq!(
            text(&p, "Worktree"),
            "not recorded, it ran in tmux lab:dotfiles-agent-6"
        );
        let pr = p.parts.iter().find(|x| x.label == "PR").unwrap();
        assert_eq!(
            pr.link,
            Some(Link::Url("https://github.com/o/r/pull/12".into()))
        );
        assert_eq!(
            text(&p, "Spend"),
            "$1.20 of the $25 budget, size m, from the queue item"
        );
    }

    #[test]
    fn an_ended_session_with_no_card_yet_says_the_nightly_run_writes_it() {
        let row = SessionRow {
            source: Source::Outcome,
            slug: String::new(),
            ..live_row()
        };
        let no_card = Fake(
            vec![(
                "agentctl-session-outcomes card",
                Err(format!("session-outcomes card: {NO_ROW} for {SID}")),
            )],
            no_asks(),
        );
        let d = no_ledger();
        let p = read(&no_card, &d, SID, &[row], &[], &no_registry()).unwrap();
        assert_eq!(p.card_md, NO_CARD);
    }

    #[test]
    fn a_card_that_cannot_be_read_says_so_rather_than_that_it_is_not_written() {
        let row = SessionRow {
            source: Source::Queue,
            ..live_row()
        };
        let t = Fake(
            vec![(
                "agentctl-session-outcomes card",
                Err("agentctl-session-outcomes: not found".into()),
            )],
            None,
        );
        let p = read(&t, &no_ledger(), SID, &[row], &[], &no_registry()).unwrap();
        assert_eq!(p.card_md, "could not be read");
        assert!(said(&p, "outcome card: "));
    }

    #[test]
    fn an_item_that_cannot_be_read_does_not_claim_it_has_no_board_row() {
        let t = Fake(vec![], no_asks());
        let p = read(&t, &no_ledger(), SID, &[live_row()], &[], &no_registry()).unwrap();
        let board = p.parts.iter().find(|x| x.label == "Board row").unwrap();
        assert_eq!(board.text, "could not be read");
        assert!(board.warn);
    }

    #[test]
    fn a_session_with_phases_and_no_plan_file_still_names_its_next_phase() {
        let s = json!({"phases_done": 1, "phases_total": 3, "next_phase": "P2: the rest"});
        assert_eq!(
            plan_part(Some(&s), None).text.full(),
            "no plan file  phases 1/3, next: P2"
        );
    }

    #[test]
    fn a_live_session_lists_its_plans_open_phases_and_an_ended_one_none() {
        let dir = std::env::temp_dir().join(format!("hub-phases-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("plan.md");
        std::fs::write(&f, "# x\n\n## Phases\n\n- [x] P1 done\n- [ ] P2 build it\n- [-] P3 later\n- [ ] P4 ship it <!-- row:ar-1 -->\n").unwrap();
        let s = json!({"plan_file": f.to_str().unwrap()});
        let names: Vec<String> = phase_parts(Some(&s), None)
            .iter()
            .map(|p| format!("{}: {}", p.label, p.text.full()))
            .collect();
        assert_eq!(names, ["Open phase: P2 build it", "Open phase: P4 ship it"]);
        assert!(phase_parts(None, None).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_budget_is_held_against_the_whole_item_not_the_one_session() {
        let row = SessionRow {
            cost_usd: Some(10.0),
            item_cost_usd: Some(30.0),
            ..live_row()
        };
        let p = spend_part(&row, Some(&("m".to_string(), 25.0)));
        assert_eq!(
            p.text,
            "$30.00 of the $25 budget, size m, from the session registry"
        );
        assert!(p.warn);
    }

    #[test]
    fn an_id_that_is_a_rows_own_key_wins_over_another_row_of_the_same_item() {
        let working = SessionRow {
            key: "lab/d:1".into(),
            slug: "the-item".into(),
            ..SessionRow::default()
        };
        let queued = SessionRow {
            key: "the-item".into(),
            slug: "the-item".into(),
            ..SessionRow::default()
        };
        let rows = [working, queued];
        assert_eq!(find(&rows, "the-item").unwrap().key, "the-item");
    }

    #[test]
    fn spend_with_no_cost_yet_still_names_the_budget() {
        let row = SessionRow {
            cost_usd: None,
            ..live_row()
        };
        assert_eq!(
            spend_part(&row, Some(&("unsized".to_string(), 25.0))).text,
            "none recorded yet, $25 budget, unsized"
        );
        assert_eq!(spend_part(&row, None).text, "none recorded yet");
    }

    #[test]
    fn a_session_past_the_tables_window_opens_from_its_card_and_nothing_else_does() {
        let d = no_ledger();
        let p = read(&tools(), &d, SID, &[], &[], &no_registry()).unwrap();
        assert_eq!(p.task, "Its title (6f296b73)");
        assert_eq!(p.idle, "ended");
        assert_eq!(p.session_id, SID);
        for nobody in ["not-a-session", "../../etc/passwd"] {
            assert_eq!(
                read(&tools(), &d, nobody, &[], &[], &no_registry()),
                None,
                "{nobody}"
            );
        }
        let no_card = Fake(vec![], None);
        assert_eq!(read(&no_card, &d, SID, &[], &[], &no_registry()), None);
    }

    #[test]
    fn a_source_that_fails_says_so_and_the_rest_still_shows() {
        let t = Fake(vec![], None);
        let d = no_ledger();
        let p = read(&t, &d, SID, &[live_row()], &[state()], &no_registry()).unwrap();
        assert_eq!(text(&p, "Queue item"), "the-item (could not be read)");
        assert_eq!(text(&p, "Asks"), "could not be read");
        assert_eq!(
            text(&p, "Worktree"),
            "/w/dotfiles-agent-6  branch feat/x, 2 ahead"
        );
        assert_eq!(p.errors.len(), 1, "{:?}", p.errors);
        assert!(
            p.errors[0].full().starts_with("agent-queue: "),
            "{:?}",
            p.errors
        );
    }

    #[test]
    fn a_row_is_found_by_session_target_or_item_and_only_a_full_match() {
        let rows = [live_row()];
        for id in [SID, "lab/dotfiles-agent-6:1", "the-item"] {
            assert!(find(&rows, id).is_some(), "{id}");
        }
        assert!(find(&rows, "6f296b73").is_none());
        assert!(find(&rows, "dotfiles").is_none());
        let bare = [SessionRow::default()];
        assert!(find(&bare, "").is_none(), "an empty id names nothing");
    }

    #[test]
    fn spend_over_budget_conflicts_and_an_open_ask_are_amber() {
        let d = no_ledger();
        let mut s = state();
        s["conflicts"] = json!(true);
        let row = SessionRow {
            cost_usd: Some(30.0),
            ..live_row()
        };
        let p = read(&tools(), &d, SID, &[row], &[s], &no_registry()).unwrap();
        let warned: Vec<&str> = p.parts.iter().filter(|x| x.warn).map(|x| x.label).collect();
        assert_eq!(warned, ["Worktree", "Spend", "Asks"]);
    }

    #[test]
    fn a_live_page_carries_the_fact_and_labels_its_actions_read_flat_in_its_json() {
        let d = no_ledger();
        let mut s = state();
        s["labels"] = json!(["manual", "chat"]);
        let p = read(&tools(), &d, SID, &[live_row()], &[s], &no_registry()).unwrap();
        assert!(p.now.live);
        assert_eq!(p.now.state_fact, "WORKING idle 3m");
        assert_eq!(p.now.labels, ["manual", "chat"]);
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(
            v["fact"], "WORKING idle 3m",
            "the page reads p.fact, not p.now.fact"
        );
        assert_eq!(Now::of(None), Now::default());
    }
}
