//! Taking an answer in: the answer itself (who may give it, the delivery claim, the beside answer
//! next to the judge's), the audit's answer, the human's review of a judge answer, the release of a
//! routed ask by its hold, and the setting an ask's option applies. The `answer` verb's guards and
//! the relay are relay.rs's; `settle-session` and `return` are settle.rs's.

use super::due;
use super::floor;
use super::reply::picked_option;
use super::route;
use super::state::{self, Said};
use super::sys::{self, Env};
use super::{err, Say, EX_BAD_CALL, EX_MISSING, EX_REFUSED};
use crate::store::set::{pair, Pair};
use crate::store::text::oneline;
use agent_core::asks::{named_options, pipe_fields, Ask};
use fleet_base::ere::Ere;
use std::path::Path;

/// Who may answer an ask, as `--by` names them.
pub const BY: &[&str] = &["human", "judge", "shepherd", "agent"];

pub const BAD_BY: &str = "agent-ask: --by is human, judge, shepherd or agent";

const USAGE: &str =
    "usage: agent-ask answer [--by human|judge|shepherd|agent] [--quote words] <id> <answer...>";

/// The one option of `options` the text names, when it names exactly one (`named_option`).
pub(crate) fn named_option(options: &str, text: &str) -> Option<String> {
    match named_options(options, text).as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    }
}

/// The `KEY=VALUE` the ask's `set` carries for option `opt`, empty when it sets nothing
/// (`ask_set_of`: the entry at the option's place in `options`).
pub(crate) fn set_of(ask: &Ask, opt: &str) -> String {
    let sets = pipe_fields(ask.get("set"));
    pipe_fields(ask.get("options"))
        .iter()
        .position(|o| *o == opt)
        .and_then(|i| sets.get(i))
        .map_or(String::new(), |s| s.to_string())
}

/// A `KEY=VALUE` as its key and value; with no `=`, both are the whole word, as the bash read it.
pub(crate) fn key_value(kv: &str) -> (&str, &str) {
    kv.split_once('=').unwrap_or((kv, kv))
}

/// When the option the human picked in chat, or a session relays, sets a `who: human` key: the
/// line that tells the session it cannot apply it (the settings-who-human rule), so the ask stays
/// pending for their pick on agent-web or their own `settings set` and is not closed as answered
/// with nothing applied.
pub(crate) fn session_sets(ask: &Ask, opt: &str) -> Option<String> {
    let kv = set_of(ask, opt);
    if kv.is_empty() {
        return None;
    }
    let (k, v) = key_value(&kv);
    Some(format!(
        "agent-ask: ask {} stays pending: its option {opt} sets {k} to {v}, which only the human applies. Tell them to pick {opt} on agent-web, or run 'settings set {k} {v}' in their terminal.",
        ask.get("id")
    ))
}

/// The line for a chat message that picks no option of an ask whose options set a setting: the
/// ask waits for the human's click on agent-web, so talk in the session does not cancel it. None
/// when no option sets anything (ar-8743).
pub(crate) fn pending_set(ask: &Ask) -> Option<String> {
    if pipe_fields(ask.get("set")).iter().all(|s| s.is_empty()) {
        return None;
    }
    let (id, q) = (
        ask.get("id"),
        crate::store::text::cut(ask.get("question"), 120),
    );
    Some(format!(
        "agent-ask: ask {id} (\"{q}\") stays pending: some of its options set a setting only the human applies, and the message just sent picks none. Answer the human in chat; the ask waits for their pick on agent-web."
    ))
}

/// Why only the human may answer this ask, worded to follow "needs the human (", or None when an
/// agent may: an approval, an ask the judge marked human-only or sent to the human (`judge: human`,
/// unless its rule is `grounded`: answerable, with no option to take), one that goes against what the
/// human decided before, and one at the human floor (the judge's own reach). An agent answers the rest: an ask the judge would answer itself, or one
/// not judged yet or whose call failed. The one list of who may not answer: `answer` refuses by it
/// and `return` reopens by it. Why (ar-5156): MVGdCe, a look approval the judge sent to the human,
/// was answered "merge" by an agent; the asking session rightly refused it, and fleet-sessions read
/// it as STALLED, its only ask answered.
pub(crate) fn agent_refused(env: &Env, ask: &Ask, file: &Path, answer: &str) -> Option<String> {
    if let Some(why) = judges_word(ask) {
        return Some(why);
    }
    let text = format!("{} {}", ask.get("question"), ask.get("options"));
    floor::human_floor(env, &text, Some(file), Some(answer))
        .or_else(|| floor::sets_words_of(file))
        .map(|why| format!("it {why}"))
}

/// What the ask itself and the judge's verdict say against an agent's answer: an approval, an ask
/// the judge marked human-only, one it sent to the human, or one that goes against what the human
/// decided before: the judge may take its recommendation, where it is listed to reverse
/// (`list::past_rulings`), and an agent's answer would be listed nowhere.
fn judges_word(ask: &Ask) -> Option<String> {
    if ask.get("kind") == "approval" {
        return Some("it is an approval".into());
    }
    // gate: aa-human-only
    if ask.get("judge_human_only") == "true" {
        return Some("the judge marked it human-only".into());
    }
    // A verdict held only for the answer it would give (judge_held_answer) leaves other answers to
    // the human floor.
    if ask.get("judge") == "human"
        && ask.get("judge_rule") != "grounded"
        && ask.get("judge_held_answer").is_empty()
    {
        let why = ask.get("judge_reason");
        return Some(if why.is_empty() {
            "the judge sent it to the human".into()
        } else {
            format!(
                "the judge sent it to the human: {}",
                why.strip_suffix('.').unwrap_or(why)
            )
        });
    }
    super::list::against_past(ask).then(|| "it goes against what the human decided before".into())
}

/// Record `by`'s answer with `extra` fields in one locked rewrite (state.rs); whether it took. A
/// store error is said on stderr.
pub(crate) fn record(env: &Env, file: &Path, by: &str, answer: &str, extra: &[Pair]) -> bool {
    record_to(env, file, by, answer, extra, &mut err)
}

/// `record`, with a store error said through `say`.
fn record_to(env: &Env, file: &Path, by: &str, answer: &str, extra: &[Pair], say: Say) -> bool {
    match state::record_answer(&env.root, file, by, answer, extra, env.now()) {
        Ok(took) => took,
        Err(e) => {
            say(format!("agent-ask: store: record-answer: {e}"));
            false
        }
    }
}

/// Why an agent may not answer this ask, said whole, with the exit it gives, or None when it may:
/// only a pending ask, and only one `agent_refused` lets through. A refusal exits EX_REFUSED, so a
/// caller can tell it from an ask that is no longer pending (EX_MISSING): a refusal is final for an
/// agent (ar-10142).
fn agent_may_not(env: &Env, ask: &Ask, f: &Path, id: &str, said: &str) -> Option<(i32, String)> {
    let st = ask.get("status");
    if st != "pending" {
        return Some((
            EX_MISSING,
            format!("agent-ask: {id} is {st}; an agent answer does not replace one"),
        ));
    }
    let mine = agent_refused(env, ask, f, said)?;
    let hint = if ask.get("options").is_empty() {
        format!("if what it asks for is done already, agent-ask check {id} '<command that exits 0 once it is>' answers it on that proof")
    } else {
        format!("agent-ask recommend {id} <option> sets your pick")
    };
    Some((
        EX_REFUSED,
        format!("agent-ask: {id} needs the human ({mine}); it stays pending for them ({hint})"),
    ))
}

/// Queue a human answer beside the judge's or a hold's. One while the judge's own delivery still
/// waits sends that one first: it is the one that resumes the session, and a beside answer resumes
/// nothing. True when the judge's delivery still waits after the try, on an unseen session
/// (`defer_delivery`): this answer queued over it would turn it beside and its resume would never run,
/// so it is refused, said on stderr, before the review records it. It goes, or fails past its cap,
/// and then this one can.
fn beside_blocked(env: &Env, f: &Path, id: &str, say: Say) -> bool {
    if env.ask(f).get("delivery") != "queued" {
        return false;
    }
    // A delivery still queued goes out now, before the beside answer queues the next; quietly, as the
    // bash's muted deliver_now ran it: the refusal below is the one line said.
    super::deliver::deliver_one(env, f);
    let waiting = env.ask(f);
    if waiting.get("delivery") != "queued" {
        return false;
    }
    say(format!(
        "agent-ask: {id}: the earlier answer still waits to be delivered ({}); answer again once it went",
        waiting.get("delivery_wait")
    ));
    true
}

/// `human_answer` is the lasting copy: delivery clears `delivery_answer`, and `judge_override` holds
/// only the first option they named, so a later or free-text answer had nowhere to stay (ar-10766).
fn queue_beside(env: &Env, f: &Path, said: &str) {
    let now = env.now_iso();
    sys::fm_set(
        f,
        &[
            ("delivery", "queued"),
            ("delivery_at", &now),
            ("delivery_answer", said),
            ("human_answer", said),
        ],
    );
    env.changed();
}

/// Answer ask `id` as `by` with `words`: the exit the verb gives. The answer is
/// recorded now and delivered in the background, so a board returns at once. A human answer is the
/// review of any judge answer, and one given after the judge's or a hold's stands beside it: that
/// one stays what judge-eval and the precedents read, so the override is what counts. `quiet` drops
/// what it says (the due pass answering as the judge).
pub fn answer(env: &Env, by: &str, id: &str, words: &[String], quiet: bool) -> i32 {
    answer_to(env, by, id, words, &mut |m| {
        if !quiet {
            err(m)
        }
    })
}

/// `answer`, each line said through `say` (hub-core's board shows them).
pub(crate) fn answer_to(env: &Env, by: &str, id: &str, words: &[String], say: Say) -> i32 {
    if !BY.contains(&by) {
        say(BAD_BY.into());
        return EX_BAD_CALL;
    }
    let said = oneline(&words.join(" "));
    if id.is_empty() || said.is_empty() {
        say(USAGE.into());
        return EX_BAD_CALL;
    }
    let Some(f) = env.find(id) else {
        say(format!("agent-ask: no ask '{id}'"));
        return EX_MISSING;
    };
    let ask = env.ask(&f);
    let of = ask.get("audit_of");
    if !of.is_empty() {
        return audit(env, &f, of, &said, by, say);
    }
    if by == "agent" {
        if let Some((rc, why)) = agent_may_not(env, &ask, &f, id, &said) {
            say(why);
            return rc;
        }
    }
    let mut beside = false;
    if by == "human" {
        beside = matches!(env.ask(&f).get("answered_by"), "judge" | "hold");
        if beside && beside_blocked(env, &f, id, say) {
            return EX_MISSING;
        }
        review(env, &f, &said, "from a board");
    }
    let mut claim = vec![
        pair("delivery", "queued"),
        pair("delivery_at", &env.now_iso()),
    ];
    // A new answer starts its own wait clock, not the one an earlier answer's deferral began.
    if !env.ask(&f).get("delivery_wait_since").is_empty() {
        claim.extend([pair("delivery_wait", ""), pair("delivery_wait_since", "")]);
    }
    if beside {
        queue_beside(env, &f, &said);
    } else if !record_to(env, &f, by, &said, &claim, say) {
        return EX_MISSING;
    }
    state::delivery_changed(&env.root);
    // No page: only the human answers, so "ask answered" told them what they just did.
    say(format!("answered {id}: {said}"));
    0
}

/// The audit's answer is the review of the live answer it audits, and nothing else: no session,
/// board row or resume of its own. The judge's option records `kept`; another records the override
/// (the demote check runs) and goes to the asker as the human's answer beside the judge's. Only the
/// human reviews, and an answer naming no option scores nothing.
fn audit(env: &Env, file: &Path, of: &str, said: &str, by: &str, say: Say) -> i32 {
    if !record_to(env, file, by, said, &[], say) {
        return EX_MISSING;
    }
    say(format!("answered {}: {said}", env.ask(file).get("id")));
    if by != "human" {
        return 0;
    }
    let Some(g) = env.find(of) else {
        say(format!(
            "agent-ask: ask {of}, which this audits, is gone; nothing reviewed"
        ));
        return 0;
    };
    let audited = env.ask(&g);
    let before = audited.get("judge_override").to_string();
    if named_option(audited.get("options"), said).is_none() {
        say(format!("agent-ask: '{said}' names no option of ask {of}, so the audit reviewed nothing; answer it with one of them"));
    }
    review(env, &g, said, "audit");
    let after = env.ask(&g).get("judge_override").to_string();
    if after == before || after == "kept" || after == "none" {
        return 0;
    }
    answer_to(env, "human", of, &[after], say)
}

/// A human message read as the review of what the judge answered, or is waiting to assume, on this
/// ask; `place` is "in session", "from a board" or "audit". Picking one other option (a mention is
/// no pick) records `judge_override`, the label judge-eval scores, and runs the demote check.
/// Picking the judge's own records `kept`, the only review judge-eval scores as agreement. On a
/// pending ask a message naming no option changes nothing: the answer stays armed until the human
/// answers that ask. After an answer at post, the first message in the session naming no option
/// closes the review with `none`, which is silence, not agreement, so later ones about other things
/// cannot read as an override; after an assumed answer the human may not have seen the question
/// yet, so a later pick still counts, as does a board answer on any judge answer.
pub(crate) fn review(env: &Env, file: &Path, text: &str, place: &str) {
    let ask = env.ask(file);
    let (said, pending) = if ask.get("answered_by") == "judge" {
        match ask.get("judge_override") {
            "" => {}
            "none" if place != "in session" || !ask.get("assume_at").is_empty() => {}
            _ => return,
        }
        (ask.get("answer"), false)
    } else if ask.get("status") == "pending" && !ask.get("assume_answer").is_empty() {
        (ask.get("assume_answer"), true)
    } else {
        return;
    };
    let note = format!("{place}: {text}");
    match picked_option(ask.get("options"), text) {
        Some(pick) => {
            let other = pick.to_lowercase() != said.to_lowercase();
            let label = if other { pick.as_str() } else { "kept" };
            let now = env.now_iso();
            sys::fm_set(
                file,
                &[
                    ("judge_override", label),
                    ("judge_override_note", &note),
                    ("judge_override_at", &now),
                ],
            );
            // Newer than any answer they gave before it; kept leaves the judge's standing. On a
            // pending ask their full words become the ask's own answer, so no copy is made.
            if !pending {
                let over = if other { pick.as_str() } else { "" };
                sys::fm_set(file, &[("human_answer", over)]);
            }
            env.changed();
            // A standing order's answer is the human's own rule, not a judge cell: nothing to demote.
            if other && ask.get("standing_order").is_empty() {
                due::demote_check(env, file);
            }
        }
        None if !pending && place == "in session" => {
            sys::fm_set(file, &[("judge_override", "none")]);
        }
        None => {}
    }
}

/// What closed the ask: its routed sheet row, or the board row it waits on ticked done, as
/// `(answer, by, note, said)`; an error when it waits on no row, was cancelled after it was
/// routed, the routed row still stands, or the waited row is not found done (a drop is no proof).
fn release_proof(
    ask: &Ask,
    id: &str,
    notes: &Path,
) -> Result<(String, String, String, String), (i32, String)> {
    use agent_core::sheet_rows::{ask_row_open, board_row_done};
    if let Some((row, opt)) = ask.row_wait() {
        if !board_row_done(notes, row) {
            return Err((EX_MISSING, format!("agent-ask: row {row} is not found ticked done (open, dropped, or unread); closing it done answers {id} {opt}")));
        }
        return Ok((
            opt.to_string(),
            format!("row {row}"),
            format!("row {row} is closed, so {opt} goes ahead"),
            format!("row {row} closed"),
        ));
    }
    let row = ask.get("routed_row");
    if row.is_empty() {
        return Err((
            EX_MISSING,
            format!("agent-ask: {id} was not routed to a sheet row and waits on no board row"),
        ));
    }
    if !ask.get("routed_cancelled").is_empty() {
        return Err((EX_MISSING, format!("agent-ask: {id} was cancelled after it was routed, so the close of its row answers nothing")));
    }
    if route::on_sheets_at(notes, row, ask_row_open) {
        return Err((EX_MISSING, format!("agent-ask: the sheet row of ask {row} is still open (or the sheets could not be read); closing it answers {id}")));
    }
    Ok((
        "done".to_string(),
        format!("sheet row of ask {row}"),
        "its sheet row is closed: the action is done".to_string(),
        format!("sheet row of ask {row} closed"),
    ))
}

/// The row an ask waits on is closed: the ask is answered and delivered as any answer is, once. A
/// routed ask (`routed_row:`, the human did the action it stood for) is answered `done`; a pending
/// ask whose option waits on a board row (`waits_row:`) is answered that option (`waits_option:`).
/// `settle_released` calls it once the row is closed. Refused unless the row is closed, and for an
/// ask cancelled after it was routed.
pub fn released(env: &Env, id: &str) -> Said {
    released_at(env, id, &agent_core::sheet_rows::notes_dir())
}

/// `released`, reading the sheets under `notes`.
pub(super) fn released_at(env: &Env, id: &str, notes: &Path) -> Said {
    if id.is_empty() {
        return Err((EX_BAD_CALL, "usage: agent-ask released <id>".into()));
    }
    let f = env
        .find(id)
        .ok_or((EX_MISSING, format!("agent-ask: no ask '{id}'")))?;
    let ask = env.ask(&f);
    let (answer, by, note, said) = release_proof(&ask, id, notes)?;
    let extra = [
        pair("answer_note", &note),
        pair("delivery", "queued"),
        pair("delivery_at", &env.now_iso()),
    ];
    if !record(env, &f, "hold", &answer, &extra) {
        let st = env.ask(&f).get("status").to_string();
        return Err((
            EX_MISSING,
            format!("agent-ask: {id} is {st}, not an ask waiting on its {by}"),
        ));
    }
    state::delivery_changed(&env.root);
    Ok(format!("answered {id}: {answer} ({said})"))
}

/// Whether this process runs on agent-web's audited route: AGENT_AUDITED names its parent, which
/// set it to itself when it started agent-ask (hub-core `audit::AUDITED_ENV`).
fn audited() -> bool {
    std::env::var("AGENT_AUDITED")
        .is_ok_and(|v| v == std::os::unix::process::parent_id().to_string())
}

/// The human's own answer (agent-web, a board, their terminal) to an ask that carries `set:` applies
/// the setting of the option it names before the answer is recorded, so a refused set leaves the
/// ask pending and says why. From a board (`board`, hub-core in agent-web's own process) settings
/// runs as agent-web, AGENT_AUDITED naming it, and what settings said is kept for the refusal; on
/// agent-web's audited route to the command the same, with this process passed on as its parent;
/// else as hand. Only a pending ask applies one: a second click or a stale page on an ask already
/// answered or closed is refused. Ok when it set or had nothing to set.
pub(crate) fn setting(env: &Env, id: &str, words: &[String], board: bool) -> Result<(), String> {
    let Some(f) = env.find(id) else { return Ok(()) };
    let ask = env.ask(&f);
    if ask.get("set").is_empty() {
        return Ok(());
    }
    let Some(opt) = named_option(ask.get("options"), &oneline(&words.join(" "))) else {
        return Ok(());
    };
    let kv = set_of(&ask, &opt);
    if kv.is_empty() {
        return Ok(());
    }
    let (k, v) = key_value(&kv);
    let st = ask.get("status");
    if st != "pending" {
        return Err(format!("agent-ask: {id} is {st} already, so its option {opt} does not set {k} now; run 'settings set {k} {v}' to change it"));
    }
    let mut run = std::process::Command::new(env.ctx.s("AGENT_ASK_SETTINGS_CMD"));
    run.args(["set", k, v, "--ask", ask.get("id")]);
    if board || audited() {
        run.env("AGENT_AUDITED", std::process::id().to_string());
    }
    let refused = format!("agent-ask: {id} is still pending: its option {opt} sets {k} to {v}, and settings refused that");
    if board {
        // A server has no terminal: what settings said goes back with the refusal.
        return match fleet_base::output(run.stdin(std::process::Stdio::null())) {
            Ok(o) if o.status.success() => Ok(()),
            Ok(o) => {
                let said = format!(
                    "{}{}",
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                );
                Err(format!("{}\n{refused}", said.trim_end())
                    .trim_start()
                    .to_string())
            }
            Err(e) => Err(format!("{refused} (it did not start: {e})")),
        };
    }
    // As the bash ran it: stdin inherited and stdout on stderr live, so a prompt or a slow change
    // shows as it happens.
    if fleet_base::succeeds(run.stdout(std::io::stderr())) {
        return Ok(());
    }
    Err(format!("{refused} (above)"))
}

/// Whether the human's answer is approve: the word alone, bar case, closing punctuation and the
/// prefix of an answer typed in a session.
pub(crate) fn approve_said(said: &str) -> bool {
    let said = said.strip_prefix("in session: ").unwrap_or(said);
    Ere::new(r"^[[:space:]]*approved?[[:space:][:punct:]]*$").is_match(&said.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(body: &str) -> Ask {
        Ask::parse(body)
    }

    #[test]
    fn an_option_sets_the_entry_at_its_place() {
        let a = ask("id: x\noptions: on|off|later\nset: S=1|S=0|\n");
        assert_eq!(set_of(&a, "off"), "S=0");
        assert_eq!(set_of(&a, "later"), "");
        assert_eq!(set_of(&a, "nope"), "");
        assert_eq!(key_value("K=a=b"), ("K", "a=b"));
        let line = session_sets(&a, "on").unwrap();
        assert!(line.starts_with("agent-ask: ask x stays pending: its option on sets S to 1,"));
        assert!(session_sets(&a, "later").is_none());
    }

    #[test]
    fn an_ask_whose_options_set_something_stays_pending_on_a_message_that_picks_none() {
        let a = ask("id: x\nquestion: stop it?\noptions: on|off\nset: S=1|\n");
        let line = pending_set(&a).unwrap();
        assert!(line.starts_with("agent-ask: ask x (\"stop it?\") stays pending:"));
        assert!(pending_set(&ask("id: x\noptions: on|off\n")).is_none());
        assert!(pending_set(&ask("id: x\noptions: on|off\nset: |\n")).is_none());
    }

    #[test]
    fn the_judges_word_refuses_an_agent_answer() {
        assert_eq!(
            judges_word(&ask("kind: approval\n")).unwrap(),
            "it is an approval"
        );
        assert_eq!(
            judges_word(&ask("judge_human_only: true\n")).unwrap(),
            "the judge marked it human-only"
        );
        assert_eq!(
            judges_word(&ask("judge: human\njudge_reason: money.\n")).unwrap(),
            "the judge sent it to the human: money"
        );
        assert_eq!(
            judges_word(&ask("judge: human\n")).unwrap(),
            "the judge sent it to the human"
        );
        let leans = "judge: take-recommend\njudge_met: ";
        assert_eq!(
            judges_word(&ask(&format!("{leans}against-precedent reversible\n"))).unwrap(),
            "it goes against what the human decided before"
        );
        assert!(judges_word(&ask(&format!("{leans}reversible grounded\n"))).is_none());
    }

    #[test]
    fn a_text_names_one_option_or_none() {
        assert_eq!(named_option("keep|drop", "drop"), Some("drop".into()));
        assert_eq!(named_option("keep|drop", "keep or drop"), None);
        assert_eq!(crate::store::text::cut("abcdef", 3), "abc");
    }

    use fleet_base::test_util::{calls::Script, write, Scratch};

    /// Ask `id` in `s`'s demo project with the lines of `body`; its file.
    fn store(s: &Scratch, id: &str, body: &str) -> std::path::PathBuf {
        let f = s.0.join(format!("asks/demo/{id}.md"));
        write(&f, &format!("id: {id}\nproject: demo\n{body}"));
        f
    }

    fn env(s: &Scratch) -> Env {
        Env::for_test(
            s.0.join("asks"),
            &[
                ("AGENT_ASK_QUEUE_CMD", "aq"),
                ("AGENT_ASK_SETTINGS_CMD", "sets"),
            ],
        )
    }

    fn get(f: &Path, key: &str) -> String {
        Ask::read(f).unwrap().get(key).to_string()
    }

    #[test]
    fn an_answer_is_recorded_once_it_names_a_known_hand_and_an_ask_that_exists() {
        let s = Scratch::new("answer-to");
        let f = store(&s, "A1", "status: pending\nquestion: go on?\n");
        let env = env(&s);
        let mut said = Vec::new();
        let mut go = |by: &str, id: &str, w: &str| {
            answer_to(&env, by, id, &[w.to_string()], &mut |l| said.push(l))
        };
        assert_eq!(go("stranger", "A1", "yes"), EX_BAD_CALL);
        assert_eq!(go("human", "A1", " "), EX_BAD_CALL);
        assert_eq!(go("human", "gone", "yes"), EX_MISSING);
        assert_eq!(get(&f, "status"), "pending");
        assert_eq!(go("human", "A1", "yes please"), 0);
        assert_eq!(said.last().unwrap(), "answered A1: yes please");
        assert_eq!(get(&f, "answer"), "yes please");
        assert_eq!(get(&f, "answered_by"), "human");
        assert_eq!(get(&f, "delivery"), "queued");
    }

    #[test]
    fn an_agent_answers_a_plain_question_and_never_an_approval() {
        let s = Scratch::new("answer-agent");
        let plain = store(&s, "Q1", "status: pending\nquestion: which name?\n");
        let held = store(
            &s,
            "P1",
            "status: pending\nkind: approval\nquestion: ship?\n",
        );
        let env = env(&s);
        let sh = Script::new();
        sh.ok("aq human-work Q1", "");
        assert_eq!(agent_refused(&env, &env.ask(&plain), &plain, "b"), None);
        let go = |id: &str| answer_to(&env, "agent", id, &["b".to_string()], &mut |_| {});
        assert_eq!(go("P1"), EX_REFUSED);
        assert_eq!(get(&held, "status"), "pending");
        assert_eq!(go("Q1"), 0);
        assert_eq!(get(&plain, "answered_by"), "agent");
    }

    #[test]
    fn only_a_session_message_after_a_judged_answer_closes_its_review_as_silence() {
        let s = Scratch::new("review-none");
        let judged = "status: answered\nanswered_by: judge\nanswer: go\noptions: go|hold\n";
        let env = env(&s);
        let after = |id: &str, body: &str, place: &str| {
            let f = store(&s, id, body);
            review(&env, &f, "ok thanks", place);
            get(&f, "judge_override")
        };
        assert_eq!(after("R1", judged, "in session"), "none");
        assert_eq!(after("R2", judged, "from a board"), "");
        let armed = "status: pending\nassume_answer: go\noptions: go|hold\n";
        assert_eq!(after("R3", armed, "in session"), "");
    }

    #[test]
    fn an_option_that_sets_something_applies_it_or_says_why_the_ask_stays() {
        let s = Scratch::new("setting");
        let body = |status: &str| format!("status: {status}\noptions: on|off\nset: K=1|\n");
        store(&s, "S1", &body("pending"));
        store(&s, "S2", &body("answered"));
        let env = env(&s);
        let on = vec!["on".to_string()];
        let sh = Script::new();
        sh.on("sets set K 1 --ask S1", 1, "", "K is locked");
        let why = setting(&env, "S1", &on, true).unwrap_err();
        assert!(why.starts_with("K is locked"), "{why}");
        assert!(why.contains("S1 is still pending"), "{why}");
        // A stale page on an answered ask sets nothing, and neither does an option with no entry.
        let why = setting(&env, "S2", &on, true).unwrap_err();
        assert!(why.contains("does not set K now"), "{why}");
        assert_eq!(setting(&env, "S1", &["off".to_string()], true), Ok(()));
        assert_eq!(sh.count("sets"), 1);
    }
}
