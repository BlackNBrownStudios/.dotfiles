//! What the human typed into a session does to the asks it owns (`settle-session`), an agent's
//! answer to an ask only the human answers going back to them (`return`), and the sessions waiting
//! on an ask (`sessions`).

use super::answer::{agent_refused, named_option, pending_set, record, review, session_sets};
use super::due::Out;
use super::reply::{agrees, not_an_answer, picked_option};
use super::sys::Env;
use super::{judge, state, unroute, EX_BAD_CALL, EX_MISSING};
use crate::store::set::{self, locked, pair};
use crate::store::text::oneline;
use agent_core::asks::{files, named_options, pipe_fields, Ask, Scope};
use fleet_base::clock;
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

/// Whether `file` holds the line `line` exactly (`grep -x`).
fn has_line(file: &Path, line: &str) -> bool {
    std::fs::read_to_string(file).is_ok_and(|t| t.lines().any(|l| l == line))
}

/// `settle-session <claude_session> answered [text...]`: the human typed into the session (the
/// UserPromptSubmit hook), so every pending ask it owns leaves the human's list: the conversation
/// now holds the question. A message picking an option answers with it; one that names exactly one
/// option without picking it leaves the ask pending and tells the session, which relays a pick it
/// reads in chat (`answer --by human --quote`); an ask with no options takes the message as its
/// answer unless it is a question or a slash command; a reply that agrees and names no option, to
/// the session's only pending ask, one with a recommend and no other session on it, answers the
/// recommend; any other message cancels it, recording no answer, and prints one line per ask
/// cancelled (settle-hook returns it to the session, settlehook.rs) telling the session to answer the human in
/// chat and post again only when a later step changes the question (ar-7267). An ask a queue item
/// or an open board row waits on, or one whose options set a setting only the human applies, is not
/// cancelled (ar-8743, ar-13070); a waited-on one prints the line telling the session to record the
/// human's answer in their words.
/// A prompt the fleet typed (fleet_typed: a board's "Answer to ask <id>: ...", the shepherd's
/// /wind-down, a restore, a dispatch brief, a park or wake resume) or a notice the harness submits
/// (harness_text: a task notification, a peer's message, an idle notice) is not the human typing,
/// so every ask stays as it was (2026-11-16, 2026-11-18). With no table to tell, it settles nothing
/// and fails, the side that loses no ask.
pub fn settle_session(env: &Env, args: &[String]) -> Out {
    let (owner, to) = (
        args.first().map_or("", String::as_str),
        args.get(1).map_or("", String::as_str),
    );
    if owner.is_empty() || to != "answered" {
        eprintln!("usage: agent-ask settle-session <claude_session> answered [text...]");
        return (String::new(), EX_BAD_CALL);
    }
    let raw = args.get(2..).unwrap_or_default().join(" ");
    match agent_core::prefixes::typed_by_fleet(&raw) {
        Ok(true) => return (String::new(), 0),
        Ok(false) => {}
        Err(why) => {
            eprintln!("{why}");
            return (String::new(), EX_MISSING);
        }
    }
    let full = oneline(&raw);
    let text = crate::store::text::cut(&full, 200);
    let line = format!("claude_session: {owner}");
    let mine: Vec<PathBuf> = files(&env.root, Scope::All)
        .into_iter()
        .filter(|f| has_line(f, &line))
        .collect();
    // A yes answers only the one question on screen: the session's only pending ask. agrees reads
    // the raw text, whose lines are clauses.
    let yes = agrees(&raw) && mine.iter().filter(|f| judge::open(&env.ask(f))).count() == 1;
    let turn = super::session::transcript(owner)
        .and_then(|t| agent_core::transcript::running_turn_start_at(&t));
    let reply = Reply {
        raw: &raw,
        text: &text,
        yes,
        turn,
    };
    let mut out = String::new();
    for f in &mine {
        if let Some(l) = settle_one(env, f, owner, &reply) {
            out.push_str(&l);
            out.push('\n');
        }
    }
    (out, 0)
}

/// The message the human typed into the session.
struct Reply<'a> {
    raw: &'a str,
    /// Its first 200 characters on one line, for the notes.
    text: &'a str,
    /// It agrees, and the session has one pending ask for it to agree to.
    yes: bool,
    /// When the session's running turn started; None when it has handed the turn back.
    turn: Option<u64>,
}

/// What the message does to one pending ask the session owns, and the line it tells the session.
fn settle_one(env: &Env, f: &Path, owner: &str, reply: &Reply) -> Option<String> {
    let Reply { raw, text, .. } = *reply;
    review(env, f, text, "in session");
    let ask = env.ask(f);
    if ask.get("status") != "pending" {
        return None;
    }
    let full = oneline(raw);
    let opts = ask.get("options");
    let note = format!("in session: {text}");
    let pick = if opts.is_empty() {
        None
    } else {
        picked_option(opts, raw)
    };
    let rec = ask.get("recommend");
    let sessions = env.sessions(&ask).len();
    if let Some(pick) = pick {
        return answer_in_session(env, f, &ask, &pick, &note);
    }
    // Parked: only a picked option settles it; other talk in the session leaves it until its date.
    if ask.parked(env.now() as u64) {
        return None;
    }
    // Posted by the turn still running: the session has not come back with it, so the message is
    // about something else until it picks an option (2026-12-31, ask E2Sm4c, cancelled 2 seconds
    // after it was posted by a message about a widget).
    if reply.turn.is_some_and(|start| posted_since(&ask, start)) {
        return Some(unread(&ask));
    }
    if reply.yes
        && !opts.is_empty()
        && !rec.is_empty()
        && sessions == 1
        && named_options(opts, &full).is_empty()
    {
        // "yes" to a card that marks a recommendation takes it, unless other sessions share the ask
        // or the reply names two options; a cancel here left a drain the human approved waiting 12
        // hours (2026-11-18, ar-3091).
        return answer_in_session(
            env,
            f,
            &ask,
            rec,
            &format!("{note} (a yes: the recommendation)"),
        );
    }
    if opts.is_empty() && !not_an_answer(&full) {
        let said = format!(
            "in session: {}",
            if text.is_empty() { "(no text)" } else { text }
        );
        record(env, f, "human", &said, &[pair("answer_note", &note)]);
        return None;
    }
    if env.queue().waits(ask.get("id")) {
        return Some(stays(&ask, "a queue item waits on its answer"));
    }
    unsettled(env, f, &ask, owner, &full, text, sessions)
}

/// The ask was posted at or after `start` (epoch seconds).
fn posted_since(ask: &Ask, start: u64) -> bool {
    clock::epoch_of(ask.get("created")).is_some_and(|born| born >= start as i64)
}

/// The line for an ask the running turn posted, which a message sent meanwhile leaves pending.
fn unread(ask: &Ask) -> String {
    let (id, q) = (
        ask.get("id"),
        crate::store::text::cut(ask.get("question"), 120),
    );
    format!("agent-ask: ask {id} (\"{q}\") stays pending: the message just sent came while the turn that posted it was still running, so the human may not have seen it. If their words do answer it, relay them with: agent-ask answer --by human --quote '<their words>' {id} <answer>")
}

/// A reply that settles nothing in this pending ask: a shared ask lets only this session go, one
/// that names an option stays for the session to settle in chat, one whose options set a setting
/// stays for the human's click, and any other is cancelled. The line it tells the session.
fn unsettled(
    env: &Env,
    f: &Path,
    ask: &Ask,
    owner: &str,
    full: &str,
    text: &str,
    sessions: usize,
) -> Option<String> {
    let (id, opts) = (ask.get("id"), ask.get("options"));
    let q = crate::store::text::cut(ask.get("question"), 120);
    if sessions > 1 {
        // A shared blocker ask: other sessions still wait on it, so the reply only takes this one off.
        if let Err(e) = detach(env, f, owner) {
            eprintln!("agent-ask: detach {id}: {e}");
        }
        return Some(format!("agent-ask: this session no longer waits on blocker ask {id} (\"{q}\"); it stays pending for the other sessions on it. Answer the human's message in chat; post it again with the same --blocker only when a later step changes what you need."));
    }
    if let Some(pick) = Some(opts)
        .filter(|o| !o.is_empty())
        .and_then(|o| named_option(o, full))
    {
        // A mention is no pick, and no cancel either: the message is about the ask, so it stays for
        // the session to settle with the human in chat.
        return Some(format!("agent-ask: ask {id} (\"{q}\") stays pending: the message just sent names its option '{pick}' but does not pick it (a question, or the word inside a sentence about something else). Answer the human in chat; if they pick an option there, relay it with: agent-ask answer --by human --quote '<their words>' {id} <option>"));
    }
    // An option that sets a setting only the human applies: their click on agent-web answers it, so
    // talk in the session does not cancel it, after a shared ask detaches and a named
    // option is relayed (ar-8743).
    if let Some(l) = pending_set(ask) {
        return Some(l);
    }
    // A board row gated `#ask/<id>` waits on the answer: cancelled, fleet-dispatch posts it again,
    // and the human is asked twice (IpH0t7 re-posed as GV6R61 for hc-2489, 2026-12-31, ar-13070).
    // A board that cannot be read keeps it too, the side that loses no ask.
    match env.gated(id) {
        Some(true) => return Some(stays(ask, "an open board row is gated on its answer")),
        None => {
            return Some(stays(
                ask,
                "the board could not be read to tell whether a row waits on it",
            ))
        }
        Some(false) => {}
    }
    // What this prints is what settle-hook hands the session: without it the session keeps saying
    // "this is still ask X" and waits on the human (2026-11-17, ask qAlEej, hub %75).
    let reason = format!(
        "replied in session: {}",
        if text.is_empty() { "(no text)" } else { text }
    );
    env.closed("cancelled", id, &reason);
    let why = if opts.is_empty() {
        "is not an answer to it"
    } else {
        "names none of its options"
    };
    Some(format!("agent-ask: ask {id} (\"{q}\") was cancelled: the message just sent {why}, so nothing waits on it. Answer the human's message in chat and do not say the ask is still pending; post a new ask only when a later step changes the question, never the same one again. If your reply ends on a question for the human, file that question (the Stop hook's ask-filed step), not this one."))
}

/// The line for an ask a reply leaves pending because something waits on its answer (`why`): the
/// session answers the human in chat and records their answer in their own words, so it is never
/// posted again.
fn stays(ask: &Ask, why: &str) -> String {
    let (id, opts) = (ask.get("id"), ask.get("options"));
    let q = crate::store::text::cut(ask.get("question"), 120);
    let answer = if opts.is_empty() {
        "<their answer>".to_string()
    } else {
        format!("<one of: {}>", pipe_fields(opts).join(", "))
    };
    format!("agent-ask: ask {id} (\"{q}\") stays pending: {why}, so a reply in chat does not cancel it. Answer the human in chat; when they answer this question, record it in their own words: agent-ask answer --by human --quote '<their words>' {id} {answer}")
}

/// The human's pick in the session answers the ask, unless the option sets a `who: human` key the
/// session cannot apply: then the line that says so.
fn answer_in_session(env: &Env, f: &Path, ask: &Ask, pick: &str, note: &str) -> Option<String> {
    if let Some(l) = session_sets(ask, pick) {
        return Some(l);
    }
    record(env, f, "human", pick, &[pair("answer_note", note)]);
    None
}

/// `detach FILE SID`: the session no longer waits on the ask; when it was the asker, the next
/// session becomes it. The last session that asked to be reopened leaving clears a resume still set
/// to the reopen, which would otherwise read as an ask from before the reopen.
fn detach(env: &Env, file: &Path, sid: &str) -> io::Result<()> {
    let gone = [format!("claude_session: {sid}"), format!("reopen: {sid}")];
    let reopens = |t: &str| t.lines().any(|l| l.starts_with("reopen: "));
    locked(file, false, || {
        let before = std::fs::read_to_string(file)?;
        set::rewrite(file, |t| {
            let text = String::from_utf8_lossy(t);
            let mut lines: Vec<&str> = text.split('\n').collect();
            if lines.last() == Some(&"") {
                lines.pop();
            }
            let kept = lines.into_iter().filter(|l| !gone.iter().any(|g| g == l));
            kept.map(|l| format!("{l}\n"))
                .collect::<String>()
                .into_bytes()
        })?;
        let after = std::fs::read_to_string(file)?;
        let resume = Ask::parse(&after).get("resume").to_string();
        if reopens(&before) && !reopens(&after) && resume == env.ctx.s("REOPEN_RESUME") {
            set::write(file, &[pair("resume", "")])?;
        }
        Ok(())
    })?;
    env.changed();
    Ok(())
}

/// `return [--dry-run] (--refused | <id>...)`: an agent's answer to an ask only the human answers
/// (agent_refused) goes back to pending, for the human. The agent's answer is kept as
/// `agent_answer`, never as `recommend`, which the judge could take and so answer it again. The
/// answer, delivery and `resumed_at` fields go in the same rewrite, so the human's answer is
/// recorded, delivered and resumed as on any pending ask; a queue item held on the ask that has not
/// started is held again, one already running carries on. An ask whose delivery is still queued or
/// running is left until it is done. --refused takes every such ask (answers given before a refusal
/// existed, ar-5156); a named id must be one. Prints `<project> TAB <id> TAB <why>` per ask, and
/// --dry-run writes nothing.
pub fn give_back(env: &Env, args: &[String]) -> Out {
    const USAGE: &str = "usage: agent-ask return [--dry-run] (--refused | <id>...)";
    let (mut dry, mut all, mut ids) = (false, false, Vec::new());
    for a in args {
        match a.as_str() {
            "--dry-run" => dry = true,
            "--refused" => all = true,
            s if s.starts_with('-') => {
                eprintln!("{USAGE}");
                return (String::new(), EX_BAD_CALL);
            }
            s => ids.push(s),
        }
    }
    if !all && ids.is_empty() {
        eprintln!("{USAGE}");
        return (String::new(), EX_BAD_CALL);
    }
    let mut rc = 0;
    let mut todo: Vec<PathBuf> = Vec::new();
    if all {
        todo.extend(
            files(&env.root, Scope::All)
                .into_iter()
                .filter(|f| has_line(f, "answered_by: agent")),
        );
    }
    for id in ids {
        match env.find(id) {
            Some(f) => todo.push(f),
            None => {
                eprintln!("agent-ask: no ask '{id}'");
                rc = EX_MISSING;
            }
        }
    }
    let mut seen = HashSet::new();
    let mut out = String::new();
    for f in todo.iter().filter(|f| seen.insert(f.to_path_buf())) {
        match return_one(env, f, all, dry) {
            Ok(Some(row)) => out.push_str(&row),
            Ok(None) => {}
            Err(why) => {
                eprintln!("{why}");
                rc = EX_MISSING;
            }
        }
    }
    if !dry {
        env.changed();
    }
    (out, rc)
}

/// Whether the ask still holds an agent's answer that is not being delivered.
fn returnable(a: &Ask) -> bool {
    a.get("status") == "answered"
        && a.get("answered_by") == "agent"
        && !matches!(a.get("delivery"), "queued" | "delivering")
}

/// The fields `return` drops: the answer and its delivery, so the human's answer is recorded,
/// delivered and resumed as a fresh one, and its row wait, so no closed row answers it over them.
const RETURN_DROPS: [&str; 12] = [
    "answer",
    "answered_at",
    "answered_by",
    "resumed_at",
    "delivery",
    "delivery_at",
    "delivery_note",
    "delivery_answer",
    "delivery_wait",
    "delivery_wait_since",
    "waits_row",
    "waits_option",
];

/// One ask of `return`: its row, or None when `--refused` passes it by, or the error.
fn return_one(env: &Env, f: &Path, all: bool, dry: bool) -> Result<Option<String>, String> {
    let a = env.ask(f);
    let id = a.get("id");
    let quiet = |msg: String| if all { Ok(None) } else { Err(msg) };
    if a.get("status") != "answered" || a.get("answered_by") != "agent" {
        let (st, by) = (a.get("status"), a.get("answered_by"));
        return quiet(format!(
            "agent-ask: {id} is not an agent's answer ({st}, by {by})"
        ));
    }
    let Some(why) = agent_refused(env, &a, f, a.get("answer")) else {
        return quiet(format!(
            "agent-ask: {id} takes an agent's answer, so it stays answered"
        ));
    };
    if !returnable(&a) {
        return Err(format!(
            "agent-ask: {id}'s answer is still being delivered; return it once that is done"
        ));
    }
    let row = format!("{}\t{id}\t{why}\n", a.get("project"));
    if dry {
        return Ok(Some(row));
    }
    // One rename: the rewrite takes both the fields and the drops, so no reader sees a pending ask
    // that still has its answer.
    let done = locked(f, false, || {
        let now = Ask::parse(&std::fs::read_to_string(f)?);
        if !returnable(&now) {
            return Ok(false);
        }
        let pairs = [
            pair("status", "pending"),
            pair("agent_answer", now.get("answer")),
            pair("agent_answered_at", now.get("answered_at")),
            pair("returned_at", &env.now_iso()),
        ];
        let drop: Vec<String> = RETURN_DROPS.iter().map(|k| k.to_string()).collect();
        set::write_dropping(f, &pairs, &drop).map(|()| true)
    });
    match done {
        Ok(true) => Ok(Some(row)),
        _ => Err(format!(
            "agent-ask: {id} changed while it was returned; left as it is"
        )),
    }
}

/// `drop <id> [reason...]`: close the ask as cancelled, stamped with who dropped it, ending the
/// hold of a routed one. The stored status stays `cancelled`, which every reader and board keys on.
pub fn drop(env: &Env, args: &[String]) -> state::Said {
    let id = args.first().map_or("", String::as_str);
    let by = agent_core::caller::stamp();
    unroute::close(
        env,
        "cancelled",
        (id, &by),
        args.get(1..).unwrap_or_default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `msg`, typed between turns, does to the ask in `f`: the line it prints and the status left.
    fn settle_msg(root: &Path, queue: &str, notes: &str, f: &Path, msg: &str) -> (String, String) {
        let vars = [
            ("AGENT_ASK_QUEUE_CMD", queue),
            ("AGENT_ASK_NOTES_CMD", notes),
        ];
        let env = Env::for_test(root.join("asks"), &vars);
        let reply = Reply {
            raw: msg,
            text: msg,
            yes: false,
            turn: None,
        };
        let line = settle_one(&env, f, "sid-1", &reply).unwrap_or_default();
        (line, env.ask(f).get("status").to_string())
    }

    /// ar-13070: the human's reply cancelled IpH0t7 while board row hc-2489 was gated on it, so
    /// fleet-dispatch posted it again as GV6R61 and the human was asked twice.
    #[test]
    fn a_reply_leaves_an_ask_a_board_row_waits_on_pending_and_says_to_record_the_answer() {
        use fleet_base::test_util::{logging_stub, write, Scratch};
        let s = Scratch::new("settle-gated");
        let queue = logging_stub(&s.0.join("q"), 0, "");
        let ask = |id: &str| {
            let f = s.0.join(format!("asks/demo/{id}.md"));
            write(&f, &format!("id: {id}\nproject: demo\nstatus: pending\nclaude_session: sid-1\nquestion: may an agent make the cluster refuse pods with no request?\noptions: start|leave\nrecommend: start\nanswer:\n"));
            f
        };
        let msg = "yes turn on stquear yes.. 7446 worei sme ? are thsoe helfpul or shodul we dorp it? will go ovef yoru rec?";
        let settle = |notes: &str, f: &Path| settle_msg(&s.0, &queue, notes, f, msg);
        let feed = r#"{"rows":[{"id":"hc-2489","state":"open","tags":["ask/iph0t7"]},{"id":"hc-1","state":"done","tags":["ask/d1"]}]}"#;
        let board = logging_stub(&s.0.join("n"), 0, feed);
        let (line, status) = settle(&board, &ask("IpH0t7"));
        assert_eq!(status, "pending");
        assert!(
            line.contains("stays pending: an open board row is gated on its answer"),
            "{line}"
        );
        assert!(
            line.contains(
                "agent-ask answer --by human --quote '<their words>' IpH0t7 <one of: start, leave>"
            ),
            "{line}"
        );
        // A board that cannot be read keeps it too, the side that loses no ask.
        let (line, status) = settle(&logging_stub(&s.0.join("bad"), 1, ""), &ask("U1"));
        assert_eq!(status, "pending");
        assert!(
            line.contains("stays pending: the board could not be read"),
            "{line}"
        );
        // A free-text ask given a question, which records no answer, stays as well.
        let f = s.0.join("asks/demo/Q1.md");
        write(&f, "id: Q1\nproject: demo\nstatus: pending\nclaude_session: sid-1\nquestion: which pool?\nanswer:\n");
        let board_q = logging_stub(
            &s.0.join("nq"),
            0,
            r#"{"rows":[{"id":"hc-3","state":"open","tags":["ask/q1"]}]}"#,
        );
        let (line, status) = settle(&board_q, &f);
        assert_eq!(status, "pending");
        assert!(line.contains("Q1 <their answer>"), "{line}");
        // NEGATIVE CONTROL: no open row waits on it (a done row's leftover tag gates nothing), so the
        // reply cancels as before.
        for id in ["F2", "D1"] {
            let (line, status) = settle(&board, &ask(id));
            assert_eq!(status, "cancelled", "{id}");
            assert!(line.contains("was cancelled"), "{line}");
        }
    }

    #[test]
    fn an_ask_returns_only_while_its_agent_answer_is_not_being_delivered() {
        assert!(returnable(&Ask::parse(
            "status: answered\nanswered_by: agent\n"
        )));
        assert!(!returnable(&Ask::parse(
            "status: answered\nanswered_by: agent\ndelivery: queued\n"
        )));
        assert!(!returnable(&Ask::parse(
            "status: answered\nanswered_by: human\n"
        )));
    }

    #[test]
    fn a_message_says_nothing_to_an_ask_that_is_closed_or_parked() {
        let s = fleet_base::test_util::Scratch::new("settle-one");
        let env = Env::for_test(s.0.join("asks"), &[]);
        let f = s.0.join("asks/demo/A1.md");
        let said = |body: &str| {
            fleet_base::test_util::write(&f, &format!("id: A1\nproject: demo\n{body}"));
            let reply = Reply {
                raw: "the widget is off",
                text: "the widget is off",
                yes: false,
                turn: None,
            };
            let line = settle_one(&env, &f, "s1234567", &reply);
            (line, env.ask(&f).get("status").to_string())
        };
        assert_eq!(
            said("status: cancelled\nquestion: q?\n"),
            (None, "cancelled".into())
        );
        assert_eq!(
            said("status: pending\nquestion: q?\nparked_until: 2999-01-01T00:00:00Z\n"),
            (None, "pending".into())
        );
    }

    #[test]
    fn return_refuses_a_flag_it_does_not_know() {
        let s = fleet_base::test_util::Scratch::new("give-back");
        let env = Env::for_test(s.0.join("asks"), &[]);
        let go = |w: &str| give_back(&env, &[w.to_string()]).1;
        assert_eq!(go("--all"), EX_BAD_CALL);
        assert_ne!(go("gone"), EX_BAD_CALL);
    }
}
