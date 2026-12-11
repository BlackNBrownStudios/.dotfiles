//! Taking an answer in: the answer itself (who may give it, the delivery claim, the beside answer
//! next to the judge's), the audit's answer, the human's review of a judge answer, the release of a
//! routed ask by its hold, and the setting an ask's option applies. The `answer` verb's guards and
//! the relay are relay.rs's; `settle-session` and `return` are settle.rs's.

use super::due;
use super::reply::{oneline, picked_option};
use super::route;
use super::set::{pair, Pair};
use super::state::{self, Said};
use super::sys::{self, Env};
use super::{EX_BAD_CALL, EX_MISSING};
use agent_core::asks::{named_options, pipe_fields, Ask};
use std::path::Path;

/// Who may answer an ask, as `--by` names them.
pub const BY: &[&str] = &["human", "judge", "shepherd", "agent"];

pub const BAD_BY: &str = "agent-ask: --by is human, judge, shepherd or agent";

const USAGE: &str =
    "usage: agent-ask answer [--by human|judge|shepherd|agent] [--quote words] <id> <answer...>";

/// The first `n` characters of `s` (`cut -c1-n`).
pub(crate) fn first(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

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
    let (id, q) = (ask.get("id"), first(ask.get("question"), 120));
    Some(format!(
        "agent-ask: ask {id} (\"{q}\") stays pending: some of its options set a setting only the human applies, and the message just sent picks none. Answer the human in chat; the ask waits for their pick on agent-web."
    ))
}

/// Why only the human may answer this ask, worded to follow "needs the human (", or None when an
/// agent may: an approval, an ask the judge marked human-only or sent to the human (`judge: human`,
/// unless its rule is `grounded`: answerable, with no option to take), and one at the human floor
/// (the judge's own reach). An agent answers the rest: an ask the judge would answer itself, or one
/// not judged yet or whose call failed. The one list of who may not answer: `answer` refuses by it
/// and `return` reopens by it. Why (ar-5156): MVGdCe, a look approval the judge sent to the human,
/// was answered "merge" by an agent; the asking session rightly refused it, and fleet-sessions read
/// it as STALLED, its only ask answered. Err when the human floor could not be read: `answer`
/// refuses on it and `return` reopens nothing on it.
pub(crate) fn agent_refused(
    ask: &Ask,
    file: &Path,
    answer: &str,
) -> Result<Option<String>, String> {
    if ask.get("kind") == "approval" {
        return Ok(Some("it is an approval".into()));
    }
    // gate: aa-human-only
    if ask.get("judge_human_only") == "true" {
        return Ok(Some("the judge marked it human-only".into()));
    }
    // A verdict held only for the answer it would give (judge_held_answer) leaves other answers to
    // the human floor.
    if ask.get("judge") == "human"
        && ask.get("judge_rule") != "grounded"
        && ask.get("judge_held_answer").is_empty()
    {
        let why = ask.get("judge_reason");
        return Ok(Some(if why.is_empty() {
            "the judge sent it to the human".into()
        } else {
            format!(
                "the judge sent it to the human: {}",
                why.strip_suffix('.').unwrap_or(why)
            )
        }));
    }
    let text = format!("{} {}", ask.get("question"), ask.get("options"));
    let f = file.to_string_lossy();
    // One shell for both readers: each sources the whole entry. A reader that could not answer is
    // an Err, never a no, so a broken bridge never lets an agent answer for the human.
    let both = r#"w=$(human_floor "$1" "$2" "$3"); r=$?
[ "$r" -ne 0 ] || { printf '%s\n' "$w"; exit 0; }
[ "$r" -eq 1 ] || exit "$r"
ask_sets_words "$2""#;
    match sys::reads(both, &[&text, &f, answer]) {
        Ok(why) => Ok(why.map(|why| format!("it {why}"))),
        Err(rc) => Err(format!(
            "it could not be checked against the human floor (exit {rc})"
        )),
    }
}

/// Record `by`'s answer with `extra` fields in one locked rewrite (state.rs); whether it took. A
/// store error is said on stderr.
pub(crate) fn record(env: &Env, file: &Path, by: &str, answer: &str, extra: &[Pair]) -> bool {
    match state::record_answer(&env.root, file, by, answer, extra, env.now()) {
        Ok(took) => took,
        Err(e) => {
            eprintln!("agent-ask: store: record-answer: {e}");
            false
        }
    }
}

/// Say `msg` on stderr unless the caller runs this quietly (the due pass's own answers).
fn say(quiet: bool, msg: &str) {
    if !quiet {
        eprintln!("{msg}");
    }
}

/// Why an agent may not answer this ask, said whole, or None when it may: only a pending ask, and
/// only one `agent_refused` lets through.
fn agent_may_not(ask: &Ask, f: &Path, id: &str, said: &str) -> Option<String> {
    let st = ask.get("status");
    if st != "pending" {
        return Some(format!(
            "agent-ask: {id} is {st}; an agent answer does not replace one"
        ));
    }
    let mine = match agent_refused(ask, f, said) {
        Ok(why) => why?,
        Err(why) => why,
    };
    Some(format!("agent-ask: {id} needs the human ({mine}); it stays pending for them (agent-ask recommend {id} <option> sets your pick; if what it asks for is done already, agent-ask check {id} '<command that exits 0 once it is>' answers it on that proof)"))
}

/// Queue a human answer beside the judge's or a hold's. One while the judge's own delivery still
/// waits sends that one first: it is the one that resumes the session, and a beside answer resumes
/// nothing. True when the judge's delivery still waits after the try, on an unseen session
/// (`defer_delivery`): this answer queued over it would turn it beside and its resume would never run,
/// so it is refused, said on stderr, before the review records it. It goes, or fails past its cap,
/// and then this one can.
fn beside_blocked(env: &Env, f: &Path, id: &str) -> bool {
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
    eprintln!(
        "agent-ask: {id}: the earlier answer still waits to be delivered ({}); answer again once it went",
        waiting.get("delivery_wait")
    );
    true
}

fn queue_beside(env: &Env, f: &Path, said: &str) {
    let now = env.now_iso();
    sys::fm_set(
        f,
        &[
            ("delivery", "queued"),
            ("delivery_at", &now),
            ("delivery_answer", said),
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
    if !BY.contains(&by) {
        say(quiet, BAD_BY);
        return EX_BAD_CALL;
    }
    let said = oneline(&words.join(" "));
    if id.is_empty() || said.is_empty() {
        say(quiet, USAGE);
        return EX_BAD_CALL;
    }
    let Some(f) = env.find(id) else {
        say(quiet, &format!("agent-ask: no ask '{id}'"));
        return EX_MISSING;
    };
    let ask = env.ask(&f);
    let of = ask.get("audit_of");
    if !of.is_empty() {
        return audit(env, &f, of, &said, by);
    }
    if by == "agent" {
        if let Some(why) = agent_may_not(&ask, &f, id, &said) {
            say(quiet, &why);
            return EX_MISSING;
        }
    }
    let mut beside = false;
    if by == "human" {
        beside = matches!(env.ask(&f).get("answered_by"), "judge" | "hold");
        if beside && beside_blocked(env, &f, id) {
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
    } else if !record(env, &f, by, &said, &claim) {
        return EX_MISSING;
    }
    state::delivery_changed(&env.root);
    // No page: only the human answers, so "ask answered" told them what they just did.
    say(quiet, &format!("answered {id}: {said}"));
    0
}

/// The audit's answer is the review of the live answer it audits, and nothing else: no session,
/// board row or resume of its own. The judge's option records `kept`; another records the override
/// (the demote check runs) and goes to the asker as the human's answer beside the judge's. Only the
/// human reviews, and an answer naming no option scores nothing.
fn audit(env: &Env, file: &Path, of: &str, said: &str, by: &str) -> i32 {
    if !record(env, file, by, said, &[]) {
        return EX_MISSING;
    }
    eprintln!("answered {}: {said}", env.ask(file).get("id"));
    if by != "human" {
        return 0;
    }
    let Some(g) = env.find(of) else {
        eprintln!("agent-ask: ask {of}, which this audits, is gone; nothing reviewed");
        return 0;
    };
    let audited = env.ask(&g);
    let before = audited.get("judge_override").to_string();
    if named_option(audited.get("options"), said).is_none() {
        eprintln!("agent-ask: '{said}' names no option of ask {of}, so the audit reviewed nothing; answer it with one of them");
    }
    review(env, &g, said, "audit");
    let after = env.ask(&g).get("judge_override").to_string();
    if after == before || after == "kept" || after == "none" {
        return 0;
    }
    answer(env, "human", of, &[after], false)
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

/// What closed a routed ask: its row (no hold named) or its legacy hold, as `(by, note, said)`;
/// an error when the ask was not routed that way, was cancelled after, or the thing still stands.
fn release_proof(
    env: &Env,
    ask: &Ask,
    id: &str,
    hold: &str,
) -> Result<(String, String, String), (i32, String)> {
    Ok(if hold.is_empty() {
        let row = ask.get("routed_row");
        if row.is_empty() {
            return Err((
                EX_MISSING,
                format!("agent-ask: {id} was not routed to a sheet row"),
            ));
        }
        if !ask.get("routed_cancelled").is_empty() {
            return Err((EX_MISSING, format!("agent-ask: {id} was cancelled after it was routed, so the close of its row answers nothing")));
        }
        if route::row_open(row) {
            return Err((EX_MISSING, format!("agent-ask: the sheet row of ask {row} is still open (or the sheets could not be read); closing it answers {id}")));
        }
        (
            format!("sheet row of ask {row}"),
            "its sheet row is closed: the action is done".to_string(),
            format!("sheet row of ask {row} closed"),
        )
    } else {
        if ask.get("routed_hold") != hold {
            return Err((
                EX_MISSING,
                format!("agent-ask: {id} was not routed to hold {hold}"),
            ));
        }
        if !ask.get("routed_cancelled").is_empty() {
            return Err((EX_MISSING, format!("agent-ask: {id} was cancelled after it was routed, so the release of {hold} answers nothing")));
        }
        if !route::hold_free(env, hold) {
            return Err((EX_MISSING, format!("agent-ask: hold {hold} still stands (or could not be read); agent-hold release {hold} answers {id}")));
        }
        (
            format!("hold {hold}"),
            format!("hold {hold} released: the action is done"),
            format!("hold {hold} released"),
        )
    })
}

/// The human did the action a routed ask stood for: the ask is answered `done` and delivered as any
/// answer is, once. `released <id>` is for an ask routed to a sheet row, closed now
/// (`routed_row:`); `released <id> <hold>` for one routed before the row replaced the hold
/// (`routed_hold:`), which `settle_released` calls once that hold is gone. Refused unless the row
/// is closed (or agent-hold reads the hold free), and for an ask cancelled after it was routed.
pub fn released(env: &Env, id: &str, hold: &str) -> Said {
    if id.is_empty() {
        return Err((
            EX_BAD_CALL,
            "usage: agent-ask released <id> [<hold>]".into(),
        ));
    }
    let f = env
        .find(id)
        .ok_or((EX_MISSING, format!("agent-ask: no ask '{id}'")))?;
    let ask = env.ask(&f);
    let (by, note, said) = release_proof(env, &ask, id, hold)?;
    let extra = [
        pair("answer_note", &note),
        pair("delivery", "queued"),
        pair("delivery_at", &env.now_iso()),
    ];
    if !record(env, &f, "hold", "done", &extra) {
        let st = env.ask(&f).get("status").to_string();
        return Err((
            EX_MISSING,
            format!("agent-ask: {id} is {st}, not a routed ask waiting on its {by}"),
        ));
    }
    state::delivery_changed(&env.root);
    Ok(format!("answered {id}: done ({said})"))
}

/// Whether this process runs on agent-web's audited route: AGENT_AUDITED names its parent, which the
/// bash entry set to itself when agent-web started it.
fn audited() -> bool {
    std::env::var("AGENT_AUDITED")
        .is_ok_and(|v| v == std::os::unix::process::parent_id().to_string())
}

/// The human's own answer (agent-web, a board, their terminal) to an ask that carries `set:` applies
/// the setting of the option it names before the answer is recorded, so a refused set leaves the
/// ask pending and says why. On agent-web's audited route settings runs as agent-web, with this
/// process passed on as its parent; else as hand. Only a pending ask applies one: a second click or
/// a stale page on an ask already answered or closed is refused. Ok when it set or had nothing to set.
pub(crate) fn setting(env: &Env, id: &str, words: &[String]) -> Result<(), String> {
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
    // As the bash ran it: stdin inherited and stdout on stderr live, so a prompt or a slow change
    // shows as it happens.
    let mut run = std::process::Command::new(env.ctx.s("AGENT_ASK_SETTINGS_CMD"));
    run.args(["set", k, v, "--ask", ask.get("id")])
        .stdout(std::io::stderr());
    if audited() {
        run.env("AGENT_AUDITED", std::process::id().to_string());
    }
    if run.status().is_ok_and(|s| s.success()) {
        return Ok(());
    }
    Err(format!("agent-ask: {id} is still pending: its option {opt} sets {k} to {v}, and settings refused that (above)"))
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
        let p = Path::new("/nonexistent");
        assert_eq!(
            agent_refused(&ask("kind: approval\n"), p, "")
                .unwrap()
                .unwrap(),
            "it is an approval"
        );
        assert_eq!(
            agent_refused(&ask("judge_human_only: true\n"), p, "")
                .unwrap()
                .unwrap(),
            "the judge marked it human-only"
        );
        assert_eq!(
            agent_refused(&ask("judge: human\njudge_reason: money.\n"), p, "")
                .unwrap()
                .unwrap(),
            "the judge sent it to the human: money"
        );
        assert_eq!(
            agent_refused(&ask("judge: human\n"), p, "")
                .unwrap()
                .unwrap(),
            "the judge sent it to the human"
        );
    }

    #[test]
    fn a_text_names_one_option_or_none() {
        assert_eq!(named_option("keep|drop", "drop"), Some("drop".into()));
        assert_eq!(named_option("keep|drop", "keep or drop"), None);
        assert_eq!(first("abcdef", 3), "abc");
    }
}
