//! promote: an open board row claimed on its board and added to the queue under its id, with every refusal on
//! the way there. The `promote` verb is the Board tab's Start; a pass's fill, pull-after, triage, the trainee
//! floor and `start --brief` reach the same function through the op. tests/unit/fleet_dispatch/ runs both.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! promote-row [--tags T] [--task T] [--repeat 1] [--mode M] [--now 1] [--restart 1] [--hand 1] [--model M] [--type T] [--clear GATE]   stdin the pass's gates (load_gates' GATES_OUT) and \x1d when it read them, then the candidate; `<first queued item> US <what taking the epic did>`, then what promote says; exit 1, why on stderr, when nothing was promoted (fill.sh promote)

use super::candidates::{latest, load_kinds, ruled, Gates};
use super::locks::{Locks, Work, PAST_FILES};
use super::op::Ops;
use super::promote_tags::{
    add_tag, at_tag, bake_days, hashtags, push_tag, row_item_tags, row_task, title_of, with_brief,
};
use super::rowfacts::{cleanup_of, sprint_rows, Holds};
use super::walkload::{self, Kinds, RowHead};
use super::{adopt, feed, key_text, startrows, stranded, sys, take_epic, verbs, walk};
use crate::child::{run, Opt};
use crate::dispatch_conf::Conf;
use crate::planlinks::BOARD_GATED_RE;
use crate::queue::{addcheck, addrun, itemevent::chain_event};
use crate::store::caller::Caller;
use agent_core::caller::base;
use fleet_base::call::{emit, say, Call};
use fleet_base::clock;
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::path::Path;

pub(super) const OPS: &Ops = &[("promote-row", FLAGS, 0, promote_row)];

const FLAGS: &[&str] = &[
    "--tags",
    "--task",
    "--repeat",
    "--mode",
    "--now",
    "--restart",
    "--hand",
    "--model",
    "--type",
    "--clear",
];

fn promote_row(c: &Call) -> Result<i32, String> {
    let text = c.stdin_text()?;
    let (pass, row) = text.rsplit_once('\x1d').unwrap_or(("", &text));
    let row = json::parse(row).ok_or("promote-row: no candidate on stdin")?;
    let row = Row::of(&row);
    let (on, word) = (
        |f| c.flag(f) == Some("1"),
        |f| c.flag(f).unwrap_or("").to_string(),
    );
    let ask = Ask {
        tags: word("--tags"),
        task: c
            .flag("--task")
            .map_or_else(|| row_task(&row.text), String::from),
        repeat: on("--repeat"),
        mode: word("--mode"),
        now: on("--now"),
        restart: on("--restart"),
        hand: on("--hand"),
        model: word("--model"),
        kind: word("--type"),
        clear: word("--clear"),
        pass_gates: pass.to_string(),
    };
    let rules = match Rules::load() {
        Ok(r) => r,
        Err(rc) => return Ok(rc),
    };
    Ok(promote(&row, &ask, &rules).map_or(1, |t| {
        let epic = if t.epic { t.said.as_str() } else { "" };
        emit(format!("{}\x1f{epic}\n{}\n", t.item, t.said));
        0
    }))
}

/// A hand start's promote of `row` (`start --brief --row`): `task` its brief, past the promote hold,
/// taking a row its own item left started. Some((item, epic took)) for a queued row, the item empty
/// when it queued none to start now; None, the why said, for a refused one. Err is the exit of a
/// setting that cannot be read, said.
pub(super) fn hand_start(
    row: &Value,
    task: String,
    mode: &str,
    now: bool,
) -> Result<Option<(String, String)>, i32> {
    let rules = Rules::load()?;
    let ask = Ask {
        task,
        mode: mode.to_string(),
        now,
        restart: true,
        hand: true,
        ..Ask::default()
    };
    Ok(promote(&Row::of(row), &ask, &rules).map(|t| {
        // the first line, as the bash read EPIC_TOOK
        let said = t.said.lines().next().unwrap_or_default();
        (
            t.item,
            if t.epic {
                said.to_string()
            } else {
                String::new()
            },
        )
    }))
}

/// One pick of a fill: the candidate as a pass names it, its own words the task. The words said on
/// a queued row, None for a refused one (why said on stderr).
pub(super) fn pick(row: &Value, tags: &str, pass_gates: &str, rules: &Rules) -> Option<String> {
    let row = Row::of(row);
    let ask = Ask {
        tags: tags.to_string(),
        task: row_task(&row.text),
        pass_gates: pass_gates.to_string(),
        ..Ask::default()
    };
    promote(&row, &ask, rules).map(|t| t.said)
}

/// route's shape move: the row promoted as a `shaping` check item whose task is `task` (the item ends in
/// board rows, never a PR, and check's exit is report, so a close reads unrated, not no-pr, ar-8837).
/// False for a row not promoted, its why said.
pub(super) fn shaping(row: &Value, task: &str, rules: &Rules) -> bool {
    let ask = Ask {
        tags: "shaping".into(),
        task: task.to_string(),
        kind: "check".into(),
        ..Ask::default()
    };
    promote(&Row::of(row), &ask, rules).is_some()
}

/// The row promote is asked for, as a pass's candidate names it; `text` is empty on a hand promote.
#[derive(Clone, Default)]
pub(super) struct Row {
    pub prof: String,
    pub project: String,
    pub lane: String,
    pub key: String,
    pub area: String,
    pub text: String,
}

impl Row {
    fn of(v: &Value) -> Row {
        let f = |k| key_text(v, k);
        Row {
            prof: f("profile"),
            project: f("project"),
            lane: f("owner"),
            key: f("key"),
            area: f("area"),
            text: f("text"),
        }
    }

    /// `notes ptask` on the row's own board: what it printed, stderr with it; Err the same on a failure.
    pub(super) fn ptask(&self, words: &[&str]) -> Result<String, String> {
        let mut w = vec!["ptask", &self.project];
        if self.lane == "agent" {
            w.extend(["--owner", "agent"]);
        }
        w.extend_from_slice(words);
        notes_both(&self.prof, &w)
    }
}

fn notes_both(prof: &str, words: &[&str]) -> Result<String, String> {
    let mut w = vec!["notes"];
    if !prof.is_empty() {
        w.extend(["--profile", prof]);
    }
    w.extend_from_slice(words);
    let opt = Opt {
        capture_err: true,
        ..Opt::default()
    };
    let r = run(&w, &opt);
    let said = [r.out.trim_end(), r.err.trim_end()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if r.ok() {
        Ok(said)
    } else {
        Err(said)
    }
}

/// What a caller asks of one promote.
#[derive(Default)]
struct Ask {
    tags: String,
    task: String,
    /// The human's own Start: a row whose item already finished is queued again.
    repeat: bool,
    /// The item's mode; `plan` keeps the one plan item it asked for.
    mode: String,
    /// `start --now`, never a fill: past a pending #after/, a parent, an off project and a needs: wait.
    now: bool,
    /// Takes a row left started by its own item that closed with no live one (`restarted`).
    restart: bool,
    /// A hand start or promote, which the human runs past the promote hold.
    hand: bool,
    model: String,
    /// The item's type in place of the one the row's words give (route files a shaping item as check,
    /// whose exit is report, ar-8837); a plan row ignores it.
    kind: String,
    /// A gate the caller has proof is clear: pull-after's row, which may still read open.
    clear: String,
    /// The gates the pass already read (load_gates' GATES_OUT); empty for none.
    pass_gates: String,
}

struct Took {
    /// The first queued item; empty for an epic, and for a chain whose every phase went on its own row.
    item: String,
    said: String,
    epic: bool,
}

/// The dispatch settings a promote reads.
pub(super) struct Rules {
    off: String,
    cleanup: String,
    cleanup_not: String,
    pub kinds: Kinds,
}

impl Rules {
    /// Err is the exit of a setting that cannot be read, said.
    pub(super) fn load() -> Result<Rules, i32> {
        let bad = |why: &str| {
            say(sys::TOOL, why);
            sys::EX_CONFIG
        };
        let classes = sys::or_home("DISPATCH_CLASSES", ".config/fleet-dispatch/classes.json");
        let cleanup_not = crate::env_set("DISPATCH_CLEANUP_NOT").or_else(|| {
            let v = json::parse(&std::fs::read_to_string(&classes).ok()?)?;
            Some(key_text(v.at("tier3"), "cleanup_not")).filter(|s| !s.is_empty())
        });
        Ok(Rules {
            off: crate::switches::off_list().map_err(|why| bad(&why))?,
            cleanup: Conf::load()
                .and_then(|c| c.need("DISPATCH_CLEANUP_PROJECTS"))
                .map_err(|why| bad(&why))?,
            // an empty pattern matches every row, so a registry without one stops the promote
            cleanup_not: cleanup_not
                .ok_or_else(|| bad(&format!("tier3 cleanup_not is not set in {classes}")))?,
            kinds: load_kinds()?,
        })
    }

    /// Why the project's rows start only by hand, for one that is off.
    pub(super) fn off(&self, project: &str) -> Option<String> {
        let off = self.off.split_whitespace().any(|p| p == project);
        off.then(|| crate::switches::off_why(project))
    }

    /// The queue priority the row asks for; a cleanup row is high whatever its #low (walk.rs priority).
    fn priority(&self, project: &str, line: &str, kind: &str) -> &'static str {
        let listed = self.cleanup.split_whitespace().any(|p| p == project);
        let value = if listed {
            self.kinds.cleanup(kind)
        } else {
            Default::default()
        };
        let holds = Holds {
            skip: "",
            cleanup_not: &self.cleanup_not,
            scopes: "",
            repo: "",
        };
        walk::priority(walk::prio(line), cleanup_of(line, &value, &holds) == 0)
    }
}

/// A row that is not promoted: why, on stderr.
pub(super) fn skip<T>(project: &str, why: &str) -> Option<T> {
    say(sys::TOOL, &format!("skip {project}: {why}"));
    None
}

fn event(action: &str, project: &str, text: &str, flags: &[(&str, &str)]) {
    let flags = [flags, &[("--by", sys::TOOL)]].concat();
    chain_event("promote", action, project, text, &flags);
}

/// The human at a terminal or the Board tab's Start, running fleet-dispatch itself.
fn by_the_human() -> bool {
    let c = Caller::load();
    c.human() && c.tool == sys::TOOL
}

/// The promote stage's hold. It is read first, so it stops every automatic path: a pass's fill, pull-after,
/// triage's promote and a hand `fleet-dispatch fill`. The human's own Start passes it and
/// the log says so. Each refusal is the ledger's promote `held` for the row.
fn past_hold(r: &Row, hand: bool) -> Option<()> {
    let Some(why) = verbs::held_line("promote") else {
        return Some(());
    };
    let why = why.strip_prefix("held: ").unwrap_or(&why);
    let (project, key) = (&r.project, &r.key);
    if hand && by_the_human() {
        sys::logline(&format!(
            "human start past the promote hold: {project} row {key} ({why})"
        ));
        return Some(());
    }
    let title = Some(&r.text).filter(|t| !t.is_empty()).unwrap_or(key);
    event("held", project, title, &[("--id", key), ("--why", why)]);
    skip(
        project,
        &format!("promote is held, so {key} stays on the board ({why})"),
    )
}

/// The id and closed status of a row left started by its own item: one that closed cancelled or failed, before
/// reap hands the row back (ar-5932), or ok with no PR for a repeat (ar-4654). Err is why it is not started again.
fn restarted(project: &str, line: &str, repeat: bool) -> Result<(String, String), Option<String>> {
    let id = agent_core::sheet_rows::row_id(line).ok_or(None)?;
    let item = sys::show(&id).ok_or(None)?;
    let active = sys::queue_items(&["list", "--json", "--state", "active"]);
    let said = startrows::row_restart(project, &id, &item, active.as_deref(), repeat)?;
    let (id, status) = said.split_once(' ').unwrap_or((&said, ""));
    Ok((id.to_string(), status.to_string()))
}

/// What the row's gates leave once each is clear.
#[derive(Default)]
struct Cleared {
    gates: Vec<String>,
    /// The hashtags that come off the row once its item is queued.
    off: Vec<String>,
    /// The queue tags they put on the item: an ask: one is what ask_decisions reads.
    tags: Vec<String>,
}

impl Cleared {
    /// The cleared gates off the row, by the id it has now.
    fn untag(&self, r: &Row, id: &str, what: &str) {
        if self.off.is_empty() {
            return;
        }
        let mut w = vec!["tag"];
        self.off.iter().for_each(|g| w.extend(["--remove", g]));
        w.push(id);
        if r.ptask(&w).is_err() {
            let gates = self.gates.join(" ");
            say(
                sys::TOOL,
                &format!("{what}, but its cleared gates ({gates}) are still on its row"),
            );
        }
    }
}

/// The row's gates: the pass's own read, so a pass asks rbw and the board once, and asked now with none or when
/// the row's fresh line carries a gate that read did not see, a return's #at/ (ar-5954: promote dropped it and
/// the item started past the gate).
fn read_gates(tags: &[String], pass: &str) -> Result<Gates, String> {
    if !pass.is_empty() {
        let gates = Gates::parse(pass);
        let gate = Ere::new(BOARD_GATED_RE);
        if !tags.iter().any(|t| gate.is_match(t) && !gates.knows(t)) {
            return Ok(gates);
        }
    }
    let g = walkload::gates(&walkload::hold()?)?;
    Ok(Gates::parse(&format!(
        "{}\x1e{}",
        g.scopes,
        g.lines.join("\n")
    )))
}

/// A gate not yet clear refuses the row, the human's Start too: the gate is the row's own word that it waits.
/// `start --now` alone takes a pending #after/ as clear, and logs it, since an order between rows is no
/// decision; an ask, rbw, hold or dead gate still refuses.
fn past_gates(r: &Row, line: &str, ask: &Ask) -> Option<Cleared> {
    let (project, key) = (&r.project, &r.key);
    let tags = hashtags(line);
    let mut gates = match read_gates(&tags, &ask.pass_gates) {
        Ok(g) => g,
        Err(why) => {
            return skip(
                project,
                &format!("{why}, so its gates cannot be read: {key}"),
            )
        }
    };
    if !ask.clear.is_empty() {
        gates.clear(&ask.clear);
    }
    let mut c = Cleared::default();
    for g in tags {
        // A returned hold:'s desk class rides as #desk/<class>: back on the item, off the row.
        if let Some(class) = g.strip_prefix("desk/").filter(|d| !d.is_empty()) {
            c.tags.push(format!("desk:{class}"));
            c.off.push(g);
        } else if gates.knows(&g) {
            c.gates.push(g);
        }
    }
    let pending = |g: &str| {
        gates
            .of(g, key)
            .is_some_and(|(state, _)| state == "pending")
    };
    let after = |g: &&String| g.starts_with("after/") && pending(g);
    let passed: Vec<String> = c.gates.iter().filter(after).cloned().collect();
    let passed = if ask.now { passed } else { Vec::new() };
    passed.iter().for_each(|g| gates.clear(g));
    let wait = gates.wait(&c.gates.join(" "), key);
    if !wait.is_empty() {
        return skip(project, &format!("{key} {wait}"));
    }
    if !passed.is_empty() {
        sys::logline(&format!(
            "human start past #{}: {project} {key}",
            passed.join(" #")
        ));
    }
    if !ask.now {
        past_bake(r, &c.gates)?;
    }
    for g in &c.gates {
        let words = gates.queue(g).split_whitespace();
        c.tags
            .extend(words.filter(|q| carried(q)).map(String::from));
    }
    c.off.extend(c.gates.iter().cloned());
    Some(c)
}

/// Whether a cleared gate's queue word goes onto the item: all but a time of day (`at/HHMM`), which would hold the
/// item again the next morning.
fn carried(word: &str) -> bool {
    !matches!(
        crate::queue::gatetag::Gate::parse(word),
        Some(crate::queue::gatetag::Gate::Clock(_))
    )
}

/// A row whose needs: line asks to start N days after the fix its cleared #after/ waits on merged: an #at/
/// takes that gate's place on the row, so it waits N days past the latest ok close of those rows' items (the
/// close comes minutes after the merge). None of them closed ok (a row ticked by hand, an item pruned) leaves no merge
/// time to count from, and the cleared gate decides. ar-9045, a check of two days of runs, started 3 h after the
/// fix it checked (ar-9405).
fn past_bake(r: &Row, gates: &[String]) -> Option<()> {
    let ids: Vec<&str> = gates
        .iter()
        .filter_map(|g| g.strip_prefix("after/"))
        .collect();
    if ids.is_empty() {
        return Some(());
    }
    let board = feed::feed_text().and_then(|t| json::parse(&t));
    let row = board
        .as_ref()
        .and_then(|b| feed::row_of(b, &r.project, &r.key));
    let Some(days) = bake_days(&feed::details(row)) else {
        return Some(());
    };
    let closed = |id: &&str| {
        let item = sys::show(id).filter(|i| i.at("status").as_str() == Some("ok"))?;
        clock::iso_epoch(&key_text(&item, "finished"))
    };
    let Some(last) = ids.iter().filter_map(closed).max() else {
        return Some(());
    };
    let until = last + days * 86400;
    if until <= clock::now() {
        return Some(());
    }
    let (key, tag) = (&r.key, at_tag(until));
    let mut w = vec!["tag", "--add", &tag];
    let after = gates.iter().filter(|g| g.starts_with("after/"));
    after.for_each(|g| w.extend(["--remove", g]));
    w.push(key);
    let why = match r.ptask(&w) {
        Ok(_) => format!(
            "its needs: line asks that long after {} merged",
            ids.join(" ")
        ),
        Err(_) => {
            return skip(
                &r.project,
                &format!(
                "{key} waits until #{tag} (its needs: line), but that tag could not go on its row"
            ),
            )
        }
    };
    skip(&r.project, &format!("{key} waits until #{tag}: {why}"))
}

/// A row open rows name in #of/ is a parent: it closes when its children do, so its own session runs empty
/// (ar-1836, started three times under its open child ar-5600). A feed that cannot be read, or one with no
/// open_of (an old notes), is said and passes: the walk already holds a pass on it, and a failed read must not stop
/// every hand start and triage restart over a check that matters to few rows.
fn past_parent(project: &str, key: &str, board: Option<&Value>, now: bool) -> Option<()> {
    let kids = board
        .map(|b| b.at("open_of"))
        .filter(|o| matches!(o, Value::Obj(_)))
        .map(|o| o.at(key).as_f64().unwrap_or(0.0));
    let Some(kids) = kids else {
        say(sys::TOOL, &format!("promote {key}: no open_of from notes board --json, so it may be a parent (an old notes? notes-bootstrap --build-only)"));
        return Some(());
    };
    if kids == 0.0 {
        return Some(());
    }
    if !now {
        return skip(project, &format!("{key} is a parent: {kids} open row(s) name it in #of/, so it closes when they do (start a child, or start --now)"));
    }
    sys::logline(&format!(
        "human start past a parent: {project} {key} ({kids} open child row(s))"
    ));
    Some(())
}

/// The last refusals before the row's start. An off project's row stays with the human on every path to the
/// queue, since a queue-or-off pass promoted ~300 game rows past #dispatch/off (ar-7273); only `start --now` takes
/// one. An epic never gets here: take_epic reads the project's switch itself.
fn past_start(r: &Row, board: Option<&Value>, rules: &Rules, now: bool) -> Option<()> {
    let (project, key) = (&r.project, &r.key);
    let off = rules.off(project);
    if let Some(why) = off.as_ref().filter(|_| !now) {
        return skip(
            project,
            &format!("{key}: {why} (only fleet-dispatch start --now takes it)"),
        );
    }
    past_parent(project, key, board, now)?;
    if off.is_some() {
        sys::logline(&format!("human start past #dispatch/off: {project} {key}"));
    }
    Some(())
}

/// A row whose work changes a file another item has waits on its board: queued, it could not start and the
/// reap would send it back (heldrows.rs, ar-12064). A person's start never does, and its item is marked so no
/// reap returns it: true is that mark. A plan row is queued as its phases, whose own rows the reap reads.
fn past_files(
    r: &Row,
    ask: &Ask,
    line: &str,
    board: Option<&Value>,
    priority: &str,
) -> Option<bool> {
    let (project, key) = (&r.project, &r.key);
    let brief = feed::details(board.and_then(|b| feed::row_of(b, project, key)));
    if ask.mode.is_empty() && crate::links_rules::row_plan(&brief).is_some() {
        return Some(false);
    }
    let task = with_brief(&ask.task, &brief);
    let tags = row_item_tags(project, &ask.tags, line, &task);
    let work = Work {
        project,
        id: key,
        task: &task,
        tags: &tags,
        priority,
    };
    if ask.now || ask.hand {
        return Some(work.names_files());
    }
    let why = match Locks::default().wait(&work) {
        Ok(None) => return Some(false),
        Ok(Some(why)) => format!("waits on {why}"),
        Err(why) => format!("its file locks could not be read ({why})"),
    };
    skip(
        project,
        &format!("{key}: {why} (fleet-dispatch start takes it now)"),
    )
}

/// The row claimed on its board, and its id: its start stamps one on a row with none. A row still without one
/// (its project has no code) goes back, since nothing could join an item to it.
fn claim(r: &Row, line: &str) -> Option<String> {
    let (project, key) = (&r.project, &r.key);
    let out = match r.ptask(&["--exact", "start", "--", line]) {
        Ok(out) => out,
        Err(out) => return skip(project, &format!("could not start row: {key} ({out})")),
    };
    let own = line.contains(&format!("id:{key} "));
    if let Some(id) = feed::started_id(&out).or_else(|| own.then(|| key.clone())) {
        return Some(id);
    }
    let started = format!("- [/]{}", line.strip_prefix("- [ ]").unwrap_or(line));
    let _ = r.ptask(&["--exact", "unstart", "--", &started]);
    skip(project, &format!("row has no id and start gave it none (no code in project-map.json?), un-started: {key}"))
}

/// The PR-only rules of policy.md (legal-pr, auth-pr) the row's latest verdict dispatched it under, or its
/// earlier item carries (a restart after a `failed` verdict finds none in force): item_brief runs such an item PR-only
/// and parks the PR for the human (ar-7194, hc-2205).
fn pr_rules(r: &Row, tags: &mut String) {
    let item = sys::show(&r.key).map_or(String::new(), |i| key_text(&i, "tags"));
    let verdicts = latest().unwrap_or_default();
    for rule in ["legal-pr", "auth-pr"] {
        if item.split(' ').any(|t| t == rule) || ruled(&verdicts, rule, &r.project, &r.lane, &r.key)
        {
            add_tag(tags, rule);
        }
    }
}

/// Whether an open sprint holds the row.
fn in_sprint(board: &str, r: &Row) -> bool {
    let row = format!("row\t{}\t{}\t", r.project, r.key);
    sprint_rows(board).iter().any(|l| l.starts_with(&row))
}

/// A row agent-queue add refused.
struct Refused<'a> {
    r: &'a Row,
    item: &'a NewItem,
    /// The add's exit; None for a plan row whose plan is gone, which was never added.
    rc: Option<i32>,
    out: &'a str,
    /// The closed status of the item a restart follows.
    closed: Option<&'a str>,
    /// The row carries an #after/ gate (pull-after's, or one `start --now` passed), so it can still wait on it.
    after: bool,
}

impl Refused<'_> {
    /// The row back un-started; one pulled on its #after/ goes back to `## Waiting`, since held-tasks reads
    /// one left on Tasks with that gate as a fault.
    fn unstart(&self) {
        let id = self.item.id.as_str();
        let back: &[&str] = if self.after {
            &["wait", "--unstart", id]
        } else {
            &["unstart", id]
        };
        let _ = self.r.ptask(back);
    }

    /// The row stays started, goes back un-started, or goes back with a failed verdict, each said.
    fn settle(&self) {
        let (r, id, out) = (self.r, self.item.id.as_str(), self.out);
        let project = &r.project;
        let why = out.strip_prefix("agent-queue: ").unwrap_or(out);
        event(
            "refused",
            project,
            self.item.name(r),
            &[("--id", id), ("--why", why)],
        );
        if self.rc.is_none() || self.rc == Some(addrun::EX_FINISHED) {
            return self.finished(why);
        }
        // Another live item works the row (an adopt landing that linked it from its PR's Task: line): the row
        // is that item's, and its landing closes it. Un-started here it would read free to the next pass.
        if self.rc == Some(addcheck::EX_OWNED) {
            return skip(project, &format!("row left started: {why}")).unwrap_or(());
        }
        // A restart claimed nothing, so it un-starts nothing: a second start that lost the race to it would
        // un-start the winner's row.
        if let Some(closed) = self.closed {
            say(sys::TOOL, &format!("could not queue {project} row, left started: {id} (its item {id} closed {closed}, and no fresh one was filed: {out})"));
            return;
        }
        self.unstart();
        say(
            sys::TOOL,
            &format!("could not queue {project} row, un-started: {id} ({out})"),
        );
    }

    /// The row's own item finished ok, so its work landed and the row escaped closing. An agent row stays
    /// started: the orphan pass closes it on that item's merge proof, or hands it back. A human row, and a
    /// plan row (whose phases all landed, or whose plan is gone, so no item can close it), go back with a failed verdict
    /// marked `hold`, since a retry cannot change it, so neither is queued again every pass.
    fn finished(&self, why: &str) {
        let r = self.r;
        if r.lane == "agent" && self.item.plan.is_none() {
            say(
                sys::TOOL,
                &format!(
                    "skip {}: row left started for the orphan pass: {why}",
                    r.project
                ),
            );
            return;
        }
        self.unstart();
        let s = |t: &str| Value::Str(t.into());
        let verdict = Value::obj(vec![
            ("project", s(&r.project)),
            ("owner", s(&r.lane)),
            ("key", s(&r.key)),
            ("verdict", s("failed")),
            ("reason", s(why)),
            ("hold", Value::Bool(true)),
            ("at", s(&clock::local_is(clock::now()))),
        ]);
        let file = crate::env_set("VERDICTS").map_or_else(
            crate::dispatch_conf::verdicts_file,
            std::path::PathBuf::from,
        );
        let kept = match append(&file, &verdict.to_json()) {
            Ok(()) => "recorded failed".to_string(),
            Err(e) => format!("no verdict kept ({}: {e})", file.display()),
        };
        say(
            sys::TOOL,
            &format!("skip {}: row un-started, {kept}: {why}", r.project),
        );
    }
}

fn append(file: &Path, line: &str) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    crate::dispatch_conf::verdicts_append(file, &format!("{line}\n"))
}

/// The slug of each `queued <slug> -> <file>` line an add printed: a chain prints one a phase, `held` for each it
/// filed on its own row, and a warning on stderr may come before the first.
fn queued(out: &str) -> Vec<&str> {
    out.lines()
        .filter_map(|l| match l.split_whitespace().collect::<Vec<_>>()[..] {
            ["queued", slug, "->", ..] => Some(slug),
            _ => None,
        })
        .collect()
}

/// A human-owned row that is now agent work (queued by promote, or answered by the human) becomes the agent's,
/// its id kept: `ptask owner` retags it in place and re-points an active item's owner, so no agent works a
/// human row and the H count holds only what waits on the human (ar-7495, ar-7683). False, said as `<what>, but
/// ...`, for a row notes will not retag.
pub(super) fn to_agent_lane(prof: &str, project: &str, id: &str, what: &str, owner: &str) -> bool {
    if owner != "human" || notes_both(prof, &["ptask", project, "owner", id, "agent"]).is_ok() {
        return true;
    }
    say(
        sys::TOOL,
        &format!("{what}, but notes would not retag {id} #owner/agent"),
    );
    false
}

/// Takes one hold tag (`needs/human-merge`, no `#`) off a human row, saying so when notes will not.
pub(super) fn lift_hold(prof: &str, project: &str, id: &str, tag: &str, what: &str) -> bool {
    if notes_both(prof, &["ptask", project, "tag", "--remove", tag, id]).is_ok() {
        return true;
    }
    say(
        sys::TOOL,
        &format!("{what}, but notes would not take #{tag} off {id}"),
    );
    false
}

/// A promoted row's two records: the promote stage's step on the chain log (the pipeline; the pipeline view counts
/// promotions there) and the activity line. A chain that filed every phase on its own row promoted nothing here.
fn record(r: &Row, lane: &str, slug: &str, item: &NewItem) {
    let (project, id) = (&r.project, item.id.as_str());
    let chain = item.plan.as_deref().map(base);
    let why = chain.map(|c| format!("the chain of {c}"));
    if !slug.is_empty() {
        let mut flags = vec![("--id", id), ("--item", slug), ("--to", "queued")];
        flags.extend(why.as_deref().map(|w| ("--why", w)));
        event("promoted", project, item.name(r), &flags);
    }
    let tags = match item.tags.as_str() {
        "" => String::new(),
        t => format!(" ({t})"),
    };
    sys::logline(&match chain {
        Some(c) => {
            let first = match slug {
                "" => String::new(),
                s => format!(", first item {s}"),
            };
            format!("filed the chain of {c} from {project} {lane} row{tags}: {id}{first}")
        }
        None => format!("filled queue item {slug} from {project} {lane} row{tags}: {id}"),
    });
}

/// The row's line on its board, and, for a restart of one left started by its own closed item, that item's id and
/// closed status.
fn open_line(r: &Row, ask: &Ask) -> Option<(String, Option<(String, String)>)> {
    let (project, key) = (&r.project, &r.key);
    let Some(line) = feed::row_line(&r.prof, project, &r.lane, key) else {
        return skip(project, &format!("{key} is not on the {} board", r.lane));
    };
    if line.starts_with("- [ ]") {
        return Some((line, None));
    }
    let left = ask.restart && line.starts_with("- [/]");
    let tried = left.then(|| restarted(project, &line, ask.repeat));
    match tried.unwrap_or(Err(None)) {
        Ok(again) => Some((line, Some(again))),
        Err(why) => skip(
            project,
            &why.unwrap_or_else(|| format!("row no longer open: {key}")),
        ),
    }
}

/// What a claimed row's item is added with.
struct NewItem {
    id: String,
    /// The row's words; empty for a row of only tags.
    title: String,
    task: String,
    tags: String,
    /// The plan a plan row's brief names. It is queued as the plan's chain, one session a phase, never one
    /// session for all of them, and the row stays started until its last phase lands.
    plan: Option<String>,
    /// A requested row's ask: its date and whose words it is.
    asked: String,
    asker: &'static str,
}

impl NewItem {
    /// What the records call it: its title, else its row's key.
    fn name<'a>(&'a self, r: &'a Row) -> &'a str {
        Some(self.title.as_str())
            .filter(|t| !t.is_empty())
            .unwrap_or(&r.key)
    }

    fn of(r: &Row, ask: &Ask, line: &str, id: &str, cleared: &Cleared, feed: Option<&str>) -> Self {
        let board = feed.and_then(json::parse);
        let row = board.as_ref().and_then(|b| feed::row_of(b, &r.project, id));
        let brief = feed::details(row);
        let task = with_brief(&ask.task, &brief);
        let mut tags = ask.tags.clone();
        cleared.tags.iter().for_each(|t| push_tag(&mut tags, t));
        let mut tags = row_item_tags(&r.project, &tags, line, &task);
        pr_rules(r, &mut tags);
        // whichever path promotes it: the queue order reads the tag
        if feed.is_some_and(|t| in_sprint(t, r)) {
            add_tag(&mut tags, "sprint");
        }
        let requested = tags.split(' ').any(|t| t == "requested");
        let (asked, asker) = if requested {
            feed::asked(row, id)
        } else {
            Default::default()
        };
        let plan = ask
            .mode
            .is_empty()
            .then(|| crate::links_rules::row_plan(&brief));
        NewItem {
            id: id.to_string(),
            title: title_of(line),
            task,
            tags,
            plan: plan.flatten().map(String::from),
            asked,
            asker,
        }
    }

    /// The add's exit and what it said; None for a plan that is gone, which is never added.
    fn add(&self, r: &Row, ask: &Ask, priority: &str) -> (Option<i32>, String) {
        if let Some(p) = self.plan.as_ref().filter(|p| !Path::new(p).is_file()) {
            return (
                None,
                format!("agent-queue: its plan {p} is gone, so its phases cannot be queued"),
            );
        }
        let from = format!("board:{}:{}", r.project, self.id);
        let mut add = vec![
            "add",
            "--project",
            &r.project,
            "--priority",
            priority,
            "--from",
            &from,
        ];
        match &self.plan {
            Some(p) => add.extend(["--plan", p]),
            None => {
                add.extend(["--slug", &self.id]);
                for (flag, v) in [("--mode", &ask.mode), ("--title", &self.title)] {
                    add.extend([flag, v].into_iter().filter(|_| !v.is_empty()));
                }
            }
        }
        if !self.tags.is_empty() {
            add.extend(["--tags", &self.tags]);
        }
        add.extend(ask.repeat.then_some("--repeat"));
        if self.plan.is_none() {
            add.extend(["--", &self.task]);
        }
        // add starts a plan item itself, and each caller starts what it promoted or leaves it for a pass
        let ran = sys::queue(&add).env("AGENT_QUEUE_START", "0").run_both();
        (Some(ran.rc), ran.out.trim_end().to_string())
    }

    /// The row's facts on the items queued from it. A chain's phases each carry the row's tags, #requested
    /// included, so each carries its asker too.
    fn set(&self, r: &Row, ask: &Ask, slugs: &[&str]) {
        if self.plan.is_some() {
            for s in slugs.iter().filter(|_| !self.asker.is_empty()) {
                let asker = format!("asker={}", self.asker);
                sys::queue_quiet(sys::queue(&["set", s, &asker]));
            }
            return;
        }
        let sets: Vec<String> = [
            ("owner", r.lane.as_str()),
            ("profile", &r.prof),
            ("area", &r.area),
            ("asked", &self.asked),
            ("asker", self.asker),
            ("model", &ask.model),
            ("type", &ask.kind),
        ]
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
        let mut w = vec!["set", slugs.first().copied().unwrap_or("")];
        w.extend(sets.iter().map(String::as_str));
        sys::queue_quiet(sys::queue(&w));
    }

    /// The row's own side once its item is queued: off the candidates, its cleared gates gone, on the agent's
    /// lane, both records written.
    fn queued(&self, r: &Row, ask: &Ask, cleared: &Cleared, out: &str) -> Took {
        let (project, id) = (&r.project, &self.id);
        let slugs = queued(out);
        let slug = slugs.first().copied().unwrap_or("");
        feed::candidates_drop(project, &r.lane, &r.key);
        self.set(r, ask, &slugs);
        let what = format!("promote {id}: queued");
        cleared.untag(r, id, &what);
        let moved = to_agent_lane(&r.prof, project, id, &what, &r.lane);
        record(r, if moved { "agent" } else { &r.lane }, slug, self);
        Took {
            item: slug.to_string(),
            said: format!("queued {project}: {id}"),
            epic: false,
        }
    }
}

/// Claim the open row on its board, then add it to the queue under its id at the row's priority; a row that
/// cannot be added is settled by `Refused`. An epic is never one item: it is taken on by its path (take_epic).
/// None is a row not promoted, its why said.
fn promote(r: &Row, ask: &Ask, rules: &Rules) -> Option<Took> {
    let (project, key) = (&r.project, &r.key);
    past_hold(r, ask.hand)?;
    let (line, again) = open_line(r, ask)?;
    if stranded::closed(r, &line) {
        return None;
    }
    let cleared = past_gates(r, &line, ask)?;
    let kind = RowHead::of(&line).kind;
    if agent_core::rows::is_epic(Some(kind.as_str())) {
        let said = take_epic::take_epic(r, rules, ask.repeat)?;
        cleared.untag(r, key, &format!("take {key}: taken"));
        return Some(Took {
            item: String::new(),
            said,
            epic: true,
        });
    }
    let feed = feed::feed_text();
    let board = feed.as_deref().and_then(json::parse);
    past_start(r, board.as_ref(), rules, ask.now)?;
    let priority = rules.priority(project, &line, &kind);
    let by_hand = past_files(r, ask, &line, board.as_ref(), priority)?;
    let (id, closed) = match again {
        Some((id, status)) => (id, Some(status)),
        None => (claim(r, &line)?, None),
    };
    // The claim gives a row with no id its id, and a feed read before that has no row under it.
    let feed = if id == *key { feed } else { feed::read_feed() };
    if feed.is_none() {
        let why = "notes board --json failed, so the item has no brief from its row";
        say(sys::TOOL, &format!("promote {id}: {why}"));
    }
    let mut item = NewItem::of(r, ask, &line, &id, &cleared, feed.as_deref());
    if by_hand {
        add_tag(&mut item.tags, PAST_FILES);
    }
    if item.plan.is_some() && closed.as_deref() == Some("ok") {
        let why = format!("{key} is a plan row whose item {id} closed ok, so it is not restarted");
        return skip(project, &why);
    }
    let (rc, out) = item.add(r, ask, priority);
    if rc == Some(0) {
        return Some(item.queued(r, ask, &cleared, &out));
    }
    let refused = Refused {
        r,
        item: &item,
        rc,
        out: &out,
        closed: closed.as_deref(),
        after: cleared.gates.iter().any(|g| g.starts_with("after/")),
    };
    refused.settle();
    None
}

/// The verb's words: the row as asked, and `--raw`'s line.
fn parse(args: &[String]) -> Result<(Row, Ask, String), String> {
    let mut r = Row {
        lane: "human".into(),
        ..Row::default()
    };
    let mut ask = Ask {
        repeat: true,
        hand: true,
        ..Ask::default()
    };
    let mut raw = String::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let to = match a.as_str() {
            "--agent" => {
                r.lane = "agent".into();
                continue;
            }
            "--restart" => {
                ask.restart = true;
                continue;
            }
            "--project" => &mut r.project,
            "--profile" => &mut r.prof,
            "--raw" => &mut raw,
            "--row" => &mut r.key,
            "--tags" => &mut ask.tags,
            "--model" => &mut ask.model,
            _ => return Err(format!("unknown argument: {a}")),
        };
        *to = it.next().ok_or(format!("{a} needs a value"))?.clone();
    }
    r.key = r.key.to_ascii_lowercase();
    if r.project.is_empty() || (raw.is_empty() && r.key.is_empty()) {
        return Err("--project and one of --raw or --row are required".into());
    }
    if !raw.is_empty() && !r.key.is_empty() {
        return Err("give --raw or --row, not both".into());
    }
    Ok((r, ask, raw))
}

/// promote --project P [--profile X] [--agent] [--restart] [--model M] [--tags T] (--raw LINE | --row ID): queue one
/// row as the human saw it, the Board tab's Start. A row that changed since, or is already started, is
/// refused. --row reads the line by its id: the door `agent-queue add --row` names when it refuses an add that is not
/// --running (ar-7240). No load gate: the item starts like any board item. Who runs it is the add's caller, so a machine
/// or a session adds as dispatch's own pull does and the human with no item is a hand start. --model pins the item's
/// model, as triage pins its escalation of a red to Opus. --restart also takes a started row its own closed item left
/// with no live one: triage's retry of a red whose last fix closed with no merge.
pub fn verb(args: &[String]) -> i32 {
    let fail = |rc: i32, why: String| {
        say(sys::TOOL, &why);
        rc
    };
    if let Err((why, _)) = adopt::ready("promote") {
        return fail(1, why);
    }
    let (mut r, mut ask, mut raw) = match parse(args) {
        Ok(p) => p,
        Err(why) => return fail(2, format!("promote: {why}")),
    };
    let on = format!("on the {} {} board", r.project, r.lane);
    if raw.is_empty() {
        match feed::row_line(&r.prof, &r.project, &r.lane, &r.key) {
            Some(l) => raw = l,
            None => return fail(1, format!("promote: {} is not {on}", r.key)),
        }
    } else {
        let rows = feed::all_rows(&r.prof, &r.project, &r.lane);
        let mut rows = rows.lines().filter_map(|l| l.split_once('\t'));
        match rows.find(|(_, l)| *l == raw) {
            Some((k, _)) => r.key = k.into(),
            None => {
                return fail(
                    1,
                    format!("promote: not {on} as given, so it changed: {raw}"),
                )
            }
        }
    }
    ask.task = super::board::strip_box(&raw).to_string();
    let rules = match Rules::load() {
        Ok(r) => r,
        Err(rc) => return rc,
    };
    promote(&r, &ask, &rules).map_or(1, |t| {
        println!("{}", t.said);
        0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cleared_time_of_day_stays_off_the_item_and_every_other_gate_goes_on() {
        assert!(!carried("at/0930"));
        // Negative controls: a dated time, a hold and a plain tag are carried.
        for w in ["at/2027-01-06/0900", "hold/gpu", "ask/A1/go", "urgent"] {
            assert!(carried(w), "{w}");
        }
    }

    fn args(a: &str) -> Vec<String> {
        a.split(' ').map(String::from).collect()
    }

    #[test]
    fn the_verb_wants_a_project_and_one_of_raw_or_row() {
        let (r, ask, raw) = parse(&args(
            "--project app --row AP-1 --agent --restart --model m",
        ))
        .unwrap();
        assert_eq!((r.key.as_str(), r.lane.as_str()), ("ap-1", "agent"));
        assert!(ask.restart && ask.repeat && ask.hand && !ask.now);
        assert_eq!((ask.model.as_str(), raw.as_str()), ("m", ""));
        let why = |a| parse(&args(a)).err().unwrap();
        assert_eq!(why("--project app --row"), "--row needs a value");
        assert_eq!(why("--project app --x"), "unknown argument: --x");
        assert!(why("--row ap-1").starts_with("--project and one of"));
        assert!(why("--project app").starts_with("--project and one of"));
        assert_eq!(
            why("--project app --row a --raw b"),
            "give --raw or --row, not both"
        );
    }

    #[test]
    fn the_first_queued_line_names_the_item() {
        let out =
            "agent-queue: warning\nheld ar-1 -> /q/a\nqueued ar-2 -> /q/b\nqueued ar-3 -> /q/c";
        assert_eq!(queued(out), ["ar-2", "ar-3"]);
        // NEGATIVE CONTROL: a chain held whole queued nothing
        assert!(queued("held ar-1 -> /q/a\nqueued it").is_empty());
    }

    #[test]
    fn a_parent_is_refused_by_its_open_children_and_an_unread_board_passes() {
        let b = json::parse(r#"{"open_of":{"ar-1":2}}"#);
        assert!(past_parent("p", "ar-1", b.as_ref(), false).is_none());
        // NEGATIVE CONTROLS: no child, no open_of, no board
        assert!(past_parent("p", "ar-2", b.as_ref(), false).is_some());
        let old = json::parse(r#"{"rows":[]}"#);
        assert!(past_parent("p", "ar-1", old.as_ref(), false).is_some());
        assert!(past_parent("p", "ar-1", None, false).is_some());
    }

    // ar-12478: a fill pick (no --now) leaves a row whose #after/ row is open or whose #ask/ is
    // unanswered; start --now passes the pending #after/ alone.
    #[test]
    fn a_fill_refuses_a_pending_after_or_ask_and_start_now_passes_the_after_alone() {
        let pass = "\x1eafter/ar-2\x1fpending\x1fopen\x1f\x1fwaits on ar-2\n\
                    ask/K1/approve\x1fpending\x1fin review\x1f\x1fwaits on ask K1\n\
                    ask/K2/approve\x1fclear\x1f\x1fask/K2/approve\x1f";
        let r = Row {
            project: "p".into(),
            key: "ar-1".into(),
            ..Row::default()
        };
        let ask = |now: bool| Ask {
            now,
            pass_gates: pass.into(),
            ..Ask::default()
        };
        let gated = |line: &str, now: bool| past_gates(&r, line, &ask(now));
        assert!(gated("- [ ] x #after/ar-2 #high", false).is_none());
        assert!(gated("- [ ] x #ask/K1/approve #high", false).is_none());
        assert!(gated("- [ ] x #ask/K1/approve", true).is_none());
        let now = gated("- [ ] x #after/ar-2", true).expect("start --now passes a pending #after/");
        assert_eq!(now.off, ["after/ar-2"]);
        // NEGATIVE CONTROL: an answered ask clears, and its queue words go on the item
        let clear = gated("- [ ] x #ask/K2/approve", false).expect("a clear ask passes");
        assert_eq!(clear.tags, ["ask/K2/approve"]);
    }

    #[test]
    fn a_cleanup_row_is_high_whatever_its_low() {
        let rules = Rules {
            off: "game".into(),
            cleanup: "ar".into(),
            cleanup_not: "cluster".into(),
            kinds: Kinds::parse(r#"{"chore":{"enabled":true,"cleanup":true}}"#).unwrap(),
        };
        let pri = |p, l| rules.priority(p, l, "chore");
        assert_eq!(pri("ar", "- [ ] chore: tidy #low"), "high");
        // NEGATIVE CONTROLS: another project, shared infrastructure
        assert_eq!(pri("app", "- [ ] chore: tidy #low"), "low");
        assert_eq!(pri("ar", "- [ ] chore: tidy the cluster #low"), "low");
        assert!(rules.off("app").is_none());
    }

    #[test]
    fn a_row_is_a_sprints_by_its_project_and_key() {
        let b = r#"{"sprints":[{"project":"app","tasks":[{"id":"ap-1","state":"open"}]}]}"#;
        let row = |p: &str, k: &str| Row {
            project: p.into(),
            key: k.into(),
            ..Row::default()
        };
        assert!(in_sprint(b, &row("app", "ap-1")));
        assert!(!in_sprint(b, &row("web", "ap-1")));
        assert!(!in_sprint(b, &row("app", "ap-11")));
    }

    #[test]
    fn a_row_is_the_agents_once_notes_retags_it_and_needs_no_retag_when_it_was() {
        let moved = |owner: &str, rc: i32| {
            let s = fleet_base::test_util::calls::Script::new();
            s.on("notes --profile bnb ptask p owner a-1 agent", rc, "", "no");
            (
                to_agent_lane("bnb", "p", "a-1", "approved", owner),
                s.count("notes"),
            )
        };
        assert_eq!(moved("human", 0), (true, 1));
        // A refused retag leaves the row the human's, so the caller starts nothing on it.
        assert_eq!(moved("human", 1), (false, 1));
        assert_eq!(moved("agent", 1), (true, 0));
    }
}
