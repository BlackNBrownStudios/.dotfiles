//! Getting an answer back to its session: `deliver` (typed into each live session waiting on the ask,
//! a board row when nothing else takes it, its resume, the queue items held on it, the waiting items
//! it names back in the queue) and `wait-delivered`. The claim and its finish are state.rs's. The glue
//! that stays bash runs as a child: session.sh's `live_row` and `in_dialog`, fleet-hosts.sh's
//! `fleet_host_run` for a session on a fleet worker, dispatch-wake.sh's `dispatch_wake`, and the
//! `agent-panel`, `notes`, `ask-resume` and queue commands.

use super::answer::first;
use super::reply::oneline;
use super::route::board_of;
use super::state;
use super::sys::{self, Env, Opt};
use crate::json::{self, Value};
use agent_core::asks::{files, Ask, Scope};
use agent_core::send::BUSY_EXIT;
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// ssh's own exit: the worker did not answer.
const SSH_DOWN: i32 = 255; // mechanism: ssh's exit for a connection that failed
const SIGTERM: i32 = 15; // mechanism: the signal number, the same on Linux and macOS

extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

/// A session's agent-panel row while it lives: the JSON line `live_row` printed, and it read.
pub(crate) struct Live {
    pub raw: String,
    pub row: Value,
}

impl Live {
    fn s(&self, key: &str) -> &str {
        self.row.at(key).as_str().unwrap_or("")
    }

    /// The worker the session runs on, empty when it runs here.
    pub fn host(&self) -> &str {
        self.s("host")
    }

    /// ` on <host>` for a session on a worker, else nothing.
    fn on_host(&self) -> String {
        match self.host() {
            "" => String::new(),
            h => format!(" on {h}"),
        }
    }
}

/// The agent-panel row of session `sid` while it lives, here or on a worker (session.sh `live_row`).
/// Err with the exit code when the session is unseen, not gone: agent-panel list could not be read
/// (live_row status 2) or the bridge failed. A caller that acts on "gone" waits for a read that works.
pub(crate) fn live_row(sid: &str) -> Result<Option<Live>, i32> {
    let r = sys::bash_fn("live_row \"$1\"", &[sid]);
    if !r.ok() {
        return Err(r.code);
    }
    let raw = r.out.lines().next().unwrap_or("").to_string();
    Ok(json::parse(&raw).map(|row| Live { raw, row }))
}

/// The answer as the asking session is told it; a judge's names its rule and that the human can
/// override it there.
pub(crate) fn answer_said(ask: &Ask, answer: &str, by: &str) -> String {
    let bare = |k: &str| {
        let v = ask.get(k);
        v.strip_suffix('.').unwrap_or(v).to_string()
    };
    match by {
        "judge" => format!(
            "{answer} (the judge, {}: {}; the human can override in this session)",
            ask.get("judge_rule"),
            bare("judge_reason")
        ),
        "hold" => format!(
            "{answer} ({}; the human can override in this session)",
            bare("answer_note")
        ),
        "agent" => format!("{answer} (answered by another agent session, not the human; the human can override in this session)"),
        _ => answer.to_string(),
    }
}

/// The board row for an answer no session or queue item takes, `note` appended. Boards list pending
/// asks only, so a row for a judge answer says how to disagree with it. Only the human's answer
/// files on the ask channel (`--want ask`, as ask-sweep's rows do). Err: why no row was filed.
pub(crate) fn answer_row(ask: &Ask, answer: &str, by: &str, note: &str) -> Result<(), String> {
    let over = format!("to override: agent-ask answer {} <option>)", ask.get("id"));
    let (how, want) = match by {
        "judge" => (format!(" (the judge; {over}"), ""),
        "hold" => (
            format!(" ({}; {over}", first(ask.get("answer_note"), 80)),
            "",
        ),
        "agent" => (
            format!(" (answered by an agent session, not the human; {over}"),
            "",
        ),
        "" | "human" => (String::new(), "ask"),
        _ => (String::new(), ""),
    };
    let note = if note.is_empty() {
        String::new()
    } else {
        format!("; {note}")
    };
    let text = format!("{} -> answered: {answer}{how}{note}", ask.get("question"));
    file_board_row(ask, &text, want)
}

/// Text for a board row. Boards are plain ASCII, and a # would read as a tag.
pub(crate) fn board_text(s: &str) -> String {
    s.chars()
        .filter(|c| (' '..='~').contains(c) && *c != '#')
        .take(240)
        .collect()
}

/// An answer nobody is left to act on, as one typed, sized agent board row in the ask's project.
/// notes exit 3 (an open twin) and 4 (the outbox took it for inbox-triage) carry it too. Any other
/// exit, or no project to file on, is why it failed, so the delivery records failed and a board shows
/// it "not sent"; swallowed, the answer reached nobody and nothing said so (reflective-penguin P2,
/// 2026-11-20). `want` is the want channel (`ask` for the human's answer): the daily intake cap never
/// refuses a want, and without one it refused the human's answers once alert rows had used the day's
/// 10 (2026-11-27, ask gbLMPs). `ask` is a machine channel (notes MACHINE_WANTS), so dispatch still
/// counts the row as an ask's, not the human's typed want.
fn file_board_row(ask: &Ask, text: &str, want: &str) -> Result<(), String> {
    if ask.get("project").is_empty() {
        return Err("it names no project, so no board row carries it".into());
    }
    let board = board_of(ask);
    let row = format!(
        "chore(ask): {} (ask {}) #size/s",
        board_text(text),
        ask.get("id")
    );
    let mut w = vec!["notes", "ptask"];
    let profile = ask.get("profile");
    if !profile.is_empty() {
        w.extend(["--profile", profile]);
    }
    w.extend([
        board.as_str(),
        "--agent",
        "add",
        &row,
        "--origin",
        "agent-ask",
    ]);
    if !want.is_empty() {
        w.extend(["--want", want]);
    }
    match sys::run(&w, &Opt::silent()).code {
        0 | 3 | 4 => Ok(()),
        rc => Err(format!(
            "the {board} board refused its row (notes exit {rc})"
        )),
    }
}

/// Answering IS starting (the entry's header). Only the model resume obeys runner.ask-resume.ENABLED:
/// typing the answer into a live session and waking dispatch for held items are deliveries, not
/// calls, and run with the runner off. ask-resume marks before it runs and detaches the long work, so
/// this returns promptly; its failure must not fail the answer. A prompt resume carries on the asker's
/// work, so when a live session has the answer (`who`: typed into it, or read at post) that session
/// carries on and the resume is only marked consumed. Why (ar-5961): ask MFLKKY's judge answer ran its
/// resume headless beside the live asker tr-181, which committed that session's uncommitted diff and
/// opened trader PR #232 as a second copy. A `run:` resume is the asking script's own step, and runs
/// either way.
pub(crate) fn start_resume(env: &Env, id: &str, who: &str) {
    if !who.is_empty() {
        if let Some(f) = env.find(id) {
            let ask = env.ask(&f);
            let r = ask.get("resume");
            if !r.is_empty() && !r.starts_with("run:") && ask.get("resumed_at").is_empty() {
                sys::fm_set(&f, &[("resumed_at", &env.now_iso())]);
                eprintln!("agent-ask: {id}'s resume did not start: {who} has the answer and carries on with it");
                return;
            }
        }
    }
    // ask-resume itself refuses a model resume while the runner is off; a run: resume goes through.
    // None installed: nothing to start.
    sys::run(
        &["ask-resume", id],
        &Opt {
            err_out: true,
            ..Opt::default()
        },
    );
}

/// The queue items this answer releases: those held on the ask with no option named, or with the
/// answer's first word among theirs (agent-queue ask_pending).
fn released_by(env: &Env, id: &str, answer: &str) -> Vec<String> {
    let word = answer.split(' ').next().unwrap_or("");
    let pick = word
        .strip_suffix(['.', ',', ';', ':', '!'])
        .unwrap_or(word)
        .to_lowercase();
    env.queue()
        .holds
        .iter()
        .filter(|(_, a, opts)| {
            a == id
                && (opts.is_empty()
                    || format!("+{}+", opts.to_lowercase()).contains(&format!("+{pick}+")))
        })
        .map(|(slug, _, _)| slug.clone())
        .collect()
}

/// The answer released the queue items held on its ask, and a fleet-dispatch kick starts them now
/// (dispatch_wake), behind every gate a pass holds a start to (room, load, run units), not at the
/// timer's next fire. The wake file coalesces: a kick or pass already running takes the items itself.
fn start_held() {
    sys::bash(
        "dispatch_wake \"$1\"",
        &["agent-ask answer released held items"],
        &Opt::silent(),
    );
}

/// `cmd`'s words after the queue command, its stdout and stderr dropped: whether it worked.
fn queue_ok(env: &Env, more: &[&str]) -> bool {
    sys::run(
        &sys::with(env.ctx.s("AGENT_ASK_QUEUE_CMD"), more),
        &Opt::silent(),
    )
    .ok()
}

/// The tasks and sessions of every pending ask but the one in `file`: an item one of them names still
/// waits on that one.
fn others_pending(env: &Env, file: &Path) -> HashSet<String> {
    let mut others = HashSet::new();
    for f in files(&env.root, Scope::All) {
        let ask = env.ask(&f);
        if f == file || ask.get("status") != "pending" {
            continue;
        }
        others.insert(ask.get("task").to_string());
        others.extend(env.sessions(&ask));
    }
    others.remove("");
    others
}

/// Whether the waiting `item` is one the ask in `file` names: by its `task:`, or, with none, by the
/// item's latest session (the last of its `sessions:`, the one that left it waiting) being a session on
/// the ask, earlier ones being history; or the item names the ask itself (its `ask:` field, or the
/// `ask:<id>` tag an item `requeue --ask` held keeps when fleet-dispatch reap_ask_held parks it here,
/// ar-7309). An ask with a task names its asker's item by it, and a session a shared blocker attached
/// by that rule.
fn names_item(ask: &Ask, sids: &[String], item: &Value) -> bool {
    let (id, task, asker) = (ask.get("id"), ask.get("task"), ask.get("claude_session"));
    let s = |k: &str| item.at(k).as_str().unwrap_or("").to_string();
    let last = s("sessions").split_whitespace().last().map(str::to_string);
    let tag = format!("ask:{id}");
    (!task.is_empty() && s("slug") == task)
        || last.is_some_and(|x| sids.contains(&x) && (task.is_empty() || x != asker))
        || s("ask") == id
        || has_ask_tag(&s("tags"), &tag)
}

/// Whether `tags` holds `ask:<id>` or `ask:<id>=<options>`.
fn has_ask_tag(tags: &str, tag: &str) -> bool {
    tags.split_whitespace()
        .any(|t| t == tag || t.starts_with(&format!("{tag}=")))
}

/// Each waiting queue item the answer names goes back to the queue with an `ask:<id>` tag, so its
/// next brief carries the decision (fleet-dispatch ask_decisions); its slug is returned. Left as it is:
/// an item with a live session (the answer was typed into it, and reap moves it on), and one another
/// pending ask names, which still waits on that one. Any answer requeues, as any answer releases a held
/// item (agent-queue ask_pending). Why (ar-6242): VZtnyM's answer went to its resume, `reopen`
/// deferred to the board row held on it, and ar-5519 sat waiting 11h unstarted. An ask with options
/// tags `ask:<id>=<every option>`: agent-queue refuses a bare `ask:<id>` on one, so every such answer
/// left its item waiting (ar-6520, ask KchbZD). Err, moving none, when the panel could not show an
/// item's session (live_row): the caller waits for a read that works, or the item would be stranded
/// with its answer spent. None moves before every one is read, so a retry finds the same items.
fn requeue_waiting(env: &Env, file: &Path, ask: &Ask) -> Result<Vec<String>, ()> {
    let r = sys::run(
        &sys::with(
            env.ctx.s("AGENT_ASK_QUEUE_CMD"),
            &["list", "--json", "--state", "waiting"],
        ),
        &Opt::quiet(),
    );
    if !r.ok() || r.out.trim().is_empty() {
        return Ok(Vec::new());
    }
    let sids = env.sessions(ask);
    let named: Vec<Value> = json::stream(&r.out)
        .map_while(Result::ok)
        .map(|(v, _)| v)
        .filter(|i| names_item(ask, &sids, i))
        .collect();
    // Every ask file is read for this, so only once an item is named.
    let others = if named.is_empty() {
        HashSet::new()
    } else {
        others_pending(env, file)
    };
    let (mut go, mut unseen) = (Vec::new(), false);
    for item in named {
        let s = |k: &str| item.at(k).as_str().unwrap_or("").to_string();
        let slug = s("slug");
        if slug.is_empty() || others.contains(&slug) {
            continue;
        }
        match item_free(&others, &s("sessions")) {
            Ok(true) => go.push((slug, s("tags"))),
            Ok(false) => {}
            Err(sid) => {
                eprintln!("agent-ask: {} names waiting item {slug}, whose session {sid} is unseen (agent-panel list failed); it stays waiting", ask.get("id"));
                unseen = true;
            }
        }
    }
    if unseen {
        return Err(());
    }
    Ok(go
        .into_iter()
        .filter(|(slug, tags)| requeue_one(env, ask, slug, tags))
        .map(|(slug, _)| slug)
        .collect())
}

/// Whether a waiting item with these `sessions` is free to requeue: none is another pending ask's or
/// live. Err names the first one the panel could not show, read in order, as the bash did.
fn item_free(others: &HashSet<String>, sessions: &str) -> Result<bool, String> {
    for x in sessions.split_whitespace() {
        if others.contains(x) {
            return Ok(false);
        }
        match live_row(x) {
            Ok(None) => {}
            Ok(Some(_)) => return Ok(false),
            Err(_) => return Err(x.to_string()),
        }
    }
    Ok(true)
}

/// Tag the waiting `slug` with the ask and move it back to the queue; whether it moved. One that left
/// waiting meanwhile has the tag taken off again, or its brief would carry a decision it was never
/// released by.
fn requeue_one(env: &Env, ask: &Ask, slug: &str, tags: &str) -> bool {
    let (id, opts) = (ask.get("id"), ask.get("options"));
    let tag = format!("ask:{id}");
    let mut want = tags.to_string();
    if !has_ask_tag(tags, &tag) {
        let sep = if tags.is_empty() { "" } else { " " };
        let eq = if opts.is_empty() {
            String::new()
        } else {
            format!("={}", opts.replace('|', "+"))
        };
        want = format!("{tags}{sep}{tag}{eq}");
    }
    if queue_ok(env, &["set", slug, &format!("tags={want}")])
        && queue_ok(env, &["move", slug, "queued", "--if", "waiting"])
    {
        return true;
    }
    if want != tags && !queue_ok(env, &["set", slug, &format!("tags={tags}")]) {
        eprintln!(
            "agent-ask: {slug} keeps a stray ask:{id} tag: agent-queue set {slug} tags={tags}"
        );
    }
    eprintln!("agent-ask: {id} names waiting item {slug}, which did not go back to the queue: agent-queue move {slug} queued");
    false
}

/// An ask from a live attended session is answered in that session too, so a board answer and a typed
/// answer reach the same place. Skipped when the session sits in a permission or question dialog that
/// a paste would answer by accident. agent-panel send owns typing into a pane: it waits for the paste
/// to be drawn before Enter (Claude Code drops an Enter on the heels of a paste) and says when the
/// Enter was not taken. A fleet worker's row is typed in by that worker's agent-panel, over ssh
/// (fleet_host_run). None when the answer went in, else why not, the failed delivery's note.
fn deliver_to_session(ask: &Ask, said: &str, live: &Live) -> Option<String> {
    if sys::bash("in_dialog \"$1\"", &[&live.raw], &Opt::quiet()).ok() {
        return Some("its session is in a dialog, so the answer was not typed into it".into());
    }
    let msg = format!("Answer to ask {}: {said}", ask.get("id"));
    let send = ["agent-panel", "send", "--pane", live.s("pane"), &msg];
    let to_err = Opt {
        err_out: true,
        ..Opt::default()
    };
    let host = live.host();
    let rc = if host.is_empty() {
        sys::run(&send, &to_err).code
    } else {
        let mut words = vec![host];
        words.extend(send);
        sys::bash("fleet_host_run \"$@\"", &words, &to_err).code
    };
    let session = ask.get("session");
    match rc {
        0 => None,
        SSH_DOWN if !host.is_empty() => Some(format!(
            "{host} did not answer, so the answer was not typed into {session}"
        )),
        BUSY_EXIT => Some(format!(
            "another send held {session}'s pane, so the answer was not typed into it"
        )),
        _ => Some(format!(
            "it did not submit in {session}; the answer is in that session's input box"
        )),
    }
}

/// One delivery's run: the answer it carries, and where it went or why not.
struct Run<'a> {
    env: &'a Env,
    ask: Ask,
    answer: String,
    by: String,
    /// A human answer given beside the judge's or a hold's (`delivery_answer`): it resumes nothing.
    beside: bool,
    went: Vec<String>,
    note: Vec<String>,
}

impl Run<'_> {
    fn answer_row(&self, note: &str) -> Result<(), String> {
        answer_row(&self.ask, &self.answer, &self.by, note)
    }

    /// Type the answer into each live session waiting on the ask (the asker, and each one a shared
    /// blocker attached): (how many sessions it went into none of, whether the asker is live,
    /// whether the asker took it).
    fn type_into(&mut self, rows: &[Live]) -> (usize, bool, bool) {
        let said = answer_said(&self.ask, &self.answer, &self.by);
        let asker = self.ask.get("claude_session").to_string();
        let (mut unsent, mut live_asker, mut took) = (0, false, false);
        for r in rows {
            let n = deliver_to_session(&self.ask, &said, r);
            if r.row.at("session_id").as_str() == Some(asker.as_str()) {
                live_asker = true;
                took |= n.is_none();
            }
            if let Some(n) = n {
                self.note.push(n);
                unsent += 1;
            }
        }
        (unsent, live_asker, took)
    }

    /// Where a typed answer went, said once for all its sessions.
    fn typed(&self, rows: &[Live]) -> String {
        let row = &rows[0];
        if rows.len() > 1 {
            format!(
                "typed into the {} live sessions waiting on its blocker",
                rows.len()
            )
        } else if row.s("session_id") == self.ask.get("claude_session") {
            format!("typed into {}{}", self.ask.get("session"), row.on_host())
        } else {
            let to = row.row.or("target", row.row.at("session_id")).text();
            format!("typed into {to}{}, waiting on its blocker", row.on_host())
        }
    }

    /// A row for an answer typed into none of its sessions, or that has none, when nothing else
    /// takes it. Typed into none and left there, the answer waits only on a board's "not sent" while
    /// the session never reads it (2026-11-20: fVKDIo sat unsent in a prompt until its window closed),
    /// so it is filed as work, as an answer with no session is.
    fn rows_or_row(&mut self, rows: &[Live], unsent: usize, nothing_takes: bool) {
        if !rows.is_empty() {
            if unsent == rows.len() && (self.beside || nothing_takes) {
                let said = match self.answer_row("") {
                    Ok(()) => "a board row carries it".to_string(),
                    Err(why) => why,
                };
                self.note.push(said);
            }
            self.went.push(self.typed(rows));
        } else if self.beside || nothing_takes {
            match self.answer_row("") {
                Ok(()) => self
                    .went
                    .push("a board row: no live session, resume or held item takes it".into()),
                Err(why) => self.note.push(format!(
                    "no live session, resume or held item takes it, and {why}"
                )),
            }
        }
    }

    /// The resume, and where the answer went for it. A live asker carries its own work on, so a
    /// prompt resume does not run beside it (start_resume); a `run:` one is a script's step and does.
    /// `took`: who has the answer (the asker read it at post, or it was typed in), so the resume is
    /// spent. A live asker the answer did not reach leaves it unspent, and a row carries it. A session
    /// a shared blocker attached is not the asker: the resume is not its work.
    fn resume(&mut self, resume: &str, runs: &str, took: &str) {
        if !self.beside && (!runs.is_empty() || !took.is_empty() || resume.is_empty()) {
            start_resume(self.env, self.ask.get("id"), took);
        }
        if !runs.is_empty() {
            self.went.push("its resume".into());
        } else if !resume.is_empty() && !took.is_empty() {
            self.went
                .push(format!("not its resume: {took} has the answer"));
        } else if !resume.is_empty() {
            self.went.push(
                "not its resume, left unspent: the live asking session did not take the answer"
                    .into(),
            );
        }
    }
}

impl Run<'_> {
    /// The queue items the answer released or put back, and the dispatch kick that starts them.
    fn released(&mut self, held: &[String], requeued: &[String]) {
        if !held.is_empty() {
            self.went
                .push(format!("{} queue item(s) held on it", held.len()));
        }
        if !requeued.is_empty() {
            self.went.push(format!(
                "waiting item(s) {} back in the queue",
                requeued.join(", ")
            ));
        }
        if !held.is_empty() || !requeued.is_empty() {
            start_held();
        }
    }
}

/// What `deliver_one` did with an ask's delivery.
#[derive(PartialEq, Eq)]
pub enum Delivery {
    /// There was none to claim.
    Nothing,
    /// It ran.
    Ran,
    /// A session it would act on is unseen, so the claim went back to wait (`defer`).
    Deferred,
}

/// Claim the ask's delivery in `file` and run it: typed into its live sessions, else a board row
/// when no resume or queue item takes it, then its resume and the held items' start. Nothing, doing
/// nothing, when there is no delivery to claim (a queued one, or a claim older than
/// AGENT_ASK_DELIVERY_STALE, a dead run's).
pub fn deliver_one(env: &Env, file: &Path) -> Delivery {
    let Some(stamp) = claim(env, file) else {
        return Delivery::Nothing;
    };
    let mut run = Run::new(env, env.ask(file));
    let id = run.ask.get("id").to_string();
    let skip = run.skip();
    let Ok(rows) = run.live(&skip) else {
        return defer(env, file, &stamp, "a session waiting on it");
    };
    // An answer that releases queue items held on the ask is their restart (start_held), so it files
    // no row: the row was a second copy of work the queue already holds. A waiting item it names whose
    // session ended goes back to the queue the same way, before the resume runs, so `reopen` reads it
    // as a holder and does not start that session as well.
    let held = released_by(env, &id, &run.answer);
    let (requeued, resume) = if run.beside {
        (Vec::new(), String::new())
    } else {
        let Ok(requeued) = requeue_waiting(env, file, &run.ask) else {
            return defer(env, file, &stamp, "a waiting queue item's session");
        };
        (requeued, run.ask.get("resume").to_string())
    };
    let (unsent, live_asker, typed) = run.type_into(&rows);
    let took = if !skip.is_empty() || typed {
        "the asking session"
    } else {
        ""
    };
    let spent = !took.is_empty() || live_asker;
    let runs = if spent && !resume.starts_with("run:") {
        ""
    } else {
        resume.as_str()
    };
    // With no live session, a resume takes the answer even when the asker read it at post.
    let takes = if rows.is_empty() {
        resume.as_str()
    } else {
        runs
    };
    let nothing_takes = takes.is_empty() && held.is_empty() && requeued.is_empty();
    run.rows_or_row(&rows, unsent, nothing_takes);
    run.resume(&resume, runs, took);
    run.released(&held, &requeued);
    finish(file, &stamp, &run);
    Delivery::Ran
}

/// `who`, a session the delivery acts on, is unseen, so the claim `stamp` made goes back to the queue
/// for the next pass (fleet-state drains it), trace saying why (`delivery_wait`). One waiting
/// AGENT_ASK_UNSEEN_MAX seconds ends failed instead, so a board shows it "not sent" (state.rs).
fn defer(env: &Env, file: &Path, stamp: &str, who: &str) -> Delivery {
    let why = format!("agent-panel list failed, so {who} is unseen");
    match state::defer_delivery(&env.root, file, stamp, &why, env.now(), state::unseen_max()) {
        Ok(state::Deferred::Failed(note)) => {
            eprintln!(
                "agent-ask: {} not delivered: {note}",
                env.ask(file).get("id")
            );
        }
        Ok(_) => {}
        Err(e) => eprintln!("agent-ask: store: delivery-defer: {e}"),
    }
    Delivery::Deferred
}

/// Claim the ask's delivery in `file`: the claim's stamp, or None when there is none to claim.
fn claim(env: &Env, file: &Path) -> Option<String> {
    match state::claim_delivery(file, env.now(), state::delivery_stale()) {
        Ok(stamp) => stamp,
        Err(e) => {
            eprintln!("agent-ask: store: delivery-claim: {e}");
            None
        }
    }
}

impl<'a> Run<'a> {
    /// The delivery of `ask`'s answer: a human answer given beside the judge's or a hold's
    /// (`delivery_answer`), else the ask's own.
    fn new(env: &'a Env, ask: Ask) -> Run<'a> {
        let beside = !ask.get("delivery_answer").is_empty();
        let (answer, by) = if beside {
            (ask.get("delivery_answer"), "human")
        } else {
            (ask.get("answer"), ask.get("answered_by"))
        };
        let (answer, by) = (answer.to_string(), by.to_string());
        Run {
            env,
            ask,
            answer,
            by,
            beside,
            went: Vec::new(),
            note: Vec::new(),
        }
    }

    /// The session not typed into (`delivery_skip`): the asker read the judge's live answer at
    /// post. A later human answer reaches it too.
    fn skip(&self) -> String {
        match self.by.as_str() {
            "judge" | "hold" if !self.beside => self.ask.get("delivery_skip").to_string(),
            _ => String::new(),
        }
    }

    /// Every live session waiting on the ask but `skip`: the asker, and each one a shared blocker
    /// attached. Err, said on stderr, when the panel could not show one (live_row).
    fn live(&self, skip: &str) -> Result<Vec<Live>, ()> {
        let mut rows = Vec::new();
        for sid in self.env.sessions(&self.ask) {
            if sid == skip {
                continue;
            }
            match live_row(&sid) {
                Ok(row) => rows.extend(row),
                Err(_) => {
                    eprintln!("agent-ask: {}: session {sid} is unseen (agent-panel list failed); delivery waits for a read that works", self.ask.get("id"));
                    return Err(());
                }
            }
        }
        Ok(rows)
    }
}

/// End the claim `stamp` made, and only it: an answer given meanwhile queued a new delivery, and that
/// one stays. A beside answer's text is spent once it went: a later delivery reads the answer of its own.
fn finish(file: &Path, stamp: &str, run: &Run) {
    let (env, id) = (run.env, run.ask.get("id"));
    let (end, note) = if run.note.is_empty() {
        ("done", run.went.join("; "))
    } else {
        ("failed", oneline(&run.note.join("; ")))
    };
    match state::finish_delivery(&env.root, file, stamp, end, &note, run.beside, env.now()) {
        Ok(true) if end == "failed" => eprintln!("agent-ask: {id} not delivered: {note}"),
        Ok(_) => {}
        Err(e) => eprintln!("agent-ask: store: delivery-finish: {e}"),
    }
}

/// The ask files with a delivery to run, queued or a claim gone stale.
fn delivery_due(env: &Env) -> Vec<PathBuf> {
    files(&env.root, Scope::All)
        .into_iter()
        .filter(|f| matches!(env.ask(f).get("delivery"), "queued" | "delivering"))
        .collect()
}

/// `deliver <id> | --all`: run the answer's delivery. --all repeats until a pass finds nothing
/// queued, so an answer recorded while it runs goes out in the same run.
pub fn deliver(env: &Env, words: &[String]) -> i32 {
    match words.first().map(String::as_str) {
        None | Some("") => {
            eprintln!("usage: agent-ask deliver <id> | --all");
            2
        }
        Some("--all") => {
            // Every due delivery runs in a pass; another pass follows one that ran any. An ask that
            // deferred waits for the next run, not this run's next pass.
            let mut deferred = HashSet::new();
            loop {
                let mut ran = false;
                for f in delivery_due(env) {
                    if deferred.contains(&f) {
                        continue;
                    }
                    match deliver_one(env, &f) {
                        Delivery::Ran => ran = true,
                        Delivery::Deferred => {
                            deferred.insert(f);
                        }
                        Delivery::Nothing => {}
                    }
                }
                if !ran {
                    return 0;
                }
            }
        }
        Some(id) => deliver_id(env, id),
    }
}

/// `deliver <id>`: 1 for no such ask; one with no delivery waiting says so and succeeds.
pub fn deliver_id(env: &Env, id: &str) -> i32 {
    let Some(f) = env.find(id) else {
        eprintln!("agent-ask: no ask '{id}'");
        return 1;
    };
    match deliver_one(env, &f) {
        Delivery::Nothing => eprintln!("agent-ask: {id} has no delivery waiting"),
        Delivery::Deferred => eprintln!(
            "agent-ask: {id}'s delivery waits: {}",
            env.ask(&f).get("delivery_wait")
        ),
        Delivery::Ran => {}
    }
    0
}

/// `wait-delivered <id>`: wait until the ask's delivery is no longer queued or delivering, then print
/// where it ended (done, failed, seen; none for an ask with no delivery). The panel runs it in the
/// background after an answer, so its row changes once the answer went. It waits on the ask's
/// directory (a field write replaces the file), the watch set up before the first read so no write
/// falls between them, and gives up after AGENT_ASK_WAIT_TIMEOUT seconds: a guard for a delivery that
/// never runs, which then prints the state it is still in.
pub fn wait_delivered(env: &Env, words: &[String]) -> (String, i32) {
    let Some(f) = words.first().and_then(|id| env.find(id)) else {
        eprintln!("usage: agent-ask wait-delivered <id>");
        return (String::new(), 2);
    };
    let left = env.ctx.n("AGENT_ASK_WAIT_TIMEOUT", 0).max(0) as u64;
    let end = std::time::Instant::now() + Duration::from_secs(left);
    let watch = Watch::start(&f, end);
    let d = loop {
        let d = env.ask(&f).get("delivery").to_string();
        if !matches!(d.as_str(), "queued" | "delivering")
            || !watch.as_ref().is_some_and(Watch::next)
        {
            break d;
        }
    };
    let d = if d.is_empty() { "none".to_string() } else { d };
    (format!("{d}\n"), 0)
}

/// An `inotifywait -m` on a file's directory (close_write, moved_to), listening before `start`
/// returns, until `end`. Its lines come through a channel, so a wait on them has a deadline. Dropped,
/// it sends `timeout` SIGTERM, which timeout passes on to inotifywait (a SIGKILL would end timeout
/// alone and orphan inotifywait); a wait killed by a signal (the panel closing) skips Drop, so
/// `timeout` ends the watch at `end` itself. inotifywait's own -t restarts on every event, so it
/// cannot bound the watch.
struct Watch {
    child: std::process::Child,
    lines: mpsc::Receiver<String>,
    name: String,
    end: std::time::Instant,
}

impl Watch {
    /// None when inotifywait cannot start, or never says it listens before `end`: the caller reads
    /// once and stops.
    fn start(file: &Path, end: std::time::Instant) -> Option<Watch> {
        let dir = file.parent().unwrap_or(Path::new("."));
        let name = file.file_name()?.to_string_lossy().into_owned();
        let secs = end
            .saturating_duration_since(std::time::Instant::now())
            .as_secs()
            + 1;
        let mut child = Command::new("timeout")
            .arg(secs.to_string())
            .args([
                "inotifywait",
                "-m",
                "-e",
                "close_write,moved_to",
                "--format",
                "%f",
            ])
            .arg(dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .ok()?;
        let (tx, lines) = mpsc::channel();
        forward(child.stdout.take(), tx.clone());
        forward(child.stderr.take(), tx);
        let w = Watch {
            child,
            lines,
            name,
            end,
        };
        // inotifywait says "Watches established." on stderr once it is listening.
        while w.recv()? != "Watches established." {}
        Some(w)
    }

    fn recv(&self) -> Option<String> {
        let left = self.end.checked_duration_since(std::time::Instant::now())?;
        self.lines.recv_timeout(left).ok()
    }

    /// Wait for the next write of the file (a field write renames a new one in); false once `end`
    /// passed or the watch ended. Writes of the other files in the directory do not wake it.
    fn next(&self) -> bool {
        while let Some(l) = self.recv() {
            if l == self.name {
                return true;
            }
        }
        false
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if let Ok(pid) = i32::try_from(self.child.id()) {
            // SAFETY: kill(2) on our own unreaped child, so the pid names no other process.
            unsafe { kill(pid, SIGTERM) };
        }
        let _ = self.child.wait();
    }
}

/// Send each line `pipe` gives to `tx`, in a thread that ends with the pipe.
fn forward<R: Read + Send + 'static>(pipe: Option<R>, tx: mpsc::Sender<String>) {
    let Some(pipe) = pipe else { return };
    std::thread::spawn(move || {
        for line in BufReader::new(pipe).lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(body: &str) -> Ask {
        Ask::parse(body)
    }

    #[test]
    fn the_said_answer_names_who_gave_it_and_that_the_human_can_override() {
        let a = ask("id: A1\njudge_rule: ship_deploy\njudge_reason: rules say fix it.\nanswer_note: held by hc-1.\n");
        assert_eq!(
            answer_said(&a, "fix", "judge"),
            "fix (the judge, ship_deploy: rules say fix it; the human can override in this session)"
        );
        assert_eq!(
            answer_said(&a, "go", "hold"),
            "go (held by hc-1; the human can override in this session)"
        );
        assert!(answer_said(&a, "go", "agent").starts_with("go (answered by another agent session"));
        assert_eq!(answer_said(&a, "go", "human"), "go");
        assert_eq!(answer_said(&a, "go", ""), "go");
    }

    #[test]
    fn board_text_keeps_printable_ascii_without_tags_and_cuts_at_240() {
        assert_eq!(board_text("a #tag\tb\u{2014}c\nd"), "a tagbcd");
        assert_eq!(board_text(&"x".repeat(300)).len(), 240);
    }

    #[test]
    fn an_ask_tag_is_the_bare_id_or_the_id_with_its_options() {
        assert!(has_ask_tag("p1 ask:A1", "ask:A1"));
        assert!(has_ask_tag("ask:A1=a+b", "ask:A1"));
        assert!(!has_ask_tag("ask:A12 ask:A1x=a", "ask:A1"));
        assert!(!has_ask_tag("", "ask:A1"));
    }

    #[test]
    fn a_waiting_item_is_named_by_task_last_session_ask_field_or_tag() {
        let a = ask("id: A1\ntask: t1\nclaude_session: s1\nclaude_session: s2\n");
        let sids = vec!["s1".to_string(), "s2".to_string()];
        let item = |j: &str| json::parse(j).unwrap();
        assert!(names_item(&a, &sids, &item(r#"{"slug":"t1"}"#)));
        // With a task, the asker's own session does not name another item; an attached one does.
        assert!(!names_item(
            &a,
            &sids,
            &item(r#"{"slug":"x","sessions":"s0 s1"}"#)
        ));
        assert!(names_item(
            &a,
            &sids,
            &item(r#"{"slug":"x","sessions":"s1 s2"}"#)
        ));
        // Only the latest session counts: an earlier one is history.
        assert!(!names_item(
            &a,
            &sids,
            &item(r#"{"slug":"x","sessions":"s2 s9"}"#)
        ));
        assert!(names_item(&a, &sids, &item(r#"{"slug":"x","ask":"A1"}"#)));
        assert!(names_item(
            &a,
            &sids,
            &item(r#"{"slug":"x","tags":"ask:A1=a+b"}"#)
        ));
        let bare = ask("id: A1\nclaude_session: s1\n");
        assert!(names_item(
            &bare,
            &["s1".into()],
            &item(r#"{"slug":"x","sessions":"s1"}"#)
        ));
    }
}
