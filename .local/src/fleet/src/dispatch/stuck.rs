//! The items reap cannot settle on its own (plan P288): each is timed by a stuck marker, and once it
//! has stood DISPATCH_ORPHAN_HOURS the human gets one ask about it (ask_stuck), which the item is then
//! held on (park_on_ask); the answer starts it again with the decision. Also the one headless post every
//! dispatch ask goes through (ask_post). A closer's stuck row (closers::tell) comes here in process.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table), the item on stdin where one is read:
//! reap-stuck --reason R --title T SLUG [stay]   time the item stuck and ask once it stood DISPATCH_ORPHAN_HOURS; "queue item SLUG (<where>)" once asked (settle.sh reap_stuck)
//! ask-stuck --cause C --question Q --context X [--kind K] SLUG   "ask <id>" once the human is asked; exit 1 printing why not (asks.sh ask_stuck)
//! park-on-ask --why W --states S SLUG   what it did once the item is held on its ask; exit 1 when it was not (asks.sh park_on_ask)
//! ask-post --kind K --project P [--profile --options --recommend --why --context --task --blocker] QUESTION   the id of the ask one headless post took; exit 1 printing why not (asks.sh ask_post)

use super::askhome::{ask_home, queue_on_ask, Wait};
use super::board::{item_ask, item_cause};
use super::closers::unstuck;
use super::key_text;
use super::op::{item, text_out, Ops};
use super::sys::{self, TOOL};
use crate::dispatch_constants::DISPATCH_ORPHAN_HOURS;
use crate::queue::asks;
use crate::queue::asktool::Post;
use crate::queue::story::project_board;
use agent_core::asks::root;
use agent_core::lines::one_line;
use fleet_base::call::{need, say};
use fleet_base::clock;
use fleet_base::json::Value;

pub(crate) const OPS: &Ops = &[
    ("reap-stuck", &["--reason", "--title"], 2, |c| {
        let slug = c.word(0, "the item's slug")?;
        let stay = c.words.get(1).is_some_and(|w| w == "stay");
        let (reason, title) = (need(c, "--reason")?, need(c, "--title")?);
        Ok(text_out(
            &reap_stuck(slug, &item(c)?, reason, title, stay).unwrap_or_default(),
        ))
    }),
    (
        "ask-stuck",
        &["--cause", "--question", "--context", "--kind"],
        1,
        |c| {
            let slug = c.word(0, "the item's slug")?;
            let ask = Stuck {
                cause: need(c, "--cause")?,
                question: need(c, "--question")?,
                context: need(c, "--context")?,
                kind: c.flag("--kind").unwrap_or("gate"),
            };
            Ok(said(ask_stuck(slug, &item(c)?, &ask)))
        },
    ),
    ("park-on-ask", &["--why", "--states"], 1, |c| {
        let slug = c.word(0, "the item's slug")?;
        let states: Vec<&str> = need(c, "--states")?.split(' ').collect();
        Ok(park_on_ask(slug, need(c, "--why")?, &states).map_or(1, |did| text_out(&did)))
    }),
    (
        "ask-post",
        &[
            "--kind",
            "--project",
            "--profile",
            "--options",
            "--recommend",
            "--why",
            "--context",
            "--task",
            "--blocker",
        ],
        1,
        |c| {
            let f = |k| c.flag(k).unwrap_or("");
            Ok(said(ask_post(&Post {
                kind: need(c, "--kind")?,
                project: need(c, "--project")?,
                profile: f("--profile"),
                options: f("--options"),
                recommend: f("--recommend"),
                why: f("--why"),
                context: f("--context"),
                task: f("--task"),
                blocker: f("--blocker"),
                question: c.word(0, "the question")?,
                ..posting()
            })))
        },
    ),
];

/// Print the answer or why not; exit 0 or 1.
fn said(r: Result<String, String>) -> i32 {
    match r {
        Ok(out) => text_out(&out),
        Err(why) => {
            text_out(&why);
            1
        }
    }
}

/// The ask every ask_stuck ask offers: a join must post the shared ask's own options (agent-ask post).
const STUCK_OPTS: &str = "retry=a fresh session takes the item, your answer its direction|close=close the item (and its PR) as not worth more work";

/// The states an item is held on its ask from when the caller names none: one left running or in review
/// would never hear the answer, since only a hold releases on it.
const PARK_STATES: [&str; 3] = ["running", "review", "queued"];

/// reap_stuck: reap cannot settle the item, and nothing will change that on its own (a partial landing
/// nobody finishes, a PR its forge cannot read, a row with no merge proof), `reason` saying why and
/// `title` what to do. The reason is logged when the title changes, never every pass (2026-11-16 to
/// 11-18: 526 identical lines from 6 sessions and 2 items; the title, not the reason, so a new session
/// name in the reason is no change). Once it has stood DISPATCH_ORPHAN_HOURS, one ask (ask_stuck,
/// keyed by the item's cause) puts the title to the human, then nothing more while it stands; the item
/// (its session gone, review or queued) is held on that ask at once (park_on_ask), unless `stay` keeps
/// its state: a red item whose merged fix reap_close_ok holds for its watch stays in review, which that
/// close needs. A post that fails is tried again on the next pass. `$DIR/stuck/<slug>` holds "<first
/// epoch> <asked 0|1>" and the title; each pass rewrites it, so a marker no pass has seen in a day is
/// pruned by cmd_reap. Its asked bit holds only while the item records `ask:` (ask_stuck's): ucp-4319's
/// pre-ar-9811 marker said asked, and no ask ever posted (ar-10202). The line to print once asked.
pub(super) fn reap_stuck(
    slug: &str,
    it: &Value,
    reason: &str,
    title: &str,
    stay: bool,
) -> Option<String> {
    // The marker keeps the title on one line and the log takes one line, so command output a
    // title or reason carries (a refusal's stderr) is flattened first.
    let (reason, title) = (&one_line(reason), &one_line(title));
    let file = sys::dir().join("stuck").join(slug);
    // An unread marker may say asked: the next pass reads it again, and this one asks nothing twice.
    let mark = crate::store::read_or_set_aside(&file)?;
    let now = clock::now();
    let mut m = Mark::judge(&mark, title, !key_text(it, "ask").is_empty(), now);
    if m.fresh {
        sys::logline(reason);
    }
    let mut said = None;
    let mut parked = false;
    if m.due(now, DISPATCH_ORPHAN_HOURS) {
        let ask = Stuck {
            cause: &item_cause(Some(it), slug),
            question: &format!("Dispatch cannot settle queue item {slug} on its own; retry it with your direction, or close it?"),
            context: title,
            kind: "gate",
        };
        let place = match ask_stuck(slug, it, &ask) {
            Err(not) => not,
            Ok(asked) => {
                m.filed = true;
                sys::logline(&format!("queue item {slug}: {asked}: {title}"));
                match (!stay)
                    .then(|| park_on_ask(slug, title, &PARK_STATES))
                    .flatten()
                {
                    Some(park) => {
                        parked = true;
                        format!("{asked}, {park}")
                    }
                    None => asked,
                }
            }
        };
        said = Some(format!("queue item {slug} ({place})"));
    }
    // A parked item waits on its ask, and no pass reads it here again: its marker goes, so a later stall asks anew.
    if parked {
        unstuck(slug);
    } else if let Err(e) = write_mark(&file, &m, title) {
        say(
            TOOL,
            &format!("reap_stuck: queue item {slug}: stuck marker not written: {e}"),
        );
    }
    said
}

/// stood: the item's stuck marker under the dispatch dir `dir` has held it under `title` for `hours` or more, asked
/// or not (a red hold reap_close_ok keeps in review, which reapclose.rs still_red sends to a fresh session once it has stood).
pub(super) fn stood(dir: &std::path::Path, slug: &str, title: &str, hours: i64) -> bool {
    let mark = std::fs::read_to_string(dir.join("stuck").join(slug)).unwrap_or_default();
    let now = clock::now();
    let m = Mark::judge(&mark, &one_line(title), false, now);
    !m.fresh && m.due(now, hours)
}

fn write_mark(file: &std::path::Path, m: &Mark, title: &str) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let filed = u8::from(m.filed);
    std::fs::write(file, format!("{} {filed}\n{title}\n", m.first))
}

/// A stuck marker as this pass reads it.
#[derive(Debug, PartialEq)]
struct Mark {
    /// When the item first stood stuck under this title.
    first: i64,
    /// The human was asked about it.
    filed: bool,
    /// No marker, or one with another title: the stall starts now.
    fresh: bool,
}

impl Mark {
    /// The marker `text` ("<first> <asked>\n<title>") read for an item stuck under `title` now; its
    /// asked bit holds only while the item records an ask (`asked`).
    fn judge(text: &str, title: &str, asked: bool, now: i64) -> Mark {
        let mut lines = text.split('\n');
        let mut head = lines.next().unwrap_or("").split_whitespace();
        let first = head.next().and_then(|w| w.parse::<i64>().ok());
        let filed = head.next() == Some("1") && asked;
        let was = lines.next().unwrap_or("");
        match first {
            Some(first) if was == title => Mark {
                first,
                filed,
                fresh: false,
            },
            _ => Mark {
                first: now,
                filed: false,
                fresh: true,
            },
        }
    }

    /// Not asked yet, and stuck `hours` or more.
    fn due(&self, now: i64, hours: i64) -> bool {
        !self.filed && now - self.first >= hours * 3600
    }
}

/// What an ask_stuck ask is about.
pub(super) struct Stuck<'a> {
    /// The key a second item on the same fault joins the open ask by.
    pub(super) cause: &'a str,
    pub(super) question: &'a str,
    pub(super) context: &'a str,
    /// gate, or approval for an ask the judge must not answer (judge.rs first_call).
    pub(super) kind: &'a str,
}

/// ask_stuck: "ask <id>" once the human is asked: one ask_post in the project `agent-core project board` names
/// (dotfiles-private -> agent-runtime), with blocker `fleet-dispatch/<project>:<cause>`, so a second item
/// on that cause joins the open ask and adds its context, and `--task <slug>`; the item records `ask:
/// <id>` (a joining item too, which the ask's task: does not name), where item_ask finds it and
/// park_on_ask holds the item on it, and the answer releases it (one the judge gave inside the post,
/// ask_answered_requeue). Replaces the agent row dispatch filed about its own items (file_row, ar-9811):
/// such a row was a second record of the item, worked by a session that was not its own. Err, said on
/// stderr, when no ask took it or the item did not record it.
pub(super) fn ask_stuck(slug: &str, it: &Value, ask: &Stuck) -> Result<String, String> {
    let project = board_of(&key_text(it, "project"));
    let blocker = format!("fleet-dispatch/{project}:{}", ask.cause);
    let context = format!("queue item {slug}: {}", ask.context);
    let posted = ask_post(&Post {
        kind: ask.kind,
        project: &project,
        profile: &key_text(it, "profile"),
        options: STUCK_OPTS,
        recommend: "retry",
        why: "the item's note says what was tried; your answer goes into its next brief",
        context: &context,
        task: slug,
        blocker: &blocker,
        question: ask.question,
        ..posting()
    });
    let id = posted.map_err(|why| {
        say(
            TOOL,
            &format!("ask_stuck: agent-ask post took no ask about queue item {slug} ({why})"),
        );
        let code = why.split(':').next().unwrap_or("");
        format!("not asked: agent-ask post {code}")
    })?;
    // Unrecorded, it fails: reap_stuck counts an ask only by the item's ask:, and the next pass's post joins this one by its blocker (ar-10202).
    let set = sys::queue(&["set", slug, &format!("ask={id}")]);
    if !sys::call_ran(set).ok() {
        say(
            TOOL,
            &format!(
                "ask_stuck: queue item {slug} did not record ask {id}; the next pass joins it"
            ),
        );
        return Err(format!("not recorded: ask {id}"));
    }
    Ok(format!("ask {id}"))
}

/// The project an item's asks go to: its board's (`agent-core project board`), else its own, else agent-runtime.
pub(super) fn board_of(project: &str) -> String {
    let board = project_map::Registry::from_path(&sys::map_path())
        .map(|reg| project_board(&reg, project).0)
        .unwrap_or_default();
    [board.as_str(), project, "agent-runtime"]
        .into_iter()
        .find(|p| !p.is_empty())
        .unwrap_or_default()
        .to_string()
}

/// A post's root and map, every other field empty: each caller fills in its own.
pub(super) fn posting() -> Post<'static> {
    use std::sync::OnceLock;
    static PATHS: OnceLock<(std::path::PathBuf, std::path::PathBuf)> = OnceLock::new();
    let (root, map) = PATHS.get_or_init(|| (root(), sys::map_path()));
    Post::to(root, map)
}

/// ask_post: the id of the ask one headless `agent-ask post` took (ask/forqueue.rs, an action included: the
/// ask that stands for it). No session owns a dispatch ask, so it runs with no session's identity. A fresh
/// id must read back. Err "exit <code>: <why>" when no ask took it.
pub(super) fn ask_post(p: &Post) -> Result<String, String> {
    let id = (crate::ask::forqueue::TOOL.post)(p)?;
    match asks::read(p.root, &id) {
        Some(_) => Ok(id),
        None => Err(format!("exit 0: ask {id} does not read back")),
    }
}

/// The ask's question and context for a refusal: the question is fixed so it never passes agent-ask's
/// limit, and the refusal's text, of any length, goes in the context only (ar-12287).
fn refusal_text(slug: &str, why: &str) -> (String, String) {
    (
        format!("No agent may take queue item {slug}. Retry it once fixed, or close it?"),
        format!("every agent it may run on refuses it for what it is: {why}. Retry starts it again after you fix its agent pin or brief; close drops it."),
    )
}

/// refused_ask: a queued item whose own harness refuses it for what the item is (route_place's rc 3) can
/// never start, so one approval ask (the judge answers a gate ask unseen) carries the refusal in its context and the item
/// goes back to its board row behind it, where the answer starts it again (ar-12201: agy-dispatch-live-check
/// was skipped no-route on every pass for three hours). The cause names the item: a shared one would join a
/// second item's ask to the first's question. None when the item is not queued or no ask took it.
pub(super) fn refused_ask(slug: &str, why: &str) -> Option<String> {
    let it = sys::show(slug).filter(|it| key_text(it, "state") == "queued")?;
    let open = crate::ask::cli::list_open().ok()?;
    if item_ask(slug, &it, &open).is_empty() {
        let (question, context) = refusal_text(slug, why);
        let ask = Stuck {
            cause: &format!("no agent takes {slug}"),
            question: &question,
            context: &context,
            kind: "approval",
        };
        if let Err(why) = ask_stuck(slug, &it, &ask) {
            sys::logline(&format!("queue item {slug}: refused ask not filed: {why}"));
            return None;
        }
    }
    let did = park_on_ask(slug, &format!("no agent may take it: {why}"), &["queued"])?;
    sys::logline(&format!("queue item {slug}: {did}"));
    Some(did)
}

/// park_on_ask: what ask_home did, once the item, read live and in one of `states`, is parked on its ask
/// (item_ask): its board row, else queued/ held on the ask (ask_home). None when the item is in no such
/// state, has no ask, or the move was refused; settle_item parks it on a later pass. An ask already
/// answered when it parks goes to ask_answered_requeue instead.
pub(super) fn park_on_ask(slug: &str, why: &str, states: &[&str]) -> Option<String> {
    let it = sys::show(slug)?;
    let state = key_text(&it, "state");
    if !states.contains(&state.as_str()) {
        return None;
    }
    let open = crate::ask::cli::list_open().ok()?;
    let tag = item_ask(slug, &it, &open);
    if tag.is_empty() {
        return ask_answered_requeue(&root(), slug, &it, &state);
    }
    ask_home(
        slug,
        &it,
        &Wait {
            tag: &tag,
            state: &state,
        },
        why,
    )
}

/// ask_answered_requeue: what it did, once the item's recorded ask (`ask:`), answered and not yet
/// delivered to it (no requeue since the answer: agent-queue stamps `requeued:` on every move back to
/// queued, a delivery included, and a session may rewrite its tags), sends it back to the queue as
/// agent-ask requeue_one does: tagged `ask:<id>=<every option>`, which its next brief reads the decision
/// from, and moved to queued from `state`. The judge answers inside `agent-ask post` (answer_live), where
/// the answer goes to the asker on stderr and no delivery runs, so the item was never held on it for the
/// answer to release: ar-8863 sat in review and was asked "retry or close?" every pass, each answered
/// retry within seconds and none delivered (ar-9893). None, moving nothing, on an ask still pending,
/// unread, or already delivered, or when the move was refused (its tag then comes off again).
fn ask_answered_requeue(
    asked: &std::path::Path,
    slug: &str,
    it: &Value,
    state: &str,
) -> Option<String> {
    let id = key_text(it, "ask");
    let ask = asks::read(asked, &id)?;
    if ask.get("status") != "answered" {
        return None;
    }
    let at = clock::epoch_of(ask.get("answered_at"))?;
    if !undelivered(&key_text(it, "requeued"), at) {
        return None;
    }
    let opts = option_words(&ask.options());
    let tag = if opts.is_empty() {
        id.clone()
    } else {
        format!("{id}={opts}")
    };
    if !queue_on_ask(slug, &key_text(it, "tags"), &Wait { tag: &tag, state }) {
        return None;
    }
    let answer: String = ask.get("answer").chars().take(80).collect();
    Some(format!("requeued with ask {id}'s answer ({answer})"))
}

/// No requeue since the answer at `answered`: none stamped, or one no later (an unreadable stamp counts as none).
fn undelivered(requeued: &str, answered: i64) -> bool {
    requeued.is_empty() || clock::epoch_of(requeued).unwrap_or(0) <= answered
}

/// The options as item_ask tags them: each one's first word, joined by +.
fn option_words(options: &[&str]) -> String {
    let words = options.iter().filter_map(|o| o.split(' ').next());
    words
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "chore(review): probe";

    #[test]
    fn a_long_refusal_stays_out_of_the_question_and_in_the_context() {
        let why = "x".repeat(300);
        let (q, c) = refusal_text("ar-1", &why);
        assert!(q.ends_with('?'));
        assert!(q.chars().count() <= crate::ask::post::QUESTION_MAX);
        assert!(!q.contains(&why));
        assert!(c.contains(&why));
    }

    #[test]
    fn a_marker_under_the_same_title_keeps_its_first_epoch_and_its_asked_bit_while_the_item_records_an_ask(
    ) {
        let kept = Mark::judge(&format!("100 1\n{T}\n"), T, true, 500);
        assert_eq!(
            kept,
            Mark {
                first: 100,
                filed: true,
                fresh: false
            }
        );
        // the asked bit holds only while the item records ask: (ar-10202)
        let unasked = Mark::judge(&format!("100 1\n{T}\n"), T, false, 500);
        assert_eq!(
            unasked,
            Mark {
                first: 100,
                filed: false,
                fresh: false
            }
        );
    }

    #[test]
    fn no_marker_another_title_or_an_unread_epoch_starts_the_stall_now() {
        let fresh = Mark {
            first: 500,
            filed: false,
            fresh: true,
        };
        assert_eq!(Mark::judge("", T, true, 500), fresh);
        assert_eq!(
            Mark::judge("100 1\nchore(review): other\n", T, true, 500),
            fresh
        );
        assert_eq!(Mark::judge(&format!("x 1\n{T}\n"), T, true, 500), fresh);
    }

    #[test]
    fn it_is_due_once_unasked_and_stuck_the_hours() {
        let m = |first, filed| Mark {
            first,
            filed,
            fresh: false,
        };
        assert!(m(0, false).due(3600, 1));
        assert!(!m(1, false).due(3600, 1));
        // NEGATIVE CONTROL: asked, it is never due again
        assert!(!m(0, true).due(3600, 1));
    }

    #[test]
    fn an_answer_is_undelivered_until_a_requeue_at_or_after_it() {
        assert!(undelivered("", 100));
        assert!(undelivered("1970-01-01T00:01:40Z", 100));
        assert!(!undelivered("1970-01-01T00:01:41Z", 100));
        assert!(undelivered("not a time", 100));
    }

    #[test]
    fn the_option_tag_is_each_options_first_word() {
        assert_eq!(option_words(&["retry", "close"]), "retry+close");
        assert_eq!(
            option_words(&["approve it now", "", "hold"]),
            "approve+hold"
        );
        assert_eq!(option_words(&[]), "");
    }

    /// ask_answered_requeue of item t in review on ask a1, its file holding MORE, and the calls it made.
    fn requeue(more: &str, item: &str, move_rc: i32) -> (Option<String>, Vec<String>) {
        let d = fleet_base::test_util::Scratch::new("stuck-answered");
        let text = format!("id: a1\nproject: p\nquestion: go?\noptions: retry|close\n{more}\n");
        fleet_base::test_util::write(&d.join("p/a1.md"), &text);
        let s = fleet_base::test_util::calls::Script::new();
        s.ok("agent-queue set t", "")
            .on("agent-queue move t queued", move_rc, "", "");
        let it = fleet_base::json::parse(item).unwrap();
        (ask_answered_requeue(&d.0, "t", &it, "review"), s.log())
    }

    const ANSWERED: &str =
        "status: answered\nanswer: retry\nanswered_at: 2026-12-02T00:00:00Z\nanswered_by: judge";

    #[test]
    fn an_answer_no_run_has_heard_sends_the_item_back_with_its_ask() {
        let (did, log) = requeue(ANSWERED, r#"{"ask":"a1"}"#, 0);
        assert_eq!(
            did.as_deref(),
            Some("requeued with ask a1's answer (retry)")
        );
        let moved = "agent-queue move t queued --cause blocked --if review --why on ask a1";
        assert_eq!(log[0], "agent-queue set t tags=ask/a1/retry/close");
        assert_eq!(log[1], moved);
        // A requeue from before the answer delivered nothing.
        let early = r#"{"ask":"a1","requeued":"2026-12-01T00:00:00Z"}"#;
        assert!(requeue(ANSWERED, early, 0).0.is_some());
    }

    #[test]
    fn an_ask_still_open_or_already_heard_moves_nothing() {
        let heard = r#"{"ask":"a1","requeued":"2026-12-03T00:00:00Z"}"#;
        for (ask, item) in [
            ("status: pending", r#"{"ask":"a1"}"#),
            (ANSWERED, heard),
            (ANSWERED, r#"{"ask":"a2"}"#),
            (ANSWERED, "{}"),
        ] {
            assert_eq!(requeue(ask, item, 0), (None, vec![]), "{item}");
        }
        // A move the queue refused takes its tag off again: the item did not go back.
        let (did, log) = requeue(ANSWERED, r#"{"ask":"a1","tags":"fix"}"#, 1);
        assert_eq!(did, None);
        assert_eq!(log.last().unwrap(), "agent-queue set t tags=fix");
    }
}
