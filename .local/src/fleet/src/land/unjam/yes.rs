//! An agent's forced merge (ar-13048): it runs on the human's yes on the PR's force ask at its head (the
//! item's `force_ask`), never on a judge's or another agent's answer, nor on the yes to the lander's merge
//! ask, which approves a merge in its turn. With no yes it posts that ask, saying what the PR lacks and what
//! the merge costs, and merges nothing. The human's own terminal keeps its y/N and its batches.

use std::path::{Path, PathBuf};

use super::Facts;
use crate::ask::answer::approve_said;
use crate::ask::cli::human_answer;
use crate::ask::forqueue::{ask_post, board_of};
use crate::dispatch_constants::map_path;
use crate::queue::asks;
use crate::queue::asktool::Post;
use crate::queue::calls::{call_ran, queue, show};
use crate::text::prefix;
use fleet_base::json::{key_text, Value};

/// The asks the yes is read from: `AGENT_ASK_ROOT`, else `~/.agent/asks`.
fn ask_root() -> PathBuf {
    match fleet_base::var("AGENT_ASK_ROOT") {
        r if r.is_empty() => agent_core::asks::root(),
        r => r.into(),
    }
}

/// The id of the ask the human approved for PR F at its head; a new ask says COST, what forcing it throws away. Err says why it is not merged now: no
/// item to tie a yes to, an ask still waiting, an answer that is no human approve, or the ask just posted.
// gate: al-unjam-yes
pub(super) fn human_yes(f: &Facts, repo: &str, cost: &str) -> Result<String, String> {
    let n = &f.n;
    if f.item.is_empty() {
        return Err(format!("#{n} names no queue item (no Item: line in its body), so no ask can hold the human's yes for it: give it one, or the human runs this from their own terminal"));
    }
    let it = show(&f.item).ok_or(format!("queue item {} was not read", f.item))?;
    let root = ask_root();
    let pr = format!("{repo}#{n}");
    let ask = key_text(&it, "force_ask");
    let mut w = ask.split_whitespace();
    if let (Some(id), Some(at)) = (w.next(), w.next()) {
        let asked = force_question(&pr, &f.head);
        let read = asks::read(&root, id).filter(|a| at == f.head && a.get("question") == asked);
        if read.is_some() && human_answer(&root, id).is_some_and(|said| approve_said(&said)) {
            return Ok(id.to_string());
        }
        match read.as_ref().map(|a| a.get("status")) {
            Some("pending") => {
                return Err(format!(
                "#{n} waits on the human's yes on ask {id}; run this again once they approve it"
            ))
            }
            Some("answered") => {
                let a = read.as_ref().expect("read above");
                let by = match a.get("answered_by") {
                    "" => "human",
                    by => by,
                };
                return Err(format!(
                    "ask {id} on #{n} at this head was answered \"{}\" by {by}, which is no yes from the human, so it is not merged",
                    a.get("answer")
                ));
            }
            _ => {}
        }
    }
    let id = force_ask(&root, &f.item, &it, &pr, &f.head, &f.lacks.join(", "), cost)
        .map_err(|why| format!("#{n} was not asked about: {why}"))?;
    Err(format!("#{n} needs the human's yes first: asked them in ask {id}. Run this again once they approve it; a new push asks again"))
}

/// The choice a forced merge's ask offers; human_yes reads approve alone as the go.
const FORCE_OPTS: &str = "approve=an agent merges the PR now, past the merge queue, at this head|hold=it waits its turn in the queue";

/// force_question: what the force ask for PR `pr` at `head` asks. Only an ask with these words holds a yes to
/// force it: the item's force_ask is a field any session can set to another ask's id.
fn force_question(pr: &str, head: &str) -> String {
    format!("Merge PR {pr} at {} now, past the queue?", prefix(head, 12))
}

/// force_ask: the approval ask for an agent's forced merge of PR `pr` at `head` past the merge queue,
/// posted to the asks under `root` and recorded as the item's force_ask, apart from
/// the lander's merge_ask, so a yes to one never answers the other. `lacks` is what the PR lacks at that
/// head, which a yes lets past, and `cost` what forcing it throws away. The force ask it replaces, at an
/// older head, is cancelled. Err says why no ask was recorded.
fn force_ask(
    root: &Path,
    slug: &str,
    it: &Value,
    pr: &str,
    head: &str,
    lacks: &str,
    cost: &str,
) -> Result<String, String> {
    let h = prefix(head, 12);
    let lacking = if lacks.is_empty() {
        "nothing: its checks and review passed".to_string()
    } else {
        lacks.to_string()
    };
    let title = key_text(it, "title");
    let context = format!("PR {pr} = the pull request of queue item {slug} ({title}), at head {h}. Approve lets an agent merge it now, past the merge queue. {cost} At this head it lacks {lacking}. A new push asks again.");
    let map = map_path();
    let id = ask_post(&Post {
        kind: "approval",
        project: &board_of(&key_text(it, "project")),
        profile: &key_text(it, "profile"),
        options: FORCE_OPTS,
        recommend: "approve",
        why: "an agent asked to merge it past the queue; approve only if you want it in now",
        context: &context,
        question: &force_question(pr, head),
        ..Post::to(root, &map, "land-unjam")
    })
    .map_err(|why| format!("no ask took it ({why})"))?;
    let noted = format!("note=PR {pr} at {h} merges past the queue once you approve ask {id}");
    let stamp = format!("force_ask={id} {head}");
    if !call_ran(queue(&["set", slug, &stamp, &noted])).ok() {
        drop_ask(&id, &format!("not recorded on queue item {slug}"));
        return Err(format!(
            "ask {id} was not recorded on queue item {slug}, so it is cancelled"
        ));
    }
    // the old head's ask, still pending, asks about a head nobody merges now
    let old = key_text(it, "force_ask");
    let old = old.split_whitespace().next().unwrap_or("");
    if !old.is_empty() && asks::read(root, old).is_some_and(|a| a.get("status") == "pending") {
        drop_ask(old, &format!("PR {pr} is asked at {h} now: ask {id}"));
    }
    Ok(id)
}

/// `agent-ask drop <id> <why>`, run in this process. One it refuses stays pending, and forces nothing: the
/// item names another ask, or none.
fn drop_ask(id: &str, why: &str) {
    crate::ask::TOOL.call(&["drop", id, why]).run();
}
