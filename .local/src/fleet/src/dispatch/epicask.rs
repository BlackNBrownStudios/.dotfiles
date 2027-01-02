//! The one ask about a landed epic whose verify items are spent (ar-11579): every leaf landed, the last
//! check closed with DISPATCH_FIX_TRIES used, a cancel or any other close, and nothing live carries its
//! gaps, so nothing would check it again and it sat ownerless in landed_unverified (apo-57, db-129 and
//! four more). One ask, a question the judge can answer (an approval the human alone answers is never judged, judge.rs human_approval,
//! and five of them sat pending 10h, ar-11968): close it as it is, refile its gaps, or drop it, carried
//! out by ask-resume. It carries a recommendation from the last check's note (refile when the note names
//! a gap, else close) and quotes that note, so the judge reads what the check found.
//! reapepics.rs asks it ([`spent`]) once gaps_live finds no gap of the epic live. When that ask was answered
//! and its resume has ended and still no gap is live (a refiled gap dropped, or filed under another epic), it asks once
//! more, close or drop, so the epic always has an owner (ar-6520: ucp-2079, bk-55).

use super::key_text;
use super::op::text_out;
use super::sys::{self, TOOL};
use crate::ask::forqueue::ask_post;
use crate::ask::post::ASK_ID;
use crate::queue::asktool::Post;
use crate::queue::story::project_board;
use agent_core::asks::{files, root, Ask, Scope};
use fleet_base::call::say;
use fleet_base::json::Value;
use std::path::Path;

/// The spent ask over the last try `slug` of a landed epic's verify, its new ask's id printed (reapepics.rs, once
/// no gap of the epic is live).
pub(super) fn spent(project: &str, profile: &str, id: &str, done: &str, title: &str, slug: &str) {
    let e = Epic {
        project,
        profile,
        id,
        done,
        title,
    };
    let last = sys::show(slug).unwrap_or(Value::Null);
    if let Some(id) = spent_ask(&e, &last) {
        text_out(&id);
    }
}

/// The answers the ask offers; the resume prompt says how ask-resume carries out each.
const OPTIONS: &str = "close=close the epic as it is, your answer its proof|refile=file each gap that is still short again, under the epic|drop=drop the epic undelivered";

struct Epic<'a> {
    project: &'a str,
    profile: &'a str,
    id: &'a str,
    done: &'a str,
    title: &'a str,
}

/// The ask's id once posted. None while the last check is active (a check is still owed), or once the
/// asks of this done count are spent. The question's head is the key, so it asks once a landing round,
/// and once more ([`again_texts`]) when that ask was answered and its resume has ended yet no gap is live: a
/// refiled gap the human dropped, or one filed under another epic, left the epic with no check and no ask
/// (ucp-2079, bk-55; ar-6520). An ask that could not be filed is said; the next pass tries again.
fn spent_ask(e: &Epic, last: &Value) -> Option<String> {
    if !closed(last) {
        return None;
    }
    let asks = root();
    let (question, options, recommend, why, context, resume) = ask_of(e, last, &asks)?;
    let map = sys::map_path();
    let board = project_map::Registry::from_path(&map)
        .map(|reg| project_board(&reg, e.project).0)
        .unwrap_or_else(|| e.project.to_string());
    let posted = ask_post(&Post {
        project: &board,
        profile: e.profile,
        kind: "question",
        options,
        recommend,
        why: &why,
        context: &context,
        resume: &resume,
        question: &question,
        ..Post::to(&asks, &map, "dispatch-epic")
    });
    match posted {
        Ok(id) => {
            sys::logline(&format!(
                "asked {id} about landed epic {} on {}: its checks are spent and no gap is live",
                e.id, e.project
            ));
            Some(id)
        }
        Err(why) => {
            say(
                TOOL,
                &format!(
                    "could not ask about landed epic {} on {}, whose checks are spent: {why}",
                    e.id, e.project
                ),
            );
            None
        }
    }
}

/// What to ask about epic `e` whose last check `last` closed: its question, options, recommendation,
/// why, context and resume ([`Prior`]), or None when its asks are spent or one is still owed.
fn ask_of(e: &Epic, last: &Value, asks: &Path) -> Option<AskText> {
    let first = key(e);
    // the answer's resume item (ask-resume's `ask-resume-<id>`) still owes its gap while it is active
    let resuming = |id: &str| {
        sys::show(&format!("ask-resume-{}", id.to_lowercase())).is_some_and(|it| !closed(&it))
    };
    match prior(asks, &first, &resuming) {
        Prior::None => {
            let note = key_text(last, "note");
            let (context, resume) = texts(e, &key_text(last, "slug"), &note);
            let (rec, why) = recommend(&note, key_text(last, "status") == "ok");
            let q = format!("{first} and no gap open: close it, refile its gaps, or drop it?");
            Some((q, OPTIONS, rec, why, context, resume))
        }
        Prior::Carried(id, answer) => {
            let again = again_key(e);
            if asked(asks, &again) {
                return None;
            }
            let (context, resume) = again_texts(e, &id, &answer);
            let q = format!("{again}: close it as it is or drop it?");
            Some((q, AGAIN_OPTIONS, "", String::new(), context, resume))
        }
        Prior::Open => None,
    }
}

/// An ask's question, options, recommendation, why, context and resume.
type AskText = (String, &'static str, &'static str, String, String, String);

/// The last check closed: done, however it ended. A hand return counts: reconcile_epics re-queues a
/// returned check while a try is left (epic_verify_slug), so one that reaches here has none left.
fn closed(it: &Value) -> bool {
    key_text(it, "state") == "done"
}

fn key(e: &Epic) -> String {
    format!("Epic {} ({} leaves landed) has no check left", e.id, e.done)
}

/// Any ask under `root`, whatever its status, whose question starts with `key`.
fn asked(root: &Path, key: &str) -> bool {
    files(root, Scope::All)
        .iter()
        .filter_map(|f| Ask::read(f))
        .any(|a| a.get("question").starts_with(key))
}

/// What the asks of one key say: none asked it; one answered whose resume was stamped and whose
/// resume item is no longer active ([`spent_ask`]'s `resuming`), none pending, as its id and answer; or
/// one still owed (pending, closed unanswered, or its resume item still running and owing its gap).
enum Prior {
    None,
    Carried(String, String),
    Open,
}

fn prior(root: &Path, key: &str, resuming: &dyn Fn(&str) -> bool) -> Prior {
    let asks: Vec<Ask> = files(root, Scope::All)
        .iter()
        .filter_map(|f| Ask::read(f))
        .filter(|a| a.get("question").starts_with(key))
        .collect();
    if asks.is_empty() {
        return Prior::None;
    }
    if asks.iter().any(|a| a.get("status") == "pending") {
        return Prior::Open;
    }
    asks.iter()
        .find(|a| {
            a.get("status") == "answered"
                && !a.get("resumed_at").is_empty()
                && !resuming(a.get("id"))
        })
        .map_or(Prior::Open, |a| {
            Prior::Carried(a.get("id").to_string(), a.get("answer").to_string())
        })
}

/// The follow-up ask's key: never a prefix match of [`key`], so each is asked once a done count.
fn again_key(e: &Epic) -> String {
    format!(
        "Epic {} ({} leaves landed) still has no gap open after its answered ask",
        e.id, e.done
    )
}

/// The follow-up offers no refile: one was answered and left nothing live.
const AGAIN_OPTIONS: &str =
    "close=close the epic as it is, your answer its proof|drop=drop the epic undelivered";

/// The follow-up ask's context and resume, naming the first ask and its answer.
fn again_texts(e: &Epic, first: &str, answer: &str) -> (String, String) {
    let (p, id) = (e.project, e.id);
    let pf = if e.profile.is_empty() {
        String::new()
    } else {
        format!(" --profile {}", e.profile)
    };
    let context = format!(
        "Every leaf of epic {id} (\"{}\") on the {p} board has landed and its verify items are spent. Ask {first} was answered {answer} and its resume has ended, yet no open row, outbox or Inbox line carries #of/{id} now (a refiled gap was dropped, or it was filed under another epic), so nothing will check {id} again and it counts in landed_unverified until you close or drop it. agent-ask show {first} has the gaps and that answer.",
        e.title
    );
    let resume = format!(
        "Carry out the answer to this ask on epic {id} ({p}). close: notes{pf} ptask {p} done {id} --proof \"human: <their answer>\". drop: notes{pf} ptask {p} drop {id} --why \"human: <their answer>\". Any other answer: do what it says, on this epic only."
    );
    (context, resume)
}

/// How much of the last check's note the context quotes.
const NOTE_CHARS: usize = 800; // mechanism: a quote length that keeps the ask readable, no operator choice

/// The answer to recommend and why, or none: only a last check that closed ok has an answer to take. Its
/// note names a gap (the word, with no negation beside it) -> refile; else close, since nothing is left to
/// refile. A check that failed, died or was cancelled recommends nothing, so the human decides.
fn recommend(note: &str, ok: bool) -> (&'static str, String) {
    if !ok {
        return ("", String::new());
    }
    let low = note.to_lowercase();
    let negated = ["no ", "none", "zero", "without", "-free", "not "]
        .iter()
        .any(|n| low.contains(n));
    if low.contains("gap") && !negated {
        ("refile", "the last check's note names a gap that no row carries now, so file it again under the epic".into())
    } else {
        (
            "close",
            "the last check closed ok and its note names no gap, so nothing is left to refile"
                .into(),
        )
    }
}

/// The note as one quoted line, cut at NOTE_CHARS; empty note says so.
fn quoted(note: &str) -> String {
    let one = note.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.is_empty() {
        return "The last check left no note.".into();
    }
    let cut: String = one.replace('"', "'").chars().take(NOTE_CHARS).collect();
    let dots = if one.chars().count() > NOTE_CHARS {
        "..."
    } else {
        ""
    };
    format!("The last check's note: \"{cut}{dots}\".")
}

/// The ask's context and its resume prompt, naming the last check's slug and quoting its note.
/// A refiled gap carries `#ask/<this ask>/refile`, the answer that ordered it: the intake gate admits the
/// row by it (notes-cli `gate::waits_on_ask`), where without it triage kept the gap as an improvement and
/// the epic stayed landed with no gap live (db-621; ar-6520).
fn texts(e: &Epic, last: &str, note: &str) -> (String, String) {
    let (p, id) = (e.project, e.id);
    let pf = if e.profile.is_empty() {
        String::new()
    } else {
        format!(" --profile {}", e.profile)
    };
    let context = format!(
        "An epic is a goal row on the {p} board; its leaves are the rows under it. Every leaf of {id} (\"{}\") has landed, and its verify items (the sessions that check the outcome live) are spent: the last, {last}, closed, and no more are queued (DISPATCH_FIX_TRIES). No open row, outbox or Inbox line carries #of/{id} and no open ask names it, so nothing will check it again; it counts in landed_unverified until you decide. {} Full item: agent-queue show {last} --json.",
        e.title,
        quoted(note)
    );
    let resume = format!(
        "Carry out the answer to this ask on epic {id} ({p}). close: notes{pf} ptask {p} done {id} --proof \"human: <their answer>\". drop: notes{pf} ptask {p} drop {id} --why \"human: <their answer>\". refile: read the last check's note (agent-queue show {last} --json) and each gap row it filed (notes board --json --id <row id>), and file each gap still short once: notes{pf} ptask {p} --owner agent add --detail \"goal: <the outcome that gap must reach>\" --detail \"check: <a command or observable state that proves it>\" -- \"fix(<area>): <gap> #size/<s|m|l> #of/{id} #ask/{ASK_ID}/refile\". Any other answer: do what it says, on this epic only."
    );
    (context, resume)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json;

    fn v(text: &str) -> Value {
        json::parse(text).unwrap()
    }

    const EPIC: Epic = Epic {
        project: "game",
        profile: "work",
        id: "gm-8",
        done: "2",
        title: "the title",
    };

    #[test]
    fn only_a_check_that_closed_counts_as_spent() {
        assert!(closed(&v(r#"{"state":"done","status":"ok"}"#)));
        assert!(closed(&v(r#"{"state":"done","status":"failed"}"#)));
        assert!(closed(&v(
            r#"{"state":"done","status":"cancelled","end_reason":"dropped"}"#
        )));
        assert!(closed(&v(
            r#"{"state":"done","status":"cancelled","end_reason":"returned"}"#
        )));
        assert!(!closed(&v(r#"{"state":"running"}"#)));
        assert!(!closed(&Value::Null));
    }

    #[test]
    fn the_key_names_the_epic_and_its_done_count() {
        assert_eq!(key(&EPIC), "Epic gm-8 (2 leaves landed) has no check left");
    }

    #[test]
    fn the_resume_prompt_carries_each_answer_on_the_profile_and_the_last_slug() {
        let (context, resume) = texts(&EPIC, "verify-gm-8-2-t2", "gap: no replay button");
        assert!(context.contains("agent-queue show verify-gm-8-2-t2 --json"));
        assert!(context.contains("\"the title\""));
        assert!(resume.contains("notes --profile work ptask game done gm-8 --proof"));
        assert!(resume.contains("notes --profile work ptask game drop gm-8 --why"));
        assert!(resume.contains("#of/gm-8 #ask/{ask}/refile\""), "{resume}");
        let (_, plain) = texts(
            &Epic {
                profile: "",
                ..EPIC
            },
            "s",
            "",
        );
        assert!(plain.contains("close: notes ptask game done gm-8"));
    }

    #[test]
    fn the_note_picks_the_recommendation_and_is_quoted_in_the_context() {
        assert_eq!(
            recommend("Found a gap: replay button missing", true).0,
            "refile"
        );
        assert_eq!(recommend("all parts work, no gap", true).0, "close");
        assert_eq!(recommend("verified, no remaining gaps", true).0, "close");
        assert_eq!(recommend("", true).0, "close");
        // a check that failed or died recommends nothing, never close
        assert_eq!(
            recommend("session died with no PR", false),
            ("", String::new())
        );
        assert!(!recommend("", true).1.is_empty());
        let (context, _) = texts(
            &EPIC,
            "s",
            "line one
  say \"x\"",
        );
        assert!(context.contains("note: \"line one say 'x'\""));
        let (empty, _) = texts(&EPIC, "s", " ");
        assert!(empty.contains("left no note"));
        assert!(quoted(&"x".repeat(NOTE_CHARS + 1)).ends_with("...\"."));
    }

    #[test]
    fn an_ask_of_any_status_whose_question_starts_with_the_key_is_asked() {
        let dir = std::env::temp_dir().join(format!("epicask-{}", std::process::id()));
        let proj = dir.join("game");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(
            proj.join("a1.md"),
            "id: a1\nstatus: cancelled\nquestion: Epic gm-8 (2 leaves landed) has no check left and no gap open: close it?\n",
        )
        .unwrap();
        assert!(asked(&dir, &key(&EPIC)));
        assert!(!asked(&dir, &key(&Epic { done: "3", ..EPIC })));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// ucp-2079 (ar-6520): the ask was answered refile and its resume ran, the human dropped the refiled
    /// gap, and the epic sat with no check and no ask; a carried answer opens one follow-up, a pending or
    /// unanswered one none.
    #[test]
    fn a_carried_answer_opens_one_follow_up_and_an_owed_one_none() {
        let dir = std::env::temp_dir().join(format!("epicask-prior-{}", std::process::id()));
        let proj = dir.join("game");
        std::fs::create_dir_all(&proj).unwrap();
        let first = key(&EPIC);
        let idle = |_: &str| false;
        let busy = |_: &str| true;
        assert!(matches!(prior(&dir, &first, &idle), Prior::None));
        let write = |status: &str, resumed: &str| {
            std::fs::write(
                proj.join("a1.md"),
                format!("id: a1\nstatus: {status}\nanswer: refile\nresumed_at: {resumed}\nquestion: {first} and no gap open: close it?\n"),
            )
            .unwrap();
        };
        write("pending", "");
        assert!(matches!(prior(&dir, &first, &idle), Prior::Open));
        write("answered", "");
        assert!(matches!(prior(&dir, &first, &idle), Prior::Open));
        write("cancelled", "");
        assert!(matches!(prior(&dir, &first, &idle), Prior::Open));
        write("answered", "2026-12-30T15:10:25-0800");
        assert!(
            matches!(prior(&dir, &first, &idle), Prior::Carried(ref i, ref a) if i == "a1" && a == "refile")
        );
        // its resume item still running owes the gap, so no follow-up yet
        assert!(matches!(prior(&dir, &first, &busy), Prior::Open));
        let again = again_key(&EPIC);
        assert!(!again.starts_with(&first) && !first.starts_with(&again));
        assert!(!asked(&dir, &again));
        std::fs::write(
            proj.join("a2.md"),
            format!("id: a2\nstatus: pending\nquestion: {again}: close it as it is or drop it?\n"),
        )
        .unwrap();
        assert!(asked(&dir, &again));
        let (context, resume) = again_texts(&EPIC, "a1", "refile");
        assert!(context.contains("Ask a1 was answered refile and its resume has ended"));
        assert!(resume.contains("notes --profile work ptask game drop gm-8 --why"));
        assert!(!resume.contains("refile"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
