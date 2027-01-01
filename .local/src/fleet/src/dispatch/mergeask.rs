//! The PRs only the human merges (ar-10621): a `legal-pr` or `auth-pr` item's PR (a privacy or terms draft,
//! or login and access-control code) and one stamped `pr_owner: human` (agent-land's protected-gate on the
//! human's hold). own_parked_pr (parked.rs) gives such a PR no lander (human_merges_pr) and asks the human to
//! approve a green one at its head (merge_ask); reap cancels a merge ask its PR no longer needs.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! merge-ask-drop --why W < item   cancel the item's merge ask (`merge_ask: <id> <head>`) while it is pending (reapclose.rs reap_close_ok, settle_closed)
//! ask-drop --why W ID             cancel that ask while it is pending (hosts.sh)

use super::brief::merge_approved;
use super::closers::item_pr_state;
use super::key_text;
use super::marks::set;
use super::op::{item, Ops};
use super::parked::Read;
use super::stuck::{ask_post, board_of, posting};
use super::sys::logline;
use crate::queue::asks;
use crate::queue::asktool::Post;
use crate::row_tags::human_approves;
use fleet_base::call::need;
use fleet_base::json::Value;

pub(crate) const OPS: &Ops = &[
    ("merge-ask-drop", &["--why"], 0, |c| {
        merge_ask_drop(&item(c)?, need(c, "--why")?);
        Ok(0)
    }),
    ("ask-drop", &["--why"], 1, |c| {
        ask_drop(c.word(0, "the ask's id")?, need(c, "--why")?);
        Ok(0)
    }),
];

/// The choice a merge ask offers; merge_approved reads approve alone as the go.
const MERGE_OPTS: &str = "approve=a lander merges the PR as it stands at this head|hold=it stays parked: merge it yourself, or say what to change";

/// human_merges_pr: own_parked_pr gives the PR no `owner` (fix or land) at `color` (green, red, or empty
/// for a conflict). A human_approves item's PR gets no lander, green or in conflict: its pr_owner reads
/// fix after a fix-ci run, so the stamp alone would let a lander merge it; its green PR gets one once the
/// human answered approve on its merge ask at `head` (`approved`, merge_approved), which own_parked_pr
/// files (merge_ask) instead of leaving it parked with nobody asked (platform#1896 sat 28h green). A red
/// one still gets fix-ci, which merges nothing. Any other item: a green PR stamped pr_owner human or held
/// on the human's no (held_prs, agent-ask consent.rs hold), which a fix-ci restamp of pr_owner leaves. The
/// case table is tests/fixtures/human-merges-pr.tsv.
pub(super) fn human_merges_pr(
    it: &Value,
    owner: &str,
    color: &str,
    approved: impl FnOnce() -> bool,
) -> bool {
    if human_approves(&key_text(it, "tags")) {
        return owner == "land" && !(color == "green" && approved());
    }
    color == "green"
        && (key_text(it, "pr_owner") == "human" || !key_text(it, "held_prs").trim().is_empty())
}

/// Whether the human answered approve on the merge ask the item records for `head`.
pub(super) fn approved_at(it: &Value, head: &str) -> bool {
    !head.is_empty() && merge_approved(it, head).is_some()
}

/// An ask's status, empty when it cannot be read.
fn status(id: &str) -> String {
    asks::read(&agent_core::asks::root(), id)
        .map(|a| a.get("status").to_string())
        .unwrap_or_default()
}

/// merge_ask: "merge ask <id> ..." once the human is asked to approve a green PR of a human_approves item
/// at `head`: one approval ask per head (the judge answers no approval, judge.rs first_call), recorded as
/// `merge_ask: <id> <head>`, where merge_approved reads it. A push needs a new approval, so a new head asks
/// again and cancels the old head's ask while it is pending. Filed with no --task: item_ask would park the
/// review item on it (settle_item), off its PR, and an answer would restart it as a PR-only draft. No
/// --check either: agent-ask refuses one on an approval, so reap cancels it when the PR merges or closes
/// without it (merge_ask_drop). None for another color, an unrecorded session, a head whose ask is not
/// cancelled, or a PR pr_open_at_filing's live read no longer finds open at `head`; a post no ask took is
/// logged and asked again next pass.
pub(super) fn merge_ask(
    slug: &str,
    it: &Value,
    head: &str,
    color: &str,
    r: &Read,
) -> Option<String> {
    if color != "green"
        || head.is_empty()
        || r.session == "unrecorded"
        || !human_approves(&key_text(it, "tags"))
    {
        return None;
    }
    let pr = key_text(it, "pr");
    let old = key_text(it, "merge_ask");
    let mut w = old.split_whitespace();
    let (old, at) = (w.next().unwrap_or(""), w.next().unwrap_or(""));
    // an ask cancelled at this head (expire, or by hand) asked nobody, so it asks again
    if at == head && status(old) != "cancelled" {
        return None;
    }
    if !pr_open_at_filing(slug, it, head, r.fields) {
        return None;
    }
    let h = short(head);
    let id = post(slug, it, &pr, h)?;
    let noted = format!("note=PR {pr} green at {h}; it merges once you approve ask {id}");
    if !set(slug, &[&format!("merge_ask={id} {head}"), &noted]) {
        drop_ask(
            &id,
            &format!("not recorded on queue item {slug}; the next pass asks again"),
        );
        logline(&format!("queue item {slug}: merge ask {id} did not record, so it is cancelled; the next pass asks again"));
        return None;
    }
    // the old head's ask asks about a head no lander can merge any more
    merge_ask_drop(
        it,
        &format!("PR {pr} moved to {h}: ask {id} asks about that head"),
    );
    logline(&format!(
        "queue item {slug}: PR {pr} green at {h}, merge ask {id}"
    ));
    Some(format!(
        "merge ask {id} (queue item {slug}, PR {pr} green at {h})"
    ))
}

/// The approval ask itself, its id; None, logged, when no ask took it.
fn post(slug: &str, it: &Value, pr: &str, h: &str) -> Option<String> {
    let title = key_text(it, "title");
    let context = format!("PR {pr} = the pull request of queue item {slug} ({title}), green at head {h}. It is a privacy or terms draft (legal-pr) or login or access-control code (auth-pr), so no agent merges it until you approve it. Approve lets dispatch's lander merge it as it stands; a push after this asks again.");
    let posted = ask_post(&Post {
        kind: "approval",
        project: &board_of(&key_text(it, "project")),
        profile: &key_text(it, "profile"),
        options: MERGE_OPTS,
        recommend: "approve",
        why: "its checks are green at this head; approve once its text reads right to you",
        context: &context,
        question: &format!("Merge PR {pr} at {h}?"),
        ..posting()
    });
    posted
        .map_err(|why| logline(&format!("queue item {slug}: PR {pr} green at {h} waits on the human, and no merge ask took it ({why}); the next pass asks again")))
        .ok()
}

/// The choice a forced merge's ask offers; merge_approved reads approve alone as the go.
const FORCE_OPTS: &str = "approve=an agent merges the PR now, past the merge queue, at this head|hold=it waits its turn in the queue";

/// force_question: what the force ask for PR `pr` at `head` asks. Only an ask with these words holds a yes to
/// force it: the item's force_ask is a field any session can set to another ask's id.
pub(crate) fn force_question(pr: &str, head: &str) -> String {
    format!("Merge PR {pr} at {} now, past the queue?", short(head))
}

/// force_ask: the approval ask for an agent's forced merge of PR `pr` at `head` past the merge queue
/// (land/unjam/yes.rs), posted to the asks under `root` and recorded as the item's force_ask, apart from
/// the lander's merge_ask, so a yes to one never answers the other. `lacks` is what the PR lacks at that
/// head, which a yes lets past, and `cost` what forcing it throws away. The force ask it replaces, at an
/// older head, is cancelled. Err says why no ask was recorded.
pub(crate) fn force_ask(
    root: &std::path::Path,
    slug: &str,
    it: &Value,
    pr: &str,
    head: &str,
    lacks: &str,
    cost: &str,
) -> Result<String, String> {
    let h = short(head);
    let lacking = if lacks.is_empty() {
        "nothing: its checks and review passed".to_string()
    } else {
        lacks.to_string()
    };
    let title = key_text(it, "title");
    let context = format!("PR {pr} = the pull request of queue item {slug} ({title}), at head {h}. Approve lets an agent merge it now, past the merge queue. {cost} At this head it lacks {lacking}. A new push asks again.");
    let map = super::sys::map_path();
    let id = ask_post(&Post {
        kind: "approval",
        project: &board_of(&key_text(it, "project")),
        profile: &key_text(it, "profile"),
        options: FORCE_OPTS,
        recommend: "approve",
        why: "an agent asked to merge it past the queue; approve only if you want it in now",
        context: &context,
        question: &force_question(pr, head),
        ..Post::to(root, &map)
    })
    .map_err(|why| format!("no ask took it ({why})"))?;
    let noted = format!("note=PR {pr} at {h} merges past the queue once you approve ask {id}");
    if !set(slug, &[&format!("force_ask={id} {head}"), &noted]) {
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

/// merge_ask_drop: cancel the item's merge ask while it is still pending: its PR moved on to another
/// head (merge_ask), or merged or closed without it. Nothing for an item with none or an ask settled.
pub(super) fn merge_ask_drop(it: &Value, why: &str) {
    let ask = key_text(it, "merge_ask");
    ask_drop(ask.split_whitespace().next().unwrap_or(""), why);
}

/// item_asks_drop: merge_ask_drop, then the same for the item's force ask (force_ask), once its PR
/// merged or closed or the item closed: neither asks about anything now.
pub(super) fn item_asks_drop(it: &Value, why: &str) {
    merge_ask_drop(it, why);
    let ask = key_text(it, "force_ask");
    ask_drop(ask.split_whitespace().next().unwrap_or(""), why);
}

/// ask_drop: cancel the ask while it is still pending; a cancel refused is logged.
pub(super) fn ask_drop(id: &str, why: &str) {
    if id.is_empty() || status(id) != "pending" {
        return;
    }
    if !drop_ask(id, why) {
        logline(&format!("ask {id}: not cancelled ({why})"));
    }
}

/// `agent-ask drop <id> <why>`, run in this process: whether it took.
fn drop_ask(id: &str, why: &str) -> bool {
    crate::ask::TOOL.call(&["drop", id, why]).run().rc == 0
}

/// pr_open_at_filing: the item's PR, read live now, is still open at `head`. A PR can merge between
/// the pass's read of it and the escalation's filing: #5147 merged at 09:26:17Z and its row was filed
/// at 09:30:37Z (ar-8797). One no longer open at this head, or one its forge cannot read, asks nothing:
/// the next pass settles the merge or the push, and an ask posted on a guess is the fault.
pub(super) fn pr_open_at_filing(slug: &str, it: &Value, head: &str, fields: &str) -> bool {
    let live = item_pr_state(slug, it, fields).unwrap_or_default();
    let w: Vec<&str> = live.split_whitespace().collect();
    let state = w.first().copied().unwrap_or("");
    let lhead = w.get(2).copied().unwrap_or("");
    let lh = lhead.strip_prefix('-').unwrap_or(lhead);
    if state == "OPEN" && !lh.is_empty() && lh == head.strip_prefix('-').unwrap_or(head) {
        return true;
    }
    let state = if state.is_empty() {
        "unreadable"
    } else {
        state
    };
    logline(&format!("queue item {slug}: PR read {state} at {} just before its escalation, not filed (the pass read it OPEN at {})", short(lhead), short(head)));
    false
}

/// `${head:0:12}`.
pub(super) fn short(head: &str) -> &str {
    crate::text::prefix(head, 12)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;

    #[test]
    fn every_row_of_the_human_merges_pr_table() {
        let table = include_str!("../../../../../tests/fixtures/human-merges-pr.tsv");
        let mut n = 0;
        for line in table
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let cols: Vec<&str> = line.split('\t').collect();
            let [tags, pr_owner, held, owner, color, stamp, answer, head, want, case] = cols[..]
            else {
                panic!("ten columns: {line}");
            };
            let dash = |s: &'static str| if s == "-" { "" } else { s };
            let it = Value::Obj(vec![
                ("tags".into(), Value::Str(dash(tags).into())),
                ("pr_owner".into(), Value::Str(pr_owner.into())),
                ("held_prs".into(), Value::Str(dash(held).into())),
                ("merge_ask".into(), Value::Str(dash(stamp).into())),
            ]);
            // merge_approved's read of the ask, the answer column standing for it: the judge's answer
            // and a pending ask are no human answer.
            let approved = || {
                let mut w = dash(stamp).split_whitespace();
                let at_head = w.nth(1) == Some(head);
                at_head
                    && !matches!(answer, "none" | "judge")
                    && crate::dispatch::brief::approve_said(answer)
            };
            let got = human_merges_pr(&it, owner, dash(color), approved);
            assert_eq!(got, want == "yes", "{line}: {case}");
            n += 1;
        }
        assert!(n >= 20, "the fixture lost its rows: {n}");
    }

    #[test]
    fn the_short_head_is_its_first_twelve() {
        assert_eq!(short("1234567890abcdef"), "1234567890ab");
        assert_eq!(short("abc"), "abc");
        let it = parse(r#"{"merge_ask":"a1 abc"}"#).unwrap();
        assert!(!approved_at(&it, ""));
    }
}
