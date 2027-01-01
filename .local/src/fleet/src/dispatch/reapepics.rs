//! The epics step of the reap (P231 of the switch-over, P295): one verify item for each open epic whose
//! every leaf has landed (fleet_store::links_rules, the reading fleet-bench's landed_unverified counts). Its session
//! gathers proof of the outcome and closes the epic on it (reap.rs epic_verify_task), asking the human only
//! when the proof is their word. Nothing else closes a landed epic (lifecycle.md, "Merged is not done"); once
//! its checks are spent and no gap is live, the human gets one ask (epicask.rs, ar-11579).
//!
//! Its slug carries the epic's done count, so a check that found gaps waits for the gap rows to land, which
//! raises the count and queues the next one ([`verify_slug`] says which held slugs stay spent). A profile with
//! board automation off gets none. Admission never holds its add (`from: auto:epics`, agent-queue admit),
//! however deep the queue: one item per landed epic. Its story row carries `#of/<epic>` (--epic), so the item
//! links the epic it checks; notes reads a `check(epics)` row as no leaf (epics::is_epic_check), so it neither
//! holds the epic open nor raises the done count that would key a second verify. The board's daily intake cap
//! does hold that story row (agent-queue story_owed, #3975), and then nothing is queued: the pass logs the
//! held epics by reason once, and the next pass tries again. A gated board's evidence gate admits the row from
//! this runner alone (notes-gate-verify-check, ar-7586). Its item carries needs:fleet-ssh: the brief reads the
//! fleet lease holder's live state over ssh, which only the tools lease holder may do (ar-9407; lease.rs).
//!
//! Its `fleet-dispatch store` op (cli.rs routes each call to this table):
//! reconcile-epics   the epics step of the reap; exit 1 when the evidence store does not resolve

use super::op::Ops;
use super::reap::{ask_read, epic_verify_task};
use super::settle_tree::{note_head, open_asks};
use super::switch::Pass;
use super::sys::{self, TOOL};
use super::{epicask, key_text, parked};
use crate::dispatch_constants::REAP_DIED_NOTE;
use fleet_base::call::say;
use fleet_base::ere::{re_quote, Ere};
use fleet_base::json::{self, text_at, Value};
use fleet_store::planlinks::{Commands, Feeds};
use fleet_store::queue::{
    addcheck::EX_OWNED, addrun::EX_FINISHED, admit::EX_GATED, close::VERIFY_TITLE,
};
use std::collections::{BTreeMap, HashMap};

pub(super) const OPS: &Ops = &[("reconcile-epics", &[], 0, |_| {
    reconcile_epics(&mut Pass::default())
})];

/// One landed epic, as links_rules' record gives it.
struct Landed {
    profile: String,
    project: String,
    id: String,
    done: String,
    title: String,
}

/// The reads epic_gaps_live makes, each once a pass.
#[derive(Default)]
struct Seen {
    inbox: Option<String>,
    asks: Option<String>,
    outbox: HashMap<String, String>,
    unread: Vec<String>,
    said: bool,
}

impl Seen {
    /// The key of the profile's outbox, read once a pass.
    fn outbox_of(&mut self, profile: &str) -> String {
        let k = format!("outbox {profile}");
        if !self.outbox.contains_key(&k) {
            let text = notes(profile, &["outbox", "list"]).unwrap_or_else(|| {
                self.unread.push(k.clone());
                String::new()
            });
            self.outbox.insert(k.clone(), text);
        }
        k
    }

    /// Every `## Inbox` with lines, by the board's counts, read once a pass.
    fn inboxes(&mut self, board: &Value) {
        if self.inbox.is_some() {
            return;
        }
        let mut text = Vec::new();
        for p in board.at("projects").items() {
            let (prof, q) = (text_at(p, "profile"), text_at(p, "project"));
            if p.at("inbox").as_f64().unwrap_or(0.0) <= 0.0 || q.is_empty() {
                continue;
            }
            match notes(&prof, &["ptask", &q, "inbox", "--json"]) {
                Some(t) => text.push(t),
                None => {
                    self.unread.push("inbox".into());
                    break;
                }
            }
        }
        self.inbox = Some(text.join("\n"));
    }

    /// The open asks and the answered ones whose resume has not run, read once a pass: such a resume queues
    /// the chosen action (epic_answer_resume), and a check queued before it would own the epic's row and
    /// refuse that add (ar-11605).
    fn asks_of(&mut self, pass: &mut Pass) {
        if self.asks.is_some() {
            return;
        }
        let asks = open_asks(pass).and_then(|open| {
            ask_read(pass, &["resumable", "--all"]).map(|r| format!("{open}\n{r}"))
        });
        self.asks = Some(asks.unwrap_or_else(|_| {
            self.unread.push("asks".into());
            String::new()
        }));
    }

    /// Whether a read failed this pass, said once: a landed epic then waits for a pass that can read.
    fn blind(&mut self) -> bool {
        if !self.unread.is_empty() && !self.said {
            self.said = true;
            say(
                TOOL,
                &format!(
                    "could not read {}: a landed epic whose verify closed ok waits for a pass that can",
                    self.unread.join(" ")
                ),
            );
        }
        !self.unread.is_empty()
    }
}

/// reconcile_epics: queue the verify item of each landed epic, saying once a pass each reason the board's
/// gate or daily cap held some. Exit 1 when the evidence store does not resolve: no verify item is queued
/// with a brief that names no place for its proof (ar-9787).
pub fn reconcile_epics(pass: &mut Pass) -> Result<i32, String> {
    // the open board: an open row in another project can hold an epic open; its projects count each Inbox
    let Some(board) = Commands.board(&[]).and_then(|b| json::parse(&b)) else {
        return Ok(0);
    };
    if !matches!(board.at("rows"), Value::Arr(_)) {
        return Ok(0);
    }
    let projects = sys::read(&["notes", "projects", "--stats", "--json"], None);
    let Some(projects) = json::parse(&projects.out).filter(|p| matches!(p, Value::Arr(_))) else {
        return Ok(0);
    };
    let landed = landed(&projects, &board);
    if landed.is_empty() {
        return Ok(0);
    }
    // the evidence store each brief names, made here so a session can save into it (ar-9787)
    let Some(ev) = evidence_dir() else {
        say(
            TOOL,
            "the evidence store did not resolve: no verify item is queued",
        );
        return Ok(1);
    };
    let mut seen = Seen::default();
    let mut held: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for e in &landed {
        let (slug, again) = match verify_slug(pass, &mut seen, &board, e) {
            Ok(s) => s,
            Err(last) => {
                if !gaps_live(pass, &mut seen, &board, &e.profile, &e.id) {
                    epicask::spent(
                        e.project.as_str(),
                        &e.profile,
                        &e.id,
                        &e.done,
                        &e.title,
                        &last,
                    );
                }
                continue;
            }
        };
        queue_verify(pass, e, &slug, again.as_deref(), &ev, &mut held)?;
    }
    say_held(held);
    Ok(0)
}

/// The evidence store, made so a session can save into it; None when it does not resolve.
fn evidence_dir() -> Option<String> {
    let d = agent_core::store_write_dir!("evidence").ok()?;
    std::fs::create_dir_all(&d).ok()?;
    Some(d.display().to_string())
}

/// The verify item's task: the epic's brief, then the again note when the epic was verified before.
fn verify_text(
    pass: &mut Pass,
    e: &Landed,
    again: Option<&str>,
    ev: &str,
) -> Result<String, String> {
    let mut task = epic_verify_task(pass, &e.profile, &e.project, &e.id, &e.title, ev)?;
    if let Some(a) = again {
        task.push('\n');
        task.push_str(&again_note(a, &e.profile, &e.project, &e.id));
    }
    task.push('\n');
    Ok(task)
}

/// One landed epic's verify item queued under `slug`, a gate's refusal kept in `held` by its reason.
fn queue_verify(
    pass: &mut Pass,
    e: &Landed,
    slug: &str,
    again: Option<&str>,
    ev: &str,
    held: &mut BTreeMap<String, Vec<String>>,
) -> Result<(), String> {
    let task = verify_text(pass, e, again, ev)?;
    let title = format!("{VERIFY_TITLE}{} {}", e.id, e.title);
    let r = sys::queue(&[
        "add",
        "--project",
        &e.project,
        "--slug",
        slug,
        "--epic",
        &e.id,
        "--title",
        &title,
        "--priority",
        "high",
        "--tags",
        "verify needs:fleet-ssh",
        "--from",
        "auto:epics",
    ])
    .env("AGENT_QUEUE_START", "0")
    .stdin(&task)
    .run_both();
    match r.rc {
        0 => sys::logline(&format!(
            "queued {slug}: every leaf of epic {} on {} has landed",
            e.id, e.project
        )),
        // agent-queue's last line only points "above"; the reason is its `no story row filed` line
        EX_GATED => held
            .entry(gated_why(&r.out))
            .or_default()
            .push(e.id.clone()),
        // a live item already works the epic's verify row: its landing closes it, so this pass adds none
        EX_OWNED | EX_FINISHED => {}
        _ => {
            let last = r.out.lines().last().unwrap_or("");
            let what = format!(
                "could not queue the verify of epic {} on {}: {last}",
                e.id, e.project
            );
            say(TOOL, &what);
        }
    }
    Ok(())
}

/// One line a reason a pass: the cap holds the same epics on every pass until its day resets (#3975, ar-6520).
fn say_held(held: BTreeMap<String, Vec<String>>) {
    for (why, ids) in held {
        say(
            TOOL,
            &format!(
                "the board's gate or daily cap held the verify of {} landed epic(s) ({}): {why}",
                ids.len(),
                ids.join(" ")
            ),
        );
    }
}

/// The landed epics of the rollups whose profile keeps board automation on, one record per epic with its
/// home project's metadata (links_rules::landed_epics); a tab or newline in a title is a space.
fn landed(projects: &Value, board: &Value) -> Vec<Landed> {
    fleet_store::links_rules::landed_epics(projects, board, &sys::project_map())
        .iter()
        .filter(|r| !matches!(r.at("automation"), Value::Bool(false)))
        .map(|r| Landed {
            profile: text_at(r, "profile"),
            project: text_at(r, "project"),
            id: text_at(r, "id"),
            done: text_at(r, "done"),
            title: text_at(r, "title").replace(['\t', '\n'], " "),
        })
        .collect()
}

/// The reason of agent-queue's first `agent-queue: no story row filed on <board>: <why>` line.
fn gated_why(out: &str) -> String {
    out.lines()
        .find_map(|l| {
            let rest = l.strip_prefix("agent-queue: no story row filed on ")?;
            let at = rest.find(':')?;
            rest[at..].strip_prefix(": ")
        })
        .unwrap_or("agent-queue printed no reason")
        .to_string()
}

/// `notes [--profile <p>] <words>`, its stdout; None on a failed exit.
fn notes(profile: &str, words: &[&str]) -> Option<String> {
    let r = super::candidates::notes_ran(profile, words);
    r.ok().then_some(r.out)
}

/// epic_gaps_live: true when the epic's gaps may still be live where its open count cannot see them: a line
/// naming `#of/<id>` in the profile's outbox or any project's `## Inbox` (the sweep routes a gap's line by its
/// `#p:`, not its epic's project), or an open or not yet resumed ask naming the epic; and when one of those
/// reads failed, which the pass says once; and when an open `board` row carries `#of/<id>`. That row is no leaf
/// when it is a `check(epics)` row, so the open count skips it: the carry-out an answered ask's resume filed
/// (answer_resume, a board-only add when the queue held it) is one, and a second ask over it dropped mkt-34 and
/// mkt-46 under their open drop rows, which orphan_request_rows counted (ar-13060). False when none names it.
/// Each read runs once a pass; the Inboxes read are those `board` counts lines in.
fn gaps_live(pass: &mut Pass, seen: &mut Seen, board: &Value, profile: &str, id: &str) -> bool {
    if row_of(board, id) {
        return true;
    }
    let k = seen.outbox_of(profile);
    seen.inboxes(board);
    seen.asks_of(pass);
    if seen.blind() {
        return true;
    }
    let id = re_quote(id);
    let found = |pat: String, text: &str| Ere::icase(&pat).is_match(text);
    let gaps = format!(
        "{}\n{}",
        seen.outbox[&k],
        seen.inbox.as_deref().unwrap_or("")
    );
    // the id as a whole token: `gm-5` names gm-5, not verify-gm-5-3 or gm-50
    found(format!("#of/{id}([^a-z0-9-]|$)"), &gaps)
        || found(
            format!("(^|[^a-z0-9-]){id}([^a-z0-9-]|$)"),
            seen.asks.as_deref().unwrap_or(""),
        )
}

/// Whether an open row of `board` (the open board's `rows`, each with its lower-cased `tags`) is tagged `of/<id>`
/// and is no verify of it: a verify's own story row carries the tag too, and verify_slug owns that one, as
/// queue::close's epic_gap_filed skips it.
fn row_of(board: &Value, id: &str) -> bool {
    let tag = format!("of/{}", id.to_lowercase());
    board
        .at("rows")
        .items()
        .iter()
        .filter(|r| text_at(r, "state") != "done" && !text_at(r, "text").starts_with(VERIFY_TITLE))
        .any(|r| {
            r.at("tags")
                .items()
                .iter()
                .any(|t| t.as_str() == Some(tag.as_str()))
        })
}

/// epic_verify_slug: the epic's next verify slug, and the one before it when that one closed ok (again_note);
/// Err with the last try's slug, which epicask::spent reads, when the slug is spent. A slug the queue ever held
/// is spent, with three exceptions, which share DISPATCH_FIX_TRIES runs as a board row does, each under its own
/// slug (verify-<epic>-<done>-t<N>), so the count needs no history read:
/// 1. Its session ended with no PR (the head of its note is settle_item's REAP_DIED_NOTE; an older run's, under
///    `was:`, is not this one's): it found nothing (ar-7592).
/// 2. It closed ok with the epic open, and nothing live carries its gaps (gaps_live): they closed unlanded, so no
///    landing raises the count and nothing else would check the epic again (ar-6520).
/// 3. It was returned to its row by hand (cancelled, end returned), and nothing live carries the epic's gaps: its
///    story row is closed or gone, so the return queued no check and nothing would (ar-11962). An open story row
///    refuses the add (EX_OWNED, not a try): dispatch starts that row.
///
/// A hand cancel, any other close, an active item, or a show that answers but does not parse keeps the slug spent.
fn verify_slug(
    pass: &mut Pass,
    seen: &mut Seen,
    board: &Value,
    e: &Landed,
) -> Result<(String, Option<String>), String> {
    let show = |slug: &str| {
        let r = sys::queue_read(&["show", slug, "--json"]);
        r.ok().then_some(r.out)
    };
    next_slug(
        &format!("verify-{}-{}", e.id, e.done),
        show,
        || parked::fix_tries("reconcile_epics"),
        || gaps_live(pass, seen, board, &e.profile, &e.id),
    )
}

/// verify_slug's rule over its reads: `show` is an item's JSON, None when the queue never held the slug; `tries`
/// is DISPATCH_FIX_TRIES, None when it does not read; `live` is whether anything live carries the epic's gaps.
fn next_slug(
    first: &str,
    show: impl Fn(&str) -> Option<String>,
    tries: impl Fn() -> Option<i64>,
    mut live: impl FnMut() -> bool,
) -> Result<(String, Option<String>), String> {
    let mut slug = first.to_string();
    let mut again = None;
    let mut try_n: i64 = 1;
    loop {
        let Some(shown) = show(&slug) else {
            return Ok((slug, again));
        };
        try_n += 1;
        if !matches!(tries(), Some(t) if try_n <= t) {
            return Err(slug);
        }
        let Some(it) = json::parse(&shown) else {
            return Err(slug);
        };
        let st = format!(
            "{} {} {}",
            key_text(&it, "state"),
            key_text(&it, "status"),
            key_text(&it, "end_reason")
        );
        let st = st.strip_suffix(' ').unwrap_or(&st);
        let head = note_head(&it);
        let died = st.starts_with("done failed")
            && head.starts_with("session ")
            && head["session ".len()..].contains(REAP_DIED_NOTE);
        if died || (st == "done cancelled returned" && !live()) {
            again = None;
        } else if st.starts_with("done ok") && !live() {
            again = Some(slug.clone());
        } else {
            return Err(slug);
        }
        slug = format!("{first}-t{try_n}");
    }
}

/// epic_again_note: the brief's last line for a check after one that closed ok (verify_slug's exception 2): it
/// must not refile the closed gaps. Its close/refile/drop ask carries answer_resume, so the answer queues the
/// chosen action.
fn again_note(last: &str, profile: &str, project: &str, id: &str) -> String {
    format!(
        "This is a second check. The last one ({last}) closed with the epic open, and none of the gaps it named is live: no open row, outbox or Inbox line carries #of/{id} and no open ask names it, so they closed unlanded and no landing will queue another check. Read its note (agent-queue show {last} --json) and each gap row's close (notes board --json --id <id>). Do not file a closed gap again: when the outcome works now, close the epic on evidence as above; else post one agent-ask naming each gap and why it closed, with the options close=close the epic as it is, refile=refile the gaps, drop=drop the epic, and with this resume, which queues the chosen action once it is answered (so do not act on the answer yourself): --resume '{}'",
        answer_resume(profile, project, id)
    )
}

/// epic_answer_resume: the `run:` resume of a second check's close/refile/drop ask: on the answer it queues one
/// item that carries out the chosen action. ask-resume runs it as `<command> "$1"` with the ask id as $1 (hence
/// the closing `:`), after marking the ask resumed, so an add that queued nothing exits 1 into its log; 4
/// (finished ok: this answer ran before) and 5 (the board took it) are filed. AGENT_QUEUE_START=0: dispatch
/// starts the item under its gates. An answer naming several options names them all. No single quote or
/// backtick: the brief puts it in '...'. Why: two asks answered refile with an empty resume left both epics in
/// landed_unverified (ar-11605). Its title is a check(epics) row, so its story row holds no leaf.
fn answer_resume(profile: &str, project: &str, id: &str) -> String {
    let pf = match profile {
        "" => String::new(),
        p => format!(" --profile {p}"),
    };
    format!(
        r#"run: a=$(agent-ask answer-names "$1" | paste -sd- -); a=${{a:-other}}; echo "Epic {id} on {project}: its second verify check asked whether to close it as it is, refile its gaps, or drop it, and ask $1 was answered $a; agent-ask show $1 has the gaps and the answer in full. close: close the epic, notes{pf} ptask {project} done {id} --proof naming ask $1 and who answered it. refile: file each gap the ask names again under the epic, one row each with a goal: and a check: detail and #of/{id} (notes{pf} ptask {project} --owner agent add, as a verify brief says), and leave the epic open. drop: notes{pf} ptask {project} --owner agent drop {id} --why naming ask $1. Any other answer: do what it says." | AGENT_QUEUE_START=0 agent-queue add --project {project} --epic {id} --slug "{id}-$a-${{1,,}}" --title "check(epics): $a epic {id}, the answer to ask $1" --priority high --from auto:epics || case $? in 4|5) ;; *) exit 1 ;; esac; :"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gated_add_says_why_from_its_story_line() {
        let out =
            "agent-queue: no story row filed on bnb: the daily cap is 5\nagent-queue: see above\n";
        assert_eq!(gated_why(out), "the daily cap is 5");
        assert_eq!(
            gated_why("agent-queue: see above"),
            "agent-queue printed no reason"
        );
    }

    #[test]
    fn an_open_row_of_the_epic_carries_it_and_a_done_or_other_one_does_not() {
        let board = |rows: &str| json::parse(&format!(r#"{{"rows": [{rows}]}}"#)).unwrap();
        let drop = r#"{"id": "mkt-79", "state": "open", "text": "check(epics): drop epic mkt-34, the answer to ask FnJqtB", "tags": ["of/mkt-34"]}"#;
        assert!(row_of(&board(drop), "mkt-34"));
        assert!(row_of(&board(drop), "MKT-34"));
        // NEGATIVE CONTROLS: a closed row, another epic's, and an id that only starts the same
        assert!(!row_of(
            &board(&drop.replace("\"open\"", "\"done\"")),
            "mkt-34"
        ));
        // the epic's own verify row is verify_slug's, no carry-out
        let verify = drop.replace(
            "drop epic mkt-34, the answer to ask FnJqtB",
            "verify mkt-34 visits",
        );
        assert!(!row_of(&board(&verify), "mkt-34"));
        assert!(!row_of(&board(drop), "mkt-46"));
        assert!(!row_of(&board(drop), "mkt-3"));
        assert!(!row_of(&board(""), "mkt-34"));
    }

    /// The next slug when the queue holds `items` (slug, its fields) and DISPATCH_FIX_TRIES is `tries`.
    fn next(items: &[(&str, &str)], tries: Option<i64>, live: bool) -> Result<String, String> {
        let show = |slug: &str| {
            let it = items.iter().find(|(s, _)| *s == slug)?;
            Some(format!("{{{}}}", it.1))
        };
        next_slug("verify-gm-5-3", show, || tries, || live).map(|(slug, again)| match again {
            Some(last) => format!("{slug} after {last}"),
            None => slug,
        })
    }

    const DIED: &str = r#""state":"done","status":"failed","note":"session game-agent-3 ended before it closed the item (end_reason: stopped)""#;

    #[test]
    fn a_check_whose_session_died_runs_again_until_the_tries_are_spent() {
        let (one, two) = (("verify-gm-5-3", DIED), ("verify-gm-5-3-t2", DIED));
        assert_eq!(next(&[], Some(2), false).unwrap(), "verify-gm-5-3");
        // the death found nothing, so a live gap does not hold the next try
        assert_eq!(next(&[one], Some(2), true).unwrap(), "verify-gm-5-3-t2");
        assert_eq!(
            next(&[one, two], Some(2), false).unwrap_err(),
            "verify-gm-5-3-t2"
        );
        assert_eq!(
            next(&[one, two], Some(3), false).unwrap(),
            "verify-gm-5-3-t3"
        );
        assert_eq!(next(&[one], None, false).unwrap_err(), "verify-gm-5-3");
    }

    #[test]
    fn a_closed_check_runs_again_only_while_nothing_live_carries_its_gaps() {
        let next = |fields: &str, live| next(&[("verify-gm-5-3", fields)], Some(2), live);
        let ok = r#""state":"done","status":"ok""#;
        assert_eq!(
            next(ok, false).unwrap(),
            "verify-gm-5-3-t2 after verify-gm-5-3"
        );
        assert!(next(ok, true).is_err());
        let returned = r#""state":"done","status":"cancelled","end_reason":"returned""#;
        assert_eq!(next(returned, false).unwrap(), "verify-gm-5-3-t2");
        assert!(next(returned, true).is_err());
        // NEGATIVE CONTROLS: these stay spent with no gap live
        for spent in [
            r#""state":"queued""#,
            r#""state":"done","status":"cancelled""#,
            // the death is an older run's
            r#""state":"done","status":"failed","note":"PR o/r#1 closed unmerged; session game-agent-4 ended; was: session game-agent-4 ended before it closed the item""#,
            "not json",
        ] {
            assert!(next(spent, false).is_err(), "{spent}");
        }
    }

    #[test]
    fn the_resume_names_the_profile_only_when_there_is_one() {
        let r = answer_resume("bnb", "game", "gm-5");
        assert!(r.starts_with("run: a=$(agent-ask answer-names \"$1\""));
        assert!(r.contains("notes --profile bnb ptask game done gm-5"));
        assert!(r.contains("--slug \"gm-5-$a-${1,,}\""));
        assert!(r.ends_with("*) exit 1 ;; esac; :"));
        assert!(!r.contains('\''));
        assert!(answer_resume("", "game", "gm-5").contains("notes ptask game done gm-5"));
    }

    #[test]
    fn the_again_note_quotes_the_resume() {
        let n = again_note("verify-gm-5-3", "", "game", "gm-5");
        assert!(n.starts_with("This is a second check. The last one (verify-gm-5-3) closed"));
        assert!(n.contains("--resume 'run: a="));
        assert!(n.ends_with(":'"));
    }
}
