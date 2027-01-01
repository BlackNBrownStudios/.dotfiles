//! An agent's forced merge (ar-13048): it runs on the human's yes on the PR's force ask at its head (the
//! item's `force_ask`, read by merge_approved_in, dispatch/brief.rs), never on a judge's or another
//! agent's answer, nor on the yes to the lander's merge ask, which approves a merge in its turn. With no
//! yes it posts that ask, saying what the PR lacks and what the merge costs, and merges nothing. The human's own terminal keeps
//! its y/N and its batches.

use std::path::PathBuf;

use super::Facts;
use crate::dispatch::brief::merge_approved_in;
use crate::dispatch::mergeask::{force_ask, force_question};
use crate::dispatch::{key_text, sys};
use crate::queue::asks;

/// The asks merge_approved reads: `AGENT_ASK_ROOT`, else `~/.agent/asks`.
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
    let it = sys::show(&f.item).ok_or(format!("queue item {} was not read", f.item))?;
    let root = ask_root();
    let pr = format!("{repo}#{n}");
    let ask = key_text(&it, "force_ask");
    let mut w = ask.split_whitespace();
    if let (Some(id), Some(at)) = (w.next(), w.next()) {
        let asked = force_question(&pr, &f.head);
        let read = asks::read(&root, id).filter(|a| at == f.head && a.get("question") == asked);
        if read.is_some() {
            if let Some(id) = merge_approved_in(&root, &it, "force_ask", &f.head) {
                return Ok(id);
            }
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
