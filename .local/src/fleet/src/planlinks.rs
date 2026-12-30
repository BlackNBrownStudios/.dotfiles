//! Which approved plans and board rows are linked, the one reader of each rule: the plans no session
//! holds, the orphans among them, the board rows that carry one, and the open rows a plan has no phase
//! for. plan-phases.sh reaches it through the `agent-queue store` plan ops (queue/planlinkops.rs), and
//! fleet-bench counts plans_unqueued and plan_rows_loose with it in process (bench/native). The
//! numbers (days, quiet minutes) are plan-phases.sh's: its wrappers pass them to the store ops, and the native
//! callers take the mirrors here, pinned to the lib by a test.

use crate::ere::Ere;
use crate::json::{self, text_at, Value};
use crate::links_rules::LEAD;
use crate::plans;
use crate::queue::owners::Item;
use agent_core::names::basename;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::process::{Command, Stdio};

/// plan-phases.sh `BOARD_GATED_RE`: the tag ERE of a row that waits on a gate.
pub const BOARD_GATED_RE: &str = "^(after|at|ask|pr|hold|rbw|nightly|outbox)/";
/// plan-phases.sh's default `PLAN_DIRS`, a dir a line, before the plan store.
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

/// ARGV's stdout, None when it failed. A test's held script answers it through `crate::output` (test_util::calls).
fn stdout_of(argv: &[&str]) -> Option<String> {
    let mut cmd = Command::new(argv[0]);
    cmd.args(&argv[1..])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let out = crate::output(&mut cmd).ok()?;
    out.status.success().then(|| {
        String::from_utf8(out.stdout)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
    })
}

impl Feeds for Commands {
    fn queue(&self, state: &str) -> Option<String> {
        stdout_of(&["agent-queue", "list", "--json", "--state", state])
    }

    fn board(&self, args: &[String]) -> Option<String> {
        let mut argv = BOARD_ARGV.to_vec();
        argv.extend(args.iter().map(String::as_str));
        stdout_of(&argv)
    }

    fn log(&self) -> Option<String> {
        stdout_of(&LOG_ARGV)
    }

    fn live_sessions(&self) -> Option<String> {
        stdout_of(&["agent-ask", "live-sessions"])
    }
}

/// plan-phases.sh's `PLAN_QUIET_MIN` (a plain assignment, so no env override); bench/native/conf.rs's
/// tests pin it to the bash lib.
pub const QUIET_MIN: i64 = 60; // mechanism: the bash lib's number

/// `$PLAN_STORE`, which plan-phases.sh resolves at load: else the registry's `plans` store.
pub fn store() -> String {
    crate::env_set("PLAN_STORE")
        .unwrap_or_else(|| agent_core::store::path("plans").display().to_string())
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
fn filed() -> String {
    dispatch_record("PLANS_FILED", "plans-filed")
}

/// reconcile_plans' record of why a plan's last filing failed (the plan-unfiled-note store op).
fn unfiled_record() -> String {
    dispatch_record("PLANS_UNFILED", "plans-unfiled")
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
            since: Some(crate::clock::now() - days * 86400),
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

fn epoch(v: &Value) -> f64 {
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
        .max_by(|a, b| epoch(a).total_cmp(&epoch(b)))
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
    if l.is_empty() {
        return Some(Vec::new());
    }
    let live = f.live_sessions()?;
    let live: HashSet<&str> = live.lines().collect();
    Some(
        by_plan(l.entries()?)
            .into_iter()
            .filter(|g| {
                !g.iter()
                    .any(|e| e.at("session").as_str().is_some_and(|s| live.contains(s)))
            })
            .filter_map(newest)
            .filter(|e| {
                !text_at(e, "plan").is_empty()
                    && !recent.contains(&format!("{}.jsonl", text_at(e, "session")))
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
            .filter(|l| {
                let plan = text_at(l, "plan");
                let sid = text_at(l, "session");
                !items
                    .iter()
                    .any(|i| i.names_plan(&plan) || (i.state == "running" && i.builds_for(&sid)))
                    && has_open_phase(&plan)
            })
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

/// plan_board_rows: one line per row that is not an epic and not done, its raw line and detail lines
/// joined, for [`carried`]: the feed's `rows`, and its `later` and `waiting` ([`CARRY_FLAGS`]).
pub fn board_rows(board: &str) -> Option<Vec<String>> {
    let feed = json::parse(board.trim())?;
    let extra = |key: &str| match feed.at(key) {
        Value::Arr(rows) => rows.clone(),
        _ => Vec::new(),
    };
    let mut rows = feed_rows(board)?;
    rows.extend(extra("later"));
    rows.extend(extra("waiting"));
    Some(
        rows.iter()
            .filter(|r| r.at("type").as_str() != Some("epic"))
            .filter(|r| r.at("state").as_str() != Some("done"))
            .map(|r| {
                let mut line = vec![text_at(r, "raw")];
                line.extend(details(r));
                line.join(" ")
            })
            .collect(),
    )
}

/// A line names the plan `<slug>.md` as a path (`/<slug>.md`) or as the older `<slug> P<n>` title.
fn line_names(line: &str, slug: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let path = format!("/{slug}.md");
    let title = format!("{slug} P");
    line.match_indices(&path)
        .any(|(i, _)| !line[i + path.len()..].starts_with(word))
        || line.match_indices(&title).any(|(i, _)| {
            line[i + title.len()..].starts_with(|c: char| c.is_ascii_digit())
                && !line[..i].ends_with(|c: char| word(c) || c == '.' || c == '/')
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

/// plan_carried: the board carries an orphaned plan's open phases: a row ([`board_rows`]) names its
/// file, or a filing record in `filed` covers every phase open now.
pub fn carried(plan: &str, rows: &[String], filed: &str) -> bool {
    let name = basename(plan);
    let slug = name.strip_suffix(".md").unwrap_or(name);
    rows.iter()
        .flat_map(|r| r.lines())
        .any(|l| line_names(l, slug))
        || std::fs::read(filed).is_ok_and(|b| filed_covers(&String::from_utf8_lossy(&b), plan))
}

/// A plan [`unfiled`] counts, by its newest approval.
pub struct Unfiled {
    pub plan: String,
    pub project: String,
    /// When it was approved, in unix seconds.
    pub approved: i64,
    /// Why reconcile_plans has not filed it: its last failure on record, or [`NOT_TRIED`].
    pub why: String,
}

/// The reason of a plan with no failure on record: reconcile_plans files every orphan each pass, so
/// none means no pass reached it.
pub const NOT_TRIED: &str =
    "no filing tried: no fleet-dispatch pass has reached it (dispatch held, or its board read failed)";

/// Set `plan`'s line in reconcile_plans' failure record ([`unfiled_record`]) to `why`, or clear it ([`noted`]).
pub fn note_unfiled(plan: &str, why: Option<&str>) -> std::io::Result<()> {
    let record = std::path::PathBuf::from(unfiled_record());
    let old = std::fs::read_to_string(&record).unwrap_or_default();
    let new = noted(&old, plan, why, agent_core::now());
    if new == old {
        return Ok(());
    }
    if let Some(dir) = record.parent() {
        std::fs::create_dir_all(dir)?;
    }
    agent_core::files::replace(&record, new)
}

/// `record` with `plan`'s lines dropped and, given a `why`, one `<plan>\t<now>\t<why>` line added (tabs and
/// newlines in it made spaces, cut to 300 chars): reconcile_plans' failure record, read by [`failure`].
pub fn noted(record: &str, plan: &str, why: Option<&str>, now: i64) -> String {
    let mut out: String = record
        .lines()
        .filter(|l| l.split('\t').next() != Some(plan))
        .map(|l| format!("{l}\n"))
        .collect();
    if let Some(why) = why.filter(|w| !w.is_empty()) {
        let why: String = why
            .chars()
            .map(|c| if c == '\t' || c == '\n' { ' ' } else { c })
            .take(300)
            .collect();
        out.push_str(&format!("{plan}\t{now}\t{why}\n"));
    }
    out
}

/// The last reason `record` (`<plan>\t<epoch>\t<why>` lines, [`noted`]) gives for `plan`, by file
/// name, with the day it was written.
fn failure(record: &str, plan: &str) -> Option<String> {
    record
        .lines()
        .filter_map(|l| {
            let mut c = l.splitn(3, '\t');
            let (p, at, why) = (c.next()?, c.next()?, c.next()?);
            (basename(p) == basename(plan) && !why.is_empty()).then(|| {
                let day = at
                    .parse()
                    .map_or_else(|_| "?".to_string(), crate::clock::local_day);
                format!("{why} ({day})")
            })
        })
        .next_back()
}

/// plans_unqueued's plans, oldest approval first: each orphan the board (its later and waiting rows
/// too) and the filing record do not carry, with why its filing failed (`unfiled`, the failure record).
/// None when the plans or, with an orphan, the board cannot be read.
pub fn unfiled(
    l: &Ledger,
    f: &dyn Feeds,
    recent: &HashSet<String>,
    filed: &str,
    unfiled: &str,
) -> Option<Vec<Unfiled>> {
    let orphans = orphaned(unheld(l, f, recent)?, f)?;
    if orphans.is_empty() {
        return Some(Vec::new());
    }
    let rows = board_rows(&f.board(&CARRY_FLAGS.map(String::from))?)?;
    let record = std::fs::read(unfiled)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let mut out: Vec<Unfiled> = orphans
        .iter()
        .map(|o| Unfiled {
            plan: text_at(o, "plan"),
            project: text_at(o, "project"),
            approved: epoch(o).floor() as i64,
            why: String::new(),
        })
        .filter(|u| !carried(&u.plan, &rows, filed))
        .map(|u| Unfiled {
            why: failure(&record, &u.plan).unwrap_or_else(|| NOT_TRIED.to_string()),
            ..u
        })
        .collect();
    out.sort_by(|a, b| (a.approved, &a.plan).cmp(&(b.approved, &b.plan)));
    Some(out)
}

/// [`unfiled`] over the live ledger, transcripts, filing record and failure record.
pub fn backlog(f: &dyn Feeds) -> Option<Vec<Unfiled>> {
    let home = agent_core::session::home().display().to_string();
    unfiled(
        &approvals(),
        f,
        &recent_transcripts(&home, QUIET_MIN),
        &filed(),
        &unfiled_record(),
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
pub(crate) const PHASE_SENTENCE: &str = "Phases? [0-9]+( and [0-9]+)* of the plan ";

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
        .filter(|r| r.at("type").as_str() == Some("epic"))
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

/// The files plans_loose reads; None when the ledger cannot be read.
fn plan_files(which: Plans) -> Option<Vec<String>> {
    Some(match which {
        Plans::One(p) => vec![p.to_string()],
        Plans::Approved(l) => {
            let mut kept: Vec<Value> = by_plan(l.entries()?)
                .into_iter()
                .filter_map(newest)
                .collect();
            kept.sort_by(|a, b| epoch(b).total_cmp(&epoch(a)));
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
        .filter(|r| open_agent(r) && r.at("type").as_str() != Some("epic"))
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
    use crate::test_util::{write, Scratch};

    struct Fake {
        queue: &'static str,
        board: String,
        log: &'static str,
        live: Option<&'static str>,
    }

    impl Feeds for Fake {
        fn queue(&self, _: &str) -> Option<String> {
            Some(self.queue.into())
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
            queue: "",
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
    fn the_shells_gate_tags_and_plan_dirs_are_mirrored() {
        let lib = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/plan-phases.sh");
        let text = std::fs::read_to_string(lib).unwrap();
        let [a, b] = PLAN_HOMES.map(|d| format!("$HOME/{d}"));
        for want in [
            format!("\nBOARD_GATED_RE='{BOARD_GATED_RE}'\n"),
            format!("\n: \"${{PLAN_DIRS:={a}:{b}${{PLAN_STORE:+:$PLAN_STORE}}}}\"\n"),
        ] {
            assert!(text.contains(&want), "{want}");
        }
    }

    #[test]
    fn a_note_replaces_the_plans_line_and_a_filing_clears_it() {
        let r = noted("", "/a/p.md", Some("exited 2: no\tsuch\nproject"), 7);
        assert_eq!(r, "/a/p.md\t7\texited 2: no such project\n");
        let r = noted(
            &format!("{r}/b/q.md\t5\theld\n"),
            "/a/p.md",
            Some("held: waits"),
            9,
        );
        assert_eq!(r, "/b/q.md\t5\theld\n/a/p.md\t9\theld: waits\n");
        assert_eq!(noted(&r, "/a/p.md", None, 10), "/b/q.md\t5\theld\n");
        // NEGATIVE CONTROL: another plan's note, even a near name, is kept
        assert_eq!(noted(&r, "/a/p.mdx", None, 10), r);
        assert_eq!(
            noted("", "/a/p.md", Some(&"x".repeat(400)), 1).len(),
            "/a/p.md\t1\t".len() + 301
        );
    }

    #[test]
    fn a_plans_reason_is_its_last_failure_on_record_by_file_name() {
        let record = "/a/p.md\t1796781600\tadd failed: no project\n\
                      /b/other.md\t1796781600\tsomething else\n\
                      /c/p.md\tbad\theld: its epic waits\n";
        let got = failure(record, "/x/p.md").unwrap();
        assert_eq!(got, "held: its epic waits (?)");
        assert!(failure(record, "/x/other.md")
            .unwrap()
            .starts_with("something else ("));
        // NEGATIVE CONTROL: a plan with no line, or a near name, has no failure on record
        assert_eq!(failure(record, "/x/q.md"), None);
        assert_eq!(failure(record, "/x/p.mdx"), None);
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
            queue: r#"{"slug":"ar-91","state":"running","task":"fix it","row":"game:ar-91"}"#,
            ..fake(&board)
        };
        assert_eq!(loose(Plans::One(&plan), &worked, "/h"), Some(vec![]));
        // NEGATIVE CONTROL: a done item works it no more, so the row is loose again.
        let done = Fake {
            queue: r#"{"slug":"ar-91","state":"done","task":"fix it","row":"game:ar-91"}"#,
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
    fn an_item_of_the_plan_claims_what_it_filed_and_not_the_row_it_works() {
        let s = Scratch::new("planlinks-filed");
        let plan = s.0.join("done.md");
        write(&plan, "# P\n\n## Phases\n\n- [x] one\n");
        let plan = plan.to_string_lossy().into_owned();
        let f = Fake {
            queue: r#"{"slug":"a","task":"Phase 1 of ~/.agent/plans/x/done.md: go","row":"ar-90"}"#,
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
            queue: r#"{"slug":"mine","state":"running","task":"build it","sessions":"old s1"}"#,
            ..fake("")
        };
        assert!(orphaned(vec![line("s1")], &f).unwrap().is_empty());
        assert_eq!(orphaned(vec![line("s2")], &f).unwrap().len(), 1);
        assert_eq!(orphaned(vec![line("")], &f).unwrap().len(), 1);
        // an item parked in review is not building: it hides nothing
        let parked = Fake {
            queue: r#"{"slug":"mine","state":"review","task":"build it","sessions":"s1"}"#,
            ..fake("")
        };
        assert_eq!(orphaned(vec![line("s1")], &parked).unwrap().len(), 1);
    }
}
