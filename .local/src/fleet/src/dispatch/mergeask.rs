//! The PRs only the human merges (ar-10621): a `legal-pr` or `auth-pr` item's PR (a privacy or terms draft,
//! or login and access-control code) and one stamped `pr_owner: human` (agent-land's protected-gate on the
//! human's hold). own_parked_pr (parked.rs) gives such a PR no lander (human_merges_pr) and asks the human to
//! approve a green one, once for the lines it changes (merge_ask); reap cancels a merge ask its PR no longer needs.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! merge-ask-drop --why W < item   cancel the item's merge ask (`merge_ask: <id> <head>`) while it is pending (reapclose.rs reap_close_ok, settle_closed)
//! ask-drop --why W ID             cancel that ask while it is pending (hosts.sh)

use super::brief::approved;
use super::closers::item_pr_state;
use super::key_text;
use super::marks::set;
use super::op::{item, Ops};
use super::parked::Read;
use super::prtree::{NoTree, Tree};
use super::sys::{self, logline};
use crate::ask::forqueue::{ask_post, board_of, posting};
use crate::land::gate::{excuse, excused_in};
use crate::pr_ci::{state_line, Settings};
use crate::queue::asks;
use crate::queue::asktool::Post;
use crate::row_tags::human_approves;
use fleet_base::call::need;
use fleet_base::json::{self, Value};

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

/// A protected-file ask stands only while its PR can merge as asked (ar-12944: 10 of 45 asks on 2026-12-31 were on a
/// red or conflicting PR): each pending one whose PR now reads red, in conflict, merged or closed is withdrawn as
/// premise gone, each read by FIELDS through judged_line. A PR that cannot be read keeps its ask; agent-land asks again
/// once the PR is green and merges clean. Run by reap-ask-held (askhome.rs).
pub(super) fn consent_withdraw(fields: &str) {
    let mut read = |pr: &str, project: &str| judged_line(pr, project, fields);
    for l in crate::ask::consent::withdraw_broken(&mut read).lines() {
        logline(&format!("protected-file ask {l}"));
    }
}

/// PR's pr-ci line as agent-land judges it: its checks without the workflow its repo's checkout excuses (the overlay
/// gate's rule, excused_in), so a red that gate passes withdraws no ask it posted. None when the PR cannot be read.
fn judged_line(pr: &str, project: &str, fields: &str) -> Option<String> {
    let dir = sys::pr_dir(pr, project);
    let view = sys::forge_pr(&["view", pr, &dir, fields, "."], true);
    let mut v = json::parse(&view.out).filter(|_| view.code == 0)?;
    let kept = excuse(
        v.at("statusCheckRollup").items(),
        excused_in(&dir).as_deref(),
    );
    v.put("statusCheckRollup", Value::Arr(kept));
    state_line(&v, &Settings::from_env()).ok()
}

/// The choice a merge ask offers; merge_approved reads approve alone as the go.
const MERGE_OPTS: &str = "approve=a lander merges the PR while the lines it changes stay as they are|hold=it stays parked: merge it yourself, or say what to change";

/// human_merges_pr: own_parked_pr gives the PR no `owner` (fix or land) at `color` (green, red, or empty
/// for a conflict). A human_approves item's PR gets no lander, green or in conflict: its pr_owner reads
/// fix after a fix-ci run, so the stamp alone would let a lander merge it; its green PR gets one once the
/// human answered approve on its merge ask (`approved`, stand), which own_parked_pr
/// files (merge_ask) instead of leaving it parked with nobody asked (platform#1896 sat 28h green). A red
/// one still gets fix-ci, which merges nothing. Any other item: a green PR stamped pr_owner human or held
/// on the human's no (held_prs, agent-ask consent.rs hold), which a fix-ci restamp of pr_owner leaves,
/// until the human answers approve on the merge ask the protected-file gate recorded at this head
/// (consent.rs record): it then lands headless at that head, agent-land's gate still the judge (ar-12395).
/// The case table is tests/fixtures/human-merges-pr.tsv.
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
        && !approved()
}

/// Where the human stands on a human_approves item's PR at one head.
#[derive(Debug, PartialEq)]
pub(super) enum Stand {
    /// They answered its merge ask approve.
    Approved,
    /// Its ask is open, or answered with anything else.
    Asked,
    /// No ask covers the lines the PR has now.
    Unasked,
    /// Whether the last ask covers them did not read: the next pass reads it again.
    Unread,
}

/// The item's merge ask read at `head`. An ask is for the PR's own lines, so one recorded for another head
/// stands, pending or answered, while those lines are the same (prtree.rs same_lines), and its stamp moves to
/// this head. One the PR's lines left behind, cancelled (expire, or by hand) or gone asked nobody about these.
pub(super) fn stand(slug: &str, it: &Value, head: &str) -> Stand {
    let stamp = key_text(it, "merge_ask");
    let mut w = stamp.split_whitespace();
    let (Some(id), Some(at)) = (w.next(), w.next()) else {
        return Stand::Unasked;
    };
    let root = agent_core::asks::root();
    if agent_core::asks::find(&root, id).is_none() {
        return Stand::Unasked;
    }
    let unread = |why: &str| {
        logline(&format!("queue item {slug}: whether merge ask {id} covers {} did not read ({why}); the next pass reads it again", short(head)));
        Stand::Unread
    };
    match status(id).as_str() {
        "cancelled" => return Stand::Unasked,
        "" => return unread("the ask has no status"),
        _ => {}
    }
    if at != head {
        let tree = match Tree::of(it) {
            Ok(t) => t,
            Err(NoTree::Unread(why)) => return unread(why),
            Err(NoTree::Absent(why)) => {
                logline(&format!("queue item {slug}: whether merge ask {id} covers {} cannot be told ({why}), so it does not", short(head)));
                return Stand::Unasked;
            }
        };
        if let Err(why) = tree.fetch(head) {
            return unread(&why);
        }
        if !tree.same_lines(at, head) {
            return Stand::Unasked;
        }
        if !set(slug, &[&format!("merge_ask={id} {head}")]) {
            return Stand::Unread;
        }
        logline(&format!(
            "queue item {slug}: merge ask {id} stands at {}: the PR's own lines are those of {}",
            short(head),
            short(at)
        ));
    }
    if approved(id) {
        Stand::Approved
    } else {
        Stand::Asked
    }
}

/// An ask's status, empty when it cannot be read.
fn status(id: &str) -> String {
    asks::read(&agent_core::asks::root(), id)
        .map(|a| a.get("status").to_string())
        .unwrap_or_default()
}

/// merge_ask: "merge ask <id> ..." once the human is asked to approve a green PR of a human_approves item
/// whose lines no ask covers (`unasked`, stand): one open approval ask per PR (the judge answers no approval,
/// judge.rs first_call), recorded as `merge_ask: <id> <head>`, where merge_approved reads it. The ask about
/// its older lines is cancelled first while it is pending. Filed with no --task: item_ask would park the
/// review item on it (settle_item), off its PR, and an answer would restart it as a PR-only draft. No
/// --check either: agent-ask refuses one on an approval, so reap cancels it when the PR merges or closes
/// without it (merge_ask_drop). None for another color, an unrecorded session, or a PR pr_open_at_filing's
/// live read no longer finds open at `head`; a post no ask took is logged and asked again next pass.
pub(super) fn merge_ask(
    slug: &str,
    it: &Value,
    head: &str,
    color: &str,
    unasked: impl FnOnce() -> bool,
    r: &Read,
) -> Option<String> {
    if color != "green"
        || head.is_empty()
        || r.session == "unrecorded"
        || !human_approves(&key_text(it, "tags"))
        || !unasked()
        || !pr_open_at_filing(slug, it, head, r.fields)
    {
        return None;
    }
    let pr = key_text(it, "pr");
    let h = short(head);
    merge_ask_drop(
        it,
        &format!("PR {pr} changed its own lines by {h}: a new ask asks about those"),
    );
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
    let context = format!("PR {pr} = the pull request of queue item {slug} ({title}), green at head {h}. It is a privacy or terms draft (legal-pr) or login or access-control code (auth-pr), so no agent merges it until you approve it. Approve lets dispatch's lander merge the lines it changes now; you are asked again only if those lines change, not when it takes in its base.");
    let posted = ask_post(&Post {
        kind: "approval",
        project: &board_of(&key_text(it, "project")),
        profile: &key_text(it, "profile"),
        options: MERGE_OPTS,
        recommend: "approve",
        why: "its checks are green; approve once its text reads right to you",
        context: &context,
        question: &format!("Merge PR {pr}?"),
        ..posting("dispatch-merge")
    });
    posted
        .map_err(|why| logline(&format!("queue item {slug}: PR {pr} green at {h} waits on the human, and no merge ask took it ({why}); the next pass asks again")))
        .ok()
}

/// merge_ask_drop: cancel the item's merge ask while it is still pending: its PR changed its own
/// lines (merge_ask), or merged or closed without it. Nothing for an item with none or an ask settled.
pub(super) fn merge_ask_drop(it: &Value, why: &str) {
    let ask = key_text(it, "merge_ask");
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
                    && crate::ask::answer::approve_said(answer)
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
    }
}
