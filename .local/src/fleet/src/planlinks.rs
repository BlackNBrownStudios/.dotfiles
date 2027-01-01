//! Which approved plans and board rows are linked, the one reader of each rule: the plans no session
//! holds, the orphans among them, the board rows that carry one, and the open rows a plan has no phase
//! for. fleet-dispatch reaches it through the `agent-queue store` plan ops (queue/planlinkops.rs), and
//! fleet-bench counts plans_unqueued and plan_rows_loose with it in process (bench/native). The
//! numbers (days, quiet minutes) are fleet-dispatch's: it passes them to the store ops, and the native
//! callers take the mirrors here.

use crate::links_rules::LEAD;
use crate::plans;
use crate::queue::owners::Item;
use agent_core::names::basename;
use fleet_base::clock::stamp_epoch;
use fleet_base::ere::Ere;
use fleet_base::json::{self, text_at, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::process::{Command, Stdio};

/// The tag ERE of a board row that waits on a gate.
pub const BOARD_GATED_RE: &str = "^(after|at|ask|pr|hold|rbw|nightly|outbox)/";
/// The default `PLAN_DIRS`, a dir a line, before the plan store.
const PLAN_HOMES: [&str; 2] = [".claude/plans", ".claude-personal/plans"];

/// `$PLAN_DIRS`, else the plan stores' default, colon-separated.
pub fn plan_dirs() -> String {
    crate::env_set("PLAN_DIRS").unwrap_or_else(|| {
        let home = agent_core::session::home();
        let mut dirs = PLAN_HOMES
            .map(|d| home.join(d).display().to_string())
            .to_vec();
        dirs.push(store());
        dirs.join(":")
    })
}

/// The reads a rule needs, each None when it failed: the store ops run the commands ([`Commands`]),
/// a chain count reads through its cache.
pub trait Feeds {
    /// `agent-queue list --json --state <state>`.
    fn queue(&self, state: &str) -> Option<String>;
    /// `notes board --json` and `args` (`--id <id>` narrows it, [`CARRY_FLAGS`] widen it).
    fn board(&self, args: &[String]) -> Option<String>;
    /// `notes log --days 7 --json`.
    fn log(&self) -> Option<String>;
    /// `agent-ask live-sessions`, a session id a line.
    fn live_sessions(&self) -> Option<String>;
}

/// The [`Feeds::board`] words that narrow it to `ids`.
pub fn by_id(ids: &[String]) -> Vec<String> {
    ids.iter()
        .flat_map(|i| ["--id".to_string(), i.clone()])
        .collect()
}

/// The week of the chain event log, where a filed row names its item.
pub const LOG_ARGV: [&str; 5] = ["notes", "log", "--days", "7", "--json"];
/// Every open row of both lanes.
pub const BOARD_ARGV: [&str; 3] = ["notes", "board", "--json"];

/// The reads as commands off PATH.
pub struct Commands;

/// ARGV's stdout, None when it failed. A test's held script answers it through `fleet_base::output` (test_util::calls).
fn stdout_untrimmed(argv: &[&str]) -> Option<String> {
    let mut cmd = Command::new(argv[0]);
    cmd.args(&argv[1..])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let out = fleet_base::output(&mut cmd).ok()?;
    out.status.success().then(|| {
        String::from_utf8(out.stdout)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
    })
}

impl Feeds for Commands {
    fn queue(&self, state: &str) -> Option<String> {
        stdout_untrimmed(&["agent-queue", "list", "--json", "--state", state])
    }

    fn board(&self, args: &[String]) -> Option<String> {
        let mut argv = BOARD_ARGV.to_vec();
        argv.extend(args.iter().map(String::as_str));
        stdout_untrimmed(&argv)
    }

    fn log(&self) -> Option<String> {
        stdout_untrimmed(&LOG_ARGV)
    }

    fn live_sessions(&self) -> Option<String> {
        stdout_untrimmed(&["agent-ask", "live-sessions"])
    }
}

/// fleet-dispatch's `PLAN_QUIET_MIN` (a plain assignment, so no env override); bench/native/conf.rs's
/// tests pin it to its line there.
pub const QUIET_MIN: i64 = 60; // mechanism: fleet-dispatch's number

/// The registry's `plans` store.
pub fn store() -> String {
    agent_core::store::path("plans").display().to_string()
}

/// The approved-plan ledger, every approval on it: a plan counts until its phases close or drop, at
/// any age (a 30-day window hid 99 unfinished plans, ar-12392).
pub(crate) fn approvals() -> Ledger {
    Ledger {
        file: crate::env_set("PLAN_LEDGER")
            .unwrap_or_else(|| format!("{}/approved.jsonl", store())),
        since: None,
    }
}

/// A record in the dispatch dir, `$<env>` when set.
fn dispatch_record(env: &str, name: &str) -> String {
    crate::env_set(env).unwrap_or_else(|| {
        agent_core::store::dispatch_dir()
            .join(name)
            .display()
            .to_string()
    })
}

/// reconcile_plans' filing record.
pub(crate) fn filed() -> String {
    // set-by: a test or a hand run names another filing record
    dispatch_record("PLANS_FILED", "plans-filed")
}

/// reconcile_plans' failure notes: a file per plan, named for it, holding `<epoch>\t<why>` of its last
/// filing that failed or was held; a filing removes it.
pub(crate) fn unfiled_dir() -> String {
    agent_core::store::dispatch_dir()
        .join("plans-unfiled")
        .display()
        .to_string()
}

/// The approved-plan ledger, whole or from a moment on.
pub struct Ledger {
    /// approved.jsonl, one line per approval.
    pub file: String,
    /// The unix second an approval must be at or after to be read; None reads every one.
    pub since: Option<i64>,
}

impl Ledger {
    /// The same ledger read over its last `days` only.
    pub(crate) fn within(self, days: i64) -> Ledger {
        Ledger {
            since: Some(fleet_base::clock::now() - days * 86400),
            ..self
        }
    }

    fn is_empty(&self) -> bool {
        std::fs::metadata(&self.file).map_or(true, |m| m.len() == 0)
    }

    /// Its entries (from `since` when set): none for a missing or empty ledger, None for one that does
    /// not parse.
    fn entries(&self) -> Option<Vec<Value>> {
        if self.is_empty() {
            return Some(Vec::new());
        }
        let text = std::fs::read(&self.file).ok()?;
        let all = slurp(&String::from_utf8_lossy(&text), "the plan ledger")?;
        let since = self.since.map_or(f64::MIN, |s| s as f64);
        Some(
            all.into_iter()
                .filter(|v| v.at("epoch").as_f64().is_some_and(|e| e >= since))
                .collect(),
        )
    }

    /// The project on the newest approval of `plan` it reads, by its file name; None with no approval
    /// there or a ledger that does not parse.
    pub(crate) fn approved_for(&self, plan: &str) -> Option<String> {
        let mut es = self.entries()?;
        es.retain(|e| basename(&text_at(e, "plan")) == basename(plan));
        newest(es).map(|e| text_at(&e, "project"))
    }
}

/// [`json::slurp`], saying why on stderr: no answer alone reads as a pass with nothing to do.
pub(crate) fn slurp(text: &str, what: &str) -> Option<Vec<Value>> {
    json::slurp(text, what)
        .map_err(|e| eprintln!("plan-phases: {e}"))
        .ok()
}

pub(crate) fn epoch_field(v: &Value) -> f64 {
    v.at("epoch").as_f64().unwrap_or(0.0)
}

/// The entries of each plan file name (every ~/.claude*/plans/ copy links one file), in name order.
fn by_plan(entries: Vec<Value>) -> Vec<Vec<Value>> {
    let mut groups: std::collections::BTreeMap<String, Vec<Value>> = Default::default();
    for e in entries {
        let name = basename(&text_at(&e, "plan")).to_string();
        groups.entry(name).or_default().push(e);
    }
    groups.into_values().collect()
}

/// jq's max_by(.epoch): the last of the newest.
fn newest(group: Vec<Value>) -> Option<Value> {
    group
        .into_iter()
        .max_by(|a, b| epoch_field(a).total_cmp(&epoch_field(b)))
}

/// The file names of the transcripts written to inside `quiet_min`, under every `~/.claude*/projects`,
/// read in one walk (ar-6530).
pub fn recent_transcripts(home: &str, quiet_min: i64) -> HashSet<String> {
    let mut out = HashSet::new();
    let quiet = std::time::Duration::from_secs(quiet_min.max(0) as u64 * 60);
    let now = std::time::SystemTime::now();
    let entries = |dir: &Path| {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .collect::<Vec<_>>()
    };
    let fresh = |e: &std::fs::DirEntry| {
        e.metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| now.duration_since(t).map_or(true, |age| age < quiet))
    };
    let mut note = |e: &std::fs::DirEntry| {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.ends_with(".jsonl") && fresh(e) {
            out.insert(name);
        }
    };
    for account in entries(Path::new(home)) {
        if !account.file_name().to_string_lossy().starts_with(".claude") {
            continue;
        }
        for e in entries(&account.path().join("projects")) {
            note(&e);
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                entries(&e.path()).iter().for_each(&mut note);
            }
        }
    }
    out
}

/// plans_unheld: the newest approval of each plan file name on the ledger whose sessions are neither
/// running nor recently written to (`recent`, transcript file names). A plan its session holds is that
/// session's, and an add --plan on it would queue its phases a second time. None when the ledger or
/// the sessions cannot be read: a blind pass acts on nothing.
pub fn unheld(l: &Ledger, f: &dyn Feeds, recent: &HashSet<String>) -> Option<Vec<Value>> {
    Some(
        newest_held(l, f, recent)?
            .into_iter()
            .filter_map(|(e, held)| (!held).then_some(e))
            .collect(),
    )
}

/// The newest approval of each plan file name that names a plan, and whether a session holds it: one
/// of its approving sessions runs, or the newest one wrote its transcript inside `recent`. None when the
/// ledger or the sessions cannot be read.
fn newest_held(l: &Ledger, f: &dyn Feeds, recent: &HashSet<String>) -> Option<Vec<(Value, bool)>> {
    if l.is_empty() {
        return Some(Vec::new());
    }
    let live = f.live_sessions()?;
    let live: HashSet<&str> = live.lines().collect();
    Some(
        by_plan(l.entries()?)
            .into_iter()
            .filter_map(|g| {
                let running = g
                    .iter()
                    .any(|e| e.at("session").as_str().is_some_and(|s| live.contains(s)));
                let e = newest(g)?;
                let quiet = !recent.contains(&format!("{}.jsonl", text_at(&e, "session")));
                (!text_at(&e, "plan").is_empty()).then_some((e, running || !quiet))
            })
            .collect(),
    )
}

fn has_open_phase(plan: &str) -> bool {
    plans::phases(plan, true).iter().any(|p| p.state == "open")
}

fn items_of(listing: &str) -> Option<Vec<Item>> {
    let values = slurp(listing, "the queue")?;
    Some(values.iter().map(Item::from_json).collect())
}

/// An active item carries the plan of `approval`: it names the plan, or it is `running` and its
/// `sessions:` lists the session that approved it (see [`orphaned`]).
fn item_carries(items: &[Item], approval: &Value) -> bool {
    let plan = text_at(approval, "plan");
    let sid = text_at(approval, "session");
    items
        .iter()
        .any(|i| i.names_plan(&plan) || (i.state == "running" && i.builds_for(&sid)))
}

/// plans_orphaned: each unheld plan with an open phase that no active queue item carries: an approved
/// plan its session left with work nothing carries. An item carries it when it names the plan, or when
/// its `sessions:` lists the session that approved it while the item is `running`: that session opened
/// an item to build the phase itself, and a second item for it makes two PRs for one phase (dotfiles#7385
/// and #7389, ar-12117). An item parked in review or waiting is not building, so it hides nothing. An
/// unrelated running item of the approving session does hide the plan until it ends: the session holds it.
/// None when the queue cannot be read.
pub fn orphaned(unheld: Vec<Value>, f: &dyn Feeds) -> Option<Vec<Value>> {
    if unheld.is_empty() {
        return Some(unheld);
    }
    let items = items_of(&f.queue("active")?)?;
    Some(
        unheld
            .into_iter()
            .filter(|l| !item_carries(&items, l) && has_open_phase(&text_at(l, "plan")))
            .collect(),
    )
}

/// [`orphaned`] over the live reads; None when the ledger, the sessions or the queue cannot be read.
pub fn orphans() -> Option<Vec<Value>> {
    let home = agent_core::session::home().display().to_string();
    let recent = recent_transcripts(&home, QUIET_MIN);
    orphaned(unheld(&approvals(), &Commands, &recent)?, &Commands)
}

fn details(row: &Value) -> Vec<String> {
    match row.at("details") {
        Value::Arr(a) => a.iter().map(Value::text).collect(),
        Value::Null => Vec::new(),
        other => vec![other.text()],
    }
}

/// The feed's rows; None when it is empty or has no rows array, since a board that cannot be read
/// would show every plan as carried by nothing.
fn feed_rows(board: &str) -> Option<Vec<Value>> {
    let feed = json::parse(board.trim())?;
    match feed.at("rows") {
        Value::Arr(rows) => Some(rows.clone()),
        _ => None,
    }
}

/// The flags a feed read for [`board_rows`] adds, so a row in a sheet's `## Waiting` or aimed at a later
/// release carries its plan too (P1 of ar-12389 found 10 plans carried only there).
pub const CARRY_FLAGS: [&str; 2] = ["--later", "--waiting"];

/// Each row that is not an epic and not done: the feed's `rows`, and its `later` and `waiting`
/// ([`CARRY_FLAGS`]).
fn carrying(board: &str) -> Option<Vec<Value>> {
    let feed = json::parse(board.trim())?;
    let extra = |key: &str| match feed.at(key) {
        Value::Arr(rows) => rows.clone(),
        _ => Vec::new(),
    };
    let mut rows = feed_rows(board)?;
    rows.extend(extra("later"));
    rows.extend(extra("waiting"));
    rows.retain(|r| {
        !agent_core::rows::is_epic(r.at("type").as_str()) && r.at("state").as_str() != Some("done")
    });
    Some(rows)
}

/// A row's raw line and detail lines, joined.
fn row_line(row: &Value) -> String {
    let mut line = vec![text_at(row, "raw")];
    line.extend(details(row));
    line.join(" ")
}

/// plan_board_rows: a line ([`row_line`]) for each [`carrying`] row, for [`carried`].
pub fn board_rows(board: &str) -> Option<Vec<String>> {
    Some(carrying(board)?.iter().map(row_line).collect())
}

/// A character a slug or a phase label runs on through.
pub(crate) fn in_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// `line` holds `words`, and not as the start of a longer word.
pub(crate) fn names_word(line: &str, words: &str) -> bool {
    line.match_indices(words)
        .any(|(i, _)| !line[i + words.len()..].starts_with(in_word))
}

/// A line names the plan `<slug>.md` as a path (`/<slug>.md`) or as the older `<slug> P<n>` title.
fn line_names(line: &str, slug: &str) -> bool {
    let title = format!("{slug} P");
    names_word(line, &format!("/{slug}.md"))
        || line.match_indices(&title).any(|(i, _)| {
            line[i + title.len()..].starts_with(|c: char| c.is_ascii_digit())
                && !line[..i].ends_with(|c: char| in_word(c) || c == '.' || c == '/')
        })
}

/// A PLANS_FILED record (`<plan>\t<n,n>`, the phases open when reconcile_plans filed it; none before
/// ar-4900) covers every phase of `plan` open now.
fn filed_covers(filed: &str, plan: &str) -> bool {
    let records: Vec<(&str, Option<&str>)> = filed
        .lines()
        .map(|l| {
            let mut cells = l.split('\t');
            (cells.next().unwrap_or(""), cells.next())
        })
        .filter(|(p, _)| basename(p) == basename(plan))
        .collect();
    if records.is_empty() {
        return false;
    }
    let open: Vec<String> = plans::phase_list(plan)
        .iter()
        .filter(|p| p.at("state").as_str() == Some("open"))
        .map(|p| p.at("n").text())
        .collect();
    records.iter().any(|(_, phases)| {
        phases.is_none_or(|ns| {
            let set: HashSet<&str> = ns.split(',').collect();
            open.iter().all(|n| set.contains(n.as_str()))
        })
    })
}

/// plan_carried, reconcile_plans' test: the board carries an orphaned plan's open phases: a row
/// ([`board_rows`]) names its file, or a filing record in `filed` covers every phase open now, so a
/// phase the human dropped from the board is not filed again.
pub fn carried(plan: &str, rows: &[String], filed: &str) -> bool {
    row_names(plan, rows) || was_filed(plan, filed)
}

/// A row ([`board_rows`]) names the plan's file.
fn row_names(plan: &str, rows: &[String]) -> bool {
    let name = basename(plan);
    let slug = name.strip_suffix(".md").unwrap_or(name);
    rows.iter()
        .flat_map(|r| r.lines())
        .any(|l| line_names(l, slug))
}

/// Every open phase of `plan` has a row in `ids`, its own or one it takes. A phase that closes out a row
/// filed before the plan is held by that row, whose text names no plan; reap ticks the phase when it
/// closes.
fn phases_rowed(plan: &str, ids: &HashSet<String>) -> bool {
    let phases = plans::phases(plan, true);
    let mut open = phases.iter().filter(|p| p.state == "open").peekable();
    let held = |p: &plans::Phase| {
        p.row.iter().any(|r| ids.contains(r))
            || plans::phase_takes(&p.name).iter().any(|r| ids.contains(r))
    };
    open.peek().is_some() && open.all(held)
}

/// A filing record in `filed` covers every phase of `plan` open now.
fn was_filed(plan: &str, filed: &str) -> bool {
    std::fs::read(filed).is_ok_and(|b| filed_covers(&String::from_utf8_lossy(&b), plan))
}

/// The [`carrying`] rows hold `plan`: one names it, or, once it was filed, each open phase has one
/// ([`phases_rowed`]).
fn rows_hold(plan: &str, filed: &str, rows: &[Value]) -> bool {
    let lines: Vec<String> = rows.iter().map(row_line).collect();
    let ids: HashSet<String> = rows.iter().map(|r| text_at(r, "id")).collect();
    row_names(plan, &lines) || (was_filed(plan, filed) && phases_rowed(plan, &ids))
}

/// A plan [`unfiled`] counts, by its newest approval.
pub struct Unfiled {
    pub plan: String,
    pub project: String,
    /// When it was approved, in unix seconds.
    pub approved: i64,
    /// Why it counts: a blind spot ([`FILED_ONCE`], [`BARE`], an open window), else its last filing
    /// failure on record, or [`NOT_TRIED`].
    pub why: String,
}

/// The reason of a plan with no failure on record: reconcile_plans files every orphan each pass, so
/// none means no pass reached it.
pub const NOT_TRIED: &str =
    "no filing tried: no fleet-dispatch pass has reached it (dispatch held, or its board read failed)";

/// The reason a failure note (`<epoch>\t<why>`, [`unfiled_dir`]) gives, with the day it was written.
fn failure(note: &str) -> Option<String> {
    let (at, why) = note.trim_end().split_once('\t')?;
    (!why.is_empty()).then(|| {
        let day = at
            .parse()
            .map_or_else(|_| "?".to_string(), fleet_base::clock::local_day);
        format!("{why} ({day})")
    })
}

/// The reason of a plan whose only owner is a filing record: reconcile_plans filed it once and will
/// not again, and no task or row of it is left.
/// reconcile_plans leaves it, so the reason names the two ways out.
pub const FILED_ONCE: &str =
    "filed once, but no live task, row or session holds it now: queue its open phases (agent-queue add --plan) or mark them dropped (- [-])";

/// The reason of a plan with no checklist whose session left nothing on record.
pub const BARE: &str = "no Phases list, and its session ended with no task and no Results: \
     add the Results it reached, or a Phases list to queue";

/// The reason of a plan whose open window has queued none of its `n` open phases.
fn window_why(n: usize) -> String {
    format!("its window is open but queued none of its {n} open phases (no phase has a row id)")
}

/// What work a plan holds for the count to lose.
enum Work {
    /// Its open phases, and whether one of them carries a row id.
    Phases { open: usize, marked: bool },
    /// No checklist, no Results, and Changes that name a change.
    Bare,
}

/// The work of `plan`, None when it has none to lose: no file, a pointer stub (the plan it names has
/// its own approval, and one whose plan is gone holds no work of its own), superseded, every phase closed or dropped, or no checklist with a Results
/// section or Changes that say nothing changes.
fn work(plan: &str) -> Option<Work> {
    let text = plans::read(plan)?;
    if plans::stub_line(&text).is_some() || plans::superseded(plan) {
        return None;
    }
    let phases = plans::phases(plan, true);
    if phases.is_empty() {
        return (!plans::has_results(&text) && !plans::changes_none(&text)).then_some(Work::Bare);
    }
    let open: Vec<_> = phases.iter().filter(|p| p.state == "open").collect();
    (!open.is_empty()).then(|| Work::Phases {
        open: open.len(),
        marked: open.iter().any(|p| p.row.is_some()),
    })
}

/// plans_unqueued's plans, oldest approval first: each approved plan with work ([`work`]) that no live
/// task, open row (later and waiting ones too: one that names the plan, or, once it was
/// filed, the rows its open phases carry or take, [`phases_rowed`]) or live session owns, named with why. A filing record
/// owns nothing here, as [`carried`] lets it for reconcile_plans: its task may be long gone
/// ([`FILED_ONCE`]). A session holds a plan unless it has two or more open phases and none carries a
/// row id ([`window_why`]), and a plan with no checklist counts once its session ended ([`BARE`]). The
/// rest give why their filing failed (`unfiled`, the failure notes' dir), else [`NOT_TRIED`]. None
/// when the plans, the queue or, with a plan to name, the board cannot be read.
pub fn unfiled(
    l: &Ledger,
    f: &dyn Feeds,
    recent: &HashSet<String>,
    filed: &str,
    unfiled: &str,
) -> Option<Vec<Unfiled>> {
    let lost: Vec<(Value, Option<String>)> = newest_held(l, f, recent)?
        .into_iter()
        .filter_map(|(e, held)| {
            let why = match (work(&text_at(&e, "plan"))?, held) {
                (Work::Phases { open, marked }, true) => {
                    (open >= 2 && !marked).then(|| window_why(open))?
                }
                (Work::Bare, true) => return None,
                (Work::Bare, false) => BARE.to_string(),
                (Work::Phases { .. }, false) => return Some((e, None)),
            };
            Some((e, Some(why)))
        })
        .collect();
    if lost.is_empty() {
        return Some(Vec::new());
    }
    let items = items_of(&f.queue("active")?)?;
    let lost: Vec<_> = lost
        .into_iter()
        .filter(|(e, _)| !item_carries(&items, e))
        .collect();
    if lost.is_empty() {
        return Some(Vec::new());
    }
    let rows = carrying(&f.board(&CARRY_FLAGS.map(String::from))?)?;
    let mut out: Vec<Unfiled> = lost
        .into_iter()
        .filter(|(e, _)| !rows_hold(&text_at(e, "plan"), filed, &rows))
        .map(|(e, why)| {
            let plan = text_at(&e, "plan");
            let why = why.unwrap_or_else(|| {
                if was_filed(&plan, filed) {
                    return FILED_ONCE.to_string();
                }
                std::fs::read(Path::new(unfiled).join(basename(&plan)))
                    .ok()
                    .and_then(|b| failure(&String::from_utf8_lossy(&b)))
                    .unwrap_or_else(|| NOT_TRIED.to_string())
            });
            Unfiled {
                project: text_at(&e, "project"),
                approved: epoch_field(&e).floor() as i64,
                plan,
                why,
            }
        })
        .collect();
    out.sort_by(|a, b| (a.approved, &a.plan).cmp(&(b.approved, &b.plan)));
    Some(out)
}

/// [`unfiled`] over the live ledger, transcripts, filing record and failure notes.
pub fn backlog(f: &dyn Feeds) -> Option<Vec<Unfiled>> {
    let home = agent_core::session::home().display().to_string();
    unfiled(
        &approvals(),
        f,
        &recent_transcripts(&home, QUIET_MIN),
        &filed(),
        &unfiled_dir(),
    )
}

/// Each board row the plan owns, sorted: what every phase line takes, ticked or not,
/// and its `rows:` line, which its last phase closes. None of a plan that is not there.
fn taken_rows(plan: &str) -> BTreeSet<String> {
    let Some(text) = plans::read(plan) else {
        return BTreeSet::new();
    };
    let mut out: BTreeSet<String> = plans::phase_list_text(&text)
        .iter()
        .flat_map(|p| plans::phase_takes(&text_at(p, "name")))
        .collect();
    out.extend(plans::rows(&text));
    out
}

/// The sentence add --plan's brief for a phase names it by.
pub(crate) const PHASE_SENTENCE: &str = "Phases? [0-9]+[a-z]?( and [0-9]+[a-z]?)* of the plan ";

/// A row agent-queue add --plan filed for a plan's phase, or for a whole plan: its brief has one of
/// these sentences. Such a row is the plan's own chain, never a loose row.
struct PhaseRow(Ere);

impl PhaseRow {
    fn new() -> PhaseRow {
        PhaseRow(Ere::new(&format!(
            "(^|[[:space:]])({PHASE_SENTENCE}|{LEAD})"
        )))
    }

    fn is(&self, row: &Value) -> bool {
        self.0.is_match(&details(row).join("\n"))
    }
}

/// An open agent-lane row with an id.
fn open_agent(row: &Value) -> bool {
    row.at("state").as_str() == Some("open")
        && row.at("owner").as_str() == Some("agent")
        && !text_at(row, "id").is_empty()
}

/// Which queue item filed which rows in the record's week, from the chain event log: one it added
/// itself (`added`, by it) and one inbox-triage filed from its outbox line (`filed`, the line's
/// `#from/<item>`). The board keeps no `#from/` tag, so this is the one place that says who filed a
/// row. None for a record that does not parse.
fn filed_by(log: &str) -> Option<HashMap<String, Vec<String>>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for event in json::stream(log) {
        let (e, _) = event.ok()?;
        let id = text_at(&e, "id");
        if e.at("lane").as_str() != Some("agent") || id.is_empty() {
            continue;
        }
        let text = text_at(&e, "text");
        let by: Vec<String> = match e.at("action").as_str() {
            Some("added") if !text_at(&e, "by").is_empty() => vec![text_at(&e, "by")],
            Some("filed") => text
                .split_whitespace()
                .filter_map(|w| w.strip_prefix("#from/"))
                .map(String::from)
                .collect(),
            _ => Vec::new(),
        };
        for item in by {
            let ids = out.entry(item).or_default();
            if !ids.contains(&id) {
                ids.push(id.clone());
            }
        }
    }
    Some(out)
}

/// The loose gate's rows (`land::gate::item`): each row `item` filed still open on the agent lane that no phase of the plan
/// takes, not a plan's phase row, and not `own`, the row the item works: a found blocker the plan does
/// not own. None when the record or the board cannot be read.
pub fn loose_rows(plan: &str, item: &str, own: &str, f: &dyn Feeds) -> Option<Vec<String>> {
    let filed = filed_by(&f.log()?)?.remove(item).unwrap_or_default();
    if filed.is_empty() {
        return Some(filed);
    }
    let rows = feed_rows(&f.board(&by_id(&filed))?)?;
    let (taken, phase) = (taken_rows(plan), PhaseRow::new());
    Some(
        rows.iter()
            .filter(|r| open_agent(r) && !phase.is(r))
            .map(|r| text_at(r, "id"))
            .filter(|id| id != own && !taken.contains(id))
            .collect(),
    )
}

/// The row's title, its checkbox, comment, tags and non-ASCII taken off, `takes` spelled so it takes
/// nothing, at most 90 characters.
fn title(text: &str) -> String {
    let t = bare_text(text);
    let t: String = t.chars().filter(|c| (' '..='~').contains(c)).collect();
    let t = Ere::icase("takes ").replace(&t, "takes_", true);
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    t.chars().take(90).collect()
}

/// A board line with its checkbox, trailing comment and tags taken off.
fn bare_text(text: &str) -> String {
    let t = Ere::new("^- \\[.\\] ").replace(text, "", false);
    let t = t.split("<!--").next().unwrap_or("");
    Ere::new("(^|[[:space:]])#[^[:space:]]+").replace(t, "", true)
}

/// The id of each system's standing epic, `epic(<system>): <system> to standard` (notes-cli
/// standing.rs). Every typed row with no feature epic is linked under one, so a plan naming one claims
/// only the rows its items filed, never the whole system's (2026-12-08: 62 of 77 loose rows sat under
/// six standing epics).
fn standing_epics(rows: &[Value]) -> HashSet<String> {
    rows.iter()
        .filter(|r| agent_core::rows::is_epic(r.at("type").as_str()))
        .filter_map(|r| {
            let id = text_at(r, "id");
            let t = bare_text(&text_at(r, "text"));
            let (area, title) = t.strip_prefix("epic(")?.split_once("):")?;
            let standing = title
                .trim()
                .eq_ignore_ascii_case(&format!("{area} to standard"));
            (standing && !id.is_empty()).then_some(id)
        })
        .collect()
}

/// Which plans plans_loose reads.
pub enum Plans<'a> {
    /// One plan file, ledger or not.
    One(&'a str),
    /// The newest approval of each file name on the ledger, newest first.
    Approved(&'a Ledger),
}

struct Candidate {
    plan: String,
    base: String,
    epic: String,
    open: bool,
    /// It has a `## Phases` section, so a phase can be added to it.
    phases: bool,
}

/// plans_loose: `{plan, row, project, title}` for each open agent-lane row a plan owns no phase for: a
/// row of its `epic:` while the plan is still open (plans::open), or one a queue item naming the plan
/// filed, that no plan's phase takes. A finished plan claims no row of its epic: that row is the epic's
/// own work and already waits on the board (2026-11-29: 96 filed, 92 dropped as dups). A row goes to
/// the first plan that claims it and has a `## Phases` section: no phase can be added to a plan with
/// none, so its claim was a red nothing could clear, and hid the row from a plan that could take it
/// (ar-11056). Not rows of a plan's own chain, an epic, a check(epics) verify row, or the row an item
/// of the plan works, nor one a live item works: a phase closing it out ran a second session beside that
/// item (ar-11954). None, never empty, when the ledger, board, chain event log or queue cannot be
/// read: a blind pass finds none.
pub fn loose(which: Plans, f: &dyn Feeds, home: &str) -> Option<Vec<Value>> {
    let files = plan_files(which)?;
    if files.is_empty() {
        return Some(Vec::new());
    }
    // the queue first: an item naming a plan makes it a candidate, as an epic: line does
    let listing = f.queue("all")?;
    let (slugs, own_row) = plan_items(&listing)?;
    let worked = worked_rows(&listing)?;
    let candidates = candidates(files, &slugs, home);
    if candidates.is_empty() {
        return Some(Vec::new());
    }
    let rows = feed_rows(&f.board(&[])?)?;
    let standing = standing_epics(&rows);
    let rows = claimable(&rows);
    let filed = filed_by(&f.log()?)?;
    let mut found: Vec<(&Candidate, &Value)> = Vec::new();
    for c in &candidates {
        let items = slugs.get(&c.base).map(Vec::as_slice).unwrap_or_default();
        let own: HashSet<&String> = items.iter().filter_map(|s| own_row.get(s)).collect();
        let by_items: HashSet<&String> = items
            .iter()
            .filter_map(|s| filed.get(s))
            .flatten()
            .collect();
        let claims = c.open && !c.epic.is_empty() && !standing.contains(&c.epic);
        for r in &rows {
            let id = text_at(r, "id");
            let linked = (claims && text_at(r, "parent") == c.epic) || by_items.contains(&id);
            if linked && !own.contains(&id) && !worked.contains(&id) {
                found.push((c, r));
            }
        }
    }
    Some(untaken(found))
}

/// Minutes a row may stay loose before it counts as one reconcile_plans failed to take: two passes of its
/// 15-minute timer. measured: 138 of 141 takes of 2026-12-25 to 31 came within 20 min of the row's last
/// event, and the other three after 7 h or more (ar-13276)
pub const TAKE_MIN: i64 = 30; // mechanism: two passes of fleet-dispatch's timer

/// The events that put a row on the board or hand it back with no item, so can make it loose. A bookkeeping
/// event (an edit, a tag, a skip) is not one: a repeated one would keep a stuck row young forever.
const OPENED: [&str; 6] = [
    "added",
    "filed",
    "reopened",
    "released",
    "unstarted",
    "item-cancelled",
];

/// When each row was last opened, from the chain event log ([`OPENED`]).
fn opened_at(log: &str) -> Option<HashMap<String, i64>> {
    let mut out: HashMap<String, i64> = HashMap::new();
    for event in json::stream(log) {
        let (e, _) = event.ok()?;
        if !e.at("action").as_str().is_some_and(|a| OPENED.contains(&a)) {
            continue;
        }
        if let Some(t) = stamp_epoch(&text_at(&e, "ts")) {
            let at = out.entry(text_at(&e, "id")).or_insert(t);
            *at = t.max(*at);
        }
    }
    Some(out)
}

/// The loose rows of the approved plans that reconcile_plans had time to take and did not: [`loose`] less
/// each row opened, or whose plan was approved, under [`TAKE_MIN`] before `now`, which its next pass takes.
/// A row with no opening event in the log is older than the log, so it counts.
pub fn stuck(l: &Ledger, f: &dyn Feeds, home: &str, now: i64) -> Option<Vec<Value>> {
    let rows = loose(Plans::Approved(l), f, home)?;
    if rows.is_empty() {
        return Some(rows);
    }
    let opened = opened_at(&f.log()?)?;
    let approved: HashMap<String, i64> = by_plan(l.entries()?)
        .into_iter()
        .filter_map(newest)
        .map(|e| (text_at(&e, "plan"), epoch_field(&e) as i64))
        .collect();
    let since = |r: &Value| {
        let row = opened.get(&text_at(r, "row"));
        let plan = approved.get(&text_at(r, "plan"));
        row.max(plan).copied().unwrap_or(0)
    };
    Some(
        rows.into_iter()
            .filter(|r| now - since(r) >= TAKE_MIN * 60)
            .collect(),
    )
}

/// The files plans_loose reads; None when the ledger cannot be read.
fn plan_files(which: Plans) -> Option<Vec<String>> {
    Some(match which {
        Plans::One(p) => vec![p.to_string()],
        Plans::Approved(l) => {
            let mut kept: Vec<Value> = by_plan(l.entries()?)
                .into_iter()
                .filter_map(newest)
                .collect();
            kept.sort_by(|a, b| epoch_field(b).total_cmp(&epoch_field(a)));
            kept.iter().map(|e| text_at(e, "plan")).collect()
        }
    })
}

/// The plans that can claim a row: one with an `epic:` line or an item naming it, not superseded.
fn candidates(
    files: Vec<String>,
    slugs: &HashMap<String, Vec<String>>,
    home: &str,
) -> Vec<Candidate> {
    files
        .into_iter()
        .filter_map(|plan| {
            let text = plans::read(&plan)?;
            let name = basename(&plan).to_string();
            let epic = plans::epic_id(&text).unwrap_or_default();
            let named = !epic.is_empty() || slugs.contains_key(&name);
            (named && !plans::superseded(&plan)).then(|| Candidate {
                open: plans::open(&plan, home),
                phases: plans::has_phases(&text),
                base: name,
                epic,
                plan,
            })
        })
        .collect()
}

/// The open agent rows a plan may claim: no epic, no check(epics) verify row, no plan's phase row.
fn claimable(rows: &[Value]) -> Vec<&Value> {
    let phase = PhaseRow::new();
    let verify = Ere::new("^(- \\[.\\] )?check\\(epics\\)");
    rows.iter()
        .filter(|r| open_agent(r) && !agent_core::rows::is_epic(r.at("type").as_str()))
        .filter(|r| !verify.is_match(&text_at(r, "text")) && !phase.is(r))
        .collect()
}

/// plans_loose's answer: each found row once, under the first plan that found it and can be given a
/// phase, a row any of these plans takes (its `rows:` line too) being owned whichever plan found it loose.
fn untaken(found: Vec<(&Candidate, &Value)>) -> Vec<Value> {
    let finders: BTreeSet<&str> = found.iter().map(|(c, _)| c.plan.as_str()).collect();
    let taken: HashSet<String> = finders.into_iter().flat_map(taken_rows).collect();
    let mut seen = HashSet::new();
    found
        .into_iter()
        .filter(|(c, r)| {
            let id = text_at(r, "id");
            c.phases && !taken.contains(&id) && seen.insert(id)
        })
        .map(|(c, r)| {
            Value::Obj(vec![
                ("plan".into(), Value::Str(c.plan.clone())),
                ("row".into(), r.at("id").clone()),
                ("project".into(), r.at("project").clone()),
                ("title".into(), Value::Str(title(&text_at(r, "text")))),
            ])
        })
        .collect()
}

type PlanItems = (HashMap<String, Vec<String>>, HashMap<String, String>);

/// The queue listing as the items of each plan file name (an item's `plan:`, or a `/plans/` path in
/// its task) and the row each item works.
fn plan_items(listing: &str) -> Option<PlanItems> {
    let named = Ere::new("/plans/([^/[:space:]]+/)*([^/[:space:]]+\\.md)");
    let (mut slugs, mut rows) = PlanItems::default();
    for v in slurp(listing, "the queue")? {
        let slug = text_at(&v, "slug");
        let task = text_at(&v, "task");
        let mut names: BTreeSet<String> = task
            .split_whitespace()
            .flat_map(|w| named.each(w))
            .map(|m| basename(&m).to_string())
            .collect();
        names.insert(basename(&text_at(&v, "plan")).to_string());
        names.remove("");
        for name in names {
            slugs.entry(name).or_default().push(slug.clone());
        }
        let row = text_at(&v, "row");
        if !row.is_empty() {
            rows.insert(slug, row);
        }
    }
    Some((slugs, rows))
}

/// The id of each row a live item (queued, running or in review) works, from the queue listing.
fn worked_rows(listing: &str) -> Option<HashSet<String>> {
    Some(
        slurp(listing, "the queue")?
            .iter()
            .filter(|v| {
                matches!(
                    v.at("state").as_str(),
                    Some("queued" | "running" | "review")
                )
            })
            .filter_map(|v| text_at(v, "row").rsplit(':').next().map(str::to_string))
            .filter(|id| !id.is_empty())
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    struct Fake {
        queue: Option<&'static str>,
        board: String,
        log: &'static str,
        live: Option<&'static str>,
    }

    impl Feeds for Fake {
        fn queue(&self, _: &str) -> Option<String> {
            self.queue.map(String::from)
        }
        fn board(&self, _: &[String]) -> Option<String> {
            Some(self.board.clone())
        }
        fn log(&self) -> Option<String> {
            Some(self.log.into())
        }
        fn live_sessions(&self) -> Option<String> {
            self.live.map(String::from)
        }
    }

    fn fake(board: &str) -> Fake {
        Fake {
            queue: Some(""),
            board: board.into(),
            log: "",
            live: Some("running\n"),
        }
    }

    const PLAN: &str =
        "# P\n\nepic: ar-9\n\n## Phases\n\n- [x] P1 one (takes ar-92)\n- [ ] P2 two\n";

    fn row(id: &str, extra: &str) -> String {
        format!(
            r#"{{"project":"game","owner":"agent","state":"open","id":"{id}","type":"fix","parent":"ar-9","text":"- [ ] fix(x): takes {id} #prio/high <!-- id:{id} -->"{extra}}}"#
        )
    }

    fn ledger(s: &Scratch, lines: &[String]) -> Ledger {
        let file = s.0.join("approved.jsonl");
        write(&file, &lines.join("\n"));
        Ledger {
            file: file.to_string_lossy().into_owned(),
            since: None,
        }
    }

    fn entry(epoch: i64, plan: &str, session: &str) -> String {
        format!(r#"{{"epoch":{epoch},"plan":"{plan}","session":"{session}"}}"#)
    }

    #[test]
    fn a_failure_note_gives_its_reason_and_day() {
        assert_eq!(
            failure("bad\theld: its epic waits\n").unwrap(),
            "held: its epic waits (?)"
        );
        assert!(failure("1796781600\tadd failed: no\ttab")
            .unwrap()
            .starts_with("add failed: no\ttab ("));
        // NEGATIVE CONTROL: a note with no reason gives none
        assert_eq!(failure("1796781600\t\n"), None);
        assert_eq!(failure("1796781600"), None);
    }

    #[test]
    fn a_plan_is_unheld_at_its_newest_approval_unless_a_session_of_any_holds_it() {
        let s = Scratch::new("planlinks-unheld");
        let l = ledger(
            &s,
            &[
                entry(9_000_000, "/a/b.md", "gone"),
                entry(9_500_000, "/c/b.md", "gone2"),
                entry(9_500_000, "/a/held.md", "gone"),
                entry(9_600_000, "/c/held.md", "running"),
                entry(9_700_000, "/a/quiet.md", "wrote"),
                entry(1, "/a/old.md", "gone"),
            ],
        );
        let recent = HashSet::from(["wrote.jsonl".to_string()]);
        let got = unheld(&l, &fake(""), &recent).unwrap();
        let plans: Vec<String> = got.iter().map(|v| text_at(v, "plan")).collect();
        // an approval of any age counts: old.md's is from 1970 (ar-12392 took the 30-day window off)
        assert_eq!(plans, ["/c/b.md", "/a/old.md"]);
        // NEGATIVE CONTROL: sessions that cannot be read give no answer, never "nothing is held"
        let blind = Fake {
            live: None,
            ..fake("")
        };
        assert_eq!(unheld(&l, &blind, &recent), None);
    }

    #[test]
    fn a_board_line_or_a_filing_record_carries_a_plan_and_a_near_name_does_not() {
        let s = Scratch::new("planlinks-carried");
        let plan = s.0.join("my-plan.md");
        write(&plan, PLAN);
        let plan = plan.to_string_lossy().into_owned();
        let filed = s.0.join("plans-filed").to_string_lossy().into_owned();
        let one = |l: &str| carried(&plan, &[l.to_string()], &filed);
        assert!(one("Phase 2 of /p/my-plan.md: go"));
        assert!(one("my-plan P2 the second"));
        assert!(!one("Phase 2 of /p/my-plan.mdx"));
        assert!(!one("see my-plan.md"));
        assert!(!one("x-my-plan P2 other"));
        assert!(!one("my-plan Pending"));
        write(Path::new(&filed), &format!("{plan}\t1,2\n"));
        assert!(one("nothing"));
        write(Path::new(&filed), &format!("{plan}\t7\n"));
        assert!(!one("nothing"));
        write(Path::new(&filed), "/elsewhere/my-plan.md\n");
        assert!(one("nothing"));
    }

    #[test]
    fn a_loose_row_is_of_the_epic_of_an_open_plan_and_taken_by_none() {
        let s = Scratch::new("planlinks-loose");
        let plan = s.0.join("p.md");
        write(&plan, PLAN);
        let plan = plan.to_string_lossy().into_owned();
        let phase_row = row(
            "ar-93",
            r#","details":["Phase 2 of the plan /p/p.md: two"]"#,
        );
        let board = format!(
            r#"{{"rows":[{},{},{phase_row}]}}"#,
            row("ar-91", ""),
            row("ar-92", "")
        );
        let got = loose(Plans::One(&plan), &fake(&board), "/h").unwrap();
        assert_eq!(
            Value::Arr(got).to_json(),
            format!(
                r#"[{{"plan":"{plan}","row":"ar-91","project":"game","title":"fix(x): takes_ar-91"}}]"#
            )
        );
        // A row a live item works is that item's, so no phase closes it out beside it (ar-11954).
        let worked = Fake {
            queue: Some(r#"{"slug":"ar-91","state":"running","task":"fix it","row":"game:ar-91"}"#),
            ..fake(&board)
        };
        assert_eq!(loose(Plans::One(&plan), &worked, "/h"), Some(vec![]));
        // NEGATIVE CONTROL: a done item works it no more, so the row is loose again.
        let done = Fake {
            queue: Some(r#"{"slug":"ar-91","state":"done","task":"fix it","row":"game:ar-91"}"#),
            ..fake(&board)
        };
        assert_eq!(loose(Plans::One(&plan), &done, "/h").unwrap().len(), 1);
        // a standing epic claims none of its rows
        let standing = format!(
            r#"{{"rows":[{},{{"type":"epic","id":"ar-9","text":"- [ ] epic(x): X to standard #c1"}}]}}"#,
            row("ar-91", "")
        );
        assert_eq!(
            loose(Plans::One(&plan), &fake(&standing), "/h"),
            Some(vec![])
        );
        // NEGATIVE CONTROL: a board that cannot be read is no answer
        assert_eq!(loose(Plans::One(&plan), &fake(""), "/h"), None);
    }

    #[test]
    fn a_plan_with_no_phases_section_leaves_its_epics_row_to_one_that_can_take_it() {
        let s = Scratch::new("planlinks-no-phases");
        let bare = s.0.join("bare.md");
        write(&bare, "# B\n\nepic: ar-9\n\n## Changes\n\n- one\n");
        let taker = s.0.join("taker.md");
        write(&taker, PLAN);
        let (bare, taker) = (bare.to_string_lossy(), taker.to_string_lossy());
        let f = fake(&format!(r#"{{"rows":[{}]}}"#, row("ar-91", "")));
        let claimed_by = |lines: &[String]| -> Vec<String> {
            let got = loose(Plans::Approved(&ledger(&s, lines)), &f, "/h").unwrap();
            got.iter().map(|v| text_at(v, "plan")).collect()
        };
        let newer = entry(9_900_000, &bare, "a");
        assert!(claimed_by(std::slice::from_ref(&newer)).is_empty());
        // the bare plan is the newer approval, and the older plan still gets the row
        let both = [newer, entry(9_800_000, &taker, "b")];
        assert_eq!(claimed_by(&both), [taker.to_string()]);
        // a row its `rows:` line names is owned, so the older plan is not handed it
        write(Path::new(&*bare), "# B\n\nepic: ar-9\nrows: ar-91\n");
        assert!(claimed_by(&both).is_empty());
    }

    #[test]
    fn a_loose_row_is_stuck_only_once_two_reconcile_passes_could_have_taken_it() {
        let s = Scratch::new("planlinks-stuck");
        let plan = s.0.join("p.md");
        write(&plan, PLAN);
        let plan = plan.to_string_lossy().into_owned();
        let opened = stamp_epoch("2026-12-31T20:29:41.027435128-08:00").unwrap();
        let f = Fake {
            log: r#"{"ts":"2026-12-31T12:00:00-08:00","action":"added","lane":"agent","id":"ar-91"}
{"ts":"2026-12-31T20:29:41.027435128-08:00","action":"released","lane":"agent","id":"ar-91"}
{"ts":"2026-12-31T21:30:00-08:00","action":"skipped","lane":"agent","id":"ar-91"}"#,
            ..fake(&format!(r#"{{"rows":[{}]}}"#, row("ar-91", "")))
        };
        let count = |f: &Fake, approved: i64, now: i64| {
            let l = ledger(&s, &[entry(approved, &plan, "a")]);
            stuck(&l, f, "/h", now).map(|r| r.len())
        };
        let grace = TAKE_MIN * 60;
        // the 2026-12-31 20:31 trip: a row two minutes old, which the next pass takes (ar-13276)
        assert_eq!(count(&f, 1, opened + 121), Some(0));
        // NEGATIVE CONTROL: still loose after two passes it counts, and a later skip does not make it young
        assert_eq!(count(&f, 1, opened + grace), Some(1));
        // an old row turns loose when a plan naming its epic is approved
        assert_eq!(count(&f, opened + grace, opened + grace + 60), Some(0));
        // a row the log no longer holds is old
        let forgot = Fake {
            log: "",
            ..fake(&f.board)
        };
        assert_eq!(count(&forgot, 1, opened), Some(1));
    }

    #[test]
    fn an_item_of_the_plan_claims_what_it_filed_and_not_the_row_it_works() {
        let s = Scratch::new("planlinks-filed");
        let plan = s.0.join("done.md");
        write(&plan, "# P\n\n## Phases\n\n- [x] one\n");
        let plan = plan.to_string_lossy().into_owned();
        let f = Fake {
            queue: Some(
                r#"{"slug":"a","task":"Phase 1 of ~/.agent/plans/x/done.md: go","row":"ar-90"}"#,
            ),
            log: r##"{"action":"filed","lane":"agent","id":"ar-91","text":"#from/a fix"}
{"action":"added","lane":"agent","id":"ar-90","by":"a"}
{"action":"added","lane":"human","id":"ar-92","by":"a"}"##,
            ..fake(&format!(
                r#"{{"rows":[{},{},{}]}}"#,
                row("ar-90", ""),
                row("ar-91", ""),
                row("ar-92", "")
            ))
        };
        let got = loose(Plans::One(&plan), &f, "/h").unwrap();
        let ids: Vec<String> = got.iter().map(|v| text_at(v, "row")).collect();
        assert_eq!(ids, ["ar-91"]);
        assert_eq!(
            loose_rows(&plan, "a", "ar-90", &f).unwrap(),
            ["ar-91", "ar-92"]
        );
        assert_eq!(
            loose_rows(&plan, "b", "", &f).unwrap(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_plan_whose_approving_session_has_an_item_is_not_an_orphan() {
        let s = Scratch::new("planlinks-builder");
        let plan = s.0.join("open.md");
        write(&plan, "# P\n\n## Phases\n\n- [ ] P1 one\n");
        let plan = plan.to_string_lossy().into_owned();
        let line = |sid: &str| json::parse(&entry(1, &plan, sid)).unwrap();
        // the planning session builds P1 under its own item, which names no plan (ar-12117)
        let f = Fake {
            queue: Some(
                r#"{"slug":"mine","state":"running","task":"build it","sessions":"old s1"}"#,
            ),
            ..fake("")
        };
        assert!(orphaned(vec![line("s1")], &f).unwrap().is_empty());
        assert_eq!(orphaned(vec![line("s2")], &f).unwrap().len(), 1);
        assert_eq!(orphaned(vec![line("")], &f).unwrap().len(), 1);
        // an item parked in review is not building: it hides nothing
        let parked = Fake {
            queue: Some(r#"{"slug":"mine","state":"review","task":"build it","sessions":"s1"}"#),
            ..fake("")
        };
        assert_eq!(orphaned(vec![line("s1")], &parked).unwrap().len(), 1);
    }

    /// An empty list would read as no orphans, and a full one would queue every plan again.
    #[test]
    fn a_queue_that_cannot_be_read_gives_no_answer_about_orphans() {
        let line = || vec![json::parse(&entry(1, "/p/open.md", "gone")).unwrap()];
        for queue in [None, Some("not json")] {
            let f = Fake { queue, ..fake("") };
            assert!(orphaned(line(), &f).is_none(), "{queue:?}");
        }
        // NEGATIVE CONTROL: a queue that reads and is empty does answer
        assert!(orphaned(line(), &fake("")).is_some());
    }

    /// The count over `plans` (name, text, approving session), each approved at its place in the
    /// list, with `filed` as the filing record: the file names it counts and their reasons.
    fn count(
        s: &Scratch,
        plans: &[(&str, &str, &str)],
        f: &Fake,
        filed: &str,
    ) -> Vec<(String, String)> {
        let lines: Vec<String> = plans
            .iter()
            .enumerate()
            .map(|(i, (name, text, sid))| {
                let p = s.0.join(name);
                write(&p, text);
                entry(1_000 + i as i64, &p.to_string_lossy(), sid)
            })
            .collect();
        let record = s.0.join("plans-filed");
        write(&record, filed);
        let notes = s.0.join("unfiled-notes");
        let got = unfiled(
            &ledger(s, &lines),
            f,
            &HashSet::from(["wrote.jsonl".to_string()]),
            &record.to_string_lossy(),
            &notes.to_string_lossy(),
        )
        .unwrap();
        got.into_iter()
            .map(|u| (basename(&u.plan).to_string(), u.why))
            .collect()
    }

    const NO_ROWS: &str = r#"{"rows":[]}"#;

    #[test]
    fn a_plan_whose_only_owner_is_an_old_filing_record_is_counted() {
        let s = Scratch::new("planlinks-filed-once");
        let plan = s.0.join("once.md").to_string_lossy().into_owned();
        let got = count(
            &s,
            &[("once.md", PLAN, "gone")],
            &fake(NO_ROWS),
            &format!("{plan}\t2\n"),
        );
        assert_eq!(got, [("once.md".to_string(), FILED_ONCE.to_string())]);
        // reconcile_plans still reads the record, so it does not file the plan a second time
        assert!(carried(
            &plan,
            &[],
            &s.0.join("plans-filed").to_string_lossy()
        ));
        // NEGATIVE CONTROL: with no record it is a plain unfiled plan
        let got = count(&s, &[("once.md", PLAN, "gone")], &fake(NO_ROWS), "");
        assert_eq!(got, [("once.md".to_string(), NOT_TRIED.to_string())]);
    }

    #[test]
    fn a_plan_its_open_window_never_queued_is_counted() {
        let s = Scratch::new("planlinks-window");
        let two = "# W\n\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two\n";
        let got = count(&s, &[("w.md", two, "running")], &fake(NO_ROWS), "");
        assert_eq!(got, [("w.md".to_string(), window_why(2))]);
        // a window written to inside the quiet minutes holds it the same way
        assert_eq!(
            count(&s, &[("w.md", two, "wrote")], &fake(NO_ROWS), "").len(),
            1
        );
        // NEGATIVE CONTROL: a phase with a row id was queued, and one open phase is the window's own work
        let marked = "# W\n\n## Phases\n\n- [ ] P1 one <!-- row:ar-5 -->\n- [ ] P2 two\n";
        assert!(count(&s, &[("w.md", marked, "running")], &fake(NO_ROWS), "").is_empty());
        let one = "# W\n\n## Phases\n\n- [x] P1 one\n- [ ] P2 two\n";
        assert!(count(&s, &[("w.md", one, "running")], &fake(NO_ROWS), "").is_empty());
    }

    #[test]
    fn a_plan_with_no_phases_whose_session_left_nothing_is_counted() {
        let s = Scratch::new("planlinks-bare");
        let bare = "# B\n\n## Changes\n\n- Adds: a count\n";
        let got = count(&s, &[("b.md", bare, "gone")], &fake(NO_ROWS), "");
        assert_eq!(got, [("b.md".to_string(), BARE.to_string())]);
        // NEGATIVE CONTROL: its window still open, a Results section, Changes that say none
        assert!(count(&s, &[("b.md", bare, "running")], &fake(NO_ROWS), "").is_empty());
        let results = format!("{bare}\n## Results\n\nlanded #1\n");
        assert!(count(&s, &[("b.md", &results, "gone")], &fake(NO_ROWS), "").is_empty());
        let question = "# Q\n\n## Changes\n\nNone: it answers a question.\n";
        assert!(count(&s, &[("b.md", question, "gone")], &fake(NO_ROWS), "").is_empty());
        // a pointer stub holds no work of its own, even when the plan it names is gone
        let stub = "# S\n\nPhase 2 of ~/.agent/plans/_live/gone-for-good.md: the rest\n";
        assert!(count(&s, &[("b.md", stub, "gone")], &fake(NO_ROWS), "").is_empty());
    }

    /// Six plans sat in the count with each open phase on a dated or gated row (2026-12-31).
    #[test]
    fn a_plan_whose_open_phases_each_carry_an_open_row_is_not_counted() {
        let s = Scratch::new("planlinks-phase-row");
        let plan = "# T\n\n## Phases\n\n- [x] P1 one\n\
                    - [ ] P2 close out ar-93 (takes ar-93) <!-- row:ar-93 -->\n";
        let filed = format!("{}\t2,3\n", s.0.join("t.md").to_string_lossy());
        let counted = |text: &str, board: &str| {
            count(&s, &[("t.md", text, "gone")], &fake(board), &filed).len()
        };
        let on = |key: &str, r: &str| format!(r#"{{"rows":[],"{key}":[{r}]}}"#);
        let open = row("ar-93", "");
        assert_eq!(counted(plan, &format!(r#"{{"rows":[{open}]}}"#)), 0);
        assert_eq!(counted(plan, &on("waiting", &open)), 0);
        assert_eq!(counted(plan, &on("later", &open)), 0);
        // a phase with no row of its own is held by the row it takes
        let takes = plan.replace(" <!-- row:ar-93 -->", "");
        assert_eq!(counted(&takes, &on("waiting", &open)), 0);
        assert_eq!(counted(&takes, NO_ROWS), 1);
        // NEGATIVE CONTROL: no such row, another row, and a second open phase with no row
        assert_eq!(counted(plan, NO_ROWS), 1);
        assert_eq!(counted(plan, &on("waiting", &row("ar-9", ""))), 1);
        let more = format!("{plan}- [ ] P3 three\n");
        assert_eq!(counted(&more, &on("waiting", &open)), 1);
        // and a plan never filed: reconcile_plans still has to file it
        let waiting = on("waiting", &open);
        let got = count(&s, &[("t.md", plan, "gone")], &fake(&waiting), "");
        assert_eq!(got, [("t.md".to_string(), NOT_TRIED.to_string())]);
    }

    #[test]
    fn a_plan_on_a_waiting_row_or_with_its_open_phase_dropped_is_not_counted() {
        let s = Scratch::new("planlinks-controls");
        let waiting = format!(
            r#"{{"rows":[],"waiting":[{}]}}"#,
            row(
                "ar-93",
                r#","details":["Phase 2 of the plan /p/wait.md: two"]"#
            )
        );
        assert!(count(&s, &[("wait.md", PLAN, "gone")], &fake(&waiting), "").is_empty());
        // the same plan with no row is counted, so the waiting row is what owns it
        assert_eq!(
            count(&s, &[("wait.md", PLAN, "gone")], &fake(NO_ROWS), "").len(),
            1
        );
        let dropped = "# D\n\n## Phases\n\n- [x] P1 one\n- [-] P2 two\n";
        let plan = s.0.join("drop.md").to_string_lossy().into_owned();
        let filed = format!("{plan}\t2\n");
        assert!(count(&s, &[("drop.md", dropped, "gone")], &fake(NO_ROWS), &filed).is_empty());
        // and reconcile_plans does not file the dropped phase again: the plan is no orphan
        let line = json::parse(&entry(1, &plan, "gone")).unwrap();
        assert!(orphaned(vec![line], &fake(NO_ROWS)).unwrap().is_empty());
    }
}
