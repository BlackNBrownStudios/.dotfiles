//! Getting an answer back to its session: `deliver` (typed into each live session waiting on the ask,
//! a board row when nothing else takes it, its resume, the queue items held on it) and `wait-delivered`. The claim and its finish are state.rs's; a
//! session's live row is session.rs's. It runs fleet-host-run for a session on a fleet worker,
//! `wake_signal::wake`, and the `agent-panel`, `notes`, `ask-resume` and queue commands.

use super::named;
use super::route::board_of;
pub(crate) use super::session::{live_row, Live};
use super::state;
use super::sys::{self, Env};
use crate::child::{self, Opt};
use crate::store::text::oneline;
use agent_core::asks::{files, Ask, Scope};
use agent_core::send::BUSY_EXIT;
use agent_core::sheet_rows::{answer_row_tag, ANSWER_ROW_LEAD};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// ssh's own exit: the worker did not answer.
const SSH_DOWN: i32 = 255; // mechanism: ssh's exit for a connection that failed
const SIGTERM: i32 = 15; // mechanism: the signal number, the same on Linux and macOS

unsafe extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

/// The answer as the asking session is told it; a judge's names its rule and that the human can
/// override it there.
pub(crate) fn answer_said(ask: &Ask, answer: &str, by: &str) -> String {
    let bare = |k: &str| {
        let v = ask.get(k);
        v.strip_suffix('.').unwrap_or(v).to_string()
    };
    match by {
        "judge" if ask.get("judge") == "human" => format!(
            "{answer} (your own recommendation, taken by the judge's grace: the human gave no reply in its wait on this {} ask; the human can override in this session)",
            ask.get("judge_rule")
        ),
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
            format!(
                " ({}; {over}",
                crate::store::text::cut(ask.get("answer_note"), 80)
            ),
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

/// An answer nobody is left to act on, as one typed, sized, briefed agent board row in the ask's
/// project. notes exit 3 (an open twin) and 4 (the outbox took it for inbox-triage) carry it too. Any other
/// exit, or no project to file on, is why it failed, so the delivery records failed and a board shows
/// it "not sent"; swallowed, the answer reached nobody and nothing said so (reflective-penguin P2,
/// 2026-11-20).
fn file_board_row(ask: &Ask, text: &str, want: &str) -> Result<(), String> {
    if ask.get("project").is_empty() {
        return Err("it names no project, so no board row carries it".into());
    }
    let board = board_of(ask);
    let w = answer_row_words(ask, &board, text, want);
    let w: Vec<&str> = w.iter().map(String::as_str).collect();
    match child::run(&w, &Opt::silent()).code {
        0 | 3 | 4 => Ok(()),
        rc => Err(format!(
            "the {board} board refused its row (notes exit {rc})"
        )),
    }
}

/// The `notes ptask` words that file an answer's row on `board`. The row carries its brief, a
/// `goal:` and a `check:` line (notes-cli docs/board.md, "The brief"): the agent board's door refuses a row without
/// one, so without it the row sat in the Inbox for good (once-our-board-is-melodic-spring P4,
/// ar-12244). `want` is the want channel (`ask` for the human's answer): the daily intake cap never
/// refuses a want, and without one it refused the human's answers once alert rows had used the day's
/// 10 (2026-11-27, ask gbLMPs). `ask` is a machine channel (notes MACHINE_WANTS), so dispatch still
/// counts the row as an ask's, not the human's typed want.
fn answer_row_words(ask: &Ask, board: &str, text: &str, want: &str) -> Vec<String> {
    let id = ask.get("id");
    let row = format!(
        "{ANSWER_ROW_LEAD}{} {} #size/s",
        board_text(text),
        answer_row_tag(id)
    );
    let mut w = vec!["notes".to_string(), "ptask".to_string()];
    let profile = ask.get("profile");
    if !profile.is_empty() {
        w.extend(["--profile".to_string(), profile.to_string()]);
    }
    w.extend([board, "--owner", "agent", "add"].map(String::from));
    w.push(row);
    w.extend(["--origin", "agent-ask"].map(String::from));
    if !want.is_empty() {
        w.extend(["--want".to_string(), want.to_string()]);
    }
    for d in answer_brief(ask) {
        w.extend(["--detail".to_string(), d]);
    }
    w
}

/// The brief of an answer's row: carry out the answer its asker can no longer act on, proven by
/// the PR or row that did it.
fn answer_brief(ask: &Ask) -> [String; 2] {
    let id = ask.get("id");
    [
        format!("goal: the answer to ask {id} is carried out, since the session that asked it is gone"),
        format!(
            "check: the work the answer decides is merged or filed as its own row, and that PR or row closes this one (agent-ask show {id} has the question and its context)"
        ),
    ]
}

/// Answering IS starting (usage.txt, "ANSWERING IS STARTING"). Only the model resume obeys runner.ask-resume.ENABLED:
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
    child::run(
        &["ask-resume", id],
        &Opt {
            err_out: true,
            ..Opt::default()
        },
    );
}

/// The option an answer names: its first word, lowercased, without trailing punctuation.
fn pick_of(answer: &str) -> String {
    let word = answer.split(' ').next().unwrap_or("");
    word.strip_suffix(['.', ',', ';', ':', '!'])
        .unwrap_or(word)
        .to_lowercase()
}

/// The queue items this answer releases: those held on the ask with no option named, or with the
/// answer's first word among theirs (agent-queue ask_pending).
fn released_by(env: &Env, id: &str, answer: &str) -> Vec<String> {
    let pick = pick_of(answer);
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

/// The queue item that records ask `id` as its merge ask (`merge_ask: <id> <head>`, dispatch's
/// mergeask.rs), when `answer` is an approve: dispatch reads that from the ask itself (merge_approved),
/// so the item carries it as a held item does, and a board row would be a second copy no door takes
/// (ar-12461). Any other answer (hold, or what to change) dispatch never reads, so a row still carries it.
fn carried_by(env: &Env, id: &str, answer: &str) -> Option<String> {
    if !super::answer::approve_said(answer) {
        return None;
    }
    env.queue().carrier(id).map(str::to_string)
}

/// The answer released the queue items held on its ask, and a fleet-dispatch kick starts them now
/// (wake_signal.rs), behind every gate a pass holds a start to (room, load, run units), not at the
/// timer's next fire. The wake file coalesces: a kick or pass already running takes the items itself.
fn start_held() {
    crate::wake_signal::wake("agent-ask answer released held items");
}

/// An ask from a live attended session is answered in that session too, so a board answer and a typed
/// answer reach the same place. Skipped when the session sits in a permission or question dialog that
/// a paste would answer by accident. agent-panel send owns typing into a pane: it waits for the paste
/// to be drawn before Enter (Claude Code drops an Enter on the heels of a paste) and says when the
/// Enter was not taken. A fleet worker's row is typed in by that worker's agent-panel, over ssh
/// (fleet-host-run). None when the answer went in, else why not, the failed delivery's note.
fn deliver_to_session(ask: &Ask, said: &str, live: &Live) -> Option<String> {
    if live.in_dialog() {
        return Some("its session is in a dialog, so the answer was not typed into it".into());
    }
    let host = live.host();
    let session = ask.get("session");
    match send_to(live, &format!("Answer to ask {}: {said}", ask.get("id"))) {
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

/// agent-panel send's exit code for `msg` typed into the session's pane, over ssh on a fleet worker.
fn send_to(live: &Live, msg: &str) -> i32 {
    let send = ["agent-panel", "send", "--pane", live.s("pane"), msg];
    let to_err = Opt {
        err_out: true,
        ..Opt::default()
    };
    let host = live.host();
    if host.is_empty() {
        return child::run(&send, &to_err).code;
    }
    let bin = crate::hosts::host_run();
    let mut words = vec![bin.as_str(), host];
    words.extend(send);
    child::run(&words, &to_err).code
}

/// Tell each live session waiting on `ask` that it is being withdrawn and why, so none waits on an
/// answer that will not come or loses a question it still has. False when one could not be told now
/// (a dialog, a busy pane, a host or panel that did not answer): the ask then stays for the next pass.
pub(crate) fn tell_withdrawn(env: &Env, ask: &Ask, why: &str) -> bool {
    let Ok(rows) = Run::new(env, ask.clone()).live("") else {
        return false;
    };
    if rows.iter().any(Live::in_dialog) {
        return false;
    }
    let msg = format!(
        "Ask {} was withdrawn with no answer ({why}). If you still need a decision, post a new ask for it.",
        ask.get("id")
    );
    rows.iter()
        .all(|r| !matches!(send_to(r, &msg), SSH_DOWN | BUSY_EXIT))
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
    /// Start what the answer starts: the resume and the held items, or, when it names other rows to
    /// reopen (named.rs), those rows in their place. Then the asking row waits on them, its held
    /// items go back behind them, and its resume is spent unrun: running it now, `run:` steps
    /// included (REOPEN_RESUME reopens the asking session), would be the asker's restart the answer
    /// did not ask for; the asker's row carries its work on once the rows close.
    fn start(
        &mut self,
        file: &Path,
        (resume, runs, took): (&str, &str, &str),
        held: &[String],
        named: &named::Named,
    ) {
        if named.rows.is_empty() {
            self.resume(resume, runs, took);
            self.released(held);
            return;
        }
        let r = named::reopen_rows(self.env, &self.ask, &self.answer, &self.by, named, held);
        self.went.extend(r.went);
        self.note.extend(r.note);
        self.spend_resume(file, resume, &named.rows);
    }

    /// The resume of an answer that reopened other rows, marked spent so the `resumable` queue never
    /// runs it.
    fn spend_resume(&mut self, file: &Path, resume: &str, rows: &[String]) {
        if resume.is_empty() {
            return;
        }
        if self.ask.get("resumed_at").is_empty() {
            sys::fm_set(file, &[("resumed_at", &self.env.now_iso())]);
        }
        self.went.push(format!(
            "not its resume: the answer reopened {}",
            rows.join(", ")
        ));
    }

    /// The queue items the answer released, and the dispatch kick that starts them.
    fn released(&mut self, held: &[String]) {
        if !held.is_empty() {
            self.went
                .push(format!("{} queue item(s) held on it", held.len()));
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
/// when no resume or queue item takes it, then what the answer starts (`Run::start`). Nothing, doing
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
    // no row: the row was a second copy of work the queue already holds. An item whose run stopped on
    // the ask is one of them: fleet-dispatch queued it on its ask: tag (queue_on_ask).
    let held = released_by(env, &id, &run.answer);
    let resume = if run.beside {
        String::new()
    } else {
        run.ask.get("resume").to_string()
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
    let named = named::rows_to_reopen(env, &run.ask, &run.answer);
    // A board row gated `#ask/<id>` starts from this answer (dispatch clears the gate) or is dropped by it, so it is the
    // answer's carrier as a held item is: a second row would land its PR without the answer's terms.
    let pick = pick_of(&run.answer);
    let gated =
        agent_core::sheet_rows::ask_gate_open(&agent_core::sheet_rows::notes_dir(), &id, &pick);
    let carrier = carried_by(env, &id, &run.answer);
    let nothing_takes =
        takes.is_empty() && held.is_empty() && named.rows.is_empty() && !gated && carrier.is_none();
    if gated {
        run.went
            .push(format!("its board row gated #ask/{id} takes it"));
    }
    if let Some(slug) = carrier {
        run.went.push(format!(
            "queue item {slug} carries it: dispatch reads the approve from its merge ask"
        ));
    }
    run.rows_or_row(&rows, unsent, nothing_takes);
    run.start(file, (&resume, runs, took), &held, &named);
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
        let answer = ask.delivered_answer().to_string();
        let by = if beside {
            "human"
        } else {
            ask.get("answered_by")
        }
        .to_string();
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
        .filter(|f| env.ask(f).delivery_open())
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
        let mut child = fleet_base::spawn(
            Command::new("timeout")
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
                .stderr(Stdio::piped()),
        )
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

    /// An answer whose session ended files a row the agent board's door takes: typed, sized, and
    /// with a goal: and a check: line. Without them it sat in the Inbox for good (ar-12244).
    #[test]
    fn an_answer_row_carries_its_brief() {
        let a = ask("id: A1\nproject: demo\nquestion: Keep it?\n");
        let w = answer_row_words(&a, "demo", "Keep it? -> answered: keep", "ask");
        let at = |k: &str| {
            w.iter()
                .position(|x| x == k)
                .unwrap_or_else(|| panic!("{k}: {w:?}"))
        };
        assert_eq!(
            w[..6],
            ["notes", "ptask", "demo", "--owner", "agent", "add"]
        );
        assert_eq!(
            w[6],
            "chore(ask): Keep it? -> answered: keep (ask A1) #size/s"
        );
        let details: Vec<&str> = w
            .iter()
            .enumerate()
            .filter(|(i, _)| *i > 0 && w[i - 1] == "--detail")
            .map(|(_, d)| d.as_str())
            .collect();
        assert_eq!(details.len(), 2, "{w:?}");
        assert!(
            details[0].starts_with("goal: ") && details[0].contains("ask A1"),
            "{details:?}"
        );
        assert!(
            details[1].starts_with("check: ") && details[1].contains("agent-ask show A1"),
            "{details:?}"
        );
        assert_eq!(w[at("--origin") + 1], "agent-ask");
        assert_eq!(w[at("--want") + 1], "ask");
        // NEGATIVE CONTROL: a judge's answer files on no want channel, and its brief is the same.
        let j = answer_row_words(&a, "demo", "t", "");
        assert!(!j.iter().any(|x| x == "--want"), "{j:?}");
        assert_eq!(j.iter().filter(|x| *x == "--detail").count(), 2);
        // A work profile's ask files on that profile.
        let p = answer_row_words(&ask("id: A2\nprofile: work\n"), "demo", "t", "");
        assert_eq!(p[2..4], ["--profile", "work"]);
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
        // A grace answer (GRACE_RULES, ar-8710): the judge deferred, so the answer is the asker's own.
        let g = ask(
            "id: A2\njudge: human\njudge_rule: knowledge\njudge_reason: only the human knows\n",
        );
        assert_eq!(
            answer_said(&g, "fix", "judge"),
            "fix (your own recommendation, taken by the judge's grace: the human gave no reply in its wait on this knowledge ask; the human can override in this session)"
        );
    }

    /// A merge ask's answer is carried by the queue item that records it as `merge_ask: <id> <head>`
    /// (ar-12461: 2SJFpI, ox203L and kTWhrv filed rows notes refused, logged "not delivered").
    #[test]
    fn a_merge_ask_is_carried_by_its_queue_item_and_an_ask_with_none_is_not() {
        use fleet_base::test_util::{logging_stub, Scratch};
        let s = Scratch::new("carried");
        let queue = logging_stub(&s.0, 0, "rev\tM1\t\tmerge_ask\nheld\tH1\tgo\n");
        let env = Env::for_test(s.0.join("asks"), &[("AGENT_ASK_QUEUE_CMD", &queue)]);
        assert_eq!(carried_by(&env, "M1", "approve").as_deref(), Some("rev"));
        assert_eq!(
            carried_by(&env, "M1", "in session: Approve.").as_deref(),
            Some("rev")
        );
        // the carrier is not a hold: it releases nothing and starts no dispatch kick
        assert!(released_by(&env, "M1", "approve").is_empty());
        // NEGATIVE CONTROL: dispatch reads approve alone, so a hold or what to change still files its row
        assert!(carried_by(&env, "M1", "hold").is_none());
        assert!(carried_by(&env, "M1", "no, fix the contact address").is_none());
        // and a held ask or one nothing records is carried by no merge ask
        assert!(carried_by(&env, "H1", "approve").is_none());
        assert!(carried_by(&env, "Z9", "approve").is_none());
    }

    #[test]
    fn board_text_keeps_printable_ascii_without_tags_and_cuts_at_240() {
        assert_eq!(board_text("a #tag\tb\u{2014}c\nd"), "a tagbcd");
        assert_eq!(board_text(&"x".repeat(300)).len(), 240);
    }

    #[test]
    fn a_typed_answer_says_which_session_took_it() {
        let s = fleet_base::test_util::Scratch::new("typed");
        let env = Env::for_test(s.0.join("asks"), &[]);
        let run = Run::new(
            &env,
            ask("id: A1\nsession: demo-agent-1\nclaude_session: s1\nanswer: go\n"),
        );
        let live = |sid: &str, host: &str| Live {
            row: fleet_base::json::parse(&format!(
                r#"{{"session_id":"{sid}","target":"lab:3","host":"{host}"}}"#
            ))
            .unwrap(),
        };
        assert_eq!(run.typed(&[live("s1", "")]), "typed into demo-agent-1");
        assert_eq!(
            run.typed(&[live("s2", "razer")]),
            "typed into lab:3 on razer, waiting on its blocker"
        );
        assert_eq!(
            run.typed(&[live("s1", ""), live("s2", "")]),
            "typed into the 2 live sessions waiting on its blocker"
        );
    }

    #[test]
    fn delivering_an_ask_with_nothing_waiting_is_no_failure() {
        let s = fleet_base::test_util::Scratch::new("deliver-id");
        fleet_base::test_util::write(
            &s.0.join("asks/demo/A1.md"),
            "id: A1\nproject: demo\nstatus: pending\n",
        );
        let env = Env::for_test(s.0.join("asks"), &[]);
        assert_eq!(deliver_id(&env, "A1"), 0);
        assert_eq!(deliver_id(&env, "gone"), 1);
    }
}
