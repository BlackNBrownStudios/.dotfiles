//! The human's yes to merging one PR, given before any merge gate asked (ar-13614): their approval of a plan whose
//! `merges:` line names the PR, or their yes to an ask whose question is to merge it. Each is recorded with the head
//! the PR had when they were asked (`<owner>/<repo>#<N>@<sha>`): an ask's `merges:` field (post.rs), the `merges` of a
//! plan's line in the approved-plan ledger (queue/planapproved.rs). A yes is good for what the PR held at that head
//! and no more: the protected-file gate compares its protected change there with the one now (consent.rs), dispatch
//! the PR's own lines (dispatch/mergeask.rs). Their newest word on the PR stands, so a later no voids a yes, and
//! what does not read is no yes: the gate then asks as it always did.

use super::{cli, consent, prs};
use crate::forge_pr::heads::full_sha;
use agent_core::asks::Ask;
use fleet_base::{clock, json};
use std::collections::HashMap;

/// A yes to merging a PR.
#[derive(Debug, PartialEq, Clone)]
pub struct Yes {
    /// What they said it to, as a gate names it: `ask <id>` or `plan <file>`.
    pub by: String,
    /// The head the PR had when they were asked.
    pub head: String,
}

/// The yes that stands for the PR `of` among ASKS and the plans approved.
pub fn yes(asks: &[Ask], of: &str) -> Option<Yes> {
    let plans = std::fs::read_to_string(crate::plans::ledger()).unwrap_or_default();
    newest(asks, &plans, of)
}

/// Their newest word on the PR, when it is a yes. A no given in the same second outranks it.
fn newest(asks: &[Ask], ledger: &str, of: &str) -> Option<Yes> {
    asks.iter()
        .filter_map(|a| ask_word(a, of))
        .chain(plan_words(ledger, of))
        .max_by_key(|(at, yes)| (*at, yes.is_none()))?
        .1
}

/// When the human spoke on the PR, and their yes; None inside for a word that is no yes.
type Word = (i64, Option<Yes>);

/// Their word in one ask: nothing for an ask about another PR, one they have not answered, or a yes that names no
/// head (to the gate's own ask, which consent.rs reads, or to an ask whose PR's head did not read).
fn ask_word(a: &Ask, of: &str) -> Option<Word> {
    let is = |pr: &str| pr.eq_ignore_ascii_case(of);
    let merges = a.get("merges");
    let (pr, head) = merges.split_once('@').unwrap_or((merges, ""));
    let (asked, gate) = (is(pr), consent::pr_of(a).is_some_and(is));
    let (said, by) = cli::standing_answer(a);
    let about = || is(a.get("about_pr")) || names(a.get("question"), of);
    if !(asked || gate || about()) || a.get("status") != "answered" || by != "human" {
        return None;
    }
    let beside = !a.get("human_answer").is_empty();
    let stamps: &[&str] = if beside {
        &["answered_at", "delivery_at", "judge_override_at"]
    } else {
        &["answered_at"]
    };
    let at = stamps
        .iter()
        .filter_map(|k| clock::stamp_epoch(a.get(k)))
        .max();
    if !((asked || gate) && says_merge(a, said)) {
        return Some((at.unwrap_or(i64::MAX), None));
    }
    // The ask's own recorded answer, and a question that still asks for this merge: a pending one can be reworded.
    let whole = asked
        && !beside
        && a.get("answered_by") == "human"
        && full_sha(head)
        && prs::merge_number(a.get("question"), prs::registered) == number(pr);
    let by = format!("ask {}", a.get("id"));
    whole.then_some((
        at?,
        Some(Yes {
            by,
            head: head.to_string(),
        }),
    ))
}

/// Whether a question has the PR's full name in it, for an ask that recorded no PR of its own.
fn names(question: &str, of: &str) -> bool {
    question
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_ascii_alphanumeric()))
        .any(|w| w.eq_ignore_ascii_case(of.trim_start_matches('.')))
}

/// Whether an answer to a merge question is a yes: the one word approve, merge or land, bar case and closing
/// punctuation, and one of the ask's options when it has any ("do not merge" holds the word too).
fn says_merge(a: &Ask, said: &str) -> bool {
    let said = said.strip_prefix("in session: ").unwrap_or(said);
    let said = said.trim().to_lowercase();
    let word = match said.trim_end_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace())
    {
        "approve" | "approved" => "approve",
        "merge" => "merge",
        "land" => "land",
        _ => return false,
    };
    let options = a.get("options");
    options.is_empty() || options.split('|').any(|o| o.eq_ignore_ascii_case(word))
}

/// Their word in each approved plan that names the PR. A plan's latest approval is the one that counts, so one
/// approved again without the PR names it no more. A line with no `merges` (an epic's verdict, or one written before
/// the field) says nothing on it.
fn plan_words(ledger: &str, of: &str) -> Vec<Word> {
    let mut last: HashMap<String, (i64, Option<String>)> = HashMap::new();
    for v in ledger.lines().filter_map(json::parse) {
        let (Some(plan), Some(at)) = (v.at("plan").as_str(), v.at("epoch").as_f64()) else {
            continue;
        };
        if !matches!(v.at("merges"), json::Value::Arr(_)) {
            continue;
        }
        let head = v
            .at("merges")
            .items()
            .iter()
            .filter_map(|m| m.as_str()?.split_once('@'))
            .find(|(pr, head)| pr.eq_ignore_ascii_case(of) && full_sha(head))
            .map(|(_, head)| head.to_string());
        let at = at as i64;
        if last.get(plan).is_none_or(|(was, _)| *was <= at) {
            last.insert(plan.to_string(), (at, head));
        }
    }
    last.into_iter()
        .filter_map(|(plan, (at, head))| {
            let by = format!("plan {}", plan.rsplit('/').next().unwrap_or(&plan));
            Some((at, Some(Yes { by, head: head? })))
        })
        .collect()
}

fn number(pr: &str) -> Option<u64> {
    pr.rsplit_once('#')?.1.parse().ok()
}

#[cfg(test)]
#[path = "earlier_tests.rs"]
mod tests;
