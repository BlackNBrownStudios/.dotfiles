//! The human's yes to merging one PR, given before any merge gate asked (ar-13614): their approval of a plan whose
//! `merges:` line names the PR, or their yes to an ask whose question is to merge it. Each is recorded with the head and
//! base the PR had when they were asked (`forge_pr::heads::At`): an ask's `merges:` field (post.rs), the `merges` of a
//! plan's line in the approved-plan ledger (plans/merges.rs). A yes is good for what the PR held there and no more: the
//! protected-file gate compares its protected change there with the one now (consent.rs), dispatch the PR's own lines
//! (dispatch/mergeask.rs), and neither takes it for another base. Their newest word on the PR stands, so a later no
//! voids a yes, and what does not read is no yes: the gate then asks as it always did.

use super::{cli, consent};
use crate::forge_pr::heads::At;
use crate::plans;
use agent_core::asks::{self, Ask, Scope};
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::collections::HashMap;

/// A yes to merging a PR.
#[derive(Debug, PartialEq, Clone)]
pub struct Yes {
    /// What they said it to, as a gate names it: `ask <id>` or `plan <file>`.
    pub by: String,
    /// The head the PR had when they were asked.
    pub head: String,
    /// The branch it was to merge into.
    pub base: String,
}

/// The plan text the human approved in a session's call, by the harness's record of it.
type Approved<'a> = &'a dyn Fn(&str, &str) -> Option<String>;

/// The yes that stands for the PR `of` among every ask and the plans approved. None while an ask on file does not read:
/// it may hold their later no. The ledger is the store's own, never one the caller's environment names.
pub fn yes(of: &str) -> Option<Yes> {
    let mut all = Vec::new();
    for f in asks::files(&asks::root(), Scope::All) {
        match Ask::read(&f) {
            Some(a) => all.push(a),
            None if f.exists() => return None,
            None => {}
        }
    }
    let plans = agent_core::store::path("plans").join("approved.jsonl");
    let plans = std::fs::read(plans).unwrap_or_default();
    newest(&all, &String::from_utf8_lossy(&plans), &approved_in, of)
}

/// Their newest word on the PR, when it is a yes. A no given in the same second outranks it.
fn newest(asks: &[Ask], ledger: &str, approved: Approved, of: &str) -> Option<Yes> {
    asks.iter()
        .filter_map(|a| ask_word(a, of))
        .chain(plan_words(ledger, approved, of))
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
    let asked = is(merges.split_once('@').map_or(merges, |(pr, _)| pr));
    let gate = consent::pr_of(a).is_some_and(is);
    let about = || is(a.get("about_pr")) || names(a.get("question"), a.get("repo"), of);
    if !(asked || gate || about()) {
        return None;
    }
    if asked && a.get("status") == "cancelled" && a.get("closed_by") == "human" {
        return Some((
            clock::stamp_epoch(a.get("closed_at")).unwrap_or(i64::MAX),
            None,
        ));
    }
    let (said, by) = cli::standing_answer(a);
    if a.get("status") != "answered" || by != "human" {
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
    // The ask's own recorded answer, to a question that still asks for this merge.
    let was = At::read(merges).filter(|_| {
        asked
            && !beside
            && a.get("answered_by") == "human"
            && merge_asked(a.get("question")).is_some_and(is)
    })?;
    Some((at?, Some(yes_at(format!("ask {}", a.get("id")), was))))
}

fn yes_at(by: String, at: At) -> Yes {
    Yes {
        by,
        head: at.head.to_string(),
        base: at.base.to_string(),
    }
}

/// Words that put a condition on a merge, which a landing cannot see met.
const WAITS: [&str; 24] = [
    "after", "assuming", "before", "but", "except", "if", "later", "once", "only", "pending",
    "provided", "soon", "subject", "then", "tomorrow", "tonight", "unless", "until", "when",
    "whenever", "where", "while", "with", "without",
];

fn waits(text: &str) -> bool {
    text.to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| WAITS.contains(&w))
}

/// The PR a question asks to merge and nothing else: `Merge <owner>/<repo>#<N>?`, "Land" for Merge, "the" or "PR" before
/// the ref and a title in parentheses after it. Any other wording names no PR: a question may be reworded freely, and
/// the merge gate then asks. The title may hold no condition, link or second PR.
pub(super) fn merge_asked(question: &str) -> Option<&str> {
    let (verb, rest) = question.trim().split_once(char::is_whitespace)?;
    let is = |w: &str, any: [&str; 2]| any.iter().any(|a| w.eq_ignore_ascii_case(a));
    if !is(verb, ["merge", "land"]) {
        return None;
    }
    let mut rest = rest.trim_start();
    while let Some((_, after)) = rest.split_once(' ').filter(|(w, _)| is(w, ["the", "pr"])) {
        rest = after.trim_start();
    }
    let rest = rest.trim_end_matches(['?', '.', ' ']);
    let (pr, title) = rest.split_once(' ').unwrap_or((rest, "()"));
    let title = title.trim().strip_prefix('(')?.strip_suffix(')')?;
    let plain = !title.contains(['#', '(', ')']) && !title.contains("://") && !waits(title);
    (plain && agent_core::md::is_pr_ref(pr)).then_some(pr)
}

/// Whether a question names the PR, in full, after its forge's host, or by number alone when the asker's repo `here` is
/// the PR's or is not known.
fn names(question: &str, here: &str, of: &str) -> bool {
    // A repo's leading dot is often left off ("dotfiles#7").
    let plain = |s: &str| s.to_lowercase().replace("/.", "/");
    let (of, here) = (plain(of), plain(here));
    let Some((repo, n)) = of.split_once('#') else {
        return false;
    };
    plain(question).split_whitespace().any(|w| {
        let w = w.trim_start_matches(|c: char| !c.is_ascii_alphanumeric() && c != '#');
        let Some((r, rest)) = w.split_once('#') else {
            return false;
        };
        let digits = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        let same = match r {
            "" => here.is_empty() || here == repo,
            _ => r == repo || r.ends_with(&format!("/{repo}")) || repo.ends_with(&format!("/{r}")),
        };
        &rest[..digits] == n && same
    })
}

/// Whether an answer to a merge question is a yes: the one word approve, merge or land, bar case and closing
/// punctuation ("do not merge" holds the word too), and one of the ask's options when it has any, whose meaning puts no
/// condition on it.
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
    let pick = options
        .split('|')
        .position(|o| o.eq_ignore_ascii_case(word));
    let means = |i| a.get("option_notes").split('|').nth(i).unwrap_or("");
    options.is_empty() || pick.is_some_and(|i| consent::pr_of(a).is_some() || !waits(means(i)))
}

/// Their word in each approved plan that names the PR. A plan's latest approval is the one that counts, so one
/// approved again without the PR names it no more. A line with no `merges` (an epic's verdict, or one written before
/// the field) says nothing on it, and one that does not read may be a later approval of any plan before it, so those
/// name it no more either. A line is only the agents' claim: the plan that session's record says they approved must
/// name the PR too.
fn plan_words(ledger: &str, approved: Approved, of: &str) -> Vec<Word> {
    let mut last: HashMap<String, (i64, Value)> = HashMap::new();
    for l in ledger.lines().filter(|l| !l.trim().is_empty()) {
        let Some(v) = json::parse(l) else {
            last.clear();
            continue;
        };
        let (Some(plan), Some(at)) = (v.at("plan").as_str(), v.at("epoch").as_f64()) else {
            continue;
        };
        let at = at as i64;
        if matches!(v.at("merges"), Value::Arr(_))
            && last.get(plan).is_none_or(|(was, _)| *was <= at)
        {
            last.insert(plan.to_string(), (at, v));
        }
    }
    let is = |pr: &str| pr.eq_ignore_ascii_case(of);
    last.iter()
        .filter_map(|(plan, (at, v))| {
            let merges = v.at("merges").items();
            let was = merges
                .iter()
                .filter_map(|m| At::read(m.as_str()?))
                .find(|m| is(m.pr))?;
            let s = |k: &str| v.at(k).as_str().unwrap_or("");
            let text = approved(s("session"), s("call"))?;
            let named = plans::merges(&text)?.prs.iter().any(|pr| is(pr));
            let by = format!("plan {}", plan.rsplit('/').next().unwrap_or(plan));
            named.then(|| (*at, Some(yes_at(by, was))))
        })
        .collect()
}

/// The plan the human approved in call `call` of session `sid`, read from the session's transcript, which the harness
/// writes: an ExitPlanMode of the session's own whose result is no refusal. None once the transcript is gone, and for a
/// session of another machine.
fn approved_in(sid: &str, call: &str) -> Option<String> {
    let text = std::fs::read(agent_core::session::transcript(sid)?).ok()?;
    approved_plan(&String::from_utf8_lossy(&text), call)
}

fn approved_plan(transcript: &str, call: &str) -> Option<String> {
    if call.is_empty() {
        return None;
    }
    let (mut made, mut plan) = (false, None);
    for v in transcript
        .lines()
        .filter(|l| l.contains(call))
        .filter_map(json::parse)
    {
        for b in v.at("message").at("content").items() {
            let s = |k: &str| b.at(k).as_str().unwrap_or("");
            match s("type") {
                "tool_use" if s("id") == call => made = s("name") == "ExitPlanMode",
                "tool_result" if s("tool_use_id") == call => {
                    let r = v.at("toolUseResult");
                    let no = |v: &Value| matches!(v, Value::Bool(true));
                    plan = r
                        .at("plan")
                        .as_str()
                        .filter(|_| !no(b.at("is_error")) && !no(r.at("isAgent")))
                        .map(str::to_string);
                }
                _ => {}
            }
        }
    }
    plan.filter(|_| made)
}

#[cfg(test)]
#[path = "earlier_tests.rs"]
mod tests;
